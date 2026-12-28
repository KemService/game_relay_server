# `RELAY_TO_PEER` (`0x21`)

The Master sends game bytes to one player.

| Property | Value |
| --- | --- |
| Opcode | `0x21` |
| Direction | Client → server |
| Who may send | Current Master |
| Room mode | Direct and Matchmaking |
| Phase | After admission |
| Header `peer_id` | Target `peer_id`, non-zero |

## Request

The payload is opaque bytes of your own format. The server never parses or changes it. There is no `request_id`. The whole frame (3 header bytes plus payload) must not exceed `max_packet_size_bytes`.

## Examples

**Master sends to player 2**

```text
frame      21 00 02 | "hi"
WebSocket  21 00 02 68 69
TCP        00 00 00 05 21 00 02 68 69
KCP        21 00 02 68 69
```

**Player 2 receives (`peer_id` is the Master)**

```text
frame      21 00 01 | "hi"
WebSocket  21 00 01 68 69
TCP        00 00 00 05 21 00 01 68 69
KCP        21 00 01 68 69
```

**Failure: no such peer**

```text
frame      06 00 01 | {"request_id":null,"action":"RELAY_TO_PEER","success":false,"error_code":"TARGET_NOT_FOUND","error_message":"Target peer is unavailable.","data":null}
WebSocket  06 00 01 7b 22 72 65 71 … (153 bytes)
TCP        00 00 00 99 06 00 01 7b 22 72 65 71 … (4 + 153 bytes)
KCP        06 00 01 7b 22 72 65 71 … (153 bytes)
```

## What happens next

Only the target receives it, with the header `peer_id` set to the Master's id.

## Errors

| `error_code` | When |
| --- | --- |
| `NOT_MASTER` | You are not the Master. Five such errors (default) close the connection with `1008` |
| `TARGET_NOT_FOUND` | Target unknown, disconnected, or yourself |
| `INVALID_FRAME` | `peer_id` is `0` |

Success is silent. A failure is a [`0x06` response](../framing.md#responses) with `request_id: null`. It can also fail with the [common errors](../errors.md#errors-any-command-can-return) `INVALID_FRAME`, `RATE_LIMITED` and `SERVICE_UNAVAILABLE`.

## Client notes

- Delivery is not acknowledged. A receiver whose outbound queue is full (default 256 messages) is disconnected rather than slowing the room down.

---
[Protocol index](../../protocol.md) · [Framing](../framing.md) · [Errors](../errors.md)
