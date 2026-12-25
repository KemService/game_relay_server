# 11. Đăng ký, xác thực và cập nhật trạng thái

Phụ thuộc: [10](10-control-api.md).

## Thực hiện

- Bật listener control và lưu mã xác nhận trước khi đăng ký qua HTTPS. Gửi các callback HTTPS theo contract Matchmaking.
- Sau HTTP 201, chờ Matchmaking gọi Verify khi duyệt. Lưu secret trước khi trả 204. Phát lại cùng mã xác nhận và secret trả lại 204.
- Khi runtime đã xác thực khởi động lại, báo `/online`. Khi tắt êm, gọi `/offline` theo cấu hình để giữ đăng ký. Dùng timeout và retry hữu hạn, không gửi heartbeat.

## Hoàn thành khi

- Thay container với cùng volume giữ được danh tính và quyền truy cập API control.
- Log và lỗi giữ kín Registration Key, mã xác nhận và secret.
