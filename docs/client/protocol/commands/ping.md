# `PING` (`0x30`)

Measure round-trip time.

| Property | Value |
| --- | --- |
| Opcode | `0x30` |
| Direction | Client → server |
| Who may send | Any admitted peer |
| Room mode | Direct and Matchmaking |
| Phase | After admission |
| Header `peer_id` | `0` (required) by convention |

## Request

The payload is exactly 8 bytes: a `u64` nonce, big-endian. It is not JSON.

## Examples

**Client sends (nonce 42)**

```text
frame      30 00 00 | 00 00 00 00 00 00 00 2a
WebSocket  30 00 00 00 00 00 00 00 00 00 2a
TCP        00 00 00 0b 30 00 00 00 00 00 00 00 00 00 2a
KCP        30 00 00 00 00 00 00 00 00 00 2a
```

**Server answers with `PONG` (`0x31`)**

```text
frame      31 00 00 | 00 00 00 00 00 00 00 2a
WebSocket  31 00 00 00 00 00 00 00 00 00 2a
TCP        00 00 00 0b 31 00 00 00 00 00 00 00 00 00 2a
KCP        31 00 00 00 00 00 00 00 00 00 2a
```

**Failure: sent before authentication**

```text
frame      06 00 00 | {"request_id":null,"action":"PING","success":false,"error_code":"NOT_AUTHENTICATED","error_message":"Authentication required.","data":null}
WebSocket  06 00 00 7b 22 72 65 71 … (142 bytes)
TCP        00 00 00 8e 06 00 00 7b 22 72 65 71 … (4 + 142 bytes)
KCP        06 00 00 7b 22 72 65 71 … (142 bytes)
```

## What happens next

The server replies with opcode `0x31`, `peer_id` 0 and the same 8 bytes.

## Errors

| `error_code` | When |
| --- | --- |
| `INVALID_FRAME` | The payload is not 8 bytes |
| `NOT_AUTHENTICATED` | Sent as the first frame; the connection is then closed with `1008` |

It can also fail with `RATE_LIMITED`.

## Client notes

- Use a timestamp or counter as nonce to match replies.
- Pings count toward the [rate limit](../errors.md#rate-limit). One every few seconds is enough.
- This is separate from the transport keepalive, which you must also answer.

---
[Protocol index](../../protocol.md) · [Framing](../framing.md) · [Errors](../errors.md)
