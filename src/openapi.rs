use utoipa::{
    OpenApi,
    openapi::security::{HttpAuthScheme, HttpBuilder, SecurityScheme},
};

use crate::handlers;
use crate::models;

/// Version of the HTTP API contract. This is independent of the application
/// version in `Cargo.toml`: a `0.x` app release can ship API `1.x` unchanged.
/// Bump the major here when making breaking API changes, and add the next
/// `/api/vN` prefix with a deprecation window for the old one.
pub const API_VERSION: &str = "1.2.0";

#[derive(OpenApi)]
#[openapi(
    paths(
        handlers::health::health,
        handlers::health::echo,
        handlers::health::ready,
        handlers::auth::options,
        handlers::auth::signup,
        handlers::auth::login,
        handlers::auth::me,
        handlers::auth::logout,
        handlers::auth::list,
        handlers::auth::add,
        handlers::auth::remove,
        handlers::auth::update,
        handlers::auth::reset_password,
        handlers::auth::change_password,
        handlers::auth::sessions,
        handlers::auth::revoke_sessions,
        handlers::auth::revoke_session,
        handlers::admin::check_updates,
        handlers::admin::backup,
        handlers::admin::restore,
        handlers::torrents::list,
        handlers::torrents::get,
        handlers::torrents::stats,
        handlers::torrents::add,
        handlers::torrents::update,
        handlers::torrents::remove,
        handlers::torrents::files,
        handlers::torrents::upload,
        handlers::stream::stream,
        handlers::stream::play,
        handlers::stream::mint_token,
        handlers::subs::tracks,
        handlers::viewed::list,
        handlers::viewed::mark,
        handlers::viewed::unmark,
        handlers::playlist::one,
        handlers::playlist::all,
        handlers::settings::get,
        handlers::settings::set,
        handlers::tmdb::get,
        handlers::tmdb::set,
        handlers::tmdb::clear_cache,
        handlers::media::list,
        handlers::media::create,
        handlers::media::get,
        handlers::media::update,
        handlers::media::delete,
        handlers::media::link_torrent,
        handlers::media::unlink_torrent,
        handlers::media::tmdb_search,
        handlers::media::continue_watching,
        handlers::media::tmdb_trending,
        handlers::media::tmdb_popular,
        handlers::media::tmdb_top_rated,
        handlers::media::tmdb_now_playing,
        handlers::media::tmdb_upcoming,
        handlers::media::tmdb_airing_today,
        handlers::media::tmdb_details,
        handlers::media::media_by_tmdb,
        handlers::media::tmdb_on_the_air,
        handlers::torznab::search,
        handlers::torznab::test,
        crate::mcp::handle,
    ),
    components(schemas(
        models::FileInfo,
        models::TorrentInfo,
        models::TorrentStats,
        models::ViewedEntry,
        models::MediaItem,
        handlers::media::ContinueWatchingItem,
        models::MediaSearchResult,
        models::MediaDetails,
        models::CastMember,
        models::AppSettings,
        models::ProxySettings,
        models::HttpsSettings,
        models::CacheSettings,
        models::TMDBConfig,
        models::TorznabConfig,
        models::StreamRange,
        models::ByteRange,
        handlers::auth::UserView,
        handlers::auth::UserReq,
        handlers::auth::UpdateUserReq,
        handlers::auth::ResetPasswordReq,
        handlers::auth::PasswordReq,
        handlers::auth::AuthOptions,
        handlers::auth::SignupReq,
        handlers::auth::LoginReq,
        handlers::auth::AuthResp,
        handlers::auth::MeResponse,
        handlers::auth::SessionView,
        handlers::subs::SubtitleTrackDto,
        handlers::admin::UpdateStatus,
        handlers::admin::CheckQuery,
        handlers::media::ListQuery,
        handlers::media::CreateMediaReq,
        handlers::media::UpdateMediaReq,
        handlers::media::TmdbSearchQuery,
        models::LinkTorrentRequest,
        models::AddTorrentRequest,
        handlers::stream::StreamTokenReq,
        handlers::stream::StreamTokenResp,
        models::UpdateTorrentRequest,
        handlers::health::Health,
        crate::torznab::TorznabResult,
    )),
    tags(
        (name = "health", description = "Health and echo"),
        (name = "auth", description = "Authentication and users"),
        (name = "torrents", description = "Torrent management"),
        (name = "streaming", description = "Media streaming"),
        (name = "media", description = "Media library"),
        (name = "tmdb", description = "TMDB integration"),
        (name = "torznab", description = "Indexer search"),
        (name = "mcp", description = "MCP endpoint"),
    ),
    modifiers(&SecurityAddon, &ApiVersionAddon)
)]
pub struct ApiDoc;

struct SecurityAddon;
impl utoipa::Modify for SecurityAddon {
    fn modify(&self, openapi: &mut utoipa::openapi::OpenApi) {
        if let Some(components) = openapi.components.as_mut() {
            components.add_security_scheme(
                "bearerAuth",
                SecurityScheme::Http(HttpBuilder::new().scheme(HttpAuthScheme::Bearer).build()),
            );
        }
    }
}

/// Keeps the generated document's `info.version` tied to [`API_VERSION`]
/// instead of the crate version.
struct ApiVersionAddon;
impl utoipa::Modify for ApiVersionAddon {
    fn modify(&self, openapi: &mut utoipa::openapi::OpenApi) {
        openapi.info.version = API_VERSION.to_string();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use utoipa::openapi::RefOr;

    const ROUTED_PATHS: &[&str] = &[
        "/echo",
        "/health",
        "/ready",
        "/api/v1/auth/options",
        "/api/v1/auth/signup",
        "/api/v1/auth/login",
        "/api/v1/auth/me",
        "/api/v1/auth/logout",
        "/api/v1/auth/users",
        "/api/v1/auth/users/{username}",
        "/api/v1/auth/users/{username}/password",
        "/api/v1/auth/password",
        "/api/v1/auth/sessions",
        "/api/v1/auth/sessions/revoke",
        "/api/v1/auth/sessions/{prefix}",
        "/api/v1/torrents",
        "/api/v1/torrents/upload",
        "/api/v1/torrents/{hash}",
        "/api/v1/torrents/{hash}/files",
        "/api/v1/torrents/{hash}/stats",
        "/api/v1/stream-tokens",
        "/stream/{hash}/{id}",
        "/play/{hash}/{id}",
        "/subs/{hash}/{id}",
        "/viewed/{hash}",
        "/viewed/{hash}/{file_index}",
        "/viewed",
        "/playlist/{*path}",
        "/playlist/all.m3u",
        "/api/v1/settings",
        "/api/v1/updates/check",
        "/api/v1/admin/backup",
        "/api/v1/admin/restore",
        "/api/v1/tmdb/settings",
        "/api/v1/tmdb/cache",
        "/api/v1/media",
        "/api/v1/media/continue",
        "/api/v1/media/{id}",
        "/api/v1/media/{id}/torrents",
        "/api/v1/media/{id}/torrents/{hash}",
        "/api/v1/tmdb/search",
        "/api/v1/tmdb/trending",
        "/api/v1/tmdb/details",
        "/api/v1/media/by_tmdb",
        "/api/v1/tmdb/popular",
        "/api/v1/tmdb/top_rated",
        "/api/v1/tmdb/now_playing",
        "/api/v1/tmdb/upcoming",
        "/api/v1/tmdb/airing_today",
        "/api/v1/tmdb/on_the_air",
        "/mcp",
        "/api/v1/torznab/search",
        "/api/v1/torznab/test",
    ];

    #[test]
    fn spec_version_is_the_api_version() {
        assert_eq!(ApiDoc::openapi().info.version, API_VERSION);
    }

    #[test]
    fn generated_spec_covers_every_route() {
        let spec = ApiDoc::openapi();
        for path in ROUTED_PATHS {
            assert!(
                spec.paths.paths.contains_key(*path),
                "route {path} is missing from the generated spec"
            );
        }
    }

    #[test]
    fn subtitle_endpoint_documents_all_parameters_and_schemas() {
        let spec = ApiDoc::openapi();
        let subs = spec
            .paths
            .paths
            .get("/subs/{hash}/{id}")
            .expect("subs path");
        let get = subs.get.as_ref().expect("GET /subs operation");
        assert_eq!(
            get.parameters.as_ref().map_or(0, Vec::len),
            5,
            "hash, id, track, format and encoding must all be documented"
        );

        let components = spec.components.as_ref().expect("components");
        let ok = get
            .responses
            .responses
            .get("200")
            .expect("200 response for /subs");
        let RefOr::T(ok) = ok else {
            panic!("200 response should be inline");
        };
        assert!(
            ok.content.contains_key("application/json"),
            "track listing must be documented as JSON"
        );
        assert!(
            ok.description.contains("text/vtt"),
            "the track response must be described as WebVTT"
        );

        let schemas = &components.schemas;
        for name in [
            "SubtitleTrackDto",
            "SessionView",
            "UpdateStatus",
            "CheckQuery",
            "ContinueWatchingItem",
        ] {
            assert!(
                schemas.contains_key(name),
                "schema {name} is missing from the generated spec"
            );
        }
    }
}
