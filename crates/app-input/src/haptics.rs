//! USB 触觉使用独立四声道端点，游戏音频保持原媒体输出。
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use serde::Serialize;
use std::{
    collections::VecDeque,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::Instant,
};
mod resampler;
mod runtime;
use resampler::Resampler;
pub(crate) use runtime::Route;
pub use runtime::Runtime;
pub use runtime::Statistics;
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Endpoint {
    pub id: String,
    pub name: String,
}
struct Queue {
    samples: VecDeque<f32>,
    speaker: VecDeque<[f32; 2]>,
    speaker_last: Instant,
    error: Option<String>,
    last: Instant,
    gate: Arc<AtomicU64>,
    epoch: u64,
}
pub struct Output {
    _stream: cpal::Stream,
    queue: Arc<Mutex<Queue>>,
    resampler: Resampler,
}
fn candidates() -> Vec<(Endpoint, cpal::Device, cpal::SupportedStreamConfig)> {
    let Ok(devices) = cpal::default_host().output_devices() else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for device in devices {
        let Ok(description) = device.description() else {
            continue;
        };
        let name = description.name().to_owned();
        let Ok(identity) = device.id() else { continue };
        let id = identity.to_string();
        let Ok(configs) = device.supported_output_configs() else {
            continue;
        };
        let config = configs
            .filter(|c| {
                c.channels() == 4 && c.min_sample_rate() <= 48000 && c.max_sample_rate() >= 48000
            })
            .filter(|c| {
                matches!(
                    c.sample_format(),
                    cpal::SampleFormat::F32 | cpal::SampleFormat::I16
                )
            })
            .max_by_key(|c| c.sample_format() == cpal::SampleFormat::F32);
        if let Some(config) = config {
            found.push((
                Endpoint { id, name },
                device,
                config.with_sample_rate(48000),
            ));
        }
    }
    found
}
pub fn endpoints() -> Vec<Endpoint> {
    candidates().into_iter().map(|c| c.0).collect()
}
impl Output {
    pub fn new(id: &str, gate: Arc<AtomicU64>, epoch: u64) -> Result<Self, String> {
        let (_, device, config) = candidates()
            .into_iter()
            .find(|c| c.0.id == id)
            .ok_or("haptics_endpoint_disconnected")?;
        let queue = Arc::new(Mutex::new(Queue {
            samples: VecDeque::new(),
            speaker: VecDeque::new(),
            speaker_last: Instant::now() - std::time::Duration::from_secs(1),
            error: None,
            last: Instant::now() - std::time::Duration::from_secs(1),
            gate,
            epoch,
        }));
        let failed = queue.clone();
        let errors = move |error: cpal::StreamError| {
            let mut q = failed.lock().unwrap_or_else(|e| e.into_inner());
            q.samples.clear();
            q.speaker.clear();
            q.error = Some(error.to_string());
        };
        let buffer = queue.clone();
        let stream = match config.sample_format() {
            cpal::SampleFormat::F32 => device.build_output_stream(
                &config.config(),
                move |out: &mut [f32], _| render(out, &buffer, |v| v),
                errors,
                None,
            ),
            cpal::SampleFormat::I16 => device.build_output_stream(
                &config.config(),
                move |out: &mut [i16], _| render(out, &buffer, |v| (v * 32767.).round() as i16),
                errors,
                None,
            ),
            _ => return Err("haptics_sample_format".into()),
        }
        .map_err(|e| e.to_string())?;
        stream.play().map_err(|e| e.to_string())?;
        Ok(Self {
            _stream: stream,
            queue,
            resampler: Resampler::default(),
        })
    }
    pub fn push(&mut self, pcm: &[u8], gain: f32) -> Result<(), String> {
        if pcm.len() % 4 != 0 || pcm.len() > 12000 {
            return Err("invalid_haptics_pcm".into());
        }
        let stale = {
            let mut q = self.queue.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(error) = &q.error {
                return Err(error.clone());
            }
            let stale = q.last.elapsed().as_millis() > 200;
            if stale {
                q.samples.clear();
            }
            stale
        };
        if stale {
            self.resampler = Resampler::default();
        }
        // 滤波在队列锁外执行，播放回调持续消费已提交的样本。
        let samples = self.resampler.process(pcm, gain);
        let mut q = self.queue.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(error) = &q.error {
            return Err(error.clone());
        }
        q.last = Instant::now();
        q.samples.extend(samples);
        // 保持 100ms 有界队列，积压时丢弃完整旧帧。
        while q.samples.len() > 4800 * 4 {
            for _ in 0..4 {
                q.samples.pop_front();
            }
        }
        Ok(())
    }
    pub fn speaker(&mut self, pcm: &[[f32; 2]], gain: f32) {
        let mut q = self.queue.lock().unwrap_or_else(|e| e.into_inner());
        q.speaker_last = Instant::now();
        q.speaker
            .extend(pcm.iter().map(|f| [f[0] * gain, f[1] * gain]));
        while q.speaker.len() > 4800 {
            q.speaker.pop_front();
        }
    }
    pub fn active(&self) -> bool {
        self.queue
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .last
            .elapsed()
            .as_millis()
            <= 200
    }
    pub fn failed(&self) -> Option<String> {
        self.queue
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .error
            .clone()
    }
}
fn render<T: Copy>(out: &mut [T], queue: &Mutex<Queue>, sample: impl Fn(f32) -> T) {
    let mut q = queue.lock().unwrap_or_else(|e| e.into_inner());
    if q.gate.load(Ordering::Acquire) != q.epoch {
        q.samples.clear();
        q.speaker.clear();
    }
    if q.last.elapsed().as_millis() > 200 {
        q.samples.clear();
    }
    if q.speaker_last.elapsed().as_millis() > 200 {
        q.speaker.clear();
    }
    for frame in out.chunks_mut(4) {
        let voice = q.speaker.pop_front().unwrap_or([0.; 2]);
        for (channel, value) in frame.iter_mut().enumerate() {
            let tactile = q.samples.pop_front().unwrap_or(0.);
            *value =
                sample((tactile + if channel < 2 { voice[channel] } else { 0. }).clamp(-1., 1.));
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn output_gate_clears_samples_from_previous_route() {
        let gate = Arc::new(AtomicU64::new(2));
        let queue = Mutex::new(Queue {
            samples: VecDeque::from([0.5, 0.5, 0.5, 0.5]),
            speaker: VecDeque::from([[0.2, 0.3]]),
            speaker_last: Instant::now(),
            error: None,
            last: Instant::now(),
            gate: gate.clone(),
            epoch: 1,
        });
        let mut out = [1.; 4];
        render(&mut out, &queue, |v| v);
        assert_eq!(out, [0.; 4]);
        assert!(queue.lock().unwrap().samples.is_empty());
        // USB 声音与触觉同时提交时，前后两组声道各自保持波形。
        {
            let mut q = queue.lock().unwrap();
            q.epoch = 2;
            q.samples.extend([0., 0., 0.4, -0.4]);
            q.speaker.push_back([0.2, 0.3]);
        }
        render(&mut out, &queue, |v| v);
        assert_eq!(out, [0.2, 0.3, 0.4, -0.4]);
        gate.store(3, Ordering::Release);
        render(&mut out, &queue, |v| v);
        assert_eq!(out, [0.; 4]);
    }
}
