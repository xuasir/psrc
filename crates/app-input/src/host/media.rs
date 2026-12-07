//! 设备音频沿选中手柄、会话代次和显式测试意图路由。
use super::*;
use crate::{
    dualsense::{stream, MicrophoneSource},
    haptics::{Route, Runtime},
};

#[derive(Clone, Debug, PartialEq)]
pub struct ControllerAudio {
    pub id: String,
    pub bluetooth: bool,
    pub usb_devices: usize,
    pub headphones: bool,
    pub source: MicrophoneSource,
    pub gain: u32,
    pub output_ready: bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    fn state(transport: &str) -> State {
        let mut s = State::default();
        s.router.configure(Config::default()).unwrap();
        s.router.route(9, true);
        s.media_enabled = true;
        s.selected = Some("pad".into());
        s.samples.insert("pad".into(), InputState::default());
        s.devices.insert(
            "pad".into(),
            Device {
                id: "pad".into(),
                name: "DualSense".into(),
                transport: transport.into(),
                rumble: true,
                triggers: true,
                touch: true,
                motion: true,
                battery: None,
                calibrated: true,
                details: Default::default(),
            },
        );
        s.endpoints.push(crate::haptics::Endpoint {
            id: "audio".into(),
            name: "Wireless Controller".into(),
        });
        s
    }
    #[test]
    fn automatic_audio_follows_jack_and_mute() {
        for transport in ["usb", "bluetooth"] {
            let mut s = state(transport);
            let route = s.media_route(Instant::now());
            assert!(!route.headset && !route.microphone);
            if transport == "usb" {
                assert_eq!(route.endpoint.as_deref(), Some("audio"));
            }
            s.devices.get_mut("pad").unwrap().details.headphones = true;
            s.devices.get_mut("pad").unwrap().details.headset_microphone = true;
            s.effects.microphone_muted = false;
            let route = s.media_route(Instant::now());
            assert!(route.headset);
            assert_eq!(route.microphone, transport == "bluetooth");
            assert_eq!(s.microphone_source(), MicrophoneSource::Headset);
            s.devices.get_mut("pad").unwrap().details.headphones = false;
            s.devices.get_mut("pad").unwrap().details.headset_microphone = false;
            assert!(!s.media_route(Instant::now()).headset);
            assert_eq!(s.microphone_source(), MicrophoneSource::BuiltIn);
            s.media_enabled = false;
            s.router.route(9, false);
            assert!(s.media_route(Instant::now()).device.is_none());
        }
    }
    #[test]
    fn game_audio_requires_ready_headset_and_current_generation() {
        let mut s = state("usb");
        s.audio.output_ready = true;
        s.audio_routing.headset = true;
        let audio = Arc::new(Runtime::offline());
        audio.route(s.media_route(Instant::now()));
        let host = Host {
            state: Arc::new(Mutex::new(s)),
            audio,
            stop: Arc::new(AtomicBool::new(false)),
            worker: Mutex::new(None),
        };
        let pcm = [0.25f32.to_le_bytes(); 2].concat();
        assert!(!host.speaker(9, &pcm, 2, 48000, true, 1.));
        // 专用音效仍可进入内置扬声器；主游戏声音等待耳机插孔就绪。
        assert!(host.speaker(9, &pcm, 2, 48000, false, 1.));
        host.state
            .lock()
            .unwrap()
            .devices
            .get_mut("pad")
            .unwrap()
            .details
            .headphones = true;
        assert!(host.speaker(9, &pcm, 2, 48000, true, 1.));
        assert!(!host.speaker(8, &pcm, 2, 48000, true, 1.));
        host.state.lock().unwrap().audio.output_ready = false;
        assert!(!host.speaker(9, &pcm, 2, 48000, true, 1.));
    }
}

#[derive(Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioRouting {
    pub microphone: Option<String>,
    pub headset: bool,
    pub error: Option<String>,
}

pub(super) struct TestAudio {
    pub(super) haptics: bool,
    remaining: usize,
    sample: usize,
    next: Instant,
}
impl State {
    fn audio_device(&self) -> Option<&Device> {
        self.selected
            .as_ref()
            .and_then(|id| self.devices.get(id))
            .filter(|d| d.triggers && matches!(d.transport.as_str(), "usb" | "bluetooth"))
    }
    pub(super) fn microphone_source(&self) -> MicrophoneSource {
        if self
            .audio_device()
            .is_some_and(|d| d.details.headset_microphone)
        {
            MicrophoneSource::Headset
        } else {
            MicrophoneSource::BuiltIn
        }
    }
    pub(super) fn extra(&self, id: &str) -> u8 {
        self.devices.get(id).map_or(0, |d| d.details.edge_buttons)
    }
    pub(super) fn bluetooth_microphone(&self) -> Option<String> {
        self.selected
            .as_ref()
            .and_then(|id| self.devices.get(id))
            .filter(|d| d.triggers && d.transport == "bluetooth")
            .map(|d| d.id.clone())
    }
    pub(super) fn media_route(&self, now: Instant) -> Route {
        let config = &self.router.config;
        let device = self
            .selected
            .as_ref()
            .and_then(|id| self.devices.get(id))
            .filter(|d| d.triggers && matches!(d.transport.as_str(), "usb" | "bluetooth"));
        let Some(device) = device else {
            return Route::default();
        };
        let session = self.media_enabled && self.samples.contains_key(&device.id);
        let feedback = self.router.enabled && self.samples.contains_key(&device.id);
        let test_voice = self.test_microphone_until.is_some_and(|t| now < t);
        let test_sound = self.test_audio.as_ref().is_some_and(|t| !t.haptics);
        let test_haptics = self.test_audio.as_ref().is_some_and(|t| t.haptics);
        let haptics =
            test_haptics || (feedback && config.enhanced_haptics && self.console_gain > 0.);
        let speaker = test_sound || session;
        let bluetooth = device.transport == "bluetooth";
        let microphone = bluetooth && ((session && !self.effects.microphone_muted) || test_voice);
        let session_microphone = bluetooth && session && !self.effects.microphone_muted;
        if !haptics && !speaker && !microphone {
            return Route::default();
        }
        let endpoint = if bluetooth {
            None
        } else {
            {
                let count = self
                    .devices
                    .values()
                    .filter(|d| d.triggers && d.transport == "usb")
                    .count();
                let found: Vec<_> = self
                    .endpoints
                    .iter()
                    .filter(|e| {
                        let name = e.name.to_lowercase();
                        name.contains("dualsense") || name.contains("wireless controller")
                    })
                    .collect();
                (count == 1 && found.len() == 1).then(|| found[0].id.clone())
            }
        };
        Route {
            generation: self.router.generation,
            device: Some(device.id.clone()),
            endpoint,
            bluetooth,
            headset: device.details.headphones,
            gain: if haptics { config.rumble } else { 0. },
            speaker_gain: config.speaker_volume,
            microphone,
            session_microphone,
            test_microphone_gain: if session_microphone {
                1.
            } else {
                config.microphone_gain
            },
        }
    }
    pub(super) fn test_tick(&mut self, audio: &Runtime, now: Instant) {
        if self.test_microphone_until.is_some_and(|t| now >= t) {
            self.test_microphone_until = None;
        }
        let Some(test) = &mut self.test_audio else {
            return;
        };
        if now < test.next {
            return;
        }
        if test.remaining == 0 {
            self.test_audio = None;
            return;
        }
        if test.haptics {
            let mut pcm = Vec::with_capacity(128);
            for i in 0..32 {
                let value = ((test.sample + i) as f32 * 2. * std::f32::consts::PI * 120. / 3000.)
                    .sin()
                    * 6000.;
                let bytes = (value as i16).to_le_bytes();
                pcm.extend_from_slice(&bytes);
                pcm.extend_from_slice(&bytes);
            }
            test.sample += 32;
            audio.push(pcm);
            test.next += Duration::from_nanos(stream::PERIOD_NS);
        } else {
            let pcm = (0..480)
                .map(|i| {
                    let value = ((test.sample + i) as f32 * 2. * std::f32::consts::PI * 660.
                        / 48000.)
                        .sin()
                        * 0.15;
                    [value; 2]
                })
                .collect();
            test.sample += 480;
            audio.speaker(pcm);
            test.next += Duration::from_millis(10);
        }
        test.remaining -= 1;
    }
}
pub(super) fn microphone_off(driver: &mut native::Driver, route: &Route) {
    if route.bluetooth {
        if let Some(id) = &route.device {
            let mut counters = stream::StreamCounters::default();
            let mut report = [0; stream::REPORT_LEN];
            let bytes = stream::build_audio_control(
                &mut counters,
                stream::AUDIO_CONTROL_INPUT,
                &mut report,
            );
            let _ = driver.raw_output(id, bytes.to_vec());
        }
    }
}
impl Host {
    pub fn controller_audio(&self, generation: u64) -> Option<ControllerAudio> {
        let s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if s.router.generation != generation {
            return None;
        }
        let device = s.audio_device().filter(|d| s.samples.contains_key(&d.id))?;
        Some(ControllerAudio {
            id: device.id.clone(),
            bluetooth: device.transport == "bluetooth",
            usb_devices: s
                .devices
                .values()
                .filter(|d| d.triggers && d.transport == "usb")
                .count(),
            headphones: device.details.headphones,
            source: s.microphone_source(),
            gain: s.router.config.microphone_gain.to_bits(),
            output_ready: s.media_enabled && s.audio.output_ready,
        })
    }
    pub fn audio_routing(&self, generation: u64, routing: AudioRouting) {
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if s.router.generation == generation {
            s.audio_routing = routing;
        }
    }
    pub fn media(&self, generation: u64, enabled: bool) {
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if s.router.generation == generation && s.media_enabled != enabled {
            s.media_enabled = enabled;
            if !enabled {
                s.test_audio = None;
                s.test_microphone_until = None;
                s.dirty = true;
            }
            self.audio.route(s.media_route(Instant::now()));
        }
    }
    pub fn microphone_pcm(&self, generation: u64) -> Vec<[f32; 480]> {
        let s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if s.router.generation == generation && s.media_enabled && !s.effects.microphone_muted {
            self.audio.voice()
        } else {
            self.audio.voice();
            Vec::new()
        }
    }
    /// 游戏音频只进入已就绪的耳机，内置扬声器保留专用音效出口。
    pub fn speaker(
        &self,
        generation: u64,
        pcm: &[u8],
        channels: u8,
        rate: u32,
        game_audio: bool,
        volume: f32,
    ) -> bool {
        let s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if s.router.generation != generation
            || !s.media_enabled
            || (game_audio
                && (!s.audio_routing.headset
                    || !s.audio.output_ready
                    || !s.audio_device().is_some_and(|d| d.details.headphones)))
            || rate != 48000
            || !volume.is_finite()
            || !(0.0..=1.0).contains(&volume)
            || !matches!(channels, 1 | 2)
            || pcm.len() > 4800 * channels as usize * 4
            || pcm.len() % (channels as usize * 4) != 0
        {
            return false;
        }
        let pcm = pcm
            .chunks_exact(channels as usize * 4)
            .map(|f| {
                let left = f32::from_le_bytes(f[..4].try_into().unwrap());
                let right = if channels == 2 {
                    f32::from_le_bytes(f[4..8].try_into().unwrap())
                } else {
                    left
                };
                let frame = [
                    if left.is_finite() {
                        left.clamp(-1., 1.)
                    } else {
                        0.
                    },
                    if right.is_finite() {
                        right.clamp(-1., 1.)
                    } else {
                        0.
                    },
                ];
                if game_audio {
                    frame.map(|v| v * volume)
                } else {
                    frame
                }
            })
            .collect();
        self.audio.speaker(pcm);
        true
    }
    fn test_audio(&self, haptics: bool) -> Result<(), String> {
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let device = s
            .selected
            .as_ref()
            .and_then(|id| s.devices.get(id))
            .ok_or("controller_disconnected")?;
        if !device.triggers {
            return Err("controller_dualsense_required".into());
        }
        s.test_audio = Some(TestAudio {
            haptics,
            remaining: 30,
            sample: 0,
            next: Instant::now(),
        });
        let route = s.media_route(Instant::now());
        if !route.bluetooth && route.endpoint.is_none() {
            s.test_audio = None;
            return Err("haptics_endpoint_disconnected".into());
        }
        self.audio.route(route);
        s.dirty = true;
        Ok(())
    }
    pub fn test_speaker(&self) -> Result<(), String> {
        self.test_audio(false)
    }
    pub fn test_haptics(&self) -> Result<(), String> {
        self.test_audio(true)
    }
    pub fn test_microphone(&self) -> Result<(), String> {
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if s.bluetooth_microphone().is_none() {
            return Err("controller_bluetooth_microphone_required".into());
        }
        // 测试录音仅更新本地电平，保持会话静音意图。
        s.test_microphone_until = Some(Instant::now() + Duration::from_secs(5));
        self.audio.route(s.media_route(Instant::now()));
        s.dirty = true;
        Ok(())
    }
    pub fn observe_microphone(&self, generation: u64, pcm: &[[f32; 480]]) {
        let s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if s.router.generation == generation && !s.effects.microphone_muted {
            self.audio
                .observe_microphone(pcm, s.bluetooth_microphone().is_none());
        }
    }
    pub fn test_lights(&self) -> Result<(), String> {
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if !s
            .selected
            .as_ref()
            .and_then(|id| s.devices.get(id))
            .is_some_and(|d| d.triggers)
        {
            return Err("controller_dualsense_required".into());
        }
        s.test_lights_until = Some((
            Instant::now() + Duration::from_secs(1),
            s.effects.led,
            s.effects.player,
        ));
        s.effects.led = [0, 180, 255];
        s.effects.player = 2;
        s.dirty = true;
        Ok(())
    }
    pub fn test_triggers(&self) -> Result<(), String> {
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if !s
            .selected
            .as_ref()
            .and_then(|id| s.devices.get(id))
            .is_some_and(|d| d.triggers)
        {
            return Err("controller_dualsense_required".into());
        }
        s.effects.triggers = [[0x21, 0xff, 0x03, 0x49, 0x92, 0x24, 0x49, 0, 0, 0, 0]; 2];
        s.test_triggers_until = Some(Instant::now() + Duration::from_secs(1));
        s.dirty = true;
        Ok(())
    }
}
