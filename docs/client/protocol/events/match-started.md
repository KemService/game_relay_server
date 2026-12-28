# `MATCH_STARTED` (`0x1E`)

The match began.

| Property | Value |
| --- | --- |
| Opcode | `0x1E` |
| Direction | Server → client |
| Header `peer_id` | `0` |
| Sent when | A Direct Master sends [`START_MATCH`](../commands/start-match.md), or a Matchmaking room fills |
| Recipients | Every connected peer. In a Matchmaking room, the player whose join started the match reads `stage: "in_match"` from the snapshot instead |

## Fields

The payload is JSON `{ "data": { … } }`. There is no `request_id` and no reply is expected.

| Field in `data` | Type | Meaning |
| --- | --- | --- |
| `started_at` | string | RFC 3339 UTC, up to 9 fraction digits |

## Examples

**Started**

```text
frame      1e 00 00 | {"data":{"started_at":"2026-01-01T12:00:00.123456789Z"}}
WebSocket  1e 00 00 7b 22 64 61 74 61 22 3a 7b 22 73 74 61 72 74 65 64 5f 61 74 22 3a 22 32 30 32 36 2d 30 31 2d 30 31 54 31 32 3a 30 30 3a 30 30 2e 31 32 33 34 35 36 37 38 39 5a 22 7d 7d
TCP        00 00 00 3b 1e 00 00 7b 22 64 61 74 61 22 3a 7b 22 73 74 61 72 74 65 64 5f 61 74 22 3a 22 32 30 32 36 2d 30 31 2d 30 31 54 31 32 3a 30 30 3a 30 30 2e 31 32 33 34 35 36 37 38 39 5a 22 7d 7d
KCP        1e 00 00 7b 22 64 61 74 61 22 3a 7b 22 73 74 61 72 74 65 64 5f 61 74 22 3a 22 32 30 32 36 2d 30 31 2d 30 31 54 31 32 3a 30 30 3a 30 30 2e 31 32 33 34 35 36 37 38 39 5a 22 7d 7d
```

```json
{
  "data": {
    "started_at": "2026-01-01T12:00:00.123456789Z"
  }
}
```

## What the client should do

- Switch from lobby to gameplay.
- Handle the snapshot `stage` too, because the last joiner gets no event.

---
[Protocol index](../../protocol.md) · [Framing](../framing.md) · [Errors](../errors.md)
