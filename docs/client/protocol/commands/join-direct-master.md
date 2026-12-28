# `JOIN_DIRECT_MASTER` (`0x02`)

The creator of a Direct room joins it and becomes Master.

| Property | Value |
| --- | --- |
| Opcode | `0x02` |
| Direction | Client → server |
| Who may send | The client that called [`POST /api/rooms/direct`](../http/create-direct-room.md) |
| Room mode | Direct |
| Phase | First frame of a connection only |
| Header `peer_id` | `0` (required) |

## Request

JSON command: `{ "request_id": <u32>, "data": { … } }`. See [framing](../framing.md#json-commands).

| Field in `data` | Type | Required | Limit |
| --- | --- | --- | --- |
| `join_token` | string | yes | 1 to 1024 bytes |

```json
{
  "request_id": 1,
  "data": {
    "join_token": "Qm9ndXMtam9pbi10b2tlbi1leGFtcGxlLW9ubHkt012"
  }
}
```

## Examples

**Client sends**

```text
frame      02 00 00 | {"request_id":1,"data":{"join_token":"Qm9ndXMtam9pbi10b2tlbi1leGFtcGxlLW9ubHkt012"}}
WebSocket  02 00 00 7b 22 72 65 71 75 65 73 74 5f 69 64 22 3a 31 2c 22 64 61 74 61 22 3a 7b 22 6a 6f 69 6e 5f 74 6f 6b 65 6e 22 3a 22 51 6d 39 6e 64 58 4d 74 61 6d 39 70 62 69 31 30 62 32 74 6c 62 69 31 6c 65 47 46 74 63 47 78 6c 4c 57 39 75 62 48 6b 74 30 31 32 22 7d 7d
TCP        00 00 00 57 02 00 00 7b 22 72 65 71 75 65 73 74 5f 69 64 22 3a 31 2c 22 64 61 74 61 22 3a 7b 22 6a 6f 69 6e 5f 74 6f 6b 65 6e 22 3a 22 51 6d 39 6e 64 58 4d 74 61 6d 39 70 62 69 31 30 62 32 74 6c 62 69 31 6c 65 47 46 74 63 47 78 6c 4c 57 39 75 62 48 6b 74 30 31 32 22 7d 7d
KCP        02 00 00 7b 22 72 65 71 75 65 73 74 5f 69 64 22 3a 31 2c 22 64 61 74 61 22 3a 7b 22 6a 6f 69 6e 5f 74 6f 6b 65 6e 22 3a 22 51 6d 39 6e 64 58 4d 74 61 6d 39 70 62 69 31 30 62 32 74 6c 62 69 31 6c 65 47 46 74 63 47 78 6c 4c 57 39 75 62 48 6b 74 30 31 32 22 7d 7d
```

**Server answers**

```text
frame      06 00 01 | {"request_id":1,"action":"JOIN_DIRECT_MASTER","success":true,"error_code":null,"error_message":null,"data":{"room_id":"room-1","room_type":"direct","stage":"waiting_for_players","peer_id":1,"master_peer_id":1,"players":[{"peer_id":1,"player_id":null,"team":null,"connected":true}],"locked":false,"start_deadline_at":"2026-01-01T12:10:00.5Z","started_at":null,"invite_code":"1-872A","reconnect_token":"Qm9ndXMtcmVjb25uZWN0LXRva2VuLWV4YW1wbGUt012"}}
WebSocket  06 00 01 7b 22 72 65 71 … (450 bytes)
TCP        00 00 01 c2 06 00 01 7b 22 72 65 71 … (4 + 450 bytes)
KCP        06 00 01 7b 22 72 65 71 … (450 bytes)
```

```json
{
  "request_id": 1,
  "action": "JOIN_DIRECT_MASTER",
  "success": true,
  "error_code": null,
  "error_message": null,
  "data": {
    "room_id": "room-1",
    "room_type": "direct",
    "stage": "waiting_for_players",
    "peer_id": 1,
    "master_peer_id": 1,
    "players": [
      {
        "peer_id": 1,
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

**Failure: wrong token**

```text
frame      06 00 00 | {"request_id":1,"action":"JOIN_DIRECT_MASTER","success":false,"error_code":"INVALID_TOKEN","error_message":"Invalid token.","data":null}
WebSocket  06 00 00 7b 22 72 65 71 … (139 bytes)
TCP        00 00 00 8b 06 00 00 7b 22 72 65 71 … (4 + 139 bytes)
KCP        06 00 00 7b 22 72 65 71 … (139 bytes)
```

## What happens next

The response `data` is the [room snapshot](../snapshot.md). Its header `peer_id` is the id assigned to you. It is always the first frame the server sends on an admitted connection. You are `peer_id` 1 and `master_peer_id` is your own id. No [`MASTER_ASSIGNED`](../events/master-assigned.md) event is sent to you.

From now on guests can join with the invite code, and the room's start timer runs (default 600 seconds).

## Errors

| `error_code` | When |
| --- | --- |
| `INVALID_TOKEN` | Unknown or used token, or the room closed because the token expired (default 60 seconds) |

A failed authentication sends the `0x06` response with header `peer_id = 0`, then closes the connection with code `1008`. Open a new connection to try again.

It can also fail with `INVALID_REQUEST`, `INVALID_FRAME`, `PACKET_TOO_LARGE` or `SERVICE_UNAVAILABLE`.

## Client notes

- The token is single-use.
- Share `invite_code`, never `join_token`.
- Store `reconnect_token`.

---
[Protocol index](../../protocol.md) · [Framing](../framing.md) · [Errors](../errors.md)
