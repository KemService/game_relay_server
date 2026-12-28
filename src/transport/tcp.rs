//! Raw TCP transport: every message is a `u32` big-endian length plus that many bytes.
//! Length 0 is a keepalive, length 2 is a close code, longer messages are Relay frames.

use std::io;

use bytes::Bytes;
use futures_util::{Sink, SinkExt, Stream, StreamExt, future};
use tokio::net::TcpStream;
use tokio_util::codec::{
    FramedRead, FramedWrite, LengthDelimitedCodec, length_delimited::LengthDelimitedCodecError,
};

use super::{Transport, TransportError, TransportInput, TransportOutput};

pub(crate) struct TcpTransport {
    pub stream: TcpStream,
    pub max_packet_size: usize,
    pub nodelay: bool,
}

impl Transport for TcpTransport {
    fn split(
        self,
    ) -> (
        impl Stream<Item = Result<TransportInput, TransportError>> + Send + Unpin,
        impl Sink<TransportOutput, Error = TransportError> + Send + Unpin,
    ) {
        // Without Nagle, small gameplay packets do not wait; failure only costs latency.
        let _ = self.stream.set_nodelay(self.nodelay);
        let codec = LengthDelimitedCodec::builder()
            .max_frame_length(self.max_packet_size)
            .new_codec();
        let (reader, writer) = self.stream.into_split();
        // The codec rejects an oversized length before buffering its body.
        let input = FramedRead::new(reader, codec.clone()).map(|message| {
            let data = message.map_err(tcp_error)?.freeze();
            match *data {
                [] => Ok(TransportInput::Activity),
                [_] => Err(TransportError::InvalidFrame),
                [high, low] => Ok(TransportInput::Closed {
                    permanent: u16::from_be_bytes([high, low]) == 1000,
                }),
                _ => Ok(TransportInput::Binary(data)),
            }
        });
        let writer = FramedWrite::new(writer, codec);
        let output = SinkExt::<Bytes>::sink_map_err(writer, tcp_error).with(|output| {
            future::ready(Ok(match output {
                TransportOutput::Binary(data) => data,
                TransportOutput::Ping => Bytes::new(),
                TransportOutput::Close(code) => Bytes::copy_from_slice(&code.to_be_bytes()),
            }))
        });
        (input, output)
    }
}

fn tcp_error(error: io::Error) -> TransportError {
    if error
        .get_ref()
        .is_some_and(|inner| inner.is::<LengthDelimitedCodecError>())
    {
        TransportError::PacketTooLarge
    } else {
        TransportError::Disconnected
    }
}
