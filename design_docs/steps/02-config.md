# 02. Nạp và lưu cấu hình

Phụ thuộc: [01](01-bootstrap.md).

## Thực hiện

- Đọc biến môi trường theo `../../.env.example`. Tách `DIRECT_ROOMS_ENABLED` khỏi `MATCHMAKING_ENABLED`.
- Xây kho lưu mã xác nhận và secret đã cấp và các trường Admin được phép chỉnh trong `DATA_DIR`. Ghi cấu hình một cách nguyên tử. Nếu lưu thất bại, giữ cấu hình đang áp dụng.
- Cấu hình và giới hạn mới áp dụng cho phòng tạo sau lúc cập nhật. Kiểm tra toàn bộ thay đổi trước khi ghi. Giữ các giá trị Admin không gửi.
- Kiểm tra giới hạn thời gian và giá trị `0` của `ROOM_MAX_DURATION_SEC` theo đặc tả.

## Hoàn thành khi

- Khởi động lại giữ được ID và cấu hình Admin. Giá trị mặc định dùng khi chưa có bản ghi đã lưu.
- Lỗi xác thực hoặc lỗi ghi đĩa không làm thay đổi một phần cấu hình.
