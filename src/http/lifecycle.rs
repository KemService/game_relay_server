use std::{sync::Arc, time::Duration};

use tokio::{task::JoinHandle, time::sleep};

use crate::{
    config::MatchmakingStatus,
    logging::{Level, Logger},
    matchmaking::{self, RegisterError},
    room::RoomError,
};

use super::PublicState;

pub struct Relay(pub(super) Arc<PublicState>);

#[derive(Default)]
pub(super) struct Lifecycle {
    registration: Option<JoinHandle<()>>,
    reporter: Option<JoinHandle<()>>,
    pub(super) shutting_down: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Operation {
    Start,
    Stop,
    Reset,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum RegisterMode {
    Boot,
    Manual,
    Lifecycle,
}

impl Relay {
    pub fn start_registration(&self) {
        let mut lifecycle = self
            .0
            .lifecycle
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if lifecycle.registration.is_none() && !lifecycle.shutting_down {
            lifecycle.registration = self.0.spawn_registration(RegisterMode::Boot);
        }
        if lifecycle.reporter.is_none() && !lifecycle.shutting_down {
            lifecycle.reporter = Some(tokio::spawn(Arc::clone(&self.0).report_matches()));
        }
    }

    pub async fn shutdown(&self) {
        let state = &self.0;
        let (registration, reporter, rooms) = {
            let mut lifecycle = state
                .lifecycle
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            lifecycle.shutting_down = true;
            (
                lifecycle.registration.take(),
                lifecycle.reporter.take(),
                state.rooms.close_admission(),
            )
        };
        let close = async {
            futures_util::future::join_all(rooms.iter().map(|room| room.close_on_shutdown())).await;
            // Every slot coming back means every session has ended.
            for (slots, max) in state.all_slots().await {
                if let Ok(count) = u32::try_from(max) {
                    let _ = slots.acquire_many(count).await;
                }
            }
            // Data first, then the end of the match. What does not fit in the
            // grace period is reported on the next boot.
            state.rooms.user_data().flushed().await;
            if let Some(reporter) = reporter {
                reporter.abort();
            }
            state.send_match_reports().await;
        };
        let unregister = async {
            if let Some(task) = registration {
                let _ = task.await;
            }
            if state.store.matchmaking_status() != MatchmakingStatus::Verified {
                return;
            }
            let Ok(config) = state.runtime_matchmaking_config() else {
                return;
            };
            let secret = state.store.server_secret();
            if let Some(secret) = secret
                && matchmaking::offline(&state.admin_client, &config, &secret)
                    .await
                    .is_err()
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
                if self.registered() {
                    return Ok(());
                }
                lifecycle.registration = self.spawn_registration(RegisterMode::Lifecycle);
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
            self.spawn_registration(RegisterMode::Lifecycle)
        } else {
            None
        };
        Ok(())
    }

    fn registered(&self) -> bool {
        self.registered.load(std::sync::atomic::Ordering::Acquire)
    }

    pub(super) fn spawn_registration(
        self: &Arc<Self>,
        mode: RegisterMode,
    ) -> Option<JoinHandle<()>> {
        let state = Arc::clone(self);
        Some(tokio::spawn(async move {
            let registered = state.register(mode).await;
            state
                .registered
                .store(registered, std::sync::atomic::Ordering::Release);
        }))
    }

    pub(crate) async fn register(&self, mode: RegisterMode) -> bool {
        let logger = Logger::new(self.startup.log_level);
        let status = self.store.matchmaking_status();
        if status == MatchmakingStatus::PendingVerify {
            return true;
        }
        if status == MatchmakingStatus::Unregistered {
            let auto = self.matchmaking_settings().auto_register
                && !self
                    .suppress_auto_register
                    .load(std::sync::atomic::Ordering::Acquire);
            let allowed = match mode {
                RegisterMode::Manual => true,
                RegisterMode::Boot => auto,
                RegisterMode::Lifecycle => false,
            };
            if !allowed {
                return false;
            }
        }
        if self.startup.client_host.is_none() {
            if mode == RegisterMode::Manual {
                logger.log(
                    Level::Warn,
                    "Matchmaking registration requires CLIENT_HOST.",
                );
            }
            return false;
        }
        let Ok(config) = self.runtime_matchmaking_config() else {
            if mode == RegisterMode::Manual {
                logger.log(
                    Level::Warn,
                    "Matchmaking connection settings are incomplete.",
                );
            }
            return false;
        };
        let client = &self.admin_client;
        let mut stopped = self.sessions.subscribe();
        for attempt in 0..=config.register_retry_max {
            if !self.rooms.is_running() {
                return false;
            }
            let secret = self.store.server_secret();
            if let Some(secret) = secret {
                match matchmaking::online(client, &config, &secret).await {
                    Ok(()) => {
                        logger.log(Level::Info, "Matchmaking startup request acknowledged.");
                        return true;
                    }
                    Err(RegisterError::StaleCredential) => {
                        logger.log(
                            Level::Warn,
                            "Matchmaking rejected stored credential; re-registering.",
                        );
                        if self.store.abandon_runtime_credentials().await.is_err() {
                            logger
                                .log(Level::Error, "Could not save Matchmaking enrollment state.");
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
                if self.store.server_secret().is_some() {
                    None
                } else if self.store.enrollment_submitted() {
                    return true;
                } else {
                    match self.store.prepare_enrollment().await {
                        Ok(code) => Some(code),
                        Err(_) => {
                            logger
                                .log(Level::Error, "Could not save Matchmaking enrollment state.");
                            return false;
                        }
                    }
                }
            };
            let Some(code) = code else {
                continue;
            };
            let result = matchmaking::register(client, &config, &code).await;
            {
                if self.store.server_secret().is_some() {
                    return true;
                }
                if result.is_ok() && self.store.mark_enrollment_submitted().await.is_err() {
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

    pub(crate) async fn deregister_matchmaking(&self) -> Result<bool, ()> {
        let mut warning = false;
        if let Some(secret) = self.store.server_secret() {
            match self.runtime_matchmaking_config() {
                Ok(config) => {
                    if matchmaking::deregister(&self.admin_client, &config, &secret)
                        .await
                        .is_err()
                    {
                        warning = true;
                    }
                }
                Err(_) => warning = true,
            }
        }
        self.store.clear_enrollment().await.map_err(|_| ())?;
        self.suppress_auto_register
            .store(true, std::sync::atomic::Ordering::Release);
        self.registered
            .store(false, std::sync::atomic::Ordering::Release);
        Ok(warning)
    }
}
