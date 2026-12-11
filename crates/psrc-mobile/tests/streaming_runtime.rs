//! 正式移动 ABI → TCP 控制 → Senkusha/加密 Takion → 媒体租约的生命周期验收。
#[allow(dead_code)]
#[path = "../../psengine-ctrl/tests/support/mod.rs"]
mod control_peer;
#[path = "../../psengine-takion/tests/support/media.rs"]
mod media_peer;
#[path = "../../psengine-takion/tests/support/mod.rs"]
mod support;

use app_core::RemotePlayProtocolProfile as Profile;
use psengine_crypto::{RegistrationCipherFamily, SessionCipher};
use psengine_ctrl::{ControlProtocolState, ControlSessionOptions};
use psengine_takion::{protocol::*, wire::*, TakionVersion};
use psrc_mobile::*;
use serde_json::{json, Value};
use std::{
    ffi::{CStr, CString},
    io::{ErrorKind, Read, Write},
    net::{SocketAddr, TcpListener, UdpSocket},
    ptr,
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

const VIDEO: &[u8] = include_bytes!("../../../iosapp/PSRCTests/Fixtures/h264.h264");

fn call(mut input: Value) -> Value {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    input["operationID"] = json!(format!(
        "mobile-stream-test-{}",
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let input = CString::new(input.to_string()).unwrap();
    unsafe {
        let pointer = psrc_mobile_call(input.as_ptr());
        let result: Value = serde_json::from_slice(CStr::from_ptr(pointer).to_bytes()).unwrap();
        psrc_mobile_free(pointer);
        assert!(result.get("error").is_none(), "{result}");
        result["result"].clone()
    }
}
struct Session(u64);
impl Session {
    fn command(&self, action: &str) {
        call(json!({"action":action,"session":self.0.to_string()}));
    }
    fn close(&mut self) {
        self.command("sessionClose");
        self.0 = 0;
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        if self.0 != 0 {
            let input = CString::new(json!({"action":"sessionClose","session":self.0.to_string(),"operationID":"mobile-stream-test-cleanup"}).to_string()).unwrap();
            unsafe {
                psrc_mobile_free(psrc_mobile_call(input.as_ptr()));
            }
        }
    }
}
struct Lease(PSRCMediaPacket);
impl Lease {
    fn empty() -> Self {
        Self(PSRCMediaPacket {
            kind: 0,
            generation: 0,
            metadata: ptr::null(),
            data: ptr::null(),
            length: 0,
            lease: ptr::null_mut(),
        })
    }
    fn metadata(&self) -> Value {
        unsafe { serde_json::from_slice(CStr::from_ptr(self.0.metadata).to_bytes()).unwrap() }
    }
    fn payload(&self) -> &[u8] {
        if self.0.length == 0 {
            return &[];
        }
        unsafe { std::slice::from_raw_parts(self.0.data, self.0.length) }
    }
}
impl Drop for Lease {
    fn drop(&mut self) {
        unsafe {
            psrc_mobile_packet_free(self.0.lease);
        }
    }
}
fn packet(session: &Session, mut matches: impl FnMut(&Lease) -> bool) -> Lease {
    let deadline = Instant::now() + Duration::from_secs(8);
    let mut last_status = Value::Null;
    while Instant::now() < deadline {
        let mut lease = Lease::empty();
        let result = unsafe { psrc_mobile_session_poll(session.0, 50, &mut lease.0) };
        assert!(result >= 0, "正式移动会话提前结束");
        if result == 0 {
            continue;
        }
        let metadata = lease.metadata();
        if lease.0.kind == 1 {
            last_status = metadata.clone();
        }
        assert_ne!(metadata["event"], "fatal", "{metadata}");
        if matches(&lease) {
            return lease;
        }
    }
    panic!("正式移动媒体交付超时: {last_status}");
}
fn control(listener: TcpListener, ended: mpsc::Sender<usize>) {
    for attempt in 0..2 {
        let mut peer = control_peer::Peer::handshake(&listener, Profile::Ps5V1, [4 + attempt; 16]);
        peer.stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        let mut bytes = peer.response(Profile::Ps5V1);
        bytes.extend(peer.frame(0x33, b"JABCDEFGHIJKLMNOPQRSTUVWX"));
        peer.stream.write_all(&bytes).unwrap();
        let options = ControlSessionOptions {
            keyboard: true,
            dualsense: true,
            session_id_fallback: true,
            ..Default::default()
        };
        for message in
            ControlProtocolState::new(Profile::Ps5V1, options, Some(2), false).initial_messages()
        {
            assert_eq!(peer.read_frame(), (message.kind, message.payload));
        }
        loop {
            let mut head = [0; 8];
            match peer.stream.read_exact(&mut head) {
                Ok(()) => {}
                Err(error) if error.kind() == ErrorKind::UnexpectedEof => break,
                Err(error) => panic!("控制退出: {error}"),
            }
            let mut body = vec![0; u32::from_be_bytes(head[..4].try_into().unwrap()) as usize];
            peer.stream.read_exact(&mut body).unwrap();
            if !body.is_empty() {
                let _ = peer.cipher.decrypt(peer.receive_counter, &body);
                peer.receive_counter += 1;
            }
        }
        ended.send(attempt as usize).unwrap();
    }
}
fn probe(mut socket: UdpSocket) {
    for _ in 0..2 {
        // 恢复采用真实退避；收到 Init 后才进入对端的握手超时窗口。
        wait_media_init(&socket);
        let mut host = support::Host::accept(socket, false);
        assert_eq!(host.read_message(), Message::ProtocolRequest(vec![9]));
        host.send_message(Message::ProtocolAck(Some(9)));
        assert!(matches!(host.read_message(), Message::Big(_)));
        host.send_message(Message::Bang(Bang {
            version: 9,
            token: 0,
            key_accepted: true,
            version_accepted: true,
            session: String::new(),
            public_key: None,
            signature: None,
            version_text: None,
            extended: None,
        }));
        'session: loop {
            let bytes = host.read_raw();
            if packet_type(&bytes).unwrap() == 3 {
                host.socket.send_to(&bytes, host.peer).unwrap();
                continue;
            }
            host.handle(&bytes);
            while let Some(message) = host.take_message() {
                match message {
                    Message::Senkusha(SenkushaCommand::Mtu(m)) => host.send_av(
                        true,
                        m.id as u16,
                        &vec![0; m.requested as usize - 28 - 21],
                        TakionVersion::Probe,
                    ),
                    Message::Senkusha(SenkushaCommand::ClientMtu(m)) if m.enabled => {
                        host.send_message(Message::Senkusha(SenkushaCommand::ClientMtu(m)))
                    }
                    Message::Disconnect { .. } => break 'session,
                    _ => {}
                }
            }
        }
        socket = host.socket;
    }
}
fn send_video(host: &mut support::Host, frame: u16) {
    let size = VIDEO.len().div_ceil(2);
    let sources: Vec<_> = VIDEO
        .chunks(size)
        .map(|chunk| {
            let mut shard = ((size - chunk.len()) as u16).to_be_bytes().to_vec();
            shard.extend(chunk);
            shard.resize(size + 2, 0);
            shard
        })
        .collect();
    let parity = psengine_stream::fec::encode(&sources, 1).unwrap();
    // 每帧只送 parity + 一个 source，证明正式宿主经过 FEC 后交付完整码流。
    media_peer::send_video_frame(host, frame * 2, frame, 2, &parity[0]);
    media_peer::send_video_frame(host, frame * 2 + 1, frame, 0, &sources[0]);
}
fn wait_media_init(socket: &UdpSocket) {
    socket
        .set_read_timeout(Some(Duration::from_millis(100)))
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(8);
    let mut bytes = [0; 65536];
    while Instant::now() < deadline {
        match socket.peek_from(&mut bytes) {
            Ok((n, _)) => {
                if ControlPacket::parse(&bytes[..n]).is_ok_and(|p| p.chunk == Chunk::Init) {
                    return;
                }
                socket.recv_from(&mut bytes).unwrap();
            }
            Err(error) if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
            Err(error) => panic!("等待新的媒体连接: {error}"),
        }
    }
    panic!("新的媒体连接超时");
}
fn media(
    mut socket: UdpSocket,
    clients: mpsc::Sender<SocketAddr>,
    control_ended: mpsc::Receiver<usize>,
    released: mpsc::Sender<usize>,
    feedback: mpsc::Sender<(usize, bool, Vec<u8>)>,
    device_request: mpsc::Receiver<()>,
    microphone: mpsc::Sender<Vec<u8>>,
) {
    for attempt in 0..2 {
        wait_media_init(&socket);
        let cipher = SessionCipher::new(
            RegistrationCipherFamily::Ps5,
            [4 + attempt; 16],
            std::array::from_fn(|i| i as u8 * 3),
        );
        let mut host = media_peer::encrypted_host_with_cipher(socket, cipher);
        let mut info = StreamInfo::input_audio();
        info.resolutions = vec![Resolution {
            width: 128,
            height: 72,
            video_header: VIDEO.to_vec(),
        }];
        info.audio_channels = vec![AudioChannel {
            kind: 0,
            header: info.audio_header.clone(),
            raw_pcm: Some(true),
        }];
        info.congestion_interval = Some(50);
        host.send_message(Message::StreamInfo(info));
        assert_eq!(host.read_message(), Message::StreamInfoAck);
        assert!(matches!(host.read_message(), Message::Controller(c) if c.kind == Some(6)));
        assert!(matches!(host.read_message(), Message::StreamInfo(_)));
        assert_eq!(host.read_message(), Message::IdrRequest);
        clients.send(host.peer).unwrap();
        send_video(&mut host, 7);
        // AV 音频单元长度为 8 位；240 字节 PCM 单元携带 120 个 mono 样本。
        host.send_av(
            false,
            10,
            &16384i16.to_le_bytes().repeat(120),
            TakionVersion::Ps5,
        );
        host.socket
            .set_read_timeout(Some(Duration::from_millis(100)))
            .unwrap();
        let (mut corrupt, mut idr) = (false, false);
        'session: loop {
            if device_request.try_recv().is_ok() {
                host.send_data(7, 7, &[0, 80, 160]);
                // 触觉音频标记与控制反馈各走既有的正式媒体入口。
                let payload = [1u8, 0, 2, 0].repeat(30);
                let position = host.security.reserve(payload.len() + 16).unwrap();
                let mut bytes = vec![0; 20];
                bytes[0] = 3;
                bytes[1..3].copy_from_slice(&11u16.to_be_bytes());
                bytes[3..5].copy_from_slice(&11u16.to_be_bytes());
                bytes[5..9].copy_from_slice(&(((payload.len() as u32) << 8) | 1).to_be_bytes());
                bytes[9] = 5;
                bytes[19] = 2;
                bytes[14..18].copy_from_slice(&(position as u32).to_be_bytes());
                bytes.extend(payload);
                let end = bytes.len();
                host.security
                    .seal(&mut bytes, position, Some(20..end))
                    .unwrap();
                host.socket.send_to(&bytes, host.peer).unwrap();
            }
            // 主机按真实控制连接 EOF 结束媒体；保留下一代 Init 给正式握手。
            if control_ended
                .try_recv()
                .is_ok_and(|ended| ended == attempt as usize)
            {
                break;
            }
            let mut peek = [0; 65536];
            match host.socket.peek_from(&mut peek) {
                Ok((n, source)) => {
                    if source != host.peer
                        || ControlPacket::parse(&peek[..n]).is_ok_and(|p| p.chunk == Chunk::Init)
                    {
                        if control_ended.recv_timeout(Duration::from_secs(1)).unwrap()
                            == attempt as usize
                        {
                            break;
                        }
                    }
                }
                Err(error)
                    if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) =>
                {
                    continue
                }
                Err(error) => panic!("媒体结束: {error}"),
            }
            let bytes = host.read_raw();
            let kind = packet_type(&bytes).unwrap();
            if kind == 3 {
                let header = AvHeader::parse(TakionVersion::Ps5, &bytes).unwrap();
                let opened = host
                    .security
                    .open(&bytes, Some(header.payload_offset..bytes.len()))
                    .unwrap();
                assert_eq!(
                    (
                        header.codec,
                        header.audio_source_count,
                        header.audio_fec_count,
                        header.audio_unit_size
                    ),
                    (5, 1, 2, 40)
                );
                microphone
                    .send(opened.bytes[header.payload_offset..].to_vec())
                    .unwrap();
                host.security.commit(&opened);
                continue;
            }
            if matches!(kind, 1 | 6) {
                let opened = host.security.open(&bytes, Some(12..bytes.len())).unwrap();
                if kind == 1 {
                    assert_eq!(
                        usize::from(bytes[3]) + 1,
                        psengine_takion::input::HistoryEvent::decode_all(&opened.bytes[12..])
                            .unwrap()
                            .len()
                    );
                } else {
                    assert_eq!(bytes[3], 0);
                }
                feedback
                    .send((attempt as usize, kind == 6, opened.bytes[12..].to_vec()))
                    .unwrap();
                host.security.commit(&opened);
                continue;
            }
            if kind != 0 {
                continue;
            }
            host.handle(&bytes);
            while let Some(message) = host.take_message() {
                match message {
                    Message::CorruptFrame { start: 7, end: 7 } => corrupt = true,
                    Message::IdrRequest => idr = true,
                    Message::Disconnect { .. } => break 'session,
                    _ => {}
                }
                if corrupt && idr {
                    send_video(&mut host, 8);
                    corrupt = false;
                    idr = false;
                }
            }
        }
        released.send(attempt as usize).unwrap();
        socket = host.socket;
    }
}

#[test]
fn abi_streams_fec_video_pcm_and_rebuilds_without_leaking_leases_or_udp_ports() {
    streaming_rebuild(false);
}

#[test]
fn abi_video_stall_recovers_through_the_shared_domain_and_ignores_stale_generations() {
    streaming_rebuild(true);
}

fn streaming_rebuild(stalled: bool) {
    // 两个重建测试共享固定 9296/9297 本地回环端口，串行化避免默认并行执行冲突。
    static FIXED_PORTS: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = FIXED_PORTS.lock().unwrap_or_else(|e| e.into_inner());
    let analysis = psengine_stream::bitstream::Bitstream::new(psengine_stream::Codec::H264, VIDEO)
        .analyze(VIDEO);
    assert_eq!(
        analysis.dependency,
        psengine_stream::bitstream::Dependency::Independent,
        "正式视频样本解析: {analysis:?}"
    );
    let listener = control_peer::listener();
    let port = listener.local_addr().unwrap().port();
    let probe_socket = UdpSocket::bind("127.0.0.1:9297").unwrap();
    let media_socket = UdpSocket::bind("127.0.0.1:9296").unwrap();
    let (tx, rx) = mpsc::channel();
    let (control_end_tx, control_end_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let (feedback_tx, feedback_rx) = mpsc::channel();
    let (device_tx, device_rx) = mpsc::channel();
    let (microphone_tx, microphone_rx) = mpsc::channel();
    let control_task = std::thread::Builder::new()
        .name("mobile-control-peer".into())
        .spawn(move || control(listener, control_end_tx))
        .unwrap();
    let probe_task = std::thread::Builder::new()
        .name("mobile-probe-peer".into())
        .spawn(move || probe(probe_socket))
        .unwrap();
    let media_task = std::thread::Builder::new()
        .name("mobile-media-peer".into())
        .spawn(move || {
            media(
                media_socket,
                tx,
                control_end_rx,
                release_tx,
                feedback_tx,
                device_rx,
                microphone_tx,
            )
        })
        .unwrap();
    let config = json!({"hostId":"console","hostName":"Local Console","address":"127.0.0.1","profile":"ps5V1","sessionPort":port,
        "credential":{"rpRegistKey":"0123456789abcdef","rpKey":"000306090c0f1215181b1e2124272a2d","rpKeyType":0,"serverMac":"aabbccddeeff","completedAt":"2026-12-05T00:00:00Z"},
        "audio":{"voiceProcessing":true,"microphoneGain":1.0,"audioBufferMs":24},"video":{"width":1920,"height":1080,"fps":60,"bitrateKbps":15000,"codec":"h264"},"network":{"audioPrefill":1},"remote":null});
    let opened = call(json!({"action":"sessionOpen","config":config.to_string()}));
    let mut session = Session(opened["session"].as_u64().unwrap());
    let first = packet(&session, |p| {
        p.0.kind == 3 || p.0.kind == 5 && p.metadata()["concealment"] == false
    });
    let (video, audio) = if first.0.kind == 3 {
        (
            first,
            packet(&session, |p| {
                p.0.kind == 5 && p.metadata()["concealment"] == false
            }),
        )
    } else {
        (packet(&session, |p| p.0.kind == 3), first)
    };
    assert_eq!(video.0.generation, 1);
    assert_eq!(video.payload(), VIDEO);
    assert_eq!(video.metadata()["recovered"], 1);
    let metrics = packet(&session, |p| {
        p.0.kind == 1 && p.metadata()["videoFrames"].as_u64().unwrap_or(0) > 0
    }).metadata();
    assert!(metrics["videoBytes"].as_u64().unwrap() >= VIDEO.len() as u64);
    assert!(matches!(metrics["probeStatus"].as_str(), Some("measured" | "partial")));
    assert!(metrics["probeSamples"].as_u64().unwrap() > 0);
    assert!(metrics["rttMs"].as_f64().unwrap() >= 0.0);
    let client = rx.recv_timeout(Duration::from_secs(1)).unwrap();
    assert_eq!(audio.metadata()["samples"], 120);
    assert!(audio
        .payload()
        .chunks_exact(4)
        .all(|b| f32::from_le_bytes(b.try_into().unwrap()) == 0.5));
    device_tx.send(()).unwrap();
    let mut downlink = [false; 2];
    packet(&session, |p| {
        if p.0.kind == 9 {
            assert_eq!(p.metadata()["feedback"]["kind"], "rumble");
            assert_eq!(p.metadata()["feedback"]["left"], 80);
            assert_eq!(p.metadata()["feedback"]["right"], 160);
            downlink[0] = true;
        } else if p.0.kind == 10 {
            assert_eq!(p.metadata()["rate"], 3000);
            assert_eq!(p.payload(), [1u8, 0, 2, 0].repeat(30));
            downlink[1] = true;
        }
        downlink.iter().all(|received| *received)
    });
    call(
        json!({"action":"sessionMicMuted","session":session.0.to_string(),"generation":"1","muted":"false"}),
    );
    let pcm: Vec<f32> = (0..480).map(|i| (i as f32 * 0.1).sin() * 0.25).collect();
    assert_eq!(
        unsafe { psrc_mobile_microphone_pcm(session.0, 0, pcm.as_ptr(), pcm.len()) },
        0
    );
    assert_eq!(psrc_mobile_microphone_reset(session.0, 0), 0);
    assert_eq!(psrc_mobile_microphone_reset(session.0, 1), 1);
    call(
        json!({"action":"sessionAudioSettings","session":session.0.to_string(),"config":json!({"voiceProcessing":true,"microphoneGain":1.5,"audioBufferMs":24}).to_string()}),
    );
    assert_eq!(
        unsafe { psrc_mobile_microphone_pcm(session.0, 1, pcm.as_ptr(), pcm.len()) },
        1
    );
    let microphone = microphone_rx.recv_timeout(Duration::from_secs(2)).unwrap();
    assert_eq!(microphone.len(), 120);
    assert_eq!(microphone[..40], microphone[40..80]);
    assert_eq!(microphone[..40], microphone[80..]);
    assert!(microphone[..40].iter().any(|byte| *byte != 0));
    // 真正解密线上反馈，保证移动 ABI、宿主和共享输入调度均被覆盖。
    let wait_feedback = |generation: usize, state: bool, predicate: &dyn Fn(&[u8]) -> bool| {
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            let (attempt, is_state, payload) = feedback_rx
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .unwrap();
            if attempt == generation && is_state == state && predicate(&payload) {
                return payload;
            }
        }
    };
    let held = PSRCVirtualInput {
        buttons: 1,
        l2: 255,
        left_x: -12000,
        left_y: 16000,
        right_x: 23000,
        right_y: -24000,
        touch1: PSRCVirtualTouch {
            active: 1,
            id: 12,
            x: 1920,
            y: 942,
        },
        touch2: PSRCVirtualTouch {
            active: 1,
            id: 13,
            x: 100,
            y: 200,
        },
        ..PSRCVirtualInput::default()
    };
    assert_eq!(unsafe { psrc_mobile_virtual_input(session.0, 1, &held) }, 1);
    let history = wait_feedback(0, false, &|p| {
        psengine_takion::input::HistoryEvent::decode_all(p)
            .unwrap()
            .iter()
            .any(|e| {
                matches!(
                    e,
                    psengine_takion::input::HistoryEvent::Button {
                        index: 16,
                        value: 255
                    }
                )
            })
    });
    let events = psengine_takion::input::HistoryEvent::decode_all(&history).unwrap();
    assert!(
        events.contains(&psengine_takion::input::HistoryEvent::Button {
            index: 0,
            value: 255
        })
    );
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(
                e,
                psengine_takion::input::HistoryEvent::Touch { down: true, .. }
            ))
            .count(),
        2
    );
    let axes = wait_feedback(0, true, &|p| {
        psengine_takion::input::InputState::decode(TakionVersion::Ps5, p)
            .unwrap()
            .sticks
            == [-12000, 16000, 23000, -24000]
    });
    assert_eq!(
        psengine_takion::input::InputState::decode(TakionVersion::Ps5, &axes)
            .unwrap()
            .sticks,
        [-12000, 16000, 23000, -24000]
    );
    let neutral = PSRCVirtualInput::default();
    assert_eq!(
        unsafe { psrc_mobile_virtual_input(session.0, 1, &neutral) },
        1
    );
    wait_feedback(0, false, &|p| {
        psengine_takion::input::HistoryEvent::decode_all(p)
            .unwrap()
            .contains(&psengine_takion::input::HistoryEvent::Button { index: 0, value: 0 })
    });
    // 极短按下/释放仍各自产生一条历史转换。
    assert_eq!(unsafe { psrc_mobile_virtual_input(session.0, 1, &held) }, 1);
    assert_eq!(
        unsafe { psrc_mobile_virtual_input(session.0, 1, &neutral) },
        1
    );
    wait_feedback(0, false, &|p| {
        psengine_takion::input::HistoryEvent::decode_all(p)
            .unwrap()
            .contains(&psengine_takion::input::HistoryEvent::Button {
                index: 0,
                value: 255,
            })
    });
    wait_feedback(0, false, &|p| {
        psengine_takion::input::HistoryEvent::decode_all(p)
            .unwrap()
            .contains(&psengine_takion::input::HistoryEvent::Button { index: 0, value: 0 })
    });
    assert_eq!(unsafe { psrc_mobile_virtual_input(session.0, 1, &held) }, 1);
    wait_feedback(0, true, &|p| {
        psengine_takion::input::InputState::decode(TakionVersion::Ps5, p)
            .unwrap()
            .sticks[0]
            == -12000
    });
    // 平台停止心跳后，宿主 500ms 自动释放并回中。
    wait_feedback(0, false, &|p| {
        psengine_takion::input::HistoryEvent::decode_all(p)
            .unwrap()
            .contains(&psengine_takion::input::HistoryEvent::Button { index: 0, value: 0 })
    });
    wait_feedback(0, true, &|p| {
        psengine_takion::input::InputState::decode(TakionVersion::Ps5, p)
            .unwrap()
            .sticks
            == [0; 4]
    });
    call(
        json!({"action":"sessionDecoderRejected","session":session.0.to_string(),"generation":"1","frame":"7"}),
    );
    let recovered = packet(&session, |p| p.0.kind == 3 && p.metadata()["frame"] == 8);
    assert_eq!(recovered.payload(), VIDEO);
    if stalled {
        call(
            json!({"action":"sessionVideoStalled","session":session.0.to_string(),"generation":"0"}),
        );
        let status = packet(&session, |p| p.0.kind == 1);
        assert_eq!(status.0.generation, 1);
        assert_eq!(status.metadata()["paused"], false);
        call(
            json!({"action":"sessionVideoStalled","session":session.0.to_string(),"generation":"1"}),
        );
    } else {
        session.command("sessionPause");
        let _ = packet(&session, |p| {
            p.0.kind == 1 && p.metadata()["paused"] == true
        });
    }
    assert_eq!(release_rx.recv_timeout(Duration::from_secs(1)).unwrap(), 0);
    if !stalled {
        assert_eq!(unsafe { psrc_mobile_virtual_input(session.0, 1, &held) }, 0);
    }
    assert_eq!(video.payload(), VIDEO, "租约跨暂停保留有效数据");
    assert!(UdpSocket::bind(client).is_ok(), "暂停释放实际 UDP 端口");
    drop(video);
    drop(audio);
    drop(recovered);
    if !stalled {
        session.command("sessionResume");
    }
    let rebuilt = packet(&session, |p| p.0.kind == 3);
    assert_eq!(rebuilt.0.generation, 2);
    assert_eq!(
        unsafe { psrc_mobile_microphone_pcm(session.0, 1, pcm.as_ptr(), pcm.len()) },
        0
    );
    assert_eq!(psrc_mobile_microphone_reset(session.0, 1), 0);
    let stale = CString::new(json!({"action":"sessionMicMuted","session":session.0.to_string(),"generation":"1","muted":"false","operationID":"stale-microphone-generation"}).to_string()).unwrap();
    unsafe {
        let pointer = psrc_mobile_call(stale.as_ptr());
        let result: Value = serde_json::from_slice(CStr::from_ptr(pointer).to_bytes()).unwrap();
        psrc_mobile_free(pointer);
        assert!(
            result["error"].to_string().contains("stale_generation"),
            "{result}"
        );
    }

    assert_eq!(rebuilt.metadata()["frame"], 7);
    assert_eq!(rebuilt.payload(), VIDEO);
    assert_eq!(
        unsafe { psrc_mobile_virtual_input(session.0, 1, &held) },
        -1
    );
    wait_feedback(1, true, &|p| {
        psengine_takion::input::InputState::decode(TakionVersion::Ps5, p)
            .unwrap()
            .sticks
            == [0; 4]
    });
    assert_eq!(unsafe { psrc_mobile_virtual_input(session.0, 2, &held) }, 1);
    wait_feedback(1, true, &|p| {
        psengine_takion::input::InputState::decode(TakionVersion::Ps5, p)
            .unwrap()
            .sticks[0]
            == -12000
    });
    // 同一真实加密会话内验证新原始 ABI、轻按扳机与菜单归零。
    let mut raw = PSRCControllerInput {
        size: std::mem::size_of::<PSRCControllerInput>() as u32,
        version: 1,
        source: 1,
        enabled: 1,
        device_generation: 7,
        timestamp_ns: 1,
        controls: PSRCVirtualInput::default(),
        gyro_x: 0.,
        gyro_y: 0.,
        gyro_z: 0.,
        accel_x: 0.,
        accel_y: 1.,
        accel_z: 0.,
        orientation_x: 0.,
        orientation_y: 0.,
        orientation_z: 0.,
        orientation_w: 1.,
    };
    assert_eq!(
        unsafe { psrc_mobile_controller_input(session.0, 2, &raw) },
        1
    );
    raw.timestamp_ns = 2;
    raw.controls.buttons = 2;
    raw.controls.l2 = 64;
    raw.gyro_x = 0.75;
    raw.orientation_y = 0.6;
    raw.orientation_w = 0.8;
    assert_eq!(
        unsafe { psrc_mobile_controller_input(session.0, 2, &raw) },
        1
    );
    wait_feedback(1, false, &|p| {
        let events = psengine_takion::input::HistoryEvent::decode_all(p).unwrap();
        events.contains(&psengine_takion::input::HistoryEvent::Button {
            index: 16,
            value: 64,
        })
    });
    wait_feedback(1, true, &|p| {
        let state = psengine_takion::input::InputState::decode(TakionVersion::Ps5, p).unwrap();
        (state.gyro[0] - 0.75).abs() < 0.01 && (state.orientation[1] - 0.6).abs() < 0.01
    });
    assert_eq!(psrc_mobile_controller_motion_reset(session.0, 1), -1);
    assert_eq!(psrc_mobile_controller_motion_reset(session.0, 2), 1);
    raw.timestamp_ns = 3;
    raw.enabled = 0;
    assert_eq!(
        unsafe { psrc_mobile_controller_input(session.0, 2, &raw) },
        1
    );
    wait_feedback(1, false, &|p| {
        psengine_takion::input::HistoryEvent::decode_all(p)
            .unwrap()
            .contains(&psengine_takion::input::HistoryEvent::Button { index: 1, value: 0 })
    });
    raw.device_generation = 6;
    raw.timestamp_ns = 4;
    assert_eq!(
        unsafe { psrc_mobile_controller_input(session.0, 2, &raw) },
        -1
    );
    let client = rx.recv_timeout(Duration::from_secs(1)).unwrap();
    let id = session.0;
    session.close();
    assert_eq!(unsafe { psrc_mobile_virtual_input(id, 2, &held) }, -1);
    assert_eq!(release_rx.recv_timeout(Duration::from_secs(1)).unwrap(), 1);
    assert_eq!(rebuilt.payload(), VIDEO, "租约跨关闭保留有效数据");
    assert!(UdpSocket::bind(client).is_ok(), "退出释放实际 UDP 端口");
    let mut raw = Lease::empty();
    assert_eq!(unsafe { psrc_mobile_session_poll(id, 0, &mut raw.0) }, -1);
    drop(rebuilt);
    control_task.join().unwrap();
    probe_task.join().unwrap();
    media_task.join().unwrap();
}

#[test]
fn initial_nonce_failure_retries_with_new_request_and_generation() {
    let listener = control_peer::listener();
    let port = listener.local_addr().unwrap().port();
    let (requests_tx, requests_rx) = mpsc::channel();
    let peer = std::thread::spawn(move || {
        for attempt in 1..=2 {
            let mut stream = control_peer::accept(&listener);
            let request = control_peer::read_header(&mut stream);
            assert!(request.starts_with("GET /sie/ps5/rp/sess/init HTTP/1.1\r\n"));
            stream
                .write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n")
                .unwrap();
            requests_tx.send(attempt).unwrap();
        }
    });
    let config = json!({"hostId":"retry-console","hostName":"Retry Console","address":"127.0.0.1","profile":"ps5V1","sessionPort":port,
        "credential":{"rpRegistKey":"0123456789abcdef","rpKey":"000306090c0f1215181b1e2124272a2d","rpKeyType":0,"serverMac":"aabbccddeeff","completedAt":"2026-12-05T00:00:00Z"},
        "audio":{"voiceProcessing":true,"microphoneGain":1.0,"audioBufferMs":24},"video":{"width":1280,"height":720,"fps":60,"bitrateKbps":10000,"codec":"h264"},"remote":null});
    let opened = call(json!({"action":"sessionOpen","config":config.to_string()}));
    let mut session = Session(opened["session"].as_u64().unwrap());
    let first = packet(&session, |p| {
        p.0.kind == 1 && p.metadata()["snapshot"]["phase"] == "error"
    });
    assert_eq!(first.0.generation, 1);
    assert_eq!(
        first.metadata()["snapshot"]["recovery"]["interrupted"],
        false
    );
    assert_eq!(requests_rx.recv_timeout(Duration::from_secs(1)).unwrap(), 1);
    session.command("sessionResume");
    let prepared = packet(&session, |p| p.metadata()["event"] == "directConnecting");
    assert_eq!(prepared.0.generation, 2, "准备事件使用本次重试代次");
    let second = packet(&session, |p| {
        p.0.kind == 1 && p.metadata()["snapshot"]["phase"] == "error"
    });
    assert_eq!(second.0.generation, 2);
    assert_eq!(requests_rx.recv_timeout(Duration::from_secs(1)).unwrap(), 2);
    assert_eq!(
        second.metadata()["snapshot"]["recovery"]["resumeAttempt"],
        0
    );
    session.close();
    peer.join().unwrap();
}
