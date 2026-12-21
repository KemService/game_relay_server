# AGENTS.md — game_relay_server

## Nguồn chuẩn
- Bám đúng đặc tả trong `docs/DESIGN.md`, `docs/PROTOCOL_AND_API.md`, `docs/IMPLEMENTATION_PLAN.md` và `.env.example`.
- Các endpoint nội bộ với `game_matchmaking_server` phải khớp từng trường với contract của `game_matchmaking_server` (cộng trường tùy chọn `master_user_id` trong `POST /internal/rooms/allocate`).
- Không tự đổi tên trường JSON, opcode, mã lỗi, endpoint, định dạng khung tin nhị phân hay biến môi trường. Nếu thấy mâu thuẫn giữa các tài liệu, báo rõ trước khi sửa.

## Bảo mật & Git (Bắt buộc)
- Tạo `.gitignore` ngay từ đầu. **Tuyệt đối không commit hoặc đưa ra ngoài** file `.env`, secret, Registration Key, private key/cert, file dump hay build artifact (`target/`).
- **Không hardcode** secret, IP, domain hay logic riêng của một game; mọi cấu hình đi qua biến môi trường (khai báo mẫu trong `.env.example`).
- **Không in ra log hoặc trả về trong thông báo lỗi** các dữ liệu nhạy cảm: `join_token`, `reconnect_token`, `GAME_SERVER_SECRET`, `MM_REGISTRATION_KEY`, stack trace nội bộ.
- **Không tin dữ liệu từ mạng:** kiểm tra độ dài, `version`, opcode, định dạng payload của mọi khung tin nhị phân; kiểm tra kích thước trước khi cấp phát; giới hạn mọi chuỗi đầu vào.
- So sánh `X-Game-Server-Secret` theo constant-time; sinh token bằng CSPRNG.
- Cổng control nội bộ (`CONTROL_LISTEN_ADDR`) không được publish ra Internet trong `docker-compose.yml`.
- **Không chạy lệnh phá hủy** (`git reset --hard`, `git push --force`, xóa dữ liệu/volume) khi chưa được hỏi xác nhận.

## Kỷ luật code
- **Tối giản (YAGNI):** chỉ làm đúng phạm vi Phase 1 (MVP), không tự thêm tính năng ngoài đặc tả, không thêm thư viện nếu thư viện chuẩn hoặc crate đã có là đủ.
- Phase 1 **chỉ WebSocket**, nhưng đặt sau trait `Transport` để Phase 2 cắm thêm TCP/KCP mà không sửa `RoomManager`.
- **Không thêm cơ chế gia hạn/heartbeat định kỳ** gửi lên `game_matchmaking_server`; chỉ đăng ký 1 lần lúc khởi động và deregister khi tắt êm.
- Server luôn tự ghi `sender_peer_id`; không bao giờ tin `peer_id` client gửi trong `RELAY_TO_MASTER`.
- Mọi channel/hàng đợi đều **bounded**; mọi lời gọi mạng đều có timeout rõ ràng; `RoomActor` không bao giờ chờ (`await`) khi gửi vào hàng đợi của một peer.
- Không dùng `.unwrap()`/`.expect()`/`panic!` trên dữ liệu đến từ mạng hoặc từ file cấu hình; trả lỗi có kiểm soát.
- Không sửa lan sang code không liên quan.

