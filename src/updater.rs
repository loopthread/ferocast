use std::cmp::Ordering;
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::config::UpdateChannel;
use flate2::read::GzDecoder;
use reqwest::Url;
use semver::Version;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use tar::Archive;

/// Updates are small today, but cap downloads so bad release metadata or a
/// compromised update server cannot make the process allocate an unbounded
/// amount of memory.
const MAX_UPDATE_BYTES: u64 = 256 * 1024 * 1024;
const MAX_BINARY_BYTES: u64 = 256 * 1024 * 1024;
/// Release pages include release notes, so they are much larger than a list of assets.
const MAX_API_RESPONSE_BYTES: u64 = 8 * 1024 * 1024;
/// GitHub returns at most 100 releases per page.
const RELEASE_PAGE_SIZE: u32 = 100;
const MAX_RELEASE_PAGES: u32 = 20;
/// GitHub rejects API requests that do not send a User-Agent.
const USER_AGENT: &str = concat!("ferocast/", env!("CARGO_PKG_VERSION"));
/// Release manifest attached by the shared publish workflow.
const MANIFEST_ASSET: &str = "manifest.json";

#[derive(Debug)]
pub struct UpdateCheck {
    pub current: String,
    pub latest: String,
    pub channel: UpdateChannel,
    pub available: bool,
    pub asset_name: Option<String>,
    pub asset_url: Option<String>,
    pub expected_sha: Option<String>,
    pub expected_size: Option<u64>,
}

/// One release from `GET /repos/{owner}/{repo}/releases`.
#[derive(Deserialize)]
struct GitHubRelease {
    tag_name: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    published_at: Option<String>,
    #[serde(default)]
    assets: Vec<GitHubAsset>,
    /// Version from the release's manifest.json, filled in after fetching it.
    #[serde(skip)]
    manifest_version: Option<String>,
}

#[derive(Deserialize)]
struct GitHubAsset {
    name: String,
    size: u64,
    /// GitHub asset digest in the form `sha256:<hex>`, or null. Verified when present.
    #[serde(default)]
    digest: Option<String>,
    browser_download_url: String,
    /// sha256/size from the release's manifest.json, filled in after fetching it.
    #[serde(skip)]
    manifest_sha256: Option<String>,
    #[serde(skip)]
    manifest_size: Option<u64>,
}

/// The release manifest published by the shared loopthread/workflows workflow.
#[derive(Deserialize)]
struct ReleaseManifest {
    version: String,
    #[serde(default)]
    assets: Vec<ManifestAsset>,
}

#[derive(Deserialize)]
struct ManifestAsset {
    name: String,
    sha256: String,
    #[serde(default)]
    size: u64,
}

/// Normalized release list used for version and asset selection.
#[derive(Debug, Deserialize)]
struct Manifest {
    /// Highest published stable release, if any.
    latest: Option<String>,
    /// Highest published unstable build, if any.
    unstable: Option<String>,
    releases: Vec<Release>,
}

#[derive(Debug, Deserialize)]
struct Release {
    version: String,
    assets: Vec<Asset>,
}

#[derive(Debug, Deserialize)]
struct Asset {
    name: String,
    url: String,
    digest: Option<String>,
    size: u64,
}

pub async fn check(
    update_url: &str,
    data_dir: Option<PathBuf>,
    channel: Option<UpdateChannel>,
) -> Result<UpdateCheck, String> {
    let client = build_client(data_dir).await?;
    check_with_client(update_url, &client, channel).await
}

/// Checks for an update using a caller-supplied client. The web UI passes a
/// client built from the current proxy settings. `channel` defaults to the
/// channel of the running binary.
pub async fn check_with_client(
    update_url: &str,
    client: &reqwest::Client,
    channel: Option<UpdateChannel>,
) -> Result<UpdateCheck, String> {
    let target = target_triple().ok_or_else(|| {
        format!(
            "unsupported platform: {}-{}",
            std::env::consts::OS,
            std::env::consts::ARCH
        )
    })?;
    let base = Url::parse(update_url).map_err(|e| format!("invalid update URL: {e}"))?;
    let mut releases = fetch_releases(client, &base).await?;
    let manifest = manifest_from_releases(&releases, &base)?;
    apply_release_manifests(client, &base, &mut releases, &manifest).await?;
    let manifest = manifest_from_releases(&releases, &base)?;
    let channel = channel.unwrap_or_else(|| UpdateChannel::from_version(crate::config::VERSION));
    select_update(
        &manifest,
        crate::config::VERSION,
        target,
        archive_ext(),
        channel,
    )
}

/// Fetches every release page from the GitHub releases API. Pages are requested
/// until a short page marks the end of the repository's releases.
async fn fetch_releases(
    client: &reqwest::Client,
    base: &Url,
) -> Result<Vec<GitHubRelease>, String> {
    if !matches!(base.scheme(), "http" | "https") {
        return Err("update URL must use http or https".into());
    }
    let mut releases = Vec::new();
    for page in 1..=MAX_RELEASE_PAGES {
        let mut url = base.clone();
        url.query_pairs_mut()
            .clear()
            .append_pair("per_page", &RELEASE_PAGE_SIZE.to_string())
            .append_pair("page", &page.to_string());
        let resp = client
            .get(url)
            .header(reqwest::header::USER_AGENT, USER_AGENT)
            .header(reqwest::header::ACCEPT, "application/vnd.github+json")
            .send()
            .await
            .map_err(|e| format!("request failed: {}", e.without_url()))?;
        let status = resp.status();
        let bytes = read_limited(resp, MAX_API_RESPONSE_BYTES, "GitHub releases response").await?;
        if !status.is_success() {
            return Err(api_error(status, &bytes));
        }
        let mut page_releases: Vec<GitHubRelease> = serde_json::from_slice(&bytes)
            .map_err(|e| format!("invalid GitHub releases response: {e}"))?;
        let count = page_releases.len();
        releases.append(&mut page_releases);
        if count < RELEASE_PAGE_SIZE as usize {
            return Ok(releases);
        }
    }
    Err(format!(
        "more than {MAX_RELEASE_PAGES} release pages; refusing to continue"
    ))
}

/// Turns a GitHub error body into a readable message when the API supplies one.
fn api_error(status: reqwest::StatusCode, bytes: &[u8]) -> String {
    #[derive(Deserialize)]
    struct ApiError {
        message: Option<String>,
    }
    let message = serde_json::from_slice::<ApiError>(bytes)
        .ok()
        .and_then(|e| e.message)
        .filter(|m| !m.is_empty());
    match message {
        Some(message) => format!("GitHub releases API returned {status}: {message}"),
        None => format!("GitHub releases API returned {status}"),
    }
}

/// Keeps published releases whose tags are Ferocast versions. Stable releases
/// and unstable builds are tracked separately so each channel only sees its
/// own line. The moving `unstable` release is versioned from its manifest or
/// title because its tag is not a version. Relative download links are
/// resolved against the API so the download step is unchanged.
fn manifest_from_releases(releases: &[GitHubRelease], base: &Url) -> Result<Manifest, String> {
    let mut entries = Vec::new();
    let mut latest: Option<(Version, String)> = None;
    let mut unstable: Option<(Version, String)> = None;
    for release in releases {
        if release.draft || release.published_at.is_none() {
            continue;
        }
        let moving = release.tag_name == "unstable";
        let mut version = release
            .tag_name
            .strip_prefix('v')
            .unwrap_or(&release.tag_name)
            .to_string();
        if moving
            && let Some(stamped) = release
                .manifest_version
                .clone()
                .or_else(|| unstable_title_version(release))
        {
            version = stamped;
        }
        let Ok(parsed) = Version::parse(&version) else {
            continue;
        };
        let is_unstable = moving || parsed.pre.as_str().starts_with("unstable.");
        // Ignore other pre-releases (and releases GitHub marks as prerelease
        // unless they are one of our unstable builds).
        if !parsed.pre.is_empty() && !is_unstable {
            continue;
        }
        if release.prerelease && !is_unstable {
            continue;
        }
        let assets = release
            .assets
            .iter()
            .map(|asset| {
                let url = base.join(&asset.browser_download_url).map_err(|e| {
                    format!("asset {} has an invalid download URL: {e}", asset.name)
                })?;
                // manifest.json is authoritative when present; GitHub's
                // per-asset digest is the fallback for older releases.
                let digest = asset
                    .manifest_sha256
                    .as_ref()
                    .map(|sha| format!("sha256:{sha}"))
                    .or_else(|| asset.digest.clone());
                Ok(Asset {
                    name: asset.name.clone(),
                    url: url.to_string(),
                    digest,
                    size: asset.manifest_size.unwrap_or(asset.size),
                })
            })
            .collect::<Result<Vec<_>, String>>()?;
        let slot = if is_unstable {
            &mut unstable
        } else {
            &mut latest
        };
        if slot
            .as_ref()
            .is_none_or(|(best, _)| parsed.cmp_precedence(best) == Ordering::Greater)
        {
            *slot = Some((parsed, version.clone()));
        }
        entries.push(Release { version, assets });
    }
    if latest.is_none() && unstable.is_none() {
        return Err("no published GitHub releases are available for ferocast".to_string());
    }
    Ok(Manifest {
        latest: latest.map(|(_, version)| version),
        unstable: unstable.map(|(_, version)| version),
        releases: entries,
    })
}

/// Reads the stamped version from the moving `unstable` release title,
/// e.g. `v0.2.0-unstable.20261209.abc1234`.
fn unstable_title_version(release: &GitHubRelease) -> Option<String> {
    let name = release.name.trim();
    let version = name.strip_prefix('v').unwrap_or(name);
    let parsed = Version::parse(version).ok()?;
    if parsed.pre.as_str().starts_with("unstable.") {
        Some(version.to_string())
    } else {
        None
    }
}

/// Fetches manifest.json for the releases that will be selected and attaches
/// its version and checksums. Releases without a manifest (older builds) keep
/// their tag/title metadata and GitHub asset digests.
async fn apply_release_manifests(
    client: &reqwest::Client,
    base: &Url,
    releases: &mut [GitHubRelease],
    manifest: &Manifest,
) -> Result<(), String> {
    for release in releases.iter_mut() {
        if release.draft || release.published_at.is_none() {
            continue;
        }
        let wanted = release.tag_name == "unstable"
            || manifest
                .latest
                .as_deref()
                .is_some_and(|version| release.tag_name == format!("v{version}"));
        if !wanted {
            continue;
        }
        let Some(asset) = release
            .assets
            .iter()
            .find(|asset| asset.name == MANIFEST_ASSET)
        else {
            continue;
        };
        let url = base
            .join(&asset.browser_download_url)
            .map_err(|e| format!("asset {} has an invalid download URL: {e}", asset.name))?;
        let release_manifest = fetch_manifest(client, &url).await?;
        release.manifest_version = Some(release_manifest.version);
        for asset in &mut release.assets {
            if let Some(entry) = release_manifest
                .assets
                .iter()
                .find(|entry| entry.name == asset.name)
            {
                asset.manifest_sha256 = Some(entry.sha256.to_lowercase());
                asset.manifest_size = Some(entry.size);
            }
        }
    }
    Ok(())
}

async fn fetch_manifest(client: &reqwest::Client, url: &Url) -> Result<ReleaseManifest, String> {
    let resp = client
        .get(url.clone())
        .header(reqwest::header::USER_AGENT, USER_AGENT)
        .send()
        .await
        .map_err(|e| format!("release manifest request failed: {}", e.without_url()))?;
    let status = resp.status();
    let bytes = read_limited(resp, MAX_API_RESPONSE_BYTES, "release manifest").await?;
    if !status.is_success() {
        return Err(format!("release manifest returned {status}"));
    }
    let manifest: ReleaseManifest =
        serde_json::from_slice(&bytes).map_err(|e| format!("invalid release manifest: {e}"))?;
    if manifest.version.trim().is_empty() {
        return Err("release manifest has no version".into());
    }
    Ok(manifest)
}

fn select_update(
    manifest: &Manifest,
    current: &str,
    target: &str,
    ext: &str,
    channel: UpdateChannel,
) -> Result<UpdateCheck, String> {
    let latest =
        match channel {
            UpdateChannel::Stable => manifest.latest.as_deref().ok_or_else(|| {
                "no published stable releases are available for ferocast".to_string()
            })?,
            UpdateChannel::Unstable => manifest.unstable.as_deref().ok_or_else(|| {
                "no published unstable builds are available for ferocast".to_string()
            })?,
        };
    let latest_ver = Version::parse(latest).map_err(|error| format!("bad version: {error}"))?;
    let current_ver =
        Version::parse(current).map_err(|error| format!("bad current version: {error}"))?;
    // An explicit channel switch installs the target channel's latest build
    // even when semver precedence calls it a downgrade (for example when
    // leaving unstable for stable).
    let switching = UpdateChannel::from_version(current) != channel;
    let available = switching || latest_ver.cmp_precedence(&current_ver) == Ordering::Greater;
    let mut result = UpdateCheck {
        current: current.to_string(),
        latest: latest.to_string(),
        channel,
        available,
        asset_name: None,
        asset_url: None,
        expected_sha: None,
        expected_size: None,
    };
    if !available {
        return Ok(result);
    }

    let canonical_name = format!("ferocast-{latest}-{target}.{ext}");
    let normalized_name = format!("ferocast-{}-{target}.{ext}", latest.replace('+', "-"));
    let release = manifest
        .releases
        .iter()
        .find(|r| r.version == latest)
        .ok_or_else(|| format!("manifest has no release entry for {latest}"))?;
    let asset = release
        .assets
        .iter()
        .find(|a| a.name == canonical_name || a.name == normalized_name)
        .ok_or_else(|| {
            format!("no matching asset for this platform: {canonical_name} (or {normalized_name})")
        })?;
    let url = Url::parse(&asset.url).map_err(|e| format!("asset has an invalid URL: {e}"))?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err("asset URL must use http or https".into());
    }
    let expected_sha = match asset.digest.as_deref() {
        Some(digest) => Some(
            parse_sha256_digest(digest)
                .ok_or_else(|| "asset has an invalid sha256 digest".to_string())?,
        ),
        None => None,
    };
    let size = asset.size;
    if size == 0 || size > MAX_UPDATE_BYTES {
        return Err(format!(
            "asset size {size} is outside the allowed range (1-{MAX_UPDATE_BYTES} bytes)"
        ));
    }

    result.asset_name = Some(asset.name.clone());
    result.asset_url = Some(asset.url.clone());
    result.expected_sha = expected_sha;
    result.expected_size = Some(size);
    Ok(result)
}

pub async fn run(
    update_url: &str,
    data_dir: Option<PathBuf>,
    channel: Option<UpdateChannel>,
) -> Result<(), String> {
    let _data_dir_lock = match data_dir.as_deref() {
        Some(dir) if dir.exists() => Some(crate::lock::acquire(dir)?),
        _ => None,
    };
    let exe =
        std::env::current_exe().map_err(|e| format!("cannot locate current executable: {e}"))?;
    run_with_exe(&exe, update_url, data_dir, channel).await
}

async fn run_with_exe(
    exe: &Path,
    update_url: &str,
    data_dir: Option<PathBuf>,
    channel: Option<UpdateChannel>,
) -> Result<(), String> {
    println!("ferocast self-update");
    let info = check(update_url, data_dir.clone(), channel).await?;

    println!(
        "platform: {} ({})",
        std::env::consts::OS,
        target_triple().unwrap_or("?")
    );
    println!("current version: {}", info.current);
    println!("channel: {}", info.channel.as_str());

    if !info.available {
        println!("Already up to date ({}).", info.current);
        return Ok(());
    }

    println!("update available: {} -> {}", info.current, info.latest);

    let asset_name = info
        .asset_name
        .ok_or("no matching asset for this platform")?;
    let asset_url = info.asset_url.ok_or("asset has no url")?;
    let client = build_client(data_dir.clone()).await?;

    println!("downloading {asset_name}");
    let resp = client
        .get(&asset_url)
        .send()
        .await
        .map_err(|e| format!("download failed: {}", e.without_url()))?;
    if !resp.status().is_success() {
        return Err(format!(
            "download failed: server returned {}",
            resp.status()
        ));
    }
    let bytes = read_limited(resp, MAX_UPDATE_BYTES, "update archive").await?;
    if let Some(expected) = info.expected_size
        && bytes.len() as u64 != expected
    {
        return Err(format!(
            "size mismatch: expected {expected} bytes, got {}",
            bytes.len()
        ));
    }
    match &info.expected_sha {
        Some(expected) => {
            verify_checksum(&bytes, expected)?;
            println!("checksum verified");
        }
        None => println!("warning: GitHub published no checksum; verified the download size only"),
    }

    // Extract next to the current executable so the final rename stays on the
    // same filesystem. Only the named binary is read from the archive; archive
    // paths are never used as output paths.
    let exe_dir = exe
        .parent()
        .ok_or("cannot determine executable directory")?;
    let bin_name = if cfg!(windows) {
        "ferocast.exe"
    } else {
        "ferocast"
    };
    let tmp_path = exe_dir.join(format!(".ferocast.update.{}", std::process::id()));
    if let Err(e) = extract_binary(&bytes, archive_ext(), bin_name, &tmp_path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(e);
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = fs::metadata(&tmp_path)
            .map_err(|e| format!("cannot stat temp file: {e}"))?
            .permissions();
        perms.set_mode(0o755);
        if let Err(e) = fs::set_permissions(&tmp_path, perms) {
            let _ = fs::remove_file(&tmp_path);
            return Err(format!("cannot chmod temp file: {e}"));
        }
    }

    // Refuse to replace a working install with a binary that cannot even print
    // its version. Tests use a fake archive and skip this check.
    #[cfg(not(test))]
    if let Err(e) = smoke_test_binary(&tmp_path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(e);
    }

    // Keep a pre-update database snapshot so a failed migration can be rolled
    // back. The data-dir lock means the server is not writing during this copy.
    if let Some(dir) = data_dir.as_deref() {
        let db = dir.join("ferocast.db");
        if db.exists() {
            let snapshot = dir.join(crate::backup::PRE_UPDATE_BACKUP_FILE);
            println!("backing up database to {}", snapshot.display());
            if let Err(e) = crate::backup::snapshot_database(&db, &snapshot) {
                let _ = fs::remove_file(&tmp_path);
                return Err(e);
            }
        }
    }

    let backup = exe.with_extension("bak");
    #[cfg(windows)]
    let helper_log = exe_dir.join(format!(".ferocast.update.{}.log", std::process::id()));
    #[cfg(windows)]
    let result = schedule_windows_replace(exe, &tmp_path, &backup, &helper_log, std::process::id());
    #[cfg(not(windows))]
    let result = replace_files(exe, &tmp_path).inspect_err(|_| {
        let _ = fs::remove_file(&tmp_path);
    });

    result?;
    #[cfg(windows)]
    {
        println!("update staged successfully to {}", info.latest);
        println!("backup will be saved as {}", backup.display());
        println!("Windows helper log: {}", helper_log.display());
    }
    #[cfg(not(windows))]
    {
        println!("updated successfully to {}", info.latest);
        println!("backup saved as {}", backup.display());
    }
    println!("restart ferocast to use the new version");
    Ok(())
}

async fn read_limited(
    mut resp: reqwest::Response,
    max: u64,
    label: &str,
) -> Result<Vec<u8>, String> {
    if let Some(size) = resp.content_length()
        && size > max
    {
        return Err(format!("{label} is too large ({size} bytes)"));
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| format!("{label} download failed: {}", e.without_url()))?
    {
        if bytes.len() as u64 + chunk.len() as u64 > max {
            return Err(format!("{label} exceeds the {max}-byte limit"));
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

/// Parses a GitHub-style `sha256:<hex>` digest into lowercase hex.
fn parse_sha256_digest(digest: &str) -> Option<String> {
    let hex = digest.strip_prefix("sha256:")?;
    (hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| hex.to_ascii_lowercase())
}

fn verify_checksum(bytes: &[u8], expected: &str) -> Result<(), String> {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let actual = hex::encode(hasher.finalize());
    if !actual.eq_ignore_ascii_case(expected) {
        return Err(format!(
            "checksum mismatch: expected {expected}, got {actual}"
        ));
    }
    Ok(())
}

#[cfg(not(test))]
fn smoke_test_binary(path: &Path) -> Result<(), String> {
    let output = std::process::Command::new(path)
        .arg("--version")
        .output()
        .map_err(|e| format!("staged update did not start: {e}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "staged update failed to start ({}): {}",
            output.status,
            stderr.trim()
        ));
    }
    Ok(())
}

// Unix installs replace the binary directly; Windows uses the delayed helper.
#[cfg(any(unix, test))]
fn replace_files(exe: &Path, staged: &Path) -> Result<(), String> {
    let backup = exe.with_extension("bak");
    if backup.exists() {
        fs::remove_file(&backup).map_err(|e| format!("cannot remove old backup: {e}"))?;
    }
    // Copy instead of renaming the live binary away. If the process dies before
    // the staged file is installed, the original executable is still in place.
    fs::copy(exe, &backup).map_err(|e| format!("cannot back up current binary: {e}"))?;
    if let Err(e) = fs::rename(staged, exe) {
        let _ = fs::remove_file(&backup);
        return Err(format!("cannot replace binary: {e}"));
    }
    Ok(())
}

#[cfg(windows)]
fn schedule_windows_replace(
    exe: &Path,
    staged: &Path,
    backup: &Path,
    helper_log: &Path,
    parent_pid: u32,
) -> Result<(), String> {
    use base64::Engine;
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let _ = fs::remove_file(helper_log);
    let script = windows_helper_script(exe, staged, backup, helper_log, parent_pid);
    let script_bytes: Vec<u8> = script
        .encode_utf16()
        .flat_map(|c| c.to_le_bytes())
        .collect();
    let encoded = base64::engine::general_purpose::STANDARD.encode(script_bytes);
    Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-EncodedCommand", &encoded])
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| {
            let _ = fs::remove_file(staged);
            format!("cannot start Windows update helper: {e}")
        })?;
    println!("Windows will finish replacing the binary after this process exits.");
    Ok(())
}

#[cfg(any(windows, test))]
fn windows_helper_script(
    exe: &Path,
    staged: &Path,
    backup: &Path,
    helper_log: &Path,
    parent_pid: u32,
) -> String {
    let quote = |path: &Path| {
        let escaped = path.to_string_lossy().replace('\'', "''");
        format!("'{escaped}'")
    };
    format!(
        r#"$ErrorActionPreference = 'Stop'
$parentPid = {parent_pid}
$exe = {exe}
$staged = {staged}
$backup = {backup}
$log = {log}
try {{
    for ($i = 0; $i -lt 480; $i++) {{
        if (-not (Get-Process -Id $parentPid -ErrorAction SilentlyContinue)) {{ break }}
        Start-Sleep -Milliseconds 250
    }}
    if (Get-Process -Id $parentPid -ErrorAction SilentlyContinue) {{
        throw 'Timed out waiting for ferocast to exit.'
    }}
    if (Test-Path -LiteralPath $backup) {{ Remove-Item -LiteralPath $backup -Force }}
    Move-Item -LiteralPath $exe -Destination $backup -Force
    try {{
        Move-Item -LiteralPath $staged -Destination $exe -Force
    }} catch {{
        Move-Item -LiteralPath $backup -Destination $exe -Force
        throw
    }}
    Set-Content -LiteralPath $log -Value 'Ferocast update installed successfully.' -Encoding utf8
}} catch {{
    $_ | Out-File -LiteralPath $log -Encoding utf8
    exit 1
}}
"#,
        exe = quote(exe),
        staged = quote(staged),
        backup = quote(backup),
        log = quote(helper_log),
    )
}

fn extract_binary(bytes: &[u8], ext: &str, bin_name: &str, out: &Path) -> Result<(), String> {
    match ext {
        "zip" => {
            let cursor = std::io::Cursor::new(bytes);
            let mut archive =
                zip::ZipArchive::new(cursor).map_err(|e| format!("invalid zip: {e}"))?;
            for i in 0..archive.len() {
                let file = archive
                    .by_index(i)
                    .map_err(|e| format!("zip read error: {e}"))?;
                let name = file
                    .name()
                    .map_err(|e| format!("zip entry name error: {e}"))?;
                let is_binary = Path::new(name.as_ref())
                    .file_name()
                    .and_then(|n| n.to_str())
                    == Some(bin_name)
                    && file.is_file()
                    && !file.is_symlink();
                if is_binary {
                    return write_extracted(file, out);
                }
            }
            Err(format!("binary '{bin_name}' not found in zip"))
        }
        _ => {
            let decoder = GzDecoder::new(bytes);
            let mut archive = Archive::new(decoder);
            let entries = archive
                .entries()
                .map_err(|e| format!("invalid tar.gz: {e}"))?;
            for entry in entries {
                let entry = entry.map_err(|e| format!("tar read error: {e}"))?;
                let path = entry
                    .path()
                    .map_err(|e| format!("tar path error: {e}"))?
                    .to_path_buf();
                if path.file_name().and_then(|n| n.to_str()) == Some(bin_name)
                    && entry.header().entry_type().is_file()
                {
                    return write_extracted(entry, out);
                }
            }
            Err(format!("binary '{bin_name}' not found in tar.gz"))
        }
    }
}

fn write_extracted<R: Read>(reader: R, out: &Path) -> Result<(), String> {
    write_extracted_with_limit(reader, out, MAX_BINARY_BYTES)
}

fn write_extracted_with_limit<R: Read>(mut reader: R, out: &Path, max: u64) -> Result<(), String> {
    let result = (|| {
        let mut file =
            fs::File::create(out).map_err(|e| format!("cannot create temp file: {e}"))?;
        let written = io::copy(&mut (&mut reader).take(max + 1), &mut file)
            .map_err(|e| format!("cannot extract binary: {e}"))?;
        if written == 0 {
            return Err("release archive contains an empty binary".into());
        }
        if written > max {
            return Err(format!("extracted binary exceeds the {max}-byte limit"));
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(out);
    }
    result
}

fn target_triple() -> Option<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("linux", "x86_64") => Some("x86_64-unknown-linux-gnu"),
        ("linux", "aarch64") => Some("aarch64-unknown-linux-gnu"),
        ("macos", "x86_64") => Some("x86_64-apple-darwin"),
        ("macos", "aarch64") => Some("aarch64-apple-darwin"),
        ("windows", "x86_64") => Some("x86_64-pc-windows-msvc"),
        _ => None,
    }
}

fn archive_ext() -> &'static str {
    if cfg!(windows) { "zip" } else { "tar.gz" }
}

async fn build_client(data_dir: Option<PathBuf>) -> Result<reqwest::Client, String> {
    if let Some(dd) = data_dir {
        let db = dd.join("ferocast.db");
        // Read settings without creating or migrating the database. This also
        // avoids running migrations from a second process while the server is
        // running.
        if db.exists() {
            let db_for_read = db.clone();
            if let Ok(Some(raw)) = tokio::task::spawn_blocking(move || {
                crate::storage::read_saved_setting(&db_for_read, "settings")
            })
            .await
                && let Ok(settings) = serde_json::from_str::<crate::models::AppSettings>(&raw)
            {
                return crate::http::client_with_timeout(&settings.proxy, Duration::from_secs(120))
                    .map_err(|e| format!("cannot configure update HTTP client: {e}"));
            }
        }
    }
    reqwest::Client::builder()
        .timeout(Duration::from_secs(120))
        .connect_timeout(Duration::from_secs(15))
        .build()
        .map_err(|e| format!("cannot configure update HTTP client: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{Router, routing::get};
    use flate2::{Compression, write::GzEncoder};
    use std::io::{Cursor, Write};
    use tar::{Builder, EntryType};

    /// A deterministic version newer than the crate being tested, so release
    /// version bumps do not turn the update fixtures into "already current".
    fn newer_version() -> String {
        let version = semver::Version::parse(crate::config::VERSION).unwrap();
        format!("{}.{}.0", version.major, version.minor + 1)
    }

    fn test_manifest_entry(
        version: &str,
        target: &str,
        ext: &str,
        sha: &str,
        size: u64,
    ) -> serde_json::Value {
        serde_json::json!({
            "version": version,
            "assets": [{
                "name": format!("ferocast-{version}-{target}.{ext}"),
                "url": "https://example.invalid/update",
                "digest": format!("sha256:{sha}"),
                "size": size,
            }]
        })
    }

    fn test_manifest_with(
        latest: Option<&str>,
        unstable: Option<&str>,
        versions: &[&str],
        target: &str,
        ext: &str,
        sha: &str,
        size: u64,
    ) -> Manifest {
        serde_json::from_value(serde_json::json!({
            "latest": latest,
            "unstable": unstable,
            "releases": versions
                .iter()
                .map(|version| test_manifest_entry(version, target, ext, sha, size))
                .collect::<Vec<_>>(),
        }))
        .unwrap()
    }

    fn test_manifest(latest: &str, target: &str, ext: &str, sha: &str, size: u64) -> Manifest {
        test_manifest_with(Some(latest), None, &[latest], target, ext, sha, size)
    }

    #[test]
    fn legacy_semver_build_metadata_does_not_affect_precedence() {
        let manifest = Manifest {
            latest: Some("1.2.3+10".into()),
            unstable: None,
            releases: vec![],
        };
        let update = select_update(
            &manifest,
            "1.2.3+2",
            "x86_64-unknown-linux-gnu",
            "tar.gz",
            UpdateChannel::Stable,
        )
        .unwrap();
        assert!(!update.available);

        let manifest = test_manifest(
            "1.2.4+2",
            "x86_64-unknown-linux-gnu",
            "tar.gz",
            &"ab".repeat(32),
            123,
        );
        let update = select_update(
            &manifest,
            "1.2.3+10",
            "x86_64-unknown-linux-gnu",
            "tar.gz",
            UpdateChannel::Stable,
        )
        .unwrap();
        assert!(update.available);
    }

    #[test]
    fn selects_asset_for_current_platform() {
        let manifest = test_manifest(
            "0.1.1",
            "x86_64-unknown-linux-gnu",
            "tar.gz",
            &"ab".repeat(32),
            123,
        );
        let update = select_update(
            &manifest,
            "0.1.0",
            "x86_64-unknown-linux-gnu",
            "tar.gz",
            UpdateChannel::Stable,
        )
        .unwrap();
        assert!(update.available);
        assert_eq!(update.latest, "0.1.1");
        assert_eq!(
            update.asset_name.as_deref(),
            Some("ferocast-0.1.1-x86_64-unknown-linux-gnu.tar.gz")
        );
        assert_eq!(update.expected_size, Some(123));
    }

    #[test]
    fn reports_up_to_date_and_does_not_require_an_asset() {
        let manifest = Manifest {
            latest: Some("0.1.0".into()),
            unstable: None,
            releases: vec![],
        };
        let update = select_update(
            &manifest,
            "0.1.1",
            "x86_64-unknown-linux-gnu",
            "tar.gz",
            UpdateChannel::Stable,
        )
        .unwrap();
        assert!(!update.available);
        assert!(update.asset_name.is_none());
    }

    #[test]
    fn rejects_missing_platform_asset() {
        let manifest = test_manifest("0.1.1", "other-target", "tar.gz", &"ab".repeat(32), 123);
        let err = select_update(
            &manifest,
            "0.1.0",
            "x86_64-unknown-linux-gnu",
            "tar.gz",
            UpdateChannel::Stable,
        )
        .unwrap_err();
        assert!(err.contains("no matching asset"));
    }

    #[test]
    fn rejects_bad_checksum_and_oversized_asset() {
        let bad_sha = test_manifest("0.1.1", "target", "tar.gz", "not-a-checksum", 123);
        assert!(
            select_update(&bad_sha, "0.1.0", "target", "tar.gz", UpdateChannel::Stable)
                .unwrap_err()
                .contains("invalid sha256")
        );
        let too_big = test_manifest(
            "0.1.1",
            "target",
            "tar.gz",
            &"ab".repeat(32),
            MAX_UPDATE_BYTES + 1,
        );
        assert!(
            select_update(&too_big, "0.1.0", "target", "tar.gz", UpdateChannel::Stable)
                .unwrap_err()
                .contains("outside the allowed range")
        );
    }

    #[test]
    fn stable_channel_ignores_unstable_releases() {
        let unstable = "0.9.0-unstable.20261209.42";
        let manifest = test_manifest_with(
            Some("0.2.0"),
            Some(unstable),
            &["0.2.0", unstable],
            "x86_64-unknown-linux-gnu",
            "tar.gz",
            &"ab".repeat(32),
            123,
        );
        let update = select_update(
            &manifest,
            "0.1.0",
            "x86_64-unknown-linux-gnu",
            "tar.gz",
            UpdateChannel::Stable,
        )
        .unwrap();
        assert_eq!(update.latest, "0.2.0");
        assert_eq!(
            update.asset_name.as_deref(),
            Some("ferocast-0.2.0-x86_64-unknown-linux-gnu.tar.gz")
        );
    }

    #[test]
    fn keeps_unstable_prereleases_out_of_the_stable_channel() {
        let unstable = "0.3.0-unstable.20261209.42";
        let mut release = api_release(
            &format!("v{unstable}"),
            vec![api_asset(
                &format!("ferocast-{unstable}-x86_64-unknown-linux-gnu.tar.gz"),
                123,
            )],
        );
        release["prerelease"] = serde_json::json!(true);
        let releases = releases_from(serde_json::Value::Array(vec![
            api_release(
                "v0.2.0",
                vec![api_asset(
                    "ferocast-0.2.0-x86_64-unknown-linux-gnu.tar.gz",
                    123,
                )],
            ),
            release,
        ]));
        let manifest = manifest_from_releases(&releases, &api_base()).unwrap();
        assert_eq!(manifest.latest.as_deref(), Some("0.2.0"));
        assert_eq!(manifest.unstable.as_deref(), Some(unstable));

        let update = select_update(
            &manifest,
            "0.3.0-unstable.20261208.7",
            "x86_64-unknown-linux-gnu",
            "tar.gz",
            UpdateChannel::Unstable,
        )
        .unwrap();
        assert!(update.available);
        assert_eq!(update.latest, unstable);
    }

    #[test]
    fn unstable_channel_selects_the_newest_unstable() {
        let target = "x86_64-unknown-linux-gnu";
        let older = "0.2.0-unstable.20261208.7";
        let newer = "0.2.0-unstable.20261209.8";
        let manifest = test_manifest_with(
            Some("0.2.0"),
            Some(newer),
            &["0.2.0", older, newer],
            target,
            "tar.gz",
            &"ab".repeat(32),
            123,
        );
        let update =
            select_update(&manifest, older, target, "tar.gz", UpdateChannel::Unstable).unwrap();
        assert!(update.available);
        assert_eq!(update.latest, newer);
        assert_eq!(
            update.asset_name.as_deref(),
            Some(&format!("ferocast-{newer}-{target}.tar.gz")[..])
        );
    }

    #[test]
    fn unstable_channel_offers_a_switch_from_stable() {
        let unstable = "0.2.0-unstable.20261209.42";
        let manifest = test_manifest_with(
            Some("0.2.0"),
            Some(unstable),
            &["0.2.0", unstable],
            "x86_64-unknown-linux-gnu",
            "tar.gz",
            &"ab".repeat(32),
            123,
        );
        // The unstable sorts below the stable 0.2.0 by semver precedence, but
        // switching channels should still install it.
        let update = select_update(
            &manifest,
            "0.2.0",
            "x86_64-unknown-linux-gnu",
            "tar.gz",
            UpdateChannel::Unstable,
        )
        .unwrap();
        assert!(update.available);
        assert_eq!(update.channel, UpdateChannel::Unstable);
    }

    #[test]
    fn stable_channel_offers_a_switch_back_from_unstable() {
        let unstable = "0.2.0-unstable.20261209.42";
        let manifest = test_manifest_with(
            Some("0.2.0"),
            Some(unstable),
            &["0.2.0", unstable],
            "x86_64-unknown-linux-gnu",
            "tar.gz",
            &"ab".repeat(32),
            123,
        );
        let update = select_update(
            &manifest,
            unstable,
            "x86_64-unknown-linux-gnu",
            "tar.gz",
            UpdateChannel::Stable,
        )
        .unwrap();
        assert!(update.available);
        assert_eq!(update.latest, "0.2.0");
    }

    #[test]
    fn unstable_channel_reports_when_no_unstable_exists() {
        let manifest = test_manifest(
            "0.2.0",
            "x86_64-unknown-linux-gnu",
            "tar.gz",
            &"ab".repeat(32),
            123,
        );
        let err = select_update(
            &manifest,
            "0.2.0-unstable.20261209.42",
            "x86_64-unknown-linux-gnu",
            "tar.gz",
            UpdateChannel::Unstable,
        )
        .unwrap_err();
        assert!(err.contains("no published unstable"), "{err}");
    }

    fn tar_gz(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let encoder = GzEncoder::new(Vec::new(), Compression::default());
        let mut archive = Builder::new(encoder);
        for (name, contents) in entries {
            let mut header = tar::Header::new_gnu();
            header.set_size(contents.len() as u64);
            header.set_mode(0o755);
            header.set_cksum();
            archive
                .append_data(&mut header, name, Cursor::new(*contents))
                .unwrap();
        }
        archive.into_inner().unwrap().finish().unwrap()
    }

    #[test]
    fn extracts_named_binary_from_tar_gz() {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("ferocast");
        let archive = tar_gz(&[
            ("stage/not-ferocast", b"wrong"),
            ("stage/ferocast", b"new binary"),
        ]);
        extract_binary(&archive, "tar.gz", "ferocast", &out).unwrap();
        assert_eq!(fs::read(out).unwrap(), b"new binary");
    }

    #[test]
    fn rejects_non_regular_tar_binary_entries() {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("ferocast");
        let encoder = GzEncoder::new(Vec::new(), Compression::default());
        let mut archive = Builder::new(encoder);
        let mut header = tar::Header::new_gnu();
        header.set_entry_type(EntryType::Symlink);
        header.set_size(0);
        header.set_mode(0o777);
        header.set_link_name("target").unwrap();
        header.set_cksum();
        archive
            .append_data(&mut header, "stage/ferocast", Cursor::new(b""))
            .unwrap();
        let bytes = archive.into_inner().unwrap().finish().unwrap();
        let err = extract_binary(&bytes, "tar.gz", "ferocast", &out).unwrap_err();
        assert!(err.contains("not found"));
        assert!(!out.exists());
    }

    #[test]
    fn extraction_limit_rejects_empty_and_oversized_binaries() {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("ferocast");
        let empty = write_extracted_with_limit(Cursor::new(b""), &out, 8).unwrap_err();
        assert!(empty.contains("empty"));
        let oversized = write_extracted_with_limit(Cursor::new(b"123456789"), &out, 8).unwrap_err();
        assert!(oversized.contains("exceeds"));
        assert!(!out.exists());
    }

    #[test]
    fn extracts_named_binary_from_zip_without_suffix_matches() {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("ferocast.exe");
        let mut archive = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let options: zip::write::SimpleFileOptions = Default::default();
        archive
            .start_file("stage/not-ferocast.exe", options)
            .unwrap();
        archive.write_all(b"wrong").unwrap();
        archive.start_file("stage/ferocast.exe", options).unwrap();
        archive.write_all(b"new binary").unwrap();
        let bytes = archive.finish().unwrap().into_inner();
        extract_binary(&bytes, "zip", "ferocast.exe", &out).unwrap();
        assert_eq!(fs::read(out).unwrap(), b"new binary");
    }

    #[test]
    fn rejects_checksum_mismatch() {
        let err = verify_checksum(b"actual", &"ab".repeat(32)).unwrap_err();
        assert!(err.contains("checksum mismatch"));
    }

    #[test]
    fn replaces_binary_and_keeps_a_backup() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("ferocast");
        let staged = dir.path().join("staged");
        fs::write(&exe, b"old").unwrap();
        fs::write(exe.with_extension("bak"), b"older").unwrap();
        fs::write(&staged, b"new").unwrap();
        replace_files(&exe, &staged).unwrap();
        assert_eq!(fs::read(&exe).unwrap(), b"new");
        assert_eq!(fs::read(exe.with_extension("bak")).unwrap(), b"old");
        assert!(!staged.exists());
    }

    #[test]
    fn restores_original_if_staged_binary_is_missing() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("ferocast");
        fs::write(&exe, b"old").unwrap();
        let err = replace_files(&exe, &dir.path().join("missing")).unwrap_err();
        assert!(err.contains("cannot replace binary"));
        assert_eq!(fs::read(&exe).unwrap(), b"old");
        assert!(!exe.with_extension("bak").exists());
    }

    #[test]
    fn windows_helper_quotes_paths() {
        let script = windows_helper_script(
            Path::new("C:\\Program Files\\Ferocast\\ferocast.exe"),
            Path::new("C:\\Program Files\\Ferocast\\.ferocast.update.1.exe"),
            Path::new("C:\\Program Files\\Ferocast\\ferocast.bak"),
            Path::new("C:\\Program Files\\Ferocast\\.ferocast.update.1.log"),
            123,
        );
        assert!(script.contains("'C:\\Program Files\\Ferocast\\ferocast.exe'"));
        assert!(script.contains("Move-Item -LiteralPath $staged -Destination $exe"));
        assert!(script.contains("$parentPid = 123"));
        assert!(script.contains("Out-File -LiteralPath $log"));
        assert!(script.contains("Set-Content -LiteralPath $log"));
    }

    const DOWNLOAD_PATH: &str = "/download";

    fn api_asset(name: &str, size: usize) -> serde_json::Value {
        api_asset_with_url(name, size, DOWNLOAD_PATH)
    }

    fn api_asset_with_url(name: &str, size: usize, url: &str) -> serde_json::Value {
        serde_json::json!({
            "id": 456,
            "name": name,
            "size": size,
            "content_type": "application/gzip",
            "browser_download_url": url,
            "download_count": 0,
        })
    }

    fn api_release(tag: &str, assets: Vec<serde_json::Value>) -> serde_json::Value {
        serde_json::json!({
            "id": 1,
            "tag_name": tag,
            "name": tag,
            "draft": false,
            "prerelease": false,
            "created_at": "2026-11-20T09:00:00Z",
            "published_at": "2026-11-21T09:00:00Z",
            "body": "",
            "assets": assets,
        })
    }

    async fn test_server() -> (String, tokio::task::JoinHandle<()>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let binary = b"new binary";
        let (archive, ext) = if cfg!(windows) {
            let mut archive = zip::ZipWriter::new(Cursor::new(Vec::new()));
            archive
                .start_file(
                    "stage/ferocast.exe",
                    zip::write::SimpleFileOptions::default(),
                )
                .unwrap();
            archive.write_all(binary).unwrap();
            (archive.finish().unwrap().into_inner(), "zip")
        } else {
            (tar_gz(&[("stage/ferocast", binary)]), "tar.gz")
        };
        let target = target_triple().unwrap();
        let latest = newer_version();
        let name = format!("ferocast-{latest}-{target}.{ext}");
        let download_url = format!("http://{addr}{DOWNLOAD_PATH}");
        let api = serde_json::Value::Array(vec![api_release(
            &format!("v{latest}"),
            vec![api_asset_with_url(&name, archive.len(), &download_url)],
        )])
        .to_string();
        let app = Router::new()
            .route(
                "/releases",
                get(move || {
                    let body = api.clone();
                    async move { body }
                }),
            )
            .route(
                DOWNLOAD_PATH,
                get(move || {
                    let body = archive.clone();
                    async move { body }
                }),
            );
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        (format!("http://{addr}/releases"), server)
    }

    fn releases_from(value: serde_json::Value) -> Vec<GitHubRelease> {
        serde_json::from_value(value).unwrap()
    }

    fn api_base() -> Url {
        Url::parse("https://api.github.com/repos/loopthread/ferocast/releases").unwrap()
    }

    #[test]
    fn selects_highest_published_stable_release_regardless_of_order() {
        let asset = |version: &str| {
            api_asset(
                &format!("ferocast-{version}-x86_64-unknown-linux-gnu.tar.gz"),
                123,
            )
        };
        let mut prerelease = api_release("v8.0.0", vec![asset("8.0.0")]);
        prerelease["prerelease"] = serde_json::json!(true);
        let mut draft = api_release("v7.0.0", vec![asset("7.0.0")]);
        draft["draft"] = serde_json::json!(true);
        let mut unpublished = api_release("v9.0.0", vec![asset("9.0.0")]);
        unpublished["published_at"] = serde_json::Value::Null;
        let releases = releases_from(serde_json::Value::Array(vec![
            api_release("v0.2.0", vec![asset("0.2.0")]),
            prerelease,
            draft,
            unpublished,
            api_release("v0.1.5", vec![asset("0.1.5")]),
        ]));

        let manifest = manifest_from_releases(&releases, &api_base()).unwrap();
        assert_eq!(manifest.latest.as_deref(), Some("0.2.0"));
        assert!(manifest.unstable.is_none());
        let update = select_update(
            &manifest,
            "0.1.0",
            "x86_64-unknown-linux-gnu",
            "tar.gz",
            UpdateChannel::Stable,
        )
        .unwrap();
        assert!(update.available);
        assert_eq!(
            update.asset_name.as_deref(),
            Some("ferocast-0.2.0-x86_64-unknown-linux-gnu.tar.gz")
        );
    }

    #[test]
    fn resolves_relative_download_urls_and_accepts_size_without_checksum() {
        let releases = releases_from(serde_json::Value::Array(vec![api_release(
            "v0.2.0",
            vec![api_asset(
                "ferocast-0.2.0-x86_64-unknown-linux-gnu.tar.gz",
                123,
            )],
        )]));
        let manifest = manifest_from_releases(&releases, &api_base()).unwrap();
        let update = select_update(
            &manifest,
            "0.1.0",
            "x86_64-unknown-linux-gnu",
            "tar.gz",
            UpdateChannel::Stable,
        )
        .unwrap();
        assert_eq!(
            update.asset_url.as_deref(),
            Some("https://api.github.com/download")
        );
        assert_eq!(update.expected_size, Some(123));
        assert!(update.expected_sha.is_none());
    }

    #[test]
    fn parses_the_github_releases_response() {
        let hex = "3f9a2c4e1b7d8a60f5c2e9b1d4a7f08e6c3b2d9a1f5e7c8b0d4a6e2f9c1b3d57";
        let sample = serde_json::json!([{
            "id": 123,
            "tag_name": "v1.2.3",
            "name": "Version 1.2.3",
            "draft": false,
            "prerelease": false,
            "created_at": "2026-11-20T09:00:00Z",
            "published_at": "2026-11-21T09:00:00Z",
            "body": "Release notes",
            "assets": [{
                "id": 456,
                "name": "ferocast-1.2.3-x86_64-unknown-linux-gnu.tar.gz",
                "size": 12345678,
                "content_type": "application/gzip",
                "browser_download_url":
                    "https://github.com/loopthread/ferocast/releases/download/v1.2.3/ferocast-1.2.3-x86_64-unknown-linux-gnu.tar.gz",
                "download_count": 2,
                "digest": format!("sha256:{hex}")
            }]
        }]);
        let releases = releases_from(sample);
        let manifest = manifest_from_releases(&releases, &api_base()).unwrap();
        assert_eq!(manifest.latest.as_deref(), Some("1.2.3"));
        assert_eq!(manifest.releases[0].assets[0].size, 12345678);
        let expected = format!("sha256:{hex}");
        assert_eq!(
            manifest.releases[0].assets[0].digest.as_deref(),
            Some(expected.as_str())
        );
    }

    #[test]
    fn parses_sha256_digests_strictly() {
        let hex = "3f9a2c4e1b7d8a60f5c2e9b1d4a7f08e6c3b2d9a1f5e7c8b0d4a6e2f9c1b3d57";
        assert_eq!(
            parse_sha256_digest(&format!("sha256:{hex}")).as_deref(),
            Some(hex)
        );
        assert_eq!(
            parse_sha256_digest(&format!("sha256:{}", hex.to_ascii_uppercase())).as_deref(),
            Some(hex)
        );
        assert!(parse_sha256_digest(hex).is_none());
        assert!(parse_sha256_digest(&format!("md5:{hex}")).is_none());
        assert!(parse_sha256_digest("sha256:abc").is_none());
        assert!(parse_sha256_digest(&format!("sha256:{}", "g".repeat(64))).is_none());
    }

    #[test]
    fn selects_the_published_digest_for_the_matching_asset() {
        let hex = "3f9a2c4e1b7d8a60f5c2e9b1d4a7f08e6c3b2d9a1f5e7c8b0d4a6e2f9c1b3d57";
        let releases = releases_from(serde_json::json!([{
            "tag_name": "v1.2.3",
            "draft": false,
            "prerelease": false,
            "published_at": "2026-11-21T09:00:00Z",
            "assets": [{
                "id": 456,
                "name": "ferocast-1.2.3-x86_64-unknown-linux-gnu.tar.gz",
                "size": 12345678,
                "digest": format!("sha256:{hex}"),
                "browser_download_url":
                    "https://github.com/loopthread/ferocast/releases/download/v1.2.3/ferocast-1.2.3-x86_64-unknown-linux-gnu.tar.gz"
            }]
        }]));
        let manifest = manifest_from_releases(&releases, &api_base()).unwrap();
        let update = select_update(
            &manifest,
            "1.0.0",
            "x86_64-unknown-linux-gnu",
            "tar.gz",
            UpdateChannel::Stable,
        )
        .unwrap();
        assert_eq!(update.expected_sha.as_deref(), Some(hex));
    }

    #[test]
    fn reports_when_no_published_releases_exist() {
        let releases = releases_from(serde_json::Value::Array(vec![]));
        let error = manifest_from_releases(&releases, &api_base()).unwrap_err();
        assert!(error.contains("no published"), "{error}");
    }

    #[tokio::test]
    async fn fetches_every_release_page_before_selecting() {
        let older: Vec<serde_json::Value> = (1..=RELEASE_PAGE_SIZE)
            .map(|n| api_release(&format!("v0.0.{n}"), vec![]))
            .collect();
        let newest = vec![api_release("v0.1.0", vec![])];
        let app = Router::new().route(
            "/releases",
            get(
                move |axum::extract::Query(query): axum::extract::Query<
                    std::collections::HashMap<String, String>,
                >| {
                    let older = older.clone();
                    let newest = newest.clone();
                    async move {
                        let page: u32 = query.get("page").and_then(|v| v.parse().ok()).unwrap_or(0);
                        let per_page: u32 = query
                            .get("per_page")
                            .and_then(|v| v.parse().ok())
                            .unwrap_or(0);
                        let releases = match (per_page == RELEASE_PAGE_SIZE, page) {
                            (false, _) => vec![],
                            (true, 1) => older,
                            (true, _) => newest,
                        };
                        axum::Json(serde_json::Value::Array(releases))
                    }
                },
            ),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });

        let base = Url::parse(&format!("http://{addr}/releases")).unwrap();
        let releases = fetch_releases(&reqwest::Client::new(), &base)
            .await
            .unwrap();
        assert_eq!(releases.len(), RELEASE_PAGE_SIZE as usize + 1);
        let manifest = manifest_from_releases(&releases, &base).unwrap();
        assert_eq!(manifest.latest.as_deref(), Some("0.1.0"));
        server.abort();
    }

    #[test]
    fn versions_the_moving_unstable_release_from_its_title() {
        let stamped = "0.2.0-unstable.20261209.abc1234";
        let mut release = api_release(
            "unstable",
            vec![api_asset(
                &format!("ferocast-{stamped}-x86_64-unknown-linux-gnu.tar.gz"),
                123,
            )],
        );
        release["name"] = serde_json::json!(format!("v{stamped}"));
        release["prerelease"] = serde_json::json!(true);
        let releases = releases_from(serde_json::Value::Array(vec![release]));

        let manifest = manifest_from_releases(&releases, &api_base()).unwrap();
        assert_eq!(manifest.unstable.as_deref(), Some(stamped));
        let update = select_update(
            &manifest,
            "0.2.0-unstable.20261208.zzz9999",
            "x86_64-unknown-linux-gnu",
            "tar.gz",
            UpdateChannel::Unstable,
        )
        .unwrap();
        assert!(update.available);
        assert_eq!(
            update.asset_name.as_deref(),
            Some(&format!("ferocast-{stamped}-x86_64-unknown-linux-gnu.tar.gz")[..])
        );
    }

    #[tokio::test]
    async fn reads_version_and_checksum_from_manifest_json() {
        let target = target_triple().unwrap();
        let ext = archive_ext();
        let version = "9.9.9";
        let name = format!("ferocast-{version}-{target}.{ext}");
        let sha = "ab".repeat(32);
        let api = serde_json::Value::Array(vec![api_release(
            &format!("v{version}"),
            vec![
                api_asset_with_url(&name, 123, "/download/binary"),
                api_asset_with_url(MANIFEST_ASSET, 10, "/download/manifest.json"),
            ],
        )])
        .to_string();
        let manifest = serde_json::json!({
            "schemaVersion": 1,
            "app": "ferocast",
            "version": version,
            "channel": "stable",
            "tag": format!("v{version}"),
            "commit": "0123456789abcdef0123456789abcdef01234567",
            "publishedAt": "2026-12-09T12:00:00Z",
            "assets": [{"name": name, "sha256": sha, "size": 123}],
        })
        .to_string();
        let app = Router::new()
            .route(
                "/releases",
                get(move || {
                    let body = api.clone();
                    async move { body }
                }),
            )
            .route(
                "/download/manifest.json",
                get(move || {
                    let body = manifest.clone();
                    async move { body }
                }),
            )
            .route("/download/binary", get(|| async { "binary" }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });

        let endpoint = format!("http://{addr}/releases");
        let update = check(&endpoint, None, Some(UpdateChannel::Stable))
            .await
            .unwrap();
        assert!(update.available);
        assert_eq!(update.latest, version);
        assert_eq!(update.expected_sha.as_deref(), Some(sha.as_str()));
        assert_eq!(update.expected_size, Some(123));
        server.abort();
    }

    #[tokio::test]
    async fn checks_against_local_manifest() {
        let (endpoint, server) = test_server().await;
        let update = check(&endpoint, None, None).await.unwrap();
        assert!(update.available);
        assert_eq!(update.latest, newer_version());
        assert!(update.asset_name.unwrap().contains(&newer_version()));
        server.abort();
    }

    #[cfg(not(windows))]
    #[tokio::test]
    async fn downloads_verifies_and_installs_from_local_server() {
        let (endpoint, server) = test_server().await;
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("ferocast");
        fs::write(&exe, b"old binary").unwrap();
        run_with_exe(&exe, &endpoint, None, None).await.unwrap();
        assert_eq!(fs::read(&exe).unwrap(), b"new binary");
        assert_eq!(fs::read(exe.with_extension("bak")).unwrap(), b"old binary");
        server.abort();
    }

    #[cfg(not(windows))]
    #[tokio::test]
    async fn update_snapshots_the_database_before_replacing_the_binary() {
        let (endpoint, server) = test_server().await;
        let dir = tempfile::tempdir().unwrap();
        let data_dir = dir.path().join("data");
        std::fs::create_dir_all(&data_dir).unwrap();
        let db = data_dir.join("ferocast.db");
        {
            let storage = crate::storage::Storage::new(&db).await.unwrap();
            storage
                .set_setting("marker", "before-update")
                .await
                .unwrap();
        }
        let exe = dir.path().join("ferocast");
        fs::write(&exe, b"old binary").unwrap();

        run_with_exe(&exe, &endpoint, Some(data_dir.clone()), None)
            .await
            .unwrap();

        let snapshot = data_dir.join(crate::backup::PRE_UPDATE_BACKUP_FILE);
        let conn = rusqlite::Connection::open(&snapshot).unwrap();
        let marker: String = conn
            .query_row("SELECT value FROM settings WHERE key = 'marker'", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(marker, "before-update");
        server.abort();
    }

    #[tokio::test]
    async fn update_check_does_not_create_a_database() {
        let dir = tempfile::tempdir().unwrap();
        let _ = build_client(Some(dir.path().to_path_buf())).await;
        assert!(!dir.path().join("ferocast.db").exists());
    }
}
