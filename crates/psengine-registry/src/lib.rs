mod credentials;
mod crypto;
mod engine;
mod model;
mod parse;
mod placeholder;
mod preparation;
mod prepare;
pub mod remote;
mod transport;
pub use crypto::RpRegistrationCryptoProvider;
pub use transport::{RegistrationNetworkConfig, TcpLanRegistrationTransport};

pub use credentials::{AccountId, OnlineId, PairingPin};
pub use preparation::*;

pub use engine::StatefulRegistrationEngine;
pub use parse::{parse_lan_response_artifact, parse_response_envelope_from_header_text};
pub(crate) use prepare::build_lan_prepare_with_provider;
pub(crate) use prepare::{build_lan_prepare, pseudo_hex};

pub use model::*;
#[cfg(test)]
pub(crate) use placeholder::seal_lan_payload_frame;
pub use placeholder::{
    DefaultSimulatedRegistrationTransport, PlaceholderRegistrationCryptoProvider,
};

pub struct StubRegistrationEngine;

#[cfg(test)]
mod tests;
