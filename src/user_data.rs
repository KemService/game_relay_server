//! Player `user_data` read and written with the data tokens Matchmaking sends.
//!
//! Tokens and data stay in memory only, and neither is ever logged.

use std::{
    collections::HashSet,
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};

use reqwest::{Client, StatusCode};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use tokio::{
    sync::{Notify, Semaphore},
    time::sleep,
};

use crate::{
    logging::{Level, Logger},
    protocol::ErrorCode,
};

/// Room in the response for the envelope around the largest stored object.
const MAX_RESPONSE: usize = 2 * 1024 * 1024;
const MAX_PENDING_WRITES: usize = 10_000;
const CONCURRENT_WRITES: usize = 64;
const READ_ATTEMPTS: u32 = 3;
const WRITE_ATTEMPTS: u32 = 5;

pub(crate) struct Loaded {
    pub user_data: Value,
    pub version: u64,
}

pub(crate) struct Write {
    pub token: String,
    pub user_data: Value,
    pub version: u64,
}

pub(crate) struct UserDataHub {
    client: Client,
    logger: Logger,
    /// Matches whose writes are still running, and how many writes are queued.
    pending: Mutex<(HashSet<String>, usize)>,
    slots: Arc<Semaphore>,
    /// Wakes the match reporter when a room or its writes are done.
    pub ended: Notify,
}

#[derive(Deserialize)]
struct Envelope {
    #[serde(default)]
    data: Option<Data>,
}

#[derive(Deserialize)]
struct Data {
    user_data: Map<String, Value>,
    version: u64,
}

enum Reply {
    Ok(Option<Data>),
    Conflict(Option<Data>),
    Retry,
    InvalidToken,
    Rejected,
}

impl UserDataHub {
    pub(crate) fn new(ca_cert: Option<&Path>, log_level: Level) -> Result<Self, &'static str> {
        // A bad CA file is reported by the Relay's own Matchmaking client.
        let client =
            crate::matchmaking::client(ca_cert).or_else(|_| crate::matchmaking::client(None))?;
        Ok(Self {
            client,
            logger: Logger::new(log_level),
            pending: Mutex::default(),
            slots: Arc::new(Semaphore::new(CONCURRENT_WRITES)),
            ended: Notify::new(),
        })
    }

    pub(crate) async fn read(&self, url: &str, token: &str) -> Result<Loaded, ErrorCode> {
        for attempt in 1..=READ_ATTEMPTS {
            match self.call(self.client.get(url).bearer_auth(token)).await {
                Reply::Ok(Some(data)) => {
                    return Ok(Loaded {
                        user_data: Value::Object(data.user_data),
                        version: data.version,
                    });
                }
                Reply::InvalidToken => return Err(ErrorCode::InvalidToken),
                Reply::Retry if attempt < READ_ATTEMPTS => sleep(Duration::from_secs(1)).await,
                _ => break,
            }
        }
        self.logger.log(Level::Warn, "Could not read user_data.");
        Err(ErrorCode::ServiceUnavailable)
    }

    /// Queues the changed data of one match without blocking the room.
    pub(crate) fn write(self: &Arc<Self>, match_id: String, url: String, writes: Vec<Write>) {
        let count = writes.len();
        if count == 0 {
            return;
        }
        {
            let mut pending = self.pending.lock().unwrap_or_else(|e| e.into_inner());
            if pending.1 + count > MAX_PENDING_WRITES {
                self.logger
                    .log(Level::Error, "user_data write queue is full; changes lost.");
                return;
            }
            pending.1 += count;
            pending.0.insert(match_id.clone());
        }
        let hub = Arc::clone(self);
        tokio::spawn(async move {
            futures_util::future::join_all(writes.into_iter().map(|write| hub.put(&url, write)))
                .await;
            {
                let mut pending = hub.pending.lock().unwrap_or_else(|e| e.into_inner());
                pending.1 -= count;
                pending.0.remove(&match_id);
            }
            hub.ended.notify_one();
        });
    }

    pub(crate) fn is_writing(&self, match_id: &str) -> bool {
        self.pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .0
            .contains(match_id)
    }

    pub(crate) async fn flushed(&self) {
        while self.pending.lock().unwrap_or_else(|e| e.into_inner()).1 > 0 {
            sleep(Duration::from_millis(50)).await;
        }
    }

    async fn put(&self, url: &str, mut write: Write) {
        let Ok(_slot) = self.slots.acquire().await else {
            return;
        };
        let mut conflicted = false;
        let mut attempt = 1;
        loop {
            let body = json!({"user_data": write.user_data, "version": write.version});
            let request = self.client.put(url).bearer_auth(&write.token).json(&body);
            match self.call(request).await {
                Reply::Ok(_) => return,
                // The Master's data wins over a change made elsewhere.
                Reply::Conflict(Some(current)) if !conflicted => {
                    conflicted = true;
                    write.version = current.version;
                }
                Reply::Retry if attempt < WRITE_ATTEMPTS => {
                    sleep(Duration::from_secs(1 << (attempt - 1))).await;
                    attempt += 1;
                }
                _ => break,
            }
        }
        self.logger.log(
            Level::Warn,
            "Could not write user_data; the change is lost.",
        );
    }

    async fn call(&self, request: reqwest::RequestBuilder) -> Reply {
        let Ok(mut response) = request.send().await else {
            return Reply::Retry;
        };
        let status = response.status();
        let mut body = Vec::new();
        loop {
            match response.chunk().await {
                Ok(Some(chunk)) if body.len() + chunk.len() <= MAX_RESPONSE => {
                    body.extend_from_slice(&chunk);
                }
                Ok(Some(_)) => return Reply::Rejected,
                Ok(None) => break,
                Err(_) => return Reply::Retry,
            }
        }
        let data = || {
            serde_json::from_slice::<Envelope>(&body)
                .ok()
                .and_then(|envelope| envelope.data)
        };
        match status {
            status if status.is_success() => Reply::Ok(data()),
            StatusCode::CONFLICT => Reply::Conflict(data()),
            StatusCode::UNAUTHORIZED => Reply::InvalidToken,
            StatusCode::TOO_MANY_REQUESTS => Reply::Retry,
            status if status.is_server_error() => Reply::Retry,
            _ => Reply::Rejected,
        }
    }
}
