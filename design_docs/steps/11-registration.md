# 11. Đăng ký, xác thực và cập nhật trạng thái

Phụ thuộc: [10](10-control-api.md).

## Thực hiện

- Bật listener control và lưu mã xác nhận trước khi đăng ký qua HTTPS. Gửi các callback HTTPS theo contract Matchmaking.
- Sau HTTP 201, chờ Matchmaking gọi Verify khi duyệt. Lưu secret trước khi trả 204. Phát lại cùng mã xác nhận và secret trả lại 204.
- Khi runtime đã xác thực khởi động lại, báo `/online`. Khi tắt êm, gọi `/offline` theo cấu hình (`DEREGISTER_ON_SHUTDOWN`) để giữ đăng ký trên Matchmaking; không xóa `matchmaking_enrollment.json` trên Relay. Dùng timeout và retry hữu hạn, không gửi heartbeat.
- Lưu enrollment trong `DATA_DIR/matchmaking_enrollment.json` (`verification_code`, `server_secret`, `submitted`) bằng ghi nguyên tử. Volume Docker (`relay-data` → `/data`) bắt buộc để giữ credential sau `docker compose up --force-recreate`.
- Nếu `POST /online` trả `401` (secret không còn trên Matchmaking, ví dụ DB Matchmaking bị reset), bỏ `server_secret`, đặt `submitted=false`, giữ `verification_code` và gọi lại `POST /register` trong cùng đợt retry. `409` trên register (URL callback đã bind bản ghi khác) cần xử lý trên Admin, không tự xóa volume.

## Hoàn thành khi

- Thay container với cùng volume giữ được danh tính và quyền truy cập API control; khởi động lại báo `/online` thành công khi bản ghi Matchmaking còn hiệu lực.
- Log và lỗi giữ kín Registration Key, mã xác nhận và secret.
