use axum::extract::ws::{CloseFrame, Message, WebSocket};
use bytes::Bytes;
use futures_util::{Sink, SinkExt, Stream, StreamExt, future};
use tokio_tungstenite::tungstenite::Error as WebSocketError;

use super::{Transport, TransportError, TransportInput, TransportOutput};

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
                TransportOutput::Ping => Message::Ping(Bytes::new()),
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
