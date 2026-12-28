# `MASTER_ASSIGNED` (`0x12`)

A Matchmaking room that had no Master got one.

| Property | Value |
| --- | --- |
| Opcode | `0x12` |
| Direction | Server → client |
| Header `peer_id` | `0` |
| Sent when | The preferred player joins after others, or the wait for them ends (default 10 seconds after the first join) |
| Recipients | `preferred`: everyone except the new Master, who reads it from the snapshot. `fallback_timeout`: everyone |

## Fields

The payload is JSON `{ "data": { … } }`. There is no `request_id` and no reply is expected.

| Field in `data` | Type | Meaning |
| --- | --- | --- |
| `master_peer_id` | u16 | The Master |
| `reason` | string | `preferred`, `fallback_timeout`, `first_joined` or `creator` |

## Examples

**The preferred player joined**

```text
frame      12 00 00 | {"data":{"master_peer_id":2,"reason":"preferred"}}
WebSocket  12 00 00 7b 22 64 61 74 61 22 3a 7b 22 6d 61 73 74 65 72 5f 70 65 65 72 5f 69 64 22 3a 32 2c 22 72 65 61 73 6f 6e 22 3a 22 70 72 65 66 65 72 72 65 64 22 7d 7d
TCP        00 00 00 35 12 00 00 7b 22 64 61 74 61 22 3a 7b 22 6d 61 73 74 65 72 5f 70 65 65 72 5f 69 64 22 3a 32 2c 22 72 65 61 73 6f 6e 22 3a 22 70 72 65 66 65 72 72 65 64 22 7d 7d
KCP        12 00 00 7b 22 64 61 74 61 22 3a 7b 22 6d 61 73 74 65 72 5f 70 65 65 72 5f 69 64 22 3a 32 2c 22 72 65 61 73 6f 6e 22 3a 22 70 72 65 66 65 72 72 65 64 22 7d 7d
```

```json
{
  "data": {
    "master_peer_id": 2,
    "reason": "preferred"
  }
}
```

**The preferred player did not arrive in time**

```text
frame      12 00 00 | {"data":{"master_peer_id":1,"reason":"fallback_timeout"}}
WebSocket  12 00 00 7b 22 64 61 74 61 22 3a 7b 22 6d 61 73 74 65 72 5f 70 65 65 72 5f 69 64 22 3a 31 2c 22 72 65 61 73 6f 6e 22 3a 22 66 61 6c 6c 62 61 63 6b 5f 74 69 6d 65 6f 75 74 22 7d 7d
TCP        00 00 00 3c 12 00 00 7b 22 64 61 74 61 22 3a 7b 22 6d 61 73 74 65 72 5f 70 65 65 72 5f 69 64 22 3a 31 2c 22 72 65 61 73 6f 6e 22 3a 22 66 61 6c 6c 62 61 63 6b 5f 74 69 6d 65 6f 75 74 22 7d 7d
KCP        12 00 00 7b 22 64 61 74 61 22 3a 7b 22 6d 61 73 74 65 72 5f 70 65 65 72 5f 69 64 22 3a 31 2c 22 72 65 61 73 6f 6e 22 3a 22 66 61 6c 6c 62 61 63 6b 5f 74 69 6d 65 6f 75 74 22 7d 7d
```

## What the client should do

- Compare `master_peer_id` with your own id and switch Master logic on or off.
- `creator` and `first_joined` are defined, but the peer they refer to is the only one in the room and learns it from its snapshot, so you should not expect to receive them. Handle them like the others.

---
[Protocol index](../../protocol.md) · [Framing](../framing.md) · [Errors](../errors.md)
