# Architecture

For people changing the server itself. Operators start at [admin/operations.md](admin/operations.md), game client developers at [client/integration.md](client/integration.md).

`game_relay_server` is one Rust process (Tokio, Axum, SQLite). Rooms live in memory; only settings and accounts are persisted.

## Listeners and modules

```mermaid
flowchart LR
    Game[Game client] -->|HTTP 7778| Public[http.rs]
    Game -->|WebSocket 7780| Upgrade[http/upgrade.rs]
    Game -->|TCP 7777| Tcp[http/tcp.rs]
    Game -->|KCP 7779| Kcp[http/kcp.rs]
    Ops[Admin and Matchmaking] -->|HTTP 9000| Control[http/control.rs, http/admin.rs]
    Upgrade --> Session[transport/session]
    Tcp --> Session
    Kcp --> Session
    Public --> Rooms[room/manager]
    Control --> Rooms
    Session --> Rooms
    Rooms --> Actor[room/actor, one task per room]
    Control --> Store[(config store, relay.sqlite)]
    Control --> MM[matchmaking.rs, outbound]
```

| Path | Responsibility |
| --- | --- |
| `src/main.rs` | Load configuration, bind listeners, handle shutdown signals |
| `src/config/` | Environment parsing (`startup`, `admin`, `transport`) and the SQLite store (`state`) |
| `src/http.rs`, `src/http/direct.rs` | Public API |
| `src/http/listeners.rs` | Which game transports are bound, switching, pause, reset |
| `src/http/lifecycle.rs` | Start, stop, reset, shutdown and Matchmaking registration |
| `src/http/control.rs`, `src/http/admin.rs` | Control and Admin APIs, embedded Admin UI (`admin_ui/`) |
| `src/transport/` | WebSocket, TCP and KCP adapters and the shared session loop |
| `src/protocol/` | Wire format: decoding client frames, encoding server frames |
| `src/room/` | Room registry and room actors |
| `src/matchmaking.rs` | Outbound calls to Matchmaking |
| `src/http/match_reports.rs` | Reporting ended matches until Matchmaking answers |
| `src/user_data.rs` | Queue of changed `user_data` from closed rooms |

## Connection and message path

Each transport implements the `Transport` trait (`src/transport.rs`): a stream of `TransportInput` and a sink of `TransportOutput`. Everything above it is shared, so all transports can meet in one room.

`run_peer` (`src/transport/session.rs`):

1. Waits for one authentication frame, within the authentication timeout.
2. `authenticate` finds the room by token or invite code and asks its actor to admit the peer.
3. `run_authenticated` loops over inbound frames, the peer's outbound queue, the ping timer and the idle deadline. It applies the rate limit and counts `NOT_MASTER` violations.
4. On exit it tells the room whether the departure is permanent.

A connection slot (a semaphore permit per transport) is held for the whole session. A watch channel ends every session on lifecycle stop or reset.

## Rooms

`RoomManager` owns a registry that indexes rooms by id, match id, invite code and token, and enforces room, player and bot capacity. Each room is an actor: one task that owns the room state and reads commands from a bounded inbox, so room logic needs no locks.

The actor sends to peers with `try_send`. A peer whose outbound queue is full is detached (it can reconnect) and never slows the room down.

```mermaid
stateDiagram-v2
    [*] --> WaitingForFirstJoin: created or accepted
    WaitingForFirstJoin --> Lobby: first admission
    Lobby --> InMatch: Direct START_MATCH, or Matchmaking lobby full
    WaitingForFirstJoin --> [*]: join_timeout
    Lobby --> [*]: start_timeout, empty_timeout, CLOSE_ROOM
    InMatch --> [*]: max_duration, empty_timeout, CLOSE_ROOM
```

Server shutdown closes a room from any state.

| | Direct | Matchmaking |
| --- | --- | --- |
| Created by | `POST /api/rooms/direct` | `POST /internal/rooms/accept` |
| Admission | Master token once, then invite code | One token per player |
| Master | The creator | Preferred player, else fallback |
| Start | Master command | Automatic when full |
| Player leaves the lobby | Room continues | Room closes |

A peer is **connected** or **reserved** (absent but able to reconnect). In the lobby a reserved peer is one that dropped, and it is removed when the reconnect grace period ends. During a match no seat is freed except by a kick: a dropped or departed peer stays reserved until the room closes. A match with no connected peer and no running grace period is closed, because the Relay keeps no game state.

The Master role migrates when the Master is removed, leaves a match with close code `1000`, or outstays the grace period.

Admin changes are copied into a room at allocation, so existing rooms keep their limits.

## Server states

Three independent switches limit new work:

| State | Set by | Persisted | Blocks |
| --- | --- | --- | --- |
| Drain | `/internal/drain` | Yes | Matchmaking allocations |
| Pause | Admin > Transports | No | New connections, reconnects, Direct rooms, allocations |
| Stopped | `/internal/lifecycle/stop` | No | All new connections and rooms |

Transport settings have a *saved* copy and a *running* copy. On/off switches apply at once; other settings move to running on reset or restart.

## Matchmaking enrollment

The status is derived from the stored enrollment:

```mermaid
stateDiagram-v2
    unregistered --> pending_verify: register returned 201
    pending_verify --> verified: verify stored server_secret
    unregistered --> verified: verify arrived first
    verified --> unregistered: secret rejected, register again
    pending_verify --> unregistered: deregister
    verified --> unregistered: deregister
```

The HTTP contract is in [admin/api.md](admin/api.md#matchmaking-contract).

## Persistence

`DATA_DIR/relay.sqlite`:

| Table | Content |
| --- | --- |
| `admin_overrides` | Room policy |
| `transport_settings` | Saved transport settings |
| `matchmaking_settings` | Matchmaking connection settings |
| `enrollment` | `verification_code`, `server_secret`, submitted flag |
| `match_reports` | Accepted matches not yet reported as ended, with their changed `user_data` |
| `admission` | Drain flag |
| `admin_accounts`, `admin_sessions` | Operators, their display name and email, and sessions |
| `schema_migrations` | Schema version |

Rooms, tokens and the `user_data` of running matches are lost on restart. Pending match reports are kept, with their data, and sent again.

## Tests

```sh
cargo test --locked --all-targets
```

Room behaviour is tested in `src/room/tests/`, the running server in `tests/bootstrap/`, the wire format in `tests/protocol.rs` and the store in `tests/config_store.rs`.
