use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use axum::extract::State;
use axum::response::Redirect;
use clap::Parser;
use ferocast::auth::hash_password_blocking;
use ferocast::config::Args;
use ferocast::models::AppSettings;
use ferocast::router;
use ferocast::services::TorrentService;
use ferocast::services::librqbit::LibrqbitTorrentService;
use ferocast::state::AppState;
use ferocast::storage::Storage;
use ferocast::tls;
use tokio::sync::RwLock;
use tracing_subscriber::{layer::SubscriberExt, util::SubscriberInitExt};

fn fail(msg: impl std::fmt::Display) -> ! {
    eprintln!("ferocast: {msg}");
    std::process::exit(1)
}

#[tokio::main]
async fn main() {
    tracing_subscriber::registry()
        .with(tracing_subscriber::EnvFilter::new(
            std::env::var("RUST_LOG").unwrap_or_else(|_| "info".into()),
        ))
        .with(tracing_subscriber::fmt::layer())
        .init();

    ferocast::handlers::health::mark_started();
    let args = Args::parse();

    if args.update {
        match ferocast::updater::run(&args.update_url, Some(args.data_dir()), args.update_channel)
            .await
        {
            Ok(()) => std::process::exit(0),
            Err(e) => {
                eprintln!("ferocast: update failed: {e}");
                std::process::exit(1);
            }
        }
    }

    if args.update_check {
        match ferocast::updater::check(&args.update_url, Some(args.data_dir()), args.update_channel)
            .await
        {
            Ok(info) => {
                println!("current version: {}", info.current);
                println!("channel:         {}", info.channel.as_str());
                println!("latest version:  {}", info.latest);
                if info.available {
                    println!("update available: yes");
                    if let Some(name) = info.asset_name {
                        println!("asset: {}", name);
                    }
                    std::process::exit(0);
                } else {
                    println!("update available: no");
                    std::process::exit(0);
                }
            }
            Err(e) => {
                eprintln!("ferocast: update check failed: {e}");
                std::process::exit(1);
            }
        }
    }

    let data_dir = args.data_dir();
    std::fs::create_dir_all(&data_dir).unwrap_or_else(|e| {
        fail(format!(
            "cannot create data dir {}: {e}",
            data_dir.display()
        ))
    });
    // Keep the guard alive for the entire process lifetime. It prevents a
    // second container or daemon from running migrations against this database.
    let _data_dir_lock = ferocast::lock::acquire(&data_dir).unwrap_or_else(|e| fail(e));

    match ferocast::backup::apply_pending(&data_dir) {
        Ok(true) => tracing::info!("applied staged database restore"),
        Ok(false) => {}
        Err(e) => fail(e),
    }
    let stale = ferocast::backup::cleanup_stale_temp_files(&data_dir);
    if stale > 0 {
        tracing::info!("removed {stale} stale backup/upload temporary file(s)");
    }

    let storage = Arc::new(
        Storage::new(&data_dir.join("ferocast.db"))
            .await
            .unwrap_or_else(|e| fail(format!("cannot open database: {e}"))),
    );
    storage.cleanup_sessions().await;
    match storage.delete_legacy_local_library().await {
        Ok(0) => {}
        Ok(n) => tracing::info!("removed {n} library items owned by the legacy \"local\" user"),
        Err(e) => tracing::warn!("could not clean up legacy library items: {e}"),
    }

    let mut settings: AppSettings = match storage.get_setting("settings").await {
        Some(raw) => serde_json::from_str(&raw).unwrap_or_else(|e| {
            tracing::warn!("ignoring unreadable saved settings: {e}");
            AppSettings::default()
        }),
        None => AppSettings::default(),
    };
    if let Err(e) = settings.validate() {
        tracing::warn!("saved settings are invalid: {e}");
        settings.repair_for_startup();
        if let Err(e) = settings.validate() {
            // Invalid TMDB/Torznab URLs are not startup-critical; report them
            // and keep serving so the admin can correct them in the UI.
            tracing::warn!("saved settings still need attention: {e}");
        }
    }
    if settings.https.enabled && settings.https.port == args.port {
        tracing::warn!("saved HTTPS port matches the HTTP port; disabling HTTPS for this run");
        settings.https = Default::default();
    }
    let settings = Arc::new(RwLock::new(settings));

    if !storage.has_admin().await {
        let password = uuid::Uuid::new_v4().to_string();
        let hash = hash_password_blocking(&password)
            .await
            .unwrap_or_else(|e| fail(e));
        storage
            .create_user("admin", &hash, "admin")
            .await
            .unwrap_or_else(|e| fail(format!("cannot create initial admin account: {e}")));
        println!("==================================================");
        println!("ferocast first launch: admin account created");
        println!("username: admin");
        println!("password: {}", password);
        println!("==================================================");
    }

    let service = Arc::new(
        LibrqbitTorrentService::new(data_dir.join("cache"), storage.clone(), settings.clone())
            .await
            .unwrap_or_else(|e| fail(e)),
    );
    // Restore saved torrents in the background so startup stays fast. Individual
    // torrents are also restored on demand when first accessed.
    let bg_service = service.clone();
    tokio::spawn(async move {
        bg_service.restore_all().await;
        ferocast::handlers::health::mark_restore_done();
    });

    let torrents: Arc<dyn TorrentService> = service;
    tokio::spawn({
        let torrents = torrents.clone();
        async move {
            let mut tick = tokio::time::interval(Duration::from_secs(60));
            loop {
                tick.tick().await;
                torrents.enforce_cache_limit().await;
            }
        }
    });

    let state = AppState::new(torrents, storage.clone(), settings.clone())
        .with_trusted_proxies(args.trusted_proxy.clone())
        .with_update_url(args.update_url.clone())
        .with_http_port(args.port);
    tokio::spawn({
        let state = state.clone();
        async move {
            let mut tick = tokio::time::interval(Duration::from_secs(3600));
            loop {
                tick.tick().await;
                let max_age = state.settings.read().await.tmdb.cache_hours as i64 * 3600;
                if let Err(e) = state.storage.tmdb_cache_prune(max_age).await {
                    tracing::warn!("could not prune TMDB cache: {e}");
                }
            }
        }
    });
    // Expired sessions are harmless but should not accumulate forever.
    tokio::spawn({
        let storage = storage.clone();
        async move {
            let period = Duration::from_secs(6 * 3600);
            let mut tick = tokio::time::interval_at(tokio::time::Instant::now() + period, period);
            loop {
                tick.tick().await;
                storage.cleanup_sessions().await;
            }
        }
    });
    // Refresh the cached release check in the background so the admin console
    // can show a recent result without waiting for a manual check.
    tokio::spawn({
        let state = state.clone();
        async move {
            let period = Duration::from_secs(6 * 3600);
            let mut tick = tokio::time::interval_at(tokio::time::Instant::now() + period, period);
            loop {
                tick.tick().await;
                ferocast::handlers::admin::refresh_update_cache(&state).await;
            }
        }
    });

    let app = router::build(state);

    let host: IpAddr = args
        .host
        .parse()
        .unwrap_or_else(|_| fail(format!("invalid --host address: {}", args.host)));

    let https = settings.read().await.https.clone();
    let mut https_port = None;
    if https.enabled {
        let setup = (|| -> Result<(), String> {
            let cert = Some(https.cert_path.trim()).filter(|s| !s.is_empty());
            let key = Some(https.key_path.trim()).filter(|s| !s.is_empty());
            let (cert_path, key_path) = tls::ensure_cert(cert, key, &data_dir)?;
            let cfg = tls::load_config(&cert_path, &key_path)?;
            let rustls_cfg = axum_server::tls_rustls::RustlsConfig::from_config(cfg);
            let addr = SocketAddr::new(host, https.port);
            // Bind before spawning so a port conflict is reported before any
            // background task owns the listener.
            let std_listener = std::net::TcpListener::bind(addr)
                .map_err(|e| format!("cannot bind HTTPS listener {addr}: {e}"))?;
            let https_server = axum_server::from_tcp_rustls(std_listener, rustls_cfg)
                .map_err(|e| format!("cannot start HTTPS listener {addr}: {e}"))?;
            tracing::info!("ferocast HTTPS listening on {}", addr);
            let app_https = app
                .clone()
                .layer(axum::Extension(ferocast::auth::TlsRequest));
            tokio::spawn(async move {
                if let Err(e) = https_server
                    .serve(app_https.into_make_service_with_connect_info::<std::net::SocketAddr>())
                    .await
                {
                    tracing::error!("HTTPS server stopped: {e}");
                }
            });
            Ok(())
        })();
        match setup {
            Ok(()) => https_port = Some(https.port),
            Err(e) => {
                // Keep the server reachable over HTTP so the admin can fix the
                // certificate or port instead of being locked out of the UI.
                tracing::error!("HTTPS is enabled but could not start; continuing on HTTP: {e}");
            }
        }
    }

    let mut http_app = app;
    if let Some(port) = https_port {
        http_app = http_app.layer(axum::middleware::from_fn_with_state(
            RedirectState {
                https_port: port,
                settings: settings.clone(),
            },
            redirect_middleware,
        ));
    }

    let addr = SocketAddr::new(host, args.port);
    tracing::info!("ferocast HTTP listening on {}", addr);
    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .unwrap_or_else(|e| fail(format!("cannot bind {addr}: {e}")));

    if args.open {
        let browser_host = if args.host == "0.0.0.0" || args.host == "::" {
            "127.0.0.1".to_string()
        } else {
            args.host.clone()
        };
        let (scheme, port) = if let Some(p) = https_port {
            ("https", p)
        } else {
            ("http", args.port)
        };
        let url = format!("{}://{}:{}/", scheme, browser_host, port);
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(300)).await;
            if let Err(e) = open_in_browser(&url) {
                tracing::warn!("could not open browser: {e}");
            }
        });
    }

    axum::serve(
        listener,
        http_app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown_signal())
    .await
    .unwrap_or_else(|e| fail(e));
}

#[derive(Clone)]
struct RedirectState {
    https_port: u16,
    settings: Arc<RwLock<AppSettings>>,
}

fn open_in_browser(url: &str) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("cmd")
            .args(["/C", "start", "", url])
            .spawn()
            .map_err(|e| e.to_string())?;
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(url)
            .spawn()
            .map_err(|e| e.to_string())?;
    }
    #[cfg(target_os = "linux")]
    {
        std::process::Command::new("xdg-open")
            .arg(url)
            .spawn()
            .map_err(|e| e.to_string())?;
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    {
        let _ = url;
        return Err("opening a browser is not supported on this platform".into());
    }
    Ok(())
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        use tokio::signal::unix::{SignalKind, signal};
        if let Ok(mut sig) = signal(SignalKind::terminate()) {
            sig.recv().await;
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
}

async fn redirect_middleware(
    State(rs): State<RedirectState>,
    req: axum::http::Request<axum::body::Body>,
    next: axum::middleware::Next,
) -> axum::response::Response {
    use axum::response::IntoResponse;
    let (redirect, keep_media) = {
        let s = rs.settings.read().await;
        (s.https.redirect_http, s.https.keep_media_http)
    };
    if !redirect {
        return next.run(req).await;
    }
    let path = req.uri().path().to_string();
    let is_media =
        path.starts_with("/stream/") || path.starts_with("/play/") || path.starts_with("/playlist");
    if keep_media && is_media {
        return next.run(req).await;
    }
    let host = req
        .headers()
        .get(axum::http::header::HOST)
        .and_then(|h| h.to_str().ok())
        .unwrap_or("localhost");
    // Parse the Host header, preserving IPv6 literals in brackets.
    let host = if host.starts_with('[') {
        host.split(']')
            .next()
            .map(|s| format!("{}]", s))
            .unwrap_or_else(|| host.to_string())
    } else {
        host.split(':').next().unwrap_or(host).to_string()
    };
    let pq = req
        .uri()
        .path_and_query()
        .map(|p| p.as_str())
        .unwrap_or("/");
    let url = format!("https://{}:{}{}", host, rs.https_port, pq);
    Redirect::temporary(&url).into_response()
}
