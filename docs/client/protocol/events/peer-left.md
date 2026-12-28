# `PEER_LEFT` (`0x11`)

A player disconnected, left or was kicked.

| Property | Value |
| --- | --- |
| Opcode | `0x11` |
| Direction | Server → client |
| Header `peer_id` | `0` |
| Sent when | See `reason` |
| Recipients | Every connected peer |

## Fields

The payload is JSON `{ "data": { … } }`. There is no `request_id` and no reply is expected.

| Field in `data` | Type | Meaning |
| --- | --- | --- |
| `peer_id` | u16 | Who |
| `reason` | string | `disconnected`, `left` or `kicked` |

## Examples

**Connection dropped: the seat is kept**

```text
frame      11 00 00 | {"data":{"peer_id":2,"reason":"disconnected"}}
WebSocket  11 00 00 7b 22 64 61 74 61 22 3a 7b 22 70 65 65 72 5f 69 64 22 3a 32 2c 22 72 65 61 73 6f 6e 22 3a 22 64 69 73 63 6f 6e 6e 65 63 74 65 64 22 7d 7d
TCP        00 00 00 31 11 00 00 7b 22 64 61 74 61 22 3a 7b 22 70 65 65 72 5f 69 64 22 3a 32 2c 22 72 65 61 73 6f 6e 22 3a 22 64 69 73 63 6f 6e 6e 65 63 74 65 64 22 7d 7d
KCP        11 00 00 7b 22 64 61 74 61 22 3a 7b 22 70 65 65 72 5f 69 64 22 3a 32 2c 22 72 65 61 73 6f 6e 22 3a 22 64 69 73 63 6f 6e 6e 65 63 74 65 64 22 7d 7d
```

```json
{
  "data": {
    "peer_id": 2,
    "reason": "disconnected"
  }
}
```

**Lobby grace period ended: the seat is freed**

```text
frame      11 00 00 | {"data":{"peer_id":2,"reason":"left"}}
WebSocket  11 00 00 7b 22 64 61 74 61 22 3a 7b 22 70 65 65 72 5f 69 64 22 3a 32 2c 22 72 65 61 73 6f 6e 22 3a 22 6c 65 66 74 22 7d 7d
TCP        00 00 00 29 11 00 00 7b 22 64 61 74 61 22 3a 7b 22 70 65 65 72 5f 69 64 22 3a 32 2c 22 72 65 61 73 6f 6e 22 3a 22 6c 65 66 74 22 7d 7d
KCP        11 00 00 7b 22 64 61 74 61 22 3a 7b 22 70 65 65 72 5f 69 64 22 3a 32 2c 22 72 65 61 73 6f 6e 22 3a 22 6c 65 66 74 22 7d 7d
```

**Kicked**

```text
frame      11 00 00 | {"data":{"peer_id":3,"reason":"kicked"}}
WebSocket  11 00 00 7b 22 64 61 74 61 22 3a 7b 22 70 65 65 72 5f 69 64 22 3a 33 2c 22 72 65 61 73 6f 6e 22 3a 22 6b 69 63 6b 65 64 22 7d 7d
TCP        00 00 00 2b 11 00 00 7b 22 64 61 74 61 22 3a 7b 22 70 65 65 72 5f 69 64 22 3a 33 2c 22 72 65 61 73 6f 6e 22 3a 22 6b 69 63 6b 65 64 22 7d 7d
KCP        11 00 00 7b 22 64 61 74 61 22 3a 7b 22 70 65 65 72 5f 69 64 22 3a 33 2c 22 72 65 61 73 6f 6e 22 3a 22 6b 69 63 6b 65 64 22 7d 7d
```

## What the client should do

- `disconnected`: mark the player offline but keep the entry. They may send [`RECONNECT`](../commands/reconnect.md). During a match this is also what you get when a player closes with code `1000` or outstays the grace period.
- `left` or `kicked`: remove the entry. That `peer_id` is never used again in this room.
- In the lobby, a player who closes with code `1000` produces `left` directly, without `disconnected`. `left` is never sent during a match.
- When the Master leaves, [`MASTER_CHANGED`](master-changed.md) arrives before this event.

---
[Protocol index](../../protocol.md) · [Framing](../framing.md) · [Errors](../errors.md)
