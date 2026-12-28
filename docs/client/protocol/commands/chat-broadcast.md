# `CHAT_BROADCAST` (`0x25`)

Send a text message to the other players.

| Property | Value |
| --- | --- |
| Opcode | `0x25` |
| Direction | Client → server |
| Who may send | Any admitted peer |
| Room mode | Direct and Matchmaking |
| Phase | After admission |
| Header `peer_id` | `0` (required) |

## Request

JSON command: `{ "request_id": <u32>, "data": { … } }`. See [framing](../framing.md#json-commands).

| Field in `data` | Type | Required | Limit |
| --- | --- | --- | --- |
| `message` | string | yes | 0 to 2048 bytes |

```json
{
  "request_id": 2,
  "data": {
    "message": "gg"
  }
}
```

## Examples

**Player 2 sends**

```text
frame      25 00 00 | {"request_id":2,"data":{"message":"gg"}}
WebSocket  25 00 00 7b 22 72 65 71 75 65 73 74 5f 69 64 22 3a 32 2c 22 64 61 74 61 22 3a 7b 22 6d 65 73 73 61 67 65 22 3a 22 67 67 22 7d 7d
TCP        00 00 00 2b 25 00 00 7b 22 72 65 71 75 65 73 74 5f 69 64 22 3a 32 2c 22 64 61 74 61 22 3a 7b 22 6d 65 73 73 61 67 65 22 3a 22 67 67 22 7d 7d
KCP        25 00 00 7b 22 72 65 71 75 65 73 74 5f 69 64 22 3a 32 2c 22 64 61 74 61 22 3a 7b 22 6d 65 73 73 61 67 65 22 3a 22 67 67 22 7d 7d
```

**Server answers the sender**

```text
frame      06 00 02 | {"request_id":2,"action":"CHAT_BROADCAST","success":true,"error_code":null,"error_message":null,"data":null}
WebSocket  06 00 02 7b 22 72 65 71 … (111 bytes)
TCP        00 00 00 6f 06 00 02 7b 22 72 65 71 … (4 + 111 bytes)
KCP        06 00 02 7b 22 72 65 71 … (111 bytes)
```

**Every other player receives**

```text
frame      27 00 00 | {"data":{"sender_peer_id":2,"scope":"room","message":"gg"}}
WebSocket  27 00 00 7b 22 64 61 74 61 22 3a 7b 22 73 65 6e 64 65 72 5f 70 65 65 72 5f 69 64 22 3a 32 2c 22 73 63 6f 70 65 22 3a 22 72 6f 6f 6d 22 2c 22 6d 65 73 73 61 67 65 22 3a 22 67 67 22 7d 7d
TCP        00 00 00 3e 27 00 00 7b 22 64 61 74 61 22 3a 7b 22 73 65 6e 64 65 72 5f 70 65 65 72 5f 69 64 22 3a 32 2c 22 73 63 6f 70 65 22 3a 22 72 6f 6f 6d 22 2c 22 6d 65 73 73 61 67 65 22 3a 22 67 67 22 7d 7d
KCP        27 00 00 7b 22 64 61 74 61 22 3a 7b 22 73 65 6e 64 65 72 5f 70 65 65 72 5f 69 64 22 3a 32 2c 22 73 63 6f 70 65 22 3a 22 72 6f 6f 6d 22 2c 22 6d 65 73 73 61 67 65 22 3a 22 67 67 22 7d 7d
```

## What happens next

Every other connected peer receives [`CHAT_MESSAGE`](../events/chat-message.md) with `scope: "room"`. You receive only the response, so show your own message when it succeeds.

## Errors

| `error_code` | When |
| --- | --- |
| `PACKET_TOO_LARGE` | The resulting event does not fit in one frame |

Every JSON command can also fail with the [common errors](../errors.md#errors-any-command-can-return): `INVALID_REQUEST`, `INVALID_FRAME`, `RATE_LIMITED`, `SERVICE_UNAVAILABLE`.

## Client notes

- The limit counts UTF-8 bytes, not characters.
- The server does not filter text. Sanitise it before you display it.

---
[Protocol index](../../protocol.md) · [Framing](../framing.md) · [Errors](../errors.md)
