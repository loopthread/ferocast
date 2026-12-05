use axum::{
    Json,
    extract::{Extension, State},
    http::StatusCode,
};
use serde_json::{Value, json};

use crate::auth::CurrentUser;
use crate::state::AppState;

fn redact_url(value: &str) -> String {
    if value.is_empty() {
        return value.to_string();
    }
    let Ok(mut url) = reqwest::Url::parse(value) else {
        return "***".into();
    };
    if url.set_username("").is_err() || url.set_password(None).is_err() {
        return "***".into();
    }
    url.set_query(None);
    url.set_fragment(None);
    url.to_string()
}

fn redact_url_field(obj: &mut serde_json::Map<String, Value>, field: &str) {
    let Some(value) = obj.get(field).and_then(Value::as_str) else {
        return;
    };
    let redacted = redact_url(value);
    obj.insert(field.to_string(), Value::String(redacted));
}

#[utoipa::path(post, path = "/mcp", request_body = serde_json::Value, responses((status = 200)), security(("bearerAuth" = [])))]
pub async fn handle(
    State(state): State<AppState>,
    Extension(user): Extension<CurrentUser>,
    Json(req): Json<Value>,
) -> (StatusCode, Json<Value>) {
    if user.role != "admin" {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({
                "jsonrpc": "2.0",
                "id": Value::Null,
                "error": {"code": -32000, "message": "forbidden"}
            })),
        );
    }
    let id = req.get("id").cloned().unwrap_or(Value::Null);
    let method = req.get("method").and_then(|v| v.as_str()).unwrap_or("");
    let params = req.get("params").cloned().unwrap_or_else(|| json!({}));

    let result = match method {
        "initialize" => json!({
            "protocolVersion": "2024-11-05",
            "capabilities": {"tools": {}},
            "serverInfo": {"name": "ferocast", "version": env!("CARGO_PKG_VERSION")}
        }),
        "notifications/initialized" => json!(null),
        "tools/list" => json!({"tools": tool_list()}),
        "tools/call" => {
            let name = params.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let args = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            match call_tool(&state, &user, name, args).await {
                Ok(v) => json!({"content": [{"type": "text", "text": v.to_string()}]}),
                Err(e) => json!({"content": [{"type": "text", "text": e}], "isError": true}),
            }
        }
        _ => {
            return (
                StatusCode::OK,
                Json(json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "error": {"code": -32601, "message": "method not found"}
                })),
            );
        }
    };

    (
        StatusCode::OK,
        Json(json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": result
        })),
    )
}

fn tool_list() -> Value {
    json!([
        {"name": "get_server_info", "description": "Server info", "inputSchema": {"type":"object","properties":{}}},
        {"name": "list_torrents", "description": "List torrents", "inputSchema": {"type":"object","properties":{"category":{"type":"string"},"search":{"type":"string"}}}},
        {"name": "get_torrent", "description": "Get torrent", "inputSchema": {"type":"object","properties":{"hash":{"type":"string"}}, "required":["hash"]}},
        {"name": "add_torrent", "description": "Add torrent", "inputSchema": {"type":"object","properties":{"link":{"type":"string"},"title":{"type":"string"},"category":{"type":"string"},"poster":{"type":"string"},"data":{"type":"string"}}, "required":["link"]}},
        {"name": "update_torrent", "description": "Update torrent", "inputSchema": {"type":"object","properties":{"hash":{"type":"string"},"title":{"type":"string"},"category":{"type":"string"},"poster":{"type":"string"},"data":{"type":"string"}}, "required":["hash"]}},
        {"name": "remove_torrent", "description": "Remove torrent", "inputSchema": {"type":"object","properties":{"hash":{"type":"string"}}, "required":["hash"]}},
        {"name": "get_play_url", "description": "Play url", "inputSchema": {"type":"object","properties":{"hash":{"type":"string"},"file_id":{"type":"integer"}}, "required":["hash","file_id"]}},
        {"name": "get_playlist_url", "description": "Playlist url", "inputSchema": {"type":"object","properties":{"hash":{"type":"string"}}}},
        {"name": "list_viewed", "description": "List viewed", "inputSchema": {"type":"object","properties":{"hash":{"type":"string"}}, "required":["hash"]}},
        {"name": "mark_viewed", "description": "Mark viewed", "inputSchema": {"type":"object","properties":{"hash":{"type":"string"},"file_index":{"type":"integer"},"time_code":{"type":"number"},"duration":{"type":"number"},"watched":{"type":"boolean"}}, "required":["hash","file_index"]}},
        {"name": "unmark_viewed", "description": "Unmark viewed", "inputSchema": {"type":"object","properties":{"hash":{"type":"string"},"file_index":{"type":"integer"}}, "required":["hash","file_index"]}},
        {"name": "get_next_unwatched", "description": "Next unwatched", "inputSchema": {"type":"object","properties":{"category":{"type":"string"},"query":{"type":"string"},"hash":{"type":"string"}}}},
        {"name": "search_torrents", "description": "Search torrents", "inputSchema": {"type":"object","properties":{"query":{"type":"string"}}, "required":["query"]}}
    ])
}

async fn call_tool(
    state: &AppState,
    user: &CurrentUser,
    name: &str,
    args: Value,
) -> Result<Value, String> {
    match name {
        "get_server_info" => {
            let settings = state.settings.read().await.clone();
            // Redact secrets before returning.
            let mut s = serde_json::to_value(&settings).unwrap_or(json!({}));
            if let Some(obj) = s.as_object_mut() {
                if let Some(proxy) = obj.get_mut("proxy").and_then(|v| v.as_object_mut()) {
                    redact_url_field(proxy, "url");
                }
                if let Some(t) = obj.get_mut("tmdb").and_then(|v| v.as_object_mut()) {
                    t.insert("api_key".into(), json!("***"));
                    redact_url_field(t, "api_url");
                    redact_url_field(t, "image_url");
                }
                if let Some(urls) = obj.get_mut("torznab_urls").and_then(|v| v.as_array_mut()) {
                    for u in urls {
                        if let Some(o) = u.as_object_mut() {
                            o.insert("key".into(), json!("***"));
                            redact_url_field(o, "host");
                        }
                    }
                }
            }
            Ok(json!({"name":"ferocast","version":env!("CARGO_PKG_VERSION"),"settings":s}))
        }
        "list_torrents" => {
            let list = state.torrents.list().await;
            let category = args.get("category").and_then(|v| v.as_str());
            let search = args.get("search").and_then(|v| v.as_str());
            let filtered: Vec<_> = list
                .into_iter()
                .filter(|t| category.map(|c| t.category == c).unwrap_or(true))
                .filter(|t| search.map(|s| t.title.contains(s)).unwrap_or(true))
                .collect();
            Ok(json!(filtered))
        }
        "get_torrent" => {
            let hash = args
                .get("hash")
                .and_then(|v| v.as_str())
                .ok_or("missing hash")?;
            let t = state.torrents.get(hash).await.ok_or("not found")?;
            Ok(json!(t))
        }
        "add_torrent" => {
            let link = args
                .get("link")
                .and_then(|v| v.as_str())
                .ok_or("missing link")?
                .to_string();
            let req = crate::models::AddTorrentRequest {
                link,
                title: args
                    .get("title")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string()),
                category: args
                    .get("category")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string()),
                poster: args
                    .get("poster")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string()),
                data: args
                    .get("data")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string()),
                owner: Some(user.username.clone()),
                allow_trackers: true,
            };
            let info = state.torrents.add(req).await.map_err(|e| e.to_string())?;
            Ok(json!(info))
        }
        "update_torrent" => {
            let hash = args
                .get("hash")
                .and_then(|v| v.as_str())
                .ok_or("missing hash")?
                .to_string();
            let req = crate::models::UpdateTorrentRequest {
                title: args
                    .get("title")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string()),
                category: args
                    .get("category")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string()),
                poster: args
                    .get("poster")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string()),
                data: args
                    .get("data")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string()),
            };
            let info = state
                .torrents
                .update(&hash, req)
                .await
                .map_err(|e| e.to_string())?;
            Ok(json!(info))
        }
        "remove_torrent" => {
            let hash = args
                .get("hash")
                .and_then(|v| v.as_str())
                .ok_or("missing hash")?;
            let _link_guard = state.torrent_link_lock.lock().await;
            if state
                .storage
                .get_refcount(hash)
                .await
                .map_err(|e| e.to_string())?
                > 0
            {
                return Err("torrent is linked to media".into());
            }
            state
                .torrents
                .remove(hash)
                .await
                .map_err(|e| e.to_string())?;
            Ok(json!({"ok": true}))
        }
        "get_play_url" => {
            let hash = args
                .get("hash")
                .and_then(|v| v.as_str())
                .ok_or("missing hash")?;
            let file_id = args
                .get("file_id")
                .and_then(|v| v.as_u64())
                .ok_or("missing file_id")? as usize;
            Ok(json!(format!("/play/{}/{}", hash, file_id)))
        }
        "get_playlist_url" => {
            if let Some(hash) = args.get("hash").and_then(|v| v.as_str()) {
                Ok(json!(format!("/playlist/{}.m3u", hash)))
            } else {
                Ok(json!("/playlist/all.m3u"))
            }
        }
        "list_viewed" => {
            let hash = args
                .get("hash")
                .and_then(|v| v.as_str())
                .ok_or("missing hash")?;
            let v = state.torrents.list_viewed(&user.username, hash).await;
            Ok(json!(v))
        }
        "mark_viewed" => {
            let hash = args
                .get("hash")
                .and_then(|v| v.as_str())
                .ok_or("missing hash")?
                .to_string();
            let file_index = args
                .get("file_index")
                .and_then(|v| v.as_u64())
                .ok_or("missing file_index")? as usize;
            let time_code = args
                .get("time_code")
                .and_then(|v| v.as_f64())
                .unwrap_or(0.0);
            let duration = args.get("duration").and_then(|v| v.as_f64()).unwrap_or(0.0);
            let watched = args
                .get("watched")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            state
                .torrents
                .mark_viewed(
                    &user.username,
                    crate::models::ViewedEntry {
                        hash,
                        file_index,
                        time_code,
                        duration,
                        watched,
                    },
                )
                .await;
            Ok(json!({"ok": true}))
        }
        "unmark_viewed" => {
            let hash = args
                .get("hash")
                .and_then(|v| v.as_str())
                .ok_or("missing hash")?;
            let file_index = args
                .get("file_index")
                .and_then(|v| v.as_u64())
                .ok_or("missing file_index")? as usize;
            state
                .torrents
                .unmark_viewed(&user.username, hash, file_index)
                .await;
            Ok(json!({"ok": true}))
        }
        "get_next_unwatched" => {
            let list = state.torrents.list().await;
            let category = args.get("category").and_then(|v| v.as_str());
            let query = args.get("query").and_then(|v| v.as_str());
            let hash_filter = args.get("hash").and_then(|v| v.as_str());
            for t in &list {
                if let Some(c) = category
                    && t.category != c
                {
                    continue;
                }
                if let Some(hf) = hash_filter
                    && t.hash != hf
                {
                    continue;
                }
                if let Some(q) = query
                    && !t.title.contains(q)
                {
                    continue;
                }
                let viewed = state.torrents.list_viewed(&user.username, &t.hash).await;
                for f in &t.files {
                    if !viewed.iter().any(|v| v.file_index == f.id && v.watched) {
                        return Ok(json!({
                            "hash": t.hash,
                            "file_id": f.id,
                            "play_url": format!("/play/{}/{}", t.hash, f.id),
                            "title": t.title
                        }));
                    }
                }
            }
            Ok(json!({"caught_up": true}))
        }
        "search_torrents" => {
            let query = args
                .get("query")
                .and_then(|v| v.as_str())
                .ok_or("missing query")?;
            let settings = state.settings.read().await.clone();
            let res = crate::torznab::search_all(&settings, query.to_string()).await?;
            Ok(json!(res))
        }
        _ => Err("unknown tool".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::redact_url;

    #[test]
    fn redacts_url_credentials_queries_and_fragments() {
        assert_eq!(
            redact_url("http://user:secret@example.com:8080/torznab?apikey=secret#token"),
            "http://example.com:8080/torznab"
        );
        assert_eq!(
            redact_url("socks5h://user@[2001:db8::1]:1080?token=secret"),
            "socks5h://[2001:db8::1]:1080"
        );
    }

    #[test]
    fn preserves_ordinary_url_host_and_path() {
        assert_eq!(
            redact_url("https://example.com/torznab"),
            "https://example.com/torznab"
        );
        assert_eq!(redact_url(""), "");
    }

    #[test]
    fn redacts_malformed_urls_conservatively() {
        assert_eq!(
            redact_url("http://user:secret@example.com:invalid/path?token=secret"),
            "***"
        );
    }
}
