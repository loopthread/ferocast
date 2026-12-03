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
    if s.https.enabled && s.https.port == state.http_port {
        return Err(ServiceError::Invalid(
            "HTTPS port must differ from the HTTP port".into(),
        ));
    }
    if s.https.enabled
        && !s.https.cert_path.trim().is_empty()
        && !s.https.key_path.trim().is_empty()
    {
        crate::tls::load_config(
            std::path::Path::new(s.https.cert_path.trim()),
            std::path::Path::new(s.https.key_path.trim()),
        )
        .map_err(|e| ServiceError::Invalid(format!("HTTPS certificate/key is invalid: {e}")))?;
    }
    let val = serde_json::to_string(&s).map_err(|e| ServiceError::Internal(e.to_string()))?;
    // Serialize writers, but do not hold the settings read lock across the
    // SQLite write: every request reads settings and should not wait for disk.
    let _write_guard = state.settings_write_lock.lock().await;
    state
        .storage
        .set_setting("settings", &val)
        .await
        .map_err(ServiceError::Internal)?;
    *state.settings.write().await = s.clone();
    Ok(Json(s))
}
