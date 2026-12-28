# `RECONNECT` (`0x04`)

Take back your seat after the connection dropped. Works over any transport, not only the one you used before.

| Property | Value |
| --- | --- |
| Opcode | `0x04` |
| Direction | Client → server |
| Who may send | A player whose seat is still reserved |
| Room mode | Direct and Matchmaking |
| Phase | First frame of a connection only |
| Header `peer_id` | `0` (required) |

## Request

JSON command: `{ "request_id": <u32>, "data": { … } }`. See [framing](../framing.md#json-commands).

| Field in `data` | Type | Required | Limit |
| --- | --- | --- | --- |
| `reconnect_token` | string | yes | 1 to 1024 bytes |

```json
{
  "request_id": 1,
  "data": {
    "reconnect_token": "Qm9ndXMtcmVjb25uZWN0LXRva2VuLWV4YW1wbGUt012"
  }
}
```

## Examples

**Client sends**

```text
frame      04 00 00 | {"request_id":1,"data":{"reconnect_token":"Qm9ndXMtcmVjb25uZWN0LXRva2VuLWV4YW1wbGUt012"}}
WebSocket  04 00 00 7b 22 72 65 71 75 65 73 74 5f 69 64 22 3a 31 2c 22 64 61 74 61 22 3a 7b 22 72 65 63 6f 6e 6e 65 63 74 5f 74 6f 6b 65 6e 22 3a 22 51 6d 39 6e 64 58 4d 74 63 6d 56 6a 62 32 35 75 5a 57 4e 30 4c 58 52 76 61 32 56 75 4c 57 56 34 59 57 31 77 62 47 55 74 30 31 32 22 7d 7d
TCP        00 00 00 5c 04 00 00 7b 22 72 65 71 75 65 73 74 5f 69 64 22 3a 31 2c 22 64 61 74 61 22 3a 7b 22 72 65 63 6f 6e 6e 65 63 74 5f 74 6f 6b 65 6e 22 3a 22 51 6d 39 6e 64 58 4d 74 63 6d 56 6a 62 32 35 75 5a 57 4e 30 4c 58 52 76 61 32 56 75 4c 57 56 34 59 57 31 77 62 47 55 74 30 31 32 22 7d 7d
KCP        04 00 00 7b 22 72 65 71 75 65 73 74 5f 69 64 22 3a 31 2c 22 64 61 74 61 22 3a 7b 22 72 65 63 6f 6e 6e 65 63 74 5f 74 6f 6b 65 6e 22 3a 22 51 6d 39 6e 64 58 4d 74 63 6d 56 6a 62 32 35 75 5a 57 4e 30 4c 58 52 76 61 32 56 75 4c 57 56 34 59 57 31 77 62 47 55 74 30 31 32 22 7d 7d
```

**Server answers**

```text
frame      06 00 02 | {"request_id":1,"action":"RECONNECT","success":true,"error_code":null,"error_message":null,"data":{"room_id":"room-1","room_type":"direct","stage":"in_match","peer_id":2,"master_peer_id":1,"players":[{"peer_id":1,"player_id":null,"team":null,"connected":true},{"peer_id":2,"player_id":null,"team":null,"connected":true},{"peer_id":3,"player_id":null,"team":null,"connected":true}],"locked":false,"start_deadline_at":null,"started_at":"2026-01-01T12:00:00.123456789Z","reconnect_token":"Qm9ndXMtcmVjb25uZWN0LXRva2VuLWV4YW1wbGUt012"}}
WebSocket  06 00 02 7b 22 72 65 71 … (535 bytes)
TCP        00 00 02 17 06 00 02 7b 22 72 65 71 … (4 + 535 bytes)
KCP        06 00 02 7b 22 72 65 71 … (535 bytes)
```

```json
{
  "request_id": 1,
  "action": "RECONNECT",
  "success": true,
  "error_code": null,
  "error_message": null,
  "data": {
    "room_id": "room-1",
    "room_type": "direct",
    "stage": "in_match",
    "peer_id": 2,
    "master_peer_id": 1,
    "players": [
      {
        "peer_id": 1,
        "player_id": null,
        "team": null,
        "connected": true
      },
      {
        "peer_id": 2,
        "player_id": null,
        "team": null,
        "connected": true
      },
      {
        "peer_id": 3,
        "player_id": null,
        "team": null,
        "connected": true
      }
    ],
    "locked": false,
    "start_deadline_at": null,
    "started_at": "2026-01-01T12:00:00.123456789Z",
    "reconnect_token": "Qm9ndXMtcmVjb25uZWN0LXRva2VuLWV4YW1wbGUt012"
  }
}
```

**Event the others receive**

```text
frame      10 00 00 | {"data":{"peer_id":2,"player_id":null,"team":null,"reason":"reconnected"}}
WebSocket  10 00 00 7b 22 64 61 74 61 22 3a 7b 22 70 65 65 72 5f 69 64 22 3a 32 2c 22 70 6c 61 79 65 72 5f 69 64 22 3a 6e 75 6c 6c 2c 22 74 65 61 6d 22 3a 6e 75 6c 6c 2c 22 72 65 61 73 6f 6e 22 3a 22 72 65 63 6f 6e 6e 65 63 74 65 64 22 7d 7d
TCP        00 00 00 4d 10 00 00 7b 22 64 61 74 61 22 3a 7b 22 70 65 65 72 5f 69 64 22 3a 32 2c 22 70 6c 61 79 65 72 5f 69 64 22 3a 6e 75 6c 6c 2c 22 74 65 61 6d 22 3a 6e 75 6c 6c 2c 22 72 65 61 73 6f 6e 22 3a 22 72 65 63 6f 6e 6e 65 63 74 65 64 22 7d 7d
KCP        10 00 00 7b 22 64 61 74 61 22 3a 7b 22 70 65 65 72 5f 69 64 22 3a 32 2c 22 70 6c 61 79 65 72 5f 69 64 22 3a 6e 75 6c 6c 2c 22 74 65 61 6d 22 3a 6e 75 6c 6c 2c 22 72 65 61 73 6f 6e 22 3a 22 72 65 63 6f 6e 6e 65 63 74 65 64 22 7d 7d
```

**Failure**

```text
frame      06 00 00 | {"request_id":1,"action":"RECONNECT","success":false,"error_code":"INVALID_TOKEN","error_message":"Invalid token.","data":null}
WebSocket  06 00 00 7b 22 72 65 71 … (130 bytes)
TCP        00 00 00 82 06 00 00 7b 22 72 65 71 … (4 + 130 bytes)
KCP        06 00 00 7b 22 72 65 71 … (130 bytes)
```

## What happens next

The response `data` is the [room snapshot](../snapshot.md). Its header `peer_id` is the id assigned to you. It is always the first frame the server sends on an admitted connection. You keep the same `peer_id`, and the snapshot carries a **new** `reconnect_token`.

Others receive [`PEER_JOINED`](../events/peer-joined.md) with `reason: "reconnected"`. If the match has user data, the known [`USER_DATA`](../events/user-data.md) events are replayed to you.

## Errors

| `error_code` | When |
| --- | --- |
| `INVALID_TOKEN` | Unknown or replaced token, you were kicked, the room closed, the lobby grace period ended, or the server has not noticed the drop yet |

A failed authentication sends the `0x06` response with header `peer_id = 0`, then closes the connection with code `1008`. Open a new connection to try again.

It can also fail with `INVALID_REQUEST`, `INVALID_FRAME`, `PACKET_TOO_LARGE` or `SERVICE_UNAVAILABLE`.

## Client notes

- Replace the stored token after every successful join or reconnect.
- During a match the token works until the room closes, also after you left with close code `1000`.
- In the lobby you have the grace period (15 seconds by default), counted from when the server notices the drop.
- A match where nobody is connected or inside a grace period is closed.
- A silent network failure is noticed only after the idle timeout (default 45 seconds). Until then `RECONNECT` returns `INVALID_TOKEN`, so retry every few seconds for about a minute.
- Events you missed are not replayed. Rebuild your state from the snapshot and ask the Master for game state.

---
[Protocol index](../../protocol.md) · [Framing](../framing.md) · [Errors](../errors.md)
