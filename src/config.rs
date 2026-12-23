use std::env;

use crate::logging::Level;

pub(crate) struct Config {
    pub(crate) log_level: Level,
}

pub(crate) struct InvalidLogLevel;

impl InvalidLogLevel {
    pub(crate) fn message(&self) -> &'static str {
        "Invalid LOG_LEVEL. Expected debug, info, warn, or error."
    }
}

impl Config {
    pub(crate) fn from_env() -> Result<Self, InvalidLogLevel> {
        let log_level = match env::var("LOG_LEVEL") {
            Ok(value) => match value.as_str() {
                "debug" => Level::Debug,
                "info" => Level::Info,
                "warn" => Level::Warn,
                "error" => Level::Error,
                _ => return Err(InvalidLogLevel),
            },
            Err(env::VarError::NotPresent) => Level::Info,
            Err(env::VarError::NotUnicode(_)) => return Err(InvalidLogLevel),
        };

        Ok(Self { log_level })
    }
}
