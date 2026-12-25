use std::{sync::Arc, time::Duration};

use tokio::{task::JoinHandle, time::sleep};

use crate::{
    logging::{Level, Logger},
    matchmaking::{self, RegisterError},
    room::RoomError,
};

use super::PublicState;

pub struct Relay(pub(super) Arc<PublicState>);

#[derive(Default)]
pub(super) struct Lifecycle {
    registration: Option<JoinHandle<()>>,
    pub(super) shutting_down: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Operation {
    Start,
    Stop,
    Reset,
}

impl Relay {
    pub fn start_registration(&self) {
        let mut lifecycle = self
            .0
            .lifecycle
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if lifecycle.registration.is_none() && !lifecycle.shutting_down {
            lifecycle.registration = self.0.spawn_registration();
        }
    }

    pub async fn shutdown(&self) {
        let state = &self.0;
        let (registration, rooms) = {
            let mut lifecycle = state
                .lifecycle
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            lifecycle.shutting_down = true;
            (lifecycle.registration.take(), state.rooms.close_admission())
        };
        let close = async {
            futures_util::future::join_all(rooms.iter().map(|room| room.close_on_shutdown())).await;
            if let Ok(count) = u32::try_from(state.startup.max_connections) {
                let _ = state.connections.acquire_many(count).await;
            }
        };
        let unregister = async {
            if let Some(task) = registration {
                let _ = task.await;
            }
            let (Some(client), Some(config)) = (&state.admin_client, &state.startup.matchmaking)
            else {
                return;
            };
            let secret = state.store().server_secret().map(str::to_owned);
            if config.deregister_on_shutdown
                && let Some(secret) = secret
                && matchmaking::offline(client, config, &secret).await.is_err()
            {
                Logger::new(state.startup.log_level)
                    .log(Level::Warn, "Matchmaking offline notification failed.");
            }
        };
        tokio::join!(close, unregister);
    }
}

impl PublicState {
    pub(super) fn transition(self: &Arc<Self>, operation: Operation) -> Result<(), RoomError> {
        let mut lifecycle = self.lifecycle.lock().map_err(|_| RoomError::Unavailable)?;
        if lifecycle.shutting_down {
            return Err(RoomError::Unavailable);
        }
        if operation == Operation::Start && self.rooms.is_running() {
            if lifecycle
                .registration
                .as_ref()
                .is_none_or(|task| task.is_finished())
            {
                // A failed registration can be retried by an explicit Start.
                if self.registered() {
                    return Ok(());
                }
                lifecycle.registration = self.spawn_registration();
            }
            return Ok(());
        }
        if lifecycle
            .registration
            .as_ref()
            .is_some_and(|task| !task.is_finished())
        {
            return Err(RoomError::Busy);
        }
        let reset = operation == Operation::Reset;
        let running = operation != Operation::Stop;
        self.rooms.transition(running, reset)?;
        if operation != Operation::Start {
            self.sessions.send_replace(());
        }
        self.registered
            .store(false, std::sync::atomic::Ordering::Release);
        lifecycle.registration = if running {
            self.spawn_registration()
        } else {
            None
        };
        Ok(())
    }

    fn registered(&self) -> bool {
        self.registered.load(std::sync::atomic::Ordering::Acquire)
    }

    fn spawn_registration(self: &Arc<Self>) -> Option<JoinHandle<()>> {
        self.admin_client.as_ref()?;
        let state = Arc::clone(self);
        Some(tokio::spawn(async move {
            let registered = state.register().await;
            state
                .registered
                .store(registered, std::sync::atomic::Ordering::Release);
        }))
    }

    async fn register(&self) -> bool {
        let (Some(client), Some(config)) = (&self.admin_client, &self.startup.matchmaking) else {
            return false;
        };
        let logger = Logger::new(self.startup.log_level);
        let mut stopped = self.sessions.subscribe();
        for attempt in 0..=config.register_retry_max {
            if !self.rooms.is_running() {
                return false;
            }
            let secret = self.store().server_secret().map(str::to_owned);
            if let Some(secret) = secret {
                match matchmaking::online(client, config, &secret).await {
                    Ok(()) => {
                        logger.log(Level::Info, "Matchmaking startup request acknowledged.");
                        return true;
                    }
                    Err(RegisterError::StaleCredential) => {
                        logger.log(
                            Level::Warn,
                            "Matchmaking rejected stored credential; re-registering.",
                        );
                        if self.store().abandon_runtime_credentials().is_err() {
                            logger.log(
                                Level::Error,
                                "Could not save Matchmaking enrollment state.",
                            );
                            return false;
                        }
                    }
                    Err(RegisterError::Retry) if attempt < config.register_retry_max => {
                        tokio::select! {
                            _ = stopped.changed() => return false,
                            _ = sleep(Duration::from_secs(2)) => {}
                        }
                        continue;
                    }
                    Err(_) => break,
                }
            }
            let code = {
                let mut store = self.store();
                if store.server_secret().is_some() {
                    None
                } else if store.enrollment_submitted() {
                    // A previously accepted registration is waiting for Verify.
                    return true;
                } else {
                    match store.prepare_enrollment() {
                        Ok(code) => Some(code),
                        Err(_) => {
                            logger.log(
                                Level::Error,
                                "Could not save Matchmaking enrollment state.",
                            );
                            return false;
                        }
                    }
                }
            };
            let Some(code) = code else {
                continue;
            };
            let result = matchmaking::register(client, config, &code).await;
            {
                let mut store = self.store();
                if store.server_secret().is_some() {
                    return true;
                }
                if result.is_ok() && store.mark_enrollment_submitted().is_err() {
                    logger.log(Level::Error, "Could not save Matchmaking enrollment state.");
                    return false;
                }
            }
            match result {
                Ok(()) => {
                    logger.log(Level::Info, "Matchmaking startup request acknowledged.");
                    return true;
                }
                Err(RegisterError::Retry) if attempt < config.register_retry_max => {
                    tokio::select! {
                        _ = stopped.changed() => return false,
                        _ = sleep(Duration::from_secs(2)) => {}
                    }
                }
                Err(RegisterError::Conflict) => {
                    logger.log(
                        Level::Warn,
                        "Matchmaking registration conflicts with an existing record. Check Admin.",
                    );
                    return false;
                }
                Err(_) => break,
            }
        }
        logger.log(
            Level::Warn,
            "Matchmaking startup request failed. Check the Admin record.",
        );
        false
    }
}
