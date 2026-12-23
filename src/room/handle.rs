use std::sync::Arc;

use bytes::Bytes;
use tokio::{
    sync::{mpsc, oneshot},
    time::Instant,
};

use crate::protocol::CloseReason;

use super::{
    Admission, JoinRequest, PeerId, RoomControl, RoomError, RoomId, RoomSnapshot, RoomStage,
    actor::Command,
};

#[derive(Clone)]
pub struct RoomHandle {
    id: RoomId,
    sender: mpsc::Sender<Command>,
}

impl RoomHandle {
    pub(super) fn new(id: RoomId, sender: mpsc::Sender<Command>) -> Self {
        Self { id, sender }
    }

    pub fn id(&self) -> RoomId {
        self.id
    }

    pub async fn join(
        &self,
        admission: Admission,
        outbound: mpsc::Sender<Bytes>,
    ) -> Result<PeerId, RoomError> {
        self.join_inner(admission, outbound, None).await
    }

    pub(crate) async fn join_client(
        &self,
        admission: Admission,
        outbound: mpsc::Sender<Bytes>,
        request: JoinRequest,
    ) -> Result<PeerId, RoomError> {
        self.join_inner(admission, outbound, Some(request)).await
    }

    pub(crate) async fn reconnect(
        &self,
        peer: PeerId,
        token: String,
        outbound: mpsc::Sender<Bytes>,
        request: JoinRequest,
    ) -> Result<PeerId, RoomError> {
        self.request(|reply| Command::Reconnect {
            peer,
            token,
            outbound,
            request,
            reply,
        })
        .await?
    }

    pub(crate) async fn control(
        &self,
        peer: PeerId,
        session: Arc<()>,
        control: RoomControl,
    ) -> Result<Option<serde_json::Value>, RoomError> {
        self.request(|reply| Command::Control {
            peer,
            session,
            control,
            reply,
        })
        .await?
    }

    async fn join_inner(
        &self,
        admission: Admission,
        outbound: mpsc::Sender<Bytes>,
        request: Option<JoinRequest>,
    ) -> Result<PeerId, RoomError> {
        self.request(|reply| Command::Join {
            admission,
            outbound,
            request,
            reply,
        })
        .await?
    }

    pub async fn leave(&self, peer: PeerId) -> Result<(), RoomError> {
        self.request(|reply| Command::Leave { peer, reply }).await
    }

    pub(crate) async fn disconnect(&self, peer: PeerId, session: Arc<()>, permanent: bool) {
        let (reply, received) = oneshot::channel();
        if self
            .sender
            .send(Command::Disconnect {
                peer,
                session,
                permanent,
                reply,
            })
            .await
            .is_ok()
        {
            let _ = received.await;
        }
    }

    pub async fn start(&self, peer: PeerId) -> Result<Instant, RoomError> {
        self.request(|reply| Command::Start { peer, reply }).await?
    }

    pub async fn snapshot(&self) -> Result<RoomSnapshot, RoomError> {
        match self.request(Command::Snapshot).await {
            Err(RoomError::Closed) => Ok(RoomSnapshot {
                stage: RoomStage::Closed,
                peers: Vec::new(),
                started_at: None,
            }),
            result => result,
        }
    }

    pub async fn close(&self, reason: CloseReason) -> Result<(), RoomError> {
        match self.request(|reply| Command::Close { reason, reply }).await {
            Ok(()) | Err(RoomError::Closed) => Ok(()),
            Err(error) => Err(error),
        }
    }

    pub(crate) async fn close_on_shutdown(&self) {
        let reason = CloseReason::ServerShutdown;
        let (reply, received) = oneshot::channel();
        if self
            .sender
            .send(Command::Close { reason, reply })
            .await
            .is_ok()
        {
            let _ = received.await;
        }
    }

    async fn request<T>(
        &self,
        command: impl FnOnce(oneshot::Sender<T>) -> Command,
    ) -> Result<T, RoomError> {
        let (reply, received) = oneshot::channel();
        self.sender
            .try_send(command(reply))
            .map_err(|error| match error {
                mpsc::error::TrySendError::Full(_) => RoomError::Busy,
                mpsc::error::TrySendError::Closed(_) => RoomError::Closed,
            })?;
        received.await.map_err(|_| RoomError::Closed)
    }
}
