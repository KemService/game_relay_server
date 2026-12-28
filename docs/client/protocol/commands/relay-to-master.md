# `RELAY_TO_MASTER` (`0x20`)

Send game bytes to the Master, for example player input.

| Property | Value |
| --- | --- |
| Opcode | `0x20` |
| Direction | Client → server |
| Who may send | Any admitted peer except the Master |
| Room mode | Direct and Matchmaking |
| Phase | After admission |
| Header `peer_id` | Ignored. Send `0`; the server writes your id |

## Request

The payload is opaque bytes of your own format. The server never parses or changes it. There is no `request_id`. The whole frame (3 header bytes plus payload) must not exceed `max_packet_size_bytes`.

## Examples

**Player 2 sends**

```text
frame      20 00 00 | "hi"
WebSocket  20 00 00 68 69
TCP        00 00 00 05 20 00 00 68 69
KCP        20 00 00 68 69
```

**The Master receives (`peer_id` is the sender)**

```text
frame      20 00 02 | "hi"
WebSocket  20 00 02 68 69
TCP        00 00 00 05 20 00 02 68 69
KCP        20 00 02 68 69
```

**Failure: the Master sends it**

```text
frame      06 00 01 | {"request_id":null,"action":"RELAY_TO_MASTER","success":false,"error_code":"TARGET_NOT_FOUND","error_message":"Target peer is unavailable.","data":null}
WebSocket  06 00 01 7b 22 72 65 71 … (155 bytes)
TCP        00 00 00 9b 06 00 01 7b 22 72 65 71 … (4 + 155 bytes)
KCP        06 00 01 7b 22 72 65 71 … (155 bytes)
```

## What happens next

The Master receives the same opcode and payload, with the header `peer_id` set to your id.

While there is no Master, or the Master is disconnected, messages are queued (default 128 per room) and delivered in order when a Master is available. A queued message is discarded if its sender disconnects or leaves first.

## Errors

| `error_code` | When |
| --- | --- |
| `TARGET_NOT_FOUND` | You are the Master |
| `SERVICE_UNAVAILABLE` | The queue for the missing Master is full |

Success is silent. A failure is a [`0x06` response](../framing.md#responses) with `request_id: null`. It can also fail with the [common errors](../errors.md#errors-any-command-can-return) `INVALID_FRAME`, `RATE_LIMITED` and `SERVICE_UNAVAILABLE`.

## Client notes

- The sender id cannot be forged: whatever you put in `peer_id` is overwritten.
- Delivery is not acknowledged. A receiver whose outbound queue is full (default 256 messages) is disconnected rather than slowing the room down.

---
[Protocol index](../../protocol.md) · [Framing](../framing.md) · [Errors](../errors.md)
