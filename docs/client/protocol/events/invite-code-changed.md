# `INVITE_CODE_CHANGED` (`0x1C`)

A Direct room has a new invite code.

| Property | Value |
| --- | --- |
| Opcode | `0x1C` |
| Direction | Server → client |
| Header `peer_id` | `0` |
| Sent when | [`ROTATE_INVITE_CODE`](../commands/rotate-invite-code.md) succeeds |
| Recipients | Every connected peer, including the Master |

## Fields

The payload is JSON `{ "data": { … } }`. There is no `request_id` and no reply is expected.

| Field in `data` | Type | Meaning |
| --- | --- | --- |
| `invite_code` | string | The new code |

## Examples

**New code**

```text
frame      1c 00 00 | {"data":{"invite_code":"2-RYDH"}}
WebSocket  1c 00 00 7b 22 64 61 74 61 22 3a 7b 22 69 6e 76 69 74 65 5f 63 6f 64 65 22 3a 22 32 2d 52 59 44 48 22 7d 7d
TCP        00 00 00 24 1c 00 00 7b 22 64 61 74 61 22 3a 7b 22 69 6e 76 69 74 65 5f 63 6f 64 65 22 3a 22 32 2d 52 59 44 48 22 7d 7d
KCP        1c 00 00 7b 22 64 61 74 61 22 3a 7b 22 69 6e 76 69 74 65 5f 63 6f 64 65 22 3a 22 32 2d 52 59 44 48 22 7d 7d
```

```json
{
  "data": {
    "invite_code": "2-RYDH"
  }
}
```

## What the client should do

- Replace the code you show. The old one no longer works.

---
[Protocol index](../../protocol.md) · [Framing](../framing.md) · [Errors](../errors.md)
