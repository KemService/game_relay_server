# TCP transport

Raw TCP with length-prefixed messages. No handshake, no HTTP, no TLS.

## Discover

Use the `tcp` entry of [`GET /api/protocols`](../http/protocols.md). Default port `7777`. It is off unless the operator enables it.

## Connect

Open a TCP connection and send an authentication frame within 10 seconds (default). The server sends nothing first. When it is paused, stopped or full it closes the connection without any message.

## Message format

```text
offset  size    field
0       4       length (u32, big-endian; does not count these 4 bytes)
4       length  body
```

| `length` | Body | Meaning |
| --- | --- | --- |
| `0` | empty | Keepalive |
| `1` | 1 byte | `INVALID_FRAME` |
| `2` | `u16` big-endian | [Close code](../errors.md#close-codes) |
| `3` or more | one Relay frame | [Framing](../framing.md) |

A `length` above the packet limit closes the connection (`1009`).

## Reassembly

TCP is a byte stream: one read can return half a message or several. Always read exactly 4 bytes, then exactly `length` bytes.

```text
buffer += bytes from socket
while buffer.size >= 4:
    length = u32_be(buffer[0..4])
    if length > max_packet_size: close; stop
    if buffer.size < 4 + length: break
    body = buffer[4 .. 4+length]; remove the first 4+length bytes
    if length == 0:    send(00 00 00 00)                 # answer keepalive
    elif length == 2:  server_closed(u16_be(body))
    else:              dispatch(body[0], u16_be(body[1..3]), body[3..])
```

## Keepalive

- The server sends `00 00 00 00` every 15 seconds (default). Answer each with `00 00 00 00`.
- With no inbound traffic for 45 seconds (default) the server closes with `1008`.

## Leaving and dropping

| You send | Then | Effect |
| --- | --- | --- |
| `00 00 00 02 03 e8` (close `1000`) | close the socket | You leave. Lobby: seat freed. Match: seat kept until the room closes |
| `00 00 00 02 03 e9` (any other code) | close the socket | Seat reserved, noticed at once |
| nothing | close the socket | Seat reserved |

When the server closes, it sends the 2-byte close message and then closes the socket, for example `00 00 00 02 0f a0` for a kick (`4000`).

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

## Client notes

- Disable Nagle's algorithm (`TCP_NODELAY`) so small input packets are not delayed.
- Write each prefix and body in one call.
- Traffic is not encrypted unless a TLS proxy sits in front. Then use TLS on the client with the same message format.

---
[Protocol index](../../protocol.md) · [Framing](../framing.md) · [Errors](../errors.md)
