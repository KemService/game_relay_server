# game_relay_server

Relay WebSocket cho Phòng trực tiếp và các trận do Game Matchmaking Server cấp. Một Relay có thể phục vụ cả hai luồng.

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
ID, cấu hình Admin và trạng thái tạm dừng nhận trận.

## Chạy Docker Compose

Sao chép `.env.example` thành `.env` và điền cấu hình triển khai.

```sh
docker compose up -d --build
docker compose stop
```

Compose gắn volume `relay-data` vào `/data` và chỉ publish cổng
`PUBLIC_PORT` cho HTTP public và WebSocket. Đặt `CLIENT_HOST` và
`CLIENT_PORT` theo địa chỉ mà client truy cập. Để bật Matchmaking, điền
`GAME_ID`, `GAME_SERVER_SECRET`, `MM_REGISTER_URL` và `MM_REGISTRATION_KEY`.
Đặt `CONTROL_URL` thành URL nội bộ mà Admin và Director cùng truy cập được,
ví dụ `http://game-relay-server:9000` trên mạng Docker dùng chung. Nếu hai
stack Compose chạy riêng, khai báo mạng ngoài dùng chung cho các service
này trong file Compose override của môi trường triển khai.

Compose dùng thời hạn dừng từ `SHUTDOWN_GRACE_SEC`. Giữ volume khi thay
container để Relay đăng ký lại bằng cùng ID.

## Kiểm tra

```sh
cargo test --locked --all-targets
```

Xem [kết quả nghiệm thu Phase 1](design_docs/ACCEPTANCE.md).
