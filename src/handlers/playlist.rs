use crate::auth::CurrentUser;
use crate::error::ServiceError;
use crate::state::AppState;
use axum::{
    extract::{ConnectInfo, Extension, Path, State},
    http::{HeaderMap, StatusCode, header},
    response::IntoResponse,
};
use std::net::{IpAddr, SocketAddr};

fn host_from(headers: &HeaderMap) -> String {
    headers
        .get(header::HOST)
        .and_then(|h| h.to_str().ok())
        .unwrap_or("localhost")
        .to_string()
}

fn request_is_https(tls: bool, peer: IpAddr, headers: &HeaderMap, trusted: &[IpAddr]) -> bool {
    if tls {
        return true;
    }
    if !trusted.contains(&peer) {
        return false;
    }
    headers
        .get("x-forwarded-proto")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split(',').next())
        .is_some_and(|proto| proto.trim().eq_ignore_ascii_case("https"))
}

/// Each entry gets its own stream link token. The caller's session token is
/// never written into the file.
fn build_m3u(
    torrents: &[crate::models::TorrentInfo],
    filter: Option<&str>,
    username: &str,
    host: &str,
    https: bool,
) -> Result<String, ServiceError> {
    let scheme = if https { "https" } else { "http" };
    let mut body = String::from("#EXTM3U\n");
    for t in torrents {
        if let Some(h) = filter
            && t.hash != h
        {
            continue;
        }
        for f in &t.files {
            let token = crate::auth::try_mint_stream_token(username, &t.hash, f.id)?;
            let url = format!(
                "{scheme}://{host}/stream/{}/{}?token={}",
                t.hash, f.id, token
            );
            body.push_str(&format!("#EXTINF:-1,{}\n{}\n", f.path, url));
        }
    }
    Ok(body)
}

#[utoipa::path(get, path = "/playlist/{*path}", params(("path" = String, Path)), responses((status = 200), (status = 404), (status = 429)), security(("bearerAuth" = [])))]
pub async fn one(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    tls: Option<Extension<crate::auth::TlsRequest>>,
    connect: ConnectInfo<SocketAddr>,
    Path(path): Path<String>,
    headers: HeaderMap,
) -> Result<impl IntoResponse, ServiceError> {
    let hash = path.strip_suffix(".m3u").unwrap_or(&path).to_string();
    let info = crate::handlers::torrents::viewable(&state, &user, &hash)
        .await
        .ok_or(ServiceError::NotFound)?;
    let https = request_is_https(
        tls.is_some(),
        connect.0.ip(),
        &headers,
        &state.trusted_proxies,
    );
    let body = build_m3u(&[info], None, &user.username, &host_from(&headers), https)?;
    Ok((
        StatusCode::OK,
        [(header::CONTENT_TYPE, "audio/x-mpegurl")],
        body,
    ))
}

#[utoipa::path(get, path = "/playlist/all.m3u", responses((status = 200), (status = 429)), security(("bearerAuth" = [])))]
pub async fn all(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    tls: Option<Extension<crate::auth::TlsRequest>>,
    connect: ConnectInfo<SocketAddr>,
    headers: HeaderMap,
) -> Result<impl IntoResponse, ServiceError> {
    let list = state.torrents.list().await;
    let list = crate::handlers::torrents::filter_viewable(&state, &user, list).await;
    let https = request_is_https(
        tls.is_some(),
        connect.0.ip(),
        &headers,
        &state.trusted_proxies,
    );
    let body = build_m3u(&list, None, &user.username, &host_from(&headers), https)?;
    Ok((
        StatusCode::OK,
        [(header::CONTENT_TYPE, "audio/x-mpegurl")],
        body,
    ))
}
