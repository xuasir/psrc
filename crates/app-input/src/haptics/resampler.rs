//! 3kHz 双声道触觉转为 48kHz 四声道，滤波参数参考 example 使用的 SDL2。
use std::sync::OnceLock;

const FACTOR: usize = 16;
const RADIUS: usize = 5;
const TAPS: usize = RADIUS * 2;

#[derive(Default)]
pub(super) struct Resampler {
    history: [[f32; 2]; TAPS],
}

impl Resampler {
    pub(super) fn process(&mut self, pcm: &[u8], gain: f32) -> Vec<f32> {
        let mut result = Vec::with_capacity(pcm.len() * FACTOR);
        let phases = phases();
        for frame in pcm.chunks_exact(4) {
            self.history.copy_within(..TAPS - 1, 1);
            self.history[0] = [
                i16::from_le_bytes([frame[0], frame[1]]) as f32 / 32768. * gain,
                i16::from_le_bytes([frame[2], frame[3]]) as f32 / 32768. * gain,
            ];
            // 保存跨包历史，以 5 个源样本的固定延迟保留滤波器两翼。
            for coefficients in phases {
                let mut tactile = [0.; 2];
                for (sample, coefficient) in self.history.iter().zip(coefficients) {
                    tactile[0] += sample[0] * coefficient;
                    tactile[1] += sample[1] * coefficient;
                }
                result.extend([0., 0., tactile[0].clamp(-1., 1.), tactile[1].clamp(-1., 1.)]);
            }
        }
        result
    }
}

fn phases() -> &'static [[f32; TAPS]; FACTOR] {
    static PHASES: OnceLock<[[f32; TAPS]; FACTOR]> = OnceLock::new();
    PHASES.get_or_init(|| {
        // SDL2 默认采用 5 个零交叉、80dB Kaiser 窗；整数倍率只需 16 个相位。
        let beta = 0.1102 * (80. - 8.7);
        let denominator = bessel_i0(beta);
        std::array::from_fn(|phase| {
            let mut coefficients: [f32; TAPS] = std::array::from_fn(|tap| {
                let distance = tap as f64 - RADIUS as f64 + phase as f64 / FACTOR as f64;
                let angle = std::f64::consts::PI * distance;
                let sinc = if angle == 0. { 1. } else { angle.sin() / angle };
                let relative = distance / RADIUS as f64;
                let window =
                    bessel_i0(beta * (1. - relative * relative).max(0.).sqrt()) / denominator;
                (sinc * window) as f32
            });
            let sum: f32 = coefficients.iter().sum();
            for value in &mut coefficients {
                *value /= sum;
            }
            coefficients
        })
    })
}

fn bessel_i0(value: f64) -> f64 {
    let mut sum = 1.;
    let mut term = 1.;
    for order in 1..=32 {
        term *= (value / (2. * order as f64)).powi(2);
        sum += term;
        if term < 1e-16 * sum {
            break;
        }
    }
    sum
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packet_boundaries_preserve_waveform_and_tactile_channel_gain() {
        let pcm: Vec<u8> = (0..90i16)
            .flat_map(|frame| {
                let sample = frame * 200 - 8000;
                [sample.to_le_bytes(), (-sample).to_le_bytes()].concat()
            })
            .collect();
        let whole = Resampler::default().process(&pcm, 1.);
        let mut split = Resampler::default();
        let mut packets = Vec::new();
        for packet in pcm.chunks(28) {
            packets.extend(split.process(packet, 1.));
        }
        assert_eq!(packets, whole);
        assert_eq!(whole.len(), 90 * FACTOR * 4);
        let half = Resampler::default().process(&pcm, 0.5);
        for (full, half) in whole.chunks_exact(4).zip(half.chunks_exact(4)) {
            assert_eq!(&full[..2], &[0., 0.]);
            assert_eq!(full[2], -full[3]);
            assert!((half[2] - full[2] * 0.5).abs() < 1e-6);
        }
    }

    #[test]
    fn bandlimited_interpolation_preserves_tones_and_rejects_sampling_images() {
        for frequency in [300., 900.] {
            let pcm: Vec<u8> = (0..300)
                .flat_map(|frame| {
                    let wave = (std::f64::consts::TAU * frequency * frame as f64 / 3000.).sin();
                    [((wave * 16384.).round() as i16).to_le_bytes(), [0; 2]].concat()
                })
                .collect();
            let result = Resampler::default().process(&pcm, 1.);
            let mut error = 0.;
            let mut image_sin = 0.;
            let mut image_cos = 0.;
            let mut count = 0;
            for (frame, samples) in result.chunks_exact(4).enumerate().skip(30 * FACTOR) {
                let time = (frame as f64 / FACTOR as f64 - RADIUS as f64) / 3000.;
                let expected = 0.5 * (std::f64::consts::TAU * frequency * time).sin();
                error += (samples[2] as f64 - expected).powi(2);
                let image = std::f64::consts::TAU * (3000. - frequency) * time;
                image_sin += samples[2] as f64 * image.sin();
                image_cos += samples[2] as f64 * image.cos();
                assert_eq!(samples[3], 0.);
                count += 1;
            }
            let normalized_error = (error / count as f64).sqrt() / (0.5 / 2f64.sqrt());
            let image_amplitude = 2. * image_sin.hypot(image_cos) / count as f64;
            assert!(
                normalized_error < 0.035,
                "{frequency}Hz error={normalized_error}"
            );
            assert!(
                image_amplitude < 0.01,
                "{frequency}Hz image={image_amplitude}"
            );
        }
    }
}
