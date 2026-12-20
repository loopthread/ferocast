use std::net::IpAddr;
use std::sync::Arc;

use tokio::sync::RwLock;

use crate::models::AppSettings;
use crate::services::TorrentService;
use crate::storage::Storage;

#[derive(Clone)]
pub struct AppState {
    pub torrents: Arc<dyn TorrentService>,
    pub settings: Arc<RwLock<AppSettings>>,
    pub storage: Arc<Storage>,
    /// Serializes library-link changes with torrent removal so refcount checks
    /// and deletion cannot race a newly committed link.
    pub torrent_link_lock: Arc<tokio::sync::Mutex<()>>,
    /// Serializes settings writes without blocking settings readers during the
    /// SQLite write itself.
    pub settings_write_lock: Arc<tokio::sync::Mutex<()>>,
    /// Proxy addresses whose `X-Forwarded-For` and `X-Forwarded-Proto` headers
    /// are trusted.
    pub trusted_proxies: Arc<Vec<IpAddr>>,
    /// Release endpoint used by the Admin Console update check. Defaults to the
    /// same value as the CLI's `--update-url` flag.
    pub update_url: String,
    /// HTTP listener port, used to reject an HTTPS port conflict at save time.
    pub http_port: u16,
}

impl AppState {
    pub fn new(
        torrents: Arc<dyn TorrentService>,
        storage: Arc<Storage>,
        settings: Arc<RwLock<AppSettings>>,
    ) -> Self {
        Self {
            torrents,
            settings,
            storage,
            torrent_link_lock: Arc::new(tokio::sync::Mutex::new(())),
            settings_write_lock: Arc::new(tokio::sync::Mutex::new(())),
            trusted_proxies: Arc::new(Vec::new()),
            update_url: crate::config::DEFAULT_UPDATE_URL.to_string(),
            http_port: 8090,
        }
    }

    pub fn with_trusted_proxies(mut self, proxies: Vec<IpAddr>) -> Self {
        self.trusted_proxies = Arc::new(proxies);
        self
    }

    /// Records the HTTP listener port so settings validation can reject an
    /// HTTPS port that would collide with it on the next restart.
    pub fn with_http_port(mut self, port: u16) -> Self {
        self.http_port = port;
        self
    }

    /// Overrides the release endpoint used by the Admin Console.
    pub fn with_update_url(mut self, url: String) -> Self {
        self.update_url = url;
        self
    }
}
