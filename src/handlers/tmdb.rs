use crate::error::ServiceError;
use crate::models::{MAX_TMDB_CACHE_HOURS, TMDBConfig};
use crate::state::AppState;
use axum::{Json, extract::State, http::StatusCode};

#[utoipa::path(get, path = "/api/v1/tmdb/settings", responses((status = 200, body = TMDBConfig)), security(("bearerAuth" = [])))]
pub async fn get(State(state): State<AppState>) -> Json<TMDBConfig> {
    Json(state.settings.read().await.tmdb.clone())
}

#[utoipa::path(delete, path = "/api/v1/tmdb/cache", responses((status = 204, description = "Cached TMDB responses removed")), security(("bearerAuth" = [])))]
pub async fn clear_cache(State(state): State<AppState>) -> Result<StatusCode, ServiceError> {
    state
        .storage
        .tmdb_cache_clear()
        .await
        .map_err(ServiceError::Internal)?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(put, path = "/api/v1/tmdb/settings", request_body = TMDBConfig, responses((status = 200, body = TMDBConfig)), security(("bearerAuth" = [])))]
pub async fn set(
    State(state): State<AppState>,
    Json(cfg): Json<TMDBConfig>,
) -> Result<Json<TMDBConfig>, ServiceError> {
    if cfg.cache_hours > MAX_TMDB_CACHE_HOURS {
        return Err(ServiceError::Invalid(format!(
            "TMDB cache can be at most {MAX_TMDB_CACHE_HOURS} hours"
        )));
    }
    let _write_guard = state.settings_write_lock.lock().await;
    let mut next = state.settings.read().await.clone();
    next.tmdb = cfg.clone();
    let val = serde_json::to_string(&next).map_err(|e| ServiceError::Internal(e.to_string()))?;
    state
        .storage
        .set_setting("settings", &val)
        .await
        .map_err(ServiceError::Internal)?;
    *state.settings.write().await = next;
    Ok(Json(cfg))
}
