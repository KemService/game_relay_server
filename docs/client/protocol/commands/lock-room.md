# `LOCK_ROOM` (`0x18`)

Stop new guests from joining.

| Property | Value |
| --- | --- |
| Opcode | `0x18` |
| Direction | Client → server |
| Who may send | Current Master |
| Room mode | Direct and Matchmaking |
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
frame      18 00 00 | {"request_id":4,"data":{}}
WebSocket  18 00 00 7b 22 72 65 71 75 65 73 74 5f 69 64 22 3a 34 2c 22 64 61 74 61 22 3a 7b 7d 7d
TCP        00 00 00 1d 18 00 00 7b 22 72 65 71 75 65 73 74 5f 69 64 22 3a 34 2c 22 64 61 74 61 22 3a 7b 7d 7d
KCP        18 00 00 7b 22 72 65 71 75 65 73 74 5f 69 64 22 3a 34 2c 22 64 61 74 61 22 3a 7b 7d 7d
```

**Server answers**

```text
frame      06 00 01 | {"request_id":4,"action":"LOCK_ROOM","success":true,"error_code":null,"error_message":null,"data":null}
WebSocket  06 00 01 7b 22 72 65 71 … (106 bytes)
TCP        00 00 00 6a 06 00 01 7b 22 72 65 71 … (4 + 106 bytes)
KCP        06 00 01 7b 22 72 65 71 … (106 bytes)
```

**Then everyone receives**

```text
frame      1a 00 00 | {"data":{"locked":true,"master_peer_id":1}}
WebSocket  1a 00 00 7b 22 64 61 74 61 22 3a 7b 22 6c 6f 63 6b 65 64 22 3a 74 72 75 65 2c 22 6d 61 73 74 65 72 5f 70 65 65 72 5f 69 64 22 3a 31 7d 7d
TCP        00 00 00 2e 1a 00 00 7b 22 64 61 74 61 22 3a 7b 22 6c 6f 63 6b 65 64 22 3a 74 72 75 65 2c 22 6d 61 73 74 65 72 5f 70 65 65 72 5f 69 64 22 3a 31 7d 7d
KCP        1a 00 00 7b 22 64 61 74 61 22 3a 7b 22 6c 6f 63 6b 65 64 22 3a 74 72 75 65 2c 22 6d 61 73 74 65 72 5f 70 65 65 72 5f 69 64 22 3a 31 7d 7d
```

## What happens next

You receive the response, then every peer, you included, receives [`ROOM_LOCK_CHANGED`](../events/room-lock-changed.md) with `locked: true`. If the room is already in that state the command succeeds and no event is sent.

## Errors

| `error_code` | When |
| --- | --- |
| `NOT_MASTER` | You are not the Master |

A guest joining a locked room gets:

```text
frame      06 00 00 | {"request_id":1,"action":"JOIN_DIRECT_GUEST","success":false,"error_code":"ROOM_LOCKED","error_message":"Room is locked.","data":null}
WebSocket  06 00 00 7b 22 72 65 71 … (137 bytes)
TCP        00 00 00 89 06 00 00 7b 22 72 65 71 … (4 + 137 bytes)
KCP        06 00 00 7b 22 72 65 71 … (137 bytes)
```

Every JSON command can also fail with the [common errors](../errors.md#errors-any-command-can-return): `INVALID_REQUEST`, `INVALID_FRAME`, `RATE_LIMITED`, `SERVICE_UNAVAILABLE`.

## Client notes

- Locking does not affect [`RECONNECT`](reconnect.md).
- While a Direct room is locked, snapshots omit `invite_code`. The code itself stays valid after unlocking.

---
[Protocol index](../../protocol.md) · [Framing](../framing.md) · [Errors](../errors.md)
