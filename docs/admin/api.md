# Operator and Matchmaking API

HTTP APIs on the **control** listener (`CONTROL_PORT`, default `9000`), plus the calls the Relay makes to Matchmaking. Game clients must never use these; their API is in [client/integration.md](../client/integration.md).

- [Envelope](#envelope)
- [Control API](#control-api)
- [Matchmaking contract](#matchmaking-contract)
- [Admin API](#admin-api)

## Envelope

Every HTTP response with a body on the control port has the same four fields. The game client API on the client port has [its own format](../client/integration.md).

```json
{ "success": true, "error_code": "", "error_message": "", "data": {} }
```

On success `error_code` and `error_message` are empty strings and `data` holds the result described for each endpoint below. On failure `success` is `false`, `data` is `null`, and `error_code` is one of:

| Status | `error_code` | When |
| --- | --- | --- |
| `400` / `413` / `415` / `422` | `INVALID_REQUEST` | Bad body, content type, query or value |
| `401` | `UNAUTHORIZED` | No or wrong credentials |
| `403` | `FORBIDDEN` | Account may not do this, or `Origin` mismatch |
| `404` | `NOT_FOUND` | Unknown path or account, or Relay is unregistered |
| `405` | `INVALID_REQUEST` | Wrong method |
| `409` | `CONFLICT`, `SERVER_BUSY`, `SERVER_FULL`, `DRAINING` | See the endpoint |
| `429` | `RATE_LIMITED` | Too many register or login requests |
| `500` | `INTERNAL_ERROR` | Unexpected failure |
| `503` | `SERVICE_UNAVAILABLE` | Stopped, shutting down, or not configured |

A `204` response has no body. The `/admin` pages and their assets are not JSON.

## Control API

### Authentication

Send one of:

- `Authorization: Bearer <server_secret>`: the secret Matchmaking assigned at verification.
- The Admin session cookie `relay_admin` (see [Admin API](#admin-api)). Any request other than `GET` must also carry an `Origin` that matches `Host`.

A `view` account may only `GET` `/internal/health` and `/internal/config`. Pending and disabled accounts are refused.

### Endpoints

| Method | Path | Success |
| --- | --- | --- |
| `GET` | `/internal/health` | `200`, counters and status |
| `GET` | `/internal/config` | `200`, configuration object |
| `PATCH` | `/internal/config` | `200`, `{ "config": { … } }` |
| `POST` | `/internal/drain` | `204` |
| `POST` | `/internal/resume` | `204` |
| `POST` | `/internal/lifecycle/start` | `204` |
| `POST` | `/internal/lifecycle/stop` | `204` |
| `POST` | `/internal/lifecycle/reset` | `204` |

Every `POST` above needs `Content-Type: application/json` and the body `{}`.

#### `GET /internal/health`

```json
{
  "success": true,
  "error_code": "",
  "error_message": "",
  "data": {
    "active_matches": 0,
    "player_count": 0,
    "bot_count": 0,
    "max_matches": 200,
    "max_players": 500,
    "max_bots": 500,
    "status": "READY"
  }
}
```

`status` is `DRAINING` (drained or stopped), `FULL` (no room or player slot left), or `READY`.

#### `GET` / `PATCH /internal/config`

`data` has the [room policy](configuration.md#room-policy) keys. `GET` returns:

```json
{
  "success": true,
  "error_code": "",
  "error_message": "",
  "data": {
    "DIRECT_ROOMS_ENABLED": true,
    "MAX_ROOMS": 200,
    "MAX_PLAYERS": 500,
    "MAX_BOTS": 500,
    "ROOM_MAX_PLAYERS": 16,
    "DIRECT_MASTER_JOIN_TIMEOUT_SEC": 60,
    "DIRECT_MATCH_START_TIMEOUT_SEC": 600,
    "MATCHMAKING_JOIN_TOKEN_TTL_SEC": 60,
    "MATCHMAKING_MATCH_START_TIMEOUT_SEC": 180,
    "ROOM_EMPTY_TIMEOUT_SEC": 15,
    "ROOM_MAX_DURATION_SEC": 7200,
    "AUTH_TIMEOUT_SEC": 10
  }
}
```

`PATCH` takes any subset and returns the whole configuration as `data.config`. A malformed body or wrong JSON type is `400`; an unknown key or out-of-range value is `422`.

#### Drain and resume

Drain refuses new Matchmaking allocations and persists across restarts. Existing rooms and Direct rooms are unaffected. Both return `503` during shutdown, and resume also while the instance is stopped.

#### Lifecycle

| Operation | Effect |
| --- | --- |
| `start` | Start a stopped instance, or retry registration |
| `stop` | Stop accepting rooms and connections |
| `reset` | Forget accepted match IDs, apply saved transport settings, end any pause |

`stop` and `reset` require an empty room list and close remaining connections. `409 SERVER_BUSY` means rooms remain or a registration attempt is still running. `reset` also returns `409 CONFLICT` if a saved port cannot be bound.

## Matchmaking contract

Status is `unregistered`, `pending_verify`, or `verified`.

```mermaid
sequenceDiagram
    participant R as Relay
    participant M as Matchmaking
    R->>M: POST register (Bearer registration key)
    M->>R: POST /api/internal/matchmaking/verify (Bearer verification_code)
    R-->>M: 204
    M-->>R: 201
    M->>R: POST /internal/rooms/accept (Bearer server_secret)
    R-->>M: client_host, client_port, token_ttl_seconds
    R->>M: POST match-end when a match room is gone
    R->>M: POST offline on shutdown, online on next start
```

Verification may arrive before or after the register response.

### Calls from the Relay

The URLs are the `MM_SERVERS_*_URL` values. Requests time out after 5 seconds and redirects are not followed.

| Call | Bearer | Expected | Sent when |
| --- | --- | --- | --- |
| register | `MM_REGISTRATION_KEY` | `201` | Enrolling |
| online | `server_secret` | `204` | Start, when already verified |
| offline | `server_secret` | `204` | Graceful shutdown (best effort) |
| deregister | `server_secret` | `204` | Operator deregisters |
| match-end | `server_secret` | `204` | An accepted match is over or was cancelled |

`online`, `offline` and `deregister` have no body. Register sends the callback URLs, built from `CONTROL_URL` (any path on it is replaced):

```json
{
  "verification_code": "<43 characters>",
  "health_url": "https://relay-control.example/internal/health",
  "accept_url": "https://relay-control.example/internal/rooms/accept",
  "config_url": "https://relay-control.example/internal/config",
  "drain_url": "https://relay-control.example/internal/drain",
  "resume_url": "https://relay-control.example/internal/resume",
  "start_url": "https://relay-control.example/internal/lifecycle/start",
  "stop_url": "https://relay-control.example/internal/lifecycle/stop",
  "reset_url": "https://relay-control.example/internal/lifecycle/reset",
  "region": "ap-southeast"
}
```

`region` is omitted when unset.

match-end sends `{ "match_id": "match-42" }`. The Relay saves the ID before it answers Accept and keeps sending it until Matchmaking answers `204`, also after a restart, waiting 2 to 60 seconds between failures. `400` and `403` are final and drop the report. Changed `user_data` is written first. Saved IDs older than 30 days, or beyond 10,000, are dropped.

Register and online are retried up to `REGISTER_RETRY_MAX` times, 2 seconds apart, on network errors, `429` and `5xx`. A `401` to `online` makes the Relay drop the secret and register again with the same `verification_code`. A `409` to register needs operator action.

### `POST /api/internal/matchmaking/verify`

`Authorization: Bearer <verification_code>`. Body, at most 512 bytes:

```json
{ "server_secret": "<43 URL-safe Base64 characters>" }
```

| Status | Meaning |
| --- | --- |
| `204` | Stored. Repeating the same secret is also `204` |
| `400` | Invalid body or secret format |
| `401` | Wrong verification code |
| `404` | Relay is unregistered |
| `409` `CONFLICT` | A different secret is already stored |
| `503` | Relay is stopped or shutting down |

### `POST /internal/rooms/accept`

`Authorization: Bearer <server_secret>` only; an Admin session is not accepted.

```json
{
  "match_id": "match-42",
  "mode": "duel",
  "user_data_url": "https://users.example/api/v1/data",
  "players": [
    { "player_id": "p1", "team": 1, "is_bot": false, "is_room_master": true,  "join_token": "<token>",
      "data_token": "<data token>", "data_token_expires_at": "2026-01-01T00:00:00Z" },
    { "player_id": "p2", "team": 2, "is_bot": false, "is_room_master": false, "join_token": "<token>" },
    { "bot_id": "bot-1", "team": 2, "is_bot": true,  "is_room_master": false, "join_token": "<token>" }
  ]
}
```

Rules:

- `match_id`, `mode`, `player_id`, `bot_id`: non-blank, at most 255 bytes, no control characters. Unknown fields are rejected.
- A human has `player_id` and no `bot_id`. A bot has `bot_id`, no `player_id`, and cannot be Master.
- At least 1 human, with unique IDs and at most one Master. More than `ROOM_MAX_PLAYERS` humans is `409` `SERVER_FULL`.
- `join_token`: non-blank, at most 1024 bytes, unique on this Relay. Matchmaking generates it and hands it to the game client.
- `user_data_url`, `data_token` and `data_token_expires_at` are optional. The URL is `http` or `https` without credentials, at most 2048 bytes. A token is at most 1024 printable ASCII bytes.

### Player user_data

With a `user_data_url`, the Relay `GET`s it with `Authorization: Bearer <data_token>` when that player first joins, and shares the result with the room ([`USER_DATA`](../client/protocol.md#user-data)). A member who never joins is never read or written. When the room closes, the Relay `PUT`s `{ "user_data", "version" }` for each player whose data the Master changed. On `409` it writes once more with the current `version`, so the Master's copy wins. Network errors, `429` and `5xx` are retried 5 times; `400`, `401` and `403` are not.

Tokens and data are held in memory only, so a crash loses the changes of running matches. A token must outlive the matchmaking wait and the match, so set Matchmaking's `USER_SERVICE_DATA_TOKEN_TTL_SEC` accordingly. `MM_CA_CERT_PATH` also applies to these requests.

Success:

```json
{
  "success": true,
  "error_code": "",
  "error_message": "",
  "data": { "client_host": "relay.example", "client_port": 7780, "token_ttl_seconds": 60 }
}
```

`client_port` is the WebSocket port. Sending the same `match_id` again returns the first result without a new room, until a lifecycle reset or restart, or until the room has ended and both Matchmaking timeouts have passed.

| Status | `error_code` | Meaning |
| --- | --- | --- |
| `400` | `INVALID_REQUEST` | Rules above broken, or token already in use |
| `401` | `UNAUTHORIZED` | Wrong secret, or still `pending_verify` |
| `404` | `NOT_FOUND` | Relay is unregistered |
| `409` | `SERVER_FULL` | No room, player or bot capacity, or more humans than `ROOM_MAX_PLAYERS` |
| `409` | `DRAINING` | Drained or paused |
| `503` | `SERVICE_UNAVAILABLE` | Stopped, or `CLIENT_HOST` unset |

## Admin API

The JSON API behind the [Admin UI](admin-ui.md).

### Sessions

`POST /admin/api/login` sets `relay_admin` (`HttpOnly`, `SameSite=Strict`, 12 hours). Requests that change state need an `Origin` matching `Host`, except register, login and logout. Register and login share a limit of 30 requests per minute per IP.

Responses use the [envelope](#envelope). The bodies and results below are the contents of `data`.

### Account endpoints

| Method | Path | Who | Body | Success |
| --- | --- | --- | --- | --- |
| `POST` | `/admin/api/register` | Anyone | `{ "username", "password", "display_name", "email" }` | `201` `{ "status": "pending" }` |
| `POST` | `/admin/api/login` | Anyone | `{ "username", "password" }` | `200`, account |
| `POST` | `/admin/api/logout` | Anyone | none | `204` |
| `GET` | `/admin/api/me` | Signed in | | `200`, account |
| `PATCH` | `/admin/api/profile` | Signed in | `{ "display_name", "email" }` | `204` |
| `POST` | `/admin/api/password` | Signed in | `{ "current_password", "new_password" }` | `204` |
| `GET` | `/admin/api/accounts` | Root | | `200` `{ "accounts": [ … ], "total", "page", "per_page" }` |
| `GET` | `/admin/api/accounts/pending` | Root | | `200` `{ "accounts": [ … ], "total", "page", "per_page" }` |
| `POST` | `/admin/api/accounts/{username}/approve` | Root | `{ "permission": "view" \| "edit" }` | `204` |
| `PATCH` | `/admin/api/accounts/{username}/permission` | Root | `{ "permission": "view" \| "edit" }` | `204` |
| `POST` | `/admin/api/accounts/{username}/disable` | Root | none | `204` |
| `POST` | `/admin/api/accounts/{username}/enable` | Root | none | `204` |
| `DELETE` | `/admin/api/accounts/{username}` | Root | none | `204` |

Both lists accept `?page=` (from 1) and `?per_page=` (default 20, at most 100). `total` counts every page.

An account is `{ "username", "display_name", "email", "is_root", "status", "permission" }`; list entries also have `created_at`.

### Matchmaking endpoints

| Method | Path | Who | Result |
| --- | --- | --- | --- |
| `GET` | `/admin/api/matchmaking` | Active account | Settings and status |
| `PATCH` | `/admin/api/matchmaking` | `edit` or root | Saves any subset of the settings |
| `POST` | `/admin/api/matchmaking/register` | `edit` or root | Registers; no-op if pending or verified |
| `POST` | `/admin/api/matchmaking/deregister` | `edit` or root | Deregisters and clears local enrollment |

All return:

```json
{
  "MATCHMAKING_AUTO_REGISTER": true,
  "REGION": "ap-southeast",
  "MM_SERVERS_REGISTER_URL": "https://…/api/internal/servers/register",
  "MM_SERVERS_ONLINE_URL": "https://…/api/internal/servers/online",
  "MM_SERVERS_OFFLINE_URL": "https://…/api/internal/servers/offline",
  "MM_SERVERS_DEREGISTER_URL": "https://…/api/internal/servers/deregister",
  "MM_SERVERS_MATCH_END_URL": "https://…/api/internal/servers/match-end",
  "registration_key_set": true,
  "status": "unregistered"
}
```

`PATCH` accepts the upper-case fields plus `MM_REGISTRATION_KEY`; an empty key keeps the stored one. Changing a URL, region or key while enrolled is `409`, except `MM_SERVERS_MATCH_END_URL`. Deregister may add `warning` when the remote call failed. Register returns `422` without `CLIENT_HOST` and a complete connection set, and `503` if registration fails.

### Transport endpoints

| Method | Path | Who |
| --- | --- | --- |
| `GET` | `/admin/api/transports` | Active account |
| `PATCH` | `/admin/api/transports` | `edit` or root |
| `POST` | `/admin/api/transports/pause` | `edit` or root |
| `POST` | `/admin/api/transports/resume` | `edit` or root |

All return:

```json
{
  "saved": { "ENABLE_WEB_SOCKET": true, "WS_PORT": 7780, "…": "…" },
  "running": { "ENABLE_WEB_SOCKET": true, "WS_PORT": 7780, "…": "…" },
  "reset_required": false,
  "paused": false,
  "websocket": { "state": "listening", "connections": 0, "max_connections": 5000 },
  "tcp": { "state": "disabled", "connections": 0, "max_connections": 5000 },
  "kcp": { "state": "disabled", "connections": 0, "max_connections": 2500 }
}
```

`saved` and `running` hold every [transport variable](configuration.md#transports). `state` is `listening`, `disabled`, or `error` (the port could not be bound).

`PATCH` takes any subset of those keys, for example `{ "ENABLE_TCP": true }`. Switching a transport on or off applies at once; everything else waits for a lifecycle reset or restart. An invalid value is `422` and a port that cannot be bound is `409`. A pause refuses new connections and new Direct rooms until resume, reset or restart.
