//! UDP endpoint for KCP game clients.

use std::{
    collections::HashMap,
    io,
    net::SocketAddr,
    sync::{Arc, Mutex},
    time::Duration,
};

use bytes::Bytes;
use tokio::{
    net::UdpSocket,
    sync::{Notify, mpsc},
    task::JoinHandle,
    time::sleep,
};

use crate::transport::{kcp_session, run_peer};

use super::{PublicState, listeners::Kind};

/// `IKCP_CMD_PUSH`, the only segment that may open a session.
const PUSH: u8 = 81;

type Key = (SocketAddr, u32);
type Sessions = Arc<Mutex<HashMap<Key, mpsc::Sender<Bytes>>>>;

/// Removes a session from the routing table when its task ends.
struct Route {
    sessions: Sessions,
    key: Key,
    wake: Arc<Notify>,
}

impl Drop for Route {
    fn drop(&mut self) {
        lock(&self.sessions).remove(&self.key);
        self.wake.notify_one();
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Accepting,
    /// Only sessions that already exist are served.
    Draining,
    Closed,
}

struct Endpoint {
    state: Arc<PublicState>,
    socket: Arc<UdpSocket>,
    sessions: Sessions,
    phase: Arc<Mutex<Phase>>,
    wake: Arc<Notify>,
}

/// Controls one bound KCP socket.
pub(super) struct Handle {
    pub(super) port: u16,
    phase: Arc<Mutex<Phase>>,
    wake: Arc<Notify>,
    task: JoinHandle<()>,
}

impl Handle {
    pub(super) fn is_open(&self) -> bool {
        *phase(&self.phase) != Phase::Closed
    }

    pub(super) fn drain(&self) {
        let mut phase = phase(&self.phase);
        if *phase == Phase::Accepting {
            *phase = Phase::Draining;
        }
        self.wake.notify_one();
    }

    /// Accepts again, or returns `false` if the socket is already closing.
    pub(super) fn resume(&self) -> bool {
        let mut phase = phase(&self.phase);
        if *phase == Phase::Closed {
            return false;
        }
        *phase = Phase::Accepting;
        true
    }

    /// Waits until the socket of a closing endpoint has been released.
    pub(super) async fn closed(self) {
        let _ = self.task.await;
    }
}

/// Serves KCP peers in the same rooms as WebSocket peers.
pub(super) fn serve(state: Arc<PublicState>, socket: UdpSocket, port: u16) -> Handle {
    let phase = Arc::new(Mutex::new(Phase::Accepting));
    let wake = Arc::new(Notify::new());
    let endpoint = Endpoint {
        state,
        socket: Arc::new(socket),
        sessions: Sessions::default(),
        phase: Arc::clone(&phase),
        wake: Arc::clone(&wake),
    };
    Handle {
        port,
        phase,
        wake,
        task: tokio::spawn(endpoint.run()),
    }
}

fn phase(phase: &Mutex<Phase>) -> std::sync::MutexGuard<'_, Phase> {
    phase.lock().unwrap_or_else(|error| error.into_inner())
}

impl Endpoint {
    fn route(&self, peer: SocketAddr, datagram: &[u8]) {
        if datagram.len() < ::kcp::KCP_OVERHEAD {
            return;
        }
        let key = (peer, ::kcp::get_conv(datagram));
        let data = Bytes::copy_from_slice(datagram);
        let mut sessions = lock(&self.sessions);
        if let Some(session) = sessions.get(&key) {
            // A full queue drops the datagram and KCP retransmits it.
            let _ = session.try_send(data);
            return;
        }
        // Only the first data segment opens a session, so stragglers of a closed one do not.
        if datagram[4] != PUSH || ::kcp::get_sn(datagram) != 0 {
            return;
        }
        if !self.accepting() || !self.state.accepting(Kind::Kcp) {
            return;
        }
        let Some(generation) = self.generation() else {
            return;
        };
        let running = self.state.running();
        let settings = running.kcp;
        let Ok(permit) = Arc::clone(running.slots(Kind::Kcp)).try_acquire_owned() else {
            return;
        };
        let (sender, datagrams) = mpsc::channel(settings.datagram_queue_size);
        let _ = sender.try_send(data);
        sessions.insert(key, sender);
        drop(sessions);

        let limits = self.state.session_limits(settings.connection);
        let (transport, driver) = kcp_session(
            Arc::clone(&self.socket),
            peer,
            key.1,
            datagrams,
            limits.max_packet_size,
            settings,
        );
        let route = Route {
            sessions: Arc::clone(&self.sessions),
            key,
            wake: Arc::clone(&self.wake),
        };
        let state = Arc::clone(&self.state);
        tokio::spawn(async move {
            let _held = (permit, route);
            tokio::join!(
                driver.run(),
                run_peer(transport, limits, &state.rooms, generation)
            );
        });
    }

    fn accepting(&self) -> bool {
        *phase(&self.phase) == Phase::Accepting
    }

    /// Receives until the endpoint is draining and its last session has ended.
    async fn run(self) {
        let mut buffer = vec![0; usize::from(u16::MAX)];
        while !self.finished() {
            tokio::select! {
                received = self.socket.recv_from(&mut buffer) => match received {
                    Ok((length, peer)) => self.route(peer, &buffer[..length]),
                    // Windows reports an ICMP "port unreachable" this way.
                    Err(error) if error.kind() == io::ErrorKind::ConnectionReset => {}
                    Err(_) => sleep(Duration::from_millis(100)).await,
                },
                _ = self.wake.notified() => {}
            }
        }
    }

    /// Closing is decided under the lock, so `resume` cannot revive a dead socket.
    fn finished(&self) -> bool {
        let mut phase = phase(&self.phase);
        let finished = *phase == Phase::Draining && lock(&self.sessions).is_empty();
        if finished {
            *phase = Phase::Closed;
        }
        finished
    }

    /// The shutdown signal for a new session, or `None` while the Relay is stopped.
    fn generation(&self) -> Option<tokio::sync::watch::Receiver<()>> {
        let lifecycle = self
            .state
            .lifecycle
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        (!lifecycle.shutting_down && self.state.rooms.is_running())
            .then(|| self.state.sessions.subscribe())
    }
}

fn lock(sessions: &Sessions) -> std::sync::MutexGuard<'_, HashMap<Key, mpsc::Sender<Bytes>>> {
    sessions.lock().unwrap_or_else(|error| error.into_inner())
}
