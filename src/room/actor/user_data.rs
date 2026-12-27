use std::{collections::HashMap, sync::Arc};

use serde_json::Value;
use tokio::{task::JoinSet, time::Instant};

use crate::{
    protocol::{ErrorCode, Event, encode_event},
    user_data::{Loaded, UserDataHub, Write},
};

use super::{Actor, Mode, PeerId, RoomError};

enum State {
    /// Has not joined: nothing is read or written.
    Absent,
    /// Joined without a data token.
    NoData,
    Loading,
    Loaded {
        original: Value,
        current: Value,
        version: u64,
    },
    Failed(ErrorCode),
}

struct Player {
    token: Option<String>,
    state: State,
}

/// Data of the human members of a match that came with a `user_data_url`.
pub(in crate::room) struct RoomUserData {
    url: String,
    players: HashMap<String, Player>,
    pub(super) loads: JoinSet<(String, Result<Loaded, ErrorCode>)>,
}

impl RoomUserData {
    pub(in crate::room) fn new(
        url: String,
        players: impl IntoIterator<Item = (String, Option<String>)>,
    ) -> Self {
        Self {
            url,
            players: players
                .into_iter()
                .map(|(id, token)| {
                    let state = State::Absent;
                    (id, Player { token, state })
                })
                .collect(),
            loads: JoinSet::new(),
        }
    }

    /// What has to be written back once the room is gone.
    pub(super) fn close(self, match_id: &str, hub: &Arc<UserDataHub>) {
        let writes = self
            .players
            .into_values()
            .filter_map(|player| match (player.token, player.state) {
                (
                    Some(token),
                    State::Loaded {
                        original,
                        current,
                        version,
                    },
                ) if original != current => Some(Write {
                    token,
                    user_data: current,
                    version,
                }),
                _ => None,
            })
            .collect();
        hub.write(match_id.to_owned(), self.url, writes);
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
    /// Called once per member, when they first join: sends the newcomer what the
    /// room already has, then starts reading their own data.
    pub(super) fn join_user_data(&mut self, peer: PeerId, player_id: &str, now: Instant) {
        self.replay_user_data(peer, now);
        let hub = Arc::clone(&self.hub);
        let Some(room) = &mut self.user_data else {
            return;
        };
        let url = room.url.clone();
        let Some(player) = room.players.get_mut(player_id) else {
            return;
        };
        let Some(token) = player.token.clone() else {
            player.state = State::NoData;
            self.broadcast(event(player_id, None, None), None, now);
            return;
        };
        player.state = State::Loading;
        let id = player_id.to_owned();
        room.loads.spawn(async move {
            let result = hub.read(&url, &token).await;
            (id, result)
        });
    }

    pub(super) fn replay_user_data(&mut self, peer: PeerId, now: Instant) {
        let Some(room) = &self.user_data else {
            return;
        };
        let packets: Vec<_> = room
            .players
            .iter()
            .filter_map(|(id, player)| match &player.state {
                State::Absent | State::Loading => None,
                State::NoData => Some(event(id, None, None)),
                State::Loaded { current, .. } => Some(event(id, Some(current.clone()), None)),
                State::Failed(code) => Some(event(id, None, Some(*code))),
            })
            .filter_map(|event| encode_event(&event, self.max_packet_size).ok())
            .collect();
        for packet in packets {
            self.deliver(packet, [peer], now);
        }
    }

    pub(super) fn user_data_loaded(
        &mut self,
        player_id: String,
        result: Result<Loaded, ErrorCode>,
        now: Instant,
    ) {
        let max = self.max_packet_size;
        let Some(player) = self
            .user_data
            .as_mut()
            .and_then(|room| room.players.get_mut(&player_id))
        else {
            return;
        };
        let result = result.and_then(|loaded| {
            let announce = event(&player_id, Some(loaded.user_data.clone()), None);
            match encode_event(&announce, max) {
                Ok(_) => Ok((loaded, announce)),
                Err(_) => Err(ErrorCode::PacketTooLarge),
            }
        });
        let announce = match result {
            Ok((loaded, announce)) => {
                player.state = State::Loaded {
                    original: loaded.user_data.clone(),
                    current: loaded.user_data,
                    version: loaded.version,
                };
                announce
            }
            Err(code) => {
                player.state = State::Failed(code);
                event(&player_id, None, Some(code))
            }
        };
        self.broadcast(announce, None, now);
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
        let player = room
            .players
            .get_mut(player_id)
            .ok_or(RoomError::TargetNotFound)?;
        match &mut player.state {
            State::Absent | State::NoData => Err(RoomError::TargetNotFound),
            State::Loading | State::Failed(_) => Err(RoomError::RoomNotReady),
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
