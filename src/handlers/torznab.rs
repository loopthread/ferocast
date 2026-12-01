use crate::error::ServiceError;
use crate::models::TorznabConfig;
use crate::state::AppState;
use crate::torznab;
use axum::{
    Json,
    extract::{Query, State},
};
use serde::Deserialize;

#[derive(Deserialize)]
pub struct SearchQuery {
    pub query: Option<String>,
}

#[utoipa::path(get, path = "/api/v1/torznab/search", params(("query" = Option<String>, Query)), responses((status = 200, body = [torznab::TorznabResult]), (status = 502, description = "Every configured indexer failed")), security(("bearerAuth" = [])))]
pub async fn search(
    State(state): State<AppState>,
    Query(q): Query<SearchQuery>,
) -> Result<Json<Vec<torznab::TorznabResult>>, ServiceError> {
    let settings = state.settings.read().await.clone();
    let query = q.query.unwrap_or_default();
    let mut res = torznab::search_all(&settings, query)
        .await
        .map_err(ServiceError::Upstream)?;
    // Torrents the server already has are not offered again. Results whose hash
    // isn't known from the listing (plain .torrent links) are kept.
    let known = known_hashes(&state).await.map_err(ServiceError::Internal)?;
    res.retain(|r| r.info_hash.as_ref().is_none_or(|h| !known.contains(h)));
    Ok(Json(res))
}

/// Info hashes of every torrent the server has, loaded or saved.
async fn known_hashes(state: &AppState) -> Result<std::collections::HashSet<String>, String> {
    let mut set: std::collections::HashSet<String> = state
        .torrents
        .list()
        .await
        .into_iter()
        .map(|t| t.hash)
        .collect();
    set.extend(
        state
            .storage
            .list_torrents()
            .await?
            .into_iter()
            .map(|t| t.hash),
    );
    Ok(set)
}

#[utoipa::path(post, path = "/api/v1/torznab/test", request_body = TorznabConfig, responses((status = 200)), security(("bearerAuth" = [])))]
pub async fn test(
    State(state): State<AppState>,
    Json(cfg): Json<TorznabConfig>,
) -> Result<Json<serde_json::Value>, ServiceError> {
    let proxy = state.settings.read().await.proxy.clone();
    match torznab::test(cfg, &proxy).await {
        Ok(msg) => Ok(Json(serde_json::json!({"ok": true, "message": msg}))),
        Err(e) => Ok(Json(serde_json::json!({"ok": false, "message": e}))),
    }
}
