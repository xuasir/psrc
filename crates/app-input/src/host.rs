use crate::{hid::Effects, Config, InputState, Router};
use psengine_takion::device::DeviceFeedback;
use serde::Serialize;
use std::{
    collections::{BTreeMap, VecDeque},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};
mod media;
pub use media::{AudioRouting, ControllerAudio};
#[path = "native/mod.rs"]
mod native;
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Device {
    pub id: String,
    pub name: String,
    pub transport: String,
    pub rumble: bool,
    pub triggers: bool,
    pub touch: bool,
    pub motion: bool,
    pub battery: Option<f32>,
    pub calibrated: bool,
    pub details: crate::dualsense::Details,
}
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub devices: Vec<Device>,
    pub selected: Option<String>,
    pub state: InputState,
    pub config: Config,
    pub error: Option<String>,
    pub overflows: u64,
    pub captured: bool,
    pub haptics_endpoints: Vec<crate::haptics::Endpoint>,
    pub haptics_active: Option<String>,
    pub haptics_probe_ms: u64,
    pub audio: crate::haptics::Statistics,
    pub audio_routing: AudioRouting,
}
#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Navigation {
    Previous,
    Next,
    Confirm,
    Cancel,
}
struct State {
    router: Router,
    devices: BTreeMap<String, Device>,
    samples: BTreeMap<String, InputState>,
    received: BTreeMap<String, Instant>,
    selected: Option<String>,
    automatic_selection: bool,
    effects: Effects,
    dirty: bool,
    error: Option<String>,
    active: bool,
    captured: bool,
    media_enabled: bool,
    menu: bool,
    microphone_toggles: u8,
    feedback_deadline: Option<Instant>,
    motion_reset: bool,
    console_gain: f32,
    navigation: VecDeque<Navigation>,
    nav_mask: u8,
    nav_repeat: Instant,
    haptics: VecDeque<Vec<u8>>,
    endpoints: Vec<crate::haptics::Endpoint>,
    haptics_active: Option<String>,
    haptics_probe_ms: u64,
    audio: crate::haptics::Statistics,
    audio_routing: AudioRouting,
    test_audio: Option<media::TestAudio>,
    test_microphone_until: Option<Instant>,
    test_triggers_until: Option<Instant>,
    test_lights_until: Option<(Instant, [u8; 3], u8)>,
}
impl Default for State {
    fn default() -> Self {
        Self {
            router: Router::default(),
            devices: BTreeMap::new(),
            samples: BTreeMap::new(),
            received: BTreeMap::new(),
            selected: None,
            automatic_selection: true,
            effects: Effects::default(),
            dirty: false,
            error: None,
            active: true,
            captured: false,
            media_enabled: false,
            menu: false,
            microphone_toggles: 0,
            feedback_deadline: None,
            motion_reset: false,
            console_gain: 1.,
            navigation: VecDeque::new(),
            nav_mask: 0,
            nav_repeat: Instant::now(),
            haptics: VecDeque::new(),
            endpoints: Vec::new(),
            haptics_active: None,
            haptics_probe_ms: 0,
            audio: Default::default(),
            audio_routing: Default::default(),
            test_audio: None,
            test_microphone_until: None,
            test_triggers_until: None,
            test_lights_until: None,
        }
    }
}
pub struct Host {
    state: Arc<Mutex<State>>,
    audio: Arc<crate::haptics::Runtime>,
    stop: Arc<AtomicBool>,
    worker: Mutex<Option<JoinHandle<()>>>,
}
impl State {
    fn rumble_gain(&self) -> f32 {
        let dualsense = self
            .selected
            .as_ref()
            .and_then(|id| self.devices.get(id))
            .is_some_and(|device| device.triggers);
        // DualSense 强度档由 HID 应用，通用手柄通过软件表达主机强度。
        self.router.config.rumble
            * if dualsense && self.console_gain > 0. {
                1.
            } else {
                self.console_gain
            }
    }
    fn stop_effects(&mut self) {
        let intensity = self.effects.intensity;
        let microphone_muted = self.effects.microphone_muted;
        let speaker = self.effects.speaker;
        self.effects = Effects::default();
        self.effects.intensity = intensity;
        self.effects.microphone_muted = microphone_muted;
        self.effects.speaker = speaker;
        self.microphone_toggles = 0;
        self.dirty = true;
        self.feedback_deadline = None;
        self.haptics.clear();
        self.haptics_active = None;
        self.test_audio = None;
        self.test_microphone_until = None;
        self.test_triggers_until = None;
        self.test_lights_until = None;
    }
    fn navigate(&mut self, input: &InputState, now: Instant) {
        let b = input.buttons;
        let mask = u8::from(b & ((1 << 4) | (1 << 6)) != 0 || input.sticks[1] < -18000)
            | (u8::from(b & ((1 << 5) | (1 << 7)) != 0 || input.sticks[1] > 18000) << 1)
            | (u8::from(b & 1 != 0) << 2)
            | (u8::from(b & 2 != 0) << 3);
        let rising = mask & !self.nav_mask;
        let repeat = if now >= self.nav_repeat { mask & 3 } else { 0 };
        if rising != 0 {
            self.nav_repeat = now + Duration::from_millis(400);
        } else if repeat != 0 {
            self.nav_repeat = now + Duration::from_millis(100);
        }
        if !self.router.enabled && self.active {
            for (bit, action) in [
                (1, Navigation::Previous),
                (2, Navigation::Next),
                (4, Navigation::Confirm),
                (8, Navigation::Cancel),
            ] {
                if (rising | repeat) & bit != 0 {
                    if self.navigation.len() < 64 {
                        self.navigation.push_back(action);
                    } else {
                        self.navigation.clear();
                        self.error = Some("controller_navigation_overflow".into());
                    }
                }
            }
        }
        self.nav_mask = mask;
    }
}
impl Host {
    pub fn new(config: Config) -> Arc<Self> {
        let mut state = State::default();
        let _ = state.router.configure(config);
        let state = Arc::new(Mutex::new(state));
        let stop = Arc::new(AtomicBool::new(false));
        let shared = state.clone();
        let quitting = stop.clone();
        let audio = Arc::new(crate::haptics::Runtime::new());
        let haptics = audio.clone();
        let worker = std::thread::Builder::new()
            .name("psrc-controllers".into())
            .spawn(move || {
                let mut driver = match native::Driver::new() {
                    Ok(d) => d,
                    Err(e) => {
                        shared.lock().unwrap_or_else(|e| e.into_inner()).error = Some(e);
                        return;
                    }
                };
                let mut previous_selected = None;
                let mut previous_audio = crate::haptics::Route::default();
                while !quitting.load(Ordering::Acquire) {
                    let now = Instant::now();
                    let events = driver.poll();
                    let mut s = shared.lock().unwrap_or_else(|e| e.into_inner());
                    for event in events {
                        match event {
                            native::Event::Added(d) => {
                                let id = d.id.clone();
                                s.devices.insert(id.clone(), d);
                                if s.selected.is_none() && s.automatic_selection {
                                    s.selected = Some(id);
                                }
                            }
                            native::Event::Removed(id) => {
                                s.devices.remove(&id);
                                s.samples.remove(&id);
                                s.received.remove(&id);
                                if s.selected.as_ref() == Some(&id) {
                                    s.router.disconnect();
                                    s.selected = s.devices.keys().next().cloned();
                                }
                            }
                            native::Event::Sample(id, input, battery, calibrated, transport) => {
                                if !s.devices.contains_key(&id) {
                                    continue;
                                }
                                if let Some(d) = s.devices.get_mut(&id) {
                                    d.battery = battery;
                                    d.calibrated = calibrated;
                                    if let Some(t) = transport {
                                        d.transport = t;
                                    }
                                }
                                s.received.insert(id.clone(), now);
                                if s.error.as_deref() == Some("controller_input_timeout") {
                                    s.error = None;
                                }
                                let initial = s.samples.insert(id.clone(), input.clone()).is_none();
                                if s.selected.as_ref() == Some(&id) {
                                    let extra = s.extra(&id);
                                    if initial {
                                        s.router.handoff_with_extra(input.clone(), extra);
                                    }
                                    s.navigate(&input, now);
                                    if let Err(e) = s.router.submit_with_extra(input, extra, now) {
                                        s.error = Some(e.into());
                                    }
                                    if s.router.take_menu() {
                                        s.menu = true;
                                        s.captured = true;
                                        let g = s.router.generation;
                                        s.router.route(g, false);
                                        s.stop_effects();
                                    }
                                }
                            }
                            native::Event::Details(id, details) => {
                                if let Some(device) = s.devices.get_mut(&id) {
                                    device.details = details;
                                }
                            }
                            native::Event::Microphone(id, packet) => {
                                if s.selected.as_ref() == Some(&id)
                                    && ((s.media_enabled && !s.effects.microphone_muted)
                                        || s.test_microphone_until.is_some())
                                {
                                    haptics.microphone(packet);
                                }
                            }
                            native::Event::MicrophoneToggle(id) => {
                                if s.selected.as_ref() == Some(&id)
                                    && s.router.generation != 0
                                    && !s.captured
                                {
                                    s.microphone_toggles =
                                        s.microphone_toggles.saturating_add(1).min(8);
                                }
                            }
                            native::Event::FeedbackReady(id) => {
                                if s.selected.as_ref() == Some(&id) {
                                    s.dirty = true;
                                }
                            }
                            #[cfg(target_os = "macos")]
                            native::Event::Reset => {
                                s.devices.clear();
                                s.samples.clear();
                                s.received.clear();
                                s.router.disconnect();
                                s.router.overflows += 1;
                                s.stop_effects();
                                s.error = Some("controller_event_overflow".into());
                            }
                            native::Event::Error(e) => {
                                s.error = Some(e);
                                s.samples.clear();
                                s.received.clear();
                                s.router.disconnect();
                                s.stop_effects();
                            }
                        }
                    }
                    if s.selected
                        .as_ref()
                        .is_some_and(|id| !s.devices.contains_key(id))
                    {
                        s.selected = if s.automatic_selection {
                            s.devices.keys().next().cloned()
                        } else {
                            None
                        };
                    }
                    if previous_selected != s.selected {
                        if let Some(id) = previous_selected.take() {
                            let _ = driver.output(&id, &Effects::default());
                        }
                        let raw = s
                            .selected
                            .as_ref()
                            .and_then(|id| s.samples.get(id))
                            .cloned()
                            .unwrap_or_default();
                        let extra = s.selected.as_deref().map_or(0, |id| s.extra(id));
                        s.router.handoff_with_extra(raw, extra);
                        s.stop_effects();
                        s.nav_mask = 0;
                        s.navigation.clear();
                        previous_selected = s.selected.clone();
                    }
                    let (endpoints, active, error, probe_ms, stats) = haptics.status();
                    s.audio = stats;
                    s.endpoints = endpoints;
                    s.haptics_active = active;
                    s.haptics_probe_ms = probe_ms;
                    if let Some(error) = error {
                        s.error = Some(error);
                    }
                    if let Some(id) = s.selected.clone() {
                        let stale = s.devices.get(&id).is_some_and(|d| d.transport != "system")
                            && s.received.get(&id).is_some_and(|time| {
                                now.saturating_duration_since(*time) > Duration::from_millis(500)
                            });
                        if stale {
                            s.samples.remove(&id);
                            s.received.remove(&id);
                            s.router.disconnect();
                            s.stop_effects();
                            s.error = Some("controller_input_timeout".into());
                        }
                    }
                    // 静止设备由采集线程续租；采集错误清空样本，等待下一次真实报告。
                    if let Some(raw) = s
                        .selected
                        .as_ref()
                        .and_then(|id| s.samples.get(id))
                        .cloned()
                    {
                        s.navigate(&raw, now);
                        let extra = s.selected.as_deref().map_or(0, |id| s.extra(id));
                        let _ = s.router.submit_with_extra(raw, extra, now);
                    }
                    if s.test_microphone_until.is_some_and(|t| now >= t) {
                        s.test_microphone_until = None;
                        s.dirty = true;
                    }
                    let route = s.media_route(now);
                    if previous_audio.device != route.device
                        || (previous_audio.microphone && !route.microphone)
                    {
                        media::microphone_off(&mut driver, &previous_audio);
                    }
                    if haptics.route(route.clone()) {
                        s.haptics_active = None;
                    }
                    previous_audio = route.clone();
                    s.test_tick(&haptics, now);
                    driver.capture(s.router.enabled);
                    while let Some(pcm) = s.haptics.pop_front() {
                        haptics.push(pcm);
                    }
                    let audio_haptics = s.router.enabled && s.haptics_active.is_some();
                    if s.effects.audio_haptics != audio_haptics {
                        s.effects.audio_haptics = audio_haptics;
                        s.dirty = true;
                    }
                    let speaker = route.device.is_some()
                        && (s.media_enabled || s.test_audio.as_ref().is_some_and(|t| !t.haptics));
                    let microphone_source = s.microphone_source();
                    let changed_audio = s.effects.speaker != (speaker && !route.headset)
                        || s.effects.headset != (speaker && route.headset)
                        || s.effects.speaker_preamp != s.router.config.speaker_preamp
                        || s.effects.microphone_source != microphone_source;
                    s.effects.speaker = speaker && !route.headset;
                    s.effects.headset = speaker && route.headset;
                    s.effects.speaker_preamp = s.router.config.speaker_preamp;
                    s.effects.microphone_source = microphone_source;
                    s.dirty |= changed_audio;
                    if s.feedback_deadline.is_some_and(|t| now >= t) {
                        s.feedback_deadline = None;
                        s.effects.rumble = [0; 2];
                        s.dirty = true;
                    }
                    if s.test_triggers_until.is_some_and(|t| now >= t) {
                        s.test_triggers_until = None;
                        s.effects.triggers = Effects::default().triggers;
                        s.dirty = true;
                    }
                    if s.test_lights_until.is_some_and(|(t, _, _)| now >= t) {
                        if let Some((_, led, player)) = s.test_lights_until.take() {
                            s.effects.led = led;
                            s.effects.player = player;
                            s.dirty = true;
                        }
                    }
                    if s.motion_reset {
                        s.motion_reset = false;
                        if let Some(id) = &s.selected {
                            driver.reset_motion(id);
                        }
                    }
                    if s.dirty {
                        s.dirty = false;
                        let mut effects = s.effects.clone();
                        if s.test_microphone_until.is_some() {
                            effects.microphone_muted = false;
                        }
                        if let Some(id) = &s.selected {
                            if let Err(e) = driver.output(id, &effects) {
                                s.error = Some(e);
                            }
                        }
                    }
                    for report in haptics.reports() {
                        if let Some(id) = &route.device {
                            if let Err(error) = driver.raw_output(id, report) {
                                s.error = Some(error);
                                haptics.clear();
                                break;
                            }
                        }
                    }
                    if s.test_microphone_until.is_some() && s.effects.microphone_muted {
                        haptics.voice();
                    }
                    drop(s);
                    std::thread::sleep(Duration::from_millis(4));
                }
                media::microphone_off(&mut driver, &previous_audio);
                haptics.route(crate::haptics::Route::default());
                if let Some(id) = previous_selected {
                    let _ = driver.output(&id, &Effects::default());
                }
            })
            .ok();
        if worker.is_none() {
            state.lock().unwrap_or_else(|e| e.into_inner()).error =
                Some("controller_worker_unavailable".into());
        }
        Arc::new(Self {
            state,
            audio,
            stop,
            worker: Mutex::new(worker),
        })
    }
    pub fn snapshot(&self) -> Snapshot {
        let s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        Snapshot {
            devices: s.devices.values().cloned().collect(),
            selected: s.selected.clone(),
            state: s.router.raw.clone(),
            config: s.router.config.clone(),
            error: s.error.clone(),
            overflows: s.router.overflows,
            captured: s.captured,
            haptics_endpoints: s.endpoints.clone(),
            haptics_active: s.haptics_active.clone(),
            haptics_probe_ms: s.haptics_probe_ms,
            audio: s.audio.clone(),
            audio_routing: s.audio_routing.clone(),
        }
    }
    pub fn select(&self, id: Option<String>) -> Result<(), String> {
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if id.as_ref().is_some_and(|id| !s.devices.contains_key(id)) {
            return Err("controller_disconnected".into());
        }
        s.automatic_selection = id.is_some();
        s.selected = id;
        s.router.disconnect();
        s.stop_effects();
        s.error = None;
        self.audio.route(s.media_route(Instant::now()));
        self.audio.clear();
        Ok(())
    }
    pub fn configure(&self, c: Config) -> Result<(), String> {
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        s.router.configure(c).map_err(String::from)?;
        s.stop_effects();
        s.error = None;
        self.audio.route(s.media_route(Instant::now()));
        self.audio.clear();
        Ok(())
    }
    pub fn active(&self, active: bool) {
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        s.active = active;
        if !active && !s.router.config.background {
            let g = s.router.generation;
            s.router.route(g, false);
            s.stop_effects();
            self.audio.route(s.media_route(Instant::now()));
        }
    }
    pub fn route(&self, generation: u64, enabled: bool) {
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let enabled = enabled && !s.captured && (s.active || s.router.config.background);
        let changed = s.router.generation != generation || s.router.enabled != enabled;
        if s.router.generation != generation {
            s.media_enabled = false;
        }
        s.router.route(generation, enabled);
        if changed {
            s.stop_effects();
            if generation == 0 {
                s.effects.microphone_muted = true;
                s.audio_routing = Default::default();
            }
            self.audio.route(s.media_route(Instant::now()));
        }
    }
    pub fn next(&self) -> Option<InputState> {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .router
            .next(Instant::now())
    }
    pub fn retry(&self, input: InputState) {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .router
            .retry(input);
    }
    pub fn capture(&self, captured: bool) {
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        s.captured = captured;
        s.navigation.clear();
        if captured {
            let g = s.router.generation;
            s.router.route(g, false);
            s.stop_effects();
            self.audio.route(s.media_route(Instant::now()));
        }
    }
    pub fn menu(&self) -> bool {
        std::mem::take(&mut self.state.lock().unwrap_or_else(|e| e.into_inner()).menu)
    }
    pub fn microphone_toggles(&self, generation: u64) -> u8 {
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let count = std::mem::take(&mut s.microphone_toggles);
        if s.router.generation == generation {
            count
        } else {
            0
        }
    }
    pub fn microphone(&self, generation: u64, muted: bool) {
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if s.router.generation == generation && s.effects.microphone_muted != muted {
            s.effects.microphone_muted = muted;
            s.dirty = true;
            self.audio.route(s.media_route(Instant::now()));
            self.audio.clear();
        }
    }
    pub fn navigation(&self) -> Vec<Navigation> {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .navigation
            .drain(..)
            .collect()
    }
    pub fn haptics(&self, generation: u64, pcm: &[u8]) {
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if s.router.generation == generation
            && s.router.enabled
            && s.router.config.enhanced_haptics
            && s.console_gain > 0.
            && pcm.len() % 4 == 0
            && pcm.len() <= 12000
        {
            if s.haptics.len() >= 8 {
                s.haptics.pop_front();
            }
            s.haptics.push_back(pcm.to_vec());
        }
    }
    pub fn feedback(&self, generation: u64, feedback: &DeviceFeedback) {
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if s.router.generation != generation || !s.router.enabled {
            return;
        }
        s.test_triggers_until = None;
        s.test_lights_until = None;
        match feedback {
            DeviceFeedback::Rumble { left, right, .. } => {
                let gain = s.rumble_gain();
                s.effects.rumble = [(*left as f32 * gain) as u8, (*right as f32 * gain) as u8];
                s.feedback_deadline = Some(Instant::now() + Duration::from_secs(5));
            }
            DeviceFeedback::Trigger {
                left_type,
                right_type,
                left,
                right,
                ..
            } => {
                if s.router.config.adaptive_triggers && s.effects.intensity & 0xf0 != 0xf0 {
                    s.effects.triggers[0][0] = *left_type;
                    s.effects.triggers[1][0] = *right_type;
                    s.effects.triggers[0][1..].copy_from_slice(left);
                    s.effects.triggers[1][1..].copy_from_slice(right);
                }
            }
            DeviceFeedback::Pad(p) => {
                s.console_gain = match p.haptic_intensity {
                    0 => 0.,
                    1 => 1.,
                    2 => 0.5,
                    3 => 0.33,
                    _ => 1.,
                };
                let haptic = match p.haptic_intensity {
                    0 => 0x0f,
                    2 => 2,
                    3 => 3,
                    _ => 0,
                };
                let trigger = match p.trigger_intensity {
                    0 => 0xf0,
                    2 => 0x60,
                    3 => 0x90,
                    _ => 0,
                };
                s.effects.intensity = haptic | trigger;
                if p.haptic_intensity == 0 {
                    s.effects.rumble = [0; 2];
                    s.haptics.clear();
                }
                if p.trigger_intensity == 0 {
                    s.effects.triggers = Effects::default().triggers;
                }
                s.effects.led = p.led;
                s.effects.player = p.player;
                s.motion_reset |= p.motion_reset;
            }
        }
        s.dirty = true;
    }
    pub fn test_rumble(&self) -> Result<(), String> {
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if s.selected.is_none() {
            return Err("controller_disconnected".into());
        }
        s.effects.rumble = [80; 2];
        s.feedback_deadline = Some(Instant::now() + Duration::from_millis(200));
        s.dirty = true;
        Ok(())
    }
    pub fn shutdown(&self) {
        self.stop.store(true, Ordering::Release);
        if let Some(w) = self.worker.lock().unwrap_or_else(|e| e.into_inner()).take() {
            let _ = w.join();
        }
        self.audio.shutdown();
    }
}
impl Drop for Host {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dualsense_intensity_uses_hid_and_generic_rumble_uses_software_gain() {
        use crate::hid::{Model, Sony, Transport};
        use psengine_takion::device::PadInfo;

        let mut state = State::default();
        state.router.config.rumble = 0.8;
        state.router.config.enhanced_haptics = true;
        state.router.route(8, true);
        state.selected = Some("sony".into());
        state.devices.insert(
            "sony".into(),
            Device {
                id: "sony".into(),
                name: "DualSense".into(),
                transport: "usb".into(),
                rumble: true,
                triggers: true,
                touch: true,
                motion: true,
                battery: None,
                calibrated: true,
                details: Default::default(),
            },
        );
        let host = Host {
            state: Arc::new(Mutex::new(state)),
            audio: Arc::new(crate::haptics::Runtime::offline()),
            stop: Arc::new(AtomicBool::new(false)),
            worker: Mutex::new(None),
        };
        let mut pad = PadInfo {
            sequence: None,
            timestamp: None,
            player: 0,
            led: [0; 3],
            motion_reset: false,
            haptic_intensity: 2,
            trigger_intensity: 2,
            raw: vec![],
        };
        let rumble = DeviceFeedback::Rumble {
            left: 100,
            right: 200,
            unknown: 0,
            tail: vec![],
        };
        host.feedback(8, &DeviceFeedback::Pad(pad.clone()));
        host.feedback(8, &rumble);
        {
            let state = host.state.lock().unwrap();
            assert_eq!(state.effects.rumble, [80, 160]);
            let mut sony = Sony::new(Model::DualSense, Transport::Usb);
            let report = sony.output(&state.effects);
            assert_eq!(report[2] & 0x40, 0x40);
            assert_eq!(report[37], 0x62);
        }
        // 通用设备继续使用主机档位的软件倍率。
        host.state
            .lock()
            .unwrap()
            .devices
            .get_mut("sony")
            .unwrap()
            .triggers = false;
        host.feedback(8, &rumble);
        assert_eq!(host.state.lock().unwrap().effects.rumble, [40, 80]);
        host.haptics(7, &[0; 4]);
        assert!(host.state.lock().unwrap().haptics.is_empty());
        host.haptics(8, &[0; 4]);
        assert_eq!(host.state.lock().unwrap().haptics.len(), 1);
        pad.haptic_intensity = 0;
        host.feedback(8, &DeviceFeedback::Pad(pad));
        host.feedback(8, &rumble);
        host.haptics(8, &[0; 4]);
        let state = host.state.lock().unwrap();
        assert_eq!(state.effects.rumble, [0; 2]);
        assert_eq!(state.effects.intensity, 0x6f);
        assert!(state.haptics.is_empty());
    }
    #[test]
    fn microphone_state_survives_feedback_handoff_and_rejects_old_generation() {
        let mut state = State::default();
        state.router.route(8, true);
        let host = Host {
            state: Arc::new(Mutex::new(state)),
            audio: Arc::new(crate::haptics::Runtime::offline()),
            stop: Arc::new(AtomicBool::new(false)),
            worker: Mutex::new(None),
        };
        host.microphone(8, false);
        host.capture(true);
        assert!(!host.state.lock().unwrap().effects.microphone_muted);
        host.microphone(7, true);
        assert!(!host.state.lock().unwrap().effects.microphone_muted);
        host.state.lock().unwrap().microphone_toggles = 1;
        assert_eq!(host.microphone_toggles(7), 0);
        assert_eq!(host.microphone_toggles(8), 0);
        host.route(0, false);
        assert!(host.state.lock().unwrap().effects.microphone_muted);
    }
    #[test]
    fn stale_feedback_selection_and_capture_stop_effects() {
        let mut s = State::default();
        s.router.route(8, true);
        let host = Host {
            state: Arc::new(Mutex::new(s)),
            audio: Arc::new(crate::haptics::Runtime::offline()),
            stop: Arc::new(AtomicBool::new(false)),
            worker: Mutex::new(None),
        };
        let feedback = DeviceFeedback::Rumble {
            left: 100,
            right: 200,
            unknown: 0,
            tail: vec![],
        };
        host.feedback(7, &feedback);
        assert_eq!(host.state.lock().unwrap().effects.rumble, [0, 0]);
        host.feedback(8, &feedback);
        assert_eq!(host.state.lock().unwrap().effects.rumble, [100, 200]);
        host.capture(true);
        assert_eq!(host.state.lock().unwrap().effects.rumble, [0, 0]);
        host.feedback(8, &feedback);
        assert_eq!(host.state.lock().unwrap().effects.rumble, [0, 0]);
        host.capture(false);
        host.route(9, true);
        host.feedback(8, &feedback);
        assert_eq!(host.state.lock().unwrap().effects.rumble, [0, 0]);
    }
}
