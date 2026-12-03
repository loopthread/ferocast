use axum::{Json, extract::State, http::StatusCode};
use serde::Serialize;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crate::openapi::API_VERSION;
use crate::state::AppState;
use utoipa::ToSchema;

static START: OnceLock<Instant> = OnceLock::new();

/// Flips to `false` once the background torrent restore pass has finished.
static RESTORING: AtomicBool = AtomicBool::new(true);

pub fn mark_started() {
    let _ = START.set(Instant::now());
}

pub fn mark_restore_done() {
    RESTORING.store(false, Ordering::SeqCst);
}

pub fn is_restoring() -> bool {
    RESTORING.load(Ordering::SeqCst)
}

fn uptime_secs() -> u64 {
    START.get_or_init(Instant::now).elapsed().as_secs()
}

#[derive(Serialize, ToSchema)]
pub struct Health {
    pub status: &'static str,
    pub name: &'static str,
    pub api_version: &'static str,
}

#[utoipa::path(get, path = "/health", responses((status = 200, body = Health)))]
pub async fn health(State(_state): State<AppState>) -> Json<Health> {
    Json(Health {
        status: "ok",
        name: "ferocast",
        api_version: API_VERSION,
    })
}

#[derive(Serialize, ToSchema)]
pub struct Ready {
    pub status: &'static str,
    pub restoring: bool,
    pub database: &'static str,
}

#[utoipa::path(
    get,
    path = "/ready",
    responses(
        (status = 200, body = Ready),
        (status = 503, description = "Database is unavailable")
    )
)]
pub async fn ready(State(state): State<AppState>) -> (StatusCode, Json<Ready>) {
    // Keep the probe bounded: a busy or locked database must not make the
    // readiness endpoint hang forever.
    let database_ok = matches!(
        tokio::time::timeout(Duration::from_secs(2), state.storage.ping()).await,
        Ok(Ok(()))
    );
    let status = if database_ok {
        StatusCode::OK
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    };
    (
        status,
        Json(Ready {
            status: if database_ok { "ready" } else { "not ready" },
            restoring: is_restoring(),
            database: if database_ok { "ok" } else { "unavailable" },
        }),
    )
}

#[utoipa::path(get, path = "/echo", responses((status = 200)))]
pub async fn echo() -> Json<serde_json::Value> {
    Json(serde_json::json!({
        "name": "ferocast",
        "version": env!("CARGO_PKG_VERSION"),
        "api_version": API_VERSION,
        "uptime": uptime_secs()
    }))
}
