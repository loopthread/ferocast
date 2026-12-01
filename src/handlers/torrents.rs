use crate::error::ServiceError;
use crate::models::{AddTorrentRequest, TorrentStats, UpdateTorrentRequest};
use crate::state::AppState;
use axum::{
    Json,
    extract::{Extension, Multipart, Path, Query, State},
    http::StatusCode,
};

#[derive(serde::Deserialize)]
pub struct TorrentListQuery {
    pub limit: Option<usize>,
    pub offset: Option<usize>,
}

/// Read access: admins, the owner, and anyone whose library links the torrent.
pub async fn can_view(
    state: &AppState,
    user: &crate::auth::CurrentUser,
    info: &crate::models::TorrentInfo,
) -> bool {
    user.role == "admin"
        || info.owner.as_deref() == Some(user.username.as_str())
        || state
            .storage
            .user_links_torrent(&user.username, &info.hash)
            .await
}

/// Edit and remove access: admins and the owner only.
pub fn can_manage(user: &crate::auth::CurrentUser, info: &crate::models::TorrentInfo) -> bool {
    user.role == "admin" || info.owner.as_deref() == Some(user.username.as_str())
}

/// Loads a torrent the caller may view. None covers both "missing" and "not
/// visible", so callers can't tell the two apart.
pub async fn viewable(
    state: &AppState,
    user: &crate::auth::CurrentUser,
    hash: &str,
) -> Option<crate::models::TorrentInfo> {
    let info = state.torrents.get(hash).await?;
    can_view(state, user, &info).await.then_some(info)
}

/// Keeps only the torrents the caller may view.
pub async fn filter_viewable(
    state: &AppState,
    user: &crate::auth::CurrentUser,
    all: Vec<crate::models::TorrentInfo>,
) -> Vec<crate::models::TorrentInfo> {
    if user.role == "admin" {
        return all;
    }
    let linked: std::collections::HashSet<String> = state
        .storage
        .linked_hashes(&user.username)
        .await
        .into_iter()
        .collect();
    all.into_iter()
        .filter(|t| t.owner.as_deref() == Some(user.username.as_str()) || linked.contains(&t.hash))
        .collect()
}

#[utoipa::path(get, path = "/api/v1/torrents", params(("limit" = Option<usize>, Query), ("offset" = Option<usize>, Query)), responses((status = 200, body = [crate::models::TorrentInfo])), security(("bearerAuth" = [])))]
pub async fn list(
    State(state): State<AppState>,
    Extension(user): Extension<crate::auth::CurrentUser>,
    Query(q): Query<TorrentListQuery>,
) -> Json<Vec<crate::models::TorrentInfo>> {
    let all = state.torrents.list().await;
    let filtered = filter_viewable(&state, &user, all).await;
    let offset = q.offset.unwrap_or(0);
    let out: Vec<_> = if let Some(limit) = q.limit {
        filtered.into_iter().skip(offset).take(limit).collect()
    } else if offset > 0 {
        filtered.into_iter().skip(offset).collect()
    } else {
        filtered
    };
    Json(out)
}

#[utoipa::path(get, path = "/api/v1/torrents/{hash}", params(("hash" = String, Path)), responses((status = 200, body = crate::models::TorrentInfo), (status = 404)), security(("bearerAuth" = [])))]
pub async fn get(
    State(state): State<AppState>,
    Extension(user): Extension<crate::auth::CurrentUser>,
    Path(hash): Path<String>,
) -> Result<Json<crate::models::TorrentInfo>, ServiceError> {
    let info = viewable(&state, &user, &hash)
        .await
        .ok_or(ServiceError::NotFound)?;
    Ok(Json(info))
}

#[utoipa::path(get, path = "/api/v1/torrents/{hash}/stats", params(("hash" = String, Path)), responses((status = 200, body = TorrentStats), (status = 404)), security(("bearerAuth" = [])))]
pub async fn stats(
    State(state): State<AppState>,
    Extension(user): Extension<crate::auth::CurrentUser>,
    Path(hash): Path<String>,
) -> Result<Json<TorrentStats>, ServiceError> {
    let info = viewable(&state, &user, &hash)
        .await
        .ok_or(ServiceError::NotFound)?;
    let progress = if info.size > 0 {
        info.downloaded as f64 / info.size as f64
    } else {
        0.0
    };
    Ok(Json(TorrentStats {
        hash: info.hash,
        state: if info.state.is_empty() {
            "unknown".into()
        } else {
            info.state
        },
        peers: info.peers,
        seeds: info.seeds,
        download_speed_mbps: info.download_speed_mbps,
        upload_speed_mbps: info.upload_speed_mbps,
        downloaded: info.downloaded,
        total: info.size,
        progress,
        finished: info.finished,
        error: None,
    }))
}

/// A link that is safe to hand to the torrent engine. Non-admin HTTP URLs are
/// downloaded here, with redirects disabled and a strict size cap, so the
/// engine cannot be tricked into fetching a different destination.
pub enum PreparedTorrentLink {
    Link(String),
    Metadata(Vec<u8>),
}

/// Non-admins may add magnet links, bare info hashes, and http(s) links on the
/// host of a configured Torznab indexer. Other URLs would make the server fetch
/// arbitrary addresses, so they are admin-only.
pub async fn prepare_link(
    state: &AppState,
    user: &crate::auth::CurrentUser,
    link: &str,
) -> Result<PreparedTorrentLink, ServiceError> {
    let link = link.trim();
    if link.is_empty() {
        return Err(ServiceError::Invalid("link is empty".into()));
    }
    let is_bare_hash = link.len() == 40 && link.bytes().all(|b| b.is_ascii_hexdigit());
    if user.role == "admin" || link.starts_with("magnet:") || is_bare_hash {
        return Ok(PreparedTorrentLink::Link(link.to_string()));
    }

    let parsed = url::Url::parse(link).map_err(|_| {
        ServiceError::Forbidden("only admins can add torrents from this URL".into())
    })?;
    if !matches!(parsed.scheme(), "http" | "https")
        || !parsed.username().is_empty()
        || parsed.password().is_some()
    {
        return Err(ServiceError::Forbidden(
            "only admins can add torrents from this URL".into(),
        ));
    }
    let Some(origin) = url_origin(link) else {
        return Err(ServiceError::Forbidden(
            "only admins can add torrents from this URL".into(),
        ));
    };
    let settings = state.settings.read().await;
    if !settings
        .torznab_urls
        .iter()
        .filter_map(|c| url_origin(&c.host))
        .any(|allowed| allowed == origin)
    {
        return Err(ServiceError::Forbidden(
            "only admins can add torrents from this URL".into(),
        ));
    }
    let proxy = settings.proxy.clone();
    drop(settings);

    let client = crate::http::torrent_metadata_client(&proxy)
        .map_err(|e| ServiceError::Internal(format!("cannot configure torrent download: {e}")))?;
    let mut response = client
        .get(parsed)
        .send()
        .await
        .map_err(|e| ServiceError::Upstream(e.without_url().to_string()))?;
    if !response.status().is_success() {
        return Err(ServiceError::Upstream(format!(
            "torrent metadata download returned {}",
            response.status()
        )));
    }
    if response
        .content_length()
        .is_some_and(|len| len > crate::services::torrent::MAX_TORRENT_METADATA_BYTES as u64)
    {
        return Err(ServiceError::Invalid(
            "torrent metadata is too large".into(),
        ));
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|e| ServiceError::Upstream(e.without_url().to_string()))?
    {
        if bytes.len().saturating_add(chunk.len())
            > crate::services::torrent::MAX_TORRENT_METADATA_BYTES
        {
            return Err(ServiceError::Invalid(
                "torrent metadata is too large".into(),
            ));
        }
        bytes.extend_from_slice(&chunk);
    }
    if bytes.is_empty() {
        return Err(ServiceError::Invalid("empty torrent".into()));
    }
    Ok(PreparedTorrentLink::Metadata(bytes))
}

/// Adding a torrent that already exists returns the existing record. Hide that
/// record from callers who can't view it, so their add reveals no metadata.
pub async fn ensure_addable(
    state: &AppState,
    user: &crate::auth::CurrentUser,
    info: &crate::models::TorrentInfo,
) -> Result<(), ServiceError> {
    if can_view(state, user, info).await {
        return Ok(());
    }
    Err(ServiceError::Conflict(
        "this torrent was already added by another user".into(),
    ))
}

/// Lowercased host of an http(s) URL, parsed with the same URL rules as reqwest.
#[cfg(test)]
fn url_host(url: &str) -> Option<String> {
    let parsed = url::Url::parse(url).ok()?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return None;
    }
    parsed.host_str().map(|host| {
        host.trim_start_matches('[')
            .trim_end_matches(']')
            .to_ascii_lowercase()
    })
}

/// Scheme, hostname, and effective port. Paths remain flexible because many
/// indexers serve API and download endpoints from different paths on one origin.
fn url_origin(url: &str) -> Option<String> {
    let parsed = url::Url::parse(url).ok()?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return None;
    }
    let host = parsed.host_str()?;
    Some(format!(
        "{}://{}:{}",
        parsed.scheme(),
        host.to_ascii_lowercase(),
        parsed.port_or_known_default()?
    ))
}

#[utoipa::path(post, path = "/api/v1/torrents", request_body = AddTorrentRequest, responses((status = 201, body = crate::models::TorrentInfo), (status = 403)), security(("bearerAuth" = [])))]
pub async fn add(
    State(state): State<AppState>,
    Extension(user): Extension<crate::auth::CurrentUser>,
    Json(mut req): Json<AddTorrentRequest>,
) -> Result<(StatusCode, Json<crate::models::TorrentInfo>), ServiceError> {
    let prepared = prepare_link(&state, &user, &req.link).await?;
    req.owner = Some(user.username.clone());
    req.allow_trackers = user.role == "admin";
    let info = match prepared {
        PreparedTorrentLink::Link(link) => {
            req.link = link;
            state.torrents.add(req).await?
        }
        PreparedTorrentLink::Metadata(bytes) => {
            state
                .torrents
                .add_bytes(
                    bytes,
                    req.title,
                    req.category,
                    req.poster,
                    req.data,
                    req.owner,
                    req.allow_trackers,
                )
                .await?
        }
    };
    ensure_addable(&state, &user, &info).await?;
    Ok((StatusCode::CREATED, Json(info)))
}

#[utoipa::path(patch, path = "/api/v1/torrents/{hash}", params(("hash" = String, Path)), request_body = UpdateTorrentRequest, responses((status = 200, body = crate::models::TorrentInfo), (status = 404)), security(("bearerAuth" = [])))]
pub async fn update(
    State(state): State<AppState>,
    Extension(user): Extension<crate::auth::CurrentUser>,
    Path(hash): Path<String>,
    Json(req): Json<UpdateTorrentRequest>,
) -> Result<Json<crate::models::TorrentInfo>, ServiceError> {
    let info = viewable(&state, &user, &hash)
        .await
        .ok_or(ServiceError::NotFound)?;
    if !can_manage(&user, &info) {
        return Err(ServiceError::Forbidden(
            "only the owner can change this torrent".into(),
        ));
    }
    let info = state.torrents.update(&hash, req).await?;
    Ok(Json(info))
}

#[utoipa::path(delete, path = "/api/v1/torrents/{hash}", params(("hash" = String, Path)), responses((status = 204), (status = 404), (status = 409)), security(("bearerAuth" = [])))]
pub async fn remove(
    State(state): State<AppState>,
    Extension(user): Extension<crate::auth::CurrentUser>,
    Path(hash): Path<String>,
) -> Result<StatusCode, ServiceError> {
    let info = viewable(&state, &user, &hash)
        .await
        .ok_or(ServiceError::NotFound)?;
    if !can_manage(&user, &info) {
        return Err(ServiceError::Forbidden(
            "only the owner can remove this torrent".into(),
        ));
    }
    let _link_guard = state.torrent_link_lock.lock().await;
    if state
        .storage
        .get_refcount(&hash)
        .await
        .map_err(ServiceError::Internal)?
        > 0
    {
        return Err(ServiceError::Conflict("torrent is linked to media".into()));
    }
    state.torrents.remove(&hash).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(get, path = "/api/v1/torrents/{hash}/files", params(("hash" = String, Path)), responses((status = 200, body = [crate::models::FileInfo]), (status = 404)), security(("bearerAuth" = [])))]
pub async fn files(
    State(state): State<AppState>,
    Extension(user): Extension<crate::auth::CurrentUser>,
    Path(hash): Path<String>,
) -> Result<Json<Vec<crate::models::FileInfo>>, ServiceError> {
    viewable(&state, &user, &hash)
        .await
        .ok_or(ServiceError::NotFound)?;
    let files = state.torrents.files(&hash).await?;
    Ok(Json(files))
}

#[utoipa::path(post, path = "/api/v1/torrents/upload", responses((status = 201, body = crate::models::TorrentInfo)), security(("bearerAuth" = [])))]
pub async fn upload(
    State(state): State<AppState>,
    Extension(user): Extension<crate::auth::CurrentUser>,
    mut multipart: Multipart,
) -> Result<(StatusCode, Json<crate::models::TorrentInfo>), ServiceError> {
    let mut bytes = Vec::new();
    let mut title = None;
    let mut category = None;
    let mut poster = None;
    let mut data = None;
    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|e| ServiceError::Invalid(e.to_string()))?
    {
        let name = field.name().unwrap_or("").to_string();
        if name == "torrent" || name == "file" {
            bytes = field
                .bytes()
                .await
                .map_err(|e| ServiceError::Invalid(e.to_string()))?
                .to_vec();
        } else {
            let val = field
                .text()
                .await
                .map_err(|e| ServiceError::Invalid(e.to_string()))?;
            match name.as_str() {
                "title" => title = Some(val),
                "category" => category = Some(val),
                "poster" => poster = Some(val),
                "data" => data = Some(val),
                _ => {}
            }
        }
    }
    let info = state
        .torrents
        .add_bytes(
            bytes,
            title,
            category,
            poster,
            data,
            Some(user.username.clone()),
            user.role == "admin",
        )
        .await?;
    ensure_addable(&state, &user, &info).await?;
    Ok((StatusCode::CREATED, Json(info)))
}

#[cfg(test)]
mod tests {
    use super::{url_host, url_origin};

    #[test]
    fn url_host_extracts_host() {
        assert_eq!(
            url_host("https://Indexer.LAN:9117/api?x=1"),
            Some("indexer.lan".into())
        );
        assert_eq!(
            url_host("http://user:pw@host.example/a"),
            Some("host.example".into())
        );
        assert_eq!(url_host("http://[::1]:8080/x"), Some("::1".into()));
        assert_eq!(
            url_host("https://evil.example@trusted.example/"),
            Some("trusted.example".into())
        );
        assert_eq!(
            url_host("https://evil.example\\@trusted.example/x.torrent"),
            Some("evil.example".into())
        );
        assert_eq!(url_host("magnet:?xt=urn:btih:abc"), None);
        assert_eq!(url_host("ftp://host/x"), None);
        assert_eq!(url_host("https:///nohost"), Some("nohost".into()));
        assert_eq!(
            url_origin("https://Indexer.LAN/api"),
            url_origin("https://indexer.lan/download/1.torrent")
        );
        assert_ne!(
            url_origin("https://indexer.lan/api"),
            url_origin("http://indexer.lan/download/1.torrent")
        );
        assert_ne!(
            url_origin("https://indexer.lan/api"),
            url_origin("https://indexer.lan:8443/download/1.torrent")
        );
    }
}
