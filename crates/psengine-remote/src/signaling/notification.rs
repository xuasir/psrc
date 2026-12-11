//! 推送通知类型与注册随机数据，规格见 docs/protocol/psn-signaling.md。
use super::{
    message::{account, string},
    SessionMessage, NOTIFICATION_BASE64,
};
use crate::{RemoteError, Result};
use base64::Engine;
use serde_json::Value;
use zeroize::Zeroizing;
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Member {
    pub device_id: String,
    pub platform: Option<String>,
    pub account_id: Option<u64>,
}
#[derive(Clone, PartialEq, Eq)]
pub enum NoticeKind {
    Created { online_id: Option<String> },
    MembersCreated(Vec<Member>),
    MembersDeleted(Vec<Member>),
    RegistrationData(Zeroizing<[u8; 16]>),
    Message(SessionMessage),
    Deleted,
    Other(String),
}
impl std::fmt::Debug for NoticeKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Created { .. } => "Created",
            Self::MembersCreated(_) => "MembersCreated",
            Self::MembersDeleted(_) => "MembersDeleted",
            Self::RegistrationData(_) => "RegistrationData([REDACTED])",
            Self::Message(_) => "SessionMessage([REDACTED])",
            Self::Deleted => "Deleted",
            Self::Other(_) => "Other",
        })
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub session_id: Option<String>,
    pub account_id: Option<u64>,
    pub kind: NoticeKind,
    pub(super) creation_contexts: Vec<String>,
}
impl Notice {
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        if bytes.is_empty() || bytes.len() > 65536 {
            return Err(RemoteError::Invalid("PSN通知长度"));
        }
        let v: Value =
            serde_json::from_slice(bytes).map_err(|_| RemoteError::Invalid("PSN通知JSON"))?;
        let data = &v["body"]["data"];
        let session_id = v
            .get("sessionId")
            .or_else(|| data.get("sessionId"))
            .or_else(|| data["remotePlaySessions"][0].get("sessionId"))
            .map(|v| v.as_str().ok_or(RemoteError::Invalid("通知sessionId")))
            .transpose()?
            .map(str::to_owned);
        if let Some(id) = &session_id {
            super::uuid(id)?;
        }
        let account_id = v["to"].get("accountId").map(account).transpose()?;
        let kind = match string(&v, "dataType")? {
            "psn:sessionManager:sys:remotePlaySession:created" => NoticeKind::Created {
                online_id: v["to"]["onlineId"].as_str().map(str::to_owned),
            },
            "psn:sessionManager:sys:rps:members:created" => {
                NoticeKind::MembersCreated(members(data)?)
            }
            "psn:sessionManager:sys:rps:members:deleted" => {
                NoticeKind::MembersDeleted(members(data)?)
            }
            "psn:sessionManager:sys:rps:customData1:updated" => NoticeKind::RegistrationData(
                decode_registration_data(string(data, "customData1")?)?,
            ),
            "psn:sessionManager:sys:rps:sessionMessage:created" => NoticeKind::Message(
                SessionMessage::parse(string(&data["sessionMessage"], "payload")?)?,
            ),
            "psn:sessionManager:sys:remotePlaySession:deleted" => NoticeKind::Deleted,
            s if s.len() <= 256 => NoticeKind::Other(s.into()),
            _ => return Err(RemoteError::Invalid("通知dataType")),
        };
        // 创建和成员通知的 contexts 是 PSN 推送信封字段，其他类型无需保存。
        let creation_contexts = if matches!(
            kind,
            NoticeKind::Created { .. } | NoticeKind::MembersCreated(_)
        ) {
            v["contexts"]
                .as_array()
                .filter(|items| items.len() <= 16)
                .into_iter()
                .flatten()
                .filter_map(|entry| entry["contextId"].as_str())
                .filter(|id| super::uuid(id).is_ok())
                .map(str::to_owned)
                .collect()
        } else {
            Vec::new()
        };
        Ok(Self {
            session_id,
            account_id,
            kind,
            creation_contexts,
        })
    }
}
fn members(data: &Value) -> Result<Vec<Member>> {
    let list = data["members"]
        .as_array()
        .ok_or(RemoteError::Invalid("通知成员数组"))?;
    if list.is_empty() || list.len() > 64 {
        return Err(RemoteError::Invalid("通知成员数量"));
    }
    list.iter()
        .map(|v| {
            let device_id = string(v, "deviceUniqueId")?;
            let valid_hex = (16..=64).contains(&device_id.len())
                && device_id.len() % 2 == 0
                && device_id.bytes().all(|b| b.is_ascii_hexdigit());
            // 真实 PSN 自身成员携带 48 位 OAuth 客户端 DUID，主机成员携带 64 位设备 DUID。
            if device_id != "me" && !valid_hex {
                return Err(RemoteError::Invalid("通知设备标识"));
            }
            let platform = v
                .get("platform")
                .map(|v| {
                    v.as_str()
                        .filter(|s| s.len() <= 32)
                        .map(str::to_owned)
                        .ok_or(RemoteError::Invalid("成员平台"))
                })
                .transpose()?;
            Ok(Member {
                device_id: device_id.to_ascii_lowercase(),
                platform,
                account_id: v.get("accountId").map(account).transpose()?,
            })
        })
        .collect()
}
pub fn decode_registration_data(value: &str) -> Result<Zeroizing<[u8; 16]>> {
    if value.len() > 64 {
        return Err(RemoteError::Invalid("customData1长度"));
    }
    let first = Zeroizing::new(
        NOTIFICATION_BASE64
            .decode(value)
            .map_err(|_| RemoteError::Invalid("customData1首层Base64"))?,
    );
    let second = Zeroizing::new(
        NOTIFICATION_BASE64
            .decode(&*first)
            .map_err(|_| RemoteError::Invalid("customData1内层Base64"))?,
    );
    if !(16..=20).contains(&second.len()) {
        return Err(RemoteError::Invalid("customData1解码长度"));
    }
    Ok(Zeroizing::new(second[..16].try_into().unwrap()))
}
pub fn device_id(value: &str) -> Result<[u8; 32]> {
    if value.len() != 64 || !value.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(RemoteError::Invalid("PSN设备标识"));
    }
    let bytes = (0..64)
        .step_by(2)
        .map(|i| u8::from_str_radix(&value[i..i + 2], 16).unwrap())
        .collect::<Vec<_>>();
    Ok(bytes.try_into().unwrap())
}
