//! StreamInfo支持范围与保留字段，依据 senkusha/audio.md。
use super::*;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NegotiatedAudioChannel {
    pub kind: u32,
    pub format: AudioFormat,
    pub raw_pcm: Option<bool>,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioNegotiation {
    pub primary: AudioFormat,
    pub channels: Vec<NegotiatedAudioChannel>,
}
impl StreamInfo {
    /// 启动与更新共用校验；扩展字段作为协议元数据保留。
    pub fn validate_media(&self) -> Result<AudioNegotiation> {
        if self.resolutions.is_empty()
            || self.resolutions.len() > 8
            || self.audio_channels.len() > 16
            || self.resolutions.iter().any(|r| {
                r.width == 0
                    || r.width > 7680
                    || r.height == 0
                    || r.height > 4320
                    || r.video_header.is_empty()
                    || r.video_header.len() > crate::MAX_MESSAGE
            })
        {
            return Err(TakionError::InvalidPacket(
                "StreamInfo 分辨率/视频头/通道预算",
            ));
        }
        let primary = AudioFormat::parse(&self.audio_header)?;
        let channels = self
            .audio_channels
            .iter()
            .map(|c| {
                Ok(NegotiatedAudioChannel {
                    kind: c.kind,
                    format: AudioFormat::parse(&c.header)?,
                    raw_pcm: c.raw_pcm,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let size = self
            .resolutions
            .iter()
            .map(|r| r.video_header.len())
            .sum::<usize>()
            + self.audio_header.len()
            + self
                .audio_channels
                .iter()
                .map(|c| c.header.len())
                .sum::<usize>();
        if size > crate::MAX_MESSAGE
            || Message::StreamInfo(self.clone()).encode()?.len() > crate::MAX_MESSAGE
        {
            return Err(TakionError::InvalidPacket("StreamInfo 聚合预算"));
        }
        Ok(AudioNegotiation { primary, channels })
    }
}
