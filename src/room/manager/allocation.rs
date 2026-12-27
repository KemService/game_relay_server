use crate::room::actor::RoomUserData;
use std::{
    collections::{HashMap, HashSet},
    num::NonZeroU16,
    sync::Arc,
    time::Duration,
};

use tokio::{sync::mpsc, time::Instant};

use crate::config::AdminConfig;

use super::{AcceptedRecord, Key, Registration, Registry, RoomManager};
use crate::room::{
    AcceptedMatch, Allocation, MatchMember, RoomError, RoomHandle, RoomId,
    actor::{self, Actor},
};

struct Reservation {
    key: Key,
    mode: actor::Mode,
    master_token: Option<String>,
    match_tokens: HashMap<String, Option<String>>,
    bots: usize,
    user_data: Option<RoomUserData>,
}

impl RoomManager {
    pub fn allocate(
        &self,
        admin: AdminConfig,
        allocation: Allocation,
    ) -> Result<RoomHandle, RoomError> {
        let (key, mode, master_token) = match allocation {
            Allocation::Direct {
                invite_code,
                join_token,
                max_players,
            } => {
                if !admin.direct_rooms_enabled {
                    return Err(RoomError::DirectRoomsDisabled);
                }
                if invite_code.is_empty()
                    || invite_code.len() > 25
                    || join_token.is_empty()
                    || join_token.len() > 1024
                    || max_players > admin.room_max_players
                {
                    return Err(RoomError::InvalidAllocation);
                }
                let limit = NonZeroU16::new(if max_players == 0 {
                    admin.room_max_players
                } else {
                    max_players
                })
                .ok_or(RoomError::InvalidAllocation)?;
                (
                    Key::Invite(invite_code),
                    actor::Mode::Direct {
                        limit,
                        master: None,
                    },
                    Some(join_token),
                )
            }
            Allocation::Matchmaking { match_id, players } => {
                if match_id.trim().is_empty()
                    || players.is_empty()
                    || players.len() > usize::from(admin.room_max_players)
                    || players.iter().any(|player| player.trim().is_empty())
                {
                    return Err(RoomError::InvalidAllocation);
                }
                let count = players.len();
                let remaining: HashSet<_> = players.into_iter().collect();
                if remaining.len() != count {
                    return Err(RoomError::InvalidAllocation);
                }
                (
                    Key::Match(match_id),
                    actor::Mode::Matchmaking {
                        remaining: remaining.into_iter().map(|id| (id, 0)).collect(),
                        count,
                        preferred: None,
                        master: None,
                    },
                    None,
                )
            }
        };
        let mut registry = self.registry.lock().map_err(|_| RoomError::Unavailable)?;
        self.reserve(
            &mut registry,
            admin,
            Reservation {
                key,
                mode,
                master_token,
                match_tokens: HashMap::new(),
                bots: 0,
                user_data: None,
            },
        )
    }

    fn reserve(
        &self,
        registry: &mut Registry,
        admin: AdminConfig,
        reservation: Reservation,
    ) -> Result<RoomHandle, RoomError> {
        let Reservation {
            key,
            mode,
            master_token,
            match_tokens,
            bots,
            user_data,
        } = reservation;
        if registry.stopped {
            return Err(RoomError::Unavailable);
        }
        let runtime = tokio::runtime::Handle::try_current().map_err(|_| RoomError::Unavailable)?;
        if key.index(registry).contains_key(key.value())
            || matches!(&key, Key::Invite(code) if registry.started_invites.contains_key(code))
        {
            return Err(RoomError::AlreadyAllocated);
        }
        if master_token.as_ref().is_some_and(|token| {
            registry.master_tokens.contains_key(token) || registry.match_tokens.contains_key(token)
        }) || match_tokens.keys().any(|token| {
            registry.master_tokens.contains_key(token) || registry.match_tokens.contains_key(token)
        }) {
            return Err(RoomError::AlreadyAllocated);
        }
        if registry.rooms.len() >= admin.max_rooms {
            return Err(RoomError::ServerFull);
        }
        let players = match &mode {
            actor::Mode::Direct { limit, .. } => usize::from(limit.get()),
            actor::Mode::Matchmaking { count, .. } => *count,
        };
        let reserved_players = registry
            .reserved_players
            .checked_add(players)
            .filter(|&total| total <= self.player_limit())
            .ok_or(RoomError::ServerFull)?;
        let reserved_bots = registry
            .reserved_bots
            .checked_add(bots)
            .filter(|&total| total <= self.bot_limit())
            .ok_or(RoomError::ServerFull)?;
        let deadlines = actor::Deadlines::new(
            Instant::now(),
            &mode,
            admin,
            self.empty_timeout(),
            self.master_timeout,
            self.reconnect_grace,
        )?;
        let next_id = registry
            .last_id
            .checked_add(1)
            .ok_or(RoomError::Unavailable)?;
        let id = RoomId(next_id);
        let (sender, inbox) = mpsc::channel(self.inbox_size);
        let handle = RoomHandle::new(id, sender);
        registry.last_id = next_id;
        registry.reserved_players = reserved_players;
        registry.reserved_bots = reserved_bots;
        key.index_mut(registry).insert(key.value().to_owned(), id);
        registry.rooms.insert(id, handle.clone());
        if let Some(token) = &master_token {
            registry.master_tokens.insert(token.clone(), id);
        }
        let player_tokens = match_tokens
            .iter()
            .filter_map(|(token, player)| {
                player
                    .as_ref()
                    .map(|player| (player.clone(), token.clone()))
            })
            .collect();
        let token_keys = match_tokens.keys().cloned().collect();
        registry.match_tokens.extend(
            match_tokens
                .into_iter()
                .map(|(token, player)| (token, (id, player))),
        );
        let registration = Registration {
            id,
            key,
            master_token,
            match_tokens: token_keys,
            player_tokens,
            players,
            bots,
            registry: Arc::downgrade(&self.registry),
        };
        runtime.spawn(
            Actor::new(
                registration,
                mode,
                deadlines,
                self.max_packet_size,
                self.pre_master_capacity,
                Arc::clone(&self.hub),
                user_data,
            )
            .run(inbox),
        );
        Ok(handle)
    }

    pub(crate) fn accept_match(
        &self,
        admin: AdminConfig,
        match_id: String,
        members: Vec<MatchMember>,
        response: AcceptedMatch,
    ) -> Result<AcceptedMatch, RoomError> {
        let mut registry = self.registry.lock().map_err(|_| RoomError::Unavailable)?;
        if registry.stopped {
            return Err(RoomError::Unavailable);
        }
        let now = Instant::now();
        let Registry {
            accepted, rooms, ..
        } = &mut *registry;
        accepted.retain(|_, record| now < record.until || rooms.contains_key(&record.room_id));
        if let Some(record) = accepted.get(&match_id) {
            return Ok(record.response.clone());
        }
        if registry.draining {
            return Err(RoomError::Draining);
        }
        if registry.rooms.len() >= admin.max_rooms {
            return Err(RoomError::ServerFull);
        }
        if registry.accepted.len() >= admin.max_rooms.saturating_mul(4).max(1024) {
            return Err(RoomError::Unavailable);
        }
        let mut remaining = HashMap::new();
        let mut match_tokens = HashMap::new();
        let mut preferred = None;
        let mut bots = 0;
        let mut user_data = Vec::new();
        for member in members {
            if let Some(id) = &member.player_id {
                user_data.push((id.clone(), member.user_data));
                if remaining.insert(id.clone(), member.team).is_some()
                    || (member.preferred && preferred.replace(id.clone()).is_some())
                {
                    return Err(RoomError::InvalidAllocation);
                }
            } else {
                bots += 1;
            }
            if match_tokens
                .insert(member.token, member.player_id)
                .is_some()
            {
                return Err(RoomError::InvalidAllocation);
            }
        }
        let count = remaining.len();
        if count == 0 {
            return Err(RoomError::InvalidAllocation);
        }
        // A capacity limit, not a bad request: Matchmaking tries the next server
        // without marking this one unresponsive.
        if count > usize::from(admin.room_max_players) {
            return Err(RoomError::ServerFull);
        }
        let retention = Duration::from_secs(
            admin
                .matchmaking_join_token_ttl_sec
                .max(admin.matchmaking_match_start_timeout_sec),
        );
        let until = now.checked_add(retention).ok_or(RoomError::Unavailable)?;
        let room = self.reserve(
            &mut registry,
            admin,
            Reservation {
                key: Key::Match(match_id.clone()),
                mode: actor::Mode::Matchmaking {
                    remaining,
                    count,
                    preferred,
                    master: None,
                },
                master_token: None,
                match_tokens,
                bots,
                user_data: user_data
                    .iter()
                    .any(|(_, data)| data.is_some())
                    .then(|| RoomUserData::new(user_data)),
            },
        )?;
        registry.accepted.insert(
            match_id,
            AcceptedRecord {
                room_id: room.id(),
                until,
                response: response.clone(),
            },
        );
        Ok(response)
    }
}
