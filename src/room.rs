//! Shared room allocation and serialized room lifecycle.

mod actor;
#[cfg(test)]
mod tests;

use std::{
    collections::{HashMap, HashSet},
    fmt,
    num::NonZeroU16,
    sync::{Arc, Mutex, Weak},
    time::Duration,
};

use bytes::Bytes;
use tokio::{
    sync::{Semaphore, mpsc, oneshot},
    time::Instant,
};

use crate::{
    config::{AdminConfig, StartupConfig},
    protocol::CloseReason,
};

use actor::{Actor, Command};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct RoomId(u64);

impl fmt::Display for RoomId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "room-{}", self.0)
    }
}

pub type PeerId = NonZeroU16;

pub enum Allocation {
    Direct {
        invite_code: String,
        max_players: u16,
    },
    Matchmaking {
        match_id: String,
        players: Vec<String>,
    },
}

/// Input from the admission layer after it has authenticated the connection.
/// The actor still checks that the admission applies to its current state.
pub enum Admission {
    DirectMaster,
    DirectGuest { invite_code: String },
    Matchmaking { player_id: String },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RoomStage {
    WaitingForFirstJoin,
    Lobby,
    InMatch,
    Closed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoomSnapshot {
    pub stage: RoomStage,
    pub peers: Vec<PeerId>,
    pub started_at: Option<Instant>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RoomError {
    ServerFull,
    RoomFull,
    DirectRoomsDisabled,
    AlreadyAllocated,
    InvalidAllocation,
    InvalidAdmission,
    RoomNotReady,
    MatchAlreadyStarted,
    NotMaster,
    ModeNotAllowed,
    NotFound,
    Busy,
    Closed,
    Unavailable,
}

#[derive(Clone)]
pub struct RoomManager {
    registry: Arc<Mutex<Registry>>,
    inbox_size: usize,
    empty_timeout: Duration,
    max_packet_size: usize,
}

#[derive(Default)]
struct Registry {
    last_id: u64,
    rooms: HashMap<RoomId, RoomHandle>,
    matches: HashMap<String, RoomId>,
    invites: HashMap<String, RoomId>,
}

impl RoomManager {
    pub fn new(config: &StartupConfig) -> Result<Self, RoomError> {
        if !(1..=Semaphore::MAX_PERMITS).contains(&config.room_inbox_size) {
            return Err(RoomError::InvalidAllocation);
        }
        Ok(Self {
            registry: Arc::default(),
            inbox_size: config.room_inbox_size,
            empty_timeout: config.room_empty_timeout,
            max_packet_size: config.max_packet_size_bytes,
        })
    }

    pub fn allocate(
        &self,
        admin: AdminConfig,
        allocation: Allocation,
    ) -> Result<RoomHandle, RoomError> {
        let runtime = tokio::runtime::Handle::try_current().map_err(|_| RoomError::Unavailable)?;
        let (key, mode) = match allocation {
            Allocation::Direct {
                invite_code,
                max_players,
            } => {
                if !admin.direct_rooms_enabled {
                    return Err(RoomError::DirectRoomsDisabled);
                }
                if invite_code.is_empty()
                    || invite_code.len() > 25
                    || max_players > admin.room_max_players
                {
                    return Err(RoomError::InvalidAllocation);
                }
                let limit = NonZeroU16::new(if max_players == 0 {
                    admin.room_max_players
                } else {
                    max_players
                })
                .ok_or(RoomError::InvalidAllocation)?;
                (
                    Key::Invite(invite_code),
                    actor::Mode::Direct {
                        limit,
                        master: None,
                    },
                )
            }
            Allocation::Matchmaking { match_id, players } => {
                if match_id.trim().is_empty()
                    || players.is_empty()
                    || players.len() > usize::from(admin.room_max_players)
                    || players.iter().any(|player| player.trim().is_empty())
                {
                    return Err(RoomError::InvalidAllocation);
                }
                let count = players.len();
                let remaining: HashSet<_> = players.into_iter().collect();
                if remaining.len() != count {
                    return Err(RoomError::InvalidAllocation);
                }
                (
                    Key::Match(match_id),
                    actor::Mode::Matchmaking { remaining, count },
                )
            }
        };
        let (handle, registration, inbox, deadlines) = {
            let mut registry = self.registry.lock().map_err(|_| RoomError::Unavailable)?;
            if key.index(&registry).contains_key(key.value()) {
                return Err(RoomError::AlreadyAllocated);
            }
            if registry.rooms.len() >= admin.max_rooms {
                return Err(RoomError::ServerFull);
            }
            let deadlines =
                actor::Deadlines::new(Instant::now(), &mode, admin, self.empty_timeout)?;
            let next_id = registry
                .last_id
                .checked_add(1)
                .ok_or(RoomError::Unavailable)?;
            let id = RoomId(next_id);
            let (sender, inbox) = mpsc::channel(self.inbox_size);
            let handle = RoomHandle { id, sender };
            registry.last_id = next_id;
            key.index_mut(&mut registry)
                .insert(key.value().to_owned(), id);
            registry.rooms.insert(id, handle.clone());
            let registration = Registration {
                id,
                key,
                registry: Arc::downgrade(&self.registry),
            };
            (handle, registration, inbox, deadlines)
        };
        runtime.spawn(Actor::new(registration, mode, deadlines, self.max_packet_size).run(inbox));
        Ok(handle)
    }

    pub fn reserved_rooms(&self) -> usize {
        self.registry
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .rooms
            .len()
    }

    pub fn by_room_id(&self, id: RoomId) -> Option<RoomHandle> {
        self.registry.lock().ok()?.rooms.get(&id).cloned()
    }

    pub fn by_match_id(&self, match_id: &str) -> Option<RoomHandle> {
        let registry = self.registry.lock().ok()?;
        registry.rooms.get(registry.matches.get(match_id)?).cloned()
    }

    pub fn by_invite_code(&self, invite_code: &str) -> Option<RoomHandle> {
        let registry = self.registry.lock().ok()?;
        registry
            .rooms
            .get(registry.invites.get(invite_code)?)
            .cloned()
    }
}

enum Key {
    Match(String),
    Invite(String),
}

impl Key {
    fn value(&self) -> &str {
        match self {
            Self::Match(value) | Self::Invite(value) => value,
        }
    }

    fn index<'a>(&self, registry: &'a Registry) -> &'a HashMap<String, RoomId> {
        match self {
            Self::Match(_) => &registry.matches,
            Self::Invite(_) => &registry.invites,
        }
    }

    fn index_mut<'a>(&self, registry: &'a mut Registry) -> &'a mut HashMap<String, RoomId> {
        match self {
            Self::Match(_) => &mut registry.matches,
            Self::Invite(_) => &mut registry.invites,
        }
    }

    fn remove(&self, registry: &mut Registry, id: RoomId) {
        let index = self.index_mut(registry);
        if index.get(self.value()) == Some(&id) {
            index.remove(self.value());
        }
    }
}

struct Registration {
    id: RoomId,
    key: Key,
    registry: Weak<Mutex<Registry>>,
}

impl Registration {
    fn disable_invite(&self) {
        if let Key::Invite(_) = self.key
            && let Some(registry) = self.registry.upgrade()
        {
            let mut registry = registry.lock().unwrap_or_else(|error| error.into_inner());
            self.key.remove(&mut registry, self.id);
        }
    }
}

impl Drop for Registration {
    fn drop(&mut self) {
        if let Some(registry) = self.registry.upgrade() {
            let mut registry = registry.lock().unwrap_or_else(|error| error.into_inner());
            self.key.remove(&mut registry, self.id);
            registry.rooms.remove(&self.id);
        }
    }
}

#[derive(Clone)]
pub struct RoomHandle {
    id: RoomId,
    sender: mpsc::Sender<Command>,
}

impl RoomHandle {
    pub fn id(&self) -> RoomId {
        self.id
    }

    pub async fn join(
        &self,
        admission: Admission,
        outbound: mpsc::Sender<Bytes>,
    ) -> Result<PeerId, RoomError> {
        self.request(|reply| Command::Join {
            admission,
            outbound,
            reply,
        })
        .await?
    }

    pub async fn leave(&self, peer: PeerId) -> Result<(), RoomError> {
        self.request(|reply| Command::Leave { peer, reply }).await
    }

    pub async fn start(&self, peer: PeerId) -> Result<Instant, RoomError> {
        self.request(|reply| Command::Start { peer, reply }).await?
    }

    pub async fn snapshot(&self) -> Result<RoomSnapshot, RoomError> {
        match self.request(Command::Snapshot).await {
            Err(RoomError::Closed) => Ok(RoomSnapshot {
                stage: RoomStage::Closed,
                peers: Vec::new(),
                started_at: None,
            }),
            result => result,
        }
    }

    pub async fn close(&self, reason: CloseReason) -> Result<(), RoomError> {
        match self.request(|reply| Command::Close { reason, reply }).await {
            Ok(()) | Err(RoomError::Closed) => Ok(()),
            Err(error) => Err(error),
        }
    }

    async fn request<T>(
        &self,
        command: impl FnOnce(oneshot::Sender<T>) -> Command,
    ) -> Result<T, RoomError> {
        let (reply, received) = oneshot::channel();
        self.sender
            .try_send(command(reply))
            .map_err(|error| match error {
                mpsc::error::TrySendError::Full(_) => RoomError::Busy,
                mpsc::error::TrySendError::Closed(_) => RoomError::Closed,
            })?;
        received.await.map_err(|_| RoomError::Closed)
    }
}
