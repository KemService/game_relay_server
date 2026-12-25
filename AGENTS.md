# AGENTS.md — game_relay_server

## Nguồn chuẩn
- Bám đúng đặc tả trong `design_docs/DESIGN.md`, `design_docs/PROTOCOL_AND_API.md`, `design_docs/IMPLEMENTATION_PLAN.md` và `.env.example`.
- Các endpoint nội bộ với `game_matchmaking_server` phải khớp contract hiện hành trong `docs/game-logic-server/` của repo Matchmaking. Xác định Master từ `players[].is_room_master` trong Accept.
- Không tự đổi tên trường JSON, opcode, mã lỗi, endpoint, định dạng khung tin nhị phân hay biến môi trường. Nếu thấy mâu thuẫn giữa các tài liệu, báo rõ trước khi sửa.

## Bảo mật & Git (Bắt buộc)
- Tạo `.gitignore` ngay từ đầu. **Tuyệt đối không commit hoặc đưa ra ngoài** file `.env`, secret, Registration Key, private key/cert, file dump hay build artifact (`target/`).
- **Không hardcode** secret, IP, domain hay logic riêng của một game. Giá trị khởi động đi qua biến môi trường (khai báo mẫu trong `.env.example`). Chỉ các trường trong danh sách cho phép mới được Admin cập nhật và lưu bền vững.
- **Không in ra log hoặc trả về trong thông báo lỗi** các dữ liệu nhạy cảm: `join_token`, `reconnect_token`, `GAME_SERVER_SECRET`, `MM_REGISTRATION_KEY`, stack trace nội bộ.
- **Không tin dữ liệu từ mạng:** kiểm tra phiên bản lúc mở WebSocket. Kiểm tra độ dài, opcode và payload trên mọi khung tin nhị phân, kiểm tra kích thước trước khi cấp phát và giới hạn mọi chuỗi đầu vào.
- So sánh Bearer `GAME_SERVER_SECRET` theo constant-time và sinh token bằng CSPRNG.
- Cổng control (`CONTROL_LISTEN_ADDR`) được publish trong `docker-compose.yml` để mở trang quản trị Admin. Không đưa secret, mật khẩu, cookie phiên hay hash ra log/lỗi.
- **Không chạy lệnh phá hủy** (`git reset --hard`, `git push --force`, xóa dữ liệu/volume) khi chưa được hỏi xác nhận.

## Kỷ luật code
- **Tối giản (YAGNI):** chỉ làm đúng phạm vi Phase 1 (MVP), không tự thêm tính năng ngoài đặc tả, không thêm thư viện nếu thư viện chuẩn hoặc crate đã có là đủ.
- Phase 1 **chỉ WebSocket**, nhưng đặt sau trait `Transport` để Phase 2 cắm thêm TCP/KCP mà không sửa `RoomManager`.
- **Không gửi gia hạn/heartbeat định kỳ** lên Matchmaking. Đăng ký khi khởi chạy và khi cần đưa instance trở lại online sau lệnh vòng đời theo contract. Gọi `/offline` khi tắt êm để giữ đăng ký.
- Server luôn tự ghi `sender_peer_id`; không bao giờ tin `peer_id` client gửi trong `RELAY_TO_MASTER`.
- Mọi channel/hàng đợi đều **bounded**; mọi lời gọi mạng đều có timeout rõ ràng; `RoomActor` không bao giờ chờ (`await`) khi gửi vào hàng đợi của một peer.
- Không dùng `.unwrap()`/`.expect()`/`panic!` trên dữ liệu đến từ mạng hoặc từ file cấu hình; trả lỗi có kiểm soát.
- Không sửa lan sang code không liên quan.

## graphify
- Đồ thị codebase nằm tại `graphify-out/` (đã thêm vào `.gitignore`). Phạm vi quét: `.graphifyignore` (bỏ test, Docker, tooling agent).
- Xem `graphify-out/graph.html` hoặc `GRAPH_REPORT.md`.
- Trước khi khám phá code phức tạp: `graphify query "<câu hỏi>"`, `graphify path "A" "B"`, `graphify explain "X"`.
- Sau khi sửa mã nguồn: `graphify update .` (AST-only, không tốn LLM).

