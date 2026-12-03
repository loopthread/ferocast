use crate::models::MediaSearchResult;
use crate::models::{AppSettings, TMDBConfig, is_loopback_host};
use crate::storage::Storage;

pub const NO_API_KEY: &str = "TMDB API key not configured";

/// Maps a TMDB failure to an API error. A missing key is a configuration
/// problem for the admin; anything else is an upstream failure.
pub fn api_error(msg: String) -> crate::error::ServiceError {
    if msg == NO_API_KEY {
        crate::error::ServiceError::Invalid(msg)
    } else {
        crate::error::ServiceError::Upstream(msg)
    }
}

fn api_key(cfg: &TMDBConfig) -> String {
    if !cfg.api_key.is_empty() {
        cfg.api_key.clone()
    } else {
        std::env::var("TMDB_API_KEY").unwrap_or_default()
    }
}

fn base_url(cfg: &TMDBConfig) -> Result<String, String> {
    let mut base = if cfg.api_url.is_empty() {
        "https://api.themoviedb.org".to_string()
    } else {
        cfg.api_url.trim_end_matches('/').to_string()
    };
    // strip a trailing /3 if the user pasted the full API base
    if base.ends_with("/3") {
        base.truncate(base.len() - 2);
        base = base.trim_end_matches('/').to_string();
    }
    // Settings validation already enforces this, but keep the key off plaintext
    // connections even if a non-HTTPS value reaches this function directly.
    let parsed =
        url::Url::parse(&base).map_err(|e| format!("TMDB API URL is not a valid URL: {e}"))?;
    if parsed.scheme() != "https" && !(parsed.scheme() == "http" && is_loopback_host(&parsed)) {
        return Err("TMDB API URL must use https".into());
    }
    Ok(base)
}

fn image_base(cfg: &TMDBConfig) -> String {
    let base = if cfg.image_url.is_empty() {
        "https://image.tmdb.org".to_string()
    } else {
        cfg.image_url.trim_end_matches('/').to_string()
    };
    if base.ends_with("/t/p") {
        base
    } else {
        format!("{}/t/p", base)
    }
}

/// Fetches a TMDB JSON document for `path` (which starts with `/3/` and carries
/// any query parameters except the key). Successful responses are kept in the
/// database for the configured time, so repeat views don't call TMDB again.
async fn get_json(
    settings: &AppSettings,
    storage: &Storage,
    path: &str,
) -> Result<serde_json::Value, String> {
    let cfg = &settings.tmdb;
    let key = api_key(cfg);
    if key.is_empty() {
        return Err(NO_API_KEY.into());
    }
    let base = base_url(cfg)?;
    let cache_key = format!("{base}{path}");
    let max_age = cfg.cache_hours.saturating_mul(3600) as i64;
    if max_age > 0
        && let Some(body) = storage.tmdb_cache_get(&cache_key, max_age).await
        && let Ok(json) = serde_json::from_str(&body)
    {
        return Ok(json);
    }
    let sep = if path.contains('?') { '&' } else { '?' };
    let url = format!("{base}{path}{sep}api_key={key}");
    let client = crate::http::client(&settings.proxy)
        .map_err(|e| format!("cannot configure TMDB HTTP client: {e}"))?;
    let resp = client
        .get(&url)
        .send()
        .await
        .map_err(|e| e.without_url().to_string())?;
    if !resp.status().is_success() {
        return Err(format!("tmdb http {}", resp.status()));
    }
    let body = crate::http::response_text_limited(
        resp,
        crate::http::MAX_UPSTREAM_RESPONSE_BYTES,
        "TMDB response",
    )
    .await?;
    let json: serde_json::Value = serde_json::from_str(&body).map_err(|e| e.to_string())?;
    if max_age > 0 {
        let _ = storage.tmdb_cache_put(&cache_key, &body).await;
    }
    Ok(json)
}

pub async fn search(
    settings: &AppSettings,
    storage: &Storage,
    query: &str,
    media_type: &str,
) -> Result<Vec<MediaSearchResult>, String> {
    let cfg = &settings.tmdb;
    let endpoint = if media_type == "tv" { "tv" } else { "movie" };
    let path = format!("/3/search/{}?query={}", endpoint, url_encode(query));
    let json = get_json(settings, storage, &path).await?;
    let results = json
        .get("results")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let mut out = vec![];
    for r in results {
        let title = r
            .get("title")
            .or_else(|| r.get("name"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let year = r
            .get("release_date")
            .or_else(|| r.get("first_air_date"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .chars()
            .take(4)
            .collect();
        let poster = r
            .get("poster_path")
            .and_then(|v| v.as_str())
            .map(|p| format!("{}/w500{}", image_base(cfg), p))
            .unwrap_or_default();
        let backdrop = r
            .get("backdrop_path")
            .and_then(|v| v.as_str())
            .map(|p| format!("{}/w780{}", image_base(cfg), p))
            .unwrap_or_default();
        out.push(MediaSearchResult {
            id: r.get("id").and_then(|v| v.as_i64()).unwrap_or(0),
            title,
            overview: r
                .get("overview")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            poster,
            backdrop,
            year,
            rating: r
                .get("vote_average")
                .and_then(|v| v.as_f64())
                .unwrap_or(0.0),
            media_type: media_type.to_string(),
        });
    }
    Ok(out)
}

pub async fn trending(
    settings: &AppSettings,
    storage: &Storage,
    media_type: &str,
) -> Result<Vec<MediaSearchResult>, String> {
    fetch_list(settings, storage, media_type, "trending", Some("week")).await
}

pub async fn popular(
    settings: &AppSettings,
    storage: &Storage,
    media_type: &str,
) -> Result<Vec<MediaSearchResult>, String> {
    fetch_list(settings, storage, media_type, "popular", None).await
}

pub async fn top_rated(
    settings: &AppSettings,
    storage: &Storage,
    media_type: &str,
) -> Result<Vec<MediaSearchResult>, String> {
    fetch_list(settings, storage, media_type, "top_rated", None).await
}

pub async fn now_playing(
    settings: &AppSettings,
    storage: &Storage,
) -> Result<Vec<MediaSearchResult>, String> {
    fetch_list(settings, storage, "movie", "now_playing", None).await
}

pub async fn upcoming(
    settings: &AppSettings,
    storage: &Storage,
) -> Result<Vec<MediaSearchResult>, String> {
    fetch_list(settings, storage, "movie", "upcoming", None).await
}

pub async fn airing_today(
    settings: &AppSettings,
    storage: &Storage,
) -> Result<Vec<MediaSearchResult>, String> {
    fetch_list(settings, storage, "tv", "airing_today", None).await
}

pub async fn on_the_air(
    settings: &AppSettings,
    storage: &Storage,
) -> Result<Vec<MediaSearchResult>, String> {
    fetch_list(settings, storage, "tv", "on_the_air", None).await
}

async fn fetch_list(
    settings: &AppSettings,
    storage: &Storage,
    media_type: &str,
    endpoint: &str,
    window: Option<&str>,
) -> Result<Vec<MediaSearchResult>, String> {
    let cfg = &settings.tmdb;
    let mt = if media_type == "tv" { "tv" } else { "movie" };
    let path = if endpoint == "trending" {
        format!("/3/trending/{}/{}", mt, window.unwrap_or("week"))
    } else {
        format!("/3/{}/{}", mt, endpoint)
    };
    let json = get_json(settings, storage, &path).await?;
    let results = json
        .get("results")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let mut out = vec![];
    for r in results {
        let title = r
            .get("title")
            .or_else(|| r.get("name"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let year = r
            .get("release_date")
            .or_else(|| r.get("first_air_date"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .chars()
            .take(4)
            .collect();
        let poster = r
            .get("poster_path")
            .and_then(|v| v.as_str())
            .map(|p| format!("{}/w500{}", image_base(cfg), p))
            .unwrap_or_default();
        let backdrop = r
            .get("backdrop_path")
            .and_then(|v| v.as_str())
            .map(|p| format!("{}/w780{}", image_base(cfg), p))
            .unwrap_or_default();
        out.push(MediaSearchResult {
            id: r.get("id").and_then(|v| v.as_i64()).unwrap_or(0),
            title,
            overview: r
                .get("overview")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            poster,
            backdrop,
            year,
            rating: r
                .get("vote_average")
                .and_then(|v| v.as_f64())
                .unwrap_or(0.0),
            media_type: mt.to_string(),
        });
    }
    Ok(out)
}

pub async fn details(
    settings: &AppSettings,
    storage: &Storage,
    media_type: &str,
    id: i64,
) -> Result<crate::models::MediaDetails, String> {
    let cfg = &settings.tmdb;
    let mt = if media_type == "tv" { "tv" } else { "movie" };
    let path = format!("/3/{}/{}?append_to_response=videos,credits", mt, id);
    let r = get_json(settings, storage, &path).await?;
    let title = r
        .get("title")
        .or_else(|| r.get("name"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let year = r
        .get("release_date")
        .or_else(|| r.get("first_air_date"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .chars()
        .take(4)
        .collect();
    let poster = r
        .get("poster_path")
        .and_then(|v| v.as_str())
        .map(|p| format!("{}/w500{}", image_base(cfg), p))
        .unwrap_or_default();
    let backdrop = r
        .get("backdrop_path")
        .and_then(|v| v.as_str())
        .map(|p| format!("{}/w780{}", image_base(cfg), p))
        .unwrap_or_default();
    let runtime = if mt == "movie" {
        r.get("runtime").and_then(|v| v.as_i64()).unwrap_or(0)
    } else {
        r.get("episode_run_time")
            .and_then(|v| v.as_array())
            .and_then(|a| a.first())
            .and_then(|v| v.as_i64())
            .or_else(|| {
                r.get("last_episode_to_air")
                    .and_then(|v| v.get("runtime"))
                    .and_then(|v| v.as_i64())
            })
            .unwrap_or(0)
    };
    let genres = r
        .get("genres")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|g| {
                    g.get("name")
                        .and_then(|v| v.as_str())
                        .map(|s| s.to_string())
                })
                .collect()
        })
        .unwrap_or_default();
    let cast = r
        .get("credits")
        .and_then(|c| c.get("cast"))
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .take(15)
                .filter_map(|c| {
                    let name = c.get("name").and_then(|v| v.as_str())?.to_string();
                    let character = c
                        .get("character")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    let profile = c
                        .get("profile_path")
                        .and_then(|v| v.as_str())
                        .map(|p| format!("{}/w185{}", image_base(cfg), p))
                        .unwrap_or_default();
                    Some(crate::models::CastMember {
                        name,
                        character,
                        profile,
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let trailer_key = r
        .get("videos")
        .and_then(|v| v.get("results"))
        .and_then(|v| v.as_array())
        .and_then(|arr| {
            arr.iter().find(|v| {
                v.get("type").and_then(|t| t.as_str()) == Some("Trailer")
                    && v.get("site").and_then(|s| s.as_str()) == Some("YouTube")
            })
        })
        .and_then(|v| v.get("key").and_then(|k| k.as_str()).map(|s| s.to_string()))
        .unwrap_or_default();
    Ok(crate::models::MediaDetails {
        id,
        media_type: mt.to_string(),
        title,
        overview: r
            .get("overview")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
        poster,
        backdrop,
        year,
        rating: r
            .get("vote_average")
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0),
        runtime,
        genres,
        cast,
        trailer_key,
    })
}

fn url_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            b' ' => out.push_str("%20"),
            _ => out.push_str(&format!("%{:02X}", b)),
        }
    }
    out
}
