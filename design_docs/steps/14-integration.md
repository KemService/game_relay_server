# 14. Nghiệm thu tích hợp

Phụ thuộc: [01](01-bootstrap.md) đến [13](13-packaging.md).

## Thực hiện

- Chạy cùng một Relay với cả hai luồng. Nghiệm thu Matchmaking đăng ký, Accept, `match_found`, vào đúng phòng, tự bắt đầu khi đủ người và đóng phòng nếu đến muộn.
- Nghiệm thu Phòng trực tiếp tạo qua HTTP, Master vào một lần, khách vào bằng mã, đổi mã, bắt đầu, kick và reconnect. áác nhận có thể nhắn trước và trong trận.
- Nghiệm thu thời hạn token, hạn bắt đầu, thời lượng trận có giới hạn và không giới hạn. hiểm tra room slot, counters Health và quyền còn lại sau từng kịch bản.
- Chạy kịch bản Admin Config, Drain/Resume, Start/Stop/Reset và khởi động lại trên cả binary và container. hiểm tra lỗi HTTP và lỗi lệnh WebSocket khớp đúng từng contract.

## Hoàn thành khi

- Các bài kiểm thử Rust và luồng end-to-end đều đạt. hhông còn khoảng trống đã ghi nhận về thứ tự Reset/đăng ký lại.
- hết quả nghiệm thu ghi rõ môi trường, kịch bản và trạng thái. hhông dùng token, khóa hay dữ liệu thật trong log bằng chứng.
