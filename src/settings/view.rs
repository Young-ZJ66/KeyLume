use std::ffi::c_void;
use std::mem::ManuallyDrop;

use windows::core::{w, Interface, PCWSTR};
use windows::Foundation::Numerics::{Matrix3x2, Vector2};
use windows::Win32::Graphics::Direct2D::Common::{
    ID2D1SimplifiedGeometrySink, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_BEZIER_SEGMENT, D2D1_COLOR_F,
    D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_END_CLOSED, D2D1_FILL_MODE_ALTERNATE,
    D2D1_FILL_MODE_WINDING, D2D1_GRADIENT_STOP, D2D1_PIXEL_FORMAT, D2D_RECT_F, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    ID2D1Brush, ID2D1DeviceContext, ID2D1Geometry, ID2D1GradientStopCollection,
    ID2D1LinearGradientBrush, ID2D1RadialGradientBrush, ID2D1RenderTarget, ID2D1SolidColorBrush,
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_BITMAP_OPTIONS_NONE, D2D1_BITMAP_PROPERTIES1,
    D2D1_ELLIPSE, D2D1_EXTEND_MODE_CLAMP, D2D1_GAMMA_2_2, D2D1_INTERPOLATION_MODE_LINEAR,
    D2D1_LAYER_OPTIONS1_NONE, D2D1_LAYER_PARAMETERS1, D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES,
    D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES, D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::DirectWrite::{
    IDWriteFactory, IDWriteFontCollection, IDWriteTextFormat, IDWriteTextLayout,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT,
    DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_FONT_WEIGHT_REGULAR, DWRITE_FONT_WEIGHT_SEMI_BOLD,
    DWRITE_PARAGRAPH_ALIGNMENT, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT,
    DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING,
    DWRITE_TEXT_METRICS, DWRITE_WORD_WRAPPING_NO_WRAP, DWRITE_WORD_WRAPPING_WRAP,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;

use crate::config::{
    osd_effective_percent, osd_matching_preset, Config, PositionPreset, ThemeMode, UpdateChannel,
    UpdateSource, FONT_SIZE_DEFAULT, FONT_SIZE_MAX, FONT_SIZE_MIN,
};
use crate::i18n::{t, tf, Lang};
use crate::input::LockKey;
use crate::osd::paint::{dot_palette, text_colors};
use crate::platform::{windows_version_string, MonitorDescriptor};
use crate::update::UpdateStatus;

pub const WINDOW_W: f32 = 760.0;
pub const WINDOW_H: f32 = 600.0;
pub const TITLE_H: f32 = 44.0;
pub const SIDEBAR_W: f32 = 190.0;
pub const BTN_W: f32 = 36.0;
pub const BTN_H: f32 = 28.0;
/// The row-label text (e.g. "Start with Windows / 开机自动启动") is designed at
/// 11.5 logical px at the original 100% scale. `general.fontSize` sets that
/// body text size directly in logical px (96 DPI): 13 px means 13 logical px.
const BODY_FONT_BASE_DP: f32 = 11.5;

pub type ButtonRect = (f32, f32, f32, f32);

pub fn title_buttons(view_w: f32) -> (ButtonRect, ButtonRect, ButtonRect) {
    let close_x = view_w - 10.0 - BTN_W;
    let max_x = close_x - BTN_W - 4.0;
    let min_x = max_x - BTN_W - 4.0;
    (
        (min_x, 8.0, BTN_W, BTN_H),
        (max_x, 8.0, BTN_W, BTN_H),
        (close_x, 8.0, BTN_W, BTN_H),
    )
}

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
    PosX,
    PosY,
}

pub const TOGGLE_COUNT: usize = 9;

#[derive(Clone, Copy, Debug, Default)]
pub struct ToggleAnim {
    pub pos: f32,
    pub vel: f32,
    pub target: f32,
}

impl ToggleAnim {
    pub fn at(on: bool) -> Self {
        let v = if on { 1.0 } else { 0.0 };
        Self {
            pos: v,
            vel: 0.0,
            target: v,
        }
    }
}

pub fn toggle_slot(action: Action) -> Option<usize> {
    match action {
        Action::ToggleAutoStart => Some(0),
        Action::ToggleKey(LockKey::Caps) => Some(1),
        Action::ToggleKey(LockKey::Num) => Some(2),
        Action::ToggleKey(LockKey::Scroll) => Some(3),
        Action::ToggleRealGlass => Some(4),
        Action::ToggleHideTray => Some(5),
        Action::ToggleRunAsAdmin => Some(6),
        Action::ToggleAutoCheckUpdates => Some(7),
        Action::ToggleAutoDownloadUpdates => Some(8),
        _ => None,
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Action {
    Nav(Page),
    Minimize,
    Maximize,
    Close,
    ToggleAutoStart,
    ToggleRunAsAdmin,
    ToggleHideTray,
    ToggleAutoCheckUpdates,
    ToggleAutoDownloadUpdates,
    ToggleLanguageMenu,
    SelectLanguage(usize),
    Theme(ThemeMode),
    GeneralTheme(ThemeMode),
    ToggleChannelMenu,
    SelectChannel(usize),
    ToggleSourceMenu,
    SelectSource(usize),
    FocusFontSize,
    ToggleSidebar,
    ToggleKey(LockKey),
    ToggleRealGlass,
    Slider(SliderKind),
    ToggleMonitorMenu,
    SelectMonitor(usize),
    SelectMonitorCursor,
    TogglePositionMenu,
    SelectPositionPreset(usize),
    PreviewKey(LockKey),
    DesktopPreview,
    OpenGithub,
    OpenChangelog,
    OpenFeedback,
    CheckUpdates,
    DownloadUpdate,
    CancelDownload,
    RetryUpdate,
    InstallUpdate,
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
    pub ui_light: bool,
    pub sidebar_collapsed: bool,
    pub sidebar_progress: f32,
    pub toast: Option<&'a str>,
    pub lang: Lang,
    pub monitors: &'a [MonitorDescriptor],
    pub language_open: bool,
    pub monitor_open: bool,
    pub position_open: bool,
    pub channel_open: bool,
    pub source_open: bool,
    pub editing_font_size: bool,
    pub font_size_buffer: &'a str,
    pub toggles: [ToggleAnim; TOGGLE_COUNT],
    pub checking_update: bool,
    pub update_phase: u32,
    pub update_status: &'a UpdateStatus,
    pub view_w: f32,
    pub view_h: f32,
    pub maximized: bool,
    pub scroll_y: f32,
    /// Action that owns the keyboard focus while focus cues are visible.
    pub focus: Option<Action>,
    /// System high-contrast palette; `Some` switches every surface to opaque
    /// system colours so the window follows the user's contrast theme.
    pub high_contrast: Option<HighContrastColors>,
    /// Control that should show a tooltip this frame (hover dwell or keyboard focus).
    pub tooltip: Option<Action>,
}

/// GPU-rendered refraction pixels for the settings preview card. Produced by
/// the same `RefractionPipeline` as the live OSD; passed to the painter as a
/// premultiplied BGRA bitmap.
pub struct PreviewGlass {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

/// System colours resolved from the active high-contrast theme.
#[derive(Clone, Copy)]
pub struct HighContrastColors {
    pub window: D2D1_COLOR_F,
    pub window_text: D2D1_COLOR_F,
    pub highlight: D2D1_COLOR_F,
    pub highlight_text: D2D1_COLOR_F,
    pub button_face: D2D1_COLOR_F,
    pub button_text: D2D1_COLOR_F,
    pub hotlight: D2D1_COLOR_F,
    pub window_frame: D2D1_COLOR_F,
    pub info_bg: D2D1_COLOR_F,
    pub info_text: D2D1_COLOR_F,
}

/// Converts a Win32 `COLORREF` (0x00BBGGRR) into an opaque D2D colour.
pub fn colorref_to_d2d(color: u32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: (color & 0xFF) as f32 / 255.0,
        g: ((color >> 8) & 0xFF) as f32 / 255.0,
        b: ((color >> 16) & 0xFF) as f32 / 255.0,
        a: 1.0,
    }
}

/// One step of the keyboard focus order, captured before hotspots are clipped
/// to the viewport so focus can scroll off-screen controls into view.
#[derive(Clone, Copy, Debug)]
pub struct FocusTarget {
    pub action: Action,
    /// Content-space coordinates (before scroll is subtracted).
    pub y: f32,
    pub h: f32,
    /// True for page controls that scroll with the content column.
    pub scrollable: bool,
}

pub struct PaintOutput {
    pub hotspots: Vec<Hotspot>,
    pub focus_order: Vec<FocusTarget>,
    pub a11y: Vec<A11yNode>,
}

/// UI Automation control type of a painted control.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum A11yRole {
    Button,
    CheckBox,
    ComboBox,
    Edit,
    Hyperlink,
    ListItem,
    RadioButton,
    Slider,
    TabItem,
}

/// Range state exposed through `IRangeValueProvider`.
#[derive(Clone, Copy, Debug)]
pub struct A11yRange {
    pub min: f64,
    pub max: f64,
    pub value: f64,
    pub small_change: f64,
    pub large_change: f64,
}

/// Accessibility description of one visible control, in window dp coordinates.
#[derive(Clone, Debug)]
pub struct A11yNode {
    pub action: Action,
    pub role: A11yRole,
    pub name: String,
    pub help: String,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub toggle_on: Option<bool>,
    pub range: Option<A11yRange>,
    pub expanded: Option<bool>,
    pub selected: Option<bool>,
    pub value: Option<String>,
}

/// Shared geometry for the slim scrollbar so painting and hit-testing agree.
#[derive(Clone, Copy, Debug)]
pub struct ScrollBarMetrics {
    pub track_x: f32,
    pub track_y: f32,
    pub track_h: f32,
    pub thumb_y: f32,
    pub thumb_h: f32,
    pub max_scroll: f32,
}

pub fn scroll_bar_metrics(
    view_w: f32,
    view_h: f32,
    content_bottom: f32,
    scroll_y: f32,
) -> Option<ScrollBarMetrics> {
    let max_scroll = (content_bottom + 16.0 - view_h).max(0.0);
    if max_scroll <= 0.0 {
        return None;
    }
    let track_x = view_w - 9.0;
    let track_y = TITLE_H + 12.0;
    let track_h = (view_h - TITLE_H - 24.0).max(20.0);
    let visible = (view_h - TITLE_H).max(1.0);
    let frac = (visible / (visible + max_scroll)).clamp(0.1, 1.0);
    let thumb_h = (track_h * frac).max(24.0);
    let thumb_y = track_y + (track_h - thumb_h) * (scroll_y / max_scroll).clamp(0.0, 1.0);
    Some(ScrollBarMetrics {
        track_x,
        track_y,
        track_h,
        thumb_y,
        thumb_h,
        max_scroll,
    })
}

/// Vertical spacing follows the user's font-size setting relative to the
/// default 13 px, so larger fonts get taller rows/cards and smaller fonts get
/// tighter layouts instead of only scaling glyphs in fixed boxes.
fn spacing_scale(font_size: u32) -> f32 {
    font_size.clamp(FONT_SIZE_MIN, FONT_SIZE_MAX) as f32 / FONT_SIZE_DEFAULT as f32
}

/// Shared geometry for the three OSD cards. At the default 13 px this returns
/// the original y=52/260/792, h=192/516/280 layout; with larger fonts the cards
/// grow with their content and keep consistent 16 dp-equivalent gaps.
fn osd_card_geometry(font_size: u32) -> (f32, f32, f32, f32, f32, f32) {
    let sp = spacing_scale(font_size);
    let gap = 16.0 * sp;
    let y1 = 52.0;
    let h1 = 180.0 * sp + 12.0;
    let y2 = y1 + h1 + gap;
    let h2 = 482.0 * sp + 34.0;
    let y3 = y2 + h2 + gap;
    let h3 = 252.0 * sp + 28.0;
    (y1, h1, y2, h2, y3, h3)
}

pub fn page_content_bottom(page: Page, font_size: u32) -> f32 {
    let sp = spacing_scale(font_size);
    match page {
        Page::General => 52.0 + 528.0 * sp,
        Page::Osd => {
            let (_, _, _, _, y3, h3) = osd_card_geometry(font_size);
            y3 + h3
        }
        Page::About => 560.0,
    }
}

pub fn sidebar_width(progress: f32) -> f32 {
    let p = progress.clamp(0.0, 1.0);
    SIDEBAR_W + (64.0 - SIDEBAR_W) * p
}

fn content_rect(state: &ViewState<'_>) -> (f32, f32) {
    let side = sidebar_width(state.sidebar_progress);
    // Keep the settings column readable on wide/maximized windows: beyond
    // ~820 dp the card stops stretching and stays centered in the content area.
    let avail = (state.view_w - side - 32.0).clamp(526.0, 820.0);
    let cx = side + (state.view_w - side - avail) / 2.0;
    (cx, avail)
}

/// Stage dimensions and mini-card scale used by the OSD preview. Shared with
/// the preview glass renderer so the backdrop sample matches the stage pixels.
pub fn preview_stage_metrics(
    view_w: f32,
    sidebar_progress: f32,
    font_size: u32,
    osd_scale: f32,
) -> (f32, f32, f32) {
    let side = sidebar_width(sidebar_progress);
    let avail = (view_w - side - 32.0).clamp(526.0, 820.0);
    let sp = spacing_scale(font_size);
    (avail - 28.0, 132.0 * sp, 0.52 * osd_scale)
}

enum PathTok {
    Cmd(char),
    Num(f32),
}

fn tokenize_svg_path(d: &str) -> Vec<PathTok> {
    let chars: Vec<char> = d.chars().collect();
    let mut i = 0usize;
    let mut out = Vec::new();
    while i < chars.len() {
        let c = chars[i];
        if c.is_ascii_alphabetic() {
            out.push(PathTok::Cmd(c));
            i += 1;
        } else if c == ',' || c.is_whitespace() {
            i += 1;
        } else {
            let start = i;
            if c == '-' || c == '+' {
                i += 1;
            }
            let mut dot = false;
            while i < chars.len() {
                let ch = chars[i];
                if ch.is_ascii_digit() {
                    i += 1;
                } else if ch == '.' && !dot {
                    dot = true;
                    i += 1;
                } else {
                    break;
                }
            }
            if let Ok(v) = chars[start..i].iter().collect::<String>().parse::<f32>() {
                out.push(PathTok::Num(v));
            } else {
                i += 1;
            }
        }
    }
    out
}

fn take_path_num(tokens: &[PathTok], i: &mut usize) -> Option<f32> {
    match tokens.get(*i) {
        Some(PathTok::Num(v)) => {
            *i += 1;
            Some(*v)
        }
        _ => None,
    }
}

/// Official GitHub mark path (Simple Icons, 24×24) converted to scaled Béziers.
fn github_path_segments(
    ox: f32,
    oy: f32,
    scale: f32,
) -> Option<(Vector2, Vec<D2D1_BEZIER_SEGMENT>)> {
    const PATH: &str = "M12 .297c-6.63 0-12 5.373-12 12 0 5.303 3.438 9.8 8.205 11.385.6.113.82-.258.82-.577 0-.285-.01-1.04-.015-2.04-3.338.724-4.042-1.61-4.042-1.61C4.422 18.07 3.633 17.7 3.633 17.7c-1.087-.744.084-.729.084-.729 1.205.084 1.838 1.236 1.838 1.236 1.07 1.835 2.809 1.305 3.495.998.108-.776.417-1.305.76-1.605-2.665-.3-5.466-1.332-5.466-5.93 0-1.31.465-2.38 1.235-3.22-.135-.303-.54-1.523.105-3.176 0 0 1.005-.322 3.3 1.23.96-.267 1.98-.399 3-.405 1.02.006 2.04.138 3 .405 2.28-1.552 3.285-1.23 3.285-1.23.645 1.653.24 2.873.12 3.176.765.84 1.23 1.91 1.23 3.22 0 4.61-2.805 5.625-5.475 5.92.42.36.81 1.096.81 2.22 0 1.606-.015 2.896-.015 3.286 0 .315.21.69.825.57C20.565 22.092 24 17.592 24 12.297c0-6.627-5.373-12-12-12";
    let tokens = tokenize_svg_path(PATH);
    let map = |px: f32, py: f32| Vector2 {
        x: ox + px * scale,
        y: oy + py * scale,
    };
    let mut idx = 0usize;
    let mut cmd = ' ';
    let (mut x, mut y) = (0.0f32, 0.0f32);
    let mut start: Option<Vector2> = None;
    let mut segments = Vec::new();
    while idx < tokens.len() {
        if let Some(PathTok::Cmd(c)) = tokens.get(idx) {
            cmd = *c;
            idx += 1;
            if cmd == 'Z' || cmd == 'z' {
                continue;
            }
        }
        match cmd {
            'M' => {
                x = take_path_num(&tokens, &mut idx)?;
                y = take_path_num(&tokens, &mut idx)?;
                if start.is_none() {
                    start = Some(map(x, y));
                }
                cmd = 'L';
            }
            'm' => {
                x += take_path_num(&tokens, &mut idx)?;
                y += take_path_num(&tokens, &mut idx)?;
                if start.is_none() {
                    start = Some(map(x, y));
                }
                cmd = 'l';
            }
            'C' => {
                let x1 = take_path_num(&tokens, &mut idx)?;
                let y1 = take_path_num(&tokens, &mut idx)?;
                let x2 = take_path_num(&tokens, &mut idx)?;
                let y2 = take_path_num(&tokens, &mut idx)?;
                let x3 = take_path_num(&tokens, &mut idx)?;
                let y3 = take_path_num(&tokens, &mut idx)?;
                segments.push(D2D1_BEZIER_SEGMENT {
                    point1: map(x1, y1),
                    point2: map(x2, y2),
                    point3: map(x3, y3),
                });
                x = x3;
                y = y3;
            }
            'c' => {
                let dx1 = take_path_num(&tokens, &mut idx)?;
                let dy1 = take_path_num(&tokens, &mut idx)?;
                let dx2 = take_path_num(&tokens, &mut idx)?;
                let dy2 = take_path_num(&tokens, &mut idx)?;
                let dx3 = take_path_num(&tokens, &mut idx)?;
                let dy3 = take_path_num(&tokens, &mut idx)?;
                segments.push(D2D1_BEZIER_SEGMENT {
                    point1: map(x + dx1, y + dy1),
                    point2: map(x + dx2, y + dy2),
                    point3: map(x + dx3, y + dy3),
                });
                x += dx3;
                y += dy3;
            }
            'L' => {
                x = take_path_num(&tokens, &mut idx)?;
                y = take_path_num(&tokens, &mut idx)?;
            }
            'l' => {
                x += take_path_num(&tokens, &mut idx)?;
                y += take_path_num(&tokens, &mut idx)?;
            }
            _ => break,
        }
    }
    Some((start?, segments))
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

fn mix(a: D2D1_COLOR_F, b: D2D1_COLOR_F, f: f32) -> D2D1_COLOR_F {
    let f = f.clamp(0.0, 1.0);
    D2D1_COLOR_F {
        r: a.r + (b.r - a.r) * f,
        g: a.g + (b.g - a.g) * f,
        b: a.b + (b.b - a.b) * f,
        a: a.a + (b.a - a.a) * f,
    }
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
    divider: D2D1_COLOR_F,
    hover_bg: D2D1_COLOR_F,
    nav_active_bg: D2D1_COLOR_F,
    switch_off: D2D1_COLOR_F,
    track: D2D1_COLOR_F,
    thumb: D2D1_COLOR_F,
    knob_border: D2D1_COLOR_F,
    slider_thumb: D2D1_COLOR_F,
    slider_thumb_ring: D2D1_COLOR_F,
    chip_bg: D2D1_COLOR_F,
    chip_border: D2D1_COLOR_F,
    chip_text: D2D1_COLOR_F,
    close_hover: D2D1_COLOR_F,
    success: D2D1_COLOR_F,
    panel_bg: D2D1_COLOR_F,
    tooltip_bg: D2D1_COLOR_F,
    tooltip_text: D2D1_COLOR_F,
    tooltip_border: D2D1_COLOR_F,
    window_bg: D2D1_COLOR_F,
    high_contrast: bool,
    is_light: bool,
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
            divider: rgba(8, 18, 28, 0.08),
            hover_bg: rgba(8, 18, 28, 0.06),
            nav_active_bg: rgba(0, 120, 212, 0.12),
            // Off track needs >= 3:1 against the card and the knob >= 3:1
            // against the track, so the off state stays legible.
            switch_off: rgba(8, 18, 28, 0.46),
            track: rgba(8, 18, 28, 0.13),
            thumb: rgba(255, 255, 255, 1.0),
            knob_border: rgba(8, 18, 28, 0.28),
            // White on white was invisible at rest; the accent fill with a white
            // ring keeps the handle distinct from card, filled and empty track.
            slider_thumb: rgba(0, 120, 212, 1.0),
            slider_thumb_ring: rgba(255, 255, 255, 1.0),
            chip_bg: rgba(255, 255, 255, 0.58),
            chip_border: rgba(8, 18, 28, 0.10),
            chip_text: rgba(8, 18, 28, 0.66),
            close_hover: rgba(226, 17, 35, 0.94),
            success: rgba(42, 160, 94, 1.0),
            panel_bg: rgba(250, 252, 255, 1.0),
            tooltip_bg: rgba(28, 36, 48, 0.97),
            tooltip_text: rgba(255, 255, 255, 1.0),
            tooltip_border: rgba(255, 255, 255, 0.16),
            window_bg: rgba(244, 247, 252, 1.0),
            high_contrast: false,
            is_light: true,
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
            divider: rgba(255, 255, 255, 0.08),
            hover_bg: rgba(255, 255, 255, 0.07),
            nav_active_bg: rgba(76, 194, 255, 0.13),
            switch_off: rgba(255, 255, 255, 0.36),
            track: rgba(255, 255, 255, 0.14),
            thumb: rgba(245, 250, 255, 1.0),
            knob_border: rgba(4, 16, 24, 0.32),
            slider_thumb: rgba(245, 250, 255, 1.0),
            slider_thumb_ring: rgba(4, 16, 24, 0.40),
            chip_bg: rgba(255, 255, 255, 0.07),
            chip_border: rgba(255, 255, 255, 0.11),
            chip_text: rgba(230, 240, 250, 0.66),
            close_hover: rgba(226, 17, 35, 0.94),
            success: rgba(92, 224, 164, 1.0),
            panel_bg: rgba(26, 32, 42, 1.0),
            tooltip_bg: rgba(52, 62, 78, 0.98),
            tooltip_text: rgba(245, 250, 255, 1.0),
            tooltip_border: rgba(255, 255, 255, 0.18),
            window_bg: rgba(22, 28, 37, 1.0),
            high_contrast: false,
            is_light: false,
        }
    }
}

/// High-contrast palette built exclusively from system colours. Every surface
/// is opaque and decorative tints/gradients are replaced with solid system
/// highlight/selection colours so the window tracks contrast themes live.
fn hc_palette(hc: &HighContrastColors) -> Palette {
    Palette {
        accent: hc.highlight,
        accent_ink: hc.highlight_text,
        accent_text: hc.hotlight,
        text: hc.window_text,
        text2: hc.window_text,
        card_bg: hc.window,
        card_border: hc.window_frame,
        divider: hc.window_frame,
        hover_bg: hc.button_face,
        nav_active_bg: hc.highlight,
        switch_off: hc.window_text,
        track: hc.window_text,
        thumb: hc.window,
        knob_border: hc.highlight_text,
        slider_thumb: hc.highlight,
        slider_thumb_ring: hc.highlight_text,
        chip_bg: hc.button_face,
        chip_border: hc.button_text,
        chip_text: hc.button_text,
        close_hover: hc.highlight,
        success: hc.window_text,
        panel_bg: hc.window,
        tooltip_bg: hc.info_bg,
        tooltip_text: hc.info_text,
        tooltip_border: hc.window_frame,
        window_bg: hc.window,
        high_contrast: true,
        is_light: false,
    }
}

fn palette_for(state: &ViewState<'_>) -> Palette {
    if let Some(hc) = state.high_contrast.as_ref() {
        hc_palette(hc)
    } else {
        palette(state.ui_light)
    }
}

struct Painter<'a> {
    ctx: &'a ID2D1DeviceContext,
    dwrite: &'a IDWriteFactory,
    p: Palette,
    hover: Option<Action>,
    active: Option<SliderKind>,
    hotspots: Vec<Hotspot>,
    lang: Lang,
    toggles: [ToggleAnim; TOGGLE_COUNT],
    font_scale: f32,
    preview_glass: Option<&'a PreviewGlass>,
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

    /// Fills the official GitHub mark (Simple Icons 24×24 path, octocat in a circle).
    fn fill_github_mark(&self, cx: f32, cy: f32, size: f32, color: D2D1_COLOR_F) {
        let Some(brush) = self.brush(color) else {
            return;
        };
        let scale = size / 24.0;
        let Some((start, segments)) = github_path_segments(cx - size * 0.5, cy - size * 0.5, scale)
        else {
            return;
        };
        unsafe {
            let Ok(factory) = self.ctx.GetFactory() else {
                return;
            };
            let Ok(geometry) = factory.CreatePathGeometry() else {
                return;
            };
            let Ok(sink) = geometry.Open() else {
                return;
            };
            let Ok(simplified) = sink.cast::<ID2D1SimplifiedGeometrySink>() else {
                return;
            };
            simplified.SetFillMode(D2D1_FILL_MODE_WINDING);
            simplified.BeginFigure(start, D2D1_FIGURE_BEGIN_FILLED);
            simplified.AddBeziers(&segments);
            simplified.EndFigure(D2D1_FIGURE_END_CLOSED);
            if simplified.Close().is_ok() {
                self.ctx
                    .FillGeometry(&geometry, &brush, None::<&ID2D1Brush>);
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
        let locale = crate::platform::wide_null(self.lang.code());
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
                    PCWSTR(locale.as_ptr()),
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
        let scaled_h = h * self.font_scale;
        let scaled_y = y - (scaled_h - h) * 0.5;
        let family = crate::platform::wide_null(self.lang.font_family());
        self.text_font(
            text,
            x,
            scaled_y,
            w,
            scaled_h,
            size * self.font_scale,
            weight,
            color,
            halign,
            valign,
            wrap,
            PCWSTR(family.as_ptr()),
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn text_raw(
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
        let family = crate::platform::wide_null(self.lang.font_family());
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
            PCWSTR(family.as_ptr()),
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
        self.text_width_raw(text, size * self.font_scale, weight)
    }

    fn text_width_raw(&self, text: &str, size: f32, weight: DWRITE_FONT_WEIGHT) -> f32 {
        let family = crate::platform::wide_null(self.lang.font_family());
        let Some(format) = self.make_format(
            size,
            weight,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
            PCWSTR(family.as_ptr()),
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

    fn text_height_raw(&self, text: &str, size: f32, weight: DWRITE_FONT_WEIGHT) -> f32 {
        let family = crate::platform::wide_null(self.lang.font_family());
        let Some(format) = self.make_format(
            size,
            weight,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
            PCWSTR(family.as_ptr()),
        ) else {
            return size * 1.32;
        };
        let wide: Vec<u16> = text.encode_utf16().collect();
        unsafe {
            let Ok(layout): Result<IDWriteTextLayout, _> =
                self.dwrite.CreateTextLayout(&wide, &format, 1000.0, 1000.0)
            else {
                return size * 1.32;
            };
            let mut metrics = DWRITE_TEXT_METRICS::default();
            if layout.GetMetrics(&mut metrics).is_ok() && metrics.height > 0.0 {
                metrics.height
            } else {
                size * 1.32
            }
        }
    }

    #[allow(dead_code)]
    fn chip(&self, right: f32, center_y: f32, text: &str) {
        let w = (self.text_width(text, 10.0, DWRITE_FONT_WEIGHT_MEDIUM) + 18.0).max(36.0);
        let h = 24.0;
        let x = right - w;
        let y = center_y - h / 2.0;
        self.fill_round(x, y, w, h, h / 2.0, self.p.chip_bg);
        self.stroke_round(x, y, w, h, h / 2.0, self.p.chip_border, 1.0);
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
        self.fill_round(x, y, w, h, 16.0, self.p.card_bg);
        self.stroke_round(x, y, w, h, 16.0, self.p.card_border, 1.0);
    }

    fn card_title(&self, x: f32, y: f32, title: &str) {
        self.text(
            title,
            x + 16.0,
            y + 12.0,
            240.0,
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
            300.0,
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
        // Callers anchor the switch by its base 42x24 box; grow it about the
        // right-centre so larger UI fonts keep a proportional, centered switch.
        let s = self.font_scale.clamp(1.0, 1.3);
        let right = x + 42.0;
        let mid_y = y + 12.0;
        let w = 42.0 * s;
        let h = 24.0 * s;
        let x = right - w;
        let y = mid_y - h / 2.0;
        let hovered = self.hovered(action);
        if hovered {
            self.fill_round(
                x - 4.0,
                y - 4.0,
                w + 8.0,
                h + 8.0,
                10.0 * s,
                self.p.hover_bg,
            );
        }
        let (pos, vel) = match toggle_slot(action) {
            Some(i) => (self.toggles[i].pos, self.toggles[i].vel),
            None => (if on { 1.0 } else { 0.0 }, 0.0),
        };
        // Track colour follows the damped thumb so the state never snaps.
        let t = pos.clamp(0.0, 1.0);
        let bg = mix(self.p.switch_off, self.p.accent, t);
        self.fill_round(x, y, w, h, 6.0 * s, bg);
        // The knob slides on a spring and stretches with velocity, giving a
        // physical resistance feel while it settles.
        let stretch = (vel.abs() * 7.0).min(4.0) * s;
        let thumb_w = 16.0 * s + stretch;
        let min_cx = x + 12.0 * s;
        let max_cx = x + w - 12.0 * s;
        let center_x = min_cx + (max_cx - min_cx) * pos;
        let thumb_x = center_x - thumb_w / 2.0;
        let thumb_y = y + 4.0 * s;
        self.fill_round(thumb_x, thumb_y, thumb_w, 16.0 * s, 4.5 * s, self.p.thumb);
        if self.p.knob_border.a > 0.01 {
            self.stroke_round(
                thumb_x,
                thumb_y,
                thumb_w,
                16.0 * s,
                4.5 * s,
                self.p.knob_border,
                1.0,
            );
        }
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
        // Keep vertical padding when the user enlarges the UI font: the pill
        // height follows the text instead of letting glyphs touch its edges.
        let base_h = h;
        let grow = self.font_scale.clamp(1.0, 1.3);
        let h = base_h * grow;
        let y = y - (h - base_h) * 0.5;
        let r = 10.0;
        self.fill_round(x, y, w, h, r, self.p.chip_bg);
        self.stroke_round(x, y, w, h, r, self.p.chip_border, 1.0);
        if options.is_empty() {
            return;
        }
        let seg_w = (w - 6.0) / options.len() as f32;
        for (i, (label, action, selected)) in options.iter().enumerate() {
            let sx = x + 3.0 + seg_w * i as f32;
            let rect_w = seg_w - 2.0;
            if *selected {
                self.fill_round(sx, y + 3.0, rect_w, h - 6.0, 7.0, self.p.accent);
            } else if self.hovered(*action) {
                self.fill_round(sx, y + 3.0, rect_w, h - 6.0, 7.0, self.p.hover_bg);
            }
            self.text(
                label,
                sx,
                y + 3.0,
                rect_w,
                h - 6.0,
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
        let fs = self.font_scale.max(1.0);
        let cs = self.font_scale.clamp(1.0, 1.3);
        let track_x = card_x + 106.0 * fs;
        let value_w = 42.0 * fs;
        let value_x = card_x + card_w - 16.0 - value_w;
        let track_w = (value_x - 10.0 - track_x).max(24.0);
        let frac = fraction.clamp(0.0, 1.0);
        let thumb_x = track_x + track_w * frac;
        let active = self.active == Some(kind);
        let hovered = self.hovered(Action::Slider(kind));

        self.row_label(card_x + 16.0, center_y, label);
        self.fill_round(track_x, center_y - 2.5, track_w, 5.0, 2.5, self.p.track);
        self.fill_round(
            track_x,
            center_y - 2.5,
            (track_w * frac).max(0.0),
            5.0,
            2.5,
            self.p.accent,
        );
        let thumb_r = if active || hovered { 7.6 } else { 6.6 } * cs;
        if active || hovered {
            self.fill_ellipse(
                thumb_x,
                center_y,
                thumb_r + 3.5,
                thumb_r + 3.5,
                scale_alpha(self.p.accent, 0.18),
            );
        }
        self.fill_ellipse(thumb_x, center_y, thumb_r, thumb_r, self.p.slider_thumb);
        if self.p.slider_thumb_ring.a > 0.01 {
            self.stroke_ellipse(
                thumb_x,
                center_y,
                (thumb_r - 0.8).max(0.5),
                (thumb_r - 0.8).max(0.5),
                self.p.slider_thumb_ring,
                1.6,
            );
        }
        self.text(
            value_text,
            value_x,
            y,
            value_w,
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

    fn fit_button_width(
        &self,
        label: &str,
        font_size: f32,
        weight: DWRITE_FONT_WEIGHT,
        min_w: f32,
    ) -> f32 {
        (self.text_width(label, font_size, weight) + 30.0).max(min_w)
    }

    fn primary_button(&mut self, x: f32, y: f32, w: f32, h: f32, label: &str, action: Action) {
        let hovered = self.hovered(action);
        let r = 8.0;
        if hovered && !self.p.high_contrast {
            self.fill_round(
                x - 1.0,
                y + 1.0,
                w + 2.0,
                h + 2.0,
                r + 1.0,
                scale_alpha(self.p.accent, 0.22),
            );
        }
        // Light theme: white label on the accent needs >= 4.5:1 along the whole
        // gradient, so both stops stay at or below the accent's lightness.
        // Dark theme: dark ink on the bright cyan reads best with a light lift.
        let (top, bottom) = if self.p.is_light {
            (
                mix(
                    self.p.accent,
                    rgba(0, 0, 0, 1.0),
                    if hovered { 0.06 } else { 0.03 },
                ),
                mix(
                    self.p.accent,
                    rgba(0, 0, 0, 1.0),
                    if hovered { 0.24 } else { 0.18 },
                ),
            )
        } else {
            (
                mix(
                    self.p.accent,
                    rgba(255, 255, 255, 1.0),
                    if hovered { 0.26 } else { 0.14 },
                ),
                mix(
                    self.p.accent,
                    rgba(0, 0, 0, 1.0),
                    if hovered { 0.04 } else { 0.12 },
                ),
            )
        };
        if self.p.high_contrast {
            // High contrast: one solid system highlight fill with system
            // highlight text; gradients and translucent edges are dropped.
            self.fill_round(x, y, w, h, r, self.p.accent);
            self.stroke_round(x, y, w, h, r, self.p.accent_ink, 1.0);
        } else {
            if let Some(b) = self.linear_brush(x, y, x, y + h, &[(0.0, top), (1.0, bottom)]) {
                unsafe {
                    self.ctx.FillRoundedRectangle(
                        &D2D1_ROUNDED_RECT {
                            rect: D2D_RECT_F {
                                left: x,
                                top: y,
                                right: x + w,
                                bottom: y + h,
                            },
                            radiusX: r,
                            radiusY: r,
                        },
                        &b,
                    );
                }
            }
            self.stroke_round(x, y, w, h, r, rgba(255, 255, 255, 0.26), 1.0);
        }
        self.text(
            label,
            x,
            y,
            w,
            h,
            11.0,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            self.p.accent_ink,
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

    fn secondary_button(&mut self, x: f32, y: f32, w: f32, h: f32, label: &str, action: Action) {
        let hovered = self.hovered(action);
        let r = 8.0;
        let bg = if self.p.high_contrast {
            if hovered {
                self.p.accent
            } else {
                self.p.chip_bg
            }
        } else if hovered {
            scale_alpha(self.p.accent, 0.12)
        } else {
            self.p.chip_bg
        };
        let border = if self.p.high_contrast {
            self.p.chip_border
        } else if hovered {
            scale_alpha(self.p.accent, 0.50)
        } else {
            self.p.chip_border
        };
        self.fill_round(x, y, w, h, r, bg);
        self.stroke_round(x, y, w, h, r, border, 1.0);
        self.text(
            label,
            x,
            y,
            w,
            h,
            10.8,
            DWRITE_FONT_WEIGHT_MEDIUM,
            if hovered {
                if self.p.high_contrast {
                    self.p.accent_ink
                } else {
                    self.p.accent_text
                }
            } else {
                self.p.text
            },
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

    #[allow(clippy::too_many_arguments)]
    fn pill_button(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        label: &str,
        selected: bool,
        action: Action,
    ) {
        let hovered = self.hovered(action);
        let r = 8.0;
        let bg = if self.p.high_contrast {
            if selected {
                self.p.accent
            } else if hovered {
                self.p.hover_bg
            } else {
                self.p.chip_bg
            }
        } else if selected {
            scale_alpha(self.p.accent, 0.16)
        } else if hovered {
            scale_alpha(self.p.accent, 0.09)
        } else {
            self.p.chip_bg
        };
        let border = if self.p.high_contrast {
            if selected {
                self.p.accent_ink
            } else {
                self.p.chip_border
            }
        } else if selected {
            scale_alpha(self.p.accent, 0.55)
        } else if hovered {
            scale_alpha(self.p.accent, 0.38)
        } else {
            self.p.chip_border
        };
        self.fill_round(x, y, w, h, r, bg);
        self.stroke_round(x, y, w, h, r, border, 1.0);
        self.text(
            label,
            x,
            y,
            w,
            h,
            10.2,
            if selected {
                DWRITE_FONT_WEIGHT_SEMI_BOLD
            } else {
                DWRITE_FONT_WEIGHT_MEDIUM
            },
            if selected {
                if self.p.high_contrast {
                    self.p.accent_ink
                } else {
                    self.p.accent_text
                }
            } else {
                self.p.text
            },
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
        SliderKind::PosX | SliderKind::PosY => 0.0,
    }
}

struct OsdView {
    scale: f32,
    opacity: f32,
    blur_percent: u32,
    duration_ms: u32,
}

impl OsdView {
    fn from(config: &Config) -> Self {
        Self {
            scale: config.osd.scale,
            opacity: config.osd.opacity,
            blur_percent: config.osd.blur_percent,
            duration_ms: config.osd.duration_ms,
        }
    }
}

fn draw_app_mark(p: &Painter<'_>, x: f32, y: f32, size: f32, _radius: f32) {
    // Mirrors tools/make_icons.ps1: dark blue rounded badge, cyan rim,
    // white "A" and a cyan status dot at the top-right.
    let pad = size * 0.055;
    let w = size - pad * 2.0;
    let r = w * 0.24;
    let bx = x + pad;
    let by = y + pad;
    let card = D2D1_ROUNDED_RECT {
        rect: D2D_RECT_F {
            left: bx,
            top: by,
            right: bx + w,
            bottom: by + w,
        },
        radiusX: r,
        radiusY: r,
    };
    if let Some(b) = p.linear_brush(
        bx,
        by,
        bx + w,
        by + w,
        &[(0.0, rgba(20, 34, 52, 1.0)), (1.0, rgba(6, 11, 18, 1.0))],
    ) {
        unsafe {
            p.ctx.FillRoundedRectangle(&card, &b);
        }
    }
    // Top-left highlight.
    if let Some(b) = p.linear_brush(
        bx,
        by,
        bx,
        by + w * 0.42,
        &[
            (0.0, rgba(255, 255, 255, 0.18)),
            (1.0, rgba(255, 255, 255, 0.0)),
        ],
    ) {
        unsafe {
            p.ctx.FillRoundedRectangle(&card, &b);
        }
    }
    p.stroke_round(
        bx,
        by,
        w,
        w,
        r,
        rgba(76, 194, 255, 1.0),
        (size * 0.032).max(1.0),
    );
    p.text_font(
        "A",
        bx,
        by + size * 0.015,
        w,
        w,
        w * 0.62,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        rgba(255, 255, 255, 1.0),
        DWRITE_TEXT_ALIGNMENT_CENTER,
        DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
        false,
        w!("Segoe UI Variable Display"),
    );
    let dot_r = w * 0.075;
    p.fill_ellipse(
        bx + w * 0.80,
        by + w * 0.19,
        dot_r,
        dot_r,
        rgba(76, 194, 255, 1.0),
    );
}

fn draw_titlebar(p: &mut Painter<'_>, state: &ViewState<'_>) {
    draw_app_mark(p, 18.0, 10.0, 24.0, 7.0);
    p.text(
        "KeyLume",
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

    let (min_b, max_b, close_b) = title_buttons(state.view_w);

    let (mx, my, mw, mh) = min_b;
    if p.hovered(Action::Minimize) {
        p.fill_round(mx, my, mw, mh, 8.0, p.p.hover_bg);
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

    let (xx, xy, xw, xh) = max_b;
    if p.hovered(Action::Maximize) {
        p.fill_round(xx, xy, xw, xh, 8.0, p.p.hover_bg);
    }
    let x_icon_color = if p.hovered(Action::Maximize) {
        p.p.text
    } else {
        p.p.text2
    };
    let xcx = xx + xw / 2.0;
    let xcy = xy + xh / 2.0;
    if state.maximized {
        p.stroke_round(xcx - 5.0, xcy - 3.0, 7.0, 7.0, 1.0, x_icon_color, 1.1);
        p.stroke_round(xcx - 2.5, xcy - 5.5, 7.0, 7.0, 1.0, x_icon_color, 1.1);
    } else {
        p.stroke_round(xcx - 4.0, xcy - 4.0, 8.0, 8.0, 1.0, x_icon_color, 1.2);
    }
    p.hotspots.push(Hotspot {
        x: xx,
        y: xy,
        w: xw,
        h: xh,
        action: Action::Maximize,
        track: None,
    });

    let (cx, cy, cw, ch) = close_b;
    if p.hovered(Action::Close) {
        p.fill_round(cx, cy, cw, ch, 8.0, p.p.close_hover);
    }
    let c_icon_color = if p.hovered(Action::Close) {
        p.p.accent_ink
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
    let prog = state.sidebar_progress.clamp(0.0, 1.0);

    let items = [
        (Page::General, t(p.lang, "nav.general")),
        (Page::Osd, t(p.lang, "nav.osd")),
        (Page::About, t(p.lang, "nav.about")),
    ];
    let item_x = 12.0 - 4.0 * prog;
    let item_w = 166.0 - 118.0 * prog;
    let mut y = 52.0;
    for (page, label) in items {
        let h = 36.0;
        let active = state.page == page;
        let action = Action::Nav(page);
        if active {
            p.fill_round(item_x, y, item_w, h, 10.0, p.p.nav_active_bg);
            p.fill_round(
                0.0,
                y + 10.0,
                3.0,
                16.0,
                1.5,
                if p.p.high_contrast {
                    p.p.accent_ink
                } else {
                    p.p.accent
                },
            );
        } else if p.hovered(action) {
            p.fill_round(item_x, y, item_w, h, 10.0, p.p.hover_bg);
        }
        let active_text = if p.p.high_contrast {
            p.p.accent_ink
        } else {
            p.p.accent_text
        };
        let fg = if active { active_text } else { p.p.text2 };
        let icon_x = 24.0 + prog;
        draw_nav_icon(p, page, icon_x, y + h / 2.0, fg);
        let update_badge = page == Page::About
            && matches!(
                state.update_status,
                UpdateStatus::Available { .. }
                    | UpdateStatus::Downloading { .. }
                    | UpdateStatus::DownloadFailed { .. }
                    | UpdateStatus::ReadyInstall { .. }
                    | UpdateStatus::ReadyPortable { .. }
            );
        if update_badge {
            let (dot_x, dot_y) = if item_w > 80.0 {
                (item_x + item_w - 18.0, y + h / 2.0)
            } else {
                (icon_x + 8.5, y + h / 2.0 - 7.0)
            };
            p.fill_ellipse(dot_x, dot_y, 2.7, 2.7, p.p.accent);
        }
        let label_alpha = (1.0 - prog / 0.65).clamp(0.0, 1.0);
        if label_alpha > 0.01 && item_w > 80.0 {
            let base = if active { active_text } else { p.p.text };
            let color = D2D1_COLOR_F {
                a: base.a * label_alpha,
                ..base
            };
            p.text(
                label,
                item_x + 34.0 - prog * 10.0,
                y,
                (item_w - 40.0).max(0.0),
                h,
                12.0,
                if active {
                    DWRITE_FONT_WEIGHT_SEMI_BOLD
                } else {
                    DWRITE_FONT_WEIGHT_REGULAR
                },
                color,
                DWRITE_TEXT_ALIGNMENT_LEADING,
                DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
                false,
            );
        }
        p.hotspots.push(Hotspot {
            x: item_x,
            y,
            w: item_w,
            h,
            action,
            track: None,
        });
        y += h + 4.0;
    }

    // Sidebar collapse/expand control, styled like a nav item without a label.
    let h = 36.0;
    let by = state.view_h - h - 16.0;
    let action = Action::ToggleSidebar;
    let hovered = p.hovered(action);
    if hovered {
        p.fill_round(item_x, by, item_w, h, 10.0, p.p.hover_bg);
    }
    let cc = if hovered { p.p.accent_text } else { p.p.text2 };
    let iw = 14.0;
    let ih = 13.0;
    let ix = 24.0 + prog;
    let iy = by + (h - ih) / 2.0;
    p.stroke_round(ix, iy, iw, ih, 1.8, cc, 1.1);
    let divider_x = ix + 4.6;
    p.line(divider_x, iy + 0.8, divider_x, iy + ih - 0.8, cc, 1.0);
    let dir = if state.sidebar_collapsed { 1.0 } else { -1.0 };
    let cy = iy + ih / 2.0;
    let chx = ix + 9.1;
    let chw = 1.35;
    let chh = 2.3;
    p.line(chx - dir * chw, cy - chh, chx + dir * chw, cy, cc, 1.15);
    p.line(chx + dir * chw, cy, chx - dir * chw, cy + chh, cc, 1.15);
    p.hotspots.push(Hotspot {
        x: item_x,
        y: by,
        w: item_w,
        h,
        action,
        track: None,
    });
}

#[allow(dead_code)]
fn draw_page_header(p: &mut Painter<'_>, eyebrow: &str, title: &str, show_reset: bool) {
    let cx = 212.0;
    p.text(
        eyebrow,
        cx,
        46.0,
        200.0,
        12.0,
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
        58.0,
        360.0,
        28.0,
        21.0,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        p.p.text,
        DWRITE_TEXT_ALIGNMENT_LEADING,
        DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
        false,
    );
    if show_reset {
        let reset = t(p.lang, "action.reset");
        let bw = p.fit_button_width(reset, 10.8, DWRITE_FONT_WEIGHT_MEDIUM, 96.0);
        p.secondary_button(cx + 526.0 - bw, 52.0, bw, 28.0, reset, Action::Minimize);
    }
}

fn draw_general_page(p: &mut Painter<'_>, state: &ViewState<'_>) {
    let (cx, cw) = content_rect(state);
    let cfg = state.config;
    let lang = p.lang;
    let sp = spacing_scale(cfg.general.font_size);
    let y = 52.0;
    let h = 528.0 * sp;
    p.card(cx, y, cw, h);
    p.card_title(cx, y, t(lang, "nav.general"));

    // Row 1: start with Windows.
    let cy1 = y + 64.0 * sp;
    p.row_label(cx + 16.0, cy1, t(lang, "general.autostart"));
    p.toggle(
        cx + cw - 16.0 - 42.0,
        cy1 - 12.0,
        cfg.general.auto_start,
        Action::ToggleAutoStart,
    );
    p.fill_rect(cx + 16.0, y + 88.0 * sp, cw - 32.0, 1.0, p.p.divider);

    // Row 2: run as administrator.
    let cy_admin = y + 112.0 * sp;
    p.row_label(cx + 16.0, cy_admin, t(lang, "general.run_as_admin"));
    p.toggle(
        cx + cw - 16.0 - 42.0,
        cy_admin - 12.0,
        cfg.general.run_as_admin,
        Action::ToggleRunAsAdmin,
    );
    p.fill_rect(cx + 16.0, y + 136.0 * sp, cw - 32.0, 1.0, p.p.divider);

    // Row 3: hide tray icon.
    let cy_hide = y + 160.0 * sp;
    p.row_label(cx + 16.0, cy_hide, t(lang, "general.hide_tray"));
    p.toggle(
        cx + cw - 16.0 - 42.0,
        cy_hide - 12.0,
        cfg.general.hide_tray_icon,
        Action::ToggleHideTray,
    );
    p.fill_rect(cx + 16.0, y + 184.0 * sp, cw - 32.0, 1.0, p.p.divider);

    // Row 4: language (dropdown).
    let cy_lang = y + 208.0 * sp;
    p.row_label(cx + 16.0, cy_lang, t(lang, "general.language"));
    let bw = 176.0 * p.font_scale.max(1.0);
    let bx = cx + cw - 16.0 - bw;
    let by = cy_lang - 16.0;
    let open = state.language_open;
    let hovered = p.hovered(Action::ToggleLanguageMenu);
    let bg = if open || hovered {
        scale_alpha(p.p.accent, 0.12)
    } else {
        p.p.chip_bg
    };
    let border = if open || hovered {
        scale_alpha(p.p.accent, 0.50)
    } else {
        p.p.chip_border
    };
    p.fill_round(bx, by, bw, 32.0, 8.0, bg);
    p.stroke_round(bx, by, bw, 32.0, 8.0, border, 1.0);
    p.text(
        state.lang.native_name(),
        bx + 14.0,
        by,
        bw - 44.0,
        32.0,
        10.8,
        DWRITE_FONT_WEIGHT_MEDIUM,
        if open || hovered {
            p.p.accent_text
        } else {
            p.p.text
        },
        DWRITE_TEXT_ALIGNMENT_LEADING,
        DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
        false,
    );
    let chx = bx + bw - 19.0;
    let chy = by + 16.0;
    let cc = if open || hovered {
        p.p.accent_text
    } else {
        p.p.text2
    };
    if open {
        p.line(chx - 4.5, chy + 2.0, chx, chy - 2.5, cc, 1.3);
        p.line(chx, chy - 2.5, chx + 4.5, chy + 2.0, cc, 1.3);
    } else {
        p.line(chx - 4.5, chy - 2.0, chx, chy + 2.5, cc, 1.3);
        p.line(chx, chy + 2.5, chx + 4.5, chy - 2.0, cc, 1.3);
    }
    p.hotspots.push(Hotspot {
        x: bx,
        y: by,
        w: bw,
        h: 32.0,
        action: Action::ToggleLanguageMenu,
        track: None,
    });
    p.fill_rect(cx + 16.0, y + 232.0 * sp, cw - 32.0, 1.0, p.p.divider);

    // Row 5: application theme.
    let cy_theme = y + 256.0 * sp;
    p.row_label(cx + 16.0, cy_theme, t(lang, "general.theme"));
    let seg_w = 216.0 * p.font_scale.max(1.0);
    p.segmented(
        cx + cw - 16.0 - seg_w,
        cy_theme - 14.0,
        seg_w,
        28.0,
        &[
            (
                t(lang, "osd.theme.system"),
                Action::GeneralTheme(ThemeMode::System),
                cfg.general.theme == ThemeMode::System,
            ),
            (
                t(lang, "osd.theme.dark"),
                Action::GeneralTheme(ThemeMode::Dark),
                cfg.general.theme == ThemeMode::Dark,
            ),
            (
                t(lang, "osd.theme.light"),
                Action::GeneralTheme(ThemeMode::Light),
                cfg.general.theme == ThemeMode::Light,
            ),
        ],
    );
    p.fill_rect(cx + 16.0, y + 280.0 * sp, cw - 32.0, 1.0, p.p.divider);

    // Row 6: UI font size (numeric input).
    let cy_font = y + 304.0 * sp;
    p.row_label(cx + 16.0, cy_font, t(lang, "general.font_size"));
    let fw = 88.0 * p.font_scale.max(1.0);
    let fx = cx + cw - 16.0 - fw;
    let fy = cy_font - 16.0;
    let editing = state.editing_font_size;
    let hovered = p.hovered(Action::FocusFontSize);
    let bg = if editing {
        scale_alpha(p.p.accent, 0.10)
    } else if hovered {
        scale_alpha(p.p.accent, 0.08)
    } else {
        p.p.chip_bg
    };
    let border = if editing {
        scale_alpha(p.p.accent, 0.80)
    } else if hovered {
        scale_alpha(p.p.accent, 0.50)
    } else {
        p.p.chip_border
    };
    p.fill_round(fx, fy, fw, 32.0, 8.0, bg);
    p.stroke_round(
        fx,
        fy,
        fw,
        32.0,
        8.0,
        border,
        if editing { 1.4 } else { 1.0 },
    );
    let font_size = cfg.general.font_size.clamp(FONT_SIZE_MIN, FONT_SIZE_MAX);
    let shown = if editing {
        state.font_size_buffer.to_string()
    } else {
        font_size.to_string()
    };
    p.text(
        &shown,
        fx + 12.0,
        fy,
        (fw - 46.0).max(1.0),
        32.0,
        10.8,
        DWRITE_FONT_WEIGHT_MEDIUM,
        p.p.text,
        DWRITE_TEXT_ALIGNMENT_LEADING,
        DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
        false,
    );
    p.text(
        "px",
        fx + fw - 34.0,
        fy,
        22.0,
        32.0,
        9.6,
        DWRITE_FONT_WEIGHT_REGULAR,
        p.p.text2,
        DWRITE_TEXT_ALIGNMENT_TRAILING,
        DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
        false,
    );
    if editing {
        let tw = p.text_width(&shown, 10.8, DWRITE_FONT_WEIGHT_MEDIUM);
        let caret_x = (fx + 12.0 + tw + 1.0).min(fx + fw - 44.0);
        p.fill_rect(caret_x, fy + 9.0, 1.4, 14.0, p.p.accent_text);
    }
    p.hotspots.push(Hotspot {
        x: fx,
        y: fy,
        w: fw,
        h: 32.0,
        action: Action::FocusFontSize,
        track: None,
    });
    p.fill_rect(cx + 16.0, y + 328.0 * sp, cw - 32.0, 1.0, p.p.divider);

    // Row 7: automatic update check.
    let cy_auto_check = y + 352.0 * sp;
    p.row_label(
        cx + 16.0,
        cy_auto_check,
        t(lang, "general.auto_check_updates"),
    );
    p.toggle(
        cx + cw - 16.0 - 42.0,
        cy_auto_check - 12.0,
        cfg.general.auto_check_updates,
        Action::ToggleAutoCheckUpdates,
    );
    p.fill_rect(cx + 16.0, y + 376.0 * sp, cw - 32.0, 1.0, p.p.divider);

    // Row 8: automatic update download.
    let cy_auto_download = y + 400.0 * sp;
    p.row_label(
        cx + 16.0,
        cy_auto_download,
        t(lang, "general.auto_download_updates"),
    );
    p.toggle(
        cx + cw - 16.0 - 42.0,
        cy_auto_download - 12.0,
        cfg.general.auto_download_updates,
        Action::ToggleAutoDownloadUpdates,
    );
    p.fill_rect(cx + 16.0, y + 424.0 * sp, cw - 32.0, 1.0, p.p.divider);

    // Row 9: update channel (dropdown).
    let cy_channel = y + 448.0 * sp;
    p.row_label(cx + 16.0, cy_channel, t(lang, "general.update_channel"));
    let bw = 176.0 * p.font_scale.max(1.0);
    let bx = cx + cw - 16.0 - bw;
    let by = cy_channel - 16.0;
    let open = state.channel_open;
    let hovered = p.hovered(Action::ToggleChannelMenu);
    let bg = if open || hovered {
        scale_alpha(p.p.accent, 0.12)
    } else {
        p.p.chip_bg
    };
    let border = if open || hovered {
        scale_alpha(p.p.accent, 0.50)
    } else {
        p.p.chip_border
    };
    p.fill_round(bx, by, bw, 32.0, 8.0, bg);
    p.stroke_round(bx, by, bw, 32.0, 8.0, border, 1.0);
    let channel_label = match cfg.general.update_channel {
        UpdateChannel::Stable => t(lang, "general.update_channel.stable"),
        UpdateChannel::Preview => t(lang, "general.update_channel.preview"),
    };
    p.text(
        channel_label,
        bx + 14.0,
        by,
        bw - 44.0,
        32.0,
        10.8,
        DWRITE_FONT_WEIGHT_MEDIUM,
        if open || hovered {
            p.p.accent_text
        } else {
            p.p.text
        },
        DWRITE_TEXT_ALIGNMENT_LEADING,
        DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
        false,
    );
    let chx = bx + bw - 19.0;
    let chy = by + 16.0;
    let cc = if open || hovered {
        p.p.accent_text
    } else {
        p.p.text2
    };
    if open {
        p.line(chx - 4.5, chy + 2.0, chx, chy - 2.5, cc, 1.3);
        p.line(chx, chy - 2.5, chx + 4.5, chy + 2.0, cc, 1.3);
    } else {
        p.line(chx - 4.5, chy - 2.0, chx, chy + 2.5, cc, 1.3);
        p.line(chx, chy + 2.5, chx + 4.5, chy - 2.0, cc, 1.3);
    }
    p.hotspots.push(Hotspot {
        x: bx,
        y: by,
        w: bw,
        h: 32.0,
        action: Action::ToggleChannelMenu,
        track: None,
    });
    p.fill_rect(cx + 16.0, y + 472.0 * sp, cw - 32.0, 1.0, p.p.divider);

    // Row 10: update source (dropdown).
    let cy_source = y + 496.0 * sp;
    p.row_label(cx + 16.0, cy_source, t(lang, "general.update_source"));
    let bw = 176.0 * p.font_scale.max(1.0);
    let bx = cx + cw - 16.0 - bw;
    let by = cy_source - 16.0;
    let open = state.source_open;
    let hovered = p.hovered(Action::ToggleSourceMenu);
    let bg = if open || hovered {
        scale_alpha(p.p.accent, 0.12)
    } else {
        p.p.chip_bg
    };
    let border = if open || hovered {
        scale_alpha(p.p.accent, 0.50)
    } else {
        p.p.chip_border
    };
    p.fill_round(bx, by, bw, 32.0, 8.0, bg);
    p.stroke_round(bx, by, bw, 32.0, 8.0, border, 1.0);
    let source_label = match cfg.general.update_source {
        UpdateSource::GitHub => t(lang, "general.update_source.github"),
        UpdateSource::Gitee => t(lang, "general.update_source.gitee"),
    };
    p.text(
        source_label,
        bx + 14.0,
        by,
        bw - 44.0,
        32.0,
        10.8,
        DWRITE_FONT_WEIGHT_MEDIUM,
        if open || hovered {
            p.p.accent_text
        } else {
            p.p.text
        },
        DWRITE_TEXT_ALIGNMENT_LEADING,
        DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
        false,
    );
    let chx = bx + bw - 19.0;
    let chy = by + 16.0;
    let cc = if open || hovered {
        p.p.accent_text
    } else {
        p.p.text2
    };
    if open {
        p.line(chx - 4.5, chy + 2.0, chx, chy - 2.5, cc, 1.3);
        p.line(chx, chy - 2.5, chx + 4.5, chy + 2.0, cc, 1.3);
    } else {
        p.line(chx - 4.5, chy - 2.0, chx, chy + 2.5, cc, 1.3);
        p.line(chx, chy + 2.5, chx + 4.5, chy - 2.0, cc, 1.3);
    }
    p.hotspots.push(Hotspot {
        x: bx,
        y: by,
        w: bw,
        h: 32.0,
        action: Action::ToggleSourceMenu,
        track: None,
    });
}

/// Place a dropdown panel below its anchor button when enough space is
/// available, otherwise open above it. Coordinates are content-space (before
/// scroll), matching the dropdown and page geometry.
fn dropdown_panel_y(
    anchor_top: f32,
    anchor_bottom: f32,
    panel_h: f32,
    state: &ViewState<'_>,
) -> f32 {
    const GAP: f32 = 2.0;
    const MARGIN: f32 = 2.0;
    let scroll = state.scroll_y.max(0.0);
    let visible_top = TITLE_H + scroll;
    let visible_bottom = state.view_h + scroll;
    let down_y = anchor_bottom + GAP;
    let up_y = anchor_top - GAP - panel_h;
    if down_y + panel_h <= visible_bottom - MARGIN {
        down_y
    } else if up_y >= visible_top + MARGIN {
        up_y
    } else if visible_bottom - anchor_bottom >= anchor_top - visible_top {
        down_y.min((visible_bottom - MARGIN - panel_h).max(visible_top + MARGIN))
    } else {
        up_y.max(visible_top + MARGIN)
    }
}

fn key_glyph(key: LockKey, on: bool) -> &'static str {
    match key {
        LockKey::Caps => {
            if on {
                "A"
            } else {
                "a"
            }
        }
        LockKey::Num => "1",
        LockKey::Scroll => "\u{21C5}",
    }
}

fn key_title(lang: Lang, key: LockKey) -> &'static str {
    match key {
        LockKey::Caps => t(lang, "osd.title.caps"),
        LockKey::Num => t(lang, "osd.title.num"),
        LockKey::Scroll => t(lang, "osd.title.scroll"),
    }
}

fn key_english(key: LockKey) -> &'static str {
    match key {
        LockKey::Caps => "Caps Lock",
        LockKey::Num => "Num Lock",
        LockKey::Scroll => "Scroll Lock",
    }
}

fn key_enabled(cfg: &Config, key: LockKey) -> bool {
    match key {
        LockKey::Caps => cfg.osd.keys.caps_lock,
        LockKey::Num => cfg.osd.keys.num_lock,
        LockKey::Scroll => cfg.osd.keys.scroll_lock,
    }
}

#[allow(dead_code)]
fn preview_conic_ring(
    p: &Painter<'_>,
    cx: f32,
    cy: f32,
    radius: f32,
    thickness: f32,
    colors: [D2D1_COLOR_F; 4],
    opacity: f32,
) {
    let stops = [
        (0.0, colors[0]),
        (0.34, colors[1]),
        (0.67, colors[2]),
        (1.0, colors[3]),
    ];
    let segments = 96;
    let color_at = |t: f32| -> D2D1_COLOR_F {
        for pair in stops.windows(2) {
            let (p0, c0) = pair[0];
            let (p1, c1) = pair[1];
            if t >= p0 && t <= p1 {
                let f = if (p1 - p0).abs() < 1e-4 {
                    0.0
                } else {
                    (t - p0) / (p1 - p0)
                };
                return mix(c0, c1, f);
            }
        }
        colors[3]
    };
    let angle = |t: f32| -> (f32, f32) {
        let deg = 205.0 + 360.0 * t;
        let rad = deg.to_radians();
        (cx + radius * rad.cos(), cy + radius * rad.sin())
    };
    // Soft outer halo then the crisp band, mimicking the blurred conic ring.
    for pass in 0..2 {
        let (thick, alpha) = if pass == 0 {
            (thickness * 2.1, opacity * 0.28)
        } else {
            (thickness, opacity)
        };
        for i in 0..segments {
            let t0 = i as f32 / segments as f32;
            let t1 = (i + 1) as f32 / segments as f32;
            let c = scale_alpha(color_at(t0), alpha);
            let (x0, y0) = angle(t0);
            let (x1, y1) = angle(t1);
            p.line(x0, y0, x1, y1, c, thick);
        }
    }
}

fn draw_preview_grid(p: &Painter<'_>, x: f32, y: f32, w: f32, h: f32, light: bool) {
    let cell = super::PREVIEW_GRID_CELL_DP;
    let line_w = super::PREVIEW_GRID_LINE_DP;
    let to_d2d = |c: [f32; 4]| D2D1_COLOR_F {
        r: c[0],
        g: c[1],
        b: c[2],
        a: c[3],
    };
    let Some(brush) = p.brush(to_d2d(super::preview_grid_tile_color(light, 0, 0))) else {
        return;
    };
    let cols = (w / cell).ceil() as i32;
    let rows = (h / cell).ceil() as i32;
    unsafe {
        // Checker tiles: straight high-contrast edges and vivid colour
        // boundaries show refraction, dispersion, blur and rim highlights.
        for row in 0..rows {
            let top = y + row as f32 * cell;
            let bottom = (top + cell).min(y + h);
            for col in 0..cols {
                let left = x + col as f32 * cell;
                let right = (left + cell).min(x + w);
                let color = to_d2d(super::preview_grid_tile_color(light, col, row));
                brush.SetColor(&color);
                p.ctx.FillRectangle(
                    &D2D_RECT_F {
                        left,
                        top,
                        right,
                        bottom,
                    },
                    &brush,
                );
            }
        }
        // Hairline ruling on the cell boundaries.
        brush.SetColor(&to_d2d(super::preview_grid_line_color(light)));
        for col in 0..=cols {
            let cx = x + col as f32 * cell;
            p.ctx.FillRectangle(
                &D2D_RECT_F {
                    left: cx - line_w * 0.5,
                    top: y,
                    right: cx + line_w * 0.5,
                    bottom: y + h,
                },
                &brush,
            );
        }
        for row in 0..=rows {
            let cy = y + row as f32 * cell;
            p.ctx.FillRectangle(
                &D2D_RECT_F {
                    left: x,
                    top: cy - line_w * 0.5,
                    right: x + w,
                    bottom: cy + line_w * 0.5,
                },
                &brush,
            );
        }
    }
}
fn draw_preview_stage(p: &Painter<'_>, x: f32, y: f32, w: f32, h: f32, state: &ViewState<'_>) {
    let radius = 12.0;
    let rounded = D2D1_ROUNDED_RECT {
        rect: D2D_RECT_F {
            left: x,
            top: y,
            right: x + w,
            bottom: y + h,
        },
        radiusX: radius,
        radiusY: radius,
    };
    let preview_light = match state.config.osd.theme {
        ThemeMode::System => state.system_light,
        ThemeMode::Dark => false,
        ThemeMode::Light => true,
    };
    let liquid_glass_on = state.config.osd.real_glass;
    // The toggle is a request, not a guarantee: remote sessions, high
    // contrast and Windows' "Transparency effects = off" keep the standard
    // HostBackdrop glass instead. Show that state instead of a live chip.
    let refraction_available = crate::osd::renderer::refraction_system_block_reason().is_none();
    let live_refraction = liquid_glass_on && refraction_available;

    // Rounded clip via a layer with a rounded-rectangle geometry mask.
    let layer_ready = unsafe {
        let factory = p.ctx.GetFactory().ok();
        let geom = factory.and_then(|f| {
            f.CreateRoundedRectangleGeometry(&rounded)
                .ok()
                .and_then(|g| g.cast::<ID2D1Geometry>().ok())
        });
        let layer = p.ctx.CreateLayer(None).ok();
        match (geom, layer) {
            (Some(geom), Some(layer)) => {
                let params = D2D1_LAYER_PARAMETERS1 {
                    contentBounds: rounded.rect,
                    geometricMask: ManuallyDrop::new(Some(geom)),
                    maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                    maskTransform: Matrix3x2::identity(),
                    opacity: 1.0,
                    opacityBrush: ManuallyDrop::new(None),
                    layerOptions: D2D1_LAYER_OPTIONS1_NONE,
                };
                p.ctx.PushLayer(&params, &layer);
                true
            }
            _ => false,
        }
    };

    draw_preview_grid(p, x, y, w, h, preview_light);

    // Glass mode chip. A requested effect that Windows blocks is labelled as
    // compatibility glass rather than advertising a live lens that is absent.
    if liquid_glass_on {
        let label = if live_refraction {
            format!(
                "{} · {}",
                t(p.lang, "osd.real_glass"),
                t(p.lang, "osd.experimental")
            )
        } else {
            t(p.lang, "osd.glass_fallback").to_string()
        };
        let tw = p.text_width_raw(&label, 8.4, DWRITE_FONT_WEIGHT_SEMI_BOLD);
        let cw = tw + 30.0;
        p.fill_round(
            x + 10.0,
            y + 9.0,
            cw,
            20.0,
            10.0,
            if preview_light {
                rgba(255, 255, 255, 0.58)
            } else {
                rgba(255, 255, 255, 0.14)
            },
        );
        p.stroke_round(
            x + 10.0,
            y + 9.0,
            cw,
            20.0,
            10.0,
            scale_alpha(p.p.accent, 0.42),
            1.0,
        );
        let chip_accent = if live_refraction {
            p.p.accent
        } else {
            p.p.text2
        };
        p.fill_ellipse(x + 19.0, y + 19.0, 2.0, 2.0, chip_accent);
        p.text_raw(
            &label,
            x + 25.0,
            y + 9.0,
            cw - 31.0,
            20.0,
            8.4,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            p.p.accent_text,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
        );
    }

    // Mini OSD card, centered in the stage.
    let card_scale = 0.52 * state.config.osd.scale;
    let mw = 180.0 * card_scale;
    let mh = 140.0 * card_scale;
    let mx = x + (w - mw) / 2.0;
    let my = y + (h - mh) / 2.0;
    let mr = 30.0 * card_scale;
    let op = state.config.osd.opacity.clamp(0.0, 1.0);
    let blur_p = state.config.osd.blur_percent.clamp(0, 100) as f32 / 100.0;
    let mini_light = preview_light;
    let base_card = D2D1_ROUNDED_RECT {
        rect: D2D_RECT_F {
            left: mx,
            top: my,
            right: mx + mw,
            bottom: my + mh,
        },
        radiusX: mr,
        radiusY: mr,
    };

    let stage_bounds = D2D_RECT_F {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    };

    // Apply the user opacity to the whole preview card (including its outer
    // shadow, matching the real OSD window where root opacity covers both).
    let card_layer_ready = unsafe {
        match p.ctx.CreateLayer(None).ok() {
            Some(layer) => {
                let params = D2D1_LAYER_PARAMETERS1 {
                    contentBounds: stage_bounds,
                    geometricMask: ManuallyDrop::new(None),
                    maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                    maskTransform: Matrix3x2::identity(),
                    opacity: op,
                    opacityBrush: ManuallyDrop::new(None),
                    layerOptions: D2D1_LAYER_OPTIONS1_NONE,
                };
                p.ctx.PushLayer(&params, &layer);
                true
            }
            None => false,
        }
    };

    // Live preview: composite the real refraction pipeline output with the
    // same Direct2D card surface the OSD uses. The fallback below stays for
    // compatibility glass and systems where live refraction is unavailable.
    if live_refraction {
        if let Some(glass) = p.preview_glass.filter(|g| g.width > 0 && g.height > 0) {
            let bitmap_props = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.0,
                dpiY: 96.0,
                bitmapOptions: D2D1_BITMAP_OPTIONS_NONE,
                colorContext: ManuallyDrop::new(None),
            };
            let bitmap = unsafe {
                p.ctx
                    .CreateBitmap(
                        D2D_SIZE_U {
                            width: glass.width,
                            height: glass.height,
                        },
                        Some(glass.pixels.as_ptr() as *const c_void),
                        glass.width * 4,
                        &bitmap_props,
                    )
                    .ok()
            };
            if let Some(bitmap) = bitmap {
                let dest = D2D_RECT_F {
                    left: mx,
                    top: my,
                    right: mx + mw,
                    bottom: my + mh,
                };
                unsafe {
                    p.ctx.DrawBitmap(
                        &bitmap,
                        Some(&dest),
                        1.0,
                        D2D1_INTERPOLATION_MODE_LINEAR,
                        None,
                        None,
                    );
                    let mut saved = Matrix3x2::identity();
                    p.ctx.GetTransform(&mut saved);
                    let translated = Matrix3x2 {
                        m11: saved.m11,
                        m12: saved.m12,
                        m21: saved.m21,
                        m22: saved.m22,
                        m31: saved.m31 + mx * saved.m11,
                        m32: saved.m32 + my * saved.m22,
                    };
                    p.ctx.SetTransform(&translated);
                    let _ = crate::osd::paint::paint_card(
                        p.ctx,
                        p.dwrite,
                        &crate::osd::paint::PaintParams {
                            scale: card_scale,
                            light: mini_light,
                            key: state.preview_key,
                            on: state.preview_on,
                            lang: p.lang,
                        },
                    );
                    p.ctx.SetTransform(&saved);
                }
                if card_layer_ready {
                    unsafe {
                        p.ctx.PopLayer();
                    }
                }
                if layer_ready {
                    unsafe {
                        p.ctx.PopLayer();
                    }
                }
                return;
            }
        }
    }

    // Outer box-shadows approximating the CSS reference behind the mini card.
    // Like the real OSD, clip them to the area *outside* the rounded card so
    // the shadow never darkens the transparent glass interior.
    {
        let cs = card_scale;
        let pass = |blur: f32, offset_y: f32, spread: f32, alpha: f32, layers: usize| {
            let sw = (mw + 2.0 * spread).max(1.0);
            let sh = (mh + 2.0 * spread).max(1.0);
            let sr = (mr + spread).max(0.0);
            let base_left = mx + (mw - sw) / 2.0;
            let base_top = my + (mh - sh) / 2.0 + offset_y;
            let layer_alpha = 1.0 - (1.0 - alpha).powf(1.0 / layers as f32);
            for k in 0..layers {
                let t = (k as f32 + 0.5) / layers as f32;
                let e = blur * (1.0 - t).powf(1.35);
                p.fill_round(
                    base_left - e,
                    base_top - e,
                    sw + 2.0 * e,
                    sh + 2.0 * e,
                    sr + e,
                    rgba(0, 0, 0, layer_alpha),
                );
            }
        };
        let factory = unsafe { p.ctx.GetFactory().ok() };
        let shadow_layer = unsafe { p.ctx.CreateLayer(None).ok() };
        let mut clipped = false;
        if let (Some(factory), Some(shadow_layer)) = (factory, shadow_layer) {
            let win_geom = unsafe { factory.CreateRectangleGeometry(&stage_bounds) }
                .ok()
                .and_then(|g| g.cast::<ID2D1Geometry>().ok());
            let card_geom = unsafe { factory.CreateRoundedRectangleGeometry(&base_card) }
                .ok()
                .and_then(|g| g.cast::<ID2D1Geometry>().ok());
            if let (Some(win_geom), Some(card_geom)) = (win_geom, card_geom) {
                if let Some(group) = unsafe {
                    factory.CreateGeometryGroup(
                        D2D1_FILL_MODE_ALTERNATE,
                        &[Some(win_geom), Some(card_geom)],
                    )
                }
                .ok()
                .and_then(|g| g.cast::<ID2D1Geometry>().ok())
                {
                    let params = D2D1_LAYER_PARAMETERS1 {
                        contentBounds: stage_bounds,
                        geometricMask: ManuallyDrop::new(Some(group)),
                        maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                        maskTransform: Matrix3x2::identity(),
                        opacity: 1.0,
                        opacityBrush: ManuallyDrop::new(None),
                        layerOptions: D2D1_LAYER_OPTIONS1_NONE,
                    };
                    unsafe {
                        p.ctx.PushLayer(&params, &shadow_layer);
                    }
                    pass(8.0 * cs, 3.0 * cs, -cs, 0.10, 18);
                    pass(4.0 * cs, 1.0 * cs, 0.0, 0.14, 18);
                    unsafe {
                        p.ctx.PopLayer();
                    }
                    clipped = true;
                }
            }
        }
        if !clipped {
            pass(8.0 * cs, 3.0 * cs, -cs, 0.10, 18);
            pass(4.0 * cs, 1.0 * cs, 0.0, 0.14, 18);
        }
    }

    // Card background layers.
    if mini_light {
        if let Ok(b) = unsafe {
            p.ctx
                .CreateSolidColorBrush(&rgba(255, 255, 255, 0.03), None)
        } {
            unsafe {
                p.ctx.FillRoundedRectangle(&base_card, &b);
            }
        }
        // Everything below fades in with blurPercent: at 0% the card is clear
        // glass, at 100% it becomes a frosted rendition of the stage behind it.
        let frost_layer_ready = unsafe {
            match p.ctx.CreateLayer(None).ok() {
                Some(layer) => {
                    let params = D2D1_LAYER_PARAMETERS1 {
                        contentBounds: base_card.rect,
                        geometricMask: ManuallyDrop::new(None),
                        maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                        maskTransform: Matrix3x2::identity(),
                        opacity: blur_p,
                        opacityBrush: ManuallyDrop::new(None),
                        layerOptions: D2D1_LAYER_OPTIONS1_NONE,
                    };
                    p.ctx.PushLayer(&params, &layer);
                    true
                }
                None => false,
            }
        };
        // Frosted veil + soft color contours recreating the blurred backdrop.
        if let Ok(b) = unsafe {
            p.ctx
                .CreateSolidColorBrush(&rgba(205, 231, 252, 0.80), None)
        } {
            unsafe {
                p.ctx.FillRoundedRectangle(&base_card, &b);
            }
        }
        for (cx, cy, rx, ry, color) in [
            (0.15, 0.12, 0.62, 0.78, rgba(255, 120, 52, 0.50)),
            (0.86, 0.18, 0.58, 0.74, rgba(36, 112, 242, 0.46)),
            (0.48, 0.80, 0.62, 0.76, rgba(10, 180, 150, 0.42)),
            (0.72, 0.88, 0.50, 0.66, rgba(255, 178, 48, 0.40)),
        ] {
            if let Some(b) = p.radial_brush(
                mx + mw * cx,
                my + mh * cy,
                mw * rx,
                mh * ry,
                &[
                    (0.0, color),
                    (0.70, scale_alpha(color, 0.0)),
                    (1.0, scale_alpha(color, 0.0)),
                ],
            ) {
                unsafe {
                    p.ctx.FillRoundedRectangle(&base_card, &b);
                }
            }
        }
        if let Some(b) = p.linear_brush(
            mx,
            my,
            mx + mw,
            my + mh,
            &[
                (0.0, rgba(255, 110, 60, 0.0)),
                (0.28, rgba(255, 110, 60, 0.0)),
                (0.39, rgba(255, 110, 60, 0.34)),
                (0.44, rgba(255, 196, 70, 0.34)),
                (0.49, rgba(40, 210, 170, 0.30)),
                (0.54, rgba(40, 150, 255, 0.34)),
                (0.59, rgba(125, 95, 255, 0.30)),
                (0.64, rgba(185, 105, 255, 0.22)),
                (0.74, rgba(185, 105, 255, 0.0)),
                (1.0, rgba(185, 105, 255, 0.0)),
            ],
        ) {
            unsafe {
                p.ctx.FillRoundedRectangle(&base_card, &b);
            }
        }
        if let Some(b) = p.radial_brush(
            mx + mw * 0.5,
            my + mh * 0.75,
            mw * 0.54,
            mh * 0.22,
            &[
                (0.0, rgba(255, 255, 255, 0.44)),
                (0.55, rgba(255, 255, 255, 0.16)),
                (1.0, rgba(255, 255, 255, 0.0)),
            ],
        ) {
            unsafe {
                p.ctx.FillRoundedRectangle(&base_card, &b);
            }
        }
        if let Some(b) = p.radial_brush(
            mx + mw * 0.5,
            my + mh * 0.54,
            mw * 0.52,
            mh * 0.44,
            &[
                (0.0, rgba(255, 255, 255, 0.30)),
                (0.55, rgba(255, 255, 255, 0.08)),
                (0.82, rgba(255, 255, 255, 0.0)),
                (1.0, rgba(255, 255, 255, 0.0)),
            ],
        ) {
            unsafe {
                p.ctx.FillRoundedRectangle(&base_card, &b);
            }
        }
        if let Some(b) = p.radial_brush(
            mx + mw * 0.16,
            my + mh * 0.05,
            mw * 0.38,
            mh * 0.32,
            &[
                (0.0, rgba(255, 255, 255, 0.50)),
                (0.72, rgba(255, 255, 255, 0.0)),
                (1.0, rgba(255, 255, 255, 0.0)),
            ],
        ) {
            unsafe {
                p.ctx.FillRoundedRectangle(&base_card, &b);
            }
        }
        if let Some(b) = p.radial_brush(
            mx + mw,
            my + mh,
            mw * 0.9,
            mh * 0.8,
            &[
                (0.0, rgba(40, 150, 245, 0.11)),
                (0.58, rgba(40, 150, 245, 0.0)),
                (1.0, rgba(40, 150, 245, 0.0)),
            ],
        ) {
            unsafe {
                p.ctx.FillRoundedRectangle(&base_card, &b);
            }
        }
        if let Some(b) = p.linear_brush(
            mx,
            my,
            mx + mw,
            my + mh,
            &[
                (0.0, rgba(255, 255, 255, 0.04)),
                (0.42, rgba(255, 255, 255, 0.015)),
                (1.0, rgba(255, 255, 255, 0.022)),
            ],
        ) {
            unsafe {
                p.ctx.FillRoundedRectangle(&base_card, &b);
            }
        }
        // 112deg liquid sheen band.
        if let Some(b) = p.linear_brush(
            mx,
            my,
            mx + mw,
            my + mh,
            &[
                (0.0, rgba(255, 255, 255, 0.0)),
                (0.36, rgba(255, 255, 255, 0.0)),
                (0.44, rgba(255, 255, 255, 0.46)),
                (0.48, rgba(255, 255, 255, 0.22)),
                (0.52, rgba(255, 255, 255, 0.12)),
                (0.58, rgba(255, 255, 255, 0.0)),
                (1.0, rgba(255, 255, 255, 0.0)),
            ],
        ) {
            unsafe {
                p.ctx.FillRoundedRectangle(&base_card, &b);
            }
        }
        // 135deg edge highlight.
        if let Some(b) = p.linear_brush(
            mx,
            my,
            mx + mw,
            my + mh,
            &[
                (0.0, rgba(255, 255, 255, 0.24)),
                (0.16, rgba(255, 255, 255, 0.08)),
                (0.34, rgba(255, 255, 255, 0.0)),
                (0.68, rgba(255, 255, 255, 0.0)),
                (0.84, rgba(255, 255, 255, 0.05)),
                (1.0, rgba(255, 255, 255, 0.14)),
            ],
        ) {
            unsafe {
                p.ctx.FillRoundedRectangle(&base_card, &b);
            }
        }
        if frost_layer_ready {
            unsafe {
                p.ctx.PopLayer();
            }
        }
    } else {
        if let Ok(b) = unsafe {
            p.ctx
                .CreateSolidColorBrush(&rgba(255, 255, 255, 0.03), None)
        } {
            unsafe {
                p.ctx.FillRoundedRectangle(&base_card, &b);
            }
        }
        let frost_layer_ready = unsafe {
            match p.ctx.CreateLayer(None).ok() {
                Some(layer) => {
                    let params = D2D1_LAYER_PARAMETERS1 {
                        contentBounds: base_card.rect,
                        geometricMask: ManuallyDrop::new(None),
                        maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                        maskTransform: Matrix3x2::identity(),
                        opacity: blur_p,
                        opacityBrush: ManuallyDrop::new(None),
                        layerOptions: D2D1_LAYER_OPTIONS1_NONE,
                    };
                    p.ctx.PushLayer(&params, &layer);
                    true
                }
                None => false,
            }
        };
        if let Ok(b) = unsafe { p.ctx.CreateSolidColorBrush(&rgba(10, 20, 34, 0.82), None) } {
            unsafe {
                p.ctx.FillRoundedRectangle(&base_card, &b);
            }
        }
        for (cx, cy, rx, ry, color) in [
            (0.15, 0.12, 0.62, 0.78, rgba(25, 132, 152, 0.52)),
            (0.86, 0.18, 0.58, 0.74, rgba(168, 104, 42, 0.44)),
            (0.48, 0.80, 0.62, 0.76, rgba(76, 194, 255, 0.36)),
            (0.72, 0.88, 0.50, 0.66, rgba(255, 155, 80, 0.28)),
        ] {
            if let Some(b) = p.radial_brush(
                mx + mw * cx,
                my + mh * cy,
                mw * rx,
                mh * ry,
                &[
                    (0.0, color),
                    (0.70, scale_alpha(color, 0.0)),
                    (1.0, scale_alpha(color, 0.0)),
                ],
            ) {
                unsafe {
                    p.ctx.FillRoundedRectangle(&base_card, &b);
                }
            }
        }
        if let Some(b) = p.linear_brush(
            mx,
            my,
            mx + mw,
            my + mh,
            &[
                (0.0, rgba(255, 110, 60, 0.0)),
                (0.28, rgba(255, 110, 60, 0.0)),
                (0.39, rgba(255, 110, 60, 0.32)),
                (0.44, rgba(255, 196, 70, 0.32)),
                (0.49, rgba(40, 210, 170, 0.28)),
                (0.54, rgba(40, 150, 255, 0.34)),
                (0.59, rgba(125, 95, 255, 0.32)),
                (0.64, rgba(185, 105, 255, 0.22)),
                (0.74, rgba(185, 105, 255, 0.0)),
                (1.0, rgba(185, 105, 255, 0.0)),
            ],
        ) {
            unsafe {
                p.ctx.FillRoundedRectangle(&base_card, &b);
            }
        }
        if let Some(b) = p.radial_brush(
            mx + mw * 0.10,
            my,
            mw * 1.2,
            mh * 0.9,
            &[
                (0.0, rgba(255, 255, 255, 0.13)),
                (0.44, rgba(255, 255, 255, 0.0)),
                (1.0, rgba(255, 255, 255, 0.0)),
            ],
        ) {
            unsafe {
                p.ctx.FillRoundedRectangle(&base_card, &b);
            }
        }
        if let Some(b) = p.radial_brush(
            mx + mw,
            my + mh,
            mw * 0.9,
            mh * 0.8,
            &[
                (0.0, rgba(76, 194, 255, 0.115)),
                (0.58, rgba(76, 194, 255, 0.0)),
                (1.0, rgba(76, 194, 255, 0.0)),
            ],
        ) {
            unsafe {
                p.ctx.FillRoundedRectangle(&base_card, &b);
            }
        }
        if let Some(b) = p.linear_brush(
            mx,
            my,
            mx + mw,
            my + mh,
            &[
                (0.0, rgba(255, 255, 255, 0.02)),
                (0.38, rgba(255, 255, 255, 0.01)),
                (0.64, rgba(255, 255, 255, 0.005)),
                (1.0, rgba(255, 255, 255, 0.032)),
            ],
        ) {
            unsafe {
                p.ctx.FillRoundedRectangle(&base_card, &b);
            }
        }
        // 112deg liquid sheen band.
        if let Some(b) = p.linear_brush(
            mx,
            my,
            mx + mw,
            my + mh,
            &[
                (0.0, rgba(255, 255, 255, 0.0)),
                (0.30, rgba(255, 255, 255, 0.0)),
                (0.46, rgba(255, 255, 255, 0.23)),
                (0.53, rgba(255, 255, 255, 0.025)),
                (0.60, rgba(255, 255, 255, 0.0)),
                (1.0, rgba(255, 255, 255, 0.0)),
            ],
        ) {
            unsafe {
                p.ctx.FillRoundedRectangle(&base_card, &b);
            }
        }
        if let Some(b) = p.linear_brush(
            mx,
            my,
            mx + mw,
            my + mh,
            &[
                (0.0, rgba(255, 255, 255, 0.38)),
                (0.15, rgba(255, 255, 255, 0.09)),
                (0.32, rgba(255, 255, 255, 0.0)),
                (0.70, rgba(255, 255, 255, 0.0)),
                (0.86, rgba(255, 255, 255, 0.06)),
                (1.0, rgba(255, 255, 255, 0.19)),
            ],
        ) {
            unsafe {
                p.ctx.FillRoundedRectangle(&base_card, &b);
            }
        }
        if frost_layer_ready {
            unsafe {
                p.ctx.PopLayer();
            }
        }
    }

    // Live refraction adapts its own footage before the UI surface is drawn.
    // The production runtime keeps the lens free of any whole-card veil and
    // relies on adaptive ink polarity with clean, halo-free lettering, so the
    // fabricated preview intentionally adds no gray scrim either.

    // CSS glass rim: inset top highlight + 1px ring + bottom inner glow.
    if let Some(b) = p.linear_brush(
        mx,
        my + mh - 6.0 * card_scale,
        mx,
        my + mh,
        &[
            (0.0, rgba(255, 255, 255, 0.0)),
            (0.55, rgba(255, 255, 255, 0.06)),
            (1.0, rgba(255, 255, 255, 0.25)),
        ],
    ) {
        unsafe {
            p.ctx.FillRoundedRectangle(&base_card, &b);
        }
    }
    if let Some(b) = p.linear_brush(
        mx,
        my,
        mx,
        my + mh,
        &[
            (0.0, rgba(255, 255, 255, 0.90)),
            (0.014, rgba(255, 255, 255, 0.34)),
            (0.50, rgba(255, 255, 255, 0.30)),
            (0.986, rgba(255, 255, 255, 0.28)),
            (1.0, rgba(255, 255, 255, 0.34)),
        ],
    ) {
        unsafe {
            p.ctx
                .DrawRoundedRectangle(&base_card, &b, (1.25 * card_scale).max(1.0), None);
        }
    }
    p.stroke_round(
        mx + 1.4 * card_scale,
        my + 1.4 * card_scale,
        mw - 2.8 * card_scale,
        mh - 2.8 * card_scale,
        (mr - 1.4 * card_scale).max(0.0),
        rgba(255, 255, 255, 0.06),
        (0.6 * card_scale).max(0.5),
    );

    // Status dot mirrors the OSD's shared dot palette.
    let dot_x = mx + 162.0 * card_scale;
    let dot_y = my + 18.0 * card_scale;
    let dots = dot_palette(mini_light, state.preview_on);
    if state.preview_on {
        p.fill_ellipse(dot_x, dot_y, 7.0 * card_scale, 7.0 * card_scale, dots.halo);
        p.fill_ellipse(dot_x, dot_y, 5.2 * card_scale, 5.2 * card_scale, dots.glow);
        p.fill_ellipse(dot_x, dot_y, 3.0 * card_scale, 3.0 * card_scale, dots.core);
        p.fill_ellipse(
            dot_x - 0.85 * card_scale,
            dot_y - 0.85 * card_scale,
            0.85 * card_scale,
            0.85 * card_scale,
            dots.glint,
        );
    } else {
        p.fill_ellipse(dot_x, dot_y, 3.0 * card_scale, 3.0 * card_scale, dots.core);
    }

    // Glyph.
    let glyph = key_glyph(state.preview_key, state.preview_on);
    let lettering = text_colors(mini_light, state.preview_on);
    let glyph_color = lettering.glyph;
    let (gfont, gsize) = match state.preview_key {
        LockKey::Scroll => (w!("Segoe UI Symbol"), 52.0 * card_scale),
        _ => (w!("Segoe UI Variable Display"), 62.0 * card_scale),
    };
    p.text_font(
        glyph,
        mx,
        my + 20.0 * card_scale,
        mw,
        74.0 * card_scale,
        gsize,
        if state.preview_key == LockKey::Scroll {
            DWRITE_FONT_WEIGHT_REGULAR
        } else {
            DWRITE_FONT_WEIGHT_SEMI_BOLD
        },
        glyph_color,
        DWRITE_TEXT_ALIGNMENT_CENTER,
        DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
        false,
        gfont,
    );

    // Meta row: title + state, centered horizontally.
    let title = key_title(p.lang, state.preview_key);
    let state_text = if state.preview_on {
        t(p.lang, "osd.state.on")
    } else {
        t(p.lang, "osd.state.off")
    };
    let meta_size = 12.0 * card_scale;
    let title_w = p.text_width_raw(title, meta_size, DWRITE_FONT_WEIGHT_REGULAR);
    let state_w = p.text_width_raw(state_text, meta_size, DWRITE_FONT_WEIGHT_SEMI_BOLD);
    let gap = 7.0 * card_scale;
    let meta_x = mx + (mw - (title_w + gap + state_w)) / 2.0;
    let meta_y = my + 94.0 * card_scale;
    let meta_h = 16.0 * card_scale;
    let title_color = lettering.title;
    let state_color = lettering.state;
    p.text_raw(
        title,
        meta_x,
        meta_y,
        title_w + 4.0,
        meta_h,
        meta_size,
        DWRITE_FONT_WEIGHT_REGULAR,
        title_color,
        DWRITE_TEXT_ALIGNMENT_LEADING,
        DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
        false,
    );
    p.text_raw(
        state_text,
        meta_x + title_w + gap,
        meta_y,
        state_w + 4.0,
        meta_h,
        meta_size,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        state_color,
        DWRITE_TEXT_ALIGNMENT_LEADING,
        DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
        false,
    );

    if card_layer_ready {
        unsafe {
            p.ctx.PopLayer();
        }
    }
    if layer_ready {
        unsafe {
            p.ctx.PopLayer();
        }
    }
}

#[allow(dead_code)]
fn draw_preview_stage_legacy(
    p: &Painter<'_>,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    state: &ViewState<'_>,
) {
    let radius = 12.0;
    let rounded = D2D1_ROUNDED_RECT {
        rect: D2D_RECT_F {
            left: x,
            top: y,
            right: x + w,
            bottom: y + h,
        },
        radiusX: radius,
        radiusY: radius,
    };
    let preview_light = match state.config.osd.theme {
        ThemeMode::System => state.system_light,
        ThemeMode::Dark => false,
        ThemeMode::Light => true,
    };

    // Rounded clip via a layer with a rounded-rectangle geometry mask.
    let layer_ready = unsafe {
        let factory = p.ctx.GetFactory().ok();
        let geom = factory.and_then(|f| {
            f.CreateRoundedRectangleGeometry(&rounded)
                .ok()
                .and_then(|g| g.cast::<ID2D1Geometry>().ok())
        });
        let layer = p.ctx.CreateLayer(None).ok();
        match (geom, layer) {
            (Some(geom), Some(layer)) => {
                let params = D2D1_LAYER_PARAMETERS1 {
                    contentBounds: rounded.rect,
                    geometricMask: ManuallyDrop::new(Some(geom)),
                    maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                    maskTransform: Matrix3x2::identity(),
                    opacity: 1.0,
                    opacityBrush: ManuallyDrop::new(None),
                    layerOptions: D2D1_LAYER_OPTIONS1_NONE,
                };
                p.ctx.PushLayer(&params, &layer);
                true
            }
            _ => false,
        }
    };

    if preview_light {
        // Light: luminous rainbow diagonal bands over a cool white base.
        if let Some(b) = p.linear_brush(
            x,
            y,
            x + w,
            y + h,
            &[
                (0.0, rgba(243, 247, 255, 1.0)),
                (0.5, rgba(224, 236, 255, 1.0)),
                (1.0, rgba(206, 225, 255, 1.0)),
            ],
        ) {
            unsafe {
                p.ctx.FillRoundedRectangle(&rounded, &b);
            }
        }
        // Diagonal rainbow ribbon.
        let bands: [(f32, f32, D2D1_COLOR_F); 5] = [
            (-26.0, 54.0, rgba(255, 156, 92, 0.58)),
            (20.0, 48.0, rgba(255, 214, 102, 0.56)),
            (62.0, 52.0, rgba(94, 226, 214, 0.52)),
            (108.0, 54.0, rgba(96, 160, 255, 0.52)),
            (156.0, 58.0, rgba(170, 128, 255, 0.46)),
        ];
        for (off, width, color) in bands {
            p.line(
                x + off,
                y + h + 4.0,
                x + off + h + 8.0,
                y - 4.0,
                color,
                width,
            );
        }
        // Fine white diagonal lines.
        let mut off = -h;
        while off < w + h {
            p.line(
                x + off,
                y + h,
                x + off + h,
                y,
                rgba(255, 255, 255, 0.42),
                1.0,
            );
            off += 30.0;
        }
        // Soft radial light blooms.
        for (cx, cy, rx, ry, color) in [
            (0.12, 0.18, 0.34, 0.70, rgba(255, 255, 255, 0.62)),
            (0.76, 0.10, 0.36, 0.74, rgba(255, 196, 128, 0.42)),
            (0.88, 0.86, 0.36, 0.72, rgba(110, 170, 255, 0.40)),
            (0.38, 0.94, 0.32, 0.58, rgba(120, 232, 222, 0.32)),
        ] {
            if let Some(b) = p.radial_brush(
                x + w * cx,
                y + h * cy,
                w * rx,
                h * ry,
                &[(0.0, color), (1.0, scale_alpha(color, 0.0))],
            ) {
                unsafe {
                    p.ctx.FillRectangle(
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
    } else {
        // Dark: deep gradient, colored blooms and fine white diagonal lines.
        p.fill_round(x, y, w, h, radius, rgba(8, 16, 28, 1.0));
        if let Some(b) = p.linear_brush(
            x,
            y,
            x + w,
            y + h,
            &[
                (0.0, rgba(10, 22, 38, 1.0)),
                (0.55, rgba(14, 26, 44, 1.0)),
                (1.0, rgba(10, 18, 32, 1.0)),
            ],
        ) {
            unsafe {
                p.ctx.FillRectangle(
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
        // Subtle diagonal color ribbons.
        let bands: [(f32, f32, D2D1_COLOR_F); 3] = [
            (-10.0, 62.0, rgba(56, 189, 248, 0.16)),
            (78.0, 58.0, rgba(251, 146, 60, 0.13)),
            (170.0, 66.0, rgba(139, 92, 246, 0.14)),
        ];
        for (off, width, color) in bands {
            p.line(
                x + off,
                y + h + 4.0,
                x + off + h + 8.0,
                y - 4.0,
                color,
                width,
            );
        }
        let mut off = -h;
        while off < w + h {
            p.line(
                x + off,
                y + h,
                x + off + h,
                y,
                rgba(255, 255, 255, 0.08),
                1.0,
            );
            off += 26.0;
        }
        for (cx, cy, rx, ry, color) in [
            (0.18, 0.22, 0.38, 0.72, rgba(56, 189, 248, 0.42)),
            (0.72, 0.12, 0.34, 0.68, rgba(251, 146, 60, 0.38)),
            (0.92, 0.82, 0.38, 0.72, rgba(59, 130, 246, 0.42)),
            (0.36, 0.92, 0.34, 0.60, rgba(168, 85, 247, 0.34)),
        ] {
            if let Some(b) = p.radial_brush(
                x + w * cx,
                y + h * cy,
                w * rx,
                h * ry,
                &[(0.0, color), (1.0, scale_alpha(color, 0.0))],
            ) {
                unsafe {
                    p.ctx.FillRectangle(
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
    }

    // Mini OSD card in the center of the stage.
    let factor = 0.8 + 0.2 * state.config.osd.scale;
    let mw = 98.0 * factor;
    let mh = 76.0 * factor;
    let mx = x + (w - mw) / 2.0;
    let my = y + (h - mh) / 2.0;
    let mr = 16.0 * factor;
    let op = state.config.osd.opacity;
    let mini_light = preview_light;
    // Soft shadow under the card.
    p.fill_round(
        mx - 1.0,
        my + 2.0,
        mw + 2.0,
        mh + 2.0,
        mr + 1.0,
        rgba(0, 0, 0, if mini_light { 0.10 } else { 0.28 } * op),
    );
    let base = if mini_light {
        rgba(246, 251, 255, 0.42 * op)
    } else {
        rgba(8, 14, 24, 0.56 * op)
    };
    p.fill_round(mx, my, mw, mh, mr, base);
    // Top-left highlight and bottom-right tint.
    if let Some(b) = p.radial_brush(
        mx + mw * 0.18,
        my + mh * 0.08,
        mw * 0.72,
        mh * 0.66,
        &[
            (
                0.0,
                rgba(255, 255, 255, if mini_light { 0.42 } else { 0.16 } * op),
            ),
            (1.0, rgba(255, 255, 255, 0.0)),
        ],
    ) {
        unsafe {
            p.ctx.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: mx,
                        top: my,
                        right: mx + mw,
                        bottom: my + mh,
                    },
                    radiusX: mr,
                    radiusY: mr,
                },
                &b,
            );
        }
    }
    // Diagonal liquid highlight.
    if let Some(b) = p.linear_brush(
        mx,
        my,
        mx + mw,
        my + mh,
        &[
            (0.0, rgba(255, 255, 255, 0.0)),
            (0.40, rgba(255, 255, 255, 0.0)),
            (
                0.48,
                rgba(255, 255, 255, if mini_light { 0.24 } else { 0.10 } * op),
            ),
            (0.56, rgba(255, 255, 255, 0.0)),
            (1.0, rgba(255, 255, 255, 0.0)),
        ],
    ) {
        unsafe {
            p.ctx.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: mx,
                        top: my,
                        right: mx + mw,
                        bottom: my + mh,
                    },
                    radiusX: mr,
                    radiusY: mr,
                },
                &b,
            );
        }
    }
    let border = if mini_light {
        rgba(255, 255, 255, 0.90 * op)
    } else {
        rgba(255, 255, 255, 0.36 * op)
    };
    p.stroke_round(mx, my, mw, mh, mr, border, 1.0);

    // Status dot.
    let dot_x = mx + mw - 11.0 * factor;
    let dot_y = my + 11.0 * factor;
    let accent = rgba(76, 194, 255, 1.0);
    if state.preview_on {
        p.fill_ellipse(
            dot_x,
            dot_y,
            4.6 * factor,
            4.6 * factor,
            scale_alpha(accent, 0.18 * op),
        );
        p.fill_ellipse(
            dot_x,
            dot_y,
            2.3 * factor,
            2.3 * factor,
            scale_alpha(accent, op),
        );
    } else {
        let c = if mini_light {
            rgba(12, 22, 32, 0.28 * op)
        } else {
            rgba(255, 255, 255, 0.24 * op)
        };
        p.fill_ellipse(dot_x, dot_y, 2.3 * factor, 2.3 * factor, c);
    }

    // Glyph.
    let glyph = key_glyph(state.preview_key, state.preview_on);
    let glyph_color = if mini_light {
        rgba(3, 13, 22, op)
    } else {
        rgba(255, 255, 255, 0.98 * op)
    };
    let (gfont, gsize) = match state.preview_key {
        LockKey::Scroll => (w!("Segoe UI Symbol"), 30.0 * factor),
        _ => (w!("Segoe UI Variable Display"), 35.0 * factor),
    };
    p.text_font(
        glyph,
        mx,
        my + 5.0 * factor,
        mw,
        42.0 * factor,
        gsize,
        if state.preview_key == LockKey::Scroll {
            DWRITE_FONT_WEIGHT_REGULAR
        } else {
            DWRITE_FONT_WEIGHT_SEMI_BOLD
        },
        glyph_color,
        DWRITE_TEXT_ALIGNMENT_CENTER,
        DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
        false,
        gfont,
    );

    // Meta row.
    let title = key_title(p.lang, state.preview_key);
    let state_text = if state.preview_on {
        t(p.lang, "osd.state.on")
    } else {
        t(p.lang, "osd.state.off")
    };
    let title_color = if mini_light {
        rgba(3, 10, 18, 0.90 * op)
    } else {
        rgba(255, 255, 255, 0.70 * op)
    };
    let state_color = if state.preview_on {
        if mini_light {
            rgba(0, 79, 148, op)
        } else {
            scale_alpha(accent, op)
        }
    } else if mini_light {
        rgba(3, 10, 18, 0.76 * op)
    } else {
        rgba(255, 255, 255, 0.46 * op)
    };
    let title_w = p.text_width(title, 7.4 * factor, DWRITE_FONT_WEIGHT_REGULAR);
    let state_w = p.text_width(state_text, 7.4 * factor, DWRITE_FONT_WEIGHT_SEMI_BOLD);
    let gap = 4.0 * factor;
    let start_x = mx + (mw - (title_w + gap + state_w)) / 2.0;
    let meta_y = my + mh - 20.0 * factor;
    p.text(
        title,
        start_x,
        meta_y,
        title_w + 4.0,
        14.0 * factor,
        7.4 * factor,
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
        14.0 * factor,
        7.4 * factor,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        state_color,
        DWRITE_TEXT_ALIGNMENT_LEADING,
        DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
        false,
    );

    if layer_ready {
        unsafe {
            p.ctx.PopLayer();
        }
    }
}

fn selected_monitor_index(cfg: &Config, monitors: &[MonitorDescriptor]) -> Option<usize> {
    if cfg.osd.monitor.eq_ignore_ascii_case("cursor") {
        return None;
    }
    if monitors.is_empty() {
        return None;
    }
    if cfg.osd.monitor.is_empty() {
        monitors.iter().position(|m| m.primary).or(Some(0))
    } else {
        monitors
            .iter()
            .position(|m| m.device.eq_ignore_ascii_case(&cfg.osd.monitor))
            .or_else(|| monitors.iter().position(|m| m.primary))
            .or(Some(0))
    }
}

pub fn active_position_preset(
    cfg: &Config,
    _monitors: &[MonitorDescriptor],
) -> Option<PositionPreset> {
    osd_matching_preset(&cfg.osd)
}

fn draw_osd_page(p: &mut Painter<'_>, state: &ViewState<'_>) {
    let (cx, cw) = content_rect(state);
    let cfg = state.config;
    let lang = p.lang;
    let view = OsdView::from(cfg);
    let sp = spacing_scale(cfg.general.font_size);
    let (y1, h1, y2, h2, y3, h3) = osd_card_geometry(cfg.general.font_size);

    // Card 1: keys to watch.
    let y = y1;
    let h = h1;
    p.card(cx, y, cw, h);
    p.card_title(cx, y, t(lang, "osd.keys"));
    let keys = [LockKey::Caps, LockKey::Num, LockKey::Scroll];
    for (i, key) in keys.iter().enumerate() {
        let cy = y + (64.0 + i as f32 * 48.0) * sp;
        let cs = p.font_scale.clamp(1.0, 1.3);
        let kb_w = 26.0 * cs;
        let kb_h = 24.0 * cs;
        let box_y = cy - kb_h / 2.0;
        // Keycap.
        p.fill_round(cx + 16.0, box_y, kb_w, kb_h, 7.0 * cs, p.p.chip_bg);
        p.stroke_round(cx + 16.0, box_y, kb_w, kb_h, 7.0 * cs, p.p.chip_border, 1.0);
        let (glyph, font, weight) = match key {
            LockKey::Caps => (
                "A",
                w!("Segoe UI Variable Display"),
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
            ),
            LockKey::Num => (
                "1",
                w!("Segoe UI Variable Display"),
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
            ),
            LockKey::Scroll => (
                "\u{21C5}",
                w!("Segoe UI Symbol"),
                DWRITE_FONT_WEIGHT_REGULAR,
            ),
        };
        p.text_font(
            glyph,
            cx + 16.0,
            box_y,
            kb_w,
            kb_h,
            13.0 * p.font_scale,
            weight,
            p.p.text,
            DWRITE_TEXT_ALIGNMENT_CENTER,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
            font,
        );
        let main = key_title(lang, *key);
        let sub = key_english(*key);
        let has_sub = !main.eq_ignore_ascii_case(sub);
        let fs = p.font_scale;
        let text_x = cx + 16.0 + kb_w + 10.0;
        if has_sub {
            p.text(
                main,
                text_x,
                cy - 15.0 - 7.5 * (fs - 1.0),
                260.0,
                15.0,
                11.2,
                DWRITE_FONT_WEIGHT_MEDIUM,
                p.p.text,
                DWRITE_TEXT_ALIGNMENT_LEADING,
                DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
                false,
            );
            p.text(
                sub,
                text_x,
                cy + 1.0 + 8.0 * (fs - 1.0),
                260.0,
                14.0,
                9.0,
                DWRITE_FONT_WEIGHT_REGULAR,
                p.p.text2,
                DWRITE_TEXT_ALIGNMENT_LEADING,
                DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
                false,
            );
        } else {
            p.text(
                main,
                text_x,
                cy - 12.0,
                260.0,
                24.0,
                11.5,
                DWRITE_FONT_WEIGHT_MEDIUM,
                p.p.text,
                DWRITE_TEXT_ALIGNMENT_LEADING,
                DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
                false,
            );
        }
        p.toggle(
            cx + cw - 16.0 - 42.0,
            cy - 12.0,
            key_enabled(cfg, *key),
            Action::ToggleKey(*key),
        );
        if i < keys.len() - 1 {
            p.fill_rect(
                cx + 16.0,
                y + (88.0 + i as f32 * 48.0) * sp,
                cw - 32.0,
                1.0,
                p.p.divider,
            );
        }
    }

    // Card 2: appearance with embedded live preview.
    let y = y2;
    let h = h2;
    p.card(cx, y, cw, h);
    p.card_title(cx, y, t(lang, "osd.appearance"));

    // Theme row.
    let theme_cy = y + 64.0 * sp;
    p.row_label(cx + 16.0, theme_cy, t(lang, "osd.theme"));
    let seg_w = 216.0 * p.font_scale.max(1.0);
    p.segmented(
        cx + cw - 16.0 - seg_w,
        theme_cy - 14.0,
        seg_w,
        28.0,
        &[
            (
                t(lang, "osd.theme.system"),
                Action::Theme(ThemeMode::System),
                cfg.osd.theme == ThemeMode::System,
            ),
            (
                t(lang, "osd.theme.dark"),
                Action::Theme(ThemeMode::Dark),
                cfg.osd.theme == ThemeMode::Dark,
            ),
            (
                t(lang, "osd.theme.light"),
                Action::Theme(ThemeMode::Light),
                cfg.osd.theme == ThemeMode::Light,
            ),
        ],
    );

    // Sliders.
    let scale_text = format!("{}%", (view.scale * 100.0).round() as i32);
    p.slider_row(
        cx,
        cw,
        y + 98.0 * sp,
        t(lang, "osd.scale"),
        SliderKind::Scale,
        &scale_text,
        preview_fraction(SliderKind::Scale, &view),
    );
    let opacity_text = format!("{}%", (view.opacity * 100.0).round() as i32);
    p.slider_row(
        cx,
        cw,
        y + 146.0 * sp,
        t(lang, "osd.opacity"),
        SliderKind::Opacity,
        &opacity_text,
        preview_fraction(SliderKind::Opacity, &view),
    );
    let blur_text = format!("{}%", view.blur_percent);
    p.slider_row(
        cx,
        cw,
        y + 194.0 * sp,
        t(lang, "osd.blur"),
        SliderKind::Blur,
        &blur_text,
        preview_fraction(SliderKind::Blur, &view),
    );

    // Real glass row (experimental).
    let glass_cy = y + 256.0 * sp;
    p.row_label(cx + 16.0, glass_cy, t(lang, "osd.real_glass"));
    let label_w = p.text_width(t(lang, "osd.real_glass"), 11.5, DWRITE_FONT_WEIGHT_REGULAR);
    let badge = t(lang, "osd.experimental");
    let bw = (p.text_width(badge, 8.5, DWRITE_FONT_WEIGHT_SEMI_BOLD) + 14.0).max(34.0);
    let bx = cx + 16.0 + label_w + 8.0;
    let by = glass_cy - 8.0;
    p.fill_round(bx, by, bw, 16.0, 8.0, scale_alpha(p.p.accent, 0.12));
    p.stroke_round(bx, by, bw, 16.0, 8.0, scale_alpha(p.p.accent, 0.30), 1.0);
    p.text(
        badge,
        bx,
        by,
        bw,
        16.0,
        8.3,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        p.p.accent_text,
        DWRITE_TEXT_ALIGNMENT_CENTER,
        DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
        false,
    );
    p.toggle(
        cx + cw - 16.0 - 42.0,
        glass_cy - 12.0,
        cfg.osd.real_glass,
        Action::ToggleRealGlass,
    );

    p.fill_rect(cx + 16.0, y + 286.0 * sp, cw - 32.0, 1.0, p.p.divider);

    // Preview header.
    p.text(
        t(lang, "osd.preview"),
        cx + 16.0,
        y + 292.0 * sp,
        180.0,
        24.0,
        11.5,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        p.p.text,
        DWRITE_TEXT_ALIGNMENT_LEADING,
        DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
        false,
    );

    // Preview stage with colorful diagonal backdrop.
    draw_preview_stage(p, cx + 14.0, y + 324.0 * sp, cw - 28.0, 132.0 * sp, state);

    // Preview keys + desktop preview button.
    let row_y = y + 468.0 * sp;
    let preview_keys = [
        (LockKey::Caps, "Caps", Action::PreviewKey(LockKey::Caps)),
        (LockKey::Num, "Num", Action::PreviewKey(LockKey::Num)),
        (
            LockKey::Scroll,
            "Scroll",
            Action::PreviewKey(LockKey::Scroll),
        ),
    ];
    let mut kx = cx + 14.0;
    for (key, label, action) in preview_keys {
        let kw = if label.len() > 4 { 64.0 } else { 52.0 };
        p.pill_button(kx, row_y, kw, 34.0, label, state.preview_key == key, action);
        kx += kw + 8.0;
    }
    let desktop_preview = t(lang, "action.desktop_preview");
    let preview_btn_w =
        p.fit_button_width(desktop_preview, 11.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, 122.0);
    p.primary_button(
        cx + cw - 14.0 - preview_btn_w,
        row_y,
        preview_btn_w,
        34.0,
        desktop_preview,
        Action::DesktopPreview,
    );

    // Card 3: behavior.
    let y = y3;
    let h = h3;
    p.card(cx, y, cw, h);
    p.card_title(cx, y, t(lang, "osd.behavior"));
    let duration_text = format!("{} ms", view.duration_ms);
    p.slider_row(
        cx,
        cw,
        y + 50.0 * sp,
        t(lang, "osd.duration"),
        SliderKind::Duration,
        &duration_text,
        preview_fraction(SliderKind::Duration, &view),
    );
    let display_cy = y + 112.0 * sp;
    p.row_label(cx + 16.0, display_cy, t(lang, "osd.monitor"));
    let monitor_label = monitor_label(lang, cfg, state.monitors);
    let bw = 176.0;
    let bx = cx + cw - 16.0 - bw;
    let by = display_cy - 16.0;
    let open = state.monitor_open;
    let hovered = p.hovered(Action::ToggleMonitorMenu);
    let bg = if open || hovered {
        scale_alpha(p.p.accent, 0.12)
    } else {
        p.p.chip_bg
    };
    let border = if open || hovered {
        scale_alpha(p.p.accent, 0.50)
    } else {
        p.p.chip_border
    };
    p.fill_round(bx, by, bw, 32.0, 8.0, bg);
    p.stroke_round(bx, by, bw, 32.0, 8.0, border, 1.0);
    p.text(
        &monitor_label,
        bx + 12.0,
        by,
        bw - 38.0,
        32.0,
        10.6,
        DWRITE_FONT_WEIGHT_MEDIUM,
        if open || hovered {
            p.p.accent_text
        } else {
            p.p.text
        },
        DWRITE_TEXT_ALIGNMENT_LEADING,
        DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
        false,
    );
    let chx = bx + bw - 17.0;
    let chy = by + 16.0;
    let cc = if open || hovered {
        p.p.accent_text
    } else {
        p.p.text2
    };
    if open {
        p.line(chx - 4.0, chy + 2.0, chx, chy - 2.2, cc, 1.3);
        p.line(chx, chy - 2.2, chx + 4.0, chy + 2.0, cc, 1.3);
    } else {
        p.line(chx - 4.0, chy - 2.0, chx, chy + 2.2, cc, 1.3);
        p.line(chx, chy + 2.2, chx + 4.0, chy - 2.0, cc, 1.3);
    }
    p.hotspots.push(Hotspot {
        x: bx,
        y: by,
        w: bw,
        h: 32.0,
        action: Action::ToggleMonitorMenu,
        track: None,
    });
    // Position preset selector.
    let pos_cy = y + 160.0 * sp;
    p.row_label(cx + 16.0, pos_cy, t(lang, "osd.position"));
    let pos_label = match active_position_preset(cfg, state.monitors) {
        Some(preset) => t(lang, preset.key()).to_string(),
        None => t(lang, "osd.position.custom").to_string(),
    };
    let pby = pos_cy - 16.0;
    let p_open = state.position_open;
    let p_hovered = p.hovered(Action::TogglePositionMenu);
    let p_bg = if p_open || p_hovered {
        scale_alpha(p.p.accent, 0.12)
    } else {
        p.p.chip_bg
    };
    let p_border = if p_open || p_hovered {
        scale_alpha(p.p.accent, 0.50)
    } else {
        p.p.chip_border
    };
    p.fill_round(bx, pby, bw, 32.0, 8.0, p_bg);
    p.stroke_round(bx, pby, bw, 32.0, 8.0, p_border, 1.0);
    p.text(
        &pos_label,
        bx + 12.0,
        pby,
        bw - 18.0,
        32.0,
        10.6,
        DWRITE_FONT_WEIGHT_MEDIUM,
        if p_open || p_hovered {
            p.p.accent_text
        } else {
            p.p.text
        },
        DWRITE_TEXT_ALIGNMENT_LEADING,
        DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
        false,
    );
    let pcc = if p_open || p_hovered {
        p.p.accent_text
    } else {
        p.p.text2
    };
    if p_open {
        p.line(chx - 4.0, pby + 18.0, chx, pby + 13.8, pcc, 1.3);
        p.line(chx, pby + 13.8, chx + 4.0, pby + 18.0, pcc, 1.3);
    } else {
        p.line(chx - 4.0, pby + 14.0, chx, pby + 18.2, pcc, 1.3);
        p.line(chx, pby + 18.2, chx + 4.0, pby + 14.0, pcc, 1.3);
    }
    p.hotspots.push(Hotspot {
        x: bx,
        y: pby,
        w: bw,
        h: 32.0,
        action: Action::TogglePositionMenu,
        track: None,
    });

    // X / Y sliders.
    let (pos_x, pos_y) = osd_effective_percent(&cfg.osd);
    let x_text = format!("{}%", pos_x);
    let x_frac = pos_x as f32 / 100.0;
    p.slider_row(
        cx,
        cw,
        y + 194.0 * sp,
        "X",
        SliderKind::PosX,
        &x_text,
        x_frac,
    );
    let y_text = format!("{}%", pos_y);
    let y_frac = pos_y as f32 / 100.0;
    p.slider_row(
        cx,
        cw,
        y + 242.0 * sp,
        "Y",
        SliderKind::PosY,
        &y_text,
        y_frac,
    );
}

fn draw_monitor_dropdown(p: &mut Painter<'_>, state: &ViewState<'_>) {
    let (cx, cw) = content_rect(state);
    let lang = p.lang;
    let monitors = state.monitors;
    let item_h = 34.0;
    let pad = 8.0;
    let count = monitors.len().max(1) + 1;
    let panel_w = 300.0;
    let panel_x = cx + cw - 14.0 - panel_w;
    let panel_h = pad * 2.0 + count as f32 * item_h;
    let (_, _, _, _, y3, _) = osd_card_geometry(state.config.general.font_size);
    let sp = spacing_scale(state.config.general.font_size);
    let panel_y = dropdown_panel_y(y3 + 96.0 * sp, y3 + 128.0 * sp, panel_h, state);

    p.fill_round(panel_x, panel_y, panel_w, panel_h, 12.0, p.p.panel_bg);
    p.stroke_round(
        panel_x,
        panel_y,
        panel_w,
        panel_h,
        12.0,
        p.p.chip_border,
        1.0,
    );

    let cursor_selected = state.config.osd.monitor.eq_ignore_ascii_case("cursor");
    let cursor_ix = panel_x + pad;
    let cursor_iy = panel_y + pad;
    let cursor_iw = panel_w - pad * 2.0;
    let cursor_action = Action::SelectMonitorCursor;
    if cursor_selected {
        p.fill_round(
            cursor_ix,
            cursor_iy + 1.0,
            cursor_iw,
            item_h - 2.0,
            8.0,
            scale_alpha(p.p.accent, 0.14),
        );
    } else if p.hovered(cursor_action) {
        p.fill_round(
            cursor_ix,
            cursor_iy + 1.0,
            cursor_iw,
            item_h - 2.0,
            8.0,
            p.p.hover_bg,
        );
    }
    p.text(
        t(lang, "osd.monitor_cursor"),
        cursor_ix + 12.0,
        cursor_iy,
        cursor_iw - 24.0,
        item_h,
        10.6,
        if cursor_selected {
            DWRITE_FONT_WEIGHT_SEMI_BOLD
        } else {
            DWRITE_FONT_WEIGHT_MEDIUM
        },
        if cursor_selected {
            p.p.accent_text
        } else {
            p.p.text
        },
        DWRITE_TEXT_ALIGNMENT_LEADING,
        DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
        false,
    );
    p.hotspots.push(Hotspot {
        x: cursor_ix,
        y: cursor_iy,
        w: cursor_iw,
        h: item_h,
        action: cursor_action,
        track: None,
    });

    let selected_idx = selected_monitor_index(state.config, monitors);
    if monitors.is_empty() {
        let iy = panel_y + pad + item_h;
        let selected = !cursor_selected;
        if selected {
            p.fill_round(
                cursor_ix,
                iy + 1.0,
                cursor_iw,
                item_h - 2.0,
                8.0,
                scale_alpha(p.p.accent, 0.14),
            );
        }
        p.text(
            &tf(lang, "osd.monitor_n", &[("n", "1")]),
            cursor_ix + 12.0,
            iy,
            cursor_iw - 24.0,
            item_h,
            10.6,
            if selected {
                DWRITE_FONT_WEIGHT_SEMI_BOLD
            } else {
                DWRITE_FONT_WEIGHT_MEDIUM
            },
            if selected { p.p.accent_text } else { p.p.text },
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
        );
        p.hotspots.push(Hotspot {
            x: cursor_ix,
            y: iy,
            w: cursor_iw,
            h: item_h,
            action: Action::SelectMonitor(0),
            track: None,
        });
        return;
    }

    for (i, m) in monitors.iter().enumerate() {
        let ix = panel_x + pad;
        let iy = panel_y + pad + (i + 1) as f32 * item_h;
        let iw = panel_w - pad * 2.0;
        let action = Action::SelectMonitor(i);
        let selected = selected_idx == Some(i);
        if selected {
            p.fill_round(
                ix,
                iy + 1.0,
                iw,
                item_h - 2.0,
                8.0,
                scale_alpha(p.p.accent, 0.14),
            );
        } else if p.hovered(action) {
            p.fill_round(ix, iy + 1.0, iw, item_h - 2.0, 8.0, p.p.hover_bg);
        }
        let name = tf(lang, "osd.monitor_n", &[("n", &(i + 1).to_string())]);
        let name_w = p.text_width(&name, 10.6, DWRITE_FONT_WEIGHT_SEMI_BOLD);
        p.text(
            &name,
            ix + 12.0,
            iy,
            name_w + 8.0,
            item_h,
            10.6,
            if selected {
                DWRITE_FONT_WEIGHT_SEMI_BOLD
            } else {
                DWRITE_FONT_WEIGHT_MEDIUM
            },
            if selected { p.p.accent_text } else { p.p.text },
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
        );
        if m.primary {
            let primary = t(lang, "osd.monitor_primary");
            let pw = p.text_width(primary, 8.4, DWRITE_FONT_WEIGHT_SEMI_BOLD) + 16.0;
            let px = ix + 12.0 + name_w + 10.0;
            p.fill_round(
                px,
                iy + (item_h - 16.0) / 2.0,
                pw,
                16.0,
                8.0,
                scale_alpha(p.p.accent, 0.12),
            );
            p.text(
                primary,
                px,
                iy + (item_h - 16.0) / 2.0,
                pw,
                16.0,
                8.4,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                p.p.accent_text,
                DWRITE_TEXT_ALIGNMENT_CENTER,
                DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
                false,
            );
        }
        let res = format!("{}×{}", m.width, m.height);
        p.text(
            &res,
            ix + iw - 130.0,
            iy,
            118.0,
            item_h,
            9.5,
            DWRITE_FONT_WEIGHT_REGULAR,
            p.p.text2,
            DWRITE_TEXT_ALIGNMENT_TRAILING,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
        );
        p.hotspots.push(Hotspot {
            x: ix,
            y: iy,
            w: iw,
            h: item_h,
            action,
            track: None,
        });
    }
}

fn draw_position_dropdown(p: &mut Painter<'_>, state: &ViewState<'_>) {
    let (cx, cw) = content_rect(state);
    let lang = p.lang;
    let item_h = 34.0;
    let pad = 8.0;
    let count = PositionPreset::ALL.len();
    let panel_w = 220.0;
    let panel_x = cx + cw - 14.0 - panel_w;
    let panel_h = pad * 2.0 + count as f32 * item_h;
    let (_, _, _, _, y3, _) = osd_card_geometry(state.config.general.font_size);
    let sp = spacing_scale(state.config.general.font_size);
    let panel_y = dropdown_panel_y(y3 + 144.0 * sp, y3 + 176.0 * sp, panel_h, state);

    p.fill_round(panel_x, panel_y, panel_w, panel_h, 12.0, p.p.panel_bg);
    p.stroke_round(
        panel_x,
        panel_y,
        panel_w,
        panel_h,
        12.0,
        p.p.chip_border,
        1.0,
    );

    let selected = active_position_preset(state.config, state.monitors);
    for (i, preset) in PositionPreset::ALL.iter().enumerate() {
        let ix = panel_x + pad;
        let iy = panel_y + pad + i as f32 * item_h;
        let iw = panel_w - pad * 2.0;
        let action = Action::SelectPositionPreset(i);
        let is_selected = selected == Some(*preset);
        if is_selected {
            p.fill_round(
                ix,
                iy + 1.0,
                iw,
                item_h - 2.0,
                8.0,
                scale_alpha(p.p.accent, 0.14),
            );
        } else if p.hovered(action) {
            p.fill_round(ix, iy + 1.0, iw, item_h - 2.0, 8.0, p.p.hover_bg);
        }
        p.text(
            t(lang, preset.key()),
            ix + 12.0,
            iy,
            iw - 36.0,
            item_h,
            10.6,
            if is_selected {
                DWRITE_FONT_WEIGHT_SEMI_BOLD
            } else {
                DWRITE_FONT_WEIGHT_MEDIUM
            },
            if is_selected {
                p.p.accent_text
            } else {
                p.p.text
            },
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
        );
        if is_selected {
            let ckx = ix + iw - 18.0;
            let cky = iy + item_h / 2.0;
            p.line(ckx - 4.0, cky, ckx - 1.0, cky + 3.0, p.p.accent, 1.6);
            p.line(ckx - 1.0, cky + 3.0, ckx + 4.5, cky - 3.4, p.p.accent, 1.6);
        }
        p.hotspots.push(Hotspot {
            x: ix,
            y: iy,
            w: iw,
            h: item_h,
            action,
            track: None,
        });
    }
}

fn draw_liquid_glass_status_card(p: &Painter<'_>, x: f32, y: f32, w: f32, h: f32) {
    // Liquid-glass treatment tuned to a 20% blur-equivalent frost level.
    let blur_p = 0.20f32;
    let light = p.p.text.r < 0.5;
    let base = if light {
        rgba(255, 255, 255, 0.04 + 0.30 * blur_p)
    } else {
        rgba(8, 12, 18, 0.10 + 0.70 * blur_p)
    };
    p.fill_round(x, y, w, h, 12.0, base);
    let frost = if light {
        rgba(255, 255, 255, 0.14 + 0.25 * blur_p)
    } else {
        rgba(255, 255, 255, 0.04 + 0.10 * blur_p)
    };
    p.fill_round(x + 1.0, y + 1.0, w - 2.0, h * 0.46, 10.0, frost);
    let cool = if light {
        rgba(170, 215, 255, 0.12)
    } else {
        rgba(90, 160, 230, 0.06)
    };
    p.fill_round(x + 1.0, y + h * 0.55, w - 2.0, h * 0.43, 10.0, cool);
    let border = if light {
        rgba(255, 255, 255, 0.86)
    } else {
        rgba(255, 255, 255, 0.22)
    };
    p.stroke_round(x, y, w, h, 12.0, border, 1.0);
    let edge = if light {
        rgba(255, 255, 255, 0.80)
    } else {
        rgba(255, 255, 255, 0.18)
    };
    p.line(x + 14.0, y + h - 1.5, x + w - 14.0, y + h - 1.5, edge, 1.0);
}

fn draw_about_page(p: &mut Painter<'_>, state: &ViewState<'_>) {
    let (cx, cw) = content_rect(state);
    let lang = p.lang;
    let center_x = cx + cw / 2.0;

    // App badge.
    let icon = 72.0;
    draw_app_mark(p, center_x - icon / 2.0, 86.0, icon, 17.0);

    // Two-tone app name.
    let fs = p.font_scale;
    let name_raw = 30.0 * fs;
    let key_w = p.text_width_raw("Key", name_raw, DWRITE_FONT_WEIGHT_SEMI_BOLD);
    let lume_w = p.text_width_raw("Lume", name_raw, DWRITE_FONT_WEIGHT_SEMI_BOLD);
    let nx = center_x - (key_w + lume_w) / 2.0;
    let name_h = p
        .text_height_raw("KeyLume", name_raw, DWRITE_FONT_WEIGHT_SEMI_BOLD)
        .max(name_raw * 1.15);
    let name_top = 197.0 - name_h / 2.0;
    p.text_raw(
        "Key",
        nx,
        name_top,
        key_w + 6.0,
        name_h,
        name_raw,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        p.p.accent_text,
        DWRITE_TEXT_ALIGNMENT_LEADING,
        DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
        false,
    );
    p.text_raw(
        "Lume",
        nx + key_w,
        name_top,
        lume_w + 6.0,
        name_h,
        name_raw,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        p.p.text,
        DWRITE_TEXT_ALIGNMENT_LEADING,
        DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
        false,
    );

    // Version lines. Lay them out sequentially from measured line heights so
    // larger UI font sizes keep a clear gap instead of touching.
    let ver_line = format!(
        "{}  v{}",
        t(lang, "about.version"),
        env!("CARGO_PKG_VERSION")
    );
    let ver_raw = 11.5 * fs;
    let ver_h = p
        .text_height_raw(&ver_line, ver_raw, DWRITE_FONT_WEIGHT_MEDIUM)
        .max(ver_raw * 1.2);
    let ver_top = name_top + name_h + 4.0 * fs;
    p.text_raw(
        &ver_line,
        cx,
        ver_top,
        cw,
        ver_h,
        ver_raw,
        DWRITE_FONT_WEIGHT_MEDIUM,
        p.p.text2,
        DWRITE_TEXT_ALIGNMENT_CENTER,
        DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
        false,
    );
    let sys_line = format!("{}  {}", t(lang, "about.os"), windows_version_string());
    let sys_raw = 11.5 * fs;
    let sys_h = p
        .text_height_raw(&sys_line, sys_raw, DWRITE_FONT_WEIGHT_REGULAR)
        .max(sys_raw * 1.2);
    let sys_top = ver_top + ver_h + 2.0 * fs;
    p.text_raw(
        &sys_line,
        cx,
        sys_top,
        cw,
        sys_h,
        sys_raw,
        DWRITE_FONT_WEIGHT_REGULAR,
        p.p.text2,
        DWRITE_TEXT_ALIGNMENT_CENTER,
        DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
        false,
    );

    // Update status card.
    let card_w = (cw - 40.0).min(520.0);
    let card_x = cx + (cw - card_w) / 2.0;
    let card_y = (sys_top + sys_h + 30.0 * fs).max(250.0);
    let card_h = 62.0;
    draw_liquid_glass_status_card(p, card_x, card_y, card_w, card_h);
    let cy = card_y + card_h / 2.0;
    let check_x = card_x + 26.0;
    if state.checking_update || matches!(state.update_status, UpdateStatus::Checking) {
        let phase = state.update_phase as f32 * 0.28;
        let head = ((state.update_phase / 3) % 4) as usize;
        for i in 0..4usize {
            let angle = phase + i as f32 * std::f32::consts::FRAC_PI_2;
            let alpha = if i == head {
                1.0
            } else if i == (head + 3) % 4 {
                0.62
            } else {
                0.34
            };
            p.fill_ellipse(
                check_x + 6.2 * angle.cos(),
                cy + 6.2 * angle.sin(),
                2.2,
                2.2,
                scale_alpha(p.p.accent, alpha),
            );
        }
        p.text(
            t(lang, "about.checking_updates"),
            card_x + 46.0,
            card_y,
            (card_w - 62.0).max(80.0),
            card_h,
            11.5,
            DWRITE_FONT_WEIGHT_MEDIUM,
            p.p.text,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
        );
    } else {
        let (status_text, icon_color, icon_kind, button_label, button_action, btn_icon): (
            String,
            D2D1_COLOR_F,
            &str,
            &str,
            Action,
            &str,
        ) = match state.update_status {
            UpdateStatus::Available { version } => (
                tf(lang, "about.update_available", &[("version", version)]),
                p.p.accent,
                "download",
                t(lang, "action.download_update"),
                Action::DownloadUpdate,
                "\u{E896}",
            ),
            UpdateStatus::Downloading { version, percent } => {
                let pct = percent.to_string();
                (
                    tf(
                        lang,
                        "about.downloading",
                        &[("version", version), ("percent", pct.as_str())],
                    ),
                    p.p.accent,
                    "download",
                    t(lang, "action.cancel_download"),
                    Action::CancelDownload,
                    "\u{E711}",
                )
            }
            UpdateStatus::DownloadFailed { .. } => (
                t(lang, "about.download_failed").to_string(),
                p.p.accent,
                "warn",
                t(lang, "action.retry"),
                Action::RetryUpdate,
                "\u{E72C}",
            ),
            UpdateStatus::ReadyInstall { version } => (
                tf(lang, "about.ready_install", &[("version", version)]),
                p.p.success,
                "download",
                t(lang, "action.restart_install"),
                Action::InstallUpdate,
                "\u{E72C}",
            ),
            UpdateStatus::ReadyPortable { version } => (
                tf(lang, "about.ready_portable", &[("version", version)]),
                p.p.success,
                "download",
                t(lang, "action.restart_update"),
                Action::InstallUpdate,
                "\u{E72C}",
            ),
            UpdateStatus::UpToDate | UpdateStatus::Checking => (
                t(lang, "toast.up_to_date").to_string(),
                p.p.success,
                "check",
                t(lang, "action.check_updates"),
                Action::CheckUpdates,
                "\u{E72C}",
            ),
        };

        p.fill_ellipse(check_x, cy, 9.5, 9.5, scale_alpha(icon_color, 0.16));
        match icon_kind {
            "check" => {
                p.line(check_x - 4.0, cy, check_x - 1.2, cy + 3.2, icon_color, 1.7);
                p.line(
                    check_x - 1.2,
                    cy + 3.2,
                    check_x + 4.2,
                    cy - 3.4,
                    icon_color,
                    1.7,
                );
            }
            "download" => {
                p.line(check_x, cy - 4.2, check_x, cy + 2.2, icon_color, 1.6);
                p.line(check_x - 3.2, cy - 0.2, check_x, cy + 3.0, icon_color, 1.6);
                p.line(check_x + 3.2, cy - 0.2, check_x, cy + 3.0, icon_color, 1.6);
                p.line(
                    check_x - 4.2,
                    cy + 4.0,
                    check_x + 4.2,
                    cy + 4.0,
                    icon_color,
                    1.5,
                );
            }
            "warn" => {
                p.line(check_x, cy - 4.2, check_x, cy + 0.8, icon_color, 1.7);
                p.fill_ellipse(check_x, cy + 3.4, 1.0, 1.0, icon_color);
            }
            _ => {
                p.fill_ellipse(check_x, cy - 2.6, 1.1, 1.1, icon_color);
                p.line(check_x, cy - 0.4, check_x, cy + 4.0, icon_color, 1.6);
            }
        }

        let btn_text_w = p.text_width(button_label, 10.5, DWRITE_FONT_WEIGHT_MEDIUM);
        let ui_scale = p.font_scale.max(1.0);
        let icon_box = 16.0 * ui_scale;
        let icon_gap = 6.0 * ui_scale;
        let content_w = icon_box + icon_gap + btn_text_w;
        let btn_w = (content_w + 32.0).max(104.0);
        let btn_h = 32.0;
        let bx = card_x + card_w - 16.0 - btn_w;
        let by = cy - btn_h / 2.0;
        let status_width = (bx - 12.0 - (card_x + 46.0)).max(80.0);
        p.text(
            &status_text,
            card_x + 46.0,
            card_y,
            status_width,
            card_h,
            11.5,
            DWRITE_FONT_WEIGHT_MEDIUM,
            p.p.text,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            true,
        );

        let content_x = bx + (btn_w - content_w) / 2.0;
        let hovered = p.hovered(button_action);
        let bg = if hovered {
            scale_alpha(p.p.accent, 0.12)
        } else {
            p.p.chip_bg
        };
        let border = if hovered {
            scale_alpha(p.p.accent, 0.50)
        } else {
            p.p.chip_border
        };
        p.fill_round(bx, by, btn_w, btn_h, 8.0, bg);
        p.stroke_round(bx, by, btn_w, btn_h, 8.0, border, 1.0);
        let ic = if hovered { p.p.accent_text } else { p.p.text };
        p.text_font(
            btn_icon,
            content_x,
            by,
            icon_box,
            btn_h,
            12.0 * ui_scale,
            DWRITE_FONT_WEIGHT_REGULAR,
            ic,
            DWRITE_TEXT_ALIGNMENT_CENTER,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
            w!("Segoe Fluent Icons"),
        );
        p.text(
            button_label,
            content_x + icon_box + icon_gap,
            by,
            btn_text_w + 4.0,
            btn_h,
            10.5,
            DWRITE_FONT_WEIGHT_MEDIUM,
            ic,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
        );
        p.hotspots.push(Hotspot {
            x: bx,
            y: by,
            w: btn_w,
            h: btn_h,
            action: button_action,
            track: None,
        });
    }
    if let UpdateStatus::Downloading { percent, .. } = state.update_status {
        let track_x = card_x + 46.0;
        let track_y = card_y + card_h - 9.0;
        let track_w = (card_w - 62.0).max(20.0);
        p.fill_round(track_x, track_y, track_w, 3.0, 1.5, p.p.chip_bg);
        let fill_w = track_w * (*percent).min(100) as f32 / 100.0;
        if fill_w > 1.0 {
            p.fill_round(track_x, track_y, fill_w, 3.0, 1.5, p.p.accent);
        }
    }
    // Link row: GitHub, changelog and feedback.
    let items: [(Action, &str, u8); 3] = [
        (Action::OpenGithub, "GitHub", 0),
        (Action::OpenChangelog, t(lang, "about.changelog"), 1),
        (Action::OpenFeedback, t(lang, "about.feedback"), 2),
    ];
    let link_y = (card_y + card_h + 24.0).max(386.0);
    let link_h = 32.0;
    let icon_scale = spacing_scale(state.config.general.font_size);
    let icon_w = 18.0 * icon_scale;
    let text_gap = 5.0 * icon_scale;
    let widths: Vec<f32> = items
        .iter()
        .map(|(_, label, _)| {
            icon_w + text_gap + p.text_width(label, 11.0, DWRITE_FONT_WEIGHT_MEDIUM)
        })
        .collect();
    let sum_w: f32 = widths.iter().sum();
    let max_gap = ((cw - 24.0 - sum_w) / (items.len() as f32 - 1.0)).max(8.0);
    let gap = (48.0 * p.font_scale.max(1.0)).min(max_gap);
    let total: f32 = sum_w + gap * (items.len() as f32 - 1.0);
    let mut lx = center_x - total / 2.0;
    for (i, (action, label, icon_kind)) in items.iter().enumerate() {
        let hovered = p.hovered(*action);
        let color = if hovered { p.p.accent_text } else { p.p.text };
        let icy = link_y + link_h / 2.0;
        let cx_icon = lx + icon_w * 0.5;
        let u = icon_scale;
        match icon_kind {
            0 => {
                p.fill_github_mark(cx_icon, icy, 16.5 * u, color);
            }
            1 => {
                p.text_font(
                    "\u{E81C}",
                    lx,
                    icy - icon_w * 0.5,
                    icon_w,
                    icon_w,
                    16.0 * u,
                    DWRITE_FONT_WEIGHT_REGULAR,
                    color,
                    DWRITE_TEXT_ALIGNMENT_CENTER,
                    DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
                    false,
                    w!("Segoe Fluent Icons"),
                );
            }
            _ => {
                // Two overlapping speech bubbles: outlined back bubble and solid
                // front bubble, sized to match the visual weight of the other
                // two icons and centred on the same optical axis.
                let ox = cx_icon - 8.5 * u;
                let oy = icy - 7.9 * u;
                // Back bubble (outline) with lower-left tail.
                p.line(
                    ox + 3.2 * u,
                    oy + 8.9 * u,
                    ox + 2.1 * u,
                    oy + 12.0 * u,
                    color,
                    1.35 * u,
                );
                p.line(
                    ox + 2.1 * u,
                    oy + 12.0 * u,
                    ox + 6.0 * u,
                    oy + 8.9 * u,
                    color,
                    1.35 * u,
                );
                p.stroke_round(
                    ox + 0.5 * u,
                    oy + 0.5 * u,
                    10.8 * u,
                    8.6 * u,
                    2.6 * u,
                    color,
                    1.35 * u,
                );
                // Front bubble (solid) with lower-right tail.
                p.line(
                    ox + 13.2 * u,
                    oy + 12.2 * u,
                    ox + 14.8 * u,
                    oy + 15.2 * u,
                    color,
                    2.4 * u,
                );
                p.fill_round(
                    ox + 7.0 * u,
                    oy + 4.8 * u,
                    10.4 * u,
                    8.2 * u,
                    2.5 * u,
                    color,
                );
            }
        }
        p.text(
            label,
            lx + icon_w + text_gap,
            link_y,
            widths[i] - icon_w - text_gap + 4.0,
            link_h,
            11.0,
            DWRITE_FONT_WEIGHT_MEDIUM,
            color,
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
        );
        p.hotspots.push(Hotspot {
            x: lx - 8.0,
            y: link_y - 4.0,
            w: widths[i] + 16.0,
            h: link_h + 8.0,
            action: *action,
            track: None,
        });
        lx += widths[i] + gap;
    }

    // Footer.
    let footer_y = (state.view_h - 54.0).max(468.0);
    p.text(
        t(lang, "about.desc"),
        cx,
        footer_y,
        cw,
        16.0,
        11.5,
        DWRITE_FONT_WEIGHT_REGULAR,
        p.p.text2,
        DWRITE_TEXT_ALIGNMENT_CENTER,
        DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
        false,
    );
}

fn draw_language_dropdown(p: &mut Painter<'_>, state: &ViewState<'_>) {
    let (cx, cw) = content_rect(state);
    let panel_w = (252.0 * p.font_scale.max(1.0)).min((cw - 28.0).max(252.0));
    let panel_x = cx + cw - 14.0 - panel_w;
    let sp = spacing_scale(state.config.general.font_size);
    let cols = 2usize;
    let rows = Lang::ALL.len().div_ceil(cols);
    let item_h = 32.0;
    let pad = 8.0;
    let panel_h = pad * 2.0 + rows as f32 * item_h;
    let panel_y = dropdown_panel_y(52.0 + 192.0 * sp, 52.0 + 224.0 * sp, panel_h, state);

    p.fill_round(panel_x, panel_y, panel_w, panel_h, 14.0, p.p.panel_bg);
    p.stroke_round(
        panel_x,
        panel_y,
        panel_w,
        panel_h,
        14.0,
        p.p.chip_border,
        1.0,
    );

    let item_w = (panel_w - pad * 2.0 - 4.0) / cols as f32;
    for (i, lang) in Lang::ALL.iter().enumerate() {
        let col = i % cols;
        let row = i / cols;
        let ix = panel_x + pad + col as f32 * (item_w + 4.0);
        let iy = panel_y + pad + row as f32 * item_h;
        let action = Action::SelectLanguage(i);
        let selected = *lang == state.lang;
        let hovered = p.hovered(action);
        if selected {
            p.fill_round(
                ix,
                iy + 1.0,
                item_w,
                item_h - 2.0,
                8.0,
                scale_alpha(p.p.accent, 0.14),
            );
        } else if hovered {
            p.fill_round(ix, iy + 1.0, item_w, item_h - 2.0, 8.0, p.p.hover_bg);
        }
        p.text(
            lang.native_name(),
            ix + 10.0,
            iy,
            item_w - 26.0,
            item_h,
            10.4,
            if selected {
                DWRITE_FONT_WEIGHT_SEMI_BOLD
            } else {
                DWRITE_FONT_WEIGHT_REGULAR
            },
            if selected { p.p.accent_text } else { p.p.text },
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
        );
        if selected {
            let tx = ix + item_w - 17.0;
            let ty = iy + item_h / 2.0;
            p.line(tx - 4.0, ty, tx - 1.0, ty + 3.0, p.p.accent, 1.5);
            p.line(tx - 1.0, ty + 3.0, tx + 4.5, ty - 3.5, p.p.accent, 1.5);
        }
        p.hotspots.push(Hotspot {
            x: ix,
            y: iy,
            w: item_w,
            h: item_h,
            action,
            track: None,
        });
    }
}

fn draw_channel_dropdown(p: &mut Painter<'_>, state: &ViewState<'_>) {
    let (cx, cw) = content_rect(state);
    let sp = spacing_scale(state.config.general.font_size);
    let panel_w = (176.0 * p.font_scale.max(1.0)).min((cw - 28.0).max(160.0));
    let panel_x = cx + cw - 16.0 - panel_w;
    let item_h = 34.0;
    let pad = 6.0;
    let panel_h = pad * 2.0 + item_h * 2.0;
    let panel_y = dropdown_panel_y(52.0 + 432.0 * sp, 52.0 + 464.0 * sp, panel_h, state);

    p.fill_round(panel_x, panel_y, panel_w, panel_h, 12.0, p.p.panel_bg);
    p.stroke_round(
        panel_x,
        panel_y,
        panel_w,
        panel_h,
        12.0,
        p.p.chip_border,
        1.0,
    );

    let item_w = panel_w - pad * 2.0;
    let entries = [
        ("general.update_channel.stable", UpdateChannel::Stable),
        ("general.update_channel.preview", UpdateChannel::Preview),
    ];
    for (i, (key, channel)) in entries.iter().enumerate() {
        let ix = panel_x + pad;
        let iy = panel_y + pad + i as f32 * item_h;
        let action = Action::SelectChannel(i);
        let selected = state.config.general.update_channel == *channel;
        let hovered = p.hovered(action);
        if selected {
            p.fill_round(
                ix,
                iy + 1.0,
                item_w,
                item_h - 2.0,
                8.0,
                scale_alpha(p.p.accent, 0.14),
            );
        } else if hovered {
            p.fill_round(ix, iy + 1.0, item_w, item_h - 2.0, 8.0, p.p.hover_bg);
        }
        p.text(
            t(p.lang, key),
            ix + 10.0,
            iy,
            item_w - 26.0,
            item_h,
            10.4,
            if selected {
                DWRITE_FONT_WEIGHT_SEMI_BOLD
            } else {
                DWRITE_FONT_WEIGHT_REGULAR
            },
            if selected { p.p.accent_text } else { p.p.text },
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
        );
        if selected {
            let tx = ix + item_w - 17.0;
            let ty = iy + item_h / 2.0;
            p.line(tx - 4.0, ty, tx - 1.0, ty + 3.0, p.p.accent, 1.5);
            p.line(tx - 1.0, ty + 3.0, tx + 4.5, ty - 3.5, p.p.accent, 1.5);
        }
        p.hotspots.push(Hotspot {
            x: ix,
            y: iy,
            w: item_w,
            h: item_h,
            action,
            track: None,
        });
    }
}
fn draw_source_dropdown(p: &mut Painter<'_>, state: &ViewState<'_>) {
    let (cx, cw) = content_rect(state);
    let sp = spacing_scale(state.config.general.font_size);
    let panel_w = (176.0 * p.font_scale.max(1.0)).min((cw - 28.0).max(160.0));
    let panel_x = cx + cw - 16.0 - panel_w;
    let item_h = 34.0;
    let pad = 6.0;
    let panel_h = pad * 2.0 + item_h * 2.0;
    let panel_y = dropdown_panel_y(52.0 + 480.0 * sp, 52.0 + 512.0 * sp, panel_h, state);

    p.fill_round(panel_x, panel_y, panel_w, panel_h, 12.0, p.p.panel_bg);
    p.stroke_round(
        panel_x,
        panel_y,
        panel_w,
        panel_h,
        12.0,
        p.p.chip_border,
        1.0,
    );

    let item_w = panel_w - pad * 2.0;
    let entries = [
        ("general.update_source.github", UpdateSource::GitHub),
        ("general.update_source.gitee", UpdateSource::Gitee),
    ];
    for (i, (key, source)) in entries.iter().enumerate() {
        let ix = panel_x + pad;
        let iy = panel_y + pad + i as f32 * item_h;
        let action = Action::SelectSource(i);
        let selected = state.config.general.update_source == *source;
        let hovered = p.hovered(action);
        if selected {
            p.fill_round(
                ix,
                iy + 1.0,
                item_w,
                item_h - 2.0,
                8.0,
                scale_alpha(p.p.accent, 0.14),
            );
        } else if hovered {
            p.fill_round(ix, iy + 1.0, item_w, item_h - 2.0, 8.0, p.p.hover_bg);
        }
        p.text(
            t(p.lang, key),
            ix + 10.0,
            iy,
            item_w - 26.0,
            item_h,
            10.4,
            if selected {
                DWRITE_FONT_WEIGHT_SEMI_BOLD
            } else {
                DWRITE_FONT_WEIGHT_REGULAR
            },
            if selected { p.p.accent_text } else { p.p.text },
            DWRITE_TEXT_ALIGNMENT_LEADING,
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            false,
        );
        if selected {
            let tx = ix + item_w - 17.0;
            let ty = iy + item_h / 2.0;
            p.line(tx - 4.0, ty, tx - 1.0, ty + 3.0, p.p.accent, 1.5);
            p.line(tx - 1.0, ty + 3.0, tx + 4.5, ty - 3.5, p.p.accent, 1.5);
        }
        p.hotspots.push(Hotspot {
            x: ix,
            y: iy,
            w: item_w,
            h: item_h,
            action,
            track: None,
        });
    }
}

fn draw_toast(p: &Painter<'_>, state: &ViewState<'_>) {
    let Some(toast) = state.toast else {
        return;
    };
    if toast.is_empty() {
        return;
    }
    let w = p.text_width(toast, 10.5, DWRITE_FONT_WEIGHT_MEDIUM) + 34.0;
    let h = 34.0;
    let (cx, cw) = content_rect(state);
    let x = cx + (cw - w) / 2.0;
    let y = state.view_h - 54.0;
    let (bg, fg) = if p.p.high_contrast {
        (p.p.tooltip_bg, p.p.tooltip_text)
    } else if state.ui_light {
        (rgba(18, 26, 36, 0.90), rgba(255, 255, 255, 1.0))
    } else {
        (rgba(244, 249, 255, 0.94), rgba(6, 16, 26, 1.0))
    };
    p.fill_round(x, y, w, h, h / 2.0, bg);
    p.text(
        toast,
        x,
        y,
        w,
        h,
        10.5,
        DWRITE_FONT_WEIGHT_MEDIUM,
        fg,
        DWRITE_TEXT_ALIGNMENT_CENTER,
        DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
        false,
    );
}

fn tooltip_text(action: Action, state: &ViewState<'_>) -> Option<String> {
    let lang = state.lang;
    match action {
        Action::Nav(Page::General) => Some(t(lang, "nav.general").to_string()),
        Action::Nav(Page::Osd) => Some(t(lang, "nav.osd").to_string()),
        Action::Nav(Page::About) => Some(t(lang, "nav.about").to_string()),
        Action::ToggleSidebar => Some(
            t(
                lang,
                if state.sidebar_collapsed {
                    "a11y.expand_sidebar"
                } else {
                    "a11y.collapse_sidebar"
                },
            )
            .to_string(),
        ),
        _ => None,
    }
}

/// Tooltips for the collapsed icon rail and the collapse/expand control. They
/// are painted in-window so they follow the theme and high-contrast colours.
fn draw_tooltip(p: &Painter<'_>, state: &ViewState<'_>, action: Action) {
    if action == Action::ToggleSidebar {
        // Always labelled: the collapse button has no visible text.
    } else if !matches!(action, Action::Nav(_)) || state.sidebar_progress < 0.55 {
        return;
    }
    let Some(label) = tooltip_text(action, state) else {
        return;
    };
    let Some(h) = p.hotspots.iter().rev().find(|h| h.action == action) else {
        return;
    };
    let fs = p.font_scale.clamp(1.0, 1.3);
    let font_size = 11.0 * fs;
    let tip_w = (p.text_width(&label, font_size, DWRITE_FONT_WEIGHT_MEDIUM) + 22.0).max(44.0);
    let tip_h = 28.0 * fs;
    let gap = 8.0;
    let mut x = h.x + h.w + gap;
    if x + tip_w > state.view_w - 8.0 {
        x = (h.x - tip_w - gap).max(8.0);
    }
    let min_y = TITLE_H + 6.0;
    let max_y = (state.view_h - tip_h - 8.0).max(min_y);
    let y = (h.y + (h.h - tip_h) / 2.0).clamp(min_y, max_y);
    p.fill_round(x, y, tip_w, tip_h, 7.0, p.p.tooltip_bg);
    p.stroke_round(x, y, tip_w, tip_h, 7.0, p.p.tooltip_border, 1.0);
    p.text(
        &label,
        x,
        y,
        tip_w,
        tip_h,
        font_size,
        DWRITE_FONT_WEIGHT_MEDIUM,
        p.p.tooltip_text,
        DWRITE_TEXT_ALIGNMENT_CENTER,
        DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
        false,
    );
}

fn a11y_node(
    action: Action,
    role: A11yRole,
    name: impl Into<String>,
    help: impl Into<String>,
    h: &Hotspot,
) -> A11yNode {
    A11yNode {
        action,
        role,
        name: name.into(),
        help: help.into(),
        x: h.x,
        y: h.y,
        w: h.w,
        h: h.h,
        toggle_on: None,
        range: None,
        expanded: None,
        selected: None,
        value: None,
    }
}

fn a11y_toggle(action: Action, name: &str, on: bool, h: &Hotspot) -> A11yNode {
    let mut n = a11y_node(action, A11yRole::CheckBox, name, "", h);
    n.toggle_on = Some(on);
    n
}

fn a11y_combo(action: Action, name: &str, value: &str, expanded: bool, h: &Hotspot) -> A11yNode {
    let mut n = a11y_node(action, A11yRole::ComboBox, name, value, h);
    n.expanded = Some(expanded);
    n
}

fn a11y_item(action: Action, name: &str, help: &str, selected: bool, h: &Hotspot) -> A11yNode {
    let mut n = a11y_node(action, A11yRole::ListItem, name, help, h);
    n.selected = Some(selected);
    n
}

fn a11y_radio(action: Action, name: &str, selected: bool, h: &Hotspot) -> A11yNode {
    let mut n = a11y_node(action, A11yRole::RadioButton, name, "", h);
    n.selected = Some(selected);
    n
}

fn a11y_slider(action: Action, name: &str, range: A11yRange, h: &Hotspot) -> A11yNode {
    let mut n = a11y_node(action, A11yRole::Slider, name, "", h);
    n.range = Some(range);
    n
}

fn theme_label(lang: Lang, mode: ThemeMode) -> &'static str {
    match mode {
        ThemeMode::System => t(lang, "osd.theme.system"),
        ThemeMode::Dark => t(lang, "osd.theme.dark"),
        ThemeMode::Light => t(lang, "osd.theme.light"),
    }
}

fn channel_label(lang: Lang, channel: UpdateChannel) -> &'static str {
    match channel {
        UpdateChannel::Stable => t(lang, "general.update_channel.stable"),
        UpdateChannel::Preview => t(lang, "general.update_channel.preview"),
    }
}

fn source_label(lang: Lang, source: UpdateSource) -> &'static str {
    match source {
        UpdateSource::GitHub => t(lang, "general.update_source.github"),
        UpdateSource::Gitee => t(lang, "general.update_source.gitee"),
    }
}

fn monitor_label(lang: Lang, cfg: &Config, monitors: &[MonitorDescriptor]) -> String {
    if cfg.osd.monitor.eq_ignore_ascii_case("cursor") {
        return t(lang, "osd.monitor_cursor").to_string();
    }
    match selected_monitor_index(cfg, monitors) {
        Some(i) => tf(lang, "osd.monitor_n", &[("n", &(i + 1).to_string())]),
        None => tf(lang, "osd.monitor_n", &[("n", "1")]),
    }
}

/// Builds the accessibility description (role, localized name, state and
/// pattern values) for one visible hotspot.
fn describe_action(action: Action, state: &ViewState<'_>, h: &Hotspot) -> Option<A11yNode> {
    let lang = state.lang;
    let cfg = state.config;
    let (pos_x, pos_y) = osd_effective_percent(&cfg.osd);
    let node = match action {
        Action::Nav(page) => {
            let label = match page {
                Page::General => t(lang, "nav.general"),
                Page::Osd => t(lang, "nav.osd"),
                Page::About => t(lang, "nav.about"),
            };
            let mut n = a11y_node(action, A11yRole::TabItem, label, "", h);
            n.selected = Some(state.page == page);
            n
        }
        Action::Minimize => a11y_node(action, A11yRole::Button, t(lang, "a11y.minimize"), "", h),
        Action::Maximize => {
            let key = if state.maximized {
                "a11y.restore"
            } else {
                "a11y.maximize"
            };
            a11y_node(action, A11yRole::Button, t(lang, key), "", h)
        }
        Action::Close => a11y_node(action, A11yRole::Button, t(lang, "a11y.close"), "", h),
        Action::ToggleAutoStart => a11y_toggle(
            action,
            t(lang, "general.autostart"),
            cfg.general.auto_start,
            h,
        ),
        Action::ToggleRunAsAdmin => a11y_toggle(
            action,
            t(lang, "general.run_as_admin"),
            cfg.general.run_as_admin,
            h,
        ),
        Action::ToggleHideTray => a11y_toggle(
            action,
            t(lang, "general.hide_tray"),
            cfg.general.hide_tray_icon,
            h,
        ),
        Action::ToggleAutoCheckUpdates => a11y_toggle(
            action,
            t(lang, "general.auto_check_updates"),
            cfg.general.auto_check_updates,
            h,
        ),
        Action::ToggleAutoDownloadUpdates => a11y_toggle(
            action,
            t(lang, "general.auto_download_updates"),
            cfg.general.auto_download_updates,
            h,
        ),
        Action::ToggleLanguageMenu => a11y_combo(
            action,
            t(lang, "general.language"),
            state.lang.native_name(),
            state.language_open,
            h,
        ),
        Action::SelectLanguage(i) => {
            let option = *Lang::ALL.get(i)?;
            a11y_item(action, option.native_name(), "", option == state.lang, h)
        }
        Action::Theme(mode) | Action::GeneralTheme(mode) => {
            let is_theme = matches!(action, Action::Theme(_));
            let selected = if is_theme {
                cfg.osd.theme == mode
            } else {
                cfg.general.theme == mode
            };
            a11y_radio(action, theme_label(lang, mode), selected, h)
        }
        Action::ToggleChannelMenu => a11y_combo(
            action,
            t(lang, "general.update_channel"),
            channel_label(lang, cfg.general.update_channel),
            state.channel_open,
            h,
        ),
        Action::SelectChannel(i) => {
            let channel = match i {
                0 => UpdateChannel::Stable,
                1 => UpdateChannel::Preview,
                _ => return None,
            };
            a11y_item(
                action,
                channel_label(lang, channel),
                "",
                cfg.general.update_channel == channel,
                h,
            )
        }
        Action::ToggleSourceMenu => a11y_combo(
            action,
            t(lang, "general.update_source"),
            source_label(lang, cfg.general.update_source),
            state.source_open,
            h,
        ),
        Action::SelectSource(i) => {
            let source = match i {
                0 => UpdateSource::GitHub,
                1 => UpdateSource::Gitee,
                _ => return None,
            };
            a11y_item(
                action,
                source_label(lang, source),
                "",
                cfg.general.update_source == source,
                h,
            )
        }
        Action::FocusFontSize => {
            let mut n = a11y_node(action, A11yRole::Edit, t(lang, "general.font_size"), "", h);
            n.value = Some(if state.editing_font_size {
                state.font_size_buffer.to_string()
            } else {
                cfg.general.font_size.to_string()
            });
            n
        }
        Action::ToggleSidebar => {
            let key = if state.sidebar_collapsed {
                "a11y.expand_sidebar"
            } else {
                "a11y.collapse_sidebar"
            };
            let label = t(lang, key);
            a11y_node(action, A11yRole::Button, label, label, h)
        }
        Action::ToggleKey(key) => {
            a11y_toggle(action, key_title(lang, key), key_enabled(cfg, key), h)
        }
        Action::ToggleRealGlass => {
            a11y_toggle(action, t(lang, "osd.real_glass"), cfg.osd.real_glass, h)
        }
        Action::Slider(kind) => match kind {
            SliderKind::Scale => a11y_slider(
                action,
                t(lang, "osd.scale"),
                A11yRange {
                    min: 80.0,
                    max: 150.0,
                    value: (cfg.osd.scale as f64 * 100.0).round(),
                    small_change: 5.0,
                    large_change: 10.0,
                },
                h,
            ),
            SliderKind::Opacity => a11y_slider(
                action,
                t(lang, "osd.opacity"),
                A11yRange {
                    min: 30.0,
                    max: 100.0,
                    value: (cfg.osd.opacity as f64 * 100.0).round(),
                    small_change: 1.0,
                    large_change: 10.0,
                },
                h,
            ),
            SliderKind::Blur => a11y_slider(
                action,
                t(lang, "osd.blur"),
                A11yRange {
                    min: 0.0,
                    max: 100.0,
                    value: cfg.osd.blur_percent as f64,
                    small_change: 1.0,
                    large_change: 10.0,
                },
                h,
            ),
            SliderKind::Duration => a11y_slider(
                action,
                t(lang, "osd.duration"),
                A11yRange {
                    min: 400.0,
                    max: 3000.0,
                    value: cfg.osd.duration_ms as f64,
                    small_change: 100.0,
                    large_change: 500.0,
                },
                h,
            ),
            SliderKind::PosX => a11y_slider(
                action,
                t(lang, "a11y.pos_x"),
                A11yRange {
                    min: 0.0,
                    max: 100.0,
                    value: pos_x as f64,
                    small_change: 1.0,
                    large_change: 10.0,
                },
                h,
            ),
            SliderKind::PosY => a11y_slider(
                action,
                t(lang, "a11y.pos_y"),
                A11yRange {
                    min: 0.0,
                    max: 100.0,
                    value: pos_y as f64,
                    small_change: 1.0,
                    large_change: 10.0,
                },
                h,
            ),
        },
        Action::ToggleMonitorMenu => a11y_combo(
            action,
            t(lang, "osd.monitor"),
            &monitor_label(lang, cfg, state.monitors),
            state.monitor_open,
            h,
        ),
        Action::SelectMonitor(i) => {
            let selected_idx = selected_monitor_index(cfg, state.monitors);
            if state.monitors.is_empty() {
                if i != 0 {
                    return None;
                }
                a11y_item(
                    action,
                    &tf(lang, "osd.monitor_n", &[("n", "1")]),
                    "",
                    selected_idx == Some(0),
                    h,
                )
            } else {
                let m = state.monitors.get(i)?;
                let name = tf(lang, "osd.monitor_n", &[("n", &(i + 1).to_string())]);
                let mut help = format!("{}×{}", m.width, m.height);
                if m.primary {
                    help = format!("{} · {}", t(lang, "osd.monitor_primary"), help);
                }
                a11y_item(action, &name, &help, selected_idx == Some(i), h)
            }
        }
        Action::SelectMonitorCursor => a11y_item(
            action,
            t(lang, "osd.monitor_cursor"),
            "",
            cfg.osd.monitor.eq_ignore_ascii_case("cursor"),
            h,
        ),
        Action::TogglePositionMenu => {
            let label = match active_position_preset(cfg, state.monitors) {
                Some(preset) => t(lang, preset.key()),
                None => t(lang, "osd.position.custom"),
            };
            a11y_combo(
                action,
                t(lang, "osd.position"),
                label,
                state.position_open,
                h,
            )
        }
        Action::SelectPositionPreset(i) => {
            let preset = *PositionPreset::ALL.get(i)?;
            a11y_item(
                action,
                t(lang, preset.key()),
                "",
                active_position_preset(cfg, state.monitors) == Some(preset),
                h,
            )
        }
        Action::PreviewKey(key) => {
            a11y_radio(action, key_title(lang, key), state.preview_key == key, h)
        }
        Action::DesktopPreview => a11y_node(
            action,
            A11yRole::Button,
            t(lang, "action.desktop_preview"),
            "",
            h,
        ),
        Action::OpenGithub => a11y_node(action, A11yRole::Hyperlink, "GitHub", "", h),
        Action::OpenChangelog => a11y_node(
            action,
            A11yRole::Hyperlink,
            t(lang, "about.changelog"),
            "",
            h,
        ),
        Action::OpenFeedback => a11y_node(
            action,
            A11yRole::Hyperlink,
            t(lang, "about.feedback"),
            "",
            h,
        ),
        Action::CheckUpdates => a11y_node(
            action,
            A11yRole::Button,
            t(lang, "action.check_updates"),
            "",
            h,
        ),
        Action::DownloadUpdate => a11y_node(
            action,
            A11yRole::Button,
            t(lang, "action.download_update"),
            "",
            h,
        ),
        Action::CancelDownload => a11y_node(
            action,
            A11yRole::Button,
            t(lang, "action.cancel_download"),
            "",
            h,
        ),
        Action::RetryUpdate => a11y_node(action, A11yRole::Button, t(lang, "action.retry"), "", h),
        Action::InstallUpdate => {
            let key = match state.update_status {
                UpdateStatus::ReadyPortable { .. } => "action.restart_update",
                _ => "action.restart_install",
            };
            a11y_node(action, A11yRole::Button, t(lang, key), "", h)
        }
    };
    Some(node)
}

pub fn paint_settings(
    ctx: &ID2D1DeviceContext,
    dwrite: &IDWriteFactory,
    state: &ViewState<'_>,
    preview_glass: Option<&PreviewGlass>,
) -> PaintOutput {
    let mut p = Painter {
        ctx,
        dwrite,
        p: palette_for(state),
        hover: state.hover,
        active: state.active,
        hotspots: Vec::new(),
        lang: state.lang,
        toggles: state.toggles,
        font_scale: state
            .config
            .general
            .font_size
            .clamp(FONT_SIZE_MIN, FONT_SIZE_MAX) as f32
            / BODY_FONT_BASE_DP,
        preview_glass,
    };
    if state.high_contrast.is_some() {
        // High contrast: an opaque system-colour backdrop replaces the DWM
        // glass so content never relies on translucency for legibility.
        p.fill_rect(0.0, 0.0, state.view_w, state.view_h, p.p.window_bg);
    }
    draw_titlebar(&mut p, state);
    draw_sidebar(&mut p, state);
    let page_start = p.hotspots.len();
    let scroll = state.scroll_y.max(0.0);
    let mut base = Matrix3x2::identity();
    unsafe {
        p.ctx.GetTransform(&mut base);
        let scrolled = Matrix3x2 {
            m32: base.m32 - scroll * base.m22,
            ..base
        };
        p.ctx.SetTransform(&scrolled);
        let clip = D2D_RECT_F {
            left: sidebar_width(state.sidebar_progress),
            top: TITLE_H + scroll,
            right: state.view_w,
            bottom: state.view_h + scroll,
        };
        p.ctx
            .PushAxisAlignedClip(&clip, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
    }
    match state.page {
        Page::General => draw_general_page(&mut p, state),
        Page::Osd => draw_osd_page(&mut p, state),
        Page::About => draw_about_page(&mut p, state),
    }
    let page_end = p.hotspots.len();
    if state.channel_open && state.page == Page::General {
        draw_channel_dropdown(&mut p, state);
    }
    if state.source_open && state.page == Page::General {
        draw_source_dropdown(&mut p, state);
    }
    if state.language_open && state.page == Page::General {
        draw_language_dropdown(&mut p, state);
    }
    if state.monitor_open && state.page == Page::Osd {
        draw_monitor_dropdown(&mut p, state);
    }
    if state.position_open && state.page == Page::Osd {
        draw_position_dropdown(&mut p, state);
    }
    unsafe {
        p.ctx.PopAxisAlignedClip();
        p.ctx.SetTransform(&base);
    }
    // Record the keyboard focus order before hotspots are clipped to the
    // viewport; caption buttons are mouse-only and never take focus.
    let mut focus_order: Vec<FocusTarget> = Vec::new();
    for (idx, h) in p.hotspots.iter().enumerate() {
        if matches!(
            h.action,
            Action::Minimize | Action::Maximize | Action::Close
        ) {
            continue;
        }
        if h.w <= 1.0 || h.h <= 1.0 {
            continue;
        }
        if focus_order.iter().any(|f| f.action == h.action) {
            continue;
        }
        let scrollable = (page_start..page_end).contains(&idx);
        let y = if scrollable { h.y + scroll } else { h.y };
        focus_order.push(FocusTarget {
            action: h.action,
            y,
            h: h.h,
            scrollable,
        });
    }
    // Convert page hotspots from content coordinates to window coordinates,
    // clipping them to the visible content viewport.
    for h in &mut p.hotspots[page_start..] {
        h.y -= scroll;
    }
    let mut i = page_start;
    while i < p.hotspots.len() {
        let h = &mut p.hotspots[i];
        if h.y < TITLE_H {
            let d = TITLE_H - h.y;
            h.y = TITLE_H;
            h.h -= d;
        }
        if h.y + h.h > state.view_h {
            h.h = state.view_h - h.y;
        }
        if h.h <= 1.0 || h.w <= 1.0 {
            p.hotspots.remove(i);
        } else {
            i += 1;
        }
    }
    let mut a11y: Vec<A11yNode> = Vec::new();
    for h in &p.hotspots {
        if h.w <= 1.0 || h.h <= 1.0 {
            continue;
        }
        if a11y.iter().any(|n| n.action == h.action) {
            continue;
        }
        if let Some(node) = describe_action(h.action, state, h) {
            a11y.push(node);
        }
    }
    // Keyboard focus ring: an accent outline offset around the focused hotspot.
    if let Some(focus) = state.focus {
        if let Some(h) = p.hotspots.iter().rev().find(|h| h.action == focus) {
            if h.w > 2.0 && h.h > 2.0 {
                p.stroke_round(
                    h.x - 2.5,
                    h.y - 2.5,
                    h.w + 5.0,
                    h.h + 5.0,
                    9.0,
                    p.p.accent,
                    2.4,
                );
            }
        }
    }
    // Slim vertical scrollbar when the content exceeds the viewport.
    let content_bottom = page_content_bottom(state.page, state.config.general.font_size);
    if let Some(m) = scroll_bar_metrics(state.view_w, state.view_h, content_bottom, scroll) {
        p.fill_round(m.track_x, m.track_y, 3.0, m.track_h, 1.5, p.p.track);
        p.fill_round(m.track_x, m.thumb_y, 3.0, m.thumb_h, 1.5, p.p.text2);
    }
    draw_toast(&p, state);
    if let Some(tip) = state.tooltip {
        draw_tooltip(&p, state, tip);
    }
    PaintOutput {
        hotspots: p.hotspots,
        focus_order,
        a11y,
    }
}
