# Relay protocol (`relay.v1`)

This document is the wire reference for game clients. For the integration flow, see [client.md](client.md).

Clients use WebSocket binary frames, raw TCP, or KCP over UDP, depending on which transports the operator has switched on. All share rooms, opcodes, and limits.

## Transport

- Path: `/ws` on the WebSocket listener (`WS_PORT`, default `7780`), which is separate from the HTTP API.
- Subprotocol: `relay.v1` (required). The handshake fails with HTTP `400` and `UNSUPPORTED_VERSION` if the client does not offer it.
- Messages: WebSocket **binary** frames. A text frame is treated as `INVALID_FRAME`.
- Native SDKs may omit the `Origin` header. Browser clients must send an Origin allowed by `WS_ALLOWED_ORIGINS`.
- Default maximum frame size: `MAX_PACKET_SIZE_BYTES` (65536). `GET /api/protocols` returns the live value as `max_packet_size_bytes`.

Every Relay frame is one WebSocket binary message, one TCP message body, or one KCP message.

## TCP transport

The TCP listener (`TCP_PORT`, default `7777`) has no handshake and no TLS. The protocol version is `relay.v1`. Every message is a length followed by that many bytes:

```text
offset  size    field
0       4       length (u32, big-endian; excludes these 4 bytes)
4       length  body
```

| `length` | Body | WebSocket equivalent |
| --- | --- | --- |
| `0` | Empty keepalive | Ping / pong |
| `2` | Close code (`u16`, big-endian) | Close frame |
| `3` or more | One Relay frame, as in [Frame layout](#frame-layout) | Binary message |
| `1` | `INVALID_FRAME` | |

- The server sends a keepalive every `TCP_PING_INTERVAL_SEC`. The client must send traffic (a keepalive or `PING`) within `TCP_IDLE_TIMEOUT_SEC`.
- A client that sends close code `1000` leaves permanently. A connection that drops without it keeps the slot for reconnect.
- Where this document says the server closes with a code, over TCP it sends the 2-byte close message and then closes the socket.
- A `length` above the packet limit is `PACKET_TOO_LARGE` and closes the connection.
- A connection is closed without any message when the server is stopped or at `TCP_MAX_CONNECTIONS`.

## KCP transport

The KCP listener (`KCP_PORT`, UDP, default `7779`) speaks plain [KCP](https://github.com/skywind3000/kcp): no extra header, handshake, or encryption. The protocol version is `relay.v1`.

- The client picks a `conv` (use a random non-zero `u32`) and sends its authentication command as the first message. The session is identified by source address and `conv`.
- Use message mode (`stream = 0`). Each KCP message is one of:

| Message length | Body |
| --- | --- |
| `1` | Keepalive (any byte; the server sends `0x00`) |
| `2` | Close code (`u16`, big-endian) |
| `3` or more | One Relay frame |

- Keepalive, close, and packet-limit rules are those of [TCP transport](#tcp-transport), with the 1-byte keepalive.
- By default the server uses MTU 1400, windows of 128, and no-delay mode (`nodelay=1, interval=10, resend=2, nc=1`). The operator can change these with `KCP_MTU`, `KCP_WINDOW`, `KCP_NODELAY`, `KCP_INTERVAL_MS`, `KCP_FAST_RESEND` and `KCP_CONGESTION_CONTROL`. Clients should match, and must keep calling `ikcp_update`.
- A message is at most 127 fragments, so `MAX_PACKET_SIZE_BYTES` cannot exceed `127 * (KCP_MTU - 24)` while KCP is enabled (174752 with the default MTU).
- KCP sessions use at most `KCP_MAX_CONNECTIONS` (default 2500), with their own `KCP_PING_INTERVAL_SEC` and `KCP_IDLE_TIMEOUT_SEC`. Datagrams that cannot open a session are ignored.

## Frame layout

```text
offset  size  field
0       1     opcode (u8)
1       2     peer_id (u16, big-endian)
3       ...   payload
```

The header is always 3 bytes. A shorter frame is `INVALID_FRAME`. A frame larger than the packet limit is `PACKET_TOO_LARGE`.

`peer_id` meaning:

| Direction | Opcode class | `peer_id` |
| --- | --- | --- |
| Client → server | Command, ping | Must be `0` |
| Client → server | `RELAY_TO_PEER`, `RELAY_PEER_PRIVATE` | Target peer |
| Client → server | `RELAY_TO_MASTER`, `RELAY_BROADCAST`, `RELAY_MULTICAST` | Ignored; the server stamps the sender |
| Server → client | Response `0x06` | Recipient peer, or `0` before admission |
| Server → client | Event | `0` |
| Server → client | Relayed gameplay | Sender peer assigned by the server |
| Server → client | Pong `0x31` | `0` |

The server never trusts a client-supplied sender id on `RELAY_TO_MASTER`. Forwarded relay frames always carry the authenticated sender.

## Client opcodes

| Opcode | Name | Payload |
| --- | --- | --- |
| `0x01` | `AUTH_JOIN` | JSON command |
| `0x02` | `JOIN_DIRECT_MASTER` | JSON command |
| `0x03` | `JOIN_DIRECT_GUEST` | JSON command |
| `0x04` | `RECONNECT` | JSON command |
| `0x14` | `CLOSE_ROOM` | JSON command |
| `0x16` | `KICK_PEER` | JSON command |
| `0x18` | `LOCK_ROOM` | JSON command |
| `0x19` | `UNLOCK_ROOM` | JSON command |
| `0x1B` | `ROTATE_INVITE_CODE` | JSON command |
| `0x1D` | `START_MATCH` | JSON command |
| `0x20` | `RELAY_TO_MASTER` | Game bytes |
| `0x21` | `RELAY_TO_PEER` | Game bytes |
| `0x22` | `RELAY_BROADCAST` | Game bytes |
| `0x23` | `RELAY_MULTICAST` | Target list + game bytes |
| `0x24` | `RELAY_PEER_PRIVATE` | Game bytes |
| `0x25` | `CHAT_BROADCAST` | JSON command |
| `0x26` | `CHAT_PRIVATE` | JSON command |
| `0x30` | `PING` | 8-byte nonce |

Unknown opcodes, server-only opcodes (`0x06`, `0x10`–`0x13`, `0x15`, `0x17`, `0x1A`, `0x1C`, `0x1E`, `0x27`, `0x31`), and any other value are `INVALID_FRAME`.

The first frame after the WebSocket handshake must be an authentication command: `AUTH_JOIN`, `JOIN_DIRECT_MASTER`, `JOIN_DIRECT_GUEST`, or `RECONNECT`. Any other opcode before admission is `NOT_AUTHENTICATED`. After admission, sending an authentication opcode is `INVALID_REQUEST`.

The server disconnects a socket that does not send an authentication frame within `AUTH_TIMEOUT_SEC` (Admin-configurable, default 10 seconds).

## JSON commands

Command payload is UTF-8 JSON:

```json
{
  "request_id": 1,
  "data": {}
}
```

Rules:

- The payload must be a JSON object. Nesting deeper than 16 is rejected.
- `request_id` is a non-zero `u32` (`1` … `4294967295`). `0`, negatives, strings, floats, and duplicates are `INVALID_REQUEST`.
- `data` is required and must be a JSON object.
- Unknown fields on the outer object are ignored. Unknown fields inside `data` are rejected (`deny_unknown_fields`).
- Duplicate `request_id` or `data` keys are `INVALID_REQUEST`.
- String limits are **UTF-8 bytes**, not Unicode scalar counts.

### `data` by opcode

| Opcode | `data` | Limits |
| --- | --- | --- |
| `AUTH_JOIN`, `JOIN_DIRECT_MASTER` | `{ "join_token": "<token>" }` | Non-empty, at most 1024 bytes |
| `JOIN_DIRECT_GUEST` | `{ "invite_code": "<code>" }` | Non-empty, at most 25 bytes |
| `RECONNECT` | `{ "reconnect_token": "<token>" }` | Non-empty, at most 1024 bytes |
| `KICK_PEER` | `{ "target_peer_id": 2, "reason": "optional" }` | `target_peer_id` is a non-zero `u16`. `reason` is optional, at most 256 bytes, and may be empty |
| `CHAT_BROADCAST` | `{ "message": "..." }` | At most 2048 bytes; empty allowed |
| `CHAT_PRIVATE` | `{ "target_peer_id": 2, "message": "..." }` | Same message limit |
| `CLOSE_ROOM`, `LOCK_ROOM`, `UNLOCK_ROOM`, `ROTATE_INVITE_CODE`, `START_MATCH` | `{}` | Empty object |

Issued Relay tokens are 43-character URL-safe Base64 (`A–Z`, `a–z`, `0–9`, `-`, `_`). Invite codes look like `{sequence}-{4 chars}` using alphabet `ABCDEFGHJKLMNPQRSTUVWXYZ23456789`.

Do not log `join_token`, `reconnect_token`, or invite codes.

## Relay payloads

Gameplay payloads are opaque bytes. The Relay does not parse them.

| Opcode | Who may send | Header `peer_id` | Payload |
| --- | --- | --- | --- |
| `RELAY_TO_MASTER` | Any admitted peer except the current Master | Ignored | Game bytes |
| `RELAY_TO_PEER` | Current Master | Target peer | Game bytes |
| `RELAY_BROADCAST` | Current Master | Ignored | Game bytes |
| `RELAY_MULTICAST` | Current Master | Ignored | See below |
| `RELAY_PEER_PRIVATE` | Any admitted peer | Target peer | Game bytes |

`RELAY_TO_PEER`, `RELAY_BROADCAST`, and `RELAY_MULTICAST` from a non-Master return `NOT_MASTER`. Repeated `NOT_MASTER` violations can close the socket (`MAX_PROTOCOL_VIOLATIONS`, default 5).

If the Master is not yet assigned, `RELAY_TO_MASTER` is queued up to `PRE_MASTER_QUEUE_SIZE` (default 128). A full queue returns `SERVICE_UNAVAILABLE`. A Master sending `RELAY_TO_MASTER` gets `TARGET_NOT_FOUND`.

Multicast payload:

```text
count:u8 | peer_id:u16 BE × count | game bytes
```

Each listed `peer_id` must be non-zero. A truncated list is `INVALID_FRAME`. Unknown or self targets are skipped. Duplicate targets are delivered once.

`RELAY_TO_PEER` and `RELAY_PEER_PRIVATE` with a missing target, a disconnected target, or the sender as target return `TARGET_NOT_FOUND`. Broadcast and private relay skip the sender.

Relay frames have no `request_id`. Success is silent. Failure is a `0x06` response with `request_id: null`.

## Ping

Client ping `0x30` payload is exactly 8 bytes: a big-endian `u64` nonce. The server replies with pong `0x31`, `peer_id` `0`, and the same 8 bytes.

The server also sends WebSocket ping frames every `WS_PING_INTERVAL_SEC` (default 15). A connection with no inbound activity for `WS_IDLE_TIMEOUT_SEC` (default 45) is closed with code `1008`.

## Server opcodes

| Opcode | Name | Payload |
| --- | --- | --- |
| `0x06` | Response | JSON |
| `0x10` | `PEER_JOINED` | JSON event |
| `0x11` | `PEER_LEFT` | JSON event |
| `0x12` | `MASTER_ASSIGNED` | JSON event |
| `0x13` | `MASTER_CHANGED` | JSON event |
| `0x15` | `ROOM_CLOSED` | JSON event |
| `0x17` | `KICKED` | JSON event |
| `0x1A` | `ROOM_LOCK_CHANGED` | JSON event |
| `0x1C` | `INVITE_CODE_CHANGED` | JSON event |
| `0x1E` | `MATCH_STARTED` | JSON event |
| `0x20`–`0x24` | Relayed gameplay | Same opcode the sender used; `peer_id` is the sender |
| `0x27` | `CHAT_MESSAGE` | JSON event |
| `0x31` | Pong | 8-byte nonce |

### Response (`0x06`)

```json
{
  "request_id": 1,
  "action": "AUTH_JOIN",
  "success": true,
  "error_code": null,
  "error_message": null,
  "data": {}
}
```

- `action` is the `SCREAMING_SNAKE_CASE` command name, or `null` if the opcode could not be decoded.
- On failure, `success` is `false`, `data` is `null`, and `error_code` / `error_message` are set.
- Successful commands other than join/reconnect/start/rotate usually return `data: null`.
- `START_MATCH` success data: `{ "started_at": "<RFC 3339 UTC>" }`.
- `ROTATE_INVITE_CODE` success data: `{ "invite_code": "<code>" }`.

Join and reconnect success `data` is a snapshot:

```json
{
  "room_id": "…",
  "room_type": "direct",
  "stage": "waiting_for_players",
  "peer_id": 1,
  "master_peer_id": 1,
  "players": [
    {
      "peer_id": 1,
      "player_id": null,
      "team": null,
      "connected": true
    }
  ],
  "locked": false,
  "start_deadline_at": "2026-01-01T00:00:00Z",
  "started_at": null,
  "invite_code": "1-ABCD",
  "reconnect_token": "<token>"
}
```

| Field | Notes |
| --- | --- |
| `room_type` | `direct` or `matchmaking` |
| `stage` | `waiting_for_players` or `in_match` |
| `peer_id` | Assigned by the server; starts at 1 and increases |
| `master_peer_id` | `null` if Matchmaking has not assigned a Master yet |
| `players[].player_id` / `team` | Set for Matchmaking members; `null` in Direct rooms |
| `invite_code` | Present only for unlocked Direct rooms that have not started. Omitted when locked, started, or Matchmaking |
| `start_deadline_at` | RFC 3339 UTC, or `null` |
| `started_at` | RFC 3339 UTC after the match starts; otherwise `null` |
| `reconnect_token` | Store this. Each successful join or reconnect issues a new token |

The join snapshot is the first server binary frame after a successful authentication command. Later events follow.

### Events

Event frames use `peer_id` `0` and JSON `{ "data": { … } }`.

| Opcode | `data` |
| --- | --- |
| `0x10` | `{ "peer_id", "player_id", "team", "reason" }` — `reason`: `joined` or `reconnected` |
| `0x11` | `{ "peer_id", "reason" }` — `reason`: `disconnected`, `left`, or `kicked` |
| `0x12` | `{ "master_peer_id", "reason" }` — `reason`: `preferred`, `fallback_timeout`, `first_joined`, or `creator` |
| `0x13` | `{ "old_master_peer_id", "master_peer_id", "reason" }` — `reason`: `master_left` |
| `0x15` | `{ "reason" }` — see close reasons below |
| `0x17` | `{ "master_peer_id", "reason" }` — sent to the kicked peer; the socket then closes with code `4000` |
| `0x1A` | `{ "locked", "master_peer_id" }` |
| `0x1C` | `{ "invite_code" }` |
| `0x1E` | `{ "started_at" }` |
| `0x27` | `{ "sender_peer_id", "scope", "message" }` — `scope`: `room` or `private` |

The joining or reconnecting peer does not receive its own `PEER_JOINED` event. Chat is delivered to other peers; the sender receives the command response.

Room close reasons:

| `reason` | Meaning |
| --- | --- |
| `master_closed` | Master sent `CLOSE_ROOM` |
| `master_left` | Defined close reason. Current rooms migrate the Master instead of closing when the Master leaves |
| `empty_timeout` | No connected or reserved peers for `ROOM_EMPTY_TIMEOUT_SEC` |
| `max_duration` | `ROOM_MAX_DURATION_SEC` elapsed after match start (`0` disables) |
| `server_shutdown` | Process shutdown or stop |
| `join_timeout` | Direct Master did not join in time, or Matchmaking tokens expired before the room filled |
| `start_timeout` | Direct match was not started in time, or a Matchmaking peer left during lobby |

When the Master disconnects, `MASTER_DISCONNECT_POLICY` is `migrate`: another connected peer becomes Master and the room emits `MASTER_CHANGED`. If nobody is connected, the next reconnecting peer can become Master.

## HTTP JSON envelope

Public HTTP APIs use:

```json
{
  "success": true,
  "error_code": null,
  "error_message": null,
  "data": {}
}
```

`GET /healthz` success data is `{ "status": "ok" }`.

## Error codes

Names and messages are stable. Match on `error_code`, not on the English message.

| `error_code` | `error_message` |
| --- | --- |
| `INVALID_FRAME` | Invalid relay frame. |
| `INVALID_REQUEST` | Invalid request. |
| `INVALID_TOKEN` | Invalid token. |
| `TOKEN_EXPIRED` | Token expired. |
| `ROOM_NOT_FOUND` | Room not found. |
| `ROOM_FULL` | Room is full. |
| `MODE_NOT_ALLOWED` | Operation is unavailable in this room mode. |
| `NOT_MASTER` | Master role required. |
| `TARGET_NOT_FOUND` | Target peer is unavailable. |
| `RATE_LIMITED` | Rate limit exceeded. |
| `PACKET_TOO_LARGE` | Relay frame exceeds the size limit. |
| `SERVER_FULL` | Server is full. |
| `INTERNAL_ERROR` | Internal error. |
| `NOT_AUTHENTICATED` | Authentication required. |
| `UNSUPPORTED_VERSION` | A supported WebSocket subprotocol is required. |
| `ROOM_LOCKED` | Room is locked. |
| `ROOM_NOT_READY` | Room is not ready. |
| `MATCH_ALREADY_STARTED` | Match already started. |
| `DIRECT_ROOMS_DISABLED` | Direct rooms are disabled. |
| `SERVICE_UNAVAILABLE` | Service is unavailable. |

`TOKEN_EXPIRED` is reserved in the protocol. Expired Direct Master tokens and unknown reconnect tokens currently return `INVALID_TOKEN`. A guest invite for a started match returns `MATCH_ALREADY_STARTED`. A guest invite before the Master has joined returns `ROOM_NOT_READY`.

Failed authentication closes the WebSocket with code `1008`, or `1009` for `PACKET_TOO_LARGE`.

## Rate limits

After admission, inbound frames are limited to `MAX_PACKETS_PER_SEC` (default 120) with a burst of twice that. Excess frames are dropped. The first drop in a burst may return `RATE_LIMITED`. After `RATE_LIMIT_KICK_AFTER` dropped frames (default 50), the socket closes with `1008`.

`POST /api/rooms/direct` is limited to 120 requests per second on the process.

## Mode rules

| Command | Direct | Matchmaking |
| --- | --- | --- |
| `START_MATCH` | Master only | `MODE_NOT_ALLOWED` (starts automatically when every reserved player has joined) |
| `ROTATE_INVITE_CODE` | Master only, before the match starts | `MODE_NOT_ALLOWED` |
| `LOCK_ROOM` / `UNLOCK_ROOM` | Master only | Master only |
| `KICK_PEER` / `CLOSE_ROOM` | Master only | Master only |
| Chat | Any admitted peer | Any admitted peer |

Locking a Direct room blocks new guests (`ROOM_LOCKED`) and omits `invite_code` from later snapshots. Starting a Direct match disables the invite code.
