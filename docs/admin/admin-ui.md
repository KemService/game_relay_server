# Admin UI

This guide is for operators using the Relay Admin site. Deployment is in [operations.md](operations.md), environment variables in [configuration.md](configuration.md), and the APIs behind these pages in [api.md](api.md).

Admin is served on the **control** listener, not the public game port. Default URL:

```text
http://127.0.0.1:9000/admin
```

Use the host and port that match `CONTROL_PORT`. Put this listener on a trusted network. Do not expose it as a public game endpoint.

## Sign in

The first process start creates the root account from `ADMIN_ROOT_USERNAME` and `ADMIN_ROOT_PASSWORD`. After that, sign in at `/admin/login`.

Successful login sets cookie `relay_admin` (`HttpOnly`, `SameSite=Strict`, `Path=/`, 12 hours). Logout clears the cookie.

Login is limited to 30 attempts per client IP per minute.

Usernames are 3–32 characters: ASCII letters, digits, `.`, `_`, or `-`. Passwords are 8–128 characters. Display names are 1–64 characters. Email addresses are at most 254 characters, need not be unique, and are not verified. Sign-in uses the username.

## Accounts

| Status | Meaning |
| --- | --- |
| `pending` | Self-registered; cannot use Admin pages until root approves |
| `active` | Can sign in. Non-root users also need `view` or `edit` |
| `disabled` | Sign-in blocked |

| Role | Access |
| --- | --- |
| Root | All pages, account management, configuration, Matchmaking, lifecycle |
| `edit` | View and change configuration, Matchmaking, drain/resume, lifecycle |
| `view` | Read dashboard, configuration, and Matchmaking status |

Self-registration is at `/admin/register` and asks for a username, display name, email and password. Pending users land on `/admin/pending-notice`. Root approves, sets permission, disables, enables, or deletes accounts on `/admin/accounts` and `/admin/signup-requests`. Both lists show 20 accounts a page. Root cannot be removed through those account actions.

Any signed-in user can edit their display name and email at `/admin/profile` and change their password at `/admin/password`. The root account starts with both empty until they are saved on the profile page.

State-changing Admin requests must include an `Origin` that matches the request `Host` (`http://` or `https://`). A missing or mismatched Origin is `403`.

## Pages

| Path | Purpose |
| --- | --- |
| `/admin/login` | Sign in |
| `/admin/register` | Request an account |
| `/admin/pending-notice` | Waiting for approval |
| `/admin` | Dashboard: health, transports and lifecycle controls |
| `/admin/configuration` | Room and timeout policy |
| `/admin/transports` | WebSocket, TCP and KCP listeners |
| `/admin/matchmaking` | Matchmaking connection and registration |
| `/admin/accounts` | Account list (root) |
| `/admin/signup-requests` | Sign-up requests (root) |
| `/admin/profile` | Edit display name and email |
| `/admin/password` | Change password |

## Dashboard

`/admin` refreshes every 5 seconds while the tab is visible. It shows usage bars for matches, players and bots, the state and connection count of each transport, and instance health from `/internal/health`:

- `active_matches`, `player_count`, `bot_count`
- `max_matches`, `max_players`, `max_bots`
- `status`: `READY`, `FULL`, or `DRAINING`

Users with `edit` or root can:

| Action | Effect |
| --- | --- |
| Drain | Stop accepting new Matchmaking accepts. Existing rooms continue. Direct room create is unchanged. Health reports `DRAINING`. |
| Resume | Accept Matchmaking matches again. |
| Start | Bring a stopped instance back to running, or retry Matchmaking registration when already running. |
| Stop | Mark the instance stopped. Fails with `SERVER_BUSY` while any room still exists. |
| Reset | Same empty-room requirement as Stop, clears accepted-match replay records, and applies saved [transport settings](#transports). |

Drain and resume persist across restarts. Stop and reset succeed only when the room list is empty.

## Configuration

`/admin/configuration` edits the values seeded from the environment on first boot:

| Field | Meaning |
| --- | --- |
| `DIRECT_ROOMS_ENABLED` | Allow `POST /api/rooms/direct` |
| `MAX_ROOMS` | Shared room cap |
| `MAX_PLAYERS` | Human slot cap across rooms |
| `MAX_BOTS` | Bot slot cap; `0` disallows bots |
| `ROOM_MAX_PLAYERS` | Per-room human cap |
| `DIRECT_MASTER_JOIN_TIMEOUT_SEC` | Direct Master must join after create |
| `DIRECT_MATCH_START_TIMEOUT_SEC` | Direct match must start after Master join |
| `MATCHMAKING_JOIN_TOKEN_TTL_SEC` | Matchmaking join token lifetime |
| `MATCHMAKING_MATCH_START_TIMEOUT_SEC` | Matchmaking lobby fill timeout |
| `ROOM_EMPTY_TIMEOUT_SEC` | Close an empty room |
| `ROOM_MAX_DURATION_SEC` | Match duration cap; `0` means unlimited |
| `AUTH_TIMEOUT_SEC` | WebSocket must authenticate in this time |

`view` users can read these values. `edit` and root can save them. Existing rooms keep the limits copied at allocation time. New rooms and new WebSocket authentications use the updated values.

These settings are **not** on this page and need a process restart after an environment change: listen addresses, `CLIENT_HOST`, `CLIENT_PORT`, `CONTROL_URL`, packet and queue limits, `RECONNECT_GRACE_SEC`, `MASTER_JOIN_TIMEOUT_SEC`, `DATA_DIR`, and `MM_CA_CERT_PATH`. Transport settings have their own page.

## Transports

`/admin/transports` shows, for WebSocket, TCP and KCP, whether the port is listening, how many connections are open against the limit, and every `WS_*`, `TCP_*`, `KCP_*` and `PUBLIC_WS_SECURE` value. The environment only seeds a new database.

`edit` and root can:

| Action | Takes effect |
| --- | --- |
| Turn a transport on or off | At once. Off refuses new connections; connected players keep playing. At least one stays on. |
| Edit settings, including ports | After Reset or a restart. Until then the page shows the running and saved values. |
| Pause new connections | At once, for all three, including reconnects and new direct rooms; Matchmaking accepts get `DRAINING`. A Reset or restart ends the pause. |

To apply settings without cutting anyone off, pause new connections, wait for the rooms to close, then press Reset on `/admin`. Reset is refused while any room is open.

A transport switched on uses the settings already running, not values still waiting for a Reset. With Docker, publish a new port before using it.

## Matchmaking

`/admin/matchmaking` shows status:

| Status | Meaning |
| --- | --- |
| `unregistered` | Not enrolled. Direct rooms can still run. |
| `pending_verify` | Register succeeded; waiting for Matchmaking to call verify. |
| `verified` | Matchmaking may allocate matches. Discovery reports `matchmaking_enabled: true`. |

Editable fields: `MATCHMAKING_AUTO_REGISTER`, `REGION`, the five `MM_SERVERS_*_URL` values, and `MM_REGISTRATION_KEY`. The API returns `registration_key_set` instead of the key itself.

`CONTROL_URL` is not edited here. It always comes from the environment.

Rules:

- Connection URLs must be HTTPS.
- While status is not `unregistered`, changing URLs, region, or the Registration Key returns `409` / `CONFLICT`. Deregister first. The match end URL can be changed at any time.
- Register requires `CLIENT_HOST` and a complete connection set.
- Register is a no-op success if already pending verify or verified.
- Deregister calls Matchmaking `/deregister` and clears local enrollment. If the remote call fails, local enrollment is still cleared and the response includes a warning.
- After Deregister, boot auto-register stays suppressed until you Register again or enable auto-register while unregistered.

If Register returns a conflict, Matchmaking already has a record for this instance. Fix that record on Matchmaking Admin. Do not edit `relay.sqlite` by hand.

The Relay does not heartbeat Matchmaking. A graceful process stop sends `/offline`. The next start sends `/online` when a `server_secret` is stored.

## What Admin does not do

- It does not change `CLIENT_HOST`, listen ports, or `CONTROL_URL`.
- It does not show `server_secret`, session tokens, or password hashes.
- It does not replace Matchmaking Admin. Matchmaking still issues Registration Keys and calls this Relay.

Return to [operations.md](operations.md) for Compose, TLS, backups, and startup failures.
