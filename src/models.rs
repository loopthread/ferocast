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
        if self.tmdb.cache_hours > MAX_TMDB_CACHE_HOURS {
            return Err(format!(
                "TMDB cache can be at most {MAX_TMDB_CACHE_HOURS} hours"
            ));
        }
        Ok(())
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
}
