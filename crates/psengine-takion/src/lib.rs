//! Takion 可靠 UDP 与媒体握手，独立实现依据 docs/protocol/takion.md、senkusha.md。
mod connection;
pub mod device;
pub mod input;
pub mod launch;
pub mod media;
pub mod microphone;
pub mod protocol;
pub mod reliable;
pub mod security;
pub mod senkusha;
pub mod wire;
pub use connection::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TakionVersion {
    Probe,
    Ps4,
    Ps5,
}
impl TakionVersion {
    pub fn number(self) -> u32 {
        match self {
            Self::Probe => 7,
            Self::Ps4 => 9,
            Self::Ps5 => 12,
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum TakionError {
    #[error("Takion 报文损坏：{0}")]
    InvalidPacket(&'static str),
    #[error("Takion 对端身份不匹配")]
    IdentityMismatch,
    #[error("Takion 序号存在半区间歧义")]
    AmbiguousSequence,
    #[error("Takion ACK 超出已发送范围")]
    FutureAck,
    #[error("Takion 队列背压")]
    Backpressure,
    #[error("Takion 接收窗口超限")]
    ReceiveWindow,
    #[error("Takion 重传耗尽：{0}")]
    RetransmissionExhausted(u32),
    #[error("Takion 等待超时：{0}")]
    Timeout(&'static str),
    #[error("Takion 已取消")]
    Cancelled,
    #[error("Takion 配置无效：{0}")]
    InvalidConfig(&'static str),
    #[error("Takion 当前阶段无法执行：{0}")]
    InvalidPhase(&'static str),
    #[error("Takion 主机拒绝：{0}")]
    Rejected(String),
    #[error(transparent)]
    Crypto(#[from] psengine_crypto::CryptoError),
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Stream(#[from] psengine_stream::StreamError),
}
pub type Result<T> = std::result::Result<T, TakionError>;
pub const MAX_DATAGRAM: usize = 65_507;
pub const MAX_MESSAGE: usize = 65_536;
