//! WASAPI 原生输入与系统混合格式，采集失效由播放器静音反馈处理。
use super::{Settings, Shared};
use crate::capture::{CaptureConverter, SampleFormat};
use windows::{
    core::{Interface, Result, GUID, PCWSTR},
    Win32::{
        Media::{Audio::*, Multimedia::WAVE_FORMAT_IEEE_FLOAT},
        System::Com::*,
    },
};

pub struct Microphone {
    pub endpoint_id: String,
    client: IAudioClient,
    source: IAudioCaptureClient,
    converter: CaptureConverter,
    stride: usize,
    pub revision: u64,
    pub raw_fallback: bool,
}
struct MixFormat(*mut WAVEFORMATEX);
impl Drop for MixFormat {
    fn drop(&mut self) {
        unsafe {
            CoTaskMemFree(Some(self.0.cast()));
        }
    }
}
impl Microphone {
    pub unsafe fn new(settings: &Settings, revision: u64) -> Result<Self> {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let device = if let Some(id) = &settings.input_device_id {
            let id: Vec<u16> = id.encode_utf16().chain(Some(0)).collect();
            enumerator.GetDevice(PCWSTR(id.as_ptr()))?
        } else {
            enumerator.GetDefaultAudioEndpoint(eCapture, eCommunications)?
        };
        let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
        let endpoint_id = super::audio::endpoint_id(&device)?;
        let mut properties = AudioClientProperties {
            cbSize: std::mem::size_of::<AudioClientProperties>() as u32,
            eCategory: if settings.voice_processing {
                AudioCategory_Communications
            } else {
                AudioCategory_Other
            },
            // 系统 communications 效果由设备 APO 提供，RAW 用于显式关闭系统处理。
            Options: if settings.voice_processing {
                AUDCLNT_STREAMOPTIONS_NONE
            } else {
                AUDCLNT_STREAMOPTIONS_RAW
            },
            ..Default::default()
        };
        let mut raw_fallback = false;
        if let Ok(client2) = client.cast::<IAudioClient2>() {
            if client2.SetClientProperties(&properties).is_err() {
                // USB 控制器可能仅提供标准共享采集；继续用基础 IAudioClient 初始化。
                properties.Options = AUDCLNT_STREAMOPTIONS_NONE;
                properties.eCategory = AudioCategory_Other;
                let _ = client2.SetClientProperties(&properties);
                raw_fallback = true;
            }
        } else {
            raw_fallback = true;
        }
        let format = MixFormat(client.GetMixFormat()?);
        let native = &*format.0;
        let bits = native.wBitsPerSample;
        let tag = native.wFormatTag as u32;
        let subformat = if tag == 0xfffe && native.cbSize >= 22 {
            Some(std::ptr::read_unaligned(std::ptr::addr_of!(
                (*(format.0.cast::<WAVEFORMATEXTENSIBLE>())).SubFormat
            )))
        } else {
            None
        };
        let float_guid = GUID::from_u128(0x00000003_0000_0010_8000_00aa00389b71);
        let pcm_guid = GUID::from_u128(0x00000001_0000_0010_8000_00aa00389b71);
        let sample_format =
            if (tag == WAVE_FORMAT_IEEE_FLOAT || subformat == Some(float_guid)) && bits == 32 {
                SampleFormat::Float32
            } else if tag == WAVE_FORMAT_PCM || subformat == Some(pcm_guid) {
                match bits {
                    16 => SampleFormat::Pcm16,
                    24 => SampleFormat::Pcm24,
                    32 => SampleFormat::Pcm32,
                    _ => return Err(invalid()),
                }
            } else {
                return Err(invalid());
            };
        let channels = native.nChannels as u32;
        let rate = native.nSamplesPerSec;
        let stride = native.nBlockAlign as usize;
        if stride != channels as usize * sample_format.bytes() {
            return Err(invalid());
        }
        let converter =
            CaptureConverter::new(rate, channels, sample_format).map_err(|_| invalid())?;
        client.Initialize(AUDCLNT_SHAREMODE_SHARED, 0, 200_000, 0, format.0, None)?;
        let source = client.GetService()?;
        client.Start()?;
        Ok(Self {
            endpoint_id,
            client,
            source,
            converter,
            stride,
            revision,
            raw_fallback,
        })
    }

    pub unsafe fn tick(&mut self, shared: &Shared) -> Result<bool> {
        let mut captured = false;
        for _ in 0..8 {
            if self.source.GetNextPacketSize()? == 0 {
                break;
            }
            let mut data = std::ptr::null_mut();
            let mut frames = 0;
            let mut flags = 0;
            self.source
                .GetBuffer(&mut data, &mut frames, &mut flags, None, None)?;
            let result = (|| {
                if frames > 192000 {
                    return Err(invalid());
                }
                if flags & AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY.0 as u32 != 0 {
                    self.converter.reset();
                }
                let bytes = if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 {
                    None
                } else if data.is_null() {
                    return Err(invalid());
                } else {
                    Some(std::slice::from_raw_parts(
                        data,
                        frames as usize * self.stride,
                    ))
                };
                self.converter
                    .push(bytes, frames as usize, |pcm| {
                        shared.microphone(pcm, self.revision)
                    })
                    .map_err(|_| invalid())
            })();
            // 转换失败也必须归还系统采集包。
            self.source.ReleaseBuffer(frames)?;
            result?;
            captured |= frames > 0;
        }
        Ok(captured)
    }
}
fn invalid() -> windows::core::Error {
    windows::core::Error::from_hresult(windows::Win32::Foundation::E_INVALIDARG)
}
impl Drop for Microphone {
    fn drop(&mut self) {
        unsafe {
            let _ = self.client.Stop();
            let _ = self.client.Reset();
        }
    }
}
