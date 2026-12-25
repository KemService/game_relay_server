# Operations

This guide is for people who deploy and run `game_relay_server`. Day-to-day Admin UI tasks are in [admin.md](admin.md). Game clients use [client.md](client.md).

The process reads configuration from the environment, stores durable state in SQLite, and listens on two sockets:

| Listener | Default bind | Purpose |
| --- | --- | --- |
| Public | `HTTP_PORT=7778` | Game HTTP (`/healthz`, `/api/protocols`, `/api/rooms/direct`) |
| WebSocket | `WS_PORT=7780` | `/ws` game clients; on by default |
| TCP (optional) | `TCP_PORT=7777` | Raw TCP game clients |
| KCP (optional) | `KCP_PORT=7779` (UDP) | KCP game clients |
| Control | `CONTROL_PORT=9000` | Admin UI, Admin API, and Matchmaking callbacks |

The environment only seeds the transport settings; change them on [Admin > Transports](admin.md#transports). A game port that cannot be bound at startup is logged and left closed so it can be corrected there.

TCP and KCP are off by default and are not encrypted. Their ports are advertised from the listen addresses, so keep the same port numbers through Docker or NAT mapping, and open UDP for KCP.

## Durable state

`DATA_DIR` defaults to `./data`. The process creates `DATA_DIR/relay.sqlite`. Keep this directory across restarts.

The database holds:

- Admin runtime configuration
- Transport settings
- Matchmaking enrollment (`verification_code`, `server_secret`, status)
- Drain/admission flag
- Admin accounts and sessions

On the first start, if Admin overrides are empty, the process seeds room policy from the environment. Later starts read that policy from SQLite. Changing a seeded variable in `.env` does **not** override an existing database.

`CLIENT_HOST`, `CLIENT_PORT`, and `CONTROL_URL` are always read from the environment. They are not editable on Admin.

The first start also needs `ADMIN_ROOT_USERNAME` and `ADMIN_ROOT_PASSWORD` when no root account exists. After the root account is created, those variables are ignored.

## Environment variables

All listeners bind `BIND_ADDR` (default `0.0.0.0`); `CONTROL_BIND_ADDR` overrides it for Admin. Each transport has its own `WS_`, `TCP_` or `KCP_` `MAX_CONNECTIONS`, `PING_INTERVAL_SEC` and `IDLE_TIMEOUT_SEC`. The old names `PUBLIC_LISTEN_ADDR`, `PUBLIC_PORT`, `CONTROL_LISTEN_ADDR`, `TCP_LISTEN_ADDR`, `KCP_LISTEN_ADDR`, `MAX_CONNECTIONS` and `KCP_MAX_SESSIONS` stop startup.

Copy [`.env.example`](../.env.example) and treat the comments there as the source of names and defaults. The process reads the **process environment**. It does not load `.env` by itself.

| Class | When it applies | Examples |
| --- | --- | --- |
| Every boot | Restart the process after a change | Listen addresses, `DATA_DIR`, packet limits, `CLIENT_HOST`, `CONTROL_URL`, `MM_CA_CERT_PATH` |
| Seed, then Admin | Copied into SQLite only when the stored row is empty | Room capacity, timeouts, `DIRECT_ROOMS_ENABLED`, Matchmaking URLs and key, `MATCHMAKING_AUTO_REGISTER` |

`MATCHMAKING_ENABLED` is accepted as a legacy alias for `MATCHMAKING_AUTO_REGISTER` on first seed.

Never commit `.env`, Registration Keys, `server_secret`, TLS private keys, or database dumps.

## Run the binary

Requirements: a Rust toolchain that can build edition 2024, or the published binary.

Linux or macOS:

```sh
cargo build --locked --release
cp .env.example .env
# Edit .env, then export it in the shell. The binary does not read the file.
set -a
. ./.env
set +a
./target/release/game_relay_server
```

Windows PowerShell: set the same variables in the process environment, then run `target\release\game_relay_server.exe`.

Open Admin at `http://127.0.0.1:9000/admin` unless you changed `CONTROL_PORT`.

### Direct-only

Set:

```text
MATCHMAKING_AUTO_REGISTER=false
DIRECT_ROOMS_ENABLED=true
```

Matchmaking URL and key variables can stay empty until you register from Admin. Direct rooms still work without Matchmaking.

### Matchmaking

Before Register, set:

- `CLIENT_HOST` (and `CLIENT_PORT` if it differs from `HTTP_PORT`) to the address game clients use
- `CONTROL_URL` to the origin Matchmaking will call (usually an internal TLS proxy in front of the control listener)
- The four `MM_SERVERS_*_URL` values, copied in full from Matchmaking Admin
- `MM_REGISTRATION_KEY` (`mm_reg_` plus 43 characters)

Matchmaking URLs must be HTTPS. If Matchmaking sits behind a private CA, set `MM_CA_CERT_PATH` to that PEM file.

Registration flow:

1. The Relay generates a `verification_code` and `POST`s it to the register URL, with callback URLs derived from `CONTROL_URL`.
2. Matchmaking calls `POST /api/internal/matchmaking/verify` with that code and assigns `server_secret`.
3. Status becomes `verified`. Matchmaking can then allocate matches.

The Relay does **not** send periodic heartbeats. On graceful shutdown it best-effort `POST`s `/offline` when verified and a `server_secret` exists. The next start `POST`s `/online`. If Matchmaking rejects the stored secret, the Relay registers again with the same `verification_code`, unless register returns `409`. A `409` needs operator action on Admin.

Deregister from Admin. That calls `/deregister` and clears local enrollment. Auto-register is suppressed until you Register again or turn auto-register back on while unregistered.

Retries: `REGISTER_RETRY_MAX` (default 3), 2 seconds apart, on network errors, `5xx`, and `429`. Outbound Matchmaking HTTP timeout is 5 seconds.

## Docker Compose

```sh
cp .env.example .env
# Fill deployment values, including ADMIN_ROOT_PASSWORD on first boot.
docker compose up -d --build
docker compose stop
```

[`docker-compose.yml`](../docker-compose.yml) builds the image, mounts volume `relay-data` at `/data`, publishes `HTTP_PORT`, `CONTROL_PORT`, TCP port `7777`, and UDP port `7779`, and uses `SHUTDOWN_GRACE_SEC` as `stop_grace_period`.

Set `CLIENT_HOST` and `CLIENT_PORT` to the address clients use on the host or public proxy, not the container bind address.

Keep the `relay-data` volume when replacing the container. Enrollment and `server_secret` live in `/data/relay.sqlite`.

Direct-only uses `docker-compose.yml` with `MATCHMAKING_AUTO_REGISTER=false`. Do not attach a Matchmaking override for that mode.

[`docker-compose.matchmaking.yml`](../docker-compose.matchmaking.yml) joins the external Docker network `game_matchmaking_server_backend`. A local override file, if you use one, is only for an internal Matchmaking stack (shared network and TLS). It is not part of a Direct-only deployment.

The image runs as uid `10001` and sets `DATA_DIR=/data`.

## TLS and origins

- Terminate public TLS on a proxy if clients use `wss://`, and set `PUBLIC_WS_SECURE=true` so discovery advertises a secure WebSocket.
- Set `WS_ALLOWED_ORIGINS` to a comma-separated Origin list for WebGL. `*` allows any Origin. Native clients may omit `Origin`.
- `CONTROL_URL` must be the origin Matchmaking and Admin API callers use. Those callers must reach the proxy and trust its certificate.
- Publish the control port only on a trusted network. The Admin UI is served from that listener.

## Control API

Matchmaking and operators call the control listener. Game clients must not use these routes.

Internal Matchmaking envelope:

```json
{
  "success": true,
  "code": "OK",
  "message": "Healthy",
  "data": {}
}
```

This envelope is different from the public game-client envelope (`error_code` / `error_message`).

| Method | Path | Auth | Result |
| --- | --- | --- | --- |
| `GET` | `/internal/health` | Bearer `server_secret`, or Admin session | Counts and `READY` / `FULL` / `DRAINING` |
| `GET` | `/internal/config` | Same | Current Admin config JSON |
| `PATCH` | `/internal/config` | Secret, or Admin `edit`/root | Updates Admin config |
| `POST` | `/internal/drain` | Secret, or Admin `edit`/root | Stop accepting new Matchmaking accepts; body `{}` |
| `POST` | `/internal/resume` | Secret, or Admin `edit`/root | Resume Matchmaking admission; body `{}` |
| `POST` | `/internal/lifecycle/start` | Secret, or Admin `edit`/root | Start a stopped instance or retry registration; body `{}` |
| `POST` | `/internal/lifecycle/stop` | Secret, or Admin `edit`/root | Stop the instance if no rooms remain; body `{}` |
| `POST` | `/internal/lifecycle/reset` | Secret, or Admin `edit`/root | Reset lifecycle if no rooms remain; body `{}` |
| `POST` | `/internal/rooms/accept` | Bearer `server_secret` only | Allocate a Matchmaking room |
| `POST` | `/api/internal/matchmaking/verify` | Bearer `verification_code` | Store `server_secret` |

Admin `view` sessions may `GET` `/internal/health` and `/internal/config` only. Browser Admin calls that mutate state must send a matching `Origin`.

`POST /internal/rooms/accept` returns `404` while unregistered and `401` while pending verify. Success data is `{ "client_host", "client_port", "token_ttl_seconds" }`. Drain returns `DRAINING`. Capacity returns `SERVER_FULL`. Direct room create is not blocked by drain.

Lifecycle commands return `409` / `SERVER_BUSY` if a registration task is still running, or if `stop` / `reset` is requested while rooms still exist.

## Backup and shutdown

- Back up `relay.sqlite` while the process is stopped, or use a SQLite-safe backup method.
- Send `SIGTERM` or `SIGINT` (Ctrl+C). On Windows the process listens for Ctrl+C. The process closes rooms, waits for sessions, and notifies Matchmaking `/offline` within `SHUTDOWN_GRACE_SEC`.
- Docker `compose stop` uses the same grace period.

## Troubleshooting

| Symptom | Check |
| --- | --- |
| Process exits at start | Logs name the invalid or missing variable. First boot needs root username and password. |
| `Could not bind HTTP_PORT` or `CONTROL_PORT` | Port already in use, or the address is not local. |
| Admin page does not load | Control listener, `CONTROL_PORT` mapping, and firewall. |
| Direct create returns `DIRECT_ROOMS_DISABLED` | Admin flag `DIRECT_ROOMS_ENABLED`. |
| Clients cannot open `/ws` | The transport is on and not paused, `WS_PORT`, `CLIENT_PORT`, `WS_ALLOWED_ORIGINS`, and `relay.v1`. |
| Discovery shows `matchmaking_enabled: false` | Status is not `verified`. Check URLs, key, `CLIENT_HOST`, `CONTROL_URL`, and verify callback reachability. |
| Register logs a conflict | Matchmaking already has this instance. Resolve the Admin record; do not rotate secrets by hand in SQLite. |
| Restart lost Admin settings | `DATA_DIR` or the Docker volume was not kept. |
| Config change in `.env` had no effect | The value is seed-only and SQLite already has a row. Change it on Admin, or start with a fresh database. |

See [admin.md](admin.md) for accounts, drain, and Matchmaking buttons.
