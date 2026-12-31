//! Live refraction layer (route A): Windows Graphics Capture of the
//! foreground window feeds a D3D11 pixel shader that bends the real content
//! behind the OSD like a lens. Capturing the window (not the monitor) keeps
//! the OSD itself visible in screenshots/recordings and out of the sample.

use std::ffi::{c_void, CString};
use std::mem::size_of;
use std::time::Instant;

use windows::core::{factory, Interface, PCSTR};
use windows::Graphics::Capture::{
    Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession,
};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Direct3D::Fxc::{
    D3DCompile, D3DCOMPILE_ENABLE_STRICTNESS, D3DCOMPILE_OPTIMIZATION_LEVEL3,
};
use windows::Win32::Graphics::Direct3D::{ID3DBlob, D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST};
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
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::System::WinRT::Direct3D11::{
    CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess,
};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::Win32::UI::WindowsAndMessaging::{GetWindowRect, IsWindow};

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

    // Port of the SVG liquid-glass displacement map (220x200 design):
    // R = horizontal gradient, B = vertical gradient, with a blurred inner
    // rounded rect (25,25,170,150,rx27, sigma 12.5) painted neutral grey so
    // the centre is undistorted and the rim bends the backdrop.
    float2 uv0 = p / size;
    float2 innerHalf = size * float2(85.0 / 220.0, 75.0 / 200.0);
    float innerR = size.x * (27.0 / 220.0);
    float innerD = sdRoundBox(local, innerHalf, innerR);
    float sigma = size.x * (12.5 / 220.0);
    float innerMask = saturate(0.5 - 0.5 * tanh(innerD / max(sigma * 0.9, 0.001)));
    float mapR = lerp(uv0.x, 0.5, innerMask);
    float mapB = lerp(uv0.y, 0.5, innerMask);
    float2 shift = float2(mapR - 0.5, mapB - 0.5);

    // Three displacement passes: R scale 34, G scale 30, B scale 26.
    float2 uvR = uv0 + float2(34.0 / 220.0 * shift.x, 34.0 / 200.0 * shift.y);
    float2 uvG = uv0 + float2(30.0 / 220.0 * shift.x, 30.0 / 200.0 * shift.y);
    float2 uvB = uv0 + float2(26.0 / 220.0 * shift.x, 26.0 / 200.0 * shift.y);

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
            acc.g += tex.Sample(samp, saturate(uvG + off)).g;
            acc.b += tex.Sample(samp, saturate(uvB + off)).b;
        }
        rgb = acc / 12.0;
    } else {
        rgb = float3(
            tex.Sample(samp, saturate(uvR)).r,
            tex.Sample(samp, saturate(uvG)).g,
            tex.Sample(samp, saturate(uvB)).b
        );
    }

    // SVG feColorMatrix type="saturate" values="1.1".
    float luma = dot(rgb, float3(0.2126, 0.7152, 0.0722));
    rgb = saturate(lerp(float3(luma, luma, luma), rgb, 1.1));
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

/// One live Windows Graphics Capture session bound to the foreground window
/// behind the OSD.
pub struct RefractionCapture {
    window: HWND,
    _item: GraphicsCaptureItem,
    frame_pool: Direct3D11CaptureFramePool,
    _session: GraphicsCaptureSession,
    target_x: i32,
    target_y: i32,
    width: u32,
    height: u32,
    rel_x: i32,
    rel_y: i32,
    win_w: u32,
    win_h: u32,
    frame_tex: Option<ID3D11Texture2D>,
    frame_srv: Option<ID3D11ShaderResourceView>,
    frame_time: Option<Instant>,
}

pub fn visible_window_rect(hwnd: HWND) -> RECT {
    let mut rect = RECT::default();
    unsafe {
        let hr = DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            &mut rect as *mut RECT as *mut c_void,
            size_of::<RECT>() as u32,
        );
        if hr.is_err() || rect.right <= rect.left || rect.bottom <= rect.top {
            let _ = GetWindowRect(hwnd, &mut rect);
        }
    }
    rect
}

impl RefractionCapture {
    pub fn start(
        device: &ID3D11Device,
        window: HWND,
        target_x: i32,
        target_y: i32,
        width: u32,
        height: u32,
    ) -> Result<Self, String> {
        if window.0.is_null() || unsafe { !IsWindow(Some(window)).as_bool() } {
            return Err("前台窗口无效".to_string());
        }
        let rect = visible_window_rect(window);
        let win_w = (rect.right - rect.left).max(1) as u32;
        let win_h = (rect.bottom - rect.top).max(1) as u32;
        let rel_x = target_x - rect.left;
        let rel_y = target_y - rect.top;
        if rel_x < 0
            || rel_y < 0
            || rel_x + width as i32 > win_w as i32
            || rel_y + height as i32 > win_h as i32
        {
            return Err("OSD 区域不在前台窗口内".to_string());
        }
        unsafe {
            let interop: IGraphicsCaptureItemInterop =
                factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()
                    .map_err(|e| format!("获取 WGC 工厂失败: {e}"))?;
            let item: GraphicsCaptureItem = interop
                .CreateForWindow(window)
                .map_err(|e| format!("创建窗口捕获项失败: {e}"))?;
            let size = item
                .Size()
                .map_err(|e| format!("读取窗口捕获尺寸失败: {e}"))?;
            let dxgi_device: IDXGIDevice = device
                .cast()
                .map_err(|e| format!("获取 IDXGIDevice 失败: {e}"))?;
            let inspectable = CreateDirect3D11DeviceFromDXGIDevice(&dxgi_device)
                .map_err(|e| format!("创建 WinRT D3D11 设备失败: {e}"))?;
            let winrt_device: IDirect3DDevice = inspectable
                .cast()
                .map_err(|e| format!("转换 WinRT D3D11 设备失败: {e}"))?;
            let frame_pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
                &winrt_device,
                DirectXPixelFormat::B8G8R8A8UIntNormalized,
                2,
                size,
            )
            .map_err(|e| format!("创建捕获帧池失败: {e}"))?;
            let session = frame_pool
                .CreateCaptureSession(&item)
                .map_err(|e| format!("创建捕获会话失败: {e}"))?;
            let _ = session.SetIsCursorCaptureEnabled(false);
            let _ = session.SetIsBorderRequired(false);
            session
                .StartCapture()
                .map_err(|e| format!("启动窗口捕获失败: {e}"))?;
            Ok(Self {
                window,
                _item: item,
                frame_pool,
                _session: session,
                target_x,
                target_y,
                width,
                height,
                rel_x,
                rel_y,
                win_w,
                win_h,
                frame_tex: None,
                frame_srv: None,
                frame_time: None,
            })
        }
    }

    pub fn window(&self) -> HWND {
        self.window
    }

    pub fn matches(&self, window: HWND, x: i32, y: i32, width: u32, height: u32) -> bool {
        self.window == window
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

    /// Polls the frame pool. Returns `Ok(true)` when a fresh frame was copied
    /// into the shader resource texture.
    pub fn poll(
        &mut self,
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
    ) -> Result<bool, String> {
        unsafe {
            if !IsWindow(Some(self.window)).as_bool() {
                return Err("前台窗口已关闭".to_string());
            }
        }
        let mut got_frame = false;
        loop {
            let frame = match self.frame_pool.TryGetNextFrame() {
                Ok(frame) => frame,
                Err(_) => break,
            };
            let result = (|| -> Result<(), String> {
                let surface = frame
                    .Surface()
                    .map_err(|e| format!("获取捕获帧表面失败: {e}"))?;
                let access: IDirect3DDxgiInterfaceAccess = surface
                    .cast()
                    .map_err(|e| format!("转换捕获帧接口失败: {e}"))?;
                let desktop_tex: ID3D11Texture2D = unsafe { access.GetInterface() }
                    .map_err(|e| format!("获取捕获帧纹理失败: {e}"))?;
                let mut desc = D3D11_TEXTURE2D_DESC::default();
                unsafe { desktop_tex.GetDesc(&mut desc) };
                if desc.Format != DXGI_FORMAT_B8G8R8A8_UNORM {
                    return Err(format!("不支持的捕获帧格式: {:?}", desc.Format));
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
                    unsafe {
                        device
                            .CreateTexture2D(&tex_desc, None, Some(&mut tex))
                            .map_err(|e| format!("创建折射源纹理失败: {e}"))?;
                    }
                    let tex = tex.ok_or_else(|| "创建折射源纹理失败: 空结果".to_string())?;
                    let mut srv: Option<ID3D11ShaderResourceView> = None;
                    unsafe {
                        device
                            .CreateShaderResourceView(&tex, None, Some(&mut srv))
                            .map_err(|e| format!("创建折射源视图失败: {e}"))?;
                    }
                    self.frame_tex = Some(tex);
                    self.frame_srv = srv;
                }
                let Some(frame_tex) = &self.frame_tex else {
                    return Ok(());
                };
                // The captured texture may differ from the visible window
                // bounds by a couple of DPI/border pixels; map proportionally.
                let sx = desc.Width as f32 / self.win_w as f32;
                let sy = desc.Height as f32 / self.win_h as f32;
                let left = ((self.rel_x as f32) * sx).round().max(0.0) as u32;
                let top = ((self.rel_y as f32) * sy).round().max(0.0) as u32;
                let right = (((self.rel_x + self.width as i32) as f32) * sx)
                    .round()
                    .min(desc.Width as f32) as u32;
                let bottom = (((self.rel_y + self.height as i32) as f32) * sy)
                    .round()
                    .min(desc.Height as f32) as u32;
                if right <= left || bottom <= top {
                    return Err("捕获区域映射无效".to_string());
                }
                let src_box = windows::Win32::Graphics::Direct3D11::D3D11_BOX {
                    left,
                    top,
                    right,
                    bottom,
                    front: 0,
                    back: 1,
                };
                unsafe {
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
                }
                self.frame_time = Some(Instant::now());
                Ok(())
            })();
            let _ = frame.Close();
            result?;
            got_frame = true;
        }
        Ok(got_frame)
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
            let mut blend_desc = D3D11_BLEND_DESC::default();
            blend_desc.RenderTarget[0].RenderTargetWriteMask = 0x0f;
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
                radius: 30.0 * px_scale,
                px_scale,
                blur_px: (blur_percent.min(100) as f32 / 100.0) * 14.0 * px_scale,
                edge_px: 24.0 * px_scale,
                refract_px: 7.0 * px_scale,
                ca_px: 1.5 * px_scale,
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
            context.OMSetDepthStencilState(None, 0);
            context.OMSetRenderTargets(Some(&[Some(rtv.clone())]), None::<&ID3D11DepthStencilView>);
            // The immediate context is also used by Direct2D for the card
            // surfaces. Never assume the IA topology left behind by another
            // driver/D2D backend: Intel drivers can leave it undefined, which
            // makes Draw(3, 0) silently render nothing.
            context.IASetInputLayout(None);
            context.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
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
