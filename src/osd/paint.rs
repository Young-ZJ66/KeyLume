use std::mem::ManuallyDrop;

use windows::core::{w, Interface, PCWSTR};
use windows::Foundation::Numerics::{Matrix3x2, Vector2};
use windows::Win32::Foundation::POINT;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_GRADIENT_STOP, D2D1_PIXEL_FORMAT, D2D_RECT_F,
};
use windows::Win32::Graphics::Direct2D::{
    ID2D1DeviceContext, ID2D1GradientStopCollection, ID2D1Image, ID2D1LinearGradientBrush,
    ID2D1RadialGradientBrush, ID2D1RenderTarget, ID2D1SolidColorBrush,
    D2D1_BITMAP_OPTIONS_CANNOT_DRAW, D2D1_BITMAP_OPTIONS_TARGET, D2D1_BITMAP_PROPERTIES1,
    D2D1_ELLIPSE, D2D1_EXTEND_MODE_CLAMP, D2D1_GAMMA_2_2, D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES,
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
    pub real_glass: bool,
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

    let w = 180.0 * params.scale;
    let h = 140.0 * params.scale;
    let full = D2D_RECT_F {
        left: 0.0,
        top: 0.0,
        right: w,
        bottom: h,
    };
    // Erase only our own atlas region (copies transparent pixels), never the
    // whole shared atlas.
    ctx.SetPrimitiveBlend(D2D1_PRIMITIVE_BLEND_COPY);
    ctx.FillRectangle(&full, &solid(ctx, color(0.0, 0.0, 0.0, 0.0))?);
    ctx.SetPrimitiveBlend(D2D1_PRIMITIVE_BLEND_SOURCE_OVER);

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

unsafe fn draw_card(
    ctx: &ID2D1DeviceContext,
    dwrite: &IDWriteFactory,
    params: &PaintParams,
) -> Result<(), String> {
    let s = params.scale;
    let w = 180.0 * s;
    let h = 140.0 * s;
    let radius = 24.0 * s;
    let light = params.light;
    let real = params.real_glass;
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

    // Base tint: a thin glass layer over the blurred backdrop rendered below.
    // Real glass lowers the tint further so the live backdrop stays visible.
    let base = if light {
        if real {
            rgba(235, 245, 255, 0.03)
        } else {
            rgba(222, 239, 255, 0.07)
        }
    } else if real {
        rgba(8, 12, 18, 0.12)
    } else {
        rgba(8, 13, 20, 0.26)
    };
    ctx.FillRoundedRectangle(&card, &solid(ctx, base)?);

    if light {
        let lower_alpha = if real { 0.20 } else { 0.42 };
        let center_alpha = if real { 0.15 } else { 0.30 };
        let topleft_alpha = if real { 0.30 } else { 0.46 };
        // Lower soft glow (prototype radial 54% x 18% at 50% 75%).
        let lower = radial_brush(
            ctx,
            Vector2 {
                x: w * 0.50,
                y: h * 0.75,
            },
            w * 0.54,
            h * 0.18,
            &[
                (0.0, rgba(255, 255, 255, lower_alpha)),
                (0.55, rgba(255, 255, 255, lower_alpha * 0.36)),
                (1.0, rgba(255, 255, 255, 0.0)),
            ],
        )?;
        ctx.FillRoundedRectangle(&card, &lower);

        let center = radial_brush(
            ctx,
            Vector2 {
                x: w * 0.50,
                y: h * 0.54,
            },
            w * 0.52,
            h * 0.44,
            &[
                (0.0, rgba(255, 255, 255, center_alpha)),
                (0.55, rgba(255, 255, 255, center_alpha * 0.27)),
                (0.82, rgba(255, 255, 255, 0.0)),
                (1.0, rgba(255, 255, 255, 0.0)),
            ],
        )?;
        ctx.FillRoundedRectangle(&card, &center);

        let topleft = radial_brush(
            ctx,
            Vector2 {
                x: w * 0.16,
                y: h * 0.05,
            },
            w * 0.38,
            h * 0.32,
            &[
                (0.0, rgba(255, 255, 255, topleft_alpha)),
                (0.45, rgba(255, 255, 255, topleft_alpha * 0.26)),
                (0.72, rgba(255, 255, 255, 0.0)),
                (1.0, rgba(255, 255, 255, 0.0)),
            ],
        )?;
        ctx.FillRoundedRectangle(&card, &topleft);

        let bottom_right = radial_brush(
            ctx,
            Vector2 { x: w, y: h },
            w * 0.9,
            h * 0.8,
            &[
                (0.0, rgba(40, 150, 245, if real { 0.06 } else { 0.10 })),
                (0.58, rgba(40, 150, 245, 0.0)),
                (1.0, rgba(40, 150, 245, 0.0)),
            ],
        )?;
        ctx.FillRoundedRectangle(&card, &bottom_right);
    } else {
        let topleft = radial_brush(
            ctx,
            Vector2 {
                x: w * 0.10,
                y: 0.0,
            },
            w * 1.2,
            h * 0.9,
            &[
                (0.0, rgba(255, 255, 255, if real { 0.10 } else { 0.13 })),
                (0.44, rgba(255, 255, 255, 0.0)),
                (1.0, rgba(255, 255, 255, 0.0)),
            ],
        )?;
        ctx.FillRoundedRectangle(&card, &topleft);

        let bottom_right = radial_brush(
            ctx,
            Vector2 { x: w, y: h },
            w * 0.9,
            h * 0.8,
            &[
                (
                    0.0,
                    color(
                        ACCENT.0,
                        ACCENT.1,
                        ACCENT.2,
                        if real { 0.09 } else { 0.115 },
                    ),
                ),
                (0.58, color(ACCENT.0, ACCENT.1, ACCENT.2, 0.0)),
                (1.0, color(ACCENT.0, ACCENT.1, ACCENT.2, 0.0)),
            ],
        )?;
        ctx.FillRoundedRectangle(&card, &bottom_right);

        // 145deg ambient sheen.
        let sheen = linear_brush(
            ctx,
            Vector2 { x: 0.0, y: 0.0 },
            Vector2 { x: w, y: h },
            &[
                (0.0, rgba(255, 255, 255, 0.02)),
                (0.38, rgba(255, 255, 255, 0.01)),
                (0.64, rgba(255, 255, 255, 0.005)),
                (1.0, rgba(255, 255, 255, 0.032)),
            ],
        )?;
        ctx.FillRoundedRectangle(&card, &sheen);
    }

    if real {
        // Real glass (liquid glass) optical layer: neutral, colourless light
        // bending. A cool-white lens glow at the top-left, a faint bounce at
        // the bottom-right, a soft diagonal flow band, a crisp specular glint
        // and a bottom inner shadow that gives the pane physical thickness.
        let lens_top = radial_brush(
            ctx,
            Vector2 {
                x: w * 0.16,
                y: h * 0.04,
            },
            w * 0.52,
            h * 0.44,
            &[
                (0.0, rgba(255, 255, 255, 0.26)),
                (0.48, rgba(255, 255, 255, 0.07)),
                (1.0, rgba(255, 255, 255, 0.0)),
            ],
        )?;
        ctx.FillRoundedRectangle(&card, &lens_top);

        let lens_bottom = radial_brush(
            ctx,
            Vector2 {
                x: w * 0.90,
                y: h * 0.94,
            },
            w * 0.48,
            h * 0.40,
            &[
                (0.0, rgba(255, 255, 255, 0.14)),
                (0.55, rgba(255, 255, 255, 0.04)),
                (1.0, rgba(255, 255, 255, 0.0)),
            ],
        )?;
        ctx.FillRoundedRectangle(&card, &lens_bottom);

        let flow = linear_brush(
            ctx,
            Vector2 {
                x: 0.0,
                y: h * 0.10,
            },
            Vector2 {
                x: w * 0.78,
                y: h * 0.92,
            },
            &[
                (0.0, rgba(255, 255, 255, 0.14)),
                (0.32, rgba(255, 255, 255, 0.035)),
                (0.58, rgba(255, 255, 255, 0.0)),
                (1.0, rgba(255, 255, 255, 0.0)),
            ],
        )?;
        ctx.FillRoundedRectangle(&card, &flow);

        let thickness = linear_brush(
            ctx,
            Vector2 {
                x: 0.0,
                y: h * 0.40,
            },
            Vector2 { x: 0.0, y: h },
            &[
                (0.0, rgba(0, 0, 0, 0.0)),
                (
                    1.0,
                    if light {
                        rgba(8, 20, 32, 0.09)
                    } else {
                        rgba(0, 0, 0, 0.24)
                    },
                ),
            ],
        )?;
        ctx.FillRoundedRectangle(&card, &thickness);

        let glint = radial_brush(
            ctx,
            Vector2 {
                x: w * 0.20,
                y: h * 0.10,
            },
            w * 0.28,
            h * 0.20,
            &[
                (0.0, rgba(255, 255, 255, 0.58)),
                (0.40, rgba(255, 255, 255, 0.12)),
                (1.0, rgba(255, 255, 255, 0.0)),
            ],
        )?;
        ctx.FillRoundedRectangle(&card, &glint);

        // Thin top edge light line (light refracting through the upper rim).
        let top_edge = linear_brush(
            ctx,
            Vector2 { x: 0.0, y: 0.0 },
            Vector2 {
                x: 0.0,
                y: h * 0.16,
            },
            &[
                (0.0, rgba(255, 255, 255, 0.24)),
                (0.35, rgba(255, 255, 255, 0.05)),
                (1.0, rgba(255, 255, 255, 0.0)),
            ],
        )?;
        ctx.FillRoundedRectangle(&card, &top_edge);
    }

    // Soft neutral top-left sheen only; no colored diagonal stripes inside
    // the real OSD glass (the colorful diagonal lives in the preview stage).
    let sheen = linear_brush(
        ctx,
        Vector2 { x: 0.0, y: 0.0 },
        Vector2 {
            x: w * 0.7,
            y: h * 0.7,
        },
        &[
            (0.0, rgba(255, 255, 255, if light { 0.16 } else { 0.08 })),
            (0.45, rgba(255, 255, 255, 0.0)),
            (1.0, rgba(255, 255, 255, 0.0)),
        ],
    )?;
    ctx.FillRoundedRectangle(&card, &sheen);

    // Soft glow behind the glyph.
    let glow_alpha = if light { 0.24 } else { 0.07 };
    let glow_color = rgba(255, 255, 255, glow_alpha);
    let glow = radial_brush(
        ctx,
        Vector2 {
            x: w * 0.5,
            y: 58.0 * s,
        },
        62.0 * s,
        42.0 * s,
        &[
            (0.0, glow_color),
            (0.55, color(1.0, 1.0, 1.0, glow_alpha * 0.35)),
            (1.0, color(1.0, 1.0, 1.0, 0.0)),
        ],
    )?;
    ctx.FillRoundedRectangle(&card, &glow);

    // Border: crisp outer edge plus a softer inner rim. Real glass uses a
    // neutral white rim gradient (brighter at top-left and bottom-right) so
    // the edge reads as clear refractive glass without any coloured tint.
    if real {
        let (top_a, mid_a, bot_a) = if light {
            (0.95, 0.42, 0.78)
        } else {
            (0.60, 0.22, 0.48)
        };
        let rim = linear_brush(
            ctx,
            Vector2 { x: 0.0, y: 0.0 },
            Vector2 { x: w, y: h },
            &[
                (0.0, rgba(255, 255, 255, top_a)),
                (0.38, rgba(255, 255, 255, mid_a)),
                (0.68, rgba(255, 255, 255, mid_a * 0.85)),
                (1.0, rgba(255, 255, 255, bot_a)),
            ],
        )?;
        ctx.DrawRoundedRectangle(&card, &rim, (1.35 * s).max(1.1), None);

        let inner = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: 2.6 * s,
                top: 2.6 * s,
                right: w - 2.6 * s,
                bottom: h - 2.6 * s,
            },
            radiusX: radius - 2.6 * s,
            radiusY: radius - 2.6 * s,
        };
        let inner_rim = linear_brush(
            ctx,
            Vector2 { x: w, y: 0.0 },
            Vector2 { x: 0.0, y: h },
            &[
                (0.0, rgba(255, 255, 255, if light { 0.26 } else { 0.12 })),
                (0.50, rgba(255, 255, 255, 0.04)),
                (1.0, rgba(255, 255, 255, if light { 0.22 } else { 0.10 })),
            ],
        )?;
        ctx.DrawRoundedRectangle(&inner, &inner_rim, (0.7 * s).max(0.5), None);
    } else {
        let border_color = if light {
            rgba(255, 255, 255, 0.95)
        } else {
            rgba(255, 255, 255, 0.38)
        };
        let border_brush = solid(ctx, border_color)?;
        ctx.DrawRoundedRectangle(&card, &border_brush, (1.15 * s).max(1.0), None);

        let inner = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: 2.0 * s,
                top: 2.0 * s,
                right: w - 2.0 * s,
                bottom: h - 2.0 * s,
            },
            radiusX: radius - 2.0 * s,
            radiusY: radius - 2.0 * s,
        };
        let inner_color = if light {
            rgba(255, 255, 255, 0.35)
        } else {
            rgba(255, 255, 255, 0.08)
        };
        ctx.DrawRoundedRectangle(&inner, &solid(ctx, inner_color)?, (0.8 * s).max(0.6), None);
    }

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
        let c = if light {
            rgba(12, 22, 32, 0.24)
        } else {
            rgba(255, 255, 255, 0.22)
        };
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
