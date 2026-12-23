use std::process::ExitCode;

use game_relay_server::config::{Config, ConfigError};
use game_relay_server::http::Relay;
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
    let grace = config.startup.shutdown_grace;
    let relay = match Relay::new(config) {
        Ok(relay) => relay,
        Err(field) => {
            logger.log_config_error(&ConfigError::Invalid(field));
            return ExitCode::FAILURE;
        }
    };
    let (public, control) = relay.routers();
    let control = if let Some(router) = control {
        let Ok(listener) = TcpListener::bind(control_address).await else {
            logger.log(Level::Error, "Could not bind CONTROL_LISTEN_ADDR.");
            return ExitCode::FAILURE;
        };
        Some((listener, router))
    } else {
        None
    };
    let Ok(listener) = TcpListener::bind(address).await else {
        logger.log(Level::Error, "Could not bind PUBLIC_LISTEN_ADDR.");
        return ExitCode::FAILURE;
    };

    let mut listeners = tokio::task::JoinSet::new();
    listeners.spawn(async move { axum::serve(listener, public).await });
    if let Some((listener, router)) = control {
        listeners.spawn(async move { axum::serve(listener, router).await });
    }

    logger.log(Level::Info, "Relay public listener ready.");
    relay.start_registration();
    let failed = tokio::select! {
        result = shutdown_signal() => result.is_err(),
        _ = listeners.join_next() => true,
    };
    if failed {
        logger.log(Level::Error, "Relay listener or signal handler failed.");
    }
    if tokio::time::timeout(grace, relay.shutdown()).await.is_err() {
        logger.log(Level::Warn, "Relay shutdown grace expired.");
    }
    if failed {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

async fn shutdown_signal() -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};

        let mut terminate = signal(SignalKind::terminate())?;
        tokio::select! {
            result = tokio::signal::ctrl_c() => result,
            _ = terminate.recv() => Ok(()),
        }
    }
    #[cfg(not(unix))]
    {
        tokio::signal::ctrl_c().await
    }
}
