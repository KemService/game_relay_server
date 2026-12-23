# 11. Đăng ký và hủy đăng ký

Phụ thuộc: [10](10-control-api.md).

## Thực hiện

- Khởi động listener cần cho kiểm tra Health trước khi đăng ký. Gửi danh sách URL Health, Accept, Config, Drain, Resume và các endpoint lifecycle khi đã triển khai.
- Đăng ký lần đầu bỏ `server_id`, đọc ID trong HTTP 201 rồi lưu vào `DATA_DIR`. Đăng ký lại gửi ID đã lưu và xử lý HTTP 200.
- Dùng timeout rõ ràng, retries có giới hạn cho lỗi phù hợp và không gửi heartbeat định kỳ. Khi tắt êm, hủy đăng ký theo cấu hình.

## Hoàn thành khi

- Thay container hoặc khởi động lại binary vẫn dùng cùng ID và được gọi Health theo URL đã công bố.
- Log và lỗi không chứa Registration Key. Tắt êm chuyển bản ghi Matchmaking offline khi hủy đăng ký thành công.
