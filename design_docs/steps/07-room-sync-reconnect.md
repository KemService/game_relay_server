# 07. Đồng bộ phòng và reconnect

Phụ thuộc: [05](05-direct-room-admission.md), [06](06-matchmaking-admission.md).

## Thực hiện

- Trả đúng một phản hồi trạng thái sau lần vào hoặc reconnect thành công, thay cho `AUTH_OK`. Gồm peer ID, token reconnect, Master hiện tại, trạng thái phòng, roster, tình trạng kết nối và hạn bắt đầu nếu có.
- Trả mã mời hiện tại cho thành viên Phòng trực tiếp trước trận khi mã còn dùng được. Tạo và xếp phản hồi trước các sự kiện phát sinh sau lần vào.
- Áp dụng `RECONNECT_GRACE_SEC`, tiêu thụ và làm mới token theo đặc tả. Giữ slot thành viên đủ điều kiện. Thu hồi khả năng vào lại khi quyền hết hạn hoặc bị đá.

## Hoàn thành khi

- Sau khi bỏ lỡ đổi Master, đổi mã hoặc bắt đầu trận, client reconnect nhận đúng trạng thái mới nhất.
- Client nối lại trong grace giữ được danh tính phòng. Token đã thay, hết hạn hoặc bị thu hồi không sử dụng được.
