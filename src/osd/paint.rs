use std::mem::ManuallyDrop;

use windows::core::{w, Interface, PCWSTR};
use windows::Foundation::Numerics::{Matrix3x2, Vector2};
use windows::Win32::Foundation::POINT;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_FILL_MODE_ALTERNATE, D2D1_GRADIENT_STOP,
    D2D1_PIXEL_FORMAT, D2D_RECT_F,
};
use windows::Win32::Graphics::Direct2D::{
    ID2D1DeviceContext, ID2D1Geometry, ID2D1GradientStopCollection, ID2D1Image,
    ID2D1LinearGradientBrush, ID2D1RadialGradientBrush, ID2D1RenderTarget, ID2D1SolidColorBrush,
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_BITMAP_OPTIONS_CANNOT_DRAW, D2D1_BITMAP_OPTIONS_TARGET,
    D2D1_BITMAP_PROPERTIES1, D2D1_ELLIPSE, D2D1_EXTEND_MODE_CLAMP, D2D1_GAMMA_2_2,
    D2D1_LAYER_OPTIONS1_NONE, D2D1_LAYER_PARAMETERS1, D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES,
    D2D1_PRIMITIVE_BLEND_COPY, D2D1_PRIMITIVE_BLEND_SOURCE_OVER,
    D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES, D2D1_ROUNDED_RECT,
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

pub const SHADOW_PAD_X_DP: f32 = 20.0;
pub const SHADOW_PAD_TOP_DP: f32 = 10.0;
pub const SHADOW_PAD_BOTTOM_DP: f32 = 36.0;

pub fn surface_dims(scale: f32) -> (u32, u32) {
    let w = (180.0 + 2.0 * SHADOW_PAD_X_DP) * scale;
    let h = (140.0 + SHADOW_PAD_TOP_DP + SHADOW_PAD_BOTTOM_DP) * scale;
    (w.round().max(1.0) as u32, h.round().max(1.0) as u32)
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

fn scale_alpha(c: D2D1_COLOR_F, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: c.r,
        g: c.g,
        b: c.b,
        a: c.a * a,
    }
}

unsafe fn solid(ctx: &ID2D1DeviceContext, c: D2D1_COLOR_F) -> Result<ID2D1SolidColorBrush, String> {
    ctx.CreateSolidColorBrush(&c, None)
        .map_err(|e| e.to_string())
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

unsafe fn radial_brush(
    ctx: &ID2D1DeviceContext,
    center: Vector2,
    radius_x: f32,
    radius_y: f32,
    stops: &[(f32, D2D1_COLOR_F)],
) -> Result<ID2D1RadialGradientBrush, String> {
    let collection = gradient_stops(ctx, stops)?;
    let props = D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
        center,
        gradientOriginOffset: Vector2 { x: 0.0, y: 0.0 },
        radiusX: radius_x,
        radiusY: radius_y,
    };
    ctx.CreateRadialGradientBrush(&props, None, &collection)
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
    let result = draw_card(ctx, dwrite, params);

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

#[allow(clippy::too_many_arguments)]
unsafe fn draw_soft_shadow(
    ctx: &ID2D1DeviceContext,
    card_w: f32,
    card_h: f32,
    card_radius: f32,
    offset_y: f32,
    spread: f32,
    blur: f32,
    alpha: f32,
) -> Result<(), String> {
    const LAYERS: usize = 18;
    let layer_alpha = 1.0 - (1.0 - alpha).powf(1.0 / LAYERS as f32);
    let sw = (card_w + 2.0 * spread).max(1.0);
    let sh = (card_h + 2.0 * spread).max(1.0);
    let sr = (card_radius + spread).max(0.0);
    let base_left = (card_w - sw) / 2.0;
    let base_top = (card_h - sh) / 2.0 + offset_y;
    let brush = solid(ctx, color(0.0, 0.0, 0.0, layer_alpha))?;
    for k in 0..LAYERS {
        let t = (k as f32 + 0.5) / LAYERS as f32;
        let e = blur * (1.0 - t).powf(1.35);
        let rr = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: base_left - e,
                top: base_top - e,
                right: base_left + sw + e,
                bottom: base_top + sh + e,
            },
            radiusX: sr + e,
            radiusY: sr + e,
        };
        ctx.FillRoundedRectangle(&rr, &brush);
    }
    Ok(())
}

unsafe fn draw_card(
    ctx: &ID2D1DeviceContext,
    dwrite: &IDWriteFactory,
    params: &PaintParams,
) -> Result<(), String> {
    let s = params.scale;
    let w = 180.0 * s;
    let h = 140.0 * s;
    let radius = 40.0 * s;
    let light = params.light;
    let locale_w = crate::platform::wide_null(params.lang.code());
    let locale = PCWSTR(locale_w.as_ptr());

    let card = D2D1_ROUNDED_RECT {
        rect: D2D_RECT_F {
            left: 0.5,
            top: 0.5,
            right: w - 0.5,
            bottom: h - 0.5,
        },
        radiusX: (radius - 0.5).max(0.0),
        radiusY: (radius - 0.5).max(0.0),
    };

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
        let factory = ctx
            .GetFactory()
            .map_err(|e| format!("获取 D2D 工厂失败: {e}"))?;
        let win_geom = factory
            .CreateRectangleGeometry(&window_rect)
            .map_err(|e| format!("创建窗口几何失败: {e}"))?;
        let card_geom = factory
            .CreateRoundedRectangleGeometry(&card)
            .map_err(|e| format!("创建卡片几何失败: {e}"))?;
        let win_geom: ID2D1Geometry = win_geom.cast().map_err(|e| e.to_string())?;
        let card_geom: ID2D1Geometry = card_geom.cast().map_err(|e| e.to_string())?;
        let group: ID2D1Geometry = factory
            .CreateGeometryGroup(D2D1_FILL_MODE_ALTERNATE, &[Some(win_geom), Some(card_geom)])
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
        // 0 16px 40px -12px rgba(0,0,0,0.45)
        draw_soft_shadow(ctx, w, h, radius, 16.0 * s, -12.0 * s, 40.0 * s, 0.45)?;
        // 0 2px 6px rgba(0,0,0,0.18)
        draw_soft_shadow(ctx, w, h, radius, 2.0 * s, 0.0, 6.0 * s, 0.18)?;
        ctx.PopLayer();
    }

    // Liquid glass surface derived from the Tailwind demo's CSS:
    // background rgba(255,255,255,0.03) over the live backdrop, a crisp top
    // inner highlight, a 1px inset ring and a soft bottom inner highlight.
    ctx.FillRoundedRectangle(&card, &solid(ctx, rgba(255, 255, 255, 0.03))?);

    let bottom_glow = linear_brush(
        ctx,
        Vector2 {
            x: 0.0,
            y: h - 5.0 * s,
        },
        Vector2 { x: 0.0, y: h },
        &[
            (0.0, rgba(255, 255, 255, 0.0)),
            (0.55, rgba(255, 255, 255, 0.06)),
            (1.0, rgba(255, 255, 255, 0.25)),
        ],
    )?;
    ctx.FillRoundedRectangle(&card, &bottom_glow);

    // box-shadow: inset 0 1px 0 rgba(255,255,255,.81),
    //             inset 0 0 0 1px rgba(255,255,255,.27),
    //             inset 0 -1px 1px rgba(255,255,255,.23)
    let rim = linear_brush(
        ctx,
        Vector2 { x: 0.0, y: 0.0 },
        Vector2 { x: 0.0, y: h },
        &[
            (0.0, rgba(255, 255, 255, 0.90)),
            (0.014, rgba(255, 255, 255, 0.34)),
            (0.50, rgba(255, 255, 255, 0.30)),
            (0.986, rgba(255, 255, 255, 0.28)),
            (1.0, rgba(255, 255, 255, 0.34)),
        ],
    )?;
    ctx.DrawRoundedRectangle(&card, &rim, (1.25 * s).max(1.0), None);

    // Soft neutral scrim behind glyph and meta text so the sharp backdrop
    // does not hurt readability; intentionally subtle to keep the glass clear.
    let scrim = rgba(255, 255, 255, 0.30);
    let scrim_glyph = radial_brush(
        ctx,
        Vector2 {
            x: w * 0.50,
            y: h * 0.42,
        },
        w * 0.36,
        h * 0.30,
        &[
            (0.0, scrim),
            (0.60, scale_alpha(scrim, 0.25)),
            (1.0, scale_alpha(scrim, 0.0)),
        ],
    )?;
    ctx.FillRoundedRectangle(&card, &scrim_glyph);
    let scrim_meta = radial_brush(
        ctx,
        Vector2 {
            x: w * 0.50,
            y: h * 0.72,
        },
        w * 0.40,
        h * 0.16,
        &[
            (0.0, scale_alpha(scrim, 0.85)),
            (0.65, scale_alpha(scrim, 0.30)),
            (1.0, scale_alpha(scrim, 0.0)),
        ],
    )?;
    ctx.FillRoundedRectangle(&card, &scrim_meta);

    // Status indicator dot (top-right).
    let dot_center = Vector2 {
        x: w - 18.0 * s,
        y: 18.0 * s,
    };
    if params.on {
        let halo = D2D1_ELLIPSE {
            point: dot_center,
            radiusX: 7.0 * s,
            radiusY: 7.0 * s,
        };
        ctx.FillEllipse(
            &halo,
            &solid(ctx, color(ACCENT.0, ACCENT.1, ACCENT.2, 0.13))?,
        );
        let glow_ellipse = D2D1_ELLIPSE {
            point: dot_center,
            radiusX: 5.2 * s,
            radiusY: 5.2 * s,
        };
        ctx.FillEllipse(
            &glow_ellipse,
            &solid(ctx, color(ACCENT.0, ACCENT.1, ACCENT.2, 0.16))?,
        );
        let dot = D2D1_ELLIPSE {
            point: dot_center,
            radiusX: 3.0 * s,
            radiusY: 3.0 * s,
        };
        ctx.FillEllipse(&dot, &solid(ctx, color(ACCENT.0, ACCENT.1, ACCENT.2, 1.0))?);
    } else {
        let dot = D2D1_ELLIPSE {
            point: dot_center,
            radiusX: 3.0 * s,
            radiusY: 3.0 * s,
        };
        let c = rgba(180, 190, 200, 0.55);
        ctx.FillEllipse(&dot, &solid(ctx, c)?);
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
    let glyph_color = if light {
        rgba(3, 13, 22, 1.0)
    } else {
        rgba(255, 255, 255, 0.98)
    };
    let glyph_brush = solid(ctx, glyph_color)?;
    ctx.DrawTextLayout(
        Vector2 {
            x: 0.0,
            y: 18.0 * s,
        },
        &glyph_layout,
        &glyph_brush,
        windows::Win32::Graphics::Direct2D::D2D1_DRAW_TEXT_OPTIONS_NONE,
    );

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

    let title_color = if light {
        rgba(3, 10, 18, 0.90)
    } else {
        rgba(255, 255, 255, 0.66)
    };
    let state_color = if params.on {
        if light {
            rgba(0, 79, 148, 1.0)
        } else {
            color(ACCENT.0, ACCENT.1, ACCENT.2, 1.0)
        }
    } else if light {
        rgba(3, 10, 18, 0.76)
    } else {
        rgba(255, 255, 255, 0.44)
    };

    let title_brush = solid(ctx, title_color)?;
    let state_brush = solid(ctx, state_color)?;
    ctx.DrawTextLayout(
        Vector2 {
            x: start_x,
            y: meta_y,
        },
        &title_layout,
        &title_brush,
        windows::Win32::Graphics::Direct2D::D2D1_DRAW_TEXT_OPTIONS_NONE,
    );
    ctx.DrawTextLayout(
        Vector2 {
            x: start_x + title_w + gap,
            y: meta_y,
        },
        &state_layout,
        &state_brush,
        windows::Win32::Graphics::Direct2D::D2D1_DRAW_TEXT_OPTIONS_NONE,
    );

    Ok(())
}
