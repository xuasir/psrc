//! protobuf 类型与编解码，依据 docs/protocol/senkusha.md。
mod codec;
mod fields;
mod probe;
use crate::Result;
pub use probe::*;

#[derive(Clone, PartialEq, Eq)]
pub struct Big {
    pub version: u32,
    pub session: String,
    pub launch_spec: String,
    pub encrypted_key: Vec<u8>,
    pub public_key: Option<Vec<u8>>,
    pub signature: Option<Vec<u8>>,
}
#[derive(Clone, PartialEq, Eq)]
pub struct Bang {
    pub version: u32,
    pub token: u32,
    pub key_accepted: bool,
    pub version_accepted: bool,
    pub session: String,
    pub public_key: Option<Vec<u8>>,
    pub signature: Option<Vec<u8>>,
    pub version_text: Option<String>,
    pub extended: Option<EventCode>,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventCode {
    pub code: String,
    pub name: Option<String>,
    pub description: Option<String>,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolution {
    pub width: u32,
    pub height: u32,
    pub video_header: Vec<u8>,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioChannel {
    pub kind: u32,
    pub header: Vec<u8>,
    pub raw_pcm: Option<bool>,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamInfo {
    pub resolutions: Vec<Resolution>,
    pub audio_header: Vec<u8>,
    pub start_timeout: Option<u32>,
    pub afk_timeout: Option<u32>,
    pub disconnect_timeout: Option<u32>,
    pub congestion_interval: Option<u32>,
    pub audio_channels: Vec<AudioChannel>,
}
impl StreamInfo {
    pub fn input_audio() -> Self {
        Self {
            resolutions: Vec::new(),
            audio_header: vec![1, 16, 0, 0, 187, 128, 0, 0, 1, 224, 0, 0, 0, 1],
            start_timeout: None,
            afk_timeout: None,
            disconnect_timeout: None,
            congestion_interval: None,
            audio_channels: Vec::new(),
        }
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ControllerConnection {
    pub id: Option<i32>,
    pub connected: Option<bool>,
    pub kind: Option<u32>,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MicrophoneConnection {
    pub id: i32,
    pub connected: bool,
    pub result: Option<bool>,
}
#[derive(Clone, PartialEq)]
pub enum Message {
    Big(Big),
    Bang(Bang),
    Heartbeat,
    CorruptFrame {
        start: u32,
        end: u32,
    },
    Disconnect {
        reason: String,
        extended: Option<EventCode>,
    },
    Senkusha(SenkushaCommand),
    StreamInfo(StreamInfo),
    StreamInfoAck,
    Controller(ControllerConnection),
    IdrRequest,
    Microphone(MicrophoneConnection),
    ProtocolRequest(Vec<u32>),
    ProtocolAck(Option<u32>),
    Unknown {
        kind: u32,
        encoded: Vec<u8>,
    },
}
impl std::fmt::Debug for Message {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TakionMessage")
            .field("type", &self.kind())
            .finish()
    }
}
impl Message {
    pub fn kind(&self) -> u32 {
        match self {
            Self::Big(_) => 0,
            Self::Bang(_) => 1,
            Self::Heartbeat => 3,
            Self::CorruptFrame { .. } => 5,
            Self::Disconnect { .. } => 8,
            Self::Senkusha(_) => 12,
            Self::StreamInfo(_) => 13,
            Self::StreamInfoAck => 14,
            Self::Controller(_) => 21,
            Self::IdrRequest => 25,
            Self::Microphone(_) => 30,
            Self::ProtocolRequest(_) => 31,
            Self::ProtocolAck(_) => 32,
            Self::Unknown { kind, .. } => *kind,
        }
    }
    pub fn encode(&self) -> Result<Vec<u8>> {
        codec::encode(self)
    }
    pub fn decode(bytes: &[u8]) -> Result<Self> {
        codec::decode(bytes)
    }
}
impl std::fmt::Debug for Big {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Big([REDACTED])")
    }
}
impl std::fmt::Debug for Bang {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Bang")
            .field("version", &self.version)
            .field("key_accepted", &self.key_accepted)
            .field("version_accepted", &self.version_accepted)
            .finish()
    }
}
