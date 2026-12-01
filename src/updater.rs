use std::cmp::Ordering;
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::Duration;

use flate2::read::GzDecoder;
use reqwest::Url;
use semver::Version;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use tar::Archive;

/// Updates are small today, but cap downloads so a bad manifest or compromised
/// update server cannot make the process allocate an unbounded amount of memory.
const MAX_UPDATE_BYTES: u64 = 256 * 1024 * 1024;
const MAX_BINARY_BYTES: u64 = 256 * 1024 * 1024;
/// Release pages include release notes, so they are much larger than a bare manifest.
const MAX_API_RESPONSE_BYTES: u64 = 8 * 1024 * 1024;
const REPOSITORY_OWNER: &str = "loopthread";
const REPOSITORY_NAME: &str = "ferocast";
const RELEASE_PAGE_SIZE: usize = 100;
const MAX_RELEASE_PAGES: usize = 20;

type ComparableVersion = Version;

#[derive(Debug)]
pub struct UpdateCheck {
    pub current: String,
    pub latest: String,
    pub available: bool,
    pub asset_name: Option<String>,
    pub asset_url: Option<String>,
    pub expected_sha: Option<String>,
    pub expected_size: Option<u64>,
    /// The release API reports that its cached repository data may be out of date.
    pub stale: bool,
}

/// Response from `GET /v1/public/releases`.
#[derive(Deserialize)]
struct ApiResponse {
    repositories: Vec<ApiRepository>,
}

#[derive(Deserialize)]
struct ApiRepository {
    owner: String,
    repo: String,
    exposure: String,
    #[serde(default)]
    stale: bool,
    #[serde(default)]
    releases: Vec<ApiRelease>,
}

#[derive(Deserialize)]
struct ApiRelease {
    tag_name: String,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    published_at: Option<String>,
    #[serde(default)]
    assets: Vec<ApiAsset>,
}

#[derive(Deserialize)]
struct ApiAsset {
    name: String,
    download_url: String,
    size: u64,
    /// GitHub asset digest in the form `sha256:<hex>`, or null. Verified when present.
    #[serde(default)]
    digest: Option<String>,
}

/// Normalized release list used for version and asset selection.
#[derive(Debug, Deserialize)]
struct Manifest {
    latest: String,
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

pub async fn check(update_url: &str, data_dir: Option<PathBuf>) -> Result<UpdateCheck, String> {
    let client = build_client(data_dir).await;
    check_with_client(update_url, &client).await
}

/// Checks for an update using a caller-supplied client. The web UI passes a
/// client built from the current proxy settings.
pub async fn check_with_client(
    update_url: &str,
    client: &reqwest::Client,
) -> Result<UpdateCheck, String> {
    let target = target_triple().ok_or_else(|| {
        format!(
            "unsupported platform: {}-{}",
            std::env::consts::OS,
            std::env::consts::ARCH
        )
    })?;
    let base = Url::parse(update_url).map_err(|e| format!("invalid update URL: {e}"))?;
    let repository = fetch_repository(client, &base).await?;
    let manifest = manifest_from_repository(&repository, &base)?;
    let mut update = select_update(&manifest, env!("CARGO_PKG_VERSION"), target, archive_ext())?;
    update.stale = repository.stale;
    Ok(update)
}

/// Fetches every release page for the Ferocast repository. Pages are requested
/// until a short page marks the end of that repository's releases.
async fn fetch_repository(client: &reqwest::Client, base: &Url) -> Result<ApiRepository, String> {
    if !matches!(base.scheme(), "http" | "https") {
        return Err("update URL must use http or https".into());
    }
    let mut releases = Vec::new();
    let mut stale = false;
    for page in 0..MAX_RELEASE_PAGES {
        let mut url = base.clone();
        url.query_pairs_mut()
            .clear()
            .append_pair("limit", &RELEASE_PAGE_SIZE.to_string())
            .append_pair("offset", &(page * RELEASE_PAGE_SIZE).to_string());
        let resp = client
            .get(url)
            .send()
            .await
            .map_err(|e| format!("request failed: {}", e.without_url()))?;
        let bytes = read_limited(resp, MAX_API_RESPONSE_BYTES, "release API response").await?;
        let api: ApiResponse = serde_json::from_slice(&bytes)
            .map_err(|e| format!("invalid release API response: {e}"))?;
        let repository = api
            .repositories
            .into_iter()
            .find(|r| {
                r.owner == REPOSITORY_OWNER && r.repo == REPOSITORY_NAME && r.exposure == "public"
            })
            .ok_or_else(|| {
                format!("{REPOSITORY_OWNER}/{REPOSITORY_NAME} is not in the release API response")
            })?;
        stale |= repository.stale;
        let count = repository.releases.len();
        releases.extend(repository.releases);
        if count < RELEASE_PAGE_SIZE {
            return Ok(ApiRepository {
                owner: REPOSITORY_OWNER.into(),
                repo: REPOSITORY_NAME.into(),
                exposure: "public".into(),
                stale,
                releases,
            });
        }
    }
    Err(format!(
        "more than {MAX_RELEASE_PAGES} release pages; refusing to continue"
    ))
}

/// Keeps published, stable releases whose tags are Ferocast versions. Relative
/// download links are resolved against the API so the download step is unchanged.
fn manifest_from_repository(repository: &ApiRepository, base: &Url) -> Result<Manifest, String> {
    let mut releases = Vec::new();
    let mut latest: Option<(ComparableVersion, String)> = None;
    for release in &repository.releases {
        if release.prerelease || release.published_at.is_none() {
            continue;
        }
        let version = release
            .tag_name
            .strip_prefix('v')
            .unwrap_or(&release.tag_name);
        let Ok(parsed) = ComparableVersion::parse(version) else {
            continue;
        };
        let assets = release
            .assets
            .iter()
            .map(|asset| {
                let url = base.join(&asset.download_url).map_err(|e| {
                    format!("asset {} has an invalid download URL: {e}", asset.name)
                })?;
                Ok(Asset {
                    name: asset.name.clone(),
                    url: url.to_string(),
                    digest: asset.digest.clone(),
                    size: asset.size,
                })
            })
            .collect::<Result<Vec<_>, String>>()?;
        if latest
            .as_ref()
            .is_none_or(|(best, _)| parsed.cmp_precedence(best) == Ordering::Greater)
        {
            latest = Some((parsed, version.to_string()));
        }
        releases.push(Release {
            version: version.to_string(),
            assets,
        });
    }
    let (_, latest) = latest.ok_or_else(|| {
        format!("no published releases are available for {REPOSITORY_OWNER}/{REPOSITORY_NAME}")
    })?;
    Ok(Manifest { latest, releases })
}

fn select_update(
    manifest: &Manifest,
    current: &str,
    target: &str,
    ext: &str,
) -> Result<UpdateCheck, String> {
    let latest_ver = ComparableVersion::parse(&manifest.latest)
        .map_err(|error| format!("bad version: {error}"))?;
    let current_ver = ComparableVersion::parse(current)
        .map_err(|error| format!("bad current version: {error}"))?;
    let available = latest_ver.cmp_precedence(&current_ver) == Ordering::Greater;
    let mut result = UpdateCheck {
        current: current.to_string(),
        latest: manifest.latest.clone(),
        available,
        asset_name: None,
        asset_url: None,
        expected_sha: None,
        expected_size: None,
        stale: false,
    };
    if !available {
        return Ok(result);
    }

    let canonical_name = format!("ferocast-{}-{}.{}", manifest.latest, target, ext);
    let normalized_name = format!(
        "ferocast-{}-{}.{}",
        manifest.latest.replace('+', "-"),
        target,
        ext
    );
    let release = manifest
        .releases
        .iter()
        .find(|r| r.version == manifest.latest)
        .ok_or_else(|| format!("manifest has no release entry for {}", manifest.latest))?;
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

pub async fn run(update_url: &str, data_dir: Option<PathBuf>) -> Result<(), String> {
    let exe =
        std::env::current_exe().map_err(|e| format!("cannot locate current executable: {e}"))?;
    run_with_exe(&exe, update_url, data_dir).await
}

async fn run_with_exe(
    exe: &Path,
    update_url: &str,
    data_dir: Option<PathBuf>,
) -> Result<(), String> {
    println!("ferocast self-update");
    let info = check(update_url, data_dir.clone()).await?;

    println!(
        "platform: {} ({})",
        std::env::consts::OS,
        target_triple().unwrap_or("?")
    );
    println!("current version: {}", info.current);

    if !info.available {
        println!("Already up to date ({}).", info.current);
        return Ok(());
    }

    println!("update available: {} -> {}", info.current, info.latest);
    if info.stale {
        println!("warning: the release API reports stale data; a newer release may exist");
    }

    let asset_name = info
        .asset_name
        .ok_or("no matching asset for this platform")?;
    let asset_url = info.asset_url.ok_or("asset has no url")?;
    let client = build_client(data_dir).await;

    println!("downloading {asset_name}");
    let resp = client
        .get(&asset_url)
        .send()
        .await
        .map_err(|e| format!("download failed: {}", e.without_url()))?;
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
        None => println!(
            "warning: the release API published no checksum; verified the download size only"
        ),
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
    if !resp.status().is_success() {
        return Err(format!("server returned {}", resp.status()));
    }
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

// Unix installs replace the binary directly; Windows uses the delayed helper.
#[cfg(any(unix, test))]
fn replace_files(exe: &Path, staged: &Path) -> Result<(), String> {
    let backup = exe.with_extension("bak");
    if backup.exists() {
        fs::remove_file(&backup).map_err(|e| format!("cannot remove old backup: {e}"))?;
    }
    fs::rename(exe, &backup).map_err(|e| format!("cannot back up current binary: {e}"))?;
    if let Err(e) = fs::rename(staged, exe) {
        // Put the original binary back if installing the staged file failed.
        fs::rename(&backup, exe).map_err(|restore| {
            format!("cannot replace binary: {e}; cannot restore backup: {restore}")
        })?;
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
                if Path::new(file.name()).file_name().and_then(|n| n.to_str()) == Some(bin_name)
                    && file.is_file()
                    && !file.is_symlink()
                {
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

async fn build_client(data_dir: Option<PathBuf>) -> reqwest::Client {
    if let Some(dd) = data_dir {
        let db = dd.join("ferocast.db");
        // Checking for an update must not create or migrate a database as a side
        // effect when the server has never been started.
        if db.exists()
            && let Ok(storage) = crate::storage::Storage::new(&db).await
            && let Some(raw) = storage.get_setting("settings").await
            && let Ok(settings) = serde_json::from_str::<crate::models::AppSettings>(&raw)
        {
            return crate::http::client_with_timeout(&settings.proxy, Duration::from_secs(120));
        }
    }
    reqwest::Client::builder()
        .timeout(Duration::from_secs(120))
        .connect_timeout(Duration::from_secs(15))
        .build()
        .unwrap_or_else(|_| reqwest::Client::new())
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{Router, routing::get};
    use flate2::{Compression, write::GzEncoder};
    use std::io::{Cursor, Write};
    use tar::{Builder, EntryType};

    fn test_manifest(latest: &str, target: &str, ext: &str, sha: &str, size: u64) -> Manifest {
        let name = format!("ferocast-{latest}-{target}.{ext}");
        serde_json::from_value(serde_json::json!({
            "latest": latest,
            "releases": [{
                "version": latest,
                "assets": [{
                    "name": name,
                    "url": "https://example.invalid/update",
                    "digest": format!("sha256:{sha}"),
                    "size": size,
                }]
            }]
        }))
        .unwrap()
    }

    #[test]
    fn legacy_semver_build_metadata_does_not_affect_precedence() {
        let manifest = Manifest {
            latest: "1.2.3+10".into(),
            releases: vec![],
        };
        let update =
            select_update(&manifest, "1.2.3+2", "x86_64-unknown-linux-gnu", "tar.gz").unwrap();
        assert!(!update.available);

        let manifest = test_manifest(
            "1.2.4+2",
            "x86_64-unknown-linux-gnu",
            "tar.gz",
            &"ab".repeat(32),
            123,
        );
        let update =
            select_update(&manifest, "1.2.3+10", "x86_64-unknown-linux-gnu", "tar.gz").unwrap();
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
        let update =
            select_update(&manifest, "0.1.0", "x86_64-unknown-linux-gnu", "tar.gz").unwrap();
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
            latest: "0.1.0".into(),
            releases: vec![],
        };
        let update =
            select_update(&manifest, "0.1.1", "x86_64-unknown-linux-gnu", "tar.gz").unwrap();
        assert!(!update.available);
        assert!(update.asset_name.is_none());
    }

    #[test]
    fn rejects_missing_platform_asset() {
        let manifest = test_manifest("0.1.1", "other-target", "tar.gz", &"ab".repeat(32), 123);
        let err =
            select_update(&manifest, "0.1.0", "x86_64-unknown-linux-gnu", "tar.gz").unwrap_err();
        assert!(err.contains("no matching asset"));
    }

    #[test]
    fn rejects_bad_checksum_and_oversized_asset() {
        let bad_sha = test_manifest("0.1.1", "target", "tar.gz", "not-a-checksum", 123);
        assert!(
            select_update(&bad_sha, "0.1.0", "target", "tar.gz")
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
            select_update(&too_big, "0.1.0", "target", "tar.gz")
                .unwrap_err()
                .contains("outside the allowed range")
        );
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
        let options: zip::write::FileOptions<'_, ()> = Default::default();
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

    const DOWNLOAD_PATH: &str = "/v1/public/releases/loopthread/ferocast/assets/456/download";

    fn api_asset(name: &str, size: usize) -> serde_json::Value {
        serde_json::json!({
            "id": 456,
            "name": name,
            "size": size,
            "content_type": "application/gzip",
            "download_url": DOWNLOAD_PATH,
            "download_count": 0,
        })
    }

    fn api_release(tag: &str, assets: Vec<serde_json::Value>) -> serde_json::Value {
        serde_json::json!({
            "id": 1,
            "tag_name": tag,
            "name": tag,
            "prerelease": false,
            "created_at": "2026-11-20T09:00:00Z",
            "published_at": "2026-11-21T09:00:00Z",
            "body": "",
            "author": {"login": "maintainer"},
            "download_count": 0,
            "assets": assets,
        })
    }

    fn api_repository(releases: Vec<serde_json::Value>) -> serde_json::Value {
        serde_json::json!({
            "repositories": [{
                "owner": "loopthread",
                "repo": "ferocast",
                "exposure": "public",
                "description": "test",
                "refreshed_at": "2026-11-26T00:00:00Z",
                "stale": false,
                "releases": releases,
            }]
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
                    zip::write::FileOptions::<'_, ()>::default(),
                )
                .unwrap();
            archive.write_all(binary).unwrap();
            (archive.finish().unwrap().into_inner(), "zip")
        } else {
            (tar_gz(&[("stage/ferocast", binary)]), "tar.gz")
        };
        let target = target_triple().unwrap();
        let latest = "0.2.0";
        let name = format!("ferocast-{latest}-{target}.{ext}");
        let api = api_repository(vec![api_release(
            &format!("v{latest}"),
            vec![api_asset(&name, archive.len())],
        )])
        .to_string();
        let app = Router::new()
            .route(
                "/v1/public/releases",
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
        (format!("http://{addr}/v1/public/releases"), server)
    }

    fn repository_from(value: serde_json::Value) -> ApiRepository {
        let mut api: ApiResponse = serde_json::from_value(value).unwrap();
        api.repositories.remove(0)
    }

    fn api_base() -> Url {
        Url::parse("https://releases.loopthread.dev/v1/public/releases").unwrap()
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
        let mut unpublished = api_release("v9.0.0", vec![asset("9.0.0")]);
        unpublished["published_at"] = serde_json::Value::Null;
        let repository = repository_from(api_repository(vec![
            api_release("v0.2.0", vec![asset("0.2.0")]),
            prerelease,
            unpublished,
            api_release("v0.1.5", vec![asset("0.1.5")]),
        ]));

        let manifest = manifest_from_repository(&repository, &api_base()).unwrap();
        assert_eq!(manifest.latest, "0.2.0");
        let update =
            select_update(&manifest, "0.1.0", "x86_64-unknown-linux-gnu", "tar.gz").unwrap();
        assert!(update.available);
        assert_eq!(
            update.asset_name.as_deref(),
            Some("ferocast-0.2.0-x86_64-unknown-linux-gnu.tar.gz")
        );
    }

    #[test]
    fn resolves_relative_download_urls_and_accepts_size_without_checksum() {
        let repository = repository_from(api_repository(vec![api_release(
            "v0.2.0",
            vec![api_asset(
                "ferocast-0.2.0-x86_64-unknown-linux-gnu.tar.gz",
                123,
            )],
        )]));
        let manifest = manifest_from_repository(&repository, &api_base()).unwrap();
        let update =
            select_update(&manifest, "0.1.0", "x86_64-unknown-linux-gnu", "tar.gz").unwrap();
        assert_eq!(
            update.asset_url.as_deref(),
            Some(
                "https://releases.loopthread.dev/v1/public/releases/loopthread/ferocast/assets/456/download"
            )
        );
        assert_eq!(update.expected_size, Some(123));
        assert!(update.expected_sha.is_none());
    }

    #[test]
    fn parses_the_documented_release_api_schema() {
        let sample = serde_json::json!({
            "repositories": [{
                "owner": "loopthread",
                "repo": "ferocast",
                "exposure": "public",
                "description": "Desktop tools and installers",
                "refreshed_at": "2026-11-24T12:00:00Z",
                "stale": false,
                "releases": [{
                    "id": 123,
                    "tag_name": "v1.2.3",
                    "name": "Version 1.2.3",
                    "prerelease": false,
                    "created_at": "2026-11-20T09:00:00Z",
                    "published_at": "2026-11-21T09:00:00Z",
                    "body": "Release notes",
                    "author": {"login": "maintainer"},
                    "download_count": 2,
                    "assets": [{
                        "id": 456,
                        "name": "ferocast-1.2.3-x86_64-unknown-linux-gnu.tar.gz",
                        "size": 12345678,
                        "content_type": "application/gzip",
                        "download_url": "/v1/public/releases/loopthread/ferocast/assets/456/download",
                        "download_count": 2
                    }]
                }]
            }]
        });
        let repository = repository_from(sample);
        let manifest = manifest_from_repository(&repository, &api_base()).unwrap();
        assert_eq!(manifest.latest, "1.2.3");
        assert_eq!(manifest.releases[0].assets[0].size, 12345678);
        assert!(manifest.releases[0].assets[0].digest.is_none());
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
        let repository = repository_from(serde_json::json!({
            "repositories": [{
                "owner": "loopthread",
                "repo": "ferocast",
                "exposure": "public",
                "releases": [{
                    "tag_name": "v1.2.3",
                    "prerelease": false,
                    "published_at": "2026-11-21T09:00:00Z",
                    "assets": [{
                        "id": 456,
                        "name": "ferocast-1.2.3-x86_64-unknown-linux-gnu.tar.gz",
                        "size": 12345678,
                        "digest": format!("sha256:{hex}"),
                        "download_url": "/v1/public/releases/loopthread/ferocast/assets/456/download"
                    }]
                }]
            }]
        }));
        let manifest = manifest_from_repository(&repository, &api_base()).unwrap();
        let update =
            select_update(&manifest, "1.0.0", "x86_64-unknown-linux-gnu", "tar.gz").unwrap();
        assert_eq!(update.expected_sha.as_deref(), Some(hex));
    }

    #[test]
    fn reports_when_no_published_releases_exist() {
        let repository = repository_from(api_repository(vec![]));
        let error = manifest_from_repository(&repository, &api_base()).unwrap_err();
        assert!(error.contains("no published releases"), "{error}");
    }

    #[tokio::test]
    async fn fetches_every_release_page_before_selecting() {
        let older: Vec<serde_json::Value> = (1..=RELEASE_PAGE_SIZE)
            .map(|n| api_release(&format!("v0.0.{n}"), vec![]))
            .collect();
        let newest = vec![api_release("v0.1.0", vec![])];
        let app = Router::new().route(
            "/v1/public/releases",
            get(
                move |axum::extract::Query(query): axum::extract::Query<
                    std::collections::HashMap<String, String>,
                >| {
                    let older = older.clone();
                    let newest = newest.clone();
                    async move {
                        let offset: usize = query
                            .get("offset")
                            .and_then(|v| v.parse().ok())
                            .unwrap_or(0);
                        let limit: usize =
                            query.get("limit").and_then(|v| v.parse().ok()).unwrap_or(0);
                        let releases = match (limit == RELEASE_PAGE_SIZE, offset) {
                            (false, _) => vec![],
                            (true, 0) => older,
                            (true, _) => newest,
                        };
                        axum::Json(api_repository(releases))
                    }
                },
            ),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });

        let base = Url::parse(&format!("http://{addr}/v1/public/releases")).unwrap();
        let repository = fetch_repository(&reqwest::Client::new(), &base)
            .await
            .unwrap();
        assert_eq!(repository.releases.len(), RELEASE_PAGE_SIZE + 1);
        let manifest = manifest_from_repository(&repository, &base).unwrap();
        assert_eq!(manifest.latest, "0.1.0");
        server.abort();
    }

    #[tokio::test]
    async fn checks_against_local_manifest() {
        let (endpoint, server) = test_server().await;
        let update = check(&endpoint, None).await.unwrap();
        assert!(update.available);
        assert_eq!(update.latest, "0.2.0");
        assert!(update.asset_name.unwrap().contains("0.2.0"));
        server.abort();
    }

    #[cfg(not(windows))]
    #[tokio::test]
    async fn downloads_verifies_and_installs_from_local_server() {
        let (endpoint, server) = test_server().await;
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("ferocast");
        fs::write(&exe, b"old binary").unwrap();
        run_with_exe(&exe, &endpoint, None).await.unwrap();
        assert_eq!(fs::read(&exe).unwrap(), b"new binary");
        assert_eq!(fs::read(exe.with_extension("bak")).unwrap(), b"old binary");
        server.abort();
    }

    #[tokio::test]
    async fn update_check_does_not_create_a_database() {
        let dir = tempfile::tempdir().unwrap();
        let _ = build_client(Some(dir.path().to_path_buf())).await;
        assert!(!dir.path().join("ferocast.db").exists());
    }
}
