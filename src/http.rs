use crate::models::ProxySettings;
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

type ClientKey = (String, String, u64);
static CLIENTS: LazyLock<Mutex<HashMap<ClientKey, reqwest::Client>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
const MAX_CACHED_CLIENTS: usize = 8;
/// Metadata APIs return small JSON/RSS documents. Cap the body so a
/// misconfigured or hostile upstream cannot grow the process without bound.
pub const MAX_UPSTREAM_RESPONSE_BYTES: usize = 8 * 1024 * 1024;

/// HTTP client for TMDB and Torznab requests. Uses the proxy only in "all" mode.
///
/// Clients are cached per proxy configuration and timeout so callers with
/// different requirements (such as the updater) share compatible pools.
pub fn client(proxy: &ProxySettings) -> Result<reqwest::Client, reqwest::Error> {
    client_with_timeout(proxy, Duration::from_secs(30))
}

/// Client used for untrusted .torrent URLs. Redirects are disabled so every
/// destination is checked by the caller rather than followed silently.
pub fn torrent_metadata_client(proxy: &ProxySettings) -> Result<reqwest::Client, reqwest::Error> {
    let timeout = Duration::from_secs(30);
    let mut builder = reqwest::Client::builder()
        .timeout(timeout)
        .connect_timeout(Duration::from_secs(10).min(timeout))
        .redirect(reqwest::redirect::Policy::none());
    let url = proxy.url.trim();
    if proxy.mode == "all" && !url.is_empty() {
        let proxy = reqwest::Proxy::all(url)?;
        builder = builder.proxy(proxy);
    }
    builder.build()
}

pub fn client_with_timeout(
    proxy: &ProxySettings,
    timeout: Duration,
) -> Result<reqwest::Client, reqwest::Error> {
    let key = (
        proxy.mode.trim().to_string(),
        proxy.url.trim().to_string(),
        timeout.as_secs(),
    );
    {
        let guard = CLIENTS.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(c) = guard.get(&key) {
            return Ok(c.clone());
        }
    }
    let mut builder = reqwest::Client::builder()
        .timeout(timeout)
        .connect_timeout(Duration::from_secs(10).min(timeout));
    let url = proxy.url.trim();
    if proxy.mode == "all" && !url.is_empty() {
        // A malformed proxy URL must not silently become a direct connection.
        builder = builder.proxy(reqwest::Proxy::all(url)?);
    }
    let c = builder.build()?;
    let mut guard = CLIENTS.lock().unwrap_or_else(|p| p.into_inner());
    // Proxy settings change rarely. Bound historical configurations so their
    // connection pools cannot accumulate forever; existing clones stay valid.
    if guard.len() >= MAX_CACHED_CLIENTS {
        guard.clear();
    }
    Ok(guard.entry(key).or_insert(c).clone())
}

/// Reads a response body as text while enforcing a byte limit.
pub async fn response_text_limited(
    mut response: reqwest::Response,
    max: usize,
    label: &str,
) -> Result<String, String> {
    if let Some(length) = response.content_length()
        && length > max as u64
    {
        return Err(format!("{label} is too large ({length} bytes)"));
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|e| format!("{label} read failed: {}", e.without_url()))?
    {
        if bytes.len().saturating_add(chunk.len()) > max {
            return Err(format!("{label} exceeds the {max}-byte limit"));
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}
