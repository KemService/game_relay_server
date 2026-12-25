//! KCP transport over UDP: every KCP message is one Relay message.
//! Length 1 is a keepalive, length 2 is a close code, longer messages are Relay frames.
//! (Many KCP ports cannot deliver an empty message, hence 1 byte rather than TCP's 0.)

use std::{collections::VecDeque, io, net::SocketAddr, sync::Arc, time::Duration};

use ::kcp::Kcp;
use bytes::Bytes;
use futures_util::{Sink, SinkExt, Stream, stream};
use tokio::{
    net::UdpSocket,
    sync::mpsc,
    time::{Instant, sleep},
};
use tokio_util::sync::PollSender;

use super::{Transport, TransportError, TransportInput, TransportOutput};

pub(crate) const MTU: usize = 1400;
/// KCP splits a message into at most 127 fragments.
pub(crate) const MAX_MESSAGE_SIZE: usize = 127 * (MTU - ::kcp::KCP_OVERHEAD);
const WINDOW: u16 = 128;
/// Unacknowledged segments after which the Relay stops accepting new output.
const MAX_UNSENT: usize = 256;
/// Received messages the session may fall behind by before it is dropped.
const MAX_BACKLOG: usize = 512;
/// How long a finished session keeps retransmitting its last messages.
const LINGER: Duration = Duration::from_secs(1);

type Input = Result<TransportInput, TransportError>;

pub(crate) struct KcpTransport {
    input: mpsc::Receiver<Input>,
    output: mpsc::Sender<TransportOutput>,
}

impl Transport for KcpTransport {
    fn split(
        mut self,
    ) -> (
        impl Stream<Item = Input> + Send + Unpin,
        impl Sink<TransportOutput, Error = TransportError> + Send + Unpin,
    ) {
        let input = stream::poll_fn(move |context| self.input.poll_recv(context));
        let output = PollSender::new(self.output).sink_map_err(|_| TransportError::Disconnected);
        (input, output)
    }
}

/// Sends KCP segments to one peer.
struct Datagrams {
    socket: Arc<UdpSocket>,
    peer: SocketAddr,
}

impl io::Write for Datagrams {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        // A full socket buffer is ordinary packet loss: KCP retransmits.
        let _ = self.socket.try_send_to(data, self.peer);
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Owns the KCP state of one session and connects it to a [`KcpTransport`].
pub(crate) struct KcpDriver {
    kcp: Kcp<Datagrams>,
    datagrams: mpsc::Receiver<Bytes>,
    input: mpsc::Sender<Input>,
    output: mpsc::Receiver<TransportOutput>,
    max_packet_size: usize,
}

pub(crate) fn kcp_session(
    socket: Arc<UdpSocket>,
    peer: SocketAddr,
    conv: u32,
    datagrams: mpsc::Receiver<Bytes>,
    max_packet_size: usize,
) -> (KcpTransport, KcpDriver) {
    let mut kcp = Kcp::new(conv, Datagrams { socket, peer });
    // Low latency: 10 ms tick, fast resend after 2 skips, no congestion window.
    kcp.set_nodelay(true, 10, 2, true);
    kcp.set_wndsize(WINDOW, WINDOW);
    let (input_sender, input) = mpsc::channel(32);
    let (output, output_receiver) = mpsc::channel(32);
    let driver = KcpDriver {
        kcp,
        datagrams,
        input: input_sender,
        output: output_receiver,
        max_packet_size,
    };
    (KcpTransport { input, output }, driver)
}

impl KcpDriver {
    /// Runs until the session has dropped its transport or the peer is lost.
    pub(crate) async fn run(mut self) {
        let started = Instant::now();
        // KCP uses a wrapping millisecond clock.
        let clock = || started.elapsed().as_millis() as u32;
        let mut backlog = VecDeque::new();
        let mut backlog_bytes = 0;
        let max_backlog_bytes = self.max_packet_size.saturating_mul(4).max(256 * 1024);
        let mut closing = None;
        if self.kcp.update(clock()).is_err() {
            return;
        }
        loop {
            let now = clock();
            let wait = Duration::from_millis(u64::from(self.kcp.check(now)).max(1));
            tokio::select! {
                datagram = self.datagrams.recv() => {
                    let Some(datagram) = datagram else { return };
                    // Malformed segments are ignored like lost ones.
                    let _ = self.kcp.input(&datagram);
                    while let Ok(size) = self.kcp.peeksize() {
                        let oversized = size > self.max_packet_size;
                        let mut message = vec![0; size];
                        if self.kcp.recv(&mut message).is_err() {
                            return;
                        }
                        let message = if oversized {
                            Err(TransportError::PacketTooLarge)
                        } else {
                            decode(message.into())
                        };
                        backlog_bytes += size;
                        backlog.push_back((size, message));
                        if backlog.len() > MAX_BACKLOG || backlog_bytes > max_backlog_bytes {
                            return;
                        }
                    }
                }
                permit = self.input.reserve(), if !backlog.is_empty() => {
                    match (permit, backlog.pop_front()) {
                        (Ok(permit), Some((size, message))) => {
                            backlog_bytes -= size;
                            permit.send(message);
                        }
                        // The session no longer reads.
                        _ => {
                            backlog.clear();
                            backlog_bytes = 0;
                        }
                    }
                }
                Some(message) = self.output.recv(), if self.kcp.wait_snd() < MAX_UNSENT => {
                    if self.kcp.send(&encode(message)).is_err() {
                        return;
                    }
                }
                _ = sleep(wait) => {}
            }
            // `update` paces flushes; flushing here sends replies without waiting a tick.
            if self.kcp.update(clock()).is_err() || self.kcp.flush().is_err() {
                return;
            }
            // Checked here because a stalled peer stops `output` from being read.
            if closing.is_none() && self.output.is_closed() {
                closing = Some(Instant::now() + LINGER);
            }
            if self.kcp.is_dead_link()
                || closing.is_some_and(|deadline| {
                    Instant::now() >= deadline
                        || (self.output.is_empty() && self.kcp.wait_snd() == 0)
                })
            {
                return;
            }
        }
    }
}

fn decode(data: Bytes) -> Input {
    match *data {
        [] | [_] => Ok(TransportInput::Activity),
        [high, low] => Ok(TransportInput::Closed {
            permanent: u16::from_be_bytes([high, low]) == 1000,
        }),
        _ => Ok(TransportInput::Binary(data)),
    }
}

fn encode(output: TransportOutput) -> Bytes {
    match output {
        TransportOutput::Binary(data) => data,
        TransportOutput::Ping => Bytes::from_static(&[0]),
        TransportOutput::Close(code) => Bytes::copy_from_slice(&code.to_be_bytes()),
    }
}
