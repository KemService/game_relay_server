use std::io::{self, Write};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Level {
    Debug,
    Info,
    Warn,
    Error,
}

pub(crate) struct Logger {
    minimum_level: Level,
}

impl Logger {
    pub(crate) fn new(minimum_level: Level) -> Self {
        Self { minimum_level }
    }

    /// Accepts static messages only so startup never logs environment values
    /// or raw errors containing credentials.
    pub(crate) fn log(&self, level: Level, message: &'static str) {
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
