mod admin;
mod startup;
mod state;

use std::fmt;

pub use admin::AdminConfig;
pub use startup::{AllowedOrigins, MasterDisconnectPolicy, MatchmakingConfig, StartupConfig};
pub use state::{ConfigStore, StoreError};

pub struct Config {
    pub startup: StartupConfig,
    pub store: ConfigStore,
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
