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
    /// Proxy addresses whose `X-Forwarded-For` header is trusted for rate limiting.
    pub trusted_proxies: Arc<Vec<IpAddr>>,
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
            trusted_proxies: Arc::new(Vec::new()),
        }
    }

    pub fn with_trusted_proxies(mut self, proxies: Vec<IpAddr>) -> Self {
        self.trusted_proxies = Arc::new(proxies);
        self
    }
}
