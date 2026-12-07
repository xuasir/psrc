use super::*;
use app_input::dualsense::MicrophoneSource;
use psrc_media::audio_route::controller_input;

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) enum MicrophoneRoute {
    #[default]
    System,
    Controller {
        id: String,
        bluetooth: bool,
        input: Option<String>,
        source: MicrophoneSource,
        gain: u32,
    },
    Unavailable {
        id: String,
        reason: String,
    },
}
impl MicrophoneRoute {
    pub(super) fn bluetooth(&self) -> Option<(String, MicrophoneSource, u32)> {
        match self {
            Self::Controller {
                id,
                bluetooth: true,
                source,
                gain,
                ..
            } => Some((id.clone(), *source, *gain)),
            _ => None,
        }
    }
    pub(super) fn controller(&self) -> Option<&str> {
        match self {
            Self::Controller { id, .. } | Self::Unavailable { id, .. } => Some(id),
            Self::System => None,
        }
    }
    pub(super) fn blocked(&self) -> bool {
        matches!(self, Self::Unavailable { .. })
    }
}

#[derive(Default)]
pub(super) struct AutomaticAudio {
    pub(super) microphone: MicrophoneRoute,
    pub(super) headset: bool,
    devices: Vec<(String, String, bool, bool)>,
    next_probe: Option<Instant>,
    applied: Option<PlayerConfig>,
    failed_at: Option<Instant>,
}
impl PlayerState {
    pub(in crate::mods::session::player) fn native_config(
        &self,
        config: &PlayerConfig,
    ) -> PlayerConfig {
        let mut effective = config.clone();
        effective.audio_muted |= self.automatic_audio.headset;
        match &self.automatic_audio.microphone {
            MicrophoneRoute::Controller {
                bluetooth: false,
                input,
                ..
            } => effective.input_device_id = input.clone(),
            MicrophoneRoute::Controller { .. } | MicrophoneRoute::Unavailable { .. } => {
                effective.input_device_id = None
            }
            MicrophoneRoute::System => {}
        }
        effective
    }
    pub(in crate::mods::session::player) fn invalidate_audio_route(&mut self) {
        self.automatic_audio.next_probe = None;
    }
    pub(super) fn sync_audio_route(
        &mut self,
        host: &app_input::host::Host,
        player: &Player,
    ) -> AppResult<bool> {
        let now = Instant::now();
        let controller = host.controller_audio(self.snapshot.generation);
        if self
            .automatic_audio
            .next_probe
            .is_none_or(|deadline| now >= deadline)
        {
            self.automatic_audio.next_probe = Some(now + Duration::from_secs(1));
            self.automatic_audio.devices = NativeMedia::audio_devices().unwrap_or_default();
        }
        let mut microphone = match controller.as_ref() {
            Some(device) if device.bluetooth => MicrophoneRoute::Controller {
                id: device.id.clone(),
                bluetooth: true,
                input: None,
                source: device.source,
                gain: device.gain,
            },
            Some(device) => match controller_input(
                self.automatic_audio
                    .devices
                    .iter()
                    .filter(|(_, _, input, _)| *input)
                    .map(|(id, name, _, _)| (id.as_str(), name.as_str())),
                device.usb_devices,
            ) {
                Ok(input) => MicrophoneRoute::Controller {
                    id: device.id.clone(),
                    bluetooth: false,
                    input: Some(input.into()),
                    source: device.source,
                    gain: device.gain,
                },
                Err(reason) => MicrophoneRoute::Unavailable {
                    id: device.id.clone(),
                    reason: reason.into(),
                },
            },
            None => MicrophoneRoute::System,
        };
        let previous = self.automatic_audio.microphone.clone();
        let headset = controller
            .as_ref()
            .is_some_and(|device| device.headphones && device.output_ready);
        let previous_headset = self.automatic_audio.headset;
        self.automatic_audio.headset = headset;
        self.automatic_audio.microphone = microphone.clone();
        let config = self.native_config(&self.snapshot.config);
        let input_changed = self
            .automatic_audio
            .applied
            .as_ref()
            .is_some_and(|previous| previous.input_device_id != config.input_device_id);
        let mut input_applied = false;
        if self.automatic_audio.applied.as_ref() != Some(&config)
            && self
                .automatic_audio
                .failed_at
                .is_none_or(|deadline| now >= deadline)
        {
            if previous != microphone || input_changed {
                player.native.microphone(true);
                player.native.microphone_pcm();
            }
            match player.native.configure_audio(&config) {
                Ok(()) => {
                    input_applied = input_changed;
                    self.automatic_audio.applied = Some(config);
                    self.automatic_audio.failed_at = None;
                }
                Err(error) => {
                    player.native.microphone(true);
                    self.automatic_audio.failed_at = Some(now + Duration::from_secs(1));
                    if let Some(id) = microphone.controller() {
                        microphone = MicrophoneRoute::Unavailable {
                            id: id.into(),
                            reason: "controller_audio_configuration_failed".into(),
                        };
                    }
                    if previous != microphone {
                        self.warning(error);
                    }
                    self.automatic_audio.microphone = microphone.clone();
                    self.automatic_audio.headset = false;
                    // 配置失败时先归还系统输出，采集继续保持关闭。
                    let mut fallback = self.snapshot.config.clone();
                    fallback.input_device_id = None;
                    fallback.output_device_id = config.output_device_id.clone();
                    let _ = player.native.configure_audio(&fallback);
                }
            }
        } else if self.automatic_audio.applied.as_ref() != Some(&config) {
            if let Some(id) = microphone.controller() {
                microphone = MicrophoneRoute::Unavailable {
                    id: id.into(),
                    reason: "controller_audio_configuration_failed".into(),
                };
                self.automatic_audio.microphone = microphone.clone();
            }
            self.automatic_audio.headset = false;
        }
        if previous_headset != self.automatic_audio.headset {
            self.voice.reset();
        }
        host.audio_routing(
            self.snapshot.generation,
            app_input::host::AudioRouting {
                microphone: Some(
                    match &microphone {
                        MicrophoneRoute::System => "system",
                        MicrophoneRoute::Controller {
                            source: MicrophoneSource::Headset,
                            ..
                        } => "headset",
                        MicrophoneRoute::Controller { .. } => "builtIn",
                        MicrophoneRoute::Unavailable { .. } => "unavailable",
                    }
                    .into(),
                ),
                headset: self.automatic_audio.headset,
                error: match &microphone {
                    MicrophoneRoute::Unavailable { reason, .. } => Some(reason.clone()),
                    _ => None,
                },
            },
        );
        Ok(previous != microphone || input_applied)
    }
}
