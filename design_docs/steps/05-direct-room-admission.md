# 05. Tạo và vào Phòng trực tiếp

Phụ thuộc: [03](03-websocket-codec.md), [04](04-room-core.md).

## Thực hiện

- Làm `POST /api/rooms/direct`. Khi công tắc tạo phòng bật, trả `invite_code` và `join_token` của Master. Tắt công tắc chỉ chặn tạo phòng mới.
- Sinh mã mời dạng `42-K7Q2` từ bộ đếm atomic bắt đầu lại ở 1 mỗi lần khởi động và bốn ký tự ngẫu nhiên từ bảng đã chốt. Kiểm tra trùng trên cùng Relay. Sinh token Master bằng CSPRNG.
- Master vào bằng lệnh vào Phòng trực tiếp với token dùng một lần trong 60 giây mặc định. Tiêu thụ token, gán Master và mở phòng chờ cho khách trong một thao tác.
- Khách dùng mã mời sau khi Master vào. Mã mời không có TTL riêng. Dọn phòng nếu Master không vào trước lúc token hết hạn.

## Hoàn thành khi

- Hai kết nối tranh cùng token chỉ có một kết nối nắm quyền Master.
- Mã mời chưa dùng được khi phòng chờ Master. Khách dùng được mã sau đó và nhận vai trò thường.
- Token hết hạn giải phóng phòng. Tắt công tắc tạo phòng không ảnh hưởng đến phòng cũ hoặc Accept của Matchmaking.
