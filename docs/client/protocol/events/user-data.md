# `USER_DATA` (`0x28`)

One player's `user_data` in a Matchmaking match that carries it.

| Property | Value |
| --- | --- |
| Opcode | `0x28` |
| Direction | Server → client |
| Header `peer_id` | `0` |
| Sent when | A player first joins, the Master replaces their data, or you join or reconnect (replay) |
| Recipients | First join and updates: the whole room. Replay: only you |

## Fields

The payload is JSON `{ "data": { … } }`. There is no `request_id` and no reply is expected.

| Field in `data` | Type | Meaning |
| --- | --- | --- |
| `player_id` | string | Matchmaking id |
| `user_data` | object or `null` | The whole object |
| `error_code` | string or `null` | `PACKET_TOO_LARGE` when the data does not fit in one frame |

## Examples

**A player's data**

```text
frame      28 00 00 | {"data":{"player_id":"p1","user_data":{"mmr":1500},"error_code":null}}
WebSocket  28 00 00 7b 22 64 61 74 61 22 3a 7b 22 70 6c 61 79 65 72 5f 69 64 22 3a 22 70 31 22 2c 22 75 73 65 72 5f 64 61 74 61 22 3a 7b 22 6d 6d 72 22 3a 31 35 30 30 7d 2c 22 65 72 72 6f 72 5f 63 6f 64 65 22 3a 6e 75 6c 6c 7d 7d
TCP        00 00 00 49 28 00 00 7b 22 64 61 74 61 22 3a 7b 22 70 6c 61 79 65 72 5f 69 64 22 3a 22 70 31 22 2c 22 75 73 65 72 5f 64 61 74 61 22 3a 7b 22 6d 6d 72 22 3a 31 35 30 30 7d 2c 22 65 72 72 6f 72 5f 63 6f 64 65 22 3a 6e 75 6c 6c 7d 7d
KCP        28 00 00 7b 22 64 61 74 61 22 3a 7b 22 70 6c 61 79 65 72 5f 69 64 22 3a 22 70 31 22 2c 22 75 73 65 72 5f 64 61 74 61 22 3a 7b 22 6d 6d 72 22 3a 31 35 30 30 7d 2c 22 65 72 72 6f 72 5f 63 6f 64 65 22 3a 6e 75 6c 6c 7d 7d
```

```json
{
  "data": {
    "player_id": "p1",
    "user_data": {
      "mmr": 1500
    },
    "error_code": null
  }
}
```

**A player without data**

```text
frame      28 00 00 | {"data":{"player_id":"p2","user_data":null,"error_code":null}}
WebSocket  28 00 00 7b 22 64 61 74 61 22 3a 7b 22 70 6c 61 79 65 72 5f 69 64 22 3a 22 70 32 22 2c 22 75 73 65 72 5f 64 61 74 61 22 3a 6e 75 6c 6c 2c 22 65 72 72 6f 72 5f 63 6f 64 65 22 3a 6e 75 6c 6c 7d 7d
TCP        00 00 00 41 28 00 00 7b 22 64 61 74 61 22 3a 7b 22 70 6c 61 79 65 72 5f 69 64 22 3a 22 70 32 22 2c 22 75 73 65 72 5f 64 61 74 61 22 3a 6e 75 6c 6c 2c 22 65 72 72 6f 72 5f 63 6f 64 65 22 3a 6e 75 6c 6c 7d 7d
KCP        28 00 00 7b 22 64 61 74 61 22 3a 7b 22 70 6c 61 79 65 72 5f 69 64 22 3a 22 70 32 22 2c 22 75 73 65 72 5f 64 61 74 61 22 3a 6e 75 6c 6c 2c 22 65 72 72 6f 72 5f 63 6f 64 65 22 3a 6e 75 6c 6c 7d 7d
```

**After the Master updated it**

```text
frame      28 00 00 | {"data":{"player_id":"p1","user_data":{"mmr":1510},"error_code":null}}
WebSocket  28 00 00 7b 22 64 61 74 61 22 3a 7b 22 70 6c 61 79 65 72 5f 69 64 22 3a 22 70 31 22 2c 22 75 73 65 72 5f 64 61 74 61 22 3a 7b 22 6d 6d 72 22 3a 31 35 31 30 7d 2c 22 65 72 72 6f 72 5f 63 6f 64 65 22 3a 6e 75 6c 6c 7d 7d
TCP        00 00 00 49 28 00 00 7b 22 64 61 74 61 22 3a 7b 22 70 6c 61 79 65 72 5f 69 64 22 3a 22 70 31 22 2c 22 75 73 65 72 5f 64 61 74 61 22 3a 7b 22 6d 6d 72 22 3a 31 35 31 30 7d 2c 22 65 72 72 6f 72 5f 63 6f 64 65 22 3a 6e 75 6c 6c 7d 7d
KCP        28 00 00 7b 22 64 61 74 61 22 3a 7b 22 70 6c 61 79 65 72 5f 69 64 22 3a 22 70 31 22 2c 22 75 73 65 72 5f 64 61 74 61 22 3a 7b 22 6d 6d 72 22 3a 31 35 31 30 7d 2c 22 65 72 72 6f 72 5f 63 6f 64 65 22 3a 6e 75 6c 6c 7d 7d
```

**Data too large to send**

```text
frame      28 00 00 | {"data":{"player_id":"p1","user_data":null,"error_code":"PACKET_TOO_LARGE"}}
WebSocket  28 00 00 7b 22 64 61 74 61 22 3a 7b 22 70 6c 61 79 65 72 5f 69 64 22 3a 22 70 31 22 2c 22 75 73 65 72 5f 64 61 74 61 22 3a 6e 75 6c 6c 2c 22 65 72 72 6f 72 5f 63 6f 64 65 22 3a 22 50 41 43 4b 45 54 5f 54 4f 4f 5f 4c 41 52 47 45 22 7d 7d
TCP        00 00 00 4f 28 00 00 7b 22 64 61 74 61 22 3a 7b 22 70 6c 61 79 65 72 5f 69 64 22 3a 22 70 31 22 2c 22 75 73 65 72 5f 64 61 74 61 22 3a 6e 75 6c 6c 2c 22 65 72 72 6f 72 5f 63 6f 64 65 22 3a 22 50 41 43 4b 45 54 5f 54 4f 4f 5f 4c 41 52 47 45 22 7d 7d
KCP        28 00 00 7b 22 64 61 74 61 22 3a 7b 22 70 6c 61 79 65 72 5f 69 64 22 3a 22 70 31 22 2c 22 75 73 65 72 5f 64 61 74 61 22 3a 6e 75 6c 6c 2c 22 65 72 72 6f 72 5f 63 6f 64 65 22 3a 22 50 41 43 4b 45 54 5f 54 4f 4f 5f 4c 41 52 47 45 22 7d 7d
```

## What the client should do

- Store it by `player_id`; replace, do not merge.
- `null` with `error_code: null` means the player has no data. A player who never joined produces no event: treat their data as `null`.
- Replayed events follow the snapshot, in no particular player order.
- Everyone in the room sees everyone's data.

---
[Protocol index](../../protocol.md) · [Framing](../framing.md) · [Errors](../errors.md)
