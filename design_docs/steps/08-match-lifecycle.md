# 08. Master, bắt đầu và kết thúc trận

Phụ thuộc: [05](05-direct-room-admission.md), [06](06-matchmaking-admission.md), [07](07-room-sync-reconnect.md).

## Thực hiện

- Master Phòng trực tiếp có thể đổi mã trước trận. Vô hiệu hóa mã cũ và báo mã mới tới toàn bộ peer, giữ nguyên phòng nội bộ. Master được đá peer trước và trong trận, kể cả peer đang chờ reconnect.
- Master có thể bắt đầu một mình trong hạn mặc định 600 giây kể từ lần kích hoạt phòng. Sau khi bắt đầu, chốt thành viên đủ quyền reconnect, vô hiệu hóa mã và khóa lệnh đổi mã. Khi Master mất kết nối trước trận và hết grace, chuyển quyền cho peer đang kết nối có ID nhỏ nhất mà không đặt lại hạn bắt đầu.
- Phòng Matchmaking tự bắt đầu khi tất cả người thật trong roster đang kết nối. Nếu một người chưa từng vào và token hết hạn, hoặc đến hạn bắt đầu mà còn thiếu người, đóng phòng và giải phóng chỗ.
- Tính thời lượng trận từ lúc bắt đầu. Khi đạt `ROOM_MAX_DURATION_SEC`, báo kết thúc và đóng phòng. Giá trị 0 bỏ giới hạn thời lượng trận.

## Hoàn thành khi

- Master trực tiếp bắt đầu khi chưa có khách. Khách đến sau lúc bắt đầu bị từ chối, thành viên mất kết nối đủ điều kiện có thể vào lại, người bị đá không vào lại được.
- Các thao tác đến sát nhau như đổi mã, vào và bắt đầu được xử lý tuần tự. Người vào trước lệnh bắt đầu có quyền theo roster đã chốt.
- Matchmaking bắt đầu ngay khi đủ người, dọn phòng khi bỏ lỡ hạn vào hoặc hạn bắt đầu. Giới hạn thời lượng không tính thời gian ở lobby.
