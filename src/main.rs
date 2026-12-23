mod http;
mod matchmaking;
mod protocol;
mod room;
mod transport;

use std::process::ExitCode;

use game_relay_server::config::Config;
use game_relay_server::logging::{Level, Logger};

fn main() -> ExitCode {
    match Config::from_env() {
        Ok(config) => {
            Logger::new(config.startup.log_level).log(Level::Info, "Relay bootstrap initialized.");
            ExitCode::SUCCESS
        }
        Err(error) => {
            Logger::new(Level::Info).log_config_error(&error);
            ExitCode::FAILURE
        }
    }
}
