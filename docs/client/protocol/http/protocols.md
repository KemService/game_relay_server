# `GET /api/protocols`

Discover which transports accept connections right now, and their ports.

## Request

```http
GET /api/protocols HTTP/1.1
Host: <relay-host>:7778
```

## Response

With all three transports enabled:

```http
HTTP/1.1 200 OK
Content-Type: application/json
```

```json
{
  "success": true,
  "error_code": null,
  "error_message": null,
  "data": {
    "direct_rooms_enabled": true,
    "matchmaking_enabled": true,
    "max_packet_size_bytes": 65536,
    "protocols": [
      {
        "name": "ws",
        "path": "/ws",
        "port": 7780,
        "secure": false,
        "subprotocol": "relay.v1"
      },
      {
        "name": "tcp",
        "port": 7777,
        "secure": false,
        "subprotocol": "relay.v1"
      },
      {
        "name": "kcp",
        "port": 7779,
        "secure": false,
        "subprotocol": "relay.v1"
      }
    ]
  }
}
```

| Field | Type | Meaning |
| --- | --- | --- |
| `direct_rooms_enabled` | boolean | You may create Direct rooms |
| `matchmaking_enabled` | boolean | This server can receive matches from Matchmaking |
| `max_packet_size_bytes` | integer | Largest Relay frame you may send (default 65536; the operator can change it) |
| `protocols[].name` | string | `ws`, `tcp` or `kcp` |
| `protocols[].path` | string | WebSocket path. Absent for `tcp` and `kcp` |
| `protocols[].port` | integer | Port to dial (UDP for `kcp`) |
| `protocols[].secure` | boolean | `true`: use `wss://`. Always `false` for `tcp` and `kcp` |
| `protocols[].subprotocol` | string | Protocol version, `relay.v1` |

- There is no host name in the response. Use the one you called, or `client_host` from Matchmaking.
- Only transports that accept connections are listed, so the list can be empty. Do not rely on its order.
- An operator can switch a transport off or pause connections at any time. After a failed connect, ask again.

## Errors

A wrong method is `405` with `INVALID_REQUEST`.

---
[Protocol index](../../protocol.md) · [Integration guide](../../integration.md)
