mod active;
mod admission;

use std::{sync::Arc, time::Duration};

use bytes::Bytes;
use futures_util::{Sink, SinkExt};
use tokio::{
    sync::{mpsc, watch},
    time::timeout,
};

use crate::{
    protocol::{Action, DecodeError, ErrorCode, Response, encode_response},
    room::{PeerId, RoomManager},
};

use super::{Transport, TransportError, TransportInput, TransportOutput};
use active::run_authenticated;
use admission::{authenticate, read_first};

#[derive(Clone, Copy)]
pub(crate) struct SessionLimits {
    pub max_packet_size: usize,
    pub outbound_capacity: usize,
    pub auth_timeout: Duration,
    pub idle_timeout: Duration,
    pub ping_interval: Duration,
    pub packets_per_sec: u32,
    pub rate_limit_kick_after: u32,
    pub max_protocol_violations: u32,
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
    mut generation: watch::Receiver<()>,
) {
    let (mut input, mut output) = transport.split();
    let session = Arc::new(());
    let (outbound, mut queued) = mpsc::channel(limits.outbound_capacity);
    let first = tokio::select! {
        biased;
        _ = generation.changed() => Ok(Err(SessionEnd::Close(1001))),
        result = timeout(limits.auth_timeout, read_first(&mut input, &mut output, limits)) => result,
    };
    let end = match first {
        Ok(Ok(frame)) => match authenticate(rooms, frame, outbound, Arc::clone(&session)).await {
            Ok((room, peer)) => {
                let end = tokio::select! {
                    biased;
                    _ = generation.changed() => SessionEnd::Close(1001),
                    result = run_authenticated(
                        &mut input,
                        &mut output,
                        &mut queued,
                        (&room, peer, &session),
                        limits,
                    ) => result,
                };
                room.disconnect(
                    peer,
                    session,
                    matches!(
                        end,
                        SessionEnd::PeerClosed { permanent: true } | SessionEnd::Close(1001)
                    ),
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
            // TCP has no acknowledgement; dropping the socket is enough.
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

fn uncorrelated(action: Action, code: ErrorCode) -> DecodeError {
    DecodeError {
        code,
        request_id: None,
        action: Some(action),
    }
}
