//! 控制头、建连与 ACK，依据 docs/protocol/takion.md。
use super::{invalid, packet_type, u16_at, u32_at};
use crate::{Result, MAX_DATAGRAM};
pub const CONTROL_HEADER: usize = 17;
pub const RECEIVE_WINDOW: u32 = 0x19000;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Chunk {
    Data,
    Init,
    InitAck,
    Ack,
    Cookie,
    CookieAck,
    Unknown(u8),
}
impl Chunk {
    pub fn number(self) -> u8 {
        match self {
            Self::Data => 0,
            Self::Init => 1,
            Self::InitAck => 2,
            Self::Ack => 3,
            Self::Cookie => 10,
            Self::CookieAck => 11,
            Self::Unknown(n) => n,
        }
    }
    pub fn from_number(n: u8) -> Self {
        match n {
            0 => Self::Data,
            1 => Self::Init,
            2 => Self::InitAck,
            3 => Self::Ack,
            10 => Self::Cookie,
            11 => Self::CookieAck,
            _ => Self::Unknown(n),
        }
    }
}
#[derive(Debug, Clone, Copy)]
pub struct ControlPacket<'a> {
    pub tag: u32,
    pub key_low: u32,
    pub mac: [u8; 4],
    pub chunk: Chunk,
    pub flags: u8,
    pub payload: &'a [u8],
}
impl<'a> ControlPacket<'a> {
    pub fn parse(bytes: &'a [u8]) -> Result<Self> {
        if bytes.len() < CONTROL_HEADER || bytes.len() > MAX_DATAGRAM || packet_type(bytes)? != 0 {
            return Err(invalid("控制头"));
        }
        let length = u16_at(bytes, 15) as usize;
        if length < 4 || bytes.len() != 13 + length {
            return Err(invalid("chunk 长度"));
        }
        Ok(Self {
            tag: u32_at(bytes, 1),
            key_low: u32_at(bytes, 9),
            mac: bytes[5..9].try_into().unwrap(),
            chunk: Chunk::from_number(bytes[13]),
            flags: bytes[14],
            payload: &bytes[17..],
        })
    }
}
pub fn control_packet(
    tag: u32,
    position: u64,
    chunk: Chunk,
    flags: u8,
    payload: &[u8],
) -> Result<Vec<u8>> {
    if payload.len() > MAX_DATAGRAM - CONTROL_HEADER {
        return Err(invalid("控制载荷超限"));
    }
    let mut bytes = vec![0; CONTROL_HEADER];
    bytes[1..5].copy_from_slice(&tag.to_be_bytes());
    bytes[9..13].copy_from_slice(&(position as u32).to_be_bytes());
    bytes[13] = chunk.number();
    bytes[14] = flags;
    bytes[15..17].copy_from_slice(&((payload.len() + 4) as u16).to_be_bytes());
    bytes.extend_from_slice(payload);
    Ok(bytes)
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InitParameters {
    pub tag: u32,
    pub window: u32,
    pub outbound: u16,
    pub inbound: u16,
    pub initial_sequence: u32,
}
impl InitParameters {
    pub fn client(tag: u32) -> Self {
        Self {
            tag,
            window: RECEIVE_WINDOW,
            outbound: 100,
            inbound: 100,
            initial_sequence: tag,
        }
    }
    pub fn encode(&self) -> [u8; 16] {
        let mut b = [0; 16];
        b[..4].copy_from_slice(&self.tag.to_be_bytes());
        b[4..8].copy_from_slice(&self.window.to_be_bytes());
        b[8..10].copy_from_slice(&self.outbound.to_be_bytes());
        b[10..12].copy_from_slice(&self.inbound.to_be_bytes());
        b[12..].copy_from_slice(&self.initial_sequence.to_be_bytes());
        b
    }
    pub fn parse(b: &[u8]) -> Result<Self> {
        if b.len() != 16 {
            return Err(invalid("INIT 参数长度"));
        }
        Ok(Self {
            tag: u32_at(b, 0),
            window: u32_at(b, 4),
            outbound: u16_at(b, 8),
            inbound: u16_at(b, 10),
            initial_sequence: u32_at(b, 12),
        })
    }
    pub fn validate_peer(&self) -> Result<()> {
        if self.tag == 0 || !(1..=100).contains(&self.outbound) || self.inbound < 100 {
            return Err(invalid("INIT_ACK 参数"));
        }
        Ok(())
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InitAck {
    pub parameters: InitParameters,
    pub cookie: [u8; 32],
}
impl InitAck {
    pub fn parse(b: &[u8]) -> Result<Self> {
        if b.len() != 48 {
            return Err(invalid("INIT_ACK 长度"));
        }
        Ok(Self {
            parameters: InitParameters::parse(&b[..16])?,
            cookie: b[16..].try_into().unwrap(),
        })
    }
    pub fn encode(&self) -> Vec<u8> {
        let mut b = self.parameters.encode().to_vec();
        b.extend_from_slice(&self.cookie);
        b
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Gap {
    pub start: u16,
    pub end: u16,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataAck {
    pub cumulative: u32,
    pub window: u32,
    pub gaps: Vec<Gap>,
    pub duplicates: Vec<u32>,
}
impl DataAck {
    pub fn parse(b: &[u8]) -> Result<Self> {
        if b.len() < 12 {
            return Err(invalid("ACK 头"));
        }
        let gaps = u16_at(b, 8) as usize;
        let dup = u16_at(b, 10) as usize;
        if gaps > 256 || dup > 256 || b.len() != 12 + 4 * (gaps + dup) {
            return Err(invalid("ACK 扩展长度"));
        }
        let a = Self {
            cumulative: u32_at(b, 0),
            window: u32_at(b, 4),
            gaps: (0..gaps)
                .map(|i| Gap {
                    start: u16_at(b, 12 + i * 4),
                    end: u16_at(b, 14 + i * 4),
                })
                .collect(),
            duplicates: (0..dup).map(|i| u32_at(b, 12 + 4 * gaps + i * 4)).collect(),
        };
        a.validate()?;
        Ok(a)
    }
    pub fn validate(&self) -> Result<()> {
        if self.gaps.len() > 256 || self.duplicates.len() > 256 {
            return Err(invalid("ACK 扩展超限"));
        }
        let mut last = 0;
        for g in &self.gaps {
            if g.start == 0 || g.start > g.end || g.start <= last {
                return Err(invalid("ACK gap 顺序"));
            }
            last = g.end;
        }
        Ok(())
    }
    pub fn encode(&self) -> Result<Vec<u8>> {
        self.validate()?;
        let mut b = Vec::with_capacity(12 + 4 * (self.gaps.len() + self.duplicates.len()));
        b.extend(self.cumulative.to_be_bytes());
        b.extend(self.window.to_be_bytes());
        b.extend((self.gaps.len() as u16).to_be_bytes());
        b.extend((self.duplicates.len() as u16).to_be_bytes());
        for g in &self.gaps {
            b.extend(g.start.to_be_bytes());
            b.extend(g.end.to_be_bytes());
        }
        for d in &self.duplicates {
            b.extend(d.to_be_bytes());
        }
        Ok(b)
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataFragment {
    pub sequence: u32,
    pub channel: u16,
    pub last: bool,
    pub body: Vec<u8>,
}
impl DataFragment {
    pub fn parse(flags: u8, b: &[u8]) -> Result<Self> {
        if flags > 1 || b.len() < 8 || u16_at(b, 6) != 0 {
            return Err(invalid("DATA 头"));
        }
        Ok(Self {
            sequence: u32_at(b, 0),
            channel: u16_at(b, 4),
            last: flags == 1,
            body: b[8..].to_vec(),
        })
    }
    pub fn encode(&self) -> Vec<u8> {
        let mut b = Vec::with_capacity(8 + self.body.len());
        b.extend(self.sequence.to_be_bytes());
        b.extend(self.channel.to_be_bytes());
        b.extend([0, 0]);
        b.extend(&self.body);
        b
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ControlData {
    pub channel: u16,
    pub kind: u8,
    pub first_sequence: u32,
    pub last_sequence: u32,
    pub payload: Vec<u8>,
}
