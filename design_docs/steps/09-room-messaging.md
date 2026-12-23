# 09. Relay gameplay và nhắn tin

Phụ thuộc: [03](03-websocket-codec.md), [07](07-room-sync-reconnect.md).

## Thực hiện

- Giữ tuyến gửi dữ liệu gameplay qua Master và payload nhị phân theo giao thức.
- Cho mọi peer đã vào phòng gửi tin cả phòng hoặc gửi riêng trong lúc chờ và trong trận. Gửi cả phòng chỉ tới các peer khác đang kết nối. Gửi riêng chỉ tới đích hợp lệ đang kết nối cùng phòng.
- Gắn `sender_peer_id` từ kết nối đã xác thực. Trả kết quả lệnh cho người gửi. Người nhận nhận sự kiện riêng, không lưu lịch sử hay phát lại khi reconnect.
- Dùng hàng đợi có giới hạn và áp dụng giới hạn tốc độ, kích thước cho từng kết nối.

## Hoàn thành khi

- Peer thường có thể nhắn cả phòng trước trận. Tin riêng không xuất hiện ở peer khác. Đích sai phòng hoặc giả mạo người gửi không vượt qua kiểm tra.
- Peer đọc chậm không làm RoomActor chờ. Dữ liệu gameplay hợp lệ giữ nguyên payload.
