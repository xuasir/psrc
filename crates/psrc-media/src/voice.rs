//! 所有输入共用软件回声消除、降噪与录音增益。
use crate::capture::{CaptureConverter, SampleFormat};
use std::{
    collections::VecDeque,
    ffi::c_void,
    ptr::NonNull,
    time::{Duration, Instant},
};

const FRAME: usize = 480;
const REFERENCE_SAMPLES: usize = FRAME * 2;
const FRAME_TIME: Duration = Duration::from_millis(10);
const REFERENCE_LIMIT: usize = 64;

unsafe extern "C" {
    fn speex_echo_state_init_mc(
        frame_size: i32,
        filter_length: i32,
        microphones: i32,
        speakers: i32,
    ) -> *mut c_void;
    fn speex_echo_state_destroy(state: *mut c_void);
    fn speex_echo_state_reset(state: *mut c_void);
    fn speex_echo_ctl(state: *mut c_void, request: i32, value: *mut c_void) -> i32;
    fn speex_echo_cancellation(
        state: *mut c_void,
        input: *const i16,
        playback: *const i16,
        output: *mut i16,
    );
    fn speex_preprocess_state_init(frame_size: i32, rate: i32) -> *mut c_void;
    fn speex_preprocess_state_destroy(state: *mut c_void);
    fn speex_preprocess_ctl(state: *mut c_void, request: i32, value: *mut c_void) -> i32;
    fn speex_preprocess_run(state: *mut c_void, pcm: *mut i16) -> i32;
}

struct Speex {
    echo: NonNull<c_void>,
    noise: NonNull<c_void>,
}
// 状态独占，所有调用由播放器同一互斥锁串行执行；移动状态保留唯一所有权。
unsafe impl Send for Speex {}
impl Speex {
    fn new() -> Result<Self, String> {
        unsafe {
            let echo = NonNull::new(speex_echo_state_init_mc(FRAME as i32, 12000, 1, 2))
                .ok_or("voice_echo_state")?;
            let Some(noise) = NonNull::new(speex_preprocess_state_init(FRAME as i32, 48000)) else {
                speex_echo_state_destroy(echo.as_ptr());
                return Err("voice_noise_state".into());
            };
            let state = Self { echo, noise };
            let mut rate = 48000i32;
            if speex_echo_ctl(echo.as_ptr(), 24, (&mut rate as *mut i32).cast()) != 0
                || speex_preprocess_ctl(noise.as_ptr(), 24, echo.as_ptr()) != 0
            {
                return Err("voice_dsp_config".into());
            }
            // 显式增益在处理完成后施加；AGC 保持关闭，降噪与残余回声抑制启用。
            for (request, mut value) in [(0, 1i32), (2, 0), (18, -20), (20, -40), (22, -15)] {
                if speex_preprocess_ctl(noise.as_ptr(), request, (&mut value as *mut i32).cast())
                    != 0
                {
                    return Err("voice_dsp_config".into());
                }
            }
            Ok(state)
        }
    }
    fn process(
        &mut self,
        input: &[f32; FRAME],
        playback: &[i16; REFERENCE_SAMPLES],
    ) -> [f32; FRAME] {
        let input = input.map(pcm16);
        let mut output = [0i16; FRAME];
        unsafe {
            speex_echo_cancellation(
                self.echo.as_ptr(),
                input.as_ptr(),
                playback.as_ptr(),
                output.as_mut_ptr(),
            );
            speex_preprocess_run(self.noise.as_ptr(), output.as_mut_ptr());
        }
        output.map(|sample| sample as f32 / 32768.)
    }
}
impl Drop for Speex {
    fn drop(&mut self) {
        unsafe {
            // 预处理器借用 echo 状态，按借用关系顺序释放。
            speex_preprocess_state_destroy(self.noise.as_ptr());
            speex_echo_state_destroy(self.echo.as_ptr());
        }
    }
}
fn finite(sample: f32) -> f32 {
    if sample.is_finite() {
        sample.clamp(-1., 1.)
    } else {
        0.
    }
}
fn pcm16(sample: f32) -> i16 {
    (finite(sample) * 32768.).round().clamp(-32768., 32767.) as i16
}
struct Reference {
    at: Instant,
    pcm: [i16; REFERENCE_SAMPLES],
}

#[derive(Default)]
pub struct MicrophoneProcessor {
    dsp: Option<Speex>,
    reference: VecDeque<Reference>,
    converter: Option<(u32, u8, CaptureConverter)>,
    partial_reference: Vec<[f32; 2]>,
    next_playback: Option<Instant>,
    last_capture: Option<Instant>,
}
impl MicrophoneProcessor {
    pub fn configure(&mut self, software_processing: bool) -> Result<(), String> {
        if self.dsp.is_some() == software_processing {
            return Ok(());
        }
        self.reset();
        if software_processing {
            self.dsp = Some(Speex::new()?);
        }
        Ok(())
    }
    pub fn reset(&mut self) {
        self.dsp = None;
        self.reference.clear();
        self.converter = None;
        self.partial_reference.clear();
        self.next_playback = None;
        self.last_capture = None;
    }
    /// 主音频沿原播放出口提交，同一 PCM 用作 AEC 参考，最多保留 640ms。
    pub fn playback(
        &mut self,
        pcm: &[u8],
        channels: u8,
        rate: u32,
        gain: f32,
        now: Instant,
        delay: Duration,
    ) -> Result<(), String> {
        if self.dsp.is_none() {
            return Ok(());
        }
        if channels == 0
            || channels > 8
            || !(8000..=192000).contains(&rate)
            || pcm.len() % (channels as usize * 4) != 0
            || pcm.len() > rate as usize / 10 * channels as usize * 4
            || !gain.is_finite()
            || !(0.0..=2.).contains(&gain)
            || delay > Duration::from_millis(200)
        {
            return Err("voice_reference_pcm".into());
        }
        if self
            .converter
            .as_ref()
            .is_none_or(|(r, c, _)| (*r, *c) != (rate, channels))
        {
            self.converter = Some((
                rate,
                channels,
                CaptureConverter::new(rate, channels as u32, SampleFormat::Float32)?,
            ));
            self.reference.clear();
            self.partial_reference.clear();
            self.next_playback = None;
        }
        let mut frames = Vec::new();
        if rate == 48000 {
            // 已是 48kHz 时直接分帧，参考与当前播放包保持同一采样时钟。
            for samples in pcm.chunks_exact(channels as usize * 4) {
                let left = finite(f32::from_le_bytes(samples[..4].try_into().unwrap()));
                let right = if channels > 1 {
                    finite(f32::from_le_bytes(samples[4..8].try_into().unwrap()))
                } else {
                    left
                };
                // 左右参考独立，反相立体声音频保持完整参考信号。
                self.partial_reference.push([left, right]);
                if self.partial_reference.len() == FRAME {
                    let frame: [f32; REFERENCE_SAMPLES] =
                        std::array::from_fn(|index| self.partial_reference[index / 2][index % 2]);
                    frames.push(frame);
                    self.partial_reference.clear();
                }
            }
        } else {
            self.converter.as_mut().unwrap().2.push(
                Some(pcm),
                pcm.len() / channels as usize / 4,
                |frame| frames.push(std::array::from_fn(|index| frame[index / 2])),
            )?;
        }
        let earliest = now + delay;
        // 连续参考沿采样时钟推进，网络批次到达抖动保持在参考队列预算内。
        let mut at = self
            .next_playback
            .filter(|next| {
                *next + Duration::from_millis(100) >= now
                    && *next <= earliest + Duration::from_millis(500)
            })
            .unwrap_or(earliest);
        for frame in frames {
            if self.reference.len() == REFERENCE_LIMIT {
                self.reference.pop_front();
            }
            self.reference.push_back(Reference {
                at,
                pcm: frame.map(|sample| pcm16(sample * gain)),
            });
            at += FRAME_TIME;
        }
        self.next_playback = Some(at);
        Ok(())
    }
    pub fn process(
        &mut self,
        pcm: &[f32; FRAME],
        gain: f32,
        captured: Instant,
    ) -> Result<[f32; FRAME], String> {
        if !gain.is_finite() || !(0.0..=2.).contains(&gain) {
            return Err("microphone_gain".into());
        }
        if self.last_capture.is_some_and(|last| {
            captured
                .checked_duration_since(last)
                .is_none_or(|gap| gap > Duration::from_millis(80))
        }) {
            // 采集停滞或时间倒退时，释放旧参考并复位回声滤波器。
            self.reference.clear();
            self.converter = None;
            self.partial_reference.clear();
            self.next_playback = None;
            if let Some(dsp) = &mut self.dsp {
                unsafe { speex_echo_state_reset(dsp.echo.as_ptr()) };
            }
        }
        self.last_capture = Some(captured);
        let mut playback = [0i16; REFERENCE_SAMPLES];
        while self
            .reference
            .front()
            .is_some_and(|reference| reference.at <= captured)
        {
            let reference = self.reference.pop_front().unwrap();
            if captured.duration_since(reference.at) < FRAME_TIME * 2 {
                playback = reference.pcm;
            }
        }
        let output = self
            .dsp
            .as_mut()
            .map_or_else(|| pcm.map(finite), |dsp| dsp.process(pcm, &playback));
        Ok(output.map(|sample| finite(sample * gain)))
    }
}

#[cfg(test)]
mod tests;
