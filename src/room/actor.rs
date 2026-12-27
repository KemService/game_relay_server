mod admission;
mod lifecycle;
mod messaging;
mod user_data;

use std::{
    collections::{BTreeMap, HashMap, VecDeque},
    future::pending,
    num::NonZeroU16,
    sync::Arc,
    time::Duration,
};

use bytes::Bytes;
use time::{OffsetDateTime, format_description::well_known::Rfc3339};
use tokio::{
    sync::{mpsc, oneshot},
    time::{Instant, sleep_until},
};

use crate::{
    config::AdminConfig,
    protocol::{CloseReason, ErrorCode, Event, LeaveReason, encode_event},
    user_data::{Loaded, UserDataHub},
};

pub(in crate::room) use user_data::RoomUserData;

use super::{
    Admission, JoinRequest, PeerId, Registration, RoomControl, RoomError, RoomSnapshot, RoomStage,
};

pub(super) enum Mode {
    Direct {
        limit: NonZeroU16,
        master: Option<PeerId>,
    },
    Matchmaking {
        remaining: HashMap<String, i64>,
        count: usize,
        preferred: Option<String>,
        master: Option<PeerId>,
    },
}

pub(super) enum Command {
    Join {
        admission: Admission,
        outbound: mpsc::Sender<Bytes>,
        request: Option<JoinRequest>,
        reply: oneshot::Sender<Result<PeerId, RoomError>>,
    },
    Leave {
        peer: PeerId,
        reply: oneshot::Sender<()>,
    },
    Disconnect {
        peer: PeerId,
        session: Arc<()>,
        permanent: bool,
        reply: oneshot::Sender<()>,
    },
    Reconnect {
        peer: PeerId,
        token: String,
        outbound: mpsc::Sender<Bytes>,
        request: JoinRequest,
        reply: oneshot::Sender<Result<PeerId, RoomError>>,
    },
    Control {
        peer: PeerId,
        session: Arc<()>,
        control: RoomControl,
        reply: oneshot::Sender<Result<Option<serde_json::Value>, RoomError>>,
    },
    Start {
        peer: PeerId,
        reply: oneshot::Sender<Result<Instant, RoomError>>,
    },
    Snapshot(oneshot::Sender<RoomSnapshot>),
    Close {
        reason: CloseReason,
        reply: oneshot::Sender<()>,
    },
}

pub(super) struct Deadlines {
    join_at: Option<Instant>,
    start_at: Option<Instant>,
    max_duration_at: Option<Instant>,
    empty_at: Option<Instant>,
    direct_start_delay: Duration,
    max_duration: Option<Duration>,
    empty_delay: Duration,
    master_delay: Duration,
    reconnect_grace: Duration,
    wire_start_at: Option<String>,
}

impl Deadlines {
    pub(super) fn new(
        now: Instant,
        mode: &Mode,
        admin: AdminConfig,
        empty_delay: Duration,
        master_delay: Duration,
        reconnect_grace: Duration,
    ) -> Result<Self, RoomError> {
        let (join, start) = match mode {
            Mode::Direct { .. } => (admin.direct_master_join_timeout_sec, None),
            Mode::Matchmaking { .. } => (
                admin.matchmaking_join_token_ttl_sec,
                Some(until(
                    now,
                    Duration::from_secs(admin.matchmaking_match_start_timeout_sec),
                )?),
            ),
        };
        let direct_start_delay = Duration::from_secs(admin.direct_match_start_timeout_sec);
        let max_duration = (admin.room_max_duration_sec != 0)
            .then(|| Duration::from_secs(admin.room_max_duration_sec));
        until(now, direct_start_delay)?;
        if let Some(duration) = max_duration {
            until(now, duration)?;
        }
        until(now, empty_delay)?;
        Ok(Self {
            join_at: Some(until(now, Duration::from_secs(join))?),
            start_at: start,
            max_duration_at: None,
            empty_at: None,
            direct_start_delay,
            max_duration,
            empty_delay,
            master_delay,
            reconnect_grace,
            wire_start_at: start
                .map(|at| wire_time(at.saturating_duration_since(now)))
                .transpose()?,
        })
    }

    fn next(&self) -> Option<(Instant, CloseReason)> {
        [
            (self.join_at, CloseReason::JoinTimeout),
            (self.start_at, CloseReason::StartTimeout),
            (self.max_duration_at, CloseReason::MaxDuration),
            (self.empty_at, CloseReason::EmptyTimeout),
        ]
        .into_iter()
        .filter_map(|(at, reason)| at.map(|at| (at, reason)))
        .min_by_key(|(at, _)| *at)
    }

    fn match_end(&self, now: Instant) -> Result<Option<Instant>, RoomError> {
        self.max_duration
            .map(|duration| until(now, duration))
            .transpose()
    }
}

fn until(now: Instant, delay: Duration) -> Result<Instant, RoomError> {
    if delay.is_zero() {
        return Err(RoomError::InvalidAllocation);
    }
    now.checked_add(delay).ok_or(RoomError::InvalidAllocation)
}

fn wire_time(delay: Duration) -> Result<String, RoomError> {
    let delay = time::Duration::try_from(delay).map_err(|_| RoomError::Unavailable)?;
    OffsetDateTime::now_utc()
        .checked_add(delay)
        .ok_or(RoomError::Unavailable)?
        .format(&Rfc3339)
        .map_err(|_| RoomError::Unavailable)
}

pub(super) struct Actor {
    registration: Registration,
    mode: Mode,
    stage: RoomStage,
    deadlines: Deadlines,
    peers: BTreeMap<PeerId, mpsc::Sender<Bytes>>,
    sessions: BTreeMap<PeerId, Arc<()>>,
    reserved: BTreeMap<PeerId, Instant>,
    player_details: BTreeMap<PeerId, (String, i64)>,
    reconnect_tokens: BTreeMap<PeerId, String>,
    start_deadline_at: Option<String>,
    last_peer_id: u16,
    started_at: Option<Instant>,
    wire_started_at: Option<String>,
    max_packet_size: usize,
    master_deadline: Option<Instant>,
    pending_master: Option<PeerId>,
    locked: bool,
    pre_master: VecDeque<(PeerId, Bytes)>,
    pre_master_capacity: usize,
    hub: Arc<UserDataHub>,
    user_data: Option<RoomUserData>,
}

impl Actor {
    pub(super) fn new(
        registration: Registration,
        mode: Mode,
        deadlines: Deadlines,
        max_packet_size: usize,
        pre_master_capacity: usize,
        hub: Arc<UserDataHub>,
        user_data: Option<RoomUserData>,
    ) -> Self {
        let mut deadlines = deadlines;
        let start_deadline_at = deadlines.wire_start_at.take();
        Self {
            registration,
            mode,
            stage: RoomStage::WaitingForFirstJoin,
            deadlines,
            peers: BTreeMap::new(),
            sessions: BTreeMap::new(),
            reserved: BTreeMap::new(),
            player_details: BTreeMap::new(),
            reconnect_tokens: BTreeMap::new(),
            start_deadline_at,
            last_peer_id: 0,
            started_at: None,
            wire_started_at: None,
            max_packet_size,
            master_deadline: None,
            pending_master: None,
            locked: false,
            pre_master: VecDeque::new(),
            pre_master_capacity,
            hub,
            user_data,
        }
    }

    pub(super) async fn run(mut self, mut inbox: mpsc::Receiver<Command>) {
        let (reason, close_reply, expired_command) = loop {
            let next = self.deadlines.next();
            let grace = self.reserved.values().copied().min();
            let command = tokio::select! {
                biased;
                reason = wait_until(next) => break (reason, None, None),
                () = wait_for_master(grace) => {
                    if let Some(reason) = self.expire_grace(Instant::now()) {
                        break (reason, None, None);
                    }
                    self.flush_master(Instant::now());
                    continue;
                }
                () = wait_for_master(self.master_deadline) => {
                    let now = Instant::now();
                    self.assign_fallback(now);
                    self.flush_master(now);
                    continue;
                }
                Some((player, result)) = next_load(&mut self.user_data) => {
                    self.user_data_loaded(player, result, Instant::now());
                    continue;
                }
                command = inbox.recv() => command,
            };
            let now = Instant::now();
            if let Some((deadline, reason)) = self.deadlines.next()
                && now >= deadline
            {
                break (reason, None, command);
            }
            if grace.is_some_and(|deadline| now >= deadline)
                && let Some(reason) = self.expire_grace(now)
            {
                break (reason, None, command);
            }
            if self.master_deadline.is_some_and(|deadline| now >= deadline) {
                self.assign_fallback(now);
            }
            match command {
                Some(Command::Join {
                    admission,
                    outbound,
                    request,
                    reply,
                }) => {
                    if !reply.is_closed()
                        && let Err(Ok(peer)) =
                            reply.send(self.join(admission, outbound, request, now))
                        && let Some(reason) = self.leave(peer, now)
                    {
                        break (reason, None, None);
                    }
                }
                Some(Command::Leave { peer, reply }) => {
                    if let Some(reason) = self.leave(peer, now) {
                        break (reason, Some(reply), None);
                    }
                    let _ = reply.send(());
                }
                Some(Command::Disconnect {
                    peer,
                    session,
                    permanent,
                    reply,
                }) => {
                    if self
                        .sessions
                        .get(&peer)
                        .is_some_and(|active| Arc::ptr_eq(active, &session))
                    {
                        if permanent {
                            if let Some(reason) = self.leave(peer, now) {
                                break (reason, Some(reply), None);
                            }
                            self.broadcast(
                                Event::PeerLeft {
                                    peer_id: peer,
                                    reason: LeaveReason::Left,
                                },
                                None,
                                now,
                            );
                        } else if self.detach(peer, now) {
                            self.broadcast(
                                Event::PeerLeft {
                                    peer_id: peer,
                                    reason: LeaveReason::Disconnected,
                                },
                                None,
                                now,
                            );
                        }
                    }
                    let _ = reply.send(());
                }
                Some(Command::Reconnect {
                    peer,
                    token,
                    outbound,
                    request,
                    reply,
                }) => {
                    if !reply.is_closed()
                        && let Err(Ok(peer)) =
                            reply.send(self.reconnect(peer, &token, outbound, request, now))
                        && self.detach(peer, now)
                    {
                        self.broadcast(
                            Event::PeerLeft {
                                peer_id: peer,
                                reason: LeaveReason::Disconnected,
                            },
                            None,
                            now,
                        );
                    }
                }
                Some(Command::Control {
                    peer,
                    session,
                    control,
                    reply,
                }) => {
                    let result = if self
                        .sessions
                        .get(&peer)
                        .is_some_and(|active| Arc::ptr_eq(active, &session))
                    {
                        self.control(peer, control, now)
                    } else {
                        Err(RoomError::InvalidAdmission)
                    };
                    match result {
                        Ok((data, Some(reason))) => {
                            let _ = reply.send(Ok(data));
                            break (reason, None, None);
                        }
                        Ok((data, None)) => {
                            let _ = reply.send(Ok(data));
                        }
                        Err(error) => {
                            let _ = reply.send(Err(error));
                        }
                    }
                }
                Some(Command::Start { peer, reply }) => {
                    if !reply.is_closed() {
                        let _ = reply.send(self.start(peer, now));
                    }
                }
                Some(Command::Snapshot(reply)) => {
                    let _ = reply.send(RoomSnapshot {
                        stage: self.stage,
                        peers: self.peers.keys().copied().collect(),
                        started_at: self.started_at,
                    });
                }
                Some(Command::Close { reason, reply }) => break (reason, Some(reply), None),
                None => break (CloseReason::ServerShutdown, None, None),
            }
            self.flush_master(now);
        };

        let Self {
            registration,
            peers,
            max_packet_size,
            hub,
            user_data,
            ..
        } = self;
        // Queued before the room leaves the registry, so the match is not
        // reported as ended while its data is still being written.
        let match_id = match &registration.key {
            super::Key::Match(id) => Some(id.clone()),
            super::Key::Invite(_) => None,
        };
        if let (Some(user_data), Some(match_id)) = (user_data, &match_id) {
            user_data.close(match_id, &hub);
        }
        // Remove the room from every index before notifying peers or callers.
        drop(registration);
        if match_id.is_some() {
            hub.ended.notify_one();
        }
        if let Ok(packet) = encode_event(&Event::RoomClosed { reason }, max_packet_size) {
            for outbound in peers.values() {
                let _ = outbound.try_send(packet.clone());
            }
        }
        drop(peers);
        drop(expired_command);
        drop(inbox);
        if let Some(reply) = close_reply {
            let _ = reply.send(());
        }
    }
}

async fn next_load(
    user_data: &mut Option<RoomUserData>,
) -> Option<(String, Result<Loaded, ErrorCode>)> {
    match user_data {
        Some(room) if !room.loads.is_empty() => room.loads.join_next().await?.ok(),
        _ => pending().await,
    }
}

async fn wait_until(next: Option<(Instant, CloseReason)>) -> CloseReason {
    match next {
        Some((deadline, reason)) => {
            sleep_until(deadline).await;
            reason
        }
        None => pending().await,
    }
}

async fn wait_for_master(at: Option<Instant>) {
    match at {
        Some(at) => sleep_until(at).await,
        None => pending().await,
    }
}
