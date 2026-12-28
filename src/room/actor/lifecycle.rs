use std::time::Duration;

use tokio::time::Instant;

use crate::protocol::{
    CloseReason, Event, JoinReason, LeaveReason, MasterAssignmentReason, MasterChangeReason,
};

use super::{Actor, Mode, PeerId, RoomError, RoomStage, until, wire_time};

impl Actor {
    pub(super) fn assign_fallback(&mut self, now: Instant) {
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

    pub(super) fn start(&mut self, peer: PeerId, now: Instant) -> Result<Instant, RoomError> {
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

    pub(super) fn begin_match(&mut self, now: Instant, end: Option<Instant>, started_at: String) {
        self.registration.disable_invite();
        self.deadlines.join_at = None;
        self.deadlines.start_at = None;
        self.deadlines.max_duration_at = end;
        self.stage = RoomStage::InMatch;
        self.started_at = Some(now);
        self.wire_started_at = Some(started_at);
    }

    pub(super) fn leave(&mut self, peer: PeerId, now: Instant) -> Option<CloseReason> {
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

    pub(super) fn migrate(
        &mut self,
        old: PeerId,
        next: Option<PeerId>,
        skip: Option<PeerId>,
        now: Instant,
    ) {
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

    pub(super) fn detach(&mut self, peer: PeerId, now: Instant) -> bool {
        if self.peers.remove(&peer).is_none() {
            return false;
        }
        self.sessions.remove(&peer);
        let until = now
            .checked_add(self.deadlines.reconnect_grace)
            .unwrap_or(now);
        self.reserved.insert(peer, Some(until));
        self.registration.update_counts(self.peers.len());
        true
    }

    /// Keeps the seat of an absent player until the room closes. The Relay
    /// keeps no game state, so a match that nobody can hand over is cancelled.
    pub(super) fn hold(&mut self, peer: PeerId, now: Instant) -> Option<CloseReason> {
        self.reserved.insert(peer, None);
        let (Mode::Direct { master, .. } | Mode::Matchmaking { master, .. }) = &self.mode;
        if *master == Some(peer) {
            self.migrate(peer, self.peers.keys().next().copied(), None, now);
        }
        (self.peers.is_empty() && self.reserved.values().all(Option::is_none))
            .then_some(CloseReason::EmptyTimeout)
    }

    pub(super) fn expire_grace(&mut self, now: Instant) -> Option<CloseReason> {
        let expired: Vec<_> = self
            .reserved
            .iter()
            .filter_map(|(&peer, &until)| until.filter(|&until| now >= until).map(|_| peer))
            .collect();
        for peer in expired {
            if self.stage == RoomStage::InMatch {
                if let Some(reason) = self.hold(peer, now) {
                    return Some(reason);
                }
                continue;
            }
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

    pub(super) fn announce_join(&mut self, peer: PeerId, reason: JoinReason, now: Instant) {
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

    pub(super) fn announce_start(&mut self, skip: Option<PeerId>, now: Instant) {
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
}
