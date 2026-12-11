//! 控制功能接口与上下文，规格见 docs/protocol/ctrl.md。
use crate::{ControlProtocolError, CONTROL_FRAME_MAX_PAYLOAD};
use app_core::RemotePlayProtocolProfile as Profile;

pub const CONTROL_KEYBOARD_MAX_TEXT: usize = CONTROL_FRAME_MAX_PAYLOAD - 36;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ControlVideoCodec {
    #[default]
    H264,
    Hevc,
    HevcHdr,
}
impl ControlVideoCodec {
    pub fn streaming_type(self) -> u32 {
        match self {
            Self::H264 => 1,
            Self::Hevc => 2,
            Self::HevcHdr => 3,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ControlSessionOptions {
    pub video_codec: ControlVideoCodec,
    pub keyboard: bool,
    pub dualsense: bool,
    pub session_id_fallback: bool,
}
impl Default for ControlSessionOptions {
    fn default() -> Self {
        Self {
            video_codec: ControlVideoCodec::H264,
            keyboard: true,
            dualsense: true,
            session_id_fallback: true,
        }
    }
}
impl ControlSessionOptions {
    pub fn validate(&self, profile: Profile) -> Result<(), ControlProtocolError> {
        if profile != Profile::Ps5V1 && self.video_codec != ControlVideoCodec::H264 {
            return Err(ControlProtocolError::InvalidRequest(
                "PS4 编码需要 H264".into(),
            ));
        }
        Ok(())
    }
}

#[derive(Clone, PartialEq, Eq)]
pub enum ControlCommand {
    EnableFeatures { keyboard: bool, dualsense: bool },
    SetKeyboardEnabled(bool),
    SetKeyboardText(String),
    CloseKeyboard { accept: bool },
    ConnectMicrophone,
    SetMicrophoneMuted(bool),
    GoHome,
    Standby,
}
impl std::fmt::Debug for ControlCommand {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::SetKeyboardText(_) => f.write_str("SetKeyboardText([REDACTED])"),
            _ => f.write_str(match self {
                Self::EnableFeatures { .. } => "EnableFeatures",
                Self::SetKeyboardEnabled(_) => "SetKeyboardEnabled",
                Self::CloseKeyboard { .. } => "CloseKeyboard",
                Self::ConnectMicrophone => "ConnectMicrophone",
                Self::SetMicrophoneMuted(_) => "SetMicrophoneMuted",
                Self::GoHome => "GoHome",
                Self::Standby => "Standby",
                Self::SetKeyboardText(_) => unreachable!(),
            }),
        }
    }
}
impl ControlCommand {
    pub fn validate(&self, context: &ControlSessionContext) -> Result<(), ControlProtocolError> {
        if matches!(self, Self::SetKeyboardText(_) | Self::CloseKeyboard { .. })
            && (!context.options.keyboard || !context.keyboard.open)
        {
            return Err(ControlProtocolError::InvalidPhase(
                "主机打开键盘后可编辑或关闭".into(),
            ));
        }
        if let Self::SetKeyboardText(text) = self {
            if text.len() > CONTROL_KEYBOARD_MAX_TEXT || text.contains('\0') {
                return Err(ControlProtocolError::InvalidRequest(
                    "键盘文本需要有界 UTF-8 且保持有效字符".into(),
                ));
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionIdentitySource {
    Host,
    Fallback,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ControlSessionIdentity {
    pub value: String,
    pub source: SessionIdentitySource,
}
#[derive(Clone, Default, PartialEq, Eq)]
pub struct ControlKeyboardState {
    pub open: bool,
    pub text: String,
    pub submitted_counter: u32,
    pub response_counter: Option<u32>,
}
impl std::fmt::Debug for ControlKeyboardState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ControlKeyboardState")
            .field("open", &self.open)
            .field("text", &"[REDACTED]")
            .field("submitted_counter", &self.submitted_counter)
            .field("response_counter", &self.response_counter)
            .finish()
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ControlSessionContext {
    pub profile: Profile,
    pub session_nonce: Option<[u8; 16]>,
    pub peer_address: Option<std::net::SocketAddr>,
    pub identity: Option<ControlSessionIdentity>,
    pub server_type: Option<u8>,
    pub options: ControlSessionOptions,
    pub keyboard: ControlKeyboardState,
    pub display_prohibited: bool,
    pub microphone_connected: bool,
    pub microphone_muted: bool,
    pub stream_switch_acknowledged: bool,
}

#[derive(Clone, PartialEq, Eq)]
pub enum ControlEvent {
    FeaturesEnabled {
        keyboard: bool,
        dualsense: bool,
    },
    KeyboardEnabled(bool),
    KeyboardOpened {
        text: String,
    },
    KeyboardTextChanged {
        counter: u32,
        text: String,
    },
    KeyboardClosed,
    KeyboardTextSubmitted {
        counter: u32,
    },
    KeyboardCloseSubmitted {
        accept: bool,
    },
    MicrophoneConnected,
    MicrophoneMuted(bool),
    DisplayProhibited(bool),
    RemoteDataPortRequested,
    StreamSwitchAcknowledged,
    HomeSubmitted,
    StandbySubmitted,
    ProtocolWarning {
        kind: u16,
        message: String,
    },
    CommandRejected {
        command: ControlCommand,
        message: String,
    },
}
impl std::fmt::Debug for ControlEvent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ControlEvent([REDACTED])")
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct ControlMessage {
    pub kind: u16,
    pub payload: Vec<u8>,
}
impl std::fmt::Debug for ControlMessage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ControlMessage")
            .field("kind", &self.kind)
            .field("payload_size", &self.payload.len())
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ControlEventRecord {
    pub host_id: String,
    pub at: String,
    pub event: ControlEvent,
}
