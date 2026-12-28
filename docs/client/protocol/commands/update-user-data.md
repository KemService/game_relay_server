# `UPDATE_USER_DATA` (`0x1F`)

Replace one player's whole `user_data` object.

| Property | Value |
| --- | --- |
| Opcode | `0x1F` |
| Direction | Client → server |
| Who may send | Current Master |
| Room mode | Matchmaking matches that came with user data |
| Phase | After admission |
| Header `peer_id` | `0` (required) |

## Request

JSON command: `{ "request_id": <u32>, "data": { … } }`. See [framing](../framing.md#json-commands).

| Field in `data` | Type | Required | Limit |
| --- | --- | --- | --- |
| `player_id` | string | yes | 1 to 255 bytes |
| `user_data` | object | yes | The resulting `USER_DATA` frame must fit the packet limit |

```json
{
  "request_id": 4,
  "data": {
    "player_id": "p1",
    "user_data": {
      "mmr": 1510
    }
  }
}
```

## Examples

**Client sends**

```text
frame      1f 00 00 | {"request_id":4,"data":{"player_id":"p1","user_data":{"mmr":1510}}}
WebSocket  1f 00 00 7b 22 72 65 71 75 65 73 74 5f 69 64 22 3a 34 2c 22 64 61 74 61 22 3a 7b 22 70 6c 61 79 65 72 5f 69 64 22 3a 22 70 31 22 2c 22 75 73 65 72 5f 64 61 74 61 22 3a 7b 22 6d 6d 72 22 3a 31 35 31 30 7d 7d 7d
TCP        00 00 00 46 1f 00 00 7b 22 72 65 71 75 65 73 74 5f 69 64 22 3a 34 2c 22 64 61 74 61 22 3a 7b 22 70 6c 61 79 65 72 5f 69 64 22 3a 22 70 31 22 2c 22 75 73 65 72 5f 64 61 74 61 22 3a 7b 22 6d 6d 72 22 3a 31 35 31 30 7d 7d 7d
KCP        1f 00 00 7b 22 72 65 71 75 65 73 74 5f 69 64 22 3a 34 2c 22 64 61 74 61 22 3a 7b 22 70 6c 61 79 65 72 5f 69 64 22 3a 22 70 31 22 2c 22 75 73 65 72 5f 64 61 74 61 22 3a 7b 22 6d 6d 72 22 3a 31 35 31 30 7d 7d 7d
```

**Server answers**

```text
frame      06 00 01 | {"request_id":4,"action":"UPDATE_USER_DATA","success":true,"error_code":null,"error_message":null,"data":null}
WebSocket  06 00 01 7b 22 72 65 71 … (113 bytes)
TCP        00 00 00 71 06 00 01 7b 22 72 65 71 … (4 + 113 bytes)
KCP        06 00 01 7b 22 72 65 71 … (113 bytes)
```

**Then everyone receives**

```text
frame      28 00 00 | {"data":{"player_id":"p1","user_data":{"mmr":1510},"error_code":null}}
WebSocket  28 00 00 7b 22 64 61 74 61 22 3a 7b 22 70 6c 61 79 65 72 5f 69 64 22 3a 22 70 31 22 2c 22 75 73 65 72 5f 64 61 74 61 22 3a 7b 22 6d 6d 72 22 3a 31 35 31 30 7d 2c 22 65 72 72 6f 72 5f 63 6f 64 65 22 3a 6e 75 6c 6c 7d 7d
TCP        00 00 00 49 28 00 00 7b 22 64 61 74 61 22 3a 7b 22 70 6c 61 79 65 72 5f 69 64 22 3a 22 70 31 22 2c 22 75 73 65 72 5f 64 61 74 61 22 3a 7b 22 6d 6d 72 22 3a 31 35 31 30 7d 2c 22 65 72 72 6f 72 5f 63 6f 64 65 22 3a 6e 75 6c 6c 7d 7d
KCP        28 00 00 7b 22 64 61 74 61 22 3a 7b 22 70 6c 61 79 65 72 5f 69 64 22 3a 22 70 31 22 2c 22 75 73 65 72 5f 64 61 74 61 22 3a 7b 22 6d 6d 72 22 3a 31 35 31 30 7d 2c 22 65 72 72 6f 72 5f 63 6f 64 65 22 3a 6e 75 6c 6c 7d 7d
```

**Failure: player has no data**

```text
frame      06 00 01 | {"request_id":5,"action":"UPDATE_USER_DATA","success":false,"error_code":"TARGET_NOT_FOUND","error_message":"Target peer is unavailable.","data":null}
WebSocket  06 00 01 7b 22 72 65 71 … (153 bytes)
TCP        00 00 00 99 06 00 01 7b 22 72 65 71 … (4 + 153 bytes)
KCP        06 00 01 7b 22 72 65 71 … (153 bytes)
```

**Failure: Direct room**

```text
frame      06 00 01 | {"request_id":7,"action":"UPDATE_USER_DATA","success":false,"error_code":"MODE_NOT_ALLOWED","error_message":"Operation is unavailable in this room mode.","data":null}
WebSocket  06 00 01 7b 22 72 65 71 … (169 bytes)
TCP        00 00 00 a9 06 00 01 7b 22 72 65 71 … (4 + 169 bytes)
KCP        06 00 01 7b 22 72 65 71 … (169 bytes)
```

## What happens next

You receive the response, then every peer receives [`USER_DATA`](../events/user-data.md). The object is replaced, not merged. Changed data is sent to Matchmaking when the room closes.

## Errors

| `error_code` | When |
| --- | --- |
| `MODE_NOT_ALLOWED` | Direct room, or a match without user data |
| `NOT_MASTER` | You are not the Master |
| `TARGET_NOT_FOUND` | Unknown `player_id`, the player never joined, or has no data |
| `ROOM_NOT_READY` | The player's original data is too large for one frame, so it cannot be changed |
| `PACKET_TOO_LARGE` | The new object does not fit in one frame |

Every JSON command can also fail with the [common errors](../errors.md#errors-any-command-can-return): `INVALID_REQUEST`, `INVALID_FRAME`, `RATE_LIMITED`, `SERVICE_UNAVAILABLE`.

## Client notes

- `player_id` is the Matchmaking id from the snapshot, not the room `peer_id`.
- Matchmaking discards your change if the data was modified elsewhere during the match.

---
[Protocol index](../../protocol.md) · [Framing](../framing.md) · [Errors](../errors.md)
