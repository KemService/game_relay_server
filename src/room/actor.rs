use std::{
    collections::{BTreeMap, BTreeSet, HashMap, VecDeque},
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
    protocol::{
        Action, ApiResult, ChatScope, CloseReason, Event, JoinReason, JoinSnapshot, LeaveReason,
        MasterAssignmentReason, MasterChangeReason, PlayerSnapshot, RelayTarget, Response,
        RoomStage as WireStage, RoomType, encode_event, encode_relay, encode_response,
    },
};

use super::{
    Admission, JoinRequest, Key, PeerId, Registration, RoomControl, RoomError, RoomSnapshot,
    RoomStage,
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
}

impl Actor {
    pub(super) fn new(
        registration: Registration,
        mode: Mode,
        deadlines: Deadlines,
        max_packet_size: usize,
        pre_master_capacity: usize,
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
        let mut assignment = None;
        match (&self.mode, &admission) {
            (Mode::Direct { .. }, Admission::DirectMaster { join_token })
                if self.stage == RoomStage::WaitingForFirstJoin =>
            {
                if self.registration.master_token.as_ref() != Some(join_token) {
                    return Err(RoomError::InvalidAdmission);
                }
                start_at = Some(until(now, self.deadlines.direct_start_delay)?);
                master_id = Some(peer);
                assignment = Some(MasterAssignmentReason::Creator);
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
                if self.locked {
                    return Err(RoomError::RoomLocked);
                }
                if self.peers.len() + self.reserved.len() >= usize::from(limit.get()) {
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
                if master.is_none() && master_id == Some(peer) {
                    assignment = Some(if preferred.is_some() {
                        MasterAssignmentReason::Preferred
                    } else {
                        MasterAssignmentReason::FirstJoined
                    });
                }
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
        let started_at = auto_start
            .is_some()
            .then(|| wire_time(Duration::ZERO))
            .transpose()?;
        let announced = request.is_some();
        if let Some(request) = request {
            let reconnect_token =
                crate::credentials::token().map_err(|_| RoomError::Unavailable)?;
            let mut snapshot = self.wire_snapshot(peer, reconnect_token.clone());
            snapshot.master_peer_id = master_id;
            if let Some(details) = &player_details
                && let Some(player) = snapshot
                    .players
                    .iter_mut()
                    .find(|player| player.peer_id == peer)
            {
                player.player_id = Some(details.0.clone());
                player.team = Some(details.1);
            }
            snapshot.start_deadline_at = wire_deadline.clone();
            if let Some(at) = &started_at {
                Self::mark_started(&mut snapshot, at.clone());
            }
            self.queue_snapshot(&outbound, &request, snapshot, None)?;
            self.sessions.insert(peer, request.session);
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
                if remaining.is_empty() {
                    self.deadlines.join_at = None;
                }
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
        if let Some(old) = self.pending_master {
            self.migrate(old, master_id, Some(peer), now);
        }
        if let Some((end, started_at)) = auto_start.zip(started_at) {
            self.begin_match(now, end, started_at);
        }
        if announced {
            self.announce_join(peer, JoinReason::Joined, now);
            if let Some(reason) = assignment {
                self.broadcast(
                    Event::MasterAssigned {
                        master_peer_id: peer,
                        reason,
                    },
                    Some(peer),
                    now,
                );
            }
            if auto_start.is_some() {
                self.announce_start(Some(peer), now);
            }
        }
        Ok(peer)
    }

    fn wire_snapshot(&self, peer: PeerId, reconnect_token: String) -> JoinSnapshot {
        let (room_type, invite_code) = match &self.registration.key {
            Key::Invite(code) => (RoomType::Direct, (!self.locked).then(|| code.clone())),
            Key::Match(_) => (RoomType::Matchmaking, None),
        };
        let master = match &self.mode {
            Mode::Direct { master, .. } | Mode::Matchmaking { master, .. } => *master,
        };
        let ids: BTreeSet<_> = self
            .peers
            .keys()
            .chain(self.reserved.keys())
            .copied()
            .chain([peer])
            .collect();
        let mut snapshot = JoinSnapshot {
            room_id: self.registration.id.to_string(),
            room_type,
            stage: WireStage::WaitingForPlayers,
            peer_id: peer,
            master_peer_id: master,
            players: ids
                .into_iter()
                .map(|peer_id| {
                    let details = self.player_details.get(&peer_id);
                    PlayerSnapshot {
                        peer_id,
                        player_id: details.map(|details| details.0.clone()),
                        team: details.map(|details| details.1),
                        connected: peer_id == peer || self.peers.contains_key(&peer_id),
                    }
                })
                .collect(),
            locked: self.locked,
            start_deadline_at: self.start_deadline_at.clone(),
            started_at: None,
            invite_code,
            reconnect_token,
        };
        if let Some(at) = &self.wire_started_at {
            Self::mark_started(&mut snapshot, at.clone());
        }
        snapshot
    }

    fn mark_started(snapshot: &mut JoinSnapshot, at: String) {
        snapshot.stage = WireStage::InMatch;
        snapshot.started_at = Some(at);
        snapshot.start_deadline_at = None;
        snapshot.invite_code = None;
    }

    fn queue_snapshot(
        &self,
        outbound: &mpsc::Sender<Bytes>,
        request: &JoinRequest,
        snapshot: JoinSnapshot,
        previous: Option<&str>,
    ) -> Result<(), RoomError> {
        let peer = snapshot.peer_id;
        let token = snapshot.reconnect_token.clone();
        let response = Response {
            request_id: Some(request.request_id),
            action: Some(request.action),
            outcome: ApiResult::success(Some(snapshot)),
        };
        let packet = encode_response(Some(peer), &response, self.max_packet_size)
            .map_err(|_| RoomError::Unavailable)?;
        self.registration
            .publish_reconnect(peer, previous, &token, || {
                outbound
                    .try_send(packet)
                    .map_err(|_| RoomError::Unavailable)
            })
    }

    fn reconnect(
        &mut self,
        peer: PeerId,
        token: &str,
        outbound: mpsc::Sender<Bytes>,
        request: JoinRequest,
        now: Instant,
    ) -> Result<PeerId, RoomError> {
        if !self
            .reserved
            .get(&peer)
            .is_some_and(|deadline| now < *deadline)
            || self
                .reconnect_tokens
                .get(&peer)
                .is_none_or(|expected| expected != token)
        {
            return Err(RoomError::InvalidAdmission);
        }
        let fresh = crate::credentials::token().map_err(|_| RoomError::Unavailable)?;
        let mut snapshot = self.wire_snapshot(peer, fresh.clone());
        let migration = self.pending_master;
        if migration.is_some() {
            snapshot.master_peer_id = Some(peer);
        }
        let start = matches!(&self.mode, Mode::Matchmaking { count, .. }
            if self.stage == RoomStage::Lobby && self.peers.len() + 1 == *count);
        let start_info = if start {
            let at = wire_time(Duration::ZERO)?;
            Self::mark_started(&mut snapshot, at.clone());
            Some((self.deadlines.match_end(now)?, at))
        } else {
            None
        };
        self.queue_snapshot(&outbound, &request, snapshot, Some(token))?;
        self.reserved.remove(&peer);
        self.reconnect_tokens.insert(peer, fresh);
        self.sessions.insert(peer, request.session);
        self.peers.insert(peer, outbound);
        self.registration.update_counts(self.peers.len());
        if let Some(old) = migration {
            self.migrate(old, Some(peer), Some(peer), now);
        }
        if let Some((end, at)) = start_info {
            self.begin_match(now, end, at);
        }
        self.announce_join(peer, JoinReason::Reconnected, now);
        if start {
            self.announce_start(Some(peer), now);
        }
        Ok(peer)
    }

    fn assign_fallback(&mut self, now: Instant) {
        self.master_deadline = None;
        if let Mode::Matchmaking { master, .. } = &mut self.mode
            && master.is_none()
        {
            *master = self.peers.keys().next().copied();
            if let Some(peer) = *master {
                self.broadcast(
                    Event::MasterAssigned {
                        master_peer_id: peer,
                        reason: MasterAssignmentReason::FallbackTimeout,
                    },
                    None,
                    now,
                );
            }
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
        self.begin_match(now, end, wire_time(Duration::ZERO)?);
        self.announce_start(None, now);
        Ok(now)
    }

    fn control(
        &mut self,
        peer: PeerId,
        control: RoomControl,
        now: Instant,
    ) -> Result<(Option<serde_json::Value>, Option<CloseReason>), RoomError> {
        use serde_json::json;

        let master = match &self.mode {
            Mode::Direct { master, .. } | Mode::Matchmaking { master, .. } => *master,
        };
        let control = match control {
            RoomControl::Chat { target, message } => {
                let packet = encode_event(
                    &Event::ChatMessage {
                        sender_peer_id: peer,
                        scope: if target.is_some() {
                            ChatScope::Private
                        } else {
                            ChatScope::Room
                        },
                        message,
                    },
                    self.max_packet_size,
                )
                .map_err(|_| RoomError::PacketTooLarge)?;
                let recipients = match target {
                    Some(target) => vec![self.other_peer(peer, target)?],
                    None => self.other_peers(peer),
                };
                self.deliver(packet, recipients, now);
                return Ok((None, None));
            }
            RoomControl::Relay {
                action,
                target,
                payload,
            } => {
                self.relay(peer, master, action, target, payload, now)?;
                return Ok((None, None));
            }
            control => control,
        };
        if matches!(control, RoomControl::Start) && matches!(self.mode, Mode::Matchmaking { .. }) {
            return Err(RoomError::ModeNotAllowed);
        }
        if master != Some(peer) {
            return Err(RoomError::NotMaster);
        }
        match control {
            RoomControl::Close => Ok((None, Some(CloseReason::MasterClosed))),
            RoomControl::Start => {
                self.start(peer, now)?;
                Ok((Some(json!({"started_at": self.wire_started_at})), None))
            }
            RoomControl::RotateInvite => {
                if self.stage == RoomStage::InMatch {
                    return Err(RoomError::MatchAlreadyStarted);
                }
                let code = self.registration.rotate_invite()?;
                self.broadcast(
                    Event::InviteCodeChanged(crate::protocol::InviteCodeData {
                        invite_code: code.clone(),
                    }),
                    None,
                    now,
                );
                Ok((Some(json!({"invite_code": code})), None))
            }
            RoomControl::Kick { target, reason } => {
                if target == peer
                    || (!self.peers.contains_key(&target) && !self.reserved.contains_key(&target))
                {
                    return Err(RoomError::TargetNotFound);
                }
                let outbound = self.peers.get(&target).cloned();
                let close = self.leave(target, now);
                if let Some(outbound) = outbound
                    && let Ok(packet) = encode_event(
                        &Event::Kicked {
                            master_peer_id: peer,
                            reason,
                        },
                        self.max_packet_size,
                    )
                {
                    let _ = outbound.try_send(packet);
                }
                self.broadcast(
                    Event::PeerLeft {
                        peer_id: target,
                        reason: LeaveReason::Kicked,
                    },
                    None,
                    now,
                );
                Ok((None, close))
            }
            RoomControl::Chat { .. } | RoomControl::Relay { .. } => {
                Err(RoomError::InvalidAdmission)
            }
            RoomControl::Lock(locked) => {
                if self.locked != locked {
                    self.locked = locked;
                    self.broadcast(
                        Event::RoomLockChanged {
                            locked,
                            master_peer_id: peer,
                        },
                        None,
                        now,
                    );
                }
                Ok((None, None))
            }
        }
    }

    fn other_peer(&self, sender: PeerId, target: PeerId) -> Result<PeerId, RoomError> {
        if target != sender && self.peers.contains_key(&target) {
            Ok(target)
        } else {
            Err(RoomError::TargetNotFound)
        }
    }

    fn other_peers(&self, sender: PeerId) -> Vec<PeerId> {
        self.peers
            .keys()
            .copied()
            .filter(|&peer| peer != sender)
            .collect()
    }

    fn relay(
        &mut self,
        sender: PeerId,
        master: Option<PeerId>,
        action: Action,
        target: RelayTarget,
        payload: Bytes,
        now: Instant,
    ) -> Result<(), RoomError> {
        if matches!(
            action,
            Action::RelayToPeer | Action::RelayBroadcast | Action::RelayMulticast
        ) && master != Some(sender)
        {
            return Err(RoomError::NotMaster);
        }
        let packet = encode_relay(action, sender, &payload, self.max_packet_size)
            .map_err(|_| RoomError::PacketTooLarge)?;
        let recipients = match target {
            RelayTarget::Master => {
                if master == Some(sender) {
                    return Err(RoomError::TargetNotFound);
                }
                if self.pre_master.len() == self.pre_master_capacity {
                    return Err(RoomError::Busy);
                }
                self.pre_master.push_back((sender, packet));
                self.flush_master(now);
                return Ok(());
            }
            RelayTarget::Peer(target) => vec![self.other_peer(sender, target)?],
            RelayTarget::Broadcast => self.other_peers(sender),
            RelayTarget::Multicast(targets) => targets
                .into_iter()
                .filter(|&target| self.other_peer(sender, target).is_ok())
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect(),
        };
        self.deliver(packet, recipients, now);
        Ok(())
    }

    fn flush_master(&mut self, now: Instant) {
        let master = match &self.mode {
            Mode::Direct { master, .. } | Mode::Matchmaking { master, .. } => *master,
        };
        if let Some(master) = master {
            while self.peers.contains_key(&master) {
                let Some((sender, packet)) = self.pre_master.pop_front() else {
                    break;
                };
                if sender != master && self.peers.contains_key(&sender) {
                    self.deliver(packet, [master], now);
                }
            }
        }
    }

    fn deliver(
        &mut self,
        packet: Bytes,
        recipients: impl IntoIterator<Item = PeerId>,
        now: Instant,
    ) {
        let mut dropped = Vec::new();
        for peer in recipients {
            if self
                .peers
                .get(&peer)
                .is_some_and(|pipe| pipe.try_send(packet.clone()).is_err())
                && self.detach(peer, now)
            {
                dropped.push(peer);
            }
        }
        for peer in dropped {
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

    fn begin_match(&mut self, now: Instant, end: Option<Instant>, started_at: String) {
        self.registration.disable_invite();
        self.deadlines.join_at = None;
        self.deadlines.start_at = None;
        self.deadlines.max_duration_at = end;
        self.stage = RoomStage::InMatch;
        self.started_at = Some(now);
        self.wire_started_at = Some(started_at);
    }

    fn leave(&mut self, peer: PeerId, now: Instant) -> Option<CloseReason> {
        let connected = self.peers.remove(&peer).is_some();
        let reserved = self.reserved.remove(&peer).is_some();
        if !connected && !reserved {
            return None;
        }
        self.sessions.remove(&peer);
        self.pre_master.retain(|(sender, _)| *sender != peer);
        self.player_details.remove(&peer);
        self.registration.update_counts(self.peers.len());
        if let Some(token) = self.reconnect_tokens.remove(&peer) {
            self.registration.revoke_reconnect(&token);
        }
        match &mut self.mode {
            Mode::Matchmaking { .. } if self.stage == RoomStage::Lobby => {
                return Some(CloseReason::StartTimeout);
            }
            Mode::Direct { master, .. } | Mode::Matchmaking { master, .. }
                if *master == Some(peer) =>
            {
                self.migrate(peer, self.peers.keys().next().copied(), None, now);
            }
            _ => {}
        }
        if self.peers.is_empty() && self.reserved.is_empty() {
            match until(now, self.deadlines.empty_delay) {
                Ok(deadline) => self.deadlines.empty_at = Some(deadline),
                Err(_) => return Some(CloseReason::EmptyTimeout),
            }
        }
        None
    }

    fn migrate(&mut self, old: PeerId, next: Option<PeerId>, skip: Option<PeerId>, now: Instant) {
        let master = match &mut self.mode {
            Mode::Direct { master, .. } | Mode::Matchmaking { master, .. } => master,
        };
        *master = next;
        self.pending_master = next.is_none().then_some(old);
        if let Some(next) = next {
            self.broadcast(
                Event::MasterChanged {
                    old_master_peer_id: old,
                    master_peer_id: next,
                    reason: MasterChangeReason::MasterLeft,
                },
                skip,
                now,
            );
        }
    }

    fn detach(&mut self, peer: PeerId, now: Instant) -> bool {
        if self.peers.remove(&peer).is_none() {
            return false;
        }
        self.sessions.remove(&peer);
        let until = now
            .checked_add(self.deadlines.reconnect_grace)
            .unwrap_or(now);
        self.reserved.insert(peer, until);
        self.registration.update_counts(self.peers.len());
        true
    }

    fn expire_grace(&mut self, now: Instant) -> Option<CloseReason> {
        let expired: Vec<_> = self
            .reserved
            .iter()
            .filter_map(|(&peer, &until)| (now >= until).then_some(peer))
            .collect();
        for peer in expired {
            if let Some(reason) = self.leave(peer, now) {
                return Some(reason);
            }
            self.broadcast(
                Event::PeerLeft {
                    peer_id: peer,
                    reason: LeaveReason::Left,
                },
                None,
                now,
            );
        }
        None
    }

    fn announce_join(&mut self, peer: PeerId, reason: JoinReason, now: Instant) {
        let details = self.player_details.get(&peer);
        self.broadcast(
            Event::PeerJoined {
                peer_id: peer,
                player_id: details.map(|details| details.0.clone()),
                team: details.map(|details| details.1),
                reason,
            },
            Some(peer),
            now,
        );
    }

    fn announce_start(&mut self, skip: Option<PeerId>, now: Instant) {
        if let Some(started_at) = &self.wire_started_at {
            self.broadcast(
                Event::MatchStarted(crate::protocol::StartMatchData {
                    started_at: started_at.clone(),
                }),
                skip,
                now,
            );
        }
    }

    fn broadcast(&mut self, event: Event, skip: Option<PeerId>, now: Instant) {
        let mut pending = vec![(event, skip)];
        while let Some((event, skip)) = pending.pop() {
            let Ok(packet) = encode_event(&event, self.max_packet_size) else {
                continue;
            };
            let dropped: Vec<_> = self
                .sessions
                .keys()
                .copied()
                .filter(|peer| Some(*peer) != skip)
                .filter(|peer| {
                    self.peers
                        .get(peer)
                        .is_some_and(|pipe| pipe.try_send(packet.clone()).is_err())
                })
                .collect();
            for peer in dropped {
                if self.detach(peer, now) {
                    pending.push((
                        Event::PeerLeft {
                            peer_id: peer,
                            reason: LeaveReason::Disconnected,
                        },
                        None,
                    ));
                }
            }
        }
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
