mod admin;
mod state;

use std::env;
use std::fmt;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::str::FromStr;
use std::time::{Duration, Instant};

use url::{Host, Url};

use crate::logging::Level;

pub use admin::AdminConfig;
pub use state::{ConfigStore, StoreError};

pub struct Config {
    pub startup: StartupConfig,
    pub store: ConfigStore,
}

pub struct StartupConfig {
    pub log_level: Level,
    pub data_dir: PathBuf,
    pub shutdown_grace: Duration,
    pub public_listen_addr: SocketAddr,
    pub public_port: u16,
    pub control_listen_addr: SocketAddr,
    pub ws_allowed_origins: AllowedOrigins,
    pub public_ws_secure: bool,
    pub max_connections: usize,
    pub client_host: Option<String>,
    pub client_port: u16,
    pub game_server_secret: Option<String>,
    pub matchmaking: Option<MatchmakingConfig>,
    pub room_empty_timeout: Duration,
    pub auth_timeout: Duration,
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
    pub game_id: String,
    pub region: Option<String>,
    pub control_url: Url,
    pub register_url: Url,
    pub registration_key: String,
    pub register_retry_max: u32,
    pub deregister_on_shutdown: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum ConfigError {
    Invalid(&'static str),
    Missing(&'static str),
    Stored(StoreError),
}

impl fmt::Display for ConfigError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid("LOG_LEVEL") => {
                formatter.write_str("Invalid LOG_LEVEL. Expected debug, info, warn, or error.")
            }
            Self::Invalid(name) => write!(formatter, "Invalid configuration value for {name}."),
            Self::Missing(name) => {
                write!(
                    formatter,
                    "{name} is required when MATCHMAKING_ENABLED=true."
                )
            }
            Self::Stored(error) => error.fmt(formatter),
        }
    }
}

impl std::error::Error for ConfigError {}

impl Config {
    pub fn from_env() -> Result<Self, ConfigError> {
        let startup = StartupConfig::from_env()?;
        let admin = AdminConfig::from_env()?;
        let store = ConfigStore::open(&startup.data_dir, admin).map_err(ConfigError::Stored)?;
        Ok(Self { startup, store })
    }
}

impl StartupConfig {
    fn from_env() -> Result<Self, ConfigError> {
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
        let game_server_secret = optional("GAME_SERVER_SECRET")?;
        if game_server_secret.as_deref().is_some_and(|secret| {
            secret.len() > 4096 || !secret.bytes().all(|byte| byte.is_ascii_graphic())
        }) {
            return Err(ConfigError::Invalid("GAME_SERVER_SECRET"));
        }
        let matchmaking = if parsed("MATCHMAKING_ENABLED", false)? {
            if client_host.is_none() {
                return Err(ConfigError::Missing("CLIENT_HOST"));
            }
            if game_server_secret.is_none() {
                return Err(ConfigError::Missing("GAME_SERVER_SECRET"));
            }
            Some(MatchmakingConfig::from_env()?)
        } else {
            None
        };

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

        Ok(Self {
            log_level,
            data_dir,
            shutdown_grace: timeout("SHUTDOWN_GRACE_SEC", 10)?,
            public_listen_addr: listen_addr("PUBLIC_LISTEN_ADDR", 7778)?,
            public_port: nonzero("PUBLIC_PORT", 7778)?,
            control_listen_addr: listen_addr("CONTROL_LISTEN_ADDR", 9000)?,
            ws_allowed_origins: allowed_origins()?,
            public_ws_secure: parsed("PUBLIC_WS_SECURE", false)?,
            max_connections: nonzero("MAX_CONNECTIONS", 5000)?,
            client_host,
            client_port: nonzero("CLIENT_PORT", 7778)?,
            game_server_secret,
            matchmaking,
            room_empty_timeout: timeout("ROOM_EMPTY_TIMEOUT_SEC", 15)?,
            auth_timeout: timeout("AUTH_TIMEOUT_SEC", 10)?,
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

impl MatchmakingConfig {
    fn from_env() -> Result<Self, ConfigError> {
        let registration_key = required("MM_REGISTRATION_KEY")?;
        if !registration_key.strip_prefix("mm_reg_").is_some_and(|key| {
            key.len() == 43
                && key
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
        }) {
            return Err(ConfigError::Invalid("MM_REGISTRATION_KEY"));
        }
        Ok(Self {
            game_id: required("GAME_ID")?,
            region: optional("REGION")?,
            control_url: http_url("CONTROL_URL", &required("CONTROL_URL")?)?,
            register_url: http_url("MM_REGISTER_URL", &required("MM_REGISTER_URL")?)?,
            registration_key,
            register_retry_max: parsed("REGISTER_RETRY_MAX", 30)?,
            deregister_on_shutdown: parsed("DEREGISTER_ON_SHUTDOWN", true)?,
        })
    }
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

fn required(name: &'static str) -> Result<String, ConfigError> {
    optional(name)?.ok_or(ConfigError::Missing(name))
}

fn parsed<T: FromStr>(name: &'static str, default: T) -> Result<T, ConfigError> {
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

fn deadline_fits(seconds: u64) -> bool {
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
