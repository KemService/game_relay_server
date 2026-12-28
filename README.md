# game_relay_server

WebSocket, TCP, and KCP relay for Direct rooms and for matches allocated by Game Matchmaking Server. One Relay instance can serve both flows.

> **Beta.** The current version is `1.0.0-beta`, released as source code only. The APIs, the `relay.v1` protocol, and the stored data may still change between beta versions. Do not use it in production yet. See the [changelog](CHANGELOG.md).

The public HTTP API listens on `7778`. Game clients speak subprotocol `relay.v1` over WebSocket (`7780`), raw TCP (`7777`, off by default) or KCP (UDP `7779`, off by default); at least one of the three must stay enabled. Operators manage the instance, including the transports, on the control listener (default `9000`).

Until the Relay is registered and verified with Matchmaking, it does not accept Matchmaking allocations. Direct rooms can still be created with `POST /api/rooms/direct` and played over `/ws`. After verification, Matchmaking can allocate matches on the same process.

## Quick start

Run a Direct-only server with Docker:

```sh
cp .env.example .env
# In .env: set ADMIN_ROOT_PASSWORD and MATCHMAKING_AUTO_REGISTER=false
docker compose up -d --build
curl http://127.0.0.1:7778/api/protocols
```

Admin is at `http://127.0.0.1:9000/admin`. Compose publishes that port on every network interface, so block it from untrusted networks. Full steps are in the [operations quick start](docs/admin/operations.md#quick-start-docker-direct-rooms-only).

## Documentation

### For operators

You install, configure and run the server.

- [Operations](docs/admin/operations.md): quick start, Docker, persistence, TLS, Matchmaking registration, troubleshooting
- [Admin UI](docs/admin/admin-ui.md): accounts, configuration, transports, drain, Matchmaking controls
- [Configuration reference](docs/admin/configuration.md): every environment variable
- [Operator and Matchmaking API](docs/admin/api.md): Control API, Admin API, Matchmaking contract
- [Environment template](.env.example)

### For game client developers

You connect a game to a running server.

- [Game client integration](docs/client/integration.md): quick start, client design, Direct rooms, Matchmaking join, reconnect
- [Relay protocol](docs/client/protocol.md): WebSocket, TCP and KCP transports, framing, errors, and one page per command and event with wire examples

### For server developers

- [Architecture](docs/architecture.md): modules, message path, room lifecycle, persistence

## Requirements

- Docker Compose; or Rust 1.95 or later with a C compiler (GCC or Clang; on Windows, the Visual Studio C++ Build Tools)
- A writable `DATA_DIR` (default `./data`) for `relay.sqlite`

## Test

```sh
cargo test --locked --all-targets
```

## License

Apache License 2.0. See [LICENSE](LICENSE).
