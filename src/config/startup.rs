use std::env;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::str::FromStr;
use std::time::{Duration, Instant};

use tokio::sync::Semaphore;
use url::{Host, Url};

use crate::logging::Level;

use super::ConfigError;

pub struct StartupConfig {
    pub log_level: Level,
    pub data_dir: PathBuf,
    pub shutdown_grace: Duration,
    pub public_listen_addr: SocketAddr,
    /// `None` when `ENABLE_WEB_SOCKET` is false.
    pub websocket: Option<WebSocketSettings>,
    /// `None` unless `ENABLE_TCP` is set.
    pub tcp: Option<TcpSettings>,
    /// `None` unless `ENABLE_KCP` is set.
    pub kcp: Option<KcpSettings>,
    pub control_listen_addr: SocketAddr,
    pub client_host: Option<String>,
    pub client_port: u16,
    pub matchmaking_ca_cert: Option<PathBuf>,
    pub register_retry_max: u32,
    pub master_join_timeout: Duration,
    pub master_disconnect_policy: MasterDisconnectPolicy,
    pub reconnect_grace: Duration,
    pub pre_master_queue_size: usize,
    pub max_packet_size_bytes: usize,
    pub max_packets_per_sec: u32,
    pub rate_limit_kick_after: u32,
    pub max_protocol_violations: u32,
    pub peer_outbound_queue_size: usize,
    pub room_inbox_size: usize,
}

/// Connection budget and keepalive timers, set separately for every transport.
#[derive(Clone, Copy)]
pub struct ConnectionLimits {
    pub max_connections: usize,
    pub ping_interval: Duration,
    pub idle_timeout: Duration,
}

pub struct WebSocketSettings {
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

pub enum MasterDisconnectPolicy {
    Migrate,
}

pub struct MatchmakingConfig {
    pub region: Option<String>,
    pub control_url: Url,
    pub servers_register_url: Url,
    pub servers_online_url: Url,
    pub servers_offline_url: Url,
    pub servers_deregister_url: Url,
    pub registration_key: String,
    pub ca_cert: Option<PathBuf>,
    pub register_retry_max: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MatchmakingSettings {
    pub auto_register: bool,
    pub region: Option<String>,
    pub control_url: Option<String>,
    pub servers_register_url: Option<String>,
    pub servers_online_url: Option<String>,
    pub servers_offline_url: Option<String>,
    pub servers_deregister_url: Option<String>,
    pub registration_key: Option<String>,
}

impl StartupConfig {
    pub(super) fn from_env() -> Result<Self, ConfigError> {
        let log_level = match value("LOG_LEVEL")?.as_deref().unwrap_or("info") {
            "debug" => Level::Debug,
            "info" => Level::Info,
            "warn" => Level::Warn,
            "error" => Level::Error,
            _ => return Err(ConfigError::Invalid("LOG_LEVEL")),
        };
        let data_dir = match value("DATA_DIR")? {
            None => PathBuf::from("./data"),
            Some(path) if !path.trim().is_empty() => PathBuf::from(path),
            Some(_) => return Err(ConfigError::Invalid("DATA_DIR")),
        };
        reject_removed()?;
        let bind_ip = bind_ip("BIND_ADDR", IpAddr::V4(Ipv4Addr::UNSPECIFIED))?;
        let http_port = nonzero("HTTP_PORT", 7778)?;
        // Only differs from the listen port behind a proxy or port mapping.
        let client_port = match optional("CLIENT_PORT")? {
            Some(_) => nonzero("CLIENT_PORT", http_port)?,
            None => http_port,
        };
        let client_host = optional("CLIENT_HOST")?;
        if client_host.as_deref().is_some_and(|host| {
            host.len() > 255 || (host.parse::<IpAddr>().is_err() && Host::parse(host).is_err())
        }) {
            return Err(ConfigError::Invalid("CLIENT_HOST"));
        }
        let matchmaking_ca_cert = optional("MM_CA_CERT_PATH")?.map(PathBuf::from);
        let register_retry_max = parsed("REGISTER_RETRY_MAX", 3)?;

        let max_packet_size_bytes = parsed("MAX_PACKET_SIZE_BYTES", 65536)?;
        if max_packet_size_bytes < 3 {
            return Err(ConfigError::Invalid("MAX_PACKET_SIZE_BYTES"));
        }
        let max_packets_per_sec = parsed::<u32>("MAX_PACKETS_PER_SEC", 120)?;
        if max_packets_per_sec == 0 || max_packets_per_sec.checked_mul(2).is_none() {
            return Err(ConfigError::Invalid("MAX_PACKETS_PER_SEC"));
        }
        let master_disconnect_policy = match value("MASTER_DISCONNECT_POLICY")?
            .as_deref()
            .unwrap_or("migrate")
        {
            "migrate" => MasterDisconnectPolicy::Migrate,
            _ => return Err(ConfigError::Invalid("MASTER_DISCONNECT_POLICY")),
        };

        let websocket = if parsed("ENABLE_WEB_SOCKET", true)? {
            Some(WebSocketSettings::from_env()?)
        } else {
            None
        };
        let tcp = if parsed("ENABLE_TCP", false)? {
            Some(TcpSettings::from_env(bind_ip)?)
        } else {
            None
        };
        let kcp = if parsed("ENABLE_KCP", false)? {
            Some(KcpSettings::from_env(bind_ip)?)
        } else {
            None
        };
        if websocket.is_none() && tcp.is_none() && kcp.is_none() {
            return Err(ConfigError::Invalid("ENABLE_WEB_SOCKET"));
        }

        Ok(Self {
            log_level,
            data_dir,
            shutdown_grace: timeout("SHUTDOWN_GRACE_SEC", 10)?,
            public_listen_addr: SocketAddr::new(bind_ip, http_port),
            websocket,
            tcp,
            kcp,
            control_listen_addr: SocketAddr::new(
                self::bind_ip("CONTROL_BIND_ADDR", bind_ip)?,
                nonzero("CONTROL_PORT", 9000)?,
            ),
            client_host,
            client_port,
            matchmaking_ca_cert,
            register_retry_max,
            master_join_timeout: timeout("MASTER_JOIN_TIMEOUT_SEC", 10)?,
            master_disconnect_policy,
            reconnect_grace: timeout("RECONNECT_GRACE_SEC", 15)?,
            pre_master_queue_size: nonzero("PRE_MASTER_QUEUE_SIZE", 128)?,
            max_packet_size_bytes,
            max_packets_per_sec,
            rate_limit_kick_after: nonzero("RATE_LIMIT_KICK_AFTER", 50)?,
            max_protocol_violations: nonzero("MAX_PROTOCOL_VIOLATIONS", 5)?,
            peer_outbound_queue_size: nonzero("PEER_OUTBOUND_QUEUE_SIZE", 256)?,
            room_inbox_size: nonzero("ROOM_INBOX_SIZE", 1024)?,
        })
    }
}

impl WebSocketSettings {
    fn from_env() -> Result<Self, ConfigError> {
        Ok(Self {
            connection: connection_limits(
                "WS_MAX_CONNECTIONS",
                5000,
                "WS_PING_INTERVAL_SEC",
                "WS_IDLE_TIMEOUT_SEC",
            )?,
            allowed_origins: allowed_origins()?,
            public_secure: parsed("PUBLIC_WS_SECURE", false)?,
            // Allocated per connection, so an absurd value would abort the process.
            read_buffer_bytes: ranged("WS_READ_BUFFER_BYTES", 4096, 1, 16 * 1024 * 1024)?,
        })
    }
}

impl TcpSettings {
    fn from_env(bind_ip: IpAddr) -> Result<Self, ConfigError> {
        Ok(Self {
            listen_addr: SocketAddr::new(bind_ip, nonzero("TCP_PORT", 7777)?),
            connection: connection_limits(
                "TCP_MAX_CONNECTIONS",
                5000,
                "TCP_PING_INTERVAL_SEC",
                "TCP_IDLE_TIMEOUT_SEC",
            )?,
            nodelay: parsed("TCP_NODELAY", true)?,
        })
    }
}

impl KcpSettings {
    fn from_env(bind_ip: IpAddr) -> Result<Self, ConfigError> {
        Ok(Self {
            listen_addr: SocketAddr::new(bind_ip, nonzero("KCP_PORT", 7779)?),
            // Lower than the others by default: UDP sources can be forged.
            connection: connection_limits(
                "KCP_MAX_CONNECTIONS",
                2500,
                "KCP_PING_INTERVAL_SEC",
                "KCP_IDLE_TIMEOUT_SEC",
            )?,
            // The bounds of MTU, window and interval are those of the KCP library and UDP.
            mtu: ranged("KCP_MTU", 1400, 50, 65507)?,
            window: ranged("KCP_WINDOW", 128, 128, u16::MAX)?,
            nodelay: parsed("KCP_NODELAY", true)?,
            interval_ms: ranged("KCP_INTERVAL_MS", 10, 10, 5000)?,
            fast_resend: ranged("KCP_FAST_RESEND", 2, 0, i32::MAX)?,
            congestion_control: parsed("KCP_CONGESTION_CONTROL", false)?,
            max_unsent: nonzero("KCP_MAX_UNSENT", 256)?,
            max_backlog: nonzero("KCP_MAX_BACKLOG", 512)?,
            backlog_min_bytes: nonzero("KCP_BACKLOG_MIN_BYTES", 256 * 1024)?,
            linger: Duration::from_millis(u64::from(parsed::<u32>("KCP_LINGER_MS", 1000)?)),
            datagram_queue_size: ranged("KCP_DATAGRAM_QUEUE_SIZE", 256, 1, Semaphore::MAX_PERMITS)?,
        })
    }
}

impl MatchmakingSettings {
    pub(super) fn from_env() -> Result<Self, ConfigError> {
        let auto_register = match optional("MATCHMAKING_AUTO_REGISTER")? {
            Some(_) => parsed("MATCHMAKING_AUTO_REGISTER", true)?,
            None => match optional("MATCHMAKING_ENABLED")? {
                Some(_) => parsed("MATCHMAKING_ENABLED", true)?,
                None => true,
            },
        };
        let settings = Self {
            auto_register,
            region: optional_limited("REGION", 255)?,
            control_url: Self::control_url_from_env()?,
            servers_register_url: optional_https(
                "MM_SERVERS_REGISTER_URL",
                Some("/api/internal/servers/register"),
            )?,
            servers_online_url: optional_https(
                "MM_SERVERS_ONLINE_URL",
                Some("/api/internal/servers/online"),
            )?,
            servers_offline_url: optional_https(
                "MM_SERVERS_OFFLINE_URL",
                Some("/api/internal/servers/offline"),
            )?,
            servers_deregister_url: optional_https(
                "MM_SERVERS_DEREGISTER_URL",
                Some("/api/internal/servers/deregister"),
            )?,
            registration_key: optional_registration_key("MM_REGISTRATION_KEY")?,
        };
        Ok(settings)
    }

    pub fn connection_ready(&self) -> bool {
        self.control_url.is_some()
            && self.servers_register_url.is_some()
            && self.servers_online_url.is_some()
            && self.servers_offline_url.is_some()
            && self.servers_deregister_url.is_some()
            && self.registration_key.is_some()
    }

    pub fn registration_key_set(&self) -> bool {
        self.registration_key
            .as_deref()
            .is_some_and(|key| !key.is_empty())
    }

    pub(super) fn control_url_from_env() -> Result<Option<String>, ConfigError> {
        optional_https("CONTROL_URL", None)
    }
}

impl MatchmakingConfig {
    pub fn from_settings(
        settings: &MatchmakingSettings,
        ca_cert: Option<PathBuf>,
        register_retry_max: u32,
    ) -> Result<Self, ConfigError> {
        let registration_key = settings
            .registration_key
            .clone()
            .ok_or(ConfigError::Missing("MM_REGISTRATION_KEY"))?;
        if !valid_registration_key(&registration_key) {
            return Err(ConfigError::Invalid("MM_REGISTRATION_KEY"));
        }
        Ok(Self {
            region: settings.region.clone(),
            control_url: https_url(
                "CONTROL_URL",
                settings
                    .control_url
                    .as_deref()
                    .ok_or(ConfigError::Missing("CONTROL_URL"))?,
            )?,
            servers_register_url: https_endpoint_value(
                "MM_SERVERS_REGISTER_URL",
                settings
                    .servers_register_url
                    .as_deref()
                    .ok_or(ConfigError::Missing("MM_SERVERS_REGISTER_URL"))?,
                "/api/internal/servers/register",
            )?,
            servers_online_url: https_endpoint_value(
                "MM_SERVERS_ONLINE_URL",
                settings
                    .servers_online_url
                    .as_deref()
                    .ok_or(ConfigError::Missing("MM_SERVERS_ONLINE_URL"))?,
                "/api/internal/servers/online",
            )?,
            servers_offline_url: https_endpoint_value(
                "MM_SERVERS_OFFLINE_URL",
                settings
                    .servers_offline_url
                    .as_deref()
                    .ok_or(ConfigError::Missing("MM_SERVERS_OFFLINE_URL"))?,
                "/api/internal/servers/offline",
            )?,
            servers_deregister_url: https_endpoint_value(
                "MM_SERVERS_DEREGISTER_URL",
                settings
                    .servers_deregister_url
                    .as_deref()
                    .ok_or(ConfigError::Missing("MM_SERVERS_DEREGISTER_URL"))?,
                "/api/internal/servers/deregister",
            )?,
            registration_key,
            ca_cert,
            register_retry_max,
        })
    }
}

/// Requested changes to the Matchmaking settings; `None` keeps a value.
pub struct MatchmakingUpdate {
    pub auto_register: Option<bool>,
    pub region: Option<Option<String>>,
    pub servers_register_url: Option<String>,
    pub servers_online_url: Option<String>,
    pub servers_offline_url: Option<String>,
    pub servers_deregister_url: Option<String>,
    pub registration_key: Option<String>,
}

pub fn validate_matchmaking_patch(
    current: &MatchmakingSettings,
    update: MatchmakingUpdate,
) -> Result<MatchmakingSettings, ConfigError> {
    let MatchmakingUpdate {
        auto_register,
        region,
        servers_register_url,
        servers_online_url,
        servers_offline_url,
        servers_deregister_url,
        registration_key,
    } = update;
    let mut next = current.clone();
    if let Some(auto_register) = auto_register {
        next.auto_register = auto_register;
    }
    if let Some(region) = region {
        next.region = match region {
            Some(value) if value.trim().is_empty() => None,
            Some(value) if value.len() > 255 => return Err(ConfigError::Invalid("REGION")),
            other => other,
        };
    }
    if let Some(value) = servers_register_url {
        next.servers_register_url = optional_https_value(
            "MM_SERVERS_REGISTER_URL",
            &value,
            Some("/api/internal/servers/register"),
        )?;
    }
    if let Some(value) = servers_online_url {
        next.servers_online_url = optional_https_value(
            "MM_SERVERS_ONLINE_URL",
            &value,
            Some("/api/internal/servers/online"),
        )?;
    }
    if let Some(value) = servers_offline_url {
        next.servers_offline_url = optional_https_value(
            "MM_SERVERS_OFFLINE_URL",
            &value,
            Some("/api/internal/servers/offline"),
        )?;
    }
    if let Some(value) = servers_deregister_url {
        next.servers_deregister_url = optional_https_value(
            "MM_SERVERS_DEREGISTER_URL",
            &value,
            Some("/api/internal/servers/deregister"),
        )?;
    }
    if let Some(value) = registration_key
        && !value.is_empty()
    {
        if !valid_registration_key(&value) {
            return Err(ConfigError::Invalid("MM_REGISTRATION_KEY"));
        }
        next.registration_key = Some(value);
    }
    Ok(next)
}

pub fn connection_fields_changed(
    current: &MatchmakingSettings,
    next: &MatchmakingSettings,
) -> bool {
    current.region != next.region
        || current.control_url != next.control_url
        || current.servers_register_url != next.servers_register_url
        || current.servers_online_url != next.servers_online_url
        || current.servers_offline_url != next.servers_offline_url
        || current.servers_deregister_url != next.servers_deregister_url
        || current.registration_key != next.registration_key
}

fn value(name: &'static str) -> Result<Option<String>, ConfigError> {
    match env::var(name) {
        Ok(value) => Ok(Some(value)),
        Err(env::VarError::NotPresent) => Ok(None),
        Err(env::VarError::NotUnicode(_)) => Err(ConfigError::Invalid(name)),
    }
}

fn optional(name: &'static str) -> Result<Option<String>, ConfigError> {
    Ok(value(name)?.filter(|value| !value.trim().is_empty()))
}

fn optional_limited(name: &'static str, max: usize) -> Result<Option<String>, ConfigError> {
    match optional(name)? {
        Some(value) if value.len() > max => Err(ConfigError::Invalid(name)),
        other => Ok(other),
    }
}

fn optional_https(name: &'static str, suffix: Option<&str>) -> Result<Option<String>, ConfigError> {
    match optional(name)? {
        Some(value) => optional_https_value(name, &value, suffix),
        None => Ok(None),
    }
}

fn optional_https_value(
    name: &'static str,
    value: &str,
    suffix: Option<&str>,
) -> Result<Option<String>, ConfigError> {
    if value.trim().is_empty() {
        return Ok(None);
    }
    if value.len() > 2048 {
        return Err(ConfigError::Invalid(name));
    }
    match suffix {
        Some(suffix) => {
            https_endpoint_value(name, value, suffix)?;
        }
        None => {
            https_url(name, value)?;
        }
    }
    Ok(Some(value.to_owned()))
}

fn optional_registration_key(name: &'static str) -> Result<Option<String>, ConfigError> {
    match optional(name)? {
        Some(value) if valid_registration_key(&value) => Ok(Some(value)),
        Some(_) => Err(ConfigError::Invalid(name)),
        None => Ok(None),
    }
}

pub fn valid_registration_key(value: &str) -> bool {
    value.strip_prefix("mm_reg_").is_some_and(|key| {
        key.len() == 43
            && key
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    })
}

pub(super) fn parsed<T: FromStr>(name: &'static str, default: T) -> Result<T, ConfigError> {
    match value(name)? {
        Some(value) => value.parse().map_err(|_| ConfigError::Invalid(name)),
        None => Ok(default),
    }
}

fn nonzero<T: FromStr + Default + PartialEq>(
    name: &'static str,
    default: T,
) -> Result<T, ConfigError> {
    let number = parsed(name, default)?;
    if number == T::default() {
        return Err(ConfigError::Invalid(name));
    }
    Ok(number)
}

fn ranged<T: FromStr + PartialOrd>(
    name: &'static str,
    default: T,
    min: T,
    max: T,
) -> Result<T, ConfigError> {
    let number = parsed(name, default)?;
    if number < min || number > max {
        return Err(ConfigError::Invalid(name));
    }
    Ok(number)
}

/// An unset or empty value means `default`.
fn bind_ip(name: &'static str, default: IpAddr) -> Result<IpAddr, ConfigError> {
    match optional(name)? {
        Some(value) => value.parse().map_err(|_| ConfigError::Invalid(name)),
        None => Ok(default),
    }
}

/// Old names fail loudly: silently ignoring a listen address could expose Admin.
fn reject_removed() -> Result<(), ConfigError> {
    const REMOVED: [(&str, &str); 7] = [
        ("PUBLIC_LISTEN_ADDR", "BIND_ADDR and HTTP_PORT"),
        ("PUBLIC_PORT", "HTTP_PORT"),
        ("CONTROL_LISTEN_ADDR", "CONTROL_BIND_ADDR and CONTROL_PORT"),
        ("TCP_LISTEN_ADDR", "BIND_ADDR and TCP_PORT"),
        ("KCP_LISTEN_ADDR", "BIND_ADDR and KCP_PORT"),
        (
            "MAX_CONNECTIONS",
            "WS_MAX_CONNECTIONS, TCP_MAX_CONNECTIONS and KCP_MAX_CONNECTIONS",
        ),
        ("KCP_MAX_SESSIONS", "KCP_MAX_CONNECTIONS"),
    ];
    match REMOVED
        .into_iter()
        .find(|(name, _)| env::var_os(name).is_some())
    {
        Some((name, replacement)) => Err(ConfigError::Removed(name, replacement)),
        None => Ok(()),
    }
}

fn connection_limits(
    max_name: &'static str,
    max_default: usize,
    ping_name: &'static str,
    idle_name: &'static str,
) -> Result<ConnectionLimits, ConfigError> {
    Ok(ConnectionLimits {
        max_connections: ranged(max_name, max_default, 1, Semaphore::MAX_PERMITS)?,
        ping_interval: timeout(ping_name, 15)?,
        idle_timeout: timeout(idle_name, 45)?,
    })
}

fn timeout(name: &'static str, default_secs: u64) -> Result<Duration, ConfigError> {
    let seconds = nonzero(name, default_secs)?;
    if !deadline_fits(seconds) {
        return Err(ConfigError::Invalid(name));
    }
    Ok(Duration::from_secs(seconds))
}

pub(super) fn deadline_fits(seconds: u64) -> bool {
    Instant::now()
        .checked_add(Duration::from_secs(seconds))
        .is_some()
}

fn allowed_origins() -> Result<AllowedOrigins, ConfigError> {
    const NAME: &str = "WS_ALLOWED_ORIGINS";
    let origins = value(NAME)?.unwrap_or_else(|| "*".into());
    if origins.trim() == "*" {
        return Ok(AllowedOrigins::Any);
    }
    origins
        .split(',')
        .map(|origin| {
            let url = http_url(NAME, origin.trim())?;
            if url.path() != "/" {
                return Err(ConfigError::Invalid(NAME));
            }
            Ok(url.origin().ascii_serialization())
        })
        .collect::<Result<_, _>>()
        .map(AllowedOrigins::List)
}

fn https_url(name: &'static str, value: &str) -> Result<Url, ConfigError> {
    let url = http_url(name, value)?;
    if url.scheme() != "https" {
        return Err(ConfigError::Invalid(name));
    }
    Ok(url)
}

fn https_endpoint_value(name: &'static str, value: &str, suffix: &str) -> Result<Url, ConfigError> {
    let url = https_url(name, value)?;
    if !url.path().ends_with(suffix) {
        return Err(ConfigError::Invalid(name));
    }
    Ok(url)
}

fn http_url(name: &'static str, value: &str) -> Result<Url, ConfigError> {
    let url = Url::parse(value).map_err(|_| ConfigError::Invalid(name))?;
    let authority = value
        .split_once("://")
        .map(|(_, rest)| rest.split(['/', '?', '#']).next().unwrap_or_default());
    if !matches!(url.scheme(), "http" | "https")
        || value.chars().any(char::is_whitespace)
        || value.contains('\\')
        || authority.is_none_or(|part| part.is_empty() || part.contains('@'))
        || url.host().is_none()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(ConfigError::Invalid(name));
    }
    Ok(url)
}
