use std::collections::HashMap;

use serde_json::Value;
use tokio::time::Instant;

use crate::{
    protocol::{ErrorCode, Event, encode_event},
    user_data::UserDataHub,
};

use super::{Actor, Mode, PeerId, RoomError};

enum State {
    /// Has not joined: nothing is shared or written back.
    Absent(Option<Value>),
    /// Joined, and Matchmaking sent no data for them.
    NoData,
    Loaded {
        original: Value,
        current: Value,
    },
    /// Their data does not fit in one frame.
    TooLarge,
}

/// Data of the human members of a match, as Matchmaking sent it in Accept.
pub(in crate::room) struct RoomUserData {
    players: HashMap<String, State>,
}

impl RoomUserData {
    pub(in crate::room) fn new(players: impl IntoIterator<Item = (String, Option<Value>)>) -> Self {
        Self {
            players: players
                .into_iter()
                .map(|(id, data)| (id, State::Absent(data)))
                .collect(),
        }
    }

    /// Hands over what the Master changed once the room is gone.
    pub(super) fn close(self, match_id: &str, hub: &UserDataHub) {
        let changes = self
            .players
            .into_iter()
            .filter_map(|(id, state)| match state {
                State::Loaded { original, current } if original != current => Some((id, current)),
                _ => None,
            })
            .collect();
        hub.queue(match_id, changes);
    }
}

fn event(player_id: &str, user_data: Option<Value>, error_code: Option<ErrorCode>) -> Event {
    Event::UserData {
        player_id: player_id.to_owned(),
        user_data,
        error_code,
    }
}

impl Actor {
    /// Called when a member first joins: sends the newcomer what the room
    /// already has, then shares their own data.
    pub(super) fn join_user_data(&mut self, peer: PeerId, player_id: &str, now: Instant) {
        self.replay_user_data(peer, now);
        let max = self.max_packet_size;
        let Some(state) = self
            .user_data
            .as_mut()
            .and_then(|room| room.players.get_mut(player_id))
        else {
            return;
        };
        let State::Absent(data) = state else {
            return;
        };
        let announce = match data.take() {
            None => {
                *state = State::NoData;
                event(player_id, None, None)
            }
            Some(data) => {
                let announce = event(player_id, Some(data.clone()), None);
                if encode_event(&announce, max).is_ok() {
                    *state = State::Loaded {
                        original: data.clone(),
                        current: data,
                    };
                    announce
                } else {
                    *state = State::TooLarge;
                    event(player_id, None, Some(ErrorCode::PacketTooLarge))
                }
            }
        };
        self.broadcast(announce, None, now);
    }

    pub(super) fn replay_user_data(&mut self, peer: PeerId, now: Instant) {
        let Some(room) = &self.user_data else {
            return;
        };
        let packets: Vec<_> = room
            .players
            .iter()
            .filter_map(|(id, state)| match state {
                State::Absent(_) => None,
                State::NoData => Some(event(id, None, None)),
                State::Loaded { current, .. } => Some(event(id, Some(current.clone()), None)),
                State::TooLarge => Some(event(id, None, Some(ErrorCode::PacketTooLarge))),
            })
            .filter_map(|event| encode_event(&event, self.max_packet_size).ok())
            .collect();
        for packet in packets {
            self.deliver(packet, [peer], now);
        }
    }

    pub(super) fn update_user_data(
        &mut self,
        peer: PeerId,
        player_id: &str,
        user_data: Value,
        now: Instant,
    ) -> Result<(), RoomError> {
        let master = match &self.mode {
            Mode::Direct { master, .. } | Mode::Matchmaking { master, .. } => *master,
        };
        let max = self.max_packet_size;
        let Some(room) = &mut self.user_data else {
            return Err(RoomError::ModeNotAllowed);
        };
        if master != Some(peer) {
            return Err(RoomError::NotMaster);
        }
        let state = room
            .players
            .get_mut(player_id)
            .ok_or(RoomError::TargetNotFound)?;
        match state {
            State::Absent(_) | State::NoData => Err(RoomError::TargetNotFound),
            State::TooLarge => Err(RoomError::RoomNotReady),
            State::Loaded { current, .. } => {
                let announce = event(player_id, Some(user_data.clone()), None);
                encode_event(&announce, max).map_err(|_| RoomError::PacketTooLarge)?;
                *current = user_data;
                self.broadcast(announce, None, now);
                Ok(())
            }
        }
    }
}
