use std::num::NonZeroU16;

use bytes::Bytes;
use game_relay_server::protocol::{
    Action, ApiResult, ChatScope, ClientFrame, Command, DecodeError, EncodeError, ErrorCode, Event,
    RelayTarget, Response, decode_client, encode_event, encode_pong, encode_relay, encode_response,
};
use serde_json::{Value, json};

const LIMIT: usize = 4096;

fn packet(opcode: u8, peer_id: u16, payload: &[u8]) -> Bytes {
    let [high, low] = peer_id.to_be_bytes();
    [&[opcode, high, low], payload].concat().into()
}

fn decode_error(frame: Bytes, limit: usize) -> DecodeError {
    decode_client(frame, limit)
        .err()
        .expect("reject invalid frame")
}

#[test]
fn matches_response_id_and_action_to_the_validated_command() {
    let frame = packet(
        0x26,
        0,
        r#"{"request_id":4294967295,"data":{"target_peer_id":7,"message":"Chào bạn"}} "#.as_bytes(),
    );
    let ClientFrame::Command {
        request_id,
        action,
        data:
            Command::Chat {
                target_peer_id: Some(target),
                message,
            },
    } = decode_client(frame, LIMIT).expect("decode private chat")
    else {
        panic!("expected private chat command");
    };
    assert_eq!(target.get(), 7);
    assert_eq!(message, "Chào bạn");

    let response = Response {
        request_id: Some(request_id),
        action: Some(action),
        outcome: ApiResult::<()>::success(None),
    };
    let bytes =
        encode_response(NonZeroU16::new(0x0103), &response, LIMIT).expect("encode response");
    assert_eq!(&bytes[..3], &[0x06, 1, 3]);
    assert_eq!(
        serde_json::from_slice::<Value>(&bytes[3..]).expect("response JSON"),
        json!({
            "request_id": u32::MAX, "action": "CHAT_PRIVATE", "success": true,
            "error_code": null, "error_message": null, "data": null
        })
    );
    assert_eq!(
        encode_response(None, &response, 4),
        Err(EncodeError::PacketTooLarge)
    );
}

#[test]
fn rejects_short_oversized_and_wrong_direction_frames() {
    for bytes in [Bytes::new(), Bytes::from_static(&[0x04, 0])] {
        assert_eq!(decode_error(bytes, LIMIT).code, ErrorCode::InvalidFrame);
    }
    assert_eq!(
        decode_error(packet(0x20, 0, b"payload"), 9).code,
        ErrorCode::PacketTooLarge
    );
    for opcode in [0x05, 0x06, 0x10, 0x1E, 0x27, 0x31, 0xFF] {
        let error = decode_error(packet(opcode, 0, &[]), LIMIT);
        assert_eq!(error.code, ErrorCode::InvalidFrame);
        assert_eq!(error.action, None);
    }
    let error = decode_error(packet(0x1D, 5, br#"{"request_id":10,"data":{}}"#), LIMIT);
    assert_eq!(error.code, ErrorCode::InvalidFrame);
    assert_eq!(error.request_id.map(|id| id.get()), Some(10));
}

#[test]
fn rejects_invalid_request_ids_and_preserves_valid_ids_in_payload_errors() {
    for id in ["0", "-1", "4294967296", "\"12\"", "null", "1.0"] {
        let body = format!(r#"{{"request_id":{id},"data":{{}}}}"#);
        let error = decode_error(packet(0x1D, 0, body.as_bytes()), LIMIT);
        assert_eq!(error.code, ErrorCode::InvalidRequest);
        assert_eq!(error.action, Some(Action::StartMatch));
        assert_eq!(error.request_id, None);
    }
    let cases: &[(u8, &[u8])] = &[
        (0x01, br#"{"request_id":8,"data":{"join_token":13}}"#),
        (0x04, br#"{"request_id":8}"#),
        (0x04, br#"{"request_id":8,"data":}"#),
        (0x14, br#"{"request_id":8,"data":[]}"#),
        (0x16, br#"{"request_id":8,"data":{"target_peer_id":0}}"#),
        (
            0x16,
            br#"{"request_id":8,"data":{"target_peer_id":2,"reason":null}}"#,
        ),
        (
            0x26,
            br#"{"request_id":8,"data":{"target_peer_id":65536,"message":"hello"}}"#,
        ),
        (0x1D, br#"{"request_id":8,"data":{}} {}"#),
    ];
    for &(opcode, body) in cases {
        let error = decode_error(packet(opcode, 0, body), LIMIT);
        assert_eq!(error.code, ErrorCode::InvalidRequest);
        assert_eq!(error.request_id.map(|id| id.get()), Some(8));
    }
    let ambiguous = packet(0x1D, 0, br#"{"request_id":8,"data":{},"request_id":9}"#);
    assert_eq!(decode_error(ambiguous, LIMIT).request_id, None);
}

#[test]
fn enforces_json_depth_and_utf8_byte_limits() {
    let nested = "[".repeat(16) + &"]".repeat(16);
    let body = format!(r#"{{"request_id":7,"data":{{}},"extra":{nested}}}"#);
    assert_eq!(
        decode_error(packet(0x1D, 0, body.as_bytes()), LIMIT).code,
        ErrorCode::InvalidRequest
    );
    let distinct = "é".repeat(1024);
    let body = json!({"request_id":7,"data":{"message":distinct}});
    assert!(decode_client(packet(0x25, 0, body.to_string().as_bytes()), LIMIT).is_ok());
    let oversized = [
        (0x01, json!({"join_token":"x".repeat(1025)})),
        (0x04, json!({"reconnect_token":"x".repeat(1025)})),
        (0x03, json!({"invite_code":"x".repeat(26)})),
        (0x16, json!({"target_peer_id":7,"reason":"é".repeat(129)})),
        (0x25, json!({"message":"é".repeat(1025)})),
    ];
    for (opcode, fields) in oversized {
        let body = json!({"request_id":7,"data":fields});
        let error = decode_error(packet(opcode, 0, body.to_string().as_bytes()), LIMIT);
        assert_eq!(error.request_id.map(|id| id.get()), Some(7));
    }
    let invalid_utf8 = b"{\"request_id\":7,\"data\":{\"message\":\"\xff\"}}";
    assert_eq!(
        decode_error(packet(0x25, 0, invalid_utf8), LIMIT).code,
        ErrorCode::InvalidRequest
    );
}

#[test]
fn gameplay_keeps_payload_and_stamps_server_sender_id() {
    let ClientFrame::Relay {
        action,
        target: RelayTarget::Master,
        payload,
    } = decode_client(packet(0x20, 65535, &[0, 255]), LIMIT).expect("decode relay to Master")
    else {
        panic!("expected relay to Master");
    };
    let sender = NonZeroU16::new(0x0102).expect("nonzero sender ID");
    let forwarded = encode_relay(action, sender, &payload, LIMIT).expect("encode relay");
    assert_eq!(forwarded.as_ref(), &[0x20, 1, 2, 0, 255]);

    let ClientFrame::Relay {
        target: RelayTarget::Multicast(targets),
        payload,
        ..
    } = decode_client(packet(0x23, 0, &[2, 0, 7, 1, 2, 255]), LIMIT).expect("decode multicast")
    else {
        panic!("expected multicast");
    };
    assert_eq!(
        targets.iter().map(|id| id.get()).collect::<Vec<_>>(),
        [7, 258]
    );
    assert_eq!(payload.as_ref(), &[255]);
    assert_eq!(
        decode_error(packet(0x23, 0, &[2, 0, 7]), LIMIT).code,
        ErrorCode::InvalidFrame
    );
    assert_eq!(
        decode_error(packet(0x24, 0, b"payload"), LIMIT).code,
        ErrorCode::InvalidFrame
    );
}

#[test]
fn encodes_events_and_pong_with_their_own_opcodes() {
    let event = Event::ChatMessage {
        sender_peer_id: NonZeroU16::new(3).expect("nonzero sender ID"),
        scope: ChatScope::Private,
        message: "Chào bạn".into(),
    };
    let bytes = encode_event(&event, LIMIT).expect("encode chat event");
    assert_eq!(&bytes[..3], &[0x27, 0, 0]);
    assert_eq!(
        serde_json::from_slice::<Value>(&bytes[3..]).expect("event JSON"),
        json!({"data":{"sender_peer_id":3,"scope":"private","message":"Chào bạn"}})
    );
    let nonce = 0x0102_0304_0506_0708u64;
    let ClientFrame::Ping(decoded) =
        decode_client(packet(0x30, 0, &nonce.to_be_bytes()), LIMIT).expect("decode ping")
    else {
        panic!("expected ping");
    };
    assert_eq!(decoded, nonce);
    let pong = encode_pong(decoded, LIMIT).expect("encode pong");
    assert_eq!(pong, packet(0x31, 0, &nonce.to_be_bytes()));
}
