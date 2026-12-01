use crate::error::ServiceError;
use crate::handlers::torrents::viewable;
use crate::models::ViewedEntry;
use crate::state::AppState;
use axum::{
    Json,
    extract::{Extension, Path, State},
    http::StatusCode,
};

#[utoipa::path(get, path = "/viewed/{hash}", params(("hash" = String, Path)), responses((status = 200, body = [ViewedEntry]), (status = 404)), security(("bearerAuth" = [])))]
pub async fn list(
    State(state): State<AppState>,
    Extension(user): Extension<crate::auth::CurrentUser>,
    Path(hash): Path<String>,
) -> Result<Json<Vec<ViewedEntry>>, StatusCode> {
    viewable(&state, &user, &hash)
        .await
        .ok_or(StatusCode::NOT_FOUND)?;
    Ok(Json(state.torrents.list_viewed(&hash).await))
}

#[utoipa::path(post, path = "/viewed", request_body = ViewedEntry, responses((status = 204), (status = 404)), security(("bearerAuth" = [])))]
pub async fn mark(
    State(state): State<AppState>,
    Extension(user): Extension<crate::auth::CurrentUser>,
    Json(entry): Json<ViewedEntry>,
) -> Result<StatusCode, ServiceError> {
    let info = viewable(&state, &user, &entry.hash)
        .await
        .ok_or(ServiceError::NotFound)?;
    if entry.file_index == 0
        || !info.files.iter().any(|f| f.id == entry.file_index)
        || !entry.time_code.is_finite()
        || entry.time_code < 0.0
    {
        return Err(ServiceError::Invalid(
            "invalid file index or playback position".into(),
        ));
    }
    state.torrents.mark_viewed(entry).await;
    Ok(StatusCode::NO_CONTENT)
}
