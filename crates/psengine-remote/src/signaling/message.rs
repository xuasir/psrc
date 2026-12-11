//! 类型化会话消息与已知空字段兼容，规格见 docs/protocol/psn-signaling.md。
use crate::{RemoteError, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde::{
    ser::{SerializeMap, SerializeStruct},
    Serialize, Serializer,
};
use serde_json::Value;
use std::net::{IpAddr, SocketAddr};
use zeroize::Zeroizing;
pub const MAX_MESSAGE: usize = 65536;
pub const MAX_CANDIDATES: usize = 128;
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CandidateKind {
    Local,
    Static,
    Stun,
    Derived,
    Other(String),
}
impl CandidateKind {
    fn text(&self) -> &str {
        match self {
            Self::Local => "LOCAL",
            Self::Static => "STATIC",
            Self::Stun => "STUN",
            Self::Derived => "DERIVED",
            Self::Other(s) => s,
        }
    }
    fn parse(s: &str) -> Result<Self> {
        if s.is_empty() || s.len() > 32 {
            return Err(RemoteError::Invalid("候选类型"));
        }
        Ok(match s {
            "LOCAL" => Self::Local,
            "STATIC" => Self::Static,
            "STUN" => Self::Stun,
            "DERIVED" => Self::Derived,
            _ => Self::Other(s.into()),
        })
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub kind: CandidateKind,
    pub address: SocketAddr,
    pub mapped: SocketAddr,
}
impl Serialize for Candidate {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        let mut fields = serializer.serialize_struct("Candidate", 5)?;
        fields.serialize_field("type", self.kind.text())?;
        fields.serialize_field("addr", &self.address.ip())?;
        fields.serialize_field("mappedAddr", &self.mapped.ip())?;
        fields.serialize_field("port", &self.address.port())?;
        fields.serialize_field("mappedPort", &self.mapped.port())?;
        fields.end()
    }
}
#[derive(Clone, PartialEq, Eq)]
pub struct ConnectionDescription {
    pub sid: u16,
    pub peer_sid: u16,
    pub key: Zeroizing<[u8; 16]>,
    pub nat_type: u8,
    pub candidates: Vec<Candidate>,
    pub route_mac: Option<[u8; 6]>,
    pub peer: Option<PeerIdentity>,
    pub hashed_id: Zeroizing<[u8; 20]>,
}
impl std::fmt::Debug for ConnectionDescription {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ConnectionDescription")
            .field("sid", &self.sid)
            .field("peer_sid", &self.peer_sid)
            .field("candidates", &self.candidates.len())
            .finish()
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PeerIdentity {
    #[serde(serialize_with = "decimal_account")]
    pub account_id: u64,
    pub platform: String,
}
fn decimal_account<S: Serializer>(id: &u64, serializer: S) -> std::result::Result<S::Ok, S::Error> {
    serializer.collect_str(id)
}

// 参考报文用 {} 表示空连接和空身份；内嵌字符串的字段顺序由结构定义。
fn object_or_empty<T: Serialize, S: Serializer>(
    value: &Option<T>,
    serializer: S,
) -> std::result::Result<S::Ok, S::Error> {
    match value {
        Some(value) => value.serialize(serializer),
        None => serializer.serialize_map(Some(0))?.end(),
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Offer,
    Result,
    Accept,
    Terminate,
    Other(String),
}
impl Action {
    fn text(&self) -> &str {
        match self {
            Self::Offer => "OFFER",
            Self::Result => "RESULT",
            Self::Accept => "ACCEPT",
            Self::Terminate => "TERMINATE",
            Self::Other(s) => s,
        }
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionMessage {
    pub action: Action,
    pub request_id: u16,
    pub error: u16,
    pub connection: Option<ConnectionDescription>,
}
impl SessionMessage {
    pub fn result(request_id: u16) -> Self {
        Self {
            action: Action::Result,
            request_id,
            error: 0,
            connection: None,
        }
    }
    pub fn payload(&self) -> Result<Zeroizing<String>> {
        #[derive(Serialize)]
        #[serde(rename_all = "camelCase")]
        struct Body<'a> {
            action: &'a str,
            req_id: u16,
            error: u16,
            #[serde(serialize_with = "object_or_empty")]
            conn_request: Option<WireConnection<'a>>,
        }
        let body = Body {
            action: self.action.text(),
            req_id: self.request_id,
            error: self.error,
            conn_request: self
                .connection
                .as_ref()
                .map(ConnectionDescription::wire)
                .transpose()?,
        };
        let body = Zeroizing::new(
            serde_json::to_string(&body).map_err(|_| RemoteError::Invalid("会话消息JSON"))?,
        );
        let payload = Zeroizing::new(format!("ver=1.0, type=text, body={}", &*body));
        if payload.len() > MAX_MESSAGE {
            return Err(RemoteError::Invalid("会话消息超限"));
        }
        Ok(payload)
    }
    pub fn parse(payload: &str) -> Result<Self> {
        if payload.len() > MAX_MESSAGE {
            return Err(RemoteError::Invalid("会话消息超限"));
        }
        let (prefix, body) = payload
            .split_once("body=")
            .ok_or(RemoteError::Invalid("会话消息body"))?;
        if !prefix.trim().starts_with("ver=1.0, type=text,") {
            return Err(RemoteError::Invalid("会话消息版本/类型"));
        }
        let body = repair_empty_peer(body)?;
        let v: Value =
            serde_json::from_str(&body).map_err(|_| RemoteError::Invalid("会话消息JSON"))?;
        let action = match string(&v, "action")? {
            "OFFER" => Action::Offer,
            "RESULT" => Action::Result,
            "ACCEPT" => Action::Accept,
            "TERMINATE" => Action::Terminate,
            s if s.len() <= 32 => Action::Other(s.into()),
            _ => return Err(RemoteError::Invalid("会话消息action")),
        };
        let c = v["connRequest"]
            .as_object()
            .ok_or(RemoteError::Invalid("connRequest对象"))?;
        Ok(Self {
            action,
            request_id: number(&v, "reqId")?,
            error: number(&v, "error")?,
            connection: if c.is_empty() {
                None
            } else {
                Some(ConnectionDescription::parse(&v["connRequest"])?)
            },
        })
    }
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct WireConnection<'a> {
    sid: u16,
    peer_sid: u16,
    skey: String,
    nat_type: u8,
    candidate: &'a [Candidate],
    default_route_mac_addr: String,
    #[serde(serialize_with = "object_or_empty")]
    local_peer_addr: Option<&'a PeerIdentity>,
    local_hashed_id: String,
}
impl Drop for WireConnection<'_> {
    fn drop(&mut self) {
        use zeroize::Zeroize;
        self.skey.zeroize();
        self.local_hashed_id.zeroize();
    }
}
impl ConnectionDescription {
    pub fn validate(&self) -> Result<()> {
        if self.candidates.is_empty() || self.candidates.len() > MAX_CANDIDATES {
            return Err(RemoteError::Invalid("候选数量"));
        }
        for candidate in &self.candidates {
            CandidateKind::parse(candidate.kind.text())?;
        }
        if let Some(peer) = &self.peer {
            if peer.account_id == 0 || peer.platform.len() > 32 || peer.platform.is_empty() {
                return Err(RemoteError::Invalid("远程身份"));
            }
        }
        Ok(())
    }
    fn wire(&self) -> Result<WireConnection<'_>> {
        self.validate()?;
        Ok(WireConnection {
            sid: self.sid,
            peer_sid: self.peer_sid,
            skey: STANDARD.encode(*self.key),
            nat_type: self.nat_type,
            candidate: &self.candidates,
            default_route_mac_addr: self
                .route_mac
                .map(|v| {
                    v.iter()
                        .map(|b| format!("{b:02x}"))
                        .collect::<Vec<_>>()
                        .join(":")
                })
                .unwrap_or_default(),
            local_peer_addr: self.peer.as_ref(),
            local_hashed_id: if self.hashed_id.iter().all(|b| *b == 0) {
                String::new()
            } else {
                STANDARD.encode(*self.hashed_id)
            },
        })
    }
    fn parse(v: &Value) -> Result<Self> {
        let candidates = v["candidate"]
            .as_array()
            .ok_or(RemoteError::Invalid("候选数组"))?;
        if candidates.is_empty() || candidates.len() > MAX_CANDIDATES {
            return Err(RemoteError::Invalid("候选数量"));
        }
        let candidates = candidates
            .iter()
            .map(|c| {
                Ok(Candidate {
                    kind: CandidateKind::parse(string(c, "type")?)?,
                    address: address(c, "addr", "port")?,
                    mapped: address(c, "mappedAddr", "mappedPort")?,
                })
            })
            .collect::<Result<_>>()?;
        let mac = string(v, "defaultRouteMacAddr")?;
        let route_mac = if mac.is_empty() {
            None
        } else {
            let parts = mac
                .split(':')
                .map(|v| {
                    if v.len() == 2 {
                        u8::from_str_radix(v, 16).map_err(|_| RemoteError::Invalid("路由MAC"))
                    } else {
                        Err(RemoteError::Invalid("路由MAC"))
                    }
                })
                .collect::<Result<Vec<_>>>()?;
            Some(
                parts
                    .try_into()
                    .map_err(|_| RemoteError::Invalid("路由MAC"))?,
            )
        };
        let peer = match v.get("localPeerAddr") {
            None | Some(Value::Null) => None,
            Some(Value::Object(fields)) if fields.is_empty() => None,
            Some(peer @ Value::Object(_)) => Some(PeerIdentity {
                account_id: account(&peer["accountId"])?,
                platform: string(peer, "platform")?.into(),
            }),
            Some(_) => return Err(RemoteError::Invalid("localPeerAddr对象")),
        };
        let c = Self {
            sid: number(v, "sid")?,
            peer_sid: number(v, "peerSid")?,
            // example 将空 skey 解码到 calloc 的全零缓冲；非空值继续校验 16 字节。
            key: Zeroizing::new(base64_fixed(string(v, "skey")?, true)?),
            nat_type: number(v, "natType")?,
            candidates,
            route_mac,
            peer,
            hashed_id: Zeroizing::new(base64_fixed(string(v, "localHashedId")?, true)?),
        };
        c.validate()?;
        Ok(c)
    }
}
fn address(v: &Value, ip: &str, port: &str) -> Result<SocketAddr> {
    Ok(SocketAddr::new(
        string(v, ip)?
            .parse::<IpAddr>()
            .map_err(|_| RemoteError::Invalid("候选IP"))?,
        number(v, port)?,
    ))
}
pub(super) fn string<'a>(v: &'a Value, key: &str) -> Result<&'a str> {
    v[key].as_str().ok_or(RemoteError::Invalid("PSN字符串字段"))
}
pub(super) fn account(v: &Value) -> Result<u64> {
    let n = v
        .as_u64()
        .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
        .filter(|n| *n > 0)
        .ok_or(RemoteError::Identity)?;
    Ok(n)
}
fn number<T: TryFrom<u64>>(v: &Value, key: &str) -> Result<T> {
    v[key]
        .as_u64()
        .and_then(|n| T::try_from(n).ok())
        .ok_or(RemoteError::Invalid("信令数字字段"))
}
pub(super) fn base64_fixed<const N: usize>(s: &str, allow_empty: bool) -> Result<[u8; N]> {
    if s.is_empty() && allow_empty {
        return Ok([0; N]);
    }
    let bytes = Zeroizing::new(
        super::NOTIFICATION_BASE64
            .decode(s)
            .map_err(|_| RemoteError::Invalid("信令Base64"))?,
    );
    bytes
        .as_slice()
        .try_into()
        .map_err(|_| RemoteError::Invalid("信令Base64长度"))
}
/// 只修补字符串外的已知字段，保持字段值与转义字符串的原始内容。
fn repair_empty_peer(body: &str) -> Result<Zeroizing<String>> {
    let b = body.as_bytes();
    let mut result = Zeroizing::new(String::with_capacity(b.len() + 2));
    let (mut i, mut copied, mut repaired) = (0, 0, false);
    while i < b.len() {
        if b[i] != b'"' {
            i += 1;
            continue;
        }
        let start = i;
        i += 1;
        while i < b.len() {
            if b[i] == b'\\' {
                i += 2;
            } else if b[i] == b'"' {
                break;
            } else {
                i += 1;
            }
        }
        if i >= b.len() {
            return Err(RemoteError::Invalid("会话消息字符串截断"));
        }
        let end = i + 1;
        i = end;
        if &b[start..end] != b"\"localPeerAddr\"" {
            continue;
        }
        while i < b.len() && b[i].is_ascii_whitespace() {
            i += 1;
        }
        if b.get(i) != Some(&b':') {
            continue;
        }
        i += 1;
        while i < b.len() && b[i].is_ascii_whitespace() {
            i += 1;
        }
        if b.get(i) == Some(&b',') {
            if repaired {
                return Err(RemoteError::Invalid("重复空localPeerAddr"));
            }
            result.push_str(&body[copied..i]);
            result.push_str("{}");
            copied = i;
            repaired = true;
        }
    }
    result.push_str(&body[copied..]);
    Ok(result)
}
