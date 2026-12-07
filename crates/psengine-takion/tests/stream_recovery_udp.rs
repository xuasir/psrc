#[path = "support/media.rs"]
mod media_support;
mod support;
use media_support::*;
use psengine_crypto::RegistrationCipherFamily;
use psengine_stream::{fec, StreamEvent};
use psengine_takion::{media::*, protocol::*, wire::*, *};
use std::{
    net::UdpSocket,
    sync::mpsc,
    time::{Duration, Instant},
};
use support::*;
use zeroize::Zeroizing;

fn sample(name: &str) -> Vec<u8> {
    let rows: serde_json::Value = serde_json::from_str(include_str!(
        "../../psengine-stream/tests/vectors/bitstream.json"
    ))
    .unwrap();
    let hex = rows["cases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["name"] == name)
        .unwrap()["data"]
        .as_str()
        .unwrap();
    hex.as_bytes()
        .chunks_exact(2)
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
        .collect()
}
fn request(host_id: &str) -> MediaStartRequest {
    MediaStartRequest {
        host_id: host_id.into(),
        peer: "127.0.0.1:9295".parse().unwrap(),
        nonce: [4; 16],
        morning: Zeroizing::new([5; 16]),
        family: RegistrationCipherFamily::Ps5,
        session_id: Zeroizing::new("host-session".into()),
        options: options(),
    }
}
fn network(probe_port: u16, media_port: u16) -> MediaNetworkConfig {
    let mut c = MediaNetworkConfig {
        connection: ConnectionConfig {
            handshake_timeout: Duration::from_millis(20),
            handshake_retry: Duration::from_millis(5),
            handshake_attempts: 1,
            ..config()
        },
        probe_port,
        media_port,
        ..Default::default()
    };
    c.pipeline.video.idr_interval = Duration::from_secs(5);
    c
}
fn sources(data: &[u8]) -> Vec<Vec<u8>> {
    let size = data.len().div_ceil(2);
    data.chunks(size)
        .map(|chunk| {
            let mut shard = ((size - chunk.len()) as u16).to_be_bytes().to_vec();
            shard.extend_from_slice(chunk);
            shard.resize(size + 2, 0);
            shard
        })
        .collect()
}
fn send_complete(h: &mut Host, frame: u16, data: &[u8]) {
    let source = sources(data);
    let parity = fec::encode(&source, 1).unwrap();
    send_video_frame(h, frame.wrapping_mul(2), frame, 2, &parity[0]);
    send_video_frame(
        h,
        frame.wrapping_mul(2).wrapping_add(1),
        frame,
        0,
        &source[0],
    );
}
fn next_control(h: &mut Host) -> Message {
    loop {
        if let Some(message) = h.take_message() {
            return message;
        }
        let bytes = h.read_raw();
        if packet_type(&bytes).unwrap() == 0 {
            // Host::handle 验证 GMAC，并以真实累计 ACK 驱动可靠通道。
            h.handle(&bytes);
        }
    }
}
fn await_corrupt(h: &mut Host, frame: u32) {
    loop {
        if let Message::CorruptFrame { start, end } = next_control(h) {
            assert_eq!((start, end), (frame, frame));
            return;
        }
    }
}
fn await_disconnect(h: &mut Host) {
    loop {
        if let Message::Disconnect { reason, .. } = next_control(h) {
            assert_eq!(reason, "Client Disconnecting");
            return;
        }
    }
}
fn assert_running(engine: &mut LanMediaEngine) {
    if let Some(MediaEngineEvent::Failed { reason, .. }) = engine.poll() {
        panic!("{reason}");
    }
}

#[test]
fn real_worker_drains_aged_handshake_media_before_fec_timeout() {
    let media = UdpSocket::bind("127.0.0.1:0").unwrap();
    let port = media.local_addr().unwrap().port();
    let probe = UdpSocket::bind("127.0.0.1:0").unwrap();
    let peer = std::thread::spawn(move || {
        let mut h = encrypted_host(media);
        let data = sample("h264-idr");
        send_complete(&mut h, 7, &data);
        // 模拟主机在发 StreamInfo 前已开始 AV；原收包时间超过组帧等待预算。
        std::thread::sleep(Duration::from_millis(50));
        let mut info = StreamInfo::input_audio();
        info.resolutions = vec![Resolution {
            width: 1920,
            height: 1080,
            video_header: sample("h264-sps"),
        }];
        h.send_message(Message::StreamInfo(info));
        assert_eq!(h.read_message(), Message::StreamInfoAck);
        assert!(matches!(h.read_message(), Message::Controller(_)));
        assert!(matches!(h.read_message(), Message::StreamInfo(_)));
        assert_eq!(h.read_message(), Message::IdrRequest);
        await_disconnect(&mut h);
    });
    let mut config = network(probe.local_addr().unwrap().port(), port);
    config.pipeline.video.wait = Duration::from_millis(12);
    let mut engine = LanMediaEngine::with_config(config);
    engine.start(request("buffered")).unwrap();
    let deadline = Instant::now() + Duration::from_secs(2);
    let mut received = None;
    while Instant::now() < deadline && received.is_none() {
        for event in engine.drain_packets(32) {
            assert!(!matches!(
                event,
                MediaEvent::ProtocolError(_)
                    | MediaEvent::Encoded(StreamEvent::VideoLost(_) | StreamEvent::RequestIdr)
            ));
            if let MediaEvent::Encoded(StreamEvent::Video(video)) = event {
                received = Some(video);
            }
        }
        assert_running(&mut engine);
        std::thread::sleep(Duration::from_millis(2));
    }
    let video = received.expect("启动缓存中的完整帧应交付");
    assert_eq!(video.data, sample("h264-idr"));
    assert_eq!(video.recovered, 1);
    assert!(video.independent);
    assert!(video.first_receive.elapsed() >= Duration::from_millis(40));
    engine.command(MediaCommand::Disconnect).unwrap();
    peer.join().unwrap();
    engine.stop();
}

#[test]
fn real_worker_reports_fec_loss_and_recovers_authenticated_reference_chain() {
    let media = UdpSocket::bind("127.0.0.1:0").unwrap();
    let port = media.local_addr().unwrap().port();
    let probe = UdpSocket::bind("127.0.0.1:0").unwrap();
    let header = sample("h264-sps");
    let peer = std::thread::spawn(move || {
        let mut h = host_ready_with_header(media, header);
        let source = sources(&sample("h264-idr"));
        send_video_frame(&mut h, 200, 100, 0, &source[0]);
        let (mut corrupt, mut idr) = (false, false);
        while !(corrupt && idr) {
            match next_control(&mut h) {
                Message::CorruptFrame { start, end } => {
                    assert_eq!((start, end), (100, 100));
                    corrupt = true;
                }
                Message::IdrRequest => idr = true,
                _ => {}
            }
        }
        send_complete(&mut h, 101, &sample("h264-p-flags-00"));
        await_corrupt(&mut h, 101);
        send_complete(&mut h, 102, &[0, 0, 0, 1, 0xe5, 0x80]);
        await_corrupt(&mut h, 102);
        send_complete(&mut h, 103, &sample("h264-idr"));
        send_complete(&mut h, 104, &sample("h264-p-flags-00"));
        await_disconnect(&mut h);
    });
    let mut engine = LanMediaEngine::with_config(network(probe.local_addr().unwrap().port(), port));
    engine.start(request("console")).unwrap();
    let deadline = Instant::now() + Duration::from_secs(2);
    let (mut frames, mut losses, mut idr) = (Vec::new(), Vec::new(), 0);
    while Instant::now() < deadline && frames.len() < 2 {
        for event in engine.drain_packets(32) {
            match event {
                MediaEvent::Encoded(StreamEvent::Video(v)) => frames.push(v),
                MediaEvent::Encoded(StreamEvent::VideoLost(range)) => losses.push(range),
                MediaEvent::Encoded(StreamEvent::RequestIdr) => idr += 1,
                _ => {}
            }
        }
        assert_running(&mut engine);
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(
        frames.iter().map(|v| v.frame).collect::<Vec<_>>(),
        [103, 104]
    );
    assert_eq!(
        losses.iter().map(|r| (r.start, r.end)).collect::<Vec<_>>(),
        [(100, 100), (101, 101), (102, 102)]
    );
    assert_eq!(idr, 1);
    assert!(frames[0].independent);
    assert_eq!(frames[0].data, sample("h264-idr"));
    assert_eq!(frames[1].data, sample("h264-p-flags-00"));
    assert_eq!(frames[1].references, [103]);
    assert!(frames.iter().all(|v| v.recovered == 1));
    engine.command(MediaCommand::Disconnect).unwrap();
    peer.join().unwrap();
    engine.stop();
    assert!(engine.drain_packets(32).is_empty());
}

#[test]
fn stopping_during_idr_wait_releases_socket_and_restarts_with_a_clean_queue() {
    let media = UdpSocket::bind("127.0.0.1:0").unwrap();
    let port = media.local_addr().unwrap().port();
    let probe = UdpSocket::bind("127.0.0.1:0").unwrap();
    let (stopped_tx, stopped_rx) = mpsc::channel();
    let (stage_tx, stage_rx) = mpsc::channel();
    let peer = std::thread::spawn(move || {
        let mut h = host_ready_with_header(media, sample("h264-sps"));
        let source = sources(&sample("h264-idr"));
        send_video_frame(&mut h, 200, 100, 0, &source[0]);
        loop {
            if next_control(&mut h) == Message::IdrRequest {
                break;
            }
        }
        stage_tx.send(h.peer).unwrap();
        stopped_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        // 旧 socket 已释放；清空对端残留 ACK 后重新进行密钥握手。
        let released = UdpSocket::bind(h.peer).unwrap();
        drop(released);
        h.socket.set_nonblocking(true).unwrap();
        let mut bytes = [0; 65536];
        while h.socket.recv_from(&mut bytes).is_ok() {}
        h.socket.set_nonblocking(false).unwrap();
        stage_tx.send(h.peer).unwrap();
        let mut h = host_ready_with_header(h.socket, sample("h264-sps"));
        send_complete(&mut h, 100, &sample("h264-idr"));
        await_disconnect(&mut h);
    });
    let mut engine = LanMediaEngine::with_config(network(probe.local_addr().unwrap().port(), port));
    engine.start(request("first")).unwrap();
    stage_rx.recv_timeout(Duration::from_secs(2)).unwrap();
    let stopped = Instant::now();
    engine.stop();
    assert!(stopped.elapsed() < Duration::from_secs(1));
    assert!(engine.drain_packets(32).is_empty());
    assert!(engine.poll().is_none());
    assert_eq!(engine.dropped_packets(), 0);
    stopped_tx.send(()).unwrap();
    stage_rx.recv_timeout(Duration::from_secs(2)).unwrap();
    engine.start(request("second")).unwrap();
    let deadline = Instant::now() + Duration::from_secs(2);
    let mut received = Vec::new();
    while Instant::now() < deadline && received.is_empty() {
        for event in engine.drain_packets(32) {
            assert!(!matches!(
                event,
                MediaEvent::Encoded(StreamEvent::VideoLost(_) | StreamEvent::RequestIdr)
            ));
            if let MediaEvent::Encoded(StreamEvent::Video(v)) = event {
                received.push(v);
            }
        }
        assert_running(&mut engine);
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(received.len(), 1);
    assert_eq!(received[0].frame, 100);
    assert!(received[0].independent && received[0].references.is_empty());
    assert_eq!(received[0].data, sample("h264-idr"));
    engine.command(MediaCommand::Disconnect).unwrap();
    peer.join().unwrap();
    engine.stop();
    assert!(engine.drain_packets(32).is_empty());
}

#[test]
fn stop_interrupts_media_handshake_and_releases_its_udp_port() {
    let media = UdpSocket::bind("127.0.0.1:0").unwrap();
    let probe = UdpSocket::bind("127.0.0.1:0").unwrap();
    let mut c = network(
        probe.local_addr().unwrap().port(),
        media.local_addr().unwrap().port(),
    );
    c.connection.handshake_timeout = Duration::from_secs(2);
    c.connection.handshake_retry = Duration::from_secs(1);
    c.probe.total_timeout = Duration::from_millis(20);
    c.probe.phase_timeout = Duration::from_millis(20);
    let mut engine = LanMediaEngine::with_config(c);
    engine.start(request("console")).unwrap();
    media
        .set_read_timeout(Some(Duration::from_secs(1)))
        .unwrap();
    let mut bytes = [0; 65536];
    let (n, client) = media.recv_from(&mut bytes).unwrap();
    assert_eq!(
        ControlPacket::parse(&bytes[..n]).unwrap().chunk,
        Chunk::Init
    );
    let stopped = Instant::now();
    engine.stop();
    assert!(stopped.elapsed() < Duration::from_secs(1));
    let rebound = UdpSocket::bind(client).unwrap();
    assert_eq!(rebound.local_addr().unwrap(), client);
    assert!(engine.drain_packets(32).is_empty());
    assert!(engine.poll().is_none());
    assert!(matches!(
        engine.command(MediaCommand::Disconnect),
        Err(TakionError::InvalidPhase(_))
    ));
    engine.stop();
}
