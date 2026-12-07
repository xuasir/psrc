//! 编码媒体单元与恢复，独立实现依据 docs/protocol/{video,audio}.md。
pub mod audio;
pub mod bitstream;
pub mod fec;
pub mod stats;
pub mod video;
use std::time::Instant;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Codec {
    H264,
    Hevc,
    HevcHdr,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioKind {
    Audio,
    Haptics,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VideoConfig {
    pub profile: u8,
    pub codec: Codec,
    pub width: u32,
    pub height: u32,
    pub header: Vec<u8>,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EncodedVideo {
    pub frame: u16,
    pub profile: u8,
    pub codec: Codec,
    pub wire_codec: u8,
    pub data: Vec<u8>,
    pub first_receive: Instant,
    pub last_receive: Instant,
    pub recovered: u16,
    pub network_missing: u16,
    pub independent: bool,
    pub reference: Option<u16>,
    pub references: Vec<u16>,
    pub repaired: bool,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EncodedAudio {
    pub frame: u16,
    pub kind: AudioKind,
    pub codec: u8,
    pub data: Vec<u8>,
    pub received: Instant,
    pub recovered: bool,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LostRange {
    pub start: u16,
    pub end: u16,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VideoLossReason {
    Assembly,
    Gap,
    Bitstream,
    Reference,
    Decoder,
}
impl VideoLossReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Assembly => "assembly",
            Self::Gap => "gap",
            Self::Bitstream => "bitstream",
            Self::Reference => "reference",
            Self::Decoder => "decoder",
        }
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VideoLossDiagnostic {
    pub range: LostRange,
    pub reason: VideoLossReason,
    pub received: u16,
    pub required: u16,
    pub age_ms: u64,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StreamEvent {
    VideoConfig(VideoConfig),
    Video(EncodedVideo),
    Audio(EncodedAudio),
    VideoLost(LostRange),
    VideoDiagnostic(VideoLossDiagnostic),
    AudioLost { kind: AudioKind, range: LostRange },
    RequestIdr,
    Error(StreamError),
}
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum StreamError {
    #[error("媒体字段损坏：{0}")]
    Invalid(&'static str),
    #[error("媒体序号半区间歧义")]
    Ambiguous,
    #[error("媒体资源预算超限：{0}")]
    Budget(&'static str),
    #[error("媒体分片冲突")]
    Conflict,
    #[error("FEC 分片数量不足")]
    Insufficient,
    #[error("FEC 矩阵奇异")]
    Singular,
}
pub type Result<T> = std::result::Result<T, StreamError>;
/// 半区间比较；调用者保持窗口小于半区间。
pub(crate) fn distance(a: u16, b: u16) -> Result<i32> {
    let d = a.wrapping_sub(b);
    if d == 0x8000 {
        return Err(StreamError::Ambiguous);
    }
    Ok(if d < 0x8000 {
        d as i32
    } else {
        d as i32 - 65536
    })
}

#[cfg(test)]
mod sequence_tests;
