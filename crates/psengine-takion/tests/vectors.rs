use psengine_crypto::{MediaCipher, MediaDirection, RegistrationCipherFamily, SessionCipher};
use psengine_takion::{launch::*, security::PacketSecurity, wire::*, TakionVersion};
use serde_json::Value;
fn hex(s: &str) -> Vec<u8> {
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect()
}
fn vectors() -> Value {
    serde_json::from_str(include_str!("vectors/takion.json")).unwrap()
}
#[test]
fn reference_control_gmac_and_av_offsets() {
    let v = vectors();
    let handshake: [u8; 16] = hex(v["handshake"].as_str().unwrap()).try_into().unwrap();
    let secret: [u8; 32] = hex(v["secret"].as_str().unwrap()).try_into().unwrap();
    let mut security = PacketSecurity::default();
    security
        .install(
            MediaCipher::new(MediaDirection::ClientToHost, &handshake, &secret),
            MediaCipher::new(MediaDirection::ClientToHost, &handshake, &secret),
        )
        .unwrap();
    for c in v["control"].as_array().unwrap() {
        let packet = hex(c["packet"].as_str().unwrap());
        let position = c["position"].as_u64().unwrap();
        let mut built = if c["name"] == "congestion" {
            Congestion::parse(&packet).unwrap().encode(position)
        } else {
            let p = ControlPacket::parse(&packet).unwrap();
            control_packet(p.tag, position, p.chunk, p.flags, p.payload).unwrap()
        };
        assert_eq!(built, packet);
        security.seal(&mut built, position, None).unwrap();
        let off = if c["name"] == "congestion" { 7 } else { 5 };
        assert_eq!(&built[off..off + 4], hex(c["tag"].as_str().unwrap()));
        let opened = security.open(&built, None).unwrap();
        assert_eq!(opened.position, position);
    }
    for a in v["av"].as_array().unwrap() {
        let version = match a["version"].as_u64().unwrap() {
            7 => TakionVersion::Probe,
            9 => TakionVersion::Ps4,
            _ => TakionVersion::Ps5,
        };
        let h = AvHeader::parse(version, &hex(a["packet"].as_str().unwrap())).unwrap();
        assert_eq!(h.payload_offset, a["offset"].as_u64().unwrap() as usize);
        assert_eq!(h.unit, a["unit"].as_u64().unwrap() as u16);
        assert_eq!(h.total, a["total"].as_u64().unwrap() as u16);
        assert_eq!(h.fec, a["fec"].as_u64().unwrap() as u16);
        assert_eq!(h.haptics, a["haptics"].as_bool().unwrap());
    }
}
#[test]
fn reference_launch_and_input_audio() {
    let v = vectors();
    let key: [u8; 16] = hex(v["handshake"].as_str().unwrap()).try_into().unwrap();
    for l in v["launch"].as_array().unwrap() {
        let mode = l["mode"].as_u64().unwrap();
        let options = LaunchOptions {
            version: if mode == 0 {
                TakionVersion::Ps4
            } else {
                TakionVersion::Ps5
            },
            width: 1920,
            height: 1080,
            fps: 60,
            bitrate_kbps: 15000,
            mtu_in: 1454,
            mtu_out: 1454,
            rtt: std::time::Duration::from_millis(3),
            codec: if mode == 2 {
                VideoCodec::HevcHdr
            } else {
                VideoCodec::H264
            },
            dualsense: true,
        };
        assert_eq!(options.json(&key).unwrap(), l["json"]);
    }
    assert_eq!(
        psengine_takion::protocol::StreamInfo::input_audio().audio_header,
        hex(v["inputAudio"].as_str().unwrap())
    );
}
#[test]
fn authentication_keeps_watermark_and_ciphertext_on_failure() {
    let mut s = PacketSecurity::default();
    s.install(
        MediaCipher::new(MediaDirection::ClientToHost, &[0; 16], &[1; 32]),
        MediaCipher::new(MediaDirection::ClientToHost, &[0; 16], &[1; 32]),
    )
    .unwrap();
    let mut b = feedback_packet(true, 1, 45001, &[1, 2, 3, 4]).unwrap();
    let end = b.len();
    s.seal(&mut b, 45001, Some(12..end)).unwrap();
    let good = b.clone();
    b[12] ^= 1;
    let before = b.clone();
    assert!(s.open(&b, Some(12..end)).is_err());
    assert_eq!(b, before);
    assert_eq!(s.receive_position(), 0);
    let o = s.open(&good, Some(12..end)).unwrap();
    assert_eq!(&o.bytes[12..], &[1, 2, 3, 4]);
    assert_eq!(s.receive_position(), 0);
    s.commit(&o);
    assert_eq!(s.receive_position(), 45001);
    assert_eq!(s.reserve(29).unwrap(), 0);
    assert_eq!(s.send_position(), 42);
}
#[test]
fn launch_encryption_uses_zero_data_keystream_and_nul() {
    use base64::{engine::general_purpose::STANDARD, Engine};
    let options = LaunchOptions {
        version: TakionVersion::Ps5,
        width: 1280,
        height: 720,
        fps: 60,
        bitrate_kbps: 10000,
        mtu_in: 1454,
        mtu_out: 1454,
        rtt: std::time::Duration::ZERO,
        codec: VideoCodec::H264,
        dualsense: true,
    };
    let cipher = SessionCipher::new(RegistrationCipherFamily::Ps5, [0; 16], [1; 16]);
    let mut plain = serde_json::to_vec(&options.json(&[2; 16]).unwrap()).unwrap();
    plain.push(0);
    let encoded = options.encrypted_spec(&[2; 16], &cipher).unwrap();
    let mut decrypted = STANDARD.decode(&*encoded).unwrap();
    let zero = cipher.encrypt(0, &vec![0; decrypted.len()]);
    for (b, k) in decrypted.iter_mut().zip(zero) {
        *b ^= k;
    }
    assert_eq!(decrypted, plain);
}
