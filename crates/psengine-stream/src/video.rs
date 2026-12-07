//! 视频有界组帧、参考链与恢复控制，依据 video.md。
use crate::{
    bitstream::{Bitstream, Dependency},
    distance, fec, *,
};
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};
mod h264;
mod history;
use history::History;
/// 完整帧立即交付；50ms 只供缺片/乱序和接收批次调度容忍。
pub const REALTIME_VIDEO_WAIT: Duration = Duration::from_millis(50);
#[derive(Debug, Clone)]
pub struct VideoLimits {
    pub frames: usize,
    pub bytes: usize,
    pub frame_bytes: usize,
    pub wait: Duration,
    pub fec_work: usize,
    pub idr_interval: Duration,
    pub idr_attempts: u8,
    pub request_idr_on_fec_failure: bool,
}
impl Default for VideoLimits {
    fn default() -> Self {
        Self {
            frames: 4,
            bytes: 16 * 1024 * 1024,
            frame_bytes: 4 * 1024 * 1024,
            wait: Duration::from_millis(16),
            fec_work: 64 * 1024 * 1024,
            idr_interval: Duration::from_millis(200),
            idr_attempts: 5,
            request_idr_on_fec_failure: true,
        }
    }
}
impl VideoLimits {
    pub fn validate(&self) -> Result<()> {
        if !(1..=32).contains(&self.frames)
            || self.frame_bytes < 2
            || self.frame_bytes > 4 * 1024 * 1024
            || self.bytes < self.frame_bytes
            || self.bytes > 64 * 1024 * 1024
            || self.wait.is_zero()
            || self.wait > Duration::from_secs(1)
            || self.fec_work == 0
            || self.fec_work > 256 * 1024 * 1024
            || self.idr_interval < Duration::from_millis(16)
            || self.idr_interval > Duration::from_secs(5)
            || !(1..=16).contains(&self.idr_attempts)
        {
            return Err(StreamError::Invalid("视频预算"));
        }
        Ok(())
    }
}
#[derive(Debug, Clone)]
pub struct VideoFragment {
    pub frame: u16,
    pub unit: u16,
    pub total: u16,
    pub fec: u16,
    pub profile: u8,
    pub codec: Codec,
    pub wire_codec: u8,
    pub data: Vec<u8>,
}
struct Frame {
    index: u16,
    source: usize,
    parity: usize,
    profile: u8,
    codec: Codec,
    wire_codec: u8,
    size: usize,
    shards: Vec<Option<Vec<u8>>>,
    first: Instant,
    last: Instant,
    bad: bool,
}
impl Frame {
    fn ready(&self) -> bool {
        self.bad || self.shards.iter().flatten().count() >= self.source
    }
    fn reserved(&self) -> usize {
        self.size * self.shards.len()
    }
    fn assemble(mut self, work: usize) -> Result<EncodedVideo> {
        if self.bad {
            return Err(StreamError::Conflict);
        }
        let missing = self.shards[..self.source]
            .iter()
            .filter(|s| s.is_none())
            .count();
        if missing > 0 {
            fec::recover(&mut self.shards, self.source, work)?;
        }
        let mut data = Vec::new();
        for s in self.shards.into_iter().take(self.source) {
            let s = s.ok_or(StreamError::Insufficient)?;
            let pad = u16::from_be_bytes(s[..2].try_into().unwrap()) as usize;
            if pad > s.len() - 2 || s[s.len() - pad..].iter().any(|&v| v != 0) {
                return Err(StreamError::Invalid("视频 padding"));
            }
            data.extend_from_slice(&s[2..s.len() - pad]);
        }
        if data.is_empty() {
            return Err(StreamError::Invalid("视频编码帧为空"));
        }
        Ok(EncodedVideo {
            frame: self.index,
            profile: self.profile,
            codec: self.codec,
            wire_codec: self.wire_codec,
            data,
            first_receive: self.first,
            last_receive: self.last,
            recovered: missing as u16,
            network_missing: missing as u16,
            independent: false,
            reference: None,
            references: Vec::new(),
            repaired: false,
        })
    }
}
pub struct VideoReceiver {
    limits: VideoLimits,
    configs: Vec<VideoConfig>,
    active: Option<u8>,
    parser: Option<Bitstream>,
    frames: Vec<Frame>,
    bytes: usize,
    next: Option<u16>,
    refs: VecDeque<u16>,
    history: History,
    h264_history: h264::History,
    damaged: bool,
    idr_next: Option<Instant>,
    idr_sent: u8,
    force_idr: bool,
}
impl VideoReceiver {
    pub fn new(limits: VideoLimits, configs: Vec<VideoConfig>) -> Result<Self> {
        limits.validate()?;
        validate_configs(&configs)?;
        Ok(Self {
            limits,
            configs,
            active: None,
            parser: None,
            frames: Vec::new(),
            bytes: 0,
            next: None,
            refs: VecDeque::new(),
            history: History::default(),
            h264_history: Default::default(),
            damaged: false,
            idr_next: None,
            idr_sent: 0,
            force_idr: false,
        })
    }
    pub fn configure(&mut self, configs: Vec<VideoConfig>) -> Result<()> {
        validate_configs(&configs)?;
        self.configs = configs;
        self.frames.clear();
        self.bytes = 0;
        self.next = None;
        self.active = None;
        self.parser = None;
        self.refs.clear();
        self.history.clear();
        self.h264_history.clear();
        self.damaged = false;
        self.idr_next = None;
        self.idr_sent = 0;
        self.force_idr = false;
        Ok(())
    }
    pub fn buffered_bytes(&self) -> usize {
        self.bytes
    }
    pub fn push(&mut self, p: VideoFragment, now: Instant) -> Result<Vec<StreamEvent>> {
        let total = p.total as usize;
        let source = p
            .total
            .checked_sub(p.fec)
            .ok_or(StreamError::Invalid("视频分片数量"))? as usize;
        if source == 0
            || p.unit >= p.total
            || total > if p.fec > 0 { 256 } else { 512 }
            || p.data.len() < 2
        {
            return Err(StreamError::Invalid("视频分片布局"));
        }
        if !self
            .configs
            .iter()
            .any(|c| c.profile == p.profile && c.codec == p.codec)
        {
            return Err(StreamError::Invalid("视频 profile"));
        }
        let size = p
            .data
            .len()
            .checked_add(if (p.unit as usize) < source {
                u16::from_be_bytes(p.data[..2].try_into().unwrap()) as usize
            } else {
                0
            })
            .ok_or(StreamError::Budget("码字"))?;
        if size > 65535 || total.saturating_mul(size) > self.limits.frame_bytes {
            return Err(StreamError::Budget("视频帧"));
        }
        let mut output = Vec::new();
        if let Some(next) = self.next {
            if distance(p.frame, next)? < 0 {
                return Ok(output);
            }
        } else {
            self.next = Some(p.frame);
        }
        let existing = self.frames.iter().position(|f| f.index == p.frame);
        let i = if let Some(i) = existing {
            i
        } else {
            while self.frames.len() >= self.limits.frames
                || self.bytes + size * total > self.limits.bytes
            {
                let events = self.advance(now, true, true);
                if events.is_empty() {
                    return Err(StreamError::Budget("视频缓存"));
                }
                output.extend(events);
            }
            if self
                .next
                .is_some_and(|n| distance(p.frame, n).is_ok_and(|d| d < 0))
            {
                return Ok(output);
            }
            self.bytes += size * total;
            self.frames.push(Frame {
                index: p.frame,
                source,
                parity: p.fec as usize,
                profile: p.profile,
                codec: p.codec,
                wire_codec: p.wire_codec,
                size,
                shards: vec![None; total],
                first: now,
                last: now,
                bad: false,
            });
            self.frames.len() - 1
        };
        let f = &mut self.frames[i];
        if f.source != source
            || f.parity != p.fec as usize
            || f.profile != p.profile
            || f.codec != p.codec
            || f.wire_codec != p.wire_codec
            || f.size != size
        {
            f.bad = true;
            return Err(StreamError::Conflict);
        }
        let mut data = p.data;
        data.resize(size, 0);
        if let Some(old) = &f.shards[p.unit as usize] {
            if *old != data {
                f.bad = true;
                return Err(StreamError::Conflict);
            }
            output.extend(self.flush_ready(now));
            return Ok(output);
        }
        f.shards[p.unit as usize] = Some(data);
        f.last = now;
        output.extend(self.flush_ready(now));
        Ok(output)
    }
    fn flush_ready(&mut self, now: Instant) -> Vec<StreamEvent> {
        let mut out = Vec::new();
        loop {
            let events = self.advance(now, false, false);
            if events.is_empty() {
                break;
            }
            out.extend(events);
        }
        self.request_recovery(now, &mut out);
        out
    }
    pub fn tick(&mut self, now: Instant) -> Vec<StreamEvent> {
        let mut out = Vec::new();
        loop {
            let events = self.advance(now, false, true);
            if events.is_empty() {
                break;
            }
            out.extend(events);
        }
        self.request_recovery(now, &mut out);
        out
    }
    fn request_recovery(&mut self, now: Instant, out: &mut Vec<StreamEvent>) {
        if self.damaged
            && (self.limits.request_idr_on_fec_failure || self.force_idr)
            && self.idr_next.is_none_or(|t| now >= t)
        {
            out.push(StreamEvent::RequestIdr);
            self.idr_sent = self.idr_sent.saturating_add(1);
            // 快速恢复之后每秒继续请求，避免短暂损坏耗尽请求后永久冻结。
            let interval = if self.idr_sent >= self.limits.idr_attempts {
                self.limits.idr_interval.max(Duration::from_secs(1))
            } else {
                self.limits.idr_interval
            };
            self.idr_next = Some(now + interval);
        }
    }
    pub fn decoder_rejected(&mut self, frame: u16, now: Instant) -> Vec<StreamEvent> {
        self.force_idr = true;
        self.refs
            .retain(|&f| distance(f, frame).is_ok_and(|d| d < 0));
        self.history.reject(frame);
        self.damage();
        let mut out = vec![StreamEvent::VideoLost(LostRange {
            start: frame,
            end: frame,
        })];
        out.extend(self.tick(now));
        out
    }
    fn damage(&mut self) {
        self.h264_history.clear();
        if !self.damaged {
            self.idr_sent = 0;
            self.idr_next = None;
        }
        self.damaged = true;
    }
    fn advance(&mut self, now: Instant, force: bool, expire: bool) -> Vec<StreamEvent> {
        let Some(next) = self.next else {
            return Vec::new();
        };
        let Some(i) = self
            .frames
            .iter()
            .enumerate()
            .min_by_key(|(_, f)| f.index.wrapping_sub(next))
            .map(|(i, _)| i)
        else {
            return Vec::new();
        };
        let f = &self.frames[i];
        if f.index != next {
            if !force && (!expire || now.saturating_duration_since(f.first) < self.limits.wait) {
                return Vec::new();
            }
            let range = LostRange {
                start: next,
                end: f.index.wrapping_sub(1),
            };
            let age_ms = now
                .saturating_duration_since(f.first)
                .as_millis()
                .min(u64::MAX as u128) as u64;
            self.next = Some(f.index);
            self.damage();
            return vec![
                StreamEvent::VideoLost(range),
                StreamEvent::VideoDiagnostic(VideoLossDiagnostic {
                    range,
                    reason: VideoLossReason::Gap,
                    received: 0,
                    required: 0,
                    age_ms,
                }),
            ];
        }
        if !force
            && !f.ready()
            && (!expire || now.saturating_duration_since(f.first) < self.limits.wait)
        {
            return Vec::new();
        }
        let f = self.frames.remove(i);
        self.bytes -= f.reserved();
        self.next = Some(next.wrapping_add(1));
        let received = f.shards.iter().flatten().count() as u16;
        let required = f.source as u16;
        let age_ms = now
            .saturating_duration_since(f.first)
            .as_millis()
            .min(u64::MAX as u128) as u64;
        let lost = |s: &mut Self, reason| {
            s.damage();
            let range = LostRange {
                start: next,
                end: next,
            };
            vec![
                StreamEvent::VideoLost(range),
                StreamEvent::VideoDiagnostic(VideoLossDiagnostic {
                    range,
                    reason,
                    received,
                    required,
                    age_ms,
                }),
            ]
        };
        let mut unit = match f.assemble(self.limits.fec_work) {
            Ok(unit) => unit,
            Err(e) => {
                let mut out = lost(self, VideoLossReason::Assembly);
                out.push(StreamEvent::Error(e));
                return out;
            }
        };
        let mut out = Vec::new();
        if self.active != Some(unit.profile) {
            let switching = self.active.is_some();
            let config = self
                .configs
                .iter()
                .find(|c| c.profile == unit.profile)
                .unwrap()
                .clone();
            self.parser = Some(Bitstream::new(config.codec, &config.header));
            self.active = Some(unit.profile);
            self.refs.clear();
            self.history.clear();
            self.h264_history.clear();
            out.push(StreamEvent::VideoConfig(config));
            // profile 切换须由独立帧建立新参考链。
            if switching {
                self.damage();
            }
        }
        let parser = self.parser.as_ref().unwrap();
        let analysis = parser.analyze(&unit.data);
        if parser.standard_h264() && analysis.h264.is_none() {
            out.extend(lost(self, VideoLossReason::Bitstream));
            return out;
        }
        if let Some(picture) = &analysis.h264 {
            match self.h264_history.accept(next, picture) {
                Ok(references) => {
                    unit.reference = references.first().copied();
                    unit.references = references;
                    unit.independent = picture.identity.kind == 2;
                    if picture.identity.idr.is_some() {
                        self.refs.clear();
                    }
                    if unit.independent {
                        self.damaged = false;
                        self.force_idr = false;
                        self.idr_next = None;
                        self.idr_sent = 0;
                    }
                }
                Err(error) => {
                    out.extend(lost(self, VideoLossReason::Reference));
                    out.push(StreamEvent::Error(error));
                    return out;
                }
            }
        } else {
            match analysis.dependency {
                Dependency::Independent => {
                    unit.independent = true;
                    self.refs.clear();
                    if analysis.picture_order().is_none_or(|p| p.reset) {
                        self.history.clear();
                    }
                    self.damaged = false;
                    self.force_idr = false;
                    self.idr_next = None;
                    self.idr_sent = 0;
                }
                _ if analysis.picture_order().is_some()
                    && !analysis.picture_references().is_empty() =>
                {
                    let poc = analysis.picture_order().unwrap();
                    let matched: Option<Vec<_>> = analysis
                        .picture_references()
                        .iter()
                        .map(|target| self.history.resolve(poc, *target))
                        .collect();
                    if let Some(references) = matched {
                        unit.reference = references.first().copied();
                        for frame in references {
                            if !unit.references.contains(&frame) {
                                unit.references.push(frame);
                            }
                        }
                    } else {
                        let repaired =
                            self.history
                                .candidates(poc)
                                .into_iter()
                                .find_map(|(frame, delta)| {
                                    let bytes = parser.repair(&unit.data, &analysis, delta)?;
                                    let checked = parser.analyze(&bytes);
                                    (checked.picture_order() == Some(poc)
                                        && checked.reference_deltas() == [-(delta as i32)])
                                    .then_some((frame, bytes))
                                });
                        if let Some((frame, bytes)) = repaired {
                            unit.reference = Some(frame);
                            unit.references = vec![frame];
                            unit.data = bytes;
                            unit.repaired = true;
                        } else {
                            out.extend(lost(self, VideoLossReason::Reference));
                            return out;
                        }
                    }
                }
                Dependency::Previous(d) => {
                    let reference = next.wrapping_sub(d);
                    if self.refs.contains(&reference) {
                        unit.reference = Some(reference);
                        unit.references = vec![reference];
                    } else {
                        let repaired = self.refs.iter().rev().find_map(|&r| {
                            let delta = next.wrapping_sub(r);
                            parser
                                .repair(&unit.data, &analysis, delta)
                                .map(|data| (r, data))
                        });
                        if let Some((r, data)) = repaired {
                            unit.reference = Some(r);
                            unit.references = vec![r];
                            unit.data = data;
                            unit.repaired = true;
                        } else {
                            out.extend(lost(self, VideoLossReason::Reference));
                            return out;
                        }
                    }
                }
                Dependency::Unknown | Dependency::PictureOrder => {
                    if self.damaged {
                        out.extend(lost(self, VideoLossReason::Reference));
                        return out;
                    }
                }
            }
        }
        self.refs.push_back(next);
        if let Some(poc) = analysis.picture_order() {
            if let Err(error) = self.history.commit(next, poc, analysis.retained()) {
                self.refs.pop_back();
                out.extend(lost(self, VideoLossReason::Reference));
                out.push(StreamEvent::Error(error));
                return out;
            }
        }
        if self.refs.len() > 16 {
            self.refs.pop_front();
        }
        out.push(StreamEvent::Video(unit));
        out
    }
}
fn validate_configs(configs: &[VideoConfig]) -> Result<()> {
    if configs.is_empty()
        || configs.len() > 8
        || configs
            .iter()
            .any(|c| c.profile > 7 || c.header.len() > 65536 || c.width == 0 || c.height == 0)
    {
        return Err(StreamError::Invalid("视频配置"));
    }
    for (i, c) in configs.iter().enumerate() {
        if configs[..i].iter().any(|p| p.profile == c.profile) {
            return Err(StreamError::Invalid("重复 profile"));
        }
    }
    Ok(())
}
