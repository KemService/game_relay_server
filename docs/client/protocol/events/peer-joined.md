# `PEER_JOINED` (`0x10`)

A player joined or came back.

| Property | Value |
| --- | --- |
| Opcode | `0x10` |
| Direction | Server → client |
| Header `peer_id` | `0` |
| Sent when | A join or reconnect succeeds |
| Recipients | Every connected peer except the one who joined |

## Fields

The payload is JSON `{ "data": { … } }`. There is no `request_id` and no reply is expected.

| Field in `data` | Type | Meaning |
| --- | --- | --- |
| `peer_id` | u16 | Room id of the player |
| `player_id` | string or `null` | Matchmaking id; `null` in Direct rooms |
| `team` | integer or `null` | Matchmaking team; `null` in Direct rooms |
| `reason` | string | `joined` or `reconnected` |

## Examples

**Direct room**

```text
frame      10 00 00 | {"data":{"peer_id":2,"player_id":null,"team":null,"reason":"joined"}}
WebSocket  10 00 00 7b 22 64 61 74 61 22 3a 7b 22 70 65 65 72 5f 69 64 22 3a 32 2c 22 70 6c 61 79 65 72 5f 69 64 22 3a 6e 75 6c 6c 2c 22 74 65 61 6d 22 3a 6e 75 6c 6c 2c 22 72 65 61 73 6f 6e 22 3a 22 6a 6f 69 6e 65 64 22 7d 7d
TCP        00 00 00 48 10 00 00 7b 22 64 61 74 61 22 3a 7b 22 70 65 65 72 5f 69 64 22 3a 32 2c 22 70 6c 61 79 65 72 5f 69 64 22 3a 6e 75 6c 6c 2c 22 74 65 61 6d 22 3a 6e 75 6c 6c 2c 22 72 65 61 73 6f 6e 22 3a 22 6a 6f 69 6e 65 64 22 7d 7d
KCP        10 00 00 7b 22 64 61 74 61 22 3a 7b 22 70 65 65 72 5f 69 64 22 3a 32 2c 22 70 6c 61 79 65 72 5f 69 64 22 3a 6e 75 6c 6c 2c 22 74 65 61 6d 22 3a 6e 75 6c 6c 2c 22 72 65 61 73 6f 6e 22 3a 22 6a 6f 69 6e 65 64 22 7d 7d
```

```json
{
  "data": {
    "peer_id": 2,
    "player_id": null,
    "team": null,
    "reason": "joined"
  }
}
```

**Matchmaking room**

```text
frame      10 00 00 | {"data":{"peer_id":2,"player_id":"p2","team":2,"reason":"joined"}}
WebSocket  10 00 00 7b 22 64 61 74 61 22 3a 7b 22 70 65 65 72 5f 69 64 22 3a 32 2c 22 70 6c 61 79 65 72 5f 69 64 22 3a 22 70 32 22 2c 22 74 65 61 6d 22 3a 32 2c 22 72 65 61 73 6f 6e 22 3a 22 6a 6f 69 6e 65 64 22 7d 7d
TCP        00 00 00 45 10 00 00 7b 22 64 61 74 61 22 3a 7b 22 70 65 65 72 5f 69 64 22 3a 32 2c 22 70 6c 61 79 65 72 5f 69 64 22 3a 22 70 32 22 2c 22 74 65 61 6d 22 3a 32 2c 22 72 65 61 73 6f 6e 22 3a 22 6a 6f 69 6e 65 64 22 7d 7d
KCP        10 00 00 7b 22 64 61 74 61 22 3a 7b 22 70 65 65 72 5f 69 64 22 3a 32 2c 22 70 6c 61 79 65 72 5f 69 64 22 3a 22 70 32 22 2c 22 74 65 61 6d 22 3a 32 2c 22 72 65 61 73 6f 6e 22 3a 22 6a 6f 69 6e 65 64 22 7d 7d
```

**After a reconnect**

```text
frame      10 00 00 | {"data":{"peer_id":2,"player_id":null,"team":null,"reason":"reconnected"}}
WebSocket  10 00 00 7b 22 64 61 74 61 22 3a 7b 22 70 65 65 72 5f 69 64 22 3a 32 2c 22 70 6c 61 79 65 72 5f 69 64 22 3a 6e 75 6c 6c 2c 22 74 65 61 6d 22 3a 6e 75 6c 6c 2c 22 72 65 61 73 6f 6e 22 3a 22 72 65 63 6f 6e 6e 65 63 74 65 64 22 7d 7d
TCP        00 00 00 4d 10 00 00 7b 22 64 61 74 61 22 3a 7b 22 70 65 65 72 5f 69 64 22 3a 32 2c 22 70 6c 61 79 65 72 5f 69 64 22 3a 6e 75 6c 6c 2c 22 74 65 61 6d 22 3a 6e 75 6c 6c 2c 22 72 65 61 73 6f 6e 22 3a 22 72 65 63 6f 6e 6e 65 63 74 65 64 22 7d 7d
KCP        10 00 00 7b 22 64 61 74 61 22 3a 7b 22 70 65 65 72 5f 69 64 22 3a 32 2c 22 70 6c 61 79 65 72 5f 69 64 22 3a 6e 75 6c 6c 2c 22 74 65 61 6d 22 3a 6e 75 6c 6c 2c 22 72 65 61 73 6f 6e 22 3a 22 72 65 63 6f 6e 6e 65 63 74 65 64 22 7d 7d
```

## What the client should do

- `joined`: add the player to your roster.
- `reconnected`: mark the existing entry connected again.
- If you are the Master, send the player the current game state.

---
[Protocol index](../../protocol.md) · [Framing](../framing.md) · [Errors](../errors.md)
