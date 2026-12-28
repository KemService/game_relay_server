# `GET /healthz`

Liveness check on the public HTTP port (default `7778`). No body, no authentication.

## Request

```http
GET /healthz HTTP/1.1
Host: <relay-host>:7778
```

## Response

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
    "status": "ok"
  }
}
```

A `200` only says the process answers. To know whether you can connect, use [`GET /api/protocols`](protocols.md).

## Errors

A wrong method is `405`, an unknown path `404`, both with `INVALID_REQUEST`.

---
[Protocol index](../../protocol.md) · [Integration guide](../../integration.md)
