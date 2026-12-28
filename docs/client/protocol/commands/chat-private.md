# `CHAT_PRIVATE` (`0x26`)

Send a text message to one player.

| Property | Value |
| --- | --- |
| Opcode | `0x26` |
| Direction | Client → server |
| Who may send | Any admitted peer |
| Room mode | Direct and Matchmaking |
| Phase | After admission |
| Header `peer_id` | `0` (required) |

## Request

JSON command: `{ "request_id": <u32>, "data": { … } }`. See [framing](../framing.md#json-commands).

| Field in `data` | Type | Required | Limit |
| --- | --- | --- | --- |
| `target_peer_id` | u16 | yes | 1 to 65535 |
| `message` | string | yes | 0 to 2048 bytes |

```json
{
  "request_id": 2,
  "data": {
    "target_peer_id": 2,
    "message": "hi"
  }
}
```

## Examples

**Player 1 sends**

```text
frame      26 00 00 | {"request_id":2,"data":{"target_peer_id":2,"message":"hi"}}
WebSocket  26 00 00 7b 22 72 65 71 75 65 73 74 5f 69 64 22 3a 32 2c 22 64 61 74 61 22 3a 7b 22 74 61 72 67 65 74 5f 70 65 65 72 5f 69 64 22 3a 32 2c 22 6d 65 73 73 61 67 65 22 3a 22 68 69 22 7d 7d
TCP        00 00 00 3e 26 00 00 7b 22 72 65 71 75 65 73 74 5f 69 64 22 3a 32 2c 22 64 61 74 61 22 3a 7b 22 74 61 72 67 65 74 5f 70 65 65 72 5f 69 64 22 3a 32 2c 22 6d 65 73 73 61 67 65 22 3a 22 68 69 22 7d 7d
KCP        26 00 00 7b 22 72 65 71 75 65 73 74 5f 69 64 22 3a 32 2c 22 64 61 74 61 22 3a 7b 22 74 61 72 67 65 74 5f 70 65 65 72 5f 69 64 22 3a 32 2c 22 6d 65 73 73 61 67 65 22 3a 22 68 69 22 7d 7d
```

**Server answers the sender**

```text
frame      06 00 01 | {"request_id":2,"action":"CHAT_PRIVATE","success":true,"error_code":null,"error_message":null,"data":null}
WebSocket  06 00 01 7b 22 72 65 71 … (109 bytes)
TCP        00 00 00 6d 06 00 01 7b 22 72 65 71 … (4 + 109 bytes)
KCP        06 00 01 7b 22 72 65 71 … (109 bytes)
```

**Player 2 receives**

```text
frame      27 00 00 | {"data":{"sender_peer_id":1,"scope":"private","message":"hi"}}
WebSocket  27 00 00 7b 22 64 61 74 61 22 3a 7b 22 73 65 6e 64 65 72 5f 70 65 65 72 5f 69 64 22 3a 31 2c 22 73 63 6f 70 65 22 3a 22 70 72 69 76 61 74 65 22 2c 22 6d 65 73 73 61 67 65 22 3a 22 68 69 22 7d 7d
TCP        00 00 00 41 27 00 00 7b 22 64 61 74 61 22 3a 7b 22 73 65 6e 64 65 72 5f 70 65 65 72 5f 69 64 22 3a 31 2c 22 73 63 6f 70 65 22 3a 22 70 72 69 76 61 74 65 22 2c 22 6d 65 73 73 61 67 65 22 3a 22 68 69 22 7d 7d
KCP        27 00 00 7b 22 64 61 74 61 22 3a 7b 22 73 65 6e 64 65 72 5f 70 65 65 72 5f 69 64 22 3a 31 2c 22 73 63 6f 70 65 22 3a 22 70 72 69 76 61 74 65 22 2c 22 6d 65 73 73 61 67 65 22 3a 22 68 69 22 7d 7d
```

**Failure: no such peer**

```text
frame      06 00 01 | {"request_id":3,"action":"CHAT_PRIVATE","success":false,"error_code":"TARGET_NOT_FOUND","error_message":"Target peer is unavailable.","data":null}
WebSocket  06 00 01 7b 22 72 65 71 … (149 bytes)
TCP        00 00 00 95 06 00 01 7b 22 72 65 71 … (4 + 149 bytes)
KCP        06 00 01 7b 22 72 65 71 … (149 bytes)
```

## What happens next

Only the target receives [`CHAT_MESSAGE`](../events/chat-message.md) with `scope: "private"`.

## Errors

| `error_code` | When |
| --- | --- |
| `TARGET_NOT_FOUND` | Target unknown, disconnected, or yourself |
| `PACKET_TOO_LARGE` | The resulting event does not fit in one frame |

Every JSON command can also fail with the [common errors](../errors.md#errors-any-command-can-return): `INVALID_REQUEST`, `INVALID_FRAME`, `RATE_LIMITED`, `SERVICE_UNAVAILABLE`.

## Client notes

- The target goes in `data.target_peer_id`; the header `peer_id` stays `0`.

---
[Protocol index](../../protocol.md) · [Framing](../framing.md) · [Errors](../errors.md)
