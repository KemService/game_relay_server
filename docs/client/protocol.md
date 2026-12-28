# Relay protocol (`relay.v1`)

Wire reference for game clients. For the step-by-step flow, start with the [integration guide](integration.md). Numbers marked "default" are server settings the operator can change.

Clients connect over WebSocket, raw TCP or KCP over UDP, depending on what the operator has switched on. All three carry the same frames and share rooms, opcodes and limits, so players on different transports can meet in one room.

## Basics

- [Framing](protocol/framing.md): frame header, `peer_id`, JSON commands, responses, limits
- [Errors](protocol/errors.md): error codes, close codes, rate limits
- [Room snapshot](protocol/snapshot.md): what you get on join and reconnect

## Transports

| Transport | Default port | Listed as | Encrypted |
| --- | --- | --- | --- |
| [WebSocket](protocol/transports/websocket.md) | 7780/TCP | `ws` | With `wss://` through a TLS proxy |
| [TCP](protocol/transports/tcp.md) | 7777/TCP | `tcp` | Only behind a TLS proxy |
| [KCP](protocol/transports/kcp.md) | 7779/UDP | `kcp` | No |

## HTTP API

- [`GET /healthz`](protocol/http/healthz.md)
- [`GET /api/protocols`](protocol/http/protocols.md)
- [`POST /api/rooms/direct`](protocol/http/create-direct-room.md)

## Client commands

| Opcode | Command | Payload |
| --- | --- | --- |
| `0x01` | [`AUTH_JOIN`](protocol/commands/auth-join.md) | JSON |
| `0x02` | [`JOIN_DIRECT_MASTER`](protocol/commands/join-direct-master.md) | JSON |
| `0x03` | [`JOIN_DIRECT_GUEST`](protocol/commands/join-direct-guest.md) | JSON |
| `0x04` | [`RECONNECT`](protocol/commands/reconnect.md) | JSON |
| `0x14` | [`CLOSE_ROOM`](protocol/commands/close-room.md) | JSON |
| `0x16` | [`KICK_PEER`](protocol/commands/kick-peer.md) | JSON |
| `0x18` | [`LOCK_ROOM`](protocol/commands/lock-room.md) | JSON |
| `0x19` | [`UNLOCK_ROOM`](protocol/commands/unlock-room.md) | JSON |
| `0x1B` | [`ROTATE_INVITE_CODE`](protocol/commands/rotate-invite-code.md) | JSON |
| `0x1D` | [`START_MATCH`](protocol/commands/start-match.md) | JSON |
| `0x1F` | [`UPDATE_USER_DATA`](protocol/commands/update-user-data.md) | JSON |
| `0x20` | [`RELAY_TO_MASTER`](protocol/commands/relay-to-master.md) | game bytes |
| `0x21` | [`RELAY_TO_PEER`](protocol/commands/relay-to-peer.md) | game bytes |
| `0x22` | [`RELAY_BROADCAST`](protocol/commands/relay-broadcast.md) | game bytes |
| `0x23` | [`RELAY_MULTICAST`](protocol/commands/relay-multicast.md) | game bytes |
| `0x24` | [`RELAY_PEER_PRIVATE`](protocol/commands/relay-peer-private.md) | game bytes |
| `0x25` | [`CHAT_BROADCAST`](protocol/commands/chat-broadcast.md) | JSON |
| `0x26` | [`CHAT_PRIVATE`](protocol/commands/chat-private.md) | JSON |
| `0x30` | [`PING`](protocol/commands/ping.md) | 8-byte nonce |

## Server frames

Besides the events below, the server sends the [`0x06` response](protocol/framing.md#responses), forwards gameplay frames with the sender's opcode (`0x20` to `0x24`), and answers a ping with pong `0x31`.

| Opcode | Event |
| --- | --- |
| `0x10` | [`PEER_JOINED`](protocol/events/peer-joined.md) |
| `0x11` | [`PEER_LEFT`](protocol/events/peer-left.md) |
| `0x12` | [`MASTER_ASSIGNED`](protocol/events/master-assigned.md) |
| `0x13` | [`MASTER_CHANGED`](protocol/events/master-changed.md) |
| `0x15` | [`ROOM_CLOSED`](protocol/events/room-closed.md) |
| `0x17` | [`KICKED`](protocol/events/kicked.md) |
| `0x1A` | [`ROOM_LOCK_CHANGED`](protocol/events/room-lock-changed.md) |
| `0x1C` | [`INVITE_CODE_CHANGED`](protocol/events/invite-code-changed.md) |
| `0x1E` | [`MATCH_STARTED`](protocol/events/match-started.md) |
| `0x27` | [`CHAT_MESSAGE`](protocol/events/chat-message.md) |
| `0x28` | [`USER_DATA`](protocol/events/user-data.md) |

## Mode rules

| Command | Direct | Matchmaking |
| --- | --- | --- |
| `START_MATCH` | Master only | `MODE_NOT_ALLOWED` (starts when every human player has joined) |
| `ROTATE_INVITE_CODE` | Master only, before the start | `MODE_NOT_ALLOWED` |
| `LOCK_ROOM`, `UNLOCK_ROOM` | Master only | Master only |
| `KICK_PEER`, `CLOSE_ROOM` | Master only | Master only |
| Chat | Any admitted peer | Any admitted peer |
| `UPDATE_USER_DATA` | `MODE_NOT_ALLOWED` | Master only |

## Reading the examples

Each example shows the frame as `header | payload`, then the bytes each transport carries:

- `WebSocket`: the payload of one binary message (your library adds WebSocket framing and masking)
- `TCP`: the 4-byte length prefix followed by the frame
- `KCP`: one KCP message (your library adds the [segment header](protocol/transports/kcp.md#on-the-wire))

Long frames are shortened with `…`; the payload is always shown in full. Ids, tokens, codes and times are sample values.
