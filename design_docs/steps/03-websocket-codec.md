# 03. WebSocket và codec

Phụ thuộc: [01](01-bootstrap.md), [02](02-config.md).

## Thực hiện

- Dựng listener public, WebSocket `/ws` và trait `Transport`. Thương lượng `relay.v1` bằng `Sec-WebSocket-Protocol` trước khi nâng cấp.
- Mã hóa và giải mã header nhị phân 3 byte gồm opcode và peer ID, không gửi phiên bản trên từng frame. Mã hóa payload điều khiển bằng JSON UTF-8 trong frame nhị phân. Triển khai bảng opcode và kiểu dữ liệu trong [đặc tả giao thức](../PROTOCOL_AND_API.md).
- Ràng buộc kích thước trước cấp phát, kiểm tra payload, thiết lập thời hạn xác thực, giới hạn kết nối và hàng đợi có dung lượng hữu hạn.
- Phân loại lệnh, phản hồi có `request_id` và sự kiện. API game client và phản hồi lệnh có `success`, `error_code`, `error_message`.

## Hoàn thành khi

- Chỉ client chọn được subprotocol hỗ trợ mới mở được WebSocket. Reconnect thương lượng lại phiên bản.
- Codec từ chối frame ngắn, quá lớn, opcode không hợp lệ hoặc payload sai mà không crash. Đơn vị kiểm thử bao phủ ghép lệnh và phản hồi theo request ID.
