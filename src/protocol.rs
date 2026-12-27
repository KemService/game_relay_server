//! The Phase 1 binary wire protocol.

mod client;
mod server;

use serde::Serialize;

pub use client::{ClientFrame, Command, DecodeError, RelayTarget, decode_client};
pub use server::{
    ChatScope, CloseReason, EncodeError, Event, InviteCodeData, JoinReason, JoinSnapshot,
    LeaveReason, MasterAssignmentReason, MasterChangeReason, PlayerSnapshot, Response, RoomStage,
    RoomType, StartMatchData, encode_event, encode_pong, encode_relay, encode_response,
};

pub const SUBPROTOCOL: &str = "relay.v1";
pub const HEADER_SIZE: usize = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
#[repr(u8)]
pub enum Action {
    AuthJoin = 0x01,
    JoinDirectMaster = 0x02,
    JoinDirectGuest = 0x03,
    Reconnect = 0x04,
    CloseRoom = 0x14,
    KickPeer = 0x16,
    LockRoom = 0x18,
    UnlockRoom = 0x19,
    RotateInviteCode = 0x1B,
    StartMatch = 0x1D,
    UpdateUserData = 0x1F,
    RelayToMaster = 0x20,
    RelayToPeer = 0x21,
    RelayBroadcast = 0x22,
    RelayMulticast = 0x23,
    RelayPeerPrivate = 0x24,
    ChatBroadcast = 0x25,
    ChatPrivate = 0x26,
    Ping = 0x30,
}

impl Action {
    pub(crate) fn from_opcode(opcode: u8) -> Option<Self> {
        Some(match opcode {
            0x01 => Self::AuthJoin,
            0x02 => Self::JoinDirectMaster,
            0x03 => Self::JoinDirectGuest,
            0x04 => Self::Reconnect,
            0x14 => Self::CloseRoom,
            0x16 => Self::KickPeer,
            0x18 => Self::LockRoom,
            0x19 => Self::UnlockRoom,
            0x1B => Self::RotateInviteCode,
            0x1D => Self::StartMatch,
            0x1F => Self::UpdateUserData,
            0x20 => Self::RelayToMaster,
            0x21 => Self::RelayToPeer,
            0x22 => Self::RelayBroadcast,
            0x23 => Self::RelayMulticast,
            0x24 => Self::RelayPeerPrivate,
            0x25 => Self::ChatBroadcast,
            0x26 => Self::ChatPrivate,
            0x30 => Self::Ping,
            _ => return None,
        })
    }

    pub fn is_authentication(self) -> bool {
        matches!(
            self,
            Self::AuthJoin | Self::JoinDirectMaster | Self::JoinDirectGuest | Self::Reconnect
        )
    }

    pub fn is_relay(self) -> bool {
        matches!(
            self,
            Self::RelayToMaster
                | Self::RelayToPeer
                | Self::RelayBroadcast
                | Self::RelayMulticast
                | Self::RelayPeerPrivate
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ErrorCode {
    InvalidFrame,
    InvalidRequest,
    InvalidToken,
    TokenExpired,
    RoomNotFound,
    RoomFull,
    ModeNotAllowed,
    NotMaster,
    TargetNotFound,
    RateLimited,
    PacketTooLarge,
    ServerFull,
    InternalError,
    NotAuthenticated,
    UnsupportedVersion,
    RoomLocked,
    RoomNotReady,
    MatchAlreadyStarted,
    DirectRoomsDisabled,
    ServiceUnavailable,
}

impl ErrorCode {
    pub fn message(self) -> &'static str {
        match self {
            Self::InvalidFrame => "Invalid relay frame.",
            Self::InvalidRequest => "Invalid request.",
            Self::InvalidToken => "Invalid token.",
            Self::TokenExpired => "Token expired.",
            Self::RoomNotFound => "Room not found.",
            Self::RoomFull => "Room is full.",
            Self::ModeNotAllowed => "Operation is unavailable in this room mode.",
            Self::NotMaster => "Master role required.",
            Self::TargetNotFound => "Target peer is unavailable.",
            Self::RateLimited => "Rate limit exceeded.",
            Self::PacketTooLarge => "Relay frame exceeds the size limit.",
            Self::ServerFull => "Server is full.",
            Self::InternalError => "Internal error.",
            Self::NotAuthenticated => "Authentication required.",
            Self::UnsupportedVersion => "A supported WebSocket subprotocol is required.",
            Self::RoomLocked => "Room is locked.",
            Self::RoomNotReady => "Room is not ready.",
            Self::MatchAlreadyStarted => "Match already started.",
            Self::DirectRoomsDisabled => "Direct rooms are disabled.",
            Self::ServiceUnavailable => "Service is unavailable.",
        }
    }
}

#[derive(Serialize)]
pub struct ApiResult<T> {
    success: bool,
    error_code: Option<ErrorCode>,
    error_message: Option<&'static str>,
    data: Option<T>,
}

impl<T> ApiResult<T> {
    pub fn success(data: Option<T>) -> Self {
        Self {
            success: true,
            error_code: None,
            error_message: None,
            data,
        }
    }
}

impl ApiResult<()> {
    pub fn error(code: ErrorCode) -> Self {
        Self {
            success: false,
            error_code: Some(code),
            error_message: Some(code.message()),
            data: None,
        }
    }
}
