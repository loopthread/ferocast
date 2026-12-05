use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

#[derive(ToSchema, Debug, Clone, Serialize, Deserialize)]
pub struct FileInfo {
    pub id: usize,
    pub path: String,
    pub length: u64,
    /// Bytes of this file present locally.
    #[serde(default)]
    pub downloaded: u64,
}

#[derive(ToSchema, Debug, Clone, Serialize, Deserialize)]
pub struct TorrentInfo {
    pub hash: String,
    pub title: String,
    pub category: String,
    pub poster: String,
    pub data: String,
    pub size: u64,
    pub downloaded: u64,
    pub finished: bool,
    pub files: Vec<FileInfo>,
    #[serde(default)]
    pub owner: Option<String>,
    #[serde(default)]
    pub peers: u32,
    #[serde(default)]
    pub seeds: u32,
    #[serde(default)]
    pub download_speed_mbps: f64,
    #[serde(default)]
    pub upload_speed_mbps: f64,
    #[serde(default)]
    pub state: String,
    /// Unix timestamp when the torrent was first added.
    #[serde(default)]
    pub saved_at: i64,
}

#[derive(ToSchema, Debug, Clone, Serialize, Deserialize)]
pub struct TorrentStats {
    pub hash: String,
    pub state: String,
    pub peers: u32,
    pub seeds: u32,
    pub download_speed_mbps: f64,
    pub upload_speed_mbps: f64,
    pub downloaded: u64,
    pub total: u64,
    pub progress: f64,
    pub finished: bool,
    #[serde(default)]
    pub error: Option<String>,
}

#[derive(ToSchema, Debug, Deserialize)]
pub struct AddTorrentRequest {
    pub link: String,
    pub title: Option<String>,
    pub category: Option<String>,
    pub poster: Option<String>,
    pub data: Option<String>,
    #[serde(default)]
    pub owner: Option<String>,
    /// Internal policy flag. Clients cannot enable tracker traffic; only admins
    /// may add torrents that are allowed to contact embedded trackers.
    #[serde(skip)]
    pub allow_trackers: bool,
}

#[derive(ToSchema, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateTorrentRequest {
    pub title: Option<String>,
    pub category: Option<String>,
    pub poster: Option<String>,
    pub data: Option<String>,
}

#[derive(ToSchema, Debug, Clone, Serialize, Deserialize, Default)]
pub struct ViewedEntry {
    pub hash: String,
    pub file_index: usize,
    pub time_code: f64,
    /// File duration in seconds, when the player reported it.
    #[serde(default)]
    pub duration: f64,
    /// Explicitly marked as finished, independent of the saved position.
    #[serde(default)]
    pub watched: bool,
}

#[derive(ToSchema, Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct MediaItem {
    pub id: String,
    pub user_id: String,
    pub tmdb_id: i64,
    pub media_type: String,
    pub title: String,
    pub overview: String,
    pub poster: String,
    pub backdrop: String,
    pub year: String,
    pub rating: f64,
    pub tags: String,
    /// Unix timestamp when the item was added to the library.
    #[serde(default)]
    pub created_at: i64,
    pub linked_torrents: Vec<TorrentInfo>,
}

#[derive(ToSchema, Debug, Clone, Serialize, Deserialize)]
pub struct CastMember {
    pub name: String,
    pub character: String,
    pub profile: String,
}

#[derive(ToSchema, Debug, Clone, Serialize, Deserialize)]
pub struct MediaDetails {
    pub id: i64,
    pub media_type: String,
    pub title: String,
    pub overview: String,
    pub poster: String,
    pub backdrop: String,
    pub year: String,
    pub rating: f64,
    pub runtime: i64,
    pub genres: Vec<String>,
    pub cast: Vec<CastMember>,
    pub trailer_key: String,
}

#[derive(ToSchema, Debug, Clone, Serialize, Deserialize)]
pub struct MediaSearchResult {
    pub id: i64,
    pub title: String,
    pub overview: String,
    pub poster: String,
    pub backdrop: String,
    pub year: String,
    pub rating: f64,
    pub media_type: String,
}

#[derive(ToSchema, Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct LinkTorrentRequest {
    pub link: String,
    pub title: Option<String>,
    pub category: Option<String>,
}

/// Default time TMDB responses are kept, in hours (one week).
pub const DEFAULT_TMDB_CACHE_HOURS: u64 = 168;
/// Longest allowed TMDB cache lifetime, in hours (one year).
pub const MAX_TMDB_CACHE_HOURS: u64 = 8760;
/// Upper bound for the per-stream read-ahead buffer. Values are multiplied by
/// 1024 twice, so an unbounded setting is an easy way to exhaust memory.
pub const MAX_READ_AHEAD_MB: i64 = 1024;

fn validate_http_url(label: &str, value: &str) -> Result<(), String> {
    validate_url(label, value, &["http", "https"])
}

/// Accepts HTTPS everywhere, plus HTTP for loopback hosts. Local proxies and
/// tests never leave the machine, but API keys must not cross the network in
/// plaintext.
fn validate_https_url(label: &str, value: &str) -> Result<(), String> {
    let value = value.trim();
    if value.is_empty() {
        return Ok(());
    }
    let parsed = parse_url(label, value)?;
    if parsed.scheme() == "https" || (parsed.scheme() == "http" && is_loopback_host(&parsed)) {
        return Ok(());
    }
    Err(format!("{label} must use https"))
}

fn validate_url(label: &str, value: &str, schemes: &[&str]) -> Result<(), String> {
    let value = value.trim();
    if value.is_empty() {
        return Ok(());
    }
    let parsed = parse_url(label, value)?;
    if !schemes.contains(&parsed.scheme()) {
        return Err(format!("{label} must use {}", schemes.join(" or ")));
    }
    Ok(())
}

fn parse_url(label: &str, value: &str) -> Result<url::Url, String> {
    let parsed = url::Url::parse(value).map_err(|e| format!("{label} is not a valid URL: {e}"))?;
    if parsed.host_str().is_none() {
        return Err(format!("{label} must include a host"));
    }
    Ok(parsed)
}

pub(crate) fn is_loopback_host(url: &url::Url) -> bool {
    match url.host() {
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        Some(url::Host::Domain(name)) => name.eq_ignore_ascii_case("localhost"),
        None => false,
    }
}

fn validate_proxy_url(value: &str) -> Result<(), String> {
    let value = value.trim();
    if value.is_empty() {
        return Ok(());
    }
    let parsed = url::Url::parse(value).map_err(|e| format!("proxy URL is not valid: {e}"))?;
    if !matches!(
        parsed.scheme(),
        "http" | "https" | "socks4" | "socks4a" | "socks5" | "socks5h"
    ) {
        return Err("proxy URL must use http, https, socks4, socks4a, socks5, or socks5h".into());
    }
    if parsed.host_str().is_none() {
        return Err("proxy URL must include a host".into());
    }
    Ok(())
}

#[derive(ToSchema, Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct TMDBConfig {
    pub api_key: String,
    pub api_url: String,
    pub image_url: String,
    /// How long TMDB responses are kept in the database, in hours. 0 turns caching off.
    pub cache_hours: u64,
}

impl Default for TMDBConfig {
    fn default() -> Self {
        Self {
            api_key: String::new(),
            api_url: String::new(),
            image_url: String::new(),
            cache_hours: DEFAULT_TMDB_CACHE_HOURS,
        }
    }
}

#[derive(ToSchema, Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct TorznabConfig {
    pub host: String,
    pub key: String,
    pub name: String,
    pub categories: String,
    pub cat_type: String,
}

#[derive(ToSchema, Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct AppSettings {
    pub allow_signup: bool,
    pub proxy: ProxySettings,
    pub https: HttpsSettings,
    pub cache: CacheSettings,
    pub torznab_urls: Vec<TorznabConfig>,
    pub tmdb: TMDBConfig,
}

impl AppSettings {
    pub fn validate(&self) -> Result<(), String> {
        if self.proxy.mode != "peers" && self.proxy.mode != "all" {
            return Err("proxy mode must be \"peers\" or \"all\"".into());
        }
        if self.https.enabled {
            if self.https.port == 0 {
                return Err("HTTPS port must be between 1 and 65535".into());
            }
            if self.https.cert_path.trim().is_empty() != self.https.key_path.trim().is_empty() {
                return Err("set both certificate and key paths, or neither".into());
            }
        }
        if self.cache.size_mb < 0 {
            return Err("cache limit cannot be negative".into());
        }
        if self.cache.read_ahead_mb < 0 {
            return Err("read-ahead buffer cannot be negative".into());
        }
        if self.cache.read_ahead_mb > MAX_READ_AHEAD_MB {
            return Err(format!(
                "read-ahead buffer can be at most {MAX_READ_AHEAD_MB} MB"
            ));
        }
        if self.tmdb.cache_hours > MAX_TMDB_CACHE_HOURS {
            return Err(format!(
                "TMDB cache can be at most {MAX_TMDB_CACHE_HOURS} hours"
            ));
        }
        validate_proxy_url(&self.proxy.url)?;
        // The API key is sent as a query parameter, so never allow a plaintext
        // endpoint. Image URLs carry no credentials and may use http.
        validate_https_url("TMDB API URL", &self.tmdb.api_url)?;
        validate_http_url("TMDB image URL", &self.tmdb.image_url)?;
        for (index, indexer) in self.torznab_urls.iter().enumerate() {
            validate_http_url(&format!("Torznab indexer {} URL", index + 1), &indexer.host)?;
        }
        if self.https.enabled {
            for (label, path) in [
                ("HTTPS certificate path", &self.https.cert_path),
                ("HTTPS key path", &self.https.key_path),
            ] {
                if !path.trim().is_empty() && !std::path::Path::new(path.trim()).is_file() {
                    return Err(format!("{label} does not point to a readable file"));
                }
            }
        }
        Ok(())
    }

    /// Repairs settings that would prevent the process from starting. This is
    /// used only for values loaded from disk; newly saved settings are rejected
    /// by `validate` instead of being silently repaired.
    pub fn repair_for_startup(&mut self) {
        if validate_proxy_url(&self.proxy.url).is_err()
            || (self.proxy.mode != "peers" && self.proxy.mode != "all")
        {
            tracing::warn!("ignoring invalid saved proxy settings");
            self.proxy = ProxySettings::default();
        }
        if self.https.enabled {
            let pair_ok =
                self.https.cert_path.trim().is_empty() == self.https.key_path.trim().is_empty();
            let paths_ok = self.https.cert_path.trim().is_empty()
                || (std::path::Path::new(self.https.cert_path.trim()).is_file()
                    && std::path::Path::new(self.https.key_path.trim()).is_file());
            if self.https.port == 0 || !pair_ok || !paths_ok {
                tracing::warn!("ignoring invalid saved HTTPS settings");
                self.https = HttpsSettings::default();
            }
        }
        self.cache.read_ahead_mb = self.cache.read_ahead_mb.clamp(0, MAX_READ_AHEAD_MB);
        self.cache.size_mb = self.cache.size_mb.max(0);
        self.tmdb.cache_hours = self.tmdb.cache_hours.min(MAX_TMDB_CACHE_HOURS);
        if validate_https_url("TMDB API URL", &self.tmdb.api_url).is_err() {
            tracing::warn!("ignoring non-HTTPS saved TMDB API URL");
            self.tmdb.api_url.clear();
        }
    }
}

#[derive(ToSchema, Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ProxySettings {
    pub url: String,
    /// "peers": torrent peer connections only. "all": torrents and TMDB/Torznab requests.
    pub mode: String,
}

impl Default for ProxySettings {
    fn default() -> Self {
        Self {
            url: String::new(),
            mode: "peers".into(),
        }
    }
}

#[derive(ToSchema, Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct HttpsSettings {
    pub enabled: bool,
    pub port: u16,
    /// Empty paths generate a self-signed certificate under data-dir/tls.
    pub cert_path: String,
    pub key_path: String,
    pub redirect_http: bool,
    /// When redirecting, keep streaming and playlist paths on HTTP.
    pub keep_media_http: bool,
}

impl Default for HttpsSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            port: 8091,
            cert_path: String::new(),
            key_path: String::new(),
            redirect_http: false,
            keep_media_http: false,
        }
    }
}

#[derive(ToSchema, Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct CacheSettings {
    /// true: torrent data is written to data-dir/cache. false: kept in memory.
    pub use_disk: bool,
    /// Limit for cached torrent data in MB. 0 means no limit.
    pub size_mb: i64,
    /// Read-ahead buffer for streaming, in MB. 0 disables extra buffering.
    /// Larger values download more of a file ahead of playback so slow peers
    /// are less likely to stall the stream.
    #[serde(
        alias = "read_ahead_size_mb",
        alias = "buffer_mb",
        alias = "stream_read_ahead_mb"
    )]
    pub read_ahead_mb: i64,
}

impl Default for CacheSettings {
    fn default() -> Self {
        Self {
            use_disk: true,
            size_mb: 0,
            read_ahead_mb: 32,
        }
    }
}

impl CacheSettings {
    /// Read-ahead buffer in bytes, saturating instead of overflowing on
    /// platforms where `usize` is smaller than the saved value.
    pub fn read_ahead_bytes(&self) -> usize {
        let mb = u64::try_from(self.read_ahead_mb.clamp(0, MAX_READ_AHEAD_MB)).unwrap_or(0);
        usize::try_from(mb.saturating_mul(1024 * 1024)).unwrap_or(usize::MAX)
    }
}

#[derive(ToSchema, Debug, Clone)]
pub struct StreamRange {
    pub start: u64,
    pub end: u64, // inclusive
}

/// A parsed HTTP `Range` header for a single byte range.
#[derive(ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
pub enum ByteRange {
    /// `bytes=start-` or `bytes=start-end`
    Span { start: u64, end: Option<u64> },
    /// `bytes=-n`: the last n bytes
    Suffix(u64),
}

impl ByteRange {
    /// Clamps the range to a file of `size` bytes. None if it can't be satisfied.
    pub fn resolve(self, size: u64) -> Option<StreamRange> {
        if size == 0 {
            return None;
        }
        let last = size - 1;
        let (start, end) = match self {
            ByteRange::Span { start, end } => {
                if start > last {
                    return None;
                }
                (start, end.map_or(last, |e| e.min(last)))
            }
            ByteRange::Suffix(0) => return None,
            ByteRange::Suffix(n) => (size.saturating_sub(n), last),
        };
        if end < start {
            return None;
        }
        Some(StreamRange { start, end })
    }
}

pub struct StreamResponse {
    pub reader: std::pin::Pin<Box<dyn tokio::io::AsyncRead + Send>>,
    pub size: u64,
    pub range: Option<StreamRange>,
}

#[cfg(test)]
mod tmdb_cache_tests {
    use super::*;

    #[test]
    fn saved_settings_without_cache_hours_get_one_week() {
        let saved: TMDBConfig = serde_json::from_str(r#"{"api_key":"k"}"#).unwrap();
        assert_eq!(saved.cache_hours, DEFAULT_TMDB_CACHE_HOURS);
        assert_eq!(TMDBConfig::default().cache_hours, DEFAULT_TMDB_CACHE_HOURS);
    }

    #[test]
    fn settings_validation_rejects_startup_hazards() {
        let mut settings = AppSettings::default();
        settings.proxy.url = "not-a-url".into();
        settings.proxy.mode = "all".into();
        assert!(settings.validate().is_err());

        let mut settings = AppSettings::default();
        settings.cache.read_ahead_mb = MAX_READ_AHEAD_MB + 1;
        assert!(settings.validate().is_err());

        let mut settings = AppSettings::default();
        settings.torznab_urls.push(TorznabConfig {
            host: "ftp://indexer.example".into(),
            ..Default::default()
        });
        assert!(settings.validate().is_err());

        let mut settings = AppSettings::default();
        settings.tmdb.api_url = "http://api.themoviedb.org".into();
        assert!(settings.validate().is_err());

        let mut settings = AppSettings::default();
        settings.tmdb.api_url = "https://api.themoviedb.org".into();
        assert!(settings.validate().is_ok());

        let mut settings = AppSettings::default();
        settings.tmdb.api_url = "http://127.0.0.1:9000".into();
        assert!(settings.validate().is_ok());

        let mut settings = AppSettings::default();
        settings.tmdb.api_url = "http://localhost:9000/3".into();
        assert!(settings.validate().is_ok());

        let mut settings = AppSettings::default();
        settings.https.enabled = true;
        settings.https.cert_path = "/does/not/exist.pem".into();
        settings.https.key_path = "/does/not/exist.key".into();
        assert!(settings.validate().is_err());
    }

    #[test]
    fn startup_repair_clears_invalid_network_settings_and_clamps_cache() {
        let mut settings = AppSettings::default();
        settings.proxy.url = "not-a-url".into();
        settings.proxy.mode = "all".into();
        settings.cache.read_ahead_mb = MAX_READ_AHEAD_MB + 100;
        settings.cache.size_mb = -1;
        settings.https.enabled = true;
        settings.https.port = 0;

        settings.repair_for_startup();
        assert_eq!(settings.proxy.url, "");
        assert!(!settings.https.enabled);
        assert_eq!(settings.cache.read_ahead_mb, MAX_READ_AHEAD_MB);
        assert_eq!(settings.cache.size_mb, 0);
        assert!(settings.validate().is_ok());
    }

    #[test]
    fn startup_repair_clears_non_https_tmdb_api_url() {
        let mut settings = AppSettings::default();
        settings.tmdb.api_url = "http://api.themoviedb.org".into();

        settings.repair_for_startup();

        assert!(settings.tmdb.api_url.is_empty());
        assert!(settings.validate().is_ok());
    }

    #[test]
    fn read_ahead_bytes_saturates() {
        let cache = CacheSettings {
            read_ahead_mb: 32,
            ..Default::default()
        };
        assert_eq!(cache.read_ahead_bytes(), 32 * 1024 * 1024);
        let cache = CacheSettings {
            read_ahead_mb: -1,
            ..Default::default()
        };
        assert_eq!(cache.read_ahead_bytes(), 0);
    }
}
