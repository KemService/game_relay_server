//! Binary transport and peer session entry points.

mod kcp;
mod session;
mod tcp;
mod websocket;

use bytes::Bytes;
use futures_util::{Sink, Stream};

pub(crate) use kcp::{MAX_MESSAGE_SIZE as KCP_MAX_MESSAGE_SIZE, kcp_session};
pub(crate) use session::{SessionLimits, run_peer};
pub(crate) use tcp::TcpTransport;
pub(crate) use websocket::WebSocketTransport;

pub enum TransportInput {
    Binary(Bytes),
    Activity,
    Closed { permanent: bool },
}

pub enum TransportOutput {
    Binary(Bytes),
    Close(u16),
    Ping,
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
