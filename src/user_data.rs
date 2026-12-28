//! Player `user_data` changes of ended matches, on their way to Matchmaking.
//!
//! The data is never logged.

use std::{collections::HashMap, sync::Mutex};

use serde_json::{Value, json};
use tokio::sync::Notify;

use crate::logging::{Level, Logger};

const MAX_QUEUED_MATCHES: usize = 10_000;

pub(crate) struct UserDataHub {
    logger: Logger,
    /// Match ID to the `match-end` fields, until the reporter has saved them.
    queue: Mutex<HashMap<String, String>>,
    /// Wakes the match reporter when a room is done.
    pub ended: Notify,
}

impl UserDataHub {
    pub(crate) fn new(log_level: Level) -> Self {
        Self {
            logger: Logger::new(log_level),
            queue: Mutex::default(),
            ended: Notify::new(),
        }
    }

    /// Queues the changed data of one match without blocking the room.
    pub(crate) fn queue(&self, match_id: &str, changes: Vec<(String, Value)>) {
        if changes.is_empty() {
            return;
        }
        let players: Vec<_> = changes
            .into_iter()
            .map(|(user_id, user_data)| json!({"user_id": user_id, "user_data": user_data}))
            .collect();
        let fields = json!({ "players": players }).to_string();
        let mut queue = self.queue.lock().unwrap_or_else(|e| e.into_inner());
        if queue.len() >= MAX_QUEUED_MATCHES {
            self.logger
                .log(Level::Error, "user_data queue is full; changes lost.");
            return;
        }
        queue.insert(match_id.to_owned(), fields);
    }

    /// One queued match. It stays queued until `remove`.
    pub(crate) fn next(&self) -> Option<(String, String)> {
        let queue = self.queue.lock().unwrap_or_else(|e| e.into_inner());
        queue
            .iter()
            .next()
            .map(|(id, fields)| (id.clone(), fields.clone()))
    }

    pub(crate) fn remove(&self, match_id: &str) {
        self.queue
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(match_id);
    }
}
