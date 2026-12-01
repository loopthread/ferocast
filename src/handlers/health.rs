use axum::{Json, extract::State};
use serde::Serialize;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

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
}

#[utoipa::path(get, path = "/health", responses((status = 200, body = Health)))]
pub async fn health(State(_state): State<AppState>) -> Json<Health> {
    Json(Health {
        status: "ok",
        name: "ferocast",
    })
}

#[derive(Serialize, ToSchema)]
pub struct Ready {
    pub status: &'static str,
    pub restoring: bool,
}

#[utoipa::path(get, path = "/ready", responses((status = 200, body = Ready)))]
pub async fn ready(State(_state): State<AppState>) -> Json<Ready> {
    Json(Ready {
        status: "ready",
        restoring: is_restoring(),
    })
}

#[utoipa::path(get, path = "/echo", responses((status = 200)))]
pub async fn echo() -> Json<serde_json::Value> {
    Json(serde_json::json!({
        "name": "ferocast",
        "version": env!("CARGO_PKG_VERSION"),
        "uptime": uptime_secs()
    }))
}
