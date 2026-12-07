//! INIT/COOKIE 有限重试，依据 docs/protocol/takion.md。
use super::*;
use std::collections::VecDeque;
pub(super) fn run(
    socket: &UdpSocket,
    config: &ConnectionConfig,
    cancel: &CancellationToken,
    local: &InitParameters,
) -> Result<(InitAck, VecDeque<ReceivedDatagram>)> {
    let total = Instant::now() + config.handshake_timeout;
    let init = control_packet(0, 0, Chunk::Init, 0, &local.encode())?;
    let mut peer = None;
    let mut postponed: VecDeque<ReceivedDatagram> = VecDeque::new();
    for _ in 0..config.handshake_attempts {
        io::send(socket, cancel, &init)?;
        let deadline = (Instant::now() + config.handshake_retry).min(total);
        while Instant::now() < deadline {
            let Some(bytes) = io::receive(socket, cancel, deadline, config.io_poll)? else {
                continue;
            };
            let Ok(packet) = ControlPacket::parse(&bytes) else {
                continue;
            };
            if packet.tag != local.tag
                || packet.chunk != Chunk::InitAck
                || packet.flags != 0
                || packet.key_low != 0
                || packet.mac != [0; 4]
            {
                continue;
            }
            let Ok(ack) = InitAck::parse(packet.payload) else {
                continue;
            };
            if ack.parameters.validate_peer().is_ok() {
                peer = Some(ack);
                break;
            }
        }
        if peer.is_some() {
            break;
        }
        if Instant::now() >= total {
            break;
        }
    }
    let peer = peer.ok_or(TakionError::Timeout("INIT_ACK"))?;
    let cookie = control_packet(peer.parameters.tag, 0, Chunk::Cookie, 0, &peer.cookie)?;
    for _ in 0..config.handshake_attempts {
        if Instant::now() >= total {
            break;
        }
        io::send(socket, cancel, &cookie)?;
        let deadline = (Instant::now() + config.handshake_retry).min(total);
        while Instant::now() < deadline {
            let Some(bytes) = io::receive(socket, cancel, deadline, config.io_poll)? else {
                continue;
            };
            let Ok(packet) = ControlPacket::parse(&bytes) else {
                continue;
            };
            if packet.tag != local.tag {
                continue;
            }
            if packet.chunk == Chunk::CookieAck
                && packet.flags == 0
                && packet.payload.is_empty()
                && packet.key_low == 0
                && packet.mac == [0; 4]
            {
                return Ok((peer, postponed));
            }
            if packet.chunk == Chunk::InitAck {
                // 重复 INIT_ACK 保持当前等待截止时间，COOKIE 由有限重试统一发送。
                continue;
            }
            if matches!(packet.chunk, Chunk::Data | Chunk::Ack)
                && postponed.len() < config.postponed_limit
                && postponed.iter().map(|p| p.bytes.len()).sum::<usize>() + bytes.len()
                    <= config.event_byte_limit
            {
                postponed.push_back(ReceivedDatagram {
                    bytes,
                    at: Instant::now(),
                });
            }
        }
    }
    Err(TakionError::Timeout("COOKIE_ACK"))
}
