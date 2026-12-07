//! 88字节候选探测报文，规格见 docs/protocol/holepunch.md。
use crate::{RemoteError, Result};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use zeroize::Zeroizing;
#[derive(Clone, PartialEq, Eq)]
pub struct ProbeIdentity {
    pub sid: u16,
    pub hashed_id: Zeroizing<[u8; 20]>,
}
impl std::fmt::Debug for ProbeIdentity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProbeIdentity")
            .field("sid", &self.sid)
            .finish()
    }
}
impl ProbeIdentity {
    pub fn random() -> Result<Self> {
        let mut bytes = Zeroizing::new([0; 22]);
        getrandom::getrandom(&mut *bytes).map_err(|_| RemoteError::Config("探测随机源"))?;
        Ok(Self {
            sid: u16::from_be_bytes([bytes[0], bytes[1]]),
            hashed_id: Zeroizing::new(bytes[2..].try_into().unwrap()),
        })
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProbeKind {
    Request,
    Response,
}
pub struct ProbePacket {
    pub kind: ProbeKind,
    pub sender: ProbeIdentity,
    pub peer: ProbeIdentity,
    pub request: [u8; 5],
    observation: [u8; 6],
}
impl ProbePacket {
    pub fn request(local: &ProbeIdentity, remote: &ProbeIdentity, id: [u8; 5]) -> Self {
        Self {
            kind: ProbeKind::Request,
            sender: local.clone(),
            peer: remote.clone(),
            request: id,
            observation: [0; 6],
        }
    }
    pub fn response(&self, source: SocketAddr) -> Result<Self> {
        if self.kind != ProbeKind::Request {
            return Err(RemoteError::Invalid("回应探测请求"));
        }
        let mut packet = Self {
            kind: ProbeKind::Response,
            sender: self.peer.clone(),
            peer: self.sender.clone(),
            request: self.request,
            observation: [0; 6],
        };
        let ip = match source.ip() {
            IpAddr::V4(ip) => ip.octets(),
            IpAddr::V6(ip) => ip.octets()[..4].try_into().unwrap(),
        };
        let mut mask = [0; 6];
        mask[..2].copy_from_slice(&packet.sender.sid.to_be_bytes());
        mask[2..4].copy_from_slice(&packet.peer.sid.to_be_bytes());
        mask[4..].copy_from_slice(&packet.sender.sid.to_be_bytes());
        for i in 0..4 {
            packet.observation[i] = mask[i] ^ ip[i];
        }
        for i in 0..2 {
            packet.observation[4 + i] = mask[4 + i] ^ source.port().to_be_bytes()[i];
        }
        Ok(packet)
    }
    pub fn encode(&self) -> [u8; 88] {
        let mut bytes = [0; 88];
        bytes[0] = if self.kind == ProbeKind::Request {
            6
        } else {
            7
        };
        bytes[4..24].copy_from_slice(&*self.sender.hashed_id);
        bytes[0x24..0x38].copy_from_slice(&*self.peer.hashed_id);
        bytes[0x44..0x46].copy_from_slice(&self.sender.sid.to_be_bytes());
        bytes[0x46..0x48].copy_from_slice(&self.peer.sid.to_be_bytes());
        bytes[0x4b..0x50].copy_from_slice(&self.request);
        bytes[0x50..0x56].copy_from_slice(&self.observation);
        bytes
    }
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        if bytes.len() != 88 {
            return Err(RemoteError::Invalid("探测包长度"));
        }
        let kind = match &bytes[..4] {
            [6, 0, 0, 0] => ProbeKind::Request,
            [7, 0, 0, 0] => ProbeKind::Response,
            _ => return Err(RemoteError::Invalid("探测类型")),
        };
        Ok(Self {
            kind,
            sender: ProbeIdentity {
                sid: u16::from_be_bytes(bytes[0x44..0x46].try_into().unwrap()),
                hashed_id: Zeroizing::new(bytes[4..24].try_into().unwrap()),
            },
            peer: ProbeIdentity {
                sid: u16::from_be_bytes(bytes[0x46..0x48].try_into().unwrap()),
                hashed_id: Zeroizing::new(bytes[0x24..0x38].try_into().unwrap()),
            },
            request: bytes[0x4b..0x50].try_into().unwrap(),
            observation: bytes[0x50..0x56].try_into().unwrap(),
        })
    }
    pub fn matches(&self, local: &ProbeIdentity, remote: &ProbeIdentity) -> bool {
        self.peer == *local && self.sender == *remote
    }
    pub fn observed_ipv4(&self) -> Option<SocketAddr> {
        if self.kind != ProbeKind::Response {
            return None;
        }
        let mut ip = self.observation[..4].to_vec();
        let mask = [self.sender.sid.to_be_bytes(), self.peer.sid.to_be_bytes()].concat();
        for i in 0..4 {
            ip[i] ^= mask[i];
        }
        let port = u16::from_be_bytes([self.observation[4], self.observation[5]]) ^ self.sender.sid;
        let address = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(ip[0], ip[1], ip[2], ip[3])), port);
        super::usable(address).then_some(address)
    }
}
