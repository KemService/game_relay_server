//! Tells Matchmaking which accepted matches are over, until it has heard.

use std::{sync::Arc, time::Duration};

use tokio::time::sleep;

use crate::{
    config::MatchmakingStatus,
    logging::{Level, Logger},
    matchmaking::{self, RegisterError},
};

use super::PublicState;

const IDLE: Duration = Duration::from_secs(30);
const FIRST_RETRY: Duration = Duration::from_secs(2);
const LAST_RETRY: Duration = Duration::from_secs(60);

impl PublicState {
    pub(super) async fn report_matches(self: Arc<Self>) {
        let hub = Arc::clone(self.rooms.user_data());
        let mut retry = FIRST_RETRY;
        loop {
            if self.send_match_reports().await {
                retry = FIRST_RETRY;
                tokio::select! {
                    () = hub.ended.notified() => {}
                    () = sleep(IDLE) => {}
                }
            } else {
                let wait = sleep(retry);
                tokio::pin!(wait);
                // Changes of rooms that close meanwhile still go to disk.
                loop {
                    tokio::select! {
                        () = &mut wait => break,
                        () = hub.ended.notified() => {
                            self.save_match_data().await;
                        }
                    }
                }
                retry = (retry * 2).min(LAST_RETRY);
            }
        }
    }

    /// Moves the changes of closed rooms to disk. `false` asks for a later retry.
    async fn save_match_data(&self) -> bool {
        let hub = self.rooms.user_data();
        while let Some((match_id, fields)) = hub.next() {
            let saved = self.store.save_match_data(match_id.clone(), fields).await;
            if saved.is_err() {
                Logger::new(self.startup.log_level)
                    .log(Level::Error, "Could not save the user_data of a match.");
                return false;
            }
            hub.remove(&match_id);
        }
        true
    }

    /// One pass over the saved matches. `false` asks for a later retry.
    pub(super) async fn send_match_reports(&self) -> bool {
        if !self.save_match_data().await {
            return false;
        }
        if self.store.matchmaking_status() != MatchmakingStatus::Verified {
            return true;
        }
        let Ok(config) = self.runtime_matchmaking_config() else {
            return true;
        };
        let Some(secret) = self.store.server_secret() else {
            return true;
        };
        let logger = Logger::new(self.startup.log_level);
        let Ok(matches) = self.store.match_reports().await else {
            logger.log(Level::Error, "Could not read pending match reports.");
            return false;
        };
        for match_id in matches {
            // Room first: it queues its changes before it leaves the registry.
            if self.rooms.by_match_id(&match_id).is_some() {
                continue;
            }
            // Only the first report of a match may carry data, so it must be
            // on disk before anything is sent.
            if !self.save_match_data().await {
                return false;
            }
            let Ok(user_data) = self.store.match_data(match_id.clone()).await else {
                logger.log(Level::Error, "Could not read pending match reports.");
                return false;
            };
            match matchmaking::match_end(
                &self.admin_client,
                &config,
                &secret,
                &match_id,
                user_data.as_deref(),
            )
            .await
            {
                Ok(()) => {}
                Err(RegisterError::Rejected) => {
                    logger.log(Level::Warn, "Matchmaking refused a match end report.");
                }
                Err(_) => return false,
            }
            if self.store.remove_match_report(match_id).await.is_err() {
                logger.log(Level::Error, "Could not remove a sent match report.");
                return false;
            }
        }
        true
    }
}
