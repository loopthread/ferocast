use axum::{
    Json,
    body::Body,
    extract::{Extension, Path, Query, State},
    http::{HeaderMap, StatusCode, header},
    response::Response,
};
#[derive(serde::Deserialize)]
pub struct StreamQuery {
    preload: Option<String>,
}
use tokio_util::io::ReaderStream;

use crate::error::ServiceError;
use crate::models::ByteRange;
use crate::state::AppState;

#[utoipa::path(get, path = "/stream/{hash}/{id}", params(("hash" = String, Path), ("id" = usize, Path)), responses((status = 200), (status = 206), (status = 404), (status = 416)), security(("bearerAuth" = [])))]
pub async fn stream(
    State(state): State<AppState>,
    Extension(user): Extension<crate::auth::CurrentUser>,
    Path((hash, id)): Path<(String, usize)>,
    Query(q): Query<StreamQuery>,
    headers: HeaderMap,
) -> Result<Response, ServiceError> {
    crate::handlers::torrents::viewable(&state, &user, &hash)
        .await
        .ok_or(ServiceError::NotFound)?;
    if q.preload.is_some() {
        state.torrents.preload(&hash, id).await;
    }
    play_inner(state, hash, id, headers).await
}

async fn play_inner(
    state: AppState,
    hash: String,
    id: usize,
    headers: HeaderMap,
) -> Result<Response, ServiceError> {
    let range = parse_range(headers.get(header::RANGE));
    let sr = state.torrents.open_stream(&hash, id, range).await?;

    let (status, content_range, length) = if let Some(r) = &sr.range {
        (
            StatusCode::PARTIAL_CONTENT,
            Some(format!("bytes {}-{}/{}", r.start, r.end, sr.size)),
            r.end - r.start + 1,
        )
    } else {
        (StatusCode::OK, None, sr.size)
    };

    let reader = if let Some(r) = &sr.range {
        let len = r.end - r.start + 1;
        use tokio::io::AsyncReadExt;
        Box::pin(sr.reader.take(len))
    } else {
        sr.reader
    };
    let read_ahead_mb = state.settings.read().await.cache.read_ahead_mb;
    let reader = if read_ahead_mb > 0 {
        let capacity = (read_ahead_mb as usize)
            .saturating_mul(1024)
            .saturating_mul(1024);
        if capacity == 0 {
            reader
        } else {
            Box::pin(tokio::io::BufReader::with_capacity(capacity, reader))
        }
    } else {
        reader
    };
    let stream = ReaderStream::new(reader);
    let body = Body::from_stream(stream);

    let mut resp = Response::builder()
        .status(status)
        .body(body)
        .unwrap_or_else(|_| Response::new(Body::empty()));
    if let Ok(v) = length.to_string().parse() {
        resp.headers_mut().insert(header::CONTENT_LENGTH, v);
    }
    if let Some(cr) = content_range
        && let Ok(v) = cr.parse()
    {
        resp.headers_mut().insert(header::CONTENT_RANGE, v);
    }
    if let Ok(v) = "bytes".parse() {
        resp.headers_mut().insert(header::ACCEPT_RANGES, v);
    }
    let mut inline_media = false;
    if let Ok(files) = state.torrents.files(&hash).await
        && let Some(f) = files.iter().find(|f| f.id == id)
    {
        let mime = mime_guess::from_path(&f.path).first_or_octet_stream();
        inline_media = is_inline_media(mime.as_ref());
        if let Ok(v) = mime.as_ref().parse() {
            resp.headers_mut().insert(header::CONTENT_TYPE, v);
        }
    }
    // Torrent filenames and contents are untrusted. Only actual media may be
    // rendered inline; HTML, SVG, XML, and other active formats are downloads.
    let disposition = if inline_media { "inline" } else { "attachment" };
    if let Ok(v) = disposition.parse() {
        resp.headers_mut().insert(header::CONTENT_DISPOSITION, v);
    }
    // Defense in depth for browsers that render a media response in a document.
    for (name, value) in [
        (
            "content-security-policy",
            "sandbox; default-src 'none'; media-src 'self'",
        ),
        ("x-content-type-options", "nosniff"),
    ] {
        if let (Ok(name), Ok(value)) = (
            name.parse::<header::HeaderName>(),
            value.parse::<header::HeaderValue>(),
        ) {
            resp.headers_mut().insert(name, value);
        }
    }
    Ok(resp)
}

fn is_inline_media(mime: &str) -> bool {
    let essence = mime.split(';').next().unwrap_or("").trim();
    essence.starts_with("video/") || essence.starts_with("audio/")
}

fn parse_range(h: Option<&axum::http::HeaderValue>) -> Option<ByteRange> {
    let h = h?.to_str().ok()?;
    let h = h.strip_prefix("bytes=")?;
    let part = h.split(',').next()?.trim();
    let (start_str, end_str) = part.split_once('-')?;
    let (start_str, end_str) = (start_str.trim(), end_str.trim());
    if start_str.is_empty() {
        let n: u64 = end_str.parse().ok()?;
        return Some(ByteRange::Suffix(n));
    }
    let start: u64 = start_str.parse().ok()?;
    let end = if end_str.is_empty() {
        None
    } else {
        Some(end_str.parse().ok()?)
    };
    Some(ByteRange::Span { start, end })
}

#[derive(serde::Deserialize, utoipa::ToSchema)]
pub struct StreamTokenReq {
    pub hash: String,
    pub file_id: usize,
}

#[derive(serde::Serialize, utoipa::ToSchema)]
pub struct StreamTokenResp {
    /// Path plus `?token=`, relative to the server origin.
    pub url: String,
    pub expires_in_secs: u64,
}

#[utoipa::path(post, path = "/api/v1/stream-tokens", request_body = StreamTokenReq, responses((status = 200, body = StreamTokenResp), (status = 404), (status = 429)), security(("bearerAuth" = [])))]
pub async fn mint_token(
    State(state): State<AppState>,
    Extension(user): Extension<crate::auth::CurrentUser>,
    Json(req): Json<StreamTokenReq>,
) -> Result<Json<StreamTokenResp>, ServiceError> {
    let info = crate::handlers::torrents::viewable(&state, &user, &req.hash)
        .await
        .ok_or(ServiceError::NotFound)?;
    if !info.files.iter().any(|f| f.id == req.file_id) {
        return Err(ServiceError::NotFound);
    }
    let token = crate::auth::try_mint_stream_token(&user.username, &req.hash, req.file_id)?;
    Ok(Json(StreamTokenResp {
        url: format!("/stream/{}/{}?token={}", req.hash, req.file_id, token),
        expires_in_secs: crate::auth::STREAM_TOKEN_TTL.as_secs(),
    }))
}

#[utoipa::path(get, path = "/play/{hash}/{id}", params(("hash" = String, Path), ("id" = usize, Path)), responses((status = 200), (status = 206), (status = 404), (status = 416)), security(("bearerAuth" = [])))]
pub async fn play(
    State(state): State<AppState>,
    Extension(user): Extension<crate::auth::CurrentUser>,
    Path((hash, id)): Path<(String, usize)>,
    Query(q): Query<StreamQuery>,
    headers: HeaderMap,
) -> Result<Response, ServiceError> {
    stream(
        axum::extract::State(state),
        axum::Extension(user),
        axum::extract::Path((hash, id)),
        axum::extract::Query(q),
        headers,
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::is_inline_media;

    #[test]
    fn only_media_types_are_inline() {
        assert!(is_inline_media("video/mp4"));
        assert!(is_inline_media("audio/mpeg; charset=binary"));
        for active in [
            "text/html",
            "image/svg+xml",
            "application/xhtml+xml",
            "text/xml",
            "application/octet-stream",
        ] {
            assert!(!is_inline_media(active), "{active} must not render inline");
        }
    }
}
