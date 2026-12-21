use crate::auth::CurrentUser;
use crate::error::ServiceError;
use crate::models::{LinkTorrentRequest, MediaItem, MediaSearchResult};
use crate::state::AppState;
use crate::storage::SavedMedia;
use axum::{
    Json,
    extract::{Extension, Path, Query, State},
    http::StatusCode,
};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// Loads a library item owned by the signed-in user. Other users' items look like missing ones.
async fn owned_media(
    state: &AppState,
    id: &str,
    user: &CurrentUser,
) -> Result<SavedMedia, ServiceError> {
    state
        .storage
        .get_media(id)
        .await
        .filter(|m| m.user_id == user.username)
        .ok_or(ServiceError::NotFound)
}

#[derive(Deserialize, ToSchema)]
pub struct ListQuery {
    pub search: Option<String>,
    pub tag: Option<String>,
    pub sort: Option<String>,
    pub limit: Option<usize>,
    pub offset: Option<usize>,
}

async fn torrent_infos(state: &AppState, hashes: Vec<String>) -> Vec<crate::models::TorrentInfo> {
    // Batch-fetch all torrents once instead of N individual lookups.
    let all = state.torrents.list().await;
    let map: std::collections::HashMap<String, crate::models::TorrentInfo> =
        all.into_iter().map(|t| (t.hash.clone(), t)).collect();
    hashes
        .into_iter()
        .map(|h| {
            map.get(&h)
                .cloned()
                .unwrap_or_else(|| crate::models::TorrentInfo {
                    hash: h.clone(),
                    title: h.clone(),
                    category: String::new(),
                    poster: String::new(),
                    data: String::new(),
                    size: 0,
                    downloaded: 0,
                    finished: false,
                    files: vec![],
                    owner: None,
                    peers: 0,
                    seeds: 0,
                    download_speed_mbps: 0.0,
                    upload_speed_mbps: 0.0,
                    state: String::new(),
                    saved_at: 0,
                })
        })
        .collect()
}

/// Deletes a torrent that no library item links any more. A torrent another user
/// owns is kept, so unlinking never removes someone else's download.
async fn drop_if_unused(
    state: &AppState,
    user: &CurrentUser,
    hash: &str,
) -> Result<(), ServiceError> {
    let refcount = state
        .storage
        .get_refcount(hash)
        .await
        .map_err(ServiceError::Internal)?;
    if refcount > 0 {
        return Ok(());
    }
    let owner = state.torrents.get(hash).await.and_then(|t| t.owner);
    if owner.is_some() && owner.as_deref() != Some(user.username.as_str()) {
        return Ok(());
    }
    match state.torrents.remove(hash).await {
        Ok(()) => {}
        // An active stream keeps the saved record until playback stops.
        Err(ServiceError::Conflict(_)) => return Ok(()),
        Err(e) => return Err(e),
    }
    Ok(())
}

#[utoipa::path(get, path = "/api/v1/media", params(("search" = Option<String>, Query), ("tag" = Option<String>, Query), ("sort" = Option<String>, Query), ("limit" = Option<usize>, Query), ("offset" = Option<usize>, Query)), responses((status = 200, body = [MediaItem])), security(("bearerAuth" = [])))]
pub async fn list(
    State(state): State<AppState>,
    Query(q): Query<ListQuery>,
    Extension(user): Extension<CurrentUser>,
) -> Json<Vec<MediaItem>> {
    // Let SQLite filter, sort, and page the common case. Tag matching still
    // needs the in-memory split because tags are a comma-separated string.
    let saved = if q.tag.is_none() {
        state
            .storage
            .list_media_page(
                &user.username,
                q.search.as_deref(),
                q.sort.as_deref(),
                q.limit,
                q.offset.unwrap_or(0),
            )
            .await
    } else {
        let mut saved = state.storage.list_media(&user.username).await;
        if let Some(s) = &q.search {
            let s = s.to_lowercase();
            saved.retain(|m| m.title.to_lowercase().contains(&s));
        }
        if let Some(tag) = &q.tag {
            saved.retain(|m| m.tags.split(',').any(|t| t.trim() == tag));
        }
        if q.sort.as_deref() == Some("title") {
            saved.sort_by(|a, b| a.title.cmp(&b.title));
        } else if q.sort.as_deref() == Some("rating") {
            saved.sort_by(|a, b| {
                b.rating
                    .partial_cmp(&a.rating)
                    .unwrap_or(std::cmp::Ordering::Equal)
            });
        }
        let offset = q.offset.unwrap_or(0);
        if let Some(limit) = q.limit {
            saved = saved.into_iter().skip(offset).take(limit).collect();
        } else if offset > 0 {
            saved = saved.into_iter().skip(offset).collect();
        }
        saved
    };
    // Fetch the torrent list once for all linked torrents.
    let all = state.torrents.list().await;
    let tmap: std::collections::HashMap<String, crate::models::TorrentInfo> =
        all.into_iter().map(|t| (t.hash.clone(), t)).collect();
    // Batch-fetch every link for this user's media in one query.
    let all_links = state.storage.list_links_for_user(&user.username).await;
    let mut links_by_media: std::collections::HashMap<String, Vec<String>> =
        std::collections::HashMap::new();
    for (media_id, hash) in all_links {
        links_by_media.entry(media_id).or_default().push(hash);
    }
    let mut out = vec![];
    for s in saved {
        let raw_links = links_by_media.get(&s.id).cloned().unwrap_or_default();
        let links: Vec<crate::models::TorrentInfo> = raw_links
            .into_iter()
            .map(|h| {
                tmap.get(&h)
                    .cloned()
                    .unwrap_or_else(|| crate::models::TorrentInfo {
                        hash: h.clone(),
                        title: h.clone(),
                        category: String::new(),
                        poster: String::new(),
                        data: String::new(),
                        size: 0,
                        downloaded: 0,
                        finished: false,
                        files: vec![],
                        owner: None,
                        peers: 0,
                        seeds: 0,
                        download_speed_mbps: 0.0,
                        upload_speed_mbps: 0.0,
                        state: String::new(),
                        saved_at: 0,
                    })
            })
            .collect();
        out.push(MediaItem {
            id: s.id,
            user_id: s.user_id,
            tmdb_id: s.tmdb_id,
            media_type: s.media_type,
            title: s.title,
            overview: s.overview,
            poster: s.poster,
            backdrop: s.backdrop,
            year: s.year,
            rating: s.rating,
            tags: s.tags,
            created_at: s.created_at,
            linked_torrents: links,
        });
    }
    Json(out)
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateMediaReq {
    pub tmdb_id: i64,
    pub media_type: String,
    pub title: String,
    pub overview: Option<String>,
    pub poster: Option<String>,
    pub backdrop: Option<String>,
    pub year: Option<String>,
    pub rating: Option<f64>,
}

async fn existing_media_response(
    state: &AppState,
    existing: SavedMedia,
) -> (StatusCode, Json<MediaItem>) {
    let raw_links = state.storage.list_links(&existing.id).await;
    let links = torrent_infos(state, raw_links).await;
    (
        StatusCode::OK,
        Json(MediaItem {
            id: existing.id,
            user_id: existing.user_id,
            tmdb_id: existing.tmdb_id,
            media_type: existing.media_type,
            title: existing.title,
            overview: existing.overview,
            poster: existing.poster,
            backdrop: existing.backdrop,
            year: existing.year,
            rating: existing.rating,
            tags: existing.tags,
            created_at: existing.created_at,
            linked_torrents: links,
        }),
    )
}

#[utoipa::path(post, path = "/api/v1/media", request_body = CreateMediaReq, responses((status = 201, body = MediaItem), (status = 200, body = MediaItem)), security(("bearerAuth" = [])))]
pub async fn create(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    Json(req): Json<CreateMediaReq>,
) -> Result<(StatusCode, Json<MediaItem>), ServiceError> {
    let u = user.username;
    if let Some(existing) = state
        .storage
        .get_media_by_tmdb(&u, req.tmdb_id, &req.media_type)
        .await
    {
        return Ok(existing_media_response(&state, existing).await);
    }
    let id = uuid::Uuid::new_v4().to_string();
    let saved = SavedMedia {
        id: id.clone(),
        user_id: u.clone(),
        tmdb_id: req.tmdb_id,
        media_type: req.media_type.clone(),
        title: req.title.clone(),
        overview: req.overview.clone().unwrap_or_default(),
        poster: req.poster.clone().unwrap_or_default(),
        backdrop: req.backdrop.clone().unwrap_or_default(),
        year: req.year.clone().unwrap_or_default(),
        rating: req.rating.unwrap_or(0.0),
        tags: String::new(),
        created_at: 0,
    };
    let saved = match state.storage.create_media(&saved).await {
        Ok(saved) => saved,
        Err(e) => {
            if let Some(existing) = state
                .storage
                .get_media_by_tmdb(&u, req.tmdb_id, &req.media_type)
                .await
            {
                return Ok(existing_media_response(&state, existing).await);
            }
            return Err(ServiceError::Internal(e));
        }
    };
    Ok((
        StatusCode::CREATED,
        Json(MediaItem {
            id: saved.id,
            user_id: saved.user_id,
            tmdb_id: saved.tmdb_id,
            media_type: saved.media_type,
            title: saved.title,
            overview: saved.overview,
            poster: saved.poster,
            backdrop: saved.backdrop,
            year: saved.year,
            rating: saved.rating,
            tags: saved.tags,
            created_at: saved.created_at,
            linked_torrents: vec![],
        }),
    ))
}

#[utoipa::path(get, path = "/api/v1/media/{id}", params(("id" = String, Path)), responses((status = 200, body = MediaItem), (status = 404)), security(("bearerAuth" = [])))]
pub async fn get(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    Path(id): Path<String>,
) -> Result<Json<MediaItem>, ServiceError> {
    let s = owned_media(&state, &id, &user).await?;
    let raw_links = state.storage.list_links(&id).await;
    let links = torrent_infos(&state, raw_links).await;
    Ok(Json(MediaItem {
        id: s.id,
        user_id: s.user_id,
        tmdb_id: s.tmdb_id,
        media_type: s.media_type,
        title: s.title,
        overview: s.overview,
        poster: s.poster,
        backdrop: s.backdrop,
        year: s.year,
        rating: s.rating,
        tags: s.tags,
        created_at: s.created_at,
        linked_torrents: links,
    }))
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateMediaReq {
    pub title: Option<String>,
    pub overview: Option<String>,
    pub tags: Option<String>,
}

#[utoipa::path(put, path = "/api/v1/media/{id}", params(("id" = String, Path)), request_body = UpdateMediaReq, responses((status = 200, body = MediaItem), (status = 404)), security(("bearerAuth" = [])))]
pub async fn update(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    Path(id): Path<String>,
    Json(req): Json<UpdateMediaReq>,
) -> Result<Json<MediaItem>, ServiceError> {
    let mut s = owned_media(&state, &id, &user).await?;
    if let Some(t) = req.title {
        s.title = t;
    }
    if let Some(o) = req.overview {
        s.overview = o;
    }
    if let Some(tags) = req.tags {
        s.tags = tags;
    }
    state
        .storage
        .update_media(&s)
        .await
        .map_err(ServiceError::Internal)?;
    let raw_links = state.storage.list_links(&id).await;
    let links = torrent_infos(&state, raw_links).await;
    Ok(Json(MediaItem {
        id: s.id,
        user_id: s.user_id,
        tmdb_id: s.tmdb_id,
        media_type: s.media_type,
        title: s.title,
        overview: s.overview,
        poster: s.poster,
        backdrop: s.backdrop,
        year: s.year,
        rating: s.rating,
        tags: s.tags,
        created_at: s.created_at,
        linked_torrents: links,
    }))
}

#[utoipa::path(delete, path = "/api/v1/media/{id}", params(("id" = String, Path)), responses((status = 204), (status = 404)), security(("bearerAuth" = [])))]
pub async fn delete(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    Path(id): Path<String>,
) -> Result<StatusCode, ServiceError> {
    owned_media(&state, &id, &user).await?;
    let _link_guard = state.torrent_link_lock.lock().await;
    let linked = state
        .storage
        .delete_media(&id)
        .await
        .map_err(ServiceError::Internal)?;
    for h in linked {
        drop_if_unused(&state, &user, &h).await?;
    }
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(post, path = "/api/v1/media/{id}/torrents", params(("id" = String, Path)), request_body = LinkTorrentRequest, responses((status = 201), (status = 403), (status = 404)), security(("bearerAuth" = [])))]
pub async fn link_torrent(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    Path(id): Path<String>,
    Json(req): Json<LinkTorrentRequest>,
) -> Result<(StatusCode, Json<serde_json::Value>), ServiceError> {
    owned_media(&state, &id, &user).await?;
    let prepared = crate::handlers::torrents::prepare_link(&state, &user, &req.link).await?;
    let allow_trackers = user.role == "admin";
    let info = match prepared {
        crate::handlers::torrents::PreparedTorrentLink::Link(link) => {
            state
                .torrents
                .add(crate::models::AddTorrentRequest {
                    link,
                    title: req.title.clone(),
                    category: req.category.clone(),
                    poster: None,
                    data: None,
                    owner: Some(user.username.clone()),
                    allow_trackers,
                })
                .await?
        }
        crate::handlers::torrents::PreparedTorrentLink::Metadata(bytes) => {
            state
                .torrents
                .add_bytes(
                    bytes,
                    req.title.clone(),
                    req.category.clone(),
                    None,
                    None,
                    Some(user.username.clone()),
                    allow_trackers,
                )
                .await?
        }
    };
    // URLs and base32 magnets do not reveal the hash until the engine resolves
    // them, so authorization must always be checked after resolution. Serialize
    // the check/link sequence with torrent removal.
    let _link_guard = state.torrent_link_lock.lock().await;
    // Resolution may have taken time. Revalidate both objects after acquiring
    // the lock so a concurrent media/torrent deletion cannot leave a dangling
    // link based on the stale pre-lock snapshot.
    let media = owned_media(&state, &id, &user).await?;
    let hash = info.hash.clone();
    let current = state
        .torrents
        .get(&hash)
        .await
        .ok_or(ServiceError::NotFound)?;
    crate::handlers::torrents::ensure_addable(&state, &user, &current).await?;
    state
        .storage
        .link_torrent(&media.user_id, &id, &hash)
        .await
        .map_err(ServiceError::Internal)?;
    Ok((StatusCode::CREATED, Json(serde_json::json!({"hash": hash}))))
}

#[utoipa::path(delete, path = "/api/v1/media/{id}/torrents/{hash}", params(("id" = String, Path), ("hash" = String, Path)), responses((status = 204)), security(("bearerAuth" = [])))]
pub async fn unlink_torrent(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    Path((id, hash)): Path<(String, String)>,
) -> Result<StatusCode, ServiceError> {
    let media = owned_media(&state, &id, &user).await?;
    let _link_guard = state.torrent_link_lock.lock().await;
    let removed = state
        .storage
        .unlink_torrent(&media.user_id, &id, &hash)
        .await
        .map_err(ServiceError::Internal)?;
    if !removed {
        return Err(ServiceError::NotFound);
    }
    drop_if_unused(&state, &user, &hash).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize, ToSchema)]
pub struct TmdbSearchQuery {
    pub query: Option<String>,
    pub media_type: Option<String>,
}

#[utoipa::path(get, path = "/api/v1/tmdb/search", params(("query" = Option<String>, Query), ("media_type" = Option<String>, Query)), responses((status = 200, body = [MediaSearchResult])), security(("bearerAuth" = [])))]
pub async fn tmdb_search(
    State(state): State<AppState>,
    Query(q): Query<TmdbSearchQuery>,
) -> Result<Json<Vec<MediaSearchResult>>, ServiceError> {
    let query = q.query.clone().unwrap_or_default();
    if query.trim().is_empty() {
        return Ok(Json(vec![]));
    }
    let settings = state.settings.read().await.clone();
    let mt = q.media_type.clone().unwrap_or_else(|| "movie".to_string());
    let res = crate::tmdb::search(&settings, &state.storage, &query, &mt)
        .await
        .map_err(crate::tmdb::api_error)?;
    Ok(Json(res))
}

/// A library item with the exact file the viewer should resume, when one exists.
#[derive(ToSchema, Serialize)]
pub struct ContinueWatchingItem {
    #[serde(flatten)]
    pub media: MediaItem,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resume_hash: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resume_file_id: Option<usize>,
}

#[utoipa::path(get, path = "/api/v1/media/continue", responses((status = 200, body = [ContinueWatchingItem])), security(("bearerAuth" = [])))]
pub async fn continue_watching(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
) -> Json<Vec<ContinueWatchingItem>> {
    let media = state.storage.list_media(&user.username).await;
    let all = state.torrents.list().await;
    let tmap: std::collections::HashMap<String, crate::models::TorrentInfo> =
        all.into_iter().map(|t| (t.hash.clone(), t)).collect();
    let all_links = state.storage.list_links_for_user(&user.username).await;
    let mut links_by_media: std::collections::HashMap<String, Vec<String>> =
        std::collections::HashMap::new();
    let mut tracked_hashes = std::collections::HashSet::new();
    for (media_id, hash) in all_links {
        tracked_hashes.insert(hash.clone());
        links_by_media.entry(media_id).or_default().push(hash);
    }
    let tracked_hashes: Vec<String> = tracked_hashes.into_iter().collect();
    let mut viewed_by_hash: std::collections::HashMap<String, Vec<crate::models::ViewedEntry>> =
        std::collections::HashMap::new();
    for entry in state
        .torrents
        .list_viewed_many(&user.username, &tracked_hashes)
        .await
    {
        viewed_by_hash
            .entry(entry.hash.clone())
            .or_default()
            .push(entry);
    }
    let mut out = vec![];
    for s in media {
        let raw_links = links_by_media.get(&s.id).cloned().unwrap_or_default();
        // Resume the first partially watched file that still has meaningful
        // content left; a position near the end counts as finished.
        let mut resume: Option<(String, usize)> = None;
        for h in &raw_links {
            let Some(info) = tmap.get(h) else { continue };
            let Some(viewed) = viewed_by_hash.get(h) else {
                continue;
            };
            for v in viewed {
                if v.watched || v.time_code <= 0.0 {
                    continue;
                }
                if !info.files.iter().any(|f| f.id == v.file_index) {
                    continue;
                }
                // Once the player reports a duration, treat a position near the
                // end as finished. Legacy rows without a duration stay visible.
                if v.duration > 0.0 && v.time_code >= v.duration - 30.0 {
                    continue;
                }
                resume = Some((h.clone(), v.file_index));
                break;
            }
            if resume.is_some() {
                break;
            }
        }
        if let Some((resume_hash, resume_file_id)) = resume {
            let links: Vec<crate::models::TorrentInfo> = raw_links
                .iter()
                .map(|h| {
                    tmap.get(h)
                        .cloned()
                        .unwrap_or_else(|| crate::models::TorrentInfo {
                            hash: h.clone(),
                            title: h.clone(),
                            category: String::new(),
                            poster: String::new(),
                            data: String::new(),
                            size: 0,
                            downloaded: 0,
                            finished: false,
                            files: vec![],
                            owner: None,
                            peers: 0,
                            seeds: 0,
                            download_speed_mbps: 0.0,
                            upload_speed_mbps: 0.0,
                            state: String::new(),
                            saved_at: 0,
                        })
                })
                .collect();
            out.push(ContinueWatchingItem {
                media: MediaItem {
                    id: s.id,
                    user_id: s.user_id,
                    tmdb_id: s.tmdb_id,
                    media_type: s.media_type,
                    title: s.title,
                    overview: s.overview,
                    poster: s.poster,
                    backdrop: s.backdrop,
                    year: s.year,
                    rating: s.rating,
                    tags: s.tags,
                    created_at: s.created_at,
                    linked_torrents: links,
                },
                resume_hash: Some(resume_hash),
                resume_file_id: Some(resume_file_id),
            });
        }
    }
    Json(out)
}

#[utoipa::path(get, path = "/api/v1/tmdb/trending", params(("media_type" = Option<String>, Query)), responses((status = 200, body = [MediaSearchResult])), security(("bearerAuth" = [])))]
pub async fn tmdb_trending(
    State(state): State<AppState>,
    Query(q): Query<TmdbSearchQuery>,
) -> Result<Json<Vec<MediaSearchResult>>, ServiceError> {
    let settings = state.settings.read().await.clone();
    let mt = q.media_type.clone().unwrap_or_else(|| "movie".to_string());
    let res = crate::tmdb::trending(&settings, &state.storage, &mt)
        .await
        .map_err(crate::tmdb::api_error)?;
    Ok(Json(res))
}

#[utoipa::path(get, path = "/api/v1/tmdb/popular", params(("media_type" = Option<String>, Query)), responses((status = 200, body = [MediaSearchResult])), security(("bearerAuth" = [])))]
pub async fn tmdb_popular(
    State(state): State<AppState>,
    Query(q): Query<TmdbSearchQuery>,
) -> Result<Json<Vec<MediaSearchResult>>, ServiceError> {
    let settings = state.settings.read().await.clone();
    let mt = q.media_type.clone().unwrap_or_else(|| "movie".to_string());
    let res = crate::tmdb::popular(&settings, &state.storage, &mt)
        .await
        .map_err(crate::tmdb::api_error)?;
    Ok(Json(res))
}

#[utoipa::path(get, path = "/api/v1/tmdb/top_rated", params(("media_type" = Option<String>, Query)), responses((status = 200, body = [MediaSearchResult])), security(("bearerAuth" = [])))]
pub async fn tmdb_top_rated(
    State(state): State<AppState>,
    Query(q): Query<TmdbSearchQuery>,
) -> Result<Json<Vec<MediaSearchResult>>, ServiceError> {
    let settings = state.settings.read().await.clone();
    let mt = q.media_type.clone().unwrap_or_else(|| "movie".to_string());
    let res = crate::tmdb::top_rated(&settings, &state.storage, &mt)
        .await
        .map_err(crate::tmdb::api_error)?;
    Ok(Json(res))
}

#[utoipa::path(get, path = "/api/v1/tmdb/now_playing", responses((status = 200, body = [MediaSearchResult])), security(("bearerAuth" = [])))]
pub async fn tmdb_now_playing(
    State(state): State<AppState>,
) -> Result<Json<Vec<MediaSearchResult>>, ServiceError> {
    let settings = state.settings.read().await.clone();
    let res = crate::tmdb::now_playing(&settings, &state.storage)
        .await
        .map_err(crate::tmdb::api_error)?;
    Ok(Json(res))
}

#[utoipa::path(get, path = "/api/v1/tmdb/upcoming", responses((status = 200, body = [MediaSearchResult])), security(("bearerAuth" = [])))]
pub async fn tmdb_upcoming(
    State(state): State<AppState>,
) -> Result<Json<Vec<MediaSearchResult>>, ServiceError> {
    let settings = state.settings.read().await.clone();
    let res = crate::tmdb::upcoming(&settings, &state.storage)
        .await
        .map_err(crate::tmdb::api_error)?;
    Ok(Json(res))
}

#[utoipa::path(get, path = "/api/v1/tmdb/airing_today", responses((status = 200, body = [MediaSearchResult])), security(("bearerAuth" = [])))]
pub async fn tmdb_airing_today(
    State(state): State<AppState>,
) -> Result<Json<Vec<MediaSearchResult>>, ServiceError> {
    let settings = state.settings.read().await.clone();
    let res = crate::tmdb::airing_today(&settings, &state.storage)
        .await
        .map_err(crate::tmdb::api_error)?;
    Ok(Json(res))
}

#[utoipa::path(get, path = "/api/v1/tmdb/details", params(("query" = Option<String>, Query), ("media_type" = Option<String>, Query)), responses((status = 200, body = crate::models::MediaDetails)), security(("bearerAuth" = [])))]
pub async fn tmdb_details(
    State(state): State<AppState>,
    Query(q): Query<TmdbSearchQuery>,
) -> Result<Json<crate::models::MediaDetails>, ServiceError> {
    let id = q
        .query
        .clone()
        .unwrap_or_default()
        .parse::<i64>()
        .map_err(|_| ServiceError::Invalid("invalid id".into()))?;
    let mt = q.media_type.clone().unwrap_or_else(|| "movie".to_string());
    let settings = state.settings.read().await.clone();
    let res = crate::tmdb::details(&settings, &state.storage, &mt, id)
        .await
        .map_err(crate::tmdb::api_error)?;
    Ok(Json(res))
}

#[utoipa::path(get, path = "/api/v1/media/by_tmdb", params(("query" = Option<String>, Query), ("media_type" = Option<String>, Query)), responses((status = 200, body = Option<MediaItem>)), security(("bearerAuth" = [])))]
pub async fn media_by_tmdb(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    Query(q): Query<TmdbSearchQuery>,
) -> Result<Json<Option<MediaItem>>, ServiceError> {
    let id = q
        .query
        .clone()
        .unwrap_or_default()
        .parse::<i64>()
        .map_err(|_| ServiceError::Invalid("invalid id".into()))?;
    let mt = q.media_type.clone().unwrap_or_else(|| "movie".to_string());
    let found = state
        .storage
        .get_media_by_tmdb(&user.username, id, &mt)
        .await;
    if let Some(s) = found {
        let raw_links = state.storage.list_links(&s.id).await;
        let links = torrent_infos(&state, raw_links).await;
        return Ok(Json(Some(MediaItem {
            id: s.id,
            user_id: s.user_id,
            tmdb_id: s.tmdb_id,
            media_type: s.media_type,
            title: s.title,
            overview: s.overview,
            poster: s.poster,
            backdrop: s.backdrop,
            year: s.year,
            rating: s.rating,
            tags: s.tags,
            created_at: s.created_at,
            linked_torrents: links,
        })));
    }
    Ok(Json(None))
}

#[utoipa::path(get, path = "/api/v1/tmdb/on_the_air", responses((status = 200, body = [MediaSearchResult])), security(("bearerAuth" = [])))]
pub async fn tmdb_on_the_air(
    State(state): State<AppState>,
) -> Result<Json<Vec<MediaSearchResult>>, ServiceError> {
    let settings = state.settings.read().await.clone();
    let res = crate::tmdb::on_the_air(&settings, &state.storage)
        .await
        .map_err(crate::tmdb::api_error)?;
    Ok(Json(res))
}
