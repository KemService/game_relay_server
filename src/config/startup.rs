use std::env;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::str::FromStr;
use std::time::{Duration, Instant};

use url::{Host, Url};

use crate::logging::Level;

use super::ConfigError;

pub struct StartupConfig {
    pub log_level: Level,
    pub data_dir: PathBuf,
    pub shutdown_grace: Duration,
    pub public_listen_addr: SocketAddr,
    pub public_port: u16,
    /// `None` unless `ENABLE_TCP` is set.
    pub tcp_listen_addr: Option<SocketAddr>,
    /// UDP address, `None` unless `ENABLE_KCP` is set.
    pub kcp_listen_addr: Option<SocketAddr>,
    pub control_listen_addr: SocketAddr,
    pub ws_allowed_origins: AllowedOrigins,
    pub public_ws_secure: bool,
    pub max_connections: usize,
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
    pub ws_ping_interval: Duration,
    pub ws_idle_timeout: Duration,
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

        let tcp_listen_addr = if parsed("ENABLE_TCP", false)? {
            Some(listen_addr("TCP_LISTEN_ADDR", 7777)?)
        } else {
            None
        };

        let kcp_listen_addr = if parsed("ENABLE_KCP", false)? {
            Some(listen_addr("KCP_LISTEN_ADDR", 7779)?)
        } else {
            None
        };

        Ok(Self {
            log_level,
            data_dir,
            shutdown_grace: timeout("SHUTDOWN_GRACE_SEC", 10)?,
            public_listen_addr: listen_addr("PUBLIC_LISTEN_ADDR", 7778)?,
            public_port: nonzero("PUBLIC_PORT", 7778)?,
            tcp_listen_addr,
            kcp_listen_addr,
            control_listen_addr: listen_addr("CONTROL_LISTEN_ADDR", 9000)?,
            ws_allowed_origins: allowed_origins()?,
            public_ws_secure: parsed("PUBLIC_WS_SECURE", false)?,
            max_connections: nonzero("MAX_CONNECTIONS", 5000)?,
            client_host,
            client_port: nonzero("CLIENT_PORT", 7778)?,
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
            ws_ping_interval: timeout("WS_PING_INTERVAL_SEC", 15)?,
            ws_idle_timeout: timeout("WS_IDLE_TIMEOUT_SEC", 45)?,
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

pub fn validate_matchmaking_patch(
    current: &MatchmakingSettings,
    auto_register: Option<bool>,
    region: Option<Option<String>>,
    servers_register_url: Option<String>,
    servers_online_url: Option<String>,
    servers_offline_url: Option<String>,
    servers_deregister_url: Option<String>,
    registration_key: Option<String>,
) -> Result<MatchmakingSettings, ConfigError> {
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

fn listen_addr(name: &'static str, port: u16) -> Result<SocketAddr, ConfigError> {
    let addr = parsed(name, SocketAddr::from((Ipv4Addr::UNSPECIFIED, port)))?;
    if addr.port() == 0 {
        return Err(ConfigError::Invalid(name));
    }
    Ok(addr)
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
