# Giao thức & API — game_relay_server

> Tài liệu này là đặc tả **chính xác từng byte** của giao thức nhị phân giữa Game Client (Unity) và `game_relay_server`, cùng toàn bộ HTTP API.
> Kiến trúc và hành vi phòng nằm ở `docs/DESIGN.md`.

## Mục lục

1. [Khung tin nhị phân (Binary Frame)](#1-khung-tin-nhị-phân-binary-frame)
2. [Kiểu dữ liệu trong payload](#2-kiểu-dữ-liệu-trong-payload)
3. [Opcode](#3-opcode)
   - 3.1 [Bảng opcode tổng hợp](#31-bảng-opcode-tổng-hợp)
   - 3.2 [Bắt tay / xác thực](#32-bắt-tay--xác-thực)
   - 3.3 [Sự kiện vòng đời phòng](#33-sự-kiện-vòng-đời-phòng)
   - 3.4 [Relay dữ liệu](#34-relay-dữ-liệu)
   - 3.5 [Keepalive / đo RTT](#35-keepalive--đo-rtt)
   - 3.6 [ERROR & bảng mã lỗi](#36-error--bảng-mã-lỗi)
   - 3.7 [Bảng reason](#37-bảng-reason)
   - 3.8 [Bảng tổng hợp các trường hợp reconnect](#38-bảng-tổng-hợp-các-trường-hợp-reconnect)
4. [Public HTTP API](#4-public-http-api)
5. [Internal HTTP API (cho game_matchmaking_server)](#5-internal-http-api-cho-game_matchmaking_server)
6. [Lời gọi ra game_matchmaking_server](#6-lời-gọi-ra-game_matchmaking_server)
7. [Ví dụ khung tin dạng hex](#7-ví-dụ-khung-tin-dạng-hex)
8. [Gợi ý hiện thực phía Unity C#](#8-gợi-ý-hiện-thực-phía-unity-c)

---

## 1. Khung tin nhị phân (Binary Frame)

- Mọi gói tin giữa client và server là **một khung tin nhị phân (relay frame)**.
- Trên WebSocket (Phase 1): **mỗi WebSocket binary message chứa đúng 1 relay frame**. WebSocket text message → server trả `ERROR INVALID_FRAME` và đóng kết nối.
- Trên TCP/KCP (Phase 2): cùng relay frame này, đặt sau một **length prefix `u32` big-endian** (độ dài của relay frame) để tách khung trên luồng byte.
- **Mọi số nguyên nhiều byte đều là big-endian (network byte order).**

### 1.1. Header cố định 4 byte

```text
 Offset  Size  Type  Field     Mô tả
 ------  ----  ----  --------  -----------------------------------------------------
 0       1     u8    version   Phiên bản giao thức. Hiện tại = 0x01.
 1       1     u8    opcode    Mã lệnh (xem mục 3).
 2       2     u16   peer_id   Ý nghĩa tùy opcode (xem cột "peer_id" ở bảng 3.1).
                               0 = không có / không áp dụng.
 4       ...   bytes payload   Nội dung tùy opcode, có thể rỗng.
```

Sơ đồ bit:

```text
 0                   1                   2                   3
 0 1 2 3 4 5 6 7 8 9 0 1 2 3 4 5 6 7 8 9 0 1 2 3 4 5 6 7 8 9 0 1
+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+
|  version (u8) |  opcode (u8)  |          peer_id (u16, BE)     | payload ...
+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+
```

Quy tắc kiểm tra khung:

| Điều kiện | Xử lý |
|---|---|
| Khung ngắn hơn 4 byte | `ERROR INVALID_FRAME`, đóng kết nối. |
| `version != 0x01` | `ERROR UNSUPPORTED_VERSION`, đóng kết nối. |
| `opcode` không có trong bảng | `ERROR INVALID_FRAME`, đóng kết nối. |
| Tổng kích thước khung > `MAX_PACKET_SIZE_BYTES` | `ERROR PACKET_TOO_LARGE`, đóng kết nối. |
| Payload sai định dạng hoặc thừa byte so với đặc tả opcode | `ERROR INVALID_FRAME` (không đóng kết nối, trừ khi xảy ra trước khi xác thực → đóng). |
| Client gửi opcode chỉ dành cho server (`AUTH_OK`, `PEER_JOINED`, ...) | `ERROR INVALID_FRAME`. |
| Gửi opcode bất kỳ trừ gói xác thực và `PING` khi **chưa xác thực** | `ERROR NOT_AUTHENTICATED`, đóng kết nối. |
| Gửi gói xác thực lần thứ hai trên cùng kết nối | `ERROR INVALID_FRAME`, đóng kết nối. |

---

## 2. Kiểu dữ liệu trong payload

| Kiểu | Kích thước | Mô tả |
|---|---|---|
| `u8` | 1 | Số nguyên không dấu. |
| `u16` | 2 | Big-endian. |
| `u32` | 4 | Big-endian. |
| `u64` | 8 | Big-endian. |
| `str` | 2 + N | `u16` độ dài tính bằng **byte**, theo sau là N byte UTF-8. Chuỗi rỗng = `00 00`. |
| `bytes` | phần còn lại | Dữ liệu game mờ, kéo dài tới hết khung. |

Giới hạn chuỗi: `join_token` và `reconnect_token` dài đúng 43 ký tự ASCII (base64url không padding); `room_id` tối đa 64 byte. Chuỗi vượt giới hạn → `ERROR INVALID_FRAME`.

Định dạng token: 32 byte ngẫu nhiên mã hóa base64url không padding → 43 ký tự `[A-Za-z0-9_-]` (khớp định dạng `join_token` của `game_matchmaking_server`).

---

## 3. Opcode

Ký hiệu hướng: `C→S` client gửi server, `S→C` server gửi client.

### 3.1. Bảng opcode tổng hợp

| Opcode | Tên | Hướng | `peer_id` trong header | Payload |
|---|---|---|---|---|
| `0x01` | `AUTH_JOIN` | C→S | `0` | `str join_token` |
| `0x02` | `CREATE_ROOM` | C→S | `0` | `u16 max_players` |
| `0x03` | `JOIN_ROOM` | C→S | `0` | `str room_id` |
| `0x04` | `RECONNECT` | C→S | `0` | `str reconnect_token` |
| `0x05` | `AUTH_OK` | S→C | `peer_id` của người nhận | xem 3.2.5 |
| `0x10` | `PEER_JOINED` | S→C | `peer_id` của peer vào/reconnect | `u8 team`, `u8 reason`, `str user_id` |
| `0x11` | `PEER_LEFT` | S→C | `peer_id` của peer rời | `u8 reason` |
| `0x12` | `MASTER_ASSIGNED` | S→C | `master_peer_id` | `u8 reason` |
| `0x13` | `MASTER_CHANGED` | S→C | `new_master_peer_id` | `u16 old_master_peer_id`, `u8 reason` |
| `0x14` | `CLOSE_ROOM` | C→S (chỉ Master) | `0` | rỗng |
| `0x15` | `ROOM_CLOSED` | S→C | `0` | `u8 reason` |
| `0x16` | `KICK_PEER` | C→S (chỉ Master) | `target_peer_id` | `str reason` (có thể rỗng) |
| `0x17` | `KICKED` | S→C (peer bị kick) | `peer_id` của Master thực hiện kick | `str reason` (chép từ `KICK_PEER`) |
| `0x18` | `LOCK_ROOM` | C→S (chỉ Master) | `0` | rỗng |
| `0x19` | `UNLOCK_ROOM` | C→S (chỉ Master) | `0` | rỗng |
| `0x1A` | `ROOM_LOCK_CHANGED` | S→C | `peer_id` của Master đổi trạng thái khóa | `u8 locked` (`0` = mở, `1` = khóa) |
| `0x20` | `RELAY_TO_MASTER` | C→S→Master | C→S: bỏ qua (gửi `0`); S→Master: `sender_peer_id` do server ghi | `bytes data` |
| `0x21` | `RELAY_TO_PEER` | Master→S→1 peer | Master→S: `target_peer_id`; S→peer: `master_peer_id` | `bytes data` |
| `0x22` | `RELAY_BROADCAST` | Master→S→cả phòng | Master→S: bỏ qua (gửi `0`); S→peer: `master_peer_id` | `bytes data` |
| `0x23` | `RELAY_MULTICAST` | Master→S→nhóm peer | Master→S: bỏ qua (gửi `0`); S→peer: `master_peer_id` | Master→S: `u8 count`, `u16 target_peer_id × count`, `bytes data`; S→peer: chỉ `bytes data` |
| `0x24` | `RELAY_PEER_PRIVATE` | Peer bất kỳ → S → 1 peer | Người gửi → S: `target_peer_id`; S → người nhận: `sender_peer_id` do server ghi | `bytes data` |
| `0x30` | `PING` | C→S | `0` | `u64 client_timestamp` |
| `0x31` | `PONG` | S→C | `0` | `u64 client_timestamp` (chép lại từ `PING`) |
| `0x7F` | `ERROR` | S→C | `0` | `u16 error_code`, `u8 related_opcode`, `str message` |

`AUTH_JOIN`, `CREATE_ROOM`, `JOIN_ROOM`, `RECONNECT` là các **gói xác thực**: phải là khung đầu tiên client gửi sau khi mở WebSocket.

### 3.2. Bắt tay / xác thực

#### 3.2.1. `AUTH_JOIN` (`0x01`) — chỉ `RELAY_MODE=matchmaking`

```text
payload = str join_token
```

Xử lý:

1. `RELAY_MODE=direct` → `ERROR MODE_NOT_ALLOWED`, đóng kết nối.
2. Không tìm thấy token → `ERROR INVALID_TOKEN`, đóng kết nối.
3. Token hết hạn (`now > expires_at`) → `ERROR TOKEN_EXPIRED`, đóng kết nối.
4. Token đã dùng → `ERROR INVALID_TOKEN`, đóng kết nối (muốn vào lại phải dùng `RECONNECT`).
5. Phòng không còn tồn tại hoặc đang `Closing` → `ERROR ROOM_NOT_FOUND`, đóng kết nối.
6. Phòng đang khóa (`locked = true`) → `ERROR ROOM_LOCKED`, đóng kết nối. `join_token` **không** bị đánh dấu đã dùng; nếu Master mở khóa trước khi token hết hạn, client có thể mở kết nối mới và `AUTH_JOIN` lại bằng chính token đó.
7. Hợp lệ → đánh dấu token đã dùng, thêm peer vào phòng, gửi `AUTH_OK`.

Kiểm tra token chỉ đọc `TokenStore` trong RAM, không gọi mạng.

#### 3.2.2. `CREATE_ROOM` (`0x02`) — chỉ `RELAY_MODE=direct`

```text
payload = u16 max_players      # 0 = dùng ROOM_MAX_PLAYERS
```

- `RELAY_MODE=matchmaking` → `ERROR MODE_NOT_ALLOWED`, đóng kết nối.
- `max_players > ROOM_MAX_PLAYERS` → `ERROR INVALID_FRAME`.
- Số phòng đạt `MAX_ROOMS` → `ERROR SERVER_FULL`, đóng kết nối.
- Thành công → tạo phòng `Active`, sinh `room_id`, người tạo là Master (`peer_id = 1`), gửi `AUTH_OK` (có `room_id`) rồi `MASTER_ASSIGNED` (`reason=creator`).

#### 3.2.3. `JOIN_ROOM` (`0x03`) — chỉ `RELAY_MODE=direct`

```text
payload = str room_id
```

- `RELAY_MODE=matchmaking` → `ERROR MODE_NOT_ALLOWED`, đóng kết nối.
- Không có phòng / phòng đang `Closing` → `ERROR ROOM_NOT_FOUND`, đóng kết nối.
- Phòng đang khóa (`locked = true`) → `ERROR ROOM_LOCKED`, đóng kết nối. Kiểm tra khóa **trước** kiểm tra đầy phòng.
- Phòng đủ người (tính cả slot đang giữ cho người chờ reconnect) → `ERROR ROOM_FULL`, đóng kết nối.
- Thành công → gán `peer_id` mới, gửi `AUTH_OK`, báo `PEER_JOINED` (`reason=joined`) cho các peer khác.

#### 3.2.4. `RECONNECT` (`0x04`) — cả hai chế độ

```text
payload = str reconnect_token
```

- Token sai, đã bị thay thế (đã dùng để reconnect trước đó), đã bị thu hồi (peer bị kick, rời hẳn, hoặc hết `RECONNECT_GRACE_SEC`), hoặc phòng đã đóng/đang `Closing` → `ERROR INVALID_TOKEN`, đóng kết nối.
- **Vẫn được chấp nhận khi phòng đang khóa** (`locked = true`): khóa phòng chỉ chặn người mới vào, không chặn reconnect.
- Thành công → gắn kết nối mới vào đúng `peer_id` cũ (nếu kết nối cũ còn mở thì đóng kết nối cũ), cấp `reconnect_token` mới, gửi `AUTH_OK`, báo `PEER_JOINED` (`reason=reconnected`) cho các peer khác. Nếu peer đó là Master thì vẫn là Master.
- Toàn bộ trường hợp được liệt kê ở mục 3.8.

#### 3.2.5. `AUTH_OK` (`0x05`) — server → client

Header `peer_id` = `peer_id` được gán cho người nhận.

```text
payload:
  str  room_id
  u16  master_peer_id        # 0 = chưa có Master
  u8   flags                 # bit0 = người nhận đang là Master; bit1 = phòng đang khóa (locked); các bit khác = 0
  str  reconnect_token       # token mới cho lần reconnect kế tiếp
  u8   relay_mode            # 1 = matchmaking, 2 = direct
  u16  peer_count
  lặp peer_count lần:
    u16  peer_id
    u8   team                # đội từ matchmaking (từ 1); direct = 0
    u8   state               # 1 = connected, 2 = disconnected (đang chờ reconnect)
    str  user_id
```

Danh sách peers gồm **tất cả** peer trong phòng, kể cả người nhận. Client dùng `master_peer_id` để biết mình có phải Master không (so với `peer_id` ở header) hoặc kiểm tra `flags` bit0.

Sau `AUTH_OK`:

- Các peer **đang ở trong phòng** nhận `PEER_JOINED` về người mới (hoặc người reconnect).
- Nếu việc vào phòng làm Master được chốt ngay (ví dụ Master ưu tiên vừa vào, hoặc người đầu tiên vào phòng khi không có `master_user_id`), cả phòng nhận `MASTER_ASSIGNED`.
- Người mới vào một phòng **đã có Master** sẽ thấy Master trong `AUTH_OK.master_peer_id`; không gửi lại `MASTER_ASSIGNED` cho riêng người đó.

### 3.3. Sự kiện vòng đời phòng

#### `PEER_JOINED` (`0x10`)

Header `peer_id` = peer vừa vào/reconnect.

```text
payload = u8 team, u8 reason, str user_id
```

`reason`: `1 = joined`, `2 = reconnected`. Gửi cho mọi peer đang kết nối **trừ** peer đó.

#### `PEER_LEFT` (`0x11`)

Header `peer_id` = peer rời phòng.

```text
payload = u8 reason
```

`reason`: `1 = disconnected` (mất kết nối bất thường, còn có thể reconnect trong `RECONNECT_GRACE_SEC`), `2 = left` (rời hẳn: đóng kết nối bình thường, hết grace, hoặc bị ngắt do vi phạm/rate limit), `3 = kicked` (bị Master kick bằng `KICK_PEER`, không thể reconnect).

Sự kiện "tạm mất kết nối" và "đã kết nối lại" dùng chính `PEER_LEFT`/`PEER_JOINED` với `reason`, không có opcode riêng `PEER_DISCONNECTED`/`PEER_RECONNECTED`.

#### `MASTER_ASSIGNED` (`0x12`)

Header `peer_id` = `master_peer_id`.

```text
payload = u8 reason
```

`reason`: `1 = preferred` (đúng `master_user_id` từ matchmaking), `2 = fallback_timeout` (Master ưu tiên không vào kịp sau `MASTER_JOIN_TIMEOUT_SEC`), `3 = first_joined` (không có `master_user_id`), `4 = creator` (direct mode). Gửi cho mọi peer đang kết nối.

#### `MASTER_CHANGED` (`0x13`)

Header `peer_id` = `new_master_peer_id`.

```text
payload = u16 old_master_peer_id, u8 reason
```

`reason`: `1 = master_left`. Gửi cho mọi peer đang kết nối, kể cả Master mới. Chỉ xảy ra khi `MASTER_DISCONNECT_POLICY=migrate`.

#### `CLOSE_ROOM` (`0x14`) — chỉ Master

Payload rỗng. Client thường gửi → `ERROR NOT_MASTER`. Master gửi `CLOSE_ROOM` khi phòng đang `Closing` → bỏ qua.

#### `ROOM_CLOSED` (`0x15`)

```text
payload = u8 reason
```

`reason`: `1 = master_closed`, `2 = master_left`, `3 = empty_timeout`, `4 = max_duration`, `5 = server_shutdown`, `6 = join_timeout` (phòng `Allocated` không ai vào — không có ai để nhận, chỉ ghi log). Sau khi gửi, server đóng WebSocket bằng close code `1000`.

#### `KICK_PEER` (`0x16`) — chỉ Master

Header `peer_id` = `target_peer_id` cần kick.

```text
payload = str reason        # lý do hiển thị cho người bị kick, có thể rỗng (payload = 00 00); tối đa 128 byte UTF-8
```

Xử lý:

1. Không phải Master → `ERROR NOT_MASTER`.
2. `target_peer_id` là chính Master → `ERROR INVALID_FRAME` (Master muốn rời thì dùng `CLOSE_ROOM` hoặc tự ngắt kết nối).
3. `target_peer_id` không có trong phòng (chưa từng có, đã rời hẳn, hoặc đã bị kick) → `ERROR TARGET_NOT_FOUND`.
4. Hợp lệ, áp dụng cho cả peer đang kết nối lẫn peer đang mất kết nối chờ reconnect:
   1. Thu hồi ngay `reconnect_token` của peer đó → mọi `RECONNECT` sau đó bằng token này nhận `ERROR INVALID_TOKEN`.
   2. Nếu peer đang kết nối: gửi `KICKED` cho peer đó, rồi đóng WebSocket của nó bằng close code `4000`.
   3. Xóa hẳn peer khỏi phòng, giải phóng slot (slot trống có thể dùng cho người mới nếu phòng không khóa).
   4. Gửi `PEER_LEFT` (`reason=kicked`) cho mọi peer còn lại đang kết nối.
5. Kick **không** chặn `user_id` đó vĩnh viễn: ở `matchmaking`, `join_token` của người đó đã dùng từ lần vào đầu nên không vào lại được bằng token cũ; ở `direct`, người bị kick vẫn có thể `JOIN_ROOM` lại bằng `room_id` nếu phòng không khóa (muốn chặn hẳn thì Master khóa phòng).

#### `KICKED` (`0x17`) — server → peer bị kick

Header `peer_id` = `peer_id` của Master đã kick.

```text
payload = str reason        # giống reason trong KICK_PEER
```

Chỉ gửi cho peer bị kick nếu peer đó đang kết nối. Sau khung này server đóng kết nối; client không được thử `RECONNECT`.

#### `LOCK_ROOM` (`0x18`) / `UNLOCK_ROOM` (`0x19`) — chỉ Master

Payload rỗng, header `peer_id` = `0`.

- Không phải Master → `ERROR NOT_MASTER`.
- `LOCK_ROOM` đặt `locked = true`; `UNLOCK_ROOM` đặt `locked = false`. Phòng mới tạo luôn có `locked = false`.
- Nếu trạng thái thay đổi → gửi `ROOM_LOCK_CHANGED` cho **mọi** peer đang kết nối, kể cả Master. Nếu trạng thái không đổi (khóa phòng đang khóa, mở phòng đang mở) → không gửi gì, không báo lỗi (idempotent).
- Khóa phòng **không** đóng phòng và **không** ngắt ai: khác với `CLOSE_ROOM`.
- Khi Master đổi (migration), trạng thái khóa được giữ nguyên; Master mới có quyền mở/khóa.

#### `ROOM_LOCK_CHANGED` (`0x1A`) — server → cả phòng

Header `peer_id` = `peer_id` của Master đã gửi `LOCK_ROOM`/`UNLOCK_ROOM`.

```text
payload = u8 locked         # 0 = mở, 1 = khóa
```

Peer vào phòng sau đó hoặc reconnect sẽ biết trạng thái khóa qua `flags` bit1 trong `AUTH_OK`.

### 3.4. Relay dữ liệu

Payload `data` là bytes game tùy ý (ví dụ MessagePack, protobuf, hoặc định dạng riêng của game). Server **không đọc và không sửa** `data`.

#### `RELAY_TO_MASTER` (`0x20`)

- Client thường → server: header `peer_id` bị bỏ qua.
- Server → Master: header `peer_id` = `peer_id` **của người gửi**, do server ghi đè. Client không thể giả mạo người gửi.
- Master gửi `RELAY_TO_MASTER` → `ERROR INVALID_FRAME`.
- Chưa có Master hoặc Master đang mất kết nối trong grace → giữ tạm trong hàng đợi trước-Master (xem `DESIGN.md` mục 6.2).

#### `RELAY_TO_PEER` (`0x21`)

- Master → server: header `peer_id` = `target_peer_id`.
- Server → peer đích: header `peer_id` = `master_peer_id`, payload giữ nguyên.
- Không phải Master → `ERROR NOT_MASTER`.
- Đích không tồn tại, đã rời, đang mất kết nối, hoặc là chính Master → `ERROR TARGET_NOT_FOUND`.

#### `RELAY_BROADCAST` (`0x22`)

- Server gửi cho mọi peer **đang kết nối** trừ Master; header `peer_id` = `master_peer_id`.
- Không phải Master → `ERROR NOT_MASTER`.

#### `RELAY_MULTICAST` (`0x23`)

Master → server:

```text
payload:
  u8   count                 # 1..255
  u16  target_peer_id × count
  bytes data
```

- `count = 0` hoặc payload ngắn hơn `1 + 2 × count` → `ERROR INVALID_FRAME`.
- Server gửi cho từng đích đang kết nối: opcode vẫn là `RELAY_MULTICAST`, header `peer_id` = `master_peer_id`, payload **chỉ còn `bytes data`** (đã bỏ `count` và danh sách đích).
- Đích trùng lặp chỉ nhận một lần. Đích không tồn tại/không kết nối bị bỏ qua, không báo lỗi.
- Không phải Master → `ERROR NOT_MASTER`.

#### `RELAY_PEER_PRIVATE` (`0x24`) — tin nhắn riêng giữa 2 peer bất kỳ

Dùng để một peer gửi dữ liệu riêng cho một peer khác trong cùng phòng (ví dụ A gửi cho B) mà **không cần đi qua Master**. Mọi peer đã xác thực đều được gửi, kể cả Master.

- Người gửi → server: header `peer_id` = `target_peer_id`, payload = `bytes data`.
- Server kiểm tra `target_peer_id` là một peer khác **đang kết nối** trong cùng phòng. Không tồn tại, đã rời, đang mất kết nối chờ reconnect, hoặc là chính người gửi → `ERROR TARGET_NOT_FOUND`, không chuyển tiếp, không đóng kết nối.
- Server **ghi đè header `peer_id` = `sender_peer_id`** của người gửi rồi chuyển **chỉ** cho peer đích. Người nhận luôn biết chính xác ai gửi; không thể giả mạo người gửi.
- Chịu cùng giới hạn `MAX_PACKET_SIZE_BYTES`, `MAX_PACKETS_PER_SEC` và hàng đợi outbound như các opcode relay khác.
- Không phụ thuộc Master: vẫn chuyển được khi phòng chưa có Master hoặc Master đang mất kết nối. Không bị ảnh hưởng bởi trạng thái khóa phòng.

Phân biệt với relay logic game qua Master:

| Opcode | Ai được gửi | Đường đi | `peer_id` người nhận thấy |
|---|---|---|---|
| `RELAY_TO_MASTER` (`0x20`) | Client thường | Client → Server → Master | Người gửi |
| `RELAY_TO_PEER` (`0x21`) | Chỉ Master | Master → Server → 1 peer | Master |
| `RELAY_BROADCAST` (`0x22`) | Chỉ Master | Master → Server → mọi peer khác | Master |
| `RELAY_MULTICAST` (`0x23`) | Chỉ Master | Master → Server → nhóm peer | Master |
| `RELAY_PEER_PRIVATE` (`0x24`) | Mọi peer đã xác thực | Peer A → Server → Peer B | Người gửi (A) |

`RELAY_TO_PEER` là kênh Master gửi kết quả logic game; `RELAY_PEER_PRIVATE` là kênh riêng giữa hai peer (ví dụ chat, trao đổi ngoài logic game). Client phân biệt hai loại bằng opcode nhận được.

### 3.5. Keepalive / đo RTT

#### `PING` (`0x30`) / `PONG` (`0x31`)

```text
PING payload = u64 client_timestamp     # ví dụ mili-giây theo đồng hồ client
PONG payload = u64 client_timestamp     # server chép nguyên giá trị
```

- Được phép gửi cả trước và sau khi xác thực.
- Client tính `RTT = now - client_timestamp`.
- `PING` vẫn tính vào rate limit.
- Ở tầng WebSocket, server còn gửi WebSocket Ping/Pong control frame theo `WS_PING_INTERVAL_SEC` để phát hiện kết nối chết; client Unity chỉ cần tự trả lời Pong (thư viện WebSocket thường tự làm).

### 3.6. `ERROR` (`0x7F`) & bảng mã lỗi

```text
payload:
  u16  error_code
  u8   related_opcode        # opcode của khung gây lỗi, 0 nếu không xác định
  str  message               # mô tả ngắn cho debug, có thể rỗng; client chỉ dựa vào error_code
```

| Code | Tên | Khi nào | Đóng kết nối? |
|---|---|---|---|
| `1` | `INVALID_FRAME` | Khung ngắn, opcode lạ, payload sai định dạng, opcode sai hướng, gửi xác thực lần hai. | Có nếu chưa xác thực hoặc khung hỏng ở mức header; còn lại không. |
| `2` | `INVALID_TOKEN` | `join_token`/`reconnect_token` không tồn tại, đã dùng hoặc đã bị thay thế. | Có |
| `3` | `TOKEN_EXPIRED` | `join_token` quá `expires_at`. | Có |
| `4` | `ROOM_NOT_FOUND` | `room_id` không tồn tại, hoặc phòng của token đã đóng. | Có |
| `5` | `ROOM_FULL` | Phòng direct đã đủ `max_players`. | Có |
| `6` | `MODE_NOT_ALLOWED` | Dùng `CREATE_ROOM`/`JOIN_ROOM` ở `matchmaking`, hoặc `AUTH_JOIN` ở `direct`. | Có |
| `7` | `NOT_MASTER` | Client thường gửi `RELAY_TO_PEER`, `RELAY_BROADCAST`, `RELAY_MULTICAST`, `CLOSE_ROOM`. | Không (đóng nếu vượt `MAX_PROTOCOL_VIOLATIONS`) |
| `8` | `TARGET_NOT_FOUND` | `RELAY_TO_PEER` tới đích không tồn tại/không kết nối. | Không |
| `9` | `RATE_LIMITED` | Vượt `MAX_PACKETS_PER_SEC`, hoặc inbox phòng đầy. | Không (đóng nếu vượt `RATE_LIMIT_KICK_AFTER`) |
| `10` | `PACKET_TOO_LARGE` | Khung lớn hơn `MAX_PACKET_SIZE_BYTES`. | Có |
| `11` | `SERVER_FULL` | Đạt `MAX_ROOMS` khi `CREATE_ROOM`. | Có |
| `12` | `INTERNAL_ERROR` | Lỗi nội bộ không lường trước. | Có |
| `13` | `NOT_AUTHENTICATED` | Gửi opcode không phải xác thực/`PING` khi chưa xác thực. | Có |
| `14` | `UNSUPPORTED_VERSION` | `version != 0x01`. | Có |
| `15` | `ROOM_LOCKED` | `JOIN_ROOM` (direct) hoặc `AUTH_JOIN` (matchmaking) vào phòng đang khóa. | Có |

Khi server đóng kết nối sau `ERROR`, dùng WebSocket close code `1008` (policy violation), riêng `PACKET_TOO_LARGE` dùng `1009` (message too big). Khi đóng kết nối của peer bị kick sau `KICKED`, dùng close code `4000`.

### 3.7. Bảng reason

| Opcode | Giá trị |
|---|---|
| `PEER_JOINED` | `1 joined`, `2 reconnected` |
| `PEER_LEFT` | `1 disconnected`, `2 left`, `3 kicked` |
| `MASTER_ASSIGNED` | `1 preferred`, `2 fallback_timeout`, `3 first_joined`, `4 creator` |
| `MASTER_CHANGED` | `1 master_left` |
| `ROOM_CLOSED` | `1 master_closed`, `2 master_left`, `3 empty_timeout`, `4 max_duration`, `5 server_shutdown`, `6 join_timeout` |

### 3.8. Bảng tổng hợp các trường hợp reconnect

| # | Tình huống | Kết quả |
|---|---|---|
| 1 | Peer mất kết nối **bất thường**: rớt mạng, đổi WiFi/4G, app bị treo/crash, không phản hồi quá `WS_IDLE_TIMEOUT_SEC`, hoặc bị ngắt vì hàng đợi outbound đầy. | Giữ slot trong `RECONNECT_GRACE_SEC`; `reconnect_token` còn hiệu lực; những người còn lại nhận `PEER_LEFT` (`reason=disconnected`). |
| 2 | Peer gửi WebSocket close frame **bình thường** (code `1000`/`1001`), tức chủ động thoát. | Rời hẳn ngay: xóa slot, thu hồi `reconnect_token`; những người còn lại nhận `PEER_LEFT` (`reason=left`). |
| 3 | Peer bị ngắt do vi phạm giao thức (`MAX_PROTOCOL_VIOLATIONS`) hoặc rate limit (`RATE_LIMIT_KICK_AFTER`). | Rời hẳn, thu hồi `reconnect_token`; `PEER_LEFT` (`reason=left`). |
| 4 | `RECONNECT` hợp lệ trong thời gian grace (kể cả khi phòng đang khóa). | Nhận lại đúng `peer_id`, giữ vai trò Master nếu đang là Master; nhận `AUTH_OK` với `reconnect_token` **mới**; token cũ bị vô hiệu; những người khác nhận `PEER_JOINED` (`reason=reconnected`). |
| 5 | `RECONNECT` khi kết nối cũ của peer vẫn còn mở (kết nối cũ bị treo chưa bị phát hiện). | Kết nối cũ bị đóng và thay bằng kết nối mới; không gửi `PEER_LEFT`; vẫn gửi `PEER_JOINED` (`reason=reconnected`) cho những người khác. |
| 6 | `RECONNECT` bằng token cũ sau khi đã reconnect thành công một lần. | `ERROR INVALID_TOKEN`, đóng kết nối. |
| 7 | `RECONNECT` sau khi hết `RECONNECT_GRACE_SEC`. | Peer đã bị xóa, token đã thu hồi → `ERROR INVALID_TOKEN`, đóng kết nối. Những người còn lại đã nhận `PEER_LEFT` (`reason=left`) khi hết grace. |
| 8 | `RECONNECT` sau khi bị Master kick (`KICK_PEER`), kể cả khi bị kick lúc đang chờ reconnect. | `ERROR INVALID_TOKEN`, đóng kết nối. |
| 9 | `RECONNECT` khi phòng đã đóng hoặc đang `Closing`. | `ERROR INVALID_TOKEN`, đóng kết nối. |
| 10 | `RECONNECT` khi phòng đang khóa (`locked = true`). | **Được chấp nhận** nếu token còn hợp lệ (giống trường hợp 4). |
| 11 | Master mất kết nối bất thường rồi reconnect kịp trong grace. | Vẫn là Master; không có `MASTER_CHANGED`. |
| 12 | Master mất kết nối bất thường và hết grace, hoặc Master đóng kết nối bình thường. | Áp dụng `MASTER_DISCONNECT_POLICY` (`DESIGN.md` mục 6.4). |

Thời gian grace được tính từ thời điểm server phát hiện mất kết nối.

---

## 4. Public HTTP API

Phục vụ trên `PUBLIC_LISTEN_ADDR` (mặc định `:7778`), cùng cổng với WebSocket.

### 4.1. `GET /ws` — WebSocket

- Nâng cấp lên WebSocket. Chỉ dùng **binary message**.
- Nếu header `Origin` có mặt và `WS_ALLOWED_ORIGINS` khác `*` và không chứa origin đó → HTTP `403`.
- Đạt `MAX_CONNECTIONS` → HTTP `503`.
- Sau khi mở, client phải gửi gói xác thực trong `AUTH_TIMEOUT_SEC`.

### 4.2. `GET /api/protocols`

Client gọi trước khi kết nối để biết server hỗ trợ giao thức/cổng nào và đang chạy chế độ nào.

Response `200 OK`:

```json
{
  "server_id": "relay-01",
  "relay_mode": "matchmaking",
  "protocol_version": 1,
  "protocols": [
    { "name": "ws", "port": 7778, "path": "/ws", "secure": false }
  ],
  "max_packet_size_bytes": 65536
}
```

| Trường | Kiểu | Ghi chú |
|---|---|---|
| `server_id` | string | `SERVER_ID`. |
| `relay_mode` | string | `"matchmaking"` hoặc `"direct"`. Client dựa vào đây để chọn `AUTH_JOIN` hay `CREATE_ROOM`/`JOIN_ROOM`. |
| `protocol_version` | integer | Giá trị `version` trong header khung tin (`1`). |
| `protocols` | array | Phase 1 chỉ có `ws`. Phase 2 thêm phần tử `{"name": "tcp", "port": 7777}` và `{"name": "kcp", "port": 7779}` khi bật. |
| `protocols[].port` | integer | Cổng **client** dùng để kết nối (`CLIENT_PORT`, cổng public đã publish). |
| `protocols[].secure` | boolean | `true` nếu client phải dùng `wss://` (đặt `PUBLIC_WS_SECURE=true` khi đứng sau proxy TLS). |

### 4.3. `GET /healthz`

Liveness công khai (dùng cho Docker healthcheck). Response `200 OK`:

```json
{ "status": "ok" }
```

---

## 5. Internal HTTP API (cho `game_matchmaking_server`)

Phục vụ trên `CONTROL_LISTEN_ADDR` (mặc định `:9000`), trong mạng nội bộ. Mọi request phải có header:

```http
X-Game-Server-Secret: <GAME_SERVER_SECRET>
```

Thiếu hoặc sai secret → `401`:

```json
{
  "error": {
    "code": "UNAUTHORIZED",
    "message": "missing or invalid X-Game-Server-Secret"
  }
}
```

Hai endpoint dưới đây khớp **từng trường** với `docs/API_CONTRACTS.md` mục 3 của `game_matchmaking_server`, chỉ bổ sung trường tùy chọn `master_user_id` trong request `allocate`.

### 5.1. `GET /internal/health`

Dùng bởi `director` (khi chọn máy chủ), `admin-api` (kiểm tra ngược khi tự đăng ký, nút Ping trên Admin). Timeout phía matchmaking `HEALTHCHECK_TIMEOUT_MS` (mặc định 1500ms), nên relay phải trả lời ngay, không gọi mạng.

Response `200 OK`:

```json
{
  "server_id": "relay-01",
  "game_id": "game_demo_1v1",
  "status": "ready",
  "current_rooms": 14,
  "max_rooms": 200
}
```

| Trường | Kiểu | Bắt buộc | Giá trị của relay |
|---|---|---|---|
| `server_id` | string | Có | `SERVER_ID`, trùng `server_id` đã đăng ký. |
| `game_id` | string | Không | `GAME_ID`. |
| `status` | string | Có | `"ready"`; `"overloaded"` khi `current_rooms >= max_rooms`; `"draining"` khi đang tắt êm. |
| `current_rooms` | integer | Có | Số phòng đang tồn tại (`Allocated` + `Active`). |
| `max_rooms` | integer | Có | `MAX_ROOMS`. |

`cpu_percent` (tùy chọn trong contract) không gửi ở Phase 1.

Ở `RELAY_MODE=direct`, endpoint vẫn trả lời nhưng `status` luôn là `"draining"` để matchmaking không bao giờ chọn nhầm máy chủ test.

### 5.2. `POST /internal/rooms/allocate`

Dùng bởi `director`. Timeout phía matchmaking `ALLOCATE_TIMEOUT_MS` (mặc định 3000ms).

Request:

```json
{
  "match_id": "m_01JFG8W0ABCDEF0123456789AB",
  "game_id": "game_demo_1v1",
  "mode": "duel",
  "region": "ap-southeast",
  "players": [
    { "user_id": "u_101", "team": 1, "join_token": "<token_a>", "is_bot": false },
    { "user_id": "u_204", "team": 2, "join_token": "<token_b>", "is_bot": false }
  ],
  "token_ttl_seconds": 60,
  "master_user_id": "u_101"
}
```

| Trường | Kiểu | Bắt buộc | Cách relay xử lý |
|---|---|---|---|
| `match_id` | string | Có | Dùng làm `room_id`. Gọi lại với cùng `match_id` khi phòng còn tồn tại → trả lại kết quả như lần đầu, không tạo phòng mới (idempotent). |
| `game_id` | string | Có | Khác `GAME_ID` của relay → từ chối `internal_error` và ghi log cảnh báo. |
| `mode` | string | Có | Lưu để log. |
| `region` | string | Không | Lưu để log. |
| `players` | array | Có | Danh sách người trong trận. |
| `players[].user_id` | string | Có | Gắn với peer khi vào phòng. |
| `players[].team` | integer | Có | Từ 1; trả lại trong `AUTH_OK`/`PEER_JOINED`. |
| `players[].join_token` | string | Có | Rỗng khi `is_bot=true`. Lưu vào `TokenStore`. |
| `players[].is_bot` | boolean | Có | Bot không có kết nối; không tính vào sức chứa, không bao giờ làm Master. |
| `token_ttl_seconds` | integer | Không | Mặc định 60. TTL của `join_token`. |
| `master_user_id` | string | **Không (mới, tùy chọn)** | Gợi ý Master từ matchmaking. Bỏ qua nếu không thuộc danh sách người thật. |

Trường lạ trong JSON được bỏ qua để tương thích về sau.

Response `200 OK` — chấp nhận:

```json
{
  "accepted": true,
  "client_host": "127.0.0.1",
  "client_port": 7778
}
```

`client_host` = `CLIENT_HOST`, `client_port` = `CLIENT_PORT` (cổng WebSocket public).

Response `200 OK` hoặc `409`/`503` — từ chối:

```json
{
  "accepted": false,
  "reason": "server_full"
}
```

Relay luôn trả từ chối với HTTP `200` và `accepted=false` (matchmaking coi là từ chối với mọi mã HTTP).

| `reason` | Khi nào |
|---|---|
| `"server_full"` | `current_rooms >= MAX_ROOMS`. |
| `"draining"` | Đang tắt êm, hoặc `RELAY_MODE=direct`. |
| `"internal_error"` | JSON không hợp lệ, thiếu `match_id`, không có người thật nào, người thật thiếu `join_token`, `join_token` trùng với token đang tồn tại, `game_id` không khớp, số người thật > `ROOM_MAX_PLAYERS`. |

Nếu `allocate` timeout phía matchmaking, phòng có thể đã được tạo nhưng không ai vào; relay tự dọn phòng `Allocated` sau `ROOM_JOIN_TIMEOUT_SEC` (xem `DESIGN.md` mục 5).

---

## 6. Lời gọi ra `game_matchmaking_server`

Chỉ thực hiện khi `RELAY_MODE=matchmaking` **và** cả `MM_REGISTER_URL` lẫn `MM_REGISTRATION_KEY` đều được đặt. Gọi tới `admin-api` trong mạng nội bộ (ví dụ `http://admin-api:8082`) hoặc qua `admin-web` (ví dụ `http://127.0.0.1:8081`, vì `admin-web` proxy cả `/api/internal/*`).

Khớp từng trường với `docs/API_CONTRACTS.md` mục 4 của `game_matchmaking_server`.

### 6.1. `POST /api/internal/servers/register` — 1 lần lúc khởi động

Header:

```http
Authorization: Bearer mm_reg_<43 ký tự>
Content-Type: application/json
```

Request:

```json
{
  "server_id": "relay-01",
  "game_id": "game_demo_1v1",
  "region": "ap-southeast",
  "client_host": "127.0.0.1",
  "client_port": 7778,
  "control_url": "http://game-relay-server:9000",
  "max_rooms": 200,
  "metadata": { "version": "1.0.0", "kind": "relay", "protocols": ["ws"] }
}
```

| Trường | Nguồn |
|---|---|
| `server_id` | `SERVER_ID` |
| `game_id` | `GAME_ID` |
| `region` | `REGION` |
| `client_host` | `CLIENT_HOST` |
| `client_port` | `CLIENT_PORT` |
| `control_url` | `CONTROL_URL` |
| `max_rooms` | `MAX_ROOMS` |
| `metadata` | Phiên bản binary, `"kind": "relay"`, danh sách giao thức đang bật. |

Response `201`/`200`:

```json
{
  "server_id": "relay-01",
  "game_id": "game_demo_1v1",
  "region": "ap-southeast",
  "source": "auto",
  "status": "enabled",
  "registered_at": "2026-12-21T04:10:00Z"
}
```

Xử lý kết quả:

| Kết quả | Hành vi relay |
|---|---|
| `200`/`201`, `status = "enabled"` | Log thành công. |
| `200`/`201`, `status = "pending"` | Log cảnh báo "chờ Admin duyệt"; **không** gọi lại register. |
| Lỗi mạng, timeout, `422 SERVER_HEALTHCHECK_FAILED`, `429`, `5xx` | Thử lại mỗi 2s, tối đa `REGISTER_RETRY_MAX` lần; hết số lần thì log lỗi và tiếp tục chạy (Admin vẫn có thể thêm thủ công). |
| `400`, `401`, `403`, `404`, `409` | Lỗi cấu hình: log lỗi (không log key) và không thử lại. |

**Không** có vòng lặp gia hạn/heartbeat định kỳ sau khi đăng ký.

### 6.2. `POST /api/internal/servers/deregister` — khi tắt êm

Gọi best-effort khi nhận `SIGTERM`/`SIGINT` nếu `DEREGISTER_ON_SHUTDOWN=true`. Header `Authorization: Bearer <Registration Key>` như trên. Timeout 3s.

Request:

```json
{ "server_id": "relay-01" }
```

Response `200 OK`:

```json
{ "server_id": "relay-01", "status": "offline" }
```

Lỗi khi deregister chỉ được log; server vẫn tiếp tục quá trình tắt.

---

## 7. Ví dụ khung tin dạng hex

| Tình huống | Hex | Giải thích |
|---|---|---|
| `AUTH_JOIN` với token 43 ký tự `A` × 43 | `01 01 00 00 00 2B` + `41` × 43 | version=1, opcode=0x01, peer_id=0, str len=43. |
| `CREATE_ROOM` max_players=4 | `01 02 00 00 00 04` | |
| `JOIN_ROOM` room_id `r_7KQ2MZPA` | `01 03 00 00 00 0A 72 5F 37 4B 51 32 4D 5A 50 41` | str len=10. |
| Client `peer_id=2` gửi `RELAY_TO_MASTER` data `DE AD` | `01 20 00 00 DE AD` | Client gửi peer_id=0. |
| Master nhận gói trên | `01 20 00 02 DE AD` | Server ghi peer_id=2. |
| Master gửi `RELAY_TO_PEER` tới peer 3, data `BE EF` | `01 21 00 03 BE EF` | |
| Peer 3 nhận gói trên (Master là peer 1) | `01 21 00 01 BE EF` | |
| Master gửi `RELAY_MULTICAST` tới peer 2 và 3, data `AA` | `01 23 00 00 02 00 02 00 03 AA` | count=2. |
| Peer 2 nhận gói trên | `01 23 00 01 AA` | Đã bỏ danh sách đích. |
| Peer 2 gửi `RELAY_PEER_PRIVATE` tới peer 3, data `CC` | `01 24 00 03 CC` | Header `peer_id` = đích. |
| Peer 3 nhận gói trên | `01 24 00 02 CC` | Server ghi `peer_id` = người gửi (2). |
| Master (peer 1) gửi `KICK_PEER` peer 3, reason rỗng | `01 16 00 03 00 00` | |
| Peer 3 nhận `KICKED` | `01 17 00 01 00 00` | Header `peer_id` = Master (1). |
| Master gửi `LOCK_ROOM` | `01 18 00 00` | |
| Cả phòng nhận `ROOM_LOCK_CHANGED` locked=1 | `01 1A 00 01 01` | |
| `PING` timestamp=1000 | `01 30 00 00 00 00 00 00 00 00 03 E8` | |
| `MASTER_ASSIGNED` master=1, reason=preferred | `01 12 00 01 01` | |
| `ERROR NOT_MASTER` cho `RELAY_BROADCAST`, message rỗng | `01 7F 00 00 00 07 22 00 00` | |

---

## 8. Gợi ý hiện thực phía Unity C#

- `BitConverter` trên hầu hết nền tảng Unity là **little-endian**. Phải tự ghi/đọc big-endian, ví dụ:

```csharp
static void WriteU16BE(byte[] buf, int offset, ushort v)
{
    buf[offset] = (byte)(v >> 8);
    buf[offset + 1] = (byte)(v & 0xFF);
}

static ushort ReadU16BE(byte[] buf, int offset)
{
    return (ushort)((buf[offset] << 8) | buf[offset + 1]);
}
```

- Mỗi lần `SendAsync` gửi đúng 1 khung tin trong 1 binary message; khi nhận, coi mỗi binary message là 1 khung tin.
- Dùng lại các ví dụ hex ở mục 7 làm unit test cho codec C# và codec Rust.
