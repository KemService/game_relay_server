# `CHAT_MESSAGE` (`0x27`)

Text from another player.

| Property | Value |
| --- | --- |
| Opcode | `0x27` |
| Direction | Server → client |
| Header `peer_id` | `0` |
| Sent when | [`CHAT_BROADCAST`](../commands/chat-broadcast.md) or [`CHAT_PRIVATE`](../commands/chat-private.md) |
| Recipients | `room`: every other connected peer. `private`: the target |

## Fields

The payload is JSON `{ "data": { … } }`. There is no `request_id` and no reply is expected.

| Field in `data` | Type | Meaning |
| --- | --- | --- |
| `sender_peer_id` | u16 | Author |
| `scope` | string | `room` or `private` |
| `message` | string | Up to 2048 bytes |

## Examples

**Room chat**

```text
frame      27 00 00 | {"data":{"sender_peer_id":2,"scope":"room","message":"gg"}}
WebSocket  27 00 00 7b 22 64 61 74 61 22 3a 7b 22 73 65 6e 64 65 72 5f 70 65 65 72 5f 69 64 22 3a 32 2c 22 73 63 6f 70 65 22 3a 22 72 6f 6f 6d 22 2c 22 6d 65 73 73 61 67 65 22 3a 22 67 67 22 7d 7d
TCP        00 00 00 3e 27 00 00 7b 22 64 61 74 61 22 3a 7b 22 73 65 6e 64 65 72 5f 70 65 65 72 5f 69 64 22 3a 32 2c 22 73 63 6f 70 65 22 3a 22 72 6f 6f 6d 22 2c 22 6d 65 73 73 61 67 65 22 3a 22 67 67 22 7d 7d
KCP        27 00 00 7b 22 64 61 74 61 22 3a 7b 22 73 65 6e 64 65 72 5f 70 65 65 72 5f 69 64 22 3a 32 2c 22 73 63 6f 70 65 22 3a 22 72 6f 6f 6d 22 2c 22 6d 65 73 73 61 67 65 22 3a 22 67 67 22 7d 7d
```

```json
{
  "data": {
    "sender_peer_id": 2,
    "scope": "room",
    "message": "gg"
  }
}
```

**Private message**

```text
frame      27 00 00 | {"data":{"sender_peer_id":1,"scope":"private","message":"hi"}}
WebSocket  27 00 00 7b 22 64 61 74 61 22 3a 7b 22 73 65 6e 64 65 72 5f 70 65 65 72 5f 69 64 22 3a 31 2c 22 73 63 6f 70 65 22 3a 22 70 72 69 76 61 74 65 22 2c 22 6d 65 73 73 61 67 65 22 3a 22 68 69 22 7d 7d
TCP        00 00 00 41 27 00 00 7b 22 64 61 74 61 22 3a 7b 22 73 65 6e 64 65 72 5f 70 65 65 72 5f 69 64 22 3a 31 2c 22 73 63 6f 70 65 22 3a 22 70 72 69 76 61 74 65 22 2c 22 6d 65 73 73 61 67 65 22 3a 22 68 69 22 7d 7d
KCP        27 00 00 7b 22 64 61 74 61 22 3a 7b 22 73 65 6e 64 65 72 5f 70 65 65 72 5f 69 64 22 3a 31 2c 22 73 63 6f 70 65 22 3a 22 70 72 69 76 61 74 65 22 2c 22 6d 65 73 73 61 67 65 22 3a 22 68 69 22 7d 7d
```

## What the client should do

- Display it as untrusted text.
- You never receive your own message.

---
[Protocol index](../../protocol.md) · [Framing](../framing.md) · [Errors](../errors.md)
