//! 控制功能报文与状态；独立实现依据 docs/protocol/ctrl.md。
mod model;
use crate::{session::protocol, ControlProtocolError};
use app_core::RemotePlayProtocolProfile as Profile;
use base64::{engine::general_purpose::STANDARD, Engine};
pub use model::*;

pub struct ControlProtocolState {
    context: ControlSessionContext,
    display_candidate: bool,
    content_latched: bool,
}
impl ControlProtocolState {
    pub fn new(
        profile: Profile,
        options: ControlSessionOptions,
        server_type: Option<u8>,
        prohibited: bool,
    ) -> Self {
        Self {
            context: ControlSessionContext {
                profile,
                session_nonce: None,
                peer_address: None,
                options,
                identity: None,
                server_type,
                keyboard: ControlKeyboardState::default(),
                display_prohibited: prohibited,
                microphone_connected: false,
                microphone_muted: false,
                stream_switch_acknowledged: false,
            },
            display_candidate: false,
            content_latched: false,
        }
    }
    pub fn context(&self) -> &ControlSessionContext {
        &self.context
    }
    pub(crate) fn set_network_context(&mut self, nonce: [u8; 16], peer: std::net::SocketAddr) {
        self.context.session_nonce = Some(nonce);
        self.context.peer_address = Some(peer);
    }
    pub(crate) fn set_identity(&mut self, identity: ControlSessionIdentity) {
        self.context.identity = Some(identity);
    }
    pub(crate) fn confirm_remote_switch(&mut self) {
        self.context.stream_switch_acknowledged = true;
    }
    pub fn initial_messages(&self) -> Vec<ControlMessage> {
        feature_messages(
            self.context.options.keyboard,
            self.context.options.dualsense,
        )
    }
    pub fn command(
        &mut self,
        command: &ControlCommand,
    ) -> Result<(Vec<ControlMessage>, ControlEvent), ControlProtocolError> {
        command.validate(&self.context)?;
        let (messages, event) = match command {
            ControlCommand::EnableFeatures {
                keyboard,
                dualsense,
            } => {
                self.context.options.keyboard = *keyboard;
                self.context.options.dualsense = *dualsense;
                self.context.microphone_muted = false;
                let mut messages = feature_messages(*keyboard, *dualsense);
                if !keyboard {
                    messages.push(message(0x20, vec![0]));
                }
                (
                    messages,
                    ControlEvent::FeaturesEnabled {
                        keyboard: *keyboard,
                        dualsense: *dualsense,
                    },
                )
            }
            ControlCommand::SetKeyboardEnabled(enabled) => {
                let mut messages = if *enabled {
                    keyboard_messages()
                } else {
                    Vec::new()
                };
                if !enabled {
                    messages.push(message(0x20, vec![0]));
                }
                self.context.options.keyboard = *enabled;
                (messages, ControlEvent::KeyboardEnabled(*enabled))
            }
            ControlCommand::SetKeyboardText(text) => {
                let next = self
                    .context
                    .keyboard
                    .submitted_counter
                    .checked_add(1)
                    .ok_or_else(|| protocol("键盘文本计数耗尽"))?;
                let mut bytes = vec![0; 36];
                bytes[..4].copy_from_slice(&next.to_be_bytes());
                let length = (text.len() as u32).to_be_bytes();
                bytes[4..8].copy_from_slice(&length);
                bytes[32..36].copy_from_slice(&length);
                bytes.extend_from_slice(text.as_bytes());
                self.context.keyboard.submitted_counter = next;
                (
                    vec![message(0x23, bytes)],
                    ControlEvent::KeyboardTextSubmitted { counter: next },
                )
            }
            ControlCommand::CloseKeyboard { accept } => (
                vec![message(0x25, u32::from(!accept).to_be_bytes().to_vec())],
                ControlEvent::KeyboardCloseSubmitted { accept: *accept },
            ),
            ControlCommand::ConnectMicrophone => {
                self.context.microphone_connected = true;
                (
                    vec![message(0x30, vec![0; 2])],
                    ControlEvent::MicrophoneConnected,
                )
            }
            ControlCommand::SetMicrophoneMuted(muted) => {
                self.context.microphone_muted = *muted;
                (
                    vec![microphone_message(*muted)],
                    ControlEvent::MicrophoneMuted(*muted),
                )
            }
            ControlCommand::GoHome => {
                let mut payload = vec![0; 16];
                payload[1] = 0xff;
                (vec![message(0x14, payload)], ControlEvent::HomeSubmitted)
            }
            ControlCommand::Standby => (
                vec![message(0x50, Vec::new())],
                ControlEvent::StandbySubmitted,
            ),
        };
        Ok((messages, event))
    }
    pub fn receive(
        &mut self,
        kind: u16,
        payload: &[u8],
    ) -> Result<Option<ControlEvent>, ControlProtocolError> {
        let event = match kind {
            0x21 => {
                let text = text_payload(payload, 32, 28)?;
                self.context.keyboard.open = true;
                self.context.keyboard.text = text.clone();
                self.context.keyboard.response_counter = None;
                ControlEvent::KeyboardOpened { text }
            }
            0x24 => {
                let text = text_payload(payload, 40, 8)?;
                let counter = u32::from_be_bytes(payload[..4].try_into().unwrap());
                self.context.keyboard.text = text.clone();
                self.context.keyboard.response_counter = Some(counter);
                ControlEvent::KeyboardTextChanged { counter, text }
            }
            0x22 => {
                self.context.keyboard.open = false;
                self.context.keyboard.text.clear();
                self.context.keyboard.response_counter = None;
                ControlEvent::KeyboardClosed
            }
            0x1 => {
                let value = *payload
                    .first()
                    .ok_or_else(|| protocol("显示通知 A 需要1字节"))?;
                if value == 1 {
                    self.display_candidate = true;
                    return Ok(None);
                }
                if value != 0 || self.content_latched {
                    return Ok(None);
                }
                self.display_candidate = false;
                self.context.display_prohibited = false;
                ControlEvent::DisplayProhibited(false)
            }
            0x16 => {
                if payload.len() < 2 {
                    return Err(protocol("显示通知 B 需要2字节"));
                }
                if payload[..2] == [1, 0xff] {
                    self.content_latched = false;
                    return Ok(None);
                }
                if !self.display_candidate || self.content_latched {
                    return Ok(None);
                }
                self.content_latched = true;
                self.context.display_prohibited = true;
                ControlEvent::DisplayProhibited(true)
            }
            0x34 => {
                if self.context.stream_switch_acknowledged {
                    return Ok(None);
                }
                self.context.stream_switch_acknowledged = true;
                ControlEvent::StreamSwitchAcknowledged
            }
            _ => return Ok(None),
        };
        Ok(Some(event))
    }
}
fn message(kind: u16, payload: Vec<u8>) -> ControlMessage {
    ControlMessage { kind, payload }
}
fn microphone_message(muted: bool) -> ControlMessage {
    message(0x36, vec![0, 1, u8::from(!muted), 0x59])
}
fn keyboard_messages() -> Vec<ControlMessage> {
    vec![
        message(0xd, vec![0, 0, 0, 1, 0, 0, 5, 0xae, 0, 0, 0, 0, 0, 0, 0, 0]),
        message(0x20, vec![1]),
    ]
}
fn feature_messages(keyboard: bool, dualsense: bool) -> Vec<ControlMessage> {
    let mut messages = Vec::new();
    if dualsense {
        messages.push(message(0x13, vec![0, 0x40, 0]));
        messages.push(message(
            0x11,
            vec![
                0xa0, 0xab, 0x51, 0xbd, 0xd1, 0x7e, 0, 0, 0xff, 0xff, 0xff, 0xff, 0xff, 0, 0, 0,
            ],
        ));
    }
    if keyboard {
        messages.extend(keyboard_messages());
    }
    messages.extend([
        microphone_message(false),
        microphone_message(false),
        message(0x910, vec![0; 4]),
    ]);
    messages
}
fn text_payload(
    payload: &[u8],
    header_size: usize,
    length_offset: usize,
) -> Result<String, ControlProtocolError> {
    if payload.len() < header_size {
        return Err(protocol("键盘报文头截断"));
    }
    let length = u32::from_be_bytes(
        payload[length_offset..length_offset + 4]
            .try_into()
            .unwrap(),
    ) as usize;
    if length > CONTROL_KEYBOARD_MAX_TEXT || payload.len() != header_size + length {
        return Err(protocol("键盘文本长度无效"));
    }
    let text = std::str::from_utf8(&payload[header_size..])
        .map_err(|_| protocol("键盘文本 UTF-8 无效"))?;
    if text.contains('\0') {
        return Err(protocol("键盘文本包含 NUL"));
    }
    Ok(text.into())
}
pub(crate) fn fallback_identity() -> Result<ControlSessionIdentity, ControlProtocolError> {
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|_| ControlProtocolError::Unavailable)?
        .as_secs();
    let mut prefix = seconds.to_string();
    prefix.truncate(14);
    let mut random = [0; 48];
    getrandom::getrandom(&mut random).map_err(|_| ControlProtocolError::Unavailable)?;
    prefix.push_str(&STANDARD.encode(random));
    Ok(ControlSessionIdentity {
        value: prefix,
        source: SessionIdentitySource::Fallback,
    })
}
pub(crate) fn host_identity(
    payload: &[u8],
) -> Result<ControlSessionIdentity, ControlProtocolError> {
    if !(25..=79).contains(&payload.len()) || !payload[1..].iter().all(u8::is_ascii_alphanumeric) {
        return Err(protocol("主机会话 ID 长度或字符无效"));
    }
    Ok(ControlSessionIdentity {
        value: String::from_utf8(payload[1..].to_vec()).unwrap(),
        source: SessionIdentitySource::Host,
    })
}
