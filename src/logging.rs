use std::io::{self, Write};

use crate::config::ConfigError;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Debug,
    Info,
    Warn,
    Error,
}

pub struct Logger {
    minimum_level: Level,
}

impl Logger {
    pub fn new(minimum_level: Level) -> Self {
        Self { minimum_level }
    }

    /// Accepts static messages only so startup never logs environment values
    /// or raw errors containing credentials.
    pub fn log(&self, level: Level, message: &'static str) {
        self.write(level, format_args!("{message}"));
    }

    pub fn log_config_error(&self, error: &ConfigError) {
        self.write(Level::Error, format_args!("{error}"));
    }

    fn write(&self, level: Level, message: std::fmt::Arguments<'_>) {
        if level < self.minimum_level {
            return;
        }

        let label = match level {
            Level::Debug => "DEBUG",
            Level::Info => "INFO",
            Level::Warn => "WARN",
            Level::Error => "ERROR",
        };

        let _ = writeln!(io::stderr().lock(), "[{label}] {message}");
    }
}
