use std::num::{NonZeroU16, NonZeroU32};

use bytes::Bytes;
use serde::{
    Deserialize, Deserializer,
    de::{DeserializeOwned, Error, IgnoredAny, MapAccess, Visitor},
};
use serde_json::value::RawValue;

use super::{Action, ErrorCode, HEADER_SIZE};

pub enum ClientFrame {
    Command {
        action: Action,
        request_id: NonZeroU32,
        data: Command,
    },
    Relay {
        action: Action,
        target: RelayTarget,
        payload: Bytes,
    },
    Ping(u64),
}

pub enum Command {
    Join {
        join_token: String,
    },
    JoinGuest {
        invite_code: String,
    },
    Reconnect {
        reconnect_token: String,
    },
    Kick {
        target_peer_id: NonZeroU16,
        reason: Option<String>,
    },
    Chat {
        target_peer_id: Option<NonZeroU16>,
        message: String,
    },
    Empty,
}

pub enum RelayTarget {
    Master,
    Peer(NonZeroU16),
    Broadcast,
    Multicast(Vec<NonZeroU16>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DecodeError {
    pub code: ErrorCode,
    pub action: Option<Action>,
    pub request_id: Option<NonZeroU32>,
}

pub fn decode_client(mut frame: Bytes, max_packet_size: usize) -> Result<ClientFrame, DecodeError> {
    let action = frame
        .first()
        .and_then(|&opcode| Action::from_opcode(opcode));
    let invalid_frame = DecodeError {
        code: ErrorCode::InvalidFrame,
        action,
        request_id: None,
    };
    if frame.len() > max_packet_size {
        return Err(DecodeError {
            code: ErrorCode::PacketTooLarge,
            ..invalid_frame
        });
    }
    if frame.len() < HEADER_SIZE {
        return Err(invalid_frame);
    }
    let action = action.ok_or(invalid_frame)?;
    let header = frame.split_to(HEADER_SIZE);
    let peer_id = u16::from_be_bytes([header[1], header[2]]);

    if action.is_relay() {
        return decode_relay(action, peer_id, frame).ok_or(invalid_frame);
    }
    if action == Action::Ping {
        let nonce = frame.as_ref().try_into().map_err(|_| invalid_frame)?;
        return Ok(ClientFrame::Ping(u64::from_be_bytes(nonce)));
    }

    decode_command(action, peer_id, &frame)
}

fn decode_relay(action: Action, peer_id: u16, mut payload: Bytes) -> Option<ClientFrame> {
    let target = match action {
        // The sender ID is obtained from the session when forwarding.
        Action::RelayToMaster => RelayTarget::Master,
        Action::RelayToPeer | Action::RelayPeerPrivate => {
            RelayTarget::Peer(NonZeroU16::new(peer_id)?)
        }
        Action::RelayBroadcast => RelayTarget::Broadcast,
        Action::RelayMulticast => {
            let count = usize::from(*payload.first()?);
            let end = 1 + count * 2;
            if payload.len() < end {
                return None;
            }
            let prefix = payload.split_to(end);
            let (pairs, _) = prefix[1..].as_chunks::<2>();
            let targets = pairs
                .iter()
                .map(|&pair| NonZeroU16::new(u16::from_be_bytes(pair)))
                .collect::<Option<Vec<_>>>()?;
            RelayTarget::Multicast(targets)
        }
        _ => return None,
    };
    Some(ClientFrame::Relay {
        action,
        target,
        payload,
    })
}

#[derive(Default)]
struct Request<'a> {
    request_id: Option<NonZeroU32>,
    data: Option<&'a RawValue>,
}

#[derive(Deserialize)]
#[serde(field_identifier, rename_all = "snake_case")]
enum RequestField {
    RequestId,
    Data,
    #[serde(other)]
    Other,
}

struct RequestVisitor<'a, 'de>(&'a mut Request<'de>);

impl<'de> Visitor<'de> for RequestVisitor<'_, 'de> {
    type Value = ();

    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("a relay request object")
    }

    fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<(), M::Error> {
        let mut has_id = false;
        while let Some(field) = map.next_key()? {
            match field {
                RequestField::RequestId => {
                    if has_id {
                        self.0.request_id = None;
                        return Err(M::Error::duplicate_field("request_id"));
                    }
                    has_id = true;
                    let id: &RawValue = map.next_value()?;
                    self.0.request_id = serde_json::from_str(id.get()).ok();
                }
                RequestField::Data => {
                    if self.0.data.is_some() {
                        return Err(M::Error::duplicate_field("data"));
                    }
                    self.0.data = Some(map.next_value()?);
                }
                RequestField::Other => {
                    map.next_value::<IgnoredAny>()?;
                }
            }
        }
        Ok(())
    }
}

fn decode_command(
    action: Action,
    peer_id: u16,
    payload: &[u8],
) -> Result<ClientFrame, DecodeError> {
    let mut error = DecodeError {
        code: ErrorCode::InvalidRequest,
        action: Some(action),
        request_id: None,
    };
    if !within_json_depth(payload) || first_json_byte(payload) != Some(b'{') {
        return Err(error);
    }
    let utf8 = std::str::from_utf8(payload).map_err(|_| error)?;
    let mut json = serde_json::Deserializer::from_str(utf8);
    let mut request = Request::default();
    let parsed = json
        .deserialize_map(RequestVisitor(&mut request))
        .and_then(|()| json.end());
    error.request_id = request.request_id;
    parsed.map_err(|_| error)?;
    if peer_id != 0 {
        return Err(DecodeError {
            code: ErrorCode::InvalidFrame,
            ..error
        });
    }
    let request_id = error.request_id.ok_or(error)?;
    let data = request.data.ok_or(error)?;
    let command = decode_data(action, data).ok_or(error)?;
    Ok(ClientFrame::Command {
        action,
        request_id,
        data: command,
    })
}

fn decode_data(action: Action, data: &RawValue) -> Option<Command> {
    Some(match action {
        Action::AuthJoin | Action::JoinDirectMaster => {
            let Join {
                join_token: Text(join_token),
            } = object(data)?;
            Command::Join { join_token }
        }
        Action::JoinDirectGuest => {
            let Guest {
                invite_code: Text(invite_code),
            } = object(data)?;
            Command::JoinGuest { invite_code }
        }
        Action::Reconnect => {
            let Reconnect {
                reconnect_token: Text(reconnect_token),
            } = object(data)?;
            Command::Reconnect { reconnect_token }
        }
        Action::KickPeer => {
            let Kick {
                target_peer_id,
                reason,
            } = object(data)?;
            Command::Kick {
                target_peer_id,
                reason: reason.map(|Text(reason)| reason),
            }
        }
        Action::ChatBroadcast => {
            let Chat {
                message: Text(message),
            } = object(data)?;
            Command::Chat {
                target_peer_id: None,
                message,
            }
        }
        Action::ChatPrivate => {
            let PrivateChat {
                target_peer_id,
                message: Text(message),
            } = object(data)?;
            Command::Chat {
                target_peer_id: Some(target_peer_id),
                message,
            }
        }
        Action::CloseRoom
        | Action::LockRoom
        | Action::UnlockRoom
        | Action::RotateInviteCode
        | Action::StartMatch => {
            let Empty {} = object(data)?;
            Command::Empty
        }
        _ => return None,
    })
}

fn object<T: DeserializeOwned>(data: &RawValue) -> Option<T> {
    if data.get().starts_with('{') {
        serde_json::from_str(data.get()).ok()
    } else {
        None
    }
}

fn first_json_byte(bytes: &[u8]) -> Option<u8> {
    bytes
        .iter()
        .copied()
        .find(|byte| !matches!(byte, b' ' | b'\t' | b'\r' | b'\n'))
}

fn within_json_depth(bytes: &[u8]) -> bool {
    let mut depth = 0usize;
    let mut in_string = false;
    let mut escaped = false;
    for &byte in bytes {
        if in_string {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == b'"' {
                in_string = false;
            }
        } else {
            match byte {
                b'"' => in_string = true,
                b'{' | b'[' => {
                    depth += 1;
                    if depth > 16 {
                        return false;
                    }
                }
                b'}' | b']' => depth = depth.saturating_sub(1),
                _ => {}
            }
        }
    }
    true
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Join {
    join_token: Text<1024, false>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Guest {
    invite_code: Text<25, false>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Reconnect {
    reconnect_token: Text<1024, false>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Kick {
    target_peer_id: NonZeroU16,
    #[serde(default, deserialize_with = "optional_reason")]
    reason: Option<Text<256, true>>,
}

fn optional_reason<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Text<256, true>>, D::Error> {
    Text::deserialize(deserializer).map(Some)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Chat {
    message: Text<2048, true>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PrivateChat {
    target_peer_id: NonZeroU16,
    message: Text<2048, true>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Empty {}

struct Text<const MAX: usize, const ALLOW_EMPTY: bool>(String);

impl<'de, const MAX: usize, const ALLOW_EMPTY: bool> Deserialize<'de> for Text<MAX, ALLOW_EMPTY> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_str(TextVisitor)
    }
}

struct TextVisitor<const MAX: usize, const ALLOW_EMPTY: bool>;

impl<'de, const MAX: usize, const ALLOW_EMPTY: bool> Visitor<'de>
    for TextVisitor<MAX, ALLOW_EMPTY>
{
    type Value = Text<MAX, ALLOW_EMPTY>;

    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "a string of at most {MAX} UTF-8 bytes")
    }

    fn visit_str<E: Error>(self, text: &str) -> Result<Self::Value, E> {
        if text.len() > MAX || (!ALLOW_EMPTY && text.is_empty()) {
            return Err(E::custom("invalid string length"));
        }
        Ok(Text(text.to_owned()))
    }
}
