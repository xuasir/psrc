//! ctrl HTTP、二进制帧与双向 counter，规格见 docs/protocol/ctrl.md。
use crate::{
    session::{authority, decode_key, protocol, version},
    ControlProtocolError,
};
use app_core::RemotePlayProtocolProfile as Profile;
use base64::{engine::general_purpose::STANDARD, Engine};
use psengine_crypto::{RegistrationCipherFamily as Family, SessionCipher};
use zeroize::Zeroizing;

pub const CONTROL_FRAME_MAX_PAYLOAD: usize = 64 * 1024;
pub struct ControlHandshakeInput<'a> {
    pub host: &'a str,
    pub port: u16,
    pub profile: Profile,
    pub regist_key: &'a str,
    pub morning: &'a str,
    pub nonce: [u8; 16],
    pub device_id: [u8; 32],
    pub streaming_type: u32,
}
pub struct ControlHandshake {
    pub header: Zeroizing<String>,
    pub codec: ControlFrameCodec,
}
pub struct ControlFrameCodec {
    cipher: SessionCipher,
    local_counter: u64,
    remote_counter: u64,
    remote: bool,
}
impl std::fmt::Debug for ControlFrameCodec {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ControlFrameCodec([REDACTED])")
    }
}

pub fn build_control_handshake(
    input: ControlHandshakeInput<'_>,
) -> Result<ControlHandshake, ControlProtocolError> {
    let host = authority(input.host, input.port)?;
    if !(1..=3).contains(&input.streaming_type) {
        return Err(ControlProtocolError::InvalidRequest(
            "需要有效 streaming type".into(),
        ));
    }
    let key = decode_key(input.regist_key, false)?;
    let mut auth = Zeroizing::new([0; 16]);
    auth[..key.len()].copy_from_slice(&key);
    let morning = decode_key(input.morning, true)?;
    let family = match input.profile {
        Profile::Ps4V8 | Profile::Ps4V9 => Family::Ps4Legacy,
        Profile::Ps4V10 => Family::Ps4Modern,
        Profile::Ps5V1 => Family::Ps5,
    };
    let cipher = SessionCipher::new(
        family,
        input.nonce,
        morning.as_slice().try_into().expect("validated 16 bytes"),
    );
    let encrypt = |counter, bytes: &[u8]| STANDARD.encode(cipher.encrypt(counter, bytes));
    let path = match input.profile {
        Profile::Ps4V8 | Profile::Ps4V9 => "/sce/rp/session/ctrl",
        Profile::Ps4V10 => "/sie/ps4/rp/sess/ctrl",
        Profile::Ps5V1 => "/sie/ps5/rp/sess/ctrl",
    };
    let mut header = Zeroizing::new(format!("GET {path} HTTP/1.1\r\nHost: {host}\r\nUser-Agent: remoteplay Windows\r\nConnection: keep-alive\r\nContent-Length: 0\r\nRP-Auth: {}\r\nRP-Version: {}\r\nRP-Did: {}\r\nRP-ControllerType: 3\r\nRP-ClientType: 11\r\nRP-OSType: {}\r\nRP-ConPath: 1\r\n", encrypt(0, &*auth), version(input.profile), encrypt(1, &input.device_id), encrypt(2, b"Win10.0.0\0")));
    let mut local_counter = 3;
    if input.profile == Profile::Ps5V1 {
        header.push_str("RP-PadProcNo: 3\r\n");
    }
    if matches!(input.profile, Profile::Ps4V10 | Profile::Ps5V1) {
        header.push_str(&format!("RP-StartBitrate: {}\r\n", encrypt(3, &[0; 4])));
        local_counter += 1;
    }
    if input.profile == Profile::Ps5V1 {
        header.push_str(&format!(
            "RP-StreamingType: {}\r\n",
            encrypt(4, &input.streaming_type.to_le_bytes())
        ));
        local_counter += 1;
    }
    header.push_str("\r\n");
    Ok(ControlHandshake {
        header,
        codec: ControlFrameCodec {
            cipher,
            local_counter,
            remote_counter: 0,
            remote: false,
        },
    })
}
impl ControlFrameCodec {
    pub fn complete_remote_handshake(
        &mut self,
        profile: Profile,
    ) -> Result<(), ControlProtocolError> {
        if self.remote {
            return Err(protocol("远程握手计数已提交"));
        }
        if profile == Profile::Ps5V1 {
            self.local_counter = self
                .local_counter
                .checked_add(1)
                .ok_or_else(|| protocol("控制发送 counter 耗尽"))?;
        }
        self.remote = true;
        Ok(())
    }
    pub fn counters(&self) -> (u64, u64) {
        (self.local_counter, self.remote_counter)
    }
    pub fn encode(&mut self, kind: u16, payload: &[u8]) -> Result<Vec<u8>, ControlProtocolError> {
        self.encode_at(kind, payload, self.local_counter)
    }
    pub fn encode_login_pin(&mut self, pin: &[u8]) -> Result<Vec<u8>, ControlProtocolError> {
        if pin.len() != 4 || !pin.iter().all(u8::is_ascii_digit) {
            return Err(ControlProtocolError::InvalidRequest(
                "登录 PIN 需要4个 ASCII 数字".into(),
            ));
        }
        // 远程PIN复用当前计数前一项的IV，随后仍提交一次发送计数。
        let counter = if self.remote {
            self.local_counter
                .checked_sub(1)
                .ok_or_else(|| protocol("远程PIN计数缺失"))?
        } else {
            self.local_counter
        };
        self.encode_at(0x8004, pin, counter)
    }
    fn encode_at(
        &mut self,
        kind: u16,
        payload: &[u8],
        counter: u64,
    ) -> Result<Vec<u8>, ControlProtocolError> {
        if payload.len() > CONTROL_FRAME_MAX_PAYLOAD {
            return Err(ControlProtocolError::InvalidRequest(
                "控制帧 payload 超长".into(),
            ));
        }
        let mut frame = Vec::with_capacity(8 + payload.len());
        frame.extend_from_slice(&(payload.len() as u32).to_be_bytes());
        frame.extend_from_slice(&kind.to_be_bytes());
        frame.extend_from_slice(&[0; 2]);
        if !payload.is_empty() {
            let next = self
                .local_counter
                .checked_add(1)
                .ok_or_else(|| protocol("控制发送 counter 耗尽"))?;
            frame.extend(self.cipher.encrypt(counter, payload));
            self.local_counter = next;
        }
        Ok(frame)
    }
    pub fn decrypt(&mut self, payload: &[u8]) -> Result<Zeroizing<Vec<u8>>, ControlProtocolError> {
        if payload.is_empty() {
            return Ok(Zeroizing::new(Vec::new()));
        }
        let next = self
            .remote_counter
            .checked_add(1)
            .ok_or_else(|| protocol("控制接收 counter 耗尽"))?;
        let plaintext = self.cipher.decrypt(self.remote_counter, payload);
        self.remote_counter = next;
        Ok(plaintext)
    }
    pub fn server_type(&mut self, encoded: &str) -> Result<u8, ControlProtocolError> {
        let bytes = STANDARD
            .decode(encoded)
            .map_err(|_| protocol("RP-Server-Type Base64 无效"))?;
        if bytes.len() != 16 {
            return Err(protocol("RP-Server-Type 需要16字节"));
        }
        let plaintext = self.decrypt(&bytes)?;
        if plaintext[0] > 2 {
            return Err(protocol("RP-Server-Type 无效"));
        }
        Ok(plaintext[0])
    }
}

#[derive(Default)]
pub struct ControlFrameDecoder {
    buffer: Vec<u8>,
}
pub struct ControlFrame {
    pub kind: u16,
    pub payload: Vec<u8>,
}
impl ControlFrameDecoder {
    pub fn push(&mut self, bytes: &[u8]) -> Result<(), ControlProtocolError> {
        if self.buffer.len() + bytes.len() > CONTROL_FRAME_MAX_PAYLOAD + 8 + 4096 {
            return Err(protocol("控制接收缓冲超长"));
        }
        self.buffer.extend_from_slice(bytes);
        Ok(())
    }
    pub fn has_partial_frame(&self) -> bool {
        !self.buffer.is_empty()
    }
    pub fn next_frame(&mut self) -> Result<Option<ControlFrame>, ControlProtocolError> {
        if self.buffer.len() < 8 {
            return Ok(None);
        }
        let length = u32::from_be_bytes(self.buffer[..4].try_into().unwrap()) as usize;
        if length > CONTROL_FRAME_MAX_PAYLOAD || self.buffer[6..8] != [0, 0] {
            return Err(protocol("控制帧长度或保留字段无效"));
        }
        if self.buffer.len() < length + 8 {
            return Ok(None);
        }
        let kind = u16::from_be_bytes(self.buffer[4..6].try_into().unwrap());
        let payload = self.buffer[8..length + 8].to_vec();
        self.buffer.drain(..length + 8);
        Ok(Some(ControlFrame { kind, payload }))
    }
}
