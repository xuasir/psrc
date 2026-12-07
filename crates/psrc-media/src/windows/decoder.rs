//! D3D11 aware MFT；同步与异步 transform 共用有界输入/输出状态。
use super::gpu::Gpu;
use std::mem::ManuallyDrop;
use windows::{
    core::{Interface, Result, GUID},
    Win32::{Media::MediaFoundation::*, System::Com::CoTaskMemFree},
};

#[derive(Clone)]
pub struct VideoConfig {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub hevc: bool,
    pub hdr: bool,
    pub header: Vec<u8>,
}

pub struct Decoder {
    transform: IMFTransform,
    activation: IMFActivate,
    events: Option<IMFMediaEventGenerator>,
    input_ready: u32,
    output_ready: u32,
    pub config: VideoConfig,
    timestamp: i64,
    prepend_header: bool,
}

// MFTEnumEx 返回的 COM 数组必须逐项 Release，再释放 CoTaskMem。
struct Activations(*mut Option<IMFActivate>, u32);
impl Drop for Activations {
    fn drop(&mut self) {
        unsafe {
            for index in 0..self.1 as usize {
                std::ptr::drop_in_place(self.0.add(index));
            }
            CoTaskMemFree(Some(self.0.cast()));
        }
    }
}

impl Decoder {
    pub unsafe fn new(gpu: &Gpu, config: VideoConfig) -> Result<Self> {
        let input = MFT_REGISTER_TYPE_INFO {
            guidMajorType: MFMediaType_Video,
            guidSubtype: if config.hevc {
                MFVideoFormat_HEVC
            } else {
                MFVideoFormat_H264
            },
        };
        let mut last = windows::core::Error::from_hresult(MF_E_TOPO_CODEC_NOT_FOUND);
        // 优先设备 MFT，再使用系统 DXVA MFT；两者均要求 D3D11 GPU 输出。
        for flags in [
            MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_SORTANDFILTER,
            MFT_ENUM_FLAG_SYNCMFT | MFT_ENUM_FLAG_ASYNCMFT | MFT_ENUM_FLAG_SORTANDFILTER,
        ] {
            let mut list = Activations(std::ptr::null_mut(), 0);
            MFTEnumEx(
                MFT_CATEGORY_VIDEO_DECODER,
                flags,
                Some(&input),
                None,
                &mut list.0,
                &mut list.1,
            )?;
            for index in 0..list.1 as usize {
                let Some(activation) = &*list.0.add(index) else {
                    continue;
                };
                let attempt = (|| -> Result<Self> {
                    let transform: IMFTransform = activation.ActivateObject()?;
                    let attributes = transform.GetAttributes()?;
                    if attributes.GetUINT32(&MF_SA_D3D11_AWARE).unwrap_or(0) == 0 {
                        return Err(windows::core::Error::from_hresult(
                            MF_E_UNSUPPORTED_D3D_TYPE,
                        ));
                    }
                    let asynchronous = attributes.GetUINT32(&MF_TRANSFORM_ASYNC).unwrap_or(0) != 0;
                    if asynchronous {
                        attributes.SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1)?;
                    }
                    let _ = attributes.SetUINT32(&MF_LOW_LATENCY, 1);
                    transform.ProcessMessage(
                        MFT_MESSAGE_SET_D3D_MANAGER,
                        gpu.manager.as_raw() as usize,
                    )?;
                    let media_type = MFCreateMediaType()?;
                    media_type.SetGUID(&MF_MT_MAJOR_TYPE, &input.guidMajorType)?;
                    media_type.SetGUID(&MF_MT_SUBTYPE, &input.guidSubtype)?;
                    media_type.SetUINT64(&MF_MT_FRAME_SIZE, pair(config.width, config.height))?;
                    media_type.SetUINT64(&MF_MT_FRAME_RATE, pair(config.fps, 1))?;
                    media_type.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pair(1, 1))?;
                    media_type
                        .SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
                    if config.hdr {
                        media_type
                            .SetUINT32(&MF_MT_VIDEO_PRIMARIES, MFVideoPrimaries_BT2020.0 as u32)?;
                        media_type
                            .SetUINT32(&MF_MT_TRANSFER_FUNCTION, MFVideoTransFunc_2084.0 as u32)?;
                        media_type.SetUINT32(
                            &MF_MT_YUV_MATRIX,
                            MFVideoTransferMatrix_BT2020_10.0 as u32,
                        )?;
                    }
                    media_type.SetBlob(&MF_MT_MPEG_SEQUENCE_HEADER, &config.header)?;
                    transform.SetInputType(0, &media_type, 0)?;
                    select_output(&transform, config.hdr)?;
                    transform.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
                    transform.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)?;
                    Ok(Self {
                        events: if asynchronous {
                            Some(transform.cast()?)
                        } else {
                            None
                        },
                        transform,
                        activation: activation.clone(),
                        input_ready: 0,
                        output_ready: 0,
                        config: config.clone(),
                        timestamp: 0,
                        prepend_header: true,
                    })
                })();
                match attempt {
                    Ok(decoder) => return Ok(decoder),
                    Err(error) => {
                        last = error;
                        let _ = activation.ShutdownObject();
                    }
                }
            }
        }
        Err(last)
    }

    pub unsafe fn poll(&mut self) -> Result<()> {
        let Some(events) = &self.events else {
            return Ok(());
        };
        for _ in 0..32 {
            let event = match events.GetEvent(MF_EVENT_FLAG_NO_WAIT) {
                Ok(event) => event,
                Err(error) if error.code() == MF_E_NO_EVENTS_AVAILABLE => break,
                Err(error) => return Err(error),
            };
            event.GetStatus()?.ok()?;
            let kind = MF_EVENT_TYPE(event.GetType()? as i32);
            if kind == METransformNeedInput {
                self.input_ready = self.input_ready.saturating_add(1).min(8);
            }
            if kind == METransformHaveOutput {
                self.output_ready = self.output_ready.saturating_add(1).min(8);
            }
        }
        Ok(())
    }
    pub fn accepts_input(&self) -> bool {
        self.events.is_none() || self.input_ready > 0
    }

    pub unsafe fn input(&mut self, data: &[u8], independent: bool) -> Result<i64> {
        let header = if self.prepend_header {
            self.config.header.as_slice()
        } else {
            &[]
        };
        let size = header.len() + data.len();
        let buffer = MFCreateMemoryBuffer(size as u32)?;
        let mut destination = std::ptr::null_mut();
        buffer.Lock(&mut destination, None, None)?;
        std::ptr::copy_nonoverlapping(header.as_ptr(), destination, header.len());
        std::ptr::copy_nonoverlapping(data.as_ptr(), destination.add(header.len()), data.len());
        buffer.Unlock()?;
        buffer.SetCurrentLength(size as u32)?;
        let sample = MFCreateSample()?;
        sample.AddBuffer(&buffer)?;
        sample.SetSampleTime(self.timestamp)?;
        let duration = 10_000_000 / self.config.fps as i64;
        sample.SetSampleDuration(duration)?;
        sample.SetUINT32(&MFSampleExtension_CleanPoint, independent.into())?;
        self.transform.ProcessInput(0, &sample, 0)?;
        let timestamp = self.timestamp;
        self.timestamp += duration;
        self.prepend_header = false;
        self.input_ready = self.input_ready.saturating_sub(1);
        Ok(timestamp)
    }

    pub unsafe fn output(&mut self) -> Result<Option<IMFSample>> {
        if self.events.is_some() && self.output_ready == 0 {
            return Ok(None);
        }
        for _ in 0..4 {
            let mut output = [MFT_OUTPUT_DATA_BUFFER::default()];
            let mut status = 0;
            let result = self.transform.ProcessOutput(0, &mut output, &mut status);
            // windows-rs 用 ManuallyDrop 表示 C 输出字段，所有返回路径都显式释放。
            let sample = ManuallyDrop::take(&mut output[0].pSample);
            drop(ManuallyDrop::take(&mut output[0].pEvents));
            match result {
                Ok(()) => {
                    self.output_ready = self.output_ready.saturating_sub(1);
                    return Ok(sample);
                }
                Err(error) if error.code() == MF_E_TRANSFORM_STREAM_CHANGE => {
                    select_output(&self.transform, self.config.hdr)?
                }
                Err(error) if error.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => {
                    self.output_ready = 0;
                    return Ok(None);
                }
                Err(error) => return Err(error),
            }
        }
        Err(windows::core::Error::from_hresult(
            MF_E_TRANSFORM_STREAM_CHANGE,
        ))
    }
}

unsafe fn select_output(transform: &IMFTransform, hdr: bool) -> Result<()> {
    for index in 0..32 {
        let media_type = transform.GetOutputAvailableType(0, index)?;
        let subtype: GUID = media_type.GetGUID(&MF_MT_SUBTYPE)?;
        if subtype == MFVideoFormat_P010 || !hdr && subtype == MFVideoFormat_NV12 {
            transform.SetOutputType(0, &media_type, 0)?;
            if transform.GetOutputStreamInfo(0)?.dwFlags
                & MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 as u32
                == 0
            {
                return Err(windows::core::Error::from_hresult(
                    MF_E_UNSUPPORTED_D3D_TYPE,
                ));
            }
            return Ok(());
        }
    }
    Err(windows::core::Error::from_hresult(MF_E_INVALIDMEDIATYPE))
}
fn pair(high: u32, low: u32) -> u64 {
    ((high as u64) << 32) | low as u64
}
impl Drop for Decoder {
    fn drop(&mut self) {
        unsafe {
            let _ = self.transform.ProcessMessage(MFT_MESSAGE_COMMAND_FLUSH, 0);
            let _ = self
                .transform
                .ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0);
            let _ = self
                .transform
                .ProcessMessage(MFT_MESSAGE_NOTIFY_END_STREAMING, 0);
            let _ = self.activation.ShutdownObject();
        }
    }
}
