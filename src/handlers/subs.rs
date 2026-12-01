use crate::error::ServiceError;
use crate::state::AppState;
use crate::subs;
use axum::{
    Json,
    extract::{Extension, Path, Query, State},
    http::{StatusCode, header},
    response::IntoResponse,
};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

#[derive(Deserialize)]
pub struct SubQuery {
    pub track: Option<usize>,
    pub format: Option<String>,
    pub encoding: Option<String>,
}

/// A discovered subtitle file. Fetching its `url` returns converted WebVTT.
#[derive(Serialize, ToSchema)]
pub struct SubtitleTrackDto {
    pub index: usize,
    pub name: String,
    pub title: String,
    pub lang: String,
    pub format: String,
    pub url: String,
}

#[utoipa::path(
    get,
    path = "/subs/{hash}/{id}",
    params(
        ("hash" = String, Path),
        ("id" = usize, Path),
        ("track" = Option<usize>, Query),
        ("format" = Option<String>, Query),
        ("encoding" = Option<String>, Query)
    ),
    responses(
        (status = 200, body = [SubtitleTrackDto], description = "Tracks discovered for this video. With ?track=N the response is a text/vtt subtitle track."),
        (status = 400, description = "Invalid request"),
        (status = 404, description = "Video or track not found")
    ),
    security(("bearerAuth" = []))
)]
pub async fn tracks(
    State(state): State<AppState>,
    Extension(user): Extension<crate::auth::CurrentUser>,
    Path((hash, id)): Path<(String, usize)>,
    Query(q): Query<SubQuery>,
) -> Result<impl IntoResponse, ServiceError> {
    crate::handlers::torrents::viewable(&state, &user, &hash)
        .await
        .ok_or(ServiceError::NotFound)?;
    let files = state.torrents.files(&hash).await?;
    let video = files
        .iter()
        .find(|f| f.id == id)
        .ok_or(ServiceError::NotFound)?;
    if !subs::is_video(&video.path) {
        return Err(ServiceError::Invalid("not a video".into()));
    }
    let tracks = subs::find_tracks(&files, id);

    if let Some(track_idx) = q.track {
        let track = tracks
            .iter()
            .find(|t| t.index == track_idx)
            .ok_or(ServiceError::NotFound)?;
        if files
            .iter()
            .find(|f| f.id == track.index)
            .is_some_and(|f| f.length > crate::services::torrent::MAX_SUBTITLE_BYTES as u64)
        {
            return Err(ServiceError::Invalid("subtitle file is too large".into()));
        }
        let bytes = state.torrents.read_file(&hash, track.index).await?;
        let content = subs::decode_bytes_with(&bytes, q.encoding.as_deref());
        let converted = if q.format.as_deref() == Some("original") {
            content
        } else {
            subs::convert(&track.name, &content)
        };
        let body = converted;
        let ct = if q.format.as_deref() == Some("original") {
            "text/plain; charset=utf-8"
        } else {
            "text/vtt; charset=utf-8"
        };
        return Ok((StatusCode::OK, [(header::CONTENT_TYPE, ct)], body).into_response());
    }

    let list: Vec<SubtitleTrackDto> = tracks
        .into_iter()
        .map(|t| SubtitleTrackDto {
            index: t.index,
            name: t.name.clone(),
            title: t.name,
            lang: t.lang,
            format: t.format,
            url: format!("/subs/{hash}/{id}?track={}", t.index),
        })
        .collect();
    Ok(Json(list).into_response())
}
