//! 远程协议组件，独立实现依据 docs/protocol/rudp.md。
pub mod holepunch;
pub mod rudp;
pub mod signaling;
pub(crate) const WAIT_CONSOLE_START: &str = "等待PSN主机加入和注册数据（有效通知 0/2）";
pub(crate) const WAIT_CONSOLE_MEMBER: &str = "等待PSN主机加入（已收到注册数据）";
pub(crate) const WAIT_REGISTRATION_DATA: &str = "等待PSN注册数据（主机已加入）";
#[derive(Debug, thiserror::Error)]
pub enum RemoteError {
    #[error("远程协议报文无效：{0}")]
    Invalid(&'static str),
    #[error("远程协议配置无效：{0}")]
    Config(&'static str),
    #[error("远程协议阶段无效：{0}")]
    Phase(&'static str),
    #[error("HTTP收尾遇到未处理的RUDP段（type=0x{kind:04x} flags=0x{flags:x} len={body_len}）")]
    HttpUnexpectedSegment {
        kind: u16,
        flags: u8,
        body_len: usize,
    },
    #[error("远程协议序号半区间歧义")]
    Ambiguous,
    #[error("远程协议确认超出已发送范围")]
    FutureAck,
    #[error("远程协议队列背压")]
    Backpressure,
    #[error("远程协议接收窗口超限")]
    ReceiveWindow,
    #[error("远程协议重传耗尽：{0}")]
    Exhausted(u16),
    #[error("远程协议超时：{0}")]
    Timeout(&'static str),
    #[error("远程协议已取消")]
    Cancelled,
    #[error("PSN授权已失效")]
    Authorization,
    #[error("PSN账号与会话身份冲突")]
    Identity,
    #[error("PSN创建日志失败：{0}")]
    CreationStorage(String),
    #[error("等待创建归属证据")]
    CreationUnverified,
    #[error("PSN会话清理待确认（pushContext={push_context}）：{cause}")]
    CleanupPending {
        push_context: String,
        cause: Box<RemoteError>,
    },
    #[error("端口映射清理失败（local={local}，租期120秒）：{cause}")]
    MappingCleanup {
        local: std::net::SocketAddr,
        cause: Box<RemoteError>,
    },
    #[error("PSN服务响应HTTP {0}")]
    Service(u16),
    #[error("PSN传输失败：{0}")]
    PsnTransport(&'static str),
    #[error("UPnP 网关错误：{0}")]
    Gateway(u16),
    #[error("主机拒绝信令协商：{0}")]
    SignalRejected(u16),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}
impl RemoteError {
    pub fn console_start_unconfirmed(&self) -> bool {
        matches!(
            self,
            Self::Timeout(WAIT_CONSOLE_START | WAIT_CONSOLE_MEMBER | WAIT_REGISTRATION_DATA)
        )
    }
    pub fn psn_reason(&self) -> Option<&'static str> {
        Some(match self {
            Self::CleanupPending { cause, .. } => return cause.psn_reason(),
            Self::Timeout("create_session") => "create_session_timeout",
            Self::PsnTransport("create_session") => "create_session_transport",
            Self::Timeout(WAIT_CONSOLE_START) => "console_start_unconfirmed",
            Self::Timeout(WAIT_CONSOLE_MEMBER) => "console_member_missing",
            Self::Timeout(WAIT_REGISTRATION_DATA) => "registration_data_missing",
            Self::Timeout("等待主机 OFFER") => "wait_offer_timeout",
            Self::Timeout("等待主机 RESULT") => "wait_result_timeout",
            Self::Timeout("等待主机 ACCEPT") => "wait_accept_timeout",
            Self::Timeout("双向候选探测") => "holepunch_timeout",
            Self::CreationUnverified => "creation_evidence_pending",
            Self::CreationStorage(_) => "creation_storage",
            Self::Timeout(_) => "timeout",
            Self::Service(_) => "service_rejected",
            Self::Authorization => "authorization",
            Self::PsnTransport(_) => "psn_transport",
            Self::SignalRejected(_) => "signal_rejected",
            Self::Invalid(_) => "protocol_invalid",
            Self::Phase(_) => "protocol_phase",
            Self::Config(_) => "protocol_config",
            Self::Identity => "identity_mismatch",
            Self::Backpressure => "backpressure",
            Self::ReceiveWindow => "receive_window",
            Self::Exhausted(_) => "rudp_exhausted",
            Self::Io(_) => "socket_io",
            _ => return None,
        })
    }
}
pub type Result<T> = std::result::Result<T, RemoteError>;
pub(crate) fn distance(a: u16, b: u16) -> Result<i32> {
    let d = a.wrapping_sub(b);
    if d == 32768 {
        return Err(RemoteError::Ambiguous);
    }
    Ok(if d < 32768 {
        d as i32
    } else {
        d as i32 - 65536
    })
}
