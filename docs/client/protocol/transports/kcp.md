# KCP transport

Reliable, ordered messages over UDP using plain [KCP](https://github.com/skywind3000/kcp): no extra header, handshake or encryption.

## Discover

Use the `kcp` entry of [`GET /api/protocols`](../http/protocols.md). Default port `7779` (UDP). It is off unless the operator enables it.

## Open a session

1. Create a KCP control block with a random non-zero `conv` (`u32`).
2. Apply the settings below.
3. Send your authentication frame as the first message.

There is no connect step. The server creates the session when it receives the first data segment (`sn = 0`) and identifies it by your UDP address and `conv`. If KCP is off, paused or full, nothing answers, so set your own timeout.

## Settings

Server defaults. The operator can change them; clients should match.

| Setting | Value | Library call |
| --- | --- | --- |
| Mode | message (not stream) | `stream = 0` |
| MTU | 1400 | `ikcp_setmtu(kcp, 1400)` |
| Windows | 128 / 128 | `ikcp_wndsize(kcp, 128, 128)` |
| No delay | nodelay 1, interval 10 ms, resend 2, no congestion control | `ikcp_nodelay(kcp, 1, 10, 2, 1)` |

Call `ikcp_update` about every 10 ms (or as `ikcp_check` says) for as long as the session lives, and feed every datagram to `ikcp_input`.

## Messages

| Message length | Body | Meaning |
| --- | --- | --- |
| `1` | any byte | Keepalive (the server sends `00`) |
| `2` | `u16` big-endian | [Close code](../errors.md#close-codes) |
| `3` or more | one Relay frame | [Framing](../framing.md) |

No length prefix: `ikcp_recv` returns one whole message. A message is split into at most 127 fragments.

## Keepalive

- The server sends a 1-byte message every 15 seconds (default). Answer with 1 byte.
- With no inbound traffic for 45 seconds (default) the server ends the session with `1008`.

## Leaving and dropping

| You do | Effect |
| --- | --- |
| Send close `03 E8` (`1000`), keep updating until acknowledged | You leave. Lobby: seat freed. Match: seat kept until the room closes |
| Send another close code, such as `03 E9` (`1001`) | Seat reserved, noticed at once |
| Just close the UDP socket | Seat reserved, but noticed only after the idle timeout |

UDP has no disconnect notice. Until the server notices a silent drop, [`RECONNECT`](../commands/reconnect.md) returns `INVALID_TOKEN`; retry for about a minute. If your address changes (Wi-Fi to mobile data), open a new session with a new `conv` and send `RECONNECT`.

## On the wire

A real [`PING`](../commands/ping.md) datagram. KCP header integers are **little-endian**; your library handles them. The Relay frame inside stays big-endian.

```text
4d 3c 2b 1a 51 00 80 00 0d 33 00 00 06 00 00 00 0c 00 00 00 0b 00 00 00 30 00 00 00 00 00 00 00 00 00 2a
```

| Bytes | Hex | Field | Value |
| --- | --- | --- | --- |
| 0..4 | `4d 3c 2b 1a` | `conv` | `0x1A2B3C4D` |
| 4 | `51` | `cmd` | 81 = `IKCP_CMD_PUSH` |
| 5 | `00` | `frg` | 0 (last or only fragment) |
| 6..8 | `80 00` | `wnd` | 128 |
| 8..12 | `0d 33 00 00` | `ts` | 13069 |
| 12..16 | `06 00 00 00` | `sn` | 6 |
| 16..20 | `0c 00 00 00` | `una` | 12 |
| 20..24 | `0b 00 00 00` | `len` | 11 |
| 24..35 | `30 00 00 00 00 00 00 00 00 00 2a` | data | the Relay frame |

The server acknowledges with a 24-byte segment (`cmd` 82, `len` 0).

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

```c
ikcpcb *kcp = ikcp_create(random_nonzero_u32(), socket);
kcp->output = udp_send;
ikcp_setmtu(kcp, 1400);
ikcp_wndsize(kcp, 128, 128);
ikcp_nodelay(kcp, 1, 10, 2, 1);
ikcp_send(kcp, auth_frame, auth_len);

/* every 10 ms */
while ((n = udp_recv(socket, datagram)) > 0)
    ikcp_input(kcp, datagram, n);
ikcp_update(kcp, now_ms());
while ((n = ikcp_recv(kcp, message, sizeof message)) > 0) {
    if (n == 1)      ikcp_send(kcp, "\0", 1);                      /* keepalive */
    else if (n == 2) server_closed(be16(message));
    else             dispatch(message[0], be16(message + 1), message + 3, n - 3);
}
```

Size `message` for `max_packet_size_bytes`.

---
[Protocol index](../../protocol.md) · [Framing](../framing.md) · [Errors](../errors.md)
