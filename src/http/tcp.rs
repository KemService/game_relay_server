//! Accept loop for raw TCP game clients.

use std::{future::Future, io, sync::Arc, time::Duration};

use tokio::{
    net::{TcpListener, TcpStream},
    time::sleep,
};

use crate::transport::{TcpTransport, run_peer};

use super::{PublicState, Relay};

impl Relay {
    /// Serves TCP peers in the same rooms and connection limit as WebSocket peers.
    pub fn serve_tcp(
        &self,
        listener: TcpListener,
    ) -> impl Future<Output = io::Result<()>> + Send + 'static + use<> {
        let state = Arc::clone(&self.0);
        async move {
            loop {
                match listener.accept().await {
                    Ok((stream, _)) => admit(&state, stream),
                    // Usually descriptor exhaustion; back off instead of spinning.
                    Err(_) => sleep(Duration::from_millis(100)).await,
                }
            }
        }
    }
}

/// Starts a session, or drops the socket when the Relay cannot take it.
fn admit(state: &Arc<PublicState>, stream: TcpStream) {
    let generation = {
        let lifecycle = state
            .lifecycle
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if lifecycle.shutting_down || !state.rooms.is_running() {
            return;
        }
        state.sessions.subscribe()
    };
    let Ok(permit) = Arc::clone(&state.connections).try_acquire_owned() else {
        return;
    };
    let limits = state.session_limits();
    let state = Arc::clone(state);
    tokio::spawn(async move {
        let _permit = permit;
        let transport = TcpTransport {
            stream,
            max_packet_size: limits.max_packet_size,
        };
        run_peer(transport, limits, &state.rooms, generation).await;
    });
}
