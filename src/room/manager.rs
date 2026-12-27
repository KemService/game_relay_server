mod allocation;
mod registration;

#[cfg(test)]
#[path = "tests/mod.rs"]
mod tests;

use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, AtomicUsize, Ordering},
    },
    time::Duration,
};

use tokio::{sync::Semaphore, time::Instant};

use crate::{
    config::{AdminConfig, StartupConfig},
    user_data::UserDataHub,
};

use super::{
    AcceptedMatch, Allocation, CreatedDirect, PeerId, RoomCounts, RoomError, RoomHandle, RoomId,
};

use registration::next_invite_code;
pub(super) use registration::{Key, Registration};

#[derive(Clone)]
pub struct RoomManager {
    registry: Arc<Mutex<Registry>>,
    max_players: Arc<AtomicUsize>,
    max_bots: Arc<AtomicUsize>,
    inbox_size: usize,
    empty_timeout_sec: Arc<AtomicU64>,
    master_timeout: Duration,
    reconnect_grace: Duration,
    max_packet_size: usize,
    pre_master_capacity: usize,
    hub: Arc<UserDataHub>,
}

#[derive(Default)]
struct Registry {
    last_id: u64,
    rooms: HashMap<RoomId, RoomHandle>,
    matches: HashMap<String, RoomId>,
    invites: HashMap<String, RoomId>,
    started_invites: HashMap<String, RoomId>,
    master_tokens: HashMap<String, RoomId>,
    match_tokens: HashMap<String, (RoomId, Option<String>)>,
    reconnect_tokens: HashMap<String, (RoomId, PeerId)>,
    accepted: HashMap<String, AcceptedRecord>,
    counts: HashMap<RoomId, RoomCounts>,
    reserved_players: usize,
    reserved_bots: usize,
    draining: bool,
    stopped: bool,
}

struct AcceptedRecord {
    room_id: RoomId,
    until: Instant,
    response: AcceptedMatch,
}

pub(crate) struct RoomHealth {
    pub counts: RoomCounts,
    pub reserved_rooms: usize,
    pub players_full: bool,
    pub draining: bool,
}

impl RoomManager {
    pub fn new(config: &StartupConfig, admin: AdminConfig) -> Result<Self, RoomError> {
        if !(1..=Semaphore::MAX_PERMITS).contains(&config.room_inbox_size) {
            return Err(RoomError::InvalidAllocation);
        }
        Ok(Self {
            registry: Arc::default(),
            max_players: Arc::new(AtomicUsize::new(admin.max_players)),
            max_bots: Arc::new(AtomicUsize::new(admin.max_bots)),
            inbox_size: config.room_inbox_size,
            empty_timeout_sec: Arc::new(AtomicU64::new(admin.room_empty_timeout_sec)),
            master_timeout: config.master_join_timeout,
            reconnect_grace: config.reconnect_grace,
            max_packet_size: config.max_packet_size_bytes,
            pre_master_capacity: config.pre_master_queue_size,
            hub: Arc::new(
                UserDataHub::new(config.matchmaking_ca_cert.as_deref(), config.log_level)
                    .map_err(|_| RoomError::Unavailable)?,
            ),
        })
    }

    pub(crate) fn apply_admin_limits(&self, admin: AdminConfig) {
        self.max_players.store(admin.max_players, Ordering::Relaxed);
        self.max_bots.store(admin.max_bots, Ordering::Relaxed);
        self.empty_timeout_sec
            .store(admin.room_empty_timeout_sec, Ordering::Relaxed);
    }

    pub(crate) fn user_data(&self) -> &Arc<UserDataHub> {
        &self.hub
    }

    fn player_limit(&self) -> usize {
        self.max_players.load(Ordering::Relaxed)
    }

    fn bot_limit(&self) -> usize {
        self.max_bots.load(Ordering::Relaxed)
    }

    fn empty_timeout(&self) -> Duration {
        Duration::from_secs(self.empty_timeout_sec.load(Ordering::Relaxed))
    }

    pub fn set_draining(&self, draining: bool) {
        self.registry
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .draining = draining;
    }

    pub(crate) fn is_running(&self) -> bool {
        !self
            .registry
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .stopped
    }

    pub(crate) fn transition(&self, running: bool, reset: bool) -> Result<(), RoomError> {
        let mut registry = self.registry.lock().map_err(|_| RoomError::Unavailable)?;
        if (!running || reset) && !registry.rooms.is_empty() {
            return Err(RoomError::Busy);
        }
        registry.stopped = !running;
        if reset {
            registry.accepted.clear();
        }
        Ok(())
    }

    pub(crate) fn close_admission(&self) -> Vec<RoomHandle> {
        let mut registry = self
            .registry
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        registry.stopped = true;
        registry.rooms.values().cloned().collect()
    }

    pub fn counts(&self) -> RoomCounts {
        self.health().counts
    }

    pub(crate) fn health(&self) -> RoomHealth {
        let registry = self
            .registry
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let counts = registry
            .counts
            .values()
            .fold(RoomCounts::default(), |total, room| RoomCounts {
                active_matches: total.active_matches + room.active_matches,
                player_count: total.player_count + room.player_count,
                bot_count: total.bot_count + room.bot_count,
            });
        RoomHealth {
            counts,
            reserved_rooms: registry.rooms.len(),
            players_full: registry.reserved_players >= self.player_limit(),
            draining: registry.draining || registry.stopped,
        }
    }

    pub(crate) fn by_match_token(&self, token: &str) -> Option<(RoomHandle, String)> {
        let registry = self.registry.lock().ok()?;
        let (room, player) = registry.match_tokens.get(token)?;
        Some((registry.rooms.get(room)?.clone(), player.as_ref()?.clone()))
    }

    pub(crate) fn by_reconnect_token(&self, token: &str) -> Option<(RoomHandle, PeerId)> {
        let registry = self.registry.lock().ok()?;
        let (id, peer) = registry.reconnect_tokens.get(token)?;
        Some((registry.rooms.get(id)?.clone(), *peer))
    }

    pub(crate) fn create_direct(
        &self,
        admin: AdminConfig,
        max_players: u16,
    ) -> Result<CreatedDirect, RoomError> {
        if !admin.direct_rooms_enabled {
            return Err(RoomError::DirectRoomsDisabled);
        }
        for _ in 0..4 {
            let invite_code = next_invite_code()?;
            let join_token = crate::credentials::token().map_err(|_| RoomError::Unavailable)?;
            let allocation = Allocation::Direct {
                invite_code: invite_code.clone(),
                join_token: join_token.clone(),
                max_players,
            };
            match self.allocate(admin, allocation) {
                Ok(room) => {
                    return Ok(CreatedDirect {
                        room_id: room.id().to_string(),
                        invite_code,
                        join_token,
                        token_ttl_seconds: admin.direct_master_join_timeout_sec,
                    });
                }
                Err(RoomError::AlreadyAllocated) => continue,
                Err(error) => return Err(error),
            }
        }
        Err(RoomError::Unavailable)
    }

    pub(crate) fn by_master_token(&self, token: &str) -> Option<RoomHandle> {
        let registry = self.registry.lock().ok()?;
        registry
            .rooms
            .get(registry.master_tokens.get(token)?)
            .cloned()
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

    pub(crate) fn guest_room(&self, code: &str) -> Result<RoomHandle, RoomError> {
        let registry = self.registry.lock().map_err(|_| RoomError::Unavailable)?;
        if registry.started_invites.contains_key(code) {
            return Err(RoomError::MatchAlreadyStarted);
        }
        registry
            .invites
            .get(code)
            .and_then(|id| registry.rooms.get(id))
            .cloned()
            .ok_or(RoomError::NotFound)
    }

    pub fn by_invite_code(&self, invite_code: &str) -> Option<RoomHandle> {
        let registry = self.registry.lock().ok()?;
        registry
            .rooms
            .get(registry.invites.get(invite_code)?)
            .cloned()
    }
}
