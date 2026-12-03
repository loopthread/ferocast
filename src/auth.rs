use argon2::password_hash::{SaltString, rand_core::OsRng};
use argon2::{Argon2, PasswordHash, PasswordHasher, PasswordVerifier};
use axum::{
    body::Body,
    extract::{ConnectInfo, State},
    http::{HeaderMap, Request, StatusCode, header},
    middleware::Next,
    response::{IntoResponse, Response},
};
use base64::Engine;
use sha2::{Digest, Sha256};
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::LazyLock;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::error::ServiceError;
use crate::state::AppState;

#[derive(Clone, Debug)]
pub struct CurrentUser {
    pub username: String,
    pub role: String,
}

pub fn hash_password(password: &str) -> Result<String, String> {
    let salt = SaltString::generate(&mut OsRng);
    Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .map(|h| h.to_string())
        .map_err(|e| e.to_string())
}

pub fn verify_password(hash: &str, password: &str) -> bool {
    PasswordHash::new(hash)
        .map(|parsed| {
            Argon2::default()
                .verify_password(password.as_bytes(), &parsed)
                .is_ok()
        })
        .unwrap_or(false)
}

/// Argon2 is deliberately expensive. Running it on an async worker can stall
/// every request on that thread, so all request-path hashing goes through the
/// blocking pool. The semaphore also keeps a login flood from filling the
/// blocking pool with memory-hungry Argon2 jobs.
const MAX_CONCURRENT_PASSWORD_JOBS: usize = 4;
static PASSWORD_JOBS: LazyLock<tokio::sync::Semaphore> =
    LazyLock::new(|| tokio::sync::Semaphore::new(MAX_CONCURRENT_PASSWORD_JOBS));

pub async fn hash_password_blocking(password: &str) -> Result<String, String> {
    let password = password.to_string();
    let _permit = PASSWORD_JOBS
        .acquire()
        .await
        .map_err(|_| "password hashing is unavailable".to_string())?;
    tokio::task::spawn_blocking(move || hash_password(&password))
        .await
        .map_err(|e| format!("password hashing task failed: {e}"))?
}

pub async fn verify_password_blocking(hash: &str, password: &str) -> bool {
    let hash = hash.to_string();
    let password = password.to_string();
    let Ok(_permit) = PASSWORD_JOBS.acquire().await else {
        return false;
    };
    tokio::task::spawn_blocking(move || verify_password(&hash, &password))
        .await
        .unwrap_or(false)
}

const BASIC_CACHE_TTL: Duration = Duration::from_secs(60);

// Only successful verifications are cached. The key is a SHA-256 digest of the
// stored hash and the supplied password, so the raw password is never retained
// and a changed stored hash can never match an old entry.
type BasicCache = HashMap<(String, [u8; 32]), Instant>;

fn basic_cache_key(username: &str, stored_hash: &str, password: &str) -> (String, [u8; 32]) {
    let mut digest = Sha256::new();
    digest.update(stored_hash.as_bytes());
    digest.update([0u8]);
    digest.update(password.as_bytes());
    (username.to_string(), digest.finalize().into())
}

static BASIC_CACHE: LazyLock<Mutex<BasicCache>> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// Forgets cached Basic-auth results for a user, so a changed password takes
/// effect immediately instead of after the cache entry expires.
pub fn clear_basic_cache(username: &str) {
    let mut guard = BASIC_CACHE.lock().unwrap_or_else(|p| p.into_inner());
    guard.retain(|(user, _), _| user != username);
}

/// Lifetime of a per-file stream link. Playback re-checks the token on every
/// range request, so this must outlast a long film.
pub const STREAM_TOKEN_TTL: Duration = Duration::from_secs(12 * 60 * 60);

#[derive(Clone)]
struct StreamGrant {
    username: String,
    hash: String,
    file_id: usize,
    expires: Instant,
}

struct StreamGrantStore {
    grants: HashMap<String, StreamGrant>,
    expirations: BinaryHeap<Reverse<(Instant, String)>>,
    per_user: HashMap<String, usize>,
}

fn decrement_grant_count(counts: &mut HashMap<String, usize>, username: &str) {
    if let Some(count) = counts.get_mut(username) {
        *count = count.saturating_sub(1);
        if *count == 0 {
            counts.remove(username);
        }
    }
}

impl StreamGrantStore {
    fn new() -> Self {
        Self {
            grants: HashMap::new(),
            expirations: BinaryHeap::new(),
            per_user: HashMap::new(),
        }
    }

    /// Remove only grants whose expiration is due. The heap keeps this
    /// amortized O(log n), rather than scanning every grant on each range request.
    fn prune_expired(&mut self, now: Instant) {
        while self
            .expirations
            .peek()
            .is_some_and(|Reverse((expires, _))| *expires <= now)
        {
            let Some(Reverse((_, token))) = self.expirations.pop() else {
                break;
            };
            if self.grants.get(&token).is_some_and(|g| g.expires <= now)
                && let Some(grant) = self.grants.remove(&token)
            {
                decrement_grant_count(&mut self.per_user, &grant.username);
            }
        }
    }

    fn insert(
        &mut self,
        token: String,
        grant: StreamGrant,
        limit: usize,
    ) -> Result<(), ServiceError> {
        self.prune_expired(Instant::now());
        if self.grants.len() >= limit
            || self.per_user.get(&grant.username).copied().unwrap_or(0)
                >= MAX_STREAM_GRANTS_PER_USER
        {
            return Err(ServiceError::TooManyRequests(
                "too many active stream links; try again after existing links expire".into(),
            ));
        }
        *self.per_user.entry(grant.username.clone()).or_default() += 1;
        self.expirations
            .push(Reverse((grant.expires, token.clone())));
        self.grants.insert(token, grant);
        Ok(())
    }

    fn user(&self, token: &str, path: &str, now: Instant) -> Option<String> {
        let grant = self.grants.get(token)?;
        if grant.expires <= now || path != format!("/stream/{}/{}", grant.hash, grant.file_id) {
            return None;
        }
        Some(grant.username.clone())
    }
}

// In memory only: stream links stop working after a restart.
static STREAM_GRANTS: LazyLock<Mutex<StreamGrantStore>> =
    LazyLock::new(|| Mutex::new(StreamGrantStore::new()));

/// Hard cap on live stream grants so a flood of playlist requests can't grow
/// the in-memory map without bound. New links are rejected at the cap instead
/// of revoking still-valid links belonging to active streams.
const MAX_STREAM_GRANTS: usize = 100_000;
/// No single account can reserve the process-wide pool for everyone else.
const MAX_STREAM_GRANTS_PER_USER: usize = 10_000;

pub fn try_mint_stream_token(
    username: &str,
    hash: &str,
    file_id: usize,
) -> Result<String, ServiceError> {
    let token = uuid::Uuid::new_v4().to_string();
    let mut store = STREAM_GRANTS.lock().unwrap_or_else(|p| p.into_inner());
    store.insert(
        token.clone(),
        StreamGrant {
            username: username.to_string(),
            hash: hash.to_string(),
            file_id,
            expires: Instant::now() + STREAM_TOKEN_TTL,
        },
        MAX_STREAM_GRANTS,
    )?;
    Ok(token)
}

/// Returns the user a stream token was minted for, but only when `path` is the
/// exact stream URL that token was issued for.
fn stream_grant_user(token: &str, path: &str) -> Option<String> {
    let now = Instant::now();
    let mut store = STREAM_GRANTS.lock().unwrap_or_else(|p| p.into_inner());
    store.prune_expired(now);
    store.user(token, path, now)
}

const ADMIN_PATHS: &[&str] = &[
    "/api/v1/auth/users",
    "/api/v1/settings",
    "/api/v1/torznab/test",
    "/api/v1/tmdb/settings",
    "/api/v1/tmdb/cache",
    "/api/v1/updates/check",
    "/api/v1/admin",
];

fn is_admin_path(path: &str) -> bool {
    ADMIN_PATHS.iter().any(|p| path.starts_with(p))
}

/// Resolves the caller's identity. `Err` means the caller is rate limited and
/// must be rejected before any password check runs.
async fn current_user(
    state: &AppState,
    header_val: &str,
    query_token: Option<String>,
    client: IpAddr,
) -> Result<Option<CurrentUser>, StatusCode> {
    let token = header_val
        .strip_prefix("Bearer ")
        .map(str::to_string)
        .or(query_token);
    if let Some(tok) = token {
        let Some((username, role)) = state.storage.session_identity(&tok).await else {
            return Ok(None);
        };
        return Ok(Some(CurrentUser { username, role }));
    }

    let Some(creds) = header_val.strip_prefix("Basic ") else {
        return Ok(None);
    };
    let Some(decoded) = base64::engine::general_purpose::STANDARD
        .decode(creds)
        .ok()
        .and_then(|b| String::from_utf8(b).ok())
    else {
        return Ok(None);
    };
    let Some((user, pass)) = decoded.split_once(':') else {
        return Ok(None);
    };

    let key = format!("basic:{client}:{user}");
    if !crate::handlers::auth::check_rate_limit(&key) {
        return Err(StatusCode::TOO_MANY_REQUESTS);
    }
    let Some((username, hash, role)) = state.storage.get_user(user).await else {
        crate::handlers::auth::record_failure(&key);
        return Ok(None);
    };
    if !basic_password_matches(&username, &hash, pass).await {
        crate::handlers::auth::record_failure(&key);
        return Ok(None);
    }
    crate::handlers::auth::reset_rate_limit(&key);
    Ok(Some(CurrentUser { username, role }))
}

/// Checks a Basic-auth password. Argon2 runs on a blocking thread so it cannot
/// stall the async runtime, and only successful results are cached.
async fn basic_password_matches(username: &str, hash: &str, password: &str) -> bool {
    let key = basic_cache_key(username, hash, password);
    {
        let mut guard = BASIC_CACHE.lock().unwrap_or_else(|p| p.into_inner());
        if guard.len() > 1000 {
            guard.retain(|_, t| t.elapsed() <= BASIC_CACHE_TTL);
        }
        if let Some(t) = guard.get(&key)
            && t.elapsed() <= BASIC_CACHE_TTL
        {
            return true;
        }
    }
    let ok = verify_password_blocking(hash, password).await;
    if ok {
        let mut guard = BASIC_CACHE.lock().unwrap_or_else(|p| p.into_inner());
        guard.insert(key, Instant::now());
        if guard.len() > 1000 {
            guard.retain(|_, t| t.elapsed() <= BASIC_CACHE_TTL);
        }
    }
    ok
}

/// Returns the client address used for rate limiting. `X-Forwarded-For` is only
/// honored when the direct peer is a configured trusted proxy; the rightmost
/// entry that is not a trusted proxy is the client.
pub fn client_ip(peer: IpAddr, headers: &HeaderMap, trusted: &[IpAddr]) -> IpAddr {
    if !trusted.contains(&peer) {
        return peer;
    }
    let Some(forwarded) = headers.get("x-forwarded-for").and_then(|v| v.to_str().ok()) else {
        return peer;
    };
    let mut client = peer;
    for entry in forwarded.rsplit(',') {
        let Ok(ip) = entry.trim().parse::<IpAddr>() else {
            break;
        };
        client = ip;
        if !trusted.contains(&ip) {
            break;
        }
    }
    client
}

/// Browsers can't send headers for `<video>` sources or playlist links, so a
/// session token may also be passed as `?token=`.
fn query_token(req: &Request<Body>) -> Option<String> {
    req.uri()
        .query()?
        .split('&')
        .find_map(|kv| kv.strip_prefix("token="))
        .filter(|t| !t.is_empty())
        .map(str::to_string)
}

/// Marks requests served on the HTTPS listener. Session cookies get `Secure`
/// only for these, so plain HTTP logins keep working.
#[derive(Clone, Copy, Debug)]
pub struct TlsRequest;

pub fn session_cookie(token: &str, tls: bool) -> String {
    let secure = if tls { "; Secure" } else { "" };
    format!("ferocast_session={token}; Path=/; HttpOnly; SameSite=Lax; Max-Age=2592000{secure}")
}

pub fn clear_session_cookie(tls: bool) -> String {
    let secure = if tls { "; Secure" } else { "" };
    format!("ferocast_session=; Path=/; HttpOnly; SameSite=Lax; Max-Age=0{secure}")
}

/// Reads a session token from the `ferocast_session` cookie, if present.
pub fn cookie_token(headers: &axum::http::HeaderMap) -> Option<String> {
    let cookie = headers.get(axum::http::header::COOKIE)?.to_str().ok()?;
    cookie
        .split(';')
        .find_map(|part| {
            let part = part.trim();
            part.strip_prefix("ferocast_session=").map(str::to_string)
        })
        .filter(|t| !t.is_empty())
}

pub async fn middleware(
    State(state): State<AppState>,
    mut req: Request<Body>,
    next: Next,
) -> Response {
    let mut header_val = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    let qtok = query_token(&req);
    // Allow cookie-based sessions for browser requests.
    if header_val.is_empty()
        && let Some(ct) = cookie_token(req.headers())
    {
        header_val = format!("Bearer {}", ct);
    }
    let path = req.uri().path().to_string();
    let peer = req
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|c| c.0.ip())
        .unwrap_or(IpAddr::V4(Ipv4Addr::UNSPECIFIED));
    let client = client_ip(peer, req.headers(), &state.trusted_proxies);
    let user = match current_user(&state, &header_val, qtok.clone(), client).await {
        Err(status) => return status.into_response(),
        Ok(Some(user)) => user,
        Ok(None) => {
            // A stream link token is only good for the one file it was minted for.
            let Some(username) = qtok.as_deref().and_then(|t| stream_grant_user(t, &path)) else {
                return (StatusCode::UNAUTHORIZED, "Unauthorized").into_response();
            };
            let Some((_, _, role)) = state.storage.get_user(&username).await else {
                return (StatusCode::UNAUTHORIZED, "Unauthorized").into_response();
            };
            CurrentUser { username, role }
        }
    };

    if is_admin_path(req.uri().path()) && user.role != "admin" {
        return (StatusCode::FORBIDDEN, "Forbidden").into_response();
    }

    req.extensions_mut().insert(user);
    next.run(req).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn client_ip_ignores_forwarded_for_from_untrusted_peers() {
        let peer: IpAddr = "203.0.113.5".parse().unwrap();
        let mut headers = HeaderMap::new();
        headers.insert("x-forwarded-for", "198.51.100.1".parse().unwrap());
        assert_eq!(client_ip(peer, &headers, &[]), peer);
        let proxy: IpAddr = "10.0.0.1".parse().unwrap();
        assert_eq!(client_ip(peer, &headers, &[proxy]), peer);
    }

    #[test]
    fn client_ip_uses_rightmost_untrusted_forwarded_entry() {
        let proxy: IpAddr = "10.0.0.1".parse().unwrap();
        let inner: IpAddr = "10.0.0.2".parse().unwrap();
        let client: IpAddr = "198.51.100.7".parse().unwrap();
        let mut headers = HeaderMap::new();
        headers.insert(
            "x-forwarded-for",
            "192.0.2.66, 198.51.100.7, 10.0.0.2".parse().unwrap(),
        );
        assert_eq!(client_ip(proxy, &headers, &[proxy, inner]), client);
        assert_eq!(client_ip(proxy, &headers, &[proxy]), inner);
    }

    #[test]
    fn client_ip_falls_back_to_peer_for_missing_or_invalid_headers() {
        let proxy: IpAddr = "10.0.0.1".parse().unwrap();
        let mut headers = HeaderMap::new();
        assert_eq!(client_ip(proxy, &headers, &[proxy]), proxy);
        headers.insert("x-forwarded-for", "not-an-ip".parse().unwrap());
        assert_eq!(client_ip(proxy, &headers, &[proxy]), proxy);
        headers.insert("x-forwarded-for", "198.51.100.1, garbage".parse().unwrap());
        assert_eq!(client_ip(proxy, &headers, &[proxy]), proxy);
    }

    #[test]
    fn session_cookie_is_secure_only_over_tls() {
        assert!(!session_cookie("t", false).contains("Secure"));
        assert!(session_cookie("t", true).ends_with("; Secure"));
        assert!(clear_session_cookie(true).ends_with("; Secure"));
        assert!(!clear_session_cookie(false).contains("Secure"));
    }

    #[test]
    fn stream_grants_are_scoped_to_the_exact_path() {
        let now = Instant::now();
        let mut store = StreamGrantStore::new();
        store
            .insert(
                "token".into(),
                StreamGrant {
                    username: "alice".into(),
                    hash: "abc".into(),
                    file_id: 7,
                    expires: now + STREAM_TOKEN_TTL,
                },
                2,
            )
            .unwrap();
        assert_eq!(
            store.user("token", "/stream/abc/7", now).as_deref(),
            Some("alice")
        );
        assert!(store.user("token", "/stream/abc/8", now).is_none());
        assert!(
            store
                .user("token", "/stream/abc/7", now + STREAM_TOKEN_TTL)
                .is_none()
        );
    }

    #[test]
    fn stream_grant_cap_rejects_new_links_without_revoking_live_ones() {
        let now = Instant::now();
        let mut store = StreamGrantStore::new();
        let grant = StreamGrant {
            username: "alice".into(),
            hash: "abc".into(),
            file_id: 1,
            expires: now + STREAM_TOKEN_TTL,
        };
        store.insert("first".into(), grant.clone(), 1).unwrap();
        let err = store
            .insert(
                "second".into(),
                StreamGrant {
                    expires: now + STREAM_TOKEN_TTL,
                    ..grant
                },
                1,
            )
            .unwrap_err();
        assert!(matches!(err, ServiceError::TooManyRequests(_)));
        assert_eq!(
            store.user("first", "/stream/abc/1", now).as_deref(),
            Some("alice")
        );
    }

    #[test]
    fn expiration_heap_prunes_due_grants_only() {
        let now = Instant::now();
        let mut store = StreamGrantStore::new();
        store.grants.insert(
            "expired".into(),
            StreamGrant {
                username: "alice".into(),
                hash: "abc".into(),
                file_id: 1,
                expires: now,
            },
        );
        store.expirations.push(Reverse((now, "expired".into())));
        store.prune_expired(now);
        assert!(store.grants.is_empty());
        assert!(store.expirations.is_empty());
    }
}
