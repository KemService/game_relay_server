//! Binary transport and the pre-authentication peer session.

use std::time::Duration;

use axum::extract::ws::{CloseFrame, Message, WebSocket};
use bytes::Bytes;
use futures_util::{Sink, SinkExt, Stream, StreamExt, future};
use tokio::{sync::mpsc, time::timeout};
use tokio_tungstenite::tungstenite::Error as WebSocketError;

use crate::protocol::{
    Action, ClientFrame, DecodeError, ErrorCode, Response, decode_client, encode_response,
};

pub enum TransportInput {
    Binary(Bytes),
    Activity,
    Closed,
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
            Message::Close(_) => Ok(TransportInput::Closed),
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
    PeerClosed,
    Disconnected,
}

pub(crate) async fn run_peer(transport: impl Transport, limits: SessionLimits) {
    let (mut input, mut output) = transport.split();
    let (outbound, mut queued) = mpsc::channel(limits.outbound_capacity);

    let (end, sent) = tokio::join!(
        async move {
            let auth = timeout(limits.auth_timeout, read_first(&mut input, limits)).await;
            let rejection = match auth {
                Ok(Ok(rejection)) => rejection,
                Ok(Err(end)) => return end,
                Err(_) => return SessionEnd::Close(1008),
            };
            if let Ok(packet) = encode_response(
                None,
                &Response::error(rejection.request_id, rejection.action, rejection.code),
                limits.max_packet_size,
            ) {
                let _ = outbound.try_send(packet);
            }
            SessionEnd::Close(if rejection.code == ErrorCode::PacketTooLarge {
                1009
            } else {
                1008
            })
        },
        async {
            while let Some(packet) = queued.recv().await {
                if !matches!(
                    timeout(
                        limits.idle_timeout,
                        output.send(TransportOutput::Binary(packet))
                    )
                    .await,
                    Ok(Ok(()))
                ) {
                    return false;
                }
            }
            true
        }
    );

    if sent {
        match end {
            SessionEnd::Close(code) => {
                let _ = timeout(
                    limits.idle_timeout,
                    output.send(TransportOutput::Close(code)),
                )
                .await;
            }
            SessionEnd::PeerClosed => {
                // The WebSocket stack queues the close acknowledgement while reading.
                let _ = timeout(limits.idle_timeout, output.flush()).await;
            }
            SessionEnd::Disconnected => {}
        }
    }
}

async fn read_first(
    input: &mut (impl Stream<Item = Result<TransportInput, TransportError>> + Unpin),
    limits: SessionLimits,
) -> Result<DecodeError, SessionEnd> {
    loop {
        let message = match timeout(limits.idle_timeout, input.next()).await {
            Ok(message) => message,
            Err(_) => return Err(SessionEnd::Close(1008)),
        };
        let frame = match message {
            Some(Ok(TransportInput::Binary(frame))) => frame,
            Some(Ok(TransportInput::Activity)) => continue,
            Some(Ok(TransportInput::Closed)) => return Err(SessionEnd::PeerClosed),
            None | Some(Err(TransportError::Disconnected)) => return Err(SessionEnd::Disconnected),
            Some(Err(error)) => {
                let code = match error {
                    TransportError::PacketTooLarge => ErrorCode::PacketTooLarge,
                    _ => ErrorCode::InvalidFrame,
                };
                return Ok(DecodeError {
                    code,
                    request_id: None,
                    action: None,
                });
            }
        };
        return Ok(match decode_client(frame, limits.max_packet_size) {
            Ok(ClientFrame::Command {
                action, request_id, ..
            }) => DecodeError {
                code: if action.is_authentication() {
                    // Room admission is installed in the subsequent steps.
                    ErrorCode::ServiceUnavailable
                } else {
                    ErrorCode::NotAuthenticated
                },
                request_id: Some(request_id),
                action: Some(action),
            },
            Ok(ClientFrame::Relay { action, .. }) => unauthenticated(action),
            Ok(ClientFrame::Ping(_)) => unauthenticated(Action::Ping),
            Err(error) => error,
        });
    }
}

fn unauthenticated(action: Action) -> DecodeError {
    DecodeError {
        code: ErrorCode::NotAuthenticated,
        request_id: None,
        action: Some(action),
    }
}
