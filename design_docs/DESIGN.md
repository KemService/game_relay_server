# Thiết kế kiến trúc Game Relay Server

Phase 1 dùng Rust và WebSocket qua `Transport`. Một tiến trình có thể vừa tiếp nhận trận từ Game Matchmaking Server vừa mở Phòng trực tiếp cho client. Đặc tả dữ liệu nằm trong [Giao thức và API](PROTOCOL_AND_API.md). Thứ tự phát triển và nghiệm thu nằm trong [Kế hoạch triển khai](IMPLEMENTATION_PLAN.md).

## Kiến trúc

```mermaid
flowchart LR
    Client[Game Client] --> Public[HTTP public và WebSocket]
    Matchmaking[Matchmaking Director và Admin] --> Control[HTTP control nội bộ]
    Public --> Manager[RoomManager]
    Control --> Manager
    Manager --> Actor[RoomActor theo phòng]
    Actor --> Queue[Hàng đợi outbound theo peer]
    Queue --> Public
    Control --> State[Thư mục dữ liệu]
```

| Thành phần | Trách nhiệm |
|---|---|
| HTTP public | Khám phá giao thức, tạo Phòng trực tiếp và nâng cấp WebSocket tại `/ws`. Khai báo khả năng hiện tại để SDK chọn luồng vào phòng. |
| HTTP control | Health, Accept, Config, Drain, Resume, Start, Stop và Reset. Xác thực Bearer `GAME_SERVER_SECRET` và giữ định dạng của Matchmaking. |
| `Transport`, `PeerSession` | Thương lượng giao thức một lần qua `Sec-WebSocket-Protocol` (`relay.v1`), kiểm tra khung nhị phân và quản lý kết nối. Khung dùng opcode và `peer_id` trong header 3 byte, với `peer_id` kiểu `u16` big-endian. |
| `RoomManager` | Giữ sức chứa dùng chung, tra cứu phòng theo `room_id`, `match_id` hoặc mã mời, quản lý vòng đời actor và bộ đếm Health. |
| `RoomActor` | Tuần tự hóa xác thực, vào và rời phòng, chuyển Master, đổi mã, bắt đầu và kết thúc trận. Kiểm tra quyền từ kết nối đã xác thực. |
| Kho xác thực | Giữ quyền vào và reconnect theo phòng, loại thông tin xác thực, peer, TTL và trạng thái đã dùng. Dọn quyền khi rời phòng, hết hạn, bị kick hoặc phòng đóng. |
| Bộ giám sát tiến trình | Giữ HTTP control khi dừng runtime phòng và WebSocket. Quản lý đăng ký, cấu hình bền vững và tắt êm. |

`DIRECT_ROOMS_ENABLED` điều khiển tạo Phòng trực tiếp và `MATCHMAKING_ENABLED` điều khiển tích hợp Matchmaking. Hai khả năng độc lập. Tắt Phòng trực tiếp chặn yêu cầu tạo mới. Phòng đã tạo tiếp tục theo vòng đời và quyền vào hoặc reconnect của chúng.

## Hai luồng cấp phòng

| Hành vi | Phòng trực tiếp | Phòng Matchmaking |
|---|---|---|
| Cấp phòng | Client gọi `POST /api/rooms/direct`. Relay đặt chỗ và trả mã mời cùng `join_token` của Master. | Director gọi `POST <accept_url>` với `match_id` và danh sách thành viên. Relay giữ chỗ và trả endpoint client cùng TTL token theo contract. |
| Vào phòng | SDK dùng lệnh vào Phòng trực tiếp. Master trình token một lần. Khách trình mã mời sau khi Master vào. | SDK dùng `AUTH_JOIN` với `join_token` từ `match_found`. Mỗi người thật có token riêng. Bot có trong danh sách và được đếm nhưng không mở WebSocket peer. |
| Master ban đầu | Peer đầu tiên sử dụng thành công token Master. Việc tiêu thụ token, gán Master và mở quyền vào bằng mã mời diễn ra trong cùng thao tác. | `is_room_master` xác định người thật được ưu tiên làm Master. Áp dụng thời gian chờ và quy tắc dự phòng `MASTER_JOIN_TIMEOUT_SEC` của Relay nếu người đó chưa vào. |
| Bắt đầu | Master có thể gửi lệnh bắt đầu khi ở một mình. | Tự bắt đầu ngay khi mọi người thật trong danh sách Accept đang kết nối. Bot không cản điều kiện bắt đầu và Master không thể bỏ qua điều kiện đủ người. |
| Hết hạn trước trận | Token Master mặc định 60 giây từ khi tạo phòng. Sau khi Master vào, thời hạn bắt đầu mặc định 600 giây. | Token vào mặc định 60 giây từ Accept, hạn bắt đầu mặc định 180 giây từ Accept. Nếu một người thật chưa vào khi hết hạn token, đóng phòng ngay dù hạn bắt đầu còn thời gian. |

Một Accept thành công đặt chỗ, lưu quyền vào phòng và chốt phản hồi trong một thao tác nhất quán. Gọi lại cùng `match_id` dùng kết quả lần đầu và không tạo phòng hoặc cấp thêm quyền. Cần giới hạn vòng đời bản ghi kết quả theo cơ chế hết hạn và retry của Matchmaking. Từ chối vì đầy hoặc drain trả HTTP 409 theo contract, không thay đổi trạng thái phòng.

## Định danh phòng, mã mời và sức chứa

- `room_id` nội bộ ổn định suốt đời phòng. Khóa tra cứu `match_id` thuộc luồng Matchmaking. `invite_code` là khóa riêng có thể đổi của Phòng trực tiếp. Kết nối, token reconnect, và quyền Master gắn với định danh ổn định.
- Mã mời có dạng `42-K7Q2`, gồm số thập phân từ `AtomicU64` bắt đầu lại từ 1 theo tiến trình, dấu `-` và bốn ký tự CSPRNG trong `ABCDEFGHJKLMNPQRSTUVWXYZ23456789`. Bộ đếm sống qua Start, Stop và Reset runtime cùng tiến trình. Kiểm tra trùng khi công bố mã trong cùng thao tác với thay đổi trạng thái. Thử lại hữu hạn nếu cần.
- Cả hai luồng chiếm một chỗ trong `MAX_ROOMS` ngay khi cấp phòng. Sức chứa phòng đếm người thật đã kết nối và các chỗ cần giữ. Matchmaking kiểm tra roster người thật tại Accept. Phòng trực tiếp kiểm tra giá trị client yêu cầu theo `ROOM_MAX_PLAYERS` và giữ chỗ Master trước lượt vào đầu.
- Mã mời chưa dùng được khi đang chờ Master. Trước trận, mã không có TTL riêng và dùng được khi phòng nhận khách. Khi Master đổi mã, Relay thu hồi mã cũ, công bố mã mới và phát sự kiện cho mọi peer đang kết nối. Khi bắt đầu hoặc đóng phòng, Relay loại mã khỏi chỉ mục nhận khách. Sau khi bắt đầu, lệnh đổi mã bị từ chối.

## Vòng đời phòng và hạn thời gian

```mermaid
stateDiagram-v2
    [*] --> WaitingForFirstJoin: Cấp phòng
    WaitingForFirstJoin --> Lobby: Join hợp lệ đầu tiên
    Lobby --> InMatch: Bắt đầu hợp lệ
    WaitingForFirstJoin --> Closed: Hết quyền join hoặc tắt êm
    Lobby --> Closed: Quá hạn bắt đầu, trống hoặc đóng
    InMatch --> Closed: Hết thời lượng, trống hoặc đóng
    Closed --> [*]
```

Trong Phòng trực tiếp, join hợp lệ đầu tiên luôn là Master. Trong Matchmaking, join hợp lệ đầu tiên mở lobby và actor kiểm tra đủ người sau mỗi thay đổi hiện diện. Cho phép chuyển ngay từ lobby sang đang chơi nếu điều kiện đã đủ. Khi bắt đầu, actor chốt danh sách thành viên cùng lúc với chuyển trạng thái. Các lệnh join, bắt đầu, đổi mã, kick, reconnect và timer được xử lý tuần tự để có kết quả rõ ràng nếu đến gần nhau.

| Biến | Mặc định | Mốc tính |
|---|---:|---|
| `DIRECT_MASTER_JOIN_TIMEOUT_SEC` | 60 giây | Từ khi cấp Phòng trực tiếp thành công. Master chưa vào khi hết hạn thì đóng phòng. |
| `MATCHMAKING_JOIN_TOKEN_TTL_SEC` | 60 giây | Từ Accept thành công. Người đã vào dùng quy tắc reconnect sau khi mất kết nối. |
| `DIRECT_MATCH_START_TIMEOUT_SEC` | 600 giây | Từ lúc Master đầu tiên kích hoạt phòng. Chuyển Master giữ mốc cũ. |
| `MATCHMAKING_MATCH_START_TIMEOUT_SEC` | 180 giây | Từ Accept thành công. Hết hạn và chưa bắt đầu thì đóng. |
| `MASTER_JOIN_TIMEOUT_SEC` | 10 giây | Từ lúc người đầu tiên vào phòng Matchmaking nếu người đó không phải Master ưu tiên. |
| `ROOM_MAX_DURATION_SEC` | 7200 giây | Từ lúc bắt đầu trận. `0` là không giới hạn. |
| `ROOM_EMPTY_TIMEOUT_SEC` | 15 giây | Từ lúc phòng đã mở không còn kết nối hoặc chỗ giữ hợp lệ. |
| `RECONNECT_GRACE_SEC` | 15 giây | Từ lúc Relay xác định peer ngắt kết nối bất thường. |
| `AUTH_TIMEOUT_SEC` | 10 giây | Từ lúc nâng cấp WebSocket thành công. |

Dùng đồng hồ đơn điệu cho timer. Thay đổi cấu hình quản trị áp dụng cho phòng mới. Các timer cũ giữ cấu hình đã chốt tại thời điểm cấp phòng. Nếu đóng phòng, actor gửi `ROOM_CLOSED` cho peer đang kết nối, thu hồi quyền vào và reconnect, bỏ mã khỏi chỉ mục và giải phóng đúng một chỗ. Tính thời lượng trận từ lúc chuyển `InMatch`.

## Master, kick và reconnect

- `peer_id` là `u16`, cấp tăng từ 1 trong phòng và giữ nguyên khi reconnect. `0` biểu thị chưa có peer, chẳng hạn chưa chọn Master. Khi hết miền ID, xử lý lỗi có kiểm soát. Relay lấy người gửi từ kết nối đã xác thực.
- Master có quyền điều khiển phòng. `LOCK_ROOM`, `UNLOCK_ROOM`, `CLOSE_ROOM` và `KICK_PEER` tuân theo đặc tả API. Mở khóa lobby không mở lại quyền cho người mới sau bắt đầu. Kick được peer đang kết nối hoặc đang được giữ chỗ reconnect. Thu hồi token trước khi giải phóng chỗ và phát sự kiện. Trước trận, Master có thể đổi mã mời nếu muốn thu hồi mã mà một người đã biết.
- Mất kết nối bất thường giữ peer và quyền trong thời gian grace. Reconnect kiểm tra phòng, peer và quyền vào lại. Token cũ mất hiệu lực khi cấp token mới. Chuyển kết nối đồng thời phải bảo đảm chỉ một phiên còn hiệu lực. Rời hẳn hoặc bị kick xóa quyền reconnect ngay.
- Với Phòng trực tiếp trước trận, Master mất kết nối giữ quyền trong grace. Hết grace, chuyển cho peer đang kết nối có `peer_id` nhỏ nhất và báo `MASTER_CHANGED`. Mốc bắt đầu trận giữ nguyên. Nếu chưa có peer kết nối nhưng còn peer giữ chỗ, đợi họ reconnect trước khi chọn. Dọn phòng theo quy tắc phòng trống nếu cuối cùng hết chỗ giữ. Các tình huống khác áp dụng `MASTER_DISCONNECT_POLICY` theo đặc tả.
- Với Matchmaking, token đã dùng không dùng lại để vào sau khi rời. Nếu trước trận roster không thể đạt đủ người vì một người đã rời hẳn, bị kick hoặc hết grace, đóng phòng theo quy tắc không đủ người. Trận đã bắt đầu giữ quyền reconnect cho các thành viên còn hợp lệ.

- Trong Matchmaking, gán Master ưu tiên khi người đó vào và chưa có Master. Nếu hết hạn chờ, gán người vào sớm nhất đang kết nối hoặc đợi lần vào tiếp theo nếu phòng đang vắng. Master ưu tiên vào muộn là thành viên thường sau khi đã gán người thay thế. Nếu roster không chỉ định Master, gán người vào đầu tiên. Việc chọn Master không thay đổi điều kiện cần đủ người thật để bắt đầu trận.

## Giao tiếp với SDK và nhắn tin

Sau mỗi lần vào hoặc reconnect thành công, Relay gửi một phản hồi chứa `peer_id`, token reconnect mới và trạng thái phòng hiện tại. Trạng thái gồm giai đoạn, Master, danh sách thành viên và tình trạng kết nối, hạn bắt đầu nếu còn áp dụng và mã mời hiện tại khi Phòng trực tiếp đang nhận khách. RoomActor xếp phản hồi này trước sự kiện phát sinh sau lần vào hoặc reconnect. SDK thay trạng thái cũ rồi áp dụng sự kiện theo thứ tự. Sau bắt đầu, trạng thái không chứa mã mời.

Lệnh SDK dùng `request`, kết quả dùng `response` có cùng `request_id`, và sự kiện từ Relay dùng `event`. API HTTP phía game client và phản hồi lệnh dùng `success`, `error_code`, `error_message`, `data`. Hai trường lỗi là `null` khi thành công. Payload điều khiển dùng JSON UTF-8 bên trong frame nhị phân. API giữa Relay và Matchmaking giữ contract của Matchmaking.

Peer đã xác thực có thể nhắn cả phòng hoặc nhắn riêng trước và trong trận. Gửi cả phòng chuyển tới peer khác đang kết nối. Gửi riêng chỉ tới `target_peer_id` hợp lệ đang kết nối trong cùng phòng. Relay gắn `sender_peer_id` thật, gửi sự kiện tin nhắn cho đích và trả kết quả xử lý cho người gửi. Phase 1 không lưu lịch sử và không phát lại tin khi reconnect.

Các opcode gameplay giữ quyền định tuyến qua Master và nội dung bytes của game, khác lệnh nhắn tin. `RELAY_TO_MASTER` đi từ peer thường tới Master. `RELAY_TO_PEER`, `RELAY_BROADCAST`, `RELAY_MULTICAST` là các đường phân phối của Master. Hàng đợi `PRE_MASTER_QUEUE_SIZE` giữ giới hạn khi Master chưa sẵn sàng.

## Health, nhận trận và cấu hình

- Hai luồng chia sẻ `MAX_ROOMS`. Health `active_matches` tính phòng đã có lần vào đầu tiên và chưa đóng, gồm cả lobby và trận đang chơi. `player_count` đếm người thật đang kết nối. `bot_count` đếm bot roster của các phòng đã bắt đầu có kết nối. Phòng giữ chỗ chưa có ai vào vẫn chiếm sức chứa và được xét khi quyết định Stop hoặc Reset có an toàn hay không.
- Health báo trạng thái `READY`, `FULL` hoặc `DRAINING` theo khả năng nhận trận Matchmaking. Director phân trận bằng Accept. Drain chặn Accept mới và để các quyền vào, reconnect đã cấp hoạt động. Resume chỉ mở lại nhận trận khi runtime đã sẵn sàng. Phòng trực tiếp vẫn có công tắc độc lập.
- Khởi tạo cấu hình từ giá trị mặc định và môi trường rồi đọc các khóa quản trị đã lưu trong `DATA_DIR`. Danh sách được Admin cập nhật gồm `DIRECT_ROOMS_ENABLED`, `MAX_ROOMS`, `ROOM_MAX_PLAYERS` và các giới hạn thời gian nhận khách hoặc bắt đầu, chạy trận đã nêu trong API. PATCH kiểm tra toàn bộ rồi lưu bền vững bằng thay thế nguyên tử trước khi phản hồi. Công tắc tạo Phòng trực tiếp có hiệu lực với yêu cầu mới. Secret, địa chỉ vận hành và dữ liệu nội bộ không nằm trong phản hồi Config.

## Đăng ký và vòng đời tiến trình

- Khi runtime sẵn sàng, bật listener control trước lần tự đăng ký để Admin gọi Health. Lần đầu bỏ `server_id` và lưu ID trả về `201` trong `DATA_DIR`. Lần sau gửi ID đã lưu và mong `200`. `404 SERVER_NOT_FOUND` với ID đã lưu cần đối chiếu Admin. Mỗi lần khởi động runtime có một đợt đăng ký hữu hạn. Relay không gửi heartbeat hoặc gia hạn định kỳ. Lưu và đồng bộ `admission_paused` nhận được khi đăng ký lại.
- Stop dừng runtime phòng và WebSocket sau khi chặn nhận phòng mới và xác minh các phòng đang chạy hoặc giữ chỗ có thể kết thúc an toàn. Nếu chưa an toàn, trả 409 và giữ trạng thái trước lệnh. HTTP control vẫn phản hồi. Start khởi động runtime khi đã dừng. Runtime vừa khởi động cần hoàn tất đăng ký lại để trở về online.
- Reset thay runtime trong cùng tiến trình, giữ `server_id`, cấu hình, cờ drain, listener control và bộ đếm mã mời. Lần đăng ký lại bằng ID cũ diễn ra khi runtime mới Health sẵn sàng. Matchmaking hiện tại chỉ ghi offline khi lần đăng ký vẫn trùng bản ghi trước lệnh (`FinishStop` so sánh `last_registered_at`). Nghiệm thu Reset bằng test tích hợp cả trường hợp Admin ghi offline trước và lần đăng ký mới hoàn tất trước. Chốt giao phối thứ tự trước khi phát hành với phiên bản Matchmaking mục tiêu.
- Shutdown tiến trình qua tín hiệu hệ điều hành hoặc Docker đều chặn cấp phòng trước. Relay thông báo và dọn các phòng, hủy đăng ký best-effort nếu cấu hình cho phép, rồi thoát trong `SHUTDOWN_GRACE_SEC`. Stop qua HTTP giữ tiến trình hoạt động.

## An toàn và đóng gói

- Cùng một binary Rust chạy trực tiếp hoặc trong image container. Dùng `DATA_DIR` để lưu ID và cấu hình có thể quản trị. Container gắn volume riêng theo Relay. Compose chỉ publish cổng public, control nằm trong mạng nội bộ. Chạy container bằng người dùng không phải root. Dùng `wss://` qua TLS proxy khi triển khai có TLS.
- Kiểm tra secret Bearer constant-time, dùng CSPRNG cho token, giới hạn request và frame trước cấp phát, giới hạn chuỗi, xác thực opcode, hướng message và trạng thái kết nối. Không đưa token hay secret vào log, URL hoặc thông báo lỗi. Ràng buộc token theo đúng phòng, peer và mục đích.
- Hàng đợi peer và actor đều bounded. `RoomActor` gửi bằng thao tác không chờ. Peer đọc chậm chỉ ảnh hưởng hàng đợi của chính họ. Áp dụng giới hạn kích thước, tần suất, origin, số kết nối và timeout rõ ràng. Giữ WebSocket Ping/Pong độc lập với vòng đời đăng ký Matchmaking.
