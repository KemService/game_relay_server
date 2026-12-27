# Game client integration

This guide is for developers connecting a game client to `game_relay_server`. Byte layout, opcodes, events and error codes are in [protocol.md](protocol.md).

The Relay forwards opaque gameplay bytes and room events. It does not run game rules.

## Quick start

Ask whoever runs the server for its host name and HTTP port (default `7778`). Then, for a Direct room over WebSocket:

| Step | Client | Server answers |
| --- | --- | --- |
| 1 | `GET /api/protocols` | Transports and their ports |
| 2 | `POST /api/rooms/direct` with `{}` | `join_token`, `invite_code` |
| 3 | Open `ws://<host>:<port>/ws` with subprotocol `relay.v1` | Handshake |
| 4 | Send `JOIN_DIRECT_MASTER` | Snapshot with `peer_id` and `reconnect_token` |
| 5 | Each other player connects the same way and sends `JOIN_DIRECT_GUEST` | Snapshot; the Master gets `PEER_JOINED` |
| 6 | Master sends `START_MATCH` | Response, then `MATCH_STARTED` to everyone |
| 7 | Exchange `RELAY_TO_MASTER` and `RELAY_BROADCAST` frames | Frames stamped with the sender's `peer_id` |

A frame is 1 byte of opcode, 2 bytes of `peer_id` (big-endian), then the payload. Step 4 on the wire:

```text
02 00 00 {"request_id":1,"data":{"join_token":"<token>"}}
```

`0x02` is the opcode and `00 00` the `peer_id`; the JSON follows as UTF-8 bytes. A gameplay message "hi" from a guest to the Master:

```text
20 00 00 68 69
```

## Public HTTP API

All responses use this envelope:

```json
{ "success": true, "error_code": null, "error_message": null, "data": {} }
```

Unknown paths return `404` and wrong methods `405`, both with `INVALID_REQUEST`.

### `GET /healthz`

Success `data` is `{ "status": "ok" }`.

### `GET /api/protocols`

```json
{
  "success": true,
  "error_code": null,
  "error_message": null,
  "data": {
    "direct_rooms_enabled": true,
    "matchmaking_enabled": false,
    "max_packet_size_bytes": 65536,
    "protocols": [
      { "name": "ws", "path": "/ws", "port": 7780, "secure": false, "subprotocol": "relay.v1" }
    ]
  }
}
```

- `direct_rooms_enabled`: you may create Direct rooms.
- `matchmaking_enabled`: this server can receive matches from Matchmaking.
- `port` is the port to dial. `secure: true` means use `wss://`.
- There is no host in this document. Use the host from your game backend, or `client_host` from your Matchmaking result.

`protocols` lists only the transports that accept connections right now, and can be empty. An operator can switch one off, or pause new connections, at any time, so:

- Set a connect timeout. A KCP listener that is off, paused or full does not answer at all.
- On a failed connect or reconnect, request `/api/protocols` again and try another listed transport. All transports share rooms.

### `POST /api/rooms/direct`

```json
{ "max_players": 4 }
```

Send `Content-Type: application/json`. The body is a JSON object of at most 4096 bytes, with no other fields. `max_players` is optional; `0` or omitted uses the server's per-room maximum (default 16).

Success is HTTP `201`:

```json
{
  "success": true,
  "error_code": null,
  "error_message": null,
  "data": {
    "room_id": "…",
    "invite_code": "1-ABCD",
    "join_token": "<master join token>",
    "token_ttl_seconds": 60
  }
}
```

| Status | `error_code` | Meaning |
| --- | --- | --- |
| `400` | `INVALID_REQUEST` | Bad body, or `max_players` above the maximum |
| `409` | `DIRECT_ROOMS_DISABLED` | Direct rooms are turned off |
| `409` | `SERVER_FULL` | No capacity |
| `429` | `RATE_LIMITED` | Too many rooms are being created; retry after a second |
| `503` | `SERVICE_UNAVAILABLE` | Server is paused, stopped or busy |

The creator is the Master and must join within `token_ttl_seconds`. Share `invite_code` with guests through your own channel. Keep `join_token` on the Master client only.

## Connect

### WebSocket

1. Open a WebSocket to `/ws` and offer subprotocol `relay.v1`.
2. Send binary frames only.
3. Send an authentication command within the authentication timeout (default 10 seconds).

Browser clients send an `Origin`, which the server may restrict; ask the operator to allow your game's origin. Native clients may omit it.

A rejected handshake uses the JSON envelope:

| Status | `error_code` | Meaning |
| --- | --- | --- |
| `400` | `UNSUPPORTED_VERSION` | `relay.v1` not offered |
| `403` | `INVALID_REQUEST` | `Origin` not allowed |
| `404` | `INVALID_REQUEST` | WebSocket is switched off |
| `503` | `SERVICE_UNAVAILABLE` | Server is paused, stopped or full |

### TCP

Available when `protocols` has an entry named `tcp`.

1. Open a TCP connection to its port.
2. Send the same Relay frames, each prefixed with a 4-byte big-endian length. See [TCP transport](protocol.md#tcp-transport).
3. Answer each empty keepalive with an empty message.
4. To leave for good, send close code `1000` before closing the socket.

A TCP stream can split or merge messages, so read exactly 4 bytes, then exactly `length` bytes. Traffic is not encrypted unless the operator puts a TLS proxy in front.

### KCP

Available when `protocols` has an entry named `kcp` (UDP).

1. Create a KCP control block with a random non-zero `conv`, message mode, MTU 1400 or lower, and `nodelay(1, 10, 2, 1)`. These are the server defaults; confirm them with the operator.
2. Send the authentication command as the first message, with no length prefix.
3. Call `ikcp_update` on a timer (about every 10 ms) for as long as the session lives.
4. Answer each 1-byte keepalive with a 1-byte message.
5. To leave for good, send close code `1000` and keep updating until it is acknowledged.

If the client's address changes (for example Wi-Fi to mobile data), open a new session and send `RECONNECT`. See [KCP transport](protocol.md#kcp-transport). Traffic is not encrypted.

## Direct rooms

Use this path when `direct_rooms_enabled` is true. The game client talks only to the Relay.

### 1. Create the room

[`POST /api/rooms/direct`](#post-apiroomsdirect), from the Master client.

### 2. Master joins

Connect, then send `JOIN_DIRECT_MASTER` (`0x02`):

```json
{ "request_id": 1, "data": { "join_token": "<master join token>" } }
```

The token is single-use; a second join returns `INVALID_TOKEN`. The snapshot includes `peer_id`, `master_peer_id`, `invite_code`, `start_deadline_at` and `reconnect_token`.

### 3. Guests join

Each guest opens its own connection and sends `JOIN_DIRECT_GUEST` (`0x03`):

```json
{ "request_id": 1, "data": { "invite_code": "1-ABCD" } }
```

| `error_code` | Meaning |
| --- | --- |
| `ROOM_NOT_READY` | The Master has not joined yet; retry shortly |
| `ROOM_NOT_FOUND` | Unknown or replaced code |
| `ROOM_FULL` | No free slot |
| `ROOM_LOCKED` | The Master locked the room |
| `MATCH_ALREADY_STARTED` | Too late |

### 4. Start the match

The Master sends `START_MATCH` (`0x1D`) with `data: {}`. Everyone, the Master included, receives `MATCH_STARTED`. The invite code then stops working and nobody new can join.

If the Master does not start within 10 minutes of joining (server setting), the room closes with `start_timeout`.

## Matchmaking matches

Matchmaking allocates the room on this Relay and gives each player a `join_token`, together with `client_host` and `client_port`. How your game receives them depends on your Matchmaking integration.

Each player:

1. Connects to `client_host` / `client_port` (WebSocket).
2. Sends `AUTH_JOIN` (`0x01`):

```json
{ "request_id": 1, "data": { "join_token": "<matchmaking join token>" } }
```

- Tokens expire (default 60 seconds). An unknown or used token returns `INVALID_TOKEN`.
- The match starts automatically once every human player has joined; `START_MATCH` returns `MODE_NOT_ALLOWED`.
- The server picks the Master from the Matchmaking data. If that player is late, another player becomes Master 10 seconds after the first join (server setting), with reason `fallback_timeout`. Never assume who the Master is.
- Until the match starts, a player who leaves for good closes the room with `start_timeout`. So does a lobby that does not fill in time.
- Snapshots include `player_id` and `team`, and no `invite_code`.
- If the match carries user data, [`USER_DATA`](protocol.md#user-data) events follow with each joined player's `user_data`. The Master changes it with `UPDATE_USER_DATA`; send the final values before `CLOSE_ROOM`.

## After admission

Keep from the snapshot:

- `peer_id`: your id in this room
- `master_peer_id`: current Master, or `null`
- `reconnect_token`: needed to resume after a drop
- `players`: roster, including players who are disconnected but still hold a slot (`connected: false`)

Then apply [events](protocol.md#events): joins, leaves, Master changes, lock, invite code, match start, chat, kick and room close.

`peer_id` values are per room and are not reused while the room lives. They are unrelated to Matchmaking `player_id`.

## Master actions

| Action | Opcode | Direct | Matchmaking |
| --- | --- | --- | --- |
| Start match | `START_MATCH` | Yes | No |
| Lock / unlock | `LOCK_ROOM` / `UNLOCK_ROOM` | Yes | Yes |
| Kick | `KICK_PEER` | Yes | Yes |
| Close room | `CLOSE_ROOM` | Yes | Yes |
| Rotate invite | `ROTATE_INVITE_CODE` | Yes, before start | No |
| Relay to one peer | `RELAY_TO_PEER` | Yes | Yes |
| Relay to everyone else | `RELAY_BROADCAST` | Yes | Yes |
| Relay to a subset | `RELAY_MULTICAST` | Yes | Yes |

A non-Master gets `NOT_MASTER`, and is disconnected after repeating it several times. Drive the Master UI from `master_peer_id`.

The Master role moves to another player when the Master leaves for good or does not reconnect in time; everyone receives `MASTER_CHANGED`. While a dropped Master can still reconnect, they keep the role.

## Gameplay relay and chat

Any admitted player may send:

- `RELAY_TO_MASTER` (`0x20`): the Master receives it with your `peer_id`. While the Master is missing, messages are queued for them.
- `RELAY_PEER_PRIVATE` (`0x24`): to one connected player.
- `CHAT_BROADCAST` (`0x25`) or `CHAT_PRIVATE` (`0x26`).

The Master pushes state with `RELAY_TO_PEER`, `RELAY_BROADCAST` and `RELAY_MULTICAST`. Payload bytes are copied unchanged.

Chat arrives as `CHAT_MESSAGE` with `scope` `room` or `private`. Use it for chat, not gameplay.

## Reconnect

If the connection drops, the server keeps your slot for a grace period (default 15 seconds). Others see `PEER_LEFT` with `reason: "disconnected"`; if you do not return in time they see a second one with `reason: "left"`.

1. Open a new connection, over any transport.
2. Send `RECONNECT` (`0x04`):

```json
{ "request_id": 2, "data": { "reconnect_token": "<latest reconnect token>" } }
```

Success returns a fresh snapshot with a **new** `reconnect_token`; discard the old one.

`INVALID_TOKEN` can also mean the server has not noticed the drop yet, which can take as long as the idle timeout (default 45 seconds) when the network fails silently. Retry every few seconds for about a minute before giving up.

### Leaving for good

These remove you at once, with no reconnect:

- Closing with code `1000` (over WebSocket, also a close frame without a code)
- Being kicked
- The server closing with `1001` (server stop or reset)

## Keepalive and close codes

- Reply to WebSocket pings (most libraries do). Relay `PING` (`0x30`) measures round-trip time.
- Send something, or answer pings, within the idle timeout (default 45 seconds).

| Close code | Meaning |
| --- | --- |
| `1000` | Room closed, after `ROOM_CLOSED` |
| `1001` | Server is stopping |
| `1008` | Authentication failed or timed out, idle, or too many violations or dropped frames |
| `1009` | Frame too large |
| `4000` | Kicked, after `KICKED` |

## Error handling

Match on `error_code`, never on `error_message`; the full list is in [protocol.md](protocol.md#error-codes). Show players a generic message and log `error_code` and `request_id`. A failed authentication returns a `0x06` response and then closes the connection.

## Client checklist

- Require `relay.v1` and binary frames.
- Read `max_packet_size_bytes` and never send a larger frame.
- Send fewer than 120 messages per second (default limit), including pings.
- Put `peer_id = 0` on every JSON command and use a new non-zero `request_id` each time.
- Treat gameplay payloads as opaque.
- Replace `reconnect_token` after every successful join or reconnect.
- Drive Master UI from server events, including migration.
- Do not log `join_token`, `reconnect_token` or invite codes.
- Handle `ROOM_CLOSED`, kick, idle timeout and Matchmaking token expiry.
