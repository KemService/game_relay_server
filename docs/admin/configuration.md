# Configuration reference

Every environment variable `game_relay_server` reads. Running the server is covered in [operations.md](operations.md); [`.env.example`](../../.env.example) is a ready-to-copy template.

## How values are applied

| Kind | When the environment is read | How to change later |
| --- | --- | --- |
| **Boot** | On every start | Edit the environment and restart |
| **Seed** | Only while `relay.sqlite` has no stored copy, normally the first start | [Admin UI](admin-ui.md) or the [API](api.md). Changing `.env` has no effect |

The process reads the process environment. It does not load `.env` by itself (Docker Compose does, through `env_file`).

An invalid value stops startup, and the log names the variable. A transport variable is only checked when its transport is enabled.

Booleans are `true` or `false`.

## Process and storage

| Variable | Default | Allowed values | Kind |
| --- | --- | --- | --- |
| `LOG_LEVEL` | `info` | `debug`, `info`, `warn`, `error` | Boot |
| `DATA_DIR` | `./data` (`/data` in the Docker image) | Non-empty path; holds `relay.sqlite` | Boot |
| `SHUTDOWN_GRACE_SEC` | `10` | 1 or more | Boot |
| `ADMIN_ROOT_USERNAME` | none | 3–32 of `A-Z a-z 0-9 . _ -` | Seed: required while there is no root account |
| `ADMIN_ROOT_PASSWORD` | none | 8–128 bytes | Seed: required while there is no root account |

## Network

| Variable | Default | Allowed values | Kind |
| --- | --- | --- | --- |
| `BIND_ADDR` | `0.0.0.0` | IP address for the HTTP API, game transports and Admin | Boot |
| `HTTP_PORT` | `7778` | 1–65535 | Boot |
| `CONTROL_BIND_ADDR` | `BIND_ADDR` | IP address; `127.0.0.1` keeps Admin local | Boot |
| `CONTROL_PORT` | `9000` | 1–65535 | Boot |
| `CONTROL_URL` | none | `https://` origin that Matchmaking calls. Required to register | Boot |
| `CLIENT_HOST` | none | Host name or IP that game clients dial, at most 255 bytes. Required to register | Boot |
| `CLIENT_PORT` | `WS_PORT` | 1–65535. WebSocket port advertised to clients, when a proxy or port mapping differs | Boot |

## Matchmaking

| Variable | Default | Allowed values | Kind |
| --- | --- | --- | --- |
| `MATCHMAKING_AUTO_REGISTER` | `true` | Register at startup when not yet enrolled. `MATCHMAKING_ENABLED` is accepted as an older name | Seed |
| `REGION` | none | At most 255 bytes | Seed |
| `MM_SERVERS_REGISTER_URL` | none | `https://` URL ending in `/api/internal/servers/register` | Seed |
| `MM_SERVERS_ONLINE_URL` | none | `https://` URL ending in `/api/internal/servers/online` | Seed |
| `MM_SERVERS_OFFLINE_URL` | none | `https://` URL ending in `/api/internal/servers/offline` | Seed |
| `MM_SERVERS_DEREGISTER_URL` | none | `https://` URL ending in `/api/internal/servers/deregister` | Seed |
| `MM_SERVERS_MATCH_END_URL` | none | `https://` URL ending in `/api/internal/servers/match-end` | Seed |
| `MM_REGISTRATION_KEY` | none | `mm_reg_` followed by 43 URL-safe Base64 characters | Seed |
| `MM_CA_CERT_PATH` | none | PEM root certificate for a private Matchmaking proxy | Boot |
| `REGISTER_RETRY_MAX` | `3` | Retries, 2 seconds apart | Boot |

Seeded values are edited on **Admin > Matchmaking**. A database created before `MM_SERVERS_MATCH_END_URL` existed still takes it from the environment on the next start.

## Room policy

All are **Seed** values, edited on **Admin > Configuration**.

| Variable | Default | Allowed values | Meaning |
| --- | --- | --- | --- |
| `DIRECT_ROOMS_ENABLED` | `true` | boolean | Allow `POST /api/rooms/direct` |
| `MAX_ROOMS` | `200` | 1 or more | Rooms of both kinds |
| `MAX_PLAYERS` | `500` | 1 or more | Player slots reserved across all rooms. A Direct room reserves its full capacity when created |
| `MAX_BOTS` | `500` | 0 or more | Bot slots; `0` disallows bots |
| `ROOM_MAX_PLAYERS` | `16` | 1–65535 | Players per room |
| `DIRECT_MASTER_JOIN_TIMEOUT_SEC` | `60` | 1 or more | Master must join a new Direct room |
| `DIRECT_MATCH_START_TIMEOUT_SEC` | `600` | 1 or more | Master must start the match after joining |
| `MATCHMAKING_JOIN_TOKEN_TTL_SEC` | `60` | 1 or more | Every reserved player must join |
| `MATCHMAKING_MATCH_START_TIMEOUT_SEC` | `180` | 1 or more | Matchmaking lobby must fill |
| `ROOM_EMPTY_TIMEOUT_SEC` | `15` | 1 or more | Close a room with nobody in it |
| `ROOM_MAX_DURATION_SEC` | `7200` | 0 or more; `0` is unlimited | Match duration cap |
| `AUTH_TIMEOUT_SEC` | `10` | 1 or more | A new connection must authenticate |

`MAX_PLAYERS`, `MAX_BOTS`, `ROOM_EMPTY_TIMEOUT_SEC` and `AUTH_TIMEOUT_SEC` apply to new allocations and connections as soon as they are saved. Existing rooms keep the limits they were created with.

## Sessions and protocol limits

All are **Boot** values and apply to every transport.

| Variable | Default | Allowed values | Meaning |
| --- | --- | --- | --- |
| `MASTER_JOIN_TIMEOUT_SEC` | `10` | 1 or more | Matchmaking: wait for the preferred Master after the first other player joins |
| `MASTER_DISCONNECT_POLICY` | `migrate` | `migrate` | What happens to the Master role |
| `RECONNECT_GRACE_SEC` | `15` | 1 or more | How long a dropped player keeps their slot |
| `PRE_MASTER_QUEUE_SIZE` | `128` | 1 or more | Messages to the Master held while no Master is connected |
| `MAX_PACKET_SIZE_BYTES` | `65536` | 3 or more; see KCP below | Largest Relay frame |
| `MAX_PACKETS_PER_SEC` | `120` | 1 or more | Inbound frames per connection; burst is twice this |
| `RATE_LIMIT_KICK_AFTER` | `50` | 1 or more | Disconnect after this many dropped frames |
| `MAX_PROTOCOL_VIOLATIONS` | `5` | 1 or more | Disconnect after this many Master-only requests from a non-Master |
| `PEER_OUTBOUND_QUEUE_SIZE` | `256` | 1 or more | A player whose queue fills is disconnected |
| `ROOM_INBOX_SIZE` | `1024` | 1 or more | Per-room command queue |

## Transports

All are **Seed** values, edited on **Admin > Transports**. At least one transport must be enabled. Enabled game ports must differ from `HTTP_PORT` and `CONTROL_PORT`, and `TCP_PORT` must differ from `WS_PORT`.

### WebSocket

| Variable | Default | Allowed values |
| --- | --- | --- |
| `ENABLE_WEB_SOCKET` | `true` | boolean |
| `WS_PORT` | `7780` | 1–65535 |
| `WS_MAX_CONNECTIONS` | `5000` | 1 or more |
| `WS_PING_INTERVAL_SEC` | `15` | 1 or more |
| `WS_IDLE_TIMEOUT_SEC` | `45` | 1 or more |
| `WS_ALLOWED_ORIGINS` | `*` | `*`, or comma-separated origins such as `https://game.example` |
| `PUBLIC_WS_SECURE` | `false` | Advertise `wss://` |
| `WS_READ_BUFFER_BYTES` | `4096` | 1–16777216 |

### TCP

| Variable | Default | Allowed values |
| --- | --- | --- |
| `ENABLE_TCP` | `false` | boolean |
| `TCP_PORT` | `7777` | 1–65535 |
| `TCP_MAX_CONNECTIONS` | `5000` | 1 or more |
| `TCP_PING_INTERVAL_SEC` | `15` | 1 or more |
| `TCP_IDLE_TIMEOUT_SEC` | `45` | 1 or more |
| `TCP_NODELAY` | `true` | boolean |

### KCP (UDP)

| Variable | Default | Allowed values |
| --- | --- | --- |
| `ENABLE_KCP` | `false` | boolean |
| `KCP_PORT` | `7779` | 1–65535 |
| `KCP_MAX_CONNECTIONS` | `2500` | 1 or more |
| `KCP_PING_INTERVAL_SEC` | `15` | 1 or more |
| `KCP_IDLE_TIMEOUT_SEC` | `45` | 1 or more |
| `KCP_MTU` | `1400` | 50–65507 |
| `KCP_WINDOW` | `128` | 128–65535 segments |
| `KCP_NODELAY` | `true` | boolean |
| `KCP_INTERVAL_MS` | `10` | 10–5000 |
| `KCP_FAST_RESEND` | `2` | 0 or more; `0` is off |
| `KCP_CONGESTION_CONTROL` | `false` | boolean |
| `KCP_MAX_UNSENT` | `256` | 1 or more unacknowledged segments before output pauses |
| `KCP_MAX_BACKLOG` | `512` | 1 or more unprocessed messages before the session is dropped |
| `KCP_BACKLOG_MIN_BYTES` | `262144` | 1 or more |
| `KCP_LINGER_MS` | `1000` | 0 or more |
| `KCP_DATAGRAM_QUEUE_SIZE` | `256` | 1 or more |

While KCP is enabled, `MAX_PACKET_SIZE_BYTES` must be at most `127 * (KCP_MTU - 24)`, which is 174752 at the default MTU. Game clients must use the same `KCP_MTU` limit and timing settings, so tell client developers when you change them.

## Removed names

Startup fails if one of these is set:

| Old name | Use instead |
| --- | --- |
| `PUBLIC_LISTEN_ADDR` | `BIND_ADDR` and `HTTP_PORT` |
| `PUBLIC_PORT` | `HTTP_PORT` |
| `CONTROL_LISTEN_ADDR` | `CONTROL_BIND_ADDR` and `CONTROL_PORT` |
| `TCP_LISTEN_ADDR` | `BIND_ADDR` and `TCP_PORT` |
| `KCP_LISTEN_ADDR` | `BIND_ADDR` and `KCP_PORT` |
| `MAX_CONNECTIONS` | `WS_MAX_CONNECTIONS`, `TCP_MAX_CONNECTIONS`, `KCP_MAX_CONNECTIONS` |
| `KCP_MAX_SESSIONS` | `KCP_MAX_CONNECTIONS` |
