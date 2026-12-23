# 06. Nhận trận và vào phòng Matchmaking

Phụ thuộc: [03](03-websocket-codec.md), [04](04-room-core.md).

## Thực hiện

- Triển khai Accept với Bearer và contract Matchmaking hiện hành. Xác thực roster, ID theo loại thành viên, token và vai trò Master theo `is_room_master`.
- Giữ kết quả theo `match_id` để Accept lặp trả cùng địa chỉ và TTL. Chỉ xác nhận thành công sau khi tạo phòng và liên kết token trong cùng thao tác.
- Chỉ người thật có thể vào bằng token Matchmaking. Nhận roster bot để tính số liệu. Không dùng chéo thông tin vào phòng của hai luồng.
- TTL vào mặc định 60 giây, trả qua `token_ttl_seconds`. Hạn bắt đầu là mốc riêng, mặc định 180 giây.

## Hoàn thành khi

- Accept lặp không sinh phòng hay thay token. Full hoặc draining trả HTTP 409 đúng mã và không giữ chỗ.
- Token hợp lệ vào đúng trận. Token bot, sai loại hoặc hết hạn bị từ chối. Từ Accept đến client join không ghi token vào log.
