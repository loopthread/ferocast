use async_trait::async_trait;
use std::collections::BTreeMap;
use tokio::io::AsyncRead;

use crate::error::ServiceError;
use crate::models::{
    AddTorrentRequest, ByteRange, FileInfo, StreamResponse, TorrentInfo, UpdateTorrentRequest,
    ViewedEntry,
};

/// Maximum accepted .torrent metadata size. This matches Axum's default
/// multipart limit and keeps URL downloads bounded as well.
pub const MAX_TORRENT_METADATA_BYTES: usize = 2 * 1024 * 1024;
/// A compact metainfo file can still declare a huge number of files. Keep the
/// file list and per-torrent open descriptors within a practical bound.
pub const MAX_TORRENT_FILES: usize = 512;
/// Subtitle conversion needs the whole file in memory, so cap it explicitly.
pub const MAX_SUBTITLE_BYTES: usize = 5 * 1024 * 1024;

#[async_trait]
pub trait TorrentService: Send + Sync {
    async fn list(&self) -> Vec<TorrentInfo>;
    async fn get(&self, hash: &str) -> Option<TorrentInfo>;
    async fn add(&self, req: AddTorrentRequest) -> Result<TorrentInfo, ServiceError>;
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
    ) -> Result<TorrentInfo, ServiceError>;
    async fn update(
        &self,
        hash: &str,
        req: UpdateTorrentRequest,
    ) -> Result<TorrentInfo, ServiceError>;
    async fn read_file(&self, hash: &str, file_id: usize) -> Result<Vec<u8>, ServiceError>;
    async fn preload(&self, _hash: &str, _file_id: usize) {}
    async fn enforce_cache_limit(&self) {}
    async fn set_owner(&self, hash: &str, owner: Option<String>);
    async fn remove(&self, hash: &str) -> Result<(), ServiceError>;
    /// Removes a torrent even if it has an active stream. Intended for cleanup
    /// after the owning user has already been deleted.
    async fn remove_force(&self, hash: &str) -> Result<(), ServiceError> {
        self.remove(hash).await
    }
    async fn files(&self, hash: &str) -> Result<Vec<FileInfo>, ServiceError>;
    async fn open_stream(
        &self,
        hash: &str,
        file_id: usize,
        range: Option<ByteRange>,
    ) -> Result<StreamResponse, ServiceError>;
    async fn list_viewed(&self, user_id: &str, hash: &str) -> Vec<ViewedEntry>;
    /// Batch form used by continue-watching. The default preserves service
    /// behavior for implementations that only have a per-torrent lookup.
    async fn list_viewed_many(&self, user_id: &str, hashes: &[String]) -> Vec<ViewedEntry> {
        let mut out = Vec::new();
        for hash in hashes {
            out.extend(self.list_viewed(user_id, hash).await);
        }
        out
    }
    async fn mark_viewed(&self, user_id: &str, entry: ViewedEntry);
    async fn unmark_viewed(&self, user_id: &str, hash: &str, file_index: usize);
}

// Re-export for convenience.
pub type DynTorrentService = dyn TorrentService;

// Helper to box async readers.
pub fn box_reader<R>(r: R) -> std::pin::Pin<Box<dyn AsyncRead + Send>>
where
    R: AsyncRead + Send + 'static,
{
    Box::pin(r)
}

// Keep a type alias for settings storage if needed.
pub type SettingsMap = BTreeMap<String, String>;

/// The 40-character hex info hash named by a bare hash or a `magnet:` link,
/// lowercased. None for anything else, including base32 magnet hashes.
pub fn info_hash_from_link(link: &str) -> Option<String> {
    let link = link.trim();
    let owned_candidate;
    let candidate = if link
        .get(..7)
        .is_some_and(|s| s.eq_ignore_ascii_case("magnet:"))
    {
        let parsed = url::Url::parse(link).ok()?;
        let xt = parsed
            .query_pairs()
            .find(|(key, _)| key.eq_ignore_ascii_case("xt"))?
            .1
            .into_owned();
        let lower = xt.to_ascii_lowercase();
        let start = lower.find("urn:btih:")? + "urn:btih:".len();
        owned_candidate = xt[start..].to_string();
        owned_candidate.as_str()
    } else {
        link
    };
    if candidate.len() == 40 && candidate.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Some(candidate.to_ascii_lowercase());
    }
    decode_base32_info_hash(candidate)
}

fn decode_base32_info_hash(candidate: &str) -> Option<String> {
    if candidate.len() != 32 {
        return None;
    }
    let mut bytes = Vec::with_capacity(20);
    let mut accumulator = 0u64;
    let mut bits = 0u32;
    for byte in candidate.bytes() {
        let value = match byte.to_ascii_uppercase() {
            b'A'..=b'Z' => byte.to_ascii_uppercase() - b'A',
            b'2'..=b'7' => byte.to_ascii_uppercase() - b'2' + 26,
            _ => return None,
        };
        accumulator = (accumulator << 5) | u64::from(value);
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            bytes.push((accumulator >> bits) as u8);
            accumulator &= (1u64 << bits) - 1;
        }
    }
    if bytes.len() != 20 || accumulator != 0 {
        return None;
    }
    let mut out = String::with_capacity(40);
    for byte in bytes {
        use std::fmt::Write;
        let _ = write!(&mut out, "{byte:02x}");
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::info_hash_from_link;

    const HASH: &str = "1ADEAF7ECDAC21B745D061F3C11E70CFB8AE2B16";

    #[test]
    fn reads_bare_and_magnet_hashes() {
        let want = Some(HASH.to_ascii_lowercase());
        assert_eq!(info_hash_from_link(HASH), want);
        assert_eq!(info_hash_from_link(&format!("  {HASH}  ")), want);
        assert_eq!(
            info_hash_from_link(&format!("magnet:?xt=urn:btih:{HASH}&dn=clip")),
            want
        );
        assert_eq!(
            info_hash_from_link(&format!("MAGNET:?XT=URN:BTIH:{HASH}")),
            want
        );
    }

    #[test]
    fn reads_base32_magnet_hashes() {
        assert_eq!(
            info_hash_from_link("magnet:?xt=urn:btih:DLPK67WNVQQ3OROQMHZ4CHTQZ64K4KYW"),
            Some(HASH.to_ascii_lowercase())
        );
    }

    #[test]
    fn ignores_other_links() {
        assert_eq!(info_hash_from_link("https://example.com/a.torrent"), None);
        assert_eq!(info_hash_from_link("magnet:?dn=no-hash"), None);
        assert_eq!(info_hash_from_link("1adeaf7e"), None);
        assert_eq!(info_hash_from_link(&format!("{HASH}z")), None);
    }
}
