use crate::auth::{hash_password_blocking, verify_password_blocking};
use crate::error::ServiceError;
use crate::state::AppState;
use axum::{
    Json,
    extract::{ConnectInfo, Extension, Path, State},
    http::StatusCode,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use utoipa::ToSchema;

#[derive(Serialize, ToSchema)]
pub struct UserView {
    pub username: String,
    pub role: String,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct UserReq {
    pub username: String,
    pub password: String,
}

#[utoipa::path(
    get,
    path = "/api/v1/auth/users",
    responses((status = 200, body = [UserView])),
    security(("bearerAuth" = []))
)]
pub async fn list(State(state): State<AppState>) -> Json<Vec<UserView>> {
    let users = state.storage.list_users().await;
    Json(
        users
            .into_iter()
            .map(|(username, _, role)| UserView { username, role })
            .collect(),
    )
}

#[utoipa::path(
    post,
    path = "/api/v1/auth/users",
    request_body = UserReq,
    responses(
        (status = 201, body = UserView),
        (status = 400, description = "Invalid input"),
        (status = 409, description = "Username taken")
    ),
    security(("bearerAuth" = []))
)]
pub async fn add(
    State(state): State<AppState>,
    Json(req): Json<UserReq>,
) -> Result<(StatusCode, Json<UserView>), ServiceError> {
    check_username(&req.username)?;
    let username = req.username.trim().to_string();
    if req.password.is_empty() {
        return Err(ServiceError::Invalid("password is required".into()));
    }
    if state.storage.user_exists(&username).await {
        return Err(ServiceError::Conflict("username is taken".into()));
    }
    let hash = hash_password_blocking(&req.password)
        .await
        .map_err(ServiceError::Internal)?;
    if let Err(e) = state.storage.create_user(&username, &hash, "user").await {
        if state.storage.user_exists(&username).await {
            return Err(ServiceError::Conflict("username is taken".into()));
        }
        return Err(ServiceError::Internal(e));
    }
    Ok((
        StatusCode::CREATED,
        Json(UserView {
            username,
            role: "user".into(),
        }),
    ))
}

/// Usernames that can't be registered. "local" was the owner of library items
/// created before login was required.
fn check_username(username: &str) -> Result<(), ServiceError> {
    let name = username.trim();
    if name.is_empty() {
        return Err(ServiceError::Invalid("username is required".into()));
    }
    if name.eq_ignore_ascii_case("local") {
        return Err(ServiceError::Invalid("that username is reserved".into()));
    }
    Ok(())
}

#[derive(Serialize, ToSchema)]
pub struct AuthOptions {
    pub allow_signup: bool,
}

#[utoipa::path(
    get,
    path = "/api/v1/auth/options",
    responses((status = 200, body = AuthOptions))
)]
pub async fn options(State(state): State<AppState>) -> Json<AuthOptions> {
    Json(AuthOptions {
        allow_signup: state.settings.read().await.allow_signup,
    })
}

#[utoipa::path(
    delete,
    path = "/api/v1/auth/users/{username}",
    params(("username" = String, Path)),
    responses(
        (status = 204, description = "Deleted"),
        (status = 403, description = "Forbidden"),
        (status = 404, description = "Not found")
    ),
    security(("bearerAuth" = []))
)]
pub async fn remove(
    State(state): State<AppState>,
    Path(username): Path<String>,
) -> Result<StatusCode, ServiceError> {
    if username == "admin" {
        return Err(ServiceError::Forbidden(
            "cannot remove the primary admin".into(),
        ));
    }
    if state.storage.get_user(&username).await.is_none() {
        return Err(ServiceError::NotFound);
    }
    let admins = state
        .storage
        .list_users()
        .await
        .into_iter()
        .filter(|(_, _, r)| r == "admin")
        .count();
    if let Some((_, _, role)) = state.storage.get_user(&username).await
        && role == "admin"
        && admins <= 1
    {
        return Err(ServiceError::Forbidden(
            "cannot remove the last admin".into(),
        ));
    }
    let _link_guard = state.torrent_link_lock.lock().await;
    let deletion = state
        .storage
        .delete_user(&username)
        .await
        .map_err(ServiceError::Internal)?;
    for h in deletion.removed_torrents {
        // The database transaction has already removed the owner and record.
        // Force session/cache cleanup even if that user had an active stream.
        if let Err(e) = state.torrents.remove_force(&h).await {
            tracing::warn!(%h, "could not clean up torrent after deleting user: {e}");
        }
    }
    for h in deletion.detached_torrents {
        state.torrents.set_owner(&h, None).await;
    }
    // A new account with this name must not match cached results for the old password.
    crate::auth::clear_basic_cache(&username);
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateUserReq {
    pub role: String,
}

#[utoipa::path(
    patch,
    path = "/api/v1/auth/users/{username}",
    params(("username" = String, Path)),
    request_body = UpdateUserReq,
    responses(
        (status = 200, body = UserView),
        (status = 400, description = "Invalid role"),
        (status = 403, description = "Forbidden"),
        (status = 404, description = "Not found")
    ),
    security(("bearerAuth" = []))
)]
pub async fn update(
    State(state): State<AppState>,
    Path(username): Path<String>,
    Json(req): Json<UpdateUserReq>,
) -> Result<Json<UserView>, ServiceError> {
    if req.role != "admin" && req.role != "user" {
        return Err(ServiceError::Invalid(
            "role must be \"admin\" or \"user\"".into(),
        ));
    }
    let Some((_, _, current_role)) = state.storage.get_user(&username).await else {
        return Err(ServiceError::NotFound);
    };
    if current_role == "admin" && req.role == "user" {
        let admins = state
            .storage
            .list_users()
            .await
            .into_iter()
            .filter(|(_, _, role)| role == "admin")
            .count();
        if admins <= 1 {
            return Err(ServiceError::Forbidden(
                "cannot remove the last admin".into(),
            ));
        }
    }
    if !state
        .storage
        .set_user_role(&username, &req.role)
        .await
        .map_err(ServiceError::Internal)?
    {
        return Err(ServiceError::NotFound);
    }
    Ok(Json(UserView {
        username,
        role: req.role,
    }))
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ResetPasswordReq {
    pub password: String,
}

#[utoipa::path(
    put,
    path = "/api/v1/auth/users/{username}/password",
    params(("username" = String, Path)),
    request_body = ResetPasswordReq,
    responses(
        (status = 204, description = "Password reset"),
        (status = 400, description = "Invalid password"),
        (status = 404, description = "Not found")
    ),
    security(("bearerAuth" = []))
)]
pub async fn reset_password(
    State(state): State<AppState>,
    Path(username): Path<String>,
    Json(req): Json<ResetPasswordReq>,
) -> Result<StatusCode, ServiceError> {
    if req.password.is_empty() {
        return Err(ServiceError::Invalid("password is required".into()));
    }
    if state.storage.get_user(&username).await.is_none() {
        return Err(ServiceError::NotFound);
    }
    let hash = hash_password_blocking(&req.password)
        .await
        .map_err(ServiceError::Internal)?;
    if !state
        .storage
        .set_user_password(&username, &hash)
        .await
        .map_err(ServiceError::Internal)?
    {
        return Err(ServiceError::NotFound);
    }
    // A reset means the old password must stop working everywhere.
    state
        .storage
        .delete_all_sessions(&username)
        .await
        .map_err(ServiceError::Internal)?;
    crate::auth::clear_basic_cache(&username);
    Ok(StatusCode::NO_CONTENT)
}

#[derive(serde::Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct SignupReq {
    pub username: String,
    pub password: String,
}

#[derive(serde::Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct LoginReq {
    pub username: String,
    pub password: String,
}

#[derive(serde::Serialize, ToSchema)]
pub struct AuthResp {
    pub token: String,
    pub username: String,
    pub role: String,
}

#[derive(serde::Serialize, ToSchema)]
pub struct MeResponse {
    pub username: String,
    pub role: String,
}

#[utoipa::path(
    post,
    path = "/api/v1/auth/signup",
    request_body = SignupReq,
    responses(
        (status = 201, body = AuthResp),
        (status = 403, description = "Sign up disabled"),
        (status = 429, description = "Too many requests")
    )
)]
pub async fn signup(
    State(state): State<AppState>,
    connect: ConnectInfo<SocketAddr>,
    tls: Option<Extension<crate::auth::TlsRequest>>,
    headers: axum::http::HeaderMap,
    Json(req): Json<SignupReq>,
) -> Result<
    (
        StatusCode,
        [(axum::http::HeaderName, String); 1],
        Json<AuthResp>,
    ),
    ServiceError,
> {
    if !state.settings.read().await.allow_signup {
        return Err(ServiceError::Forbidden("sign up is disabled".into()));
    }
    let ip = crate::auth::client_ip(connect.0.ip(), &headers, &state.trusted_proxies);
    let key = format!("signup:{}", ip);
    if !check_rate_limit(&key) {
        return Err(ServiceError::TooManyRequests(
            "too many attempts, try again in a minute".into(),
        ));
    }
    check_username(&req.username)?;
    let username = req.username.trim().to_string();
    if req.password.is_empty() {
        record_failure(&key);
        return Err(ServiceError::Invalid("password is required".into()));
    }
    if state.storage.user_exists(&username).await {
        record_failure(&key);
        return Err(ServiceError::Conflict("username is taken".into()));
    }
    let hash = hash_password_blocking(&req.password)
        .await
        .map_err(ServiceError::Internal)?;
    if let Err(e) = state.storage.create_user(&username, &hash, "user").await {
        if state.storage.user_exists(&username).await {
            record_failure(&key);
            return Err(ServiceError::Conflict("username is taken".into()));
        }
        return Err(ServiceError::Internal(e));
    }
    let token = uuid::Uuid::new_v4().to_string();
    let expires = (std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64)
        + 86400 * 30;
    state
        .storage
        .create_session(&token, &username, expires)
        .await
        .map_err(ServiceError::Internal)?;
    reset_rate_limit(&key);
    let cookie = crate::auth::session_cookie(&token, tls.is_some());
    Ok((
        StatusCode::CREATED,
        [(axum::http::header::SET_COOKIE, cookie)],
        Json(AuthResp {
            token,
            username,
            role: "user".into(),
        }),
    ))
}

type RateEntry = (u32, Instant);

/// Bound the in-memory limiter so a flood of distinct usernames/IPs cannot
/// grow it without limit. New keys are refused when the table is full; that
/// fails closed (requests receive 429) instead of growing memory forever.
const MAX_RATE_LIMIT_KEYS: usize = 10_000;

use std::sync::LazyLock;
static LIMITS: LazyLock<Mutex<HashMap<String, RateEntry>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

pub(crate) fn check_rate_limit(key: &str) -> bool {
    let guard = LIMITS.lock().unwrap_or_else(|p| p.into_inner());
    let now = Instant::now();
    match guard.get(key) {
        Some((count, start)) if now.duration_since(*start) <= Duration::from_secs(60) => *count < 5,
        _ => true,
    }
}

fn record_attempt_at(limits: &mut HashMap<String, RateEntry>, key: &str, now: Instant) -> bool {
    limits.retain(|_, (_, start)| now.duration_since(*start) <= Duration::from_secs(120));
    if limits.len() >= MAX_RATE_LIMIT_KEYS && !limits.contains_key(key) {
        return false;
    }
    let entry = limits.entry(key.to_string()).or_insert((0, now));
    if now.duration_since(entry.1) > Duration::from_secs(60) {
        *entry = (0, now);
    }
    entry.0 += 1;
    entry.0 <= 5
}

fn record_attempt(key: &str) -> bool {
    let mut guard = LIMITS.lock().unwrap_or_else(|p| p.into_inner());
    record_attempt_at(&mut guard, key, Instant::now())
}

pub(crate) fn record_failure(key: &str) {
    let _ = record_attempt(key);
}

pub(crate) fn reset_rate_limit(key: &str) {
    let mut guard = LIMITS.lock().unwrap_or_else(|p| p.into_inner());
    guard.remove(key);
}

#[utoipa::path(
    post,
    path = "/api/v1/auth/login",
    request_body = LoginReq,
    responses(
        (status = 200, body = AuthResp),
        (status = 401, description = "Unauthorized"),
        (status = 429, description = "Too many requests")
    )
)]
pub async fn login(
    State(state): State<AppState>,
    connect: ConnectInfo<SocketAddr>,
    tls: Option<Extension<crate::auth::TlsRequest>>,
    headers: axum::http::HeaderMap,
    Json(req): Json<LoginReq>,
) -> Result<
    (
        StatusCode,
        [(axum::http::HeaderName, String); 1],
        Json<AuthResp>,
    ),
    StatusCode,
> {
    let ip = crate::auth::client_ip(connect.0.ip(), &headers, &state.trusted_proxies);
    let key = format!("login:{}:{}", ip, req.username);
    if !record_attempt(&key) {
        return Err(StatusCode::TOO_MANY_REQUESTS);
    }
    let (username, hash, role) = state
        .storage
        .get_user(&req.username)
        .await
        .ok_or(StatusCode::UNAUTHORIZED)?;
    if !verify_password_blocking(&hash, &req.password).await {
        return Err(StatusCode::UNAUTHORIZED);
    }
    let token = uuid::Uuid::new_v4().to_string();
    let expires = (std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64)
        + 86400 * 30;
    state
        .storage
        .create_session(&token, &username, expires)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    reset_rate_limit(&key);
    let cookie = crate::auth::session_cookie(&token, tls.is_some());
    Ok((
        StatusCode::OK,
        [(axum::http::header::SET_COOKIE, cookie)],
        Json(AuthResp {
            token,
            username,
            role,
        }),
    ))
}

#[utoipa::path(
    get,
    path = "/api/v1/auth/me",
    responses(
        (status = 200, body = MeResponse),
        (status = 401, description = "Unauthorized")
    ),
    security(("bearerAuth" = []))
)]
pub async fn me(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
) -> Result<Json<MeResponse>, StatusCode> {
    let token = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer "))
        .map(str::to_string)
        .or_else(|| crate::auth::cookie_token(&headers))
        .unwrap_or_default();
    if let Some((username, role)) = state.storage.session_identity(&token).await {
        return Ok(Json(MeResponse { username, role }));
    }
    Err(StatusCode::UNAUTHORIZED)
}

/// Number of token characters exposed for session identification.
pub const SESSION_PREFIX_LEN: usize = 12;

#[derive(Serialize, ToSchema)]
pub struct SessionView {
    /// First [`SESSION_PREFIX_LEN`] characters only; the full token is never exposed.
    pub prefix: String,
    pub created_at: i64,
    pub expires_at: i64,
    pub current: bool,
}

#[utoipa::path(
    get,
    path = "/api/v1/auth/sessions",
    responses((status = 200, body = [SessionView])),
    security(("bearerAuth" = []))
)]
pub async fn sessions(
    State(state): State<AppState>,
    Extension(user): Extension<crate::auth::CurrentUser>,
    headers: axum::http::HeaderMap,
) -> Json<Vec<SessionView>> {
    let token = request_token(&headers);
    Json(
        state
            .storage
            .list_sessions(&user.username)
            .await
            .into_iter()
            .map(|(t, created_at, expires_at)| SessionView {
                prefix: t.chars().take(SESSION_PREFIX_LEN).collect(),
                created_at,
                expires_at,
                current: t == token,
            })
            .collect(),
    )
}

#[utoipa::path(
    post,
    path = "/api/v1/auth/sessions/revoke",
    responses((status = 204, description = "Other sessions revoked")),
    security(("bearerAuth" = []))
)]
pub async fn revoke_sessions(
    State(state): State<AppState>,
    Extension(user): Extension<crate::auth::CurrentUser>,
    headers: axum::http::HeaderMap,
) -> Result<StatusCode, ServiceError> {
    state
        .storage
        .delete_other_sessions(&user.username, &request_token(&headers))
        .await
        .map_err(ServiceError::Internal)?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(
    delete,
    path = "/api/v1/auth/sessions/{prefix}",
    params(("prefix" = String, Path)),
    responses(
        (status = 204, description = "Session revoked"),
        (status = 404, description = "No matching session")
    ),
    security(("bearerAuth" = []))
)]
pub async fn revoke_session(
    State(state): State<AppState>,
    Extension(user): Extension<crate::auth::CurrentUser>,
    Path(prefix): Path<String>,
    headers: axum::http::HeaderMap,
) -> Result<StatusCode, ServiceError> {
    if prefix.is_empty() || prefix.len() > SESSION_PREFIX_LEN {
        return Err(ServiceError::Invalid("invalid session prefix".into()));
    }
    let removed = state
        .storage
        .delete_session_prefix(&user.username, &prefix, &request_token(&headers))
        .await
        .map_err(ServiceError::Internal)?;
    if removed == 0 {
        return Err(ServiceError::NotFound);
    }
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(
    post,
    path = "/api/v1/auth/logout",
    responses((status = 204, description = "Logged out")),
    security(("bearerAuth" = []))
)]
pub async fn logout(
    State(state): State<AppState>,
    tls: Option<Extension<crate::auth::TlsRequest>>,
    headers: axum::http::HeaderMap,
) -> (StatusCode, [(axum::http::HeaderName, String); 1]) {
    let _ = state.storage.delete_session(&request_token(&headers)).await;
    let clear = crate::auth::clear_session_cookie(tls.is_some());
    (
        StatusCode::NO_CONTENT,
        [(axum::http::header::SET_COOKIE, clear)],
    )
}

/// The session token the caller authenticated with (Bearer header or cookie).
/// Empty when neither is present, which matches no session.
fn request_token(headers: &axum::http::HeaderMap) -> String {
    headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer "))
        .map(str::to_string)
        .or_else(|| crate::auth::cookie_token(headers))
        .unwrap_or_default()
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PasswordReq {
    pub current_password: String,
    pub new_password: String,
}

/// Changes the caller's own password. Other sessions for the account are
/// signed out; the session making the request stays signed in.
#[utoipa::path(
    put,
    path = "/api/v1/auth/password",
    request_body = PasswordReq,
    responses(
        (status = 204, description = "Password changed"),
        (status = 400, description = "New password is empty"),
        (status = 403, description = "Current password is wrong"),
        (status = 429, description = "Too many attempts")
    ),
    security(("bearerAuth" = []))
)]
pub async fn change_password(
    State(state): State<AppState>,
    Extension(user): Extension<crate::auth::CurrentUser>,
    headers: axum::http::HeaderMap,
    Json(req): Json<PasswordReq>,
) -> Result<StatusCode, ServiceError> {
    let key = format!("password:{}", user.username);
    if !check_rate_limit(&key) {
        return Err(ServiceError::TooManyRequests(
            "too many attempts, try again in a minute".into(),
        ));
    }
    if req.new_password.is_empty() {
        return Err(ServiceError::Invalid("new password is required".into()));
    }
    let (_, hash, _) = state
        .storage
        .get_user(&user.username)
        .await
        .ok_or(ServiceError::NotFound)?;
    if !verify_password_blocking(&hash, &req.current_password).await {
        record_failure(&key);
        return Err(ServiceError::Forbidden("current password is wrong".into()));
    }
    let new_hash = hash_password_blocking(&req.new_password)
        .await
        .map_err(ServiceError::Internal)?;
    state
        .storage
        .upsert_user(&user.username, &new_hash)
        .await
        .map_err(ServiceError::Internal)?;
    state
        .storage
        .delete_other_sessions(&user.username, &request_token(&headers))
        .await
        .map_err(ServiceError::Internal)?;
    crate::auth::clear_basic_cache(&user.username);
    reset_rate_limit(&key);
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn login_attempt_limit_allows_five_attempts() {
        let now = Instant::now();
        let mut limits = HashMap::new();

        for _ in 0..5 {
            assert!(record_attempt_at(&mut limits, "login:test", now));
        }
        assert!(!record_attempt_at(&mut limits, "login:test", now));
        assert!(!record_attempt_at(&mut limits, "login:test", now));
    }

    #[test]
    fn login_attempt_limit_resets_after_one_minute() {
        let now = Instant::now();
        let mut limits = HashMap::new();

        for _ in 0..5 {
            assert!(record_attempt_at(&mut limits, "login:test", now));
        }
        assert!(!record_attempt_at(
            &mut limits,
            "login:test",
            now + Duration::from_secs(60)
        ));

        let next_window = now + Duration::from_secs(61);
        assert!(record_attempt_at(&mut limits, "login:test", next_window));
        assert_eq!(limits["login:test"], (1, next_window));
    }

    #[test]
    fn rate_limit_table_refuses_new_keys_when_full() {
        let now = Instant::now();
        let mut limits = HashMap::new();
        for index in 0..MAX_RATE_LIMIT_KEYS {
            limits.insert(format!("key-{index}"), (1, now));
        }
        assert!(!record_attempt_at(&mut limits, "new-key", now));
        assert_eq!(limits.len(), MAX_RATE_LIMIT_KEYS);
    }
}
