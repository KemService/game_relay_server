# Kế hoạch triển khai — game_relay_server

> Dành cho agent lập trình. Đọc trước `AGENTS.md`, `docs/DESIGN.md` và `docs/PROTOCOL_AND_API.md`.

## Mục lục

1. [Nguyên tắc](#1-nguyên-tắc)
2. [Phase 1 — MVP (chỉ WebSocket)](#2-phase-1--mvp-chỉ-websocket)
3. [Checklist nghiệm thu E2E Phase 1](#3-checklist-nghiệm-thu-e2e-phase-1)
4. [Phase 2 — Mở rộng](#4-phase-2--mở-rộng)

---

## 1. Nguyên tắc

- Làm theo đúng thứ tự các bước bên dưới; mỗi bước dựa trên bước trước.
- **Không cần chạy test sau từng bước nhỏ.** Trong lúc làm chỉ cần đảm bảo code biên dịch được khi cần. Khi hoàn thành toàn bộ Phase 1 mới chạy `cargo build --release`, `cargo test` và toàn bộ checklist E2E ở mục 3.
- Phase 1 chỉ hiện thực **WebSocket**; TCP và KCP để Phase 2, nhưng lớp `Transport` phải được tách ngay từ Phase 1.
- Không thêm tính năng ngoài đặc tả.

---

## 2. Phase 1 — MVP (chỉ WebSocket)

Kết quả cuối Phase 1: `docker compose up` chạy được `game_relay_server` ở cả `RELAY_MODE=direct` và `RELAY_MODE=matchmaking`; ở chế độ matchmaking relay tự đăng ký với `game_matchmaking_server` và nhận phòng qua `POST /internal/rooms/allocate`.

### Bước 1 — Khởi tạo dự án

- `cargo init --name game_relay_server` (một crate binary).
- Thêm dependencies: `tokio` (full), `axum` (ws), `tokio-tungstenite`, `bytes`, `serde`, `serde_json`, `tracing`, `tracing-subscriber` (json), `rand`/`getrandom`, `base64`, `subtle`, `reqwest` (rustls), `thiserror`.
- Tạo `.gitignore` ngay từ đầu: `/target`, `.env`, `*.log`, file dump, khóa/cert (`*.pem`, `*.key`).
- Tạo cây thư mục như `DESIGN.md` mục 11.

### Bước 2 — Cấu hình & `.env`

- `src/config.rs`: đọc toàn bộ biến trong `.env.example`, có giá trị mặc định, validate khi khởi động:
  - `RELAY_MODE` chỉ nhận `matchmaking` hoặc `direct`; `MASTER_DISCONNECT_POLICY` chỉ nhận `migrate` hoặc `close_room`.
  - Ở `matchmaking`, `GAME_SERVER_SECRET` bắt buộc và không được rỗng.
  - Các giá trị số phải > 0 (trừ `ROOM_MAX_DURATION_SEC` cho phép `0` = không giới hạn).
- Ở `direct`, bỏ qua cấu hình matchmaking và tắt tự đăng ký.
- `src/logging.rs`: log JSON theo `LOG_LEVEL`; không bao giờ log token/secret.

### Bước 3 — Codec giao thức nhị phân

- `src/protocol/`: hằng số opcode, mã lỗi, reason; encode/decode header 4 byte big-endian; codec `str`, danh sách peer, payload `AUTH_OK`, `RELAY_MULTICAST`...
- Trả lỗi rõ ràng cho khung ngắn, sai version, opcode lạ, payload sai.
- Viết unit test codec dùng đúng các ví dụ hex ở `PROTOCOL_AND_API.md` mục 7 (chạy cùng `cargo test` ở cuối Phase 1).

### Bước 4 — `RoomManager`, `RoomActor`, Master, Reconnect, tự dọn phòng

- `TokenStore`: `join_token` (kèm hạn dùng, cờ đã dùng) và `reconnect_token`, lưu RAM.
- `RoomManager`: tạo phòng từ `allocate` (matchmaking) hoặc `CREATE_ROOM` (direct), tra token, giới hạn `MAX_ROOMS`, đếm `current_rooms`.
- `RoomActor` (1 task/phòng, inbox bounded): trạng thái `Allocated`/`Active`/`Closing`, danh sách peer, slot chờ reconnect.
- Chọn Master: ưu tiên `master_user_id`, `MASTER_JOIN_TIMEOUT_SEC`, dự phòng người vào sớm nhất; người tạo phòng ở direct (`DESIGN.md` mục 6.2).
- Reconnect bằng `reconnect_token`, cấp token mới mỗi lần, `RECONNECT_GRACE_SEC` (`DESIGN.md` mục 6.3).
- Master mất kết nối: chờ grace rồi `migrate` hoặc `close_room` theo `MASTER_DISCONNECT_POLICY` (`DESIGN.md` mục 6.4).
- Định tuyến relay 4 opcode qua Master, ghi đè `sender_peer_id`, chặn quyền Master, hàng đợi trước-Master (`DESIGN.md` mục 7).
- Tin nhắn riêng `RELAY_PEER_PRIVATE` giữa hai peer bất kỳ, ghi đè `sender_peer_id`, kiểm tra đích (`PROTOCOL_AND_API.md` mục 3.4).
- Master kick người chơi `KICK_PEER`: thu hồi `reconnect_token`, gửi `KICKED`, đóng kết nối, giải phóng slot, báo `PEER_LEFT` (`reason=kicked`) (`DESIGN.md` mục 6.6).
- Khóa/mở khóa phòng `LOCK_ROOM`/`UNLOCK_ROOM`, cờ `locked`, từ chối người mới bằng `ROOM_LOCKED` nhưng vẫn cho `RECONNECT` (`DESIGN.md` mục 6.7).
- Phân biệt ngắt kết nối bình thường và bất thường theo bảng reconnect (`PROTOCOL_AND_API.md` mục 3.8).
- Timer tự dọn: `ROOM_JOIN_TIMEOUT_SEC`, `ROOM_EMPTY_TIMEOUT_SEC`, `ROOM_MAX_DURATION_SEC` (`DESIGN.md` mục 5).
- Idempotent `allocate` theo `match_id`.

### Bước 5 — Lớp `Transport` & WebSocket listener

- Định nghĩa trait `Transport` và `TransportConn` (`inbound`, `outbound`, thông tin kết nối như IP) để Phase 2 cắm thêm TCP/KCP.
- `WebSocketTransport`: mỗi binary message = 1 khung tin; từ chối text message; giới hạn kích thước message = `MAX_PACKET_SIZE_BYTES`; kiểm tra `Origin` theo `WS_ALLOWED_ORIGINS`; WebSocket Ping định kỳ và idle timeout.
- `PeerSession`: chờ gói xác thực đầu tiên trong `AUTH_TIMEOUT_SEC`, rate limit token bucket, đếm vi phạm, task writer đọc hàng đợi outbound bounded (`PEER_OUTBOUND_QUEUE_SIZE`), ngắt peer chậm khi hàng đợi đầy.

### Bước 6 — HTTP public & internal (`axum`)

- Public (`PUBLIC_LISTEN_ADDR`): `GET /ws`, `GET /api/protocols`, `GET /healthz`.
- Internal (`CONTROL_LISTEN_ADDR`): middleware kiểm tra `X-Game-Server-Secret` constant-time; `GET /internal/health`; `POST /internal/rooms/allocate` đúng từng trường như `PROTOCOL_AND_API.md` mục 5, cộng `master_user_id` tùy chọn.

### Bước 7 — Client tự đăng ký với matchmaking

- `src/matchmaking.rs`: khi `RELAY_MODE=matchmaking` và có `MM_REGISTER_URL` + `MM_REGISTRATION_KEY`: gọi register 1 lần sau khi đã mở cổng control, retry theo `PROTOCOL_AND_API.md` mục 6.1.
- Khi `SIGTERM`/`SIGINT`: chuyển `draining`, deregister best-effort nếu `DEREGISTER_ON_SHUTDOWN=true`, gửi `ROOM_CLOSED` (`server_shutdown`), thoát trong `SHUTDOWN_GRACE_SEC`.
- Tuyệt đối không tạo vòng lặp heartbeat định kỳ.

### Bước 8 — Docker

- `Dockerfile` multi-stage và `docker-compose.yml` như `DESIGN.md` mục 12; `.dockerignore` bỏ `target/`, `.env`, `.git/`.
- `README.md`: cách chạy `direct`, cách nối với `game_matchmaking_server`, mô tả ngắn giao thức kèm link tới `docs/`.

### Bước 9 — Công cụ test & kiểm chứng cuối Phase 1

- Viết client WebSocket giả lập trong `tests/` (dùng `tokio-tungstenite`) và `tools/allocate_stub` (gọi `allocate` với `X-Game-Server-Secret`, in ra `join_token` đã gửi để client test dùng).
- Chạy `cargo build --release`, `cargo test`, `docker compose up -d --build`, rồi toàn bộ checklist mục 3.

---

## 3. Checklist nghiệm thu E2E Phase 1

Chuẩn bị: `cp .env.example .env`, `docker compose up -d --build`. Kiểm tra log không chứa token/secret.

### 3.1. Chung

- [ ] `GET /healthz` trả `{"status": "ok"}`; Docker healthcheck healthy.
- [ ] `GET /api/protocols` trả đúng `server_id`, `relay_mode`, `protocol_version = 1`, danh sách `protocols` có `ws`.
- [ ] Khung `PING` nhận lại `PONG` với đúng `client_timestamp`.
- [ ] Gửi WebSocket text message → `ERROR INVALID_FRAME`, kết nối bị đóng.
- [ ] Gửi khung `version = 2` → `ERROR UNSUPPORTED_VERSION`.
- [ ] Gửi khung lớn hơn `MAX_PACKET_SIZE_BYTES` → `ERROR PACKET_TOO_LARGE`, kết nối bị đóng.
- [ ] Mở WebSocket và không gửi gì trong `AUTH_TIMEOUT_SEC` → kết nối bị đóng.
- [ ] Gửi `RELAY_TO_MASTER` khi chưa xác thực → `ERROR NOT_AUTHENTICATED`, kết nối bị đóng.
- [ ] `GET /internal/health` không có hoặc sai `X-Game-Server-Secret` → `401`.

### 3.2. `RELAY_MODE=direct`

- [ ] Client H gửi `CREATE_ROOM(max_players=4)` → nhận `AUTH_OK` với `room_id` dạng `r_XXXXXXXX`, `peer_id=1`, `master_peer_id=1`, `reconnect_token` 43 ký tự; sau đó nhận `MASTER_ASSIGNED` (`reason=creator`).
- [ ] Client B gửi `JOIN_ROOM(room_id)` → nhận `AUTH_OK` (`peer_id=2`, `master_peer_id=1`, danh sách peers có H và B); H nhận `PEER_JOINED(peer_id=2, reason=joined)`.
- [ ] B gửi `RELAY_TO_MASTER` với `peer_id=0` → H nhận `RELAY_TO_MASTER` với `peer_id=2` và payload nguyên vẹn.
- [ ] **Chống giả mạo:** B gửi `RELAY_TO_MASTER` với `peer_id=1` (giả làm H) → H vẫn nhận với `peer_id=2`.
- [ ] H gửi `RELAY_TO_PEER(target=2)` → B nhận với `peer_id=1`.
- [ ] H gửi `RELAY_BROADCAST` → mọi peer khác nhận, H không tự nhận lại.
- [ ] H gửi `RELAY_MULTICAST` tới danh sách peer → chỉ các peer trong danh sách nhận, payload đã bỏ phần danh sách.
- [ ] H gửi `RELAY_TO_PEER` tới peer không tồn tại → `ERROR TARGET_NOT_FOUND`, H không bị ngắt.
- [ ] B gửi `RELAY_BROADCAST`, `RELAY_TO_PEER`, `RELAY_MULTICAST` hoặc `CLOSE_ROOM` → `ERROR NOT_MASTER`.
- [ ] `JOIN_ROOM` với `room_id` không tồn tại → `ERROR ROOM_NOT_FOUND`.
- [ ] Phòng đủ `max_players` → client tiếp theo nhận `ERROR ROOM_FULL`.
- [ ] `AUTH_JOIN` ở chế độ direct → `ERROR MODE_NOT_ALLOWED`.
- [ ] `POST /internal/rooms/allocate` ở chế độ direct → `{"accepted": false, "reason": "draining"}`.
- [ ] **Reconnect:** B ngắt kết nối đột ngột → H nhận `PEER_LEFT(peer_id=2, reason=disconnected)`; B mở kết nối mới gửi `RECONNECT(reconnect_token)` trong `RECONNECT_GRACE_SEC` → nhận `AUTH_OK` với `peer_id=2` và `reconnect_token` mới; H nhận `PEER_JOINED(peer_id=2, reason=reconnected)`.
- [ ] Dùng lại `reconnect_token` cũ sau khi đã reconnect → `ERROR INVALID_TOKEN`.
- [ ] B ngắt và không quay lại quá `RECONNECT_GRACE_SEC` → H nhận `PEER_LEFT(peer_id=2, reason=left)`; `reconnect_token` của B hết hiệu lực.
- [ ] **Master rời, `MASTER_DISCONNECT_POLICY=migrate`:** H rời hẳn và không reconnect trong grace → các peer còn lại nhận `MASTER_CHANGED` với Master mới là peer có `peer_id` nhỏ nhất đang kết nối; Master mới gửi được `RELAY_BROADCAST`.
- [ ] **Master rời, `MASTER_DISCONNECT_POLICY=close_room`:** H rời hẳn và hết grace → các peer còn lại nhận `ROOM_CLOSED(reason=master_left)`.
- [ ] Master rớt mạng rồi reconnect kịp trong grace → vẫn là Master, không có `MASTER_CHANGED`.
- [ ] H gửi `CLOSE_ROOM` → cả phòng nhận `ROOM_CLOSED(reason=master_closed)`; `JOIN_ROOM` vào phòng đó sau đó → `ERROR ROOM_NOT_FOUND`.
- [ ] Mọi người rời phòng quá `ROOM_EMPTY_TIMEOUT_SEC` (cộng grace) → phòng bị xóa, `current_rooms` trong `/internal/health` giảm.

### 3.3. `RELAY_MODE=matchmaking`

Có thể test với `game_matchmaking_server` thật (tạo game + Registration Key trên Admin, cấu hình relay trỏ tới `admin-api`) hoặc với `tools/allocate_stub`.

- [ ] `GET /internal/health` với secret đúng → `200` với `server_id`, `game_id`, `status="ready"`, `current_rooms`, `max_rooms`.
- [ ] Khi có `MM_REGISTER_URL` + `MM_REGISTRATION_KEY`: relay tự đăng ký **đúng 1 lần** lúc khởi động; máy chủ xuất hiện trên Admin (hoặc `pending` nếu key không tự duyệt); sau đó **không** có request đăng ký/heartbeat định kỳ nào trong log.
- [ ] `POST /internal/rooms/allocate` hợp lệ cho 2 người → `{"accepted": true, "client_host", "client_port"}`; gọi lại cùng `match_id` → cùng kết quả, không tạo thêm phòng.
- [ ] Khi `current_rooms >= MAX_ROOMS` → `{"accepted": false, "reason": "server_full"}`; health trả `status="overloaded"`.
- [ ] Hai client gửi `AUTH_JOIN` với `join_token` tương ứng → mỗi client nhận `AUTH_OK` đúng `peer_id`, `team`, danh sách peers.
- [ ] Dùng lại một `join_token` đã dùng → `ERROR INVALID_TOKEN`.
- [ ] `join_token` không tồn tại → `ERROR INVALID_TOKEN`; token quá `token_ttl_seconds` → `ERROR TOKEN_EXPIRED`.
- [ ] `CREATE_ROOM` / `JOIN_ROOM` ở chế độ matchmaking → `ERROR MODE_NOT_ALLOWED`.
- [ ] **Master ưu tiên:** `allocate` có `master_user_id` = người thứ hai; người thứ nhất vào trước → chưa có `MASTER_ASSIGNED` (`AUTH_OK.master_peer_id=0`); người thứ hai vào trong `MASTER_JOIN_TIMEOUT_SEC` → cả phòng nhận `MASTER_ASSIGNED(reason=preferred)` với `peer_id` của người thứ hai.
- [ ] **Dự phòng Master:** `master_user_id` không vào sau `MASTER_JOIN_TIMEOUT_SEC` → người vào sớm nhất đang kết nối được làm Master, cả phòng nhận `MASTER_ASSIGNED(reason=fallback_timeout)`. Nếu người đó vào muộn sau đó → chỉ là client thường.
- [ ] Không có `master_user_id` → người đầu tiên vào phòng làm Master, `MASTER_ASSIGNED(reason=first_joined)`.
- [ ] Gói `RELAY_TO_MASTER` gửi trước khi có Master được chuyển cho Master sau khi Master được gán, đúng thứ tự.
- [ ] Relay giữa client và Master hoạt động như mục 3.2 (bao gồm chống giả mạo và `NOT_MASTER`).
- [ ] Reconnect bằng `reconnect_token` hoạt động như mục 3.2; Master reconnect giữ quyền Master.
- [ ] Phòng `Allocated` không ai vào sau `ROOM_JOIN_TIMEOUT_SEC` → phòng bị xóa; `join_token` của phòng đó → `ERROR INVALID_TOKEN` hoặc `ROOM_NOT_FOUND`.
- [ ] Bot trong `players` (`is_bot=true`) không tính vào sức chứa và không được làm Master.
- [ ] **Backpressure:** một client ngừng đọc (không đọc socket) trong khi Master broadcast liên tục → client đó bị ngắt khi hàng đợi outbound đầy; các client khác trong phòng vẫn nhận gói bình thường, không bị trễ tăng dần; RAM không tăng vô hạn.
- [ ] **Rate limit:** một client gửi quá `MAX_PACKETS_PER_SEC` → nhận `ERROR RATE_LIMITED`; gửi vượt liên tục → bị ngắt.
- [ ] Gửi `SIGTERM` (`docker compose stop`) → health chuyển `draining` trước khi thoát; nếu bật deregister thì gọi `deregister` 1 lần và máy chủ chuyển `offline` trên Admin; các phòng đang mở nhận `ROOM_CLOSED(reason=server_shutdown)`.
- [ ] Với `game_matchmaking_server` thật: 2 client `find_match` → nhận `match_found` → kết nối `ws://<server_host>:<server_port>/ws` → `AUTH_JOIN(join_token)` → được gán Master → relay qua lại thành công.

### 3.4. Tính năng phòng bổ sung (chạy ở cả hai `RELAY_MODE` trừ khi ghi rõ)

**Kick người chơi (`KICK_PEER`)**

- [ ] Master H gửi `KICK_PEER(target=2, reason="bye")` → B nhận `KICKED` với `peer_id=1` và `reason="bye"`, sau đó kết nối của B bị đóng (close code `4000`); các peer còn lại nhận `PEER_LEFT(peer_id=2, reason=kicked)`.
- [ ] **Chặn reconnect sau khi bị kick:** B mở kết nối mới và gửi `RECONNECT` bằng `reconnect_token` cũ → `ERROR INVALID_TOKEN`.
- [ ] Bị kick khi đang mất kết nối chờ reconnect: B rớt mạng bất thường, H kick B trong thời gian grace → B `RECONNECT` → `ERROR INVALID_TOKEN`; slot của B được giải phóng ngay.
- [ ] Client thường gửi `KICK_PEER` → `ERROR NOT_MASTER`.
- [ ] Master gửi `KICK_PEER` nhắm chính mình → `ERROR INVALID_FRAME`.
- [ ] Master gửi `KICK_PEER` tới `peer_id` không có trong phòng → `ERROR TARGET_NOT_FOUND`.
- [ ] `KICK_PEER` với `reason` dài hơn 128 byte → `ERROR INVALID_FRAME`.

**Khóa phòng (`LOCK_ROOM` / `UNLOCK_ROOM`)**

- [ ] Master H gửi `LOCK_ROOM` → mọi peer đang kết nối (kể cả H) nhận `ROOM_LOCK_CHANGED(locked=1)`; phòng vẫn hoạt động, relay vẫn chuyển gói.
- [ ] Direct: phòng đang khóa, client mới gửi `JOIN_ROOM(room_id)` → `ERROR ROOM_LOCKED`.
- [ ] Matchmaking: phòng đang khóa, người chưa vào gửi `AUTH_JOIN(join_token)` → `ERROR ROOM_LOCKED`; sau khi H gửi `UNLOCK_ROOM`, người đó mở kết nối mới và `AUTH_JOIN` lại bằng **cùng** `join_token` (còn hạn) → vào phòng thành công.
- [ ] **Reconnect khi phòng khóa:** phòng đang khóa, B rớt mạng bất thường rồi `RECONNECT(reconnect_token)` trong `RECONNECT_GRACE_SEC` → thành công, nhận `AUTH_OK` với `peer_id` cũ và `flags` bit1 = 1.
- [ ] H gửi `UNLOCK_ROOM` → cả phòng nhận `ROOM_LOCK_CHANGED(locked=0)`; client mới `JOIN_ROOM`/`AUTH_JOIN` vào được.
- [ ] Gửi `LOCK_ROOM` khi phòng đã khóa → không có `ROOM_LOCK_CHANGED` mới, không báo lỗi.
- [ ] Client thường gửi `LOCK_ROOM` hoặc `UNLOCK_ROOM` → `ERROR NOT_MASTER`.
- [ ] Phòng đang khóa, Master đổi do migration → phòng vẫn khóa; Master mới gửi `UNLOCK_ROOM` được.
- [ ] Khóa phòng không đóng phòng: khác `CLOSE_ROOM`, không ai nhận `ROOM_CLOSED`.

**Tin nhắn riêng giữa hai peer (`RELAY_PEER_PRIVATE`)**

- [ ] Client thường B (không phải Master) gửi `RELAY_PEER_PRIVATE` tới C → C nhận `RELAY_PEER_PRIVATE` với `peer_id` = `peer_id` của B; Master và các peer khác không nhận.
- [ ] **Chống giả mạo:** dù B có ghi giá trị `peer_id` nào khác vào header, C luôn nhận gói với `peer_id` = `peer_id` của B (header chỉ dùng để chỉ định đích).
- [ ] Master gửi `RELAY_PEER_PRIVATE` tới một client thường → client đó nhận với `peer_id` của Master.
- [ ] Gửi tới `peer_id` không tồn tại, đã rời, đang mất kết nối chờ reconnect, hoặc chính mình → `ERROR TARGET_NOT_FOUND`, người gửi không bị ngắt.
- [ ] Vẫn chuyển được khi phòng chưa có Master (matchmaking đang chờ Master ưu tiên).
- [ ] Client thường gửi `RELAY_TO_PEER` vẫn bị `ERROR NOT_MASTER` (không bị thay thế bởi tin nhắn riêng).
- [ ] Gói `RELAY_PEER_PRIVATE` tính vào `MAX_PACKETS_PER_SEC` và bị chặn nếu vượt `MAX_PACKET_SIZE_BYTES`.

**Reconnect sau khi mất kết nối (`RECONNECT`)**

- [ ] B rớt mạng bất thường (đóng TCP đột ngột, không gửi close frame) → những người khác nhận `PEER_LEFT(reason=disconnected)`; B `RECONNECT` trong grace → đúng `peer_id` cũ, `reconnect_token` mới; những người khác nhận `PEER_JOINED(reason=reconnected)`.
- [ ] B đóng WebSocket bình thường (close code `1000`) → những người khác nhận `PEER_LEFT(reason=left)`; B `RECONNECT` bằng token cũ → `ERROR INVALID_TOKEN`.
- [ ] B không đọc dữ liệu quá `WS_IDLE_TIMEOUT_SEC` → bị coi là mất kết nối bất thường và vẫn reconnect được trong grace.
- [ ] `RECONNECT` khi kết nối cũ của B vẫn mở → kết nối cũ bị đóng, kết nối mới nhận `peer_id` cũ.
- [ ] `RECONNECT` sau khi hết `RECONNECT_GRACE_SEC` → `ERROR INVALID_TOKEN`.
- [ ] `RECONNECT` sau khi phòng đã đóng → `ERROR INVALID_TOKEN`.
- [ ] Master rớt mạng bất thường rồi reconnect trong grace → vẫn là Master, không có `MASTER_CHANGED`; quá grace → áp dụng `MASTER_DISCONNECT_POLICY`.

---

## 4. Phase 2 — Mở rộng

Chỉ làm khi được yêu cầu.

1. **TCP listener** (`ENABLE_TCP=true`, `TCP_LISTEN_ADDR`, mặc định `:7777`): hiện thực `Transport`; khung trên dây = `u32` big-endian độ dài relay frame + relay frame (giống hệt nội dung 1 WebSocket binary message). Cùng `PeerSession`, cùng giao thức.
2. **KCP listener** (`ENABLE_KCP=true`, `KCP_LISTEN_ADDR`, mặc định `:7779`, UDP) bằng `tokio-kcp`: mỗi KCP stream message mang 1 relay frame; cấu hình tham số KCP (`nodelay`, `interval`, `resend`, `nc`) qua `.env`.
3. Cập nhật `GET /api/protocols` để liệt kê các giao thức đang bật. Client dùng giao thức khác nhau vẫn chơi chung một phòng.
4. **Prometheus `/metrics`** trên cổng control: số kết nối, số phòng, gói relay/giây, số lần ngắt do backpressure/rate limit.
5. **TLS:** khuyến nghị kết thúc TLS ở reverse proxy (`wss://`); nếu cần TLS trực tiếp trong relay thì dùng `tokio-rustls`.
