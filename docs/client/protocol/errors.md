# Errors, close codes and limits

Names and messages are stable. Match on `error_code`, never on `error_message`.

## Error codes

| `error_code` | `error_message` | Typical cause |
| --- | --- | --- |
| `INVALID_FRAME` | Invalid relay frame. | Short frame, unknown opcode, bad relay target list, non-zero `peer_id` on a command, WebSocket text message |
| `INVALID_REQUEST` | Invalid request. | Bad JSON or field, or an authentication command after admission |
| `INVALID_TOKEN` | Invalid token. | Join or reconnect token not accepted |
| `TOKEN_EXPIRED` | Token expired. | Reserved. Expired tokens currently return `INVALID_TOKEN` |
| `ROOM_NOT_FOUND` | Room not found. | Invite code unknown or replaced |
| `ROOM_FULL` | Room is full. | No free seat |
| `MODE_NOT_ALLOWED` | Operation is unavailable in this room mode. | Command not valid for this room type |
| `NOT_MASTER` | Master role required. | Master-only command from another peer |
| `TARGET_NOT_FOUND` | Target peer is unavailable. | Target missing, disconnected, or yourself |
| `RATE_LIMITED` | Rate limit exceeded. | Too many frames |
| `PACKET_TOO_LARGE` | Relay frame exceeds the size limit. | Frame or resulting event too large |
| `SERVER_FULL` | Server is full. | HTTP room creation: no capacity |
| `INTERNAL_ERROR` | Internal error. | Unexpected failure |
| `NOT_AUTHENTICATED` | Authentication required. | First frame was not an authentication command |
| `UNSUPPORTED_VERSION` | A supported WebSocket subprotocol is required. | WebSocket handshake without `relay.v1` |
| `ROOM_LOCKED` | Room is locked. | Guest join to a locked room |
| `ROOM_NOT_READY` | Room is not ready. | Master not joined yet, or user data too large to change |
| `MATCH_ALREADY_STARTED` | Match already started. | Too late to join or rotate the invite code |
| `DIRECT_ROOMS_DISABLED` | Direct rooms are disabled. | HTTP room creation |
| `SERVICE_UNAVAILABLE` | Service is unavailable. | Server busy, paused or stopped, or the Master queue is full |

## Errors any command can return

| `error_code` | When | Connection |
| --- | --- | --- |
| `INVALID_REQUEST` | Payload is not valid per [framing](framing.md#json-commands) | Stays open |
| `INVALID_FRAME` | Malformed frame | Stays open |
| `RATE_LIMITED` | See [rate limit](#rate-limit) | Stays open until the limit of drops |
| `SERVICE_UNAVAILABLE` | The room cannot take the command right now. Retry | Stays open |

Before admission every error closes the connection: the server sends the response, then close code `1008` (`1009` for `PACKET_TOO_LARGE`).

## Examples

**Unknown opcode**

```text
frame      06 00 02 | {"request_id":null,"action":null,"success":false,"error_code":"INVALID_FRAME","error_message":"Invalid relay frame.","data":null}
WebSocket  06 00 02 7b 22 72 65 71 … (132 bytes)
TCP        00 00 00 84 06 00 02 7b 22 72 65 71 … (4 + 132 bytes)
KCP        06 00 02 7b 22 72 65 71 … (132 bytes)
```

**Payload is not JSON**

```text
frame      06 00 02 | {"request_id":null,"action":"CHAT_BROADCAST","success":false,"error_code":"INVALID_REQUEST","error_message":"Invalid request.","data":null}
WebSocket  06 00 02 7b 22 72 65 71 … (142 bytes)
TCP        00 00 00 8e 06 00 02 7b 22 72 65 71 … (4 + 142 bytes)
KCP        06 00 02 7b 22 72 65 71 … (142 bytes)
```

**Unknown field in `data`**

```text
frame      06 00 02 | {"request_id":4,"action":"CHAT_BROADCAST","success":false,"error_code":"INVALID_REQUEST","error_message":"Invalid request.","data":null}
WebSocket  06 00 02 7b 22 72 65 71 … (139 bytes)
TCP        00 00 00 8b 06 00 02 7b 22 72 65 71 … (4 + 139 bytes)
KCP        06 00 02 7b 22 72 65 71 … (139 bytes)
```

**Authentication command after admission**

```text
frame      06 00 02 | {"request_id":5,"action":"RECONNECT","success":false,"error_code":"INVALID_REQUEST","error_message":"Invalid request.","data":null}
WebSocket  06 00 02 7b 22 72 65 71 … (134 bytes)
TCP        00 00 00 86 06 00 02 7b 22 72 65 71 … (4 + 134 bytes)
KCP        06 00 02 7b 22 72 65 71 … (134 bytes)
```

## Oversized frames

- **First frame:** `PACKET_TOO_LARGE` response, then close `1009`. Over WebSocket the close frame may be lost and you see only a dropped socket.
- **After admission:** close `1009` with no response. Your seat stays reserved for reconnect.

## Close codes

WebSocket uses a close frame. TCP and KCP send a 2-byte big-endian message with the code.

| Code | Meaning | Can you reconnect? |
| --- | --- | --- |
| `1000` | Room closed, after `ROOM_CLOSED` | No |
| `1001` | Server is stopping or resetting | No |
| `1008` | Authentication failed or timed out, idle, too many `NOT_MASTER` violations or dropped frames | Yes, if you were admitted |
| `1009` | Frame too large | Yes, if you were admitted |
| `4000` | Kicked, after `KICKED` | No |

## Rate limit

After admission, each connection may send 120 frames per second (default), with a burst of 240. Pings count; transport keepalives do not.

- Excess frames are dropped.
- The first drop of a connection returns `RATE_LIMITED`; later drops are silent.
- After 50 dropped frames (default, counted over the whole connection) the server closes with `1008`.

```text
frame      06 00 01 | {"request_id":null,"action":"PING","success":false,"error_code":"RATE_LIMITED","error_message":"Rate limit exceeded.","data":null}
WebSocket  06 00 01 7b 22 72 65 71 … (133 bytes)
TCP        00 00 00 85 06 00 01 7b 22 72 65 71 … (4 + 133 bytes)
KCP        06 00 01 7b 22 72 65 71 … (133 bytes)
```

## `NOT_MASTER` violations

The 5th `NOT_MASTER` response (default) on one connection is followed by close `1008`. Your seat stays reserved. Drive your Master-only UI from `master_peer_id` so this cannot happen.

---
[Protocol index](../protocol.md) · [Integration guide](../integration.md)
