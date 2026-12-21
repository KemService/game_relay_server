# Thiết kế kiến trúc — game_relay_server

> Tài liệu này mô tả kiến trúc, hai chế độ vận hành, vòng đời phòng, cơ chế Master/Reconnect và các giới hạn chống nghẽn của `game_relay_server`.
> Định dạng khung tin nhị phân, opcode, mã lỗi và toàn bộ HTTP API nằm ở `docs/PROTOCOL_AND_API.md`. Thứ tự triển khai nằm ở `docs/IMPLEMENTATION_PLAN.md`.

## Mục lục

1. [Tổng quan & mục tiêu](#1-tổng-quan--mục-tiêu)
2. [Kiến trúc tổng thể](#2-kiến-trúc-tổng-thể)
3. [Hai chế độ vận hành (`RELAY_MODE`)](#3-hai-chế-độ-vận-hành-relay_mode)
4. [Sơ đồ tuần tự](#4-sơ-đồ-tuần-tự)
5. [Vòng đời phòng & tự dọn phòng](#5-vòng-đời-phòng--tự-dọn-phòng)
6. [Master Client: chọn, dự phòng, reconnect, chuyển Master, kick, khóa phòng](#6-master-client-chọn-dự-phòng-reconnect-chuyển-master)
7. [Định tuyến gói tin, tin nhắn riêng & chống giả mạo](#7-định-tuyến-gói-tin--chống-giả-mạo)
8. [Backpressure & chống lạm dụng](#8-backpressure--chống-lạm-dụng)
9. [Tích hợp với `game_matchmaking_server`](#9-tích-hợp-với-game_matchmaking_server)
10. [Bảo mật & vận hành](#10-bảo-mật--vận-hành)
11. [Cấu trúc dự án Rust](#11-cấu-trúc-dự-án-rust)
12. [Docker & Docker Compose](#12-docker--docker-compose)

---

## 1. Tổng quan & mục tiêu

`game_relay_server` (repo Public `KemNetServices/game_relay_server`) là **máy chủ chuyển tiếp (Relay) theo mô hình Master-Client**:

- Server **không chạy logic game**. Server chỉ quản lý phòng, chọn/duy trì **Master Client** và chuyển tiếp các gói tin nhị phân.
- Mọi client thường gửi dữ liệu lên **Master**; Master xử lý logic game rồi gửi kết quả về **một client**, **một nhóm client** hoặc **cả phòng**.
- Mô hình này giống Photon PUN / Unity Relay (host migration), phù hợp với các game casual, turn-based hoặc realtime tốc độ vừa.

Mục tiêu:

| Mục tiêu | Cách đạt |
|---|---|
| Độ trễ thấp, ổn định | Viết bằng **Rust** (`tokio`), không có Garbage Collector; server chỉ sao chép và chuyển tiếp `Bytes` (zero-copy nhờ `bytes::Bytes`). |
| Cắm được vào `game_matchmaking_server` | Hiện thực đúng contract Game Logic Server của `game_matchmaking_server`: `GET /internal/health`, `POST /internal/rooms/allocate`, tự đăng ký 1 lần lúc khởi động, hủy đăng ký khi tắt êm. |
| Chạy độc lập để test | `RELAY_MODE=direct`: client tự tạo phòng và vào phòng bằng `room_id`, không cần matchmaking. |
| Đa giao thức trong tương lai | Lớp `Transport` tách khỏi `RoomManager`. Phase 1 chỉ có **WebSocket (binary)**; TCP và KCP thêm ở Phase 2 mà không đổi logic phòng. |
| Triển khai dễ | Một binary duy nhất, đóng gói Docker (multi-stage), chạy bằng `docker compose up`. |
| An toàn khi Public | Không hardcode secret/IP; mọi cấu hình qua biến môi trường; không log token/secret. |

Phạm vi Phase 1 (MVP): **chỉ WebSocket**, hỗ trợ **cả hai** `RELAY_MODE`.

---

## 2. Kiến trúc tổng thể

Server là **một tiến trình Rust** mở 2 cổng:

- **Cổng public `PUBLIC_LISTEN_ADDR`** (mặc định `:7778`): WebSocket `GET /ws` cho client, `GET /api/protocols` và `GET /healthz`.
- **Cổng control nội bộ `CONTROL_LISTEN_ADDR`** (mặc định `:9000`): `GET /internal/health`, `POST /internal/rooms/allocate`, chỉ dành cho `game_matchmaking_server` trong mạng nội bộ, bảo vệ bằng header `X-Game-Server-Secret`.

```mermaid
flowchart LR
    subgraph Clients["Game Client (Unity)"]
        MC["Master Client"]
        C1["Client A"]
        C2["Client B (WebGL / Mobile / PC)"]
    end

    MM["game_matchmaking_server<br/>(director / admin-api)"]

    subgraph Relay["game_relay_server (Rust, 1 process)"]
        subgraph Public["Public Client Plane — PUBLIC_LISTEN_ADDR"]
            WS["WS /ws<br/>WebSocketTransport (binary)"]
            TL["Transport trait / lớp Transport<br/>(Phase 2: TCP, KCP)"]
            INFO["GET /api/protocols<br/>GET /healthz"]
        end

        subgraph Core["Core Plane"]
            SESS["PeerSession<br/>(auth, rate limit, outbound queue)"]
            RM["RoomManager<br/>(room_id -> RoomHandle)"]
            RA["RoomActor (1 task / phòng)<br/>peers, master, timers"]
            TS["TokenStore (RAM)<br/>join_token, reconnect_token"]
        end

        subgraph Control["Internal Control Plane — CONTROL_LISTEN_ADDR"]
            H["GET /internal/health"]
            AL["POST /internal/rooms/allocate"]
            REG["Matchmaking client<br/>register 1 lần lúc boot<br/>deregister khi SIGTERM"]
        end
    end

    MC -- "binary frames" --> WS
    C1 -- "binary frames" --> WS
    C2 -- "binary frames" --> WS
    WS --> TL
    TL --> SESS
    SESS --> RM
    RM --> RA
    SESS -. "kiểm tra token" .-> TS
    RA -. "cấp / thu hồi token" .-> TS

    MM -- "X-Game-Server-Secret" --> H
    MM -- "X-Game-Server-Secret" --> AL
    AL --> RM
    H -. "current_rooms" .-> RM
    REG -- "Bearer MM_REGISTRATION_KEY" --> MM
```

### 2.1. Các thành phần

| Thành phần | Trách nhiệm |
|---|---|
| `Transport` (trait) | Nhận kết nối từ một giao thức cụ thể, đọc/ghi **khung tin relay** (xem `PROTOCOL_AND_API.md` mục 1), trả về một `TransportConn` gồm `inbound: mpsc::Receiver<Bytes>` và `outbound: mpsc::Sender<Bytes>`. Không biết gì về phòng hay Master. |
| `WebSocketTransport` | Hiện thực `Transport` cho WebSocket: mỗi **binary message** = đúng 1 khung tin relay. Text message bị từ chối. |
| `PeerSession` | Một task cho mỗi kết nối: chờ gói xác thực đầu tiên trong `AUTH_TIMEOUT_SEC`, kiểm tra token, áp rate limit/kích thước, đẩy sự kiện vào `RoomActor`, và có task writer lấy gói từ hàng đợi outbound để gửi đi. |
| `RoomManager` | Bảng `room_id -> RoomHandle` (shared state, `RwLock<HashMap<...>>`), tạo/xóa phòng, tra cứu `join_token`/`reconnect_token` qua `TokenStore`, đếm số phòng cho health. |
| `RoomActor` | Một task `tokio` cho mỗi phòng, xử lý tuần tự mọi sự kiện của phòng qua một `mpsc` (`ROOM_INBOX_SIZE`): vào/ra phòng, relay, timer, chọn Master. Nhờ xử lý tuần tự nên không cần lock trạng thái phòng. |
| `TokenStore` | Lưu trong RAM: `join_token -> (room_id, user_id, team, expires_at)` và `reconnect_token -> (room_id, peer_id)`. Tra cứu O(1), không gọi mạng. |
| Control HTTP (`axum`) | `GET /internal/health`, `POST /internal/rooms/allocate`; kiểm tra `X-Game-Server-Secret` bằng so sánh constant-time. |
| Public HTTP (`axum`) | `GET /api/protocols`, `GET /healthz`, nâng cấp `GET /ws`. |
| Matchmaking client | Chỉ bật khi `RELAY_MODE=matchmaking`: gọi register 1 lần lúc boot (có retry), gọi deregister khi nhận `SIGTERM`/`SIGINT`. |

### 2.2. Luồng dữ liệu bên trong

```text
WebSocket binary message
   -> WebSocketTransport (kiểm tra MAX_PACKET_SIZE_BYTES)
   -> PeerSession (giải mã header, kiểm tra opcode hợp lệ với vai trò/trạng thái, rate limit)
   -> RoomActor (định tuyến theo opcode)
   -> hàng đợi outbound của từng PeerSession đích (bounded mpsc)
   -> WebSocketTransport -> client
```

Payload game là **bytes mờ (opaque)** với server: server không đọc, không sửa payload, chỉ ghi đè trường `peer_id` ở header khi cần (xem mục 7).

---

## 3. Hai chế độ vận hành (`RELAY_MODE`)

Chế độ được chọn **một lần lúc khởi động** bằng biến `RELAY_MODE`. Một tiến trình chỉ chạy một chế độ.

| | `RELAY_MODE=matchmaking` (mặc định, production) | `RELAY_MODE=direct` (test/độc lập) |
|---|---|---|
| Ai tạo phòng | Chỉ `game_matchmaking_server` qua `POST /internal/rooms/allocate`. | Client đầu tiên gửi `CREATE_ROOM`. |
| `room_id` | Bằng `match_id` từ matchmaking. | Server sinh: `r_` + 8 ký tự thuộc `ABCDEFGHJKLMNPQRSTUVWXYZ23456789` (bỏ ký tự dễ nhầm `0/O`, `1/I`). |
| Client vào phòng | `AUTH_JOIN` kèm `join_token` dùng 1 lần (TTL mặc định 60s), kiểm tra trong RAM. | `JOIN_ROOM` kèm `room_id`. |
| Danh sách người được vào | `players` từ `allocate`; người ngoài danh sách không có token hợp lệ. | Bất kỳ ai biết `room_id` (trong giới hạn `max_players`). |
| Master ban đầu | `master_user_id` (nếu matchmaking gửi); nếu không có hoặc người đó không vào kịp → dự phòng. | Người tạo phòng. |
| `CREATE_ROOM` / `JOIN_ROOM` | Bị từ chối với `ERROR MODE_NOT_ALLOWED`. | Được phép. |
| `AUTH_JOIN` | Được phép. | Bị từ chối với `ERROR MODE_NOT_ALLOWED`. |
| Cổng control nội bộ | Bật; `allocate` tạo phòng. | Vẫn mở `GET /internal/health`, nhưng `allocate` luôn trả `{"accepted": false, "reason": "draining"}` (không tạo phòng). |
| Tự đăng ký với matchmaking | Bật nếu có `MM_REGISTER_URL` + `MM_REGISTRATION_KEY`. | Luôn tắt. |
| Sức chứa phòng | Số người thật trong `players` (không tính bot), tối đa `ROOM_MAX_PLAYERS`. | `max_players` client gửi trong `CREATE_ROOM` (1..`ROOM_MAX_PLAYERS`), `0` = `ROOM_MAX_PLAYERS`. |

Các quy tắc còn lại (vòng đời phòng, reconnect, chuyển Master, backpressure, giao thức nhị phân) **giống nhau ở cả hai chế độ**.

Lưu ý bảo mật cho `direct`: chế độ này không xác thực danh tính người chơi, chỉ dùng trong mạng tin/dev/test. Không mở `direct` ra Internet công cộng.

---

## 4. Sơ đồ tuần tự

### 4.1. `RELAY_MODE=matchmaking` — luồng end-to-end

```mermaid
sequenceDiagram
    autonumber
    participant MM as game_matchmaking_server (director)
    participant R as game_relay_server
    participant M as Client được gợi ý làm Master
    participant A as Client A

    Note over R,MM: Lúc khởi động: R gọi POST /api/internal/servers/register đúng 1 lần
    MM->>R: GET /internal/health (chọn máy chủ)
    R-->>MM: 200 {status: "ready", current_rooms, max_rooms}
    MM->>R: POST /internal/rooms/allocate {match_id, players[], token_ttl_seconds, master_user_id?}
    R->>R: Tạo phòng Allocated, lưu join_token vào TokenStore
    R-->>MM: 200 {accepted: true, client_host, client_port}
    MM-->>M: match_found {server_host, server_port, join_token}
    MM-->>A: match_found {server_host, server_port, join_token}

    A->>R: WS /ws + AUTH_JOIN(join_token)
    R-->>A: AUTH_OK(peer_id=1, master_peer_id=0, reconnect_token)
    Note over R: Phòng chuyển sang Active, bắt đầu MASTER_JOIN_TIMEOUT_SEC nếu đang chờ master_user_id
    M->>R: WS /ws + AUTH_JOIN(join_token)
    R-->>M: AUTH_OK(peer_id=2, ...)
    R-->>M: MASTER_ASSIGNED(master_peer_id=2, reason=preferred)
    R-->>A: MASTER_ASSIGNED(master_peer_id=2, reason=preferred)
    R-->>A: PEER_JOINED(peer_id=2, reason=joined)

    A->>R: RELAY_TO_MASTER(data)
    R->>R: Ghi đè peer_id = sender (1)
    R-->>M: RELAY_TO_MASTER(peer_id=1, data)
    M->>R: RELAY_BROADCAST(data)
    R-->>A: RELAY_BROADCAST(peer_id=2, data)

    A--xR: Mất kết nối
    R-->>M: PEER_LEFT(peer_id=1, reason=disconnected)
    Note over R: Giữ slot của A trong RECONNECT_GRACE_SEC
    A->>R: WS mới + RECONNECT(reconnect_token)
    R-->>A: AUTH_OK(peer_id=1, ...)
    R-->>M: PEER_JOINED(peer_id=1, reconnected)

    M->>R: CLOSE_ROOM
    R-->>M: ROOM_CLOSED(reason=master_closed)
    R-->>A: ROOM_CLOSED(reason=master_closed)
    R->>R: Đóng phòng, xóa token, giải phóng bộ nhớ
```

### 4.2. `RELAY_MODE=direct` — tạo phòng bằng `room_id`

```mermaid
sequenceDiagram
    autonumber
    participant H as Client tạo phòng
    participant R as game_relay_server
    participant B as Client khác

    H->>R: WS /ws + CREATE_ROOM(max_players)
    R->>R: Tạo phòng Active, room_id = "r_7KQ2MZPA", H là Master (peer_id=1)
    R-->>H: AUTH_OK(peer_id=1, room_id, master_peer_id=1, reconnect_token)
    R-->>H: MASTER_ASSIGNED(master_peer_id=1, reason=creator)

    B->>R: WS /ws + JOIN_ROOM(room_id="r_7KQ2MZPA")
    R-->>B: AUTH_OK(peer_id=2, room_id, master_peer_id=1, danh sách peers)
    R-->>H: PEER_JOINED(peer_id=2)

    B->>R: RELAY_TO_MASTER(data)
    R-->>H: RELAY_TO_MASTER(peer_id=2, data)
    H->>R: RELAY_TO_PEER(peer_id=2, data)
    R-->>B: RELAY_TO_PEER(peer_id=1, data)

    H->>R: CLOSE_ROOM
    R-->>H: ROOM_CLOSED(reason=master_closed)
    R-->>B: ROOM_CLOSED(reason=master_closed)
```

---

## 5. Vòng đời phòng & tự dọn phòng

```mermaid
stateDiagram-v2
    [*] --> Allocated: allocate (matchmaking)
    [*] --> Active: CREATE_ROOM (direct)
    Allocated --> Active: người đầu tiên AUTH_JOIN thành công
    Allocated --> Closing: không ai vào sau ROOM_JOIN_TIMEOUT_SEC
    Active --> Closing: CLOSE_ROOM từ Master
    Active --> Closing: phòng trống quá ROOM_EMPTY_TIMEOUT_SEC
    Active --> Closing: quá ROOM_MAX_DURATION_SEC
    Active --> Closing: Master rời hẳn và MASTER_DISCONNECT_POLICY=close_room
    Active --> Closing: Master rời hẳn, policy=migrate nhưng không còn ai để chuyển
    Active --> Closing: server tắt (SIGTERM)
    Closing --> [*]: gửi ROOM_CLOSED, đóng kết nối, xóa token
```

| Trạng thái | Ý nghĩa |
|---|---|
| `Allocated` | Phòng đã được tạo bởi `allocate`, chưa có ai vào. Chỉ có ở `matchmaking`. |
| `Active` | Có ít nhất một người đã vào (kể cả đang trong thời gian chờ reconnect). |
| `Closing` | Đang gửi `ROOM_CLOSED`, đóng kết nối và dọn dẹp. Không nhận thêm người. |

Quy tắc tự dọn (giá trị mặc định trong `.env.example`):

| Quy tắc | Biến | Mặc định | Ghi chú |
|---|---|---|---|
| Phòng `Allocated` không ai vào | `ROOM_JOIN_TIMEOUT_SEC` | `90` | Bằng `token_ttl_seconds` (60) + 30s, đúng khuyến nghị của `game_matchmaking_server`. Khi `allocate` gửi `token_ttl_seconds` khác 60, dùng `token_ttl_seconds + 30` nếu giá trị đó lớn hơn. |
| Phòng `Active` không còn ai kết nối | `ROOM_EMPTY_TIMEOUT_SEC` | `15` | Tính từ lúc người cuối cùng ngắt kết nối **và** hết `RECONNECT_GRACE_SEC` của họ. Người đang trong thời gian chờ reconnect vẫn được tính là "có mặt" (slot giữ chỗ). |
| Thời lượng tối đa của phòng | `ROOM_MAX_DURATION_SEC` | `7200` | Tính từ lúc tạo phòng. `0` = không giới hạn. |
| Kết nối chưa xác thực | `AUTH_TIMEOUT_SEC` | `10` | Kết nối WebSocket không gửi gói xác thực đầu tiên trong thời gian này sẽ bị đóng. |

Khi phòng bị xóa: xóa mọi `join_token` chưa dùng và `reconnect_token` của phòng khỏi `TokenStore`, hủy `RoomActor`, giảm `current_rooms`.

Giới hạn số phòng: khi `current_rooms >= MAX_ROOMS`, `allocate` trả `{"accepted": false, "reason": "server_full"}` và `CREATE_ROOM` trả `ERROR SERVER_FULL`. `GET /internal/health` trả `status = "overloaded"` khi đầy phòng.

---

## 6. Master Client: chọn, dự phòng, reconnect, chuyển Master, kick, khóa phòng

### 6.1. Định danh trong phòng

- `peer_id` (`u16`, bắt đầu từ `1`, tăng dần trong phòng, **không tái sử dụng**) được gán khi vào phòng lần đầu và **giữ nguyên khi reconnect**.
- `peer_id = 0` nghĩa là "không có" / "không áp dụng".
- Ở `matchmaking`, mỗi peer có `user_id` lấy từ `allocate`. Ở `direct`, server sinh `user_id` dạng `anon_<peer_id>` (client không tự khai báo danh tính).

### 6.2. Chọn Master ban đầu

**`matchmaking`:**

1. Nếu `allocate` có `master_user_id` và `master_user_id` thuộc danh sách người thật của phòng → đặt làm **Master ưu tiên**.
2. Master ưu tiên vào phòng (`AUTH_JOIN` thành công) → gán Master ngay, gửi `MASTER_ASSIGNED` (`reason=preferred`) cho cả phòng.
3. Nếu chưa có Master và người đầu tiên vào phòng **không phải** Master ưu tiên → bắt đầu đếm `MASTER_JOIN_TIMEOUT_SEC` (mặc định 10s).
4. Hết `MASTER_JOIN_TIMEOUT_SEC` mà Master ưu tiên vẫn chưa vào → gán Master cho **người vào phòng sớm nhất còn kết nối**, gửi `MASTER_ASSIGNED` (`reason=fallback_timeout`). Nếu lúc đó không ai đang kết nối, hoãn tới khi có người vào rồi gán ngay.
5. Nếu không có `master_user_id` (hoặc `master_user_id` không thuộc phòng / là bot) → **người đầu tiên vào phòng** được làm Master ngay, `MASTER_ASSIGNED` (`reason=first_joined`).
6. Master ưu tiên vào **sau khi** đã có Master khác → vào với vai trò client thường, không cướp quyền Master.
7. Trước khi có Master, gói `RELAY_TO_MASTER` từ client được giữ trong hàng đợi nhỏ của phòng (tối đa `PRE_MASTER_QUEUE_SIZE` gói mỗi phòng); đầy thì bỏ gói cũ nhất. Khi Master được gán, chuyển các gói này cho Master theo đúng thứ tự.

**`direct`:** người tạo phòng (`CREATE_ROOM`) luôn là Master ngay, `MASTER_ASSIGNED` (`reason=creator`).

### 6.3. Reconnect ngắn hạn

- Sau khi vào phòng thành công, mỗi peer nhận một `reconnect_token` riêng (32 byte ngẫu nhiên, base64url 43 ký tự) trong `AUTH_OK`.
- Khi kết nối của peer bị đứt (mất mạng, đổi WiFi/4G), phòng giữ **slot** của peer đó trong `RECONNECT_GRACE_SEC` (mặc định 15s) và báo `PEER_LEFT` (`reason=disconnected`) cho những người còn lại.
- Client mở WebSocket mới và gửi `RECONNECT(reconnect_token)` trong thời gian grace → nhận lại đúng `peer_id`, vai trò Master (nếu đang là Master) và danh sách peers hiện tại trong `AUTH_OK`. Phòng gửi `PEER_JOINED` (`reason=reconnected`) cho những người khác.
- Mỗi lần reconnect thành công, server cấp `reconnect_token` **mới** và vô hiệu token cũ. Token chỉ dùng cho đúng peer đó.
- Nếu peer cũ vẫn còn kết nối mà có `RECONNECT` hợp lệ tới (ví dụ kết nối cũ bị treo chưa phát hiện), kết nối cũ bị đóng và thay bằng kết nối mới.
- Hết grace mà không reconnect → peer bị xóa hẳn khỏi phòng (`PEER_LEFT` `reason=left`), `reconnect_token` bị vô hiệu.
- `reconnect_token` sai/hết hạn/phòng đã đóng → `ERROR INVALID_TOKEN` và đóng kết nối.
- Phòng đóng thì mọi `reconnect_token` của phòng mất hiệu lực.
- Phân biệt kiểu ngắt: client gửi WebSocket close frame bình thường (code `1000`/`1001`) → coi là **rời hẳn**, xóa slot ngay và báo `PEER_LEFT` (`reason=left`). Mất kết nối bất thường (rớt mạng, idle timeout, bị ngắt do hàng đợi outbound đầy) → giữ slot trong `RECONNECT_GRACE_SEC` và báo `PEER_LEFT` (`reason=disconnected`). Bị ngắt do vi phạm giao thức hoặc rate limit → rời hẳn.
- Phòng đang **khóa** (`locked = true`) vẫn cho reconnect bình thường (mục 6.7). Peer đã bị **kick** (`KICK_PEER`) thì `reconnect_token` đã bị thu hồi nên không reconnect được (mục 6.6).
- Bảng tổng hợp đầy đủ mọi trường hợp reconnect nằm ở `PROTOCOL_AND_API.md` mục 3.8.

### 6.4. Khi Master mất kết nối

1. Master rớt kết nối → phòng **chưa** đổi Master; chờ Master reconnect trong `RECONNECT_GRACE_SEC`. Trong lúc này, gói `RELAY_TO_MASTER` được giữ tạm như mục 6.2 bước 7.
2. Master reconnect kịp → tiếp tục làm Master, không có sự kiện đổi Master.
3. Master không quay lại (hết grace, hoặc Master chủ động đóng kết nối bằng close frame bình thường — coi là rời hẳn) → áp dụng `MASTER_DISCONNECT_POLICY`:

| `MASTER_DISCONNECT_POLICY` | Hành vi |
|---|---|
| `migrate` (mặc định) | Chọn **peer có `peer_id` nhỏ nhất đang kết nối** làm Master mới, gửi `MASTER_CHANGED(old_master_peer_id, new_master_peer_id, reason)` cho cả phòng. Nếu không còn ai đang kết nối nhưng còn peer đang chờ reconnect → chờ; nếu cuối cùng không còn ai → đóng phòng. |
| `close_room` | Đóng phòng, gửi `ROOM_CLOSED` (`reason=master_left`) cho mọi người còn lại. |

`reason` của `MASTER_CHANGED`: `master_left` (Master rời hẳn).

### 6.5. Master chủ động đóng phòng

Chỉ Master được gửi `CLOSE_ROOM`. Server gửi `ROOM_CLOSED` (`reason=master_closed`) cho cả phòng rồi dọn phòng. Client thường gửi `CLOSE_ROOM` → `ERROR NOT_MASTER`.

### 6.6. Master kick người chơi (`KICK_PEER`)

- Chỉ Master được gửi `KICK_PEER` với `target_peer_id`. Client thường gửi → `ERROR NOT_MASTER`. Master kick chính mình → `ERROR INVALID_FRAME`. Đích không có trong phòng → `ERROR TARGET_NOT_FOUND`.
- Kick được cả peer đang kết nối lẫn peer đang mất kết nối chờ reconnect.
- Khi kick thành công, server theo thứ tự:
  1. **Thu hồi ngay `reconnect_token`** của peer đó → người bị kick **không thể** `RECONNECT` vào lại phòng.
  2. Nếu peer đang kết nối: gửi `KICKED` (kèm chuỗi `reason` tùy chọn, tối đa 128 byte) cho peer đó rồi đóng WebSocket của nó (close code `4000`).
  3. Xóa peer khỏi phòng và giải phóng slot.
  4. Gửi `PEER_LEFT` (`reason=kicked`) cho mọi peer còn lại đang kết nối.
- Kick không phải là lệnh cấm vĩnh viễn theo `user_id`: ở `direct`, người bị kick vẫn có thể `JOIN_ROOM` lại bằng `room_id` nếu phòng không khóa; muốn chặn thì Master khóa phòng (mục 6.7). Ở `matchmaking`, `join_token` đã dùng nên không vào lại được bằng token cũ.

### 6.7. Khóa phòng (`LOCK_ROOM` / `UNLOCK_ROOM`)

- Khóa phòng **khác** với đóng phòng: `CLOSE_ROOM` kết thúc cả phòng, còn khóa phòng chỉ **chặn người mới vào**, những người đang ở trong phòng vẫn chơi bình thường.
- Chỉ Master được gửi `LOCK_ROOM` / `UNLOCK_ROOM` (client thường → `ERROR NOT_MASTER`). Server đặt `room.locked = true` / `false` và gửi `ROOM_LOCK_CHANGED` (`locked`) cho mọi peer đang kết nối khi trạng thái thay đổi. Gửi lặp lại cùng trạng thái thì không làm gì.
- Phòng mới tạo luôn `locked = false`.
- Khi `locked = true`:
  - `JOIN_ROOM` (direct) hoặc `AUTH_JOIN` (matchmaking) của người mới → `ERROR ROOM_LOCKED`. Ở matchmaking, `join_token` không bị đánh dấu đã dùng, nên nếu Master mở khóa trước khi token hết hạn thì người đó vẫn vào được bằng token cũ.
  - Người **đã từng vào phòng** và bị mất kết nối bất thường **vẫn được `RECONNECT`** bằng `reconnect_token` hợp lệ trong `RECONNECT_GRACE_SEC`.
  - Tin nhắn relay và tin nhắn riêng vẫn hoạt động bình thường.
- Trạng thái khóa được giữ nguyên khi đổi Master; Master mới có quyền mở/khóa.
- Peer vào phòng hoặc reconnect biết trạng thái khóa qua `flags` bit1 trong `AUTH_OK`.

---

## 7. Định tuyến gói tin, tin nhắn riêng & chống giả mạo

| Opcode | Hướng | Quy tắc server |
|---|---|---|
| `RELAY_TO_MASTER` | Client thường → Server → Master | Server **ghi đè `peer_id` = `peer_id` của người gửi** trước khi chuyển cho Master. Master nhờ đó luôn biết chính xác ai gửi. Master gửi opcode này → `ERROR INVALID_FRAME`. |
| `RELAY_TO_PEER` | Master → Server → 1 peer | `peer_id` trong header là **đích**. Server chuyển cho peer đích với `peer_id` = `peer_id` của Master. Chỉ Master được gửi, nếu không → `ERROR NOT_MASTER`. Đích không tồn tại/không kết nối → `ERROR TARGET_NOT_FOUND` (không đóng kết nối). |
| `RELAY_BROADCAST` | Master → Server → mọi peer khác | Chuyển cho mọi peer **đang kết nối** trừ Master, với `peer_id` = Master. Chỉ Master được gửi. |
| `RELAY_MULTICAST` | Master → Server → danh sách peer | Payload bắt đầu bằng danh sách `target_peer_ids`; server bỏ phần danh sách và chuyển phần dữ liệu còn lại cho từng đích đang kết nối, `peer_id` = Master. Chỉ Master được gửi. Đích không tồn tại bị bỏ qua. |
| `RELAY_PEER_PRIVATE` | Peer bất kỳ → Server → 1 peer khác | **Tin nhắn riêng**, không cần là Master. Header `peer_id` là **đích**. Server kiểm tra đích đang kết nối trong cùng phòng (nếu không → `ERROR TARGET_NOT_FOUND`), **ghi đè `peer_id` = người gửi** rồi chuyển chỉ cho đích. Chi tiết ở `PROTOCOL_AND_API.md` mục 3.4. |

Nguyên tắc:

- Client **không bao giờ** tự quyết định được `sender_peer_id`; mọi giá trị `peer_id` mà người nhận thấy đều do server ghi.
- Với dữ liệu logic game, client thường chỉ gửi lên Master (`RELAY_TO_MASTER`) và chỉ Master phân phối kết quả (`RELAY_TO_PEER`, `RELAY_BROADCAST`, `RELAY_MULTICAST`).
- Ngoại lệ duy nhất: `RELAY_PEER_PRIVATE` cho phép hai peer bất kỳ gửi riêng cho nhau; server vẫn tự ghi người gửi nên không thể giả mạo.
- Vi phạm quyền Master: gửi `ERROR NOT_MASTER`; nếu một kết nối vi phạm quá `MAX_PROTOCOL_VIOLATIONS` lần (mặc định 5) → đóng kết nối.

---

## 8. Backpressure & chống lạm dụng

Mục tiêu: **một client chậm hoặc phá hoại không bao giờ làm treo phòng hay làm phình RAM**.

| Cơ chế | Biến | Mặc định | Hành vi |
|---|---|---|---|
| Kích thước gói tối đa | `MAX_PACKET_SIZE_BYTES` | `65536` | Tính cả header 4 byte. Vượt quá → `ERROR PACKET_TOO_LARGE` rồi đóng kết nối. Với WebSocket, đặt luôn giới hạn message của thư viện bằng giá trị này. |
| Hàng đợi gửi của mỗi peer | `PEER_OUTBOUND_QUEUE_SIZE` | `256` | `mpsc` bounded. Khi `try_send` thất bại vì đầy (client đọc quá chậm) → ngắt **riêng** peer đó (coi như mất kết nối, vẫn được reconnect trong grace). `RoomActor` không bao giờ `await` khi gửi vào hàng đợi peer. |
| Hàng đợi sự kiện của mỗi phòng | `ROOM_INBOX_SIZE` | `1024` | Bounded. `PeerSession` dùng `try_send`; nếu inbox phòng đầy (phòng quá tải) → bỏ gói relay đó và gửi `ERROR RATE_LIMITED` cho người gửi. |
| Rate limit gói vào | `MAX_PACKETS_PER_SEC` | `120` | Token bucket cho mỗi kết nối (burst = `2 × MAX_PACKETS_PER_SEC`). Vượt quá → bỏ gói + `ERROR RATE_LIMITED`; vượt liên tục quá `RATE_LIMIT_KICK_AFTER` (mặc định 50) gói bị bỏ → đóng kết nối. |
| Hàng đợi trước khi có Master | `PRE_MASTER_QUEUE_SIZE` | `128` | Xem mục 6.2. |
| Số kết nối tối đa | `MAX_CONNECTIONS` | `5000` | Vượt quá → từ chối nâng cấp WebSocket với HTTP `503`. |
| Số phòng tối đa | `MAX_ROOMS` | `200` | Xem mục 5. |
| Keepalive | `WS_PING_INTERVAL_SEC`, `WS_IDLE_TIMEOUT_SEC` | `15`, `45` | Server gửi WebSocket Ping định kỳ; không nhận được gì (kể cả Pong) trong `WS_IDLE_TIMEOUT_SEC` → coi là mất kết nối. Client cũng có thể dùng `PING`/`PONG` ở tầng relay để đo RTT. |

Mọi hàng đợi trong server đều **bounded**. Không dùng channel unbounded.

---

## 9. Tích hợp với `game_matchmaking_server`

Chỉ áp dụng khi `RELAY_MODE=matchmaking`. Chi tiết từng trường ở `docs/PROTOCOL_AND_API.md` mục 5 và 6.

1. **Khởi động:** mở cổng public và cổng control trước, sau đó nếu có `MM_REGISTER_URL` và `MM_REGISTRATION_KEY` thì gọi `POST /api/internal/servers/register` **đúng 1 lần**. Nếu lỗi mạng/5xx/422 (kiểm tra ngược thất bại) → thử lại mỗi 2s, tối đa `REGISTER_RETRY_MAX` lần. Lỗi 401/403/409 → log lỗi và **không** thử lại (cấu hình sai).
2. **Không có vòng lặp gia hạn/heartbeat định kỳ** gửi lên matchmaking. Matchmaking tự kiểm tra `GET /internal/health` khi chọn máy chủ.
3. **`GET /internal/health`:** trả `server_id`, `game_id`, `status` (`ready` / `overloaded` / `draining`), `current_rooms`, `max_rooms`.
4. **`POST /internal/rooms/allocate`:** tạo phòng `Allocated`, lưu `join_token` của từng người thật vào `TokenStore` với TTL `token_ttl_seconds`, ghi nhớ `master_user_id` nếu có. Gọi lại với cùng `match_id` khi phòng còn tồn tại → trả lại kết quả như lần đầu (idempotent).
5. **Tắt êm (`SIGTERM`/`SIGINT`):** chuyển `status` sang `draining`; nếu `DEREGISTER_ON_SHUTDOWN=true` thì gọi `POST /api/internal/servers/deregister` (best-effort, timeout 3s); gửi `ROOM_CLOSED` (`reason=server_shutdown`) cho các phòng đang mở; thoát trong tối đa `SHUTDOWN_GRACE_SEC`.
6. Nếu `MM_REGISTER_URL` hoặc `MM_REGISTRATION_KEY` để trống → không tự đăng ký (dùng khi Admin đã thêm máy chủ thủ công trên trang Admin).

`master_user_id` là trường **tùy chọn mới** trong request `allocate`; nếu `game_matchmaking_server` chưa gửi trường này thì relay vẫn chạy bình thường (người đầu tiên vào phòng làm Master).

---

## 10. Bảo mật & vận hành

- **Secret:** `GAME_SERVER_SECRET` (header `X-Game-Server-Secret`) và `MM_REGISTRATION_KEY` chỉ đọc từ biến môi trường; so sánh secret constant-time (`subtle`).
- **Không log** `join_token`, `reconnect_token`, `GAME_SERVER_SECRET`, `MM_REGISTRATION_KEY`. Log có thể ghi `room_id`, `peer_id`, `user_id`, opcode, mã lỗi.
- **Token:** sinh bằng CSPRNG (`rand::rngs::OsRng` hoặc `getrandom`), 32 byte, mã hóa base64url không padding.
- **Cổng control `9000` không publish ra Internet**; trong `docker-compose.yml` chỉ publish cổng public.
- **TLS:** Phase 1 server chạy `ws://` thuần; production đặt reverse proxy TLS (Nginx, Caddy, Traefik) phía trước để có `wss://`.
- **Origin:** `WS_ALLOWED_ORIGINS` giới hạn header `Origin` của WebSocket khi cần (mặc định `*` cho client Unity native; với WebGL nên liệt kê domain).
- **Log:** JSON có cấu trúc (`tracing` + `tracing-subscriber` định dạng JSON), mức log theo `LOG_LEVEL`.
- **Container:** chạy bằng user không phải root.

---

## 11. Cấu trúc dự án Rust

```text
game_relay_server/
├── Cargo.toml
├── Cargo.lock
├── Dockerfile
├── docker-compose.yml
├── .dockerignore
├── .env.example
├── .gitignore
├── AGENTS.md
├── README.md
├── docs/
│   ├── DESIGN.md
│   ├── PROTOCOL_AND_API.md
│   └── IMPLEMENTATION_PLAN.md
├── src/
│   ├── main.rs              # khởi động, mở listener, xử lý SIGTERM/SIGINT
│   ├── config.rs            # đọc + validate biến môi trường
│   ├── logging.rs           # tracing JSON
│   ├── protocol/
│   │   ├── mod.rs
│   │   ├── opcode.rs        # hằng số opcode, mã lỗi, reason
│   │   ├── frame.rs         # header 4 byte, encode/decode
│   │   └── payload.rs       # codec payload (string u16 len, danh sách peer...)
│   ├── transport/
│   │   ├── mod.rs           # trait Transport, TransportConn
│   │   └── websocket.rs     # WebSocketTransport (Phase 1)
│   ├── session.rs           # PeerSession: handshake, rate limit, reader/writer
│   ├── room/
│   │   ├── mod.rs
│   │   ├── manager.rs       # RoomManager
│   │   ├── actor.rs         # RoomActor: sự kiện, relay, timer
│   │   ├── master.rs        # chọn Master, fallback, migration
│   │   └── tokens.rs        # TokenStore
│   ├── control/
│   │   ├── mod.rs
│   │   ├── internal_api.rs  # /internal/health, /internal/rooms/allocate
│   │   └── public_api.rs    # /api/protocols, /healthz, /ws upgrade
│   └── matchmaking.rs       # register / deregister client
├── tests/
│   ├── protocol_codec.rs
│   └── e2e_*.rs             # client WebSocket giả lập cho kịch bản E2E
└── tools/
    └── allocate_stub/       # script/binary nhỏ gọi allocate để test matchmaking mode
```

Gợi ý thư viện (phiên bản ổn định mới nhất tương thích Rust 1.85+):

| Crate | Dùng cho |
|---|---|
| `tokio` (features `full`) | Runtime async, `mpsc`, timer, signal. |
| `axum` (feature `ws`) | HTTP public + internal, nâng cấp WebSocket. |
| `tokio-tungstenite` | Được `axum` dùng bên dưới; dùng trực tiếp trong test client. |
| `bytes` | `Bytes` zero-copy cho payload. |
| `serde`, `serde_json` | JSON HTTP. |
| `tracing`, `tracing-subscriber` | Log JSON. |
| `rand` hoặc `getrandom` | Sinh token, `room_id`. |
| `base64` | Mã hóa token base64url. |
| `subtle` | So sánh secret constant-time. |
| `reqwest` (rustls) | Gọi register/deregister. |
| `thiserror` | Kiểu lỗi. |

---

## 12. Docker & Docker Compose

### 12.1. `Dockerfile` (multi-stage)

```dockerfile
# syntax=docker/dockerfile:1
FROM rust:1.85-slim-bookworm AS builder
WORKDIR /app
COPY Cargo.toml Cargo.lock ./
COPY src ./src
RUN cargo build --release --locked

FROM debian:bookworm-slim AS runtime
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates curl \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --system --uid 10001 --no-create-home relay
WORKDIR /app
COPY --from=builder /app/target/release/game_relay_server /usr/local/bin/game_relay_server
USER relay
EXPOSE 7778 9000
HEALTHCHECK --interval=10s --timeout=3s --retries=3 \
    CMD curl -fsS http://127.0.0.1:7778/healthz || exit 1
ENTRYPOINT ["/usr/local/bin/game_relay_server"]
```

Có thể đổi sang build musl tĩnh (`rust:1.85-alpine`, target `x86_64-unknown-linux-musl`) nếu muốn image nhỏ hơn; không bắt buộc.

### 12.2. `docker-compose.yml`

Mặc định chạy `RELAY_MODE=direct` để `docker compose up` là test được ngay mà không cần matchmaking. Khi nối với `game_matchmaking_server`, đặt `RELAY_MODE=matchmaking` và gắn relay vào cùng Docker network với matchmaking.

```yaml
services:
  game-relay-server:
    build: .
    container_name: game-relay-server
    restart: unless-stopped
    env_file:
      - .env
    ports:
      - "${PUBLIC_PORT:-7778}:7778"
    # Cổng control 9000 chỉ dùng trong mạng nội bộ, không publish ra host.
    expose:
      - "9000"
    stop_grace_period: 15s
    networks:
      - relay-net
      # Khi chạy cùng game_matchmaking_server, bỏ comment và đặt đúng tên network
      # của stack matchmaking (xem `docker network ls`):
      # - matchmaking-net

networks:
  relay-net:
  # matchmaking-net:
  #   external: true
  #   name: game_matchmaking_server_default
```

Khi nối với matchmaking chạy bằng Docker trên cùng máy:

- `CONTROL_URL=http://game-relay-server:9000`
- `MM_REGISTER_URL=http://admin-api:8082`
- `CLIENT_HOST` = địa chỉ mà **máy client Unity** dùng để tới relay (ví dụ IP LAN của máy chủ, hoặc `127.0.0.1` nếu Unity chạy trên cùng máy).
- `GAME_SERVER_SECRET` phải **trùng** với giá trị bên `game_matchmaking_server`.
