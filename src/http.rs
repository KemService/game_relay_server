//! HTTP endpoints for game clients.

mod control;
mod direct;
mod lifecycle;
mod upgrade;

pub use lifecycle::Relay;

use std::sync::{Arc, Mutex};

use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde::Serialize;
use tokio::{sync::Semaphore, time::Instant};

use crate::config::Config;
use crate::protocol::{ApiResult, ErrorCode, SUBPROTOCOL};
use crate::room::RoomManager;
use crate::transport::SessionLimits;

use direct::{CreateWindow, create_direct};
use upgrade::websocket;

const WS_PATH: &str = "/ws";

struct PublicState {
    startup: crate::config::StartupConfig,
    store: Mutex<crate::config::ConfigStore>,
    lifecycle: Mutex<lifecycle::Lifecycle>,
    sessions: tokio::sync::watch::Sender<()>,
    admin_client: Option<reqwest::Client>,
    registered: std::sync::atomic::AtomicBool,
    connections: Arc<Semaphore>,
    session: SessionLimits,
    rooms: RoomManager,
    creates: Mutex<CreateWindow>,
}

/// Returns the name of an invalid capacity before it can reach Tokio.
pub fn routers(config: Config) -> Result<(Router, Option<Router>), &'static str> {
    Relay::new(config).map(|relay| relay.routers())
}

impl Relay {
    pub fn new(config: Config) -> Result<Self, &'static str> {
        let startup = &config.startup;
        if !(1..=Semaphore::MAX_PERMITS).contains(&startup.max_connections) {
            return Err("MAX_CONNECTIONS");
        }
        if !(1..=Semaphore::MAX_PERMITS).contains(&startup.peer_outbound_queue_size) {
            return Err("PEER_OUTBOUND_QUEUE_SIZE");
        }
        let connections = Arc::new(Semaphore::new(startup.max_connections));
        let rooms = RoomManager::new(startup).map_err(|_| "ROOM_INBOX_SIZE")?;
        let session = SessionLimits {
            max_packet_size: startup.max_packet_size_bytes,
            outbound_capacity: startup.peer_outbound_queue_size,
            auth_timeout: startup.auth_timeout,
            idle_timeout: startup.ws_idle_timeout,
            ping_interval: startup.ws_ping_interval,
            packets_per_sec: startup.max_packets_per_sec,
            rate_limit_kick_after: startup.rate_limit_kick_after,
            max_protocol_violations: startup.max_protocol_violations,
        };
        let admin_client = startup
            .matchmaking
            .as_ref()
            .map(|_| crate::matchmaking::client())
            .transpose()
            .map_err(|_| "MM_REGISTER_URL")?;
        rooms.set_draining(config.store.admission().0);
        Ok(Self(Arc::new(PublicState {
            startup: config.startup,
            store: Mutex::new(config.store),
            lifecycle: Mutex::default(),
            sessions: tokio::sync::watch::channel(()).0,
            admin_client,
            registered: std::sync::atomic::AtomicBool::new(false),
            connections,
            session,
            rooms,
            creates: Mutex::new(CreateWindow {
                started: Instant::now(),
                requests: 0,
            }),
        })))
    }

    pub fn routers(&self) -> (Router, Option<Router>) {
        let state = Arc::clone(&self.0);
        let control = state
            .startup
            .matchmaking
            .is_some()
            .then(|| control::router(Arc::clone(&state)));
        let public = Router::new()
            .route("/healthz", get(health))
            .route("/api/protocols", get(protocols))
            .route(
                "/api/rooms/direct",
                post(create_direct).layer(DefaultBodyLimit::max(4096)),
            )
            .route(WS_PATH, get(websocket))
            .fallback(|| async { error(StatusCode::NOT_FOUND, ErrorCode::InvalidRequest) })
            .method_not_allowed_fallback(|| async {
                error(StatusCode::METHOD_NOT_ALLOWED, ErrorCode::InvalidRequest)
            })
            .with_state(state);
        (public, control)
    }
}

async fn health() -> Json<ApiResult<Health>> {
    Json(ApiResult::success(Some(Health { status: "ok" })))
}

async fn protocols(State(state): State<Arc<PublicState>>) -> Json<ApiResult<Discovery>> {
    let startup = &state.startup;
    Json(ApiResult::success(Some(Discovery {
        direct_rooms_enabled: state.admin().direct_rooms_enabled,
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

impl PublicState {
    fn store(&self) -> std::sync::MutexGuard<'_, crate::config::ConfigStore> {
        self.store.lock().unwrap_or_else(|error| error.into_inner())
    }

    fn admin(&self) -> crate::config::AdminConfig {
        self.store().admin()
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
