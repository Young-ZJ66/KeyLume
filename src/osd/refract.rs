//! Live refraction layer (route A): DXGI Desktop Duplication feeds a D3D11
//! pixel shader that bends the real desktop behind the OSD like a lens.

use std::ffi::{c_void, CString};
use std::mem::size_of;
use std::time::Instant;

use windows::core::{Interface, PCSTR};
use windows::Win32::Foundation::{POINT, RECT};
use windows::Win32::Graphics::Direct3D::Fxc::{
    D3DCompile, D3DCOMPILE_ENABLE_STRICTNESS, D3DCOMPILE_OPTIMIZATION_LEVEL3,
};
use windows::Win32::Graphics::Direct3D::ID3DBlob;
use windows::Win32::Graphics::Direct3D11::{
    ID3D11BlendState, ID3D11Buffer, ID3D11DepthStencilView, ID3D11Device, ID3D11DeviceContext,
    ID3D11PixelShader, ID3D11RasterizerState, ID3D11RenderTargetView, ID3D11SamplerState,
    ID3D11ShaderResourceView, ID3D11Texture2D, ID3D11VertexShader, D3D11_BIND_CONSTANT_BUFFER,
    D3D11_BIND_SHADER_RESOURCE, D3D11_BLEND_DESC, D3D11_BUFFER_DESC, D3D11_CPU_ACCESS_WRITE,
    D3D11_CULL_NONE, D3D11_FILL_SOLID, D3D11_FILTER_MIN_MAG_MIP_LINEAR, D3D11_MAPPED_SUBRESOURCE,
    D3D11_MAP_WRITE_DISCARD, D3D11_RASTERIZER_DESC, D3D11_SAMPLER_DESC, D3D11_TEXTURE2D_DESC,
    D3D11_TEXTURE_ADDRESS_CLAMP, D3D11_USAGE_DEFAULT, D3D11_USAGE_DYNAMIC, D3D11_VIEWPORT,
};
use windows::Win32::Graphics::DirectComposition::IDCompositionSurface;
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_MODE_ROTATION_IDENTITY, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    IDXGIDevice, IDXGIOutput1, IDXGIOutputDuplication, IDXGIResource, DXGI_ERROR_ACCESS_LOST,
    DXGI_ERROR_WAIT_TIMEOUT,
};
use windows::Win32::Graphics::Gdi::HMONITOR;

const VS_HLSL: &str = r#"
struct VSOut {
    float4 pos : SV_POSITION;
    float2 uv : TEXCOORD0;
};
VSOut main(uint id : SV_VertexID) {
    float2 p = float2((id << 1) & 2, id & 2);
    VSOut o;
    o.uv = p;
    o.pos = float4(p.x * 2.0 - 1.0, 1.0 - p.y * 2.0, 0.0, 1.0);
    return o;
}
"#;

const PS_HLSL: &str = r#"
Texture2D tex : register(t0);
SamplerState samp : register(s0);

cbuffer Params : register(b0) {
    float2 size;
    float radius;
    float px_scale;
    float blur_px;
    float edge_px;
    float refract_px;
    float ca_px;
};

struct VSOut {
    float4 pos : SV_POSITION;
    float2 uv : TEXCOORD0;
};

float sdRoundBox(float2 p, float2 b, float r) {
    float2 q = abs(p) - b + r;
    return length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - r;
}

float2 roundBoxNormal(float2 p, float2 b, float r) {
    float2 q = abs(p) - b + r;
    float2 n;
    if (q.x > 0.0 && q.y > 0.0) {
        n = normalize(q);
    } else if (q.x > q.y) {
        n = float2(1.0, 0.0);
    } else {
        n = float2(0.0, 1.0);
    }
    return n * sign(p);
}

float4 main(VSOut i) : SV_Target {
    float2 p = i.uv * size;
    float2 center = size * 0.5;
    float2 local = p - center;
    float2 halfBox = center - 0.5;
    float rr = max(radius - 0.5, 0.0);
    float d = sdRoundBox(local, halfBox, rr);
    float mask = saturate(0.5 - d);
    if (mask <= 0.0) {
        return float4(0.0, 0.0, 0.0, 0.0);
    }

    float inset = max(-d, 0.0);
    float2 n = roundBoxNormal(local, halfBox, rr);
    float t = saturate(1.0 - inset / max(edge_px, 1.0));
    float bend = t * t;

    // Gentle overall lens magnification plus edge refraction.
    float2 sp = center + (p - center) / 1.035;
    sp -= n * bend * refract_px;
    float2 uv = sp / size;

    // Chromatic dispersion near the rim.
    float ca = bend * ca_px;
    float2 uvR = (sp + n * ca) / size;
    float2 uvB = (sp - n * ca) / size;

    float3 rgb;
    if (blur_px > 0.05) {
        float3 acc = float3(0.0, 0.0, 0.0);
        const float GA = 2.39996323;
        [unroll] for (int k = 0; k < 12; k++) {
            float kf = (float)k + 0.5;
            float r = sqrt(kf / 12.0) * blur_px;
            float a = kf * GA;
            float2 off = float2(cos(a), sin(a)) * r / size;
            acc.r += tex.Sample(samp, saturate(uvR + off)).r;
            acc.g += tex.Sample(samp, saturate(uv + off)).g;
            acc.b += tex.Sample(samp, saturate(uvB + off)).b;
        }
        rgb = acc / 12.0;
    } else {
        rgb = float3(
            tex.Sample(samp, saturate(uvR)).r,
            tex.Sample(samp, saturate(uv)).g,
            tex.Sample(samp, saturate(uvB)).b
        );
    }

    // Soft internal rim light from the bent edge.
    float rim = pow(saturate(1.0 - inset / max(edge_px * 0.55, 1.0)), 3.0) * 0.08;
    rgb += rim;
    rgb *= mask;
    return float4(rgb, mask);
}
"#;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct ShaderParams {
    size: [f32; 2],
    radius: f32,
    px_scale: f32,
    blur_px: f32,
    edge_px: f32,
    refract_px: f32,
    ca_px: f32,
}

/// One live Desktop Duplication session bound to the OSD monitor.
pub struct RefractionCapture {
    duplication: IDXGIOutputDuplication,
    monitor: HMONITOR,
    target_x: i32,
    target_y: i32,
    width: u32,
    height: u32,
    rel_x: i32,
    rel_y: i32,
    frame_tex: Option<ID3D11Texture2D>,
    frame_srv: Option<ID3D11ShaderResourceView>,
    frame_time: Option<Instant>,
}

impl RefractionCapture {
    pub fn start(
        device: &ID3D11Device,
        monitor: HMONITOR,
        target_x: i32,
        target_y: i32,
        width: u32,
        height: u32,
    ) -> Result<Self, String> {
        unsafe {
            let dxgi_device: IDXGIDevice = device
                .cast()
                .map_err(|e| format!("获取 IDXGIDevice 失败: {e}"))?;
            let adapter = dxgi_device
                .GetAdapter()
                .map_err(|e| format!("获取 DXGI Adapter 失败: {e}"))?;
            let mut index = 0u32;
            loop {
                let output = match adapter.EnumOutputs(index) {
                    Ok(o) => o,
                    Err(_) => return Err("未找到 OSD 所在显示器输出".to_string()),
                };
                index += 1;
                let desc = output
                    .GetDesc()
                    .map_err(|e| format!("读取显示器输出信息失败: {e}"))?;
                if desc.Monitor != monitor {
                    continue;
                }
                if !desc.AttachedToDesktop.as_bool() {
                    return Err("显示器未连接到桌面".to_string());
                }
                if desc.Rotation != DXGI_MODE_ROTATION_IDENTITY {
                    return Err("暂不支持旋转显示器上的实时折射".to_string());
                }
                let desktop: RECT = desc.DesktopCoordinates;
                let rel_x = target_x - desktop.left;
                let rel_y = target_y - desktop.top;
                let desktop_w = desktop.right - desktop.left;
                let desktop_h = desktop.bottom - desktop.top;
                if rel_x < 0
                    || rel_y < 0
                    || rel_x + width as i32 > desktop_w
                    || rel_y + height as i32 > desktop_h
                {
                    return Err("OSD 区域超出显示器范围".to_string());
                }
                let output1: IDXGIOutput1 = output
                    .cast()
                    .map_err(|e| format!("获取 IDXGIOutput1 失败: {e}"))?;
                let duplication = output1
                    .DuplicateOutput(device)
                    .map_err(|e| format!("Desktop Duplication 初始化失败: {e}"))?;
                return Ok(Self {
                    duplication,
                    monitor,
                    target_x,
                    target_y,
                    width,
                    height,
                    rel_x,
                    rel_y,
                    frame_tex: None,
                    frame_srv: None,
                    frame_time: None,
                });
            }
        }
    }

    pub fn matches(&self, monitor: HMONITOR, x: i32, y: i32, width: u32, height: u32) -> bool {
        self.monitor == monitor
            && self.target_x == x
            && self.target_y == y
            && self.width == width
            && self.height == height
    }

    pub fn srv(&self) -> Option<&ID3D11ShaderResourceView> {
        self.frame_srv.as_ref()
    }

    pub fn frame_time(&self) -> Option<Instant> {
        self.frame_time
    }

    /// Polls for a new desktop frame. Returns `Ok(true)` when a fresh frame
    /// was copied into the shader resource texture.
    pub fn poll(
        &mut self,
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
    ) -> Result<bool, String> {
        unsafe {
            let mut info = windows::Win32::Graphics::Dxgi::DXGI_OUTDUPL_FRAME_INFO::default();
            let mut resource: Option<IDXGIResource> = None;
            let acquire = self
                .duplication
                .AcquireNextFrame(0, &mut info, &mut resource);
            match acquire {
                Ok(()) => {}
                Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => return Ok(false),
                Err(e) if e.code() == DXGI_ERROR_ACCESS_LOST => {
                    return Err("DXGI_ERROR_ACCESS_LOST".to_string());
                }
                Err(e) => return Err(format!("AcquireNextFrame 失败: {e}")),
            }
            let result = (|| -> Result<bool, String> {
                let Some(resource) = resource else {
                    return Ok(false);
                };
                let desktop_tex: ID3D11Texture2D = resource
                    .cast()
                    .map_err(|e| format!("桌面帧转换为纹理失败: {e}"))?;
                let mut desc = D3D11_TEXTURE2D_DESC::default();
                desktop_tex.GetDesc(&mut desc);
                if desc.Format != DXGI_FORMAT_B8G8R8A8_UNORM {
                    return Err(format!("不支持的桌面帧格式: {:?}", desc.Format));
                }
                if self.frame_tex.is_none() {
                    let tex_desc = D3D11_TEXTURE2D_DESC {
                        Width: self.width,
                        Height: self.height,
                        MipLevels: 1,
                        ArraySize: 1,
                        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                        SampleDesc: DXGI_SAMPLE_DESC {
                            Count: 1,
                            Quality: 0,
                        },
                        Usage: D3D11_USAGE_DEFAULT,
                        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
                        CPUAccessFlags: 0,
                        MiscFlags: 0,
                    };
                    let mut tex: Option<ID3D11Texture2D> = None;
                    device
                        .CreateTexture2D(&tex_desc, None, Some(&mut tex))
                        .map_err(|e| format!("创建折射源纹理失败: {e}"))?;
                    let tex = tex.ok_or_else(|| "创建折射源纹理失败: 空结果".to_string())?;
                    let mut srv: Option<ID3D11ShaderResourceView> = None;
                    device
                        .CreateShaderResourceView(&tex, None, Some(&mut srv))
                        .map_err(|e| format!("创建折射源视图失败: {e}"))?;
                    self.frame_tex = Some(tex);
                    self.frame_srv = srv;
                }
                let Some(frame_tex) = &self.frame_tex else {
                    return Ok(false);
                };
                let src_box = windows::Win32::Graphics::Direct3D11::D3D11_BOX {
                    left: self.rel_x as u32,
                    top: self.rel_y as u32,
                    right: self.rel_x as u32 + self.width,
                    bottom: self.rel_y as u32 + self.height,
                    front: 0,
                    back: 1,
                };
                context.CopySubresourceRegion(
                    frame_tex,
                    0,
                    0,
                    0,
                    0,
                    &desktop_tex,
                    0,
                    Some(&src_box),
                );
                self.frame_time = Some(Instant::now());
                Ok(true)
            })();
            let _ = self.duplication.ReleaseFrame();
            result
        }
    }
}

/// Compiled refraction shader pipeline.
pub struct RefractionPipeline {
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    sampler: ID3D11SamplerState,
    cbuffer: ID3D11Buffer,
    blend: ID3D11BlendState,
    raster: ID3D11RasterizerState,
}

fn compile_shader(source: &str, entry: &str, target: &str) -> Result<ID3DBlob, String> {
    let mut blob: Option<ID3DBlob> = None;
    let mut errors: Option<ID3DBlob> = None;
    let entry_c = CString::new(entry).map_err(|e| e.to_string())?;
    let target_c = CString::new(target).map_err(|e| e.to_string())?;
    let entry_p = PCSTR(entry_c.as_ptr() as *const u8);
    let target_p = PCSTR(target_c.as_ptr() as *const u8);
    unsafe {
        D3DCompile(
            source.as_ptr() as *const c_void,
            source.len(),
            PCSTR::null(),
            None,
            None,
            entry_p,
            target_p,
            D3DCOMPILE_OPTIMIZATION_LEVEL3 | D3DCOMPILE_ENABLE_STRICTNESS,
            0,
            &mut blob,
            Some(&mut errors),
        )
        .map_err(|e| {
            let detail = errors
                .as_ref()
                .map(|b| {
                    let bytes = std::slice::from_raw_parts(
                        b.GetBufferPointer() as *const u8,
                        b.GetBufferSize(),
                    );
                    String::from_utf8_lossy(bytes).to_string()
                })
                .unwrap_or_default();
            format!("编译折射着色器 {entry} 失败: {e} {detail}")
        })?;
    }
    blob.ok_or_else(|| format!("编译折射着色器 {entry} 失败: 空字节码"))
}

fn blob_bytes(blob: &ID3DBlob) -> &[u8] {
    unsafe {
        std::slice::from_raw_parts(blob.GetBufferPointer() as *const u8, blob.GetBufferSize())
    }
}

impl RefractionPipeline {
    pub fn new(device: &ID3D11Device) -> Result<Self, String> {
        unsafe {
            let vs_blob = compile_shader(VS_HLSL, "main", "vs_4_0")?;
            let ps_blob = compile_shader(PS_HLSL, "main", "ps_4_0")?;
            let mut vs: Option<ID3D11VertexShader> = None;
            device
                .CreateVertexShader(blob_bytes(&vs_blob), None, Some(&mut vs))
                .map_err(|e| format!("创建折射顶点着色器失败: {e}"))?;
            let mut ps: Option<ID3D11PixelShader> = None;
            device
                .CreatePixelShader(blob_bytes(&ps_blob), None, Some(&mut ps))
                .map_err(|e| format!("创建折射像素着色器失败: {e}"))?;
            let sampler_desc = D3D11_SAMPLER_DESC {
                Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR,
                AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
                MipLODBias: 0.0,
                MaxAnisotropy: 1,
                ComparisonFunc: windows::Win32::Graphics::Direct3D11::D3D11_COMPARISON_NEVER,
                BorderColor: [0.0; 4],
                MinLOD: 0.0,
                MaxLOD: f32::MAX,
            };
            let mut sampler: Option<ID3D11SamplerState> = None;
            device
                .CreateSamplerState(&sampler_desc, Some(&mut sampler))
                .map_err(|e| format!("创建折射采样器失败: {e}"))?;
            let buffer_desc = D3D11_BUFFER_DESC {
                ByteWidth: size_of::<ShaderParams>() as u32,
                Usage: D3D11_USAGE_DYNAMIC,
                BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
                MiscFlags: 0,
                StructureByteStride: 0,
            };
            let mut cbuffer: Option<ID3D11Buffer> = None;
            device
                .CreateBuffer(&buffer_desc, None, Some(&mut cbuffer))
                .map_err(|e| format!("创建折射常量缓冲失败: {e}"))?;
            let blend_desc = D3D11_BLEND_DESC::default();
            let mut blend: Option<ID3D11BlendState> = None;
            device
                .CreateBlendState(&blend_desc, Some(&mut blend))
                .map_err(|e| format!("创建折射混合状态失败: {e}"))?;
            let raster_desc = D3D11_RASTERIZER_DESC {
                FillMode: D3D11_FILL_SOLID,
                CullMode: D3D11_CULL_NONE,
                FrontCounterClockwise: windows::core::BOOL::from(false),
                DepthBias: 0,
                DepthBiasClamp: 0.0,
                SlopeScaledDepthBias: 0.0,
                DepthClipEnable: windows::core::BOOL::from(true),
                ScissorEnable: windows::core::BOOL::from(false),
                MultisampleEnable: windows::core::BOOL::from(false),
                AntialiasedLineEnable: windows::core::BOOL::from(false),
            };
            let mut raster: Option<ID3D11RasterizerState> = None;
            device
                .CreateRasterizerState(&raster_desc, Some(&mut raster))
                .map_err(|e| format!("创建折射光栅状态失败: {e}"))?;
            Ok(Self {
                vs: vs.ok_or_else(|| "创建折射顶点着色器失败".to_string())?,
                ps: ps.ok_or_else(|| "创建折射像素着色器失败".to_string())?,
                sampler: sampler.ok_or_else(|| "创建折射采样器失败".to_string())?,
                cbuffer: cbuffer.ok_or_else(|| "创建折射常量缓冲失败".to_string())?,
                blend: blend.ok_or_else(|| "创建折射混合状态失败".to_string())?,
                raster: raster.ok_or_else(|| "创建折射光栅状态失败".to_string())?,
            })
        }
    }

    /// Renders the refracted background into a DComp surface region starting
    /// at the atlas `offset` returned by BeginDraw, with physical dimensions.
    #[allow(clippy::too_many_arguments)]
    pub fn render(
        &self,
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        srv: &ID3D11ShaderResourceView,
        surface: &IDCompositionSurface,
        width: u32,
        height: u32,
        px_scale: f32,
        blur_percent: u32,
    ) -> Result<(), String> {
        unsafe {
            let mut offset = POINT::default();
            let dxgi_surface: windows::Win32::Graphics::Dxgi::IDXGISurface = surface
                .BeginDraw(None, &mut offset)
                .map_err(|e| format!("折射 BeginDraw 失败: {e}"))?;
            let render_tex: ID3D11Texture2D = dxgi_surface
                .cast()
                .map_err(|e| format!("折射目标纹理转换失败: {e}"))?;
            let mut rtv: Option<ID3D11RenderTargetView> = None;
            device
                .CreateRenderTargetView(&render_tex, None, Some(&mut rtv))
                .map_err(|e| format!("创建折射目标视图失败: {e}"))?;
            let rtv = rtv.ok_or_else(|| "创建折射目标视图失败: 空结果".to_string())?;

            let params = ShaderParams {
                size: [width as f32, height as f32],
                radius: 24.0 * px_scale,
                px_scale,
                blur_px: (blur_percent.min(100) as f32 / 100.0) * 18.0 * px_scale,
                edge_px: 24.0 * px_scale,
                refract_px: 10.0 * px_scale,
                ca_px: 2.2 * px_scale,
            };
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            context
                .Map(
                    &self.cbuffer,
                    0,
                    D3D11_MAP_WRITE_DISCARD,
                    0,
                    Some(&mut mapped),
                )
                .map_err(|e| format!("映射折射常量缓冲失败: {e}"))?;
            std::ptr::copy_nonoverlapping(
                &params as *const ShaderParams as *const u8,
                mapped.pData as *mut u8,
                size_of::<ShaderParams>(),
            );
            context.Unmap(&self.cbuffer, 0);

            let viewport = D3D11_VIEWPORT {
                TopLeftX: offset.x as f32,
                TopLeftY: offset.y as f32,
                Width: width as f32,
                Height: height as f32,
                MinDepth: 0.0,
                MaxDepth: 1.0,
            };
            context.RSSetViewports(Some(&[viewport]));
            context.RSSetState(&self.raster);
            context.OMSetBlendState(&self.blend, None, u32::MAX);
            context.OMSetRenderTargets(Some(&[Some(rtv.clone())]), None::<&ID3D11DepthStencilView>);
            context.VSSetShader(&self.vs, None);
            context.PSSetShader(&self.ps, None);
            context.PSSetShaderResources(0, Some(&[Some(srv.clone())]));
            context.PSSetSamplers(0, Some(&[Some(self.sampler.clone())]));
            context.PSSetConstantBuffers(0, Some(&[Some(self.cbuffer.clone())]));
            context.Draw(3, 0);
            context.OMSetRenderTargets(None, None::<&ID3D11DepthStencilView>);
            context.OMSetBlendState(None::<&ID3D11BlendState>, None, 0);
            context.RSSetState(None::<&ID3D11RasterizerState>);
            context.PSSetShaderResources(0, Some(&[None]));
            context.PSSetShader(None::<&ID3D11PixelShader>, None);
            context.VSSetShader(None::<&ID3D11VertexShader>, None);
            context.Flush();
            surface
                .EndDraw()
                .map_err(|e| format!("折射 Surface EndDraw 失败: {e}"))?;
            Ok(())
        }
    }
}
