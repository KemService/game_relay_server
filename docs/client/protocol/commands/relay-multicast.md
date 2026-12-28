# `RELAY_MULTICAST` (`0x23`)

The Master sends game bytes to a chosen set of players.

| Property | Value |
| --- | --- |
| Opcode | `0x23` |
| Direction | Client → server |
| Who may send | Current Master |
| Room mode | Direct and Matchmaking |
| Phase | After admission |
| Header `peer_id` | Ignored. Send `0` |

## Request

The payload starts with a target list:

```text
count:u8 | peer_id:u16 big-endian × count | game bytes
```

Each `peer_id` must be non-zero. The payload is opaque bytes of your own format. The server never parses or changes it. There is no `request_id`. The whole frame (3 header bytes plus payload) must not exceed `max_packet_size_bytes`.

## Examples

**Master sends "hi" to players 2 and 3 (`02` = count, `00 02`, `00 03`, then `68 69`)**

```text
frame      23 00 00 | 02 00 02 00 03 68 69
WebSocket  23 00 00 02 00 02 00 03 68 69
TCP        00 00 00 0a 23 00 00 02 00 02 00 03 68 69
KCP        23 00 00 02 00 02 00 03 68 69
```

**Players 2 and 3 receive (the target list is removed)**

```text
frame      23 00 01 | "hi"
WebSocket  23 00 01 68 69
TCP        00 00 00 05 23 00 01 68 69
KCP        23 00 01 68 69
```

## What happens next

Each listed peer receives the game bytes only, with opcode `0x23` and the header `peer_id` set to the Master's id. Unknown, disconnected and own ids are skipped without an error. A repeated id is delivered once. `count = 0` sends to nobody.

## Errors

| `error_code` | When |
| --- | --- |
| `NOT_MASTER` | You are not the Master. Five such errors (default) close the connection with `1008` |
| `INVALID_FRAME` | Missing count, list shorter than `count`, or a `peer_id` of `0` |

Success is silent. A failure is a [`0x06` response](../framing.md#responses) with `request_id: null`. It can also fail with the [common errors](../errors.md#errors-any-command-can-return) `INVALID_FRAME`, `RATE_LIMITED` and `SERVICE_UNAVAILABLE`.

## Client notes

- At most 255 targets per frame.
- Delivery is not acknowledged. A receiver whose outbound queue is full (default 256 messages) is disconnected rather than slowing the room down.

---
[Protocol index](../../protocol.md) · [Framing](../framing.md) · [Errors](../errors.md)
