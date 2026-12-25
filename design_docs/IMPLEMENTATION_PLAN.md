# Kế hoạch triển khai Phase 1

Xây Game Relay Server chạy bằng file thực thi Rust hoặc container. Cùng một Relay có thể nhận trận Matchmaking và tạo Phòng trực tiếp. Hai luồng dùng chung vòng đời phòng, WebSocket và ngân sách sức chứa.

## Nguồn chuẩn

- [Thiết kế hệ thống](DESIGN.md)
- [Giao thức và API](PROTOCOL_AND_API.md)
- [Cấu hình mẫu](../.env.example)

Mỗi file bên dưới là một bước triển khai có điều kiện hoàn thành riêng. Thực hiện theo thứ tự hoặc chạy song song các bước có đủ phụ thuộc.

| ưước | File | Phụ thuộc |
|---|---|---|
| 01 | [Khởi tạo chương trình Rust](steps/01-bootstrap.md) | — |
| 02 | [Nạp và lưu cấu hình](steps/02-config.md) | 01 |
| 03 | [WebSocket và codec](steps/03-websocket-codec.md) | 01, 02 |
| 04 | [RoomManager và RoomActor](steps/04-room-core.md) | 02 |
| 05 | [Tạo và vào Phòng trực tiếp](steps/05-direct-room-admission.md) | 03, 04 |
| 06 | [Nhận trận và vào phòng Matchmaking](steps/06-matchmaking-admission.md) | 03, 04 |
| 07 | [Đồng bộ phòng và reconnect](steps/07-room-sync-reconnect.md) | 05, 06 |
| 08 | [Master, bắt đầu và kết thúc trận](steps/08-match-lifecycle.md) | 05–07 |
| 09 | [Relay gameplay và nhắn tin](steps/09-room-messaging.md) | 03, 07 |
| 10 | [Health, Drain, Resume và Config](steps/10-control-api.md) | 02, 04–08 |
| 11 | [Đăng ký và báo trạng thái](steps/11-registration.md) | 10 |
| 12 | [Start, Stop và Reset](steps/12-process-lifecycle.md) | 10, 11 |
| 13 | [Đóng gói file thực thi và container](steps/13-packaging.md) | 12 |
| 14 | [Nghiệm thu tích hợp](steps/14-integration.md) | 01–13 |

ưước 12 có điều kiện nghiệm thu riêng cho thứ tự ghi offline và báo online sau Reset với Matchmaking hiện hành. ưước 14 chỉ hoàn thành khi các luồng đều đạt trên cả hai cách chạy.
