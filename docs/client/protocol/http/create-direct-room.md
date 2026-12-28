# `POST /api/rooms/direct`

Create a Direct room. The caller becomes its Master by joining with the returned `join_token`.

## Request

```http
POST /api/rooms/direct HTTP/1.1
Host: <relay-host>:7778
Content-Type: application/json

{ "max_players": 3 }
```

| Field | Type | Required | Meaning |
| --- | --- | --- | --- |
| `max_players` | integer | no | Seats in the room. `0` or omitted uses the server's per-room maximum (default 16). Larger values are refused |

The body must be a JSON object of at most 4096 bytes with no other fields. Send `{}` for the defaults.

## Response

```http
HTTP/1.1 201 Created
Content-Type: application/json
```

```json
{
  "success": true,
  "error_code": null,
  "error_message": null,
  "data": {
    "room_id": "room-1",
    "invite_code": "1-872A",
    "join_token": "Qm9ndXMtam9pbi10b2tlbi1leGFtcGxlLW9ubHkt012",
    "token_ttl_seconds": 60
  }
}
```

| Field in `data` | Meaning |
| --- | --- |
| `room_id` | Room identifier |
| `invite_code` | Give this to guests |
| `join_token` | Secret. Only the Master uses it, once, in [`JOIN_DIRECT_MASTER`](../commands/join-direct-master.md) |
| `token_ttl_seconds` | The Master must join within this time (default 60), or the room closes |

## Errors

```http
HTTP/1.1 400 Bad Request
Content-Type: application/json
```

```json
{
  "success": false,
  "error_code": "INVALID_REQUEST",
  "error_message": "Invalid request.",
  "data": null
}
```

| Status | `error_code` | When |
| --- | --- | --- |
| `400` | `INVALID_REQUEST` | Bad body or content type, unknown field, or `max_players` above the maximum |
| `409` | `DIRECT_ROOMS_DISABLED` | Direct rooms are turned off |
| `409` | `SERVER_FULL` | No capacity for another room |
| `429` | `RATE_LIMITED` | More than 120 creations per second on the whole server. Retry after a second |
| `503` | `SERVICE_UNAVAILABLE` | Server paused, stopped or busy |

---
[Protocol index](../../protocol.md) · [Integration guide](../../integration.md)
