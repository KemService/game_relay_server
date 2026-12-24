# Nghiệm thu Phase 1, bước 08–14

## Contract Register và Verify

Kiểm thử trên stack Docker phát triển mới với PostgreSQL, Redis và volume Relay riêng. Đối chiếu contract Matchmaking tại commit `d64fcbd` và áp dụng bản sửa thứ tự Reset trong worktree.

- Relay tự đăng ký và được duyệt qua Verify trên HTTPS nội bộ. Admin Ping, Drain, Reset, Resume, Stop và Start phản hồi thành công. Reset giữ cờ drain và instance trở lại online.
- Docker stop chuyển bản ghi sang offline. Khởi động Relay với cùng volume báo online bằng thông tin xác thực đã lưu.
- Hai client nhận `match_found`, vào cùng phòng Relay và chuyển sang trạng thái đang chơi.
- Toàn bộ 33 test Rust, `go test ./...` và test tích hợp `TestServerControls` đạt. Test tích hợp kiểm tra cả hai thứ tự hoàn tất giữa `/online` và bước ghi offline của Reset.

## Kết quả với contract trước

Kết quả bên dưới dùng contract Matchmaking tại commit `365a39b`.

Nghiệm thu ngày 23/12/2026 trên Linux x86_64 với Rust 1.100.1,
Docker Engine 29.10.2 và Docker Compose 5.8.1. File thực thi Rust chạy
trực tiếp trong môi trường Debian dùng chung mạng kiểm thử với Matchmaking.
Image release chạy qua Docker Compose. Smoke test riêng trên Ubuntu WSL
xác nhận file thực thi phục vụ `/healthz` và thoát thành công sau SIGTERM.

Cả hai cách chạy dùng stack Matchmaking cô lập gồm Admin API, Frontend, Director,
MMF, Open Match, PostgreSQL và Redis. Tài liệu và mã Matchmaking dùng để đối
chiếu contract ở commit `365a39b`. Các kịch bản chỉ sử dụng dữ liệu thử.

| Kịch bản | Binary Linux | Docker Compose |
|---|---|---|
| Đăng ký với Admin, callback Health và công bố endpoint control | Đạt | Đạt |
| Frontend nhận `match_found` từ Matchmaking, hai client vào cùng phòng Relay và trận tự bắt đầu | Đạt | Đạt |
| Token Matchmaking hết hạn khi người chơi đến muộn, phòng được dọn | Đạt | Đạt |
| Tạo Phòng trực tiếp, đổi mã, từ chối mã cũ và khách đến sau Start, reconnect và kick | Đạt | Đạt |
| Chat cả phòng ở lobby, chat riêng trong trận, kiểm tra ID người gửi và Health sau disconnect | Đạt | Đạt |
| Hạn bắt đầu, giới hạn thời lượng tính từ lúc Start và thời lượng bằng 0 | Đạt | Đạt |
| Config PATCH hợp lệ và bản vá hỗn hợp bị từ chối toàn bộ, Drain/Resume và Health | Đạt | Đạt |
| Stop giữ control hoạt động, Start đưa Relay online, Stop/Reset trả 409 khi phòng còn giữ chỗ | Đạt | Đạt |
| Reset đăng ký trước và sau `FinishStop`, giữ ID, cấu hình và cờ drain | Đạt | Đạt |
| SIGTERM hoặc Docker stop đưa bản ghi offline, khởi động lại hoặc thay container giữ ID và cấu hình | Đạt | Đạt |
| Cổng 7778 được publish và Admin gọi cổng 9000 qua mạng Docker | — | Đạt |

`cargo test --locked --all-targets` đạt **33/33** bài. Bộ test kiểm tra thêm
payload gameplay giữ nguyên, Relay tự ghi ID người gửi, chat riêng đến đúng
peer, hàng đợi đầy chỉ ngắt peer đọc chậm, bot và người thật được đếm đúng,
và phòng Matchmaking cùng phòng trực tiếp dùng chung sức chứa.

Hai thứ tự Reset được ép bằng proxy HTTP trong mạng kiểm thử. Ở lượt đầu,
proxy chuyển Reset vào Relay và đợi Admin xử lý xong lần đăng ký lại trước khi
trả xác nhận Reset về Admin. Admin giữ bản ghi online sau `FinishStop`. Ở lượt
sau, proxy giữ request đăng ký lại đến khi Admin trả xác nhận Reset và bản ghi
đã offline, rồi cho đăng ký lại đi qua. Bản ghi trở về online với cùng ID.
Cả hai lượt xác nhận Health vẫn báo `DRAINING` và giữ giới hạn phòng đã lưu.

Health dùng định nghĩa của Relay cho `active_matches`, gồm cả lobby đã có
người vào. Phòng chỉ giữ chỗ vẫn được tính khi kiểm tra sức chứa và độ an toàn
của Stop/Reset. [Thiết kế Relay](DESIGN.md)
