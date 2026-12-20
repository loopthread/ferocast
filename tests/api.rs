use axum::body::Body;
use axum::http::{Request, StatusCode};
use ferocast::auth::{hash_password, verify_password};
use ferocast::models::{AppSettings, TMDBConfig};
use ferocast::openapi::API_VERSION;
use ferocast::router;
use ferocast::services::mock::MockTorrentService;
use ferocast::state::AppState;
use ferocast::storage::Storage;
use std::sync::Arc;
use tokio::sync::RwLock;
use tower::ServiceExt;

const AUTH_HEADER: &str = "Bearer test-admin-token";

async fn app() -> axum::Router {
    app_with(AppSettings::default()).await.0
}

async fn app_with(settings: AppSettings) -> (axum::Router, Arc<Storage>) {
    app_with_proxies(settings, Vec::new()).await
}

async fn app_with_proxies(
    settings: AppSettings,
    trusted_proxies: Vec<std::net::IpAddr>,
) -> (axum::Router, Arc<Storage>) {
    let svc = Arc::new(MockTorrentService::new());
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let db = std::env::temp_dir()
        .join(format!("ferocast-test-{}-{}", nanos, uuid::Uuid::new_v4()))
        .join("ferocast.db");
    let storage = Arc::new(Storage::new(&db).await.unwrap());
    storage
        .create_user("admin", &hash_password("admin").unwrap(), "admin")
        .await
        .unwrap();
    storage
        .create_session("test-admin-token", "admin", 0)
        .await
        .unwrap();
    let state = AppState::new(svc, storage.clone(), Arc::new(RwLock::new(settings)))
        .with_trusted_proxies(trusted_proxies);
    let app = router::build(state).layer(axum::extract::connect_info::MockConnectInfo(
        std::net::SocketAddr::from(([127, 0, 0, 1], 1234)),
    ));
    (app, storage)
}

#[tokio::test]
async fn echo() {
    let res = app()
        .await
        .oneshot(
            Request::builder()
                .header("authorization", AUTH_HEADER)
                .uri("/echo")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
}

#[tokio::test]
async fn health() {
    let res = app()
        .await
        .oneshot(
            Request::builder()
                .header("authorization", AUTH_HEADER)
                .uri("/health")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(body_json(res).await["api_version"], API_VERSION);
}

#[tokio::test]
async fn torrents_crud() {
    let app = app().await;
    // add
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .header("authorization", AUTH_HEADER)
                .method("POST")
                .uri("/api/v1/torrents")
                .header("content-type", "application/json")
                .body(Body::from(r#"{"link":"magnet:?xt=urn:btih:abc"}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::CREATED);
    let body = http_body_util::BodyExt::collect(res.into_body())
        .await
        .unwrap()
        .to_bytes();
    let v: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let hash = v["hash"].as_str().unwrap().to_string();

    // list
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .header("authorization", AUTH_HEADER)
                .uri("/api/v1/torrents")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);

    // get
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .header("authorization", AUTH_HEADER)
                .uri(format!("/api/v1/torrents/{}", hash))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);

    // files
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .header("authorization", AUTH_HEADER)
                .uri(format!("/api/v1/torrents/{}/files", hash))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);

    // stats
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .header("authorization", AUTH_HEADER)
                .uri(format!("/api/v1/torrents/{}/stats", hash))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body = http_body_util::BodyExt::collect(res.into_body())
        .await
        .unwrap()
        .to_bytes();
    let v: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(v["hash"].as_str().unwrap(), hash);
    assert!(v.get("peers").is_some());
    assert!(v.get("progress").is_some());

    // update
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .header("authorization", AUTH_HEADER)
                .method("PATCH")
                .uri(format!("/api/v1/torrents/{}", hash))
                .header("content-type", "application/json")
                .body(Body::from(r#"{"title":"new"}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);

    // remove
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .header("authorization", AUTH_HEADER)
                .method("DELETE")
                .uri(format!("/api/v1/torrents/{}", hash))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::NO_CONTENT);

    // get missing
    let res = app
        .oneshot(
            Request::builder()
                .header("authorization", AUTH_HEADER)
                .uri(format!("/api/v1/torrents/{}", hash))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn stream_headers() {
    let app = app().await;
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .header("authorization", AUTH_HEADER)
                .method("POST")
                .uri("/api/v1/torrents")
                .header("content-type", "application/json")
                .body(Body::from(r#"{"link":"magnet:?xt=urn:btih:abc"}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    let body = http_body_util::BodyExt::collect(res.into_body())
        .await
        .unwrap()
        .to_bytes();
    let v: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let hash = v["hash"].as_str().unwrap();
    let res = app
        .oneshot(
            Request::builder()
                .header("authorization", AUTH_HEADER)
                .uri(format!("/stream/{}/1", hash))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let cd = res
        .headers()
        .get("content-disposition")
        .unwrap()
        .to_str()
        .unwrap();
    assert!(cd.contains("inline"));
    assert!(
        res.headers()
            .get("content-security-policy")
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.contains("sandbox"))
    );
    assert_eq!(
        res.headers()
            .get("x-content-type-options")
            .and_then(|v| v.to_str().ok()),
        Some("nosniff")
    );
}

#[tokio::test]
async fn stream_and_play() {
    let app = app().await;
    // add
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .header("authorization", AUTH_HEADER)
                .method("POST")
                .uri("/api/v1/torrents")
                .header("content-type", "application/json")
                .body(Body::from(r#"{"link":"magnet:?xt=urn:btih:abc"}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    let body = http_body_util::BodyExt::collect(res.into_body())
        .await
        .unwrap()
        .to_bytes();
    let v: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let hash = v["hash"].as_str().unwrap();

    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .header("authorization", AUTH_HEADER)
                .uri(format!("/stream/{}/1", hash))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);

    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .header("authorization", AUTH_HEADER)
                .uri(format!("/play/{}/1", hash))
                .header("range", "bytes=0-3")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::PARTIAL_CONTENT);

    let res = app
        .oneshot(
            Request::builder()
                .header("authorization", AUTH_HEADER)
                .uri(format!("/stream/{}/999", hash))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn subs() {
    let app = app().await;
    // add a torrent first
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .header("authorization", AUTH_HEADER)
                .method("POST")
                .uri("/api/v1/torrents")
                .header("content-type", "application/json")
                .body(Body::from(r#"{"link":"magnet:?xt=urn:btih:abc"}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    let body = http_body_util::BodyExt::collect(res.into_body())
        .await
        .unwrap()
        .to_bytes();
    let v: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let hash = v["hash"].as_str().unwrap();

    let res = app
        .oneshot(
            Request::builder()
                .header("authorization", AUTH_HEADER)
                .uri(format!("/subs/{}/1", hash))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
}

#[tokio::test]
async fn viewed() {
    let app = app().await;
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .header("authorization", AUTH_HEADER)
                .method("POST")
                .uri("/api/v1/torrents")
                .header("content-type", "application/json")
                .body(Body::from(r#"{"link":"magnet:?xt=urn:btih:viewed"}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    let body = http_body_util::BodyExt::collect(res.into_body())
        .await
        .unwrap()
        .to_bytes();
    let v: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let hash = v["hash"].as_str().unwrap().to_string();

    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .header("authorization", AUTH_HEADER)
                .method("POST")
                .uri("/viewed")
                .header("content-type", "application/json")
                .body(Body::from(format!(
                    r#"{{"hash":"{}","file_index":1,"time_code":12.5}}"#,
                    hash
                )))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::NO_CONTENT);

    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .header("authorization", AUTH_HEADER)
                .uri(format!("/viewed/{}", hash))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let entries = body_json(res).await;
    assert_eq!(entries[0]["file_index"], 1);
    assert_eq!(entries[0]["time_code"], 12.5);
    assert_eq!(entries[0]["watched"], false);

    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .header("authorization", AUTH_HEADER)
                .method("DELETE")
                .uri(format!("/viewed/{hash}/1"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::NO_CONTENT);

    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .header("authorization", AUTH_HEADER)
                .uri(format!("/viewed/{hash}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(body_json(res).await.as_array().unwrap().len(), 0);

    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .header("authorization", AUTH_HEADER)
                .method("POST")
                .uri("/viewed")
                .header("content-type", "application/json")
                .body(Body::from(format!(
                    r#"{{"hash":"{}","file_index":999,"time_code":1.0}}"#,
                    hash
                )))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);

    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .header("authorization", AUTH_HEADER)
                .method("POST")
                .uri("/viewed")
                .header("content-type", "application/json")
                .body(Body::from(
                    r#"{"hash":"missing","file_index":1,"time_code":1.0}"#,
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::NOT_FOUND);

    let res = app
        .oneshot(
            Request::builder()
                .header("authorization", AUTH_HEADER)
                .uri("/viewed/missing")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn playback_progress_is_per_user() {
    let (app, storage) = app_with(AppSettings::default()).await;
    let res = app
        .clone()
        .oneshot(json_req(
            "POST",
            "/api/v1/torrents",
            "test-admin-token",
            r#"{"link":"magnet:?xt=urn:btih:progress"}"#,
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::CREATED);
    let hash = body_json(res).await["hash"].as_str().unwrap().to_string();

    storage
        .create_user("bob", &hash_password("pw").unwrap(), "user")
        .await
        .unwrap();
    storage.create_session("bob-token", "bob", 0).await.unwrap();
    storage
        .create_media(&ferocast::storage::sqlite::SavedMedia {
            id: "bob-m".into(),
            user_id: "bob".into(),
            tmdb_id: 1,
            media_type: "movie".into(),
            title: "Bob".into(),
            overview: String::new(),
            poster: String::new(),
            backdrop: String::new(),
            year: String::new(),
            rating: 0.0,
            tags: String::new(),
            created_at: 0,
        })
        .await
        .unwrap();
    storage.link_torrent("bob", "bob-m", &hash).await.unwrap();

    for (token, time) in [("test-admin-token", 10.0), ("bob-token", 20.0)] {
        let res = app
            .clone()
            .oneshot(json_req(
                "POST",
                "/viewed",
                token,
                &format!(r#"{{"hash":"{hash}","file_index":1,"time_code":{time},"duration":100}}"#),
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NO_CONTENT);
    }

    for (token, want) in [("test-admin-token", 10.0), ("bob-token", 20.0)] {
        let res = app
            .clone()
            .oneshot(get_req(&format!("/viewed/{hash}"), token))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(body_json(res).await[0]["time_code"], want);
    }

    // Clearing one user's position must not clear the other user's.
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .header("authorization", AUTH_HEADER)
                .method("DELETE")
                .uri(format!("/viewed/{hash}/1"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::NO_CONTENT);
    let res = app
        .oneshot(get_req(&format!("/viewed/{hash}"), "bob-token"))
        .await
        .unwrap();
    assert_eq!(body_json(res).await[0]["time_code"], 20.0);
}

#[tokio::test]
async fn session_management() {
    let (app, storage) = app_with(AppSettings::default()).await;
    storage
        .create_session("other-token", "admin", 0)
        .await
        .unwrap();

    let list = || {
        let app = app.clone();
        async move {
            let res = app
                .oneshot(
                    Request::builder()
                        .header("authorization", AUTH_HEADER)
                        .uri("/api/v1/auth/sessions")
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(res.status(), StatusCode::OK);
            let bytes = http_body_util::BodyExt::collect(res.into_body())
                .await
                .unwrap()
                .to_bytes();
            serde_json::from_slice::<serde_json::Value>(&bytes).unwrap()
        }
    };

    let sessions = list().await;
    assert_eq!(sessions.as_array().unwrap().len(), 2);
    let current = sessions
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["current"] == true)
        .unwrap();
    assert_eq!(current["prefix"], "test-admin-t");
    assert!(
        sessions
            .as_array()
            .unwrap()
            .iter()
            .all(|s| s["token"].is_null())
    );

    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .header("authorization", AUTH_HEADER)
                .method("POST")
                .uri("/api/v1/auth/sessions/revoke")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::NO_CONTENT);

    let sessions = list().await;
    assert_eq!(sessions.as_array().unwrap().len(), 1);
    assert_eq!(sessions[0]["prefix"], "test-admin-t");

    let res = app
        .oneshot(
            Request::builder()
                .header("authorization", "Bearer other-token")
                .uri("/api/v1/torrents")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn revoke_one_session_by_prefix() {
    let (app, storage) = app_with(AppSettings::default()).await;
    storage
        .create_session("other-token", "admin", 0)
        .await
        .unwrap();

    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .header("authorization", AUTH_HEADER)
                .method("DELETE")
                .uri("/api/v1/auth/sessions/other-to")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::NO_CONTENT);

    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .header("authorization", AUTH_HEADER)
                .uri("/api/v1/auth/sessions")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let bytes = http_body_util::BodyExt::collect(res.into_body())
        .await
        .unwrap()
        .to_bytes();
    let sessions: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(sessions.as_array().unwrap().len(), 1);
    assert_eq!(sessions[0]["prefix"], "test-admin-t");

    // Revoking the current session by its own prefix is not allowed.
    let res = app
        .oneshot(
            Request::builder()
                .header("authorization", AUTH_HEADER)
                .method("DELETE")
                .uri("/api/v1/auth/sessions/test-admin-t")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn admin_endpoints_require_admin() {
    let (app, storage) = app_with(AppSettings::default()).await;
    storage
        .create_user("riley", &hash_password("r").unwrap(), "user")
        .await
        .unwrap();
    storage
        .create_session("riley-token", "riley", 0)
        .await
        .unwrap();

    for path in ["/api/v1/admin/backup", "/api/v1/updates/check"] {
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .header("authorization", "Bearer riley-token")
                    .uri(path)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN, "{path}");
    }
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .header("authorization", "Bearer riley-token")
                .method("POST")
                .uri("/api/v1/admin/restore")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::FORBIDDEN);

    let res = app
        .oneshot(
            Request::builder()
                .header("authorization", AUTH_HEADER)
                .uri("/api/v1/admin/backup")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(
        res.headers()
            .get("content-disposition")
            .unwrap()
            .to_str()
            .unwrap(),
        "attachment; filename=\"ferocast-backup.db\""
    );
    let bytes = http_body_util::BodyExt::collect(res.into_body())
        .await
        .unwrap()
        .to_bytes();
    assert!(bytes.starts_with(b"SQLite format 3"));
}

#[tokio::test]
async fn admins_can_change_roles_and_reset_passwords() {
    let (app, storage) = app_with(AppSettings::default()).await;
    storage
        .create_user("bob", &hash_password("old-pw").unwrap(), "user")
        .await
        .unwrap();
    storage.create_session("bob-token", "bob", 0).await.unwrap();

    let res = app
        .clone()
        .oneshot(get_req("/api/v1/auth/users", "test-admin-token"))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let listed = body_json(res).await;
    assert!(
        listed
            .as_array()
            .unwrap()
            .iter()
            .any(|u| { u["username"] == "bob" && u["role"] == "user" })
    );

    // A regular user cannot manage other accounts.
    let res = app
        .clone()
        .oneshot(json_req(
            "PATCH",
            "/api/v1/auth/users/bob",
            "bob-token",
            r#"{"role":"admin"}"#,
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::FORBIDDEN);

    let res = app
        .clone()
        .oneshot(json_req(
            "PATCH",
            "/api/v1/auth/users/bob",
            "test-admin-token",
            r#"{"role":"admin"}"#,
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(body_json(res).await["role"], "admin");
    assert_eq!(storage.get_user("bob").await.unwrap().2, "admin");

    let res = app
        .clone()
        .oneshot(json_req(
            "PATCH",
            "/api/v1/auth/users/bob",
            "test-admin-token",
            r#"{"role":"owner"}"#,
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);

    // With bob demoted again, admin is the only administrator and cannot be demoted.
    let res = app
        .clone()
        .oneshot(json_req(
            "PATCH",
            "/api/v1/auth/users/bob",
            "test-admin-token",
            r#"{"role":"user"}"#,
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let res = app
        .clone()
        .oneshot(json_req(
            "PATCH",
            "/api/v1/auth/users/admin",
            "test-admin-token",
            r#"{"role":"user"}"#,
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::FORBIDDEN);

    let res = app
        .clone()
        .oneshot(json_req(
            "PUT",
            "/api/v1/auth/users/bob/password",
            "test-admin-token",
            r#"{"password":"new-pw"}"#,
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::NO_CONTENT);
    assert!(storage.session_user("bob-token").await.is_none());
    let hash = storage.get_user("bob").await.unwrap().1;
    assert!(verify_password(&hash, "new-pw"));
    assert!(!verify_password(&hash, "old-pw"));
}

fn multipart_file(bytes: &[u8]) -> (String, Vec<u8>) {
    let boundary = "----ferocast-test-boundary";
    let mut body = Vec::new();
    body.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"backup.db\"\r\nContent-Type: application/octet-stream\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(bytes);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    (format!("multipart/form-data; boundary={boundary}"), body)
}

#[tokio::test]
async fn admin_restore_stages_a_validated_backup() {
    let (app, storage) = app_with(AppSettings::default()).await;
    let dir = tempfile::tempdir().unwrap();
    let source = Storage::new(&dir.path().join("source.db")).await.unwrap();
    let backup_path = dir.path().join("backup.db");
    source.backup_to(&backup_path).await.unwrap();
    let bytes = tokio::fs::read(&backup_path).await.unwrap();
    let (content_type, body) = multipart_file(&bytes);

    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .header("authorization", AUTH_HEADER)
                .method("POST")
                .uri("/api/v1/admin/restore")
                .header("content-type", content_type)
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    assert!(storage.data_dir().join("ferocast.restore.db").exists());

    // A non-database upload is rejected and leaves no staged file behind.
    let _ = tokio::fs::remove_file(storage.data_dir().join("ferocast.restore.db")).await;
    let (content_type, body) = multipart_file(b"not a sqlite database");
    let res = app
        .oneshot(
            Request::builder()
                .header("authorization", AUTH_HEADER)
                .method("POST")
                .uri("/api/v1/admin/restore")
                .header("content-type", content_type)
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    assert!(!storage.data_dir().join("ferocast.restore.db").exists());
}

#[tokio::test]
async fn admin_restore_accepts_uploads_larger_than_the_default_body_limit() {
    let (app, storage) = app_with(AppSettings::default()).await;
    let dir = tempfile::tempdir().unwrap();
    let source = Storage::new(&dir.path().join("source.db")).await.unwrap();
    // Make the backup exceed Axum's 2 MB default body limit.
    source
        .set_setting("large", &"x".repeat(3 * 1024 * 1024))
        .await
        .unwrap();
    let backup_path = dir.path().join("backup.db");
    source.backup_to(&backup_path).await.unwrap();
    let bytes = tokio::fs::read(&backup_path).await.unwrap();
    assert!(bytes.len() > 2 * 1024 * 1024);
    let (content_type, body) = multipart_file(&bytes);

    let res = app
        .oneshot(
            Request::builder()
                .header("authorization", AUTH_HEADER)
                .method("POST")
                .uri("/api/v1/admin/restore")
                .header("content-type", content_type)
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    assert!(storage.data_dir().join("ferocast.restore.db").exists());
    let _ = tokio::fs::remove_file(storage.data_dir().join("ferocast.restore.db")).await;
}

#[tokio::test]
async fn continue_watching_resolves_the_resume_file() {
    let app = app().await;
    let add = |link: &str| {
        let app = app.clone();
        let body = format!(r#"{{"link":"{link}"}}"#);
        async move {
            let res = app
                .oneshot(
                    Request::builder()
                        .header("authorization", AUTH_HEADER)
                        .method("POST")
                        .uri("/api/v1/torrents")
                        .header("content-type", "application/json")
                        .body(Body::from(body))
                        .unwrap(),
                )
                .await
                .unwrap();
            let bytes = http_body_util::BodyExt::collect(res.into_body())
                .await
                .unwrap()
                .to_bytes();
            let v: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            v["hash"].as_str().unwrap().to_string()
        }
    };
    let hash = add("magnet:?xt=urn:btih:continue").await;

    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .header("authorization", AUTH_HEADER)
                .method("POST")
                .uri("/api/v1/media")
                .header("content-type", "application/json")
                .body(Body::from(
                    r#"{"tmdb_id":7,"media_type":"movie","title":"Resume Me"}"#,
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    let bytes = http_body_util::BodyExt::collect(res.into_body())
        .await
        .unwrap()
        .to_bytes();
    let item: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    let id = item["id"].as_str().unwrap().to_string();

    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .header("authorization", AUTH_HEADER)
                .method("POST")
                .uri(format!("/api/v1/media/{id}/torrents"))
                .header("content-type", "application/json")
                .body(Body::from(
                    r#"{"link":"magnet:?xt=urn:btih:continue"}"#.to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::CREATED);

    let mark = |time: f64, duration: f64| {
        let app = app.clone();
        let hash = hash.clone();
        async move {
            let res = app
                .oneshot(
                    Request::builder()
                        .header("authorization", AUTH_HEADER)
                        .method("POST")
                        .uri("/viewed")
                        .header("content-type", "application/json")
                        .body(Body::from(format!(
                            r#"{{"hash":"{hash}","file_index":1,"time_code":{time},"duration":{duration}}}"#
                        )))
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(res.status(), StatusCode::NO_CONTENT);
        }
    };
    let continue_list = || {
        let app = app.clone();
        async move {
            let res = app
                .oneshot(
                    Request::builder()
                        .header("authorization", AUTH_HEADER)
                        .uri("/api/v1/media/continue")
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            let bytes = http_body_util::BodyExt::collect(res.into_body())
                .await
                .unwrap()
                .to_bytes();
            serde_json::from_slice::<serde_json::Value>(&bytes).unwrap()
        }
    };

    mark(12.5, 1024.0).await;
    let list = continue_list().await;
    assert_eq!(list.as_array().unwrap().len(), 1);
    assert_eq!(list[0]["id"], id.as_str());
    assert_eq!(list[0]["resume_hash"], hash.as_str());
    assert_eq!(list[0]["resume_file_id"], 1);

    // A position near the end counts as finished and drops out of the list.
    mark(1020.0, 1024.0).await;
    assert_eq!(continue_list().await.as_array().unwrap().len(), 0);
}

#[tokio::test]
async fn playlist() {
    let app = app().await;
    // add
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .header("authorization", AUTH_HEADER)
                .method("POST")
                .uri("/api/v1/torrents")
                .header("content-type", "application/json")
                .body(Body::from(r#"{"link":"magnet:?xt=urn:btih:abc"}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    let body = http_body_util::BodyExt::collect(res.into_body())
        .await
        .unwrap()
        .to_bytes();
    let v: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let hash = v["hash"].as_str().unwrap();

    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .header("authorization", AUTH_HEADER)
                .uri(format!("/playlist/{}.m3u", hash))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);

    let res = app
        .oneshot(
            Request::builder()
                .header("authorization", AUTH_HEADER)
                .uri("/playlist/all.m3u")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
}

#[tokio::test]
async fn settings() {
    let app = app().await;
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .header("authorization", AUTH_HEADER)
                .uri("/api/v1/settings")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);

    let res = app
        .oneshot(
            Request::builder()
                .header("authorization", AUTH_HEADER)
                .method("PUT")
                .uri("/api/v1/settings")
                .header("content-type", "application/json")
                .body(Body::from(
                    r#"{"cache_size":10,"use_disk":false,"torrents_save_path":""}"#,
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
}

#[tokio::test]
async fn settings_reject_startup_hazards() {
    let app = app().await;
    for body in [
        r#"{"proxy":{"url":"not-a-url","mode":"all"}}"#,
        r#"{"cache":{"read_ahead_mb":2048}}"#,
        r#"{"https":{"enabled":true,"port":8090}}"#,
        r#"{"https":{"enabled":true,"port":8091,"cert_path":"/missing.pem","key_path":"/missing.key"}}"#,
    ] {
        let res = app
            .clone()
            .oneshot(json_req(
                "PUT",
                "/api/v1/settings",
                "test-admin-token",
                body,
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::BAD_REQUEST, "body: {body}");
    }
}

#[tokio::test]
async fn ready_reports_database_health() {
    let app = app().await;
    let res = app
        .oneshot(
            Request::builder()
                .uri("/ready")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body = body_json(res).await;
    assert_eq!(body["database"], "ok");
}

#[tokio::test]
async fn upload() {
    let app = app().await;
    let body = "dummy";
    let boundary = "XBOUNDARY";
    let payload = format!(
        "--{b}\r\nContent-Disposition: form-data; name=\"torrent\"; filename=\"t.torrent\"\r\nContent-Type: application/octet-stream\r\n\r\n{body}\r\n--{b}--\r\n",
        b = boundary
    );
    let res = app
        .oneshot(
            Request::builder()
                .header("authorization", AUTH_HEADER)
                .method("POST")
                .uri("/api/v1/torrents/upload")
                .header(
                    "content-type",
                    format!("multipart/form-data; boundary={}", boundary),
                )
                .body(Body::from(payload))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::CREATED);
}

#[tokio::test]
async fn auth_required() {
    let db = std::env::temp_dir().join("ferocast-auth.db");
    let _ = std::fs::remove_file(&db);
    let storage = Arc::new(Storage::new(&db).await.unwrap());
    storage
        .upsert_user("u", &hash_password("p").unwrap())
        .await
        .unwrap();
    storage
        .create_user("boss", &hash_password("b").unwrap(), "admin")
        .await
        .unwrap();
    let svc = Arc::new(MockTorrentService::new());
    let state = AppState::new(svc, storage, Arc::new(RwLock::new(AppSettings::default())));
    let app = router::build(state);

    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/torrents")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);

    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/health")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);

    use base64::Engine;
    let basic = |user: &str, pass: &str| {
        let cred = base64::engine::general_purpose::STANDARD.encode(format!("{user}:{pass}"));
        format!("Basic {cred}")
    };

    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/torrents")
                .header("authorization", basic("u", "p"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);

    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/settings")
                .header("authorization", basic("u", "p"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::FORBIDDEN);

    let res = app
        .oneshot(
            Request::builder()
                .uri("/api/v1/settings")
                .header("authorization", basic("boss", "b"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
}

#[tokio::test]
async fn torznab_search_empty() {
    let app = app().await;
    let res = app
        .oneshot(
            Request::builder()
                .header("authorization", AUTH_HEADER)
                .uri("/api/v1/torznab/search?query=foo")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body = http_body_util::BodyExt::collect(res.into_body())
        .await
        .unwrap()
        .to_bytes();
    let v: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert!(v.as_array().unwrap().is_empty());
}

#[tokio::test]
async fn mcp_initialize_and_list() {
    let app = app().await;
    let req = serde_json::json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{}});
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .header("authorization", AUTH_HEADER)
                .method("POST")
                .uri("/mcp")
                .header("content-type", "application/json")
                .body(Body::from(req.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);

    let req = serde_json::json!({"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}});
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .header("authorization", AUTH_HEADER)
                .method("POST")
                .uri("/mcp")
                .header("content-type", "application/json")
                .body(Body::from(req.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body = http_body_util::BodyExt::collect(res.into_body())
        .await
        .unwrap()
        .to_bytes();
    let v: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert!(!v["result"]["tools"].as_array().unwrap().is_empty());
}

#[tokio::test]
async fn mcp_call_list_torrents() {
    let app = app().await;
    let req = serde_json::json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"list_torrents","arguments":{}}});
    let res = app
        .oneshot(
            Request::builder()
                .header("authorization", AUTH_HEADER)
                .method("POST")
                .uri("/mcp")
                .header("content-type", "application/json")
                .body(Body::from(req.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
}

#[tokio::test]
async fn tmdb_settings() {
    let app = app().await;
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .header("authorization", AUTH_HEADER)
                .uri("/api/v1/tmdb/settings")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);

    let res = app
        .oneshot(
            Request::builder()
                .header("authorization", AUTH_HEADER)
                .method("PUT")
                .uri("/api/v1/tmdb/settings")
                .header("content-type", "application/json")
                .body(Body::from(
                    r#"{"api_key":"k","api_url":"u","image_url":"i"}"#,
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
}

#[tokio::test]
async fn web_index() {
    let app = app().await;
    for path in ["/", "/settings"] {
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .header("authorization", AUTH_HEADER)
                    .uri(path)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK, "{path}");
        assert!(
            res.headers()
                .get("content-type")
                .and_then(|v| v.to_str().ok())
                .is_some_and(|v| v.starts_with("text/html"))
        );
        let body = http_body_util::BodyExt::collect(res.into_body())
            .await
            .unwrap()
            .to_bytes();
        let text = String::from_utf8_lossy(&body);
        assert!(text.contains("ferocast"));
    }
}

#[tokio::test]
async fn auth_signup_login() {
    let settings = AppSettings {
        allow_signup: true,
        ..AppSettings::default()
    };
    let (app, _) = app_with(settings).await;
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/auth/signup")
                .header("content-type", "application/json")
                .body(Body::from(r#"{"username":"alice","password":"secret123"}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::CREATED);

    let res = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/auth/login")
                .header("content-type", "application/json")
                .body(Body::from(r#"{"username":"alice","password":"secret123"}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
}

#[tokio::test]
async fn concurrent_duplicate_account_creation_returns_conflict() {
    let settings = AppSettings {
        allow_signup: true,
        ..AppSettings::default()
    };
    let proxy = std::net::IpAddr::from([127, 0, 0, 1]);
    let (app, _) = app_with_proxies(settings, vec![proxy]).await;

    let signup = |app: axum::Router| async move {
        app.oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/auth/signup")
                .header("x-forwarded-for", "10.0.0.9")
                .header("content-type", "application/json")
                .body(Body::from(
                    r#"{"username":"concurrent-signup","password":"secret123"}"#,
                ))
                .unwrap(),
        )
        .await
        .unwrap()
        .status()
    };
    let (first, second) = tokio::join!(signup(app.clone()), signup(app.clone()));
    let mut statuses = [first.as_u16(), second.as_u16()];
    statuses.sort_unstable();
    assert_eq!(statuses, [201, 409]);

    let add = |app: axum::Router| async move {
        app.oneshot(json_req(
            "POST",
            "/api/v1/auth/users",
            "test-admin-token",
            r#"{"username":"concurrent-add","password":"secret123"}"#,
        ))
        .await
        .unwrap()
        .status()
    };
    let (first, second) = tokio::join!(add(app.clone()), add(app.clone()));
    let mut statuses = [first.as_u16(), second.as_u16()];
    statuses.sort_unstable();
    assert_eq!(statuses, [201, 409]);
}

#[tokio::test]
async fn signup_disabled_by_default() {
    let app = app().await;
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/api/v1/auth/options")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let body = http_body_util::BodyExt::collect(res.into_body())
        .await
        .unwrap()
        .to_bytes();
    let v: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(v["allow_signup"], false);

    let res = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/auth/signup")
                .header("content-type", "application/json")
                .body(Body::from(r#"{"username":"bob","password":"secret123"}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::FORBIDDEN);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn concurrent_duplicate_media_creation_is_idempotent() {
    let app = app().await;
    let create = |app: axum::Router| async move {
        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/media")
                    .header("authorization", AUTH_HEADER)
                    .header("content-type", "application/json")
                    .body(Body::from(
                        r#"{"tmdb_id":55555,"media_type":"movie","title":"Concurrent"}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = res.status().as_u16();
        let item = body_json(res).await;
        (status, item["id"].as_str().unwrap().to_string())
    };
    let mut tasks = Vec::new();
    for _ in 0..8 {
        let app = app.clone();
        tasks.push(tokio::spawn(async move { create(app).await }));
    }
    let mut ids = std::collections::HashSet::new();
    let mut created = 0;
    for task in tasks {
        let (status, id) = task.await.unwrap();
        assert!(status == 200 || status == 201, "unexpected status {status}");
        if status == 201 {
            created += 1;
        }
        ids.insert(id);
    }
    assert_eq!(created, 1);
    assert_eq!(ids.len(), 1);
}

#[tokio::test]
async fn library_is_per_user() {
    let (app, storage) = app_with(AppSettings::default()).await;
    storage
        .create_user("riley", &hash_password("r").unwrap(), "user")
        .await
        .unwrap();
    storage
        .create_session("riley-token", "riley", 0)
        .await
        .unwrap();

    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/media")
                .header("content-type", "application/json")
                .header("authorization", AUTH_HEADER)
                .body(Body::from(
                    r#"{"tmdb_id":603,"media_type":"movie","title":"The Matrix"}"#,
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::CREATED);
    let body = http_body_util::BodyExt::collect(res.into_body())
        .await
        .unwrap()
        .to_bytes();
    let item: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let id = item["id"].as_str().unwrap().to_string();

    let lookup = |token: &'static str| {
        let app = app.clone();
        async move {
            let res = app
                .oneshot(
                    Request::builder()
                        .uri("/api/v1/media/by_tmdb?query=603&media_type=movie")
                        .header("authorization", format!("Bearer {token}"))
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            let body = http_body_util::BodyExt::collect(res.into_body())
                .await
                .unwrap()
                .to_bytes();
            serde_json::from_slice::<serde_json::Value>(&body).unwrap()
        }
    };
    assert_eq!(lookup("test-admin-token").await["id"], id.as_str());
    assert!(lookup("riley-token").await.is_null());

    let res = app
        .oneshot(
            Request::builder()
                .uri(format!("/api/v1/media/{id}"))
                .header("authorization", "Bearer riley-token")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn legacy_local_library_is_removed() {
    use ferocast::storage::SavedMedia;
    let db = std::env::temp_dir().join(format!(
        "ferocast-legacy-{}.db",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let storage = Storage::new(&db).await.unwrap();
    let item = |id: &str, owner: &str| SavedMedia {
        id: id.into(),
        user_id: owner.into(),
        tmdb_id: 1,
        media_type: "movie".into(),
        title: "t".into(),
        overview: String::new(),
        poster: String::new(),
        backdrop: String::new(),
        year: String::new(),
        rating: 0.0,
        tags: String::new(),
        created_at: 0,
    };
    storage.create_media(&item("old", "local")).await.unwrap();
    storage.create_media(&item("mine", "riley")).await.unwrap();
    assert_eq!(storage.delete_legacy_local_library().await.unwrap(), 1);
    assert!(storage.get_media("old").await.is_none());
    assert!(storage.get_media("mine").await.is_some());
}

#[tokio::test]
async fn reserved_username_rejected() {
    let app = app().await;
    let res = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/auth/users")
                .header("content-type", "application/json")
                .header("authorization", AUTH_HEADER)
                .body(Body::from(r#"{"username":"local","password":"x"}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn add_invalid() {
    let app = app().await;
    let res = app
        .oneshot(
            Request::builder()
                .header("authorization", AUTH_HEADER)
                .method("POST")
                .uri("/api/v1/torrents")
                .header("content-type", "application/json")
                .body(Body::from(r#"{"link":""}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
}

async fn add_mock_torrent(app: &axum::Router) -> String {
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .header("authorization", AUTH_HEADER)
                .method("POST")
                .uri("/api/v1/torrents")
                .header("content-type", "application/json")
                .body(Body::from(r#"{"link":"magnet:?xt=urn:btih:range"}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    let body = http_body_util::BodyExt::collect(res.into_body())
        .await
        .unwrap()
        .to_bytes();
    let v: serde_json::Value = serde_json::from_slice(&body).unwrap();
    v["hash"].as_str().unwrap().to_string()
}

#[tokio::test]
async fn stream_suffix_range() {
    let app = app().await;
    let hash = add_mock_torrent(&app).await;
    let res = app
        .oneshot(
            Request::builder()
                .header("authorization", AUTH_HEADER)
                .uri(format!("/stream/{}/1", hash))
                .header("range", "bytes=-100")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(
        res.headers().get("content-range").unwrap(),
        "bytes 924-1023/1024"
    );
    assert_eq!(res.headers().get("content-length").unwrap(), "100");
}

#[tokio::test]
async fn stream_range_not_satisfiable() {
    let app = app().await;
    let hash = add_mock_torrent(&app).await;
    let res = app
        .oneshot(
            Request::builder()
                .header("authorization", AUTH_HEADER)
                .uri(format!("/stream/{}/1", hash))
                .header("range", "bytes=5000-")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::RANGE_NOT_SATISFIABLE);
}

#[tokio::test]
async fn torznab_search_allowed_for_users_but_not_test() {
    let db = std::env::temp_dir().join(format!(
        "ferocast-torznab-{}.db",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let storage = Arc::new(Storage::new(&db).await.unwrap());
    storage
        .upsert_user("u", &hash_password("p").unwrap())
        .await
        .unwrap();
    let state = AppState::new(
        Arc::new(MockTorrentService::new()),
        storage,
        Arc::new(RwLock::new(AppSettings::default())),
    );
    let app = router::build(state);

    use base64::Engine;
    let cred = base64::engine::general_purpose::STANDARD.encode("u:p");

    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/torznab/search?query=foo")
                .header("authorization", format!("Basic {cred}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);

    let res = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/torznab/test")
                .header("content-type", "application/json")
                .header("authorization", format!("Basic {cred}"))
                .body(Body::from(r#"{"host":"http://127.0.0.1:9","key":""}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn add_user_trims_username() {
    let app = app().await;
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .header("authorization", AUTH_HEADER)
                .method("POST")
                .uri("/api/v1/auth/users")
                .header("content-type", "application/json")
                .body(Body::from(r#"{"username":"  carol ","password":"pw"}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::CREATED);
    let body = http_body_util::BodyExt::collect(res.into_body())
        .await
        .unwrap()
        .to_bytes();
    let v: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(v["username"], "carol");

    let res = app
        .oneshot(
            Request::builder()
                .header("authorization", AUTH_HEADER)
                .uri("/api/v1/auth/users")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let body = http_body_util::BodyExt::collect(res.into_body())
        .await
        .unwrap()
        .to_bytes();
    let users: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert!(
        users
            .as_array()
            .unwrap()
            .iter()
            .any(|u| u["username"] == "carol")
    );
}

#[tokio::test]
async fn stream_link_token_is_scoped_to_one_file() {
    let (app, storage) = app_with(AppSettings::default()).await;
    storage
        .create_user("bob", &hash_password("bob").unwrap(), "user")
        .await
        .unwrap();
    storage.create_session("bob-token", "bob", 0).await.unwrap();

    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .header("authorization", AUTH_HEADER)
                .method("POST")
                .uri("/api/v1/torrents")
                .header("content-type", "application/json")
                .body(Body::from(r#"{"link":"magnet:?xt=urn:btih:streamtok"}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    let body = http_body_util::BodyExt::collect(res.into_body())
        .await
        .unwrap()
        .to_bytes();
    let hash = serde_json::from_slice::<serde_json::Value>(&body).unwrap()["hash"]
        .as_str()
        .unwrap()
        .to_string();

    let mint = |auth: &'static str, file_id: usize| {
        Request::builder()
            .header("authorization", auth)
            .method("POST")
            .uri("/api/v1/stream-tokens")
            .header("content-type", "application/json")
            .body(Body::from(format!(
                r#"{{"hash":"{}","file_id":{}}}"#,
                hash, file_id
            )))
            .unwrap()
    };
    let res = app.clone().oneshot(mint(AUTH_HEADER, 1)).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body = http_body_util::BodyExt::collect(res.into_body())
        .await
        .unwrap()
        .to_bytes();
    let url = serde_json::from_slice::<serde_json::Value>(&body).unwrap()["url"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(url.starts_with(&format!("/stream/{}/1?token=", hash)));

    let get = |uri: &str| Request::builder().uri(uri).body(Body::empty()).unwrap();

    let res = app.clone().oneshot(get(&url)).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);

    let res = app
        .clone()
        .oneshot(get(&format!("/stream/{}/1", hash)))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);

    let token = url.split("token=").nth(1).unwrap();
    let res = app
        .clone()
        .oneshot(get(&format!("/stream/{}/2?token={}", hash, token)))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);

    let res = app
        .clone()
        .oneshot(get(&format!("/api/v1/torrents?token={}", token)))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);

    let res = app
        .clone()
        .oneshot(mint("Bearer bob-token", 1))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::NOT_FOUND);

    let res = app.oneshot(mint(AUTH_HEADER, 99)).await.unwrap();
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn non_admin_link_rules() {
    let settings = AppSettings {
        torznab_urls: vec![ferocast::models::TorznabConfig {
            host: "https://indexer.lan/api".into(),
            ..Default::default()
        }],
        ..Default::default()
    };
    let (app, storage) = app_with(settings).await;
    storage
        .create_user("bob", &hash_password("bob").unwrap(), "user")
        .await
        .unwrap();
    storage.create_session("bob-token", "bob", 0).await.unwrap();

    let add = |link: &str| {
        Request::builder()
            .header("authorization", "Bearer bob-token")
            .method("POST")
            .uri("/api/v1/torrents")
            .header("content-type", "application/json")
            .body(Body::from(serde_json::json!({ "link": link }).to_string()))
            .unwrap()
    };
    for (link, expected) in [
        ("magnet:?xt=urn:btih:bobmagnet", StatusCode::CREATED),
        (
            "0123456789abcdef0123456789abcdef01234567",
            StatusCode::CREATED,
        ),
        ("https://attacker.example/x.torrent", StatusCode::FORBIDDEN),
        ("http://indexer.lan/dl/1.torrent", StatusCode::FORBIDDEN),
        (
            "https://indexer.lan:8443/dl/1.torrent",
            StatusCode::FORBIDDEN,
        ),
        (
            "https://evil.example\\@indexer.lan/x.torrent",
            StatusCode::FORBIDDEN,
        ),
        ("http://169.254.169.254/latest", StatusCode::FORBIDDEN),
    ] {
        let res = app.clone().oneshot(add(link)).await.unwrap();
        assert_eq!(res.status(), expected, "link {link}");
    }

    let res = app
        .oneshot(
            Request::builder()
                .header("authorization", AUTH_HEADER)
                .method("POST")
                .uri("/api/v1/torrents")
                .header("content-type", "application/json")
                .body(Body::from(
                    r#"{"link":"https://attacker.example/x.torrent"}"#,
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::CREATED);
}

#[tokio::test]
async fn playlist_entries_use_stream_tokens_not_session() {
    let app = app().await;
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .header("authorization", AUTH_HEADER)
                .method("POST")
                .uri("/api/v1/torrents")
                .header("content-type", "application/json")
                .body(Body::from(r#"{"link":"magnet:?xt=urn:btih:playlisttok"}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    let body = http_body_util::BodyExt::collect(res.into_body())
        .await
        .unwrap()
        .to_bytes();
    let hash = serde_json::from_slice::<serde_json::Value>(&body).unwrap()["hash"]
        .as_str()
        .unwrap()
        .to_string();

    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .header("authorization", AUTH_HEADER)
                .uri(format!("/playlist/{}.m3u?token=test-admin-token", hash))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body = http_body_util::BodyExt::collect(res.into_body())
        .await
        .unwrap()
        .to_bytes();
    let text = String::from_utf8(body.to_vec()).unwrap();
    assert!(text.contains(&format!("/stream/{}/1?token=", hash)));
    assert!(!text.contains("test-admin-token"));

    let res = app
        .oneshot(
            Request::builder()
                .header("authorization", AUTH_HEADER)
                .uri("/playlist/missing.m3u")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
}

async fn add_playlist_torrent(app: &axum::Router, link: &str) -> String {
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .header("authorization", AUTH_HEADER)
                .method("POST")
                .uri("/api/v1/torrents")
                .header("content-type", "application/json")
                .body(Body::from(serde_json::json!({ "link": link }).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    let body = http_body_util::BodyExt::collect(res.into_body())
        .await
        .unwrap()
        .to_bytes();
    serde_json::from_slice::<serde_json::Value>(&body).unwrap()["hash"]
        .as_str()
        .unwrap()
        .to_string()
}

async fn response_text(res: axum::response::Response) -> String {
    let body = http_body_util::BodyExt::collect(res.into_body())
        .await
        .unwrap()
        .to_bytes();
    String::from_utf8(body.to_vec()).unwrap()
}

#[tokio::test]
async fn playlist_uses_https_for_tls_and_trusted_proxy_requests() {
    let app = app().await;
    let hash = add_playlist_torrent(&app, "magnet:?xt=urn:btih:playlistscheme").await;

    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .header("authorization", AUTH_HEADER)
                .header("host", "media.example:8090")
                .uri(format!("/playlist/{hash}.m3u"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let text = response_text(res).await;
    assert!(text.contains(&format!("http://media.example:8090/stream/{hash}/1?token=")));

    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .extension(ferocast::auth::TlsRequest)
                .header("authorization", AUTH_HEADER)
                .header("host", "media.example:8091")
                .uri(format!("/playlist/{hash}.m3u"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let text = response_text(res).await;
    assert!(text.contains(&format!(
        "https://media.example:8091/stream/{hash}/1?token="
    )));

    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .header("authorization", AUTH_HEADER)
                .uri(format!("/playlist/{hash}.m3u.m3u"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::NOT_FOUND);

    let proxy = std::net::IpAddr::from([127, 0, 0, 1]);
    let (behind_proxy, _) = app_with_proxies(AppSettings::default(), vec![proxy]).await;
    let proxied_hash =
        add_playlist_torrent(&behind_proxy, "magnet:?xt=urn:btih:playlistproxy").await;
    let res = behind_proxy
        .clone()
        .oneshot(
            Request::builder()
                .header("authorization", AUTH_HEADER)
                .header("host", "media.example")
                .header("x-forwarded-proto", "https")
                .uri("/playlist/all.m3u")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let text = response_text(res).await;
    assert!(text.contains(&format!(
        "https://media.example/stream/{proxied_hash}/1?token="
    )));

    let (direct, _) = app_with(AppSettings::default()).await;
    let direct_hash = add_playlist_torrent(&direct, "magnet:?xt=urn:btih:playlistuntrusted").await;
    let res = direct
        .oneshot(
            Request::builder()
                .header("authorization", AUTH_HEADER)
                .header("host", "media.example")
                .header("x-forwarded-proto", "https")
                .uri("/playlist/all.m3u")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let text = response_text(res).await;
    assert!(text.contains(&format!(
        "http://media.example/stream/{direct_hash}/1?token="
    )));
}

#[tokio::test]
async fn delete_user_keeps_torrents_linked_by_others() {
    let (app, storage) = app_with(AppSettings::default()).await;
    for name in ["carol", "dave"] {
        storage
            .create_user(name, &hash_password(name).unwrap(), "user")
            .await
            .unwrap();
        storage
            .create_session(&format!("{name}-tok"), name, 0)
            .await
            .unwrap();
    }
    let add = |tok: &'static str, link: &str| {
        Request::builder()
            .header("authorization", format!("Bearer {tok}"))
            .method("POST")
            .uri("/api/v1/torrents")
            .header("content-type", "application/json")
            .body(Body::from(format!(r#"{{"link":"{link}"}}"#)))
            .unwrap()
    };
    let body_json = |res: axum::response::Response| async move {
        let body = http_body_util::BodyExt::collect(res.into_body())
            .await
            .unwrap()
            .to_bytes();
        serde_json::from_slice::<serde_json::Value>(&body).unwrap()
    };
    let shared = body_json(
        app.clone()
            .oneshot(add("carol-tok", "magnet:?xt=urn:btih:shared"))
            .await
            .unwrap(),
    )
    .await["hash"]
        .as_str()
        .unwrap()
        .to_string();
    let private = body_json(
        app.clone()
            .oneshot(add("carol-tok", "magnet:?xt=urn:btih:private"))
            .await
            .unwrap(),
    )
    .await["hash"]
        .as_str()
        .unwrap()
        .to_string();
    // The mock service doesn't persist, so save the rows the real service would.
    for hash in [&shared, &private] {
        storage
            .save_torrent(
                hash,
                &ferocast::storage::sqlite::SavedTorrent {
                    hash: hash.clone(),
                    link: String::new(),
                    title: String::new(),
                    category: String::new(),
                    poster: String::new(),
                    data: String::new(),
                    cache_dir: String::new(),
                    owner: Some("carol".into()),
                    allow_trackers: true,
                    saved_at: 0,
                },
            )
            .await
            .unwrap();
    }
    storage
        .create_media(&ferocast::storage::sqlite::SavedMedia {
            id: "dave-m".into(),
            user_id: "dave".into(),
            tmdb_id: 7,
            media_type: "movie".into(),
            title: "dave".into(),
            overview: String::new(),
            poster: String::new(),
            backdrop: String::new(),
            year: String::new(),
            rating: 0.0,
            tags: String::new(),
            created_at: 0,
        })
        .await
        .unwrap();
    storage
        .link_torrent("dave", "dave-m", &shared)
        .await
        .unwrap();

    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .header("authorization", AUTH_HEADER)
                .method("DELETE")
                .uri("/api/v1/auth/users/carol")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::NO_CONTENT);

    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .header("authorization", AUTH_HEADER)
                .uri(format!("/api/v1/torrents/{private}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::NOT_FOUND);

    let info = body_json(
        app.clone()
            .oneshot(
                Request::builder()
                    .header("authorization", AUTH_HEADER)
                    .uri(format!("/api/v1/torrents/{shared}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    assert!(info["owner"].is_null());

    let res = app
        .oneshot(
            Request::builder()
                .header("authorization", "Bearer dave-tok")
                .uri(format!("/api/v1/torrents/{shared}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
}

#[tokio::test]
async fn torznab_search_reports_when_every_indexer_fails() {
    let settings = AppSettings {
        torznab_urls: vec![ferocast::models::TorznabConfig {
            host: "http://".into(),
            key: "supersecretkey".into(),
            name: "deadindexer".into(),
            ..Default::default()
        }],
        ..Default::default()
    };
    let (app, _) = app_with(settings).await;
    let res = app
        .oneshot(
            Request::builder()
                .header("authorization", AUTH_HEADER)
                .uri("/api/v1/torznab/search?query=foo")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::BAD_GATEWAY);
    let body = http_body_util::BodyExt::collect(res.into_body())
        .await
        .unwrap()
        .to_bytes();
    let text = String::from_utf8(body.to_vec()).unwrap();
    assert!(text.contains("deadindexer"));
    assert!(!text.contains("supersecretkey"));
}

#[tokio::test]
async fn per_link_access_rules() {
    let (app, storage) = app_with(AppSettings::default()).await;
    for name in ["carol", "dave", "erin"] {
        storage
            .create_user(name, &hash_password(name).unwrap(), "user")
            .await
            .unwrap();
        storage
            .create_session(&format!("{name}-tok"), name, 0)
            .await
            .unwrap();
    }
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .header("authorization", "Bearer carol-tok")
                .method("POST")
                .uri("/api/v1/torrents")
                .header("content-type", "application/json")
                .body(Body::from(r#"{"link":"magnet:?xt=urn:btih:perlink"}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    let body = http_body_util::BodyExt::collect(res.into_body())
        .await
        .unwrap()
        .to_bytes();
    let hash = serde_json::from_slice::<serde_json::Value>(&body).unwrap()["hash"]
        .as_str()
        .unwrap()
        .to_string();
    storage
        .save_torrent(
            &hash,
            &ferocast::storage::sqlite::SavedTorrent {
                hash: hash.clone(),
                link: String::new(),
                title: String::new(),
                category: String::new(),
                poster: String::new(),
                data: String::new(),
                cache_dir: String::new(),
                owner: Some("carol".into()),
                allow_trackers: true,
                saved_at: 0,
            },
        )
        .await
        .unwrap();

    let send = |method: &str, uri: String, tok: &str, body: Body| {
        Request::builder()
            .header("authorization", format!("Bearer {tok}"))
            .method(method)
            .uri(uri)
            .header("content-type", "application/json")
            .body(body)
            .unwrap()
    };
    let detail = format!("/api/v1/torrents/{hash}");

    // Before any link, dave and erin can't see the torrent.
    for tok in ["dave-tok", "erin-tok"] {
        let res = app
            .clone()
            .oneshot(send("GET", detail.clone(), tok, Body::empty()))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NOT_FOUND, "{tok} before link");
    }

    storage
        .create_media(&ferocast::storage::sqlite::SavedMedia {
            id: "dave-m".into(),
            user_id: "dave".into(),
            tmdb_id: 9,
            media_type: "movie".into(),
            title: "dave".into(),
            overview: String::new(),
            poster: String::new(),
            backdrop: String::new(),
            year: String::new(),
            rating: 0.0,
            tags: String::new(),
            created_at: 0,
        })
        .await
        .unwrap();
    storage.link_torrent("dave", "dave-m", &hash).await.unwrap();

    let res = app
        .clone()
        .oneshot(send("GET", detail.clone(), "dave-tok", Body::empty()))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);

    let res = app
        .clone()
        .oneshot(send(
            "GET",
            format!("/stream/{hash}/1"),
            "dave-tok",
            Body::empty(),
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);

    let res = app
        .clone()
        .oneshot(send(
            "PATCH",
            detail.clone(),
            "dave-tok",
            Body::from(r#"{"title":"mine now"}"#),
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::FORBIDDEN);

    let res = app
        .clone()
        .oneshot(send("DELETE", detail.clone(), "dave-tok", Body::empty()))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::FORBIDDEN);

    let res = app
        .clone()
        .oneshot(send(
            "GET",
            "/api/v1/torrents".into(),
            "erin-tok",
            Body::empty(),
        ))
        .await
        .unwrap();
    let body = http_body_util::BodyExt::collect(res.into_body())
        .await
        .unwrap()
        .to_bytes();
    let list: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert!(
        list.as_array()
            .unwrap()
            .iter()
            .all(|t| t["hash"] != hash.as_str())
    );

    // Unlinking keeps carol's torrent: dave can no longer see it, carol still can.
    let res = app
        .clone()
        .oneshot(send(
            "DELETE",
            format!("/api/v1/media/dave-m/torrents/{hash}"),
            "dave-tok",
            Body::empty(),
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::NO_CONTENT);
    let res = app
        .clone()
        .oneshot(send("GET", detail.clone(), "dave-tok", Body::empty()))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
    let res = app
        .oneshot(send("GET", detail, "carol-tok", Body::empty()))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
}

#[tokio::test]
async fn re_add_of_someone_elses_torrent_hides_metadata() {
    let (app, storage) = app_with(AppSettings::default()).await;
    for name in ["carol", "dave"] {
        storage
            .create_user(name, &hash_password(name).unwrap(), "user")
            .await
            .unwrap();
        storage
            .create_session(&format!("{name}-tok"), name, 0)
            .await
            .unwrap();
    }
    let add = |tok: &str| {
        Request::builder()
            .header("authorization", format!("Bearer {tok}"))
            .method("POST")
            .uri("/api/v1/torrents")
            .header("content-type", "application/json")
            .body(Body::from(
                r#"{"link":"magnet:?xt=urn:btih:readd","title":"Secret Title"}"#,
            ))
            .unwrap()
    };
    let first = app.clone().oneshot(add("carol-tok")).await.unwrap();
    assert_eq!(first.status(), StatusCode::CREATED);

    let res = app.clone().oneshot(add("dave-tok")).await.unwrap();
    assert_eq!(res.status(), StatusCode::CONFLICT);
    let body = http_body_util::BodyExt::collect(res.into_body())
        .await
        .unwrap()
        .to_bytes();
    assert!(!String::from_utf8_lossy(&body).contains("Secret Title"));

    let res = app.oneshot(add("carol-tok")).await.unwrap();
    assert_eq!(res.status(), StatusCode::CREATED);
}

async fn with_user(username: &str, password: &str) -> (axum::Router, Arc<Storage>) {
    let (app, storage) = app_with(AppSettings::default()).await;
    storage
        .create_user(username, &hash_password(password).unwrap(), "user")
        .await
        .unwrap();
    (app, storage)
}

fn put_password(token: &str, body: &str) -> Request<Body> {
    Request::builder()
        .method("PUT")
        .uri("/api/v1/auth/password")
        .header("authorization", format!("Bearer {token}"))
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap()
}

#[tokio::test]
async fn change_password_rotates_credentials_and_signs_out_other_sessions() {
    let (app, storage) = with_user("pwchange", "old-secret").await;
    storage
        .create_session("pw-keep", "pwchange", 0)
        .await
        .unwrap();
    storage
        .create_session("pw-other", "pwchange", 0)
        .await
        .unwrap();

    let basic = format!(
        "Basic {}",
        base64::Engine::encode(
            &base64::engine::general_purpose::STANDARD,
            "pwchange:old-secret"
        )
    );
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/torrents")
                .header("authorization", basic.clone())
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);

    let res = app
        .clone()
        .oneshot(put_password(
            "pw-keep",
            r#"{"current_password":"wrong","new_password":"new-secret"}"#,
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::FORBIDDEN);

    let res = app
        .clone()
        .oneshot(put_password(
            "pw-keep",
            r#"{"current_password":"old-secret","new_password":"new-secret"}"#,
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::NO_CONTENT);

    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/torrents")
                .header("authorization", basic)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);

    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/auth/me")
                .header("authorization", "Bearer pw-other")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);

    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/auth/me")
                .header("authorization", "Bearer pw-keep")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);

    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/auth/login")
                .header("content-type", "application/json")
                .body(Body::from(
                    r#"{"username":"pwchange","password":"old-secret"}"#,
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);

    let res = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/auth/login")
                .header("content-type", "application/json")
                .body(Body::from(
                    r#"{"username":"pwchange","password":"new-secret"}"#,
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
}

#[tokio::test]
async fn change_password_rejects_empty_new_password() {
    let (app, storage) = with_user("pwempty", "old-secret").await;
    storage
        .create_session("pwempty-token", "pwempty", 0)
        .await
        .unwrap();
    let res = app
        .oneshot(put_password(
            "pwempty-token",
            r#"{"current_password":"old-secret","new_password":""}"#,
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn change_password_requires_a_session() {
    let app = app().await;
    let res = app
        .oneshot(
            Request::builder()
                .method("PUT")
                .uri("/api/v1/auth/password")
                .header("content-type", "application/json")
                .body(Body::from(r#"{"current_password":"a","new_password":"b"}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
}

fn json_req(method: &str, uri: &str, token: &str, body: &str) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(uri)
        .header("authorization", format!("Bearer {token}"))
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap()
}

fn get_req(uri: &str, token: &str) -> Request<Body> {
    Request::builder()
        .uri(uri)
        .header("authorization", format!("Bearer {token}"))
        .body(Body::empty())
        .unwrap()
}

const KNOWN_HASH: &str = "1adeaf7ecdac21b745d061f3c11e70cfb8ae2b16";

#[tokio::test]
async fn linking_a_known_hash_follows_the_same_access_rules() {
    let (app, storage) = app_with(AppSettings::default()).await;
    for (user, token) in [("lnkalice", "lnk-alice"), ("lnkbob", "lnk-bob")] {
        storage
            .create_user(user, &hash_password("pw").unwrap(), "user")
            .await
            .unwrap();
        storage.create_session(token, user, 0).await.unwrap();
    }

    let res = app
        .clone()
        .oneshot(json_req(
            "POST",
            "/api/v1/torrents",
            "lnk-alice",
            &format!(r#"{{"link":"magnet:?xt=urn:btih:{KNOWN_HASH}&dn=clip"}}"#),
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::CREATED);

    let media = |title: &str| {
        format!(
            r#"{{"tmdb_id":{},"media_type":"movie","title":"{title}"}}"#,
            title.len() + 100
        )
    };
    let res = app
        .clone()
        .oneshot(json_req("POST", "/api/v1/media", "lnk-alice", &media("A")))
        .await
        .unwrap();
    let alice_media = body_json(res).await["id"].as_str().unwrap().to_string();
    let res = app
        .clone()
        .oneshot(json_req("POST", "/api/v1/media", "lnk-bob", &media("B")))
        .await
        .unwrap();
    let bob_media = body_json(res).await["id"].as_str().unwrap().to_string();

    let res = app
        .clone()
        .oneshot(json_req(
            "POST",
            &format!("/api/v1/media/{bob_media}/torrents"),
            "lnk-bob",
            &format!(r#"{{"link":"{KNOWN_HASH}"}}"#),
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::CONFLICT);

    let res = app
        .clone()
        .oneshot(json_req(
            "POST",
            &format!("/api/v1/media/{bob_media}/torrents"),
            "lnk-bob",
            r#"{"link":"magnet:?xt=urn:btih:DLPK67WNVQQ3OROQMHZ4CHTQZ64K4KYW"}"#,
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::CONFLICT);

    let res = app
        .clone()
        .oneshot(json_req(
            "POST",
            &format!("/api/v1/media/{alice_media}/torrents"),
            "lnk-alice",
            &format!(r#"{{"link":"{KNOWN_HASH}"}}"#),
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::CREATED);
}

#[tokio::test]
async fn noop_unlink_returns_not_found_without_corrupting_refcounts() {
    let (app, storage) = app_with(AppSettings::default()).await;
    for (user, token) in [("refcarol", "ref-carol"), ("refbob", "ref-bob")] {
        storage
            .create_user(user, &hash_password("pw").unwrap(), "user")
            .await
            .unwrap();
        storage.create_session(token, user, 0).await.unwrap();
        storage
            .create_media(&ferocast::storage::sqlite::SavedMedia {
                id: format!("{user}-m"),
                user_id: user.into(),
                tmdb_id: 1,
                media_type: "movie".into(),
                title: user.into(),
                overview: String::new(),
                poster: String::new(),
                backdrop: String::new(),
                year: String::new(),
                rating: 0.0,
                tags: String::new(),
                created_at: 0,
            })
            .await
            .unwrap();
    }
    storage
        .save_torrent(
            "shared",
            &ferocast::storage::sqlite::SavedTorrent {
                hash: "shared".into(),
                link: String::new(),
                title: String::new(),
                category: String::new(),
                poster: String::new(),
                data: String::new(),
                cache_dir: String::new(),
                owner: None,
                allow_trackers: true,
                saved_at: 0,
            },
        )
        .await
        .unwrap();
    storage
        .link_torrent("refcarol", "refcarol-m", "shared")
        .await
        .unwrap();

    let res = app
        .oneshot(json_req(
            "DELETE",
            "/api/v1/media/refbob-m/torrents/shared",
            "ref-bob",
            "",
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
    assert_eq!(storage.get_refcount("shared").await.unwrap(), 1);
    assert!(storage.get_torrent("shared").await.is_some());
}

#[tokio::test]
async fn concurrent_link_and_remove_leave_consistent_state() {
    let (app, storage) = app_with(AppSettings::default()).await;
    storage
        .create_user("racebob", &hash_password("pw").unwrap(), "user")
        .await
        .unwrap();
    storage
        .create_session("race-bob", "racebob", 0)
        .await
        .unwrap();
    storage
        .create_media(&ferocast::storage::sqlite::SavedMedia {
            id: "race-bob-m".into(),
            user_id: "racebob".into(),
            tmdb_id: 77,
            media_type: "movie".into(),
            title: "race".into(),
            overview: String::new(),
            poster: String::new(),
            backdrop: String::new(),
            year: String::new(),
            rating: 0.0,
            tags: String::new(),
            created_at: 0,
        })
        .await
        .unwrap();

    let added = app
        .clone()
        .oneshot(json_req(
            "POST",
            "/api/v1/torrents",
            "race-bob",
            &format!(r#"{{"link":"{KNOWN_HASH}"}}"#),
        ))
        .await
        .unwrap();
    assert_eq!(added.status(), StatusCode::CREATED);
    storage
        .save_torrent(
            KNOWN_HASH,
            &ferocast::storage::sqlite::SavedTorrent {
                hash: KNOWN_HASH.into(),
                link: String::new(),
                title: "race".into(),
                category: String::new(),
                poster: String::new(),
                data: String::new(),
                cache_dir: String::new(),
                owner: Some("racebob".into()),
                allow_trackers: true,
                saved_at: 0,
            },
        )
        .await
        .unwrap();

    let link = app.clone().oneshot(json_req(
        "POST",
        "/api/v1/media/race-bob-m/torrents",
        "race-bob",
        &format!(r#"{{"link":"{KNOWN_HASH}"}}"#),
    ));
    let remove = app.clone().oneshot(json_req(
        "DELETE",
        &format!("/api/v1/torrents/{KNOWN_HASH}"),
        "test-admin-token",
        "",
    ));
    let (link, remove) = tokio::join!(link, remove);
    let link_status = link.unwrap().status();
    let remove_status = remove.unwrap().status();

    let visible = app
        .oneshot(get_req(
            &format!("/api/v1/torrents/{KNOWN_HASH}"),
            "race-bob",
        ))
        .await
        .unwrap();
    match link_status {
        StatusCode::CREATED => {
            assert!(matches!(
                remove_status,
                StatusCode::NO_CONTENT | StatusCode::CONFLICT
            ));
            assert_eq!(visible.status(), StatusCode::OK);
            assert!(storage.user_links_torrent("racebob", KNOWN_HASH).await);
        }
        StatusCode::NOT_FOUND => {
            // Removal won the lifecycle lock. Linking revalidates after taking
            // the link lock, so it must fail rather than leave a dangling row.
            assert_eq!(remove_status, StatusCode::NO_CONTENT);
            assert_eq!(visible.status(), StatusCode::NOT_FOUND);
            assert!(!storage.user_links_torrent("racebob", KNOWN_HASH).await);
        }
        status => panic!("unexpected link status: {status}"),
    }
}

async fn body_json(res: axum::response::Response) -> serde_json::Value {
    let bytes = http_body_util::BodyExt::collect(res.into_body())
        .await
        .unwrap()
        .to_bytes();
    serde_json::from_slice(&bytes).unwrap()
}

#[tokio::test]
async fn new_account_does_not_inherit_cached_basic_auth() {
    let (app, storage) = app_with(AppSettings::default()).await;
    storage
        .create_user("basicold", &hash_password("first-pw").unwrap(), "user")
        .await
        .unwrap();
    let basic = |pw: &str| {
        format!(
            "Basic {}",
            base64::Engine::encode(
                &base64::engine::general_purpose::STANDARD,
                format!("basicold:{pw}")
            )
        )
    };
    let get = |auth: String| {
        Request::builder()
            .uri("/api/v1/torrents")
            .header("authorization", auth)
            .body(Body::empty())
            .unwrap()
    };
    let res = app.clone().oneshot(get(basic("first-pw"))).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);

    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri("/api/v1/auth/users/basicold")
                .header("authorization", AUTH_HEADER)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::NO_CONTENT);

    storage
        .create_user("basicold", &hash_password("second-pw").unwrap(), "user")
        .await
        .unwrap();
    let res = app.clone().oneshot(get(basic("first-pw"))).await.unwrap();
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    let res = app.oneshot(get(basic("second-pw"))).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
}

#[tokio::test]
async fn tmdb_responses_are_cached_until_cleared() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let hits = Arc::new(AtomicUsize::new(0));
    let counter = hits.clone();
    let fake = axum::Router::new().route(
        "/3/movie/{id}",
        axum::routing::get(
            move |axum::extract::Path(id): axum::extract::Path<String>| {
                let counter = counter.clone();
                async move {
                    counter.fetch_add(1, Ordering::SeqCst);
                    axum::Json(serde_json::json!({
                        "id": id.parse::<i64>().unwrap_or(0),
                        "title": "Cached",
                        "overview": "",
                        "release_date": "2001-01-01",
                        "vote_average": 6.0,
                        "runtime": 100,
                    }))
                }
            },
        ),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, fake).await.unwrap() });

    let settings = AppSettings {
        tmdb: TMDBConfig {
            api_key: "k".into(),
            api_url: format!("http://{addr}"),
            image_url: String::new(),
            cache_hours: 24,
        },
        ..AppSettings::default()
    };
    let (app, _) = app_with(settings).await;
    let details = "/api/v1/tmdb/details?query=77&media_type=movie";
    for _ in 0..2 {
        let res = app
            .clone()
            .oneshot(get_req(details, "test-admin-token"))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(body_json(res).await["title"], "Cached");
    }
    assert_eq!(hits.load(Ordering::SeqCst), 1);

    let res = app
        .clone()
        .oneshot(json_req(
            "DELETE",
            "/api/v1/tmdb/cache",
            "test-admin-token",
            "",
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::NO_CONTENT);
    let res = app
        .oneshot(get_req(details, "test-admin-token"))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(hits.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn tmdb_cache_can_be_turned_off_and_is_validated() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let hits = Arc::new(AtomicUsize::new(0));
    let counter = hits.clone();
    let fake = axum::Router::new().route(
        "/3/search/movie",
        axum::routing::get(move || {
            let counter = counter.clone();
            async move {
                counter.fetch_add(1, Ordering::SeqCst);
                axum::Json(serde_json::json!({ "results": [] }))
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, fake).await.unwrap() });

    let settings = AppSettings {
        tmdb: TMDBConfig {
            api_key: "k".into(),
            api_url: format!("http://{addr}"),
            image_url: String::new(),
            cache_hours: 0,
        },
        ..AppSettings::default()
    };
    let (app, _) = app_with(settings).await;
    let search = "/api/v1/tmdb/search?query=x&media_type=movie";
    for _ in 0..2 {
        let res = app
            .clone()
            .oneshot(get_req(search, "test-admin-token"))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
    }
    assert_eq!(hits.load(Ordering::SeqCst), 2);

    let res = app
        .oneshot(json_req(
            "PUT",
            "/api/v1/tmdb/settings",
            "test-admin-token",
            r#"{"api_key":"k","api_url":"u","image_url":"i","cache_hours":8761}"#,
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn torznab_search_hides_torrents_the_server_already_has() {
    const KNOWN: &str = "1adeaf7ecdac21b745d061f3c11e70cfb8ae2b16";
    const NEW: &str = "137dbdc5967ceaacace9f39d384c513e9cac3308";
    let feed = format!(
        r#"<?xml version="1.0"?><rss xmlns:torznab="http://torznab.com/schemas/2015/feed"><channel>
        <item><title>Known</title><link>magnet:?xt=urn:btih:{KNOWN}</link></item>
        <item><title>Fresh</title><link>magnet:?xt=urn:btih:{NEW}</link></item>
        <item><title>Plain file</title><link>https://indexer.example/dl/9.torrent</link></item>
        </channel></rss>"#
    );
    let fake = axum::Router::new().route(
        "/",
        axum::routing::get(move || {
            let feed = feed.clone();
            async move { ([("content-type", "application/xml")], feed) }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, fake).await.unwrap() });

    let settings = AppSettings {
        torznab_urls: vec![ferocast::models::TorznabConfig {
            host: format!("http://{addr}"),
            key: "k".into(),
            name: "fake".into(),
            categories: String::new(),
            cat_type: "default".into(),
        }],
        ..AppSettings::default()
    };
    let (app, _) = app_with(settings).await;
    let res = app
        .clone()
        .oneshot(json_req(
            "POST",
            "/api/v1/torrents",
            "test-admin-token",
            &format!(r#"{{"link":"magnet:?xt=urn:btih:{KNOWN}"}}"#),
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::CREATED);

    let res = app
        .oneshot(get_req(
            "/api/v1/torznab/search?query=clip",
            "test-admin-token",
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let titles: Vec<String> = body_json(res)
        .await
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["title"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(titles, vec!["Fresh", "Plain file"]);
}

#[tokio::test]
async fn basic_auth_failures_are_rate_limited() {
    let (app, storage) = app_with(AppSettings::default()).await;
    storage
        .create_user("basiclimit", &hash_password("right-pw").unwrap(), "user")
        .await
        .unwrap();

    use base64::Engine;
    let basic = |pass: &str| {
        let cred = base64::engine::general_purpose::STANDARD.encode(format!("basiclimit:{pass}"));
        format!("Basic {cred}")
    };
    let get = |pass: &str| {
        Request::builder()
            .uri("/api/v1/torrents")
            .header("authorization", basic(pass))
            .body(Body::empty())
            .unwrap()
    };

    for _ in 0..5 {
        let res = app.clone().oneshot(get("wrong-pw")).await.unwrap();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    }
    let res = app.clone().oneshot(get("wrong-pw")).await.unwrap();
    assert_eq!(res.status(), StatusCode::TOO_MANY_REQUESTS);
    let res = app.oneshot(get("right-pw")).await.unwrap();
    assert_eq!(res.status(), StatusCode::TOO_MANY_REQUESTS);
}

#[tokio::test]
async fn successful_basic_auth_requests_are_not_rate_limited() {
    let (app, storage) = app_with(AppSettings::default()).await;
    storage
        .create_user("basicok", &hash_password("ok-pw").unwrap(), "user")
        .await
        .unwrap();

    use base64::Engine;
    let cred = base64::engine::general_purpose::STANDARD.encode("basicok:ok-pw");
    for _ in 0..10 {
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/torrents")
                    .header("authorization", format!("Basic {cred}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
    }
}

async fn login_with_forwarded_for(app: &axum::Router, user: &str, forwarded: &str) -> StatusCode {
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/auth/login")
                .header("content-type", "application/json")
                .header("x-forwarded-for", forwarded)
                .body(Body::from(
                    serde_json::json!({ "username": user, "password": "wrong-pw" }).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    res.status()
}

#[tokio::test]
async fn forwarded_for_is_used_for_login_limits_only_from_trusted_proxies() {
    let proxy = std::net::IpAddr::from([127, 0, 0, 1]);
    let (behind_proxy, _) = app_with_proxies(AppSettings::default(), vec![proxy]).await;
    for _ in 0..5 {
        assert_eq!(
            login_with_forwarded_for(&behind_proxy, "xffproxied", "198.51.100.1").await,
            StatusCode::UNAUTHORIZED
        );
    }
    assert_eq!(
        login_with_forwarded_for(&behind_proxy, "xffproxied", "198.51.100.1").await,
        StatusCode::TOO_MANY_REQUESTS
    );
    assert_eq!(
        login_with_forwarded_for(&behind_proxy, "xffproxied", "198.51.100.2").await,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        login_with_forwarded_for(&behind_proxy, "xffproxied", "198.51.100.9, 198.51.100.1").await,
        StatusCode::TOO_MANY_REQUESTS
    );

    let (direct, _) = app_with(AppSettings::default()).await;
    for _ in 0..5 {
        assert_eq!(
            login_with_forwarded_for(&direct, "xffdirect", "198.51.100.1").await,
            StatusCode::UNAUTHORIZED
        );
    }
    assert_eq!(
        login_with_forwarded_for(&direct, "xffdirect", "198.51.100.2").await,
        StatusCode::TOO_MANY_REQUESTS
    );
}
