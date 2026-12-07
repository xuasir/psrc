mod config;
mod direct;
mod packet;
mod parser;
mod poller;
mod readiness;
mod scanner;
mod stub;
mod wakeup;
pub use direct::{prepare_direct_host, DirectHostPreparationError, DirectHostPreparationEvent};
pub use poller::{spawn_discovery_poller, DiscoverySnapshot};
pub use readiness::{probe_power_state, probe_ready, probe_ready_targets};

pub use config::{DiscoveryConfig, DiscoveryTarget};
pub use packet::{encode_search_packet, encode_wakeup_packet, DiscoveryProtocol, WakeupCredential};
pub use parser::{
    parse_ddp_response, parse_ddp_response_envelope, parse_ddp_response_from,
    parse_ddp_response_payload, DdpHost, DdpPowerState, DdpResponseEnvelope,
    MAX_DDP_RESPONSE_BYTES,
};
pub use scanner::{
    DiscoveryCancellation, HostDiscoveryError, HostDiscoveryScanner,
    LanBroadcastHostDiscoveryScanner,
};
pub use stub::StubAlternatingHostDiscoveryScanner;
pub use wakeup::{send_wakeup, send_wakeup_from, WakeupReceipt, WakeupRequest};

#[cfg(test)]
mod tests;
