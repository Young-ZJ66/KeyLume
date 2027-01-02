//! Live refraction layer (route A): Windows Graphics Capture of the
//! foreground window feeds a D3D11 pixel shader that bends the real content
//! behind the OSD like a lens. Capturing the window (not the monitor) keeps
//! the OSD itself visible in screenshots/recordings and out of the sample.

use std::cell::RefCell;
use std::ffi::{c_void, CString};
use std::mem::size_of;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use windows::core::{factory, IInspectable, Interface, PCSTR, PCWSTR};
use windows::Foundation::TypedEventHandler;
use windows::Graphics::Capture::{
    Direct3D11CaptureFrame, Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession,
};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, POINT, RECT};
use windows::Win32::Graphics::Direct3D::Fxc::{
    D3DCompile, D3DCOMPILE_ENABLE_STRICTNESS, D3DCOMPILE_OPTIMIZATION_LEVEL3,
};
use windows::Win32::Graphics::Direct3D::{ID3DBlob, D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST};
use windows::Win32::Graphics::Direct3D11::{
    ID3D11BlendState, ID3D11Buffer, ID3D11DepthStencilView, ID3D11Device, ID3D11DeviceContext,
    ID3D11PixelShader, ID3D11RasterizerState, ID3D11RenderTargetView, ID3D11SamplerState,
    ID3D11ShaderResourceView, ID3D11Texture2D, ID3D11VertexShader, D3D11_BIND_CONSTANT_BUFFER,
    D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_BLEND_DESC, D3D11_BOX,
    D3D11_BUFFER_DESC, D3D11_CPU_ACCESS_READ, D3D11_CPU_ACCESS_WRITE, D3D11_CULL_NONE,
    D3D11_FILL_SOLID, D3D11_FILTER_MIN_MAG_MIP_LINEAR, D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_READ,
    D3D11_MAP_WRITE_DISCARD, D3D11_RASTERIZER_DESC, D3D11_SAMPLER_DESC, D3D11_TEXTURE2D_DESC,
    D3D11_TEXTURE_ADDRESS_CLAMP, D3D11_USAGE_DEFAULT, D3D11_USAGE_DYNAMIC, D3D11_USAGE_STAGING,
    D3D11_VIEWPORT,
};
use windows::Win32::Graphics::DirectComposition::IDCompositionSurface;
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_MODE_ROTATION_IDENTITY,
    DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    IDXGIAdapter, IDXGIDevice, IDXGIOutput, IDXGIOutput1, IDXGIOutputDuplication, IDXGIResource,
    DXGI_ERROR_ACCESS_LOST, DXGI_ERROR_WAIT_TIMEOUT, DXGI_OUTDUPL_FRAME_INFO, DXGI_OUTPUT_DESC,
};
use windows::Win32::Graphics::Gdi::HMONITOR;
use windows::Win32::System::Threading::{CreateEventW, SetEvent};
use windows::Win32::System::WinRT::Direct3D11::{
    CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess,
};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::Win32::UI::WindowsAndMessaging::{GetWindowRect, IsWindow};

/// Extra backdrop captured around the OSD for the lens and its blur kernel.
///
/// The worst-case sample reaches `refract + dispersion + 3 * sigma` outside
/// the card: 10 + 0.84 + 48 = 58.84dp (dispersion peaks at the curved rim).
/// 64dp leaves room for rounding and for the one-physical-pixel safety inset
/// used by the shader at constrained edges.
pub const CAPTURE_PAD_DP: f32 = 64.0;
/// Width of the curved glass rim that bends the backdrop.
pub const EDGE_BAND_DP: f32 = 16.0;
/// Maximum displacement of the green (reference) channel at the outer rim.
pub const REFRACT_MAX_DP: f32 = 10.0;
/// Total red-to-blue separation at the outer rim.
pub const CHROMATIC_SPREAD_DP: f32 = 0.8;
/// Dispersion additional gain at the curved rim (mirrored in `FINAL_PS_HLSL`).
pub const DISPERSION_RIM_GAIN: f32 = 1.10;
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

/// Linear-light tint used to lift busy or dark backdrops behind dark ink.
/// The sRGB equivalent is approximately `rgb(247, 249, 252)`.
pub const LIGHT_ADAPT_TINT: [f32; 3] = [0.930, 0.947, 0.973];
/// Linear-light tint used to quiet busy or bright backdrops behind light ink.
/// The sRGB equivalent is approximately `rgb(18, 26, 40)`.
pub const DARK_ADAPT_TINT: [f32; 3] = [0.006, 0.010, 0.021];
/// The whole-card veil is only a fallback now: adaptive ink polarity plus
/// per-text halos carry most of the contrast work, so the veil is capped
/// at roughly half its old strength to keep the lens clear and vivid.
pub const LIGHT_ADAPT_MAX_ALPHA: f32 = 0.40;
pub const DARK_ADAPT_MAX_ALPHA: f32 = 0.48;
/// Rounded corners act as small curved lenses. They receive up to this much
/// extra displacement while straight sides keep the base refraction reach.
pub const REFRACT_CORNER_BOOST: f32 = 0.28;
/// Default screen-space direction pointing toward the key light (upper-left).
pub const DEFAULT_LIGHT_DIR: [f32; 2] = [-0.48, -0.88];

/// Normalized card-space boxes (left, top, right, bottom in 0..1) of the three
/// legibility regions. Both the pixel shader and the CPU ink sampler use these
/// boxes, so the statistics and the rendered text always line up.
pub const REGION_GLYPH: [f32; 4] = [0.30, 0.18, 0.70, 0.64];
pub const REGION_FOOTER: [f32; 4] = [0.16, 0.671, 0.844, 0.829];
pub const REGION_DOT: [f32; 4] = [0.8778, 0.10, 0.9222, 0.1572];
pub const GLYPH_GRID: (u32, u32) = (11, 9);
pub const FOOTER_GRID: (u32, u32) = (9, 3);
pub const DOT_GRID: (u32, u32) = (3, 3);
/// Each grid sample averages a 2x2 physical-pixel tap instead of one texel so
/// sub-pixel icons and edges do not alias the luminance statistics.
pub const LUMA_TAP: u32 = 2;
const fn max_grid_dim(a: u32, b: u32) -> u32 {
    if a > b {
        a
    } else {
        b
    }
}
/// Width of the staging readback texture: widest region grid times the tap.
pub const LUMA_STAGING_W: u32 =
    max_grid_dim(max_grid_dim(GLYPH_GRID.0, FOOTER_GRID.0), DOT_GRID.0) * LUMA_TAP;
/// Height of the staging readback texture: all region rows stacked, times tap.
pub const LUMA_STAGING_H: u32 = (GLYPH_GRID.1 + FOOTER_GRID.1 + DOT_GRID.1) * LUMA_TAP;
/// WCAG 2.x contrast ratios: large glyph 3:1, small meta row 4.5:1, and the
/// non-text status indicator 3:1.
pub const GLYPH_CONTRAST: f32 = 3.0;
pub const FOOTER_CONTRAST: f32 = 4.5;
pub const DOT_CONTRAST: f32 = 3.0;

fn srgb_channel_to_linear(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn linear_channel_to_srgb(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.0031308 {
        12.92 * c
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

fn linear_luma(rgb: [f32; 3]) -> f32 {
    0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2]
}

/// Contrast ratio of straight-alpha sRGB ink composited over a neutral gray
/// backdrop of the given linear luminance. Direct2D blends brush alpha in the
/// display-encoded space, so the composite is formed before linearizing.
fn ink_contrast_over_luma(ink: [f32; 4], bg_luma: f32) -> f32 {
    let bg_srgb = linear_channel_to_srgb(bg_luma);
    let alpha = ink[3].clamp(0.0, 1.0);
    let composite = |c: f32| (c.clamp(0.0, 1.0) * alpha + bg_srgb * (1.0 - alpha)).clamp(0.0, 1.0);
    let ink_luma = linear_luma([
        srgb_channel_to_linear(composite(ink[0])),
        srgb_channel_to_linear(composite(ink[1])),
        srgb_channel_to_linear(composite(ink[2])),
    ]);
    let (hi, lo) = if bg_luma >= ink_luma {
        (bg_luma, ink_luma)
    } else {
        (ink_luma, bg_luma)
    };
    (hi + 0.05) / (lo + 0.05)
}

/// Solves for the least favourable backdrop luminance that still meets `ratio`
/// with the given ink. Dark ink needs a backdrop at least as bright as the
/// returned luminance; light ink needs one no brighter than it.
pub fn wcag_background_limit(ink: [f32; 4], ratio: f32, dark_ink: bool) -> f32 {
    let (mut lo, mut hi) = (0.0_f32, 1.0_f32);
    if dark_ink {
        for _ in 0..30 {
            let mid = (lo + hi) * 0.5;
            if ink_contrast_over_luma(ink, mid) >= ratio {
                hi = mid;
            } else {
                lo = mid;
            }
        }
        hi
    } else {
        for _ in 0..30 {
            let mid = (lo + hi) * 0.5;
            if ink_contrast_over_luma(ink, mid) >= ratio {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        lo
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RegionLimits {
    pub glyph: f32,
    pub footer: f32,
    pub dot: f32,
}

fn color_components(c: windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F) -> [f32; 4] {
    [c.r, c.g, c.b, c.a]
}

/// WCAG limits for the real OSD palette, derived directly from the same text
/// and dot colors that Direct2D paints on top of the refraction layer.
pub fn wcag_region_limits(light_theme: bool, on: bool) -> RegionLimits {
    let lettering = crate::osd::paint::text_colors(light_theme, on);
    let dot = crate::osd::paint::dot_palette(light_theme, on).core;
    let dark_ink = light_theme;
    let limit = |c: windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F, ratio: f32| {
        wcag_background_limit(color_components(c), ratio, dark_ink)
    };
    let glyph = limit(lettering.glyph, GLYPH_CONTRAST);
    let title = limit(lettering.title, FOOTER_CONTRAST);
    let state = limit(lettering.state, FOOTER_CONTRAST);
    let footer = if dark_ink {
        title.max(state)
    } else {
        title.min(state)
    };
    let dot = limit(dot, DOT_CONTRAST);
    RegionLimits { glyph, footer, dot }
}

/// Linear-light luminance summary sampled in one legibility region.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RegionLuma {
    pub min: f32,
    pub max: f32,
    /// Lower median of the sampled grid: the region counts as bright only
    /// when more than half of its samples are bright, so a minority occluder
    /// cannot flip the ink polarity while a genuinely split backdrop still
    /// stays on light ink.
    pub median: f32,
    /// Lower/upper quartile of the sampled grid: the contrast fallback
    /// compares the two ink candidates over the worst quarter of samples.
    pub q25: f32,
    pub q75: f32,
}

impl RegionLuma {
    fn sanitized(self) -> Self {
        let min = if self.min.is_finite() {
            self.min.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let max = if self.max.is_finite() {
            self.max.clamp(0.0, 1.0)
        } else {
            1.0
        };
        let median = if self.median.is_finite() {
            self.median.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let q25 = if self.q25.is_finite() {
            self.q25.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let q75 = if self.q75.is_finite() {
            self.q75.clamp(0.0, 1.0)
        } else {
            1.0
        };
        if min <= max {
            Self {
                min,
                max,
                median,
                q25,
                q75,
            }
        } else {
            Self {
                min: max,
                max: min,
                median,
                q25,
                q75,
            }
        }
    }
}

/// Linear-light luminance summary of the glyph, footer and status-dot regions.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BackdropLuma {
    pub glyph: RegionLuma,
    pub footer: RegionLuma,
    pub dot: RegionLuma,
}

impl BackdropLuma {
    /// Backdrop whose samples span `min..max` with no known distribution.
    /// The lower median stays at `min`, so an ambiguous half-dark range never
    /// selects dark ink.
    pub fn from_range(min: f32, max: f32) -> Self {
        let range = RegionLuma {
            min,
            max,
            median: min,
            q25: min,
            q75: max,
        };
        Self {
            glyph: range,
            footer: range,
            dot: range,
        }
    }

    pub fn uniform(luma: f32) -> Self {
        Self::from_range(luma, luma)
    }

    pub fn mean(&self) -> f32 {
        let glyph = self.glyph.sanitized();
        let footer = self.footer.sanitized();
        let dot = self.dot.sanitized();
        ((glyph.min + glyph.max) + (footer.min + footer.max) + (dot.min + dot.max)) / 6.0
    }

    pub fn spread(&self) -> f32 {
        let min = self
            .glyph
            .sanitized()
            .min
            .min(self.footer.sanitized().min)
            .min(self.dot.sanitized().min);
        let max = self
            .glyph
            .sanitized()
            .max
            .max(self.footer.sanitized().max)
            .max(self.dot.sanitized().max);
        (max - min).max(0.0)
    }
}

/// CPU mirror of the shader's adaptive-veil decision: the smallest uniform
/// veil that satisfies the WCAG limit of the worst sample in each region.
pub fn adaptive_scrim_alpha(light_theme: bool, on: bool, backdrop: &BackdropLuma) -> f32 {
    let limits = wcag_region_limits(light_theme, on);
    let tint = if light_theme {
        LIGHT_ADAPT_TINT
    } else {
        DARK_ADAPT_TINT
    };
    let tint_luma = linear_luma(tint);
    let max_alpha = if light_theme {
        LIGHT_ADAPT_MAX_ALPHA
    } else {
        DARK_ADAPT_MAX_ALPHA
    };
    let region_alpha = |range: RegionLuma, limit: f32| -> f32 {
        let range = range.sanitized();
        if light_theme {
            let worst = range.min;
            if worst >= limit {
                0.0
            } else {
                ((limit - worst) / (tint_luma - worst).max(0.001)).clamp(0.0, 1.0)
            }
        } else {
            let worst = range.max;
            if worst <= limit {
                0.0
            } else {
                ((worst - limit) / (worst - tint_luma).max(0.001)).clamp(0.0, 1.0)
            }
        }
    };
    let alpha = region_alpha(backdrop.glyph, limits.glyph)
        .max(region_alpha(backdrop.footer, limits.footer))
        .max(region_alpha(backdrop.dot, limits.dot));
    alpha.min(max_alpha)
}

/// Relative contrast margin that keeps the polarity stable instead of
/// oscillating when the two ink candidates are nearly tied on a mixed scene.
pub const INK_CONTRAST_HYSTERESIS: f32 = 0.08;

/// Returns the veil alpha required by dark ink (light theme) and light ink
/// (dark theme) for the same backdrop and displayed state.
pub fn ink_veil_costs(backdrop: &BackdropLuma, on: bool) -> (f32, f32) {
    (
        adaptive_scrim_alpha(true, on, backdrop),
        adaptive_scrim_alpha(false, on, backdrop),
    )
}

/// Chooses the ink bank without history. The backdrop decides: dark ink only
/// on clearly light scenes; everything else uses light ink. `_theme_light`
/// and `_on` remain in the signature for callers, but theme is only the
/// pre-sampling default and never overrides the measured scene.
pub fn choose_dark_ink(backdrop: &BackdropLuma, _theme_light: bool, _on: bool) -> bool {
    choose_dark_ink_tracked(backdrop, _theme_light, _on, None)
}

fn contrast_score(ink: [f32; 4], bg_luma: f32, required: f32) -> f32 {
    ink_contrast_over_luma(ink, bg_luma) / required
}

fn candidate_scores(backdrop: &BackdropLuma, on: bool) -> (f32, f32) {
    let glyph = backdrop.glyph.sanitized();
    // The large glyph region decides the polarity: transient topmost windows
    // (taskbar previews, notifications) cover the footer and status dot first
    // and must not veto ink that is clearly safer for the main lettering.
    let score = |light_theme: bool, bg_glyph: f32| -> f32 {
        let lettering = crate::osd::paint::text_colors(light_theme, on);
        contrast_score(color_components(lettering.glyph), bg_glyph, GLYPH_CONTRAST)
    };
    // Dark ink is limited by the darkest quarter of the backdrop; light ink
    // is limited by the brightest quarter.
    let dark = score(true, glyph.q25);
    let light = score(false, glyph.q75);
    (dark, light)
}

/// Hysteresis-aware ink choice used by the renderer. Both candidate palettes
/// are scored by their WCAG contrast over the worst quarter of the sampled
/// backdrop in the glyph, footer and status-dot regions; the safer candidate
/// wins. `previous` adds a relative hysteresis margin so a mixed backdrop
/// hovering near the tie point does not flicker between ink polarities.
pub fn choose_dark_ink_tracked(
    backdrop: &BackdropLuma,
    _theme_light: bool,
    on: bool,
    previous: Option<bool>,
) -> bool {
    let (dark, light) = candidate_scores(backdrop, on);
    let margin = match previous {
        Some(true) => 1.0 - INK_CONTRAST_HYSTERESIS,
        Some(false) => 1.0 + INK_CONTRAST_HYSTERESIS,
        None => 1.0 + INK_CONTRAST_HYSTERESIS,
    };
    dark >= light * margin
}

/// Summarises linear luminances sampled on one region grid. The lower median
/// requires a strict majority of bright samples to call the region bright.
fn summarize_region(mut samples: Vec<f32>) -> RegionLuma {
    let min = samples.iter().copied().fold(1.0_f32, f32::min);
    let max = samples.iter().copied().fold(0.0_f32, f32::max);
    samples.sort_by(|a, b| a.total_cmp(b));
    let len = samples.len();
    let median = samples
        .get(len.saturating_sub(1) / 2)
        .copied()
        .unwrap_or(0.0);
    let q25 = samples
        .get((len.saturating_sub(1)) / 4)
        .copied()
        .unwrap_or(0.0);
    let q75 = samples
        .get(len.saturating_sub(1) - (len.saturating_sub(1)) / 4)
        .copied()
        .unwrap_or(0.0);
    RegionLuma {
        min,
        max,
        median,
        q25,
        q75,
    }
    .sanitized()
}

/// Linear-light RGB to display sRGB for CPU previews of the shader scrim.
pub fn linear_rgb_to_srgb(rgb: [f32; 3]) -> [f32; 3] {
    rgb.map(|c| {
        let c = c.clamp(0.0, 1.0);
        if c <= 0.0031308 {
            12.92 * c
        } else {
            1.055 * c.powf(1.0 / 2.4) - 0.055
        }
    })
}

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

/// Frame-texel rectangle covered by the blur pipeline: the OSD card plus the
/// same padding the old cropped capture used, clamped to the live frame.
fn blur_crop_rect(
    width: u32,
    height: u32,
    px_scale: f32,
    src_size: (u32, u32),
    src_offset: (f32, f32),
    src_scale: (f32, f32),
) -> ([f32; 2], u32, u32) {
    let frame_w = src_size.0.max(1) as f32;
    let frame_h = src_size.1.max(1) as f32;
    let scale_x = src_scale.0.max(0.01);
    let scale_y = src_scale.1.max(0.01);
    let pad = capture_padding_px(px_scale) as f32;
    let card_x = src_offset.0.max(0.0);
    let card_y = src_offset.1.max(0.0);
    let card_w = width.max(1) as f32 * scale_x;
    let card_h = height.max(1) as f32 * scale_y;
    let left = (card_x - pad * scale_x).floor().clamp(0.0, frame_w - 1.0);
    let top = (card_y - pad * scale_y).floor().clamp(0.0, frame_h - 1.0);
    let right = (card_x + card_w + pad * scale_x)
        .ceil()
        .clamp(left + 1.0, frame_w);
    let bottom = (card_y + card_h + pad * scale_y)
        .ceil()
        .clamp(top + 1.0, frame_h);
    let crop_w = (right - left).round().max(1.0) as u32;
    let crop_h = (bottom - top).round().max(1.0) as u32;
    ([left, top], crop_w, crop_h)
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
    // Frame texels per output pixel (handles the one-pixel DWM rounding).
    float2 src_scale;
    // Frame-texel rectangle covered by the blur texture (crop around the OSD).
    float2 blur_origin;
    float2 blur_size;
    float2 pad0;
    // rgb = linear-light scrim tint, a = maximum veil alpha.
    float4 adapt_tint;
    // x/glyph, y/footer, z/dot least-favourable backdrop luminance, w corner boost.
    float4 adapt_limits;
    // x = adaptive mode (0 off, 1 dark ink, 2 light ink).
    float4 adapt_params;
    // x = sweep position (-1..1), y = sweep strength (0..1),
    // zw = light direction pointing toward the key light (screen space).
    float4 spec;
    // x = state-change pulse squeeze (signed spring dip), y = pointer speed
    // energy driving the specular highlight, zw reserved.
    float4 motion;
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

float3 srgb_to_linear(float3 c) {
    return lerp(c / 12.92, pow((c + 0.055) / 1.055, 2.4), step(0.04045, c));
}

// Legibility regions in normalized card space (left, top, right, bottom).
// They mirror REGION_* / *_GRID in Rust and the CPU ink sampler.
static const float4 REGION_GLYPH = float4(0.30, 0.18, 0.70, 0.64);
static const float4 REGION_FOOTER = float4(0.16, 0.671, 0.844, 0.829);
static const float4 REGION_DOT = float4(0.8778, 0.10, 0.9222, 0.1572);

float sampleBackdropLuma(float2 cardPos, float2 invSrc, bool useBlur) {
    float2 framePos = src_offset + cardPos * src_scale;
    if (useBlur) {
        float2 blurUv = (framePos - blur_origin) / max(blur_size, float2(1.0, 1.0));
        return dot(blurTex.Sample(samp, blurUv).rgb, float3(0.2126, 0.7152, 0.0722));
    }
    float2 sharpUv = framePos * invSrc;
    float3 c = srgb_to_linear(sourceTex.Sample(samp, sharpUv).rgb);
    return dot(c, float3(0.2126, 0.7152, 0.0722));
}

void sampleRegionLuma(
    float4 box,
    float2 grid,
    float2 invSrc,
    bool useBlur,
    out float outMin,
    out float outMax
) {
    float lo = 1.0;
    float hi = 0.0;
    [loop] for (int gy = 0; gy < (int)grid.y; gy++) {
        [loop] for (int gx = 0; gx < (int)grid.x; gx++) {
            float2 cell = (float2((float)gx, (float)gy) + 0.5) / grid;
            float luma = sampleBackdropLuma(size * lerp(box.xy, box.zw, cell), invSrc, useBlur);
            lo = min(lo, luma);
            hi = max(hi, luma);
        }
    }
    outMin = lo;
    outMax = hi;
}

float3 sampleBlur(float2 pos) {
    float2 uv = (pos - blur_origin) / max(blur_size, float2(1.0, 1.0));
    return blurTex.Sample(samp, uv).rgb;
}

// Continuous-curvature ("squircle") card: |x/a|^5 + |y/b|^5 = 1. Returns the
// implicit field and its gradient using only multiplies (no pow calls).
float2 superellipse_grad(float2 p, float2 halfBox, out float f) {
    float ax = abs(p.x) / halfBox.x;
    float ay = abs(p.y) / halfBox.y;
    float x2 = ax * ax;
    float x4 = x2 * x2;
    float y2 = ay * ay;
    float y4 = y2 * y2;
    f = x4 * ax + y4 * ay - 1.0;
    return 5.0 * float2(
        x4 * sign(p.x) / halfBox.x,
        y4 * sign(p.y) / halfBox.y
    );
}

// Signed distance to the superellipse outline. The first-order estimate is
// refined with two Newton steps so the rim band keeps a true pixel distance
// well inside the silhouette.
float squircle_sdf(float2 p, float2 halfBox, out float2 nrm) {
    float f;
    float2 grad = superellipse_grad(p, halfBox, f);
    float len = length(grad);
    float reach = max(halfBox.x, halfBox.y);
    if (len < 0.00001) {
        nrm = float2(0.0, 0.0);
        return -reach;
    }
    nrm = grad / len;
    float d = f / len;
    if (d < -reach) {
        return d;
    }
    [unroll] for (int i = 0; i < 2; i++) {
        float2 q = p - nrm * d;
        float f2;
        float2 g2 = superellipse_grad(q, halfBox, f2);
        float l2 = length(g2);
        if (l2 > 0.00001) {
            d += f2 / l2;
            nrm = g2 / l2;
        }
    }
    return d;
}

float4 main(VSOut i) : SV_Target {
    float2 p = i.uv * size;
    float2 center = size * 0.5;
    float2 local = p - center;
    float2 halfBox = max(center - 0.5, float2(1.0, 1.0));
    float2 nrm;
    float d = squircle_sdf(local, halfBox, nrm);
    float mask = saturate(0.5 - d);
    if (mask <= 0.0) {
        return float4(0.0, 0.0, 0.0, 0.0);
    }

    // The centre stays optically neutral; bending ramps up smoothly across a
    // fixed-width rim band measured inward from the continuous outline.
    float edgeT = saturate(-d / max(edge_px, 0.001));
    float innerMask = edgeT * edgeT * (3.0 - 2.0 * edgeT);
    float bendWeight = 1.0 - innerMask;

    // The superellipse normal pushes radial on straight sides and follows the
    // continuous corner curvature; corners get a modest lens boost.
    float ax = saturate(abs(local.x) / halfBox.x);
    float ay = saturate(abs(local.y) / halfBox.y);
    float corner = smoothstep(0.55, 0.95, min(ax, ay));
    float cornerGain = 1.0 + adapt_limits.w * corner;
    float2 bend = nrm * bendWeight * cornerGain;
    // During the liquid morph the whole lens breathes: the refraction reach
    // swells slightly while the key-change sweep is active, then settles.
    // A state-change spring pulse squeezes and rebounds the same edge lens.
    float pulse = clamp(motion.x, -0.9, 1.0);
    float energy = saturate(motion.y);
    float morphLift = 1.0 + 0.20 * spec.y + 0.26 * pulse;
    // Dispersion intensifies toward the curved rim where the lens bends
    // hardest and fades to an achromatic centre. It stays a hairline colour
    // edge, not a rainbow outline.
    float extra = ca_px * 0.5 * (1.0 + 1.10 * bendWeight) * (1.0 + 0.30 * energy);
    float2 shiftR = bend * max(refract_px + extra, 0.0) * morphLift;
    float2 shiftG = bend * max(refract_px, 0.0) * morphLift;
    float2 shiftB = bend * max(refract_px - extra, 0.0) * morphLift;

    // Samples are taken in the padded capture texture. When monitor/window
    // bounds leave less padding than requested, fade all offsets smoothly so
    // no sample is ever pulled past the texture border into a smear.
    float2 srcPos = src_offset + p * src_scale;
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
    shiftR *= fit * src_scale;
    shiftG *= fit * src_scale;
    shiftB *= fit * src_scale;

    float2 invSrc = 1.0 / max(src_size, float2(1.0, 1.0));
    bool useBlur = blur_sigma_px > 0.05;

    // Adaptive veil: sample the glyph, footer and status-dot boxes separately
    // and take the least favourable luminance in each. The WCAG limit of each
    // region gives the minimum veil it needs; one uniform veil equal to the
    // strictest region is applied to the whole lens, so there are no patches.
    float adaptAlpha = 0.0;
    if (adapt_params.x > 0.5) {
        float tintLuma = dot(adapt_tint.rgb, float3(0.2126, 0.7152, 0.0722));
        float glyphMin, glyphMax;
        float footerMin, footerMax;
        float dotMin, dotMax;
        sampleRegionLuma(REGION_GLYPH, float2(11.0, 9.0), invSrc, useBlur, glyphMin, glyphMax);
        sampleRegionLuma(REGION_FOOTER, float2(9.0, 3.0), invSrc, useBlur, footerMin, footerMax);
        sampleRegionLuma(REGION_DOT, float2(3.0, 3.0), invSrc, useBlur, dotMin, dotMax);
        if (adapt_params.x < 1.5) {
            // Dark ink (mode 1): lift the darkest sample of each region.
            float aGlyph = saturate((adapt_limits.x - glyphMin) / max(tintLuma - glyphMin, 0.001));
            float aFooter = saturate((adapt_limits.y - footerMin) / max(tintLuma - footerMin, 0.001));
            float aDot = saturate((adapt_limits.z - dotMin) / max(tintLuma - dotMin, 0.001));
            adaptAlpha = max(aGlyph, max(aFooter, aDot));
        } else {
            // Light ink (mode 2): quiet the brightest sample of each region.
            float aGlyph = saturate((glyphMax - adapt_limits.x) / max(glyphMax - tintLuma, 0.001));
            float aFooter = saturate((footerMax - adapt_limits.y) / max(footerMax - tintLuma, 0.001));
            float aDot = saturate((dotMax - adapt_limits.z) / max(dotMax - tintLuma, 0.001));
            adaptAlpha = max(aGlyph, max(aFooter, aDot));
        }
        adaptAlpha = min(adaptAlpha, adapt_tint.a);
    }

    float3 linearRgb;
    if (useBlur) {
        // Uniform frosted glass: every pixel, including the lens rim, comes
        // from the same linear-light Gaussian. Refraction and dispersion still
        // bend these samples spatially, without revealing a clearer rim.
        linearRgb = float3(
            sampleBlur(srcPos + shiftR).r,
            sampleBlur(srcPos + shiftG).g,
            sampleBlur(srcPos + shiftB).b
        );
    } else {
        linearRgb = srgb_to_linear(float3(
            sourceTex.Sample(samp, (srcPos + shiftR) * invSrc).r,
            sourceTex.Sample(samp, (srcPos + shiftG) * invSrc).g,
            sourceTex.Sample(samp, (srcPos + shiftB) * invSrc).b
        ));
    }
    // Adaptation is deliberately one continuous optical surface: a partial
    // veil shaped around the glyph reads as a sticker. When the backdrop
    // actually needs help, the whole lens lifts or deepens evenly.
    linearRgb = lerp(linearRgb, adapt_tint.rgb, adaptAlpha);
    // Material vibrancy: the veil raises luminance for contrast, and a gentle
    // linear chroma lift restores the backdrop's colour identity (vibrancy)
    // without taking that luminance away again.
    float veilY = dot(linearRgb, float3(0.2126, 0.7152, 0.0722));
    float3 veilGray = float3(veilY, veilY, veilY);
    linearRgb = max(veilGray + (linearRgb - veilGray) * 1.26, 0.0);
    float3 rgb = linear_to_srgb(saturate(linearRgb));

    // Saturation stays in display space to preserve the original palette.
    float luma = dot(rgb, float3(0.2126, 0.7152, 0.0722));
    rgb = saturate(lerp(float3(luma, luma, luma), rgb, 1.04));

    // The rim catches a restrained version of the scene's own chroma, like a
    // thin environmental reflection rather than a fixed painted highlight.
    float envPeak = max(
        max(linearRgb.r, linearRgb.g),
        max(linearRgb.b, 0.045)
    );
    float3 envTint = saturate(linearRgb / envPeak);
    float3 envBias = envTint - float3(1.0, 1.0, 1.0);
    float3 keyColor = saturate(float3(1.0, 0.985, 0.955) + envBias * 0.20);
    float3 bounceColor = saturate(float3(0.72, 0.86, 1.0) + envBias * 0.28);
    float3 glintColor = saturate(float3(1.0, 0.992, 0.975) + envBias * 0.22);

    // Thick-glass lighting: a crisp thin Fresnel specular rim lit by spec.zw,
    // a restrained bounce opposite the key and a dark bevel on the shadow
    // side. The normal comes from the superellipse gradient, so corners catch
    // light along their continuous curvature.
    float rimWidth = max(edge_px * 0.42, 1.5);
    float rimBand = saturate(1.0 - (-d) / rimWidth);
    float rimSharp = rimBand * rimBand;
    rimSharp = rimSharp * rimSharp * rimBand;
    float rimSoft = rimBand * rimBand;
    rimSoft = rimSoft * rimSoft;
    float2 lightDir = normalize(float2(spec.z, spec.w) + float2(0.0001, 0.0));
    float ndl = saturate(dot(nrm, lightDir));
    float ndlBounce = saturate(dot(nrm, -lightDir));
    float cornerLift = 1.0 + 0.35 * corner;
    float energyBoost = 1.0 + 0.55 * energy + 0.25 * max(pulse, 0.0);
    float keyRim = (pow(ndl, 2.6) * rimSharp * 0.52 + pow(ndl, 1.8) * rimSoft * 0.045) * cornerLift * energyBoost;
    float bounceRim = pow(ndlBounce, 3.0) * rimSharp * 0.13 * (1.0 + 0.35 * energy);
    float bevel = saturate(dot(nrm, float2(0.55, 0.84))) * rimSoft * 0.075;
    rgb *= (1.0 - bevel);
    rgb = saturate(rgb + keyRim * keyColor + bounceRim * bounceColor);

    // A tight specular band sweeps diagonally across the pane while the glass
    // morphs (spec.x position, spec.y strength).
    if (spec.y > 0.0001) {
        float2 localN = local / halfBox;
        float coord = dot(localN, normalize(float2(0.78, 0.62)));
        float band = exp(-pow((coord - spec.x) / 0.24, 2.0));
        float glint = band * spec.y * (0.08 + 0.24 * rimBand) * (1.0 + 0.50 * energy);
        rgb = saturate(rgb + glint * glintColor);
    }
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

// A full-resolution area prefilter before the separable Gaussian. Sampling a
// high-contrast pattern directly onto a 4-8x smaller grid aliases thin lines
// into moire that no amount of low-resolution blur can remove; averaging every
// source texel covered by a destination texel keeps dense frost smooth.
const PREFILTER_PS_HLSL: &str = r#"
Texture2D sourceTex : register(t0);
SamplerState samp : register(s0);

cbuffer PrefilterParams : register(b1) {
    float2 src_size;
    float2 step_px;
    float2 crop_origin;
    float2 crop_size;
};

struct VSOut {
    float4 pos : SV_POSITION;
    float2 uv : TEXCOORD0;
};

float3 srgb_to_linear(float3 c) {
    return lerp(c / 12.92, pow((c + 0.055) / 1.055, 2.4), step(0.04045, c));
}

float4 main(VSOut i) : SV_Target {
    float2 center = crop_origin + i.uv * crop_size;
    float2 taps = max(ceil(step_px), float2(1.0, 1.0));
    float3 acc = float3(0.0, 0.0, 0.0);
    [loop] for (int iy = 0; iy < (int)taps.y; iy++) {
        [loop] for (int ix = 0; ix < (int)taps.x; ix++) {
            float2 grid = (float2(ix, iy) + 0.5) / taps - 0.5;
            float2 uv = (center + grid * step_px) / src_size;
            acc += srgb_to_linear(sourceTex.Sample(samp, uv).rgb);
        }
    }
    return float4(acc / (taps.x * taps.y), 1.0);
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
    src_scale: [f32; 2],
    blur_origin: [f32; 2],
    blur_size: [f32; 2],
    pad0: [f32; 2],
    /// rgb = linear-light scrim tint, a = maximum veil alpha.
    adapt_tint: [f32; 4],
    /// x/glyph, y/footer, z/dot backdrop limit, w corner boost.
    adapt_limits: [f32; 4],
    /// x = adaptive mode (0 off, 1 dark ink, 2 light ink).
    adapt_params: [f32; 4],
    /// x = sweep position, y = sweep strength, zw = light direction.
    spec: [f32; 4],
    /// x = state-change pulse, y = pointer speed energy, zw reserved.
    motion: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct BlurParams {
    direction: [f32; 2],
    sigma: f32,
    linear_input: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct PrefilterParams {
    src_size: [f32; 2],
    step_px: [f32; 2],
    crop_origin: [f32; 2],
    crop_size: [f32; 2],
}

struct BlurResources {
    frame_w: u32,
    frame_h: u32,
    crop_origin: [f32; 2],
    crop_w: u32,
    crop_h: u32,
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

struct SendHandle(HANDLE);
// HANDLE is a raw pointer; the event is a kernel object safe to signal from
// the WGC worker thread while the render thread waits on it.
unsafe impl Send for SendHandle {}
unsafe impl Sync for SendHandle {}

struct FrameSignal {
    event: SendHandle,
    arrived_at: Mutex<Option<Instant>>,
}

impl Drop for FrameSignal {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.event.0);
        }
    }
}

fn sample_is_occluded(nx: f32, ny: f32, occluders: &[[f32; 4]]) -> bool {
    occluders
        .iter()
        .any(|r| nx >= r[0] && nx <= r[2] && ny >= r[1] && ny <= r[3])
}

/// Reads the luminance extremes and lower median of the glyph, footer and
/// status-dot regions from a live frame texture. Every grid cell averages a
/// 2x2 physical-pixel tap, and cells covered by transient topmost windows
/// (`occluders`, normalized card-space rects) are skipped so an overlapping
/// popup cannot decide the ink polarity. The small staging readback covers
/// only `LUMA_STAGING_W x LUMA_STAGING_H` texels and runs on the first frame
/// and at a bounded interval, never per frame.
fn sample_frame_luma(
    device: &ID3D11Device,
    context: &ID3D11DeviceContext,
    tex: &ID3D11Texture2D,
    frame_offset: [f32; 2],
    frame_card: [f32; 2],
    occluders: &[[f32; 4]],
) -> Option<BackdropLuma> {
    let tap = LUMA_TAP.max(1);
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    unsafe {
        tex.GetDesc(&mut desc);
    }
    if desc.Width == 0 || desc.Height == 0 {
        return None;
    }
    let staging_desc = D3D11_TEXTURE2D_DESC {
        Width: LUMA_STAGING_W,
        Height: LUMA_STAGING_H,
        MipLevels: 1,
        ArraySize: 1,
        Format: desc.Format,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_STAGING,
        BindFlags: 0,
        CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
        MiscFlags: 0,
    };
    let mut staging: Option<ID3D11Texture2D> = None;
    unsafe {
        device
            .CreateTexture2D(&staging_desc, None, Some(&mut staging))
            .ok()?;
    }
    let staging = staging?;
    let tap_w = tap.min(desc.Width);
    let tap_h = tap.min(desc.Height);
    let regions: [([f32; 4], (u32, u32), u32); 3] = [
        (REGION_GLYPH, GLYPH_GRID, 0),
        (REGION_FOOTER, FOOTER_GRID, GLYPH_GRID.1),
        (REGION_DOT, DOT_GRID, GLYPH_GRID.1 + FOOTER_GRID.1),
    ];
    for (bounds, grid, row_base) in regions {
        for gy in 0..grid.1 {
            for gx in 0..grid.0 {
                let tx = (gx as f32 + 0.5) / grid.0 as f32;
                let ty = (gy as f32 + 0.5) / grid.1 as f32;
                let nx = bounds[0] + (bounds[2] - bounds[0]) * tx;
                let ny = bounds[1] + (bounds[3] - bounds[1]) * ty;
                let cx = (frame_offset[0] + frame_card[0] * nx)
                    .floor()
                    .clamp(0.0, desc.Width as f32 - 1.0) as u32;
                let cy = (frame_offset[1] + frame_card[1] * ny)
                    .floor()
                    .clamp(0.0, desc.Height as f32 - 1.0) as u32;
                let px = cx.saturating_sub(tap / 2).min(desc.Width - tap_w);
                let py = cy.saturating_sub(tap / 2).min(desc.Height - tap_h);
                let sample = D3D11_BOX {
                    left: px,
                    top: py,
                    right: px + tap_w,
                    bottom: py + tap_h,
                    front: 0,
                    back: 1,
                };
                unsafe {
                    context.CopySubresourceRegion(
                        &staging,
                        0,
                        gx * tap,
                        (row_base + gy) * tap,
                        0,
                        tex,
                        0,
                        Some(&sample),
                    );
                }
            }
        }
    }
    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    unsafe {
        context
            .Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
            .ok()?;
    }
    let linear_lut = {
        let mut table = [0.0_f32; 256];
        for (i, slot) in table.iter_mut().enumerate() {
            let c = i as f32 / 255.0;
            *slot = if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            };
        }
        table
    };
    let luma_at = |sx: u32, sy: u32| -> f32 {
        let offset = sy * mapped.RowPitch + sx * 4;
        let bgra = unsafe {
            std::slice::from_raw_parts((mapped.pData as *const u8).add(offset as usize), 4)
        };
        let b = linear_lut[bgra[0] as usize];
        let g = linear_lut[bgra[1] as usize];
        let r = linear_lut[bgra[2] as usize];
        0.2126 * r + 0.7152 * g + 0.0722 * b
    };
    let read_region = |bounds: [f32; 4], grid: (u32, u32), row_base: u32| -> RegionLuma {
        let mut samples = Vec::with_capacity((grid.0 * grid.1) as usize);
        let mut all = Vec::with_capacity((grid.0 * grid.1) as usize);
        for gy in 0..grid.1 {
            for gx in 0..grid.0 {
                let mut sum = 0.0;
                for ty in 0..tap_h {
                    for tx in 0..tap_w {
                        sum += luma_at(gx * tap + tx, (row_base + gy) * tap + ty);
                    }
                }
                let luma = sum / (tap_w * tap_h) as f32;
                all.push(luma);
                let cx = (gx as f32 + 0.5) / grid.0 as f32;
                let cy = (gy as f32 + 0.5) / grid.1 as f32;
                let nx = bounds[0] + (bounds[2] - bounds[0]) * cx;
                let ny = bounds[1] + (bounds[3] - bounds[1]) * cy;
                if !sample_is_occluded(nx, ny, occluders) {
                    samples.push(luma);
                }
            }
        }
        if samples.is_empty() {
            samples = all;
        }
        summarize_region(samples)
    };
    let glyph = read_region(REGION_GLYPH, GLYPH_GRID, 0);
    let footer = read_region(REGION_FOOTER, FOOTER_GRID, GLYPH_GRID.1);
    let dot = read_region(REGION_DOT, DOT_GRID, GLYPH_GRID.1 + FOOTER_GRID.1);
    unsafe {
        context.Unmap(&staging, 0);
    }
    Some(BackdropLuma { glyph, footer, dot })
}

/// One live Windows Graphics Capture session bound to a window. Frames are
/// consumed zero-copy: the WGC frame stays alive while its texture is bound
/// directly as the refraction shader resource.
struct WindowCapture {
    window: HWND,
    _item: GraphicsCaptureItem,
    frame_pool: Direct3D11CaptureFramePool,
    _session: GraphicsCaptureSession,
    frame_arrived_token: i64,
    signal: Arc<FrameSignal>,
    width: u32,
    height: u32,
    rel_x: i32,
    rel_y: i32,
    win_w: u32,
    win_h: u32,
    frame: Option<Direct3D11CaptureFrame>,
    frame_tex: Option<ID3D11Texture2D>,
    frame_srv: Option<ID3D11ShaderResourceView>,
    frame_size: [f32; 2],
    frame_offset: [f32; 2],
    frame_card: [f32; 2],
    frame_scale: [f32; 2],
    frame_time: Option<Instant>,
    arrival_time: Option<Instant>,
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

impl WindowCapture {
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
        if width == 0 || height == 0 {
            return Err("折射内容尺寸无效".to_string());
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
                3,
                size,
            )
            .map_err(|e| format!("创建捕获帧池失败: {e}"))?;
            let frame_event = CreateEventW(None, false, false, PCWSTR::null())
                .map_err(|e| format!("创建捕获帧事件失败: {e}"))?;
            let signal = Arc::new(FrameSignal {
                event: SendHandle(frame_event),
                arrived_at: Mutex::new(None),
            });
            let handler = TypedEventHandler::<Direct3D11CaptureFramePool, IInspectable>::new({
                let signal = signal.clone();
                move |_, _| {
                    if let Ok(mut slot) = signal.arrived_at.lock() {
                        *slot = Some(Instant::now());
                    }
                    let _ = SetEvent(signal.event.0);
                    Ok(())
                }
            });
            let token = match frame_pool.FrameArrived(&handler) {
                Ok(token) => token,
                Err(e) => return Err(format!("注册捕获帧事件失败: {e}")),
            };
            let session = match frame_pool
                .CreateCaptureSession(&item)
                .map_err(|e| format!("创建捕获会话失败: {e}"))
            {
                Ok(session) => session,
                Err(e) => {
                    let _ = frame_pool.RemoveFrameArrived(token);
                    return Err(e);
                }
            };
            let _ = session.SetIsCursorCaptureEnabled(false);
            let _ = session.SetIsBorderRequired(false);
            if let Err(e) = session
                .StartCapture()
                .map_err(|e| format!("启动窗口捕获失败: {e}"))
            {
                let _ = frame_pool.RemoveFrameArrived(token);
                return Err(e);
            }
            Ok(Self {
                window,
                _item: item,
                frame_pool,
                _session: session,
                frame_arrived_token: token,
                signal,
                width,
                height,
                rel_x,
                rel_y,
                win_w,
                win_h,
                frame: None,
                frame_tex: None,
                frame_srv: None,
                frame_size: [0.0, 0.0],
                frame_offset: [0.0, 0.0],
                frame_card: [0.0, 0.0],
                frame_scale: [1.0, 1.0],
                frame_time: None,
                arrival_time: None,
            })
        }
    }

    /// Event signaled by WGC whenever a fresh frame arrives; the render loop
    /// waits on it together with the animation timer and window messages.
    pub fn wait_handle(&self) -> HANDLE {
        self.signal.event.0
    }

    pub fn window(&self) -> HWND {
        self.window
    }

    pub fn srv(&self) -> Option<&ID3D11ShaderResourceView> {
        self.frame_srv.as_ref()
    }

    /// Physical dimensions of the live frame texture, the OSD's top-left
    /// offset inside it and the frame texels per output pixel.
    pub fn source_info(&self) -> ((u32, u32), (f32, f32), (f32, f32)) {
        (
            (
                self.frame_size[0].round().max(1.0) as u32,
                self.frame_size[1].round().max(1.0) as u32,
            ),
            (self.frame_offset[0], self.frame_offset[1]),
            (self.frame_scale[0], self.frame_scale[1]),
        )
    }

    pub fn frame_time(&self) -> Option<Instant> {
        self.frame_time
    }

    /// Reads the visible region luminance summary from the live frame. The
    /// shared sampler averages a 2x2 tap per grid cell and skips cells hidden
    /// behind overlapping topmost windows.
    pub fn sample_backdrop_luma(
        &self,
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        occluders: &[[f32; 4]],
    ) -> Option<BackdropLuma> {
        let tex = self.frame_tex.as_ref()?;
        sample_frame_luma(
            device,
            context,
            tex,
            self.frame_offset,
            self.frame_card,
            occluders,
        )
    }

    /// Polls the frame pool and binds the newest WGC frame texture directly as
    /// the shader resource. Returns `Ok(true)` when a fresh frame is ready.
    pub fn poll(&mut self, device: &ID3D11Device) -> Result<bool, String> {
        unsafe {
            if !IsWindow(Some(self.window)).as_bool() {
                return Err("前台窗口已关闭".to_string());
            }
        }
        // A slow consumer can leave several frames queued in the pool. Drain
        // them all so capture does not stall, but retain only the newest one;
        // older frames are closed immediately.
        let mut latest: Option<Direct3D11CaptureFrame> = None;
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
        type FrameBinding = (
            ID3D11ShaderResourceView,
            ID3D11Texture2D,
            [f32; 2],
            [f32; 2],
            [f32; 2],
            [f32; 2],
        );
        let result = (|| -> Result<FrameBinding, String> {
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
            if desc.Width == 0 || desc.Height == 0 {
                return Err("捕获帧尺寸无效".to_string());
            }
            let mut srv: Option<ID3D11ShaderResourceView> = None;
            unsafe {
                device
                    .CreateShaderResourceView(&desktop_tex, None, Some(&mut srv))
                    .map_err(|e| format!("创建折射源视图失败: {e}"))?;
            }
            let srv = srv.ok_or_else(|| "创建折射源视图失败: 空结果".to_string())?;
            // The captured texture may differ from the visible window bounds
            // by a couple of DPI/border pixels; map proportionally.
            let sx = desc.Width as f32 / self.win_w as f32;
            let sy = desc.Height as f32 / self.win_h as f32;
            let frame_size = [desc.Width as f32, desc.Height as f32];
            let frame_offset = [self.rel_x as f32 * sx, self.rel_y as f32 * sy];
            let frame_card = [self.width as f32 * sx, self.height as f32 * sy];
            let frame_scale = [sx, sy];
            Ok((
                srv,
                desktop_tex,
                frame_size,
                frame_offset,
                frame_card,
                frame_scale,
            ))
        })();
        match result {
            Ok((srv, desktop_tex, frame_size, frame_offset, frame_card, frame_scale)) => {
                // Unbind the previous frame before returning it to the pool.
                self.frame_srv = None;
                self.frame_tex = None;
                if let Some(previous) = self.frame.take() {
                    let _ = previous.Close();
                }
                self.frame = Some(frame);
                self.frame_srv = Some(srv);
                self.frame_tex = Some(desktop_tex);
                self.frame_size = frame_size;
                self.frame_offset = frame_offset;
                self.frame_card = frame_card;
                self.frame_scale = frame_scale;
                self.frame_time = Some(Instant::now());
                self.arrival_time = self
                    .signal
                    .arrived_at
                    .lock()
                    .ok()
                    .and_then(|mut slot| slot.take())
                    .or(self.frame_time);
                Ok(true)
            }
            Err(e) => {
                let _ = frame.Close();
                Err(e)
            }
        }
    }
}

impl Drop for WindowCapture {
    fn drop(&mut self) {
        let _ = self.frame_pool.RemoveFrameArrived(self.frame_arrived_token);
        if let Some(frame) = self.frame.take() {
            let _ = frame.Close();
        }
        self.frame_srv = None;
        self.frame_tex = None;
    }
}

/// Monitor-wide DXGI Desktop Duplication cropped to the padded OSD region.
///
/// The composited desktop is already the final background behind our excluded
/// OSD windows. Reading it directly skips the extra Magnifier/WGC composition
/// hop, so the lens only trails the desktop by the duplication latency itself.
struct DesktopCapture {
    duplication: IDXGIOutputDuplication,
    bounds_origin: [i32; 2],
    region: CaptureRegion,
    offset: [f32; 2],
    card: [f32; 2],
    frame_tex: ID3D11Texture2D,
    frame_srv: ID3D11ShaderResourceView,
    frame_time: Option<Instant>,
}

impl DesktopCapture {
    #[allow(clippy::too_many_arguments)]
    fn start(
        device: &ID3D11Device,
        monitor: HMONITOR,
        target_x: i32,
        target_y: i32,
        width: u32,
        height: u32,
        px_scale: f32,
    ) -> Result<Self, String> {
        if width == 0 || height == 0 {
            return Err("折射内容尺寸无效".to_string());
        }
        let (output, desc) = unsafe {
            let dxgi_device: IDXGIDevice = device
                .cast()
                .map_err(|e| format!("获取 IDXGIDevice 失败: {e}"))?;
            let adapter: IDXGIAdapter = dxgi_device
                .GetAdapter()
                .map_err(|e| format!("获取 DXGI 适配器失败: {e}"))?;
            let mut found: Option<(IDXGIOutput, DXGI_OUTPUT_DESC)> = None;
            let mut index = 0u32;
            loop {
                let Ok(output) = adapter.EnumOutputs(index) else {
                    break;
                };
                let desc = output
                    .GetDesc()
                    .map_err(|e| format!("读取显示器输出描述失败: {e}"))?;
                if desc.AttachedToDesktop.as_bool() && desc.Monitor == monitor {
                    found = Some((output, desc));
                    break;
                }
                index += 1;
            }
            found.ok_or_else(|| "当前图形适配器未连接该显示器".to_string())?
        };
        if desc.Rotation != DXGI_MODE_ROTATION_IDENTITY {
            return Err("显示器旋转输出暂不支持桌面复制".to_string());
        }
        let bounds = desc.DesktopCoordinates;
        if bounds.right <= bounds.left || bounds.bottom <= bounds.top {
            return Err("显示器桌面坐标无效".to_string());
        }
        let region = CaptureRegion::for_target(
            target_x,
            target_y,
            width as i32,
            height as i32,
            px_scale,
            bounds,
        );
        if region.width == 0 || region.height == 0 {
            return Err("桌面复制裁剪区域无效".to_string());
        }
        let output1: IDXGIOutput1 = output
            .cast()
            .map_err(|e| format!("获取 IDXGIOutput1 失败: {e}"))?;
        let duplication = unsafe {
            output1
                .DuplicateOutput(device)
                .map_err(|e| format!("启动桌面复制失败: {e}"))?
        };
        let texture_desc = D3D11_TEXTURE2D_DESC {
            Width: region.width,
            Height: region.height,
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
        let mut texture: Option<ID3D11Texture2D> = None;
        unsafe {
            device
                .CreateTexture2D(&texture_desc, None, Some(&mut texture))
                .map_err(|e| format!("创建桌面复制裁剪纹理失败: {e}"))?;
        }
        let frame_tex = texture.ok_or_else(|| "创建桌面复制裁剪纹理失败: 空结果".to_string())?;
        let mut view: Option<ID3D11ShaderResourceView> = None;
        unsafe {
            device
                .CreateShaderResourceView(&frame_tex, None, Some(&mut view))
                .map_err(|e| format!("创建桌面复制源视图失败: {e}"))?;
        }
        let frame_srv = view.ok_or_else(|| "创建桌面复制源视图失败: 空结果".to_string())?;
        let (ox, oy) = region.content_offset(target_x, target_y);
        Ok(Self {
            duplication,
            bounds_origin: [bounds.left, bounds.top],
            region,
            offset: [ox as f32, oy as f32],
            card: [width as f32, height as f32],
            frame_tex,
            frame_srv,
            frame_time: None,
        })
    }

    fn poll(&mut self, context: &ID3D11DeviceContext) -> Result<bool, String> {
        let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
        let mut resource: Option<IDXGIResource> = None;
        match unsafe {
            self.duplication
                .AcquireNextFrame(0, &mut info, &mut resource)
        } {
            Ok(()) => {}
            Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => return Ok(false),
            Err(e) if e.code() == DXGI_ERROR_ACCESS_LOST => {
                return Err("桌面复制已失效（显示模式切换或安全桌面）".to_string());
            }
            Err(e) => return Err(format!("桌面复制取帧失败: {e}")),
        }
        let outcome = (|| -> Result<bool, String> {
            if info.LastPresentTime == 0 && info.AccumulatedFrames == 0 {
                // Pointer-only update: the desktop image itself did not change.
                return Ok(false);
            }
            let resource = resource.ok_or_else(|| "桌面复制未返回帧资源".to_string())?;
            let tex: ID3D11Texture2D = resource
                .cast()
                .map_err(|e| format!("转换桌面复制帧纹理失败: {e}"))?;
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            unsafe { tex.GetDesc(&mut desc) };
            if desc.Format != DXGI_FORMAT_B8G8R8A8_UNORM {
                return Err(format!("不支持的桌面复制格式: {:?}", desc.Format));
            }
            let left = (self.region.x - self.bounds_origin[0]).max(0) as u32;
            let top = (self.region.y - self.bounds_origin[1]).max(0) as u32;
            if left + self.region.width > desc.Width || top + self.region.height > desc.Height {
                return Err("桌面复制尺寸与显示器输出不一致".to_string());
            }
            let src = D3D11_BOX {
                left,
                top,
                right: left + self.region.width,
                bottom: top + self.region.height,
                front: 0,
                back: 1,
            };
            unsafe {
                context.CopySubresourceRegion(&self.frame_tex, 0, 0, 0, 0, &tex, 0, Some(&src));
            }
            Ok(true)
        })();
        let release = unsafe { self.duplication.ReleaseFrame() };
        let fresh = outcome?;
        if let Err(e) = release {
            return Err(format!("释放桌面复制帧失败: {e}"));
        }
        if fresh {
            self.frame_time = Some(Instant::now());
        }
        Ok(fresh)
    }
}

/// Live refraction source: desktop duplication is preferred, with Windows
/// Graphics Capture of a covering window (or the magnifier mirror) as fallback.
pub struct RefractionCapture(CaptureKind);

enum CaptureKind {
    Desktop(DesktopCapture),
    Window(WindowCapture),
}

impl RefractionCapture {
    #[allow(clippy::too_many_arguments)]
    pub fn start_desktop(
        device: &ID3D11Device,
        monitor: HMONITOR,
        target_x: i32,
        target_y: i32,
        width: u32,
        height: u32,
        px_scale: f32,
    ) -> Result<Self, String> {
        DesktopCapture::start(device, monitor, target_x, target_y, width, height, px_scale)
            .map(|cap| Self(CaptureKind::Desktop(cap)))
    }

    pub fn start_window(
        device: &ID3D11Device,
        window: HWND,
        target_x: i32,
        target_y: i32,
        width: u32,
        height: u32,
    ) -> Result<Self, String> {
        WindowCapture::start(device, window, target_x, target_y, width, height)
            .map(|cap| Self(CaptureKind::Window(cap)))
    }

    pub fn is_desktop(&self) -> bool {
        matches!(self.0, CaptureKind::Desktop(_))
    }

    /// Waitable event for WGC-backed captures; desktop duplication is polled.
    pub fn wait_handle(&self) -> Option<HANDLE> {
        match &self.0 {
            CaptureKind::Window(cap) => Some(cap.wait_handle()),
            CaptureKind::Desktop(_) => None,
        }
    }

    pub fn window(&self) -> HWND {
        match &self.0 {
            CaptureKind::Window(cap) => cap.window(),
            CaptureKind::Desktop(_) => HWND::default(),
        }
    }

    pub fn srv(&self) -> Option<&ID3D11ShaderResourceView> {
        match &self.0 {
            CaptureKind::Desktop(cap) => Some(&cap.frame_srv),
            CaptureKind::Window(cap) => cap.srv(),
        }
    }

    pub fn source_info(&self) -> ((u32, u32), (f32, f32), (f32, f32)) {
        match &self.0 {
            CaptureKind::Desktop(cap) => (
                (cap.region.width, cap.region.height),
                (cap.offset[0], cap.offset[1]),
                (1.0, 1.0),
            ),
            CaptureKind::Window(cap) => cap.source_info(),
        }
    }

    pub fn frame_time(&self) -> Option<Instant> {
        match &self.0 {
            CaptureKind::Desktop(cap) => cap.frame_time,
            CaptureKind::Window(cap) => cap.frame_time(),
        }
    }

    pub fn sample_backdrop_luma(
        &self,
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        occluders: &[[f32; 4]],
    ) -> Option<BackdropLuma> {
        match &self.0 {
            CaptureKind::Desktop(cap) => sample_frame_luma(
                device,
                context,
                &cap.frame_tex,
                cap.offset,
                cap.card,
                occluders,
            ),
            CaptureKind::Window(cap) => cap.sample_backdrop_luma(device, context, occluders),
        }
    }

    pub fn poll(
        &mut self,
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
    ) -> Result<bool, String> {
        match &mut self.0 {
            CaptureKind::Desktop(cap) => cap.poll(context),
            CaptureKind::Window(cap) => cap.poll(device),
        }
    }
}

/// Compiled refraction shader pipeline.
pub struct RefractionPipeline {
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    blur_ps: ID3D11PixelShader,
    prefilter_ps: ID3D11PixelShader,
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
            let prefilter_ps_blob = compile_shader(PREFILTER_PS_HLSL, "main", "ps_4_0")?;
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
            let mut prefilter_ps: Option<ID3D11PixelShader> = None;
            device
                .CreatePixelShader(
                    blob_bytes(&prefilter_ps_blob),
                    None,
                    Some(&mut prefilter_ps),
                )
                .map_err(|e| format!("创建折射降采样着色器失败: {e}"))?;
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
                prefilter_ps: prefilter_ps.ok_or_else(|| "创建折射降采样着色器失败".to_string())?,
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
    #[allow(clippy::too_many_arguments)]
    fn new(
        device: &ID3D11Device,
        frame_w: u32,
        frame_h: u32,
        crop_origin: [f32; 2],
        crop_w: u32,
        crop_h: u32,
        downscale: u32,
    ) -> Result<Self, String> {
        let downscale = downscale.max(1);
        let dst_w = crop_w.div_ceil(downscale).max(1);
        let dst_h = crop_h.div_ceil(downscale).max(1);
        let (tmp_tex, tmp_rtv, tmp_srv) = create_blur_target(device, dst_w, dst_h)?;
        let (blur_tex, blur_rtv, blur_srv) = create_blur_target(device, dst_w, dst_h)?;
        Ok(Self {
            frame_w,
            frame_h,
            crop_origin,
            crop_w,
            crop_h,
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
    #[allow(clippy::too_many_arguments)]
    fn ensure_blur_resources(
        &self,
        device: &ID3D11Device,
        frame_w: u32,
        frame_h: u32,
        crop_origin: [f32; 2],
        crop_w: u32,
        crop_h: u32,
        downscale: u32,
    ) -> Result<(), String> {
        let mut guard = self.blur.borrow_mut();
        let needs_rebuild = match &*guard {
            Some(res) => {
                res.frame_w != frame_w
                    || res.frame_h != frame_h
                    || res.crop_origin != crop_origin
                    || res.crop_w != crop_w
                    || res.crop_h != crop_h
                    || res.downscale != downscale
            }
            None => true,
        };
        if needs_rebuild {
            *guard = Some(BlurResources::new(
                device,
                frame_w,
                frame_h,
                crop_origin,
                crop_w,
                crop_h,
                downscale,
            )?);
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
        // Passes ping-pong between the two RGBA16F targets. Release both the
        // target and source bindings before the next pass binds them the
        // opposite way round.
        context.OMSetRenderTargets(None, None::<&ID3D11DepthStencilView>);
        context.PSSetShaderResources(0, Some(&[None]));
        context.PSSetConstantBuffers(1, Some(&[None]));
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn draw_prefilter_pass(
        &self,
        context: &ID3D11DeviceContext,
        source: &ID3D11ShaderResourceView,
        target: &ID3D11RenderTargetView,
        dst_w: u32,
        dst_h: u32,
        frame_w: u32,
        frame_h: u32,
        crop_origin: [f32; 2],
        crop_w: u32,
        crop_h: u32,
    ) -> Result<(), String> {
        let params = PrefilterParams {
            src_size: [frame_w as f32, frame_h as f32],
            step_px: [crop_w as f32 / dst_w as f32, crop_h as f32 / dst_h as f32],
            crop_origin,
            crop_size: [crop_w as f32, crop_h as f32],
        };
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        context
            .Map(
                &self.blur_cbuffer,
                0,
                D3D11_MAP_WRITE_DISCARD,
                0,
                Some(&mut mapped),
            )
            .map_err(|e| format!("映射折射降采样常量失败: {e}"))?;
        std::ptr::copy_nonoverlapping(
            &params as *const PrefilterParams as *const u8,
            mapped.pData as *mut u8,
            size_of::<PrefilterParams>(),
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
        context.PSSetShader(&self.prefilter_ps, None);
        context.PSSetShaderResources(0, Some(&[Some(source.clone())]));
        context.PSSetSamplers(0, Some(&[Some(self.sampler.clone())]));
        context.PSSetConstantBuffers(1, Some(&[Some(self.blur_cbuffer.clone())]));
        context.Draw(3, 0);
        context.OMSetRenderTargets(None, None::<&ID3D11DepthStencilView>);
        context.PSSetShaderResources(0, Some(&[None]));
        context.PSSetConstantBuffers(1, Some(&[None]));
        Ok(())
    }

    /// Draws the refraction layer into an arbitrary BGRA render target. The
    /// destination can be a DComp atlas region (production) or an owned texture
    /// (GPU readback tests); all shader/adaptive/blur logic lives here once.
    #[allow(clippy::too_many_arguments)]
    fn render_into_target(
        &self,
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        srv: &ID3D11ShaderResourceView,
        rtv: &ID3D11RenderTargetView,
        origin: POINT,
        width: u32,
        height: u32,
        px_scale: f32,
        blur_percent: u32,
        src_size: (u32, u32),
        src_offset: (f32, f32),
        src_scale: (f32, f32),
        light_theme: bool,
        on: bool,
        adaptive: bool,
        spec: [f32; 4],
        motion: [f32; 4],
    ) -> Result<(), String> {
        let sigma_src = blur_sigma_px(blur_percent, px_scale);
        let use_blur = sigma_src > 0.05;
        let (src_w, src_h) = (src_size.0.max(1), src_size.1.max(1));
        let scale_x = src_scale.0.max(0.01);
        let scale_y = src_scale.1.max(0.01);
        let (crop_origin, crop_w, crop_h) = blur_crop_rect(
            width,
            height,
            px_scale,
            (src_w, src_h),
            src_offset,
            (scale_x, scale_y),
        );
        let sigma_texels = sigma_src * 0.5 * (scale_x + scale_y);
        let downscale = blur_downscale(sigma_texels);
        if use_blur {
            self.ensure_blur_resources(
                device,
                src_w,
                src_h,
                crop_origin,
                crop_w,
                crop_h,
                downscale,
            )?;
        }
        unsafe {
            if use_blur {
                let guard = self.blur.borrow();
                let Some(res) = guard.as_ref() else {
                    return Err("折射模糊资源缺失".to_string());
                };
                let sigma_x = sigma_src * scale_x * res.dst_w as f32 / res.crop_w as f32;
                let sigma_y = sigma_src * scale_y * res.dst_h as f32 / res.crop_h as f32;
                // Area-average every source texel covered by a destination
                // texel (also converts sRGB -> linear) so high-frequency
                // wallpapers cannot alias into visible moire before blurring.
                self.draw_prefilter_pass(
                    context,
                    srv,
                    &res.blur_rtv,
                    res.dst_w,
                    res.dst_h,
                    res.frame_w,
                    res.frame_h,
                    res.crop_origin,
                    res.crop_w,
                    res.crop_h,
                )?;
                // Horizontal Gaussian: prefiltered linear -> tmp.
                self.draw_blur_pass(
                    context,
                    &res.blur_srv,
                    &res.tmp_rtv,
                    res.dst_w,
                    res.dst_h,
                    BlurParams {
                        direction: [1.0 / res.dst_w as f32, 0.0],
                        sigma: sigma_x,
                        linear_input: 1.0,
                    },
                )?;
                // Vertical Gaussian: tmp -> final linear-light blurTex.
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

            let limits = wcag_region_limits(light_theme, on);
            let (tint, max_alpha, ink_mode) = if light_theme {
                (LIGHT_ADAPT_TINT, LIGHT_ADAPT_MAX_ALPHA, 1.0)
            } else {
                (DARK_ADAPT_TINT, DARK_ADAPT_MAX_ALPHA, 2.0)
            };
            let mode = if adaptive { ink_mode } else { 0.0 };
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
                src_scale: [scale_x, scale_y],
                blur_origin: crop_origin,
                blur_size: [crop_w as f32, crop_h as f32],
                pad0: [0.0, 0.0],
                adapt_tint: [tint[0], tint[1], tint[2], max_alpha],
                adapt_limits: [
                    limits.glyph,
                    limits.footer,
                    limits.dot,
                    REFRACT_CORNER_BOOST,
                ],
                adapt_params: [mode, 0.0, 0.0, 0.0],
                spec,
                motion,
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
                TopLeftX: origin.x as f32,
                TopLeftY: origin.y as f32,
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
            Ok(())
        }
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
        src_scale: (f32, f32),
        light_theme: bool,
        on: bool,
        spec: [f32; 4],
        adaptive: bool,
        motion: [f32; 4],
    ) -> Result<POINT, String> {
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
            self.render_into_target(
                device,
                context,
                srv,
                &rtv,
                offset,
                width,
                height,
                px_scale,
                blur_percent,
                src_size,
                src_offset,
                src_scale,
                light_theme,
                on,
                adaptive,
                spec,
                motion,
            )?;
            surface
                .EndDraw()
                .map_err(|e| format!("折射 Surface EndDraw 失败: {e}"))?;
            Ok(offset)
        }
    }

    /// Test hook: run the exact production shader chain into a texture owned
    /// by the caller so pixels can be read back without DComp atlas rotation.
    #[cfg(test)]
    #[allow(clippy::too_many_arguments)]
    pub fn render_offscreen(
        &self,
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        srv: &ID3D11ShaderResourceView,
        width: u32,
        height: u32,
        px_scale: f32,
        blur_percent: u32,
        src_size: (u32, u32),
        src_offset: (f32, f32),
        src_scale: (f32, f32),
        light_theme: bool,
        on: bool,
        adaptive: bool,
    ) -> Result<ID3D11Texture2D, String> {
        self.render_offscreen_ex(
            device,
            context,
            srv,
            width,
            height,
            px_scale,
            blur_percent,
            src_size,
            src_offset,
            src_scale,
            light_theme,
            on,
            adaptive,
            [0.0, 0.0, 0.0, 0.0],
        )
    }

    /// Offscreen variant with explicit motion, used by
    /// GPU probes and by the settings page's live refraction preview.
    #[allow(clippy::too_many_arguments)]
    pub fn render_offscreen_ex(
        &self,
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        srv: &ID3D11ShaderResourceView,
        width: u32,
        height: u32,
        px_scale: f32,
        blur_percent: u32,
        src_size: (u32, u32),
        src_offset: (f32, f32),
        src_scale: (f32, f32),
        light_theme: bool,
        on: bool,
        adaptive: bool,
        motion: [f32; 4],
    ) -> Result<ID3D11Texture2D, String> {
        unsafe {
            let desc = D3D11_TEXTURE2D_DESC {
                Width: width,
                Height: height,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
                CPUAccessFlags: 0,
                MiscFlags: 0,
            };
            let mut texture: Option<ID3D11Texture2D> = None;
            device
                .CreateTexture2D(&desc, None, Some(&mut texture))
                .map_err(|e| format!("创建离屏折射目标失败: {e}"))?;
            let texture = texture.ok_or_else(|| "创建离屏折射目标失败: 空结果".to_string())?;
            let mut rtv: Option<ID3D11RenderTargetView> = None;
            device
                .CreateRenderTargetView(&texture, None, Some(&mut rtv))
                .map_err(|e| format!("创建离屏折射 RTV 失败: {e}"))?;
            let rtv = rtv.ok_or_else(|| "创建离屏折射 RTV 失败: 空结果".to_string())?;
            self.render_into_target(
                device,
                context,
                srv,
                &rtv,
                POINT { x: 0, y: 0 },
                width,
                height,
                px_scale,
                blur_percent,
                src_size,
                src_offset,
                src_scale,
                light_theme,
                on,
                adaptive,
                [0.0, 0.0, DEFAULT_LIGHT_DIR[0], DEFAULT_LIGHT_DIR[1]],
                motion,
            )?;
            Ok(texture)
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
        let worst = REFRACT_MAX_DP
            + CHROMATIC_SPREAD_DP * 0.5 * (1.0 + DISPERSION_RIM_GAIN)
            + BLUR_SUPPORT_SIGMAS * BLUR_MAX_SIGMA_DP;
        assert!(CAPTURE_PAD_DP >= worst);
        assert_eq!(capture_padding_px(1.0), 64);
        assert_eq!(capture_padding_px(1.25), 80);
        assert_eq!(capture_padding_px(1.5), 96);
    }

    #[test]
    fn dense_luma_grid_uses_two_by_two_taps_and_skips_occluders() {
        assert_eq!(GLYPH_GRID, (11, 9));
        assert_eq!(FOOTER_GRID, (9, 3));
        assert_eq!(LUMA_TAP, 2);
        assert_eq!(LUMA_STAGING_W, 22);
        assert_eq!(LUMA_STAGING_H, 30);

        // A taskbar thumbnail preview covering the lower-right corner of the
        // card hides only the cells inside its normalized rectangle.
        let occluders = [[0.55, 0.45, 0.96, 0.86]];
        assert!(sample_is_occluded(0.60, 0.50, &occluders));
        assert!(sample_is_occluded(0.95, 0.85, &occluders));
        assert!(!sample_is_occluded(0.20, 0.20, &occluders));
        assert!(!sample_is_occluded(0.60, 0.95, &occluders));
        assert!(!sample_is_occluded(0.50, 0.50, &[]));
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

    #[test]
    fn wcag_regions_drive_one_uniform_veil() {
        let black = BackdropLuma::uniform(0.0);
        let white = BackdropLuma::uniform(1.0);
        let limits = wcag_region_limits(true, true);
        assert!(
            limits.footer > limits.glyph,
            "footer needs the stricter limit"
        );
        assert!(limits.dot > limits.glyph);

        // Dark ink on black: the whole lens lifts to the strictest region
        // (the footer) and never exceeds the theme's maximum veil.
        let on_black = adaptive_scrim_alpha(true, true, &black);
        assert!(
            on_black > 0.30 && on_black <= LIGHT_ADAPT_MAX_ALPHA,
            "dark ink on black veil was {on_black}"
        );
        let lifted = on_black * LIGHT_ADAPT_TINT[1];
        assert!(
            lifted >= limits.footer - 0.01,
            "lifted luma {lifted} fell short of the footer limit {}",
            limits.footer
        );

        // Friendly pairings need no veil at all.
        assert_eq!(adaptive_scrim_alpha(true, true, &white), 0.0);
        assert_eq!(
            adaptive_scrim_alpha(false, true, &BackdropLuma::uniform(0.01)),
            0.0
        );

        // Light ink on white: the adaptive fallback veil is capped well below
        // full opacity; local text shadows carry the remaining contrast.
        let on_white = adaptive_scrim_alpha(false, true, &white);
        assert!(
            on_white > 0.45 && on_white <= DARK_ADAPT_MAX_ALPHA,
            "light ink on white veil was {on_white}"
        );

        // The worst sample in a region decides, not the mean: a half black /
        // half white backdrop needs the same veil as solid black for dark ink.
        let split = BackdropLuma::from_range(0.0, 1.0);
        let split_light = adaptive_scrim_alpha(true, true, &split);
        assert!(
            (split_light - on_black).abs() < 0.02,
            "split backdrop veil was {split_light}, solid black was {on_black}"
        );
        let split_dark = adaptive_scrim_alpha(false, true, &split);
        assert!((split_dark - on_white).abs() < 0.02);

        // A hostile patch under the footer alone still forces the whole-card
        // veil, even when the glyph and dot regions are calm.
        let mut mixed = BackdropLuma::uniform(0.95);
        mixed.footer = RegionLuma {
            min: 0.05,
            max: 0.95,
            median: 0.5,
            q25: 0.05,
            q75: 0.95,
        };
        let veil = adaptive_scrim_alpha(true, true, &mixed);
        assert!(
            veil > 0.25 && veil <= LIGHT_ADAPT_MAX_ALPHA,
            "footer drove veil {veil}"
        );

        // The displayed state changes the footer/dot palette and its limits.
        let off_limits = wcag_region_limits(true, false);
        assert!(off_limits.footer < limits.footer);

        // Non-finite samples sanitise to the whole 0..1 range instead of NaN.
        let nan = BackdropLuma {
            glyph: RegionLuma {
                min: f32::NAN,
                max: f32::NAN,
                median: f32::NAN,
                q25: f32::NAN,
                q75: f32::NAN,
            },
            footer: RegionLuma {
                min: 0.0,
                max: 1.0,
                median: 0.5,
                q25: 0.0,
                q75: 1.0,
            },
            dot: RegionLuma {
                min: 0.5,
                max: 0.5,
                median: 0.5,
                q25: 0.5,
                q75: 0.5,
            },
        };
        let alpha = adaptive_scrim_alpha(false, true, &nan);
        assert!(alpha.is_finite() && alpha <= DARK_ADAPT_MAX_ALPHA);
        assert!(linear_rgb_to_srgb([0.0, 0.214, 1.0])[2] > 0.99);
    }

    #[test]
    fn ink_choice_prefers_light_text_on_non_light_scenes() {
        let white = BackdropLuma::uniform(0.95);
        let black = BackdropLuma::uniform(0.015);
        // Only a clearly light scene gets black lettering, regardless of theme.
        assert!(choose_dark_ink(&white, false, true));
        assert!(choose_dark_ink(&white, true, true));
        assert!(!choose_dark_ink(&black, true, true));
        assert!(!choose_dark_ink(&black, false, true));

        // Dim scenes keep light ink; bright scenes switch to dark ink.
        let dim = BackdropLuma::uniform(0.10);
        assert!(!choose_dark_ink(&dim, true, true));
        assert!(!choose_dark_ink(&dim, false, true));
        let bright = BackdropLuma::uniform(0.40);
        assert!(choose_dark_ink(&bright, false, false));

        // Near the tie point hysteresis keeps the previous polarity instead
        // of flickering on a mixed scene.
        let mut band = BackdropLuma::uniform(0.19);
        let (dark, light) = candidate_scores(&band, true);
        assert!(dark > light && dark < light * (1.0 + INK_CONTRAST_HYSTERESIS));
        assert!(!choose_dark_ink_tracked(&band, false, true, None));
        assert!(choose_dark_ink_tracked(&band, false, true, Some(true)));
        assert!(!choose_dark_ink_tracked(&band, false, true, Some(false)));

        // A mixed backdrop is judged on its worst quarter: a dark patch under
        // the glyph (q25) makes dark ink unsafe even when the median is bright
        // (q75 high), so the safer light ink wins.
        band.glyph = RegionLuma {
            min: 0.02,
            max: 0.60,
            median: 0.30,
            q25: 0.02,
            q75: 0.45,
        };
        assert!(!choose_dark_ink(&band, true, true));
        // Conversely a bright worst quarter keeps dark ink on a speckled dark
        // backdrop where the median would have looked dim.
        band.glyph = RegionLuma {
            min: 0.05,
            max: 0.95,
            median: 0.32,
            q25: 0.45,
            q75: 0.80,
        };
        assert!(choose_dark_ink(&band, false, false));

        // A taskbar thumbnail preview overlapping part of the card darkens
        // only a minority of the glyph/footer samples: min drops, but the
        // lower median stays bright, so dark ink must be kept instead of
        // flipping white lettering onto the white backdrop.
        let mut partially_occluded = BackdropLuma::uniform(0.95);
        partially_occluded.glyph = RegionLuma {
            min: 0.037,
            max: 1.0,
            median: 1.0,
            q25: 1.0,
            q75: 1.0,
        };
        partially_occluded.footer = RegionLuma {
            min: 0.024,
            max: 1.0,
            median: 1.0,
            q25: 1.0,
            q75: 1.0,
        };
        assert!(choose_dark_ink(&partially_occluded, true, true));
        assert!(choose_dark_ink_tracked(
            &partially_occluded,
            true,
            true,
            Some(true)
        ));

        // Real logged scene while a dark taskbar preview overlaps the card:
        // the glyph median stays bright (0.523) while the footer gets covered
        // (median 0.178); the main lettering still needs dark ink.
        let mut preview_scene = BackdropLuma::uniform(0.888);
        preview_scene.glyph = RegionLuma {
            min: 0.082,
            max: 0.888,
            median: 0.523,
            q25: 0.40,
            q75: 0.72,
        };
        preview_scene.footer = RegionLuma {
            min: 0.078,
            max: 0.651,
            median: 0.178,
            q25: 0.10,
            q75: 0.30,
        };
        assert!(choose_dark_ink(&preview_scene, true, true));
        assert!(choose_dark_ink_tracked(
            &preview_scene,
            true,
            true,
            Some(true)
        ));

        // A preview covering most of the footer row must not veto dark ink
        // while the large glyph remains on a bright backdrop.
        let mut footer_covered = BackdropLuma::uniform(0.95);
        footer_covered.footer = RegionLuma {
            min: 0.024,
            max: 1.0,
            median: 0.03,
            q25: 0.03,
            q75: 0.03,
        };
        assert!(choose_dark_ink(&footer_covered, true, true));
        assert!(choose_dark_ink_tracked(
            &footer_covered,
            true,
            true,
            Some(true)
        ));

        // Once a preview covers most of the main glyph region itself the
        // lower median turns dark and the card conservatively returns to
        // light ink.
        let mut glyph_covered = BackdropLuma::uniform(0.95);
        glyph_covered.glyph = RegionLuma {
            min: 0.024,
            max: 1.0,
            median: 0.03,
            q25: 0.03,
            q75: 0.03,
        };
        assert!(!choose_dark_ink(&glyph_covered, true, true));
        assert!(!choose_dark_ink_tracked(
            &glyph_covered,
            true,
            true,
            Some(true)
        ));

        // A dark occluder over the status-dot corner (for example the dark
        // header of a taskbar thumbnail preview overlapping the top-right of
        // the card) must not flip bright text regions to light ink, which
        // made white lettering vanish on a white backdrop.
        let mut occluded_corner = BackdropLuma::uniform(0.95);
        occluded_corner.dot = RegionLuma {
            min: 0.038,
            max: 0.043,
            median: 0.04,
            q25: 0.038,
            q75: 0.043,
        };
        assert!(choose_dark_ink(&occluded_corner, true, true));
        assert!(choose_dark_ink_tracked(
            &occluded_corner,
            true,
            true,
            Some(true)
        ));

        // Split black/white backgrounds also keep light ink + dark shadow.
        let split = BackdropLuma::from_range(0.0, 1.0);
        assert!(!choose_dark_ink(&split, true, true));
        assert!(!choose_dark_ink(&split, false, true));
    }

    #[test]
    fn region_summary_uses_lower_median_for_majority_brightness() {
        // 11x9 glyph grid: 80 bright visible samples and 19 dark occluder
        // samples that were not skipped.
        let mut glyph = vec![1.0_f32; (GLYPH_GRID.0 * GLYPH_GRID.1) as usize - 19];
        glyph.extend([0.037_f32; 19]);
        let glyph = summarize_region(glyph);
        assert_eq!(glyph.min, 0.037);
        assert_eq!(glyph.max, 1.0);
        assert_eq!(glyph.median, 1.0);
        assert_eq!(glyph.q25, 1.0);
        assert_eq!(glyph.q75, 1.0);

        // 9x3 footer grid: 18 bright visible samples and 9 dark occluder
        // samples that were not skipped.
        let mut footer = vec![1.0_f32; (FOOTER_GRID.0 * FOOTER_GRID.1) as usize - 9];
        footer.extend([0.024_f32; 9]);
        let footer = summarize_region(footer);
        assert_eq!(footer.min, 0.024);
        assert_eq!(footer.max, 1.0);
        assert_eq!(footer.median, 1.0);
        // 9 of 27 footer samples are dark, so the worst quarter includes one.
        assert_eq!(footer.q25, 0.024);
        assert_eq!(footer.q75, 1.0);

        // An even split is not a bright background: the lower median is dark.
        let mut split = vec![1.0_f32; 10];
        split.extend([0.01_f32; 10]);
        let split = summarize_region(split);
        assert_eq!(split.min, 0.01);
        assert_eq!(split.max, 1.0);
        assert_eq!(split.median, 0.01);
        assert_eq!(split.q25, 0.01);
        assert_eq!(split.q75, 1.0);
    }

    #[test]
    fn blur_crop_rect_tracks_card_and_clamps_to_frame() {
        // Whole-window frame: the blur crop is the card plus the old 64 px
        // padding, not the entire window.
        let (origin, w, h) = blur_crop_rect(180, 140, 1.0, (1280, 720), (500.0, 300.0), (1.0, 1.0));
        assert_eq!(origin, [436.0, 236.0]);
        assert_eq!((w, h), (308, 268));

        // Near the window edge the crop clamps asymmetrically, keeping the card.
        let (origin, w, h) = blur_crop_rect(180, 140, 1.0, (1280, 720), (10.0, 12.0), (1.0, 1.0));
        assert_eq!(origin, [0.0, 0.0]);
        assert_eq!((w, h), (254, 216));

        // Fractional DPI scaling maps the padding and card into frame texels.
        let (origin, w, h) =
            blur_crop_rect(225, 175, 1.25, (1600, 900), (400.0, 300.0), (1.0, 1.0));
        assert_eq!(origin, [320.0, 220.0]);
        assert_eq!((w, h), (385, 335));
    }

    mod gpu {
        use super::*;
        use windows::Win32::Graphics::Direct3D::{
            D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP, D3D_FEATURE_LEVEL_10_0,
            D3D_FEATURE_LEVEL_11_0,
        };
        use windows::Win32::Graphics::Direct3D11::{
            D3D11CreateDevice, D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            D3D11_MAP_READ, D3D11_SDK_VERSION, D3D11_SUBRESOURCE_DATA, D3D11_USAGE_IMMUTABLE,
            D3D11_USAGE_STAGING,
        };
        use windows::Win32::Graphics::Dxgi::IDXGIAdapter;

        const W: u32 = 180;
        const H: u32 = 140;
        const SRC_W: u32 = 308;
        const SRC_H: u32 = 268;
        const PAD: u32 = 64;
        const BG: [u8; 3] = [10, 20, 36];

        struct Image {
            pixels: Vec<[u8; 4]>,
        }

        impl Image {
            fn pixel(&self, x: u32, y: u32) -> [u8; 4] {
                self.pixels[(y * W + x) as usize]
            }

            fn rgb(&self, x: u32, y: u32) -> [u8; 3] {
                let p = self.pixel(x, y);
                [p[0], p[1], p[2]]
            }

            fn luma(&self, x: u32, y: u32) -> f32 {
                linear_luma(self.rgb(x, y))
            }
        }

        fn channel_to_linear(c: u8) -> f32 {
            let c = c as f32 / 255.0;
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        }

        fn linear_luma(rgb: [u8; 3]) -> f32 {
            0.2126 * channel_to_linear(rgb[0])
                + 0.7152 * channel_to_linear(rgb[1])
                + 0.0722 * channel_to_linear(rgb[2])
        }

        struct Gpu {
            device: ID3D11Device,
            context: ID3D11DeviceContext,
            pipeline: RefractionPipeline,
        }

        impl Gpu {
            fn new() -> Self {
                let levels = [D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_10_0];
                let mut last_error = String::new();
                let mut found = None;
                for driver in [D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP] {
                    let mut device: Option<ID3D11Device> = None;
                    let mut context: Option<ID3D11DeviceContext> = None;
                    let result = unsafe {
                        D3D11CreateDevice(
                            None::<&IDXGIAdapter>,
                            driver,
                            windows::Win32::Foundation::HMODULE::default(),
                            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                            Some(&levels),
                            D3D11_SDK_VERSION,
                            Some(&mut device),
                            None,
                            Some(&mut context),
                        )
                    };
                    match (result, device, context) {
                        (Ok(()), Some(device), Some(context)) => {
                            found = Some((device, context));
                            break;
                        }
                        (Err(e), _, _) => last_error = e.to_string(),
                        _ => last_error = "D3D11CreateDevice 未返回设备".to_string(),
                    }
                }
                let (device, context) = found.unwrap_or_else(|| {
                    panic!("GPU 像素测试无法创建 D3D11 设备: {last_error}");
                });
                let pipeline = RefractionPipeline::new(&device)
                    .expect("测试 FXC 应能编译新版折射/模糊/自适应着色器");
                Self {
                    device,
                    context,
                    pipeline,
                }
            }

            fn source<F: Fn(u32, u32) -> [u8; 3]>(&self, paint: F) -> ID3D11ShaderResourceView {
                let mut bytes = Vec::with_capacity((SRC_W * SRC_H * 4) as usize);
                for y in 0..SRC_H {
                    for x in 0..SRC_W {
                        let [r, g, b] = paint(x, y);
                        bytes.extend_from_slice(&[b, g, r, 255]);
                    }
                }
                let data = D3D11_SUBRESOURCE_DATA {
                    pSysMem: bytes.as_ptr() as *const c_void,
                    SysMemPitch: SRC_W * 4,
                    SysMemSlicePitch: SRC_W * SRC_H * 4,
                };
                let desc = D3D11_TEXTURE2D_DESC {
                    Width: SRC_W,
                    Height: SRC_H,
                    MipLevels: 1,
                    ArraySize: 1,
                    Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    SampleDesc: DXGI_SAMPLE_DESC {
                        Count: 1,
                        Quality: 0,
                    },
                    Usage: D3D11_USAGE_IMMUTABLE,
                    BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
                    CPUAccessFlags: 0,
                    MiscFlags: 0,
                };
                let mut texture: Option<ID3D11Texture2D> = None;
                unsafe {
                    self.device
                        .CreateTexture2D(&desc, Some(&data), Some(&mut texture))
                        .expect("创建合成背景纹理失败");
                    let mut srv: Option<ID3D11ShaderResourceView> = None;
                    self.device
                        .CreateShaderResourceView(texture.as_ref().unwrap(), None, Some(&mut srv))
                        .expect("创建合成背景 SRV 失败");
                    srv.unwrap()
                }
            }

            fn render(
                &self,
                srv: &ID3D11ShaderResourceView,
                blur_percent: u32,
                light_theme: bool,
            ) -> Image {
                self.render_with(srv, blur_percent, light_theme, true)
            }

            /// Geometry probes opt out of the adaptive veil so pixel
            /// coordinates can be measured without theme-driven tint.
            fn render_raw(
                &self,
                srv: &ID3D11ShaderResourceView,
                blur_percent: u32,
                light_theme: bool,
            ) -> Image {
                self.render_with(srv, blur_percent, light_theme, false)
            }

            fn render_with(
                &self,
                srv: &ID3D11ShaderResourceView,
                blur_percent: u32,
                light_theme: bool,
                adaptive: bool,
            ) -> Image {
                self.render_ex(srv, blur_percent, light_theme, adaptive, [0.0; 4])
            }

            #[allow(clippy::too_many_arguments)]
            fn render_ex(
                &self,
                srv: &ID3D11ShaderResourceView,
                blur_percent: u32,
                light_theme: bool,
                adaptive: bool,
                motion: [f32; 4],
            ) -> Image {
                let rendered = self
                    .pipeline
                    .render_offscreen_ex(
                        &self.device,
                        &self.context,
                        srv,
                        W,
                        H,
                        1.0,
                        blur_percent,
                        (SRC_W, SRC_H),
                        (PAD as f32, PAD as f32),
                        (1.0, 1.0),
                        light_theme,
                        true,
                        adaptive,
                        motion,
                    )
                    .expect("GPU 折射管线渲染失败");
                unsafe {
                    let desc = D3D11_TEXTURE2D_DESC {
                        Width: W,
                        Height: H,
                        MipLevels: 1,
                        ArraySize: 1,
                        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                        SampleDesc: DXGI_SAMPLE_DESC {
                            Count: 1,
                            Quality: 0,
                        },
                        Usage: D3D11_USAGE_STAGING,
                        BindFlags: 0,
                        CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                        MiscFlags: 0,
                    };
                    let mut staging: Option<ID3D11Texture2D> = None;
                    self.device
                        .CreateTexture2D(&desc, None, Some(&mut staging))
                        .expect("创建 CPU 回读纹理失败");
                    let staging = staging.unwrap();
                    self.context.CopyResource(&staging, &rendered);
                    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
                    self.context
                        .Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                        .expect("映射 CPU 回读纹理失败");
                    let mut pixels = Vec::with_capacity((W * H) as usize);
                    for y in 0..H {
                        let row =
                            (mapped.pData as *const u8).add(y as usize * mapped.RowPitch as usize);
                        for x in 0..W {
                            let p = row.add(x as usize * 4);
                            pixels.push([*p.add(2), *p.add(1), *p, *p.add(3)]);
                        }
                    }
                    self.context.Unmap(&staging, 0);
                    Image { pixels }
                }
            }
        }

        fn padded_source<F: Fn(u32, u32) -> [u8; 3] + Copy>(
            paint: F,
        ) -> impl Fn(u32, u32) -> [u8; 3] {
            move |x, y| {
                if (PAD..PAD + W).contains(&x) && (PAD..PAD + H).contains(&y) {
                    paint(x - PAD, y - PAD)
                } else {
                    BG
                }
            }
        }

        #[test]
        fn gpu_center_is_stable_and_straight_rim_refracts() {
            let gpu = Gpu::new();
            // This pattern also paints the capture padding outside the card so
            // the rim has real content to pull inward.
            let srv = gpu.source(|x, _| {
                let local_x = x as i32 - PAD as i32;
                if local_x == 90 || local_x == 188 {
                    [255, 255, 255]
                } else {
                    BG
                }
            });
            let image = gpu.render_raw(&srv, 0, false);

            // A stripe directly behind the middle stays put. The second stripe
            // sits eight pixels outside the right silhouette; the lens pulls it
            // inward and it first appears around x=178 at the nominal 10px rim
            // displacement (10dp at scale 1).
            let center_peak = (80..101)
                .max_by(|a, b| image.luma(*a, 70).total_cmp(&image.luma(*b, 70)))
                .unwrap();
            assert!(
                (89..=91).contains(&center_peak),
                "centre stripe moved to x={center_peak}"
            );
            let rim_peak = (160..180)
                .max_by(|a, b| image.luma(*a, 70).total_cmp(&image.luma(*b, 70)))
                .unwrap();
            let rim_luma = image.luma(rim_peak, 70);
            assert!(
                rim_luma > 0.40,
                "outside stripe was not refracted into the rim (peak {rim_luma} at x={rim_peak})"
            );
            assert!(
                (176..=179).contains(&rim_peak),
                "rim peak landed at x={rim_peak}, outside the expected reach"
            );
            // Just outside the card there must be no bright spill.
            assert!(image.luma(90, 70) > 0.8);
            assert_eq!(image.pixel(170, 70)[3], 255);
        }

        #[test]
        fn gpu_corner_follows_sdf_normal_without_radial_overdrive() {
            let gpu = Gpu::new();
            // Probe pixel (170, 13) sits just inside the top-right quadrant of
            // the n=5 superellipse. Its outward normal there points up-right,
            // so the curvature-boosted rim samples the marker at local
            // (179, 5). A straight side still has the base 10px reach.
            let blank = gpu.source(|_, _| BG);
            let baseline = gpu.render_raw(&blank, 0, false).luma(170, 13);
            let near = gpu.source(|x, y| {
                let lx = x as i32 - PAD as i32;
                let ly = y as i32 - PAD as i32;
                if lx == 179 && ly == 5 {
                    [255, 255, 255]
                } else {
                    BG
                }
            });
            let near_image = gpu.render_raw(&near, 0, false);
            let near_luma = near_image.luma(170, 13);
            // Enhanced dispersive separation at the curved rim nudges the red
            // and blue taps apart from green, so a single-pixel white marker
            // reads around 0.44 instead of a fully converged 0.5+.
            assert!(
                near_luma > baseline + 0.40,
                "corner arc did not reach its curvature-boosted sample (luma {near_luma}, baseline {baseline})"
            );

            // Beyond the boosted corner reach: this marker sits past the
            // normal's sample (which lands near local 179.5, 5.8) and must
            // remain unseen, so curvature never folds the sampled backdrop.
            let far = gpu.source(|x, y| {
                let lx = x as i32 - PAD as i32;
                let ly = y as i32 - PAD as i32;
                if lx == 182 && ly == 3 {
                    [255, 255, 255]
                } else {
                    BG
                }
            });
            let far_image = gpu.render_raw(&far, 0, false);
            let far_luma = far_image.luma(170, 13);
            assert!(
                far_luma < baseline + 0.03,
                "corner overbent past its nominal reach and sampled the far marker (luma {far_luma}, baseline {baseline})"
            );
        }

        #[test]
        fn gpu_adaptive_veil_handles_extremes_and_half_split() {
            let gpu = Gpu::new();
            let solid = |rgb: [u8; 3]| padded_source(move |_, _| rgb);

            // Light ink polarity on black: the whole lens lifts evenly so
            // pale ink stays readable without any glyph-shaped patches.
            let black = gpu.source(solid([0, 0, 0]));
            let lifted = gpu.render(&black, 0, true);
            let lifted_luma = lifted.luma(90, 55);
            assert!(
                (0.30..=0.45).contains(&lifted_luma),
                "light-on-black veil luma was {lifted_luma}"
            );
            let lifted_edge = lifted.luma(20, 50);
            let lifted_corner = lifted.luma(45, 35);
            assert!(
                (0.30..=0.45).contains(&lifted_edge) && (0.30..=0.45).contains(&lifted_corner),
                "adaptive veil must cover the lens uniformly: edge {lifted_edge}, inner {lifted_corner}"
            );
            let lifted_footer = lifted.luma(90, 105);
            assert!(
                (0.30..=0.45).contains(&lifted_footer),
                "lower lens fell outside the adaptive lift: luma {lifted_footer}"
            );

            // Dark ink on white needs no veil at all: clear glass stays clear.
            let white = gpu.source(solid([250, 250, 250]));
            let preserved = gpu.render(&white, 0, true);
            assert!(
                preserved.luma(90, 55) > 0.9,
                "bright backdrop was needlessly veiled: {}",
                preserved.luma(90, 55)
            );
            assert!(preserved.luma(20, 50) > 0.85);

            // Light ink polarity on white: the capped fallback veil deepens
            // evenly, leaving the glass clearer than the old near-opaque scrim.
            let quieted = gpu.render(&white, 0, false);
            let quiet_luma = quieted.luma(90, 55);
            assert!(
                (0.35..=0.62).contains(&quiet_luma),
                "dark-on-white veil luma was {quiet_luma}"
            );
            let clear_edge = quieted.luma(20, 50);
            assert!(
                clear_edge <= 0.68,
                "adaptive darkening left an uneven hot spot: edge luma {clear_edge}"
            );
            let quiet_dot = quieted.luma(162, 18);
            assert!(
                quiet_dot <= 0.68,
                "upper lens fell outside the adaptive quieting: luma {quiet_dot}"
            );

            // Light ink on a dark backdrop stays transparent-looking.
            let navy = gpu.source(solid([12, 18, 28]));
            let natural = gpu.render(&navy, 0, false);
            assert!(natural.luma(90, 55) < 0.03);
            assert!(natural.luma(20, 50) < 0.03);

            // Frosted mode keeps the original whole-card veil so a bright
            // backdrop cannot glare through behind pale text.
            let frosted_black = gpu.render(&black, 20, true);
            let frosted_edge = frosted_black.luma(20, 50);
            assert!(
                (0.30..=0.45).contains(&frosted_edge),
                "frosted glass lost its uniform readability veil: luma {frosted_edge}"
            );

            // Half black / half white exposes the contrast-aware variance path:
            // the dark half must still be lifted even though the mean is 0.5.
            let split = gpu.source(padded_source(|x, _| {
                if x < 90 {
                    [0, 0, 0]
                } else {
                    [250, 250, 250]
                }
            }));
            let split_light = gpu.render(&split, 0, true);
            assert!(
                split_light.luma(70, 55) >= 0.30,
                "dark half of split backdrop was not lifted: {}",
                split_light.luma(70, 55)
            );
            let split_dark = gpu.render(&split, 0, false);
            assert!(
                (0.35..=0.68).contains(&split_dark.luma(110, 55)),
                "bright half of split backdrop was not quieted: {}",
                split_dark.luma(110, 55)
            );
        }

        #[test]
        fn gpu_blur_reduces_fine_pattern_variance() {
            let gpu = Gpu::new();
            let stripes = gpu.source(padded_source(|x, _| {
                if (x / 3) % 2 == 0 {
                    [245, 245, 245]
                } else {
                    [18, 26, 40]
                }
            }));
            let variance = |image: &Image| {
                let samples: Vec<f32> = (20..160).map(|x| image.luma(x, 70)).collect();
                let mean = samples.iter().sum::<f32>() / samples.len() as f32;
                samples
                    .iter()
                    .map(|v| {
                        let d = v - mean;
                        d * d
                    })
                    .sum::<f32>()
                    / samples.len() as f32
            };
            let sharp = gpu.render(&stripes, 0, true);
            let frost = gpu.render(&stripes, 20, true);
            let dense = gpu.render(&stripes, 100, true);
            let (v0, v20, v100) = (variance(&sharp), variance(&frost), variance(&dense));
            assert!(v0 > 0.03, "sharp stripes should retain contrast: {v0}");
            assert!(
                v20 < v0 * 0.15,
                "default frost did not soften the pattern: {v20} vs {v0}"
            );
            assert!(
                v100 <= v20 + 0.0005,
                "maximum frost was less smooth than default: {v100} vs {v20}"
            );
        }

        #[test]
        fn gpu_frost_is_uniform_across_center_and_lens_rim() {
            let gpu = Gpu::new();
            let stripes = gpu.source(padded_source(|x, _| {
                if (x / 3) % 2 == 0 {
                    [245, 245, 245]
                } else {
                    [18, 26, 40]
                }
            }));
            let sharp = gpu.render_raw(&stripes, 0, false);
            let frost = gpu.render_raw(&stripes, 20, false);
            let variance = |image: &Image, start: u32, end: u32| {
                let samples: Vec<f32> = (start..end).map(|x| image.luma(x, 70)).collect();
                let mean = samples.iter().sum::<f32>() / samples.len() as f32;
                samples
                    .iter()
                    .map(|v| {
                        let d = v - mean;
                        d * d
                    })
                    .sum::<f32>()
                    / samples.len() as f32
            };
            let center_sharp = variance(&sharp, 60, 130);
            let center_frost = variance(&frost, 60, 130);
            let rim_sharp = variance(&sharp, 170, 179);
            let rim_frost = variance(&frost, 170, 179);
            let center_retained = center_frost / center_sharp;
            let rim_retained = rim_frost / rim_sharp;
            assert!(
                center_retained < 0.08,
                "center retained too much fine detail: {center_retained} ({center_frost} / {center_sharp})"
            );
            // The old clear rim kept roughly half of the original detail here.
            // Uniform frosted glass must smooth the outer band just as much as
            // the center, while the refraction bend remains active.
            assert!(
                rim_retained < 0.08,
                "rim is clearer than frosted glass should be: {rim_retained} ({rim_frost} / {rim_sharp})"
            );
        }

        #[test]
        fn gpu_motion_energy_brightens_rim_and_pulse_squeezes_lens() {
            let gpu = Gpu::new();
            let flat = gpu.source(padded_source(|_, _| [170, 170, 170]));
            let rest = gpu.render_ex(&flat, 0, false, false, [0.0; 4]);
            let energized = gpu.render_ex(&flat, 0, false, false, [0.0, 1.0, 0.0, 0.0]);
            // Probe just inside the top-left corner where the squircle normal
            // aligns with the default key light and the specular rim is strong.
            let rest_rim = rest.luma(12, 12);
            let energy_rim = energized.luma(12, 12);
            assert!(
                energy_rim > rest_rim + 0.01,
                "pointer energy did not brighten the key-lit rim: {rest_rim} -> {energy_rim}"
            );

            // The state-change pulse squeezes the edge lens: with a hard
            // outside stripe the refracted rim peak must move between the
            // rest pose and the squeeze/rebound frames.
            let stripes = gpu.source(padded_source(|x, _| {
                if (x / 3) % 2 == 0 {
                    [245, 245, 245]
                } else {
                    [18, 26, 40]
                }
            }));
            let rest_lens = gpu.render_ex(&stripes, 0, false, false, [0.0; 4]);
            let squeezed = gpu.render_ex(&stripes, 0, false, false, [0.8, 0.0, 0.0, 0.0]);
            let rebound = gpu.render_ex(&stripes, 0, false, false, [-0.4, 0.0, 0.0, 0.0]);
            let diff = |a: &Image, b: &Image| -> f32 {
                let mut max = 0.0_f32;
                for y in 0..H {
                    for x in 0..W {
                        let (pa, pb) = (a.pixel(x, y), b.pixel(x, y));
                        for c in 0..3 {
                            max = max.max((pa[c] as f32 - pb[c] as f32).abs());
                        }
                    }
                }
                max
            };
            assert!(
                diff(&rest_lens, &squeezed) > 8.0,
                "pulse squeeze did not change the lens output"
            );
            assert!(
                diff(&rest_lens, &rebound) > 4.0,
                "pulse rebound did not change the lens output"
            );
        }
    }
}
