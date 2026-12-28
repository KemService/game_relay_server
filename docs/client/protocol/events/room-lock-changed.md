# `ROOM_LOCK_CHANGED` (`0x1A`)

The room was locked or unlocked.

| Property | Value |
| --- | --- |
| Opcode | `0x1A` |
| Direction | Server → client |
| Header `peer_id` | `0` |
| Sent when | [`LOCK_ROOM`](../commands/lock-room.md) or [`UNLOCK_ROOM`](../commands/unlock-room.md) changes the state |
| Recipients | Every connected peer, including the Master |

## Fields

The payload is JSON `{ "data": { … } }`. There is no `request_id` and no reply is expected.

| Field in `data` | Type | Meaning |
| --- | --- | --- |
| `locked` | boolean | New state |
| `master_peer_id` | u16 | Who changed it |

## Examples

**Locked**

```text
frame      1a 00 00 | {"data":{"locked":true,"master_peer_id":1}}
WebSocket  1a 00 00 7b 22 64 61 74 61 22 3a 7b 22 6c 6f 63 6b 65 64 22 3a 74 72 75 65 2c 22 6d 61 73 74 65 72 5f 70 65 65 72 5f 69 64 22 3a 31 7d 7d
TCP        00 00 00 2e 1a 00 00 7b 22 64 61 74 61 22 3a 7b 22 6c 6f 63 6b 65 64 22 3a 74 72 75 65 2c 22 6d 61 73 74 65 72 5f 70 65 65 72 5f 69 64 22 3a 31 7d 7d
KCP        1a 00 00 7b 22 64 61 74 61 22 3a 7b 22 6c 6f 63 6b 65 64 22 3a 74 72 75 65 2c 22 6d 61 73 74 65 72 5f 70 65 65 72 5f 69 64 22 3a 31 7d 7d
```

```json
{
  "data": {
    "locked": true,
    "master_peer_id": 1
  }
}
```

**Unlocked**

```text
frame      1a 00 00 | {"data":{"locked":false,"master_peer_id":1}}
WebSocket  1a 00 00 7b 22 64 61 74 61 22 3a 7b 22 6c 6f 63 6b 65 64 22 3a 66 61 6c 73 65 2c 22 6d 61 73 74 65 72 5f 70 65 65 72 5f 69 64 22 3a 31 7d 7d
TCP        00 00 00 2f 1a 00 00 7b 22 64 61 74 61 22 3a 7b 22 6c 6f 63 6b 65 64 22 3a 66 61 6c 73 65 2c 22 6d 61 73 74 65 72 5f 70 65 65 72 5f 69 64 22 3a 31 7d 7d
KCP        1a 00 00 7b 22 64 61 74 61 22 3a 7b 22 6c 6f 63 6b 65 64 22 3a 66 61 6c 73 65 2c 22 6d 61 73 74 65 72 5f 70 65 65 72 5f 69 64 22 3a 31 7d 7d
```

## What the client should do

- Update the lock indicator.

---
[Protocol index](../../protocol.md) · [Framing](../framing.md) · [Errors](../errors.md)
