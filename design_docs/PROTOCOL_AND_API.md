# Giao thức và API — Game Relay Server

Đây là đặc tả trao đổi dữ liệu Phase 1. Xem [thiết kế](DESIGN.md) cho vòng đời phòng và [kế hoạch](IMPLEMENTATION_PLAN.md) cho thứ tự triển khai.

## 1. HTTP dành cho game client

Chạy trên `PUBLIC_LISTEN_ADDR`. API JSON sử dụng `Content-Type: application/json`. Mọi phản hồi API client có `success` (boolean), `error_code` và `error_message` (chuỗi hoặc null), cùng `data`. Khi thành công, hai trường lỗi là null. Khi thất bại, `data` là null. Phản hồi thành công riêng có thể chứa token cần cho người nhận. Thông báo lỗi và log không chứa token, mã mời, secret hoặc chi tiết nội bộ. Hợp đồng này áp dụng cho phản hồi JSON, kể cả khi yêu cầu nâng cấp WebSocket bị từ chối. Phản hồi nâng cấp thành công dùng HTTP 101 theo WebSocket.

| Endpoint | Thành công | Dữ liệu |
|---|---|---|
| `GET /api/protocols` | 200 | `direct_rooms_enabled`, `matchmaking_enabled`, `max_packet_size_bytes` và `protocols`, gồm phần tử `{"name":"ws","path":"/ws","port":7778,"secure":false,"subprotocol":"relay.v1"}`. Port là `CLIENT_PORT`, secure là `PUBLIC_WS_SECURE`. |
| `GET /healthz` | 200 | `{"status":"ok"}` khi tiến trình còn sống. |
| `POST /api/rooms/direct` | 201 | `room_id`, `invite_code`, `join_token`, `token_ttl_seconds`. |
| `GET /ws` | 101 | Kết nối WebSocket, xác nhận cùng subprotocol. |

### Tạo Phòng trực tiếp

Body là đối tượng JSON với `max_players` tùy chọn, kiểu số nguyên. Nếu bỏ qua hoặc bằng 0, dùng `ROOM_MAX_PLAYERS`. Các giá trị khác phải từ 1 đến giới hạn này, có tính cả Master. `room_id` là chuỗi định danh ổn định. `invite_code` là mã để chia sẻ và có thể thay đổi. `join_token` chỉ dành cho Master, dùng một lần, mặc định có hiệu lực 60 giây theo cấu hình tại thời điểm tạo. Trả header `Cache-Control: no-store` khi trả token.

```json
{"success":true,"error_code":null,"error_message":null,"data":{"room_id":"d-42","invite_code":"42-K7Q2","join_token":"<token Master>","token_ttl_seconds":60}}
```

HTTP 400 `INVALID_REQUEST` cho giá trị sai, 409 `DIRECT_ROOMS_DISABLED` hoặc `SERVER_FULL` khi không thể tạo, 429 `RATE_LIMITED` khi vượt giới hạn yêu cầu và 503 `SERVICE_UNAVAILABLE` khi phần xử lý phòng đã dừng. Tắt tính năng tạo phòng không hủy phòng đã tạo. Mã mời chỉ dùng được sau khi Master vào và khi phòng còn nhận khách. Phòng có một `room_id` riêng, phân bổ duy nhất trong tập phòng của Relay. Hai chỉ mục `match_id` của phòng Matchmaking và `invite_code` của Phòng trực tiếp trỏ tới ID nội bộ này. `match_id` từ mạng và mã mời không làm khóa chính của kho phòng.

## 2. WebSocket của client

### Bắt tay và khung tin

SDK đề nghị `Sec-WebSocket-Protocol: relay.v1` khi mở `GET /ws`. Relay kiểm tra `Origin` theo `WS_ALLOWED_ORIGINS` và giới hạn kết nối trước khi nâng cấp. Từ chối HTTP 400 `UNSUPPORTED_VERSION` nếu không có subprotocol hỗ trợ, HTTP 403 nếu Origin bị từ chối hoặc HTTP 503 khi đạt giới hạn kết nối/phần xử lý phòng đã dừng. Phiên bản được cố định suốt kết nối. Sau HTTP 101, client gửi lệnh xác thực đầu tiên trong `AUTH_TIMEOUT_SEC`.

Mỗi WebSocket binary message chứa đúng một khung. Header 3 byte gồm opcode `u8` ở byte 0 và `peer_id` `u16` big-endian ở byte 1–2. Không có byte phiên bản trong khung. Payload bắt đầu ở byte 3. Kiểm tra kích thước cả khung, chiều truyền và payload tương ứng trước khi xử lý. Frame dạng text, khung ngắn hoặc opcode không hợp lệ bị từ chối. Luồng gameplay dùng bytes gốc. Các opcode điều khiển, chat và sự kiện ở phần dưới mã hóa payload bằng một đối tượng JSON UTF-8 trên frame binary. Kiểm tra độ dài trước khi giải mã hoặc cấp phát. Với lệnh từ client, giới hạn JSON lồng tối đa 16 cấp, `join_token` và `reconnect_token` 1024 byte, `invite_code` 25 byte, `message` 2048 byte và `reason` 256 byte UTF-8. HTTP tạo phòng chỉ nhận body tối đa 4 KiB. Các giới hạn này nhỏ hơn hoặc bằng giới hạn kích thước frame/buffer đang áp dụng. Payload phải hết đúng tại cuối đối tượng, cho phép khoảng trắng JSON ở cuối. ID peer, request, số thành viên và chỉ số được kiểm tra kiểu và miền giá trị.

### Lệnh, phản hồi và sự kiện

| Loại | Header | Payload |
|---|---|---|
| Lệnh client | Opcode của lệnh, `peer_id=0` | `{"request_id":1,"data":{}}` |
| Phản hồi Relay | `0x06 RESPONSE`, `peer_id` của người nhận hoặc 0 trước khi xác thực | `{"request_id":1,"action":"RECONNECT","success":true,"error_code":null,"error_message":null,"data":{}}` |
| Sự kiện Relay | Opcode sự kiện, `peer_id=0` | `{"data":{}}` |

SDK dựng `type` và `action` của lệnh/sự kiện từ opcode. `action` trên phản hồi là tên lệnh trong bảng bên dưới, hoặc null nếu không xác định được lệnh. `request_id` là số nguyên từ 1 đến 4294967295, duy nhất trong số các lệnh đang chờ trên kết nối. Relay phản hồi bằng đúng ID đã đọc được. Nếu frame sai nhưng vẫn gửi được phản hồi và ID thiếu hoặc sai kiểu/miền, trả `request_id:null` để SDK xử lý lỗi giao thức. Không chạy lệnh có ID sai. Khi phản hồi lỗi không xác định opcode lệnh, trả `action:null`. ID dùng để ghép phản hồi, SDK không tự gửi lại lệnh thay đổi trạng thái khi chưa biết kết quả. Thành công không có dữ liệu có thể dùng `data:null`. Lỗi dùng mã chuỗi ổn định, thông báo ngắn và `data:null`. Event không có `request_id` hoặc trường kết quả lệnh.

| Opcode | Lệnh | `data` đầu vào | Kết quả khi thành công |
|---|---|---|---|
| `0x01` | `AUTH_JOIN` | `join_token` từ Matchmaking | Trạng thái phòng và thông tin người nhận. |
| `0x02` | `JOIN_DIRECT_MASTER` | `join_token` từ API tạo Phòng trực tiếp | Trạng thái phòng và thông tin người nhận. |
| `0x03` | `JOIN_DIRECT_GUEST` | `invite_code` | Trạng thái phòng và thông tin người nhận. |
| `0x04` | `RECONNECT` | `reconnect_token` | Trạng thái phòng, cùng `peer_id` và token reconnect mới. |
| `0x14` | `CLOSE_ROOM` | `{}` | Đóng phòng theo luồng dọn phòng. |
| `0x16` | `KICK_PEER` | `target_peer_id`, `reason` tùy chọn | Xóa quyền reconnect của đích. |
| `0x18` | `LOCK_ROOM` | `{}` | Phòng không nhận người mới. |
| `0x19` | `UNLOCK_ROOM` | `{}` | Mở lại nhận khách trước trận, trong phạm vi trạng thái phòng. |
| `0x1B` | `ROTATE_INVITE_CODE` | `{}` | `invite_code` mới của Phòng trực tiếp đang chờ trận. |
| `0x1D` | `START_MATCH` | `{}` | `started_at` cho Phòng trực tiếp. |
| `0x25` | `CHAT_BROADCAST` | `message` | `data:null` sau khi Relay xử lý. |
| `0x26` | `CHAT_PRIVATE` | `target_peer_id`, `message` | `data:null` sau khi Relay xử lý. |

Bốn lệnh xác thực chỉ dùng làm lệnh đầu trên kết nối. Các lệnh còn lại yêu cầu đã vào phòng. Lệnh điều khiển phòng yêu cầu Master. `START_MATCH` của client chỉ áp dụng cho Phòng trực tiếp. Matchmaking tự bắt đầu khi đủ toàn bộ người thật đang kết nối. Lệnh bắt đầu lặp của Master cho trận đã bắt đầu trả lại `started_at` cũ. Relay chốt thành viên, chuyển trạng thái và vô hiệu mã mời trong cùng một thao tác. Hạn chế join khi trận đang chạy không ngăn reconnect hợp lệ.

Mã mời mới thay mã cũ nguyên tử. Mọi peer đang kết nối nhận sự kiện đổi mã, kể cả Master. Người vào hoặc reconnect trước trận nhận mã hiện tại. Sau khi trận bắt đầu, Relay từ chối đổi mã và không gửi lại mã. Khi kick, peer bị đá mất quyền reconnect kể cả khi đang trong thời gian chờ. Phòng trực tiếp trước trận có thể đổi mã để người đã biết mã cũ không dùng lại mã đó.

Các mã kết quả gồm `INVALID_FRAME`, `INVALID_REQUEST`, `INVALID_TOKEN`, `TOKEN_EXPIRED`, `ROOM_NOT_FOUND`, `ROOM_FULL`, `MODE_NOT_ALLOWED`, `NOT_MASTER`, `TARGET_NOT_FOUND`, `RATE_LIMITED`, `PACKET_TOO_LARGE`, `SERVER_FULL`, `INTERNAL_ERROR`, `NOT_AUTHENTICATED`, `UNSUPPORTED_VERSION`, `ROOM_LOCKED`, `ROOM_NOT_READY`, `MATCH_ALREADY_STARTED`, `DIRECT_ROOMS_DISABLED`, `SERVICE_UNAVAILABLE`. `ROOM_NOT_READY` áp dụng khi khách vào trước Master. `MATCH_ALREADY_STARTED` áp dụng cho đổi mã hoặc thử vào lần đầu sau khi trận bắt đầu. Từ chối xác thực, frame sai trước xác thực hoặc vi phạm nghiêm trọng có thể đóng WebSocket với mã 1008. Frame quá lớn dùng 1009. Peer bị kick nhận sự kiện rồi đóng với mã 4000 nếu còn kết nối. Lỗi lệnh thông thường sau xác thực giữ kết nối.

### Trạng thái phòng và reconnect

Không phát `AUTH_OK` (`0x05`). `RESPONSE.data` khi vào/reconnect là đối tượng:

| Trường | Kiểu và ý nghĩa |
|---|---|
| `room_id` | Chuỗi định danh phòng ổn định do Relay cấp, duy nhất trên Relay trong đời phòng. |
| `room_type` | `direct` hoặc `matchmaking`. |
| `stage` | `waiting_for_players` hoặc `in_match`. Phòng trực tiếp chờ Master chưa cho khách vào. |
| `peer_id`, `master_peer_id` | Số nguyên 1–65535, Master có thể null khi chưa chọn hoặc đang chuyển. |
| `players` | Mảng peer người thật gồm `peer_id`, `player_id` (null nếu không có), `team` (null nếu không có), `connected` (boolean). Bot không có WebSocket peer. |
| `locked` | Boolean, phản ánh khóa nhận người mới. |
| `start_deadline_at`, `started_at` | UTC RFC 3339 hoặc null theo giai đoạn. |
| `invite_code` | Mã hiện tại chỉ khi Phòng trực tiếp còn nhận khách trước trận. Bỏ trường ở giai đoạn khác. |
| `reconnect_token` | Token mới, chỉ gửi cho chính người nhận. |

`RoomActor` xếp phản hồi snapshot trước các sự kiện về thay đổi sau snapshot dành cho cùng peer. Reconnect giữ nguyên `peer_id`; chỉ một kết nối dùng token hợp lệ được nhận, token cũ mất hiệu lực ngay khi token mới được cấp. Reconnect trong grace không bị chặn do phòng đã bắt đầu, đã khóa hoặc Relay đang drain. Peer rời hẳn, bị đá hoặc hết grace mất quyền vào lại. Sau lần reconnect thành công, client thay trạng thái cũ bằng snapshot và nhận sự kiện tiếp theo theo thứ tự.

| Opcode | Sự kiện | `data` |
|---|---|---|
| `0x10` | `PEER_JOINED` | `peer_id`, `player_id`, `team`, `reason` (`joined`, `reconnected`). |
| `0x11` | `PEER_LEFT` | `peer_id`, `reason` (`disconnected`, `left`, `kicked`). |
| `0x12` | `MASTER_ASSIGNED` | `master_peer_id`, `reason` (`preferred`, `fallback_timeout`, `first_joined`, `creator`). |
| `0x13` | `MASTER_CHANGED` | `old_master_peer_id`, `master_peer_id`, `reason` (`master_left`). |
| `0x15` | `ROOM_CLOSED` | `reason` (`master_closed`, `master_left`, `empty_timeout`, `max_duration`, `server_shutdown`, `join_timeout`, `start_timeout`). |
| `0x17` | `KICKED` | `master_peer_id`, `reason` (chuỗi có thể rỗng). Chỉ gửi tới peer bị đá còn kết nối. |
| `0x1A` | `ROOM_LOCK_CHANGED` | `locked` (boolean), `master_peer_id`. |
| `0x1C` | `INVITE_CODE_CHANGED` | `invite_code`. |
| `0x1E` | `MATCH_STARTED` | `started_at`. Client xóa mã mời và hạn chờ bắt đầu. |
| `0x27` | `CHAT_MESSAGE` | `sender_peer_id`, `scope` (`room` hoặc `private`), `message`. |

Ví dụ gửi riêng: ba byte header `26 00 00`, rồi bytes UTF-8 của `{"request_id":24,"data":{"target_peer_id":7,"message":"Chào bạn"}}`. Nếu peer 7 đang kết nối và người gửi có `peer_id=3`, peer 7 nhận `CHAT_MESSAGE` chứa `{"data":{"sender_peer_id":3,"scope":"private","message":"Chào bạn"}}`. Chỉ người gửi nhận `RESPONSE` có `request_id:24`.

Chat khả dụng trước và trong trận cho peer đã xác thực. Relay xác định người gửi từ kết nối, chỉ chuyển tới peer đang kết nối trong cùng phòng và loại người gửi khỏi broadcast. Gửi riêng cho bản thân hoặc đích không khả dụng trả `TARGET_NOT_FOUND`. Phản hồi xác nhận Relay xử lý yêu cầu. Tin nhắn không có lịch sử hay phát lại sau reconnect.

### Chuyển tiếp dữ liệu gameplay

| Opcode | Đường chuyển tiếp | Payload |
|---|---|---|
| `0x20 RELAY_TO_MASTER` | Peer thường → Master. Bỏ qua `peer_id` mà client gửi. | Bytes game giữ nguyên. |
| `0x21 RELAY_TO_PEER` | Master → một peer khác trong phòng. Header phía gửi mang đích. | Bytes game giữ nguyên. |
| `0x22 RELAY_BROADCAST` | Master → mọi peer khác đang kết nối trong phòng. | Bytes game giữ nguyên. |
| `0x23 RELAY_MULTICAST` | Master → danh sách peer cùng phòng. Bỏ đích không khả dụng và gộp đích trùng. | Client gửi `u8 count`, `count × u16 target_peer_id` big-endian, rồi bytes game. Relay chỉ chuyển bytes game. |
| `0x24 RELAY_PEER_PRIVATE` | Peer → một peer khác đang kết nối cùng phòng. Header phía gửi mang đích. | Bytes game giữ nguyên. |
| `0x30 PING` / `0x31 PONG` | Client gửi PING, Relay trả PONG. | `u64 nonce` big-endian, phản hồi giữ nguyên. |

Frame game Relay chuyển cho đích mang `peer_id` của người gửi thật do Relay ghi. Các gói game giữ payload nhị phân và không cần `request_id`. Nếu cần báo lỗi frame game, Relay dùng `RESPONSE` với `request_id:null`, `action` là tên opcode nếu xác định được. Dùng queue có giới hạn cho gói chờ Master, inbox và outbound. Hàng đợi peer chậm đầy xử lý theo [thiết kế](DESIGN.md).

## 3. HTTP nội bộ Relay và Matchmaking

Contract nguồn nằm trong `Game Matchmaking Server/docs/game-logic-server`. Dùng `Authorization: Bearer <GAME_SERVER_SECRET>` cho nội bộ, so sánh constant-time. Matchmaking gọi URL đã đăng ký, giới hạn timeout và không đi theo redirect. Các URL dưới đây chạy trên `CONTROL_LISTEN_ADDR`. Health và Accept dùng `success`, `code`, `message`, `data` của Matchmaking. Thiếu hoặc sai Bearer trả 401 `UNAUTHORIZED`. Các mã 400 `INVALID_REQUEST`, 500 `INTERNAL_ERROR`, 503 `SERVICE_UNAVAILABLE` dùng theo nguyên nhân trong contract.

### Health và Accept

- `GET /internal/health` không nhận body. Trả HTTP 200 với `success:true`, `code:"OK"`, `message:"Healthy"`. `data` có `active_matches`, `player_count`, `bot_count` là số nguyên không âm và `status` là `READY`, `FULL` hoặc `DRAINING`. Có thể gửi `max_matches` từ `MAX_ROOMS`; bỏ `max_players` và `max_bots` nếu không có giới hạn toàn Relay đã xác định. `active_matches` đếm phòng đã có lần vào đầu tiên và chưa đóng, kể cả lobby. `player_count` đếm peer người thật đang kết nối. `bot_count` đếm bot trong roster của những phòng đã có lần vào đầu tiên và chưa đóng, độc lập với việc bot không mở kết nối. Chỉ số Health dùng giám sát, kiểm tra sức chứa dùng cả phòng đã giữ chỗ.
- `POST /internal/rooms/accept` nhận JSON `match_id`, `game_id`, `mode`, `players`. Mỗi mục có đúng một `player_id` hoặc `bot_id` tương ứng `is_bot`, cùng `team`, `is_room_master` và `join_token`. Bot không được dùng token để mở peer. Ưu tiên Master do `is_room_master` chỉ định. Một `match_id` thành công giữ nguyên phản hồi và quyền vào ban đầu khi gọi lại, không gia hạn token hoặc tăng số phòng. Chi tiết vòng đời và dọn phòng ở [thiết kế](DESIGN.md).
- Thành công trả HTTP 200 với `{"success":true,"code":"OK","message":"Match accepted","data":{"client_host":"<host>","client_port":7778,"token_ttl_seconds":60}}`. Host là `CLIENT_HOST`, port là `CLIENT_PORT`, TTL là cấu hình được chụp khi cấp trận.
- Khi đầy hoặc tạm dừng, trả HTTP 409 có `success:false`, `code:"SERVER_FULL"` hoặc `"DRAINING"`, `message` dạng chuỗi và `data:null`. Không tạo phòng hoặc lưu token ở nhánh từ chối.

### Config, Drain, Resume và vòng đời

| Endpoint | Body | Thành công |
|---|---|---|
| `GET /internal/config` | Không có | 200, đối tượng JSON chỉ gồm trường thuộc danh sách Admin được sửa. |
| `PATCH /internal/config` | Đối tượng JSON vá các khóa cấp cao. | 200, `{"config":{...}}` với toàn bộ cấu hình được phép đã chuẩn hóa. |
| `POST /internal/drain`, `POST /internal/resume` | `{"server_id":"<ID đã đăng ký>"}` | 204 không có body. |
| `POST /internal/lifecycle/start`, `POST /internal/lifecycle/stop`, `POST /internal/lifecycle/reset` | `{"server_id":"<ID đã đăng ký>"}` | 204 không có body. |

Config áp dụng danh sách được quản trị trong [thiết kế](DESIGN.md), giới hạn 1 MiB mỗi chiều và tối đa 64 cấp lồng nhau. Kiểm tra toàn bộ bản vá trước khi thay đổi, giữ nguyên khóa không gửi và chỉ xác nhận sau khi lưu bền vững. Dùng 400 cho JSON/tham số sai định dạng, 422 cho giá trị ngoài miền hoặc khóa không được quản trị, 409 khi thay đổi xung đột trạng thái. Các lỗi được Matchmaking chuyển theo contract Config. Drain và Resume lặp lại được. Drain ngừng cấp trận Matchmaking mới; join và reconnect của phòng đã cấp vẫn hoạt động. Các lệnh vòng đời kiểm tra đúng `server_id`, giữ cờ drain và có thể trả 409 nếu phần xử lý chưa thể dừng an toàn.

| Khóa Config | Mặc định | Miền giá trị |
|---|---:|---|
| `DIRECT_ROOMS_ENABLED` | `true` | Boolean |
| `MAX_ROOMS` | `200` | Số nguyên dương |
| `ROOM_MAX_PLAYERS` | `16` | Số nguyên từ 1 đến 65535 |
| `DIRECT_MASTER_JOIN_TIMEOUT_SEC` | `60` | Số nguyên dương, giây |
| `DIRECT_MATCH_START_TIMEOUT_SEC` | `600` | Số nguyên dương, giây |
| `MATCHMAKING_JOIN_TOKEN_TTL_SEC` | `60` | Số nguyên dương, giây |
| `MATCHMAKING_MATCH_START_TIMEOUT_SEC` | `180` | Số nguyên dương, giây |
| `ROOM_MAX_DURATION_SEC` | `7200` | Số nguyên không âm, giây. `0` là không giới hạn. |

Giới hạn phòng và thời gian áp dụng cho lượt cấp phòng mới. PATCH từ chối giá trị không thể chuyển thành thời hạn hợp lệ. Giảm `MAX_ROOMS` xuống dưới số phòng hiện có chỉ chặn cấp thêm phòng đến khi Relay còn chỗ.

### Relay đăng ký với Matchmaking

- Gửi `POST /api/internal/servers/register` tới Admin API, dùng `Authorization: Bearer <MM_REGISTRATION_KEY>`. Body có `game_id`, `region` nếu cấu hình, `health_url`, `accept_url`, `config_url`, `drain_url`, `resume_url`, `start_url`, `stop_url`, `reset_url` và `metadata` tùy chọn. URL là URL HTTP(S) đầy đủ, không chứa thông tin đăng nhập, query hay fragment. Không gửi địa chỉ client trong request này.
- Lần đầu bỏ `server_id` khỏi request. Lưu `server_id` cấp ngoài cùng từ HTTP 201. Lần sau gửi lại ID đã lưu và xử lý HTTP 200. Đăng ký lại giữ `is_approved` và `admission_paused`. Khi Start hoặc Reset dựng runtime mới và Health đã sẵn sàng, đăng ký lại một lần bằng ID đã lưu. Matchmaking hiện tại dùng `FinishStop` với điều kiện `last_registered_at` để không ghi offline đè lần đăng ký mới. Test tích hợp phải bao phủ cả hai thứ tự hoàn tất giữa đăng ký mới và thao tác ghi offline của Admin.
- Khi tắt êm theo cấu hình, gửi `POST /api/internal/servers/deregister` với cùng phương thức xác thực và body `{"server_id":"<ID đã lưu>"}`. Không gửi heartbeat định kỳ.
