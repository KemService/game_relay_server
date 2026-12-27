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
                sleep(retry).await;
                retry = (retry * 2).min(LAST_RETRY);
            }
        }
    }

    /// One pass over the saved matches. `false` asks for a later retry.
    pub(super) async fn send_match_reports(&self) -> bool {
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
            // Room first: it queues its writes before it leaves the registry.
            if self.rooms.by_match_id(&match_id).is_some()
                || self.rooms.user_data().is_writing(&match_id)
            {
                continue;
            }
            match matchmaking::match_end(&self.admin_client, &config, &secret, &match_id).await {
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
