# 10. Health, Drain, Resume và Config

Phụ thuộc: [02](02-config.md), [04](04-room-core.md), [05](05-direct-room-admission.md), [06](06-matchmaking-admission.md), [08](08-match-lifecycle.md).

## Thực hiện

- Dựng HTTP control listener riêng. Kiểm tra Bearer secret theo constant-time. Áp dụng hình dạng body và HTTP status của Matchmaking.
- Health đếm hoạt động thực tế. Phòng tính từ lần đầu có người vào, người thật đang kết nối, bot thuộc roster của các phòng đã có người vào. Phòng mới giữ chỗ tham gia giới hạn nhưng chưa vào bộ đếm hoạt động.
- Drain và Resume xử lý lặp, xác thực Bearer và nhận JSON `{}`. Drain chặn Accept mới, giữ quyền vào hoặc reconnect ở các trận đã cấp.
- GET/PATCH Config chỉ đọc hoặc ghi những trường cho phép, lưu qua kho cấu hình. Kiểm tra toàn bộ thay đổi trước khi lưu.

## Hoàn thành khi

- Matchmaking đọc được Health và các phản hồi control. Health giảm sau ngắt kết nối và đóng phòng đúng định nghĩa chỉ số.
- Drain không làm rớt người đang chơi. PATCH hỗn hợp hợp lệ và không hợp lệ không ghi một phần. Không trả secret trong Config hay lỗi.
