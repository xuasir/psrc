//! 移动直连和重试复用共享实时主机准备，平台只消费阶段事件。
use super::{model::SessionConfig, worker::event, Session};
use psengine_discovery::{DdpPowerState, DirectHostPreparationEvent, DiscoveryProtocol};
use std::time::{Duration, Instant};

pub(super) fn prepare(
    config: &SessionConfig,
    session: &Session,
    generation: u64,
) -> Result<(), String> {
    if config.remote.is_some() {
        return Ok(());
    }
    let address = app_core::HostAddress::parse(&config.address).map_err(|e| e.to_string())?;
    let protocol = if config.profile.platform() == app_core::HostPlatform::Ps5 {
        DiscoveryProtocol::Ps5
    } else {
        DiscoveryProtocol::Ps4
    };
    psengine_discovery::prepare_direct_host(
        &address,
        protocol,
        &config.credential.rp_regist_key,
        Instant::now() + Duration::from_secs(20),
        &session.token,
        &|progress| {
            let (name, message) = match progress {
                DirectHostPreparationEvent::Probed(DdpPowerState::Standby) => {
                    ("hostStandby", "interface=ddp_probe power=standby")
                }
                DirectHostPreparationEvent::Probed(DdpPowerState::Ready) => {
                    ("hostReady", "interface=ddp_probe power=ready")
                }
                DirectHostPreparationEvent::Probed(DdpPowerState::Unknown) => {
                    ("hostUnknown", "interface=ddp_probe power=unknown")
                }
                DirectHostPreparationEvent::WakeSubmitted => {
                    ("wakeSubmitted", "interface=ddp_wake submitted=true")
                }
            };
            let _ = event(session, generation, name, message);
        },
    )
    .map_err(|e| e.to_string())?;
    event(
        session,
        generation,
        "directConnecting",
        &format!(
            "interface=session_nonce address={} port={}",
            config.address, config.session_port
        ),
    )?;
    Ok(())
}
