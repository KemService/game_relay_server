# `ROTATE_INVITE_CODE` (`0x1B`)

Replace the invite code of a Direct room. The old code stops working at once.

| Property | Value |
| --- | --- |
| Opcode | `0x1B` |
| Direction | Client → server |
| Who may send | Current Master |
| Room mode | Direct, before the match starts |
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
frame      1b 00 00 | {"request_id":6,"data":{}}
WebSocket  1b 00 00 7b 22 72 65 71 75 65 73 74 5f 69 64 22 3a 36 2c 22 64 61 74 61 22 3a 7b 7d 7d
TCP        00 00 00 1d 1b 00 00 7b 22 72 65 71 75 65 73 74 5f 69 64 22 3a 36 2c 22 64 61 74 61 22 3a 7b 7d 7d
KCP        1b 00 00 7b 22 72 65 71 75 65 73 74 5f 69 64 22 3a 36 2c 22 64 61 74 61 22 3a 7b 7d 7d
```

**Server answers**

```text
frame      06 00 01 | {"request_id":6,"action":"ROTATE_INVITE_CODE","success":true,"error_code":null,"error_message":null,"data":{"invite_code":"2-RYDH"}}
WebSocket  06 00 01 7b 22 72 65 71 … (135 bytes)
TCP        00 00 00 87 06 00 01 7b 22 72 65 71 … (4 + 135 bytes)
KCP        06 00 01 7b 22 72 65 71 … (135 bytes)
```

```json
{
  "request_id": 6,
  "action": "ROTATE_INVITE_CODE",
  "success": true,
  "error_code": null,
  "error_message": null,
  "data": {
    "invite_code": "2-RYDH"
  }
}
```

**Then everyone receives**

```text
frame      1c 00 00 | {"data":{"invite_code":"2-RYDH"}}
WebSocket  1c 00 00 7b 22 64 61 74 61 22 3a 7b 22 69 6e 76 69 74 65 5f 63 6f 64 65 22 3a 22 32 2d 52 59 44 48 22 7d 7d
TCP        00 00 00 24 1c 00 00 7b 22 64 61 74 61 22 3a 7b 22 69 6e 76 69 74 65 5f 63 6f 64 65 22 3a 22 32 2d 52 59 44 48 22 7d 7d
KCP        1c 00 00 7b 22 64 61 74 61 22 3a 7b 22 69 6e 76 69 74 65 5f 63 6f 64 65 22 3a 22 32 2d 52 59 44 48 22 7d 7d
```

## What happens next

The response `data` is `{ "invite_code": "<new code>" }`. Then every peer, you included, receives [`INVITE_CODE_CHANGED`](../events/invite-code-changed.md).

## Errors

| `error_code` | When |
| --- | --- |
| `NOT_MASTER` | You are not the Master |
| `MODE_NOT_ALLOWED` | Matchmaking room |
| `MATCH_ALREADY_STARTED` | The match has started |

Every JSON command can also fail with the [common errors](../errors.md#errors-any-command-can-return): `INVALID_REQUEST`, `INVALID_FRAME`, `RATE_LIMITED`, `SERVICE_UNAVAILABLE`.

## Client notes

- Show players the new code and drop the old one.

---
[Protocol index](../../protocol.md) · [Framing](../framing.md) · [Errors](../errors.md)
