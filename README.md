# game_relay_server

Relay WebSocket cho Phòng trực tiếp và các trận do Game Matchmaking Server cấp. Một Relay có thể phục vụ cả hai luồng.

Khi `MATCHMAKING_ENABLED=false`, Relay không đăng ký game server với Matchmaking và không cần các biến `MM_*` hay `CONTROL_URL`. Direct Room vẫn tạo bằng `POST /api/rooms/direct` và chơi qua `/ws`.

- [Thiết kế kiến trúc](design_docs/DESIGN.md)
- [Đặc tả API và giao thức WebSocket](design_docs/PROTOCOL_AND_API.md)
- [Kế hoạch Phase 1 theo từng bước](design_docs/IMPLEMENTATION_PLAN.md)
- [Biến môi trường mẫu](.env.example)

## Chạy file thực thi

```sh
cargo build --locked --release
cp .env.example .env
# Sửa .env rồi nạp biến môi trường trong shell POSIX.
set -a
. ./.env
set +a
./target/release/game_relay_server
```

Trên Windows, đặt các biến tương ứng trong môi trường PowerShell rồi chạy
`target/release/game_relay_server.exe`. Relay đọc biến môi trường của tiến trình.
`DATA_DIR` mặc định là `./data`. Giữ thư mục này qua các lần khởi động để giữ
`relay.sqlite` (cấu hình Admin, enrollment Matchmaking, admission và tài khoản).
Lần đầu `admin_overrides` trống thì Relay ghi cấu hình vận hành từ biến môi trường
vào SQLite; các lần sau đọc cấu hình đó từ database.
Lần đầu chưa có root thì cần `ADMIN_ROOT_USERNAME` và `ADMIN_ROOT_PASSWORD`.
Mở trang quản trị tại `http://127.0.0.1:9000/admin`.

Để chạy Direct-only, giữ `MATCHMAKING_ENABLED=false` và `DIRECT_ROOMS_ENABLED=true`.
Không cần điền nhóm biến Matchmaking.

## Chạy Docker Compose

Sao chép `.env.example` thành `.env` và điền cấu hình triển khai.

```sh
docker compose up -d --build
docker compose stop
```

Compose gắn volume `relay-data` vào `/data` và publish `PUBLIC_PORT` cùng
`CONTROL_PORT` (mặc định 9000) cho trang quản trị. Đặt `CLIENT_HOST` và
`CLIENT_PORT` theo địa chỉ mà client truy cập.

Direct-only dùng `docker-compose.yml` với `MATCHMAKING_ENABLED=false`, không
kèm `docker-compose.override.yml`. Override đó chỉ dành cho stack Matchmaking
nội bộ (network và TLS).

Để bật Matchmaking, đặt `MATCHMAKING_ENABLED=true` rồi điền
`MM_SERVERS_REGISTER_URL`, `MM_SERVERS_ONLINE_URL`, `MM_SERVERS_OFFLINE_URL`,
`MM_SERVERS_DEREGISTER_URL`, `MM_REGISTRATION_KEY` và `CONTROL_URL`.
Copy bốn URL đầy đủ từ Admin. Matchmaking chọn game theo Registration Key.
Verify cấp thông tin xác thực riêng cho Relay.
Các URL dùng HTTPS. Đặt `CONTROL_URL` thành origin của proxy nội bộ
chuyển tiếp đến listener control. Admin API và Director phải truy cập
được proxy và tin cậy chứng chỉ của nó. Dùng `MM_CA_CERT_PATH` cho CA
riêng của proxy Matchmaking và gắn tệp PEM chỉ đọc vào container Relay.

Compose dùng thời hạn dừng từ `SHUTDOWN_GRACE_SEC`. Giữ volume `relay-data`
khi thay container: enrollment Matchmaking và `server_secret` nằm trong
`/data/relay.sqlite`. Shutdown êm luôn best-effort gọi
`POST /offline` khi Matchmaking bật và đã có `server_secret`; khởi động
lại gọi `/online`. Nếu Matchmaking không còn nhận secret đã lưu, Relay
tự đăng ký lại với cùng `verification_code` (trừ khi `register` trả
`409`, cần xử lý trên Admin).

## Kiểm tra

```sh
cargo test --locked --all-targets
```

Xem [kết quả nghiệm thu Phase 1](design_docs/ACCEPTANCE.md).
