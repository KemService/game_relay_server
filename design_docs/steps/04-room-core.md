# 04. RoomManager và RoomActor

Phụ thuộc: [02](02-config.md).

## Thực hiện

- Tạo RoomManager dùng chung cho Phòng trực tiếp và Matchmaking. Mọi phòng đang giữ chỗ tính vào `MAX_ROOMS`. Hai luồng tranh slot qua cùng thao tác kiểm tra và cấp phát.
- Tách ID phòng nội bộ ổn định khỏi mã mời có thể đổi. Phân biệt phòng chưa có người vào, phòng chờ bắt đầu, trận đang chạy và phòng đã đóng.
- Tuần tự hóa các thao tác thay đổi thành viên hoặc trạng thái trong RoomActor. Dùng hàng đợi bounded và không await khi chuyển message vào hàng đợi của peer.
- Thu hồi mapping và quyền còn lại khi phòng đóng, giải phóng slot đúng một lần.

## Hoàn thành khi

- Tạo đồng thời từ hai luồng không vượt sức chứa. Xử lý timeout, lệnh lặp và đóng trùng không làm rò phòng hay slot.
- Có thể kiểm thử thứ tự vào phòng và bắt đầu trận một cách xác định.
