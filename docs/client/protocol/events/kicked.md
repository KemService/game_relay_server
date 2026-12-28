# `KICKED` (`0x17`)

You were removed by the Master.

| Property | Value |
| --- | --- |
| Opcode | `0x17` |
| Direction | Server → client |
| Header `peer_id` | `0` |
| Sent when | The Master sends [`KICK_PEER`](../commands/kick-peer.md) for you |
| Recipients | Only the kicked player |

## Fields

The payload is JSON `{ "data": { … } }`. There is no `request_id` and no reply is expected.

| Field in `data` | Type | Meaning |
| --- | --- | --- |
| `master_peer_id` | u16 | Who kicked you |
| `reason` | string | Text from the Master; empty if none |

## Examples

**Kicked**

```text
frame      17 00 00 | {"data":{"master_peer_id":1,"reason":"afk"}}
WebSocket  17 00 00 7b 22 64 61 74 61 22 3a 7b 22 6d 61 73 74 65 72 5f 70 65 65 72 5f 69 64 22 3a 31 2c 22 72 65 61 73 6f 6e 22 3a 22 61 66 6b 22 7d 7d
TCP        00 00 00 2f 17 00 00 7b 22 64 61 74 61 22 3a 7b 22 6d 61 73 74 65 72 5f 70 65 65 72 5f 69 64 22 3a 31 2c 22 72 65 61 73 6f 6e 22 3a 22 61 66 6b 22 7d 7d
KCP        17 00 00 7b 22 64 61 74 61 22 3a 7b 22 6d 61 73 74 65 72 5f 70 65 65 72 5f 69 64 22 3a 31 2c 22 72 65 61 73 6f 6e 22 3a 22 61 66 6b 22 7d 7d
```

```json
{
  "data": {
    "master_peer_id": 1,
    "reason": "afk"
  }
}
```

## What the client should do

- Show a message. The connection is closed with code `4000` right after.
- Do not reconnect; your token is revoked.
- Sanitise `reason` before you display it.

---
[Protocol index](../../protocol.md) · [Framing](../framing.md) · [Errors](../errors.md)
