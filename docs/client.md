# Game client integration

This guide is for developers connecting a game client to `game_relay_server`. Byte layout, opcodes, and error codes are in [protocol.md](protocol.md). Operators deploy the process with [operations.md](operations.md).

The Relay forwards opaque gameplay bytes and room events. It does not run game rules.

## Discover the server

Public HTTP (default port `7778`) and WebSocket (default port `7780`) are separate listeners.

### `GET /healthz`

```json
{
  "success": true,
  "error_code": null,
  "error_message": null,
  "data": { "status": "ok" }
}
```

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
      {
        "name": "ws",
        "path": "/ws",
        "port": 7780,
        "secure": false,
        "subprotocol": "relay.v1"
      }
    ]
  }
}
```

- `direct_rooms_enabled` follows the Admin flag `DIRECT_ROOMS_ENABLED`.
- `matchmaking_enabled` is `true` only after this Relay is verified with Matchmaking.
- For `ws`, `port` is `CLIENT_PORT` (by default `WS_PORT`), the port clients should dial. It can differ from the process listen port when a proxy or Docker mapping is in front.
- `secure: true` means clients should use `wss://` (`PUBLIC_WS_SECURE=true`).

Build the WebSocket URL as `ws://<host>:<port>/ws` or `wss://…` from those fields. The host comes from your game backend or from the Matchmaking accept payload (`client_host` / `client_port`), not from this discovery document.

`protocols` lists only the transports that accept connections right now. An operator can switch one off, or pause all new connections, at any time, so a client should:

- Set a connect timeout. A KCP listener that is off, paused or full does not answer at all.
- On a failed connect or reconnect, request `/api/protocols` again and try another listed transport. All transports share rooms, so `RECONNECT` works over any of them within `RECONNECT_GRACE_SEC`.

## Connect

1. Open a WebSocket to `/ws`.
2. Offer subprotocol `relay.v1`.
3. Send binary frames only.
4. Send an authentication command before `AUTH_TIMEOUT_SEC` elapses.

Browser clients must send an allowed `Origin`. Native clients may omit `Origin`.

If the handshake is rejected, the body uses the same JSON envelope as other public APIs. Missing or wrong subprotocol is HTTP `400` / `UNSUPPORTED_VERSION`. A disallowed Origin is HTTP `403` / `INVALID_REQUEST`. A stopped process or a process at `WS_MAX_CONNECTIONS` is HTTP `503` / `SERVICE_UNAVAILABLE`.

### TCP

When the operator enables TCP, `protocols` has a second entry:

```json
{ "name": "tcp", "port": 7777, "secure": false, "subprotocol": "relay.v1" }
```

1. Open a TCP connection to that port on the same host.
2. Send the same Relay frames, each prefixed with a 4-byte big-endian length. See [TCP transport](protocol.md#tcp-transport).
3. Send an authentication command before `AUTH_TIMEOUT_SEC` elapses.
4. Answer each empty keepalive with an empty message.
5. To leave for good, send close code `1000` before closing the socket.

A TCP stream can split or merge messages, so read exactly 4 bytes, then exactly `length` bytes. TCP and WebSocket players can share a room. Tokens travel in clear text unless a TLS proxy is in front.

### KCP

When the operator enables KCP, `protocols` also lists `{ "name": "kcp", "port": 7779, ... }` (UDP).

1. Create a KCP control block with a random non-zero `conv`, message mode, MTU 1400 or lower, and `nodelay(1, 10, 2, 1)`. These are the server defaults; if the operator changed the `KCP_*` settings, match those.
2. Send the authentication command as the first message; no length prefix is needed.
3. Call `ikcp_update` on a timer (about every 10 ms) for as long as the session lives.
4. Answer each 1-byte keepalive with a 1-byte message.
5. To leave for good, send close code `1000` and keep updating until it is acknowledged.

If the client's address changes (for example Wi-Fi to mobile data), open a new session and send `RECONNECT`. See [KCP transport](protocol.md#kcp-transport). Traffic is not encrypted.

## Direct rooms

Use this path when `direct_rooms_enabled` is true. The game client talks only to the Relay.

### 1. Create the room

`POST /api/rooms/direct`

```json
{ "max_players": 4 }
```

- Body limit: 4096 bytes. The body must be a JSON object.
- `max_players` is optional. `0` or omitted uses the Admin `ROOM_MAX_PLAYERS` cap.
- `max_players` above that cap is HTTP `400` / `INVALID_REQUEST`.
- Success is HTTP `201` with `Cache-Control: no-store`.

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

`token_ttl_seconds` is `DIRECT_MASTER_JOIN_TIMEOUT_SEC`. The creating client is the intended Master and must join before that TTL. Share `invite_code` with guests through your own channel. Keep `join_token` on the Master client only.

Disabled Direct rooms return HTTP `409` / `DIRECT_ROOMS_DISABLED`. Capacity exhaustion returns HTTP `409` / `SERVER_FULL`.

### 2. Master joins

Connect to `/ws`, then send `JOIN_DIRECT_MASTER` (`0x02`):

```json
{
  "request_id": 1,
  "data": { "join_token": "<master join token>" }
}
```

The Master token is single-use. A second join with the same token returns `INVALID_TOKEN`. Guests who join before the Master receive `ROOM_NOT_READY`.

On success the Master snapshot includes `peer_id`, `master_peer_id`, `invite_code` (if unlocked), `start_deadline_at`, and `reconnect_token`. Direct Master assignment reason is `creator`.

### 3. Guests join

Each guest opens its own WebSocket and sends `JOIN_DIRECT_GUEST` (`0x03`):

```json
{
  "request_id": 1,
  "data": { "invite_code": "1-ABCD" }
}
```

Guests cannot join a locked room (`ROOM_LOCKED`) or a room that already started (`MATCH_ALREADY_STARTED`). An unknown code is `ROOM_NOT_FOUND`. A full room is `ROOM_FULL`.

### 4. Start the match

Only the Direct Master sends `START_MATCH` (`0x1D`) with `data: {}`. Other peers receive `MATCH_STARTED`. After start, the invite code stops working.

If the Master never starts, the room closes with `start_timeout` after `DIRECT_MATCH_START_TIMEOUT_SEC`.

## Matchmaking matches

When `matchmaking_enabled` is true, Matchmaking allocates the room on this Relay and gives each game client a `join_token`. How the game obtains that token is outside this repository.

The Relay chooses the Master from the Matchmaking accept payload (`players[].is_room_master`). The game client must not invent a Master role.

Each reserved player:

1. Connects to the `client_host` / `client_port` returned to Matchmaking (the same public endpoint clients already use).
2. Sends `AUTH_JOIN` (`0x01`) with that player's `join_token`.

```json
{
  "request_id": 1,
  "data": { "join_token": "<matchmaking join token>" }
}
```

Tokens expire after `MATCHMAKING_JOIN_TOKEN_TTL_SEC` (default 60). An unknown or already consumed token returns `INVALID_TOKEN`.

Matchmaking rooms start automatically when every reserved human has joined. `START_MATCH` returns `MODE_NOT_ALLOWED`. If the preferred Master has not joined, the Relay waits `MASTER_JOIN_TIMEOUT_SEC` (default 10) after the first non-Master join, then assigns a fallback Master (`fallback_timeout`). If the lobby does not fill in time, the room closes with `start_timeout`.

Matchmaking snapshots include `player_id` and `team`. They omit `invite_code`.

## After admission

Store from the snapshot:

- `peer_id` — your id in this room
- `master_peer_id` — current Master, if assigned
- `reconnect_token` — required to resume after a drop
- `players` — current roster

Then handle events: joins, leaves, Master changes, lock, invite rotation, match start, chat, kick, and room close.

`peer_id` values are per room and are not reused while the room lives. Do not assume they match Matchmaking `player_id`.

## Master actions

The current Master may:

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

A non-Master that sends a Master-only command or Master-only relay opcode receives `NOT_MASTER`.

If the Master disconnects, the Relay migrates the role to another connected peer and broadcasts `MASTER_CHANGED`. Update local Master UI from `master_peer_id` and that event. The new Master of a Direct room that has not started can rotate the invite code.

## Gameplay relay and chat

Any admitted peer may:

- Send `RELAY_TO_MASTER` (`0x20`) with game bytes. The server stamps the sender `peer_id` on the frame the Master receives.
- Send `RELAY_PEER_PRIVATE` (`0x24`) to another connected peer.
- Send `CHAT_BROADCAST` (`0x25`) or `CHAT_PRIVATE` (`0x26`).

The Master uses `RELAY_TO_PEER`, `RELAY_BROADCAST`, and `RELAY_MULTICAST` to push state to peers. Payload bytes are copied through unchanged.

Chat is a room feature, not a gameplay channel. Broadcast chat goes to every other connected peer as `CHAT_MESSAGE` with `scope: "room"`. Private chat goes to the target with `scope: "private"`.

## Reconnect

If the socket drops without a permanent close, the Relay keeps the slot for `RECONNECT_GRACE_SEC` (default 15). Other peers see `PEER_LEFT` with `reason: "disconnected"`.

To resume:

1. Open a new WebSocket with `relay.v1`.
2. Send `RECONNECT` (`0x04`) with the latest `reconnect_token`.

```json
{
  "request_id": 2,
  "data": { "reconnect_token": "<latest reconnect token>" }
}
```

A successful reconnect returns a fresh snapshot and a **new** `reconnect_token`. Discard the previous token. A second reconnect with the old token returns `INVALID_TOKEN`. After the grace window, the slot is released and the token is invalid.

A WebSocket close with code `1000`, or a server close with code `1001`, is treated as a permanent leave: the peer is removed immediately and cannot reconnect with that token.

## Keepalive and disconnects

- Reply to WebSocket pings. The server also accepts Relay `PING` (`0x30`).
- Send traffic or pongs often enough to stay inside `WS_IDLE_TIMEOUT_SEC`.
- On `KICKED`, expect close code `4000`.
- On `ROOM_CLOSED`, tear down the session and return to the lobby or Matchmaking flow.
- Authentication failure sends a `0x06` error response, then closes the socket.

## Error handling

Public HTTP and WebSocket command failures share `error_code` values from [protocol.md](protocol.md). Show a generic message to players. Log `error_code` and `request_id` if needed. Do not log tokens.

HTTP status codes clients commonly see:

| Status | Typical `error_code` |
| --- | --- |
| `400` | `INVALID_REQUEST`, `UNSUPPORTED_VERSION` |
| `403` | `INVALID_REQUEST` (Origin) |
| `409` | `DIRECT_ROOMS_DISABLED`, `SERVER_FULL` |
| `429` | `RATE_LIMITED` |
| `503` | `SERVICE_UNAVAILABLE` |

## Client checklist

- Require `relay.v1` and binary frames.
- Read `max_packet_size_bytes` and never send a larger frame.
- Put `peer_id = 0` on every JSON command.
- Treat gameplay payloads as opaque.
- Never send a sender id and expect the server to trust it.
- Persist `reconnect_token` in memory for the session; replace it after every successful join or reconnect.
- Drive Master UI from server events, including migration.
- Do not log `join_token`, `reconnect_token`, or invite codes.
- Handle `ROOM_CLOSED`, kick, idle timeout, and Matchmaking token TTL.
