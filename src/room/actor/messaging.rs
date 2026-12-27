use std::collections::BTreeSet;

use bytes::Bytes;
use tokio::time::Instant;

use crate::protocol::{
    Action, ChatScope, CloseReason, Event, LeaveReason, RelayTarget, encode_event, encode_relay,
};

use super::{Actor, Mode, PeerId, RoomControl, RoomError, RoomStage};

impl Actor {
    pub(super) fn control(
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
            RoomControl::UpdateUserData {
                player_id,
                user_data,
            } => {
                self.update_user_data(peer, &player_id, user_data, now)?;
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
            RoomControl::Chat { .. }
            | RoomControl::Relay { .. }
            | RoomControl::UpdateUserData { .. } => Err(RoomError::InvalidAdmission),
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

    pub(super) fn flush_master(&mut self, now: Instant) {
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

    pub(super) fn deliver(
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

    pub(super) fn broadcast(&mut self, event: Event, skip: Option<PeerId>, now: Instant) {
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
