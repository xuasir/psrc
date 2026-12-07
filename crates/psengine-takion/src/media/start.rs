//! BIG/BANG/ECDH/StreamInfo 时序，依据 docs/protocol/senkusha.md。
use super::*;
use crate::protocol::{Bang, Big, ControllerConnection};
use psengine_crypto::{random_media_handshake_key, MediaCipher, MediaDirection, MediaKeyExchange};
pub(super) fn run(
    mut connection: TakionConnection,
    options: &LaunchOptions,
    session_id: &str,
    cipher: &SessionCipher,
    policy: PeerKeyAuthentication,
    config: MediaRuntimeConfig,
    deadline: Instant,
) -> Result<MediaSession> {
    connection.set_datagram_limit(options.datagram_limit())?;
    let handshake = random_media_handshake_key()?;
    let exchange = MediaKeyExchange::random()?;
    let offer = exchange.offer(&handshake);
    let spec = options.encrypted_spec(&handshake, cipher)?;
    let big = Message::Big(Big {
        version: options.version.number(),
        session: session_id.into(),
        launch_spec: spec.to_string(),
        encrypted_key: vec![0; 4],
        public_key: Some(offer.public_key.to_vec()),
        signature: Some(offer.authentication.to_vec()),
    });
    connection.send_data(1, 0, &big.encode()?)?;
    let mut early = VecDeque::new();
    let mut early_drops = 0;
    let bang = loop {
        let event = connection.next_event(deadline)?;
        if let TransportEvent::Data(d) = &event {
            if d.kind == 0 {
                match Message::decode(&d.payload)? {
                    Message::Bang(b) => break b,
                    Message::Disconnect { reason, .. } => {
                        return Err(TakionError::Rejected(reason))
                    }
                    _ => return Err(TakionError::InvalidPacket("等待 BANG 的控制消息")),
                }
            }
        }
        if !matches!(event, TransportEvent::Acknowledged(_)) {
            return Err(TakionError::InvalidPacket("等待 BANG 的包类型"));
        }
    };
    let Bang {
        key_accepted,
        version_accepted,
        public_key,
        signature,
        ..
    } = bang;
    if !key_accepted || !version_accepted {
        return Err(TakionError::Rejected("媒体 BIG 版本/密钥".into()));
    }
    let public = public_key.ok_or(TakionError::InvalidPacket("BANG 公钥"))?;
    let signature = signature.ok_or(TakionError::InvalidPacket("BANG 签名"))?;
    let secret = exchange.derive_shared(&public, &signature, &handshake, policy)?;
    connection.install_crypto(
        MediaCipher::new(MediaDirection::ClientToHost, &handshake, &secret),
        MediaCipher::new(MediaDirection::HostToClient, &handshake, &secret),
    )?;
    let info = loop {
        let event = connection.next_event(deadline)?;
        if let TransportEvent::Data(d) = &event {
            if d.kind == 0 {
                match Message::decode(&d.payload)? {
                    Message::StreamInfo(info) => break info,
                    Message::Disconnect { reason, .. } => {
                        return Err(TakionError::Rejected(reason))
                    }
                    Message::Heartbeat => continue,
                    _ => {}
                }
            }
        }
        if let Some(event) = early_event(event)? {
            hold(&mut early, &mut early_drops, &config, event)?;
        }
    };
    let audio = info.validate_media()?;
    connection.send_data(9, 0, &Message::StreamInfoAck.encode()?)?;
    connection.send_data(
        1,
        0,
        &Message::Controller(ControllerConnection {
            id: None,
            connected: Some(true),
            kind: Some(if options.dualsense { 6 } else { 2 }),
        })
        .encode()?,
    )?;
    connection.send_data(
        1,
        0,
        &Message::StreamInfo(StreamInfo::input_audio()).encode()?,
    )?;
    // 接收媒体时持续消费，避免协商 ACK 等待占满事件队列。
    while connection.has_pending_data() {
        let event = connection.next_event(deadline)?;
        if let Some(event) = early_event(event)? {
            hold(&mut early, &mut early_drops, &config, event)?;
        }
    }
    let now = Instant::now();
    Ok(MediaSession {
        connection,
        stream_info: info,
        audio,
        config: config.clone(),
        early,
        early_drops,
        last_receive: now,
        next_heartbeat: now + config.heartbeat,
        closed: false,
    })
}
fn hold(
    early: &mut VecDeque<MediaEvent>,
    drops: &mut u64,
    config: &MediaRuntimeConfig,
    event: MediaEvent,
) -> Result<()> {
    let size = super::engine::packet_size(&event);
    while early.len() >= config.early_packet_limit
        || early.iter().map(super::engine::packet_size).sum::<usize>() + size
            > config.early_byte_limit
    {
        // AV 可在启动时丢弃并计数；可靠控制事件占用完整的交付预算。
        if let Some(index) = early.iter().position(|e| matches!(e, MediaEvent::Av(_))) {
            early.remove(index);
            *drops = drops.saturating_add(1);
        } else if matches!(event, MediaEvent::Av(_)) {
            *drops = drops.saturating_add(1);
            return Ok(());
        } else {
            return Err(TakionError::Backpressure);
        }
    }
    early.push_back(event);
    Ok(())
}
fn early_event(event: TransportEvent) -> Result<Option<MediaEvent>> {
    Ok(match event {
        TransportEvent::Acknowledged(_) => None,
        TransportEvent::Av(a) => Some(MediaEvent::Av(a)),
        TransportEvent::Congestion(c) => Some(MediaEvent::Congestion(c)),
        TransportEvent::Feedback(f) => Some(MediaEvent::Feedback(f)),
        TransportEvent::Data(d) if d.kind != 0 => Some(MediaEvent::Control(d)),
        TransportEvent::Data(d) => {
            let m = Message::decode(&d.payload)?;
            if let Message::Disconnect { reason, .. } = m {
                return Err(TakionError::Rejected(reason));
            }
            Some(MediaEvent::Message(m))
        }
    })
}
