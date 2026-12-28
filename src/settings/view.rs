use windows::core::{w, PCWSTR};
use windows::Foundation::Numerics::Vector2;
use windows::Win32::Graphics::Direct2D::Common::{D2D1_COLOR_F, D2D1_GRADIENT_STOP, D2D_RECT_F};
use windows::Win32::Graphics::Direct2D::{
    ID2D1DeviceContext, ID2D1GradientStopCollection, ID2D1LinearGradientBrush,
    ID2D1RadialGradientBrush, ID2D1RenderTarget, ID2D1SolidColorBrush, D2D1_ELLIPSE,
    D2D1_EXTEND_MODE_CLAMP, D2D1_GAMMA_2_2, D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES,
    D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES, D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::DirectWrite::{
    IDWriteFactory, IDWriteFontCollection, IDWriteTextFormat, IDWriteTextLayout,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT,
    DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_FONT_WEIGHT_REGULAR, DWRITE_FONT_WEIGHT_SEMI_BOLD,
    DWRITE_PARAGRAPH_ALIGNMENT, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
    DWRITE_TEXT_ALIGNMENT, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING,
    DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_TEXT_METRICS, DWRITE_WORD_WRAPPING_NO_WRAP,
    DWRITE_WORD_WRAPPING_WRAP,
};

use crate::config::{Config, MonitorStrategy, ThemeMode};
use crate::input::LockKey;

pub const WINDOW_W: f32 = 760.0;
pub const WINDOW_H: f32 = 560.0;
pub const TITLE_H: f32 = 44.0;
pub const SIDEBAR_W: f32 = 190.0;

pub const CLOSE_BTN: (f32, f32, f32, f32) = (714.0, 8.0, 36.0, 28.0);
pub const MIN_BTN: (f32, f32, f32, f32) = (674.0, 8.0, 36.0, 28.0);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Page {
    General,
    Osd,
    About,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SliderKind {
    Scale,
    Opacity,
    Blur,
    Duration,
    Offset,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Action {
    Nav(Page),
    Minimize,
    Close,
    ToggleAutoStart,
    Theme(ThemeMode),
    ToggleKey(LockKey),
    ToggleRealGlass,
    Slider(SliderKind),
    Monitor(MonitorStrategy),
    PreviewKey(LockKey),
    DesktopPreview,
    ResetDefaults,
    CheckUpdates,
}

#[derive(Clone, Copy, Debug)]
pub struct Hotspot {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub action: Action,
    pub track: Option<(f32, f32)>,
}

impl Hotspot {
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && x <= self.x + self.w && y >= self.y && y <= self.y + self.h
    }
}

pub struct ViewState<'a> {
    pub config: &'a Config,
    pub page: Page,
    pub hover: Option<Action>,
    pub active: Option<SliderKind>,
    pub preview_key: LockKey,
    pub preview_on: bool,
    pub system_light: bool,
    pub toast: Option<&'a str>,
}

fn rgba(r: u8, g: u8, b: u8, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: r as f32 / 255.0,
        g: g as f32 / 255.0,
        b: b as f32 / 255.0,
        a,
    }
}

fn scale_alpha(mut c: D2D1_COLOR_F, f: f32) -> D2D1_COLOR_F {
    c.a = (c.a * f).clamp(0.0, 1.0);
    c
}

#[derive(Clone, Copy)]
struct Palette {
    accent: D2D1_COLOR_F,
    accent_ink: D2D1_COLOR_F,
    accent_text: D2D1_COLOR_F,
    text: D2D1_COLOR_F,
    text2: D2D1_COLOR_F,
    card_bg: D2D1_COLOR_F,
    card_border: D2D1_COLOR_F,
    sidebar_bg: D2D1_COLOR_F,
    window_tint: D2D1_COLOR_F,
    divider: D2D1_COLOR_F,
    hover_bg: D2D1_COLOR_F,
    nav_active_bg: D2D1_COLOR_F,
    switch_off: D2D1_COLOR_F,
    track: D2D1_COLOR_F,
    thumb: D2D1_COLOR_F,
    chip_bg: D2D1_COLOR_F,
    chip_border: D2D1_COLOR_F,
    chip_text: D2D1_COLOR_F,
    app_mark_bg: D2D1_COLOR_F,
    app_mark_border: D2D1_COLOR_F,
    app_mark_ink: D2D1_COLOR_F,
    close_hover: D2D1_COLOR_F,
    success: D2D1_COLOR_F,
}

fn palette(light: bool) -> Palette {
    if light {
        Palette {
            accent: rgba(0, 120, 212, 1.0),
            accent_ink: rgba(255, 255, 255, 1.0),
            accent_text: rgba(0, 72, 128, 1.0),
            text: rgba(8, 18, 28, 0.94),
            text2: rgba(8, 18, 28, 0.62),
            card_bg: rgba(255, 255, 255, 0.56),
            card_border: rgba(255, 255, 255, 0.78),
            sidebar_bg: rgba(255, 255, 255, 0.24),
            window_tint: rgba(255, 255, 255, 0.16),
            divider: rgba(8, 18, 28, 0.08),
            hover_bg: rgba(8, 18, 28, 0.06),
            nav_active_bg: rgba(0, 120, 212, 0.12),
            switch_off: rgba(8, 18, 28, 0.17),
            track: rgba(8, 18, 28, 0.13),
            thumb: rgba(255, 255, 255, 1.0),
            chip_bg: rgba(255, 255, 255, 0.52),
            chip_border: rgba(8, 18, 28, 0.10),
            chip_text: rgba(8, 18, 28, 0.66),
            app_mark_bg: rgba(18, 28, 38, 0.96),
            app_mark_border: rgba(255, 255, 255, 0.14),
            app_mark_ink: rgba(76, 194, 255, 1.0),
            close_hover: rgba(226, 17, 35, 0.94),
            success: rgba(42, 160, 94, 1.0),
        }
    } else {
        Palette {
            accent: rgba(76, 194, 255, 1.0),
            accent_ink: rgba(4, 16, 24, 1.0),
            accent_text: rgba(122, 214, 255, 1.0),
            text: rgba(240, 247, 255, 0.96),
            text2: rgba(230, 240, 250, 0.62),
            card_bg: rgba(255, 255, 255, 0.055),
            card_border: rgba(255, 255, 255, 0.10),
            sidebar_bg: rgba(0, 0, 0, 0.16),
            window_tint: rgba(8, 12, 18, 0.24),
            divider: rgba(255, 255, 255, 0.08),
            hover_bg: rgba(255, 255, 255, 0.07),
            nav_active_bg: rgba(76, 194, 255, 0.13),
            switch_off: rgba(255, 255, 255, 0.18),
            track: rgba(255, 255, 255, 0.14),
            thumb: rgba(245, 250, 255, 1.0),
            chip_bg: rgba(255, 255, 255, 0.07),
            chip_border: rgba(255, 255, 255, 0.11),
            chip_text: rgba(230, 240, 250, 0.66),
            app_mark_bg: rgba(255, 255, 255, 0.10),
            app_mark_border: rgba(255, 255, 255, 0.16),
            app_mark_ink: rgba(76, 194, 255, 1.0),
            close_hover: rgba(226, 17, 35, 0.94),
            success: rgba(92, 224, 164, 1.0),
        }
    }
}

struct Painter<'a> {
    ctx: &'a ID2D1DeviceContext,
    dwrite: &'a IDWriteFactory,
    p: Palette,
    hover: Option<Action>,
    active: Option<SliderKind>,
    hotspots: Vec<Hotspot>,
}

impl<'a> Painter<'a> {
    fn hovered(&self, action: Action) -> bool {
        self.hover == Some(action)
    }

    fn brush(&self, color: D2D1_COLOR_F) -> Option<ID2D1SolidColorBrush> {
        unsafe { self.ctx.CreateSolidColorBrush(&color, None).ok() }
    }

    fn fill_rect(&self, x: f32, y: f32, w: f32, h: f32, color: D2D1_COLOR_F) {
        if let Some(b) = self.brush(color) {
            unsafe {
                self.ctx.FillRectangle(
                    &D2D_RECT_F {
                        left: x,
                        top: y,
                        right: x + w,
                        bottom: y + h,
                    },
                    &b,
                );
            }
        }
    }

    fn fill_round(&self, x: f32, y: f32, w: f32, h: f32, r: f32, color: D2D1_COLOR_F) {
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        let radius = r.min(w * 0.5).min(h * 0.5).max(0.0);
        if let Some(b) = self.brush(color) {
            unsafe {
                self.ctx.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: x,
                            top: y,
                            right: x + w,
                            bottom: y + h,
                        },
                        radiusX: radius,
                        radiusY: radius,
                    },
                    &b,
                );
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn stroke_round(
        &self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        r: f32,
        color: D2D1_COLOR_F,
        width: f32,
    ) {
        let radius = r.min(w * 0.5).min(h * 0.5).max(0.0);
        if let Some(b) = self.brush(color) {
            unsafe {
                self.ctx.DrawRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: x,
                            top: y,
                            right: x + w,
                            bottom: y + h,
                        },
                        radiusX: radius,
                        radiusY: radius,
                    },
                    &b,
                    width,
                    None::<&windows::Win32::Graphics::Direct2D::ID2D1StrokeStyle>,
                );
            }
        }
    }

    fn fill_ellipse(&self, cx: f32, cy: f32, rx: f32, ry: f32, color: D2D1_COLOR_F) {
        if let Some(b) = self.brush(color) {
            unsafe {
                self.ctx.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 { x: cx, y: cy },
                        radiusX: rx,
                        radiusY: ry,
                    },
                    &b,
                );
            }
        }
    }

    fn stroke_ellipse(&self, cx: f32, cy: f32, rx: f32, ry: f32, color: D2D1_COLOR_F, width: f32) {
        if let Some(b) = self.brush(color) {
            unsafe {
                self.ctx.DrawEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 { x: cx, y: cy },
                        radiusX: rx,
                        radiusY: ry,
                    },
                    &b,
                    width,
                    None::<&windows::Win32::Graphics::Direct2D::ID2D1StrokeStyle>,
                );
            }
        }
    }

    fn line(&self, x1: f32, y1: f32, x2: f32, y2: f32, color: D2D1_COLOR_F, width: f32) {
        if let Some(b) = self.brush(color) {
            unsafe {
                self.ctx.DrawLine(
                    Vector2 { x: x1, y: y1 },
                    Vector2 { x: x2, y: y2 },
                    &b,
                    width,
                    None::<&windows::Win32::Graphics::Direct2D::ID2D1StrokeStyle>,
                );
            }
        }
    }

    fn radial_brush(
        &self,
        cx: f32,
        cy: f32,
        rx: f32,
        ry: f32,
        stops: &[(f32, D2D1_COLOR_F)],
    ) -> Option<ID2D1RadialGradientBrush> {
        unsafe {
            let gs: Vec<D2D1_GRADIENT_STOP> = stops
                .iter()
                .map(|(position, color)| D2D1_GRADIENT_STOP {
                    position: *position,
                    color: *color,
                })
                .collect();
            let rt: &ID2D1RenderTarget = self.ctx;
            let collection: ID2D1GradientStopCollection = rt
                .CreateGradientStopCollection(&gs, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)
                .ok()?;
            let props = D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
                center: Vector2 { x: cx, y: cy },
                gradientOriginOffset: Vector2 { x: 0.0, y: 0.0 },
                radiusX: rx,
                radiusY: ry,
            };
            self.ctx
                .CreateRadialGradientBrush(&props, None, &collection)
                .ok()
        }
    }

    fn linear_brush(
        &self,
        x1: f32,
        y1: f32,
        x2: f32,
        y2: f32,
        stops: &[(f32, D2D1_COLOR_F)],
    ) -> Option<ID2D1LinearGradientBrush> {
        unsafe {
            let gs: Vec<D2D1_GRADIENT_STOP> = stops
                .iter()
                .map(|(position, color)| D2D1_GRADIENT_STOP {
                    position: *position,
                    color: *color,
                })
                .collect();
            let rt: &ID2D1RenderTarget = self.ctx;
            let collection: ID2D1GradientStopCollection = rt
                .CreateGradientStopCollection(&gs, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)
                .ok()?;
            let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                startPoint: Vector2 { x: x1, y: y1 },
                endPoint: Vector2 { x: x2, y: y2 },
            };
            self.ctx
                .CreateLinearGradientBrush(&props, None, &collection)
                .ok()
        }
    }

    fn make_format(
        &self,
        size: f32,
        weight: DWRITE_FONT_WEIGHT,
        halign: DWRITE_TEXT_ALIGNMENT,
        valign: DWRITE_PARAGRAPH_ALIGNMENT,
        wrap: bool,
        font: PCWSTR,
    ) -> Option<IDWriteTextFormat> {
        unsafe {
            let format = self
                .dwrite
                .CreateTextFormat(
                    font,
                    None::<&IDWriteFontCollection>,
                    weight,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    size,
                    w!("zh-CN"),
                )
                .ok()?;
            let _ = format.SetTextAlignment(halign);
            let _ = format.SetParagraphAlignment(valign);
            let _ = format.SetWordWrapping(if wrap {
                DWRITE_WORD_WRAPPING_WRAP
            } else {
                DWRITE_WORD_WRAPPING_NO_WRAP
            });
            Some(format)
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn text(
        &self,
        text: &str,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        size: f32,
        weight: DWRITE_FONT_WEIGHT,
        color: D2D1_COLOR_F,
        halign: DWRITE_TEXT_ALIGNMENT,
        valign: DWRITE_PARAGRAPH_ALIGNMENT,
        wrap: bool,
    ) {
        self.text_font(
            text,
            x,
            y,
            w,
            h,
            size,
            weight,
            color,
            halign,
            valign,
            wrap,
            w!("Microsoft YaHei UI"),
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn text_font(
        &self,
        text: &str,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        size: f32,
        weight: DWRITE_FONT_WEIGHT,
        color: D2D1_COLOR_F,
        halign: DWRITE_TEXT_ALIGNMENT,
        valign: DWRITE_PARAGRAPH_ALIGNMENT,
        wrap: bool,
        font: PCWSTR,
    ) {
        let Some(format) = self.make_format(size, weight, halign, valign, wrap, font) else {
            return;
        };
        let Some(brush) = self.brush(color) else {
            return;
        };
        let wide: Vec<u16> = text.encode_utf16().collect();
        unsafe {
            if let Ok(layout) = self.dwrite.CreateTextLayout(&wide, &format, w, h) {
                self.ctx.DrawTextLayout(
                    Vector2 { x, y },
                    &layout,
                    &brush,
                    windows::Win32::Graphics::Direct2D::D2D1_DRAW_TEXT_OPTIONS_NONE,
                );
            }
        }
    }

    fn text_width(&self, text: &str, size: f32, weight: DWRITE_FONT_WEIGHT) -> f32 {
        let Some(format) = self.make_format(
            size,
            weight,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
            w!("Microsoft YaHei UI"),
        ) else {
            return 0.0;
        };
        let wide: Vec<u16> = text.encode_utf16().collect();
        unsafe {
            let Ok(layout): Result<IDWriteTextLayout, _> =
                self.dwrite.CreateTextLayout(&wide, &format, 1000.0, 100.0)
            else {
                return 0.0;
            };
            let mut metrics = DWRITE_TEXT_METRICS::default();
            if layout.GetMetrics(&mut metrics).is_ok() {
                metrics.widthIncludingTrailingWhitespace
            } else {
                metrics.width
            }
        }
    }

    fn chip(&self, right: f32, center_y: f32, text: &str) {
        let w = (self.text_width(text, 10.0, DWRITE_FONT_WEIGHT_MEDIUM) + 16.0).max(34.0);
        let h = 22.0;
        let x = right - w;
        let y = center_y - h / 2.0;
        self.fill_round(x, y, w, h, 6.0, self.p.chip_bg);
        self.stroke_round(x, y, w, h, 6.0, self.p.chip_border, 1.0);
        self.text(
            text,
            x,
            y,
            w,
            h,
            10.0,
            DWRITE_FONT_WEIGHT_MEDIUM,
            self.p.chip_text,
            DWRITE_TEXT_ALIGNMENT_CENTER,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
        );
    }

    fn card(&self, x: f32, y: f32, w: f32, h: f32) {
        self.fill_round(x, y, w, h, 14.0, self.p.card_bg);
        self.stroke_round(x, y, w, h, 14.0, self.p.card_border, 1.0);
    }

    fn card_title(&self, x: f32, y: f32, title: &str) {
        self.text(
            title,
            x + 14.0,
            y + 10.0,
            200.0,
            18.0,
            12.0,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            self.p.text,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
        );
    }

    fn row_label(&self, x: f32, center_y: f32, label: &str) {
        self.text(
            label,
            x,
            center_y - 12.0,
            220.0,
            24.0,
            11.5,
            DWRITE_FONT_WEIGHT_REGULAR,
            self.p.text,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
        );
    }

    fn toggle(&mut self, x: f32, y: f32, on: bool, action: Action) {
        let w = 40.0;
        let h = 22.0;
        let hovered = self.hovered(action);
        if hovered {
            self.fill_round(x - 3.0, y - 3.0, w + 6.0, h + 6.0, 14.0, self.p.hover_bg);
        }
        let bg = if on { self.p.accent } else { self.p.switch_off };
        self.fill_round(x, y, w, h, 11.0, bg);
        let thumb_x = if on { x + w - 11.0 } else { x + 11.0 };
        let thumb_r = if hovered { 8.2 } else { 7.6 };
        self.fill_ellipse(thumb_x, y + h / 2.0, thumb_r, thumb_r, self.p.thumb);
        self.hotspots.push(Hotspot {
            x: x - 8.0,
            y: y - 6.0,
            w: w + 16.0,
            h: h + 12.0,
            action,
            track: None,
        });
    }

    fn segmented(&mut self, x: f32, y: f32, w: f32, h: f32, options: &[(&str, Action, bool)]) {
        self.fill_round(x, y, w, h, 8.0, self.p.chip_bg);
        self.stroke_round(x, y, w, h, 8.0, self.p.chip_border, 1.0);
        if options.is_empty() {
            return;
        }
        let seg_w = (w - 4.0) / options.len() as f32;
        for (i, (label, action, selected)) in options.iter().enumerate() {
            let sx = x + 2.0 + seg_w * i as f32;
            let rect_w = seg_w - 1.0;
            if *selected {
                self.fill_round(sx, y + 2.0, rect_w, h - 4.0, 6.0, self.p.accent);
            } else if self.hovered(*action) {
                self.fill_round(sx, y + 2.0, rect_w, h - 4.0, 6.0, self.p.hover_bg);
            }
            self.text(
                label,
                sx,
                y + 2.0,
                rect_w,
                h - 4.0,
                10.5,
                if *selected {
                    DWRITE_FONT_WEIGHT_SEMI_BOLD
                } else {
                    DWRITE_FONT_WEIGHT_REGULAR
                },
                if *selected {
                    self.p.accent_ink
                } else {
                    self.p.chip_text
                },
                DWRITE_TEXT_ALIGNMENT_CENTER,
                DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
                false,
            );
            self.hotspots.push(Hotspot {
                x: sx,
                y,
                w: rect_w,
                h,
                action: *action,
                track: None,
            });
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn slider_row(
        &mut self,
        card_x: f32,
        card_w: f32,
        y: f32,
        label: &str,
        kind: SliderKind,
        value_text: &str,
        fraction: f32,
    ) {
        let center_y = y + 14.0;
        let track_x = card_x + 72.0;
        let value_x = card_x + card_w - 14.0 - 38.0;
        let track_w = (value_x - 8.0 - track_x).max(24.0);
        let frac = fraction.clamp(0.0, 1.0);
        let thumb_x = track_x + track_w * frac;
        let active = self.active == Some(kind);
        let hovered = self.hovered(Action::Slider(kind));

        self.row_label(card_x + 14.0, center_y, label);
        self.fill_round(track_x, center_y - 2.0, track_w, 4.0, 2.0, self.p.track);
        self.fill_round(
            track_x,
            center_y - 2.0,
            (track_w * frac).max(0.0),
            4.0,
            2.0,
            self.p.accent,
        );
        let thumb_r = if active || hovered { 7.4 } else { 6.4 };
        if active || hovered {
            self.fill_ellipse(
                thumb_x,
                center_y,
                thumb_r + 3.0,
                thumb_r + 3.0,
                scale_alpha(self.p.accent, 0.16),
            );
        }
        self.fill_ellipse(thumb_x, center_y, thumb_r, thumb_r, self.p.thumb);
        self.text(
            value_text,
            value_x,
            y,
            38.0,
            28.0,
            10.5,
            DWRITE_FONT_WEIGHT_REGULAR,
            self.p.text2,
            DWRITE_TEXT_ALIGNMENT_TRAILING,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
        );
        self.hotspots.push(Hotspot {
            x: track_x - 10.0,
            y,
            w: track_w + 20.0,
            h: 28.0,
            action: Action::Slider(kind),
            track: Some((track_x, track_w)),
        });
    }

    fn ghost_button(&mut self, x: f32, y: f32, w: f32, h: f32, label: &str, action: Action) {
        let hovered = self.hovered(action);
        self.fill_round(
            x,
            y,
            w,
            h,
            8.0,
            if hovered {
                self.p.hover_bg
            } else {
                self.p.chip_bg
            },
        );
        self.stroke_round(x, y, w, h, 8.0, self.p.chip_border, 1.0);
        self.text(
            label,
            x,
            y,
            w,
            h,
            11.0,
            DWRITE_FONT_WEIGHT_MEDIUM,
            self.p.text,
            DWRITE_TEXT_ALIGNMENT_CENTER,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
        );
        self.hotspots.push(Hotspot {
            x,
            y,
            w,
            h,
            action,
            track: None,
        });
    }
}

fn preview_fraction(kind: SliderKind, cfg: &OsdView) -> f32 {
    match kind {
        SliderKind::Scale => ((cfg.scale * 100.0 - 80.0) / 70.0).clamp(0.0, 1.0),
        SliderKind::Opacity => ((cfg.opacity - 0.3) / 0.7).clamp(0.0, 1.0),
        SliderKind::Blur => (cfg.blur_percent as f32 / 100.0).clamp(0.0, 1.0),
        SliderKind::Duration => {
            ((cfg.duration_ms.saturating_sub(400) as f32) / 2600.0).clamp(0.0, 1.0)
        }
        SliderKind::Offset => (cfg.offset_bottom_dp as f32 / 400.0).clamp(0.0, 1.0),
    }
}

struct OsdView {
    scale: f32,
    opacity: f32,
    blur_percent: u32,
    duration_ms: u32,
    offset_bottom_dp: i32,
}

impl OsdView {
    fn from(config: &Config) -> Self {
        Self {
            scale: config.osd.scale,
            opacity: config.osd.opacity,
            blur_percent: config.osd.blur_percent,
            duration_ms: config.osd.duration_ms,
            offset_bottom_dp: config.osd.offset_bottom_dp,
        }
    }
}

fn draw_app_mark(p: &Painter<'_>, x: f32, y: f32, size: f32, radius: f32) {
    p.fill_round(x, y, size, size, radius, p.p.app_mark_bg);
    p.stroke_round(x, y, size, size, radius, p.p.app_mark_border, 1.0);
    p.text(
        "A",
        x,
        y,
        size,
        size,
        size * 0.58,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        p.p.app_mark_ink,
        DWRITE_TEXT_ALIGNMENT_CENTER,
        DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
        false,
    );
}

fn draw_titlebar(p: &mut Painter<'_>) {
    // Brand
    draw_app_mark(p, 18.0, 10.0, 24.0, 7.0);
    p.text(
        "SmartKey",
        50.0,
        10.0,
        120.0,
        24.0,
        12.5,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        p.p.text,
        DWRITE_TEXT_ALIGNMENT_LEADING,
        DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
        false,
    );
    let name_w = p.text_width("SmartKey", 12.5, DWRITE_FONT_WEIGHT_SEMI_BOLD);
    let sub_x = 50.0 + name_w + 10.0;
    p.fill_rect(sub_x, 15.0, 1.0, 14.0, p.p.divider);
    p.text(
        "设置",
        sub_x + 10.0,
        10.0,
        60.0,
        24.0,
        11.5,
        DWRITE_FONT_WEIGHT_REGULAR,
        p.p.text2,
        DWRITE_TEXT_ALIGNMENT_LEADING,
        DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
        false,
    );

    // Window buttons
    let (mx, my, mw, mh) = MIN_BTN;
    let (cx, cy, cw, ch) = CLOSE_BTN;
    if p.hovered(Action::Minimize) {
        p.fill_round(mx, my, mw, mh, 7.0, p.p.hover_bg);
    }
    let m_icon_color = if p.hovered(Action::Minimize) {
        p.p.text
    } else {
        p.p.text2
    };
    let mcx = mx + mw / 2.0;
    let mcy = my + mh / 2.0;
    p.line(mcx - 5.0, mcy, mcx + 5.0, mcy, m_icon_color, 1.2);
    p.hotspots.push(Hotspot {
        x: mx,
        y: my,
        w: mw,
        h: mh,
        action: Action::Minimize,
        track: None,
    });

    if p.hovered(Action::Close) {
        p.fill_round(cx, cy, cw, ch, 7.0, p.p.close_hover);
    }
    let c_icon_color = if p.hovered(Action::Close) {
        rgba(255, 255, 255, 1.0)
    } else {
        p.p.text2
    };
    let ccx = cx + cw / 2.0;
    let ccy = cy + ch / 2.0;
    p.line(
        ccx - 4.5,
        ccy - 4.5,
        ccx + 4.5,
        ccy + 4.5,
        c_icon_color,
        1.3,
    );
    p.line(
        ccx - 4.5,
        ccy + 4.5,
        ccx + 4.5,
        ccy - 4.5,
        c_icon_color,
        1.3,
    );
    p.hotspots.push(Hotspot {
        x: cx,
        y: cy,
        w: cw,
        h: ch,
        action: Action::Close,
        track: None,
    });
}

fn draw_nav_icon(p: &Painter<'_>, icon: Page, x: f32, cy: f32, color: D2D1_COLOR_F) {
    match icon {
        Page::General => {
            for (i, knob) in [3.5f32, 10.5, 6.5].iter().enumerate() {
                let y = cy - 5.0 + i as f32 * 5.0;
                p.line(x, y, x + 13.0, y, color, 1.2);
                p.fill_ellipse(x + *knob, y, 2.2, 2.2, color);
            }
        }
        Page::Osd => {
            p.stroke_round(x, cy - 6.0, 14.0, 11.0, 2.5, color, 1.2);
            for dx in [3.0f32, 7.0, 11.0] {
                p.fill_ellipse(x + dx, cy - 2.8, 0.8, 0.8, color);
            }
            p.line(x + 4.0, cy + 2.0, x + 10.0, cy + 2.0, color, 1.2);
        }
        Page::About => {
            p.stroke_ellipse(x + 6.5, cy, 6.2, 6.2, color, 1.2);
            p.fill_ellipse(x + 6.5, cy - 3.0, 0.9, 0.9, color);
            p.line(x + 6.5, cy - 0.8, x + 6.5, cy + 3.4, color, 1.3);
        }
    }
}

fn draw_sidebar(p: &mut Painter<'_>, state: &ViewState<'_>) {
    p.fill_rect(0.0, TITLE_H, SIDEBAR_W, WINDOW_H - TITLE_H, p.p.sidebar_bg);
    p.fill_rect(
        SIDEBAR_W - 0.5,
        TITLE_H,
        1.0,
        WINDOW_H - TITLE_H,
        p.p.divider,
    );

    let items = [
        (Page::General, "常规", None),
        (Page::Osd, "锁键提示", Some("OSD")),
        (Page::About, "关于", None),
    ];
    let mut y = TITLE_H + 18.0;
    for (page, label, badge) in items {
        let x = 12.0;
        let w = 166.0;
        let h = 36.0;
        let active = state.page == page;
        let action = Action::Nav(page);
        if active {
            p.fill_round(x, y, w, h, 10.0, p.p.nav_active_bg);
            p.fill_round(0.0, y + 10.0, 3.0, 16.0, 1.5, p.p.accent);
        } else if p.hovered(action) {
            p.fill_round(x, y, w, h, 10.0, p.p.hover_bg);
        }
        let fg = if active { p.p.accent_text } else { p.p.text2 };
        draw_nav_icon(p, page, x + 12.0, y + h / 2.0, fg);
        p.text(
            label,
            x + 34.0,
            y,
            110.0,
            h,
            12.0,
            if active {
                DWRITE_FONT_WEIGHT_SEMI_BOLD
            } else {
                DWRITE_FONT_WEIGHT_REGULAR
            },
            if active { p.p.accent_text } else { p.p.text },
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
        );
        if let Some(badge) = badge {
            let bx = x + w - 10.0 - 30.0;
            let by = y + (h - 16.0) / 2.0;
            p.fill_round(bx, by, 30.0, 16.0, 4.0, scale_alpha(p.p.accent, 0.12));
            p.stroke_round(bx, by, 30.0, 16.0, 4.0, scale_alpha(p.p.accent, 0.30), 1.0);
            p.text(
                badge,
                bx,
                by,
                30.0,
                16.0,
                8.5,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                p.p.accent_text,
                DWRITE_TEXT_ALIGNMENT_CENTER,
                DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
                false,
            );
        }
        p.hotspots.push(Hotspot {
            x,
            y,
            w,
            h,
            action,
            track: None,
        });
        y += h + 4.0;
    }

    // Status card
    let sx = 12.0;
    let sy = WINDOW_H - 52.0;
    let sw = 166.0;
    let sh = 38.0;
    p.fill_round(sx, sy, sw, sh, 10.0, p.p.card_bg);
    p.stroke_round(sx, sy, sw, sh, 10.0, p.p.card_border, 1.0);
    p.fill_ellipse(
        sx + 16.0,
        sy + sh / 2.0,
        5.5,
        5.5,
        scale_alpha(p.p.success, 0.16),
    );
    p.fill_ellipse(sx + 16.0, sy + sh / 2.0, 3.2, 3.2, p.p.success);
    p.text(
        "后台运行中",
        sx + 28.0,
        sy,
        sw - 36.0,
        sh,
        11.0,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        p.p.text,
        DWRITE_TEXT_ALIGNMENT_LEADING,
        DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
        false,
    );
}

fn draw_page_header(p: &mut Painter<'_>, eyebrow: &str, title: &str, show_reset: bool) {
    let cx = 212.0;
    p.text(
        eyebrow,
        cx,
        56.0,
        200.0,
        14.0,
        9.5,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        p.p.accent_text,
        DWRITE_TEXT_ALIGNMENT_LEADING,
        DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
        false,
    );
    p.text(
        title,
        cx,
        71.0,
        320.0,
        30.0,
        22.0,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        p.p.text,
        DWRITE_TEXT_ALIGNMENT_LEADING,
        DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
        false,
    );
    if show_reset {
        p.ghost_button(
            cx + 526.0 - 86.0,
            70.0,
            86.0,
            28.0,
            "恢复默认",
            Action::ResetDefaults,
        );
    }
}

fn draw_general_page(p: &mut Painter<'_>, state: &ViewState<'_>) {
    let cx = 212.0;
    let cw = 526.0;
    let cfg = state.config;

    // Startup card
    let y = 106.0;
    let h = 150.0;
    p.card(cx, y, cw, h);
    p.card_title(cx, y, "启动");
    let mut row_y = y + 34.0;
    p.row_label(cx + 14.0, row_y + 18.0, "开机自动启动");
    p.toggle(
        cx + cw - 14.0 - 40.0,
        row_y + 7.0,
        cfg.general.auto_start,
        Action::ToggleAutoStart,
    );
    p.fill_rect(cx + 14.0, row_y + 35.0, cw - 28.0, 1.0, p.p.divider);
    row_y += 36.0;
    p.row_label(cx + 14.0, row_y + 18.0, "单实例运行");
    p.chip(cx + cw - 14.0, row_y + 18.0, "已开启");
    p.fill_rect(cx + 14.0, row_y + 35.0, cw - 28.0, 1.0, p.p.divider);
    row_y += 36.0;
    p.row_label(cx + 14.0, row_y + 18.0, "减少动画");
    p.chip(cx + cw - 14.0, row_y + 18.0, "跟随系统");

    // Language card
    let y = 106.0 + h + 10.0;
    let h = 88.0;
    p.card(cx, y, cw, h);
    p.card_title(cx, y, "语言");
    let row_y = y + 34.0;
    p.row_label(cx + 14.0, row_y + 18.0, "界面语言");
    p.chip(cx + cw - 14.0, row_y + 18.0, "简体中文");

    // Update card
    let y = y + h + 10.0;
    let h = 88.0;
    p.card(cx, y, cw, h);
    p.card_title(cx, y, "更新");
    let row_y = y + 34.0;
    p.row_label(cx + 14.0, row_y + 18.0, "当前版本");
    p.chip(
        cx + cw - 14.0,
        row_y + 18.0,
        &format!("v{}", env!("CARGO_PKG_VERSION")),
    );
    p.ghost_button(
        cx + cw - 14.0 - 84.0,
        y + 8.0,
        84.0,
        24.0,
        "检查更新",
        Action::CheckUpdates,
    );
}

fn fmt_scale(v: f32) -> String {
    format!("{}%", (v * 100.0).round() as i32)
}

fn draw_osd_page(p: &mut Painter<'_>, state: &ViewState<'_>) {
    let cfg = state.config;
    let ov = OsdView::from(cfg);
    let cx = 212.0;
    let left_x = cx;
    let left_w = 282.0;
    let right_x = cx + left_w + 12.0;
    let right_w = 232.0;

    // Left: keys card
    let y = 106.0;
    let h = 150.0;
    p.card(left_x, y, left_w, h);
    p.card_title(left_x, y, "监听按键");
    let keys = [
        (LockKey::Caps, "A", "大写锁定", cfg.osd.keys.caps_lock),
        (LockKey::Num, "1", "数字键盘", cfg.osd.keys.num_lock),
        (LockKey::Scroll, "⇅", "滚动锁定", cfg.osd.keys.scroll_lock),
    ];
    let mut row_y = y + 34.0;
    for (idx, (key, glyph, label, on)) in keys.iter().enumerate() {
        if idx > 0 {
            p.fill_rect(left_x + 14.0, row_y - 1.0, left_w - 28.0, 1.0, p.p.divider);
        }
        let cy = row_y + 18.0;
        let key_x = left_x + 14.0;
        p.fill_round(key_x, cy - 11.0, 22.0, 22.0, 6.0, p.p.chip_bg);
        p.stroke_round(key_x, cy - 11.0, 22.0, 22.0, 6.0, p.p.chip_border, 1.0);
        p.text(
            glyph,
            key_x,
            cy - 11.0,
            22.0,
            22.0,
            if *key == LockKey::Scroll { 11.5 } else { 11.0 },
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            p.p.text2,
            DWRITE_TEXT_ALIGNMENT_CENTER,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
        );
        p.text(
            label,
            left_x + 46.0,
            row_y,
            160.0,
            36.0,
            12.0,
            DWRITE_FONT_WEIGHT_REGULAR,
            p.p.text,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
        );
        p.toggle(
            left_x + left_w - 14.0 - 40.0,
            cy - 11.0,
            *on,
            Action::ToggleKey(*key),
        );
        row_y += 36.0;
    }

    // Left: appearance card
    let y = 106.0 + 150.0 + 10.0;
    let h = 204.0;
    p.card(left_x, y, left_w, h);
    p.card_title(left_x, y, "外观");

    let theme_row_y = y + 34.0;
    p.row_label(left_x + 14.0, theme_row_y + 17.0, "主题");
    let seg_w = 144.0;
    p.segmented(
        left_x + left_w - 14.0 - seg_w,
        theme_row_y + 5.0,
        seg_w,
        24.0,
        &[
            (
                "系统",
                Action::Theme(ThemeMode::System),
                cfg.osd.theme == ThemeMode::System,
            ),
            (
                "深色",
                Action::Theme(ThemeMode::Dark),
                cfg.osd.theme == ThemeMode::Dark,
            ),
            (
                "浅色",
                Action::Theme(ThemeMode::Light),
                cfg.osd.theme == ThemeMode::Light,
            ),
        ],
    );

    let mut sy = y + 68.0;
    p.slider_row(
        left_x,
        left_w,
        sy,
        "尺寸",
        SliderKind::Scale,
        &fmt_scale(ov.scale),
        preview_fraction(SliderKind::Scale, &ov),
    );
    sy += 28.0;
    p.slider_row(
        left_x,
        left_w,
        sy,
        "透明度",
        SliderKind::Opacity,
        &format!("{}%", (ov.opacity * 100.0).round() as i32),
        preview_fraction(SliderKind::Opacity, &ov),
    );
    sy += 28.0;
    p.slider_row(
        left_x,
        left_w,
        sy,
        "模糊度",
        SliderKind::Blur,
        &format!("{}%", ov.blur_percent),
        preview_fraction(SliderKind::Blur, &ov),
    );
    sy += 28.0;
    // Real glass row
    let cy = sy + 17.0;
    p.row_label(left_x + 14.0, cy, "真实玻璃");
    let label_w = p.text_width("真实玻璃", 11.5, DWRITE_FONT_WEIGHT_REGULAR);
    let badge_x = left_x + 14.0 + label_w + 6.0;
    p.fill_round(
        badge_x,
        cy - 7.5,
        28.0,
        15.0,
        4.0,
        scale_alpha(p.p.accent, 0.12),
    );
    p.text(
        "实验",
        badge_x,
        cy - 7.5,
        28.0,
        15.0,
        8.5,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        p.p.accent_text,
        DWRITE_TEXT_ALIGNMENT_CENTER,
        DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
        false,
    );
    p.toggle(
        left_x + left_w - 14.0 - 40.0,
        cy - 11.0,
        cfg.osd.real_glass,
        Action::ToggleRealGlass,
    );

    // Right: preview card
    let py = 106.0;
    let ph = 238.0;
    p.card(right_x, py, right_w, ph);
    p.card_title(right_x, py, "实时预览");
    // LIVE chip
    let live_w = 42.0;
    let lx = right_x + right_w - 14.0 - live_w;
    let ly = py + 11.0;
    p.fill_round(lx, ly, live_w, 16.0, 4.0, scale_alpha(p.p.accent, 0.10));
    p.fill_ellipse(lx + 8.0, ly + 8.0, 2.2, 2.2, p.p.success);
    p.text(
        "LIVE",
        lx + 12.0,
        ly,
        live_w - 14.0,
        16.0,
        8.5,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        p.p.accent_text,
        DWRITE_TEXT_ALIGNMENT_LEADING,
        DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
        false,
    );

    let stage_x = right_x + 12.0;
    let stage_y = py + 34.0;
    let stage_w = right_w - 24.0;
    let stage_h = 124.0;
    p.fill_round(
        stage_x,
        stage_y,
        stage_w,
        stage_h,
        12.0,
        rgba(9, 15, 23, 0.94),
    );
    p.stroke_round(
        stage_x,
        stage_y,
        stage_w,
        stage_h,
        12.0,
        rgba(255, 255, 255, 0.14),
        1.0,
    );
    if let Some(g) = p.radial_brush(
        stage_x + stage_w * 0.26,
        stage_y + stage_h * 0.34,
        58.0,
        46.0,
        &[
            (0.0, rgba(60, 180, 255, 0.42)),
            (0.55, rgba(60, 180, 255, 0.14)),
            (1.0, rgba(60, 180, 255, 0.0)),
        ],
    ) {
        let r = D2D_RECT_F {
            left: stage_x,
            top: stage_y,
            right: stage_x + stage_w,
            bottom: stage_y + stage_h,
        };
        unsafe { p.ctx.FillRectangle(&r, &g) };
    }
    if let Some(g) = p.radial_brush(
        stage_x + stage_w * 0.78,
        stage_y + stage_h * 0.72,
        54.0,
        44.0,
        &[
            (0.0, rgba(150, 96, 255, 0.34)),
            (0.55, rgba(150, 96, 255, 0.10)),
            (1.0, rgba(150, 96, 255, 0.0)),
        ],
    ) {
        let r = D2D_RECT_F {
            left: stage_x,
            top: stage_y,
            right: stage_x + stage_w,
            bottom: stage_y + stage_h,
        };
        unsafe { p.ctx.FillRectangle(&r, &g) };
    }

    let light = match cfg.osd.theme {
        ThemeMode::System => state.system_light,
        ThemeMode::Dark => false,
        ThemeMode::Light => true,
    };
    draw_preview_card(p, stage_x, stage_y, stage_w, stage_h, state, light);

    // Preview key buttons
    let btn_y = stage_y + stage_h + 6.0;
    let gap = 5.0;
    let bw = (stage_w - gap * 2.0) / 3.0;
    let mut bx = stage_x;
    for (key, label) in [
        (LockKey::Caps, "Caps"),
        (LockKey::Num, "Num"),
        (LockKey::Scroll, "Scroll"),
    ] {
        let selected = state.preview_key == key;
        let action = Action::PreviewKey(key);
        let hovered = p.hovered(action);
        p.fill_round(
            bx,
            btn_y,
            bw,
            26.0,
            8.0,
            if selected {
                scale_alpha(p.p.accent, 0.16)
            } else if hovered {
                p.p.hover_bg
            } else {
                p.p.chip_bg
            },
        );
        p.stroke_round(
            bx,
            btn_y,
            bw,
            26.0,
            8.0,
            if selected {
                scale_alpha(p.p.accent, 0.45)
            } else {
                p.p.chip_border
            },
            1.0,
        );
        p.text(
            label,
            bx,
            btn_y,
            bw,
            26.0,
            10.5,
            if selected {
                DWRITE_FONT_WEIGHT_SEMI_BOLD
            } else {
                DWRITE_FONT_WEIGHT_MEDIUM
            },
            if selected { p.p.accent_text } else { p.p.text2 },
            DWRITE_TEXT_ALIGNMENT_CENTER,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
        );
        p.hotspots.push(Hotspot {
            x: bx,
            y: btn_y,
            w: bw,
            h: 26.0,
            action,
            track: None,
        });
        bx += bw + gap;
    }

    // Desktop preview button
    let db_y = btn_y + 26.0 + 6.0;
    let hovered = p.hovered(Action::DesktopPreview);
    let fill = if hovered {
        if light {
            rgba(0, 108, 192, 1.0)
        } else {
            rgba(120, 214, 255, 1.0)
        }
    } else {
        p.p.accent
    };
    p.fill_round(stage_x, db_y, stage_w, 30.0, 9.0, fill);
    p.text(
        "在桌面预览",
        stage_x,
        db_y,
        stage_w,
        30.0,
        11.5,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        p.p.accent_ink,
        DWRITE_TEXT_ALIGNMENT_CENTER,
        DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
        false,
    );
    p.hotspots.push(Hotspot {
        x: stage_x,
        y: db_y,
        w: stage_w,
        h: 30.0,
        action: Action::DesktopPreview,
        track: None,
    });

    // Right: behavior card
    let by = py + ph + 10.0;
    let bh = 142.0;
    p.card(right_x, by, right_w, bh);
    p.card_title(right_x, by, "行为");
    let mut sy = by + 30.0;
    p.slider_row(
        right_x,
        right_w,
        sy,
        "停留时长",
        SliderKind::Duration,
        &format!("{}ms", ov.duration_ms),
        preview_fraction(SliderKind::Duration, &ov),
    );
    sy += 28.0;
    let cy = sy + 15.0;
    p.row_label(right_x + 14.0, cy, "显示器");
    let mon_w = 114.0;
    p.segmented(
        right_x + right_w - 14.0 - mon_w,
        sy + 3.0,
        mon_w,
        24.0,
        &[
            (
                "前台",
                Action::Monitor(MonitorStrategy::Foreground),
                cfg.osd.monitor == MonitorStrategy::Foreground,
            ),
            (
                "主屏",
                Action::Monitor(MonitorStrategy::Primary),
                cfg.osd.monitor == MonitorStrategy::Primary,
            ),
            (
                "光标",
                Action::Monitor(MonitorStrategy::Cursor),
                cfg.osd.monitor == MonitorStrategy::Cursor,
            ),
        ],
    );
    sy += 30.0;
    p.slider_row(
        right_x,
        right_w,
        sy,
        "距底部",
        SliderKind::Offset,
        &format!("{}dp", ov.offset_bottom_dp),
        preview_fraction(SliderKind::Offset, &ov),
    );
}

#[allow(clippy::too_many_arguments)]
fn draw_preview_card(
    p: &mut Painter<'_>,
    stage_x: f32,
    stage_y: f32,
    stage_w: f32,
    stage_h: f32,
    state: &ViewState<'_>,
    light: bool,
) {
    let cfg = state.config;
    let alpha = cfg.osd.opacity.clamp(0.0, 1.0);
    let f = (0.56_f32)
        .max(0.56 * cfg.osd.scale.clamp(0.8, 1.5))
        .min(0.80);
    let cw = 180.0 * f;
    let ch = 140.0 * f;
    let cx = stage_x + (stage_w - cw) / 2.0;
    let cy = stage_y + (stage_h - ch) / 2.0;
    let radius = 24.0 * f;

    let key = state.preview_key;
    let on = state.preview_on;
    let title = key.title();
    let state_text = if on { "已开启" } else { "已关闭" };

    // Soft shadow behind the mini card.
    p.fill_round(
        cx - 4.0,
        cy + 2.0,
        cw + 8.0,
        ch + 6.0,
        radius + 2.0,
        rgba(0, 0, 0, 0.22 * alpha),
    );

    // Base tint + highlight.
    if light {
        p.fill_round(cx, cy, cw, ch, radius, rgba(236, 246, 255, 0.62 * alpha));
        let g = p.linear_brush(
            cx,
            cy,
            cx + cw,
            cy + ch,
            &[
                (0.0, rgba(255, 255, 255, 0.34 * alpha)),
                (0.42, rgba(255, 255, 255, 0.10 * alpha)),
                (0.56, rgba(200, 240, 255, 0.16 * alpha)),
                (1.0, rgba(255, 255, 255, 0.04 * alpha)),
            ],
        );
        if let Some(g) = g {
            let r = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: cx,
                    top: cy,
                    right: cx + cw,
                    bottom: cy + ch,
                },
                radiusX: radius,
                radiusY: radius,
            };
            unsafe { p.ctx.FillRoundedRectangle(&r, &g) };
        }
        p.stroke_round(
            cx,
            cy,
            cw,
            ch,
            radius,
            rgba(255, 255, 255, 0.92 * alpha),
            (1.1 * f).max(0.8),
        );
    } else {
        p.fill_round(cx, cy, cw, ch, radius, rgba(10, 16, 24, 0.66 * alpha));
        let g = p.linear_brush(
            cx,
            cy,
            cx + cw,
            cy + ch,
            &[
                (0.0, rgba(255, 255, 255, 0.12 * alpha)),
                (0.45, rgba(255, 255, 255, 0.03 * alpha)),
                (0.60, rgba(255, 255, 255, 0.02 * alpha)),
                (1.0, rgba(76, 194, 255, 0.06 * alpha)),
            ],
        );
        if let Some(g) = g {
            let r = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: cx,
                    top: cy,
                    right: cx + cw,
                    bottom: cy + ch,
                },
                radiusX: radius,
                radiusY: radius,
            };
            unsafe { p.ctx.FillRoundedRectangle(&r, &g) };
        }
        p.stroke_round(
            cx,
            cy,
            cw,
            ch,
            radius,
            rgba(255, 255, 255, 0.34 * alpha),
            (1.0 * f).max(0.7),
        );
    }

    // Status dot
    let dot_x = cx + cw - 18.0 * f;
    let dot_y = cy + 18.0 * f;
    if on {
        p.fill_ellipse(
            dot_x,
            dot_y,
            7.0 * f,
            7.0 * f,
            rgba(76, 194, 255, 0.16 * alpha),
        );
        p.fill_ellipse(dot_x, dot_y, 3.0 * f, 3.0 * f, rgba(76, 194, 255, alpha));
    } else {
        let c = if light {
            rgba(12, 22, 32, 0.24 * alpha)
        } else {
            rgba(255, 255, 255, 0.22 * alpha)
        };
        p.fill_ellipse(dot_x, dot_y, 3.0 * f, 3.0 * f, c);
    }

    // Glyph
    let glyph = match key {
        LockKey::Caps => {
            if on {
                "A"
            } else {
                "a"
            }
        }
        LockKey::Num => "1",
        LockKey::Scroll => "⇅",
    };
    let (font, glyph_size, glyph_weight) = match key {
        LockKey::Scroll => (w!("Segoe UI Symbol"), 52.0 * f, DWRITE_FONT_WEIGHT_REGULAR),
        _ => (
            w!("Segoe UI Variable Display"),
            62.0 * f,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
        ),
    };
    let glyph_color = if light {
        rgba(3, 13, 22, alpha)
    } else {
        rgba(255, 255, 255, 0.98 * alpha)
    };
    p.text_font(
        glyph,
        cx,
        cy + 18.0 * f,
        cw,
        76.0 * f,
        glyph_size,
        glyph_weight,
        glyph_color,
        DWRITE_TEXT_ALIGNMENT_CENTER,
        DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
        false,
        font,
    );

    // Meta row
    let title_size = 12.0 * f;
    let title_color = if light {
        rgba(3, 10, 18, 0.90 * alpha)
    } else {
        rgba(255, 255, 255, 0.66 * alpha)
    };
    let state_color = if on {
        if light {
            rgba(0, 79, 148, alpha)
        } else {
            rgba(76, 194, 255, alpha)
        }
    } else if light {
        rgba(3, 10, 18, 0.76 * alpha)
    } else {
        rgba(255, 255, 255, 0.44 * alpha)
    };
    let gap = 5.0 * f;
    let title_w = p.text_width(title, title_size, DWRITE_FONT_WEIGHT_REGULAR);
    let state_w = p.text_width(state_text, title_size, DWRITE_FONT_WEIGHT_SEMI_BOLD);
    let total = title_w + state_w + gap;
    let start_x = cx + (cw - total) / 2.0;
    let meta_y = cy + 95.0 * f;
    p.text(
        title,
        start_x,
        meta_y,
        title_w + 4.0,
        20.0 * f,
        title_size,
        DWRITE_FONT_WEIGHT_REGULAR,
        title_color,
        DWRITE_TEXT_ALIGNMENT_LEADING,
        DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
        false,
    );
    p.text(
        state_text,
        start_x + title_w + gap,
        meta_y,
        state_w + 4.0,
        20.0 * f,
        title_size,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        state_color,
        DWRITE_TEXT_ALIGNMENT_LEADING,
        DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
        false,
    );

    // Clicking the card toggles the previewed state.
    p.hotspots.push(Hotspot {
        x: cx,
        y: cy,
        w: cw,
        h: ch,
        action: Action::PreviewKey(key),
        track: None,
    });
}

fn draw_about_page(p: &mut Painter<'_>, state: &ViewState<'_>) {
    let _ = state;
    let cx = 212.0;
    let cw = 526.0;
    let col_w = (cw - 12.0) / 2.0;

    // Hero row
    draw_app_mark(p, cx, 108.0, 44.0, 12.0);
    p.text(
        "SmartKey",
        cx + 56.0,
        108.0,
        180.0,
        24.0,
        18.0,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        p.p.text,
        DWRITE_TEXT_ALIGNMENT_LEADING,
        DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
        false,
    );
    p.chip(cx + cw, 120.0, &format!("v{}", env!("CARGO_PKG_VERSION")));
    p.text(
        "轻量、快速的 Windows 11 锁键提示工具",
        cx + 56.0,
        132.0,
        320.0,
        18.0,
        11.0,
        DWRITE_FONT_WEIGHT_REGULAR,
        p.p.text2,
        DWRITE_TEXT_ALIGNMENT_LEADING,
        DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
        false,
    );

    let grid_y = 168.0;
    let card_h = 144.0;
    let gap = 12.0;

    // Runtime card
    let x = cx;
    let y = grid_y;
    p.card(x, y, col_w, card_h);
    p.card_title(x, y, "运行环境");
    let rows = [
        ("系统", "Windows 11 22H2+ · x64"),
        ("渲染", "Rust · Win32 · Direct2D"),
        ("常驻", "系统托盘 · 单实例"),
    ];
    let mut ry = y + 36.0;
    for (label, value) in rows {
        p.row_label(x + 14.0, ry + 15.0, label);
        p.text(
            value,
            x + 90.0,
            ry,
            col_w - 104.0,
            30.0,
            10.5,
            DWRITE_FONT_WEIGHT_MEDIUM,
            p.p.text2,
            DWRITE_TEXT_ALIGNMENT_TRAILING,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
        );
        ry += 32.0;
    }

    // Privacy card
    let x = cx + col_w + gap;
    let y = grid_y;
    p.card(x, y, col_w, card_h);
    p.card_title(x, y, "隐私");
    p.text(
        "不联网、不收集遥测，也不记录任何输入内容。只读取 Caps Lock、Num Lock 与 Scroll Lock 的开关状态。",
        x + 14.0,
        y + 38.0,
        col_w - 28.0,
        60.0,
        10.5,
        DWRITE_FONT_WEIGHT_REGULAR,
        p.p.text2,
        DWRITE_TEXT_ALIGNMENT_LEADING,
        DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
        true,
    );
    p.text(
        "配置仅保存在本机用户目录，可随时删除。",
        x + 14.0,
        y + 102.0,
        col_w - 28.0,
        30.0,
        10.5,
        DWRITE_FONT_WEIGHT_REGULAR,
        p.p.text2,
        DWRITE_TEXT_ALIGNMENT_LEADING,
        DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
        true,
    );

    // Docs card
    let x = cx;
    let y = grid_y + card_h + gap;
    p.card(x, y, col_w, card_h);
    p.card_title(x, y, "文档");
    let docs = [
        ("需求规格", "v0.1"),
        ("技术方案", "v0.1"),
        ("项目主页", "github.com/Young-ZJ66/SmartKey"),
    ];
    let mut ry = y + 36.0;
    for (label, value) in docs {
        p.row_label(x + 14.0, ry + 15.0, label);
        p.text(
            value,
            x + 78.0,
            ry,
            col_w - 92.0,
            30.0,
            10.0,
            DWRITE_FONT_WEIGHT_MEDIUM,
            p.p.text2,
            DWRITE_TEXT_ALIGNMENT_TRAILING,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
        );
        ry += 32.0;
    }

    // Update card
    let x = cx + col_w + gap;
    let y = grid_y + card_h + gap;
    p.card(x, y, col_w, card_h);
    p.card_title(x, y, "更新");
    p.row_label(x + 14.0, y + 51.0, "当前版本");
    p.chip(
        x + col_w - 14.0,
        y + 51.0,
        &format!("v{}", env!("CARGO_PKG_VERSION")),
    );
    p.row_label(x + 14.0, y + 83.0, "更新通道");
    p.chip(x + col_w - 14.0, y + 83.0, "手动检查");
    p.ghost_button(
        x + 14.0,
        y + 102.0,
        96.0,
        28.0,
        "检查更新",
        Action::CheckUpdates,
    );
}

fn draw_toast(p: &mut Painter<'_>, text: &str) {
    let w = (p.text_width(text, 11.5, DWRITE_FONT_WEIGHT_MEDIUM) + 32.0).max(120.0);
    let h = 32.0;
    let x = (WINDOW_W - w) / 2.0;
    let y = WINDOW_H - 46.0;
    p.fill_round(x, y, w, h, 10.0, rgba(18, 24, 32, 0.92));
    p.stroke_round(x, y, w, h, 10.0, rgba(255, 255, 255, 0.12), 1.0);
    p.text(
        text,
        x,
        y,
        w,
        h,
        11.5,
        DWRITE_FONT_WEIGHT_MEDIUM,
        rgba(255, 255, 255, 0.96),
        DWRITE_TEXT_ALIGNMENT_CENTER,
        DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
        false,
    );
}

pub unsafe fn paint_settings(
    ctx: &ID2D1DeviceContext,
    dwrite: &IDWriteFactory,
    state: &ViewState<'_>,
) -> Vec<Hotspot> {
    let mut painter = Painter {
        ctx,
        dwrite,
        p: palette(state.system_light),
        hover: state.hover,
        active: state.active,
        hotspots: Vec::new(),
    };

    painter.fill_rect(0.0, 0.0, WINDOW_W, WINDOW_H, painter.p.window_tint);
    draw_sidebar(&mut painter, state);
    painter.fill_rect(0.0, TITLE_H - 0.5, WINDOW_W, 1.0, painter.p.divider);
    draw_titlebar(&mut painter);

    match state.page {
        Page::General => draw_general_page(&mut painter, state),
        Page::Osd => draw_osd_page(&mut painter, state),
        Page::About => draw_about_page(&mut painter, state),
    }

    // Page header sits above the page body; draw it last for consistent top layer.
    match state.page {
        Page::General => draw_page_header(&mut painter, "常规", "启动与行为", true),
        Page::Osd => draw_page_header(&mut painter, "OSD", "锁键提示", true),
        Page::About => draw_page_header(&mut painter, "关于", "SmartKey", false),
    }

    if let Some(toast) = state.toast {
        draw_toast(&mut painter, toast);
    }

    painter.hotspots
}
