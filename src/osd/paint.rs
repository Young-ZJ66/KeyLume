use std::mem::ManuallyDrop;

use windows::core::{w, Interface, PCWSTR};
use windows::Foundation::Numerics::{Matrix3x2, Vector2};
use windows::Win32::Foundation::POINT;
use windows::Win32::Graphics::Direct2D::Common::{
    ID2D1SimplifiedGeometrySink, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F,
    D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_END_CLOSED, D2D1_FILL_MODE_ALTERNATE,
    D2D1_FILL_MODE_WINDING, D2D1_GRADIENT_STOP, D2D1_PIXEL_FORMAT, D2D_RECT_F,
};
use windows::Win32::Graphics::Direct2D::{
    ID2D1Brush, ID2D1DeviceContext, ID2D1Factory, ID2D1Geometry, ID2D1GradientStopCollection,
    ID2D1Image, ID2D1LinearGradientBrush, ID2D1RenderTarget, ID2D1SolidColorBrush,
    ID2D1StrokeStyle, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
    D2D1_BITMAP_OPTIONS_TARGET, D2D1_BITMAP_PROPERTIES1, D2D1_ELLIPSE, D2D1_EXTEND_MODE_CLAMP,
    D2D1_GAMMA_2_2, D2D1_LAYER_OPTIONS1_NONE, D2D1_LAYER_PARAMETERS1,
    D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES, D2D1_PRIMITIVE_BLEND_COPY,
    D2D1_PRIMITIVE_BLEND_SOURCE_OVER,
};
use windows::Win32::Graphics::DirectComposition::IDCompositionSurface;
use windows::Win32::Graphics::DirectWrite::{
    IDWriteFactory, IDWriteFontCollection, IDWriteTextFormat, IDWriteTextLayout,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT,
    DWRITE_FONT_WEIGHT_REGULAR, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING,
    DWRITE_TEXT_METRICS, DWRITE_WORD_WRAPPING_NO_WRAP,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Dxgi::IDXGISurface;

use crate::i18n::{t, Lang};
use crate::input::LockKey;

pub struct PaintParams {
    pub scale: f32,
    pub light: bool,
    pub key: LockKey,
    pub on: bool,
    pub lang: Lang,
}

pub const SHADOW_PAD_X_DP: f32 = 8.0;
pub const SHADOW_PAD_TOP_DP: f32 = 6.0;
pub const SHADOW_PAD_BOTTOM_DP: f32 = 10.0;

pub fn surface_dims(scale: f32) -> (u32, u32) {
    let w = (180.0 + 2.0 * SHADOW_PAD_X_DP) * scale;
    let h = (140.0 + SHADOW_PAD_TOP_DP + SHADOW_PAD_BOTTOM_DP) * scale;
    (w.round().max(1.0) as u32, h.round().max(1.0) as u32)
}

/// Outer shadow strengths for the two ink banks. `light_theme` is the
/// dark-ink bank shown over bright backdrops; its opposite is the light-ink
/// bank shown over dark scenes, which gets a softer contact shadow.
pub fn shadow_alphas(light_theme: bool) -> (f32, f32) {
    if light_theme {
        (0.11, 0.15)
    } else {
        (0.065, 0.10)
    }
}

const ACCENT: (f32, f32, f32) = (
    0x4c as f32 / 255.0,
    0xc2 as f32 / 255.0,
    0xff as f32 / 255.0,
);

fn color(r: f32, g: f32, b: f32, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r, g, b, a }
}

fn rgba(r: u8, g: u8, b: u8, a: f32) -> D2D1_COLOR_F {
    color(r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0, a)
}

/// OSD lettering shared by the real Direct2D surfaces and the settings
/// preview. The on/off state uses opposite temperature poles: a cool azure
/// when on and a warm amber/bronze when off, so the state reads at a glance on
/// both the dark-ink and light-ink glass banks.
#[derive(Clone, Copy)]
pub struct TextColors {
    pub glyph: D2D1_COLOR_F,
    pub title: D2D1_COLOR_F,
    pub state: D2D1_COLOR_F,
}

pub fn text_colors(light: bool, on: bool) -> TextColors {
    let glyph = if light {
        rgba(3, 13, 22, 1.0)
    } else {
        rgba(255, 255, 255, 0.98)
    };
    let title = glyph;
    let state = if on {
        if light {
            rgba(0, 56, 118, 1.0)
        } else {
            rgba(143, 216, 255, 1.0)
        }
    } else if light {
        rgba(88, 42, 12, 1.0)
    } else {
        rgba(255, 191, 128, 1.0)
    };
    TextColors {
        glyph,
        title,
        state,
    }
}

/// Colors of the status bead in the top-right corner. The lit core follows
/// the same contrast budget as the lettering: cool azure when on, and a dim
/// warm standby amber when off, matching the state text polarity.
#[derive(Clone, Copy)]
pub struct DotPalette {
    pub core: D2D1_COLOR_F,
    pub halo: D2D1_COLOR_F,
    pub glow: D2D1_COLOR_F,
    pub glint: D2D1_COLOR_F,
}

pub fn dot_palette(light: bool, on: bool) -> DotPalette {
    if on {
        DotPalette {
            core: if light {
                rgba(0, 56, 118, 1.0)
            } else {
                color(ACCENT.0, ACCENT.1, ACCENT.2, 1.0)
            },
            halo: color(ACCENT.0, ACCENT.1, ACCENT.2, 0.13),
            glow: color(ACCENT.0, ACCENT.1, ACCENT.2, 0.16),
            glint: rgba(255, 255, 255, if light { 0.46 } else { 0.52 }),
        }
    } else {
        let core = if light {
            rgba(98, 54, 24, 0.64)
        } else {
            rgba(255, 196, 140, 0.64)
        };
        DotPalette {
            core,
            halo: core,
            glow: core,
            glint: core,
        }
    }
}

unsafe fn solid(ctx: &ID2D1DeviceContext, c: D2D1_COLOR_F) -> Result<ID2D1SolidColorBrush, String> {
    ctx.CreateSolidColorBrush(&c, None)
        .map_err(|e| e.to_string())
}

/// Draws text as a single clean glyph pass: neither ink polarity gets a glow,
/// stroke or feathered halo, which would read as a gray smudge on real glass.
unsafe fn draw_text_protected(
    ctx: &ID2D1DeviceContext,
    layout: &IDWriteTextLayout,
    origin: Vector2,
    ink: D2D1_COLOR_F,
) -> Result<(), String> {
    let brush = solid(ctx, ink)?;
    ctx.DrawTextLayout(
        origin,
        layout,
        &brush,
        windows::Win32::Graphics::Direct2D::D2D1_DRAW_TEXT_OPTIONS_NONE,
    );
    Ok(())
}

unsafe fn gradient_stops(
    ctx: &ID2D1DeviceContext,
    stops: &[(f32, D2D1_COLOR_F)],
) -> Result<ID2D1GradientStopCollection, String> {
    let gs: Vec<D2D1_GRADIENT_STOP> = stops
        .iter()
        .map(|(p, c)| D2D1_GRADIENT_STOP {
            position: *p,
            color: *c,
        })
        .collect();
    let render_target: &ID2D1RenderTarget = ctx;
    render_target
        .CreateGradientStopCollection(&gs, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)
        .map_err(|e| e.to_string())
}

unsafe fn linear_brush(
    ctx: &ID2D1DeviceContext,
    start: Vector2,
    end: Vector2,
    stops: &[(f32, D2D1_COLOR_F)],
) -> Result<ID2D1LinearGradientBrush, String> {
    let collection = gradient_stops(ctx, stops)?;
    let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
        startPoint: start,
        endPoint: end,
    };
    ctx.CreateLinearGradientBrush(&props, None, &collection)
        .map_err(|e| e.to_string())
}

fn text_format(
    dwrite: &IDWriteFactory,
    family: PCWSTR,
    weight: DWRITE_FONT_WEIGHT,
    size: f32,
    align: DWRITE_TEXT_ALIGNMENT,
    valign: windows::Win32::Graphics::DirectWrite::DWRITE_PARAGRAPH_ALIGNMENT,
    locale: PCWSTR,
) -> Result<IDWriteTextFormat, String> {
    unsafe {
        let format = dwrite
            .CreateTextFormat(
                family,
                None::<&IDWriteFontCollection>,
                weight,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size,
                locale,
            )
            .map_err(|e| e.to_string())?;
        format.SetTextAlignment(align).map_err(|e| e.to_string())?;
        format
            .SetParagraphAlignment(valign)
            .map_err(|e| e.to_string())?;
        format
            .SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)
            .map_err(|e| e.to_string())?;
        Ok(format)
    }
}

fn make_layout(
    dwrite: &IDWriteFactory,
    format: &IDWriteTextFormat,
    text: &str,
    max_w: f32,
    max_h: f32,
) -> Result<IDWriteTextLayout, String> {
    let wide: Vec<u16> = text.encode_utf16().collect();
    unsafe {
        dwrite
            .CreateTextLayout(&wide, format, max_w, max_h)
            .map_err(|e| e.to_string())
    }
}

fn layout_width(layout: &IDWriteTextLayout) -> f32 {
    unsafe {
        let mut metrics = DWRITE_TEXT_METRICS::default();
        if layout.GetMetrics(&mut metrics).is_ok() {
            metrics.widthIncludingTrailingWhitespace
        } else {
            metrics.width
        }
    }
}

/// Draw one lock-key state into a DirectComposition surface.
///
/// The surface is rendered in physical pixels at 96 DIPs so every coordinate
/// and font size below is multiplied by `scale` (DPI factor × user scale).
///
/// # Safety
/// `surface` must belong to the DirectComposition device that owns `ctx`'s
/// target, and no other draw session may be active on it.
pub unsafe fn paint_surface(
    surface: &IDCompositionSurface,
    ctx: &ID2D1DeviceContext,
    dwrite: &IDWriteFactory,
    params: &PaintParams,
) -> Result<(), String> {
    let mut offset = POINT::default();
    let dxgi_surface: IDXGISurface = surface
        .BeginDraw(None, &mut offset)
        .map_err(|e| format!("BeginDraw 失败: {e}"))?;

    let bitmap_props = D2D1_BITMAP_PROPERTIES1 {
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
        },
        dpiX: 96.0,
        dpiY: 96.0,
        bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
        colorContext: ManuallyDrop::new(None),
    };
    let bitmap = ctx
        .CreateBitmapFromDxgiSurface(&dxgi_surface, Some(&bitmap_props))
        .map_err(|e| format!("创建 D2D 位图失败: {e}"))?;
    let bitmap_image: ID2D1Image = bitmap.cast().map_err(|e| format!("位图转换失败: {e}"))?;

    ctx.SetTarget(&bitmap_image);
    ctx.SetDpi(96.0, 96.0);
    ctx.BeginDraw();
    // DirectComposition may hand back a shared atlas; the drawable region
    // starts at `offset`, so translate into surface-local coordinates.
    let translation = Matrix3x2::translation(offset.x as f32, offset.y as f32);
    ctx.SetTransform(&translation);

    let s = params.scale;
    let (win_w, win_h) = surface_dims(s);
    let full = D2D_RECT_F {
        left: 0.0,
        top: 0.0,
        right: win_w as f32,
        bottom: win_h as f32,
    };
    // Erase only our own atlas region (copies transparent pixels), never the
    // whole shared atlas.
    ctx.SetPrimitiveBlend(D2D1_PRIMITIVE_BLEND_COPY);
    ctx.FillRectangle(&full, &solid(ctx, color(0.0, 0.0, 0.0, 0.0))?);
    ctx.SetPrimitiveBlend(D2D1_PRIMITIVE_BLEND_SOURCE_OVER);

    // Shadow margin: draw the card at its inset origin so the outer shadows
    // can paint in the surrounding transparent padding.
    let card_translation = Matrix3x2::translation(
        offset.x as f32 + SHADOW_PAD_X_DP * s,
        offset.y as f32 + SHADOW_PAD_TOP_DP * s,
    );
    ctx.SetTransform(&card_translation);
    let result = paint_card(ctx, dwrite, params);

    let end_result = ctx.EndDraw(None, None);
    let surface_end = surface.EndDraw();
    ctx.SetTarget(None::<&ID2D1Image>);
    let identity = Matrix3x2::identity();
    ctx.SetTransform(&identity);
    result?;
    end_result.map_err(|e| format!("EndDraw 失败: {e}"))?;
    surface_end.map_err(|e| format!("Surface EndDraw 失败: {e}"))?;
    Ok(())
}

/// Builds a continuous-curvature superellipse path (|x/a|^5 + |y/b|^5 = 1)
/// matching the refraction shader's silhouette so the vector surfaces and
/// the live glass share one shape.
unsafe fn superellipse_geometry(
    factory: &ID2D1Factory,
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
    samples: usize,
) -> Result<ID2D1Geometry, String> {
    let count = samples.max(8);
    let path = factory
        .CreatePathGeometry()
        .map_err(|e| format!("创建圆角几何失败: {e}"))?;
    let sink = path.Open().map_err(|e| format!("打开圆角几何失败: {e}"))?;
    let simplified: ID2D1SimplifiedGeometrySink = sink
        .cast()
        .map_err(|e| format!("转换几何 Sink 失败: {e}"))?;
    simplified.SetFillMode(D2D1_FILL_MODE_WINDING);
    let cx = (left + right) * 0.5;
    let cy = (top + bottom) * 0.5;
    let ax = (right - left) * 0.5;
    let ay = (bottom - top) * 0.5;
    let exponent = 2.0 / 5.0;
    let mut points = Vec::with_capacity(count);
    for i in 0..count {
        let theta = std::f32::consts::TAU * i as f32 / count as f32;
        let c = theta.cos();
        let s = theta.sin();
        points.push(Vector2 {
            x: cx + ax * c.signum() * c.abs().powf(exponent),
            y: cy + ay * s.signum() * s.abs().powf(exponent),
        });
    }
    simplified.BeginFigure(points[0], D2D1_FIGURE_BEGIN_FILLED);
    simplified.AddLines(&points[1..]);
    simplified.EndFigure(D2D1_FIGURE_END_CLOSED);
    simplified
        .Close()
        .map_err(|e| format!("闭合圆角几何失败: {e}"))?;
    path.cast::<ID2D1Geometry>()
        .map_err(|e| format!("圆角几何类型转换失败: {e}"))
}

#[allow(clippy::too_many_arguments)]
unsafe fn draw_soft_shadow(
    factory: &ID2D1Factory,
    ctx: &ID2D1DeviceContext,
    card_w: f32,
    card_h: f32,
    offset_y: f32,
    spread: f32,
    blur: f32,
    alpha: f32,
) -> Result<(), String> {
    const LAYERS: usize = 18;
    let layer_alpha = 1.0 - (1.0 - alpha).powf(1.0 / LAYERS as f32);
    let sw = (card_w + 2.0 * spread).max(1.0);
    let sh = (card_h + 2.0 * spread).max(1.0);
    let base_left = (card_w - sw) / 2.0;
    let base_top = (card_h - sh) / 2.0 + offset_y;
    let brush = solid(ctx, color(0.0, 0.0, 0.0, layer_alpha))?;
    for k in 0..LAYERS {
        let t = (k as f32 + 0.5) / LAYERS as f32;
        let e = blur * (1.0 - t).powf(1.35);
        let geometry = superellipse_geometry(
            factory,
            base_left - e,
            base_top - e,
            base_left + sw + e,
            base_top + sh + e,
            72,
        )?;
        ctx.FillGeometry(&geometry, &brush, None::<&ID2D1Brush>);
    }
    Ok(())
}

/// Paints the full OSD card (outer shadow, glass face, status dot, glyph and
/// meta text) at the current Direct2D transform origin. Shared by the real
/// DComp card surfaces and the settings page's live preview.
///
/// # Safety
/// `ctx` must hold a writable Direct2D target and no other draw session may
/// be active on it.
pub unsafe fn paint_card(
    ctx: &ID2D1DeviceContext,
    dwrite: &IDWriteFactory,
    params: &PaintParams,
) -> Result<(), String> {
    let s = params.scale;
    let w = 180.0 * s;
    let h = 140.0 * s;
    let light = params.light;
    let locale_w = crate::platform::wide_null(params.lang.code());
    let locale = PCWSTR(locale_w.as_ptr());
    let factory = ctx
        .GetFactory()
        .map_err(|e| format!("获取 D2D 工厂失败: {e}"))?;
    // Continuous-curvature silhouette, identical to the shader's superellipse.
    let card_geom = superellipse_geometry(&factory, 0.5, 0.5, w - 0.5, h - 0.5, 160)?;

    // Outer box-shadows painted only outside the rounded card silhouette.
    {
        let pad_x = SHADOW_PAD_X_DP * s;
        let pad_top = SHADOW_PAD_TOP_DP * s;
        let pad_bottom = SHADOW_PAD_BOTTOM_DP * s;
        let window_rect = D2D_RECT_F {
            left: -pad_x,
            top: -pad_top,
            right: w + pad_x,
            bottom: h + pad_bottom,
        };
        let win_geom = factory
            .CreateRectangleGeometry(&window_rect)
            .map_err(|e| format!("创建窗口几何失败: {e}"))?;
        let win_geom: ID2D1Geometry = win_geom.cast().map_err(|e| e.to_string())?;
        let group: ID2D1Geometry = factory
            .CreateGeometryGroup(
                D2D1_FILL_MODE_ALTERNATE,
                &[Some(win_geom), Some(card_geom.clone())],
            )
            .map_err(|e| format!("创建阴影裁剪几何失败: {e}"))?
            .cast()
            .map_err(|e| e.to_string())?;
        let layer = ctx
            .CreateLayer(None)
            .map_err(|e| format!("创建阴影图层失败: {e}"))?;
        let params = D2D1_LAYER_PARAMETERS1 {
            contentBounds: window_rect,
            geometricMask: ManuallyDrop::new(Some(group)),
            maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
            maskTransform: Matrix3x2::identity(),
            opacity: 1.0,
            opacityBrush: ManuallyDrop::new(None),
            layerOptions: D2D1_LAYER_OPTIONS1_NONE,
        };
        ctx.PushLayer(&params, &layer);
        // Subtle edge shadow so the glass reads as sitting above the backdrop.
        // The dark-ink bank (bright backdrops) keeps a defined contact shadow;
        // the light-ink bank (dark scenes) softens it so the glass does not
        // grow a heavy black halo on an already dark backdrop.
        let (wide_alpha, tight_alpha) = shadow_alphas(light);
        draw_soft_shadow(&factory, ctx, w, h, 3.0 * s, -s, 8.0 * s, wide_alpha)?;
        draw_soft_shadow(&factory, ctx, w, h, 1.0 * s, 0.0, 4.0 * s, tight_alpha)?;
        ctx.PopLayer();
    }

    // A thin neutral body lets the captured backdrop carry the material.
    ctx.FillGeometry(
        &card_geom,
        &solid(ctx, rgba(255, 255, 255, 0.025))?,
        None::<&ID2D1Brush>,
    );

    // Directional key light: a broad, very restrained sheen falls from the
    // upper-left face. It paints light on the glass itself, never sharpening
    // or unblurring the captured background.
    let key_sheen = linear_brush(
        ctx,
        Vector2 {
            x: 3.0 * s,
            y: 2.0 * s,
        },
        Vector2 {
            x: w * 0.72,
            y: h * 0.68,
        },
        &[
            (0.0, rgba(255, 255, 255, 0.072)),
            (0.26, rgba(255, 255, 255, 0.034)),
            (0.58, rgba(255, 255, 255, 0.012)),
            (1.0, rgba(255, 255, 255, 0.0)),
        ],
    )?;
    ctx.FillGeometry(&card_geom, &key_sheen, None::<&ID2D1Brush>);

    // The faint lower bounce stays on the last few DIPs so footer text never
    // loses contrast on dark glass over a bright backdrop.
    let bottom_bounce = linear_brush(
        ctx,
        Vector2 {
            x: 0.0,
            y: h - 5.0 * s,
        },
        Vector2 { x: 0.0, y: h },
        &[
            (0.0, rgba(255, 255, 255, 0.0)),
            (0.58, rgba(255, 255, 255, 0.024)),
            (1.0, rgba(255, 255, 255, 0.12)),
        ],
    )?;
    ctx.FillGeometry(&card_geom, &bottom_bounce, None::<&ID2D1Brush>);

    // Inner thickness: the lower-right bevel falls gently into shadow, making
    // the card read as a thick curved material instead of a flat transparent
    // rectangle. It is strongest only along the rounded edge.
    let thickness_shadow = linear_brush(
        ctx,
        Vector2 { x: 0.0, y: 0.0 },
        Vector2 { x: w, y: h },
        &[
            (0.0, rgba(0, 0, 0, 0.0)),
            (0.42, rgba(0, 0, 0, 0.0)),
            (0.72, rgba(0, 0, 0, 0.03)),
            (1.0, rgba(0, 0, 0, 0.105)),
        ],
    )?;
    let inset = 2.0 * s;
    let bevel = superellipse_geometry(&factory, inset, inset, w - inset, h - inset, 144)?;
    ctx.DrawGeometry(
        &bevel,
        &thickness_shadow,
        (2.2 * s).max(1.0),
        None::<&ID2D1StrokeStyle>,
    );

    // Directional specular rim: a bright cool key on the upper-left arc,
    // quieter sides, then a restrained tinted bounce on the lower-right.
    let bounce = if params.on {
        color(168.0 / 255.0, 222.0 / 255.0, 1.0, 0.20)
    } else {
        rgba(225, 235, 246, 0.17)
    };
    let rim = linear_brush(
        ctx,
        Vector2 { x: 0.0, y: 0.0 },
        Vector2 { x: w, y: h },
        &[
            (0.0, rgba(255, 255, 255, 0.56)),
            (0.12, rgba(255, 255, 255, 0.32)),
            (0.32, rgba(255, 255, 255, 0.13)),
            (0.58, rgba(255, 255, 255, 0.06)),
            (0.82, rgba(255, 255, 255, 0.085)),
            (1.0, bounce),
        ],
    )?;
    ctx.DrawGeometry(
        &card_geom,
        &rim,
        (1.05 * s).max(1.0),
        None::<&ID2D1StrokeStyle>,
    );

    // A second hairline just inside the key-lit corner gives the rim visible
    // depth without outlining the whole card or competing with the backdrop.
    let inner_spec = linear_brush(
        ctx,
        Vector2 { x: 0.0, y: 0.0 },
        Vector2 {
            x: w * 0.60,
            y: h * 0.56,
        },
        &[
            (0.0, rgba(255, 255, 255, 0.20)),
            (0.34, rgba(255, 255, 255, 0.06)),
            (0.78, rgba(255, 255, 255, 0.0)),
            (1.0, rgba(255, 255, 255, 0.0)),
        ],
    )?;
    ctx.DrawGeometry(
        &bevel,
        &inner_spec,
        (0.85 * s).max(0.75),
        None::<&ID2D1StrokeStyle>,
    );

    // Status indicator dot (top-right).
    let dot_center = Vector2 {
        x: w - 18.0 * s,
        y: 18.0 * s,
    };
    let dots = dot_palette(light, params.on);
    if params.on {
        let halo = D2D1_ELLIPSE {
            point: dot_center,
            radiusX: 7.0 * s,
            radiusY: 7.0 * s,
        };
        ctx.FillEllipse(&halo, &solid(ctx, dots.halo)?);
        let glow_ellipse = D2D1_ELLIPSE {
            point: dot_center,
            radiusX: 5.2 * s,
            radiusY: 5.2 * s,
        };
        ctx.FillEllipse(&glow_ellipse, &solid(ctx, dots.glow)?);
        let dot = D2D1_ELLIPSE {
            point: dot_center,
            radiusX: 3.0 * s,
            radiusY: 3.0 * s,
        };
        ctx.FillEllipse(&dot, &solid(ctx, dots.core)?);
        // A tiny upper-left glint makes the status bead feel like part of the
        // same lit glass material as the card.
        let glint = D2D1_ELLIPSE {
            point: Vector2 {
                x: dot_center.x - 0.85 * s,
                y: dot_center.y - 0.85 * s,
            },
            radiusX: 0.85 * s,
            radiusY: 0.85 * s,
        };
        ctx.FillEllipse(&glint, &solid(ctx, dots.glint)?);
    } else {
        let dot = D2D1_ELLIPSE {
            point: dot_center,
            radiusX: 3.0 * s,
            radiusY: 3.0 * s,
        };
        ctx.FillEllipse(&dot, &solid(ctx, dots.core)?);
    }

    // Main glyph.
    let glyph = match params.key {
        LockKey::Caps => {
            if params.on {
                "A"
            } else {
                "a"
            }
        }
        LockKey::Num => "1",
        LockKey::Scroll => "\u{21C5}",
    };
    let (glyph_family, glyph_size, glyph_weight) = match params.key {
        LockKey::Scroll => (w!("Segoe UI Symbol"), 52.0 * s, DWRITE_FONT_WEIGHT_REGULAR),
        _ => (
            w!("Segoe UI Variable Display"),
            62.0 * s,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
        ),
    };
    let glyph_fmt = text_format(
        dwrite,
        glyph_family,
        glyph_weight,
        glyph_size,
        DWRITE_TEXT_ALIGNMENT_CENTER,
        DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
        locale,
    )?;
    let glyph_layout = make_layout(dwrite, &glyph_fmt, glyph, w, 76.0 * s)?;
    let lettering = text_colors(light, params.on);
    let glyph_color = lettering.glyph;
    draw_text_protected(
        ctx,
        &glyph_layout,
        Vector2 {
            x: 0.0,
            y: 18.0 * s,
        },
        glyph_color,
    )?;

    // Meta row: key name + state, horizontally centered.
    let title = match params.key {
        LockKey::Caps => t(params.lang, "osd.title.caps"),
        LockKey::Num => t(params.lang, "osd.title.num"),
        LockKey::Scroll => t(params.lang, "osd.title.scroll"),
    };
    let state_text = if params.on {
        t(params.lang, "osd.state.on")
    } else {
        t(params.lang, "osd.state.off")
    };
    let ui_family = crate::platform::wide_null(params.lang.font_family());
    let ui_family = PCWSTR(ui_family.as_ptr());
    let title_fmt = text_format(
        dwrite,
        ui_family,
        DWRITE_FONT_WEIGHT_REGULAR,
        12.0 * s,
        DWRITE_TEXT_ALIGNMENT_LEADING,
        DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
        locale,
    )?;
    let state_fmt = text_format(
        dwrite,
        ui_family,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        12.0 * s,
        DWRITE_TEXT_ALIGNMENT_LEADING,
        DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
        locale,
    )?;
    let title_layout = make_layout(dwrite, &title_fmt, title, 160.0 * s, 20.0 * s)?;
    let state_layout = make_layout(dwrite, &state_fmt, state_text, 160.0 * s, 20.0 * s)?;
    let title_w = layout_width(&title_layout);
    let state_w = layout_width(&state_layout);
    let gap = 7.0 * s;
    let total = title_w + gap + state_w;
    let start_x = (w - total) / 2.0;
    let meta_y = 95.0 * s;

    let title_color = lettering.title;
    let state_color = lettering.state;

    draw_text_protected(
        ctx,
        &title_layout,
        Vector2 {
            x: start_x,
            y: meta_y,
        },
        title_color,
    )?;
    draw_text_protected(
        ctx,
        &state_layout,
        Vector2 {
            x: start_x + title_w + gap,
            y: meta_y,
        },
        state_color,
    )?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rgb_distance(a: D2D1_COLOR_F, b: D2D1_COLOR_F) -> f32 {
        ((a.r - b.r).powi(2) + (a.g - b.g).powi(2) + (a.b - b.b).powi(2)).sqrt()
    }

    #[test]
    fn on_and_off_state_colors_are_clearly_distinct_in_both_ink_banks() {
        for light in [true, false] {
            let on = text_colors(light, true).state;
            let off = text_colors(light, false).state;
            assert!(
                rgb_distance(on, off) > 0.35,
                "state colours are too close for light={light}"
            );
            assert!(on.b > on.r, "on state should stay in the cool azure pole");
            assert!(
                off.r > off.b,
                "off state should stay in the warm amber pole"
            );
        }
    }

    #[test]
    fn title_uses_the_same_ink_as_the_main_glyph() {
        for light in [true, false] {
            let colors = text_colors(light, true);
            assert_eq!(colors.title.r, colors.glyph.r);
            assert_eq!(colors.title.g, colors.glyph.g);
            assert_eq!(colors.title.b, colors.glyph.b);
            assert_eq!(colors.title.a, colors.glyph.a);
        }
    }

    #[test]
    fn shadows_soften_on_the_light_ink_bank() {
        let (wide_bright, tight_bright) = shadow_alphas(true);
        let (wide_dark, tight_dark) = shadow_alphas(false);
        assert!(wide_dark > 0.0 && tight_dark > 0.0);
        assert!(wide_dark < wide_bright);
        assert!(tight_dark < tight_bright);
    }
}
