mod admin;
mod startup;
mod state;
mod transport;

use std::fmt;

pub use admin::AdminConfig;
pub use startup::{
    MasterDisconnectPolicy, MatchmakingConfig, MatchmakingSettings, MatchmakingUpdate,
    StartupConfig, connection_fields_changed, validate_matchmaking_patch,
};
pub use state::{
    AccountError, AccountStatus, AdminAccount, AdminPermission, AdminSession, ConfigStore,
    MatchmakingStatus, SESSION_TTL_SECS, StoreError,
};
pub use transport::{
    AllowedOrigins, ConnectionLimits, KcpSettings, TcpSettings, TransportSettings,
    WebSocketSettings,
};

pub struct Config {
    pub startup: StartupConfig,
    pub store: ConfigStore,
}

#[derive(Debug, PartialEq, Eq)]
pub enum ConfigError {
    Invalid(&'static str),
    Missing(&'static str),
    /// An old variable name, with what replaces it.
    Removed(&'static str, &'static str),
    Stored(StoreError),
}

impl fmt::Display for ConfigError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid("LOG_LEVEL") => {
                formatter.write_str("Invalid LOG_LEVEL. Expected debug, info, warn, or error.")
            }
            Self::Invalid(name) => write!(formatter, "Invalid configuration value for {name}."),
            Self::Missing(name @ ("ADMIN_ROOT_USERNAME" | "ADMIN_ROOT_PASSWORD")) => {
                write!(
                    formatter,
                    "{name} is required when the database has no root account."
                )
            }
            Self::Missing(name) => {
                write!(formatter, "{name} is required.")
            }
            Self::Removed(name, replacement) => {
                write!(formatter, "{name} was removed. Use {replacement}.")
            }
            Self::Stored(error) => error.fmt(formatter),
        }
    }
}

impl std::error::Error for ConfigError {}

fn optional_env(name: &'static str) -> Result<Option<String>, ConfigError> {
    match std::env::var(name) {
        Ok(value) if value.trim().is_empty() => Ok(None),
        Ok(value) => Ok(Some(value)),
        Err(std::env::VarError::NotPresent) => Ok(None),
        Err(std::env::VarError::NotUnicode(_)) => Err(ConfigError::Invalid(name)),
    }
}

impl Config {
    pub async fn from_env() -> Result<Self, ConfigError> {
        let startup = StartupConfig::from_env()?;
        let seed =
            if ConfigStore::needs_admin_seed(&startup.data_dir).map_err(ConfigError::Stored)? {
                AdminConfig::from_env()?
            } else {
                AdminConfig::default()
            };
        let mut matchmaking = if ConfigStore::needs_matchmaking_seed(&startup.data_dir)
            .map_err(ConfigError::Stored)?
        {
            MatchmakingSettings::from_env()?
        } else {
            MatchmakingSettings::default()
        };
        matchmaking.control_url = MatchmakingSettings::control_url_from_env()?;
        let store = ConfigStore::open(&startup.data_dir, seed, matchmaking)
            .await
            .map_err(ConfigError::Stored)?;
        if store.transports().is_none() {
            let transports = TransportSettings::from_env()?;
            transports
                .validate(
                    startup.max_packet_size_bytes,
                    startup.public_listen_addr.port(),
                    startup.control_listen_addr.port(),
                )
                .map_err(ConfigError::Invalid)?;
            store
                .save_transports(transports)
                .await
                .map_err(ConfigError::Stored)?;
        }
        let root_username = optional_env("ADMIN_ROOT_USERNAME")?;
        let root_password = optional_env("ADMIN_ROOT_PASSWORD")?;
        store
            .bootstrap_root(root_username.as_deref(), root_password.as_deref())
            .await
            .map_err(|error| match error {
                StoreError::MissingRootCredentials => {
                    if root_username.is_none() {
                        ConfigError::Missing("ADMIN_ROOT_USERNAME")
                    } else {
                        ConfigError::Missing("ADMIN_ROOT_PASSWORD")
                    }
                }
                StoreError::InvalidRootCredentials => {
                    if root_username
                        .as_deref()
                        .is_none_or(|username| username.len() < 3)
                    {
                        ConfigError::Invalid("ADMIN_ROOT_USERNAME")
                    } else {
                        ConfigError::Invalid("ADMIN_ROOT_PASSWORD")
                    }
                }
                other => ConfigError::Stored(other),
            })?;
        Ok(Self { startup, store })
    }
}
