# `AUTH_JOIN` (`0x01`)

Join a room that Matchmaking allocated on this Relay.

| Property | Value |
| --- | --- |
| Opcode | `0x01` |
| Direction | Client → server |
| Who may send | A player holding a Matchmaking `join_token` |
| Room mode | Matchmaking |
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
    "join_token": "mm-join-token-p1"
  }
}
```

## Examples

**Client sends**

```text
frame      01 00 00 | {"request_id":1,"data":{"join_token":"mm-join-token-p1"}}
WebSocket  01 00 00 7b 22 72 65 71 75 65 73 74 5f 69 64 22 3a 31 2c 22 64 61 74 61 22 3a 7b 22 6a 6f 69 6e 5f 74 6f 6b 65 6e 22 3a 22 6d 6d 2d 6a 6f 69 6e 2d 74 6f 6b 65 6e 2d 70 31 22 7d 7d
TCP        00 00 00 3c 01 00 00 7b 22 72 65 71 75 65 73 74 5f 69 64 22 3a 31 2c 22 64 61 74 61 22 3a 7b 22 6a 6f 69 6e 5f 74 6f 6b 65 6e 22 3a 22 6d 6d 2d 6a 6f 69 6e 2d 74 6f 6b 65 6e 2d 70 31 22 7d 7d
KCP        01 00 00 7b 22 72 65 71 75 65 73 74 5f 69 64 22 3a 31 2c 22 64 61 74 61 22 3a 7b 22 6a 6f 69 6e 5f 74 6f 6b 65 6e 22 3a 22 6d 6d 2d 6a 6f 69 6e 2d 74 6f 6b 65 6e 2d 70 31 22 7d 7d
```

**Server answers**

```text
frame      06 00 01 | {"request_id":1,"action":"AUTH_JOIN","success":true,"error_code":null,"error_message":null,"data":{"room_id":"room-1","room_type":"matchmaking","stage":"waiting_for_players","peer_id":1,"master_peer_id":1,"players":[{"peer_id":1,"player_id":"p1","team":1,"connected":true}],"locked":false,"start_deadline_at":"2026-01-01T12:10:00.5Z","started_at":null,"reconnect_token":"Qm9ndXMtcmVjb25uZWN0LXRva2VuLWV4YW1wbGUt012"}}
WebSocket  06 00 01 7b 22 72 65 71 … (420 bytes)
TCP        00 00 01 a4 06 00 01 7b 22 72 65 71 … (4 + 420 bytes)
KCP        06 00 01 7b 22 72 65 71 … (420 bytes)
```

```json
{
  "request_id": 1,
  "action": "AUTH_JOIN",
  "success": true,
  "error_code": null,
  "error_message": null,
  "data": {
    "room_id": "room-1",
    "room_type": "matchmaking",
    "stage": "waiting_for_players",
    "peer_id": 1,
    "master_peer_id": 1,
    "players": [
      {
        "peer_id": 1,
        "player_id": "p1",
        "team": 1,
        "connected": true
      }
    ],
    "locked": false,
    "start_deadline_at": "2026-01-01T12:10:00.5Z",
    "started_at": null,
    "reconnect_token": "Qm9ndXMtcmVjb25uZWN0LXRva2VuLWV4YW1wbGUt012"
  }
}
```

**Failure: token already used**

```text
frame      06 00 00 | {"request_id":1,"action":"AUTH_JOIN","success":false,"error_code":"INVALID_TOKEN","error_message":"Invalid token.","data":null}
WebSocket  06 00 00 7b 22 72 65 71 … (130 bytes)
TCP        00 00 00 82 06 00 00 7b 22 72 65 71 … (4 + 130 bytes)
KCP        06 00 00 7b 22 72 65 71 … (130 bytes)
```

## What happens next

The response `data` is the [room snapshot](../snapshot.md). Its header `peer_id` is the id assigned to you. It is always the first frame the server sends on an admitted connection.

Then, in this order:

1. If this join fills the last human seat, the snapshot already says `stage: "in_match"`; the others receive [`PEER_JOINED`](../events/peer-joined.md) then [`MATCH_STARTED`](../events/match-started.md).
2. If the match has user data, you receive one [`USER_DATA`](../events/user-data.md) per player already in the room, then your own is sent to the whole room.
3. Others receive [`MASTER_ASSIGNED`](../events/master-assigned.md) if your join gave the room its Master.
4. If you are now the Master, queued [`RELAY_TO_MASTER`](relay-to-master.md) messages are delivered to you.

## Errors

| `error_code` | When |
| --- | --- |
| `INVALID_TOKEN` | Unknown, expired or already used token, or the room is gone |
| `MATCH_ALREADY_STARTED` | The match has already started |

A failed authentication sends the `0x06` response with header `peer_id = 0`, then closes the connection with code `1008`. Open a new connection to try again.

It can also fail with `INVALID_REQUEST`, `INVALID_FRAME`, `PACKET_TOO_LARGE` or `SERVICE_UNAVAILABLE`.

## Client notes

- The token comes from your Matchmaking result, together with `client_host` and `client_port`. `client_port` is the WebSocket port.
- The token is single-use. To come back after a drop, use [`RECONNECT`](reconnect.md).
- `master_peer_id` can be `null` here: the preferred Master has not joined yet.
- Do not log the token.

---
[Protocol index](../../protocol.md) · [Framing](../framing.md) · [Errors](../errors.md)
