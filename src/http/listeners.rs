//! Game listeners: what is bound, what accepts, and which settings are in effect.
//!
//! Switching a transport on or off takes effect at once. Every other setting
//! is read from [`Running`], which only a boot or a lifecycle Reset replaces.

use std::{
    net::{IpAddr, SocketAddr},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use axum::{Router, http::StatusCode, routing::get};
use serde_json::{Map, Value};
use tokio::{
    net::{TcpListener, UdpSocket},
    sync::Semaphore,
    task::JoinHandle,
};

use crate::{
    config::{KcpSettings, TcpSettings, TransportSettings, WebSocketSettings},
    logging::{Level, Logger},
    protocol::ErrorCode,
    room::RoomError,
};

use super::{PublicState, Relay, error, kcp, lifecycle::Operation, tcp, upgrade::websocket};

pub(super) const WS_PATH: &str = "/ws";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    WebSocket,
    Tcp,
    Kcp,
}

impl Kind {
    pub(super) const ALL: [Self; 3] = [Self::WebSocket, Self::Tcp, Self::Kcp];

    fn enabled_in(self, settings: &TransportSettings) -> bool {
        match self {
            Self::WebSocket => settings.enable_web_socket,
            Self::Tcp => settings.enable_tcp,
            Self::Kcp => settings.enable_kcp,
        }
    }

    fn port_in(self, settings: &TransportSettings) -> u16 {
        match self {
            Self::WebSocket => settings.ws_port,
            Self::Tcp => settings.tcp_port,
            Self::Kcp => settings.kcp_port,
        }
    }

    fn bind_failure(self) -> &'static str {
        match self {
            Self::WebSocket => "Could not bind WS_PORT.",
            Self::Tcp => "Could not bind TCP_PORT.",
            Self::Kcp => "Could not bind KCP_PORT.",
        }
    }
}

/// The settings in effect, with the connection slots sized from them.
pub(super) struct Running {
    pub(super) settings: TransportSettings,
    pub(super) websocket: WebSocketSettings,
    pub(super) tcp: TcpSettings,
    pub(super) kcp: KcpSettings,
    slots: [Arc<Semaphore>; 3],
}

impl Running {
    pub(super) fn new(settings: TransportSettings, bind_ip: IpAddr) -> Self {
        let websocket = settings.web_socket(bind_ip);
        let tcp = settings.tcp(bind_ip);
        let kcp = settings.kcp(bind_ip);
        let slots = [
            websocket.connection.max_connections,
            tcp.connection.max_connections,
            kcp.connection.max_connections,
        ]
        .map(|max| Arc::new(Semaphore::new(max)));
        Self {
            settings,
            websocket,
            tcp,
            kcp,
            slots,
        }
    }

    pub(super) fn slots(&self, kind: Kind) -> &Arc<Semaphore> {
        &self.slots[kind as usize]
    }

    pub(super) fn max_connections(&self, kind: Kind) -> usize {
        match kind {
            Kind::WebSocket => self.websocket.connection.max_connections,
            Kind::Tcp => self.tcp.connection.max_connections,
            Kind::Kcp => self.kcp.connection.max_connections,
        }
    }

    fn address(&self, kind: Kind) -> SocketAddr {
        match kind {
            Kind::WebSocket => self.websocket.listen_addr,
            Kind::Tcp => self.tcp.listen_addr,
            Kind::Kcp => self.kcp.listen_addr,
        }
    }
}

#[derive(Default)]
pub(super) struct Switch {
    enabled: AtomicBool,
    listening: AtomicBool,
}

impl Switch {
    pub(super) fn new(enabled: bool) -> Self {
        Self {
            enabled: AtomicBool::new(enabled),
            listening: AtomicBool::new(false),
        }
    }
}

enum Socket {
    Tcp(TcpListener),
    Udp(UdpSocket),
}

struct Accept {
    port: u16,
    task: JoinHandle<()>,
}

#[derive(Default)]
pub(super) struct Listeners {
    websocket: Option<Accept>,
    tcp: Option<Accept>,
    kcp: Option<kcp::Handle>,
    /// KCP sockets kept open only for the sessions they already carry.
    draining: Vec<kcp::Handle>,
    /// Slots of settings replaced by a Reset, until their sessions have ended.
    retired: Vec<(Arc<Semaphore>, usize)>,
}

impl Listeners {
    fn serves(&self, kind: Kind, port: u16) -> bool {
        match kind {
            Kind::WebSocket => self.websocket.as_ref().is_some_and(|it| it.port == port),
            Kind::Tcp => self.tcp.as_ref().is_some_and(|it| it.port == port),
            Kind::Kcp => self
                .kcp
                .iter()
                .chain(&self.draining)
                .any(|it| it.port == port && it.is_open()),
        }
    }

    fn port(&self, kind: Kind) -> Option<u16> {
        match kind {
            Kind::WebSocket => self.websocket.as_ref().map(|it| it.port),
            Kind::Tcp => self.tcp.as_ref().map(|it| it.port),
            Kind::Kcp => self.kcp.as_ref().map(|it| it.port),
        }
    }
}

#[derive(Debug)]
pub(super) enum ApplyError {
    /// Names the setting that was refused.
    Invalid(&'static str),
    Port(&'static str),
    Room(RoomError),
    Store,
}

async fn bind(kind: Kind, address: SocketAddr) -> Result<Socket, ApplyError> {
    match kind {
        Kind::Kcp => UdpSocket::bind(address).await.map(Socket::Udp),
        Kind::WebSocket | Kind::Tcp => TcpListener::bind(address).await.map(Socket::Tcp),
    }
    .map_err(|_| ApplyError::Port(kind.bind_failure()))
}

impl PublicState {
    pub(super) fn running(&self) -> Arc<Running> {
        Arc::clone(
            &self
                .running
                .read()
                .unwrap_or_else(|error| error.into_inner()),
        )
    }

    pub(super) fn enabled(&self, kind: Kind) -> bool {
        self.switches[kind as usize].enabled.load(Ordering::Acquire)
    }

    pub(super) fn listening(&self, kind: Kind) -> bool {
        self.switches[kind as usize]
            .listening
            .load(Ordering::Acquire)
    }

    pub(super) fn paused(&self) -> bool {
        self.paused.load(Ordering::Acquire)
    }

    pub(super) fn set_paused(&self, paused: bool) {
        self.paused.store(paused, Ordering::Release);
    }

    /// Whether a new connection of this kind may start a session.
    pub(super) fn accepting(&self, kind: Kind) -> bool {
        self.enabled(kind) && !self.paused()
    }

    /// Sessions currently holding a slot.
    pub(super) fn connections(&self, kind: Kind) -> usize {
        let running = self.running();
        running
            .max_connections(kind)
            .saturating_sub(running.slots(kind).available_permits())
    }

    /// Every slot set that may still have sessions, for shutdown to wait on.
    pub(super) async fn all_slots(&self) -> Vec<(Arc<Semaphore>, usize)> {
        let running = self.running();
        let mut slots = self.listeners.lock().await.retired.clone();
        slots.extend(Kind::ALL.map(|kind| {
            (
                Arc::clone(running.slots(kind)),
                running.max_connections(kind),
            )
        }));
        slots
    }

    /// Saves a partial update. Switches apply now, the rest on the next Reset.
    pub(super) async fn update_transports(
        self: &Arc<Self>,
        patch: &Map<String, Value>,
    ) -> Result<(), ApplyError> {
        let mut listeners = self.listeners.lock().await;
        let saved = self.store.transports().ok_or(ApplyError::Store)?;
        let next = saved
            .patched(patch)
            .ok_or(ApplyError::Invalid("transport settings"))?;
        self.validate_transports(&next)?;
        let running = self.running();
        // A transport switched on now runs with the settings already in effect.
        if next.enable_kcp && self.startup.max_packet_size_bytes > running.kcp.max_message_size() {
            return Err(ApplyError::Invalid("MAX_PACKET_SIZE_BYTES"));
        }
        let mut sockets = [None, None, None];
        for kind in Kind::ALL {
            let address = running.address(kind);
            if kind.enabled_in(&next) && !listeners.serves(kind, address.port()) {
                sockets[kind as usize] = Some(bind(kind, address).await?);
            }
        }
        // Refuse a port that could not be bound after the Reset either.
        for kind in Kind::ALL {
            let port = kind.port_in(&next);
            if port != kind.port_in(&saved) && port != running.address(kind).port() {
                bind(kind, SocketAddr::new(self.startup.bind_ip, port)).await?;
            }
        }
        self.store
            .save_transports(next.clone())
            .await
            .map_err(|_| ApplyError::Store)?;
        for (kind, socket) in Kind::ALL.into_iter().zip(sockets) {
            let enabled = kind.enabled_in(&next);
            self.switches[kind as usize]
                .enabled
                .store(enabled, Ordering::Release);
            if enabled {
                self.open(&mut listeners, kind, running.address(kind), socket)
                    .await;
            } else {
                self.close(&mut listeners, kind).await;
            }
        }
        Ok(())
    }

    /// Lifecycle Reset: ends every session, then applies the saved settings.
    pub(super) async fn reset(self: &Arc<Self>) -> Result<(), ApplyError> {
        let mut listeners = self.listeners.lock().await;
        let saved = self.store.transports().ok_or(ApplyError::Store)?;
        self.validate_transports(&saved)?;
        let next = Arc::new(Running::new(saved.clone(), self.startup.bind_ip));
        let mut sockets = [None, None, None];
        for kind in Kind::ALL {
            let address = next.address(kind);
            if kind.enabled_in(&saved) && !listeners.serves(kind, address.port()) {
                sockets[kind as usize] = Some(bind(kind, address).await?);
            }
        }
        self.transition(Operation::Reset)
            .map_err(ApplyError::Room)?;
        let old = std::mem::replace(
            &mut *self
                .running
                .write()
                .unwrap_or_else(|error| error.into_inner()),
            Arc::clone(&next),
        );
        listeners
            .retired
            .retain(|(slots, max)| slots.available_permits() < *max);
        listeners
            .retired
            .extend(Kind::ALL.map(|kind| (Arc::clone(old.slots(kind)), old.max_connections(kind))));
        for (kind, socket) in Kind::ALL.into_iter().zip(sockets) {
            let address = next.address(kind);
            if !kind.enabled_in(&saved) || listeners.port(kind) != Some(address.port()) {
                self.close(&mut listeners, kind).await;
            }
            if kind.enabled_in(&saved) {
                self.open(&mut listeners, kind, address, socket).await;
            }
        }
        self.set_paused(false);
        Ok(())
    }

    fn validate_transports(&self, settings: &TransportSettings) -> Result<(), ApplyError> {
        settings
            .validate(
                self.startup.max_packet_size_bytes,
                self.startup.public_listen_addr.port(),
                self.startup.control_listen_addr.port(),
            )
            .map_err(ApplyError::Invalid)
    }

    /// Starts accepting on `address`, unless something already does.
    async fn open(
        self: &Arc<Self>,
        listeners: &mut Listeners,
        kind: Kind,
        address: SocketAddr,
        socket: Option<Socket>,
    ) {
        if listeners.port(kind) == Some(address.port()) {
            return;
        }
        if kind == Kind::Kcp {
            listeners.draining.retain(kcp::Handle::is_open);
            if let Some(index) = listeners
                .draining
                .iter()
                .position(|it| it.port == address.port())
            {
                let endpoint = listeners.draining.swap_remove(index);
                if endpoint.resume() {
                    listeners.kcp = Some(endpoint);
                    self.mark_listening(kind, true);
                    return;
                }
                endpoint.closed().await;
            }
        }
        let socket = match socket {
            Some(socket) => Ok(socket),
            None => bind(kind, address).await,
        };
        match (kind, socket) {
            (Kind::WebSocket, Ok(Socket::Tcp(listener))) => {
                let router = Router::new()
                    .route(WS_PATH, get(websocket))
                    .fallback(|| async { error(StatusCode::NOT_FOUND, ErrorCode::InvalidRequest) })
                    .with_state(Arc::clone(self));
                listeners.websocket = Some(Accept {
                    port: address.port(),
                    task: tokio::spawn(async move {
                        let _ = axum::serve(listener, router).await;
                    }),
                });
            }
            (Kind::Tcp, Ok(Socket::Tcp(listener))) => {
                listeners.tcp = Some(Accept {
                    port: address.port(),
                    task: tokio::spawn(tcp::serve(Arc::clone(self), listener)),
                });
            }
            (Kind::Kcp, Ok(Socket::Udp(socket))) => {
                listeners.kcp = Some(kcp::serve(Arc::clone(self), socket, address.port()));
            }
            _ => {
                Logger::new(self.startup.log_level).log(Level::Error, kind.bind_failure());
                return;
            }
        }
        self.mark_listening(kind, true);
    }

    /// Stops new connections. Sessions already open carry on.
    async fn close(&self, listeners: &mut Listeners, kind: Kind) {
        let accept = match kind {
            Kind::WebSocket => listeners.websocket.take(),
            Kind::Tcp => listeners.tcp.take(),
            Kind::Kcp => {
                if let Some(endpoint) = listeners.kcp.take() {
                    endpoint.drain();
                    listeners.draining.push(endpoint);
                }
                None
            }
        };
        if let Some(accept) = accept {
            // Waiting frees the port before anything tries to bind it again.
            accept.task.abort();
            let _ = accept.task.await;
        }
        self.mark_listening(kind, false);
    }

    fn mark_listening(&self, kind: Kind, listening: bool) {
        self.switches[kind as usize]
            .listening
            .store(listening, Ordering::Release);
    }
}

impl Relay {
    /// Binds every enabled transport. A port that cannot be bound is logged and
    /// left closed, so that it can still be corrected from Admin.
    pub async fn start_listeners(&self) {
        let state = &self.0;
        let running = state.running();
        let mut listeners = state.listeners.lock().await;
        for kind in Kind::ALL {
            if state.enabled(kind) {
                state
                    .open(&mut listeners, kind, running.address(kind), None)
                    .await;
            }
        }
    }
}
