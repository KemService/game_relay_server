# `ROOM_CLOSED` (`0x15`)

The room is gone.

| Property | Value |
| --- | --- |
| Opcode | `0x15` |
| Direction | Server → client |
| Header `peer_id` | `0` |
| Sent when | See the reasons below |
| Recipients | Every connected peer |

## Fields

The payload is JSON `{ "data": { … } }`. There is no `request_id` and no reply is expected.

| Field in `data` | Type | Meaning |
| --- | --- | --- |
| `reason` | string | Why |

## Examples

**The Master closed the room**

```text
frame      15 00 00 | {"data":{"reason":"master_closed"}}
WebSocket  15 00 00 7b 22 64 61 74 61 22 3a 7b 22 72 65 61 73 6f 6e 22 3a 22 6d 61 73 74 65 72 5f 63 6c 6f 73 65 64 22 7d 7d
TCP        00 00 00 26 15 00 00 7b 22 64 61 74 61 22 3a 7b 22 72 65 61 73 6f 6e 22 3a 22 6d 61 73 74 65 72 5f 63 6c 6f 73 65 64 22 7d 7d
KCP        15 00 00 7b 22 64 61 74 61 22 3a 7b 22 72 65 61 73 6f 6e 22 3a 22 6d 61 73 74 65 72 5f 63 6c 6f 73 65 64 22 7d 7d
```

```json
{
  "data": {
    "reason": "master_closed"
  }
}
```

**A Matchmaking player left before the start**

```text
frame      15 00 00 | {"data":{"reason":"start_timeout"}}
WebSocket  15 00 00 7b 22 64 61 74 61 22 3a 7b 22 72 65 61 73 6f 6e 22 3a 22 73 74 61 72 74 5f 74 69 6d 65 6f 75 74 22 7d 7d
TCP        00 00 00 26 15 00 00 7b 22 64 61 74 61 22 3a 7b 22 72 65 61 73 6f 6e 22 3a 22 73 74 61 72 74 5f 74 69 6d 65 6f 75 74 22 7d 7d
KCP        15 00 00 7b 22 64 61 74 61 22 3a 7b 22 72 65 61 73 6f 6e 22 3a 22 73 74 61 72 74 5f 74 69 6d 65 6f 75 74 22 7d 7d
```

## What the client should do

- Leave the room screen. The server closes the connection with code `1000` right after.
- Discard `reconnect_token`; do not reconnect.
- Reasons:

  | `reason` | Meaning |
  | --- | --- |
  | `master_closed` | The Master sent `CLOSE_ROOM` |
  | `master_left` | Defined, but rooms currently move the Master role instead of closing |
  | `empty_timeout` | No connected or reserved peers (default 15 seconds) |
  | `max_duration` | The match reached the duration limit (default 2 hours) |
  | `server_shutdown` | The server is stopping. You may only see close code `1001` |
  | `join_timeout` | The Direct Master did not join in time, or a Matchmaking room did not fill before its tokens expired |
  | `start_timeout` | The Direct match was not started in time, the Matchmaking lobby did not fill, or a player left it |

---
[Protocol index](../../protocol.md) · [Framing](../framing.md) · [Errors](../errors.md)
