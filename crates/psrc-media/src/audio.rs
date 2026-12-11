//! 原生音频消费：Opus/PCM 和 PLC，麦克风遵循已协商 mono/48kHz/10ms 契约。
use crate::packets::{Packet, AUDIO};
use opus::{Application, Bitrate, Channels, Decoder, Encoder};
use psengine_stream::{AudioKind, EncodedAudio};
use psengine_takion::{launch::AudioFormat, protocol::StreamInfo};
use serde_json::json;

#[derive(Default)]
pub struct AudioDecoder {
    format: Option<AudioFormat>,
    decoder: Option<Decoder>,
    raw_pcm: bool,
    samples: Vec<f32>,
}
impl AudioDecoder {
    pub fn configure(&mut self, info: &StreamInfo) -> Result<(), String> {
        let audio = info.validate_media().map_err(|e| e.to_string())?;
        let format = audio.primary;
        self.raw_pcm = audio
            .channels
            .iter()
            .any(|c| c.kind == 0 && c.raw_pcm == Some(true));
        self.decoder = if self.raw_pcm {
            None
        } else {
            let channels = match format.channels {
                1 => Channels::Mono,
                2 => Channels::Stereo,
                _ => return Err("audio_opus_channels".into()),
            };
            Some(Decoder::new(format.rate, channels).map_err(|_| "audio_opus_format")?)
        };
        self.samples = vec![0.; format.frame_samples as usize * format.channels as usize];
        self.format = Some(format);
        Ok(())
    }
    pub fn decode(
        &mut self,
        audio: EncodedAudio,
        generation: u64,
    ) -> Result<Option<Packet>, String> {
        if audio.kind != AudioKind::Audio {
            return Ok(None);
        }
        let format = self.format.ok_or("audio_format_pending")?;
        let count = if self.raw_pcm {
            let unit = format.bits as usize / 8;
            if audio.data.len() % (unit * format.channels as usize) != 0
                || audio.data.len() > self.samples.len() * unit
            {
                return Err("audio_pcm_size".into());
            }
            for (sample, bytes) in self.samples.iter_mut().zip(audio.data.chunks_exact(unit)) {
                *sample = match format.bits {
                    16 => i16::from_le_bytes(bytes.try_into().unwrap()) as f32 / 32768.,
                    24 => {
                        (i32::from_le_bytes([0, bytes[0], bytes[1], bytes[2]]) >> 8) as f32
                            / 8388608.
                    }
                    32 => i32::from_le_bytes(bytes.try_into().unwrap()) as f32 / 2147483648.,
                    _ => return Err("audio_pcm_format".into()),
                };
            }
            audio.data.len() / unit / format.channels as usize
        } else {
            self.decoder
                .as_mut()
                .ok_or("audio_opus_pending")?
                .decode_float(&audio.data, &mut self.samples, false)
                .map_err(|_| "audio_opus_decode")?
        };
        Ok(Some(self.packet(
            audio.frame,
            count,
            generation,
            false,
            crate::packets::nanos(audio.received),
        )))
    }
    pub fn conceal(&mut self, frame: u16, generation: u64) -> Result<Packet, String> {
        let format = self.format.ok_or("audio_format_pending")?;
        let count = if self.raw_pcm {
            self.samples.fill(0.);
            format.frame_samples as usize
        } else {
            self.decoder
                .as_mut()
                .ok_or("audio_opus_pending")?
                .decode_float(&[], &mut self.samples, false)
                .map_err(|_| "audio_opus_concealment")?
        };
        Ok(self.packet(frame, count, generation, true, crate::packets::now_ns()))
    }
    fn packet(
        &self,
        frame: u16,
        count: usize,
        generation: u64,
        concealment: bool,
        received_ns: u64,
    ) -> Packet {
        let format = self.format.unwrap();
        let data = self.samples[..count * format.channels as usize]
            .iter()
            .flat_map(|sample| sample.to_le_bytes())
            .collect();
        Packet::new(
            AUDIO,
            generation,
            json!({"frame":frame,"channels":format.channels,"rate":format.rate,"samples":count,"pcmFormat":"float32","concealment":concealment,"receivedNs":received_ns}),
            data,
        )
    }
}
pub struct MicrophoneEncoder(Encoder);
impl MicrophoneEncoder {
    pub fn new() -> Result<Self, String> {
        let mut encoder = Encoder::new(48000, Channels::Mono, Application::LowDelay)
            .map_err(|_| "microphone_encoder")?;
        encoder
            .set_bitrate(Bitrate::Bits(32000))
            .map_err(|_| "microphone_bitrate")?;
        encoder.set_vbr(false).map_err(|_| "microphone_cbr")?;
        Ok(Self(encoder))
    }
    pub fn encode(&mut self, pcm: &[f32]) -> Result<[u8; 40], String> {
        if pcm.len() != 480 || pcm.iter().any(|v| !v.is_finite()) {
            return Err("microphone_pcm".into());
        }
        let mut unit = [0; 40];
        let size = self
            .0
            .encode_float(pcm, &mut unit)
            .map_err(|_| "microphone_encode")?;
        if size != 40 {
            return Err("microphone_packet_size".into());
        }
        Ok(unit)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn microphone_is_fixed_cbr_and_decodes_to_ten_milliseconds() {
        let pcm: Vec<_> = (0..480).map(|i| (i as f32 * 0.05).sin() * 0.2).collect();
        let mut encoder = MicrophoneEncoder::new().unwrap();
        assert_eq!(encoder.encode(&[0.; 480]).unwrap().len(), 40);
        let unit = encoder.encode(&pcm).unwrap();
        let mut decoder = Decoder::new(48000, Channels::Mono).unwrap();
        let mut decoded = [0.; 480];
        assert_eq!(
            decoder.decode_float(&unit, &mut decoded, false).unwrap(),
            480
        );
        assert!(decoded.iter().any(|v| v.abs() > 0.01));
        assert!(encoder.encode(&[f32::NAN; 480]).is_err());
    }
}
