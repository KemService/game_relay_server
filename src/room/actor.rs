use std::{
    collections::{BTreeMap, HashMap},
    future::pending,
    num::NonZeroU16,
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
    protocol::{
        ApiResult, CloseReason, Event, JoinSnapshot, PlayerSnapshot, Response,
        RoomStage as WireStage, RoomType, encode_event, encode_response,
    },
};

use super::{
    Admission, JoinRequest, Key, PeerId, Registration, RoomError, RoomSnapshot, RoomStage,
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
    wire_start_at: Option<String>,
}

impl Deadlines {
    pub(super) fn new(
        now: Instant,
        mode: &Mode,
        admin: AdminConfig,
        empty_delay: Duration,
        master_delay: Duration,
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
    player_details: BTreeMap<PeerId, (String, i64)>,
    reconnect_tokens: BTreeMap<PeerId, String>,
    start_deadline_at: Option<String>,
    last_peer_id: u16,
    started_at: Option<Instant>,
    max_packet_size: usize,
    master_deadline: Option<Instant>,
}

impl Actor {
    pub(super) fn new(
        registration: Registration,
        mode: Mode,
        deadlines: Deadlines,
        max_packet_size: usize,
    ) -> Self {
        let mut deadlines = deadlines;
        let start_deadline_at = deadlines.wire_start_at.take();
        Self {
            registration,
            mode,
            stage: RoomStage::WaitingForFirstJoin,
            deadlines,
            peers: BTreeMap::new(),
            player_details: BTreeMap::new(),
            reconnect_tokens: BTreeMap::new(),
            start_deadline_at,
            last_peer_id: 0,
            started_at: None,
            max_packet_size,
            master_deadline: None,
        }
    }

    pub(super) async fn run(mut self, mut inbox: mpsc::Receiver<Command>) {
        let (reason, close_reply, expired_command) = loop {
            let next = self.deadlines.next();
            let command = tokio::select! {
                biased;
                reason = wait_until(next) => break (reason, None, None),
                () = wait_for_master(self.master_deadline) => {
                    self.assign_fallback();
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
            if self.master_deadline.is_some_and(|deadline| now >= deadline) {
                self.assign_fallback();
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
        };

        let Self {
            registration,
            peers,
            max_packet_size,
            ..
        } = self;
        // Remove the room from every index before notifying peers or callers.
        drop(registration);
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

    fn join(
        &mut self,
        admission: Admission,
        outbound: mpsc::Sender<Bytes>,
        request: Option<JoinRequest>,
        now: Instant,
    ) -> Result<PeerId, RoomError> {
        if self.stage == RoomStage::InMatch {
            return Err(RoomError::MatchAlreadyStarted);
        }
        if outbound.is_closed() {
            return Err(RoomError::InvalidAdmission);
        }
        let peer = self
            .last_peer_id
            .checked_add(1)
            .and_then(PeerId::new)
            .ok_or(RoomError::RoomFull)?;
        let mut auto_start = None;
        let mut start_at = None;
        let master_id;
        let mut player_details = None;
        match (&self.mode, &admission) {
            (Mode::Direct { .. }, Admission::DirectMaster { join_token })
                if self.stage == RoomStage::WaitingForFirstJoin =>
            {
                if self.registration.master_token.as_ref() != Some(join_token) {
                    return Err(RoomError::InvalidAdmission);
                }
                start_at = Some(until(now, self.deadlines.direct_start_delay)?);
                master_id = Some(peer);
            }
            (Mode::Direct { limit, master }, Admission::DirectGuest { invite_code }) => {
                let Key::Invite(code) = &self.registration.key else {
                    return Err(RoomError::InvalidAdmission);
                };
                if code != invite_code {
                    return Err(RoomError::InvalidAdmission);
                }
                if self.stage == RoomStage::WaitingForFirstJoin {
                    return Err(RoomError::RoomNotReady);
                }
                if self.peers.len() >= usize::from(limit.get()) {
                    return Err(RoomError::RoomFull);
                }
                master_id = master.or(Some(peer));
            }
            (
                Mode::Matchmaking {
                    remaining,
                    count,
                    preferred,
                    master,
                },
                Admission::Matchmaking { player_id },
            ) => {
                let team = *remaining
                    .get(player_id)
                    .ok_or(RoomError::InvalidAdmission)?;
                player_details = Some((player_id.clone(), team));
                master_id = master.or_else(|| {
                    (preferred.as_ref().is_none_or(|id| id == player_id)).then_some(peer)
                });
                if self.peers.len() + 1 == *count {
                    auto_start = Some(self.deadlines.match_end(now)?);
                }
            }
            _ => return Err(RoomError::InvalidAdmission),
        }

        let wire_deadline = if start_at.is_some() {
            Some(wire_time(self.deadlines.direct_start_delay)?)
        } else {
            self.start_deadline_at.clone()
        };
        if let Some(request) = request {
            let (room_type, invite_code) = match &self.registration.key {
                Key::Invite(invite_code) => (RoomType::Direct, Some(invite_code.clone())),
                Key::Match(_) => (RoomType::Matchmaking, None),
            };
            let started_at = auto_start
                .is_some()
                .then(|| wire_time(Duration::ZERO))
                .transpose()?;
            let reconnect_token =
                crate::credentials::token().map_err(|_| RoomError::Unavailable)?;
            let snapshot = JoinSnapshot {
                room_id: self.registration.id.to_string(),
                room_type,
                stage: if started_at.is_some() {
                    WireStage::InMatch
                } else {
                    WireStage::WaitingForPlayers
                },
                peer_id: peer,
                master_peer_id: master_id,
                players: self
                    .peers
                    .keys()
                    .copied()
                    .chain([peer])
                    .map(|peer_id| {
                        let details = if peer_id == peer {
                            player_details.as_ref()
                        } else {
                            self.player_details.get(&peer_id)
                        };
                        PlayerSnapshot {
                            peer_id,
                            player_id: details.map(|(id, _)| id.clone()),
                            team: details.map(|(_, team)| *team),
                            connected: true,
                        }
                    })
                    .collect(),
                locked: false,
                start_deadline_at: if started_at.is_some() {
                    None
                } else {
                    wire_deadline.clone()
                },
                started_at,
                invite_code,
                reconnect_token: reconnect_token.clone(),
            };
            let response = Response {
                request_id: Some(request.request_id),
                action: Some(request.action),
                outcome: ApiResult::success(Some(snapshot)),
            };
            let packet = encode_response(Some(peer), &response, self.max_packet_size)
                .map_err(|_| RoomError::Unavailable)?;
            outbound
                .try_send(packet)
                .map_err(|_| RoomError::Unavailable)?;
            self.reconnect_tokens.insert(peer, reconnect_token);
        }

        match (&mut self.mode, admission) {
            (Mode::Direct { master, .. }, _) => *master = master_id,
            (
                Mode::Matchmaking {
                    remaining, master, ..
                },
                Admission::Matchmaking { player_id },
            ) => {
                remaining.remove(&player_id);
                *master = master_id;
                self.registration.consume_player_token(&player_id);
                if master_id.is_some() {
                    self.master_deadline = None;
                } else if self.stage == RoomStage::WaitingForFirstJoin {
                    self.master_deadline = now.checked_add(self.deadlines.master_delay);
                }
            }
            _ => {}
        }
        if let Some(start_at) = start_at {
            self.registration.consume_master_token();
            self.deadlines.join_at = None;
            self.deadlines.start_at = Some(start_at);
            self.start_deadline_at = wire_deadline;
        }
        self.peers.insert(peer, outbound);
        if let Some(details) = player_details {
            self.player_details.insert(peer, details);
        }
        self.registration.update_counts(self.peers.len());
        self.last_peer_id = peer.get();
        self.stage = RoomStage::Lobby;
        self.deadlines.empty_at = None;
        if let Some(end) = auto_start {
            self.begin_match(now, end);
        }
        Ok(peer)
    }

    fn assign_fallback(&mut self) {
        self.master_deadline = None;
        if let Mode::Matchmaking { master, .. } = &mut self.mode
            && master.is_none()
        {
            *master = self.peers.keys().next().copied();
        }
    }

    fn start(&mut self, peer: PeerId, now: Instant) -> Result<Instant, RoomError> {
        let Mode::Direct { master, .. } = self.mode else {
            return Err(RoomError::ModeNotAllowed);
        };
        if master != Some(peer) {
            return Err(RoomError::NotMaster);
        }
        if let Some(started_at) = self.started_at {
            return Ok(started_at);
        }

        let end = self.deadlines.match_end(now)?;
        self.begin_match(now, end);
        Ok(now)
    }

    fn begin_match(&mut self, now: Instant, end: Option<Instant>) {
        self.registration.disable_invite();
        self.deadlines.join_at = None;
        self.deadlines.start_at = None;
        self.deadlines.max_duration_at = end;
        self.stage = RoomStage::InMatch;
        self.started_at = Some(now);
    }

    fn leave(&mut self, peer: PeerId, now: Instant) -> Option<CloseReason> {
        self.peers.remove(&peer)?;
        self.player_details.remove(&peer);
        self.registration.update_counts(self.peers.len());
        self.reconnect_tokens.remove(&peer);
        match &mut self.mode {
            Mode::Direct { master, .. } if *master == Some(peer) => {
                *master = self.peers.keys().next().copied();
            }
            Mode::Matchmaking { .. } if self.stage == RoomStage::Lobby => {
                return Some(CloseReason::StartTimeout);
            }
            _ => {}
        }
        if self.peers.is_empty() {
            match until(now, self.deadlines.empty_delay) {
                Ok(deadline) => self.deadlines.empty_at = Some(deadline),
                Err(_) => return Some(CloseReason::EmptyTimeout),
            }
        }
        None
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
