//! Transport settings. The environment seeds them; Admin edits the stored copy.

use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use tokio::sync::Semaphore;

use super::ConfigError;
use super::startup::{deadline_fits, http_url, nonzero, parsed, ranged, value};

const MAX_READ_BUFFER: usize = 16 * 1024 * 1024;
const MIN_MTU: usize = 50;
const MAX_MTU: usize = 65507;

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE", deny_unknown_fields)]
pub struct TransportSettings {
    pub enable_web_socket: bool,
    pub ws_port: u16,
    pub ws_max_connections: usize,
    pub ws_ping_interval_sec: u64,
    pub ws_idle_timeout_sec: u64,
    pub ws_allowed_origins: String,
    pub public_ws_secure: bool,
    pub ws_read_buffer_bytes: usize,
    pub enable_tcp: bool,
    pub tcp_port: u16,
    pub tcp_max_connections: usize,
    pub tcp_ping_interval_sec: u64,
    pub tcp_idle_timeout_sec: u64,
    pub tcp_nodelay: bool,
    pub enable_kcp: bool,
    pub kcp_port: u16,
    pub kcp_max_connections: usize,
    pub kcp_ping_interval_sec: u64,
    pub kcp_idle_timeout_sec: u64,
    pub kcp_mtu: usize,
    pub kcp_window: u16,
    pub kcp_nodelay: bool,
    pub kcp_interval_ms: i32,
    pub kcp_fast_resend: i32,
    pub kcp_congestion_control: bool,
    pub kcp_max_unsent: usize,
    pub kcp_max_backlog: usize,
    pub kcp_backlog_min_bytes: usize,
    pub kcp_linger_ms: u32,
    pub kcp_datagram_queue_size: usize,
}

/// Connection budget and keepalive timers, set separately for every transport.
#[derive(Clone, Copy)]
pub struct ConnectionLimits {
    pub max_connections: usize,
    pub ping_interval: Duration,
    pub idle_timeout: Duration,
}

pub struct WebSocketSettings {
    pub listen_addr: SocketAddr,
    pub connection: ConnectionLimits,
    pub allowed_origins: AllowedOrigins,
    pub public_secure: bool,
    pub read_buffer_bytes: usize,
}

#[derive(Clone, Copy)]
pub struct TcpSettings {
    pub listen_addr: SocketAddr,
    pub connection: ConnectionLimits,
    pub nodelay: bool,
}

#[derive(Clone, Copy)]
pub struct KcpSettings {
    /// UDP address.
    pub listen_addr: SocketAddr,
    pub connection: ConnectionLimits,
    pub mtu: usize,
    pub window: u16,
    pub nodelay: bool,
    pub interval_ms: i32,
    pub fast_resend: i32,
    pub congestion_control: bool,
    /// Unacknowledged segments after which the Relay stops accepting new output.
    pub max_unsent: usize,
    /// Received messages a session may fall behind by before it is dropped.
    pub max_backlog: usize,
    /// Byte allowance for that backlog; four maximum packets if that is larger.
    pub backlog_min_bytes: usize,
    /// How long a finished session keeps retransmitting its last messages.
    pub linger: Duration,
    pub datagram_queue_size: usize,
}

impl KcpSettings {
    /// KCP accepts at most 127 fragments per message.
    pub fn max_message_size(&self) -> usize {
        127 * (self.mtu - ::kcp::KCP_OVERHEAD)
    }
}

pub enum AllowedOrigins {
    Any,
    List(Vec<String>),
}

impl Default for TransportSettings {
    fn default() -> Self {
        Self {
            enable_web_socket: true,
            ws_port: 7780,
            ws_max_connections: 5000,
            ws_ping_interval_sec: 15,
            ws_idle_timeout_sec: 45,
            ws_allowed_origins: "*".into(),
            public_ws_secure: false,
            ws_read_buffer_bytes: 4096,
            enable_tcp: false,
            tcp_port: 7777,
            tcp_max_connections: 5000,
            tcp_ping_interval_sec: 15,
            tcp_idle_timeout_sec: 45,
            tcp_nodelay: true,
            enable_kcp: false,
            kcp_port: 7779,
            // Lower than the others: UDP sources can be forged.
            kcp_max_connections: 2500,
            kcp_ping_interval_sec: 15,
            kcp_idle_timeout_sec: 45,
            kcp_mtu: 1400,
            kcp_window: 128,
            kcp_nodelay: true,
            kcp_interval_ms: 10,
            kcp_fast_resend: 2,
            kcp_congestion_control: false,
            kcp_max_unsent: 256,
            kcp_max_backlog: 512,
            kcp_backlog_min_bytes: 256 * 1024,
            kcp_linger_ms: 1000,
            kcp_datagram_queue_size: 256,
        }
    }
}

impl TransportSettings {
    /// A broken value only stops startup when its transport is enabled.
    pub(super) fn from_env() -> Result<Self, ConfigError> {
        let mut settings = Self {
            enable_web_socket: parsed("ENABLE_WEB_SOCKET", true)?,
            enable_tcp: parsed("ENABLE_TCP", false)?,
            enable_kcp: parsed("ENABLE_KCP", false)?,
            ..Self::default()
        };
        let mut seeded = settings.clone();
        match seeded.read_web_socket() {
            Ok(()) => settings = seeded,
            Err(error) if settings.enable_web_socket => return Err(error),
            Err(_) => {}
        }
        let mut seeded = settings.clone();
        match seeded.read_tcp() {
            Ok(()) => settings = seeded,
            Err(error) if settings.enable_tcp => return Err(error),
            Err(_) => {}
        }
        let mut seeded = settings.clone();
        match seeded.read_kcp() {
            Ok(()) => settings = seeded,
            Err(error) if settings.enable_kcp => return Err(error),
            Err(_) => {}
        }
        Ok(settings)
    }

    fn read_web_socket(&mut self) -> Result<(), ConfigError> {
        self.ws_port = nonzero("WS_PORT", self.ws_port)?;
        self.ws_max_connections = ranged(
            "WS_MAX_CONNECTIONS",
            self.ws_max_connections,
            1,
            Semaphore::MAX_PERMITS,
        )?;
        self.ws_ping_interval_sec = seconds("WS_PING_INTERVAL_SEC", self.ws_ping_interval_sec)?;
        self.ws_idle_timeout_sec = seconds("WS_IDLE_TIMEOUT_SEC", self.ws_idle_timeout_sec)?;
        if let Some(origins) = value("WS_ALLOWED_ORIGINS")? {
            parse_origins(&origins).ok_or(ConfigError::Invalid("WS_ALLOWED_ORIGINS"))?;
            self.ws_allowed_origins = origins;
        }
        self.public_ws_secure = parsed("PUBLIC_WS_SECURE", self.public_ws_secure)?;
        // Allocated per connection, so an absurd value would abort the process.
        self.ws_read_buffer_bytes = ranged(
            "WS_READ_BUFFER_BYTES",
            self.ws_read_buffer_bytes,
            1,
            MAX_READ_BUFFER,
        )?;
        Ok(())
    }

    fn read_tcp(&mut self) -> Result<(), ConfigError> {
        self.tcp_port = nonzero("TCP_PORT", self.tcp_port)?;
        self.tcp_max_connections = ranged(
            "TCP_MAX_CONNECTIONS",
            self.tcp_max_connections,
            1,
            Semaphore::MAX_PERMITS,
        )?;
        self.tcp_ping_interval_sec = seconds("TCP_PING_INTERVAL_SEC", self.tcp_ping_interval_sec)?;
        self.tcp_idle_timeout_sec = seconds("TCP_IDLE_TIMEOUT_SEC", self.tcp_idle_timeout_sec)?;
        self.tcp_nodelay = parsed("TCP_NODELAY", self.tcp_nodelay)?;
        Ok(())
    }

    fn read_kcp(&mut self) -> Result<(), ConfigError> {
        self.kcp_port = nonzero("KCP_PORT", self.kcp_port)?;
        self.kcp_max_connections = ranged(
            "KCP_MAX_CONNECTIONS",
            self.kcp_max_connections,
            1,
            Semaphore::MAX_PERMITS,
        )?;
        self.kcp_ping_interval_sec = seconds("KCP_PING_INTERVAL_SEC", self.kcp_ping_interval_sec)?;
        self.kcp_idle_timeout_sec = seconds("KCP_IDLE_TIMEOUT_SEC", self.kcp_idle_timeout_sec)?;
        // The bounds of MTU, window and interval are those of the KCP library and UDP.
        self.kcp_mtu = ranged("KCP_MTU", self.kcp_mtu, MIN_MTU, MAX_MTU)?;
        self.kcp_window = ranged("KCP_WINDOW", self.kcp_window, 128, u16::MAX)?;
        self.kcp_nodelay = parsed("KCP_NODELAY", self.kcp_nodelay)?;
        self.kcp_interval_ms = ranged("KCP_INTERVAL_MS", self.kcp_interval_ms, 10, 5000)?;
        self.kcp_fast_resend = ranged("KCP_FAST_RESEND", self.kcp_fast_resend, 0, i32::MAX)?;
        self.kcp_congestion_control =
            parsed("KCP_CONGESTION_CONTROL", self.kcp_congestion_control)?;
        self.kcp_max_unsent = nonzero("KCP_MAX_UNSENT", self.kcp_max_unsent)?;
        self.kcp_max_backlog = nonzero("KCP_MAX_BACKLOG", self.kcp_max_backlog)?;
        self.kcp_backlog_min_bytes = nonzero("KCP_BACKLOG_MIN_BYTES", self.kcp_backlog_min_bytes)?;
        self.kcp_linger_ms = parsed("KCP_LINGER_MS", self.kcp_linger_ms)?;
        self.kcp_datagram_queue_size = ranged(
            "KCP_DATAGRAM_QUEUE_SIZE",
            self.kcp_datagram_queue_size,
            1,
            Semaphore::MAX_PERMITS,
        )?;
        Ok(())
    }

    /// Returns the name of the first setting that cannot be used.
    pub fn validate(
        &self,
        max_packet_size: usize,
        http_port: u16,
        control_port: u16,
    ) -> Result<(), &'static str> {
        let connections = 1..=Semaphore::MAX_PERMITS;
        let timer = |value: u64| value != 0 && deadline_fits(value);
        let checks = [
            ("WS_PORT", self.ws_port != 0),
            ("TCP_PORT", self.tcp_port != 0),
            ("KCP_PORT", self.kcp_port != 0),
            (
                "WS_MAX_CONNECTIONS",
                connections.contains(&self.ws_max_connections),
            ),
            (
                "TCP_MAX_CONNECTIONS",
                connections.contains(&self.tcp_max_connections),
            ),
            (
                "KCP_MAX_CONNECTIONS",
                connections.contains(&self.kcp_max_connections),
            ),
            ("WS_PING_INTERVAL_SEC", timer(self.ws_ping_interval_sec)),
            ("WS_IDLE_TIMEOUT_SEC", timer(self.ws_idle_timeout_sec)),
            ("TCP_PING_INTERVAL_SEC", timer(self.tcp_ping_interval_sec)),
            ("TCP_IDLE_TIMEOUT_SEC", timer(self.tcp_idle_timeout_sec)),
            ("KCP_PING_INTERVAL_SEC", timer(self.kcp_ping_interval_sec)),
            ("KCP_IDLE_TIMEOUT_SEC", timer(self.kcp_idle_timeout_sec)),
            (
                "WS_ALLOWED_ORIGINS",
                parse_origins(&self.ws_allowed_origins).is_some(),
            ),
            (
                "WS_READ_BUFFER_BYTES",
                (1..=MAX_READ_BUFFER).contains(&self.ws_read_buffer_bytes),
            ),
            ("KCP_MTU", (MIN_MTU..=MAX_MTU).contains(&self.kcp_mtu)),
            ("KCP_WINDOW", self.kcp_window >= 128),
            (
                "KCP_INTERVAL_MS",
                (10..=5000).contains(&self.kcp_interval_ms),
            ),
            ("KCP_FAST_RESEND", self.kcp_fast_resend >= 0),
            ("KCP_MAX_UNSENT", self.kcp_max_unsent != 0),
            ("KCP_MAX_BACKLOG", self.kcp_max_backlog != 0),
            ("KCP_BACKLOG_MIN_BYTES", self.kcp_backlog_min_bytes != 0),
            (
                "KCP_DATAGRAM_QUEUE_SIZE",
                connections.contains(&self.kcp_datagram_queue_size),
            ),
        ];
        if let Some((name, _)) = checks.into_iter().find(|(_, valid)| !valid) {
            return Err(name);
        }
        if !self.enable_web_socket && !self.enable_tcp && !self.enable_kcp {
            return Err("ENABLE_WEB_SOCKET");
        }
        let taken = [http_port, control_port];
        if self.enable_web_socket && taken.contains(&self.ws_port) {
            return Err("WS_PORT");
        }
        if self.enable_tcp
            && (taken.contains(&self.tcp_port)
                || (self.enable_web_socket && self.tcp_port == self.ws_port))
        {
            return Err("TCP_PORT");
        }
        if self.enable_kcp && max_packet_size > 127 * (self.kcp_mtu - ::kcp::KCP_OVERHEAD) {
            return Err("MAX_PACKET_SIZE_BYTES");
        }
        Ok(())
    }

    /// Applies a partial update keyed by the environment names.
    pub fn patched(&self, patch: &Map<String, Value>) -> Option<Self> {
        let Ok(Value::Object(mut fields)) = serde_json::to_value(self) else {
            return None;
        };
        fields.extend(patch.clone());
        serde_json::from_value(Value::Object(fields)).ok()
    }

    pub fn web_socket(&self, bind_ip: IpAddr) -> WebSocketSettings {
        WebSocketSettings {
            listen_addr: SocketAddr::new(bind_ip, self.ws_port),
            connection: limits(
                self.ws_max_connections,
                self.ws_ping_interval_sec,
                self.ws_idle_timeout_sec,
            ),
            // Validated before it is stored; an empty list admits no browser.
            allowed_origins: parse_origins(&self.ws_allowed_origins)
                .unwrap_or(AllowedOrigins::List(Vec::new())),
            public_secure: self.public_ws_secure,
            read_buffer_bytes: self.ws_read_buffer_bytes,
        }
    }

    pub fn tcp(&self, bind_ip: IpAddr) -> TcpSettings {
        TcpSettings {
            listen_addr: SocketAddr::new(bind_ip, self.tcp_port),
            connection: limits(
                self.tcp_max_connections,
                self.tcp_ping_interval_sec,
                self.tcp_idle_timeout_sec,
            ),
            nodelay: self.tcp_nodelay,
        }
    }

    pub fn kcp(&self, bind_ip: IpAddr) -> KcpSettings {
        KcpSettings {
            listen_addr: SocketAddr::new(bind_ip, self.kcp_port),
            connection: limits(
                self.kcp_max_connections,
                self.kcp_ping_interval_sec,
                self.kcp_idle_timeout_sec,
            ),
            mtu: self.kcp_mtu,
            window: self.kcp_window,
            nodelay: self.kcp_nodelay,
            interval_ms: self.kcp_interval_ms,
            fast_resend: self.kcp_fast_resend,
            congestion_control: self.kcp_congestion_control,
            max_unsent: self.kcp_max_unsent,
            max_backlog: self.kcp_max_backlog,
            backlog_min_bytes: self.kcp_backlog_min_bytes,
            linger: Duration::from_millis(u64::from(self.kcp_linger_ms)),
            datagram_queue_size: self.kcp_datagram_queue_size,
        }
    }
}

fn limits(max_connections: usize, ping_sec: u64, idle_sec: u64) -> ConnectionLimits {
    ConnectionLimits {
        max_connections,
        ping_interval: Duration::from_secs(ping_sec),
        idle_timeout: Duration::from_secs(idle_sec),
    }
}

fn seconds(name: &'static str, default: u64) -> Result<u64, ConfigError> {
    let seconds = nonzero(name, default)?;
    if !deadline_fits(seconds) {
        return Err(ConfigError::Invalid(name));
    }
    Ok(seconds)
}

/// `*`, or a comma-separated list of origins.
fn parse_origins(origins: &str) -> Option<AllowedOrigins> {
    if origins.trim() == "*" {
        return Some(AllowedOrigins::Any);
    }
    origins
        .split(',')
        .map(|origin| {
            let url = http_url("WS_ALLOWED_ORIGINS", origin.trim()).ok()?;
            (url.path() == "/").then(|| url.origin().ascii_serialization())
        })
        .collect::<Option<_>>()
        .map(AllowedOrigins::List)
}
