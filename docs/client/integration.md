# Game client integration

This guide is for developers connecting a game client to `game_relay_server`. It explains the flow and the client logic. The exact bytes of every message are in the [protocol reference](protocol.md).

The Relay forwards opaque gameplay bytes and room events. It does not run game rules.

- [Concepts](#concepts)
- [Quick start](#quick-start)
- [Public HTTP API](#public-http-api)
- [Choose a transport](#choose-a-transport)
- [Connect](#connect)
- [Build the client core](#build-the-client-core)
- [Direct rooms](#direct-rooms)
- [Matchmaking matches](#matchmaking-matches)
- [Track the room](#track-the-room)
- [Master actions](#master-actions)
- [Gameplay relay and chat](#gameplay-relay-and-chat)
- [Reconnect](#reconnect)
- [Keepalive and close codes](#keepalive-and-close-codes)
- [Error handling](#error-handling)
- [Testing your client](#testing-your-client)
- [Client checklist](#client-checklist)

## Concepts

| Term | Meaning |
| --- | --- |
| Room | A group of players that can exchange messages. Lives in server memory only |
| Direct room | A room your client creates over HTTP and shares with an invite code |
| Matchmaking room | A room Matchmaking allocates; each player gets a join token |
| Peer | A player's seat in a room, identified by `peer_id` (1, 2, 3, …) |
| Master | The one peer with authority. It runs your game logic and sends state to the others |
| Snapshot | The full room state you receive on join and reconnect |

```mermaid
flowchart LR
    G1[Guest] -- RELAY_TO_MASTER: input --> R((Relay))
    G2[Guest] -- RELAY_TO_MASTER: input --> R
    R -- input with sender peer_id --> M[Master]
    M -- RELAY_BROADCAST: state --> R
    R -- state --> G1
    R -- state --> G2
```

The Master is a game client, not the server. Design your game so that another player can take over when the Master leaves.

## Quick start

Ask whoever runs the server for its host name and HTTP port (default `7778`). Then, for a Direct room over WebSocket:

| Step | Client | Server answers |
| --- | --- | --- |
| 1 | [`GET /api/protocols`](protocol/http/protocols.md) | Transports and their ports |
| 2 | [`POST /api/rooms/direct`](protocol/http/create-direct-room.md) with `{}` | `join_token`, `invite_code` |
| 3 | Open `ws://<host>:<port>/ws` with subprotocol `relay.v1` | Handshake |
| 4 | Send [`JOIN_DIRECT_MASTER`](protocol/commands/join-direct-master.md) | Snapshot with `peer_id` and `reconnect_token` |
| 5 | Each other player connects the same way and sends [`JOIN_DIRECT_GUEST`](protocol/commands/join-direct-guest.md) | Snapshot; the others get `PEER_JOINED` |
| 6 | Master sends [`START_MATCH`](protocol/commands/start-match.md) | Response, then `MATCH_STARTED` to everyone |
| 7 | Exchange [`RELAY_TO_MASTER`](protocol/commands/relay-to-master.md) and [`RELAY_BROADCAST`](protocol/commands/relay-broadcast.md) frames | Frames stamped with the sender's `peer_id` |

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

| Endpoint | Purpose |
| --- | --- |
| [`GET /healthz`](protocol/http/healthz.md) | Is the process up? |
| [`GET /api/protocols`](protocol/http/protocols.md) | Which transports accept connections, packet size limit |
| [`POST /api/rooms/direct`](protocol/http/create-direct-room.md) | Create a Direct room |

Unknown paths return `404` and wrong methods `405`, both with `INVALID_REQUEST`.

## Choose a transport

| | [WebSocket](protocol/transports/websocket.md) | [TCP](protocol/transports/tcp.md) | [KCP](protocol/transports/kcp.md) |
| --- | --- | --- | --- |
| Runs in browsers / WebGL | Yes | No | No |
| Message boundaries | Built in | Your length prefix | Built in |
| Behaviour on packet loss | Waits for retransmission | Waits for retransmission | Retransmits much sooner, uses more bandwidth |
| Encryption | `wss://` behind a proxy | TLS proxy only | None |
| Always enabled | Usually (default on) | No (default off) | No (default off) |

All transports carry the same frames and share rooms. Start with WebSocket. Add KCP if latency on poor networks matters and you can accept unencrypted traffic.

`protocols` lists only the transports that accept connections right now, and can be empty. An operator can switch one off, or pause new connections, at any time, so:

- Set a connect timeout. A KCP listener that is off, paused or full does not answer at all.
- On a failed connect or reconnect, request `/api/protocols` again and try another listed transport.

## Connect

1. Open the connection for your transport.
2. Send one authentication command within the authentication timeout (default 10 seconds).
3. Wait for its `0x06` response. Success carries the [snapshot](protocol/snapshot.md); failure closes the connection.

| You want to | Send |
| --- | --- |
| Join the room you just created | [`JOIN_DIRECT_MASTER`](protocol/commands/join-direct-master.md) |
| Join a friend's room | [`JOIN_DIRECT_GUEST`](protocol/commands/join-direct-guest.md) |
| Join a matched game | [`AUTH_JOIN`](protocol/commands/auth-join.md) |
| Come back after a drop | [`RECONNECT`](protocol/commands/reconnect.md) |

## Build the client core

Keep the transport behind a small interface so the room logic does not depend on it:

```text
interface RelayTransport:
    connect(host, port)
    send(frame: bytes)                  # one Relay frame
    on_frame(callback(frame: bytes))    # one Relay frame
    on_closed(callback(code or none))
    close(code)
```

Each implementation adds its own framing and answers keepalives. Above it, one codec and one dispatcher serve all three:

```text
encode(opcode, peer_id, payload) = [opcode] + u16_big_endian(peer_id) + payload

command(opcode, data):
    request_id += 1
    pending[request_id] = opcode
    send(encode(opcode, 0, utf8(json({request_id, data}))))

on_frame(frame):
    opcode  = frame[0]
    peer_id = u16_big_endian(frame[1..3])
    payload = frame[3..]
    if opcode == 0x06:               on_response(json(payload))
    elif 0x20 <= opcode <= 0x24:     on_game_message(sender = peer_id, opcode, payload)
    elif opcode == 0x31:             on_pong(u64_big_endian(payload))
    else:                            on_event(opcode, json(payload).data)

on_response(r):
    if r.request_id is null:         log(r.action, r.error_code)      # a gameplay frame or ping failed
    else:                            resolve(pending.remove(r.request_id), r)
```

Ignore events with an opcode you do not know, so that a newer server does not break your client.

Client states:

```mermaid
stateDiagram-v2
    [*] --> Idle
    Idle --> Connecting: join or create
    Connecting --> Lobby: snapshot waiting_for_players
    Connecting --> InMatch: snapshot in_match
    Lobby --> InMatch: MATCH_STARTED
    Lobby --> Reconnecting: connection lost
    InMatch --> Reconnecting: connection lost
    Reconnecting --> Lobby: snapshot
    Reconnecting --> InMatch: snapshot
    Reconnecting --> Idle: gave up
    Lobby --> Idle: ROOM_CLOSED, KICKED or leave
    InMatch --> Idle: ROOM_CLOSED, KICKED or leave
    Connecting --> Idle: rejected
```

## Direct rooms

Use this path when `direct_rooms_enabled` is true. The game client talks only to the Relay.

```mermaid
sequenceDiagram
    participant M as Master
    participant R as Relay
    participant G as Guest
    M->>R: POST /api/rooms/direct
    R-->>M: join_token, invite_code
    M->>R: JOIN_DIRECT_MASTER
    R-->>M: snapshot (peer 1)
    M-->>G: invite_code (your own channel)
    G->>R: JOIN_DIRECT_GUEST
    R-->>G: snapshot (peer 2)
    R-->>M: PEER_JOINED
    M->>R: START_MATCH
    R-->>M: response, MATCH_STARTED
    R-->>G: MATCH_STARTED
    G->>R: RELAY_TO_MASTER
    R-->>M: input from peer 2
    M->>R: RELAY_BROADCAST
    R-->>G: state from peer 1
    M->>R: CLOSE_ROOM
    R-->>G: ROOM_CLOSED, close 1000
```

1. **Create** the room from the Master client. It must join within `token_ttl_seconds` (default 60). Keep `join_token` on that client only.
2. **Join as Master.** The token is single-use.
3. **Share** `invite_code` through your own channel. Guests join with it. Retry `ROOM_NOT_READY` shortly; treat the other errors as final.
4. **Start** with `START_MATCH`. The invite code then stops working and nobody new can join. If the Master does not start within 10 minutes of joining (server setting), the room closes with `start_timeout`.

Before the start, the Master can [lock](protocol/commands/lock-room.md) the room, [rotate the code](protocol/commands/rotate-invite-code.md) and [kick](protocol/commands/kick-peer.md) players.

## Matchmaking matches

Matchmaking allocates the room on this Relay and gives each player a `join_token`, together with `client_host` and `client_port`. How your game receives them depends on your Matchmaking integration.

```mermaid
sequenceDiagram
    participant B as Your Matchmaking client
    participant P1 as Player 1
    participant R as Relay
    participant P2 as Player 2
    B-->>P1: client_host, client_port, join_token
    B-->>P2: client_host, client_port, join_token
    P1->>R: AUTH_JOIN
    R-->>P1: snapshot (waiting_for_players)
    P2->>R: AUTH_JOIN
    R-->>P2: snapshot (in_match)
    R-->>P1: PEER_JOINED, MATCH_STARTED
```

Each player connects to `client_host` / `client_port` (the WebSocket port) and sends [`AUTH_JOIN`](protocol/commands/auth-join.md).

- Tokens expire (default 60 seconds). An unknown or used token returns `INVALID_TOKEN`.
- The match starts automatically once every human player has joined; `START_MATCH` returns `MODE_NOT_ALLOWED`. The last player to join reads `stage: "in_match"` from the snapshot and gets no `MATCH_STARTED`.
- The server picks the Master from the Matchmaking data. If that player is late, another player becomes Master 10 seconds after the first join (server setting), with reason `fallback_timeout`. Never assume who the Master is.
- Until the match starts, a player who closes with `1000`, is kicked or outstays the grace period closes the room with `start_timeout`. So does a lobby that does not fill in time.
- Snapshots include `player_id` and `team`, and no `invite_code`.
- If the match carries user data, [`USER_DATA`](protocol/events/user-data.md) events follow with each joined player's `user_data`. The Master changes it with [`UPDATE_USER_DATA`](protocol/commands/update-user-data.md); send the final values before `CLOSE_ROOM`.

## Track the room

Initialise from the [snapshot](protocol/snapshot.md), then apply events in the order they arrive:

```text
on_snapshot(s):
    me = s.peer_id;  master = s.master_peer_id;  stage = s.stage;  locked = s.locked
    roster = { p.peer_id: p for p in s.players }
    invite_code = s.invite_code or none
    store(s.reconnect_token)

on_event:
    PEER_JOINED         -> roster[peer_id] = {..., connected: true}
    PEER_LEFT           -> "disconnected": roster[peer_id].connected = false
                           "left" / "kicked": delete roster[peer_id]
    MASTER_ASSIGNED     -> master = master_peer_id
    MASTER_CHANGED      -> master = master_peer_id
    ROOM_LOCK_CHANGED   -> locked = locked
    INVITE_CODE_CHANGED -> invite_code = invite_code
    MATCH_STARTED       -> stage = in_match
    USER_DATA           -> user_data[player_id] = user_data
    KICKED, ROOM_CLOSED -> leave the room, forget the token
    (stage = in_match: keep the token even after you close with 1000)
```

`peer_id` values are per room and are not reused while the room lives. They are unrelated to Matchmaking `player_id`.

All events: [protocol index](protocol.md#server-frames).

## Master actions

| Action | Command | Direct | Matchmaking |
| --- | --- | --- | --- |
| Start match | [`START_MATCH`](protocol/commands/start-match.md) | Yes | No |
| Lock / unlock | [`LOCK_ROOM`](protocol/commands/lock-room.md) / [`UNLOCK_ROOM`](protocol/commands/unlock-room.md) | Yes | Yes |
| Kick | [`KICK_PEER`](protocol/commands/kick-peer.md) | Yes | Yes |
| Close room | [`CLOSE_ROOM`](protocol/commands/close-room.md) | Yes | Yes |
| Rotate invite | [`ROTATE_INVITE_CODE`](protocol/commands/rotate-invite-code.md) | Yes, before start | No |
| Change player data | [`UPDATE_USER_DATA`](protocol/commands/update-user-data.md) | No | Yes |
| Relay to one peer | [`RELAY_TO_PEER`](protocol/commands/relay-to-peer.md) | Yes | Yes |
| Relay to everyone else | [`RELAY_BROADCAST`](protocol/commands/relay-broadcast.md) | Yes | Yes |
| Relay to a subset | [`RELAY_MULTICAST`](protocol/commands/relay-multicast.md) | Yes | Yes |

A non-Master gets `NOT_MASTER`, and is disconnected after repeating it several times. Drive the Master UI from `master_peer_id`.

The Master role moves to another player when the Master closes with code `1000`, is removed, or does not reconnect in time; everyone receives [`MASTER_CHANGED`](protocol/events/master-changed.md). A dropped Master keeps the role during the grace period. A returning Master does not get the role back.

**Plan for migration.** The Relay keeps no game state. A new Master has only what it received before, so broadcast enough state for any player to continue, and let the new Master send a full state after `MASTER_CHANGED`. Do the same for a player who reconnects.

## Gameplay relay and chat

Any admitted player may send:

- [`RELAY_TO_MASTER`](protocol/commands/relay-to-master.md): the Master receives it with your `peer_id`. While the Master is missing, messages are queued for them.
- [`RELAY_PEER_PRIVATE`](protocol/commands/relay-peer-private.md): to one connected player.
- [`CHAT_BROADCAST`](protocol/commands/chat-broadcast.md) or [`CHAT_PRIVATE`](protocol/commands/chat-private.md).

The Master pushes state with `RELAY_TO_PEER`, `RELAY_BROADCAST` and `RELAY_MULTICAST`. Payload bytes are copied unchanged.

Your payload format is up to you. A common pattern is one byte for your message type followed by your serialised data, plus a sequence number for state updates.

Budget your sending rate. The default limit is 120 frames per second per connection, so 30 to 60 updates per second leaves room for bursts. Put several changes in one frame instead of sending many small frames. A receiver that reads too slowly is disconnected, so never block your receive loop.

Chat arrives as `CHAT_MESSAGE` with `scope` `room` or `private`. Use it for chat, not gameplay.

## Reconnect

What happens to your slot depends on whether the match has started.

| | Before the match (lobby) | During the match |
| --- | --- | --- |
| Connection drops | Kept for a grace period (default 15 seconds), then freed | Kept until the room closes |
| You close with `1000` | Freed at once | Kept until the room closes |
| Others see `PEER_LEFT` | `"disconnected"`, then `"left"` when freed | `"disconnected"` only |

So during a match you can come back at any time, unless you were kicked or the room closed.

**A match with nobody left is cancelled.** The Relay keeps no game state, so a returning player would have nobody to get it from. The room closes as soon as nobody is connected and nobody is inside a grace period: at once if the last players closed with `1000`, otherwise when the grace period of the dropped ones ends.

```mermaid
sequenceDiagram
    participant C as Client
    participant R as Relay
    participant O as Others
    C--xR: connection lost
    R-->>O: PEER_LEFT (disconnected)
    C->>R: new connection, RECONNECT
    R-->>C: snapshot, new reconnect_token
    R-->>O: PEER_JOINED (reconnected)
```

1. Open a new connection, over any transport.
2. Send [`RECONNECT`](protocol/commands/reconnect.md) with the latest token.

```json
{ "request_id": 2, "data": { "reconnect_token": "<latest reconnect token>" } }
```

Success returns a fresh snapshot with a **new** `reconnect_token`; discard the old one.

`INVALID_TOKEN` can also mean the server has not noticed the drop yet, which can take as long as the idle timeout (default 45 seconds) when the network fails silently. Retry every few seconds for about a minute before giving up:

```text
on_connection_lost(code):
    if code in (1000, 1001, 4000): return to menu
    for attempt in 1..20, waiting 3 seconds between attempts:
        if connect() and command(RECONNECT, token) succeeds: apply snapshot; return
    return to menu
```

Store the token somewhere that survives an app restart. It is the only way back into the match: a player who loses it cannot rejoin.

### Leaving

During a match, closing with code `1000` (over WebSocket, also a close frame without a code) is a "Leave match" button, not a permanent exit. Keep the token and offer "Rejoin". `INVALID_TOKEN` then means the match is over.

In the lobby, closing with `1000` frees your slot at once, with no reconnect. If your engine closes sockets with `1000` when the app goes to the background, close with another code instead, so your seat is kept.

These end your place for good, at any stage:

- Being kicked
- The room closing
- The server closing with `1001` (server stop or reset)

## Keepalive and close codes

Answer the transport keepalive: WebSocket ping, TCP empty message, or KCP 1-byte message. Send something, or answer pings, within the idle timeout (default 45 seconds). Relay [`PING`](protocol/commands/ping.md) is separate and measures round-trip time.

| Close code | Meaning | Client action |
| --- | --- | --- |
| `1000` | Room closed, after `ROOM_CLOSED` | Return to menu |
| `1001` | Server is stopping | Return to menu; look for another server |
| `1008` | Authentication failed or timed out, idle, or too many violations or dropped frames | If you were admitted, reconnect and fix the cause |
| `1009` | Frame too large | Reconnect and fix the sender |
| `4000` | Kicked, after `KICKED` | Return to menu |
| none | Network failure | Reconnect |

## Error handling

Match on `error_code`, never on `error_message`; the full list is in [errors](protocol/errors.md). Show players a generic message and log `error_code` and `request_id`. A failed authentication returns a `0x06` response and then closes the connection.

| `error_code` | What to do |
| --- | --- |
| `ROOM_NOT_READY` (joining) | Retry after 1 second |
| `SERVICE_UNAVAILABLE`, `RATE_LIMITED`, `SERVER_FULL` | Retry with increasing delay |
| `ROOM_NOT_FOUND`, `ROOM_FULL`, `ROOM_LOCKED`, `MATCH_ALREADY_STARTED` | Tell the player; do not retry automatically |
| `INVALID_TOKEN` | Reconnect: retry for a minute. Join: get a new token |
| `TARGET_NOT_FOUND` | Update your roster; the player is gone |
| `NOT_MASTER`, `MODE_NOT_ALLOWED` | Client bug: fix the UI state |
| `INVALID_REQUEST`, `INVALID_FRAME`, `PACKET_TOO_LARGE`, `NOT_AUTHENTICATED`, `UNSUPPORTED_VERSION` | Client bug: fix the encoder |

## Testing your client

Run a local Direct-only server ([operations quick start](../admin/operations.md#quick-start-docker-direct-rooms-only)) and check:

- Two clients on different transports can join one room and exchange bytes.
- The Master leaving moves the role, and the game continues.
- Pulling the network for 5 seconds ends in a successful reconnect.
- A wrong invite code, a full room and a locked room show sensible messages.
- A payload of the maximum size works, and your client never sends a larger one.
- Sending at your peak rate causes no `RATE_LIMITED`.

## Client checklist

- Require `relay.v1` and, over WebSocket, binary messages.
- Read `max_packet_size_bytes` and never send a larger frame.
- Send fewer than 120 messages per second (default limit), including pings.
- Put `peer_id = 0` on every JSON command and use a new non-zero `request_id` each time.
- Treat gameplay payloads as opaque, and everything from other players as untrusted.
- Replace `reconnect_token` after every successful join or reconnect.
- Drive Master UI from server events, including migration.
- Do not log `join_token`, `reconnect_token` or invite codes.
- Handle `ROOM_CLOSED`, kick, idle timeout and Matchmaking token expiry.
