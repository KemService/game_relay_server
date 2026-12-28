# Framing

Every Relay frame is one WebSocket binary message, one TCP message body, or one KCP message.

## Frame layout

```text
offset  size  field
0       1     opcode (u8)
1       2     peer_id (u16, big-endian)
3       ...   payload
```

The header is always 3 bytes. A shorter frame is `INVALID_FRAME`. The whole frame, header included, must not exceed `max_packet_size_bytes` from [`GET /api/protocols`](http/protocols.md) (default 65536).

## `peer_id`

| Direction | Frame | `peer_id` |
| --- | --- | --- |
| Client → server | JSON command | Must be `0`, otherwise `INVALID_FRAME` |
| Client → server | `PING` | Send `0` |
| Client → server | `RELAY_TO_PEER`, `RELAY_PEER_PRIVATE` | Target peer, non-zero |
| Client → server | `RELAY_TO_MASTER`, `RELAY_BROADCAST`, `RELAY_MULTICAST` | Ignored |
| Server → client | Response `0x06` | Your peer id, or `0` when authentication fails |
| Server → client | Events, pong | `0` |
| Server → client | Relayed gameplay | Sender's peer id, written by the server |

Peer ids are per room, start at 1, increase, and are not reused while the room lives.

## JSON commands

The payload is UTF-8 JSON:

```json
{ "request_id": 1, "data": {} }
```

- The payload must be a JSON object, nested at most 16 levels.
- `request_id` is an integer from `1` to `4294967295`. `0`, negatives, strings and floats are `INVALID_REQUEST`. The server does not require it to be unique, but use a new one each time so you can match responses.
- `data` is required and must be an object.
- Unknown fields next to `request_id` and `data` are ignored. Unknown fields inside `data` are rejected.
- A repeated `request_id` or `data` key is `INVALID_REQUEST`.
- String limits count **UTF-8 bytes**.

## Responses

Every JSON command gets one `0x06` response. Gameplay frames get one only when they fail.

| Field | Type | Meaning |
| --- | --- | --- |
| `request_id` | integer or `null` | Copied from the command; `null` for gameplay, ping and unreadable input |
| `action` | string or `null` | Command name such as `AUTH_JOIN`; `null` if the opcode is unknown |
| `success` | boolean | Outcome |
| `error_code` | string or `null` | See [errors](errors.md). Match on this |
| `error_message` | string or `null` | English text for logs |
| `data` | object or `null` | Result |

| Successful command | `data` |
| --- | --- |
| `AUTH_JOIN`, `JOIN_DIRECT_MASTER`, `JOIN_DIRECT_GUEST`, `RECONNECT` | [Room snapshot](snapshot.md) |
| `START_MATCH` | `{ "started_at": "…" }` |
| `ROTATE_INVITE_CODE` | `{ "invite_code": "…" }` |
| All others | `null` |

## Example: command and response

**Client sends**

```text
frame      18 00 00 | {"request_id":4,"data":{}}
WebSocket  18 00 00 7b 22 72 65 71 75 65 73 74 5f 69 64 22 3a 34 2c 22 64 61 74 61 22 3a 7b 7d 7d
TCP        00 00 00 1d 18 00 00 7b 22 72 65 71 75 65 73 74 5f 69 64 22 3a 34 2c 22 64 61 74 61 22 3a 7b 7d 7d
KCP        18 00 00 7b 22 72 65 71 75 65 73 74 5f 69 64 22 3a 34 2c 22 64 61 74 61 22 3a 7b 7d 7d
```

**Server answers**

```text
frame      06 00 01 | {"request_id":4,"action":"LOCK_ROOM","success":true,"error_code":null,"error_message":null,"data":null}
WebSocket  06 00 01 7b 22 72 65 71 … (106 bytes)
TCP        00 00 00 6a 06 00 01 7b 22 72 65 71 … (4 + 106 bytes)
KCP        06 00 01 7b 22 72 65 71 … (106 bytes)
```

## Ordering

- The response to a command arrives before the events that command causes on your own connection.
- The join snapshot is the first frame after authentication.
- Frames on one connection arrive in the order the server queued them.

## Times

Times are RFC 3339 UTC strings with up to 9 fraction digits, for example `2026-01-01T12:00:00.123456789Z`. Check that your date parser accepts them.

## Tokens and codes

Relay tokens are 43 characters of URL-safe Base64 (`A-Z a-z 0-9 - _`). Matchmaking join tokens are chosen by Matchmaking (up to 1024 bytes). Invite codes look like `{number}-{4 characters}` from `ABCDEFGHJKLMNPQRSTUVWXYZ23456789`. Do not log any of them.

## Connection phases

```mermaid
stateDiagram-v2
    [*] --> Connected
    Connected --> Admitted: auth command succeeds
    Connected --> Closed: auth fails (1008) or times out
    Admitted --> Closed: leave, kick, room closed, violation
```

The first frame must be [`AUTH_JOIN`](commands/auth-join.md), [`JOIN_DIRECT_MASTER`](commands/join-direct-master.md), [`JOIN_DIRECT_GUEST`](commands/join-direct-guest.md) or [`RECONNECT`](commands/reconnect.md). Anything else is `NOT_AUTHENTICATED`. Sending one of these again after admission is `INVALID_REQUEST`. You have 10 seconds (default) to send it.

---
[Protocol index](../protocol.md) · [Integration guide](../integration.md)
