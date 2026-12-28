# `CLOSE_ROOM` (`0x14`)

End the room for everyone.

| Property | Value |
| --- | --- |
| Opcode | `0x14` |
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
frame      14 00 00 | {"request_id":7,"data":{}}
WebSocket  14 00 00 7b 22 72 65 71 75 65 73 74 5f 69 64 22 3a 37 2c 22 64 61 74 61 22 3a 7b 7d 7d
TCP        00 00 00 1d 14 00 00 7b 22 72 65 71 75 65 73 74 5f 69 64 22 3a 37 2c 22 64 61 74 61 22 3a 7b 7d 7d
KCP        14 00 00 7b 22 72 65 71 75 65 73 74 5f 69 64 22 3a 37 2c 22 64 61 74 61 22 3a 7b 7d 7d
```

**Server answers**

```text
frame      06 00 02 | {"request_id":7,"action":"CLOSE_ROOM","success":true,"error_code":null,"error_message":null,"data":null}
WebSocket  06 00 02 7b 22 72 65 71 … (107 bytes)
TCP        00 00 00 6b 06 00 02 7b 22 72 65 71 … (4 + 107 bytes)
KCP        06 00 02 7b 22 72 65 71 … (107 bytes)
```

**Then everyone receives**

```text
frame      15 00 00 | {"data":{"reason":"master_closed"}}
WebSocket  15 00 00 7b 22 64 61 74 61 22 3a 7b 22 72 65 61 73 6f 6e 22 3a 22 6d 61 73 74 65 72 5f 63 6c 6f 73 65 64 22 7d 7d
TCP        00 00 00 26 15 00 00 7b 22 64 61 74 61 22 3a 7b 22 72 65 61 73 6f 6e 22 3a 22 6d 61 73 74 65 72 5f 63 6c 6f 73 65 64 22 7d 7d
KCP        15 00 00 7b 22 64 61 74 61 22 3a 7b 22 72 65 61 73 6f 6e 22 3a 22 6d 61 73 74 65 72 5f 63 6c 6f 73 65 64 22 7d 7d
```

## What happens next

1. You receive the success response.
2. Every connected peer, you included, receives [`ROOM_CLOSED`](../events/room-closed.md) with `reason: "master_closed"`.
3. The server closes each connection with code `1000`.

For a Matchmaking room, the Relay then reports the end of the match, with any `user_data` the Master changed.

## Errors

| `error_code` | When |
| --- | --- |
| `NOT_MASTER` | You are not the Master |

Every JSON command can also fail with the [common errors](../errors.md#errors-any-command-can-return): `INVALID_REQUEST`, `INVALID_FRAME`, `RATE_LIMITED`, `SERVICE_UNAVAILABLE`.

## Client notes

- Send final [`UPDATE_USER_DATA`](update-user-data.md) values before closing.
- Reconnect tokens of this room stop working.

---
[Protocol index](../../protocol.md) · [Framing](../framing.md) · [Errors](../errors.md)
