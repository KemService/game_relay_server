# `JOIN_DIRECT_GUEST` (`0x03`)

Join a Direct room with its invite code.

| Property | Value |
| --- | --- |
| Opcode | `0x03` |
| Direction | Client → server |
| Who may send | Any player with the invite code |
| Room mode | Direct |
| Phase | First frame of a connection only |
| Header `peer_id` | `0` (required) |

## Request

JSON command: `{ "request_id": <u32>, "data": { … } }`. See [framing](../framing.md#json-commands).

| Field in `data` | Type | Required | Limit |
| --- | --- | --- | --- |
| `invite_code` | string | yes | 1 to 25 bytes |

```json
{
  "request_id": 1,
  "data": {
    "invite_code": "1-872A"
  }
}
```

## Examples

**Client sends**

```text
frame      03 00 00 | {"request_id":1,"data":{"invite_code":"1-872A"}}
WebSocket  03 00 00 7b 22 72 65 71 75 65 73 74 5f 69 64 22 3a 31 2c 22 64 61 74 61 22 3a 7b 22 69 6e 76 69 74 65 5f 63 6f 64 65 22 3a 22 31 2d 38 37 32 41 22 7d 7d
TCP        00 00 00 33 03 00 00 7b 22 72 65 71 75 65 73 74 5f 69 64 22 3a 31 2c 22 64 61 74 61 22 3a 7b 22 69 6e 76 69 74 65 5f 63 6f 64 65 22 3a 22 31 2d 38 37 32 41 22 7d 7d
KCP        03 00 00 7b 22 72 65 71 75 65 73 74 5f 69 64 22 3a 31 2c 22 64 61 74 61 22 3a 7b 22 69 6e 76 69 74 65 5f 63 6f 64 65 22 3a 22 31 2d 38 37 32 41 22 7d 7d
```

**Server answers**

```text
frame      06 00 02 | {"request_id":1,"action":"JOIN_DIRECT_GUEST","success":true,"error_code":null,"error_message":null,"data":{"room_id":"room-1","room_type":"direct","stage":"waiting_for_players","peer_id":2,"master_peer_id":1,"players":[{"peer_id":1,"player_id":null,"team":null,"connected":true},{"peer_id":2,"player_id":null,"team":null,"connected":true}],"locked":false,"start_deadline_at":"2026-01-01T12:10:00.5Z","started_at":null,"invite_code":"1-872A","reconnect_token":"Qm9ndXMtcmVjb25uZWN0LXRva2VuLWV4YW1wbGUt012"}}
WebSocket  06 00 02 7b 22 72 65 71 … (509 bytes)
TCP        00 00 01 fd 06 00 02 7b 22 72 65 71 … (4 + 509 bytes)
KCP        06 00 02 7b 22 72 65 71 … (509 bytes)
```

```json
{
  "request_id": 1,
  "action": "JOIN_DIRECT_GUEST",
  "success": true,
  "error_code": null,
  "error_message": null,
  "data": {
    "room_id": "room-1",
    "room_type": "direct",
    "stage": "waiting_for_players",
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
      }
    ],
    "locked": false,
    "start_deadline_at": "2026-01-01T12:10:00.5Z",
    "started_at": null,
    "invite_code": "1-872A",
    "reconnect_token": "Qm9ndXMtcmVjb25uZWN0LXRva2VuLWV4YW1wbGUt012"
  }
}
```

**Event the Master receives**

```text
frame      10 00 00 | {"data":{"peer_id":2,"player_id":null,"team":null,"reason":"joined"}}
WebSocket  10 00 00 7b 22 64 61 74 61 22 3a 7b 22 70 65 65 72 5f 69 64 22 3a 32 2c 22 70 6c 61 79 65 72 5f 69 64 22 3a 6e 75 6c 6c 2c 22 74 65 61 6d 22 3a 6e 75 6c 6c 2c 22 72 65 61 73 6f 6e 22 3a 22 6a 6f 69 6e 65 64 22 7d 7d
TCP        00 00 00 48 10 00 00 7b 22 64 61 74 61 22 3a 7b 22 70 65 65 72 5f 69 64 22 3a 32 2c 22 70 6c 61 79 65 72 5f 69 64 22 3a 6e 75 6c 6c 2c 22 74 65 61 6d 22 3a 6e 75 6c 6c 2c 22 72 65 61 73 6f 6e 22 3a 22 6a 6f 69 6e 65 64 22 7d 7d
KCP        10 00 00 7b 22 64 61 74 61 22 3a 7b 22 70 65 65 72 5f 69 64 22 3a 32 2c 22 70 6c 61 79 65 72 5f 69 64 22 3a 6e 75 6c 6c 2c 22 74 65 61 6d 22 3a 6e 75 6c 6c 2c 22 72 65 61 73 6f 6e 22 3a 22 6a 6f 69 6e 65 64 22 7d 7d
```

**Failure: unknown code**

```text
frame      06 00 00 | {"request_id":1,"action":"JOIN_DIRECT_GUEST","success":false,"error_code":"ROOM_NOT_FOUND","error_message":"Room not found.","data":null}
WebSocket  06 00 00 7b 22 72 65 71 … (140 bytes)
TCP        00 00 00 8c 06 00 00 7b 22 72 65 71 … (4 + 140 bytes)
KCP        06 00 00 7b 22 72 65 71 … (140 bytes)
```

## What happens next

The response `data` is the [room snapshot](../snapshot.md). Its header `peer_id` is the id assigned to you. It is always the first frame the server sends on an admitted connection.

Everyone already in the room receives [`PEER_JOINED`](../events/peer-joined.md). You do not receive your own.

## Errors

| `error_code` | When |
| --- | --- |
| `ROOM_NOT_FOUND` | Unknown code, a code replaced by [`ROTATE_INVITE_CODE`](rotate-invite-code.md), or the room is closed |
| `ROOM_NOT_READY` | The Master has not joined yet. Retry after a short delay |
| `ROOM_LOCKED` | The Master locked the room |
| `ROOM_FULL` | No free seat. Disconnected players still holding a seat count |
| `MATCH_ALREADY_STARTED` | The match has started |

A failed authentication sends the `0x06` response with header `peer_id = 0`, then closes the connection with code `1008`. Open a new connection to try again.

It can also fail with `INVALID_REQUEST`, `INVALID_FRAME`, `PACKET_TOO_LARGE` or `SERVICE_UNAVAILABLE`.

## Client notes

- Send the code exactly as received, including the number and the hyphen.
- Do not log the invite code.

---
[Protocol index](../../protocol.md) · [Framing](../framing.md) · [Errors](../errors.md)
