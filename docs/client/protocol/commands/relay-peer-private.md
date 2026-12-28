# `RELAY_PEER_PRIVATE` (`0x24`)

Send game bytes to one other player, without going through the Master.

| Property | Value |
| --- | --- |
| Opcode | `0x24` |
| Direction | Client → server |
| Who may send | Any admitted peer |
| Room mode | Direct and Matchmaking |
| Phase | After admission |
| Header `peer_id` | Target `peer_id`, non-zero |

## Request

The payload is opaque bytes of your own format. The server never parses or changes it. There is no `request_id`. The whole frame (3 header bytes plus payload) must not exceed `max_packet_size_bytes`.

## Examples

**Player 2 sends to player 3**

```text
frame      24 00 03 | "hi"
WebSocket  24 00 03 68 69
TCP        00 00 00 05 24 00 03 68 69
KCP        24 00 03 68 69
```

**Player 3 receives (`peer_id` is the sender)**

```text
frame      24 00 02 | "hi"
WebSocket  24 00 02 68 69
TCP        00 00 00 05 24 00 02 68 69
KCP        24 00 02 68 69
```

## What happens next

Only the target receives it, with the header `peer_id` set to your id. The Master does not see it.

## Errors

| `error_code` | When |
| --- | --- |
| `TARGET_NOT_FOUND` | Target unknown, disconnected, or yourself |
| `INVALID_FRAME` | `peer_id` is `0` |

Success is silent. A failure is a [`0x06` response](../framing.md#responses) with `request_id: null`. It can also fail with the [common errors](../errors.md#errors-any-command-can-return) `INVALID_FRAME`, `RATE_LIMITED` and `SERVICE_UNAVAILABLE`.

## Client notes

- Do not use it for anything the Master must validate.
- Delivery is not acknowledged. A receiver whose outbound queue is full (default 256 messages) is disconnected rather than slowing the room down.

---
[Protocol index](../../protocol.md) · [Framing](../framing.md) · [Errors](../errors.md)
