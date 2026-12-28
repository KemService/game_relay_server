# `START_MATCH` (`0x1D`)

Start the match of a Direct room.

| Property | Value |
| --- | --- |
| Opcode | `0x1D` |
| Direction | Client → server |
| Who may send | Current Master |
| Room mode | Direct |
| Phase | After admission |
| Header `peer_id` | `0` (required) |

## Request

JSON command with an empty `data` object. Any field inside `data` is rejected.

```json
{ "request_id": 4, "data": {} }
```

## Examples

**Client sends**

```text
frame      1d 00 00 | {"request_id":8,"data":{}}
WebSocket  1d 00 00 7b 22 72 65 71 75 65 73 74 5f 69 64 22 3a 38 2c 22 64 61 74 61 22 3a 7b 7d 7d
TCP        00 00 00 1d 1d 00 00 7b 22 72 65 71 75 65 73 74 5f 69 64 22 3a 38 2c 22 64 61 74 61 22 3a 7b 7d 7d
KCP        1d 00 00 7b 22 72 65 71 75 65 73 74 5f 69 64 22 3a 38 2c 22 64 61 74 61 22 3a 7b 7d 7d
```

**Server answers**

```text
frame      06 00 01 | {"request_id":8,"action":"START_MATCH","success":true,"error_code":null,"error_message":null,"data":{"started_at":"2026-01-01T12:00:00.123456789Z"}}
WebSocket  06 00 01 7b 22 72 65 71 … (151 bytes)
TCP        00 00 00 97 06 00 01 7b 22 72 65 71 … (4 + 151 bytes)
KCP        06 00 01 7b 22 72 65 71 … (151 bytes)
```

```json
{
  "request_id": 8,
  "action": "START_MATCH",
  "success": true,
  "error_code": null,
  "error_message": null,
  "data": {
    "started_at": "2026-01-01T12:00:00.123456789Z"
  }
}
```

**Then everyone receives**

```text
frame      1e 00 00 | {"data":{"started_at":"2026-01-01T12:00:00.123456789Z"}}
WebSocket  1e 00 00 7b 22 64 61 74 61 22 3a 7b 22 73 74 61 72 74 65 64 5f 61 74 22 3a 22 32 30 32 36 2d 30 31 2d 30 31 54 31 32 3a 30 30 3a 30 30 2e 31 32 33 34 35 36 37 38 39 5a 22 7d 7d
TCP        00 00 00 3b 1e 00 00 7b 22 64 61 74 61 22 3a 7b 22 73 74 61 72 74 65 64 5f 61 74 22 3a 22 32 30 32 36 2d 30 31 2d 30 31 54 31 32 3a 30 30 3a 30 30 2e 31 32 33 34 35 36 37 38 39 5a 22 7d 7d
KCP        1e 00 00 7b 22 64 61 74 61 22 3a 7b 22 73 74 61 72 74 65 64 5f 61 74 22 3a 22 32 30 32 36 2d 30 31 2d 30 31 54 31 32 3a 30 30 3a 30 30 2e 31 32 33 34 35 36 37 38 39 5a 22 7d 7d
```

**Failure: Matchmaking room**

```text
frame      06 00 01 | {"request_id":2,"action":"START_MATCH","success":false,"error_code":"MODE_NOT_ALLOWED","error_message":"Operation is unavailable in this room mode.","data":null}
WebSocket  06 00 01 7b 22 72 65 71 … (164 bytes)
TCP        00 00 00 a4 06 00 01 7b 22 72 65 71 … (4 + 164 bytes)
KCP        06 00 01 7b 22 72 65 71 … (164 bytes)
```

## What happens next

You receive the response, then every peer, you included, receives [`MATCH_STARTED`](../events/match-started.md). The invite code stops working, nobody new can join, and the maximum match duration (default 2 hours) starts.

Sending it again succeeds with the same `started_at` and sends no second event.

## Errors

| `error_code` | When |
| --- | --- |
| `NOT_MASTER` | You are not the Master |
| `MODE_NOT_ALLOWED` | Matchmaking room. Those start automatically when every human player has joined |

Every JSON command can also fail with the [common errors](../errors.md#errors-any-command-can-return): `INVALID_REQUEST`, `INVALID_FRAME`, `RATE_LIMITED`, `SERVICE_UNAVAILABLE`.

## Client notes

- Send it within 600 seconds (default) of the Master joining, or the room closes with `start_timeout`.

---
[Protocol index](../../protocol.md) · [Framing](../framing.md) · [Errors](../errors.md)
