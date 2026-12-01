use crate::error::ServiceError;
use crate::models::AppSettings;
use crate::state::AppState;
use axum::{Json, extract::State};

#[utoipa::path(get, path = "/api/v1/settings", responses((status = 200, body = AppSettings)), security(("bearerAuth" = [])))]
pub async fn get(State(state): State<AppState>) -> Json<AppSettings> {
    Json(state.settings.read().await.clone())
}

#[utoipa::path(put, path = "/api/v1/settings", request_body = AppSettings, responses((status = 200, body = AppSettings)), security(("bearerAuth" = [])))]
pub async fn set(
    State(state): State<AppState>,
    Json(s): Json<AppSettings>,
) -> Result<Json<AppSettings>, ServiceError> {
    s.validate().map_err(ServiceError::Invalid)?;
    let val = serde_json::to_string(&s).map_err(|e| ServiceError::Internal(e.to_string()))?;
    // Hold the write lock across persisting so concurrent updates can't leave
    // the saved copy and the in-memory copy disagreeing.
    let mut current = state.settings.write().await;
    state
        .storage
        .set_setting("settings", &val)
        .await
        .map_err(ServiceError::Internal)?;
    *current = s.clone();
    Ok(Json(s))
}
