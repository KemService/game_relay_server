use std::process::ExitCode;

use game_relay_server::config::{Config, ConfigError};
use game_relay_server::http::Relay;
use game_relay_server::logging::{Level, Logger};
use tokio::net::{TcpListener, UdpSocket};

#[tokio::main]
async fn main() -> ExitCode {
    let config = match Config::from_env().await {
        Ok(config) => config,
        Err(error) => {
            Logger::new(Level::Info).log_config_error(&error);
            return ExitCode::FAILURE;
        }
    };
    let logger = Logger::new(config.startup.log_level);
    let address = config.startup.public_listen_addr;
    let control_address = config.startup.control_listen_addr;
    let tcp_address = config.startup.tcp.map(|tcp| tcp.listen_addr);
    let kcp_address = config.startup.kcp.map(|kcp| kcp.listen_addr);
    let grace = config.startup.shutdown_grace;
    let relay = match Relay::new(config) {
        Ok(relay) => relay,
        Err(field) => {
            logger.log_config_error(&ConfigError::Invalid(field));
            return ExitCode::FAILURE;
        }
    };
    let (public, control) = relay.routers();
    let Ok(control_listener) = TcpListener::bind(control_address).await else {
        logger.log(Level::Error, "Could not bind CONTROL_PORT.");
        return ExitCode::FAILURE;
    };
    let tcp_listener = match tcp_address {
        Some(address) => match TcpListener::bind(address).await {
            Ok(listener) => Some(listener),
            Err(_) => {
                logger.log(Level::Error, "Could not bind TCP_PORT.");
                return ExitCode::FAILURE;
            }
        },
        None => None,
    };

    let kcp_socket = match kcp_address {
        Some(address) => match UdpSocket::bind(address).await {
            Ok(socket) => Some(socket),
            Err(_) => {
                logger.log(Level::Error, "Could not bind KCP_PORT.");
                return ExitCode::FAILURE;
            }
        },
        None => None,
    };

    // Bound last: once public HTTP accepts, every game listener is bound too.
    let Ok(listener) = TcpListener::bind(address).await else {
        logger.log(Level::Error, "Could not bind HTTP_PORT.");
        return ExitCode::FAILURE;
    };

    let mut listeners = tokio::task::JoinSet::new();
    if let Some(socket) = kcp_socket {
        listeners.spawn(relay.serve_kcp(socket));
    }
    if let Some(listener) = tcp_listener {
        listeners.spawn(relay.serve_tcp(listener));
    }
    listeners.spawn(async move { axum::serve(listener, public).await });
    listeners.spawn(async move {
        axum::serve(
            control_listener,
            control.into_make_service_with_connect_info::<std::net::SocketAddr>(),
        )
        .await
    });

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
