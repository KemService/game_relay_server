mod config;
mod http;
mod logging;
mod matchmaking;
mod protocol;
mod room;
mod transport;

use std::process::ExitCode;

use config::Config;
use logging::{Level, Logger};

fn main() -> ExitCode {
    match Config::from_env() {
        Ok(config) => {
            Logger::new(config.log_level).log(Level::Info, "Relay bootstrap initialized.");
            ExitCode::SUCCESS
        }
        Err(error) => {
            Logger::new(Level::Info).log(Level::Error, error.message());
            ExitCode::FAILURE
        }
    }
}
