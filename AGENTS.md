# AGENTS.md — game_relay_server

## graphify

This project has a knowledge graph at graphify-out/ with god nodes, community structure, and cross-file relationships.

When the user types `/graphify`, use the installed graphify skill or instructions before doing anything else.

Rules:
- When graphify-out/graph.json exists, run `graphify query "<question>"` before your first grep, search or source-file read for a codebase question, and put this rule in every subagent prompt that explores code. Read raw files only for lines the graph or an earlier read already located. Use `graphify path "<A>" "<B>"` for relationships and `graphify explain "<concept>"` for focused concepts. These return a scoped subgraph, usually much smaller than GRAPH_REPORT.md or raw grep output.
- Dirty graphify-out/ files are expected after hooks or incremental updates; dirty graph files are not a reason to skip graphify. Only skip graphify if the task is about stale or incorrect graph output, or the user explicitly says not to use it.
- If graphify-out/wiki/index.md exists, use it for broad navigation instead of raw source browsing.
- Read graphify-out/GRAPH_REPORT.md only for broad architecture review or when query/path/explain do not surface enough context.
- After modifying code, run `graphify update .` to keep the graph current (AST-only, no API cost).
- A committed graphify-out/graph.json is rewritten whole on every build, so a large diff to it in a pull request is expected. Do not flag it as churn or suggest skipping the graph rebuild or its hooks.

## Source of truth
- Follow the current spec in `README.md`, `docs/`, and `.env.example`.
- Internal endpoints with Game Matchmaking Server must match the current contract in `docs/game-logic-server/` of the Matchmaking repo, and the Relay-side contract in `docs/admin/api.md`. Identify the Master from `players[].is_room_master` in Accept.
- Do not rename JSON fields, opcodes, error codes, endpoints, binary frame format, or environment variables. If documents conflict, report the conflict before changing anything.

## Security and Git (required)
- Keep `.gitignore` covering `.env`, secrets, Registration Key, `server_secret`, private keys/certs, dumps, durable data (`/data/`), and build artifacts (`target/`). Never commit or leak those files.
- Do not hardcode secrets, IPs, domains, or game-specific logic. Boot values come from environment variables (see `.env.example`). Seed values may later be changed on Admin and persisted; Admin may persist only allowlisted fields.
- Do not log or return in error messages sensitive data: `join_token`, `reconnect_token`, invite codes, `verification_code`, `server_secret`, `MM_REGISTRATION_KEY`, Admin passwords, session cookies, hashes, or internal stack traces.
- Do not trust network data: check protocol version on every transport (`relay.v1`). Check length, opcode, and payload on every binary frame, check size before allocating, and bound every input string.
- Compare Bearer `server_secret` in constant time and generate tokens with a CSPRNG.
- The control port (`CONTROL_PORT`) is published in `docker-compose.yml` so the Admin UI can be opened. Do not put secrets, passwords, session cookies, or hashes in logs or errors.
- Do not run destructive commands (`git reset --hard`, `git push --force`, deleting data/volumes) without asking for confirmation.

## Code discipline
- YAGNI: implement only what the current spec requires. Do not add unspecified features. Do not add a library if the standard library or an existing crate is enough.
- Game clients use WebSocket, TCP, and KCP behind the `Transport` trait. Keep room logic independent of a specific transport.
- Do not send periodic renewals or heartbeats to Matchmaking. Register when enrolling, call `/online` on start when already verified, call `/offline` on graceful shutdown to keep the registration, and call `/deregister` only when the operator removes enrollment.
- The server always writes the sender peer id itself; never trust a `peer_id` the client sends in `RELAY_TO_MASTER`.
- Every channel/queue is bounded; every network call has an explicit timeout; the room actor never `await`s when sending into a peer queue (`try_send`).
- Do not use `.unwrap()`/`.expect()`/`panic!` on data from the network or config files; return a controlled error.
- Do not edit unrelated code.
