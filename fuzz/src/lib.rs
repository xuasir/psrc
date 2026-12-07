//! 复用正式解析与状态入口；预算和断言见 docs/protocol/testing.md。
use psengine_stream::{bitstream::Bitstream, Codec};
use psengine_takion::{protocol::Message, reliable::*, wire::*, TakionVersion};
#[path = "../../crates/psengine-stream/tests/support/hevc.rs"]
mod hevc_fixture;
use hevc_fixture as hevc;
#[path = "../../crates/psengine-stream/tests/support/hevc_long_term.rs"]
mod long_fixture;
#[path = "../../crates/psengine-remote/tests/support/network_model.rs"]
mod network_model;
mod video_state;
pub fn network_state(data: &[u8]) {
    let _ = network_model::exercise(data);
}

pub fn wire_parsers(data: &[u8]) {
    if data.len() > 4096 {
        return;
    }
    if let Ok(message) = Message::decode(data) {
        let encoded = message.encode().expect("已解码消息可再次编码");
        assert_eq!(Message::decode(&encoded).unwrap(), message);
        if let Message::StreamInfo(info) = message {
            let _ = info.validate_media();
        }
    }
    let _ = ControlPacket::parse(data);
    let _ = DataFragment::parse(0, data);
    if let Ok(ack) = DataAck::parse(data) {
        assert_eq!(DataAck::parse(&ack.encode().unwrap()).unwrap(), ack);
    }
    for version in [TakionVersion::Probe, TakionVersion::Ps4, TakionVersion::Ps5] {
        let _ = AvHeader::parse(version, data);
    }
    let _ = Congestion::parse(data);
    let _ = psengine_discovery::parse_ddp_response(data, std::net::Ipv4Addr::LOCALHOST.into());
    if let Some(&kind) = data.first() {
        let _ = psengine_takion::device::DeviceFeedback::parse(kind, &data[1..]);
    }
    if let Ok(packets) = psengine_remote::rudp::wire::parse(data) {
        let encoded = psengine_remote::rudp::wire::encode(&packets).unwrap();
        assert_eq!(
            psengine_remote::rudp::wire::parse(&encoded).unwrap(),
            packets
        );
    }
    let mut transaction = [0; 12];
    let n = data.len().min(12);
    transaction[..n].copy_from_slice(&data[..n]);
    let _ = psengine_remote::holepunch::stun::binding_response(data, transaction);
    let mut decoder = psengine_ctrl::ControlFrameDecoder::default();
    let _ = decoder.push(data);
    let _ = decoder.next_frame();
    if let Ok(text) = std::str::from_utf8(data) {
        let _ = psengine_ctrl::parse_session_response_envelope_from_header_text(text);
        let _ = psengine_registry::parse_response_envelope_from_header_text(text);
    }
}

pub fn media_units(data: &[u8]) {
    if data.is_empty() || data.len() > 4096 {
        return;
    }
    if data[0] & 32 != 0 {
        video_state::exercise(&data[1..]);
        return;
    }
    let codec = if data[0] & 1 == 0 {
        Codec::H264
    } else {
        Codec::Hevc
    };
    let h264 = [0, 0, 0, 1, 0x67, 66, 0, 30, 0x96];
    // SPS取自已归档原生行为向量。
    let hevc = [
        0, 0, 0, 1, 64, 1, 12, 1, 255, 255, 1, 96, 0, 0, 3, 0, 176, 0, 0, 3, 0, 0, 3, 0, 150, 10,
        192, 144, 0, 0, 0, 1, 66, 1, 1, 1, 96, 0, 0, 3, 0, 176, 0, 0, 3, 0, 0, 3, 0, 150, 160, 3,
        192, 128, 17, 7, 203, 194, 185, 36, 41, 82, 112, 22, 160, 32, 32, 32, 128, 0, 7, 210, 0, 1,
        212, 192, 32, 229, 161, 227, 208, 0, 0, 0, 1, 68, 1, 192, 243, 192, 76, 144,
    ];
    let standard = if data[0] & 16 != 0 {
        long_fixture::long_header(&[(0, true)], 1, false)
    } else if data[0] & 8 != 0 {
        hevc_fixture::predicted_header()
    } else {
        hevc_fixture::header(1, &[])
    };
    let mut parser = Bitstream::new(
        codec,
        if codec == Codec::H264 {
            &h264[..]
        } else if data[0] & 4 != 0 {
            &standard
        } else {
            &hevc[..]
        },
    );
    if data[0] & 2 != 0 {
        parser.configure(&data[1..]);
    }
    let analysis = parser.analyze(&data[1..]);
    if let Some(repaired) = parser.repair(&data[1..], &analysis, (data[0] as u16 % 17) + 1) {
        assert!(repaired.len() <= 4 * 1024 * 1024);
        assert_eq!(
            parser.analyze(&repaired).dependency,
            psengine_stream::bitstream::Dependency::Previous((data[0] as u16 % 17) + 1)
        );
    }
    let cipher = psengine_crypto::MediaCipher::new(
        psengine_crypto::MediaDirection::HostToClient,
        &[1; 16],
        &[2; 32],
    );
    let position = (data[0] as u64) << 32;
    let mut encrypted = data[1..].to_vec();
    cipher.apply_at(position, &mut encrypted).unwrap();
    cipher.apply_at(position, &mut encrypted).unwrap();
    assert_eq!(encrypted, &data[1..]);
}

pub fn reliable_state(data: &[u8]) {
    if data.len() > 4096 {
        return;
    }
    let config = ReliabilityConfig {
        message_limit: 16,
        receive_byte_limit: 256,
        receive_packet_limit: 16,
        channel_limit: 4,
        ..Default::default()
    };
    let mut receiver = ReliableReceiver::new(u32::MAX - 8, config).unwrap();
    for row in data.chunks(8).take(64) {
        if row.len() < 4 {
            break;
        }
        let fragment = DataFragment {
            sequence: (u32::MAX - 8).wrapping_add(row[0] as u32 % 24),
            channel: row[1] as u16,
            last: row[2] & 1 != 0,
            body: row[3..].to_vec(),
        };
        let before = receiver.ack();
        let bytes = receiver.retained_bytes();
        match receiver.receive(fragment) {
            Ok(units) => {
                for unit in units {
                    assert!(unit.payload.len() <= 16);
                    assert!(unit.channel < 100);
                }
            }
            Err(_) => {
                assert_eq!(receiver.retained_bytes(), bytes);
                assert_eq!(receiver.ack(), before);
            }
        }
        assert!(receiver.retained_bytes() <= 256);
        receiver.ack().validate().unwrap();
    }
}
