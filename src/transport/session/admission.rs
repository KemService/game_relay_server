use std::sync::Arc;

use bytes::Bytes;
use futures_util::{Sink, SinkExt, Stream, StreamExt};
use tokio::{sync::mpsc, time::timeout};

use crate::protocol::{Action, ClientFrame, Command, DecodeError, ErrorCode, decode_client};
use crate::room::{Admission, JoinRequest, PeerId, RoomError, RoomHandle, RoomManager};

use super::{
    SessionEnd, SessionLimits, TransportError, TransportInput, TransportOutput, uncorrelated,
};

pub(super) async fn read_first(
    input: &mut (impl Stream<Item = Result<TransportInput, TransportError>> + Unpin),
    output: &mut (impl Sink<TransportOutput, Error = TransportError> + Unpin),
    limits: SessionLimits,
) -> Result<Result<ClientFrame, DecodeError>, SessionEnd> {
    loop {
        let message = match timeout(limits.idle_timeout, input.next()).await {
            Ok(message) => message,
            Err(_) => return Err(SessionEnd::Close(1008)),
        };
        let frame = match message {
            Some(Ok(TransportInput::Binary(frame))) => frame,
            Some(Ok(TransportInput::Activity)) => {
                if !matches!(
                    timeout(limits.idle_timeout, output.flush()).await,
                    Ok(Ok(()))
                ) {
                    return Err(SessionEnd::Disconnected);
                }
                continue;
            }
            Some(Ok(TransportInput::Closed { permanent })) => {
                return Err(SessionEnd::PeerClosed { permanent });
            }
            None | Some(Err(TransportError::Disconnected)) => return Err(SessionEnd::Disconnected),
            Some(Err(error)) => {
                let code = match error {
                    TransportError::PacketTooLarge => ErrorCode::PacketTooLarge,
                    _ => ErrorCode::InvalidFrame,
                };
                return Ok(Err(DecodeError {
                    code,
                    request_id: None,
                    action: None,
                }));
            }
        };
        return Ok(decode_client(frame, limits.max_packet_size));
    }
}

pub(super) async fn authenticate(
    rooms: &RoomManager,
    frame: Result<ClientFrame, DecodeError>,
    outbound: mpsc::Sender<Bytes>,
    session: Arc<()>,
) -> Result<(RoomHandle, PeerId), DecodeError> {
    let (action, request_id, data) = match frame? {
        ClientFrame::Command {
            action,
            request_id,
            data,
        } => (action, request_id, data),
        ClientFrame::Relay { action, .. } => {
            return Err(uncorrelated(action, ErrorCode::NotAuthenticated));
        }
        ClientFrame::Ping(_) => {
            return Err(uncorrelated(Action::Ping, ErrorCode::NotAuthenticated));
        }
    };
    let reject = |code| DecodeError {
        code,
        action: Some(action),
        request_id: Some(request_id),
    };
    let request = JoinRequest {
        action,
        request_id,
        session,
    };
    if let Command::Reconnect { reconnect_token } = data {
        let (room, peer) = rooms
            .by_reconnect_token(&reconnect_token)
            .ok_or_else(|| reject(ErrorCode::InvalidToken))?;
        room.reconnect(peer, reconnect_token, outbound, request)
            .await
            .map_err(|error| {
                reject(match error {
                    RoomError::InvalidAdmission | RoomError::Closed => ErrorCode::InvalidToken,
                    _ => ErrorCode::ServiceUnavailable,
                })
            })?;
        return Ok((room, peer));
    }
    let (room, admission, missing) = match (action, data) {
        (Action::AuthJoin, Command::Join { join_token }) => {
            let (room, player_id) = rooms
                .by_match_token(&join_token)
                .ok_or_else(|| reject(ErrorCode::InvalidToken))?;
            (
                Some(room),
                Admission::Matchmaking { player_id },
                ErrorCode::InvalidToken,
            )
        }
        (Action::JoinDirectMaster, Command::Join { join_token }) => (
            rooms.by_master_token(&join_token),
            Admission::DirectMaster { join_token },
            ErrorCode::InvalidToken,
        ),
        (Action::JoinDirectGuest, Command::JoinGuest { invite_code }) => (
            Some(rooms.guest_room(&invite_code).map_err(|error| {
                reject(match error {
                    RoomError::MatchAlreadyStarted => ErrorCode::MatchAlreadyStarted,
                    _ => ErrorCode::RoomNotFound,
                })
            })?),
            Admission::DirectGuest { invite_code },
            ErrorCode::RoomNotFound,
        ),
        (action, _) if action.is_authentication() => {
            return Err(reject(ErrorCode::ServiceUnavailable));
        }
        _ => return Err(reject(ErrorCode::NotAuthenticated)),
    };
    let room = room.ok_or_else(|| reject(missing))?;
    let peer = room
        .join_client(admission, outbound, request)
        .await
        .map_err(|error| {
            reject(match error {
                RoomError::RoomNotReady => ErrorCode::RoomNotReady,
                RoomError::RoomLocked => ErrorCode::RoomLocked,
                RoomError::RoomFull => ErrorCode::RoomFull,
                RoomError::MatchAlreadyStarted => ErrorCode::MatchAlreadyStarted,
                RoomError::InvalidAdmission | RoomError::Closed => missing,
                _ => ErrorCode::ServiceUnavailable,
            })
        })?;
    Ok((room, peer))
}
