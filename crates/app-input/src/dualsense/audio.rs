//! 蓝牙扬声器按手柄 3kHz 时钟发送，录音通过独立 Opus 解码交回会话。
use super::stream::{self, StreamCounters, HAPTIC_FRAME, OPUS_FRAME};
use opus::{Application, Bandwidth, Bitrate, Channels, Decoder, Encoder, Signal};
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

pub(crate) const PERIOD: Duration = Duration::from_nanos(stream::PERIOD_NS);
const MAX_AUDIO: usize = 4800;

#[derive(Default)]
pub(crate) struct SpeakerQueue {
    pub frames: VecDeque<[f32; 2]>,
    history: [[f32; 2]; 10],
}
impl SpeakerQueue {
    pub fn push(&mut self, pcm: &[[f32; 2]]) {
        self.frames.extend(pcm.iter().copied());
        while self.frames.len() > MAX_AUDIO {
            self.frames.pop_front();
        }
    }
    pub fn block(&mut self, gain: f32) -> [f32; 960] {
        let mut input = Vec::with_capacity(522);
        input.extend(self.history);
        for _ in 0..512 {
            input.push(self.frames.pop_front().unwrap_or([0.; 2]));
        }
        self.history.copy_from_slice(&input[512..522]);
        let mut out = [0.; 960];
        // 512 个实际时钟样本压成 480 个 Opus 样本；5 样本延迟保留跨块滤波两翼。
        for (i, frame) in out.chunks_exact_mut(2).enumerate() {
            let position = 5. + i as f64 * 512. / 480.;
            let center = position.floor() as isize;
            let mut sum = 0.;
            for j in center - 4..=center + 5 {
                let d = position - j as f64;
                let x = std::f64::consts::PI * d * (480. / 512.);
                let sinc = if x.abs() < 1e-10 { 1. } else { x.sin() / x };
                let window = 0.5 + 0.5 * (std::f64::consts::PI * d / 5.).cos();
                let weight = (sinc * window.max(0.)) as f32;
                if let Some(source) = usize::try_from(j).ok().and_then(|j| input.get(j)) {
                    frame[0] += source[0] * weight;
                    frame[1] += source[1] * weight;
                    sum += weight;
                }
            }
            if sum != 0. {
                for v in frame {
                    *v = (*v / sum * gain).clamp(-1., 1.);
                }
            }
        }
        out
    }
}

pub(crate) struct Bluetooth {
    encoder: Encoder,
    pub speaker: SpeakerQueue,
    haptics: VecDeque<[f32; 2]>,
    counters: StreamCounters,
    next: Instant,
    speaker_until: Instant,
    haptics_until: Instant,
    speaker_started: bool,
}
impl Bluetooth {
    pub fn new() -> Result<Self, String> {
        let mut encoder =
            Encoder::new(48000, Channels::Stereo, Application::Audio).map_err(|e| e.to_string())?;
        encoder
            .set_bitrate(Bitrate::Bits(160000))
            .map_err(|e| e.to_string())?;
        encoder.set_vbr(false).map_err(|e| e.to_string())?;
        encoder
            .set_bandwidth(Bandwidth::Fullband)
            .map_err(|e| e.to_string())?;
        encoder
            .set_signal(Signal::Music)
            .map_err(|e| e.to_string())?;
        encoder.set_complexity(5).map_err(|e| e.to_string())?;
        let now = Instant::now();
        Ok(Self {
            encoder,
            speaker: Default::default(),
            haptics: Default::default(),
            counters: Default::default(),
            next: now,
            speaker_until: now,
            haptics_until: now,
            speaker_started: false,
        })
    }
    pub fn push_speaker(&mut self, pcm: &[[f32; 2]], now: Instant) {
        if now >= self.speaker_until {
            self.speaker = SpeakerQueue::default();
            let _ = self.encoder.reset_state();
            self.speaker_started = false;
        }
        self.speaker.push(pcm);
        self.speaker_until = now + Duration::from_millis(200);
    }
    pub fn push_haptics(&mut self, pcm: &[u8], gain: f32, now: Instant) {
        if now >= self.haptics_until {
            self.haptics.clear();
        }
        self.haptics.extend(pcm.chunks_exact(4).map(|f| {
            [
                i16::from_le_bytes([f[0], f[1]]) as f32 / 32768. * gain,
                i16::from_le_bytes([f[2], f[3]]) as f32 / 32768. * gain,
            ]
        }));
        while self.haptics.len() > 300 {
            self.haptics.pop_front();
        }
        self.haptics_until = now + Duration::from_millis(200);
    }
    pub fn haptics_active(&self, now: Instant) -> bool {
        now < self.haptics_until
    }
    fn haptic_block(&mut self) -> [u8; HAPTIC_FRAME] {
        let mut out = [0; HAPTIC_FRAME];
        for f in out.chunks_exact_mut(2) {
            let v = self.haptics.pop_front().unwrap_or([0.; 2]);
            f[0] = stream::haptic_sample(v[0]);
            f[1] = stream::haptic_sample(v[1]);
        }
        out
    }
    pub fn next(
        &mut self,
        now: Instant,
        headset: bool,
        microphone: bool,
        gain: f32,
    ) -> Result<Option<Vec<u8>>, String> {
        if now < self.speaker_until && self.speaker.frames.len() >= 1024 {
            self.speaker_started = true;
        }
        let speaker = now < self.speaker_until && self.speaker_started;
        let haptics = self.haptics_active(now);
        if now < self.next || (!speaker && !haptics) {
            return Ok(None);
        }
        let period = if speaker { PERIOD * 2 } else { PERIOD };
        // 调度落后时移到当前时钟，限制追赶包，保持手柄缓冲有界。
        self.next = if now.saturating_duration_since(self.next) > period * 2 {
            now + period
        } else {
            self.next + period
        };
        let mut out = [0; stream::MAX_REPORT];
        let report = if speaker {
            let mut opus = [[0; OPUS_FRAME]; 2];
            for frame in &mut opus {
                let count = self
                    .encoder
                    .encode_float(&self.speaker.block(gain), frame)
                    .map_err(|e| e.to_string())?;
                if count != OPUS_FRAME {
                    return Err("controller_speaker_opus_size".into());
                }
            }
            if haptics {
                let tactile = [self.haptic_block(), self.haptic_block()];
                stream::build_audio_with_microphone(
                    &mut self.counters,
                    &opus,
                    &tactile,
                    headset,
                    Some(microphone),
                    &mut out,
                )
            } else {
                stream::build_audio_without_haptics(
                    &mut self.counters,
                    &opus,
                    headset,
                    Some(microphone),
                    &mut out,
                )
            }
        } else {
            let tactile = self.haptic_block();
            stream::build_with_microphone(&mut self.counters, &tactile, Some(microphone), &mut out)
        };
        Ok(Some(report.to_vec()))
    }
    pub fn microphone_control(&mut self, enabled: bool) -> Vec<u8> {
        let mut out = [0; stream::REPORT_LEN];
        stream::build_audio_control(&mut self.counters, 2 | u8::from(enabled), &mut out).to_vec()
    }
}

pub(crate) struct Voice {
    decoder: Decoder,
    counter: Option<u8>,
}
impl Voice {
    pub fn new() -> Result<Self, String> {
        Ok(Self {
            decoder: Decoder::new(48000, Channels::Stereo).map_err(|e| e.to_string())?,
            counter: None,
        })
    }
    pub fn decode(
        &mut self,
        counter: u8,
        data: &[u8; 71],
        gain: f32,
    ) -> Result<Vec<[f32; 480]>, String> {
        let gap = self.counter.map(|c| counter.wrapping_sub(c)).unwrap_or(1);
        if gap == 0 || gap >= 128 {
            return Ok(Vec::new());
        }
        if gap > 4 {
            self.decoder.reset_state().map_err(|e| e.to_string())?;
        }
        let mut result = Vec::new();
        let mut pcm = [0.; 960];
        for _ in 1..gap.min(4) {
            if gap <= 4 && self.decoder.decode_float(&[], &mut pcm, false).is_ok() {
                result.push(mono(&pcm, gain));
            }
        }
        let count = self
            .decoder
            .decode_float(data, &mut pcm, false)
            .map_err(|e| e.to_string())?;
        if count != 480 {
            return Err("controller_microphone_frame_size".into());
        }
        self.counter = Some(counter);
        result.push(mono(&pcm, gain));
        Ok(result)
    }
}
fn mono(pcm: &[f32; 960], gain: f32) -> [f32; 480] {
    std::array::from_fn(|i| ((pcm[i * 2] + pcm[i * 2 + 1]) * 0.5 * gain).clamp(-1., 1.))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn speaker_clock_crc_and_microphone_capture_vector() {
        let mut bt = Bluetooth::new().unwrap();
        let now = Instant::now();
        let tone: Vec<_> = (0..2048)
            .map(|i| [(i as f32 * 0.057).sin() * 0.2; 2])
            .collect();
        bt.push_speaker(&tone, now);
        let report = bt.next(now, false, false, 1.).unwrap().unwrap();
        assert_eq!(report.len(), 547);
        assert_eq!(report[0], 0x39);
        assert_eq!(report[12], 0xf4);
        assert_eq!(report[4] & 1, 0);
        assert!(super::super::crc::verify(0xa2, &report));
        assert!(bt.next(now + PERIOD, false, false, 1.).unwrap().is_none());
        assert!(bt
            .next(now + PERIOD * 2, false, false, 1.)
            .unwrap()
            .is_some());
        // DSZ 真实 Edge 录音向量：相同报告 ID/长度/CRC，类型 2 归录音。
        let hex = "31 12 00 D4 7E CE 2B EF 0E 45 AC 7B AB 01 FF DA C3 0D 66 CE 3A 3C 87 D9 95 68 7F 1F ED 42 0F B5 3B EF 67 03 CE 5E D3 8C 25 E0 C4 6F 63 3B DC C4 7C C2 F5 C1 56 7D C4 F8 AE AB A0 96 89 5B 68 94 2A DD 21 B0 13 5F 8C 3C 80 24 47 A5 39 73";
        let mut report: Vec<_> = hex
            .split_whitespace()
            .map(|v| u8::from_str_radix(v, 16).unwrap())
            .collect();
        let (counter, frame) = super::super::microphone_packet(&report).unwrap();
        let mut voice = Voice::new().unwrap();
        assert_eq!(voice.decode(counter, &frame, 1.).unwrap().len(), 1);
        assert!(voice.decode(counter, &frame, 1.).unwrap().is_empty());
        let mut sony = crate::hid::Sony::new(
            crate::hid::Model::DualSense,
            crate::hid::Transport::Bluetooth,
        );
        assert!(sony.parse(&report, now).is_none());
        report[7] ^= 1;
        assert!(super::super::microphone_packet(&report).is_none());
    }
}
