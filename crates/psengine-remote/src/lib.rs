//! 远程协议组件，独立实现依据 docs/protocol/rudp.md。
pub mod holepunch;
pub mod rudp;
pub mod signaling;
#[derive(Debug, thiserror::Error)]
pub enum RemoteError {
    #[error("远程协议报文无效：{0}")]
    Invalid(&'static str),
    #[error("远程协议配置无效：{0}")]
    Config(&'static str),
    #[error("远程协议阶段无效：{0}")]
    Phase(&'static str),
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
