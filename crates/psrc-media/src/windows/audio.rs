//! WASAPI 共享输出复用 Rust 已解码的交错 Float32 PCM。
use super::Settings;
use crate::audio_route::{is_controller_audio_name, primary_output, OutputEndpoint};
use crate::diagnostics::Statistics;
use std::collections::VecDeque;
use windows::{
    core::{Interface, Result, PCWSTR},
    Win32::{
        Devices::FunctionDiscovery::PKEY_Device_FriendlyName,
        Media::{Audio::*, Multimedia::WAVE_FORMAT_IEEE_FLOAT},
        System::Com::{
            StructuredStorage::{PropVariantClear, PropVariantToStringAlloc},
            *,
        },
    },
};

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct AudioDevice {
    pub id: String,
    pub name: String,
    pub input: bool,
    pub output: bool,
    #[serde(default, rename = "controllerAudio")]
    pub controller_audio: bool,
}

pub unsafe fn devices() -> Result<Vec<AudioDevice>> {
    let enumerator: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
    let collection = enumerator.EnumAudioEndpoints(eAll, DEVICE_STATE_ACTIVE)?;
    let mut devices = Vec::new();
    for index in 0..collection.GetCount()? {
        let endpoint = collection.Item(index)?;
        let flow = endpoint.cast::<IMMEndpoint>()?.GetDataFlow()?;
        let id = endpoint.GetId()?;
        let text = id.to_string();
        CoTaskMemFree(Some(id.0.cast()));
        let id = text?;
        let name = (|| -> Result<String> {
            let mut value = endpoint
                .OpenPropertyStore(STGM_READ)?
                .GetValue(&PKEY_Device_FriendlyName)?;
            let text = PropVariantToStringAlloc(&value);
            let _ = PropVariantClear(&mut value);
            let text = text?;
            let name = text.to_string();
            CoTaskMemFree(Some(text.0.cast()));
            Ok(name?)
        })()
        .unwrap_or_else(|_| format!("音频输出 {}", index + 1));
        devices.push(AudioDevice {
            id,
            controller_audio: is_controller_audio_name(&name),
            name,
            input: flow == eCapture,
            output: flow == eRender,
        });
    }
    Ok(devices)
}

pub(super) unsafe fn endpoint_id(device: &IMMDevice) -> Result<String> {
    let id = device.GetId()?;
    let text = id.to_string();
    CoTaskMemFree(Some(id.0.cast()));
    Ok(text?)
}

pub struct Audio {
    pub endpoint_id: String,
    client: IAudioClient,
    sink: IAudioRenderClient,
    capacity: u32,
    channels: u32,
    rate: u32,
    queued: VecDeque<f32>,
    submitted: u64,
    played: u64,
    running: bool,
    starving: bool,
}
impl Audio {
    pub unsafe fn new(channels: u32, rate: u32, settings: &Settings) -> Result<Self> {
        if !(1..=2).contains(&channels) || rate != 48000 {
            return Err(windows::core::Error::from_hresult(
                windows::Win32::Foundation::E_INVALIDARG,
            ));
        }
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let available = devices()?;
        let endpoints: Vec<_> = available
            .iter()
            .filter(|device| device.output)
            .map(|device| OutputEndpoint {
                id: device.id.as_str(),
                controller_audio: device.controller_audio,
            })
            .collect();
        let default = enumerator
            .GetDefaultAudioEndpoint(eRender, eConsole)
            .ok()
            .and_then(|device| endpoint_id(&device).ok());
        let id = primary_output(
            &endpoints,
            settings.output_device_id.as_deref(),
            default.as_deref(),
        )
        .ok_or_else(|| {
            windows::core::Error::from_hresult(windows::Win32::Foundation::E_INVALIDARG)
        })?;
        let id: Vec<u16> = id.encode_utf16().chain(Some(0)).collect();
        let device = enumerator.GetDevice(PCWSTR(id.as_ptr()))?;
        let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
        let endpoint_id = endpoint_id(&device)?;
        let format = WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_IEEE_FLOAT as u16,
            nChannels: channels as u16,
            nSamplesPerSec: rate,
            nAvgBytesPerSec: rate * channels * 4,
            nBlockAlign: (channels * 4) as u16,
            wBitsPerSample: 32,
            cbSize: 0,
        };
        client.Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
            settings.audio_buffer_ms.max(10) as i64 * 10_000,
            0,
            &format,
            None,
        )?;
        let sink = client.GetService()?;
        let capacity = client.GetBufferSize()?;
        Ok(Self {
            endpoint_id,
            client,
            sink,
            capacity,
            channels,
            rate,
            queued: VecDeque::new(),
            submitted: 0,
            played: 0,
            running: false,
            starving: false,
        })
    }

    pub fn push(
        &mut self,
        data: &[u8],
        settings: &Settings,
        statistics: &mut Statistics,
    ) -> Result<()> {
        if data.len() % (self.channels as usize * 4) != 0 || data.len() > 1024 * 1024 {
            return Err(windows::core::Error::from_hresult(
                windows::Win32::Foundation::E_INVALIDARG,
            ));
        }
        let mut samples = Vec::with_capacity(data.len() / 4);
        for bytes in data.chunks_exact(4) {
            let sample = f32::from_le_bytes(bytes.try_into().unwrap());
            if !sample.is_finite() {
                return Err(windows::core::Error::from_hresult(
                    windows::Win32::Foundation::E_INVALIDARG,
                ));
            }
            samples.push(sample);
        }
        self.queued.extend(samples);
        let budget = (self.rate * settings.audio_buffer_ms / 1000 * self.channels) as usize;
        while self.queued.len() > budget {
            for _ in 0..self.channels {
                self.queued.pop_front();
            }
            statistics.audio_dropped_frames += 1;
        }
        Ok(())
    }
    pub unsafe fn tick(&mut self, settings: &Settings, statistics: &mut Statistics) -> Result<()> {
        let padding = self.client.GetCurrentPadding()?;
        let played = self.submitted.saturating_sub(padding as u64);
        statistics.audio_played_frames += played.saturating_sub(self.played);
        self.played = played;
        let frames =
            (self.queued.len() as u32 / self.channels).min(self.capacity.saturating_sub(padding));
        if frames > 0 {
            let destination = self.sink.GetBuffer(frames)?;
            let output = std::slice::from_raw_parts_mut(
                destination.cast::<f32>(),
                (frames * self.channels) as usize,
            );
            let volume = if settings.audio_muted {
                0.
            } else {
                settings.volume as f32
            };
            for sample in output {
                *sample = self.queued.pop_front().unwrap() * volume;
            }
            self.sink.ReleaseBuffer(frames, 0)?;
            self.submitted += frames as u64;
            if !self.running {
                self.client.Start()?;
                self.running = true;
            }
            self.starving = false;
        } else if padding == 0 && self.running && !self.starving {
            statistics.audio_underruns += 1;
            self.starving = true;
        }
        statistics.audio_queued_ms =
            (self.queued.len() as f64 / self.channels as f64 + padding as f64) * 1000.
                / self.rate as f64;
        statistics.audio_running = self.running.into();
        Ok(())
    }
    pub unsafe fn reset(&mut self) {
        let _ = self.client.Stop();
        let _ = self.client.Reset();
        self.queued.clear();
        self.running = false;
        self.submitted = 0;
        self.played = 0;
    }
}
impl Drop for Audio {
    fn drop(&mut self) {
        unsafe {
            self.reset();
        }
    }
}
