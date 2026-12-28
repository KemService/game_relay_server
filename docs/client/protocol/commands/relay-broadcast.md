# `RELAY_BROADCAST` (`0x22`)

The Master sends game bytes to every other connected player.

| Property | Value |
| --- | --- |
| Opcode | `0x22` |
| Direction | Client → server |
| Who may send | Current Master |
| Room mode | Direct and Matchmaking |
| Phase | After admission |
| Header `peer_id` | Ignored. Send `0` |

## Request

The payload is opaque bytes of your own format. The server never parses or changes it. There is no `request_id`. The whole frame (3 header bytes plus payload) must not exceed `max_packet_size_bytes`.

## Examples

**Master sends**

```text
frame      22 00 00 | "hi"
WebSocket  22 00 00 68 69
TCP        00 00 00 05 22 00 00 68 69
KCP        22 00 00 68 69
```

**Each other player receives**

```text
frame      22 00 01 | "hi"
WebSocket  22 00 01 68 69
TCP        00 00 00 05 22 00 01 68 69
KCP        22 00 01 68 69
```

**Failure: sent by a non-Master**

```text
frame      06 00 02 | {"request_id":null,"action":"RELAY_BROADCAST","success":false,"error_code":"NOT_MASTER","error_message":"Master role required.","data":null}
WebSocket  06 00 02 7b 22 72 65 71 … (143 bytes)
TCP        00 00 00 8f 06 00 02 7b 22 72 65 71 … (4 + 143 bytes)
KCP        06 00 02 7b 22 72 65 71 … (143 bytes)
```

## What happens next

Every connected peer except you receives it, with the header `peer_id` set to the Master's id. Disconnected players miss it.

## Errors

| `error_code` | When |
| --- | --- |
| `NOT_MASTER` | You are not the Master. Five such errors (default) close the connection with `1008` |

Success is silent. A failure is a [`0x06` response](../framing.md#responses) with `request_id: null`. It can also fail with the [common errors](../errors.md#errors-any-command-can-return) `INVALID_FRAME`, `RATE_LIMITED` and `SERVICE_UNAVAILABLE`.

## Client notes

- Delivery is not acknowledged. A receiver whose outbound queue is full (default 256 messages) is disconnected rather than slowing the room down.

---
[Protocol index](../../protocol.md) · [Framing](../framing.md) · [Errors](../errors.md)
