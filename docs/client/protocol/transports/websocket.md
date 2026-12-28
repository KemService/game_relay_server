# WebSocket transport

The default transport, and the only one browsers (including WebGL builds) can use. Matchmaking results point to it.

## Discover

Use the `ws` entry of [`GET /api/protocols`](../http/protocols.md): `port`, `path` (`/ws`) and `secure`. The default port is `7780`, separate from the HTTP API.

## Connect

`ws://<host>:<port>/ws`, or `wss://` when `secure` is `true`, offering subprotocol `relay.v1`.

```http
GET /ws HTTP/1.1
Host: <relay-host>:7780
Upgrade: websocket
Connection: Upgrade
Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==
Sec-WebSocket-Version: 13
Sec-WebSocket-Protocol: relay.v1
```

```http
HTTP/1.1 101 Switching Protocols
Upgrade: websocket
Connection: Upgrade
Sec-WebSocket-Accept: s3pPLMBiTxaQ9kYGzzhZRbK+xOo=
Sec-WebSocket-Protocol: relay.v1
```

A refused handshake returns the JSON envelope:

```json
{ "success": false, "error_code": "UNSUPPORTED_VERSION", "error_message": "A supported WebSocket subprotocol is required.", "data": null }
```

| Status | `error_code` | Cause |
| --- | --- | --- |
| `400` | `UNSUPPORTED_VERSION` | `relay.v1` not offered |
| `400` | `INVALID_REQUEST` | Not a WebSocket upgrade |
| `403` | `INVALID_REQUEST` | `Origin` not allowed |
| `404` | `INVALID_REQUEST` | WebSocket is switched off |
| `503` | `SERVICE_UNAVAILABLE` | Paused, stopped or full |

Native clients may omit `Origin`. Browsers always send it; the operator must allow your game's origin.

## Messages

- One binary message is one [frame](../framing.md). No length prefix.
- A text message is `INVALID_FRAME`.
- Maximum message size is `max_packet_size_bytes`.

## Keepalive

- The server sends a WebSocket ping every 15 seconds (default). Most libraries answer automatically.
- A connection with no inbound traffic for 45 seconds (default) is closed with `1008`.
- [`PING`](../commands/ping.md) is optional, for measuring latency.

## Leaving and dropping

| You do | Effect |
| --- | --- |
| Close with code `1000`, or a close frame without a code | You leave. Lobby: seat freed at once. Match: seat kept until the room closes |
| Close with another code, or the socket breaks | Seat reserved for [reconnect](../commands/reconnect.md). Lobby: default 15 seconds. Match: until the room closes |

Some libraries or platforms send `1000` when the app is suspended or the object is destroyed. In the lobby, close with another code if you want to come back.

## Exchange on the wire

**1. Client → server: authenticate**

```text
frame      02 00 00 | {"request_id":1,"data":{"join_token":"Qm9ndXMtam9pbi10b2tlbi1leGFtcGxlLW9ubHkt012"}}
WebSocket  02 00 00 7b 22 72 65 71 75 65 73 74 5f 69 64 22 3a 31 2c 22 64 61 74 61 22 3a 7b 22 6a 6f 69 6e 5f 74 6f 6b 65 6e 22 3a 22 51 6d 39 6e 64 58 4d 74 61 6d 39 70 62 69 31 30 62 32 74 6c 62 69 31 6c 65 47 46 74 63 47 78 6c 4c 57 39 75 62 48 6b 74 30 31 32 22 7d 7d
TCP        00 00 00 57 02 00 00 7b 22 72 65 71 75 65 73 74 5f 69 64 22 3a 31 2c 22 64 61 74 61 22 3a 7b 22 6a 6f 69 6e 5f 74 6f 6b 65 6e 22 3a 22 51 6d 39 6e 64 58 4d 74 61 6d 39 70 62 69 31 30 62 32 74 6c 62 69 31 6c 65 47 46 74 63 47 78 6c 4c 57 39 75 62 48 6b 74 30 31 32 22 7d 7d
KCP        02 00 00 7b 22 72 65 71 75 65 73 74 5f 69 64 22 3a 31 2c 22 64 61 74 61 22 3a 7b 22 6a 6f 69 6e 5f 74 6f 6b 65 6e 22 3a 22 51 6d 39 6e 64 58 4d 74 61 6d 39 70 62 69 31 30 62 32 74 6c 62 69 31 6c 65 47 46 74 63 47 78 6c 4c 57 39 75 62 48 6b 74 30 31 32 22 7d 7d
```

**2. Server → client: snapshot**

```text
frame      06 00 01 | {"request_id":1,"action":"JOIN_DIRECT_MASTER","success":true,"error_code":null,"error_message":null,"data":{"room_id":"room-1","room_type":"direct","stage":"waiting_for_players","peer_id":1,"master_peer_id":1,"players":[{"peer_id":1,"player_id":null,"team":null,"connected":true}],"locked":false,"start_deadline_at":"2026-01-01T12:10:00.5Z","started_at":null,"invite_code":"1-872A","reconnect_token":"Qm9ndXMtcmVjb25uZWN0LXRva2VuLWV4YW1wbGUt012"}}
WebSocket  06 00 01 7b 22 72 65 71 … (450 bytes)
TCP        00 00 01 c2 06 00 01 7b 22 72 65 71 … (4 + 450 bytes)
KCP        06 00 01 7b 22 72 65 71 … (450 bytes)
```

**3. Server → client: a guest joined**

```text
frame      10 00 00 | {"data":{"peer_id":2,"player_id":null,"team":null,"reason":"joined"}}
WebSocket  10 00 00 7b 22 64 61 74 61 22 3a 7b 22 70 65 65 72 5f 69 64 22 3a 32 2c 22 70 6c 61 79 65 72 5f 69 64 22 3a 6e 75 6c 6c 2c 22 74 65 61 6d 22 3a 6e 75 6c 6c 2c 22 72 65 61 73 6f 6e 22 3a 22 6a 6f 69 6e 65 64 22 7d 7d
TCP        00 00 00 48 10 00 00 7b 22 64 61 74 61 22 3a 7b 22 70 65 65 72 5f 69 64 22 3a 32 2c 22 70 6c 61 79 65 72 5f 69 64 22 3a 6e 75 6c 6c 2c 22 74 65 61 6d 22 3a 6e 75 6c 6c 2c 22 72 65 61 73 6f 6e 22 3a 22 6a 6f 69 6e 65 64 22 7d 7d
KCP        10 00 00 7b 22 64 61 74 61 22 3a 7b 22 70 65 65 72 5f 69 64 22 3a 32 2c 22 70 6c 61 79 65 72 5f 69 64 22 3a 6e 75 6c 6c 2c 22 74 65 61 6d 22 3a 6e 75 6c 6c 2c 22 72 65 61 73 6f 6e 22 3a 22 6a 6f 69 6e 65 64 22 7d 7d
```

**4. Client → server: gameplay broadcast**

```text
frame      22 00 00 | "hi"
WebSocket  22 00 00 68 69
TCP        00 00 00 05 22 00 00 68 69
KCP        22 00 00 68 69
```

## Client sketch

```js
const ws = new WebSocket(`ws://${host}:${port}/ws`, "relay.v1");
ws.binaryType = "arraybuffer";

function send(opcode, peerId, payload) {          // payload: Uint8Array
  const frame = new Uint8Array(3 + payload.length);
  frame[0] = opcode;
  new DataView(frame.buffer).setUint16(1, peerId); // big-endian
  frame.set(payload, 3);
  ws.send(frame);
}

let requestId = 0;
function command(opcode, data) {
  requestId += 1;
  send(opcode, 0, new TextEncoder().encode(JSON.stringify({ request_id: requestId, data })));
  return requestId;
}

ws.onopen = () => command(0x03, { invite_code });
ws.onmessage = ({ data }) => {
  const view = new DataView(data);
  dispatch(view.getUint8(0), view.getUint16(1), new Uint8Array(data, 3));
};
ws.onclose = ({ code }) => onClosed(code);
```

---
[Protocol index](../../protocol.md) · [Framing](../framing.md) · [Errors](../errors.md)
