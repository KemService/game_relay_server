//! Shared room allocation and serialized room lifecycle.

mod actor;
#[cfg(test)]
mod tests;

use std::{
    collections::{HashMap, HashSet},
    fmt,
    num::NonZeroU16,
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use bytes::Bytes;
use tokio::{
    sync::{Semaphore, mpsc, oneshot},
    time::Instant,
};

use crate::{
    config::{AdminConfig, StartupConfig},
    protocol::{Action, CloseReason, RelayTarget},
};

use actor::{Actor, Command};

static INVITE_SEQUENCE: AtomicU64 = AtomicU64::new(0);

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
        join_token: String,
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
    DirectMaster { join_token: String },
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
    Draining,
    RoomFull,
    DirectRoomsDisabled,
    AlreadyAllocated,
    InvalidAllocation,
    InvalidAdmission,
    RoomNotReady,
    RoomLocked,
    MatchAlreadyStarted,
    NotMaster,
    ModeNotAllowed,
    NotFound,
    TargetNotFound,
    PacketTooLarge,
    Busy,
    Closed,
    Unavailable,
}

#[derive(Clone)]
pub struct RoomManager {
    registry: Arc<Mutex<Registry>>,
    inbox_size: usize,
    empty_timeout: Duration,
    master_timeout: Duration,
    reconnect_grace: Duration,
    max_packet_size: usize,
    pre_master_capacity: usize,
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
    draining: bool,
    stopped: bool,
}

#[derive(Clone, serde::Serialize)]
pub(crate) struct AcceptedMatch {
    pub client_host: String,
    pub client_port: u16,
    pub token_ttl_seconds: u64,
}

struct AcceptedRecord {
    room_id: RoomId,
    until: Instant,
    response: AcceptedMatch,
}

pub(crate) struct MatchMember {
    pub player_id: Option<String>,
    pub team: i64,
    pub preferred: bool,
    pub token: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RoomCounts {
    pub active_matches: usize,
    pub player_count: usize,
    pub bot_count: usize,
}

struct Reservation {
    key: Key,
    mode: actor::Mode,
    master_token: Option<String>,
    match_tokens: HashMap<String, Option<String>>,
    bots: usize,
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
            master_timeout: config.master_join_timeout,
            reconnect_grace: config.reconnect_grace,
            max_packet_size: config.max_packet_size_bytes,
            pre_master_capacity: config.pre_master_queue_size,
        })
    }

    pub fn allocate(
        &self,
        admin: AdminConfig,
        allocation: Allocation,
    ) -> Result<RoomHandle, RoomError> {
        let (key, mode, master_token) = match allocation {
            Allocation::Direct {
                invite_code,
                join_token,
                max_players,
            } => {
                if !admin.direct_rooms_enabled {
                    return Err(RoomError::DirectRoomsDisabled);
                }
                if invite_code.is_empty()
                    || invite_code.len() > 25
                    || join_token.is_empty()
                    || join_token.len() > 1024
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
                    Some(join_token),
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
                    actor::Mode::Matchmaking {
                        remaining: remaining.into_iter().map(|id| (id, 0)).collect(),
                        count,
                        preferred: None,
                        master: None,
                    },
                    None,
                )
            }
        };
        let mut registry = self.registry.lock().map_err(|_| RoomError::Unavailable)?;
        self.reserve(
            &mut registry,
            admin,
            Reservation {
                key,
                mode,
                master_token,
                match_tokens: HashMap::new(),
                bots: 0,
            },
        )
    }

    fn reserve(
        &self,
        registry: &mut Registry,
        admin: AdminConfig,
        reservation: Reservation,
    ) -> Result<RoomHandle, RoomError> {
        let Reservation {
            key,
            mode,
            master_token,
            match_tokens,
            bots,
        } = reservation;
        if registry.stopped {
            return Err(RoomError::Unavailable);
        }
        let runtime = tokio::runtime::Handle::try_current().map_err(|_| RoomError::Unavailable)?;
        if key.index(registry).contains_key(key.value())
            || matches!(&key, Key::Invite(code) if registry.started_invites.contains_key(code))
        {
            return Err(RoomError::AlreadyAllocated);
        }
        if master_token.as_ref().is_some_and(|token| {
            registry.master_tokens.contains_key(token) || registry.match_tokens.contains_key(token)
        }) || match_tokens.keys().any(|token| {
            registry.master_tokens.contains_key(token) || registry.match_tokens.contains_key(token)
        }) {
            return Err(RoomError::AlreadyAllocated);
        }
        if registry.rooms.len() >= admin.max_rooms {
            return Err(RoomError::ServerFull);
        }
        let deadlines = actor::Deadlines::new(
            Instant::now(),
            &mode,
            admin,
            self.empty_timeout,
            self.master_timeout,
            self.reconnect_grace,
        )?;
        let next_id = registry
            .last_id
            .checked_add(1)
            .ok_or(RoomError::Unavailable)?;
        let id = RoomId(next_id);
        let (sender, inbox) = mpsc::channel(self.inbox_size);
        let handle = RoomHandle { id, sender };
        registry.last_id = next_id;
        key.index_mut(registry).insert(key.value().to_owned(), id);
        registry.rooms.insert(id, handle.clone());
        if let Some(token) = &master_token {
            registry.master_tokens.insert(token.clone(), id);
        }
        let player_tokens = match_tokens
            .iter()
            .filter_map(|(token, player)| {
                player
                    .as_ref()
                    .map(|player| (player.clone(), token.clone()))
            })
            .collect();
        let token_keys = match_tokens.keys().cloned().collect();
        registry.match_tokens.extend(
            match_tokens
                .into_iter()
                .map(|(token, player)| (token, (id, player))),
        );
        let registration = Registration {
            id,
            key,
            master_token,
            match_tokens: token_keys,
            player_tokens,
            bots,
            registry: Arc::downgrade(&self.registry),
        };
        runtime.spawn(
            Actor::new(
                registration,
                mode,
                deadlines,
                self.max_packet_size,
                self.pre_master_capacity,
            )
            .run(inbox),
        );
        Ok(handle)
    }

    pub(crate) fn accept_match(
        &self,
        admin: AdminConfig,
        match_id: String,
        members: Vec<MatchMember>,
        response: AcceptedMatch,
    ) -> Result<AcceptedMatch, RoomError> {
        let mut registry = self.registry.lock().map_err(|_| RoomError::Unavailable)?;
        if registry.stopped {
            return Err(RoomError::Unavailable);
        }
        let now = Instant::now();
        let Registry {
            accepted, rooms, ..
        } = &mut *registry;
        accepted.retain(|_, record| now < record.until || rooms.contains_key(&record.room_id));
        if let Some(record) = accepted.get(&match_id) {
            return Ok(record.response.clone());
        }
        if registry.draining {
            return Err(RoomError::Draining);
        }
        if registry.rooms.len() >= admin.max_rooms {
            return Err(RoomError::ServerFull);
        }
        if registry.accepted.len() >= admin.max_rooms.saturating_mul(4).max(1024) {
            return Err(RoomError::Unavailable);
        }
        let mut remaining = HashMap::new();
        let mut match_tokens = HashMap::new();
        let mut preferred = None;
        let mut bots = 0;
        for member in members {
            if let Some(id) = &member.player_id {
                if remaining.insert(id.clone(), member.team).is_some()
                    || (member.preferred && preferred.replace(id.clone()).is_some())
                {
                    return Err(RoomError::InvalidAllocation);
                }
            } else {
                bots += 1;
            }
            if match_tokens
                .insert(member.token, member.player_id)
                .is_some()
            {
                return Err(RoomError::InvalidAllocation);
            }
        }
        let count = remaining.len();
        if count == 0 || count > usize::from(admin.room_max_players) {
            return Err(RoomError::InvalidAllocation);
        }
        let retention = Duration::from_secs(
            admin
                .matchmaking_join_token_ttl_sec
                .max(admin.matchmaking_match_start_timeout_sec),
        );
        let until = now.checked_add(retention).ok_or(RoomError::Unavailable)?;
        let room = self.reserve(
            &mut registry,
            admin,
            Reservation {
                key: Key::Match(match_id.clone()),
                mode: actor::Mode::Matchmaking {
                    remaining,
                    count,
                    preferred,
                    master: None,
                },
                master_token: None,
                match_tokens,
                bots,
            },
        )?;
        registry.accepted.insert(
            match_id,
            AcceptedRecord {
                room_id: room.id(),
                until,
                response: response.clone(),
            },
        );
        Ok(response)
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
        self.health().0
    }

    pub(crate) fn health(&self) -> (RoomCounts, usize, bool) {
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
        (
            counts,
            registry.rooms.len(),
            registry.draining || registry.stopped,
        )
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

fn next_invite_code() -> Result<String, RoomError> {
    let sequence = INVITE_SEQUENCE
        .try_update(Ordering::Relaxed, Ordering::Relaxed, |value| {
            value.checked_add(1)
        })
        .map_err(|_| RoomError::Unavailable)?
        + 1;
    crate::credentials::invite_code(sequence).map_err(|_| RoomError::Unavailable)
}

pub(crate) enum RoomControl {
    Start,
    Close,
    RotateInvite,
    Kick {
        target: PeerId,
        reason: String,
    },
    Lock(bool),
    Chat {
        target: Option<PeerId>,
        message: String,
    },
    Relay {
        action: Action,
        target: RelayTarget,
        payload: Bytes,
    },
}

#[derive(serde::Serialize)]
pub(crate) struct CreatedDirect {
    room_id: String,
    invite_code: String,
    join_token: String,
    token_ttl_seconds: u64,
}

pub(crate) struct JoinRequest {
    pub action: Action,
    pub request_id: std::num::NonZeroU32,
    pub session: Arc<()>,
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
    master_token: Option<String>,
    match_tokens: Vec<String>,
    player_tokens: HashMap<String, String>,
    bots: usize,
    registry: Weak<Mutex<Registry>>,
}

impl Registration {
    fn rotate_invite(&mut self) -> Result<String, RoomError> {
        let Key::Invite(old) = &mut self.key else {
            return Err(RoomError::ModeNotAllowed);
        };
        let registry = self.registry.upgrade().ok_or(RoomError::Unavailable)?;
        for _ in 0..4 {
            let code = next_invite_code()?;
            let mut registry = registry.lock().map_err(|_| RoomError::Unavailable)?;
            if registry.invites.contains_key(&code) || registry.started_invites.contains_key(&code)
            {
                continue;
            }
            registry.invites.remove(old);
            registry.invites.insert(code.clone(), self.id);
            *old = code.clone();
            return Ok(code);
        }
        Err(RoomError::Unavailable)
    }
    fn publish_reconnect(
        &self,
        peer: PeerId,
        previous: Option<&str>,
        current: &str,
        send: impl FnOnce() -> Result<(), RoomError>,
    ) -> Result<(), RoomError> {
        let registry = self.registry.upgrade().ok_or(RoomError::Unavailable)?;
        let mut registry = registry.lock().map_err(|_| RoomError::Unavailable)?;
        if registry.reconnect_tokens.contains_key(current) {
            return Err(RoomError::Unavailable);
        }
        send()?;
        if let Some(previous) = previous {
            registry.reconnect_tokens.remove(previous);
        }
        registry
            .reconnect_tokens
            .insert(current.to_owned(), (self.id, peer));
        Ok(())
    }

    fn revoke_reconnect(&self, token: &str) {
        if let Some(registry) = self.registry.upgrade() {
            registry
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .reconnect_tokens
                .remove(token);
        }
    }
    fn consume_player_token(&mut self, player: &str) {
        if let Some(token) = self.player_tokens.remove(player)
            && let Some(registry) = self.registry.upgrade()
        {
            let mut registry = registry.lock().unwrap_or_else(|error| error.into_inner());
            if let Some((_, player)) = registry.match_tokens.get_mut(&token) {
                *player = None;
            }
        }
    }
    fn update_counts(&self, players: usize) {
        if let Some(registry) = self.registry.upgrade() {
            let mut registry = registry.lock().unwrap_or_else(|error| error.into_inner());
            registry.counts.insert(
                self.id,
                RoomCounts {
                    active_matches: 1,
                    player_count: players,
                    bot_count: self.bots,
                },
            );
        }
    }
    fn consume_master_token(&mut self) {
        if let Some(token) = self.master_token.take()
            && let Some(registry) = self.registry.upgrade()
        {
            let mut registry = registry.lock().unwrap_or_else(|error| error.into_inner());
            registry.master_tokens.remove(&token);
        }
    }
    fn disable_invite(&self) {
        if let Key::Invite(code) = &self.key
            && let Some(registry) = self.registry.upgrade()
        {
            let mut registry = registry.lock().unwrap_or_else(|error| error.into_inner());
            self.key.remove(&mut registry, self.id);
            registry.started_invites.insert(code.clone(), self.id);
            if let Some(token) = &self.master_token {
                registry.master_tokens.remove(token);
            }
        }
    }
}

impl Drop for Registration {
    fn drop(&mut self) {
        if let Some(registry) = self.registry.upgrade() {
            let mut registry = registry.lock().unwrap_or_else(|error| error.into_inner());
            self.key.remove(&mut registry, self.id);
            if let Key::Invite(code) = &self.key {
                registry.started_invites.remove(code);
            }
            registry.rooms.remove(&self.id);
            registry.counts.remove(&self.id);
            registry
                .reconnect_tokens
                .retain(|_, (room, _)| *room != self.id);
            for token in &self.match_tokens {
                registry.match_tokens.remove(token);
            }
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
        self.join_inner(admission, outbound, None).await
    }

    pub(crate) async fn join_client(
        &self,
        admission: Admission,
        outbound: mpsc::Sender<Bytes>,
        request: JoinRequest,
    ) -> Result<PeerId, RoomError> {
        self.join_inner(admission, outbound, Some(request)).await
    }

    pub(crate) async fn reconnect(
        &self,
        peer: PeerId,
        token: String,
        outbound: mpsc::Sender<Bytes>,
        request: JoinRequest,
    ) -> Result<PeerId, RoomError> {
        self.request(|reply| Command::Reconnect {
            peer,
            token,
            outbound,
            request,
            reply,
        })
        .await?
    }

    pub(crate) async fn control(
        &self,
        peer: PeerId,
        session: Arc<()>,
        control: RoomControl,
    ) -> Result<Option<serde_json::Value>, RoomError> {
        self.request(|reply| Command::Control {
            peer,
            session,
            control,
            reply,
        })
        .await?
    }

    async fn join_inner(
        &self,
        admission: Admission,
        outbound: mpsc::Sender<Bytes>,
        request: Option<JoinRequest>,
    ) -> Result<PeerId, RoomError> {
        self.request(|reply| Command::Join {
            admission,
            outbound,
            request,
            reply,
        })
        .await?
    }

    pub async fn leave(&self, peer: PeerId) -> Result<(), RoomError> {
        self.request(|reply| Command::Leave { peer, reply }).await
    }

    pub(crate) async fn disconnect(&self, peer: PeerId, session: Arc<()>, permanent: bool) {
        let (reply, received) = oneshot::channel();
        if self
            .sender
            .send(Command::Disconnect {
                peer,
                session,
                permanent,
                reply,
            })
            .await
            .is_ok()
        {
            let _ = received.await;
        }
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

    pub(crate) async fn close_on_shutdown(&self) {
        let reason = CloseReason::ServerShutdown;
        let (reply, received) = oneshot::channel();
        if self
            .sender
            .send(Command::Close { reason, reply })
            .await
            .is_ok()
        {
            let _ = received.await;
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
