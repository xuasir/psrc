//! 直连使用实时 DDP 事实准备主机；规格见 docs/protocol/discovery.md。
use crate::{
    readiness::probe_power_state_targets, send_wakeup, DdpPowerState, DiscoveryCancellation,
    DiscoveryProtocol, DiscoveryTarget, HostDiscoveryError, WakeupCredential, WakeupRequest,
};
use std::{
    net::ToSocketAddrs,
    time::{Duration, Instant},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DirectHostPreparationEvent {
    Probed(DdpPowerState),
    WakeSubmitted,
}
#[derive(Debug, thiserror::Error)]
pub enum DirectHostPreparationError {
    #[error(transparent)]
    Discovery(#[from] HostDiscoveryError),
    #[error("主机唤醒等待就绪超时")]
    Timeout,
}
pub fn prepare_direct_host(
    address: &app_core::HostAddress,
    protocol: DiscoveryProtocol,
    registration_key: &str,
    deadline: Instant,
    cancellation: &DiscoveryCancellation,
    progress: &dyn Fn(DirectHostPreparationEvent),
) -> Result<DdpPowerState, DirectHostPreparationError> {
    check(deadline, cancellation)?;
    let targets = (address.as_str(), protocol.port())
        .to_socket_addrs()
        .map_err(|error| HostDiscoveryError::Network(error.to_string()))?
        .take(16)
        .map(|address| DiscoveryTarget::new(address, protocol))
        .collect::<Vec<_>>();
    prepare_targets(&targets, registration_key, deadline, cancellation, progress)
}
fn prepare_targets(
    targets: &[DiscoveryTarget],
    registration_key: &str,
    deadline: Instant,
    cancellation: &DiscoveryCancellation,
    progress: &dyn Fn(DirectHostPreparationEvent),
) -> Result<DdpPowerState, DirectHostPreparationError> {
    check(deadline, cancellation)?;
    let state = match probe_power_state_targets(targets, cancellation) {
        Ok(state) => state,
        Err(HostDiscoveryError::Cancelled) => return Err(HostDiscoveryError::Cancelled.into()),
        // 手工地址可能通过转发直达 TCP；未知 DDP 继续既有会话传输。
        Err(_) => DdpPowerState::Unknown,
    };
    check(deadline, cancellation)?;
    progress(DirectHostPreparationEvent::Probed(state));
    if state != DdpPowerState::Standby {
        return Ok(state);
    }
    let credential = WakeupCredential::from_registration_key(registration_key)?;
    for target in targets {
        check(deadline, cancellation)?;
        send_wakeup(&WakeupRequest {
            target: target.clone(),
            credential,
        })?;
    }
    progress(DirectHostPreparationEvent::WakeSubmitted);
    loop {
        check(deadline, cancellation)?;
        let state = match probe_power_state_targets(targets, cancellation) {
            Ok(state) => state,
            Err(HostDiscoveryError::Cancelled) => return Err(HostDiscoveryError::Cancelled.into()),
            Err(_) => DdpPowerState::Unknown,
        };
        check(deadline, cancellation)?;
        if state == DdpPowerState::Ready {
            progress(DirectHostPreparationEvent::Probed(state));
            return Ok(state);
        }
        cancellation.wait_cancelled(
            Duration::from_millis(100).min(deadline.saturating_duration_since(Instant::now())),
        );
    }
}
fn check(
    deadline: Instant,
    cancellation: &DiscoveryCancellation,
) -> Result<(), DirectHostPreparationError> {
    if cancellation.is_cancelled() {
        return Err(HostDiscoveryError::Cancelled.into());
    }
    if Instant::now() >= deadline {
        return Err(DirectHostPreparationError::Timeout);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{net::UdpSocket, sync::Mutex};
    #[test]
    fn fresh_standby_requires_wakeup_then_ready_and_cancel_stops_before_wakeup() {
        for cancel in [false, true] {
            let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let target = DiscoveryTarget::new(socket.local_addr().unwrap(), DiscoveryProtocol::Ps5);
            let token = DiscoveryCancellation::default();
            let peer = std::thread::spawn(move || {
                let mut bytes = [0; 2048];
                let (size, client) = socket.recv_from(&mut bytes).unwrap();
                assert!(bytes[..size].starts_with(b"SRCH * HTTP/1.1\n"));
                socket.send_to(b"HTTP/1.1 620 Server Standby\nhost-id:aabbccddeeff\ndevice-discovery-protocol-version:00030010\n", client).unwrap();
                if cancel {
                    return;
                }
                let (size, _) = socket.recv_from(&mut bytes).unwrap();
                assert!(bytes[..size].starts_with(b"WAKEUP * HTTP/1.1\n"));
                assert!(std::str::from_utf8(&bytes[..size])
                    .unwrap()
                    .contains("user-credential:1\n"));
                let (size, client) = socket.recv_from(&mut bytes).unwrap();
                assert!(bytes[..size].starts_with(b"SRCH * HTTP/1.1\n"));
                socket.send_to(b"HTTP/1.1 200 OK\nhost-id:aabbccddeeff\ndevice-discovery-protocol-version:00030010\n", client).unwrap();
            });
            let events = Mutex::new(Vec::new());
            let result = prepare_targets(
                &[target],
                "3030303030303031",
                Instant::now() + Duration::from_secs(3),
                &token,
                &|event| {
                    events.lock().unwrap().push(event);
                    if cancel {
                        token.cancel();
                    }
                },
            );
            if cancel {
                assert!(matches!(
                    result,
                    Err(DirectHostPreparationError::Discovery(
                        HostDiscoveryError::Cancelled
                    ))
                ));
                assert_eq!(
                    *events.lock().unwrap(),
                    [DirectHostPreparationEvent::Probed(DdpPowerState::Standby)]
                );
            } else {
                assert_eq!(result.unwrap(), DdpPowerState::Ready);
                assert_eq!(
                    *events.lock().unwrap(),
                    [
                        DirectHostPreparationEvent::Probed(DdpPowerState::Standby),
                        DirectHostPreparationEvent::WakeSubmitted,
                        DirectHostPreparationEvent::Probed(DdpPowerState::Ready)
                    ]
                );
            }
            peer.join().unwrap();
        }
    }

    #[test]
    fn unknown_ddp_preserves_tcp_route_and_standby_wait_is_bounded() {
        let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
        let target = DiscoveryTarget::new(socket.local_addr().unwrap(), DiscoveryProtocol::Ps5);
        assert_eq!(
            prepare_targets(
                &[target],
                "3030303030303031",
                Instant::now() + Duration::from_secs(2),
                &DiscoveryCancellation::default(),
                &|_| {},
            )
            .unwrap(),
            DdpPowerState::Unknown
        );
        drop(socket);

        let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let target = DiscoveryTarget::new(socket.local_addr().unwrap(), DiscoveryProtocol::Ps5);
        let peer = std::thread::spawn(move || {
            let mut bytes = [0; 2048];
            let (size, client) = socket.recv_from(&mut bytes).unwrap();
            assert!(bytes[..size].starts_with(b"SRCH * HTTP/1.1\n"));
            socket.send_to(b"HTTP/1.1 620 Server Standby\nhost-id:aabbccddeeff\ndevice-discovery-protocol-version:00030010\n", client).unwrap();
            let (size, _) = socket.recv_from(&mut bytes).unwrap();
            assert!(bytes[..size].starts_with(b"WAKEUP * HTTP/1.1\n"));
            let (size, client) = socket.recv_from(&mut bytes).unwrap();
            assert!(bytes[..size].starts_with(b"SRCH * HTTP/1.1\n"));
            socket.send_to(b"HTTP/1.1 620 Server Standby\nhost-id:aabbccddeeff\ndevice-discovery-protocol-version:00030010\n", client).unwrap();
        });
        let started = Instant::now();
        assert!(matches!(
            prepare_targets(
                &[target],
                "3030303030303031",
                started + Duration::from_millis(850),
                &DiscoveryCancellation::default(),
                &|_| {},
            ),
            Err(DirectHostPreparationError::Timeout)
        ));
        assert!(started.elapsed() < Duration::from_secs(2));
        peer.join().unwrap();
    }
}
