# 01. Khởi tạo chương trình Rust

Phụ thuộc: không có.

## Thực hiện

- Khởi tạo binary và cấu trúc module cho cấu hình, HTTP, transport, protocol, phòng và đăng ký Matchmaking.
- Kiểm tra `.gitignore` đã loại trừ file cấu hình thật, dữ liệu runtime, khóa và build artifact.
- Thiết lập logging có lọc credential và xử lý lỗi khởi động có kiểm soát.

## Hoàn thành khi

- `cargo fmt --check`, `cargo clippy` và `cargo test` chạy thành công.
- Chương trình báo lỗi rõ khi cấu hình sai, không phát tán secret hay stack trace nội bộ.
