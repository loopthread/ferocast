use axum::{
    Router,
    extract::DefaultBodyLimit,
    routing::{delete, get, post, put},
};

use crate::auth;
use crate::handlers;
use crate::state::AppState;
use utoipa::OpenApi;

/// Room for multipart boundaries and part headers around a maximum-size backup.
const RESTORE_BODY_LIMIT_OVERHEAD: usize = 1024 * 1024;

pub fn build(state: AppState) -> Router {
    let public = Router::new()
        .route("/echo", get(handlers::health::echo))
        .route("/health", get(handlers::health::health))
        .route("/ready", get(handlers::health::ready))
        .route("/api/v1/auth/options", get(handlers::auth::options))
        .route("/api/v1/auth/signup", post(handlers::auth::signup))
        .route("/api/v1/auth/login", post(handlers::auth::login))
        .route("/api/v1/auth/me", get(handlers::auth::me))
        .route("/api/v1/auth/logout", post(handlers::auth::logout));

    let protected = Router::new()
        .route(
            "/api/v1/torrents",
            get(handlers::torrents::list).post(handlers::torrents::add),
        )
        .route("/api/v1/torrents/upload", post(handlers::torrents::upload))
        .route(
            "/api/v1/torrents/{hash}",
            get(handlers::torrents::get)
                .patch(handlers::torrents::update)
                .delete(handlers::torrents::remove),
        )
        .route(
            "/api/v1/torrents/{hash}/files",
            get(handlers::torrents::files),
        )
        .route(
            "/api/v1/torrents/{hash}/stats",
            get(handlers::torrents::stats),
        )
        .route("/api/v1/stream-tokens", post(handlers::stream::mint_token))
        .route("/stream/{hash}/{id}", get(handlers::stream::stream))
        .route("/play/{hash}/{id}", get(handlers::stream::play))
        .route("/subs/{hash}/{id}", get(handlers::subs::tracks))
        .route("/viewed/{hash}", get(handlers::viewed::list))
        .route(
            "/viewed/{hash}/{file_index}",
            delete(handlers::viewed::unmark),
        )
        .route("/viewed", post(handlers::viewed::mark))
        .route("/playlist/{*path}", get(handlers::playlist::one))
        .route("/playlist/all.m3u", get(handlers::playlist::all))
        .route(
            "/api/v1/settings",
            get(handlers::settings::get).put(handlers::settings::set),
        )
        .route(
            "/api/v1/auth/users",
            get(handlers::auth::list).post(handlers::auth::add),
        )
        .route(
            "/api/v1/auth/users/{username}",
            delete(handlers::auth::remove).patch(handlers::auth::update),
        )
        .route(
            "/api/v1/auth/users/{username}/password",
            put(handlers::auth::reset_password),
        )
        .route(
            "/api/v1/auth/password",
            put(handlers::auth::change_password),
        )
        .route("/api/v1/auth/sessions", get(handlers::auth::sessions))
        .route(
            "/api/v1/auth/sessions/revoke",
            post(handlers::auth::revoke_sessions),
        )
        .route(
            "/api/v1/auth/sessions/{prefix}",
            delete(handlers::auth::revoke_session),
        )
        .route("/api/v1/updates/check", get(handlers::admin::check_updates))
        .route("/api/v1/admin/backup", get(handlers::admin::backup))
        .route(
            "/api/v1/admin/restore",
            post(handlers::admin::restore).layer(DefaultBodyLimit::max(
                crate::backup::MAX_BACKUP_BYTES as usize + RESTORE_BODY_LIMIT_OVERHEAD,
            )),
        )
        .route(
            "/api/v1/tmdb/settings",
            get(handlers::tmdb::get).put(handlers::tmdb::set),
        )
        .route("/api/v1/tmdb/cache", delete(handlers::tmdb::clear_cache))
        .route(
            "/api/v1/media",
            get(handlers::media::list).post(handlers::media::create),
        )
        .route(
            "/api/v1/media/continue",
            get(handlers::media::continue_watching),
        )
        .route(
            "/api/v1/media/{id}",
            get(handlers::media::get)
                .put(handlers::media::update)
                .delete(handlers::media::delete),
        )
        .route(
            "/api/v1/media/{id}/torrents",
            post(handlers::media::link_torrent),
        )
        .route(
            "/api/v1/media/{id}/torrents/{hash}",
            delete(handlers::media::unlink_torrent),
        )
        .route("/api/v1/tmdb/search", get(handlers::media::tmdb_search))
        .route("/api/v1/tmdb/trending", get(handlers::media::tmdb_trending))
        .route("/api/v1/tmdb/details", get(handlers::media::tmdb_details))
        .route("/api/v1/media/by_tmdb", get(handlers::media::media_by_tmdb))
        .route("/api/v1/tmdb/popular", get(handlers::media::tmdb_popular))
        .route(
            "/api/v1/tmdb/top_rated",
            get(handlers::media::tmdb_top_rated),
        )
        .route(
            "/api/v1/tmdb/now_playing",
            get(handlers::media::tmdb_now_playing),
        )
        .route("/api/v1/tmdb/upcoming", get(handlers::media::tmdb_upcoming))
        .route(
            "/api/v1/tmdb/airing_today",
            get(handlers::media::tmdb_airing_today),
        )
        .route(
            "/api/v1/tmdb/on_the_air",
            get(handlers::media::tmdb_on_the_air),
        )
        .route("/mcp", post(crate::mcp::handle))
        .route("/api/v1/torznab/search", get(handlers::torznab::search))
        .route("/api/v1/torznab/test", post(handlers::torznab::test))
        .route_layer(axum::middleware::from_fn_with_state(
            state.clone(),
            auth::middleware,
        ));

    let swagger = utoipa_swagger_ui::SwaggerUi::new("/swagger-ui")
        .url("/api-docs/openapi.json", crate::openapi::ApiDoc::openapi());

    public
        .merge(swagger)
        .merge(protected)
        .fallback(crate::web::static_handler)
        .with_state(state)
}
