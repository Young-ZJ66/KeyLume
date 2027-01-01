//! Live refraction layer (route A): Windows Graphics Capture of the
//! foreground window feeds a D3D11 pixel shader that bends the real content
//! behind the OSD like a lens. Capturing the window (not the monitor) keeps
//! the OSD itself visible in screenshots/recordings and out of the sample.

use std::cell::RefCell;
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
    D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_BLEND_DESC, D3D11_BUFFER_DESC,
    D3D11_CPU_ACCESS_WRITE, D3D11_CULL_NONE, D3D11_FILL_SOLID, D3D11_FILTER_MIN_MAG_MIP_LINEAR,
    D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_WRITE_DISCARD, D3D11_RASTERIZER_DESC, D3D11_SAMPLER_DESC,
    D3D11_TEXTURE2D_DESC, D3D11_TEXTURE_ADDRESS_CLAMP, D3D11_USAGE_DEFAULT, D3D11_USAGE_DYNAMIC,
    D3D11_VIEWPORT,
};
use windows::Win32::Graphics::DirectComposition::IDCompositionSurface;
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::System::WinRT::Direct3D11::{
    CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess,
};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::Win32::UI::WindowsAndMessaging::{GetWindowRect, IsWindow};

/// Extra backdrop captured around the OSD for the lens and its blur kernel.
///
/// The worst-case sample reaches `refract + ca / 2 + 3 * sigma` outside the
/// card: 10 + 0.4 + 48 = 58.4dp. 64dp leaves room for rounding and for the
/// one-physical-pixel safety inset used by the shader at constrained edges.
pub const CAPTURE_PAD_DP: f32 = 64.0;
/// Width of the curved glass rim that bends the backdrop.
pub const EDGE_BAND_DP: f32 = 16.0;
/// Maximum displacement of the green (reference) channel at the outer rim.
pub const REFRACT_MAX_DP: f32 = 10.0;
/// Total red-to-blue separation at the outer rim.
pub const CHROMATIC_SPREAD_DP: f32 = 0.8;
/// Gaussian sigma of the frost at the maximum blur setting.
pub const BLUR_MAX_SIGMA_DP: f32 = 16.0;
const BLUR_SIGMA_GAMMA: f32 = 0.5;
/// Half-width of the 13-tap separable Gaussian kernel, in destination texels.
const BLUR_KERNEL_RADIUS: f32 = 6.0;
/// A destination texel is kept near two source pixels per sigma so the fixed
/// 13-tap kernel always covers roughly three standard deviations.
const BLUR_TARGET_SIGMA_TEXELS: f32 = 2.0;
/// Kernel reach expressed in sigmas; mirrored by `blur_sigma_px * 3.0` in HLSL.
pub const BLUR_SUPPORT_SIGMAS: f32 = BLUR_KERNEL_RADIUS / BLUR_TARGET_SIGMA_TEXELS;

/// Physical-pixel capture region behind the OSD, including its padding.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CaptureRegion {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

pub fn capture_padding_px(px_scale: f32) -> i32 {
    (CAPTURE_PAD_DP * px_scale.max(0.0)).ceil() as i32
}

/// Maps the user's blur percentage to a Gaussian sigma in physical pixels.
/// The square-root curve lifts low values (including the default 20%) out of
/// the near-sharp range while keeping zero perfectly sharp.
pub fn blur_sigma_px(percent: u32, px_scale: f32) -> f32 {
    if percent == 0 || px_scale <= 0.0 {
        return 0.0;
    }
    let p = percent.min(100) as f32 / 100.0;
    BLUR_MAX_SIGMA_DP * p.powf(BLUR_SIGMA_GAMMA) * px_scale
}

/// Downscale factor for the separable blur targets. Larger frost radii run on
/// smaller textures; the Gaussian sigma is rescaled accordingly by the caller.
pub fn blur_downscale(sigma_px: f32) -> u32 {
    if !sigma_px.is_finite() || sigma_px <= 0.0 {
        return 1;
    }
    (sigma_px / BLUR_TARGET_SIGMA_TEXELS)
        .round()
        .clamp(1.0, 64.0) as u32
}

impl CaptureRegion {
    /// Expands the OSD rectangle by [`CAPTURE_PAD_DP`], clamped to `bounds`
    /// (the monitor for the Magnifier mirror, or the captured window). The OSD
    /// rectangle itself is always preserved even if `bounds` is degenerate.
    pub fn for_target(
        target_x: i32,
        target_y: i32,
        target_width: i32,
        target_height: i32,
        px_scale: f32,
        bounds: RECT,
    ) -> Self {
        let width = target_width.max(1);
        let height = target_height.max(1);
        let right = target_x.saturating_add(width);
        let bottom = target_y.saturating_add(height);
        let pad = capture_padding_px(px_scale);
        let left = target_x.saturating_sub(pad).max(bounds.left).min(target_x);
        let top = target_y.saturating_sub(pad).max(bounds.top).min(target_y);
        let right = right.saturating_add(pad).min(bounds.right).max(right);
        let bottom = bottom.saturating_add(pad).min(bounds.bottom).max(bottom);
        Self {
            x: left,
            y: top,
            width: (right - left).max(1) as u32,
            height: (bottom - top).max(1) as u32,
        }
    }

    /// Offset of the OSD's top-left corner inside the captured texture.
    pub fn content_offset(&self, target_x: i32, target_y: i32) -> (u32, u32) {
        (
            (target_x - self.x).max(0) as u32,
            (target_y - self.y).max(0) as u32,
        )
    }
}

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

const FINAL_PS_HLSL: &str = r#"
Texture2D sourceTex : register(t0);
Texture2D blurTex : register(t1);
SamplerState samp : register(s0);

cbuffer Params : register(b0) {
    float2 size;
    float radius;
    float px_scale;
    float blur_sigma_px;
    float edge_px;
    float refract_px;
    float ca_px;
    float2 src_size;
    float2 src_offset;
};

struct VSOut {
    float4 pos : SV_POSITION;
    float2 uv : TEXCOORD0;
};

float sdRoundBox(float2 p, float2 b, float r) {
    float2 q = abs(p) - b + r;
    return length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - r;
}

float3 linear_to_srgb(float3 c) {
    return lerp(12.92 * c, 1.055 * pow(max(c, 0.0), 1.0 / 2.4) - 0.055, step(0.0031308, c));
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

    // The centre stays optically neutral; bending ramps up smoothly across a
    // fixed-width rim band measured inward from the rounded outer edge.
    float2 uv0 = p / size;
    float edgeT = saturate(-d / max(edge_px, 0.001));
    float innerMask = edgeT * edgeT * (3.0 - 2.0 * edgeT);
    float bendWeight = 1.0 - innerMask;

    // bend is in [-1, 1] per axis at the outer edge. Expressed directly in
    // physical pixels so refraction and dispersion scale predictably with DPI.
    float2 bend = (uv0 - 0.5) * 2.0 * bendWeight;
    float extra = ca_px * 0.5;
    float2 shiftR = bend * max(refract_px + extra, 0.0);
    float2 shiftG = bend * max(refract_px, 0.0);
    float2 shiftB = bend * max(refract_px - extra, 0.0);

    // Samples are taken in the padded capture texture. When monitor/window
    // bounds leave less padding than requested, fade all offsets smoothly so
    // no sample is ever pulled past the texture border into a smear.
    float2 srcPos = src_offset + p;
    float edgeMargin = max(
        min(
            min(srcPos.x, src_size.x - srcPos.x),
            min(srcPos.y, src_size.y - srcPos.y)
        ) - 1.0,
        0.0
    );
    float maxDisp = max(refract_px + extra, 0.0);
    float blurSupport = blur_sigma_px > 0.05 ? blur_sigma_px * 3.0 : 0.0;
    float budget = maxDisp + blurSupport;
    float fit = budget > 0.0001 ? saturate(edgeMargin / budget) : 1.0;
    shiftR *= fit;
    shiftG *= fit;
    shiftB *= fit;

    float2 invSrc = 1.0 / max(src_size, float2(1.0, 1.0));
    float3 rgb;
    if (blur_sigma_px > 0.05) {
        // The half/quarter-resolution intermediate is a linear-light Gaussian.
        float3 linearRgb = float3(
            blurTex.Sample(samp, (srcPos + shiftR) * invSrc).r,
            blurTex.Sample(samp, (srcPos + shiftG) * invSrc).g,
            blurTex.Sample(samp, (srcPos + shiftB) * invSrc).b
        );
        rgb = linear_to_srgb(saturate(linearRgb));
    } else {
        rgb = float3(
            sourceTex.Sample(samp, (srcPos + shiftR) * invSrc).r,
            sourceTex.Sample(samp, (srcPos + shiftG) * invSrc).g,
            sourceTex.Sample(samp, (srcPos + shiftB) * invSrc).b
        );
    }

    // Saturation stays in display space to preserve the original palette.
    float luma = dot(rgb, float3(0.2126, 0.7152, 0.0722));
    rgb = saturate(lerp(float3(luma, luma, luma), rgb, 1.1));
    rgb *= mask;
    return float4(rgb, mask);
}
"#;

const BLUR_PS_HLSL: &str = r#"
Texture2D blurSrc : register(t0);
SamplerState samp : register(s0);

cbuffer BlurParams : register(b1) {
    float2 direction;
    float sigma;
    float linear_input;
};

struct VSOut {
    float4 pos : SV_POSITION;
    float2 uv : TEXCOORD0;
};

float3 srgb_to_linear(float3 c) {
    return lerp(c / 12.92, pow((c + 0.055) / 1.055, 2.4), step(0.04045, c));
}

float4 main(VSOut i) : SV_Target {
    float s = max(sigma, 0.35);
    float invVar = 1.0 / (2.0 * s * s);
    float3 acc = float3(0.0, 0.0, 0.0);
    float weightSum = 0.0;
    [unroll] for (int k = -6; k <= 6; k++) {
        float fk = (float)k;
        float w = exp(-(fk * fk) * invVar);
        float3 c = blurSrc.Sample(samp, i.uv + direction * fk).rgb;
        if (linear_input < 0.5) {
            c = srgb_to_linear(c);
        }
        acc += c * w;
        weightSum += w;
    }
    return float4(acc / weightSum, 1.0);
}
"#;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct ShaderParams {
    size: [f32; 2],
    radius: f32,
    px_scale: f32,
    blur_sigma_px: f32,
    edge_px: f32,
    refract_px: f32,
    ca_px: f32,
    src_size: [f32; 2],
    src_offset: [f32; 2],
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct BlurParams {
    direction: [f32; 2],
    sigma: f32,
    linear_input: f32,
}

struct BlurResources {
    src_w: u32,
    src_h: u32,
    downscale: u32,
    dst_w: u32,
    dst_h: u32,
    _tmp_tex: ID3D11Texture2D,
    tmp_rtv: ID3D11RenderTargetView,
    tmp_srv: ID3D11ShaderResourceView,
    _blur_tex: ID3D11Texture2D,
    blur_rtv: ID3D11RenderTargetView,
    blur_srv: ID3D11ShaderResourceView,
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
    content_offset: [f32; 2],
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
    #[allow(clippy::too_many_arguments)]
    pub fn start(
        device: &ID3D11Device,
        window: HWND,
        target_x: i32,
        target_y: i32,
        width: u32,
        height: u32,
        content_offset_x: f32,
        content_offset_y: f32,
    ) -> Result<Self, String> {
        if window.0.is_null() || unsafe { !IsWindow(Some(window)).as_bool() } {
            return Err("前台窗口无效".to_string());
        }
        if !content_offset_x.is_finite()
            || !content_offset_y.is_finite()
            || content_offset_x < 0.0
            || content_offset_y < 0.0
            || content_offset_x >= width as f32
            || content_offset_y >= height as f32
        {
            return Err("折射内容偏移无效".to_string());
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
                content_offset: [content_offset_x, content_offset_y],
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

    /// Physical dimensions of the padded source texture and the OSD's
    /// top-left offset inside it.
    pub fn source_info(&self) -> ((u32, u32), (f32, f32)) {
        (
            (self.width, self.height),
            (self.content_offset[0], self.content_offset[1]),
        )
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
        // A slow consumer can leave several frames queued in the pool. Drain
        // them all so capture does not stall, but retain only the newest one
        // to copy and render; older frames are closed immediately.
        let mut latest: Option<windows::Graphics::Capture::Direct3D11CaptureFrame> = None;
        loop {
            let frame = match self.frame_pool.TryGetNextFrame() {
                Ok(frame) => frame,
                Err(_) => break,
            };
            if let Some(previous) = latest.replace(frame) {
                let _ = previous.Close();
            }
        }
        let Some(frame) = latest else {
            return Ok(false);
        };
        let result = (|| -> Result<(), String> {
            let surface = frame
                .Surface()
                .map_err(|e| format!("获取捕获帧表面失败: {e}"))?;
            let access: IDirect3DDxgiInterfaceAccess = surface
                .cast()
                .map_err(|e| format!("转换捕获帧接口失败: {e}"))?;
            let desktop_tex: ID3D11Texture2D =
                unsafe { access.GetInterface() }.map_err(|e| format!("获取捕获帧纹理失败: {e}"))?;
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
        Ok(true)
    }
}

/// Compiled refraction shader pipeline.
pub struct RefractionPipeline {
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    blur_ps: ID3D11PixelShader,
    sampler: ID3D11SamplerState,
    cbuffer: ID3D11Buffer,
    blur_cbuffer: ID3D11Buffer,
    blend: ID3D11BlendState,
    raster: ID3D11RasterizerState,
    blur: RefCell<Option<BlurResources>>,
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
            let ps_blob = compile_shader(FINAL_PS_HLSL, "main", "ps_4_0")?;
            let blur_ps_blob = compile_shader(BLUR_PS_HLSL, "main", "ps_4_0")?;
            let mut vs: Option<ID3D11VertexShader> = None;
            device
                .CreateVertexShader(blob_bytes(&vs_blob), None, Some(&mut vs))
                .map_err(|e| format!("创建折射顶点着色器失败: {e}"))?;
            let mut ps: Option<ID3D11PixelShader> = None;
            device
                .CreatePixelShader(blob_bytes(&ps_blob), None, Some(&mut ps))
                .map_err(|e| format!("创建折射像素着色器失败: {e}"))?;
            let mut blur_ps: Option<ID3D11PixelShader> = None;
            device
                .CreatePixelShader(blob_bytes(&blur_ps_blob), None, Some(&mut blur_ps))
                .map_err(|e| format!("创建折射模糊着色器失败: {e}"))?;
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
            let blur_buffer_desc = D3D11_BUFFER_DESC {
                ByteWidth: size_of::<BlurParams>() as u32,
                Usage: D3D11_USAGE_DYNAMIC,
                BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
                MiscFlags: 0,
                StructureByteStride: 0,
            };
            let mut blur_cbuffer: Option<ID3D11Buffer> = None;
            device
                .CreateBuffer(&blur_buffer_desc, None, Some(&mut blur_cbuffer))
                .map_err(|e| format!("创建折射模糊常量缓冲失败: {e}"))?;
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
                blur_ps: blur_ps.ok_or_else(|| "创建折射模糊着色器失败".to_string())?,
                sampler: sampler.ok_or_else(|| "创建折射采样器失败".to_string())?,
                cbuffer: cbuffer.ok_or_else(|| "创建折射常量缓冲失败".to_string())?,
                blur_cbuffer: blur_cbuffer.ok_or_else(|| "创建折射模糊常量缓冲失败".to_string())?,
                blend: blend.ok_or_else(|| "创建折射混合状态失败".to_string())?,
                raster: raster.ok_or_else(|| "创建折射光栅状态失败".to_string())?,
                blur: RefCell::new(None),
            })
        }
    }
}

fn create_blur_target(
    device: &ID3D11Device,
    width: u32,
    height: u32,
) -> Result<
    (
        ID3D11Texture2D,
        ID3D11RenderTargetView,
        ID3D11ShaderResourceView,
    ),
    String,
> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: width.max(1),
        Height: height.max(1),
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_R16G16B16A16_FLOAT,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    unsafe {
        let mut tex: Option<ID3D11Texture2D> = None;
        device
            .CreateTexture2D(&desc, None, Some(&mut tex))
            .map_err(|e| format!("创建折射模糊纹理失败: {e}"))?;
        let tex = tex.ok_or_else(|| "创建折射模糊纹理失败: 空结果".to_string())?;
        let mut rtv: Option<ID3D11RenderTargetView> = None;
        device
            .CreateRenderTargetView(&tex, None, Some(&mut rtv))
            .map_err(|e| format!("创建折射模糊目标视图失败: {e}"))?;
        let rtv = rtv.ok_or_else(|| "创建折射模糊目标视图失败: 空结果".to_string())?;
        let mut srv: Option<ID3D11ShaderResourceView> = None;
        device
            .CreateShaderResourceView(&tex, None, Some(&mut srv))
            .map_err(|e| format!("创建折射模糊源视图失败: {e}"))?;
        let srv = srv.ok_or_else(|| "创建折射模糊源视图失败: 空结果".to_string())?;
        Ok((tex, rtv, srv))
    }
}

impl BlurResources {
    fn new(device: &ID3D11Device, src_w: u32, src_h: u32, downscale: u32) -> Result<Self, String> {
        let downscale = downscale.max(1);
        let dst_w = (src_w / downscale).max(1);
        let dst_h = (src_h / downscale).max(1);
        let (tmp_tex, tmp_rtv, tmp_srv) = create_blur_target(device, dst_w, dst_h)?;
        let (blur_tex, blur_rtv, blur_srv) = create_blur_target(device, dst_w, dst_h)?;
        Ok(Self {
            src_w,
            src_h,
            downscale,
            dst_w,
            dst_h,
            _tmp_tex: tmp_tex,
            tmp_rtv,
            tmp_srv,
            _blur_tex: blur_tex,
            blur_rtv,
            blur_srv,
        })
    }
}

impl RefractionPipeline {
    fn ensure_blur_resources(
        &self,
        device: &ID3D11Device,
        src_w: u32,
        src_h: u32,
        downscale: u32,
    ) -> Result<(), String> {
        let mut guard = self.blur.borrow_mut();
        let needs_rebuild = match &*guard {
            Some(res) => res.src_w != src_w || res.src_h != src_h || res.downscale != downscale,
            None => true,
        };
        if needs_rebuild {
            *guard = Some(BlurResources::new(device, src_w, src_h, downscale)?);
        }
        Ok(())
    }

    unsafe fn draw_blur_pass(
        &self,
        context: &ID3D11DeviceContext,
        source: &ID3D11ShaderResourceView,
        target: &ID3D11RenderTargetView,
        dst_w: u32,
        dst_h: u32,
        params: BlurParams,
    ) -> Result<(), String> {
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        context
            .Map(
                &self.blur_cbuffer,
                0,
                D3D11_MAP_WRITE_DISCARD,
                0,
                Some(&mut mapped),
            )
            .map_err(|e| format!("映射折射模糊常量失败: {e}"))?;
        std::ptr::copy_nonoverlapping(
            &params as *const BlurParams as *const u8,
            mapped.pData as *mut u8,
            size_of::<BlurParams>(),
        );
        context.Unmap(&self.blur_cbuffer, 0);

        let viewport = D3D11_VIEWPORT {
            TopLeftX: 0.0,
            TopLeftY: 0.0,
            Width: dst_w as f32,
            Height: dst_h as f32,
            MinDepth: 0.0,
            MaxDepth: 1.0,
        };
        context.RSSetViewports(Some(&[viewport]));
        context.RSSetState(&self.raster);
        context.OMSetBlendState(&self.blend, None, u32::MAX);
        context.OMSetDepthStencilState(None, 0);
        context.OMSetRenderTargets(
            Some(&[Some(target.clone())]),
            None::<&ID3D11DepthStencilView>,
        );
        context.IASetInputLayout(None);
        context.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        context.VSSetShader(&self.vs, None);
        context.PSSetShader(&self.blur_ps, None);
        context.PSSetShaderResources(0, Some(&[Some(source.clone())]));
        context.PSSetSamplers(0, Some(&[Some(self.sampler.clone())]));
        context.PSSetConstantBuffers(1, Some(&[Some(self.blur_cbuffer.clone())]));
        context.Draw(3, 0);
        Ok(())
    }

    /// Renders the refracted background into a DComp surface region starting
    /// at the atlas `offset` returned by BeginDraw, with physical dimensions.
    /// `src_size`/`src_offset` describe the padded capture texture and where
    /// the OSD card sits inside it.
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
        src_size: (u32, u32),
        src_offset: (f32, f32),
    ) -> Result<(), String> {
        let sigma_src = blur_sigma_px(blur_percent, px_scale);
        let use_blur = sigma_src > 0.05;
        let (src_w, src_h) = (src_size.0.max(1), src_size.1.max(1));
        let downscale = blur_downscale(sigma_src);
        if use_blur {
            self.ensure_blur_resources(device, src_w, src_h, downscale)?;
        }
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

            if use_blur {
                let guard = self.blur.borrow();
                let Some(res) = guard.as_ref() else {
                    return Err("折射模糊资源缺失".to_string());
                };
                let sigma_x = sigma_src * res.dst_w as f32 / res.src_w as f32;
                let sigma_y = sigma_src * res.dst_h as f32 / res.src_h as f32;
                // Horizontal: padded sRGB capture -> linear-light RGBA16F.
                self.draw_blur_pass(
                    context,
                    srv,
                    &res.tmp_rtv,
                    res.dst_w,
                    res.dst_h,
                    BlurParams {
                        direction: [1.0 / res.dst_w as f32, 0.0],
                        sigma: sigma_x,
                        linear_input: 0.0,
                    },
                )?;
                // Vertical: stays linear, writes the final blurred source.
                self.draw_blur_pass(
                    context,
                    &res.tmp_srv,
                    &res.blur_rtv,
                    res.dst_w,
                    res.dst_h,
                    BlurParams {
                        direction: [0.0, 1.0 / res.dst_h as f32],
                        sigma: sigma_y,
                        linear_input: 1.0,
                    },
                )?;
            }

            let params = ShaderParams {
                size: [width as f32, height as f32],
                radius: 30.0 * px_scale,
                px_scale,
                blur_sigma_px: sigma_src,
                edge_px: EDGE_BAND_DP * px_scale,
                refract_px: REFRACT_MAX_DP * px_scale,
                ca_px: CHROMATIC_SPREAD_DP * px_scale,
                src_size: [src_w as f32, src_h as f32],
                src_offset: [src_offset.0, src_offset.1],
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
            if use_blur {
                let guard = self.blur.borrow();
                let Some(res) = guard.as_ref() else {
                    return Err("折射模糊资源缺失".to_string());
                };
                context.PSSetShaderResources(1, Some(&[Some(res.blur_srv.clone())]));
            } else {
                context.PSSetShaderResources(1, Some(&[None]));
            }
            context.PSSetSamplers(0, Some(&[Some(self.sampler.clone())]));
            context.PSSetConstantBuffers(0, Some(&[Some(self.cbuffer.clone())]));
            context.Draw(3, 0);
            context.OMSetRenderTargets(None, None::<&ID3D11DepthStencilView>);
            context.OMSetBlendState(None::<&ID3D11BlendState>, None, 0);
            context.RSSetState(None::<&ID3D11RasterizerState>);
            context.PSSetShaderResources(0, Some(&[None]));
            context.PSSetShaderResources(1, Some(&[None]));
            context.PSSetConstantBuffers(0, Some(&[None]));
            context.PSSetConstantBuffers(1, Some(&[None]));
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

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
        RECT {
            left,
            top,
            right,
            bottom,
        }
    }

    #[test]
    fn padding_covers_worst_case_sample_reach() {
        let worst =
            REFRACT_MAX_DP + CHROMATIC_SPREAD_DP * 0.5 + BLUR_SUPPORT_SIGMAS * BLUR_MAX_SIGMA_DP;
        assert!(CAPTURE_PAD_DP >= worst);
        assert_eq!(capture_padding_px(1.0), 64);
        assert_eq!(capture_padding_px(1.25), 80);
        assert_eq!(capture_padding_px(1.5), 96);
    }

    #[test]
    fn capture_region_expands_and_clamps_to_bounds() {
        let monitor = rect(0, 0, 1920, 1080);
        let centered = CaptureRegion::for_target(870, 470, 180, 140, 1.0, monitor);
        assert_eq!(
            centered,
            CaptureRegion {
                x: 806,
                y: 406,
                width: 308,
                height: 268,
            }
        );
        assert_eq!(centered.content_offset(870, 470), (64, 64));

        let near_left_top = CaptureRegion::for_target(8, 10, 180, 140, 1.0, monitor);
        assert_eq!((near_left_top.x, near_left_top.y), (0, 0));
        assert_eq!(near_left_top.content_offset(8, 10), (8, 10));
        assert_eq!(near_left_top.width, 252);
        assert_eq!(near_left_top.height, 214);

        // OSD stays on-screen (10px from the right/bottom edges); padding is
        // clipped asymmetrically while the whole card remains covered.
        let near_right_bottom = CaptureRegion::for_target(1730, 930, 180, 140, 1.0, monitor);
        assert_eq!(near_right_bottom.x, 1666);
        assert_eq!(near_right_bottom.y, 866);
        assert_eq!(near_right_bottom.content_offset(1730, 930), (64, 64));
        assert_eq!(near_right_bottom.width, 254);
        assert_eq!(near_right_bottom.height, 214);
    }

    #[test]
    fn window_constrained_region_keeps_osd_and_available_padding() {
        let window = rect(800, 500, 1200, 700);
        let region = CaptureRegion::for_target(850, 520, 180, 140, 1.0, window);
        assert_eq!(
            region,
            CaptureRegion {
                x: 800,
                y: 500,
                width: 294,
                height: 200,
            }
        );
        assert_eq!(region.content_offset(850, 520), (50, 20));
    }

    #[test]
    fn blur_curve_and_downscale_are_monotonic_and_bounded() {
        assert_eq!(blur_sigma_px(0, 1.0), 0.0);
        let default = blur_sigma_px(20, 1.0);
        assert!(
            (default - 7.155).abs() < 0.01,
            "default sigma was {default}"
        );
        assert!(blur_sigma_px(100, 1.0) == BLUR_MAX_SIGMA_DP);
        let mut previous = 0.0;
        for percent in [0u32, 1, 10, 20, 50, 75, 100] {
            let sigma = blur_sigma_px(percent, 1.0);
            assert!(sigma >= previous);
            previous = sigma;
        }
        assert_eq!(blur_downscale(0.0), 1);
        assert_eq!(blur_downscale(1.0), 1);
        assert_eq!(blur_downscale(default), 4);
        assert_eq!(blur_downscale(16.0), 8);
        assert_eq!(blur_sigma_px(20, 1.5), default * 1.5);
    }
}
