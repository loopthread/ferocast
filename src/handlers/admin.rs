use crate::error::ServiceError;
use crate::state::AppState;
use axum::{
    Json,
    body::Body,
    extract::{Multipart, State},
    http::{HeaderName, HeaderValue, StatusCode, header},
    response::Response,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::sync::LazyLock;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::io::AsyncWriteExt;
use tokio::sync::RwLock as AsyncRwLock;
use tokio_util::io::ReaderStream;
use utoipa::ToSchema;

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct UpdateStatus {
    pub current: String,
    pub latest: String,
    /// Release channel used for this check (`stable` or `unstable`).
    pub channel: String,
    pub available: bool,
    pub asset_name: Option<String>,
    /// Unix seconds when this result was fetched.
    pub checked_at: i64,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct CheckQuery {
    /// Bypass the cached result and check the release API now.
    #[serde(default)]
    pub force: bool,
}

struct CachedUpdate {
    checked_at: Instant,
    status: UpdateStatus,
}

/// Removes an upload temp file on every return path, including early errors.
struct TempFileGuard(std::path::PathBuf);

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

static UPDATE_CACHE: LazyLock<AsyncRwLock<Option<CachedUpdate>>> =
    LazyLock::new(|| AsyncRwLock::new(None));
const UPDATE_TTL: Duration = Duration::from_secs(3600);

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

async fn cached_status(state: &AppState, force: bool) -> Result<UpdateStatus, ServiceError> {
    // Hold the write lock across the request so concurrent callers share one
    // release-API lookup instead of each issuing their own.
    let mut cache = UPDATE_CACHE.write().await;
    if !force
        && let Some(cached) = cache.as_ref()
        && cached.checked_at.elapsed() < UPDATE_TTL
    {
        return Ok(cached.status.clone());
    }

    let settings = state.settings.read().await.clone();
    let client = crate::http::client_with_timeout(&settings.proxy, Duration::from_secs(120))
        .map_err(|e| ServiceError::Internal(format!("cannot configure update client: {e}")))?;
    let info = crate::updater::check_with_client(&state.update_url, &client, None)
        .await
        .map_err(ServiceError::Upstream)?;
    let status = UpdateStatus {
        current: info.current,
        latest: info.latest,
        channel: info.channel.as_str().to_string(),
        available: info.available,
        asset_name: info.asset_name,
        checked_at: now_secs(),
    };
    *cache = Some(CachedUpdate {
        checked_at: Instant::now(),
        status: status.clone(),
    });
    Ok(status)
}

/// Used by the periodic background check so the admin UI can show a recent
/// result without making the admin click anything first.
pub async fn refresh_update_cache(state: &AppState) {
    let _ = cached_status(state, true).await;
}

/// Checks the configured release endpoint using the current proxy settings.
/// This only reports status; applying an update still requires stopping the
/// server and running `ferocast --update`.
#[utoipa::path(
    get,
    path = "/api/v1/updates/check",
    params(("force" = Option<bool>, Query)),
    responses(
        (status = 200, body = UpdateStatus),
        (status = 502, description = "GitHub releases API unavailable")
    ),
    security(("bearerAuth" = []))
)]
pub async fn check_updates(
    State(state): State<AppState>,
    axum::extract::Query(query): axum::extract::Query<CheckQuery>,
) -> Result<Json<UpdateStatus>, ServiceError> {
    Ok(Json(cached_status(&state, query.force).await?))
}

/// Streams a consistent snapshot of `ferocast.db`. Library links, settings,
/// users, and progress all live in that database.
#[utoipa::path(
    get,
    path = "/api/v1/admin/backup",
    responses(
        (status = 200, description = "SQLite database backup", content_type = "application/octet-stream")
    ),
    security(("bearerAuth" = []))
)]
pub async fn backup(State(state): State<AppState>) -> Result<Response, ServiceError> {
    let temp = state
        .storage
        .data_dir()
        .join(format!(".ferocast-backup-{}.db", uuid::Uuid::new_v4()));
    let _temp_guard = TempFileGuard(temp.clone());
    let result = async {
        state
            .storage
            .backup_to(&temp)
            .await
            .map_err(ServiceError::Internal)?;
        let file = tokio::fs::File::open(&temp)
            .await
            .map_err(|e| ServiceError::Internal(e.to_string()))?;
        let length = file
            .metadata()
            .await
            .map_err(|e| ServiceError::Internal(e.to_string()))?
            .len();
        // Unix can stream from the open descriptor after unlinking the path.
        // Other platforms read the snapshot into memory and remove it at once;
        // startup cleanup also removes any file left by an interrupted request.
        #[cfg(unix)]
        let body = {
            let _ = tokio::fs::remove_file(&temp).await;
            Body::from_stream(ReaderStream::new(file))
        };
        #[cfg(not(unix))]
        let body = {
            drop(file);
            let bytes = tokio::fs::read(&temp)
                .await
                .map_err(|e| ServiceError::Internal(e.to_string()))?;
            let _ = tokio::fs::remove_file(&temp).await;
            Body::from(bytes)
        };
        Ok::<_, ServiceError>((length, body))
    }
    .await;
    let (length, body) = match result {
        Ok(result) => result,
        Err(e) => {
            let _ = tokio::fs::remove_file(&temp).await;
            return Err(e);
        }
    };

    let mut response = Response::builder()
        .status(StatusCode::OK)
        .body(body)
        .map_err(|e| ServiceError::Internal(e.to_string()))?;
    let headers = response.headers_mut();
    if let Ok(value) = HeaderValue::from_str(&length.to_string()) {
        headers.insert(header::CONTENT_LENGTH, value);
    }
    if let Ok(v) = HeaderValue::from_str("application/octet-stream") {
        headers.insert(header::CONTENT_TYPE, v);
    }
    headers.insert(
        HeaderName::from_static("content-disposition"),
        HeaderValue::from_static("attachment; filename=\"ferocast-backup.db\""),
    );
    Ok(response)
}

/// Stages an uploaded backup for the next startup. The file is validated and
/// never swapped into place while the current database connection is open.
#[utoipa::path(
    post,
    path = "/api/v1/admin/restore",
    request_body(content = String, content_type = "multipart/form-data"),
    responses(
        (status = 200, body = serde_json::Value),
        (status = 400, description = "Invalid backup")
    ),
    security(("bearerAuth" = []))
)]
pub async fn restore(
    State(state): State<AppState>,
    mut multipart: Multipart,
) -> Result<Json<serde_json::Value>, ServiceError> {
    let temp = state
        .storage
        .data_dir()
        .join(format!(".ferocast-upload-{}.db", uuid::Uuid::new_v4()));
    let _temp_guard = TempFileGuard(temp.clone());
    let mut file = tokio::fs::File::create(&temp)
        .await
        .map_err(|e| ServiceError::Internal(e.to_string()))?;
    let mut total = 0u64;
    let mut found = false;

    while let Some(mut field) = multipart
        .next_field()
        .await
        .map_err(|e| ServiceError::Invalid(format!("invalid upload: {e}")))?
    {
        if field.name() != Some("file") {
            continue;
        }
        found = true;
        while let Some(chunk) = field
            .chunk()
            .await
            .map_err(|e| ServiceError::Invalid(format!("invalid upload: {e}")))?
        {
            total += chunk.len() as u64;
            if total > crate::backup::MAX_BACKUP_BYTES {
                drop(file);
                let _ = tokio::fs::remove_file(&temp).await;
                return Err(ServiceError::Invalid("backup file is too large".into()));
            }
            file.write_all(&chunk)
                .await
                .map_err(|e| ServiceError::Internal(e.to_string()))?;
        }
        break;
    }
    file.flush()
        .await
        .map_err(|e| ServiceError::Internal(e.to_string()))?;
    drop(file);

    if !found {
        let _ = tokio::fs::remove_file(&temp).await;
        return Err(ServiceError::Invalid("missing backup file".into()));
    }

    let data_dir = state.storage.data_dir().to_path_buf();
    let upload = temp.clone();
    let staged = tokio::task::spawn_blocking(move || crate::backup::stage(&data_dir, &upload))
        .await
        .map_err(|e| ServiceError::Internal(e.to_string()))?;
    if let Err(e) = staged {
        let _ = tokio::fs::remove_file(&temp).await;
        return Err(ServiceError::Invalid(e));
    }

    Ok(Json(json!({"staged": true, "restart_required": true})))
}
