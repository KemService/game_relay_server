# Operations

This guide is for people who deploy and run `game_relay_server`. Day-to-day Admin UI tasks are in [admin-ui.md](admin-ui.md), every environment variable in [configuration.md](configuration.md), and the operator APIs in [api.md](api.md). Game client developers have their own [guide](../client/integration.md).

The process reads configuration from the environment, stores durable state in SQLite, and opens these listeners:

| Listener | Default bind | Purpose |
| --- | --- | --- |
| Public | `HTTP_PORT=7778` | Game HTTP (`/healthz`, `/api/protocols`, `/api/rooms/direct`) |
| WebSocket | `WS_PORT=7780` | `/ws` game clients; on by default |
| TCP (optional) | `TCP_PORT=7777` | Raw TCP game clients |
| KCP (optional) | `KCP_PORT=7779` (UDP) | KCP game clients |
| Control | `CONTROL_PORT=9000` | Admin UI, Admin API, and Matchmaking callbacks |

The environment only seeds the transport settings; change them on [Admin > Transports](admin-ui.md#transports). A game port that cannot be bound at startup is logged and left closed so it can be corrected there.

TCP and KCP are off by default and are not encrypted. Their ports are advertised from the listen addresses, so keep the same port numbers through Docker or NAT mapping, and open UDP for KCP.

## Quick start (Docker, Direct rooms only)

1. Copy the template:

   ```sh
   cp .env.example .env
   ```

2. In `.env`, set at least:

   ```text
   ADMIN_ROOT_PASSWORD=<8 to 128 characters>
   CLIENT_HOST=<host or IP your game clients dial; 127.0.0.1 for local testing>
   MATCHMAKING_AUTO_REGISTER=false
   ```

3. Start and check:

   ```sh
   docker compose up -d --build
   curl http://127.0.0.1:7778/healthz
   curl http://127.0.0.1:7778/api/protocols
   curl -X POST http://127.0.0.1:7778/api/rooms/direct -H "Content-Type: application/json" -d "{}"
   ```

   The last call returns `201` with a `room_id`, `invite_code` and `join_token`. In Windows PowerShell use `curl.exe`, and pass the body as `--data-raw '{}'`.

4. Open `http://127.0.0.1:9000/admin` and sign in as `ADMIN_ROOT_USERNAME` (`relay-root` in the template).

Before exposing the server, read [TLS and origins](#tls-and-origins) and keep the control port private.

## Durable state

`DATA_DIR` defaults to `./data`. The process creates `DATA_DIR/relay.sqlite`. Keep this directory across restarts.

The database holds:

- Admin runtime configuration
- Transport settings
- Matchmaking enrollment (`verification_code`, `server_secret`, status)
- Drain/admission flag
- Admin accounts and sessions
- IDs of accepted matches not yet reported as ended

On the first start, if Admin overrides are empty, the process seeds room policy from the environment. Later starts read that policy from SQLite. Changing a seeded variable in `.env` does **not** override an existing database.

`CLIENT_HOST`, `CLIENT_PORT`, and `CONTROL_URL` are always read from the environment. They are not editable on Admin.

The first start also needs `ADMIN_ROOT_USERNAME` and `ADMIN_ROOT_PASSWORD` when no root account exists. After the root account is created, those variables are ignored.

## Environment variables

Every variable, with defaults and allowed values, is listed in [configuration.md](configuration.md). [`.env.example`](../../.env.example) is the template.

The process reads the **process environment**. It does not load `.env` by itself. Never commit `.env`, Registration Keys, `server_secret`, TLS private keys, or database dumps.

## Run the binary

Requirements: Rust 1.95 or later and a C compiler, because SQLite is built from source. Use GCC or Clang on Linux and macOS, and the Visual Studio C++ Build Tools on Windows. Releases contain source code only, no prebuilt binary or image.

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

- `CLIENT_HOST` (and `CLIENT_PORT` if it differs from `WS_PORT`) to the address game clients use
- `CONTROL_URL` to the origin Matchmaking will call (usually an internal TLS proxy in front of the control listener)
- The five `MM_SERVERS_*_URL` values, copied in full from Matchmaking Admin
- `MM_REGISTRATION_KEY` (`mm_reg_` plus 43 characters)

**Upgrading:** all five URLs are required. Without `MM_SERVERS_MATCH_END_URL` a verified Relay does not call `/online`. Set it in `.env` or on Admin, then restart or press Start.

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

[`docker-compose.yml`](../../docker-compose.yml) builds the image, mounts volume `relay-data` at `/data`, publishes `HTTP_PORT`, `CONTROL_PORT`, `WS_PORT`, `TCP_PORT`, and `KCP_PORT` (UDP), and uses `SHUTDOWN_GRACE_SEC` as `stop_grace_period`.

Set `CLIENT_HOST` and `CLIENT_PORT` to the address clients use on the host or public proxy, not the container bind address.

Keep the `relay-data` volume when replacing the container. Enrollment and `server_secret` live in `/data/relay.sqlite`.

Direct-only uses `docker-compose.yml` with `MATCHMAKING_AUTO_REGISTER=false`. Do not attach a Matchmaking override for that mode.

[`docker-compose.matchmaking.yml`](../../docker-compose.matchmaking.yml) joins the external Docker network `game_matchmaking_server_backend`. A local override file, if you use one, is only for an internal Matchmaking stack (shared network and TLS). It is not part of a Direct-only deployment.

The image runs as uid `10001` and sets `DATA_DIR=/data`.

## TLS and origins

- Terminate public TLS on a proxy if clients use `wss://`, and set `PUBLIC_WS_SECURE=true` so discovery advertises a secure WebSocket.
- Set `WS_ALLOWED_ORIGINS` to a comma-separated Origin list for WebGL. `*` allows any Origin. Native clients may omit `Origin`.
- `CONTROL_URL` must be the origin Matchmaking and Admin API callers use. Those callers must reach the proxy and trust its certificate.
- Publish the control port only on a trusted network. The Admin UI is served from that listener over plain HTTP, and `docker-compose.yml` publishes it on every network interface. Block it with a firewall, or change the mapping to `127.0.0.1:` when nothing outside the machine calls it.

## Control API

Operators and Matchmaking call the control listener. Endpoints, authentication and error codes are in [api.md](api.md). Game clients must not use these routes.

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

See [admin-ui.md](admin-ui.md) for accounts, drain, and Matchmaking buttons.
