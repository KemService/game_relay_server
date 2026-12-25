//! HTTP endpoints for game clients.

mod admin;
mod control;
mod direct;
mod kcp;
mod lifecycle;
mod tcp;
mod upgrade;

pub use lifecycle::Relay;

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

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
    store: crate::config::ConfigStore,
    lifecycle: Mutex<lifecycle::Lifecycle>,
    sessions: tokio::sync::watch::Sender<()>,
    admin_client: reqwest::Client,
    registered: std::sync::atomic::AtomicBool,
    suppress_auto_register: AtomicBool,
    matchmaking: RwLock<crate::config::MatchmakingSettings>,
    connections: Arc<Semaphore>,
    session: SessionLimits,
    auth_timeout_sec: AtomicU64,
    admin_generation: Mutex<u64>,
    rooms: RoomManager,
    creates: Mutex<CreateWindow>,
    auth_limits: Mutex<HashMap<IpAddr, AuthWindow>>,
}

struct AuthWindow {
    started: Instant,
    requests: u16,
}

/// Returns the name of an invalid capacity before it can reach Tokio.
pub fn routers(config: Config) -> Result<(Router, Router), &'static str> {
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
        if startup.kcp_listen_addr.is_some()
            && startup.max_packet_size_bytes > crate::transport::KCP_MAX_MESSAGE_SIZE
        {
            return Err("MAX_PACKET_SIZE_BYTES");
        }
        let connections = Arc::new(Semaphore::new(startup.max_connections));
        let (admin_generation, admin) = config.store.admin_snapshot();
        let rooms = RoomManager::new(startup, admin).map_err(|_| "ROOM_INBOX_SIZE")?;
        let session = SessionLimits {
            max_packet_size: startup.max_packet_size_bytes,
            outbound_capacity: startup.peer_outbound_queue_size,
            auth_timeout: Duration::from_secs(admin.auth_timeout_sec),
            idle_timeout: startup.ws_idle_timeout,
            ping_interval: startup.ws_ping_interval,
            packets_per_sec: startup.max_packets_per_sec,
            rate_limit_kick_after: startup.rate_limit_kick_after,
            max_protocol_violations: startup.max_protocol_violations,
        };
        let admin_client = crate::matchmaking::client(startup.matchmaking_ca_cert.as_deref())?;
        let matchmaking = config.store.matchmaking_settings();
        rooms.set_draining(config.store.admission());
        Ok(Self(Arc::new(PublicState {
            startup: config.startup,
            store: config.store,
            lifecycle: Mutex::default(),
            sessions: tokio::sync::watch::channel(()).0,
            admin_client,
            registered: std::sync::atomic::AtomicBool::new(false),
            suppress_auto_register: AtomicBool::new(false),
            matchmaking: RwLock::new(matchmaking),
            connections,
            session,
            auth_timeout_sec: AtomicU64::new(admin.auth_timeout_sec),
            admin_generation: Mutex::new(admin_generation),
            rooms,
            creates: Mutex::new(CreateWindow {
                started: Instant::now(),
                requests: 0,
            }),
            auth_limits: Mutex::new(HashMap::new()),
        })))
    }

    pub fn routers(&self) -> (Router, Router) {
        let state = Arc::clone(&self.0);
        let control = control::router(Arc::clone(&state));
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
        matchmaking_enabled: state.store.matchmaking_status()
            == crate::config::MatchmakingStatus::Verified,
        max_packet_size_bytes: startup.max_packet_size_bytes,
        protocols: std::iter::once(Protocol {
            name: "ws",
            path: Some(WS_PATH),
            port: startup.client_port,
            secure: startup.public_ws_secure,
            subprotocol: SUBPROTOCOL,
        })
        .chain(startup.tcp_listen_addr.map(|address| Protocol {
            name: "tcp",
            path: None,
            port: address.port(),
            secure: false,
            subprotocol: SUBPROTOCOL,
        }))
        .chain(startup.kcp_listen_addr.map(|address| Protocol {
            name: "kcp",
            path: None,
            port: address.port(),
            secure: false,
            subprotocol: SUBPROTOCOL,
        }))
        .collect(),
    })))
}

impl PublicState {
    fn admin(&self) -> crate::config::AdminConfig {
        self.store.admin()
    }

    pub(crate) fn matchmaking_settings(&self) -> crate::config::MatchmakingSettings {
        self.matchmaking
            .read()
            .unwrap_or_else(|error| error.into_inner())
            .clone()
    }

    pub(crate) fn replace_matchmaking_settings(
        &self,
        settings: crate::config::MatchmakingSettings,
    ) {
        *self
            .matchmaking
            .write()
            .unwrap_or_else(|error| error.into_inner()) = settings;
    }

    pub(super) fn runtime_matchmaking_config(
        &self,
    ) -> Result<crate::config::MatchmakingConfig, crate::config::ConfigError> {
        crate::config::MatchmakingConfig::from_settings(
            &self.matchmaking_settings(),
            self.startup.matchmaking_ca_cert.clone(),
            self.startup.register_retry_max,
        )
    }

    fn auth_timeout(&self) -> Duration {
        Duration::from_secs(self.auth_timeout_sec.load(Ordering::Relaxed))
    }

    fn session_limits(&self) -> SessionLimits {
        SessionLimits {
            auth_timeout: self.auth_timeout(),
            ..self.session
        }
    }

    fn apply_admin_runtime(&self) {
        let mut published = self
            .admin_generation
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let (generation, admin) = self.store.admin_snapshot();
        if generation < *published {
            return;
        }
        *published = generation;
        self.rooms.apply_admin_limits(admin);
        self.auth_timeout_sec
            .store(admin.auth_timeout_sec, Ordering::Relaxed);
    }

    fn allow_auth(&self, ip: IpAddr) -> bool {
        const LIMIT: u16 = 30;
        const MAX_IPS: usize = 1024;
        let mut limits = self
            .auth_limits
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let now = Instant::now();
        limits.retain(|_, window| now.duration_since(window.started).as_secs() < 60);
        if !limits.contains_key(&ip) && limits.len() >= MAX_IPS {
            return false;
        }
        let window = limits.entry(ip).or_insert(AuthWindow {
            started: now,
            requests: 0,
        });
        if now.duration_since(window.started).as_secs() >= 60 {
            window.started = now;
            window.requests = 0;
        }
        if window.requests >= LIMIT {
            return false;
        }
        window.requests += 1;
        true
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
    protocols: Vec<Protocol>,
}

#[derive(Serialize)]
struct Protocol {
    name: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    path: Option<&'static str>,
    port: u16,
    secure: bool,
    subprotocol: &'static str,
}
