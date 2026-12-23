//! Binary transport and the pre-authentication peer session.

use std::{sync::Arc, time::Duration};

use axum::extract::ws::{CloseFrame, Message, WebSocket};
use bytes::Bytes;
use futures_util::{Sink, SinkExt, Stream, StreamExt, future};
use tokio::{
    sync::mpsc,
    time::{Instant, sleep_until, timeout},
};
use tokio_tungstenite::tungstenite::Error as WebSocketError;

use crate::protocol::{
    Action, ApiResult, ClientFrame, Command, DecodeError, ErrorCode, Response, decode_client,
    encode_pong, encode_response,
};
use crate::room::{
    Admission, JoinRequest, PeerId, RoomControl, RoomError, RoomHandle, RoomManager,
};

pub enum TransportInput {
    Binary(Bytes),
    Activity,
    Closed { permanent: bool },
}

pub enum TransportOutput {
    Binary(Bytes),
    Close(u16),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransportError {
    InvalidFrame,
    PacketTooLarge,
    Disconnected,
}

pub trait Transport {
    fn split(
        self,
    ) -> (
        impl Stream<Item = Result<TransportInput, TransportError>> + Send + Unpin,
        impl Sink<TransportOutput, Error = TransportError> + Send + Unpin,
    );
}

pub(crate) struct WebSocketTransport(pub WebSocket);

impl Transport for WebSocketTransport {
    fn split(
        self,
    ) -> (
        impl Stream<Item = Result<TransportInput, TransportError>> + Send + Unpin,
        impl Sink<TransportOutput, Error = TransportError> + Send + Unpin,
    ) {
        let (writer, reader) = self.0.split();
        let input = reader.map(|message| match message.map_err(ws_error)? {
            Message::Binary(data) => Ok(TransportInput::Binary(data)),
            Message::Ping(_) | Message::Pong(_) => Ok(TransportInput::Activity),
            Message::Close(frame) => Ok(TransportInput::Closed {
                permanent: frame.is_none_or(|frame| frame.code == 1000),
            }),
            Message::Text(_) => Err(TransportError::InvalidFrame),
        });
        let output = writer.sink_map_err(ws_error).with(|output| {
            future::ready(Ok(match output {
                TransportOutput::Binary(data) => Message::Binary(data),
                TransportOutput::Close(code) => Message::Close(Some(CloseFrame {
                    code,
                    reason: "".into(),
                })),
            }))
        });
        (input, output)
    }
}

fn ws_error(error: axum::Error) -> TransportError {
    match error.into_inner().downcast_ref::<WebSocketError>() {
        Some(WebSocketError::Capacity(_)) => TransportError::PacketTooLarge,
        Some(WebSocketError::Protocol(_) | WebSocketError::Utf8(_)) => TransportError::InvalidFrame,
        _ => TransportError::Disconnected,
    }
}

#[derive(Clone, Copy)]
pub(crate) struct SessionLimits {
    pub max_packet_size: usize,
    pub outbound_capacity: usize,
    pub auth_timeout: Duration,
    pub idle_timeout: Duration,
}

enum SessionEnd {
    Close(u16),
    PeerClosed { permanent: bool },
    Disconnected,
}

pub(crate) async fn run_peer(
    transport: impl Transport,
    limits: SessionLimits,
    rooms: &RoomManager,
) {
    let (mut input, mut output) = transport.split();
    let session = Arc::new(());
    let (outbound, mut queued) = mpsc::channel(limits.outbound_capacity);
    let first = timeout(limits.auth_timeout, read_first(&mut input, limits)).await;
    let end = match first {
        Ok(Ok(frame)) => match authenticate(rooms, frame, outbound, Arc::clone(&session)).await {
            Ok((room, peer)) => {
                let end = run_authenticated(
                    &mut input,
                    &mut output,
                    &mut queued,
                    (&room, peer, &session),
                    limits,
                )
                .await;
                room.disconnect(
                    peer,
                    session,
                    matches!(end, SessionEnd::PeerClosed { permanent: true }),
                )
                .await;
                end
            }
            Err(rejection) => {
                let close = if rejection.code == ErrorCode::PacketTooLarge {
                    1009
                } else {
                    1008
                };
                if let Some(packet) = encode_rejection(rejection, None, limits)
                    && !send(&mut output, TransportOutput::Binary(packet), limits).await
                {
                    SessionEnd::Disconnected
                } else {
                    SessionEnd::Close(close)
                }
            }
        },
        Ok(Err(end)) => end,
        Err(_) => SessionEnd::Close(1008),
    };
    match end {
        SessionEnd::Close(code) => {
            send(&mut output, TransportOutput::Close(code), limits).await;
        }
        SessionEnd::PeerClosed { .. } => {
            // The WebSocket stack queues the close acknowledgement while reading.
            let _ = timeout(limits.idle_timeout, output.flush()).await;
        }
        SessionEnd::Disconnected => {}
    }
}

async fn send(
    output: &mut (impl Sink<TransportOutput, Error = TransportError> + Unpin),
    message: TransportOutput,
    limits: SessionLimits,
) -> bool {
    matches!(
        timeout(limits.idle_timeout, output.send(message)).await,
        Ok(Ok(()))
    )
}

fn encode_rejection(
    rejection: DecodeError,
    peer: Option<PeerId>,
    limits: SessionLimits,
) -> Option<Bytes> {
    encode_response(
        peer,
        &Response::error(rejection.request_id, rejection.action, rejection.code),
        limits.max_packet_size,
    )
    .ok()
}

async fn read_first(
    input: &mut (impl Stream<Item = Result<TransportInput, TransportError>> + Unpin),
    limits: SessionLimits,
) -> Result<Result<ClientFrame, DecodeError>, SessionEnd> {
    loop {
        let message = match timeout(limits.idle_timeout, input.next()).await {
            Ok(message) => message,
            Err(_) => return Err(SessionEnd::Close(1008)),
        };
        let frame = match message {
            Some(Ok(TransportInput::Binary(frame))) => frame,
            Some(Ok(TransportInput::Activity)) => continue,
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

async fn authenticate(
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
            rooms.by_invite_code(&invite_code),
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

async fn run_authenticated(
    input: &mut (impl Stream<Item = Result<TransportInput, TransportError>> + Unpin),
    output: &mut (impl Sink<TransportOutput, Error = TransportError> + Unpin),
    queued: &mut mpsc::Receiver<Bytes>,
    attached: (&RoomHandle, PeerId, &Arc<()>),
    limits: SessionLimits,
) -> SessionEnd {
    let (room, peer, session) = attached;
    let mut last_received = Instant::now();
    loop {
        let Some(deadline) = last_received.checked_add(limits.idle_timeout) else {
            return SessionEnd::Close(1008);
        };
        let message = tokio::select! {
            biased;
            _ = sleep_until(deadline) => return SessionEnd::Close(1008),
            packet = queued.recv() => {
                let Some(packet) = packet else { return SessionEnd::Close(1000); };
                let kicked = packet.first() == Some(&0x17);
                if !send(output, TransportOutput::Binary(packet), limits).await {
                    return SessionEnd::Disconnected;
                }
                if kicked {
                    return SessionEnd::Close(4000);
                }
                continue;
            }
            message = input.next() => message,
        };
        last_received = Instant::now();
        let packet = match message {
            Some(Ok(TransportInput::Binary(frame))) => {
                match decode_client(frame, limits.max_packet_size) {
                    Ok(ClientFrame::Ping(nonce)) => encode_pong(nonce, limits.max_packet_size).ok(),
                    Ok(ClientFrame::Command {
                        action,
                        request_id,
                        data,
                    }) => {
                        let control = match (action, data) {
                            (Action::StartMatch, _) => Some(RoomControl::Start),
                            (Action::RotateInviteCode, _) => Some(RoomControl::RotateInvite),
                            (
                                Action::KickPeer,
                                Command::Kick {
                                    target_peer_id,
                                    reason,
                                },
                            ) => Some(RoomControl::Kick {
                                target: target_peer_id,
                                reason: reason.unwrap_or_default(),
                            }),
                            (Action::LockRoom, _) => Some(RoomControl::Lock(true)),
                            (Action::UnlockRoom, _) => Some(RoomControl::Lock(false)),
                            _ => None,
                        };
                        let result = match control {
                            Some(control) => room
                                .control(peer, Arc::clone(session), control)
                                .await
                                .map_err(|error| match error {
                                    RoomError::NotMaster => ErrorCode::NotMaster,
                                    RoomError::ModeNotAllowed => ErrorCode::ModeNotAllowed,
                                    RoomError::TargetNotFound => ErrorCode::TargetNotFound,
                                    RoomError::MatchAlreadyStarted => {
                                        ErrorCode::MatchAlreadyStarted
                                    }
                                    RoomError::InvalidAdmission | RoomError::Closed => {
                                        ErrorCode::NotAuthenticated
                                    }
                                    _ => ErrorCode::ServiceUnavailable,
                                }),
                            None if action.is_authentication() => Err(ErrorCode::InvalidRequest),
                            None => Err(ErrorCode::ServiceUnavailable),
                        };
                        match result {
                            Ok(data) => encode_response(
                                Some(peer),
                                &Response {
                                    request_id: Some(request_id),
                                    action: Some(action),
                                    outcome: ApiResult::success(data),
                                },
                                limits.max_packet_size,
                            )
                            .ok(),
                            Err(code) => encode_rejection(
                                DecodeError {
                                    code,
                                    action: Some(action),
                                    request_id: Some(request_id),
                                },
                                Some(peer),
                                limits,
                            ),
                        }
                    }
                    Ok(ClientFrame::Relay { action, .. }) => encode_rejection(
                        uncorrelated(action, ErrorCode::ServiceUnavailable),
                        Some(peer),
                        limits,
                    ),
                    Err(error) => encode_rejection(error, Some(peer), limits),
                }
            }
            Some(Ok(TransportInput::Activity)) => continue,
            Some(Ok(TransportInput::Closed { permanent })) => {
                return SessionEnd::PeerClosed { permanent };
            }
            Some(Err(TransportError::PacketTooLarge)) => return SessionEnd::Close(1009),
            Some(Err(TransportError::InvalidFrame)) => encode_rejection(
                DecodeError {
                    code: ErrorCode::InvalidFrame,
                    action: None,
                    request_id: None,
                },
                Some(peer),
                limits,
            ),
            None | Some(Err(TransportError::Disconnected)) => return SessionEnd::Disconnected,
        };
        if let Some(packet) = packet
            && !send(output, TransportOutput::Binary(packet), limits).await
        {
            return SessionEnd::Disconnected;
        }
    }
}

fn uncorrelated(action: Action, code: ErrorCode) -> DecodeError {
    DecodeError {
        code,
        request_id: None,
        action: Some(action),
    }
}
