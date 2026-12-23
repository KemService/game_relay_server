mod matchmaking;
mod room;

use std::process::ExitCode;

use game_relay_server::config::{Config, ConfigError};
use game_relay_server::http::public_router;
use game_relay_server::logging::{Level, Logger};
use tokio::net::TcpListener;

#[tokio::main]
async fn main() -> ExitCode {
    let config = match Config::from_env() {
        Ok(config) => config,
        Err(error) => {
            Logger::new(Level::Info).log_config_error(&error);
            return ExitCode::FAILURE;
        }
    };
    let logger = Logger::new(config.startup.log_level);
    let address = config.startup.public_listen_addr;
    let router = match public_router(config) {
        Ok(router) => router,
        Err(field) => {
            logger.log_config_error(&ConfigError::Invalid(field));
            return ExitCode::FAILURE;
        }
    };
    let Ok(listener) = TcpListener::bind(address).await else {
        logger.log(Level::Error, "Could not bind PUBLIC_LISTEN_ADDR.");
        return ExitCode::FAILURE;
    };

    logger.log(Level::Info, "Relay public listener ready.");
    if axum::serve(listener, router).await.is_err() {
        logger.log(Level::Error, "Relay public listener failed.");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}
