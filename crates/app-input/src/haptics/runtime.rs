//! 设备音频的唯一执行域：USB 四声道、蓝牙封包和语音解码共享代次门控。
use super::{endpoints, Endpoint, Output};
use crate::dualsense::audio::{Bluetooth, Voice};
use serde::Serialize;
use std::{
    collections::VecDeque,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex,
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};
#[cfg(test)]
mod tests;

#[derive(Clone, Default, PartialEq)]
pub(crate) struct Route {
    pub generation: u64,
    pub device: Option<String>,
    pub endpoint: Option<String>,
    pub bluetooth: bool,
    pub headset: bool,
    pub gain: f32,
    pub speaker_gain: f32,
    pub microphone: bool,
    pub session_microphone: bool,
    pub test_microphone_gain: f32,
}
#[derive(Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Statistics {
    pub output_ready: bool,
    pub speaker_active: bool,
    pub microphone_active: bool,
    pub speaker_packets: u64,
    pub microphone_packets: u64,
    pub microphone_frames: u64,
    pub microphone_peak: f32,
    pub dropped: u64,
}
enum Input {
    Haptics(Vec<u8>),
    Speaker(Vec<[f32; 2]>),
    Microphone(u8, [u8; 71]),
}
#[derive(Default)]
struct Shared {
    route: Route,
    input: VecDeque<(Instant, Input)>,
    reports: VecDeque<(u64, Vec<u8>)>,
    voice: VecDeque<[f32; 480]>,
    endpoints: Vec<Endpoint>,
    active: Option<String>,
    error: Option<String>,
    probe_ms: u64,
    stats: Statistics,
    speaker_last: Option<Instant>,
    microphone_last: Option<Instant>,
}
pub struct Runtime {
    shared: Arc<Mutex<Shared>>,
    epoch: Arc<AtomicU64>,
    stop: Arc<AtomicBool>,
    thread: Mutex<Option<JoinHandle<()>>>,
    catalog: Mutex<Option<JoinHandle<()>>>,
}
impl Runtime {
    pub fn new() -> Self {
        let shared = Arc::new(Mutex::new(Shared::default()));
        let epoch = Arc::new(AtomicU64::new(1));
        let stop = Arc::new(AtomicBool::new(false));
        let catalog_data = shared.clone();
        let catalog_stop = stop.clone();
        let catalog = std::thread::Builder::new()
            .name("psrc-controller-endpoints".into())
            .spawn(move || {
                while !catalog_stop.load(Ordering::Acquire) {
                    let start = Instant::now();
                    let found = endpoints();
                    {
                        let mut s = catalog_data.lock().unwrap_or_else(|e| e.into_inner());
                        s.endpoints = found;
                        s.probe_ms = start.elapsed().as_millis().min(u64::MAX as u128) as u64;
                    }
                    for _ in 0..50 {
                        if catalog_stop.load(Ordering::Acquire) {
                            return;
                        }
                        std::thread::sleep(Duration::from_millis(100));
                    }
                }
            })
            .ok();
        let data = shared.clone();
        let gate = epoch.clone();
        let quitting = stop.clone();
        let thread = std::thread::Builder::new()
            .name("psrc-controller-audio".into())
            .spawn(move || {
                let mut route = Route::default();
                let mut output: Option<Output> = None;
                let mut bt: Option<Bluetooth> = None;
                let mut voice: Option<Voice> = None;
                let mut retry_at = Instant::now();
                let mut current_epoch = 0;
                while !quitting.load(Ordering::Acquire) {
                    let now = Instant::now();
                    let (current, epoch, input) = {
                        let mut s = data.lock().unwrap_or_else(|e| e.into_inner());
                        (
                            s.route.clone(),
                            gate.load(Ordering::Acquire),
                            s.input.drain(..).collect::<Vec<_>>(),
                        )
                    };
                    if current_epoch != epoch {
                        output = None;
                        bt = None;
                        voice = None;
                        route = current;
                        current_epoch = epoch;
                        retry_at = now;
                        if route.bluetooth && route.device.is_some() {
                            match Bluetooth::new() {
                                Ok(mut value) => {
                                    let report = value.microphone_control(route.microphone);
                                    let mut s = data.lock().unwrap_or_else(|e| e.into_inner());
                                    if gate.load(Ordering::Acquire) == epoch {
                                        s.reports.push_back((epoch, report));
                                    }
                                    bt = Some(value);
                                }
                                Err(e) => {
                                    data.lock().unwrap_or_else(|e| e.into_inner()).error = Some(e)
                                }
                            }
                            if route.microphone {
                                match Voice::new() {
                                    Ok(v) => voice = Some(v),
                                    Err(e) => {
                                        data.lock().unwrap_or_else(|e| e.into_inner()).error =
                                            Some(e)
                                    }
                                }
                            }
                        }
                    }
                    // 耳机接管前先建立四声道出口，避免以提交音频作为就绪条件。
                    if route.headset && !route.bluetooth && output.is_none() && now >= retry_at {
                        if let Some(id) = &route.endpoint {
                            match Output::new(id, gate.clone(), epoch) {
                                Ok(value) => {
                                    output = Some(value);
                                    data.lock().unwrap_or_else(|e| e.into_inner()).error = None;
                                }
                                Err(e) => {
                                    data.lock().unwrap_or_else(|e| e.into_inner()).error = Some(e);
                                    retry_at = now + Duration::from_secs(1);
                                }
                            }
                        }
                    }
                    for (received, item) in input {
                        if received.elapsed() > Duration::from_millis(200)
                            || gate.load(Ordering::Acquire) != epoch
                        {
                            continue;
                        }
                        match item {
                            Input::Microphone(counter, packet) if route.microphone => {
                                if let Some(decoder) = voice.as_mut() {
                                    // 会话保留原始 PCM，本地测试直接按配置增益展示电平。
                                    let gain = if route.session_microphone {
                                        1.
                                    } else {
                                        route.test_microphone_gain
                                    };
                                    match decoder.decode(counter, &packet, gain) {
                                        Ok(frames) => {
                                            let mut s =
                                                data.lock().unwrap_or_else(|e| e.into_inner());
                                            if gate.load(Ordering::Acquire) != epoch {
                                                continue;
                                            }
                                            s.stats.microphone_packets += 1;
                                            let active = !frames.is_empty();
                                            for frame in frames {
                                                s.stats.microphone_frames += 1;
                                                if !route.session_microphone {
                                                    s.stats.microphone_peak = frame
                                                        .iter()
                                                        .map(|v| v.abs())
                                                        .fold(0., f32::max);
                                                }
                                                if s.voice.len() >= 8 {
                                                    s.voice.pop_front();
                                                    s.stats.dropped += 1;
                                                }
                                                s.voice.push_back(frame);
                                            }
                                            if active {
                                                s.stats.microphone_active = true;
                                                s.microphone_last = Some(now);
                                            }
                                        }
                                        Err(e) => {
                                            data.lock().unwrap_or_else(|e| e.into_inner()).error =
                                                Some(e)
                                        }
                                    }
                                }
                            }
                            Input::Microphone(..) => {}
                            mut item => {
                                if let Input::Speaker(pcm) = &mut item {
                                    if !route.headset {
                                        for frame in pcm {
                                            let mono = (frame[0] + frame[1]) * 0.5;
                                            *frame = [mono; 2];
                                        }
                                    }
                                }
                                if let Some(bt) = bt.as_mut() {
                                    match item {
                                        Input::Haptics(pcm) => {
                                            bt.push_haptics(&pcm, route.gain, now)
                                        }
                                        Input::Speaker(pcm) => bt.push_speaker(&pcm, now),
                                        _ => {}
                                    }
                                } else if let Some(id) = &route.endpoint {
                                    if output.is_none() && now >= retry_at {
                                        match Output::new(id, gate.clone(), epoch) {
                                            Ok(value) => output = Some(value),
                                            Err(e) => {
                                                data.lock()
                                                    .unwrap_or_else(|e| e.into_inner())
                                                    .error = Some(e);
                                                retry_at = now + Duration::from_secs(1);
                                            }
                                        }
                                    }
                                    if let Some(output) = output.as_mut() {
                                        match item {
                                            Input::Haptics(pcm) => {
                                                if let Err(e) = output.push(&pcm, route.gain) {
                                                    data.lock()
                                                        .unwrap_or_else(|e| e.into_inner())
                                                        .error = Some(e);
                                                }
                                            }
                                            Input::Speaker(pcm) => {
                                                output.speaker(&pcm, route.speaker_gain);
                                                let mut s =
                                                    data.lock().unwrap_or_else(|e| e.into_inner());
                                                s.stats.speaker_packets += 1;
                                                s.stats.speaker_active = true;
                                                s.speaker_last = Some(now);
                                            }
                                            _ => {}
                                        }
                                    }
                                }
                            }
                        }
                    }
                    if let Some(bt) = bt.as_mut() {
                        match bt.next(now, route.headset, route.microphone, route.speaker_gain) {
                            Ok(Some(report)) => {
                                let mut s = data.lock().unwrap_or_else(|e| e.into_inner());
                                if gate.load(Ordering::Acquire) == epoch {
                                    s.stats.speaker_active = report[0] == 0x39;
                                    if s.stats.speaker_active {
                                        s.stats.speaker_packets += 1;
                                        s.speaker_last = Some(now);
                                    }
                                    if s.reports.len() >= 8 {
                                        s.reports.pop_front();
                                        s.stats.dropped += 1;
                                    }
                                    s.reports.push_back((epoch, report));
                                }
                            }
                            Err(e) => {
                                data.lock().unwrap_or_else(|e| e.into_inner()).error = Some(e)
                            }
                            _ => {}
                        }
                    }
                    if let Some(e) = output.as_ref().and_then(Output::failed) {
                        data.lock().unwrap_or_else(|e| e.into_inner()).error = Some(e);
                        output = None;
                        retry_at = now + Duration::from_secs(1);
                    }
                    let mut s = data.lock().unwrap_or_else(|e| e.into_inner());
                    s.stats.output_ready =
                        gate.load(Ordering::Acquire) == epoch && (output.is_some() || bt.is_some());
                    s.stats.speaker_active = s.speaker_last.is_some_and(|t| {
                        now.saturating_duration_since(t) < Duration::from_millis(200)
                    });
                    s.stats.microphone_active = s.microphone_last.is_some_and(|t| {
                        now.saturating_duration_since(t) < Duration::from_millis(200)
                    });
                    if !s.stats.microphone_active {
                        s.stats.microphone_peak = 0.;
                    }
                    s.active = if gate.load(Ordering::Acquire) == epoch
                        && (output.as_ref().is_some_and(Output::active)
                            || bt.as_ref().is_some_and(|b| b.haptics_active(now)))
                    {
                        route.device.clone()
                    } else {
                        None
                    };
                    drop(s);
                    std::thread::sleep(Duration::from_millis(2));
                }
            })
            .ok();
        if thread.is_none() {
            shared.lock().unwrap_or_else(|e| e.into_inner()).error =
                Some("controller_audio_worker_unavailable".into());
        }
        Self {
            shared,
            epoch,
            stop,
            thread: Mutex::new(thread),
            catalog: Mutex::new(catalog),
        }
    }
    #[cfg(test)]
    pub(crate) fn offline() -> Self {
        Self {
            shared: Arc::new(Mutex::new(Shared::default())),
            epoch: Arc::new(AtomicU64::new(1)),
            stop: Arc::new(AtomicBool::new(false)),
            thread: Mutex::new(None),
            catalog: Mutex::new(None),
        }
    }
    pub(crate) fn route(&self, route: Route) -> bool {
        let mut s = self.shared.lock().unwrap_or_else(|e| e.into_inner());
        if s.route != route {
            s.route = route;
            self.clear_locked(&mut s);
            return true;
        }
        false
    }
    fn clear_locked(&self, s: &mut Shared) {
        self.epoch.fetch_add(1, Ordering::AcqRel);
        s.input.clear();
        s.reports.clear();
        s.voice.clear();
        s.active = None;
        s.stats.speaker_active = false;
        s.stats.output_ready = false;
        s.stats.microphone_active = false;
        s.stats.microphone_peak = 0.;
        s.speaker_last = None;
        s.microphone_last = None;
        s.error = None;
    }
    pub fn clear(&self) {
        let mut s = self.shared.lock().unwrap_or_else(|e| e.into_inner());
        self.clear_locked(&mut s);
    }
    fn enqueue(&self, input: Input) {
        let mut s = self.shared.lock().unwrap_or_else(|e| e.into_inner());
        if s.route.device.is_none() {
            return;
        }
        if s.input.len() >= 24 {
            s.input.pop_front();
            s.stats.dropped += 1;
        }
        s.input.push_back((Instant::now(), input));
    }
    pub fn push(&self, pcm: Vec<u8>) {
        self.enqueue(Input::Haptics(pcm));
    }
    pub fn speaker(&self, pcm: Vec<[f32; 2]>) {
        self.enqueue(Input::Speaker(pcm));
    }
    pub fn microphone(&self, packet: (u8, [u8; 71])) {
        self.enqueue(Input::Microphone(packet.0, packet.1));
    }
    pub fn observe_microphone(&self, pcm: &[[f32; 480]], count_frames: bool) {
        if pcm.is_empty() {
            return;
        }
        let mut s = self.shared.lock().unwrap_or_else(|e| e.into_inner());
        s.microphone_last = Some(Instant::now());
        s.stats.microphone_active = true;
        if count_frames {
            s.stats.microphone_frames += pcm.len() as u64;
        }
        s.stats.microphone_peak = pcm
            .iter()
            .flatten()
            .map(|v| v.abs())
            .fold(0., f32::max)
            .min(1.);
    }
    pub fn reports(&self) -> Vec<Vec<u8>> {
        let mut s = self.shared.lock().unwrap_or_else(|e| e.into_inner());
        let epoch = self.epoch.load(Ordering::Acquire);
        s.reports
            .drain(..)
            .filter_map(|(e, r)| (e == epoch).then_some(r))
            .collect()
    }
    pub fn voice(&self) -> Vec<[f32; 480]> {
        self.shared
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .voice
            .drain(..)
            .collect()
    }
    pub fn status(
        &self,
    ) -> (
        Vec<Endpoint>,
        Option<String>,
        Option<String>,
        u64,
        Statistics,
    ) {
        let mut s = self.shared.lock().unwrap_or_else(|e| e.into_inner());
        (
            s.endpoints.clone(),
            s.active.clone(),
            s.error.take(),
            s.probe_ms,
            s.stats.clone(),
        )
    }
}
impl Runtime {
    pub fn shutdown(&self) {
        self.epoch.fetch_add(1, Ordering::AcqRel);
        self.stop.store(true, Ordering::Release);
        if let Some(thread) = self.thread.lock().unwrap_or_else(|e| e.into_inner()).take() {
            let _ = thread.join();
        }
        if let Some(thread) = self
            .catalog
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
        {
            let _ = thread.join();
        }
    }
}
impl Drop for Runtime {
    fn drop(&mut self) {
        self.shutdown();
    }
}
