# 13. Đóng gói file thực thi và container

Phụ thuộc: [12](12-process-lifecycle.md).

## Thực hiện

- Dùng cùng binary Rust cho cách chạy trực tiếp và image container. Ghi lệnh build, cách cung cấp biến môi trường và cách chỉ định thư mục dữ liệu.
- Tạo Dockerfile và Docker Compose để gắn volume bền vững cho `DATA_DIR` và chỉ publish cổng public. Control giữ trong mạng nội bộ.
- Dùng tệp mẫu cấu hình trong repo, không đóng gói secret, chứng chỉ hoặc dữ liệu runtime vào image.

## Hoàn thành khi

- Chạy được binary và container với cấu hình tương đương. Client kết nối public, Matchmaking truy cập control qua mạng nội bộ.
- Khi khởi động lại hoặc thay container, thông tin xác thực Matchmaking và cấu hình quản trị được giữ. Docker stop thực hiện tắt êm.
