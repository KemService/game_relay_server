mod matchmaking;

use std::process::ExitCode;

use game_relay_server::config::{Config, ConfigError};
use game_relay_server::http::routers;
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
    let control_address = config.startup.control_listen_addr;
    let (public, control) = match routers(config) {
        Ok(routers) => routers,
        Err(field) => {
            logger.log_config_error(&ConfigError::Invalid(field));
            return ExitCode::FAILURE;
        }
    };
    let Ok(listener) = TcpListener::bind(address).await else {
        logger.log(Level::Error, "Could not bind PUBLIC_LISTEN_ADDR.");
        return ExitCode::FAILURE;
    };

    let control = if let Some(router) = control {
        let Ok(listener) = TcpListener::bind(control_address).await else {
            logger.log(Level::Error, "Could not bind CONTROL_LISTEN_ADDR.");
            return ExitCode::FAILURE;
        };
        Some((listener, router))
    } else {
        None
    };
    logger.log(Level::Info, "Relay public listener ready.");
    let result = if let Some((control_listener, control_router)) = control {
        tokio::select! {
            result = async { axum::serve(listener, public).await } => result,
            result = async { axum::serve(control_listener, control_router).await } => result,
        }
    } else {
        axum::serve(listener, public).await
    };
    if result.is_err() {
        logger.log(Level::Error, "Relay listener failed.");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}
