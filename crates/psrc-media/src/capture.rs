//! 原生采集格式统一为 48kHz 单声道与固定 10ms 帧；历史由采集代次拥有。
use std::collections::VecDeque;

#[derive(Clone, Copy, Debug)]
pub enum SampleFormat {
    Float32,
    Pcm16,
    Pcm24,
    Pcm32,
}
impl SampleFormat {
    pub fn bytes(self) -> usize {
        match self {
            Self::Pcm16 => 2,
            Self::Pcm24 => 3,
            _ => 4,
        }
    }
    fn read(self, data: &[u8]) -> f32 {
        let sample = match self {
            Self::Float32 => f32::from_le_bytes(data.try_into().unwrap()),
            Self::Pcm16 => i16::from_le_bytes(data.try_into().unwrap()) as f32 / 32768.,
            Self::Pcm24 => {
                ((data[0] as i32) | ((data[1] as i32) << 8) | ((data[2] as i32) << 16))
                    .wrapping_shl(8) as f32
                    / 2147483648.
            }
            Self::Pcm32 => i32::from_le_bytes(data.try_into().unwrap()) as f32 / 2147483648.,
        };
        if sample.is_finite() {
            sample.clamp(-1., 1.)
        } else {
            0.
        }
    }
}
pub struct CaptureConverter {
    rate: u32,
    channels: usize,
    format: SampleFormat,
    input: VecDeque<f32>,
    position: u64,
    frame: Vec<f32>,
}
impl CaptureConverter {
    pub fn new(rate: u32, channels: u32, format: SampleFormat) -> Result<Self, String> {
        if !(8000..=192000).contains(&rate) || !(1..=8).contains(&channels) {
            return Err("采集格式超出支持范围".into());
        }
        Ok(Self {
            rate,
            channels: channels as usize,
            format,
            input: VecDeque::new(),
            position: 0,
            frame: Vec::with_capacity(480),
        })
    }
    pub fn reset(&mut self) {
        self.input.clear();
        self.frame.clear();
        self.position = 0;
    }
    pub fn push(
        &mut self,
        data: Option<&[u8]>,
        frames: usize,
        mut emit: impl FnMut([f32; 480]),
    ) -> Result<(), String> {
        let stride = self.channels * self.format.bytes();
        if frames > self.rate as usize || data.is_some_and(|data| data.len() != frames * stride) {
            return Err("采集包长度无效".into());
        }
        // 逐源帧推进，采集缓存最大保留两点插值历史，避免大系统包放大内存。
        for index in 0..frames {
            let mono = data.map_or(0., |data| {
                data[index * stride..(index + 1) * stride]
                    .chunks_exact(self.format.bytes())
                    .map(|sample| self.format.read(sample))
                    .sum::<f32>()
                    / self.channels as f32
            });
            self.input.push_back(mono);
            while self.position / 48000 + 1 < self.input.len() as u64 {
                let index = (self.position / 48000) as usize;
                let fraction = (self.position % 48000) as f32 / 48000.;
                self.frame
                    .push(self.input[index] * (1. - fraction) + self.input[index + 1] * fraction);
                self.position += self.rate as u64;
                if self.frame.len() == 480 {
                    let mut frame = [0.; 480];
                    frame.copy_from_slice(&self.frame);
                    self.frame.clear();
                    emit(frame);
                }
            }
            let discard =
                (self.position / 48000).min(self.input.len().saturating_sub(1) as u64) as usize;
            self.input.drain(..discard);
            self.position -= discard as u64 * 48000;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn resampling_is_packet_boundary_independent_and_frames_are_ten_ms() {
        let data: Vec<u8> = (0..1000)
            .flat_map(|index| {
                let sample = (index as f32 / 1000.).to_le_bytes();
                [sample, sample].concat()
            })
            .collect();
        let run = |chunks: &[&[u8]]| {
            let mut converter = CaptureConverter::new(44100, 2, SampleFormat::Float32).unwrap();
            let mut output = Vec::new();
            for chunk in chunks {
                converter
                    .push(Some(chunk), chunk.len() / 8, |frame| output.push(frame))
                    .unwrap();
            }
            output
        };
        let full = run(&[&data]);
        assert_eq!(full.len(), 2);
        assert_eq!(full, run(&[&data[..3000], &data[3000..]]));
        assert!(full
            .iter()
            .flatten()
            .all(|v| v.is_finite() && (0.0..=1.).contains(v)));
    }
    #[test]
    fn discontinuity_discards_partial_frames_and_pcm24_sign_is_preserved() {
        let mut converter = CaptureConverter::new(48000, 1, SampleFormat::Pcm24).unwrap();
        converter
            .push(None, 200, |_| panic!("部分帧保持缓存"))
            .unwrap();
        converter.reset();
        let data = [0, 0, 128].repeat(481);
        let mut output = Vec::new();
        converter
            .push(Some(&data), 481, |frame| output.push(frame))
            .unwrap();
        assert_eq!(output.len(), 1);
        assert!(output[0].iter().all(|v| *v == -1.));
        assert_eq!(
            crate::audio::MicrophoneEncoder::new()
                .unwrap()
                .encode(&output[0])
                .unwrap()
                .len(),
            40
        );
    }
}
