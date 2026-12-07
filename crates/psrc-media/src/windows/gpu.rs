//! MF 解码纹理直接经 D3D11 视频处理器写入 flip 交换链。
use super::hdr::HdrShader;
use crate::color::HdrMetadata;
use crate::geometry::{video_rects, Rect};
use std::mem::ManuallyDrop;
use windows::{
    core::{Interface, Result},
    Win32::{
        Foundation::{
            CloseHandle, DXGI_STATUS_OCCLUDED, HANDLE, HMODULE, HWND, RECT, WAIT_OBJECT_0,
        },
        Graphics::{
            Direct3D::*,
            Direct3D11::*,
            Dxgi::{Common::*, *},
        },
        Media::MediaFoundation::*,
        System::Threading::WaitForSingleObject,
        UI::WindowsAndMessaging::{GetClientRect, IsIconic, IsWindowVisible},
    },
};

pub struct Gpu {
    pub device: ID3D11Device,
    pub manager: IMFDXGIDeviceManager,
    context: ID3D11DeviceContext,
    video_device: ID3D11VideoDevice,
    video_context: ID3D11VideoContext,
    chain: IDXGISwapChain2,
    latency: HANDLE,
    window: HWND,
    size: (u32, u32),
    processor: Option<(
        ID3D11VideoProcessorEnumerator,
        ID3D11VideoProcessor,
        (u32, u32),
        u32,
    )>,
    hdr_shader: Option<HdrShader>,
    hdr_output: bool,
    format: DXGI_FORMAT,
    metadata: Option<HdrMetadata>,
}

impl Gpu {
    pub unsafe fn new(window: HWND) -> Result<Self> {
        let mut device = None;
        let mut context = None;
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
            Some(&[D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0]),
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut context),
        )?;
        let device = device.unwrap();
        let context = context.unwrap();
        let threading: ID3D11Multithread = context.cast()?;
        let _ = threading.SetMultithreadProtected(true);
        let video_device = device.cast()?;
        let video_context = context.cast()?;
        let dxgi_device: IDXGIDevice = device.cast()?;
        let factory: IDXGIFactory2 = dxgi_device.GetAdapter()?.GetParent()?;
        let size = client_size(window)?;
        let description = DXGI_SWAP_CHAIN_DESC1 {
            Width: size.0,
            Height: size.1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 2,
            Scaling: DXGI_SCALING_STRETCH,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
            AlphaMode: DXGI_ALPHA_MODE_IGNORE,
            Flags: DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT.0 as u32,
            ..Default::default()
        };
        let mut token = 0;
        let mut manager = None;
        MFCreateDXGIDeviceManager(&mut token, &mut manager)?;
        let manager = manager.unwrap();
        manager.ResetDevice(&device, token)?;
        let chain: IDXGISwapChain2 = factory
            .CreateSwapChainForHwnd(&device, window, &description, None, None)?
            .cast()?;
        factory.MakeWindowAssociation(window, DXGI_MWA_NO_ALT_ENTER)?;
        chain.SetMaximumFrameLatency(1)?;
        let latency = chain.GetFrameLatencyWaitableObject();
        if latency.is_invalid() {
            return Err(windows::core::Error::from_win32());
        }
        Ok(Self {
            device,
            manager,
            context,
            video_device,
            video_context,
            chain,
            latency,
            window,
            size,
            processor: None,
            hdr_shader: None,
            hdr_output: false,
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            metadata: None,
        })
    }

    pub unsafe fn frame_ready(&self) -> bool {
        IsWindowVisible(self.window).as_bool()
            && !IsIconic(self.window).as_bool()
            && WaitForSingleObject(self.latency, 0) == WAIT_OBJECT_0
    }

    pub unsafe fn check_device(&self) -> Result<()> {
        self.device.GetDeviceRemovedReason()
    }

    pub unsafe fn present(
        &mut self,
        sample: &IMFSample,
        source: (u32, u32),
        fps: u32,
        settings: &super::Settings,
        hdr: bool,
        metadata: HdrMetadata,
    ) -> Result<Option<(u32, u32)>> {
        self.prepare_output(hdr, settings.force_sdr, metadata)?;
        let size = self.size;
        let buffer: IMFDXGIBuffer = sample.GetBufferByIndex(0)?.cast()?;
        let mut raw = std::ptr::null_mut();
        buffer.GetResource(&ID3D11Texture2D::IID, &mut raw)?;
        let texture = ID3D11Texture2D::from_raw(raw);
        // MF 与渲染必须共享同一 device，跨 adapter 资源交由能力错误处理。
        if texture.GetDevice()?.as_raw() != self.device.as_raw() {
            return Err(windows::core::Error::from_hresult(
                MF_E_UNSUPPORTED_D3D_TYPE,
            ));
        }
        let mut texture_desc = D3D11_TEXTURE2D_DESC::default();
        texture.GetDesc(&mut texture_desc);
        if hdr {
            if self.hdr_shader.is_none() {
                self.hdr_shader = Some(HdrShader::new(&self.device)?);
            }
            let target: ID3D11Texture2D = self.chain.GetBuffer(0)?;
            self.hdr_shader.as_mut().unwrap().draw(
                &self.device,
                &self.context,
                &texture,
                buffer.GetSubresourceIndex()?,
                &target,
                source,
                size,
                settings,
                self.hdr_output,
            )?;
            return self.commit(texture_desc.Format);
        }
        if self
            .processor
            .as_ref()
            .is_none_or(|(_, _, input, preset)| *input != source || *preset != settings.preset)
        {
            let desc = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
                InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
                InputFrameRate: DXGI_RATIONAL {
                    Numerator: fps,
                    Denominator: 1,
                },
                InputWidth: source.0,
                InputHeight: source.1,
                OutputFrameRate: DXGI_RATIONAL {
                    Numerator: fps,
                    Denominator: 1,
                },
                OutputWidth: size.0,
                OutputHeight: size.1,
                Usage: match settings.preset {
                    0 => D3D11_VIDEO_USAGE_OPTIMAL_SPEED,
                    2 => D3D11_VIDEO_USAGE_OPTIMAL_QUALITY,
                    _ => D3D11_VIDEO_USAGE_PLAYBACK_NORMAL,
                },
            };
            let enumerator = self.video_device.CreateVideoProcessorEnumerator(&desc)?;
            let processor = self.video_device.CreateVideoProcessor(&enumerator, 0)?;
            self.processor = Some((enumerator, processor, source, settings.preset));
        }
        let (enumerator, processor, _, _) = self.processor.as_ref().unwrap();
        let index = buffer.GetSubresourceIndex()?;
        let input_desc = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
            ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
            Anonymous: D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC_0 {
                Texture2D: D3D11_TEX2D_VPIV {
                    MipSlice: index % texture_desc.MipLevels.max(1),
                    ArraySlice: index / texture_desc.MipLevels.max(1),
                },
            },
            ..Default::default()
        };
        let mut input = None;
        self.video_device.CreateVideoProcessorInputView(
            &texture,
            enumerator,
            &input_desc,
            Some(&mut input),
        )?;
        let backbuffer: ID3D11Texture2D = self.chain.GetBuffer(0)?;
        let output_desc = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
            ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D,
            ..Default::default()
        };
        let mut output = None;
        self.video_device.CreateVideoProcessorOutputView(
            &backbuffer,
            enumerator,
            &output_desc,
            Some(&mut output),
        )?;
        let (src, dst) = video_rects(source, size, settings.aspect);
        self.video_context.VideoProcessorSetStreamSourceRect(
            processor,
            0,
            true,
            Some(&native_rect(src)),
        );
        self.video_context.VideoProcessorSetStreamDestRect(
            processor,
            0,
            true,
            Some(&native_rect(dst)),
        );
        self.video_context.VideoProcessorSetOutputTargetRect(
            processor,
            true,
            Some(&RECT {
                left: 0,
                top: 0,
                right: size.0 as i32,
                bottom: size.1 as i32,
            }),
        );
        self.video_context.VideoProcessorSetStreamFrameFormat(
            processor,
            0,
            D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
        );
        self.video_context
            .VideoProcessorSetStreamAutoProcessingMode(processor, 0, false);
        if let Ok(range) =
            enumerator.GetVideoProcessorFilterRange(D3D11_VIDEO_PROCESSOR_FILTER_EDGE_ENHANCEMENT)
        {
            let level = range.Default
                + ((range.Maximum - range.Default) as f64 * settings.sharpening).round() as i32;
            self.video_context.VideoProcessorSetStreamFilter(
                processor,
                0,
                D3D11_VIDEO_PROCESSOR_FILTER_EDGE_ENHANCEMENT,
                settings.sharpening > 0.,
                level,
            );
        }
        // SDR 输入采用有限范围 BT.709，输出为全范围 RGB；背景为黑色 letterbox。
        self.video_context.VideoProcessorSetStreamColorSpace(
            processor,
            0,
            &D3D11_VIDEO_PROCESSOR_COLOR_SPACE {
                _bitfield: (1 << 2) | ((D3D11_VIDEO_PROCESSOR_NOMINAL_RANGE_16_235.0 as u32) << 4),
            },
        );
        self.video_context.VideoProcessorSetOutputColorSpace(
            processor,
            &D3D11_VIDEO_PROCESSOR_COLOR_SPACE::default(),
        );
        self.video_context.VideoProcessorSetOutputBackgroundColor(
            processor,
            false,
            &D3D11_VIDEO_COLOR {
                Anonymous: D3D11_VIDEO_COLOR_0 {
                    RGBA: D3D11_VIDEO_COLOR_RGBA {
                        A: 1.,
                        ..Default::default()
                    },
                },
            },
        );
        let mut stream = D3D11_VIDEO_PROCESSOR_STREAM {
            Enable: true.into(),
            pInputSurface: ManuallyDrop::new(input),
            ..Default::default()
        };
        let result = self.video_context.VideoProcessorBlt(
            processor,
            output.as_ref().unwrap(),
            0,
            std::slice::from_ref(&stream),
        );
        drop(ManuallyDrop::take(&mut stream.pInputSurface));
        result?;
        self.commit(texture_desc.Format)
    }
    unsafe fn commit(&self, format: DXGI_FORMAT) -> Result<Option<(u32, u32)>> {
        let result = self.chain.Present(1, DXGI_PRESENT_DO_NOT_WAIT);
        if result == DXGI_ERROR_WAS_STILL_DRAWING || result == DXGI_STATUS_OCCLUDED {
            return Ok(None);
        }
        result.ok()?;
        Ok(Some((self.chain.GetLastPresentCount()?, format.0 as u32)))
    }

    pub fn hdr_output(&self) -> bool {
        self.hdr_output
    }
    unsafe fn prepare_output(
        &mut self,
        source_hdr: bool,
        force_sdr: bool,
        metadata: HdrMetadata,
    ) -> Result<()> {
        let advanced_color = self
            .chain
            .GetContainingOutput()
            .ok()
            .and_then(|output| output.cast::<IDXGIOutput6>().ok())
            .and_then(|output| output.GetDesc1().ok())
            .is_some_and(|output| output.ColorSpace == DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020);
        let mut hdr = source_hdr && !force_sdr && advanced_color;
        let size = client_size(self.window)?;
        let format = if hdr {
            DXGI_FORMAT_R10G10B10A2_UNORM
        } else {
            DXGI_FORMAT_B8G8R8A8_UNORM
        };
        let changed = self.format != format || self.size != size;
        if changed {
            self.context.ClearState();
            self.context.Flush();
            self.chain.ResizeBuffers(
                0,
                size.0,
                size.1,
                format,
                DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT,
            )?;
            self.processor = None;
            self.size = size;
            self.format = format;
            self.metadata = None;
        }
        let chain3: IDXGISwapChain3 = self.chain.cast()?;
        if hdr
            && chain3
                .CheckColorSpaceSupport(DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020)
                .unwrap_or(0)
                & DXGI_SWAP_CHAIN_COLOR_SPACE_SUPPORT_FLAG_PRESENT.0 as u32
                == 0
        {
            hdr = false;
        }
        if changed || hdr != self.hdr_output {
            chain3.SetColorSpace1(if hdr {
                DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020
            } else {
                DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709
            })?;
            if !hdr {
                self.chain
                    .cast::<IDXGISwapChain4>()?
                    .SetHDRMetaData(DXGI_HDR_METADATA_TYPE_NONE, None)?;
                self.metadata = None;
            }
        }
        if hdr && self.metadata != Some(metadata) {
            let native = DXGI_HDR_METADATA_HDR10 {
                RedPrimary: metadata.primaries[0],
                GreenPrimary: metadata.primaries[1],
                BluePrimary: metadata.primaries[2],
                WhitePoint: metadata.white,
                MaxMasteringLuminance: metadata.mastering_max_nits(),
                MinMasteringLuminance: metadata.min_mastering,
                MaxContentLightLevel: metadata.max_cll,
                MaxFrameAverageLightLevel: metadata.max_fall,
            };
            let bytes = std::slice::from_raw_parts(
                (&native as *const DXGI_HDR_METADATA_HDR10).cast::<u8>(),
                std::mem::size_of_val(&native),
            );
            self.chain
                .cast::<IDXGISwapChain4>()?
                .SetHDRMetaData(DXGI_HDR_METADATA_TYPE_HDR10, Some(bytes))?;
            self.metadata = Some(metadata);
        }
        self.hdr_output = hdr;
        Ok(())
    }

    pub unsafe fn presented_count(&self) -> Option<u32> {
        let mut statistics = DXGI_FRAME_STATISTICS::default();
        self.chain.GetFrameStatistics(&mut statistics).ok()?;
        Some(statistics.PresentCount)
    }
    pub unsafe fn black(&self) -> Result<bool> {
        let backbuffer: ID3D11Texture2D = self.chain.GetBuffer(0)?;
        let mut target = None;
        self.device
            .CreateRenderTargetView(&backbuffer, None, Some(&mut target))?;
        self.context
            .ClearRenderTargetView(target.as_ref().unwrap(), &[0., 0., 0., 1.]);
        let result = self.chain.Present(1, DXGI_PRESENT_DO_NOT_WAIT);
        if result == DXGI_ERROR_WAS_STILL_DRAWING || result == DXGI_STATUS_OCCLUDED {
            return Ok(false);
        }
        result.ok()?;
        Ok(true)
    }
}
unsafe fn client_size(window: HWND) -> Result<(u32, u32)> {
    let mut rect = RECT::default();
    GetClientRect(window, &mut rect)?;
    Ok((
        (rect.right - rect.left).max(1) as u32,
        (rect.bottom - rect.top).max(1) as u32,
    ))
}
fn native_rect(rect: Rect) -> RECT {
    RECT {
        left: rect.left,
        top: rect.top,
        right: rect.right,
        bottom: rect.bottom,
    }
}
impl Drop for Gpu {
    fn drop(&mut self) {
        unsafe {
            self.context.ClearState();
            self.context.Flush();
            let _ = CloseHandle(self.latency);
        }
    }
}
