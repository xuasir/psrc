//! Apple 与桌面消费同一音频编解码契约。
use psrc_media::{audio::MicrophoneEncoder, packets::Packet, voice::MicrophoneProcessor};
use serde::Deserialize;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Settings {
    pub voice_processing: bool,
    pub microphone_gain: f32,
    pub audio_buffer_ms: u32,
}
impl Settings {
    pub fn validate(&self) -> Result<(), String> {
        if !self.microphone_gain.is_finite()
            || !(0.0..=2.0).contains(&self.microphone_gain)
            || !(5..=200).contains(&self.audio_buffer_ms)
        {
            return Err("invalid_audio_settings".into());
        }
        Ok(())
    }
}

/// 原会话线程唯一持有 DSP、回声参考与 Opus 历史。
pub(super) struct Microphone {
    settings: Settings,
    processor: MicrophoneProcessor,
    encoder: Option<MicrophoneEncoder>,
}
impl Microphone {
    pub fn new(settings: Settings) -> Self {
        Self {
            settings,
            processor: MicrophoneProcessor::default(),
            encoder: None,
        }
    }
    pub fn reset(&mut self) {
        self.processor.reset();
        self.encoder = None;
    }
    pub fn configure(&mut self, settings: Settings) {
        self.reset();
        self.settings = settings;
    }
    pub fn encode(&mut self, pcm: &[f32; 480], at: Instant) -> Result<[u8; 40], String> {
        self.processor.configure(self.settings.voice_processing)?;
        let pcm = self
            .processor
            .process(pcm, self.settings.microphone_gain, at)?;
        if self.encoder.is_none() {
            self.encoder = Some(MicrophoneEncoder::new()?);
        }
        self.encoder.as_mut().unwrap().encode(&pcm)
    }
    pub fn playback(&mut self, packet: &Packet, enabled: bool) -> Result<(), String> {
        if packet.kind == psrc_media::packets::AUDIO_CONFIG {
            self.reset();
        }
        if !enabled || packet.kind != psrc_media::packets::AUDIO {
            return Ok(());
        }
        self.processor.configure(self.settings.voice_processing)?;
        let metadata: serde_json::Value = serde_json::from_slice(packet.metadata.as_bytes())
            .map_err(|_| "voice_reference_metadata")?;
        self.processor.playback(
            &packet.data,
            metadata["channels"].as_u64().unwrap_or(0) as u8,
            metadata["rate"].as_u64().unwrap_or(0) as u32,
            1.0,
            Instant::now(),
            Duration::from_millis(self.settings.audio_buffer_ms as u64),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn software_voice_keeps_wire_contract_and_clears_source_history() {
        let settings = Settings {
            voice_processing: true,
            microphone_gain: 1.5,
            audio_buffer_ms: 24,
        };
        let mut microphone = Microphone::new(settings);
        let pcm = std::array::from_fn(|i| (i as f32 * 0.1).sin() * 0.25);
        let data = pcm.iter().flat_map(|v| v.to_le_bytes()).collect();
        let packet = Packet::new(
            psrc_media::packets::AUDIO,
            1,
            json!({"rate":48000,"channels":1}),
            data,
        );
        microphone.playback(&packet, true).unwrap();
        let now = Instant::now();
        let first = microphone.encode(&pcm, now).unwrap();
        assert_eq!(first.len(), 40);
        microphone
            .encode(&pcm, now + Duration::from_millis(10))
            .unwrap();
        microphone.reset();
        assert_eq!(
            microphone.encode(&pcm, now).unwrap(),
            Microphone::new(settings).encode(&pcm, now).unwrap()
        );
        let zero = Settings {
            voice_processing: false,
            microphone_gain: 0.0,
            ..settings
        };
        microphone.configure(zero);
        assert_eq!(
            microphone.encode(&pcm, now).unwrap(),
            MicrophoneEncoder::new()
                .unwrap()
                .encode(&[0.0; 480])
                .unwrap()
        );
    }
}
