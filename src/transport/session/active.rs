use std::sync::Arc;

use bytes::Bytes;
use futures_util::{Sink, SinkExt, Stream, StreamExt};
use tokio::{
    sync::mpsc,
    time::{Instant, MissedTickBehavior, interval_at, sleep_until, timeout},
};

use crate::protocol::{
    Action, ApiResult, ClientFrame, Command, DecodeError, ErrorCode, Response, decode_client,
    encode_pong, encode_response,
};
use crate::room::{PeerId, RoomControl, RoomError, RoomHandle};

use super::{
    SessionEnd, SessionLimits, TransportError, TransportInput, TransportOutput, encode_rejection,
    send, uncorrelated,
};

pub(super) async fn run_authenticated(
    input: &mut (impl Stream<Item = Result<TransportInput, TransportError>> + Unpin),
    output: &mut (impl Sink<TransportOutput, Error = TransportError> + Unpin),
    queued: &mut mpsc::Receiver<Bytes>,
    attached: (&RoomHandle, PeerId, &Arc<()>),
    limits: SessionLimits,
) -> SessionEnd {
    let (room, peer, session) = attached;
    // The actor queues the authentication snapshot before acknowledging admission.
    let Ok(snapshot) = queued.try_recv() else {
        return SessionEnd::Close(1008);
    };
    if !send(output, TransportOutput::Binary(snapshot), limits).await {
        return SessionEnd::Disconnected;
    }
    let mut last_received = Instant::now();
    let first_ping = last_received + limits.ping_interval;
    let mut ping = interval_at(first_ping, limits.ping_interval);
    ping.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let mut last_frame = last_received;
    let rate = f64::from(limits.packets_per_sec);
    let burst = rate * 2.0;
    let mut tokens = burst;
    let mut dropped = 0;
    let mut violations = 0;
    loop {
        let Some(deadline) = last_received.checked_add(limits.idle_timeout) else {
            return SessionEnd::Close(1008);
        };
        let message = tokio::select! {
            _ = sleep_until(deadline) => return SessionEnd::Close(1008),
            _ = ping.tick() => {
                if !send(output, TransportOutput::Ping, limits).await {
                    return SessionEnd::Disconnected;
                }
                continue;
            }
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
        let mut close_after_reply = false;
        let packet = match message {
            Some(Ok(TransportInput::Binary(frame))) => {
                tokens = (tokens + last_received.duration_since(last_frame).as_secs_f64() * rate)
                    .min(burst);
                last_frame = last_received;
                if tokens < 1.0 {
                    dropped += 1;
                    if dropped >= limits.rate_limit_kick_after {
                        return SessionEnd::Close(1008);
                    }
                    if dropped == 1 {
                        let action = frame
                            .first()
                            .and_then(|&opcode| Action::from_opcode(opcode));
                        if let Some(packet) = encode_rejection(
                            DecodeError {
                                code: ErrorCode::RateLimited,
                                action,
                                request_id: None,
                            },
                            Some(peer),
                            limits,
                        ) && !send(output, TransportOutput::Binary(packet), limits).await
                        {
                            return SessionEnd::Disconnected;
                        }
                    }
                    continue;
                }
                tokens -= 1.0;
                match decode_client(frame, limits.max_packet_size) {
                    Ok(ClientFrame::Ping(nonce)) => encode_pong(nonce, limits.max_packet_size).ok(),
                    Ok(ClientFrame::Command {
                        action,
                        request_id,
                        data,
                    }) => {
                        let control = match (action, data) {
                            (Action::StartMatch, _) => Some(RoomControl::Start),
                            (Action::CloseRoom, _) => Some(RoomControl::Close),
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
                            (
                                _,
                                Command::Chat {
                                    target_peer_id,
                                    message,
                                },
                            ) => Some(RoomControl::Chat {
                                target: target_peer_id,
                                message,
                            }),
                            (
                                _,
                                Command::UpdateUserData {
                                    player_id,
                                    user_data,
                                },
                            ) => Some(RoomControl::UpdateUserData {
                                player_id,
                                user_data: user_data.into(),
                            }),
                            _ => None,
                        };
                        let result = match control {
                            Some(control) => room
                                .control(peer, Arc::clone(session), control)
                                .await
                                .map_err(command_error),
                            None if action.is_authentication() => Err(ErrorCode::InvalidRequest),
                            None => Err(ErrorCode::ServiceUnavailable),
                        };
                        if result == Err(ErrorCode::NotMaster) {
                            violations += 1;
                            close_after_reply = violations >= limits.max_protocol_violations;
                        }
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
                    Ok(ClientFrame::Relay {
                        action,
                        target,
                        payload,
                    }) => {
                        match room
                            .control(
                                peer,
                                Arc::clone(session),
                                RoomControl::Relay {
                                    action,
                                    target,
                                    payload,
                                },
                            )
                            .await
                        {
                            Ok(_) => None,
                            Err(error) => {
                                let code = command_error(error);
                                if code == ErrorCode::NotMaster {
                                    violations += 1;
                                    close_after_reply =
                                        violations >= limits.max_protocol_violations;
                                }
                                encode_rejection(uncorrelated(action, code), Some(peer), limits)
                            }
                        }
                    }
                    Err(error) => encode_rejection(error, Some(peer), limits),
                }
            }
            Some(Ok(TransportInput::Activity)) => {
                if !matches!(
                    timeout(limits.idle_timeout, output.flush()).await,
                    Ok(Ok(()))
                ) {
                    return SessionEnd::Disconnected;
                }
                continue;
            }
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
        if close_after_reply {
            return SessionEnd::Close(1008);
        }
    }
}

fn command_error(error: RoomError) -> ErrorCode {
    match error {
        RoomError::NotMaster => ErrorCode::NotMaster,
        RoomError::ModeNotAllowed => ErrorCode::ModeNotAllowed,
        RoomError::TargetNotFound => ErrorCode::TargetNotFound,
        RoomError::PacketTooLarge => ErrorCode::PacketTooLarge,
        RoomError::MatchAlreadyStarted => ErrorCode::MatchAlreadyStarted,
        RoomError::RoomNotReady => ErrorCode::RoomNotReady,
        RoomError::InvalidAdmission | RoomError::Closed => ErrorCode::NotAuthenticated,
        _ => ErrorCode::ServiceUnavailable,
    }
}
