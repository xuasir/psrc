//! 已认证 AV 到完整编码单元的唯一协议管线，依据 video/audio/feedback.md。
use super::*;
use crate::launch::VideoCodec;
use psengine_stream::{
    audio::{AudioLimits, AudioPacket, AudioReceiver},
    stats::{self, NetworkStats, SequenceWindow},
    video::{VideoFragment, VideoLimits, VideoReceiver},
    AudioKind, Codec, VideoConfig,
};
#[derive(Debug, Clone)]
pub struct PipelineConfig {
    pub video: VideoLimits,
    pub audio: AudioLimits,
    pub congestion_interval: Duration,
    pub max_reported_loss: Option<f64>,
}
impl Default for PipelineConfig {
    fn default() -> Self {
        Self {
            video: VideoLimits::default(),
            audio: AudioLimits::default(),
            congestion_interval: Duration::from_millis(200),
            max_reported_loss: None,
        }
    }
}
impl PipelineConfig {
    pub fn validate(&self) -> Result<()> {
        self.video.validate()?;
        self.audio.validate()?;
        if self.congestion_interval < Duration::from_millis(20)
            || self.congestion_interval > Duration::from_secs(5)
            || self
                .max_reported_loss
                .is_some_and(|v| !v.is_finite() || !(0.0..=1.0).contains(&v))
        {
            return Err(TakionError::InvalidConfig("媒体统计配置"));
        }
        Ok(())
    }
}
pub struct StreamPipeline {
    config: PipelineConfig,
    codec: Codec,
    video: VideoReceiver,
    audio: AudioReceiver,
    haptics: AudioReceiver,
    audio_negotiation: AudioNegotiation,
    video_stats: SequenceWindow,
    audio_stats: SequenceWindow,
    haptics_stats: SequenceWindow,
    unsupported_audio: [bool; 256],
    recovered: u64,
    next_report: Instant,
    interval: Duration,
}
impl StreamPipeline {
    pub fn new(
        config: PipelineConfig,
        codec: VideoCodec,
        info: &StreamInfo,
        now: Instant,
    ) -> Result<Self> {
        config.validate()?;
        let audio_negotiation = info.validate_media()?;
        let codec = match codec {
            VideoCodec::H264 => Codec::H264,
            VideoCodec::Hevc => Codec::Hevc,
            VideoCodec::HevcHdr => Codec::HevcHdr,
        };
        let interval = interval(info, config.congestion_interval);
        Ok(Self {
            video: VideoReceiver::new(config.video.clone(), configs(info, codec))?,
            audio: AudioReceiver::new(AudioKind::Audio, config.audio.clone())?,
            haptics: AudioReceiver::new(AudioKind::Haptics, config.audio.clone())?,
            audio_negotiation,
            codec,
            config,
            video_stats: SequenceWindow::default(),
            audio_stats: SequenceWindow::default(),
            haptics_stats: SequenceWindow::default(),
            unsupported_audio: [false; 256],
            recovered: 0,
            next_report: now + interval,
            interval,
        })
    }
    pub fn audio_negotiation(&self) -> &AudioNegotiation {
        &self.audio_negotiation
    }
    pub fn ingest(&mut self, event: MediaEvent, now: Instant) -> Result<Vec<MediaEvent>> {
        let out = match event {
            MediaEvent::Av(p) if p.header.video => {
                let h = p.header;
                let units = self.video.push(
                    VideoFragment {
                        frame: h.frame_index,
                        unit: h.unit,
                        total: h.total,
                        fec: h.fec,
                        profile: h.adaptive_index,
                        codec: self.codec,
                        wire_codec: h.codec,
                        data: p.payload,
                    },
                    p.received_at,
                )?;
                let stats = self.video_stats.observe(h.packet_index);
                let mut out = self.encoded(units);
                if let Err(e) = stats {
                    out.push(MediaEvent::ProtocolError(e.to_string()));
                }
                out
            }
            MediaEvent::Av(p) => {
                let h = p.header;
                // 扩展通道保留原始类型；其他玩家触觉及未知音频各自归属。
                if h.audio_channel != 0 && !h.haptics {
                    let channel = h.audio_channel as usize;
                    if self.unsupported_audio[channel] {
                        return Ok(Vec::new());
                    }
                    self.unsupported_audio[channel] = true;
                    let format = self
                        .audio_negotiation
                        .channels
                        .iter()
                        .find(|c| c.kind == channel as u32);
                    return Ok(vec![MediaEvent::AudioChannelPending {
                        kind: h.audio_channel,
                        codec: h.codec,
                        unit_size: h.audio_unit_size,
                        format: format.map(|channel| channel.format),
                        raw_pcm: format.and_then(|channel| channel.raw_pcm),
                    }]);
                }
                let packet = AudioPacket {
                    frame: h.frame_index,
                    source: h.audio_source_count,
                    redundant: h.audio_fec_count,
                    unit_size: h.audio_unit_size,
                    total: h.total,
                    codec: h.codec,
                    data: p.payload,
                };
                let units = if h.haptics {
                    self.haptics.push(packet, p.received_at)?
                } else {
                    self.audio.push(packet, p.received_at)?
                };
                let window = if h.haptics {
                    &mut self.haptics_stats
                } else {
                    &mut self.audio_stats
                };
                let mut errors = Vec::new();
                for i in 0..h.audio_source_count {
                    if let Err(e) = window.observe(h.frame_index.wrapping_add(i as u16)) {
                        errors.push(MediaEvent::ProtocolError(e.to_string()));
                    }
                }
                let mut out = self.encoded(units);
                out.extend(errors);
                out
            }
            MediaEvent::Control(d) => {
                if let Some(device) = crate::device::DeviceFeedback::parse(d.kind, &d.payload)? {
                    vec![MediaEvent::Device(device)]
                } else {
                    vec![MediaEvent::Control(d)]
                }
            }
            MediaEvent::StreamInfo(info) => {
                let audio = info.validate_media()?;
                let video =
                    VideoReceiver::new(self.config.video.clone(), configs(&info, self.codec))?;
                self.video = video;
                self.audio_negotiation = audio;
                self.audio.reset();
                self.haptics.reset();
                self.unsupported_audio.fill(false);
                self.interval = interval(&info, self.config.congestion_interval);
                self.next_report = now + self.interval;
                vec![MediaEvent::StreamInfo(info)]
            }
            other => vec![other],
        };
        // 收包按原始时间推进组帧；缓存批次交付完成后由 worker 推进空闲超时。
        Ok(out)
    }
    pub fn tick(&mut self, now: Instant) -> Vec<MediaEvent> {
        let units = self.video.tick(now);
        let mut out = self.encoded(units);
        let units = self.audio.tick(now);
        out.extend(self.encoded(units));
        let units = self.haptics.tick(now);
        out.extend(self.encoded(units));
        if now >= self.next_report {
            let v = self.video_stats.finish();
            let a = self.audio_stats.finish();
            let h = self.haptics_stats.finish();
            let actual = NetworkStats {
                received: v.received + a.received + h.received,
                lost: v.lost + a.lost + h.lost,
                recovered: std::mem::take(&mut self.recovered),
            };
            out.push(MediaEvent::Network(stats::report(
                actual,
                self.config.max_reported_loss,
            )));
            self.next_report = now + self.interval;
        }
        out
    }
    pub fn decoder_rejected(&mut self, frame: u16, now: Instant) -> Vec<MediaEvent> {
        let units = self.video.decoder_rejected(frame, now);
        self.encoded(units)
    }
    fn encoded(&mut self, units: Vec<StreamEvent>) -> Vec<MediaEvent> {
        units
            .into_iter()
            .map(|u| {
                match &u {
                    StreamEvent::Video(v) => self.recovered += v.recovered as u64,
                    StreamEvent::Audio(a) if a.recovered => self.recovered += 1,
                    _ => {}
                }
                match u {
                    StreamEvent::Error(e) => MediaEvent::ProtocolError(e.to_string()),
                    other => MediaEvent::Encoded(other),
                }
            })
            .collect()
    }
}
fn configs(info: &StreamInfo, codec: Codec) -> Vec<VideoConfig> {
    info.resolutions
        .iter()
        .enumerate()
        .map(|(i, r)| VideoConfig {
            profile: i as u8,
            codec,
            width: r.width,
            height: r.height,
            header: r.video_header.clone(),
        })
        .collect()
}
fn interval(info: &StreamInfo, fallback: Duration) -> Duration {
    info.congestion_interval
        .filter(|&v| (20..=5000).contains(&v))
        .map_or(fallback, |v| Duration::from_millis(v as u64))
}
