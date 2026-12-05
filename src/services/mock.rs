use async_trait::async_trait;
use std::collections::HashMap;
use std::sync::Mutex;
// (no cursor import)

use crate::error::ServiceError;
use crate::models::{
    AddTorrentRequest, ByteRange, FileInfo, StreamResponse, TorrentInfo, UpdateTorrentRequest,
    ViewedEntry,
};
use crate::services::torrent::TorrentService;

pub struct MockTorrentService {
    torrents: Mutex<HashMap<String, TorrentInfo>>,
    viewed: Mutex<HashMap<(String, String), Vec<ViewedEntry>>>,
}

impl MockTorrentService {
    pub fn new() -> Self {
        Self {
            torrents: Mutex::new(HashMap::new()),
            viewed: Mutex::new(HashMap::new()),
        }
    }

    fn hash_for(link: &str) -> String {
        // Real info hashes are read from the link, as the real service does.
        if let Some(hash) = crate::services::torrent::info_hash_from_link(link) {
            return hash;
        }
        // Treat a hash embedded in a .torrent URL as resolved metadata, like
        // the real service does after downloading the file.
        if let Ok(parsed) = url::Url::parse(link)
            && let Some(hash) = parsed.path_segments().and_then(|mut segments| {
                segments.find_map(|segment| {
                    let stem = segment.strip_suffix(".torrent").unwrap_or(segment);
                    (stem.len() == 40 && stem.bytes().all(|b| b.is_ascii_hexdigit()))
                        .then(|| stem.to_ascii_lowercase())
                })
            })
        {
            return hash;
        }
        // Deterministic-ish mock hash from link length/content.
        format!("{:x}", md5_like(link))
    }
}

impl Default for MockTorrentService {
    fn default() -> Self {
        Self::new()
    }
}

fn md5_like(s: &str) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in s.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

#[async_trait]
impl TorrentService for MockTorrentService {
    async fn list(&self) -> Vec<TorrentInfo> {
        self.torrents
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .values()
            .cloned()
            .collect()
    }

    async fn get(&self, hash: &str) -> Option<TorrentInfo> {
        self.torrents
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(hash)
            .cloned()
    }

    async fn add(&self, req: AddTorrentRequest) -> Result<TorrentInfo, ServiceError> {
        if req.link.trim().is_empty() {
            return Err(ServiceError::Invalid("link is empty".into()));
        }
        let hash = Self::hash_for(&req.link);
        if let Some(existing) = self.get(&hash).await {
            return Ok(existing);
        }
        let title = req.title.unwrap_or_else(|| req.link.clone());
        let info = TorrentInfo {
            hash: hash.clone(),
            title,
            category: req.category.unwrap_or_default(),
            poster: req.poster.unwrap_or_default(),
            data: req.data.unwrap_or_default(),
            owner: req.owner,
            size: 1024,
            downloaded: 1024,
            finished: true,
            files: vec![FileInfo {
                id: 1,
                path: "video.mkv".into(),
                length: 1024,
                downloaded: 0,
            }],
            peers: 0,
            seeds: 0,
            download_speed_mbps: 0.0,
            upload_speed_mbps: 0.0,
            state: "live".into(),
            saved_at: 0,
        };
        self.torrents
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(hash, info.clone());
        Ok(info)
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
        _allow_trackers: bool,
    ) -> Result<TorrentInfo, ServiceError> {
        if bytes.is_empty() {
            return Err(ServiceError::Invalid("empty torrent".into()));
        }
        let hash = format!("{:x}", md5_like(&String::from_utf8_lossy(&bytes)));
        if let Some(existing) = self.get(&hash).await {
            return Ok(existing);
        }
        let info = TorrentInfo {
            hash: hash.clone(),
            title: title.unwrap_or_else(|| "uploaded".into()),
            category: category.unwrap_or_default(),
            poster: poster.unwrap_or_default(),
            data: data.unwrap_or_default(),
            owner,
            size: bytes.len() as u64,
            downloaded: bytes.len() as u64,
            finished: true,
            files: vec![FileInfo {
                id: 1,
                path: "file.bin".into(),
                length: bytes.len() as u64,
                downloaded: 0,
            }],
            peers: 0,
            seeds: 0,
            download_speed_mbps: 0.0,
            upload_speed_mbps: 0.0,
            state: "live".into(),
            saved_at: 0,
        };
        self.torrents
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(hash, info.clone());
        Ok(info)
    }

    async fn update(
        &self,
        hash: &str,
        req: UpdateTorrentRequest,
    ) -> Result<TorrentInfo, ServiceError> {
        let mut map = self.torrents.lock().unwrap_or_else(|p| p.into_inner());
        let t = map.get_mut(hash).ok_or(ServiceError::NotFound)?;
        if let Some(v) = req.title {
            t.title = v;
        }
        if let Some(v) = req.category {
            t.category = v;
        }
        if let Some(v) = req.poster {
            t.poster = v;
        }
        if let Some(v) = req.data {
            t.data = v;
        }
        Ok(t.clone())
    }

    async fn set_owner(&self, hash: &str, owner: Option<String>) {
        if let Some(t) = self
            .torrents
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get_mut(hash)
        {
            t.owner = owner;
        }
    }

    async fn remove(&self, hash: &str) -> Result<(), ServiceError> {
        if self
            .torrents
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(hash)
            .is_none()
        {
            return Err(ServiceError::NotFound);
        }
        Ok(())
    }

    async fn files(&self, hash: &str) -> Result<Vec<FileInfo>, ServiceError> {
        let map = self.torrents.lock().unwrap_or_else(|p| p.into_inner());
        let t = map.get(hash).ok_or(ServiceError::NotFound)?;
        Ok(t.files.clone())
    }

    async fn read_file(&self, hash: &str, file_id: usize) -> Result<Vec<u8>, ServiceError> {
        let map = self.torrents.lock().unwrap_or_else(|p| p.into_inner());
        let t = map.get(hash).ok_or(ServiceError::NotFound)?;
        let file = t
            .files
            .iter()
            .find(|f| f.id == file_id)
            .ok_or(ServiceError::NotFound)?;
        if file.length > crate::services::torrent::MAX_SUBTITLE_BYTES as u64 {
            return Err(ServiceError::Invalid("subtitle file is too large".into()));
        }
        Ok(vec![0u8; 16])
    }

    async fn open_stream(
        &self,
        hash: &str,
        file_id: usize,
        range: Option<ByteRange>,
    ) -> Result<StreamResponse, ServiceError> {
        let map = self.torrents.lock().unwrap_or_else(|p| p.into_inner());
        let t = map.get(hash).ok_or(ServiceError::NotFound)?;
        let file = t
            .files
            .iter()
            .find(|f| f.id == file_id)
            .ok_or(ServiceError::NotFound)?;
        let data = vec![0u8; file.length as usize];
        let size = file.length;
        let (start, end) = match range {
            Some(r) => {
                let r = r.resolve(size).ok_or(ServiceError::RangeNotSatisfiable)?;
                (r.start, r.end)
            }
            None => (0, size.saturating_sub(1)),
        };
        let slice = if size == 0 {
            Vec::new()
        } else {
            data[start as usize..=end as usize].to_vec()
        };
        let (mut writer, reader) = tokio::io::duplex(64 * 1024);
        tokio::spawn(async move {
            use tokio::io::AsyncWriteExt;
            let _ = writer.write_all(&slice).await;
        });
        let sr = if range.is_some() {
            Some(crate::models::StreamRange { start, end })
        } else {
            None
        };
        Ok(StreamResponse {
            reader: Box::pin(reader),
            size,
            range: sr,
        })
    }

    async fn list_viewed(&self, user_id: &str, hash: &str) -> Vec<ViewedEntry> {
        self.viewed
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(&(user_id.to_string(), hash.to_string()))
            .cloned()
            .unwrap_or_default()
    }

    async fn mark_viewed(&self, user_id: &str, entry: ViewedEntry) {
        let mut map = self.viewed.lock().unwrap_or_else(|p| p.into_inner());
        let v = map
            .entry((user_id.to_string(), entry.hash.clone()))
            .or_default();
        if let Some(e) = v.iter_mut().find(|e| e.file_index == entry.file_index) {
            *e = entry;
        } else {
            v.push(entry);
        }
    }

    async fn unmark_viewed(&self, user_id: &str, hash: &str, file_index: usize) {
        let mut map = self.viewed.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(v) = map.get_mut(&(user_id.to_string(), hash.to_string())) {
            v.retain(|e| e.file_index != file_index);
        }
    }
}
