//! HTTP endpoints for game clients.

mod control;
mod lifecycle;

pub use lifecycle::Relay;
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use axum::extract::{
    DefaultBodyLimit, FromRequest, Request, State, WebSocketUpgrade,
    ws::rejection::WebSocketUpgradeRejection,
};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::{
    Json, Router,
    routing::{get, post},
};
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use tokio::sync::Semaphore;
use tokio::time::{Instant, timeout};

use crate::config::{AllowedOrigins, Config};
use crate::protocol::{ApiResult, ErrorCode, SUBPROTOCOL};
use crate::room::{RoomError, RoomManager};
use crate::transport::{SessionLimits, WebSocketTransport, run_peer};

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

struct CreateWindow {
    started: Instant,
    requests: u16,
}

impl CreateWindow {
    fn allow(&mut self, now: Instant) -> bool {
        const REQUESTS_PER_SECOND: u16 = 120;
        if now.duration_since(self.started) >= Duration::from_secs(1) {
            self.started = now;
            self.requests = 0;
        }
        if self.requests >= REQUESTS_PER_SECOND {
            return false;
        }
        self.requests += 1;
        true
    }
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

async fn create_direct(State(state): State<Arc<PublicState>>, request: Request) -> Response {
    if !state.rooms.is_running() {
        return error(
            StatusCode::SERVICE_UNAVAILABLE,
            ErrorCode::ServiceUnavailable,
        );
    }
    let admin = state.admin();
    if !admin.direct_rooms_enabled {
        return error(StatusCode::CONFLICT, ErrorCode::DirectRoomsDisabled);
    }
    let allowed = state
        .creates
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .allow(Instant::now());
    if !allowed {
        return error(StatusCode::TOO_MANY_REQUESTS, ErrorCode::RateLimited);
    }
    let Ok(Ok(Json(body))) = timeout(
        state.session.auth_timeout,
        Json::<Box<RawValue>>::from_request(request, &state),
    )
    .await
    else {
        return error(StatusCode::BAD_REQUEST, ErrorCode::InvalidRequest);
    };
    if !body.get().starts_with('{') {
        return error(StatusCode::BAD_REQUEST, ErrorCode::InvalidRequest);
    }
    let Ok(DirectRoomRequest { max_players }) = serde_json::from_str(body.get()) else {
        return error(StatusCode::BAD_REQUEST, ErrorCode::InvalidRequest);
    };
    if max_players > admin.room_max_players {
        return error(StatusCode::BAD_REQUEST, ErrorCode::InvalidRequest);
    }
    match state.rooms.create_direct(admin, max_players) {
        Ok(created) => (
            StatusCode::CREATED,
            [(header::CACHE_CONTROL, HeaderValue::from_static("no-store"))],
            Json(ApiResult::success(Some(created))),
        )
            .into_response(),
        Err(RoomError::ServerFull) => error(StatusCode::CONFLICT, ErrorCode::ServerFull),
        Err(RoomError::DirectRoomsDisabled) => {
            error(StatusCode::CONFLICT, ErrorCode::DirectRoomsDisabled)
        }
        Err(RoomError::InvalidAllocation) => {
            error(StatusCode::BAD_REQUEST, ErrorCode::InvalidRequest)
        }
        Err(_) => error(
            StatusCode::SERVICE_UNAVAILABLE,
            ErrorCode::ServiceUnavailable,
        ),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DirectRoomRequest {
    #[serde(default)]
    max_players: u16,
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

async fn websocket(
    State(state): State<Arc<PublicState>>,
    headers: HeaderMap,
    upgrade: Result<WebSocketUpgrade, WebSocketUpgradeRejection>,
) -> Response {
    let generation = {
        let lifecycle = state
            .lifecycle
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if lifecycle.shutting_down || !state.rooms.is_running() {
            return error(
                StatusCode::SERVICE_UNAVAILABLE,
                ErrorCode::ServiceUnavailable,
            );
        }
        state.sessions.subscribe()
    };
    let Ok(upgrade) = upgrade else {
        return error(StatusCode::BAD_REQUEST, ErrorCode::InvalidRequest);
    };
    let upgrade = upgrade.protocols([SUBPROTOCOL]);
    if upgrade.selected_protocol().is_none() {
        return error(StatusCode::BAD_REQUEST, ErrorCode::UnsupportedVersion);
    }
    if !origin_allowed(&headers, &state.startup.ws_allowed_origins) {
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
            run_peer(WebSocketTransport(socket), limits, &state.rooms, generation).await;
        })
}

impl PublicState {
    fn store(&self) -> std::sync::MutexGuard<'_, crate::config::ConfigStore> {
        self.store.lock().unwrap_or_else(|error| error.into_inner())
    }

    fn admin(&self) -> crate::config::AdminConfig {
        self.store().admin()
    }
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
