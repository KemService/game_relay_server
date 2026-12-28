# `MASTER_CHANGED` (`0x13`)

The Master role moved to another player.

| Property | Value |
| --- | --- |
| Opcode | `0x13` |
| Direction | Server → client |
| Header `peer_id` | `0` |
| Sent when | The Master closes with code `1000` or is removed, or does not reconnect within the grace period |
| Recipients | Every connected peer. If nobody was connected, the next joiner learns it from the snapshot |

## Fields

The payload is JSON `{ "data": { … } }`. There is no `request_id` and no reply is expected.

| Field in `data` | Type | Meaning |
| --- | --- | --- |
| `old_master_peer_id` | u16 | Previous Master |
| `master_peer_id` | u16 | New Master |
| `reason` | string | `master_left` |

## Examples

**The Master left**

```text
frame      13 00 00 | {"data":{"old_master_peer_id":1,"master_peer_id":2,"reason":"master_left"}}
WebSocket  13 00 00 7b 22 64 61 74 61 22 3a 7b 22 6f 6c 64 5f 6d 61 73 74 65 72 5f 70 65 65 72 5f 69 64 22 3a 31 2c 22 6d 61 73 74 65 72 5f 70 65 65 72 5f 69 64 22 3a 32 2c 22 72 65 61 73 6f 6e 22 3a 22 6d 61 73 74 65 72 5f 6c 65 66 74 22 7d 7d
TCP        00 00 00 4e 13 00 00 7b 22 64 61 74 61 22 3a 7b 22 6f 6c 64 5f 6d 61 73 74 65 72 5f 70 65 65 72 5f 69 64 22 3a 31 2c 22 6d 61 73 74 65 72 5f 70 65 65 72 5f 69 64 22 3a 32 2c 22 72 65 61 73 6f 6e 22 3a 22 6d 61 73 74 65 72 5f 6c 65 66 74 22 7d 7d
KCP        13 00 00 7b 22 64 61 74 61 22 3a 7b 22 6f 6c 64 5f 6d 61 73 74 65 72 5f 70 65 65 72 5f 69 64 22 3a 31 2c 22 6d 61 73 74 65 72 5f 70 65 65 72 5f 69 64 22 3a 32 2c 22 72 65 61 73 6f 6e 22 3a 22 6d 61 73 74 65 72 5f 6c 65 66 74 22 7d 7d
```

```json
{
  "data": {
    "old_master_peer_id": 1,
    "master_peer_id": 2,
    "reason": "master_left"
  }
}
```

## What the client should do

- Update your Master id.
- If you are the new Master, rebuild authoritative state from your own copy and resynchronise the others.
- A Master who only dropped keeps the role during the grace period, and no event is sent.
- A former Master who rejoins does not get the role back.

---
[Protocol index](../../protocol.md) · [Framing](../framing.md) · [Errors](../errors.md)
