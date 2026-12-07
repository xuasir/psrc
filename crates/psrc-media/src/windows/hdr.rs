//! P010 的 GPU 采样、PQ 输出和 SDR 色调映射；资源复制保持在 GPU。
use crate::geometry::{video_rects, Rect};
use windows::{
    core::{s, Result, PCSTR},
    Win32::Graphics::{
        Direct3D::{Fxc::*, *},
        Direct3D11::*,
        Dxgi::Common::*,
    },
};

pub struct HdrShader {
    vertex: ID3D11VertexShader,
    pixel: ID3D11PixelShader,
    constants: ID3D11Buffer,
    sampler: ID3D11SamplerState,
    source: Option<(
        ID3D11Texture2D,
        [Option<ID3D11ShaderResourceView>; 2],
        (u32, u32),
    )>,
}
#[repr(C)]
struct Parameters {
    crop: [f32; 4],
    processing: [f32; 4],
}
impl HdrShader {
    pub unsafe fn new(device: &ID3D11Device) -> Result<Self> {
        let mut vertex = None;
        let mut pixel = None;
        device.CreateVertexShader(
            &compile(s!("vs_main"), s!("vs_5_0"))?,
            None,
            Some(&mut vertex),
        )?;
        device.CreatePixelShader(
            &compile(s!("ps_main"), s!("ps_5_0"))?,
            None,
            Some(&mut pixel),
        )?;
        let mut constants = None;
        device.CreateBuffer(
            &D3D11_BUFFER_DESC {
                ByteWidth: std::mem::size_of::<Parameters>() as u32,
                BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                ..Default::default()
            },
            None,
            Some(&mut constants),
        )?;
        let mut sampler = None;
        device.CreateSamplerState(
            &D3D11_SAMPLER_DESC {
                Filter: D3D11_FILTER_MIN_MAG_LINEAR_MIP_POINT,
                AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
                MaxLOD: f32::MAX,
                ComparisonFunc: D3D11_COMPARISON_NEVER,
                ..Default::default()
            },
            Some(&mut sampler),
        )?;
        Ok(Self {
            vertex: vertex.unwrap(),
            pixel: pixel.unwrap(),
            constants: constants.unwrap(),
            sampler: sampler.unwrap(),
            source: None,
        })
    }
    pub unsafe fn draw(
        &mut self,
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        texture: &ID3D11Texture2D,
        subresource: u32,
        target: &ID3D11Texture2D,
        source: (u32, u32),
        size: (u32, u32),
        settings: &super::Settings,
        hdr_output: bool,
    ) -> Result<()> {
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        texture.GetDesc(&mut desc);
        if desc.Format != DXGI_FORMAT_P010 {
            return Err(windows::core::Error::from_hresult(
                windows::Win32::Media::MediaFoundation::MF_E_INVALIDMEDIATYPE,
            ));
        }
        let dimensions = (desc.Width, desc.Height);
        if self
            .source
            .as_ref()
            .is_none_or(|(_, _, previous)| *previous != dimensions)
        {
            desc.ArraySize = 1;
            desc.MipLevels = 1;
            desc.Usage = D3D11_USAGE_DEFAULT;
            desc.BindFlags = D3D11_BIND_SHADER_RESOURCE.0 as u32;
            desc.CPUAccessFlags = 0;
            desc.MiscFlags = 0;
            let mut source = None;
            device.CreateTexture2D(&desc, None, Some(&mut source))?;
            let texture = source.unwrap();
            let mut views = [None, None];
            for (index, format) in [DXGI_FORMAT_R16_UNORM, DXGI_FORMAT_R16G16_UNORM]
                .into_iter()
                .enumerate()
            {
                let view = D3D11_SHADER_RESOURCE_VIEW_DESC {
                    Format: format,
                    ViewDimension: D3D11_SRV_DIMENSION_TEXTURE2D,
                    Anonymous: D3D11_SHADER_RESOURCE_VIEW_DESC_0 {
                        Texture2D: D3D11_TEX2D_SRV {
                            MostDetailedMip: 0,
                            MipLevels: 1,
                        },
                    },
                };
                device.CreateShaderResourceView(&texture, Some(&view), Some(&mut views[index]))?;
            }
            self.source = Some((texture, views, dimensions));
        }
        let (sampling_texture, views, _) = self.source.as_ref().unwrap();
        // 解码纹理通常只绑定 DECODER，通过 GPU 复制获得两平面可采样纹理。
        context.PSSetShaderResources(0, Some(&[None, None]));
        context.CopySubresourceRegion(sampling_texture, 0, 0, 0, 0, texture, subresource, None);
        let (src, dst) = video_rects(source, size, settings.aspect);
        let parameters = Parameters {
            crop: uv_rect(src, dimensions),
            processing: [
                hdr_output as u32 as f32,
                1. / desc.Width as f32,
                1. / desc.Height as f32,
                settings.sharpening as f32,
            ],
        };
        context.UpdateSubresource(
            &self.constants,
            0,
            None,
            (&parameters as *const Parameters).cast(),
            0,
            0,
        );
        let mut output = None;
        device.CreateRenderTargetView(target, None, Some(&mut output))?;
        context.ClearRenderTargetView(output.as_ref().unwrap(), &[0., 0., 0., 1.]);
        context.OMSetRenderTargets(Some(&[output]), None);
        context.RSSetViewports(Some(&[D3D11_VIEWPORT {
            TopLeftX: dst.left as f32,
            TopLeftY: dst.top as f32,
            Width: (dst.right - dst.left) as f32,
            Height: (dst.bottom - dst.top) as f32,
            MinDepth: 0.,
            MaxDepth: 1.,
        }]));
        context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        context.VSSetShader(&self.vertex, None);
        context.PSSetShader(&self.pixel, None);
        context.VSSetConstantBuffers(0, Some(&[Some(self.constants.clone())]));
        context.PSSetConstantBuffers(0, Some(&[Some(self.constants.clone())]));
        context.PSSetShaderResources(0, Some(views));
        context.PSSetSamplers(0, Some(&[Some(self.sampler.clone())]));
        context.Draw(3, 0);
        context.PSSetShaderResources(0, Some(&[None, None]));
        context.OMSetRenderTargets(None, None);
        Ok(())
    }
}
fn uv_rect(rect: Rect, texture: (u32, u32)) -> [f32; 4] {
    [
        rect.left as f32 / texture.0 as f32,
        rect.top as f32 / texture.1 as f32,
        (rect.right - rect.left) as f32 / texture.0 as f32,
        (rect.bottom - rect.top) as f32 / texture.1 as f32,
    ]
}
unsafe fn compile(entry: PCSTR, target: PCSTR) -> Result<Vec<u8>> {
    let source = include_str!("hdr.hlsl");
    let mut code = None;
    let mut errors = None;
    D3DCompile(
        source.as_ptr().cast(),
        source.len(),
        s!("psrc-hdr"),
        None,
        None,
        entry,
        target,
        D3DCOMPILE_ENABLE_STRICTNESS | D3DCOMPILE_OPTIMIZATION_LEVEL3,
        0,
        &mut code,
        Some(&mut errors),
    )?;
    let code = code.unwrap();
    Ok(
        std::slice::from_raw_parts(code.GetBufferPointer().cast::<u8>(), code.GetBufferSize())
            .to_vec(),
    )
}
