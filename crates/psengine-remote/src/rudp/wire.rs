//! RUDP 段与复合报文；依据 rudp.md 的线上字段。
use crate::{RemoteError as Error, Result};
pub const MAGIC: u32 = 0x244f244f;
pub const MAX_SEGMENT: usize = 4095;
pub const MAX_DATAGRAM: usize = 65507;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Init,
    InitResponse,
    Cookie,
    CookieResponse,
    Session,
    Data,
    Ack,
    SwitchAck,
    Data8,
    Data6,
    Data2,
    CompatibleData,
    Finish,
    Other(u16),
}
impl Kind {
    pub fn number(self) -> u16 {
        match self {
            Self::Init => 0x8030,
            Self::InitResponse => 0xd000,
            Self::Cookie => 0x9030,
            Self::CookieResponse => 0xa030,
            Self::Session => 0x2030,
            Self::Data => 0x0230,
            Self::Ack => 0x2430,
            Self::SwitchAck => 0x242e,
            Self::Data8 => 0x1230,
            Self::Data6 => 0x2630,
            Self::Data2 => 0x3630,
            Self::CompatibleData => 0x022f,
            Self::Finish => 0xc000,
            Self::Other(n) => n,
        }
    }
    pub fn from_number(n: u16) -> Self {
        match n {
            0x8030 => Self::Init,
            0xd000 => Self::InitResponse,
            0x9030 => Self::Cookie,
            0xa030 => Self::CookieResponse,
            0x2030 => Self::Session,
            0x0230 => Self::Data,
            0x2430 => Self::Ack,
            0x242e => Self::SwitchAck,
            0x1230 => Self::Data8,
            0x2630 => Self::Data6,
            0x3630 => Self::Data2,
            0x022f => Self::CompatibleData,
            0xc000 => Self::Finish,
            n => Self::Other(n),
        }
    }
    pub fn data_offset(self) -> Option<usize> {
        match self {
            Self::Data | Self::Data2 | Self::CompatibleData => Some(2),
            Self::Data8 => Some(8),
            Self::Data6 => Some(6),
            _ => None,
        }
    }
}
#[derive(Clone, PartialEq, Eq)]
pub struct Packet {
    pub flags: u8,
    pub kind: Kind,
    pub body: Vec<u8>,
}
impl std::fmt::Debug for Packet {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RudpPacket")
            .field("kind", &self.kind)
            .field("size", &self.body.len())
            .finish()
    }
}
impl Packet {
    pub fn new(kind: Kind, body: Vec<u8>) -> Self {
        Self {
            flags: 12,
            kind,
            body,
        }
    }
    pub fn validate(&self) -> Result<()> {
        if self.flags > 15 || self.body.len() > MAX_SEGMENT - 8 {
            return Err(Error::Invalid("RUDP 段长度"));
        }
        let min = match self.kind {
            Kind::Init | Kind::Cookie => 14,
            Kind::InitResponse => 8,
            Kind::CookieResponse => 2,
            Kind::Session | Kind::SwitchAck => 4,
            Kind::Ack => 6,
            kind => kind.data_offset().unwrap_or(0),
        };
        if self.body.len() < min {
            return Err(Error::Invalid("RUDP body 截断"));
        }
        if matches!(self.kind, Kind::Init | Kind::Cookie)
            && (self.body[2..8] != [0x0b, 1, 1, 0, 1, 0] || self.body[12..14] != [5, 0x82])
        {
            return Err(Error::Invalid("RUDP握手固定字段"));
        }
        if self.kind == Kind::Ack && self.body[4..6] != [0, 0x92] {
            return Err(Error::Invalid("RUDP ACK固定字段"));
        }
        Ok(())
    }
    /// 持续 ctrl 按高字节识别承载类型，每段独立验证。
    pub(super) fn prepare_control_segment(&mut self) -> Result<()> {
        if self.flags != 12 {
            return self.validate();
        }
        let subtype = self.kind.number().to_be_bytes()[0];
        let len = self.body.len();
        if subtype == 0x24 {
            if len < 4 {
                return Err(Error::Invalid("RUDP ACK边界截断"));
            }
            if self.kind != Kind::SwitchAck {
                self.kind = Kind::Ack;
            }
            return Ok(());
        }
        if !matches!(self.kind, Kind::Other(_) | Kind::Session) {
            return self.validate();
        }
        self.kind = match subtype {
            0x02 => Kind::Data,
            0x12 => Kind::Data8,
            0x26 => Kind::Data6,
            0x36 => Kind::Data2,
            0xc0 => Kind::Finish,
            // 扩展承载的前四字节后可以带一条完整控制帧；扩展前缀不提供 ACK。
            _ if len >= 12
                && self.body[10..12] == [0, 0]
                && u32::from_be_bytes(self.body[4..8].try_into().unwrap()) as usize == len - 12 =>
            {
                self.body.drain(2..4);
                Kind::Data
            }
            _ => self.kind,
        };
        self.validate()
    }
    pub fn sequence(&self) -> Option<u16> {
        self.body
            .get(..2)
            .map(|b| u16::from_be_bytes(b.try_into().unwrap()))
    }
    pub fn acknowledgment(&self) -> Option<u16> {
        if matches!(
            self.kind,
            Kind::Session | Kind::Ack | Kind::SwitchAck | Kind::Data8 | Kind::Data6 | Kind::Data2
        ) {
            self.body
                .get(2..4)
                .map(|b| u16::from_be_bytes(b.try_into().unwrap()))
        } else {
            None
        }
    }
    pub fn data(&self) -> Option<&[u8]> {
        self.kind.data_offset().and_then(|o| self.body.get(o..))
    }
    pub(super) fn is_http_companion(&self) -> bool {
        if self.flags != 0xc {
            return false;
        }
        match self.kind {
            Kind::Session => self.body.len() == 4,
            // HTTP 按类型高字节的低四位选择承载段，未知的数据族仍须报错。
            Kind::Other(number) => !matches!(number.to_be_bytes()[0] & 0x0f, 2 | 6),
            _ => false,
        }
    }
    pub fn init(kind: Kind, sequence: u16, header: u32, cookie: &[u8]) -> Result<Self> {
        if !matches!(kind, Kind::Init | Kind::Cookie) {
            return Err(Error::Invalid("握手类型"));
        }
        let mut body = sequence.to_be_bytes().to_vec();
        body.extend([0x0b, 1, 1, 0, 1, 0]);
        body.extend(header.to_be_bytes());
        body.extend([5, 0x82]);
        body.extend(cookie);
        let p = Self::new(kind, body);
        p.validate()?;
        Ok(p)
    }
    pub fn data_packet(sequence: u16, bytes: &[u8]) -> Result<Self> {
        let mut body = sequence.to_be_bytes().to_vec();
        body.extend(bytes);
        let p = Self::new(Kind::Data, body);
        p.validate()?;
        Ok(p)
    }
    pub fn ack(local_next: u16, remote_next: u16) -> Self {
        let mut b = local_next.to_be_bytes().to_vec();
        b.extend(remote_next.to_be_bytes());
        b.extend([0, 0x92]);
        Self::new(Kind::Ack, b)
    }
    pub fn session(sequence: u16, remote_next: u16, bytes: &[u8]) -> Result<Vec<Self>> {
        let mut b = sequence.to_be_bytes().to_vec();
        b.extend(remote_next.to_be_bytes());
        Ok(vec![
            Self::new(Kind::Session, b),
            Self::data_packet(sequence, bytes)?,
        ])
    }
    pub fn switch(sequence: u16, random: [u8; 16]) -> Self {
        let mut b = sequence.to_be_bytes().to_vec();
        b.extend([0, 0, 0, 0x10, 0, 0x0d, 0, 0]);
        b.extend(random);
        Self::new(Kind::Data, b)
    }
}
pub fn encode(packets: &[Packet]) -> Result<Vec<u8>> {
    if packets.is_empty() || packets.len() > 64 {
        return Err(Error::Invalid("RUDP 段数量"));
    }
    let size = packets.iter().try_fold(0usize, |n, p| {
        p.validate()?;
        n.checked_add(8 + p.body.len())
            .ok_or(Error::Invalid("RUDP 长度溢出"))
    })?;
    if size > MAX_DATAGRAM {
        return Err(Error::Invalid("RUDP UDP超限"));
    }
    let mut b = Vec::with_capacity(size);
    for p in packets {
        b.extend((((p.flags as u16) << 12) | (8 + p.body.len()) as u16).to_be_bytes());
        b.extend(MAGIC.to_be_bytes());
        b.extend(p.kind.number().to_be_bytes());
        b.extend(&p.body);
    }
    Ok(b)
}
pub fn parse(bytes: &[u8]) -> Result<Vec<Packet>> {
    let packets = parse_segments(bytes)?;
    for packet in &packets {
        packet.validate()?;
    }
    Ok(packets)
}
pub(super) fn parse_segments(bytes: &[u8]) -> Result<Vec<Packet>> {
    if bytes.is_empty() || bytes.len() > MAX_DATAGRAM {
        return Err(Error::Invalid("RUDP UDP长度"));
    }
    let mut out = Vec::new();
    let mut offset = 0;
    while offset < bytes.len() {
        if out.len() >= 64 {
            return Err(Error::Invalid("RUDP 段数量"));
        }
        let h = bytes
            .get(offset..offset + 8)
            .ok_or(Error::Invalid("RUDP 头截断"))?;
        if u32::from_be_bytes(h[2..6].try_into().unwrap()) != MAGIC {
            return Err(Error::Invalid("RUDP 魔数"));
        }
        let size = u16::from_be_bytes(h[..2].try_into().unwrap()) as usize & 4095;
        if size < 8 {
            return Err(Error::Invalid("RUDP 段长度"));
        }
        let body = bytes
            .get(offset + 8..offset + size)
            .ok_or(Error::Invalid("RUDP body 截断"))?
            .to_vec();
        let p = Packet {
            flags: h[0] >> 4,
            kind: Kind::from_number(u16::from_be_bytes(h[6..8].try_into().unwrap())),
            body,
        };
        out.push(p);
        offset += size;
    }
    Ok(out)
}
