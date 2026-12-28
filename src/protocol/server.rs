use std::io::{self, Write};
use std::num::{NonZeroU16, NonZeroU32};

use bytes::Bytes;
use serde::Serialize;

use super::{Action, ApiResult, ErrorCode, HEADER_SIZE};

#[derive(Serialize)]
pub struct Response<T> {
    pub request_id: Option<NonZeroU32>,
    pub action: Option<Action>,
    #[serde(flatten)]
    pub outcome: ApiResult<T>,
}

impl Response<()> {
    pub fn error(request_id: Option<NonZeroU32>, action: Option<Action>, code: ErrorCode) -> Self {
        Self {
            request_id,
            action,
            outcome: ApiResult::error(code),
        }
    }
}

#[derive(Serialize)]
pub struct JoinSnapshot {
    pub room_id: String,
    pub room_type: RoomType,
    pub stage: RoomStage,
    pub peer_id: NonZeroU16,
    pub master_peer_id: Option<NonZeroU16>,
    pub players: Vec<PlayerSnapshot>,
    pub locked: bool,
    pub start_deadline_at: Option<String>,
    pub started_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub invite_code: Option<String>,
    pub reconnect_token: String,
}

#[derive(Serialize)]
pub struct PlayerSnapshot {
    pub peer_id: NonZeroU16,
    pub player_id: Option<String>,
    pub team: Option<i64>,
    pub connected: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RoomType {
    Direct,
    Matchmaking,
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RoomStage {
    WaitingForPlayers,
    InMatch,
}

#[derive(Serialize)]
pub struct InviteCodeData {
    pub invite_code: String,
}

#[derive(Serialize)]
pub struct StartMatchData {
    pub started_at: String,
}

#[derive(Serialize)]
#[serde(untagged)]
pub enum Event {
    PeerJoined {
        peer_id: NonZeroU16,
        player_id: Option<String>,
        team: Option<i64>,
        reason: JoinReason,
    },
    PeerLeft {
        peer_id: NonZeroU16,
        reason: LeaveReason,
    },
    MasterAssigned {
        master_peer_id: NonZeroU16,
        reason: MasterAssignmentReason,
    },
    MasterChanged {
        old_master_peer_id: NonZeroU16,
        master_peer_id: NonZeroU16,
        reason: MasterChangeReason,
    },
    RoomClosed {
        reason: CloseReason,
    },
    Kicked {
        master_peer_id: NonZeroU16,
        reason: String,
    },
    RoomLockChanged {
        locked: bool,
        master_peer_id: NonZeroU16,
    },
    InviteCodeChanged(InviteCodeData),
    MatchStarted(StartMatchData),
    ChatMessage {
        sender_peer_id: NonZeroU16,
        scope: ChatScope,
        message: String,
    },
    UserData {
        player_id: String,
        user_data: Option<serde_json::Value>,
        error_code: Option<ErrorCode>,
    },
}

impl Event {
    fn opcode(&self) -> u8 {
        match self {
            Self::PeerJoined { .. } => 0x10,
            Self::PeerLeft { .. } => 0x11,
            Self::MasterAssigned { .. } => 0x12,
            Self::MasterChanged { .. } => 0x13,
            Self::RoomClosed { .. } => 0x15,
            Self::Kicked { .. } => 0x17,
            Self::RoomLockChanged { .. } => 0x1A,
            Self::InviteCodeChanged(_) => 0x1C,
            Self::MatchStarted(_) => 0x1E,
            Self::ChatMessage { .. } => 0x27,
            Self::UserData { .. } => 0x28,
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
pub enum JoinReason {
    Joined,
    Reconnected,
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LeaveReason {
    Disconnected,
    Left,
    Kicked,
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MasterAssignmentReason {
    Preferred,
    FallbackTimeout,
    FirstJoined,
    Creator,
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MasterChangeReason {
    MasterLeft,
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CloseReason {
    MasterClosed,
    MasterLeft,
    EmptyTimeout,
    MaxDuration,
    ServerShutdown,
    JoinTimeout,
    StartTimeout,
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ChatScope {
    Room,
    Private,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EncodeError {
    PacketTooLarge,
    InvalidFrame,
    InvalidPayload,
}

pub fn encode_response<T: Serialize>(
    recipient: Option<NonZeroU16>,
    response: &Response<T>,
    max_packet_size: usize,
) -> Result<Bytes, EncodeError> {
    encode_json(
        0x06,
        recipient.map_or(0, NonZeroU16::get),
        response,
        max_packet_size,
    )
}

pub fn encode_event(event: &Event, max_packet_size: usize) -> Result<Bytes, EncodeError> {
    #[derive(Serialize)]
    struct Envelope<'a> {
        data: &'a Event,
    }
    encode_json(
        event.opcode(),
        0,
        &Envelope { data: event },
        max_packet_size,
    )
}

pub fn encode_relay(
    action: Action,
    sender: NonZeroU16,
    payload: &[u8],
    max_packet_size: usize,
) -> Result<Bytes, EncodeError> {
    if !action.is_relay() {
        return Err(EncodeError::InvalidFrame);
    }
    encode_binary(action as u8, sender.get(), payload, max_packet_size)
}

pub fn encode_pong(nonce: u64, max_packet_size: usize) -> Result<Bytes, EncodeError> {
    encode_binary(0x31, 0, &nonce.to_be_bytes(), max_packet_size)
}

fn encode_binary(
    opcode: u8,
    peer_id: u16,
    payload: &[u8],
    max: usize,
) -> Result<Bytes, EncodeError> {
    if max < HEADER_SIZE || payload.len() > max - HEADER_SIZE {
        return Err(EncodeError::PacketTooLarge);
    }
    let mut packet = Vec::with_capacity(HEADER_SIZE + payload.len());
    packet.extend_from_slice(&header(opcode, peer_id));
    packet.extend_from_slice(payload);
    Ok(packet.into())
}

fn encode_json(
    opcode: u8,
    peer_id: u16,
    payload: &impl Serialize,
    max: usize,
) -> Result<Bytes, EncodeError> {
    if max < HEADER_SIZE {
        return Err(EncodeError::PacketTooLarge);
    }
    let mut packet = PacketWriter {
        packet: Vec::from(header(opcode, peer_id)),
        max,
        overflow: false,
    };
    if serde_json::to_writer(&mut packet, payload).is_err() {
        return Err(if packet.overflow {
            EncodeError::PacketTooLarge
        } else {
            EncodeError::InvalidPayload
        });
    }
    Ok(packet.packet.into())
}

fn header(opcode: u8, peer_id: u16) -> [u8; HEADER_SIZE] {
    let [high, low] = peer_id.to_be_bytes();
    [opcode, high, low]
}

struct PacketWriter {
    packet: Vec<u8>,
    max: usize,
    overflow: bool,
}

impl Write for PacketWriter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() > self.max - self.packet.len() {
            self.overflow = true;
            return Err(io::Error::other("relay frame exceeds size limit"));
        }
        self.packet.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
