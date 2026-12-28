# Room snapshot

The `data` of a successful [`AUTH_JOIN`](commands/auth-join.md), [`JOIN_DIRECT_MASTER`](commands/join-direct-master.md), [`JOIN_DIRECT_GUEST`](commands/join-direct-guest.md) or [`RECONNECT`](commands/reconnect.md). Replace your local room state with it.

## Fields

| Field | Type | Meaning |
| --- | --- | --- |
| `room_id` | string | Room identifier |
| `room_type` | string | `direct` or `matchmaking` |
| `stage` | string | `waiting_for_players` or `in_match` |
| `peer_id` | u16 | Your id in this room |
| `master_peer_id` | u16 or `null` | `null` while a Matchmaking room waits for its Master |
| `players[]` | array | Everyone holding a seat, including disconnected players |
| `players[].peer_id` | u16 | Room id |
| `players[].player_id` | string or `null` | Matchmaking id; `null` in Direct rooms |
| `players[].team` | integer or `null` | Matchmaking team; `null` in Direct rooms |
| `players[].connected` | boolean | `false`: dropped, may still reconnect |
| `locked` | boolean | New guests are blocked |
| `start_deadline_at` | string or `null` | The room closes if the match has not started by then. `null` after the start |
| `started_at` | string or `null` | Set once the match starts |
| `invite_code` | string, **may be absent** | Only in unlocked Direct rooms that have not started. The key is omitted otherwise |
| `reconnect_token` | string | Secret for [`RECONNECT`](commands/reconnect.md). New on every join and reconnect |

## Direct room

```json
{
  "request_id": 1,
  "action": "JOIN_DIRECT_GUEST",
  "success": true,
  "error_code": null,
  "error_message": null,
  "data": {
    "room_id": "room-1",
    "room_type": "direct",
    "stage": "waiting_for_players",
    "peer_id": 2,
    "master_peer_id": 1,
    "players": [
      {
        "peer_id": 1,
        "player_id": null,
        "team": null,
        "connected": true
      },
      {
        "peer_id": 2,
        "player_id": null,
        "team": null,
        "connected": true
      }
    ],
    "locked": false,
    "start_deadline_at": "2026-01-01T12:10:00.5Z",
    "started_at": null,
    "invite_code": "1-872A",
    "reconnect_token": "Qm9ndXMtcmVjb25uZWN0LXRva2VuLWV4YW1wbGUt012"
  }
}
```

## Matchmaking room, match started by your join

```json
{
  "request_id": 1,
  "action": "AUTH_JOIN",
  "success": true,
  "error_code": null,
  "error_message": null,
  "data": {
    "room_id": "room-1",
    "room_type": "matchmaking",
    "stage": "in_match",
    "peer_id": 2,
    "master_peer_id": 1,
    "players": [
      {
        "peer_id": 1,
        "player_id": "p1",
        "team": 1,
        "connected": true
      },
      {
        "peer_id": 2,
        "player_id": "p2",
        "team": 2,
        "connected": true
      }
    ],
    "locked": false,
    "start_deadline_at": null,
    "started_at": "2026-01-01T12:00:00.123456789Z",
    "reconnect_token": "Qm9ndXMtcmVjb25uZWN0LXRva2VuLWV4YW1wbGUt012"
  }
}
```

---
[Protocol index](../protocol.md) · [Integration guide](../integration.md)
