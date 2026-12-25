# 12. Start, Stop và Reset

Phụ thuộc: [10](10-control-api.md), [11](11-registration.md).

## Thực hiện

- Tách phần nhận kết nối game khỏi tiến trình và listener control. Start bật lại phần game rồi báo `/online` khi runtime sẵn sàng; Stop dừng phần game, vẫn trả lời control và Health. Xử lý đồng thời và lệnh lặp với chuyển trạng thái rõ ràng.
- Stop và Reset từ chối nếu chưa thể dừng an toàn. Tính cả các phòng đã cấp đang giữ chỗ dù Health chưa ghi nhận hoạt động.
- Reset dựng lại phần game, giữ ID, cấu hình lưu và cờ drain. Đăng ký lại runtime mới bằng ID đã lưu ngay khi Health sẵn sàng, với retry có giới hạn. Matchmaking bảo vệ FinishStop bằng last_registered_at, nên một lần đăng ký mới thành công không bị thao tác ghi offline của yêu cầu Reset cũ ghi đè.
- Dùng cùng luồng shutdown cho tín hiệu hệ điều hành và container. Báo `/offline`, đóng kết nối, thoát trong grace.

## Hoàn thành khi

- Stop giữ được control; Start khôi phục phần game. Sai Bearer hoặc ID bị từ chối, còn trận chưa dừng an toàn trả HTTP 409 đúng contract.
- Kiểm thử với Admin thực cả hai thứ tự: báo online trước và sau FinishStop. Relay trở về online với cùng ID, cấu hình và cờ drain trong cả hai trường hợp.
