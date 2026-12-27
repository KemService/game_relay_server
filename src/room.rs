//! Shared room allocation and serialized room lifecycle.

mod actor;
mod handle;
mod manager;

use std::{fmt, num::NonZeroU16, sync::Arc};

use bytes::Bytes;
use tokio::time::Instant;

use crate::protocol::{Action, RelayTarget};

pub use handle::RoomHandle;
pub use manager::RoomManager;
use manager::{Key, Registration};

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

#[derive(Clone, serde::Serialize)]
pub(crate) struct AcceptedMatch {
    pub client_host: String,
    pub client_port: u16,
    pub token_ttl_seconds: u64,
}

pub(crate) struct MatchMember {
    pub player_id: Option<String>,
    pub team: i64,
    pub preferred: bool,
    pub token: String,
    pub user_data: Option<serde_json::Value>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RoomCounts {
    pub active_matches: usize,
    pub player_count: usize,
    pub bot_count: usize,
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
    UpdateUserData {
        player_id: String,
        user_data: serde_json::Value,
    },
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
