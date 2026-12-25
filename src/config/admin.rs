use serde::{Deserialize, Serialize};

use super::{
    ConfigError,
    startup::{deadline_fits, parsed},
};

/// Copy this configuration when allocating a room so existing rooms retain
/// their original limits and deadlines after an Admin update.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE", deny_unknown_fields)]
pub struct AdminConfig {
    pub direct_rooms_enabled: bool,
    pub max_rooms: usize,
    pub max_players: usize,
    pub max_bots: usize,
    pub room_max_players: u16,
    pub direct_master_join_timeout_sec: u64,
    pub direct_match_start_timeout_sec: u64,
    pub matchmaking_join_token_ttl_sec: u64,
    pub matchmaking_match_start_timeout_sec: u64,
    pub room_empty_timeout_sec: u64,
    pub room_max_duration_sec: u64,
    pub auth_timeout_sec: u64,
}

impl Default for AdminConfig {
    fn default() -> Self {
        Self {
            direct_rooms_enabled: true,
            max_rooms: 200,
            max_players: 500,
            max_bots: 500,
            room_max_players: 16,
            direct_master_join_timeout_sec: 60,
            direct_match_start_timeout_sec: 600,
            matchmaking_join_token_ttl_sec: 60,
            matchmaking_match_start_timeout_sec: 180,
            room_empty_timeout_sec: 15,
            room_max_duration_sec: 7200,
            auth_timeout_sec: 10,
        }
    }
}

impl AdminConfig {
    pub(super) fn from_env() -> Result<Self, ConfigError> {
        let defaults = Self::default();
        let config = Self {
            direct_rooms_enabled: parsed("DIRECT_ROOMS_ENABLED", defaults.direct_rooms_enabled)?,
            max_rooms: parsed("MAX_ROOMS", defaults.max_rooms)?,
            max_players: parsed("MAX_PLAYERS", defaults.max_players)?,
            max_bots: parsed("MAX_BOTS", defaults.max_bots)?,
            room_max_players: parsed("ROOM_MAX_PLAYERS", defaults.room_max_players)?,
            direct_master_join_timeout_sec: parsed(
                "DIRECT_MASTER_JOIN_TIMEOUT_SEC",
                defaults.direct_master_join_timeout_sec,
            )?,
            direct_match_start_timeout_sec: parsed(
                "DIRECT_MATCH_START_TIMEOUT_SEC",
                defaults.direct_match_start_timeout_sec,
            )?,
            matchmaking_join_token_ttl_sec: parsed(
                "MATCHMAKING_JOIN_TOKEN_TTL_SEC",
                defaults.matchmaking_join_token_ttl_sec,
            )?,
            matchmaking_match_start_timeout_sec: parsed(
                "MATCHMAKING_MATCH_START_TIMEOUT_SEC",
                defaults.matchmaking_match_start_timeout_sec,
            )?,
            room_empty_timeout_sec: parsed(
                "ROOM_EMPTY_TIMEOUT_SEC",
                defaults.room_empty_timeout_sec,
            )?,
            room_max_duration_sec: parsed("ROOM_MAX_DURATION_SEC", defaults.room_max_duration_sec)?,
            auth_timeout_sec: parsed("AUTH_TIMEOUT_SEC", defaults.auth_timeout_sec)?,
        };
        config.validate().map_err(ConfigError::Invalid)?;
        Ok(config)
    }

    pub(super) fn validate(self) -> Result<(), &'static str> {
        if self.max_rooms == 0 {
            return Err("MAX_ROOMS");
        }
        if self.max_players == 0 {
            return Err("MAX_PLAYERS");
        }
        if self.room_max_players == 0 {
            return Err("ROOM_MAX_PLAYERS");
        }
        for (name, seconds) in [
            (
                "DIRECT_MASTER_JOIN_TIMEOUT_SEC",
                self.direct_master_join_timeout_sec,
            ),
            (
                "DIRECT_MATCH_START_TIMEOUT_SEC",
                self.direct_match_start_timeout_sec,
            ),
            (
                "MATCHMAKING_JOIN_TOKEN_TTL_SEC",
                self.matchmaking_join_token_ttl_sec,
            ),
            (
                "MATCHMAKING_MATCH_START_TIMEOUT_SEC",
                self.matchmaking_match_start_timeout_sec,
            ),
            ("ROOM_EMPTY_TIMEOUT_SEC", self.room_empty_timeout_sec),
            ("ROOM_MAX_DURATION_SEC", self.room_max_duration_sec),
            ("AUTH_TIMEOUT_SEC", self.auth_timeout_sec),
        ] {
            if (seconds == 0 && name != "ROOM_MAX_DURATION_SEC") || !deadline_fits(seconds) {
                return Err(name);
            }
        }
        Ok(())
    }

    pub(super) fn keys() -> &'static [&'static str] {
        &[
            "DIRECT_ROOMS_ENABLED",
            "MAX_ROOMS",
            "MAX_PLAYERS",
            "MAX_BOTS",
            "ROOM_MAX_PLAYERS",
            "DIRECT_MASTER_JOIN_TIMEOUT_SEC",
            "DIRECT_MATCH_START_TIMEOUT_SEC",
            "MATCHMAKING_JOIN_TOKEN_TTL_SEC",
            "MATCHMAKING_MATCH_START_TIMEOUT_SEC",
            "ROOM_EMPTY_TIMEOUT_SEC",
            "ROOM_MAX_DURATION_SEC",
            "AUTH_TIMEOUT_SEC",
        ]
    }
}
