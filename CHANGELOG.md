# Changelog

Versions: `1.0.0-beta`, then `1.0.1-beta`, `1.0.2-beta` and so on. The first stable version is `1.1.0`; there is no stable `1.0.x`. Git tags add a `v` in front.

During the beta, the APIs, the `relay.v1` protocol and the stored data may change in any version. Each entry says what to do with an existing `relay.sqlite`.

## 1.0.0-beta (2026-12-29)

First public version, released as source code only. Not for production use.

### Features

- **Transports:** WebSocket, raw TCP and KCP (UDP) with one protocol, `relay.v1`. Players on different transports can share a room.
- **Direct rooms:** created over HTTP and joined with an invite code, without Matchmaking.
- **Matchmaking:** registers with Game Matchmaking Server, accepts its matches, reports when they end and returns changed player data.
- **Rooms:** Master client with migration, reconnect, room lock, kick, chat, and broadcast, multicast and private messages.
- **Admin site:** accounts and sign-up requests, room limits, transports, drain and Matchmaking registration.

### Known limits

- Rooms and running matches live in memory: a restart ends them, and a crash also loses player data changed during those matches.
- TCP and KCP are not encrypted. Clients that need encryption use WebSocket behind a TLS proxy. See [TLS and origins](docs/admin/operations.md#tls-and-origins).
- The control port serves the Admin site over plain HTTP, and Docker Compose publishes it on every network interface. Keep it on a trusted network.

### Security

- SQLite is updated to 3.54.1, which fixes CVE-2026-119375.

### Data

A `relay.sqlite` created from the source just before this version opens without changes. Back it up before updating.
