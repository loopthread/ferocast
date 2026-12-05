use async_trait::async_trait;
use base64::Engine;
use librqbit::api::TorrentIdOrHash;
use librqbit::storage::StorageFactoryExt;
use librqbit::storage::examples::inmemory::InMemoryExampleStorageFactory;
use librqbit::{
    AddTorrent, AddTorrentOptions, AddTorrentResponse, ConnectionOptions, DhtSessionConfig,
    ManagedTorrent, Session, SessionOptions,
};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::{Arc, Mutex, Weak};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};
use tokio::io::{AsyncRead, AsyncSeekExt};
use tokio::sync::{Mutex as AsyncMutex, OwnedSemaphorePermit, RwLock, Semaphore};

use crate::error::ServiceError;
use crate::models::{
    AddTorrentRequest, AppSettings, ByteRange, FileInfo, StreamResponse, TorrentInfo,
    UpdateTorrentRequest, ViewedEntry,
};
use crate::services::torrent::{TorrentService, info_hash_from_link};
use crate::storage::Storage;
use crate::storage::sqlite::SavedTorrent;

/// How long a new magnet may wait for peers to send its metadata.
const METADATA_TIMEOUT: Duration = Duration::from_secs(60);
/// Bound waits that hold shared stream capacity or lifecycle locks.
const STREAM_INIT_TIMEOUT: Duration = Duration::from_secs(15);
const STREAM_OPEN_TIMEOUT: Duration = Duration::from_secs(15);
const SUBTITLE_READ_TIMEOUT: Duration = Duration::from_secs(30);
const PRELOAD_TIMEOUT: Duration = Duration::from_secs(20);
const TORRENT_INIT_TIMEOUT: Duration = Duration::from_secs(30);
/// Concurrent adds are capped so metadata downloads cannot exhaust the
/// session or the process's network/file resources.
const MAX_CONCURRENT_ADDS: usize = 4;
/// Preloads are best-effort and must not consume all playback slots.
const MAX_CONCURRENT_PRELOADS: usize = 2;

fn validate_torrent_bytes(bytes: &[u8]) -> Result<(), ServiceError> {
    use crate::services::torrent::{MAX_TORRENT_FILES, MAX_TORRENT_METADATA_BYTES};
    if bytes.len() > MAX_TORRENT_METADATA_BYTES {
        return Err(ServiceError::Invalid(
            "torrent metadata is too large".into(),
        ));
    }
    let meta = librqbit_core::torrent_metainfo::torrent_from_bytes(bytes)
        .map_err(|e| ServiceError::Invalid(format!("invalid torrent metadata: {e}")))?;
    if meta.info.data.piece_length == 0 {
        return Err(ServiceError::Invalid(
            "torrent piece length must be greater than zero".into(),
        ));
    }
    let validated = meta
        .info
        .data
        .validate()
        .map_err(|e| ServiceError::Invalid(format!("invalid torrent metadata: {e}")))?;
    let file_count = validated
        .iter_file_details()
        .take(MAX_TORRENT_FILES + 1)
        .count();
    if file_count > MAX_TORRENT_FILES {
        return Err(ServiceError::Invalid(format!(
            "torrent declares too many files (maximum {MAX_TORRENT_FILES})"
        )));
    }
    Ok(())
}

fn sanitize_torrent_bytes(bytes: Vec<u8>, allow_trackers: bool) -> Result<Vec<u8>, ServiceError> {
    validate_torrent_bytes(&bytes)?;
    if allow_trackers {
        return Ok(bytes);
    }
    let meta = librqbit_core::torrent_metainfo::torrent_from_bytes(&bytes)
        .map_err(|e| ServiceError::Invalid(format!("invalid torrent metadata: {e}")))?;
    let original_hash = meta.info_hash;

    // The info dictionary is the info-hash input. Serialize its original raw
    // bytes rather than the parsed struct so unknown keys and explicit defaults
    // remain byte-for-byte unchanged.
    #[derive(serde::Serialize)]
    struct SanitizedTorrentMeta<'a> {
        #[serde(
            rename = "announce-list",
            default,
            skip_serializing_if = "Vec::is_empty"
        )]
        announce_list: Vec<&'a [u8]>,
        info: librqbit_bencode::raw_value::RawValue<&'a [u8]>,
        #[serde(skip_serializing_if = "Option::is_none")]
        comment: Option<&'a [u8]>,
        #[serde(rename = "created by", skip_serializing_if = "Option::is_none")]
        created_by: Option<&'a [u8]>,
        #[serde(skip_serializing_if = "Option::is_none")]
        encoding: Option<&'a [u8]>,
        #[serde(skip_serializing_if = "Option::is_none")]
        publisher: Option<&'a [u8]>,
        #[serde(rename = "publisher-url", skip_serializing_if = "Option::is_none")]
        publisher_url: Option<&'a [u8]>,
        #[serde(rename = "creation date", skip_serializing_if = "Option::is_none")]
        creation_date: Option<usize>,
    }
    let sanitized_meta = SanitizedTorrentMeta {
        announce_list: Vec::new(),
        info: librqbit_bencode::raw_value::RawValue(meta.info.raw_bytes.as_ref()),
        comment: meta.comment.as_ref().map(|value| value.as_ref()),
        created_by: meta.created_by.as_ref().map(|value| value.as_ref()),
        encoding: meta.encoding.as_ref().map(|value| value.as_ref()),
        publisher: meta.publisher.as_ref().map(|value| value.as_ref()),
        publisher_url: meta.publisher_url.as_ref().map(|value| value.as_ref()),
        creation_date: meta.creation_date,
    };
    let mut sanitized = Vec::new();
    librqbit_bencode::bencode_serialize_to_writer(&sanitized_meta, &mut sanitized)
        .map_err(|e| ServiceError::Invalid(format!("cannot sanitize torrent metadata: {e}")))?;
    let check = librqbit_core::torrent_metainfo::torrent_from_bytes(&sanitized)
        .map_err(|e| ServiceError::Internal(format!("sanitized torrent is invalid: {e}")))?;
    if check.info_hash != original_hash {
        return Err(ServiceError::Internal(
            "sanitizing torrent metadata changed its info hash".into(),
        ));
    }
    Ok(sanitized)
}

fn sanitize_magnet_link(link: &str, allow_trackers: bool) -> String {
    if allow_trackers {
        return link.to_string();
    }
    let Ok(mut parsed) = url::Url::parse(link) else {
        return link.to_string();
    };
    if parsed.scheme() != "magnet" {
        return link.to_string();
    }
    let pairs: Vec<(String, String)> = parsed
        .query_pairs()
        .filter(|(key, _)| !key.eq_ignore_ascii_case("tr"))
        .map(|(key, value)| (key.into_owned(), value.into_owned()))
        .collect();
    parsed.set_query(None);
    for (key, value) in pairs {
        parsed.query_pairs_mut().append_pair(&key, &value);
    }
    parsed.to_string()
}

fn untrusted_magnet_link(link: &str) -> Option<String> {
    if link
        .get(..7)
        .is_some_and(|scheme| scheme.eq_ignore_ascii_case("magnet:"))
    {
        return Some(sanitize_magnet_link(link, false));
    }
    let hash = crate::services::torrent::info_hash_from_link(link)?;
    (link.len() == 40 && link.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| format!("magnet:?xt=urn:btih:{hash}"))
}

/// Bytes present locally. librqbit's overall progress only counts selected files,
/// so per-file progress is preferred when it's available.
fn have_bytes(file_progress: &[u64], fallback: u64) -> u64 {
    if file_progress.is_empty() {
        fallback
    } else {
        file_progress.iter().sum()
    }
}

fn safe_cache_name(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && !name.contains("..")
        && !name.contains('/')
        && !name.contains('\\')
        && std::path::Path::new(name)
            .components()
            .all(|c| matches!(c, std::path::Component::Normal(_)))
}

fn ensure_cache_dir(root: &std::path::Path, name: &str) -> Result<PathBuf, String> {
    if !safe_cache_name(name) {
        return Err("unsafe cache directory name".into());
    }
    let path = root.join(name);
    match std::fs::symlink_metadata(&path) {
        Ok(meta) if meta.file_type().is_symlink() => {
            return Err("cache directory must not be a symlink".into());
        }
        Ok(meta) if !meta.is_dir() => return Err("cache path is not a directory".into()),
        Ok(_) => return Ok(path),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.to_string()),
    }
    std::fs::create_dir(&path).map_err(|e| e.to_string())?;
    // Recheck after creation to avoid following a link planted in the race.
    let meta = std::fs::symlink_metadata(&path).map_err(|e| e.to_string())?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err("cache directory must be a real directory".into());
    }
    Ok(path)
}

fn clear_cache_contents(path: &std::path::Path) -> Result<(), String> {
    let meta = std::fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err("cache path must be a real directory".into());
    }
    for entry in std::fs::read_dir(path).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let file_type = entry.file_type().map_err(|e| e.to_string())?;
        let result = if file_type.is_dir() {
            std::fs::remove_dir_all(entry.path())
        } else {
            // This also removes symlinks without following them.
            std::fs::remove_file(entry.path())
        };
        result.map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn disk_usage(path: &std::path::Path) -> u64 {
    // Never follow symlinks: a crafted cache entry could otherwise escape the
    // cache root or recurse indefinitely.
    let meta = match path.symlink_metadata() {
        Ok(m) => m,
        Err(_) => return 0,
    };
    let ft = meta.file_type();
    if ft.is_symlink() {
        return 0;
    }
    if ft.is_dir() {
        let mut total = 0u64;
        if let Ok(entries) = std::fs::read_dir(path) {
            for entry in entries.flatten() {
                total += disk_usage(&entry.path());
            }
        }
        total
    } else {
        meta.len()
    }
}

#[derive(Clone)]
struct Entry {
    handle: Arc<ManagedTorrent>,
    info: TorrentInfo,
    link: String,
    /// Folder holding the torrent's data. None when the torrent is kept in memory.
    cache_dir: Option<PathBuf>,
    allow_trackers: bool,
    last_used: Instant,
}

struct UnloadedTorrent {
    info: TorrentInfo,
    cache_dir: Option<PathBuf>,
}

/// Keeps a torrent loaded until its stream reader is dropped.
struct ActiveStreamGuard {
    counts: Arc<Mutex<HashMap<String, usize>>>,
    hash: String,
}

impl Drop for ActiveStreamGuard {
    fn drop(&mut self) {
        let mut counts = self.counts.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(count) = counts.get_mut(&self.hash) {
            *count = count.saturating_sub(1);
            if *count == 0 {
                counts.remove(&self.hash);
            }
        }
    }
}

struct LeasedReader {
    reader: Pin<Box<dyn AsyncRead + Send>>,
    _lease: ActiveStreamGuard,
    _slot: OwnedSemaphorePermit,
}

impl AsyncRead for LeasedReader {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut tokio::io::ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        self.reader.as_mut().poll_read(cx, buf)
    }
}

enum Placement {
    /// Folder name under the cache root.
    Disk(String),
    Memory,
}

struct Meta {
    title: Option<String>,
    category: Option<String>,
    poster: Option<String>,
    data: Option<String>,
    owner: Option<String>,
    allow_trackers: bool,
    saved_at: Option<i64>,
}

impl Meta {
    fn from_saved(t: &SavedTorrent) -> Self {
        Self {
            title: Some(t.title.clone()),
            category: Some(t.category.clone()),
            poster: Some(t.poster.clone()),
            data: Some(t.data.clone()),
            owner: t.owner.clone(),
            allow_trackers: t.allow_trackers,
            // Legacy rows have no timestamp; assigning one on restore keeps the
            // dashboard ordering useful after an upgrade.
            saved_at: (t.saved_at > 0).then_some(t.saved_at),
        }
    }
}

fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

type ViewedCache = HashMap<(String, String), (Vec<ViewedEntry>, Instant)>;

pub struct LibrqbitTorrentService {
    session: Arc<Session>,
    storage: Arc<Storage>,
    settings: Arc<RwLock<AppSettings>>,
    cache_root: PathBuf,
    torrents: Mutex<HashMap<String, Entry>>,
    /// Torrents whose data has been evicted from the session/cache to stay
    /// within the cache limit, but whose metadata is still known. They are
    /// restored lazily on next access.
    unloaded: Mutex<HashMap<String, UnloadedTorrent>>,
    /// Per-hash locks serialize restore, eviction, removal, and stream startup.
    lifecycle: Mutex<HashMap<String, Weak<AsyncMutex<()>>>>,
    active_streams: Arc<Mutex<HashMap<String, usize>>>,
    /// Bound concurrent readers below librqbit's global permit count and reject
    /// overflow instead of queueing slow clients indefinitely.
    stream_slots: Arc<Semaphore>,
    /// Keep optional preload work from consuming the playback pool.
    preload_slots: Arc<Semaphore>,
    add_slots: Arc<Semaphore>,
    viewed: Mutex<ViewedCache>,
    pending: Mutex<Vec<String>>,
    /// Cache folders being filled by an add that isn't saved yet. The orphan
    /// sweep must not touch these.
    placing: Mutex<HashSet<String>>,
    /// Adds hold a read guard while creating and persisting cache folders; the
    /// orphan sweep takes the write guard so its inventory cannot race an add.
    cache_sweep_lock: Arc<RwLock<()>>,
}

/// Holds a cache folder name in `placing` for the duration of an add.
struct Placing<'a> {
    set: &'a Mutex<HashSet<String>>,
    name: String,
}

impl Drop for Placing<'_> {
    fn drop(&mut self) {
        self.set
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(&self.name);
    }
}

/// Whether the orphan sweep may delete a cache entry.
fn sweepable(name: &str, saved: &HashSet<String>, placing: &HashSet<String>) -> bool {
    !saved.contains(name) && !placing.contains(name)
}

impl LibrqbitTorrentService {
    pub async fn new(
        cache_root: PathBuf,
        storage: Arc<Storage>,
        settings: Arc<RwLock<AppSettings>>,
    ) -> Result<Self, String> {
        std::fs::create_dir_all(&cache_root).map_err(|e| e.to_string())?;

        let proxy = settings.read().await.proxy.clone();
        let mut opts = SessionOptions {
            persistence: None,
            dht: Some(DhtSessionConfig {
                persistence: None,
                ..Default::default()
            }),
            ..Default::default()
        };
        if !proxy.url.trim().is_empty() {
            opts.connect = Some(ConnectionOptions {
                proxy_url: Some(proxy.url.trim().to_string()),
                ..Default::default()
            });
        }

        let session = Session::new_with_opts(cache_root.clone(), opts)
            .await
            .map_err(|e| format!("failed to start torrent session: {e}"))?;

        let pending_hashes: Vec<String> = storage
            .list_torrents()
            .await
            .map_err(|e| format!("cannot load saved torrent inventory: {e}"))?
            .into_iter()
            .map(|t| t.hash)
            .collect();

        let svc = Self {
            session,
            storage,
            settings,
            cache_root,
            torrents: Mutex::new(HashMap::new()),
            unloaded: Mutex::new(HashMap::new()),
            lifecycle: Mutex::new(HashMap::new()),
            active_streams: Arc::new(Mutex::new(HashMap::new())),
            stream_slots: Arc::new(Semaphore::new(8)),
            preload_slots: Arc::new(Semaphore::new(MAX_CONCURRENT_PRELOADS)),
            add_slots: Arc::new(Semaphore::new(MAX_CONCURRENT_ADDS)),
            viewed: Mutex::new(HashMap::new()),
            pending: Mutex::new(pending_hashes),
            placing: Mutex::new(HashSet::new()),
            cache_sweep_lock: Arc::new(RwLock::new(())),
        };
        svc.remove_orphaned_cache_dirs().await;
        Ok(svc)
    }

    fn lifecycle_lock(&self, hash: &str) -> Arc<AsyncMutex<()>> {
        let mut locks = self.lifecycle.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(lock) = locks.get(hash).and_then(Weak::upgrade) {
            return lock;
        }
        // Weak references let completed operations disappear instead of growing
        // this map forever when clients request arbitrary hashes.
        locks.retain(|_, lock| lock.strong_count() > 0);
        let lock = Arc::new(AsyncMutex::new(()));
        locks.insert(hash.to_string(), Arc::downgrade(&lock));
        lock
    }

    fn is_streaming(&self, hash: &str) -> bool {
        self.active_streams
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(hash)
            .is_some_and(|count| *count > 0)
    }

    async fn acquire_add_slot(&self) -> Result<OwnedSemaphorePermit, ServiceError> {
        tokio::time::timeout(
            Duration::from_secs(5),
            self.add_slots.clone().acquire_owned(),
        )
        .await
        .map_err(|_| {
            ServiceError::TooManyRequests(
                "too many torrents are being added; try again shortly".into(),
            )
        })?
        .map_err(|_| ServiceError::Internal("torrent add semaphore closed".into()))
    }

    fn begin_stream(&self, hash: &str) -> ActiveStreamGuard {
        let mut counts = self
            .active_streams
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        *counts.entry(hash.to_string()).or_default() += 1;
        ActiveStreamGuard {
            counts: self.active_streams.clone(),
            hash: hash.to_string(),
        }
    }

    /// Deletes cache folders that no saved torrent refers to. The inventory must
    /// be trustworthy: treating a database error as an empty list could wipe the
    /// entire cache. The cache-sweep write guard prevents active adds from
    /// creating or persisting a folder between the snapshot and deletion.
    async fn remove_orphaned_cache_dirs(&self) {
        let _sweep_guard = self.cache_sweep_lock.write().await;
        let placing = self
            .placing
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        let saved = match self.storage.list_torrents().await {
            Ok(saved) => saved,
            Err(e) => {
                tracing::warn!(
                    "could not load saved torrent inventory; skipping orphan cache sweep: {e}"
                );
                return;
            }
        };
        let mut keep: HashSet<String> = saved
            .into_iter()
            .map(|t| t.cache_dir)
            .filter(|n| !n.is_empty())
            .collect();
        // Also spare live state if a database row disappeared during user
        // deletion or another partial cleanup.
        {
            let loaded = self.torrents.lock().unwrap_or_else(|p| p.into_inner());
            let unloaded = self.unloaded.lock().unwrap_or_else(|p| p.into_inner());
            keep.extend(loaded.values().filter_map(|entry| {
                entry
                    .cache_dir
                    .as_ref()
                    .and_then(|dir| dir.file_name())
                    .map(|name| name.to_string_lossy().into_owned())
            }));
            keep.extend(unloaded.values().filter_map(|torrent| {
                torrent
                    .cache_dir
                    .as_ref()
                    .and_then(|dir| dir.file_name())
                    .map(|name| name.to_string_lossy().into_owned())
            }));
        }
        let cache_root = self.cache_root.clone();
        let removed = tokio::task::spawn_blocking(move || {
            let mut removed = Vec::new();
            let Ok(entries) = std::fs::read_dir(&cache_root) else {
                return removed;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                let name = entry.file_name().to_string_lossy().into_owned();
                if !sweepable(&name, &keep, &placing) {
                    continue;
                }
                let is_dir = entry.file_type().map(|t| t.is_dir()).unwrap_or(false);
                let _ = if is_dir {
                    std::fs::remove_dir_all(&path)
                } else {
                    std::fs::remove_file(&path)
                };
                removed.push(path);
            }
            removed
        })
        .await;
        match removed {
            Ok(paths) => {
                for path in paths {
                    tracing::info!(path = %path.display(), "removed unused cache entry");
                }
            }
            Err(e) => tracing::warn!("cache orphan sweep failed: {e}"),
        }
    }

    async fn new_placement(&self) -> Placement {
        if self.settings.read().await.cache.use_disk {
            Placement::Disk(uuid::Uuid::new_v4().to_string())
        } else {
            Placement::Memory
        }
    }

    async fn persist(
        &self,
        hash: &str,
        info: &TorrentInfo,
        link: &str,
        cache_dir: &str,
        allow_trackers: bool,
    ) -> Result<(), ServiceError> {
        let st = SavedTorrent {
            hash: hash.to_string(),
            link: link.to_string(),
            title: info.title.clone(),
            category: info.category.clone(),
            poster: info.poster.clone(),
            data: info.data.clone(),
            cache_dir: cache_dir.to_string(),
            owner: info.owner.clone(),
            allow_trackers,
            saved_at: info.saved_at,
        };
        self.storage
            .save_torrent(hash, &st)
            .await
            .map_err(ServiceError::Internal)
    }

    /// Re-adds a torrent saved in storage, keeping the placement it was saved with.
    pub async fn restore(&self, t: SavedTorrent) -> Result<TorrentInfo, ServiceError> {
        let _cache_guard = self.cache_sweep_lock.read().await;
        let lock = self.lifecycle_lock(&t.hash);
        let _guard = lock.lock().await;
        self.restore_inner_unguarded(t).await
    }

    async fn restore_inner_unguarded(&self, t: SavedTorrent) -> Result<TorrentInfo, ServiceError> {
        let meta = Meta::from_saved(&t);
        let mut stored_link = t.link.clone();
        let source = if let Some(encoded) = stored_link.strip_prefix("bytes:") {
            let mut bytes = base64::engine::general_purpose::STANDARD
                .decode(encoded)
                .map_err(|e| {
                    ServiceError::Internal(format!("saved torrent data is corrupt: {e}"))
                })?;
            if !t.allow_trackers {
                bytes = sanitize_torrent_bytes(bytes, false)?;
                stored_link = format!(
                    "bytes:{}",
                    base64::engine::general_purpose::STANDARD.encode(&bytes)
                );
            }
            AddTorrent::from_bytes(bytes)
        } else if !t.allow_trackers {
            let Some(magnet) = untrusted_magnet_link(&stored_link) else {
                return Err(ServiceError::Invalid(
                    "legacy untrusted URL torrents must be re-added by an administrator".into(),
                ));
            };
            let bytes = self.resolve_untrusted_magnet(&magnet).await?;
            stored_link = format!(
                "bytes:{}",
                base64::engine::general_purpose::STANDARD.encode(&bytes)
            );
            AddTorrent::from_bytes(bytes)
        } else {
            AddTorrent::from_url(stored_link.clone())
        };
        let safe_cache_dir = safe_cache_name(&t.cache_dir);
        let placement = if t.cache_dir.is_empty() || !safe_cache_dir {
            if !t.cache_dir.is_empty() && !safe_cache_dir {
                tracing::warn!(cache_dir = %t.cache_dir, "ignoring unsafe saved cache dir");
            }
            Placement::Memory
        } else {
            // Reuse the saved placement even if the folder was removed. Falling
            // back to memory here would silently make a disk torrent volatile.
            Placement::Disk(t.cache_dir)
        };
        self.add_inner_unguarded(source, stored_link, meta, placement, false, true)
            .await
    }

    /// Ensures a torrent identified by hash is loaded into memory, restoring it
    /// from storage on demand. Returns NotFound if no saved record exists.
    pub async fn ensure_restored(&self, hash: &str) -> Result<(), ServiceError> {
        let _cache_guard = self.cache_sweep_lock.read().await;
        let lock = self.lifecycle_lock(hash);
        let _guard = lock.lock().await;
        self.ensure_restored_inner(hash).await
    }

    async fn ensure_restored_inner(&self, hash: &str) -> Result<(), ServiceError> {
        if self
            .torrents
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .contains_key(hash)
        {
            return Ok(());
        }
        let saved = self
            .storage
            .get_torrent(hash)
            .await
            .ok_or(ServiceError::NotFound)?;
        // The lifecycle lock is already held, so use the non-locking restore path.
        self.restore_inner_unguarded(saved).await?;
        if self
            .torrents
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .contains_key(hash)
        {
            // remove from pending
            let mut p = self.pending.lock().unwrap_or_else(|p| p.into_inner());
            p.retain(|h| h != hash);
            Ok(())
        } else {
            Err(ServiceError::NotFound)
        }
    }

    /// Restores all pending torrents in the background. Runs sequentially so it
    /// never blocks startup; individual torrents are also restored on demand via
    /// `ensure_restored`.
    pub async fn restore_all(&self) {
        loop {
            let next_hash = {
                let mut p = self.pending.lock().unwrap_or_else(|p| p.into_inner());
                if p.is_empty() {
                    None
                } else {
                    Some(p.remove(0))
                }
            };
            let Some(hash) = next_hash else {
                break;
            };
            let st = match self.storage.get_torrent(&hash).await {
                Some(s) => s,
                None => {
                    let mut p = self.pending.lock().unwrap_or_else(|p| p.into_inner());
                    p.retain(|h| h != &hash);
                    continue;
                }
            };
            match self.restore(st).await {
                Ok(_) => tracing::info!(%hash, "restored torrent"),
                Err(e) => tracing::warn!(%hash, "failed to restore torrent: {e}"),
            }
            let mut p = self.pending.lock().unwrap_or_else(|p| p.into_inner());
            p.retain(|h| h != &hash);
        }
    }

    /// Resolve an untrusted magnet without initializing storage. This lets us
    /// enforce metadata/file-count limits and strip trackers from the resolved
    /// .torrent before librqbit opens any files.
    async fn resolve_untrusted_magnet(&self, link: &str) -> Result<Vec<u8>, ServiceError> {
        let opts = AddTorrentOptions {
            list_only: true,
            only_files: Some(Vec::new()),
            ..Default::default()
        };
        let response = tokio::time::timeout(
            METADATA_TIMEOUT,
            self.session
                .add_torrent(AddTorrent::from_url(link.to_string()), Some(opts)),
        )
        .await
        .map_err(|_| {
            ServiceError::Upstream(
                "timed out waiting for torrent metadata from peers; try again later".into(),
            )
        })?
        .map_err(|e| ServiceError::Invalid(e.to_string()))?;
        match response {
            librqbit::AddTorrentResponse::ListOnly(info) => {
                sanitize_torrent_bytes(info.torrent_bytes.to_vec(), false)
            }
            librqbit::AddTorrentResponse::AlreadyManaged(..) => Err(ServiceError::Conflict(
                "torrent changed while it was being added; retry the request".into(),
            )),
            librqbit::AddTorrentResponse::Added(..) => Err(ServiceError::Conflict(
                "torrent changed while it was being added; retry the request".into(),
            )),
        }
    }

    /// Adds a torrent to the session and tracks it. With `check_saved`, a hash
    /// that is already saved but not loaded yet keeps its saved owner, metadata
    /// and folder instead of being overwritten by this add.
    async fn add_inner_unguarded(
        &self,
        source: AddTorrent<'static>,
        link: String,
        meta: Meta,
        placement: Placement,
        check_saved: bool,
        lifecycle_held: bool,
    ) -> Result<TorrentInfo, ServiceError> {
        // No files are selected, so nothing downloads unless a file is being streamed.
        // Untrusted tracker URLs are stripped before the source reaches librqbit.
        let mut opts = AddTorrentOptions {
            overwrite: true,
            only_files: Some(Vec::new()),
            ..Default::default()
        };
        let _placing = match &placement {
            Placement::Disk(name) => {
                self.placing
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .insert(name.clone());
                Some(Placing {
                    set: &self.placing,
                    name: name.clone(),
                })
            }
            Placement::Memory => None,
        };
        let (cache_name, cache_dir) = match placement {
            Placement::Disk(name) => {
                let dir = ensure_cache_dir(&self.cache_root, &name).map_err(|e| {
                    ServiceError::Internal(format!("cannot create cache folder: {e}"))
                })?;
                opts.output_folder = Some(dir.to_string_lossy().into_owned());
                (name, Some(dir))
            }
            Placement::Memory => {
                opts.storage_factory = Some(InMemoryExampleStorageFactory::default().boxed());
                (String::new(), None)
            }
        };

        // A bare hash or magnet without metadata waits for peers before librqbit
        // notices the torrent is already managed, so bound the wait.
        let resp = tokio::time::timeout(
            METADATA_TIMEOUT,
            self.session.add_torrent(source, Some(opts)),
        )
        .await
        .map_err(|_| {
            ServiceError::Upstream(
                "timed out waiting for torrent metadata from peers; try again later".into(),
            )
        })?
        .map_err(|e| ServiceError::Invalid(e.to_string()))?;

        let added = matches!(resp, AddTorrentResponse::Added(..));
        let handle = match resp {
            AddTorrentResponse::Added(_, h) | AddTorrentResponse::AlreadyManaged(_, h) => h,
            AddTorrentResponse::ListOnly(_) => {
                return Err(ServiceError::Invalid("list-only response".into()));
            }
        };

        let hash = handle.info_hash().as_string();
        // The session add happens before the info hash is known. Serialize the
        // loaded/unloaded transition now that it is known, unless restore already
        // holds this lock.
        let _lifecycle = if lifecycle_held {
            None
        } else {
            Some(self.lifecycle_lock(&hash).lock_owned().await)
        };
        if let Some(entry) = self
            .torrents
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(&hash)
        {
            return Ok(Self::with_stats(entry));
        }
        // Eviction may have won the lock before this add. Never insert a handle
        // that librqbit has already deleted.
        if self
            .session
            .get(TorrentIdOrHash::Hash(handle.info_hash()))
            .is_none()
        {
            if check_saved && let Some(saved) = self.storage.get_torrent(&hash).await {
                return Box::pin(self.restore_inner_unguarded(saved)).await;
            }
            return Err(ServiceError::Conflict(
                "torrent changed while it was being added; retry the request".into(),
            ));
        }

        let mut meta = meta;
        let mut link = link;
        let mut cache_name = cache_name;
        let mut cache_dir = cache_dir;
        if check_saved && let Some(saved) = self.storage.get_torrent(&hash).await {
            if added {
                // This add made a fresh folder for a torrent that already has saved
                // data. Drop it and restore from the saved record instead.
                let _ = self
                    .session
                    .delete(TorrentIdOrHash::Hash(handle.info_hash()), true)
                    .await;
                return Box::pin(self.restore_inner_unguarded(saved)).await;
            }
            // Already managed by an in-flight restore, so its folder is the saved one.
            if safe_cache_name(&saved.cache_dir) {
                cache_dir = Some(
                    ensure_cache_dir(&self.cache_root, &saved.cache_dir).map_err(|e| {
                        ServiceError::Internal(format!("cannot open saved cache folder: {e}"))
                    })?,
                );
                cache_name = saved.cache_dir.clone();
            } else {
                tracing::warn!(cache_dir = %saved.cache_dir, "ignoring unsafe saved cache dir");
                cache_dir = None;
                cache_name.clear();
            }
            link = saved.link.clone();
            meta = Meta::from_saved(&saved);
        }
        if !added {
            // Another add won the race but has not tracked the handle yet. Do
            // not associate it with this request's unrelated cache folder.
            return Err(ServiceError::Conflict(
                "torrent changed while it was being added; retry the request".into(),
            ));
        }

        match tokio::time::timeout(TORRENT_INIT_TIMEOUT, handle.wait_until_initialized()).await {
            Ok(Ok(())) => {}
            Ok(Err(e)) => {
                self.session
                    .delete(TorrentIdOrHash::Hash(handle.info_hash()), false)
                    .await
                    .ok();
                return Err(ServiceError::Internal(format!(
                    "torrent did not initialize: {e}"
                )));
            }
            Err(_) => {
                self.session
                    .delete(TorrentIdOrHash::Hash(handle.info_hash()), false)
                    .await
                    .ok();
                return Err(ServiceError::Upstream(
                    "timed out waiting for torrent metadata; try again".into(),
                ));
            }
        }

        let info = Self::make_info(&handle, &meta, &link);
        if let Err(e) = self
            .persist(&hash, &info, &link, &cache_name, meta.allow_trackers)
            .await
        {
            if added {
                let _ = self
                    .session
                    .delete(TorrentIdOrHash::Hash(handle.info_hash()), false)
                    .await;
            }
            return Err(e);
        }
        {
            let mut loaded = self.torrents.lock().unwrap_or_else(|p| p.into_inner());
            let mut unloaded = self.unloaded.lock().unwrap_or_else(|p| p.into_inner());
            loaded.insert(
                hash.clone(),
                Entry {
                    handle,
                    info: info.clone(),
                    link: link.clone(),
                    cache_dir,
                    allow_trackers: meta.allow_trackers,
                    last_used: Instant::now(),
                },
            );
            // Loaded and unloaded are updated under the same lock ordering so
            // list() never observes a torrent in neither state.
            unloaded.remove(&hash);
        }
        Ok(info)
    }

    fn make_info(handle: &Arc<ManagedTorrent>, meta: &Meta, link: &str) -> TorrentInfo {
        let hash = handle.info_hash().as_string();
        let title = meta
            .title
            .clone()
            .or_else(|| handle.name())
            .unwrap_or_else(|| link.to_string());
        let (files, size) = handle
            .with_metadata(|m| {
                let files: Vec<FileInfo> = m
                    .file_infos
                    .iter()
                    .enumerate()
                    .map(|(i, fi)| FileInfo {
                        id: i + 1,
                        path: fi.relative_filename.to_string_lossy().to_string(),
                        length: fi.len,
                        downloaded: 0,
                    })
                    .collect();
                let size = m.info.lengths().total_length();
                (files, size)
            })
            .unwrap_or_default();

        TorrentInfo {
            hash,
            title,
            category: meta.category.clone().unwrap_or_default(),
            poster: meta.poster.clone().unwrap_or_default(),
            data: meta.data.clone().unwrap_or_default(),
            size,
            downloaded: 0,
            finished: false,
            files,
            owner: meta.owner.clone(),
            peers: 0,
            seeds: 0,
            download_speed_mbps: 0.0,
            upload_speed_mbps: 0.0,
            state: String::new(),
            saved_at: meta.saved_at.unwrap_or_else(now_secs),
        }
    }

    /// Unloads a torrent's data from the session/cache while keeping its saved
    /// record and metadata, so it can be restored lazily on next access.
    /// Returns false when a live stream prevents eviction.
    async fn evict(&self, hash: &str) -> Result<bool, String> {
        let lock = self.lifecycle_lock(hash);
        let _guard = lock.lock().await;
        if self.is_streaming(hash) {
            return Ok(false);
        }
        let Some(entry) = self
            .torrents
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(hash)
            .cloned()
        else {
            return Ok(false);
        };

        // Leave files in place during the session transition, then clear the
        // contents ourselves while retaining the per-torrent directory. Passing
        // true here lets librqbit remove that directory and loses disk placement.
        self.session
            .delete(TorrentIdOrHash::Hash(entry.handle.info_hash()), false)
            .await
            .map_err(|e| e.to_string())?;
        {
            let mut loaded = self.torrents.lock().unwrap_or_else(|p| p.into_inner());
            let mut unloaded = self.unloaded.lock().unwrap_or_else(|p| p.into_inner());
            loaded.remove(hash);
            let mut info = entry.info;
            info.downloaded = 0;
            info.finished = false;
            info.peers = 0;
            info.seeds = 0;
            info.download_speed_mbps = 0.0;
            info.upload_speed_mbps = 0.0;
            info.state = "unloaded".into();
            for file in &mut info.files {
                file.downloaded = 0;
            }
            unloaded.insert(
                hash.to_string(),
                UnloadedTorrent {
                    info,
                    cache_dir: entry.cache_dir.clone(),
                },
            );
        }
        self.viewed
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .retain(|(_, cached_hash), _| cached_hash != hash);
        if let Some(dir) = entry.cache_dir.clone() {
            tokio::task::spawn_blocking(move || clear_cache_contents(&dir))
                .await
                .map_err(|e| format!("cache cleanup task failed: {e}"))??;
        }
        Ok(true)
    }

    async fn remove_inner(&self, hash: &str) -> Result<(), ServiceError> {
        let _ = self.ensure_restored_inner(hash).await;
        // Delete the durable identity first. If later session/cache cleanup
        // fails, the orphan sweep can finish cleanup without resurrecting the
        // torrent on restart.
        self.storage
            .delete_torrent(hash)
            .await
            .map_err(ServiceError::Internal)?;
        let loaded_entry = self
            .torrents
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(hash)
            .cloned();
        let cache_dir = if let Some(entry) = loaded_entry {
            self.session
                .delete(TorrentIdOrHash::Hash(entry.handle.info_hash()), false)
                .await
                .map_err(|e| ServiceError::Internal(e.to_string()))?;
            let mut loaded = self.torrents.lock().unwrap_or_else(|p| p.into_inner());
            let mut unloaded = self.unloaded.lock().unwrap_or_else(|p| p.into_inner());
            loaded.remove(hash);
            unloaded.remove(hash);
            entry.cache_dir
        } else {
            self.unloaded
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .remove(hash)
                .and_then(|torrent| torrent.cache_dir)
        };
        self.viewed
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .retain(|(_, cached_hash), _| cached_hash != hash);
        if let Some(dir) = cache_dir {
            let remove = tokio::task::spawn_blocking(move || std::fs::remove_dir_all(dir)).await;
            match remove {
                Ok(Ok(())) => {}
                Ok(Err(e)) if e.kind() != std::io::ErrorKind::NotFound => {
                    tracing::warn!(%hash, "could not remove torrent cache folder: {e}");
                }
                Ok(Err(_)) => {}
                Err(e) => tracing::warn!(%hash, "cache removal task failed: {e}"),
            }
        }
        Ok(())
    }

    fn with_stats(entry: &Entry) -> TorrentInfo {
        let st = entry.handle.stats();
        let mut t = entry.info.clone();
        t.downloaded = have_bytes(&st.file_progress, st.progress_bytes);
        t.size = if st.total_bytes > 0 {
            st.total_bytes
        } else {
            t.size
        };
        for (i, file) in t.files.iter_mut().enumerate() {
            file.downloaded = st.file_progress.get(i).copied().unwrap_or(0);
        }
        t.finished = !t.files.is_empty() && t.files.iter().all(|f| f.downloaded >= f.length);
        t.state = st.state.to_string();
        if let Some(live) = &st.live {
            t.peers = live.snapshot.peer_stats.live;
            t.seeds = live.snapshot.peer_stats.live_seeders;
            t.download_speed_mbps = live.download_speed.mbps;
            t.upload_speed_mbps = live.upload_speed.mbps;
        } else {
            t.peers = 0;
            t.seeds = 0;
            t.download_speed_mbps = 0.0;
            t.upload_speed_mbps = 0.0;
        }
        t
    }
}

#[async_trait]
impl TorrentService for LibrqbitTorrentService {
    async fn list(&self) -> Vec<TorrentInfo> {
        let loaded = self.torrents.lock().unwrap_or_else(|p| p.into_inner());
        let unloaded = self.unloaded.lock().unwrap_or_else(|p| p.into_inner());
        let mut out: Vec<TorrentInfo> = loaded.values().map(Self::with_stats).collect();
        // Evicted torrents keep their metadata so the library view stays stable;
        // their data is restored lazily on next access.
        out.extend(unloaded.values().map(|t| t.info.clone()));
        out
    }

    async fn get(&self, hash: &str) -> Option<TorrentInfo> {
        let _cache_guard = self.cache_sweep_lock.read().await;
        let lock = self.lifecycle_lock(hash);
        let _guard = lock.lock().await;
        self.ensure_restored_inner(hash).await.ok()?;
        self.torrents
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(hash)
            .map(Self::with_stats)
    }

    async fn add(&self, req: AddTorrentRequest) -> Result<TorrentInfo, ServiceError> {
        let _cache_guard = self.cache_sweep_lock.read().await;
        if req.link.trim().is_empty() {
            return Err(ServiceError::Invalid("link is empty".into()));
        }
        let _add_slot = self.acquire_add_slot().await?;
        // Known torrents are returned as they are, without asking the network again.
        if let Some(hash) = info_hash_from_link(&req.link) {
            let lock = self.lifecycle_lock(&hash);
            let _guard = lock.lock().await;
            if let Some(entry) = self
                .torrents
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .get(&hash)
            {
                return Ok(Self::with_stats(entry));
            }
            if let Some(saved) = self.storage.get_torrent(&hash).await {
                return self.restore_inner_unguarded(saved).await;
            }
        }
        let allow_trackers = req.allow_trackers;
        let link = sanitize_magnet_link(&req.link, allow_trackers);
        let (source, stored_link) = if let Some(magnet) = (!allow_trackers)
            .then(|| untrusted_magnet_link(&link))
            .flatten()
        {
            let bytes = self.resolve_untrusted_magnet(&magnet).await?;
            let stored = format!(
                "bytes:{}",
                base64::engine::general_purpose::STANDARD.encode(&bytes)
            );
            (AddTorrent::from_bytes(bytes), stored)
        } else {
            (AddTorrent::from_url(link.clone()), link)
        };
        let placement = self.new_placement().await;
        let meta = Meta {
            title: req.title,
            category: req.category,
            poster: req.poster,
            data: req.data,
            owner: req.owner,
            allow_trackers,
            saved_at: None,
        };
        self.add_inner_unguarded(source, stored_link, meta, placement, true, false)
            .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn add_bytes(
        &self,
        bytes: Vec<u8>,
        title: Option<String>,
        category: Option<String>,
        poster: Option<String>,
        data: Option<String>,
        owner: Option<String>,
        allow_trackers: bool,
    ) -> Result<TorrentInfo, ServiceError> {
        let _cache_guard = self.cache_sweep_lock.read().await;
        if bytes.is_empty() {
            return Err(ServiceError::Invalid("empty torrent".into()));
        }
        let _add_slot = self.acquire_add_slot().await?;
        let bytes = sanitize_torrent_bytes(bytes, allow_trackers)?;
        let placement = self.new_placement().await;
        let meta = Meta {
            title,
            category,
            poster,
            data,
            owner,
            allow_trackers,
            saved_at: None,
        };
        let link = format!(
            "bytes:{}",
            base64::engine::general_purpose::STANDARD.encode(&bytes)
        );
        self.add_inner_unguarded(
            AddTorrent::from_bytes(bytes),
            link,
            meta,
            placement,
            true,
            false,
        )
        .await
    }

    async fn update(
        &self,
        hash: &str,
        req: UpdateTorrentRequest,
    ) -> Result<TorrentInfo, ServiceError> {
        let _cache_guard = self.cache_sweep_lock.read().await;
        let lock = self.lifecycle_lock(hash);
        let _guard = lock.lock().await;
        self.ensure_restored_inner(hash).await?;
        let (info, link, cache_dir, allow_trackers) = {
            let mut map = self.torrents.lock().unwrap_or_else(|p| p.into_inner());
            let entry = map.get_mut(hash).ok_or(ServiceError::NotFound)?;
            let mut info = entry.info.clone();
            if let Some(v) = req.title {
                info.title = v;
            }
            if let Some(v) = req.category {
                info.category = v;
            }
            if let Some(v) = req.poster {
                info.poster = v;
            }
            if let Some(v) = req.data {
                info.data = v;
            }
            (
                info,
                entry.link.clone(),
                entry
                    .cache_dir
                    .as_ref()
                    .and_then(|dir| dir.strip_prefix(&self.cache_root).ok())
                    .filter(|relative| !relative.as_os_str().is_empty())
                    .map(|relative| relative.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                entry.allow_trackers,
            )
        };
        // Persist before changing memory so a failed write cannot be
        // acknowledged as a successful update.
        let st = SavedTorrent {
            hash: hash.to_string(),
            link,
            title: info.title.clone(),
            category: info.category.clone(),
            poster: info.poster.clone(),
            data: info.data.clone(),
            cache_dir,
            owner: info.owner.clone(),
            allow_trackers,
            saved_at: info.saved_at,
        };
        self.storage
            .save_torrent(hash, &st)
            .await
            .map_err(ServiceError::Internal)?;
        {
            let mut map = self.torrents.lock().unwrap_or_else(|p| p.into_inner());
            map.get_mut(hash).ok_or(ServiceError::NotFound)?.info = info;
        }
        let map = self.torrents.lock().unwrap_or_else(|p| p.into_inner());
        let entry = map.get(hash).ok_or(ServiceError::NotFound)?;
        Ok(Self::with_stats(entry))
    }

    async fn set_owner(&self, hash: &str, owner: Option<String>) {
        let mut loaded = self.torrents.lock().unwrap_or_else(|p| p.into_inner());
        let mut unloaded = self.unloaded.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(entry) = loaded.get_mut(hash) {
            entry.info.owner = owner.clone();
        }
        if let Some(torrent) = unloaded.get_mut(hash) {
            torrent.info.owner = owner;
        }
    }

    async fn remove(&self, hash: &str) -> Result<(), ServiceError> {
        let _cache_guard = self.cache_sweep_lock.read().await;
        let lock = self.lifecycle_lock(hash);
        let _guard = lock.lock().await;
        if self.is_streaming(hash) {
            return Err(ServiceError::Conflict(
                "torrent is currently being streamed; stop playback before removing it".into(),
            ));
        }
        self.remove_inner(hash).await
    }

    async fn remove_force(&self, hash: &str) -> Result<(), ServiceError> {
        let _cache_guard = self.cache_sweep_lock.read().await;
        let lock = self.lifecycle_lock(hash);
        let _guard = lock.lock().await;
        self.remove_inner(hash).await
    }

    async fn files(&self, hash: &str) -> Result<Vec<FileInfo>, ServiceError> {
        let _cache_guard = self.cache_sweep_lock.read().await;
        let lock = self.lifecycle_lock(hash);
        let _guard = lock.lock().await;
        self.ensure_restored_inner(hash).await?;
        let map = self.torrents.lock().unwrap_or_else(|p| p.into_inner());
        let entry = map.get(hash).ok_or(ServiceError::NotFound)?;
        Ok(Self::with_stats(entry).files)
    }

    async fn open_stream(
        &self,
        hash: &str,
        file_id: usize,
        range: Option<ByteRange>,
    ) -> Result<StreamResponse, ServiceError> {
        let slot = tokio::time::timeout(
            Duration::from_secs(15),
            self.stream_slots.clone().acquire_owned(),
        )
        .await
        .map_err(|_| {
            ServiceError::TooManyRequests("too many active streams; try again shortly".into())
        })?
        .map_err(|_| ServiceError::Internal("stream semaphore closed".into()))?;
        let _cache_guard = self.cache_sweep_lock.read().await;
        let lock = self.lifecycle_lock(hash);
        let _guard = lock.lock().await;
        self.ensure_restored_inner(hash).await?;
        let (handle, lease) = {
            let mut map = self.torrents.lock().unwrap_or_else(|p| p.into_inner());
            let entry = map.get_mut(hash).ok_or(ServiceError::NotFound)?;
            if !entry.info.files.iter().any(|f| f.id == file_id) {
                return Err(ServiceError::NotFound);
            }
            entry.last_used = Instant::now();
            let lease = self.begin_stream(hash);
            (entry.handle.clone(), lease)
        };

        match tokio::time::timeout(STREAM_INIT_TIMEOUT, handle.wait_until_initialized()).await {
            Ok(Ok(())) => {}
            Ok(Err(e)) => {
                return Err(ServiceError::Internal(format!(
                    "torrent did not initialize: {e}"
                )));
            }
            Err(_) => {
                return Err(ServiceError::Upstream(
                    "timed out waiting for torrent data; try again".into(),
                ));
            }
        }

        let file_index = file_id.saturating_sub(1);
        let mut stream =
            tokio::time::timeout(STREAM_OPEN_TIMEOUT, handle.clone().stream(file_index))
                .await
                .map_err(|_| {
                    ServiceError::Upstream("timed out opening the torrent file; try again".into())
                })?
                .map_err(|e| ServiceError::Internal(e.to_string()))?;

        let size = stream.len();

        let range = match range {
            Some(r) => Some(r.resolve(size).ok_or(ServiceError::RangeNotSatisfiable)?),
            None => None,
        };
        if let Some(r) = &range {
            stream
                .seek(tokio::io::SeekFrom::Start(r.start))
                .await
                .map_err(|e| ServiceError::Internal(e.to_string()))?;
        }

        Ok(StreamResponse {
            reader: Box::pin(LeasedReader {
                reader: Box::pin(stream),
                _lease: lease,
                _slot: slot,
            }),
            size,
            range,
        })
    }

    async fn read_file(&self, hash: &str, file_id: usize) -> Result<Vec<u8>, ServiceError> {
        use crate::services::torrent::MAX_SUBTITLE_BYTES;
        let sr = self.open_stream(hash, file_id, None).await?;
        if sr.size > MAX_SUBTITLE_BYTES as u64 {
            return Err(ServiceError::Invalid("subtitle file is too large".into()));
        }
        use tokio::io::AsyncReadExt;
        let mut reader = sr.reader.take(MAX_SUBTITLE_BYTES as u64 + 1);
        let mut buf = Vec::new();
        tokio::time::timeout(SUBTITLE_READ_TIMEOUT, reader.read_to_end(&mut buf))
            .await
            .map_err(|_| {
                ServiceError::Upstream("timed out reading the subtitle file; try again".into())
            })?
            .map_err(|e| ServiceError::Internal(e.to_string()))?;
        if buf.len() > MAX_SUBTITLE_BYTES {
            return Err(ServiceError::Invalid("subtitle file is too large".into()));
        }
        Ok(buf)
    }

    async fn preload(&self, hash: &str, file_id: usize) {
        // Best-effort only: if both preload slots are busy, let playback start
        // without warming the buffer rather than queueing behind slow peers.
        let Ok(_permit) = self.preload_slots.clone().try_acquire_owned() else {
            return;
        };
        let target = {
            let read_ahead = self.settings.read().await.cache.read_ahead_bytes();
            if read_ahead > 0 {
                read_ahead
            } else {
                4 * 1024 * 1024
            }
        };
        if let Ok(sr) = self.open_stream(hash, file_id, None).await {
            let mut reader = sr.reader;
            let _ = tokio::time::timeout(PRELOAD_TIMEOUT, async {
                let mut buf = vec![0u8; 65536];
                use tokio::io::AsyncReadExt;
                let mut total = 0usize;
                while total < target {
                    match reader.read(&mut buf).await {
                        Ok(0) => break,
                        Ok(n) => total += n,
                        Err(_) => break,
                    }
                }
            })
            .await;
        }
    }

    async fn enforce_cache_limit(&self) {
        self.remove_orphaned_cache_dirs().await;
        let limit_mb = self.settings.read().await.cache.size_mb;
        if limit_mb <= 0 {
            return;
        }
        let limit = limit_mb.saturating_mul(1024).saturating_mul(1024) as u64;
        let pinned = match self.storage.pinned_hashes().await {
            Ok(pinned) => pinned,
            Err(e) => {
                // Fail closed: a database error must not make pinned torrents
                // eligible for eviction.
                tracing::warn!("could not load pinned torrents; skipping cache eviction: {e}");
                return;
            }
        };
        let mut skipped = HashSet::new();
        loop {
            let (memory_used, disk_paths, candidates) = {
                let loaded = self.torrents.lock().unwrap_or_else(|p| p.into_inner());
                let unloaded = self.unloaded.lock().unwrap_or_else(|p| p.into_inner());
                let mut memory_used = 0u64;
                let mut disk_paths = Vec::new();
                let mut candidates = Vec::with_capacity(loaded.len());
                for (hash, entry) in loaded.iter() {
                    candidates.push((hash.clone(), entry.last_used));
                    if let Some(dir) = &entry.cache_dir {
                        disk_paths.push(dir.clone());
                    } else {
                        let st = entry.handle.stats();
                        // Account for in-memory overhead (~10%).
                        let base = have_bytes(&st.file_progress, st.progress_bytes);
                        memory_used = memory_used.saturating_add(base.saturating_add(base / 10));
                    }
                }
                for torrent in unloaded.values() {
                    if let Some(dir) = &torrent.cache_dir {
                        disk_paths.push(dir.clone());
                    }
                }
                (memory_used, disk_paths, candidates)
            };
            let disk_used = if disk_paths.is_empty() {
                0
            } else {
                match tokio::task::spawn_blocking(move || {
                    disk_paths.iter().map(|path| disk_usage(path)).sum::<u64>()
                })
                .await
                {
                    Ok(used) => used,
                    Err(e) => {
                        tracing::warn!("could not measure cache usage; skipping eviction: {e}");
                        return;
                    }
                }
            };
            let used = memory_used.saturating_add(disk_used);
            if used <= limit {
                return;
            }
            let mut victim_hash = None;
            let mut victim_time = None;
            for (hash, last_used) in candidates {
                // Eviction is based on recency, not link count: evicted torrents
                // keep their metadata and are restored lazily on next access, so
                // linked library items keep working.
                if !pinned.contains(&hash)
                    && !skipped.contains(&hash)
                    && victim_time.is_none_or(|time| last_used < time)
                {
                    victim_time = Some(last_used);
                    victim_hash = Some(hash);
                }
            }
            let Some(hash) = victim_hash else {
                return;
            };
            tracing::info!(%hash, "evicting torrent to stay within cache limit");
            match self.evict(&hash).await {
                Ok(true) => {}
                Ok(false) => {
                    // Active streams stay loaded; try another candidate.
                    skipped.insert(hash);
                }
                Err(e) => {
                    tracing::warn!(%hash, "could not evict torrent: {e}");
                    return;
                }
            }
        }
    }

    async fn list_viewed(&self, user_id: &str, hash: &str) -> Vec<ViewedEntry> {
        const TTL: Duration = Duration::from_secs(60);
        let key = (user_id.to_string(), hash.to_string());
        // check cache first
        {
            let inmem = self.viewed.lock().unwrap_or_else(|p| p.into_inner());
            if let Some((entries, loaded)) = inmem.get(&key)
                && loaded.elapsed() <= TTL
            {
                return entries.clone();
            }
        }
        // load from storage
        let rows = self.storage.list_viewed(user_id, hash).await;
        let entries: Vec<ViewedEntry> = rows
            .into_iter()
            .map(|(fi, tc, duration, watched)| ViewedEntry {
                hash: hash.to_string(),
                file_index: fi,
                time_code: tc,
                duration,
                watched,
            })
            .collect();
        let mut inmem = self.viewed.lock().unwrap_or_else(|p| p.into_inner());
        inmem.insert(key, (entries.clone(), Instant::now()));
        entries
    }

    async fn list_viewed_many(&self, user_id: &str, hashes: &[String]) -> Vec<ViewedEntry> {
        self.storage
            .list_viewed_many(user_id, hashes)
            .await
            .into_iter()
            .map(
                |(hash, file_index, time_code, duration, watched)| ViewedEntry {
                    hash,
                    file_index,
                    time_code,
                    duration,
                    watched,
                },
            )
            .collect()
    }

    async fn mark_viewed(&self, user_id: &str, entry: ViewedEntry) {
        {
            let mut inmem = self.viewed.lock().unwrap_or_else(|p| p.into_inner());
            // Only update a cache entry that already holds the full list. If it
            // is absent, leave it absent so the next read loads every file from
            // storage instead of caching just this one entry.
            if let Some(v) = inmem.get_mut(&(user_id.to_string(), entry.hash.clone())) {
                let entries = &mut v.0;
                v.1 = Instant::now();
                if let Some(e) = entries
                    .iter_mut()
                    .find(|e| e.file_index == entry.file_index)
                {
                    *e = entry.clone();
                } else {
                    entries.push(entry.clone());
                }
            }
        }
        let _ = self
            .storage
            .mark_viewed(
                user_id,
                &entry.hash,
                entry.file_index,
                entry.time_code,
                entry.duration,
                entry.watched,
            )
            .await;
    }

    async fn unmark_viewed(&self, user_id: &str, hash: &str, file_index: usize) {
        {
            let mut inmem = self.viewed.lock().unwrap_or_else(|p| p.into_inner());
            if let Some(v) = inmem.get_mut(&(user_id.to_string(), hash.to_string())) {
                v.0.retain(|e| e.file_index != file_index);
                v.1 = Instant::now();
            }
        }
        let _ = self.storage.delete_viewed(user_id, hash, file_index).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn untrusted_magnets_drop_trackers() {
        let link = "magnet:?xt=urn:btih:1adeaf7ecdac21b745d061f3c11e70cfb8ae2b16&tr=https%3A%2F%2Finternal.example%2Fannounce&dn=clip";
        let sanitized = sanitize_magnet_link(link, false);
        assert_eq!(
            crate::services::torrent::info_hash_from_link(&sanitized).as_deref(),
            Some("1adeaf7ecdac21b745d061f3c11e70cfb8ae2b16")
        );
        assert!(!sanitized.to_ascii_lowercase().contains("tr="));
        assert_eq!(sanitize_magnet_link(link, true), link);
    }

    #[test]
    fn validates_torrent_metadata_limits() {
        assert!(validate_torrent_bytes(b"not bencode").is_err());
        assert!(validate_torrent_bytes(&test_torrent()).is_ok());
        let sanitized = sanitize_torrent_bytes(test_torrent(), false).unwrap();
        assert!(validate_torrent_bytes(&sanitized).is_ok());
        let oversized = vec![0u8; crate::services::torrent::MAX_TORRENT_METADATA_BYTES + 1];
        assert!(validate_torrent_bytes(&oversized).is_err());
    }

    fn bencode_bytes(value: &[u8]) -> Vec<u8> {
        let mut out = format!("{}:", value.len()).into_bytes();
        out.extend_from_slice(value);
        out
    }

    fn torrent_with_tracker_and_unknown_info(piece_length: u32) -> Vec<u8> {
        let mut out = b"d8:announce".to_vec();
        out.extend(bencode_bytes(b"http://127.0.0.1:1/announce"));
        out.extend(b"4:infod6:lengthi1e4:name1:a12:piece lengthi");
        out.extend(piece_length.to_string().bytes());
        out.extend(b"e6:pieces20:");
        out.extend([0u8; 20]);
        out.extend(b"7:privatei0e7:unknown1:xee");
        out
    }

    #[test]
    fn sanitizing_trackers_preserves_the_raw_info_dictionary() {
        let original = torrent_with_tracker_and_unknown_info(16384);
        let before_hash = librqbit_core::torrent_metainfo::torrent_from_bytes(&original)
            .unwrap()
            .info_hash;
        let sanitized = sanitize_torrent_bytes(original, false).unwrap();
        let after = librqbit_core::torrent_metainfo::torrent_from_bytes(&sanitized).unwrap();
        assert_eq!(before_hash, after.info_hash);
        assert!(!sanitized.windows(8).any(|window| window == b"8:announce"));
    }

    #[test]
    fn zero_piece_length_is_a_validation_error_not_a_panic() {
        assert!(validate_torrent_bytes(&torrent_with_tracker_and_unknown_info(0)).is_err());
    }

    #[test]
    fn cache_names_must_be_single_safe_components() {
        assert!(safe_cache_name("12345678-abcd"));
        for invalid in ["", ".", "..", "../outside", "a/b", "a\\b", "a..b"] {
            assert!(!safe_cache_name(invalid), "{invalid}");
        }
    }

    #[test]
    fn sweep_spares_saved_and_in_flight_folders() {
        let saved: HashSet<String> = ["saved".to_string()].into();
        let placing: HashSet<String> = ["new".to_string()].into();
        assert!(!sweepable("saved", &saved, &placing));
        assert!(!sweepable("new", &saved, &placing));
        assert!(sweepable("stale", &saved, &placing));
    }

    fn test_torrent() -> Vec<u8> {
        let mut info = b"d6:lengthi5e4:name4:test12:piece lengthi16384e6:pieces20:".to_vec();
        info.extend_from_slice(&[0; 20]);
        info.push(b'e');
        let mut torrent = b"d4:info".to_vec();
        torrent.extend_from_slice(&info);
        torrent.push(b'e');
        torrent
    }

    async fn test_service(
        dir: &std::path::Path,
        use_disk: bool,
    ) -> (LibrqbitTorrentService, Arc<Storage>) {
        let storage = Arc::new(Storage::new(&dir.join("ferocast.db")).await.unwrap());
        let mut settings = AppSettings::default();
        settings.cache.use_disk = use_disk;
        let service = LibrqbitTorrentService::new(
            dir.join("cache"),
            storage.clone(),
            Arc::new(RwLock::new(settings)),
        )
        .await
        .unwrap();
        (service, storage)
    }

    #[tokio::test]
    async fn legacy_untrusted_bytes_are_sanitized_on_restore() {
        use base64::Engine;
        let dir = tempfile::tempdir().unwrap();
        let (service, storage) = test_service(dir.path(), false).await;
        let bytes = torrent_with_tracker_and_unknown_info(16384);
        let hash = librqbit_core::torrent_metainfo::torrent_from_bytes(&bytes)
            .unwrap()
            .info_hash
            .as_string();
        let link = format!(
            "bytes:{}",
            base64::engine::general_purpose::STANDARD.encode(&bytes)
        );
        storage
            .save_torrent(
                &hash,
                &SavedTorrent {
                    hash: hash.clone(),
                    link,
                    title: "legacy".into(),
                    category: String::new(),
                    poster: String::new(),
                    data: String::new(),
                    cache_dir: String::new(),
                    owner: Some("user".into()),
                    allow_trackers: false,
                    saved_at: 0,
                },
            )
            .await
            .unwrap();

        let restored = service
            .restore(storage.get_torrent(&hash).await.unwrap())
            .await
            .unwrap();
        assert_eq!(restored.hash, hash);
        let saved = storage.get_torrent(&restored.hash).await.unwrap();
        assert!(!saved.allow_trackers);
        assert!(!saved.link.contains("announce"));
    }

    #[tokio::test]
    async fn legacy_untrusted_urls_are_not_fetched_on_restore() {
        let dir = tempfile::tempdir().unwrap();
        let (service, storage) = test_service(dir.path(), false).await;
        storage
            .save_torrent(
                "legacy-url",
                &SavedTorrent {
                    hash: "legacy-url".into(),
                    link: "http://169.254.169.254/latest/meta-data".into(),
                    title: "legacy".into(),
                    category: String::new(),
                    poster: String::new(),
                    data: String::new(),
                    cache_dir: String::new(),
                    owner: Some("user".into()),
                    allow_trackers: false,
                    saved_at: 0,
                },
            )
            .await
            .unwrap();
        assert!(
            service
                .restore(storage.get_torrent("legacy-url").await.unwrap())
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn eviction_keeps_disk_placement_and_restores_lazily() {
        let dir = tempfile::tempdir().unwrap();
        let (service, storage) = test_service(dir.path(), true).await;
        let info = service
            .add_bytes(
                test_torrent(),
                Some("test".into()),
                None,
                None,
                None,
                None,
                true,
            )
            .await
            .unwrap();
        let saved = storage.get_torrent(&info.hash).await.unwrap();
        assert!(!saved.cache_dir.is_empty());
        service
            .update(
                &info.hash,
                UpdateTorrentRequest {
                    title: Some("renamed".into()),
                    category: None,
                    poster: None,
                    data: None,
                },
            )
            .await
            .unwrap();
        let saved = storage.get_torrent(&info.hash).await.unwrap();
        assert_eq!(saved.title, "renamed");
        assert!(!saved.cache_dir.contains('/') && !saved.cache_dir.contains('\\'));
        let cache_dir = dir.path().join("cache").join(&saved.cache_dir);
        std::fs::write(cache_dir.join("payload"), vec![0; 2 * 1024 * 1024]).unwrap();
        service.settings.write().await.cache.size_mb = 1;

        service.enforce_cache_limit().await;
        assert!(service.unloaded.lock().unwrap().contains_key(&info.hash));
        assert!(cache_dir.is_dir());
        assert_eq!(std::fs::read_dir(&cache_dir).unwrap().count(), 0);
        let listed = service.list().await;
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].state, "unloaded");
        assert_eq!(listed[0].downloaded, 0);

        // Even if the folder disappears later, restore must reuse its saved
        // disk placement instead of silently switching to volatile memory.
        std::fs::remove_dir_all(&cache_dir).unwrap();
        let restored = service.get(&info.hash).await.unwrap();
        assert_eq!(restored.hash, info.hash);
        assert!(cache_dir.is_dir());
        let saved_after = storage.get_torrent(&info.hash).await.unwrap();
        assert_eq!(saved_after.cache_dir, saved.cache_dir);
        assert!(
            service
                .torrents
                .lock()
                .unwrap()
                .get(&info.hash)
                .unwrap()
                .cache_dir
                .as_ref()
                .unwrap()
                .ends_with(&saved.cache_dir)
        );
    }

    #[tokio::test]
    async fn removing_a_missing_torrent_is_idempotent() {
        let dir = tempfile::tempdir().unwrap();
        let (service, _storage) = test_service(dir.path(), false).await;
        service.remove("missing").await.unwrap();
        service.remove_force("missing").await.unwrap();
    }

    #[tokio::test]
    async fn eviction_skips_active_streams_and_forced_removal_cleans_up() {
        let dir = tempfile::tempdir().unwrap();
        let (service, storage) = test_service(dir.path(), true).await;
        let info = service
            .add_bytes(
                test_torrent(),
                Some("test".into()),
                None,
                None,
                None,
                None,
                true,
            )
            .await
            .unwrap();
        let saved = storage.get_torrent(&info.hash).await.unwrap();
        let cache_dir = dir.path().join("cache").join(&saved.cache_dir);
        let stream = service.open_stream(&info.hash, 1, None).await.unwrap();
        assert!(!service.evict(&info.hash).await.unwrap());
        assert!(service.torrents.lock().unwrap().contains_key(&info.hash));

        // Simulate the database half of user deletion. The orphan sweep must not
        // remove cache data that is still owned by live service state.
        storage.delete_torrent(&info.hash).await.unwrap();
        service.remove_orphaned_cache_dirs().await;
        assert!(cache_dir.is_dir());
        assert!(matches!(
            service.remove(&info.hash).await,
            Err(ServiceError::Conflict(_))
        ));
        service.remove_force(&info.hash).await.unwrap();
        assert!(storage.get_torrent(&info.hash).await.is_none());
        assert!(!cache_dir.exists());
        assert!(!service.torrents.lock().unwrap().contains_key(&info.hash));
        drop(stream);
        assert!(!service.is_streaming(&info.hash));
    }
}
