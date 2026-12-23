mod command;

use std::num::{NonZeroU16, NonZeroU32};

use bytes::Bytes;

use super::{Action, ErrorCode, HEADER_SIZE};
pub use command::Command;
use command::decode_command;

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
