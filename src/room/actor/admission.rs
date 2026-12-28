use std::{collections::BTreeSet, time::Duration};

use bytes::Bytes;
use tokio::{sync::mpsc, time::Instant};

use crate::protocol::{
    ApiResult, Event, JoinReason, JoinSnapshot, MasterAssignmentReason, PlayerSnapshot, Response,
    RoomStage as WireStage, RoomType, encode_response,
};
use crate::room::Key;

use super::{Actor, Admission, JoinRequest, Mode, PeerId, RoomError, RoomStage, until, wire_time};

impl Actor {
    pub(super) fn join(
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
        if let Some((player_id, _)) = self.player_details.get(&peer).cloned() {
            self.join_user_data(peer, &player_id, now);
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

    pub(super) fn reconnect(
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
            .is_some_and(|deadline| deadline.is_none_or(|deadline| now < deadline))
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
        self.replay_user_data(peer, now);
        Ok(peer)
    }
}
