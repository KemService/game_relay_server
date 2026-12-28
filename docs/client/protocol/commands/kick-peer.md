# `KICK_PEER` (`0x16`)

Remove another player from the room.

| Property | Value |
| --- | --- |
| Opcode | `0x16` |
| Direction | Client → server |
| Who may send | Current Master |
| Room mode | Direct and Matchmaking |
| Phase | After admission |
| Header `peer_id` | `0` (required) |

## Request

JSON command: `{ "request_id": <u32>, "data": { … } }`. See [framing](../framing.md#json-commands).

| Field in `data` | Type | Required | Limit |
| --- | --- | --- | --- |
| `target_peer_id` | u16 | yes | 1 to 65535 |
| `reason` | string | no | 0 to 256 bytes; `null` is rejected |

```json
{
  "request_id": 11,
  "data": {
    "target_peer_id": 3,
    "reason": "afk"
  }
}
```

## Examples

**Client sends**

```text
frame      16 00 00 | {"request_id":11,"data":{"target_peer_id":3,"reason":"afk"}}
WebSocket  16 00 00 7b 22 72 65 71 75 65 73 74 5f 69 64 22 3a 31 31 2c 22 64 61 74 61 22 3a 7b 22 74 61 72 67 65 74 5f 70 65 65 72 5f 69 64 22 3a 33 2c 22 72 65 61 73 6f 6e 22 3a 22 61 66 6b 22 7d 7d
TCP        00 00 00 3f 16 00 00 7b 22 72 65 71 75 65 73 74 5f 69 64 22 3a 31 31 2c 22 64 61 74 61 22 3a 7b 22 74 61 72 67 65 74 5f 70 65 65 72 5f 69 64 22 3a 33 2c 22 72 65 61 73 6f 6e 22 3a 22 61 66 6b 22 7d 7d
KCP        16 00 00 7b 22 72 65 71 75 65 73 74 5f 69 64 22 3a 31 31 2c 22 64 61 74 61 22 3a 7b 22 74 61 72 67 65 74 5f 70 65 65 72 5f 69 64 22 3a 33 2c 22 72 65 61 73 6f 6e 22 3a 22 61 66 6b 22 7d 7d
```

**Server answers**

```text
frame      06 00 01 | {"request_id":11,"action":"KICK_PEER","success":true,"error_code":null,"error_message":null,"data":null}
WebSocket  06 00 01 7b 22 72 65 71 … (107 bytes)
TCP        00 00 00 6b 06 00 01 7b 22 72 65 71 … (4 + 107 bytes)
KCP        06 00 01 7b 22 72 65 71 … (107 bytes)
```

**The kicked player receives**

```text
frame      17 00 00 | {"data":{"master_peer_id":1,"reason":"afk"}}
WebSocket  17 00 00 7b 22 64 61 74 61 22 3a 7b 22 6d 61 73 74 65 72 5f 70 65 65 72 5f 69 64 22 3a 31 2c 22 72 65 61 73 6f 6e 22 3a 22 61 66 6b 22 7d 7d
TCP        00 00 00 2f 17 00 00 7b 22 64 61 74 61 22 3a 7b 22 6d 61 73 74 65 72 5f 70 65 65 72 5f 69 64 22 3a 31 2c 22 72 65 61 73 6f 6e 22 3a 22 61 66 6b 22 7d 7d
KCP        17 00 00 7b 22 64 61 74 61 22 3a 7b 22 6d 61 73 74 65 72 5f 70 65 65 72 5f 69 64 22 3a 31 2c 22 72 65 61 73 6f 6e 22 3a 22 61 66 6b 22 7d 7d
```

**Everyone else receives**

```text
frame      11 00 00 | {"data":{"peer_id":3,"reason":"kicked"}}
WebSocket  11 00 00 7b 22 64 61 74 61 22 3a 7b 22 70 65 65 72 5f 69 64 22 3a 33 2c 22 72 65 61 73 6f 6e 22 3a 22 6b 69 63 6b 65 64 22 7d 7d
TCP        00 00 00 2b 11 00 00 7b 22 64 61 74 61 22 3a 7b 22 70 65 65 72 5f 69 64 22 3a 33 2c 22 72 65 61 73 6f 6e 22 3a 22 6b 69 63 6b 65 64 22 7d 7d
KCP        11 00 00 7b 22 64 61 74 61 22 3a 7b 22 70 65 65 72 5f 69 64 22 3a 33 2c 22 72 65 61 73 6f 6e 22 3a 22 6b 69 63 6b 65 64 22 7d 7d
```

**Failure: kicking yourself**

```text
frame      06 00 01 | {"request_id":12,"action":"KICK_PEER","success":false,"error_code":"TARGET_NOT_FOUND","error_message":"Target peer is unavailable.","data":null}
WebSocket  06 00 01 7b 22 72 65 71 … (147 bytes)
TCP        00 00 00 93 06 00 01 7b 22 72 65 71 … (4 + 147 bytes)
KCP        06 00 01 7b 22 72 65 71 … (147 bytes)
```

## What happens next

1. The target receives [`KICKED`](../events/kicked.md) and is closed with code `4000`. Its reconnect token stops working.
2. You receive the response; you and every remaining peer receive [`PEER_LEFT`](../events/peer-left.md) with `reason: "kicked"`.

A disconnected player who still holds a seat can be kicked too.

## Errors

| `error_code` | When |
| --- | --- |
| `NOT_MASTER` | You are not the Master |
| `TARGET_NOT_FOUND` | Unknown `target_peer_id`, or your own id |

Every JSON command can also fail with the [common errors](../errors.md#errors-any-command-can-return): `INVALID_REQUEST`, `INVALID_FRAME`, `RATE_LIMITED`, `SERVICE_UNAVAILABLE`.

## Client notes

- In a Matchmaking room that has not started, removing any player closes the whole room with `start_timeout`.
- A kicked player can join again with the invite code of a Direct room. Use [`LOCK_ROOM`](lock-room.md) or [`ROTATE_INVITE_CODE`](rotate-invite-code.md) to prevent it.

---
[Protocol index](../../protocol.md) · [Framing](../framing.md) · [Errors](../errors.md)
