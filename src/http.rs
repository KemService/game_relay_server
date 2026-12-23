//! HTTP endpoints for game clients.

use std::sync::Arc;

use axum::extract::{State, WebSocketUpgrade, ws::rejection::WebSocketUpgradeRejection};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::{Json, Router, routing::get};
use serde::Serialize;
use tokio::sync::Semaphore;

use crate::config::{AllowedOrigins, Config};
use crate::protocol::{ApiResult, ErrorCode, SUBPROTOCOL};
use crate::transport::{SessionLimits, WebSocketTransport, run_peer};

const WS_PATH: &str = "/ws";

struct PublicState {
    config: Config,
    connections: Arc<Semaphore>,
    session: SessionLimits,
}

/// Returns the name of an invalid capacity before it can reach Tokio.
pub fn public_router(config: Config) -> Result<Router, &'static str> {
    let startup = &config.startup;
    if !(1..=Semaphore::MAX_PERMITS).contains(&startup.max_connections) {
        return Err("MAX_CONNECTIONS");
    }
    if !(1..=Semaphore::MAX_PERMITS).contains(&startup.peer_outbound_queue_size) {
        return Err("PEER_OUTBOUND_QUEUE_SIZE");
    }
    let connections = Arc::new(Semaphore::new(startup.max_connections));
    let session = SessionLimits {
        max_packet_size: startup.max_packet_size_bytes,
        outbound_capacity: startup.peer_outbound_queue_size,
        auth_timeout: startup.auth_timeout,
        idle_timeout: startup.ws_idle_timeout,
    };
    let state = Arc::new(PublicState {
        config,
        connections,
        session,
    });
    Ok(Router::new()
        .route("/healthz", get(health))
        .route("/api/protocols", get(protocols))
        .route(WS_PATH, get(websocket))
        .fallback(|| async { error(StatusCode::NOT_FOUND, ErrorCode::InvalidRequest) })
        .method_not_allowed_fallback(|| async {
            error(StatusCode::METHOD_NOT_ALLOWED, ErrorCode::InvalidRequest)
        })
        .with_state(state))
}

async fn health() -> Json<ApiResult<Health>> {
    Json(ApiResult::success(Some(Health { status: "ok" })))
}

async fn protocols(State(state): State<Arc<PublicState>>) -> Json<ApiResult<Discovery>> {
    let startup = &state.config.startup;
    Json(ApiResult::success(Some(Discovery {
        direct_rooms_enabled: state.config.store.admin().direct_rooms_enabled,
        matchmaking_enabled: startup.matchmaking.is_some(),
        max_packet_size_bytes: startup.max_packet_size_bytes,
        protocols: [Protocol {
            name: "ws",
            path: WS_PATH,
            port: startup.client_port,
            secure: startup.public_ws_secure,
            subprotocol: SUBPROTOCOL,
        }],
    })))
}

async fn websocket(
    State(state): State<Arc<PublicState>>,
    headers: HeaderMap,
    upgrade: Result<WebSocketUpgrade, WebSocketUpgradeRejection>,
) -> Response {
    let Ok(upgrade) = upgrade else {
        return error(StatusCode::BAD_REQUEST, ErrorCode::InvalidRequest);
    };
    let upgrade = upgrade.protocols([SUBPROTOCOL]);
    if upgrade.selected_protocol().is_none() {
        return error(StatusCode::BAD_REQUEST, ErrorCode::UnsupportedVersion);
    }
    if !origin_allowed(&headers, &state.config.startup.ws_allowed_origins) {
        return error(StatusCode::FORBIDDEN, ErrorCode::InvalidRequest);
    }
    let Ok(permit) = Arc::clone(&state.connections).try_acquire_owned() else {
        return error(
            StatusCode::SERVICE_UNAVAILABLE,
            ErrorCode::ServiceUnavailable,
        );
    };
    let limits = state.session;
    let max = limits.max_packet_size;
    upgrade
        .max_message_size(max)
        .max_frame_size(max)
        .read_buffer_size(4096)
        .write_buffer_size(0)
        .max_write_buffer_size(max.max(125).saturating_add(14))
        .on_upgrade(move |socket| async move {
            let _permit = permit;
            run_peer(WebSocketTransport(socket), limits).await;
        })
}

fn origin_allowed(headers: &HeaderMap, policy: &AllowedOrigins) -> bool {
    let mut origins = headers.get_all(header::ORIGIN).iter();
    let Some(origin) = origins.next() else {
        // Native SDKs may omit Origin.
        return true;
    };
    origins.next().is_none()
        && match policy {
            AllowedOrigins::Any => true,
            AllowedOrigins::List(allowed) => allowed.iter().any(|candidate| origin == candidate),
        }
}

fn error(status: StatusCode, code: ErrorCode) -> Response {
    (status, Json(ApiResult::error(code))).into_response()
}

#[derive(Serialize)]
struct Health {
    status: &'static str,
}

#[derive(Serialize)]
struct Discovery {
    direct_rooms_enabled: bool,
    matchmaking_enabled: bool,
    max_packet_size_bytes: usize,
    protocols: [Protocol; 1],
}

#[derive(Serialize)]
struct Protocol {
    name: &'static str,
    path: &'static str,
    port: u16,
    secure: bool,
    subprotocol: &'static str,
}
