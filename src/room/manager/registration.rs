use std::{
    collections::HashMap,
    sync::{
        Mutex, Weak,
        atomic::{AtomicU64, Ordering},
    },
};

use super::Registry;
use crate::room::{PeerId, RoomCounts, RoomError, RoomId};

static INVITE_SEQUENCE: AtomicU64 = AtomicU64::new(0);

pub(in crate::room) enum Key {
    Match(String),
    Invite(String),
}

impl Key {
    pub(super) fn value(&self) -> &str {
        match self {
            Self::Match(value) | Self::Invite(value) => value,
        }
    }

    pub(super) fn index<'a>(&self, registry: &'a Registry) -> &'a HashMap<String, RoomId> {
        match self {
            Self::Match(_) => &registry.matches,
            Self::Invite(_) => &registry.invites,
        }
    }

    pub(super) fn index_mut<'a>(
        &self,
        registry: &'a mut Registry,
    ) -> &'a mut HashMap<String, RoomId> {
        match self {
            Self::Match(_) => &mut registry.matches,
            Self::Invite(_) => &mut registry.invites,
        }
    }

    fn remove(&self, registry: &mut Registry, id: RoomId) {
        let index = self.index_mut(registry);
        if index.get(self.value()) == Some(&id) {
            index.remove(self.value());
        }
    }
}

pub(in crate::room) struct Registration {
    pub(in crate::room) id: RoomId,
    pub(in crate::room) key: Key,
    pub(in crate::room) master_token: Option<String>,
    pub(super) match_tokens: Vec<String>,
    pub(super) player_tokens: HashMap<String, String>,
    pub(super) players: usize,
    pub(super) bots: usize,
    pub(super) registry: Weak<Mutex<Registry>>,
}

impl Registration {
    pub(in crate::room) fn rotate_invite(&mut self) -> Result<String, RoomError> {
        let Key::Invite(old) = &mut self.key else {
            return Err(RoomError::ModeNotAllowed);
        };
        let registry = self.registry.upgrade().ok_or(RoomError::Unavailable)?;
        for _ in 0..4 {
            let code = next_invite_code()?;
            let mut registry = registry.lock().map_err(|_| RoomError::Unavailable)?;
            if registry.invites.contains_key(&code) || registry.started_invites.contains_key(&code)
            {
                continue;
            }
            registry.invites.remove(old);
            registry.invites.insert(code.clone(), self.id);
            *old = code.clone();
            return Ok(code);
        }
        Err(RoomError::Unavailable)
    }
    pub(in crate::room) fn publish_reconnect(
        &self,
        peer: PeerId,
        previous: Option<&str>,
        current: &str,
        send: impl FnOnce() -> Result<(), RoomError>,
    ) -> Result<(), RoomError> {
        let registry = self.registry.upgrade().ok_or(RoomError::Unavailable)?;
        let mut registry = registry.lock().map_err(|_| RoomError::Unavailable)?;
        if registry.reconnect_tokens.contains_key(current) {
            return Err(RoomError::Unavailable);
        }
        send()?;
        if let Some(previous) = previous {
            registry.reconnect_tokens.remove(previous);
        }
        registry
            .reconnect_tokens
            .insert(current.to_owned(), (self.id, peer));
        Ok(())
    }

    pub(in crate::room) fn revoke_reconnect(&self, token: &str) {
        if let Some(registry) = self.registry.upgrade() {
            registry
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .reconnect_tokens
                .remove(token);
        }
    }
    pub(in crate::room) fn consume_player_token(&mut self, player: &str) {
        if let Some(token) = self.player_tokens.remove(player)
            && let Some(registry) = self.registry.upgrade()
        {
            let mut registry = registry.lock().unwrap_or_else(|error| error.into_inner());
            if let Some((_, player)) = registry.match_tokens.get_mut(&token) {
                *player = None;
            }
        }
    }
    pub(in crate::room) fn update_counts(&self, players: usize) {
        if let Some(registry) = self.registry.upgrade() {
            let mut registry = registry.lock().unwrap_or_else(|error| error.into_inner());
            registry.counts.insert(
                self.id,
                RoomCounts {
                    active_matches: 1,
                    player_count: players,
                    bot_count: self.bots,
                },
            );
        }
    }
    pub(in crate::room) fn consume_master_token(&mut self) {
        if let Some(token) = self.master_token.take()
            && let Some(registry) = self.registry.upgrade()
        {
            let mut registry = registry.lock().unwrap_or_else(|error| error.into_inner());
            registry.master_tokens.remove(&token);
        }
    }
    pub(in crate::room) fn disable_invite(&self) {
        if let Key::Invite(code) = &self.key
            && let Some(registry) = self.registry.upgrade()
        {
            let mut registry = registry.lock().unwrap_or_else(|error| error.into_inner());
            self.key.remove(&mut registry, self.id);
            registry.started_invites.insert(code.clone(), self.id);
            if let Some(token) = &self.master_token {
                registry.master_tokens.remove(token);
            }
        }
    }
}

impl Drop for Registration {
    fn drop(&mut self) {
        if let Some(registry) = self.registry.upgrade() {
            let mut registry = registry.lock().unwrap_or_else(|error| error.into_inner());
            self.key.remove(&mut registry, self.id);
            if let Key::Invite(code) = &self.key {
                registry.started_invites.remove(code);
            }
            registry.rooms.remove(&self.id);
            registry.reserved_players -= self.players;
            registry.reserved_bots -= self.bots;
            registry.counts.remove(&self.id);
            registry
                .reconnect_tokens
                .retain(|_, (room, _)| *room != self.id);
            for token in &self.match_tokens {
                registry.match_tokens.remove(token);
            }
        }
    }
}

pub(super) fn next_invite_code() -> Result<String, RoomError> {
    let sequence = INVITE_SEQUENCE
        .try_update(Ordering::Relaxed, Ordering::Relaxed, |value| {
            value.checked_add(1)
        })
        .map_err(|_| RoomError::Unavailable)?
        + 1;
    crate::credentials::invite_code(sequence).map_err(|_| RoomError::Unavailable)
}
