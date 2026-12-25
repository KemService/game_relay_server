# game_relay_server

WebSocket, TCP, and KCP relay for Direct rooms and for matches allocated by Game Matchmaking Server. One Relay instance can serve both flows.

Game clients connect to the public listener (default `7778`) and speak subprotocol `relay.v1`. Raw TCP clients are also accepted when `ENABLE_TCP=true` (default port `7777`), and KCP clients when `ENABLE_KCP=true` (UDP `7779`). WebSocket can be turned off with `ENABLE_WEB_SOCKET=false`; at least one of the three must stay enabled. Operators manage the instance on the control listener (default `9000`).

Until the Relay is registered and verified with Matchmaking, it does not accept Matchmaking allocations. Direct rooms can still be created with `POST /api/rooms/direct` and played over `/ws`. After verification, Matchmaking can allocate matches on the same process.

## Documentation

- [Operations](docs/operations.md) — install, run, Docker, persistence, TLS, Matchmaking registration
- [Admin UI](docs/admin.md) — accounts, configuration, drain, Matchmaking controls
- [Game client integration](docs/client.md) — discovery, Direct rooms, Matchmaking join, reconnect
- [Relay protocol](docs/protocol.md) — binary frames, opcodes, events, error codes
- [Environment template](.env.example)

## Requirements

- Rust toolchain that can build edition 2024, or Docker Compose
- A writable `DATA_DIR` (default `./data`) for `relay.sqlite`

## Test

```sh
cargo test --locked --all-targets
```

## License

Apache License 2.0. See [LICENSE](LICENSE).
