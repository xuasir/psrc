//! Senkusha 实际消息/echo/MTU 时序，依据 docs/protocol/senkusha.md。
use super::*;
use crate::{
    protocol::*,
    wire::{probe_packet, AvPacket},
    TransportEvent,
};
pub(super) fn run(
    c: &mut TakionConnection,
    config: &ProbeConfig,
    total: Instant,
) -> Result<ProbeResult> {
    send(c, 1, Message::ProtocolRequest(vec![9]))?;
    let ack = wait_message(c, phase(config, total), |m| {
        matches!(m, Message::ProtocolAck(_))
    })?;
    if !matches!(ack, Message::ProtocolAck(Some(9))) {
        return Err(TakionError::Rejected("Senkusha 协议版本".into()));
    }
    send(
        c,
        1,
        Message::Big(Big {
            version: 9,
            session: String::new(),
            launch_spec: String::new(),
            encrypted_key: Vec::new(),
            public_key: None,
            signature: None,
        }),
    )?;
    let bang = wait_message(c, phase(config, total), |m| matches!(m, Message::Bang(_)))?;
    if !matches!(
        bang,
        Message::Bang(Bang {
            key_accepted: true,
            version_accepted: true,
            ..
        })
    ) {
        return Err(TakionError::Rejected("Senkusha BIG".into()));
    }
    let seq = send(c, 8, Message::Senkusha(SenkushaCommand::Echo(true)))?;
    c.wait_ack(seq, phase(config, total))?;
    let mut sum = Duration::ZERO;
    let mut samples = 0;
    for ping in 0..config.ping_count {
        ensure(total, c)?;
        let tag = random_tag()?;
        let packet = probe_packet(1, ping, tag, 548)?;
        let sent = Instant::now();
        c.send_raw_probe(&packet)?;
        match wait_av(c, (sent + Duration::from_secs(1)).min(total), |a| {
            echo_matches(a, 1, ping, tag)
        }) {
            Ok(_) => {
                sum += sent.elapsed();
                samples += 1;
            }
            Err(TakionError::Timeout(_)) => {}
            Err(e) => return Err(e),
        }
    }
    let seq = send(c, 8, Message::Senkusha(SenkushaCommand::Echo(false)))?;
    c.wait_ack(seq, phase(config, total))?;
    if samples == 0 {
        return Err(TakionError::Timeout("RTT 样本"));
    }
    let rtt = sum / samples as u32;
    let wait = mtu_wait(rtt);
    let overhead = if c.socket()?.peer_addr()?.is_ipv6() {
        48
    } else {
        28
    };
    let mut id = 0u32;
    let inbound = search(config.min_mtu, config.max_mtu, |candidate| {
        for _ in 0..config.candidate_attempts {
            ensure(total, c)?;
            id += 1;
            send(
                c,
                8,
                Message::Senkusha(SenkushaCommand::Mtu(MtuCommand {
                    id,
                    requested: candidate,
                    sent: None,
                    count: Some(1),
                    delay: Some(0),
                    delta: Some(0),
                })),
            )?;
            match wait_av(c, (Instant::now() + wait).min(total), |a| {
                a.header.video
                    && a.header.frame_index == id as u16
                    && a.payload.len() + a.header.payload_offset + overhead >= candidate as usize
            }) {
                Ok(_) => return Ok(true),
                Err(TakionError::Timeout(_)) => {}
                Err(e) => return Err(e),
            }
        }
        Ok(false)
    })?
    .ok_or(TakionError::Timeout("入站 MTU"))?;
    let guard = match df::DfGuard::enable(c.socket()?) {
        Ok(g) => g,
        Err(e) => {
            return Ok(ProbeResult {
                mtu_in: inbound,
                mtu_out: inbound,
                rtt,
                samples,
                df_enabled: false,
                status: ProbeStatus::Partial {
                    reason: format!("出站 DF：{e}"),
                },
            })
        }
    };
    let start = ClientMtuCommand {
        id: 1,
        requested: inbound,
        enabled: true,
        downstream: Some(inbound),
    };
    send(c, 8, Message::Senkusha(SenkushaCommand::ClientMtu(start)))?;
    wait_message(
        c,
        phase(config, total),
        |m| matches!(m,Message::Senkusha(SenkushaCommand::ClientMtu(m))if m.id==1&&m.enabled&&m.requested==inbound),
    )?;
    let outbound = search(config.min_mtu, inbound, |candidate| {
        for attempt in 0..config.candidate_attempts {
            ensure(total, c)?;
            let tag = random_tag()?;
            let packet = probe_packet(2, attempt as u16, tag, candidate as usize - overhead)?;
            match c.send_raw_probe(&packet) {
                Err(TakionError::Io(e)) if e.raw_os_error().is_some_and(is_message_too_large) => {
                    return Ok(false)
                }
                Err(e) => return Err(e),
                Ok(()) => {}
            }
            match wait_av(c, (Instant::now() + wait).min(total), |a| {
                echo_matches(a, 2, attempt as u16, tag)
                    && a.payload.len() + a.header.payload_offset + overhead >= candidate as usize
            }) {
                Ok(_) => return Ok(true),
                Err(TakionError::Timeout(_)) => {}
                Err(e) => return Err(e),
            }
        }
        Ok(false)
    })?
    .ok_or(TakionError::Timeout("出站 MTU"))?;
    let seq = send(
        c,
        8,
        Message::Senkusha(SenkushaCommand::ClientMtu(ClientMtuCommand {
            id: 2,
            requested: outbound,
            enabled: false,
            downstream: Some(inbound),
        })),
    )?;
    c.wait_ack(seq, phase(config, total))?;
    drop(guard);
    Ok(ProbeResult {
        mtu_in: inbound,
        mtu_out: outbound,
        rtt,
        samples,
        df_enabled: true,
        status: ProbeStatus::Measured,
    })
}
fn phase(config: &ProbeConfig, total: Instant) -> Instant {
    (Instant::now() + config.phase_timeout).min(total)
}
fn ensure(total: Instant, c: &TakionConnection) -> Result<()> {
    if c.cancellation().is_cancelled() {
        return Err(TakionError::Cancelled);
    }
    if Instant::now() >= total {
        return Err(TakionError::Timeout("探测总截止时间"));
    }
    Ok(())
}
fn random_tag() -> Result<u32> {
    let mut b = [0; 4];
    getrandom::getrandom(&mut b).map_err(|_| psengine_crypto::CryptoError::RandomUnavailable)?;
    Ok(u32::from_be_bytes(b))
}
fn echo_matches(a: &AvPacket, frame: u16, unit: u16, tag: u32) -> bool {
    !a.header.video
        && a.header.codec == 255
        && a.header.frame_index == frame
        && a.header.unit == unit
        && a.payload.get(4..8) == Some(tag.to_be_bytes().as_slice())
}
fn send(c: &mut TakionConnection, channel: u16, m: Message) -> Result<u32> {
    Ok(c.send_data(channel, 0, &m.encode()?)?.1)
}
fn wait_message(
    c: &mut TakionConnection,
    deadline: Instant,
    predicate: impl Fn(&Message) -> bool,
) -> Result<Message> {
    loop {
        if let TransportEvent::Data(data) = c.next_event(deadline)? {
            if data.kind != 0 {
                continue;
            }
            let message = Message::decode(&data.payload)?;
            if let Message::Disconnect { reason, .. } = message {
                return Err(TakionError::Rejected(reason));
            }
            if predicate(&message) {
                return Ok(message);
            }
        }
    }
}
fn wait_av(
    c: &mut TakionConnection,
    deadline: Instant,
    predicate: impl Fn(&AvPacket) -> bool,
) -> Result<AvPacket> {
    loop {
        match c.next_event(deadline)? {
            TransportEvent::Av(a) if predicate(&a) => return Ok(a),
            TransportEvent::Data(d) if d.kind == 0 => {
                if let Message::Disconnect { reason, .. } = Message::decode(&d.payload)? {
                    return Err(TakionError::Rejected(reason));
                }
            }
            _ => {}
        }
    }
}
fn search(min: u32, max: u32, mut test: impl FnMut(u32) -> Result<bool>) -> Result<Option<u32>> {
    if test(max)? {
        return Ok(Some(max));
    }
    let mut lo = min;
    let mut hi = max - 1;
    let mut best = None;
    while lo <= hi {
        let mid = lo + (hi - lo).div_ceil(2);
        if test(mid)? {
            best = Some(mid);
            lo = mid + 1;
        } else {
            hi = mid - 1;
        }
    }
    Ok(best)
}
#[cfg(unix)]
fn is_message_too_large(code: i32) -> bool {
    code == libc::EMSGSIZE
}
#[cfg(windows)]
fn is_message_too_large(code: i32) -> bool {
    code == 10040
}
#[cfg(not(any(unix, windows)))]
fn is_message_too_large(_: i32) -> bool {
    false
}
