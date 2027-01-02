mod uia;
mod view;

use std::ffi::c_void;
use std::mem::{size_of, ManuallyDrop};
use std::sync::Arc;
use std::time::Instant;

use parking_lot::Mutex;

use windows::core::{w, Interface, BOOL, PCWSTR};
use windows::Foundation::Numerics::Matrix3x2;
use windows::Win32::Foundation::{GetLastError, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT, D2D_RECT_F,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateDevice, ID2D1Device, ID2D1DeviceContext, ID2D1Image, D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
    D2D1_BITMAP_OPTIONS_TARGET, D2D1_BITMAP_PROPERTIES1, D2D1_DEVICE_CONTEXT_OPTIONS_NONE,
    D2D1_PRIMITIVE_BLEND_COPY, D2D1_PRIMITIVE_BLEND_SOURCE_OVER,
    D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE,
};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP, D3D_FEATURE_LEVEL_10_0, D3D_FEATURE_LEVEL_11_0,
    D3D_FEATURE_LEVEL_9_3,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Resource, ID3D11ShaderResourceView,
    ID3D11Texture2D, D3D11_BIND_SHADER_RESOURCE, D3D11_CPU_ACCESS_READ,
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_READ, D3D11_SDK_VERSION,
    D3D11_SUBRESOURCE_DATA, D3D11_TEXTURE2D_DESC, D3D11_USAGE_IMMUTABLE, D3D11_USAGE_STAGING,
};
use windows::Win32::Graphics::DirectComposition::{
    DCompositionCreateDevice, IDCompositionDevice, IDCompositionSurface, IDCompositionTarget,
    IDCompositionVisual,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, DWRITE_FACTORY_TYPE_SHARED,
};
use windows::Win32::Graphics::Dwm::{
    DwmExtendFrameIntoClientArea, DwmSetWindowAttribute, DWMSBT_MAINWINDOW,
    DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE,
    DWMWCP_ROUND,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{IDXGIAdapter, IDXGIDevice, IDXGISurface};
use windows::Win32::Graphics::Gdi::{ClientToScreen, ScreenToClient, ValidateRect};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, GetSysColor, MonitorFromWindow, COLOR_BTNFACE, COLOR_BTNTEXT, COLOR_HIGHLIGHT,
    COLOR_HIGHLIGHTTEXT, COLOR_HOTLIGHT, COLOR_INFOBK, COLOR_INFOTEXT, COLOR_WINDOW,
    COLOR_WINDOWFRAME, COLOR_WINDOWTEXT, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows::Win32::UI::Accessibility::{
    IRawElementProviderSimple, UiaReturnRawElementProvider, UiaRootObjectId, HCF_HIGHCONTRASTON,
    HIGHCONTRASTW, HIGHCONTRASTW_FLAGS,
};
use windows::Win32::UI::Controls::{MARGINS, WM_MOUSELEAVE};
use windows::Win32::UI::HiDpi::{GetDpiForSystem, GetDpiForWindow, GetSystemMetricsForDpi};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, SetFocus, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
};
use windows::Win32::UI::WindowsAndMessaging::GWLP_USERDATA;
use windows::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, CreateWindowExW, DefWindowProcW, DestroyWindow, GetWindowLongPtrW, IsIconic,
    IsZoomed, KillTimer, LoadCursorW, LoadIconW, LoadImageW, RegisterClassExW, SetCursor,
    SetForegroundWindow, SetTimer, SetWindowLongPtrW, SetWindowPos, ShowWindow,
    SystemParametersInfoW, CS_DBLCLKS, CS_HREDRAW, CS_VREDRAW, HCURSOR, HICON, HTBOTTOM,
    HTBOTTOMLEFT, HTBOTTOMRIGHT, HTCAPTION, HTCLIENT, HTLEFT, HTMAXBUTTON, HTRIGHT, HTTOP,
    HTTOPLEFT, HTTOPRIGHT, IDC_ARROW, IDC_HAND, IMAGE_ICON, LR_DEFAULTCOLOR, MINMAXINFO,
    OBJID_CLIENT, SC_MAXIMIZE, SC_RESTORE, SM_CXICON, SM_CXSMICON, SM_CYICON, SM_CYSMICON,
    SPI_GETHIGHCONTRAST, SWP_NOACTIVATE, SWP_NOZORDER, SW_HIDE, SW_MINIMIZE, SW_RESTORE,
    SW_SHOWNORMAL, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, WM_CAPTURECHANGED, WM_CHAR, WM_CLOSE,
    WM_DESTROY, WM_DPICHANGED, WM_ERASEBKGND, WM_GETMINMAXINFO, WM_GETOBJECT, WM_KEYDOWN,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCCALCSIZE, WM_NCHITTEST,
    WM_NCLBUTTONDBLCLK, WM_NCLBUTTONDOWN, WM_NCLBUTTONUP, WM_NCMOUSELEAVE, WM_NCMOUSEMOVE,
    WM_PAINT, WM_SETCURSOR, WM_SETTINGCHANGE, WM_SIZE, WM_SYSCOMMAND, WM_TIMER, WNDCLASSEXW,
    WS_EX_APPWINDOW, WS_EX_NOREDIRECTIONBITMAP, WS_MAXIMIZEBOX, WS_MINIMIZEBOX, WS_OVERLAPPED,
    WS_THICKFRAME,
};

use crate::app::App;
use crate::config::{
    osd_effective_percent, Config, ConfigStore, PositionPreset, ThemeMode, UpdateChannel,
    UpdateSource, FONT_SIZE_MAX, FONT_SIZE_MIN,
};
use crate::i18n::{t, Lang};
use crate::input::LockKey;
use crate::osd::refract::{capture_padding_px, RefractionPipeline};
use crate::platform::{
    is_process_elevated, list_monitors, log_error, log_warn, module_instance, open_url,
    system_theme_is_light, trim_working_set, MonitorDescriptor,
};
use crate::update::UpdateStatus;
use view::{
    colorref_to_d2d, scroll_bar_metrics, title_buttons, A11yNode, Action, FocusTarget,
    HighContrastColors, Hotspot, Page, PaintOutput, PreviewGlass, SliderKind, ToggleAnim,
    ViewState, TITLE_H, TOGGLE_COUNT, WINDOW_H, WINDOW_W,
};

const CLASS_NAME: PCWSTR = w!("KeyLume.Settings");
const TOAST_TIMER_ID: usize = 1;
const TOGGLE_TIMER_ID: usize = 2;
const UPDATE_TIMER_ID: usize = 3;
const SIDEBAR_TIMER_ID: usize = 4;
const TOOLTIP_TIMER_ID: usize = 5;
const SIDEBAR_ANIM_MS: f32 = 200.0;
const TOOLTIP_DELAY_MS: u128 = 550;
const VK_ESCAPE: usize = 0x1B;
const VK_RETURN: usize = 0x0D;
const VK_TAB: usize = 0x09;
const VK_SHIFT_STATE: i32 = 0x10;
const VK_SPACE: usize = 0x20;
const VK_PRIOR: usize = 0x21;
const VK_NEXT: usize = 0x22;
const VK_END: usize = 0x23;
const VK_HOME: usize = 0x24;
const VK_LEFT: usize = 0x25;
const VK_UP: usize = 0x26;
const VK_RIGHT: usize = 0x27;
const VK_DOWN: usize = 0x28;

fn create_d3d() -> Result<(ID3D11Device, ID3D11DeviceContext), String> {
    let levels = [
        D3D_FEATURE_LEVEL_11_0,
        D3D_FEATURE_LEVEL_10_0,
        D3D_FEATURE_LEVEL_9_3,
    ];
    let mut last_error = String::new();
    for driver in [D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP] {
        unsafe {
            let mut device: Option<ID3D11Device> = None;
            let mut context: Option<ID3D11DeviceContext> = None;
            let result = D3D11CreateDevice(
                None::<&IDXGIAdapter>,
                driver,
                windows::Win32::Foundation::HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                Some(&levels),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            );
            match result {
                Ok(()) => {
                    if let (Some(device), Some(context)) = (device, context) {
                        return Ok((device, context));
                    }
                }
                Err(e) => last_error = e.to_string(),
            }
        }
    }
    Err(format!("设置窗口 D3D11 初始化失败: {last_error}"))
}

#[derive(Clone, PartialEq)]
struct PreviewKey {
    light: bool,
    key: LockKey,
    on: bool,
    blur_percent: u32,
    lang: Lang,
    width_px: u32,
    height_px: u32,
    px_scale_bits: u32,
    ui_scale_bits: u32,
    stage_w_px: u32,
    stage_h_px: u32,
}

/// Logical edge of one cell in the preview backdrop grid. The mini OSD card
/// spans about six cells, so straight rulings visibly bend through the lens
/// rim while the frost blur melts them together.
pub(super) const PREVIEW_GRID_CELL_DP: f32 = 16.0;
/// Logical width of the ruling drawn on the cell boundaries.
pub(super) const PREVIEW_GRID_LINE_DP: f32 = 1.0;

// Two-tone checkerboard: even cells stay neutral, odd cells cycle through six
// vivid hues. Straight high-contrast edges plus colour boundaries reveal the
// lens refraction, chromatic dispersion, blur and rim highlights at once.
const GRID_LIGHT_BASE: [u8; 3] = [244, 248, 255];
const GRID_LIGHT_TILES: [[u8; 3]; 6] = [
    [255, 138, 101],
    [255, 202, 92],
    [79, 209, 181],
    [90, 184, 255],
    [167, 139, 250],
    [255, 143, 191],
];
const GRID_LIGHT_LINE: ([u8; 3], f32) = ([24, 52, 92], 0.28);
const GRID_DARK_BASE: [u8; 3] = [10, 18, 30];
const GRID_DARK_TILES: [[u8; 3]; 6] = [
    [150, 62, 50],
    [138, 96, 36],
    [20, 104, 92],
    [36, 92, 150],
    [82, 66, 160],
    [138, 60, 104],
];
const GRID_DARK_LINE: ([u8; 3], f32) = ([196, 226, 255], 0.24);

fn rgb_unit(rgb: [u8; 3]) -> [f32; 3] {
    [
        rgb[0] as f32 / 255.0,
        rgb[1] as f32 / 255.0,
        rgb[2] as f32 / 255.0,
    ]
}

/// Straight-alpha sRGB colour of one preview grid cell. Shared by the D2D
/// stage painter and the CPU backdrop sampler so the refraction texture bends
/// exactly the grid visible behind the card.
pub(super) fn preview_grid_tile_color(light: bool, col: i32, row: i32) -> [f32; 4] {
    let (base, tiles) = if light {
        (GRID_LIGHT_BASE, &GRID_LIGHT_TILES)
    } else {
        (GRID_DARK_BASE, &GRID_DARK_TILES)
    };
    let rgb = if (col + row).rem_euclid(2) == 0 {
        base
    } else {
        tiles[(col + row * 2).rem_euclid(tiles.len() as i32) as usize]
    };
    let [r, g, b] = rgb_unit(rgb);
    [r, g, b, 1.0]
}

pub(super) fn preview_grid_line_color(light: bool) -> [f32; 4] {
    let (rgb, alpha) = if light {
        GRID_LIGHT_LINE
    } else {
        GRID_DARK_LINE
    };
    let [r, g, b] = rgb_unit(rgb);
    [r, g, b, alpha]
}

/// CPU mirror of the D2D preview grid for the refraction source texture.
/// `local_x`/`local_y` are physical pixels from the stage's top-left corner,
/// `cell_px` the physical cell edge and `line_px` the ruling width.
fn preview_grid_sample(
    light: bool,
    local_x: f32,
    local_y: f32,
    cell_px: f32,
    line_px: f32,
) -> [f32; 4] {
    let cell = cell_px.max(1.0);
    let col = (local_x / cell).floor() as i32;
    let row = (local_y / cell).floor() as i32;
    let tile = preview_grid_tile_color(light, col, row);
    let half = line_px.max(0.0) * 0.5;
    if half <= 0.0 {
        return tile;
    }
    // Pixel-footprint coverage of the sample against one ruling.
    let cover = |offset: f32| -> f32 {
        let dist = offset.min(cell - offset).max(0.0);
        (half + 0.5 - dist).clamp(0.0, (2.0 * half).min(1.0))
    };
    let line = preview_grid_line_color(light);
    let a = line[3] * cover(local_x - col as f32 * cell);
    let b = line[3] * cover(local_y - row as f32 * cell);
    let alpha = 1.0 - (1.0 - a) * (1.0 - b);
    if alpha <= 0.0 {
        return tile;
    }
    [
        tile[0] + (line[0] - tile[0]) * alpha,
        tile[1] + (line[1] - tile[1]) * alpha,
        tile[2] + (line[2] - tile[2]) * alpha,
        1.0,
    ]
}

#[allow(clippy::too_many_arguments)]
fn stage_sample_pixels(
    light: bool,
    stage_w: f32,
    stage_h: f32,
    card_w: u32,
    card_h: u32,
    pad: u32,
    cell_px: f32,
    line_px: f32,
) -> (u32, u32, Vec<u8>) {
    let width = card_w + pad * 2;
    let height = card_h + pad * 2;
    let origin_x = stage_w * 0.5 - card_w as f32 * 0.5 - pad as f32;
    let origin_y = stage_h * 0.5 - card_h as f32 * 0.5 - pad as f32;
    let mut pixels = vec![0u8; (width * height * 4) as usize];
    for y in 0..height {
        for x in 0..width {
            let local_x = origin_x + x as f32 + 0.5;
            let local_y = origin_y + y as f32 + 0.5;
            let color = preview_grid_sample(light, local_x, local_y, cell_px, line_px);
            let idx = ((y * width + x) * 4) as usize;
            pixels[idx] = (color[2].clamp(0.0, 1.0) * 255.0).round() as u8;
            pixels[idx + 1] = (color[1].clamp(0.0, 1.0) * 255.0).round() as u8;
            pixels[idx + 2] = (color[0].clamp(0.0, 1.0) * 255.0).round() as u8;
            pixels[idx + 3] = 255;
        }
    }
    (width, height, pixels)
}
struct SettingsGfx {
    _d3d_device: ID3D11Device,
    _d3d_context: ID3D11DeviceContext,
    dcomp: IDCompositionDevice,
    _target: IDCompositionTarget,
    root: IDCompositionVisual,
    _d2d_device: ID2D1Device,
    d2d_context: ID2D1DeviceContext,
    dwrite: IDWriteFactory,
    surface: Option<IDCompositionSurface>,
    surface_w: u32,
    surface_h: u32,
    preview_pipeline: Option<RefractionPipeline>,
    preview_glass: Option<PreviewGlass>,
    preview_key: Option<PreviewKey>,
}

impl SettingsGfx {
    fn new(hwnd: HWND) -> Result<Self, String> {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        let (d3d_device, d3d_context) = create_d3d()?;
        unsafe {
            let dxgi_device: IDXGIDevice = d3d_device
                .cast()
                .map_err(|e| format!("获取 IDXGIDevice 失败: {e}"))?;
            let dcomp: IDCompositionDevice = DCompositionCreateDevice(&dxgi_device)
                .map_err(|e| format!("DCompositionCreateDevice 失败: {e}"))?;
            let target = dcomp
                .CreateTargetForHwnd(hwnd, true)
                .map_err(|e| format!("DComp 创建 Target 失败: {e}"))?;
            let root = dcomp
                .CreateVisual()
                .map_err(|e| format!("DComp 创建 Visual 失败: {e}"))?;
            target
                .SetRoot(&root)
                .map_err(|e| format!("DComp SetRoot 失败: {e}"))?;
            dcomp
                .Commit()
                .map_err(|e| format!("DComp Commit 失败: {e}"))?;

            let d2d_device = D2D1CreateDevice(&dxgi_device, None)
                .map_err(|e| format!("D2D1CreateDevice 失败: {e}"))?;
            let d2d_context = d2d_device
                .CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)
                .map_err(|e| format!("创建 D2D DeviceContext 失败: {e}"))?;
            d2d_context.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let dwrite: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)
                .map_err(|e| format!("创建 DirectWrite 工厂失败: {e}"))?;
            Ok(Self {
                _d3d_device: d3d_device,
                _d3d_context: d3d_context,
                dcomp,
                _target: target,
                root,
                _d2d_device: d2d_device,
                d2d_context,
                dwrite,
                surface: None,
                surface_w: 0,
                surface_h: 0,
                preview_pipeline: None,
                preview_glass: None,
                preview_key: None,
            })
        }
    }

    fn ensure_surface(&mut self, w: u32, h: u32) -> Result<(), String> {
        if self.surface.is_some() && self.surface_w >= w && self.surface_h >= h {
            return Ok(());
        }
        // Allocate with headroom and only grow: size changes during border
        // dragging can then repaint immediately without churning DComp surfaces.
        let alloc_w = w.max(self.surface_w.saturating_mul(2)).max(1024);
        let alloc_h = h.max(self.surface_h.saturating_mul(2)).max(768);
        unsafe {
            let surface = self
                .dcomp
                .CreateSurface(
                    alloc_w,
                    alloc_h,
                    DXGI_FORMAT_B8G8R8A8_UNORM,
                    DXGI_ALPHA_MODE_PREMULTIPLIED,
                )
                .map_err(|e| format!("创建设置窗口表面失败: {e}"))?;
            self.root
                .SetContent(&surface)
                .map_err(|e| format!("设置窗口 SetContent 失败: {e}"))?;
            self.surface = Some(surface);
            self.surface_w = alloc_w;
            self.surface_h = alloc_h;
        }
        Ok(())
    }

    fn refresh_preview_glass(&mut self, state: &ViewState<'_>, ui_scale: f32) {
        if state.page != Page::Osd || !state.config.osd.real_glass {
            return;
        }
        if crate::osd::renderer::refraction_system_block_reason().is_some() {
            return;
        }
        let preview_light = match state.config.osd.theme {
            ThemeMode::System => state.system_light,
            ThemeMode::Dark => false,
            ThemeMode::Light => true,
        };
        let (stage_w, stage_h, card_scale) = view::preview_stage_metrics(
            state.view_w,
            state.sidebar_progress,
            state.config.general.font_size,
            state.config.osd.scale,
        );
        let width_px = (180.0 * card_scale * ui_scale).round().max(1.0) as u32;
        let height_px = (140.0 * card_scale * ui_scale).round().max(1.0) as u32;
        let key = PreviewKey {
            light: preview_light,
            key: state.preview_key,
            on: state.preview_on,
            blur_percent: state.config.osd.blur_percent.clamp(0, 100),
            lang: state.lang,
            width_px,
            height_px,
            px_scale_bits: (card_scale * ui_scale).max(0.01).to_bits(),
            ui_scale_bits: ui_scale.max(0.01).to_bits(),
            stage_w_px: (stage_w * ui_scale).round().max(1.0) as u32,
            stage_h_px: (stage_h * ui_scale).round().max(1.0) as u32,
        };
        if self.preview_key.as_ref() == Some(&key) {
            return;
        }
        self.preview_key = Some(key.clone());
        match self.render_preview_glass(&key) {
            Ok(glass) => self.preview_glass = Some(glass),
            Err(e) => {
                self.preview_glass = None;
                log_warn(&format!("设置页液态玻璃预览生成失败: {e}"));
            }
        }
    }

    fn render_preview_glass(&mut self, key: &PreviewKey) -> Result<PreviewGlass, String> {
        let px_scale = f32::from_bits(key.px_scale_bits);
        let ui_scale = f32::from_bits(key.ui_scale_bits);
        let pad = capture_padding_px(px_scale).max(1) as u32;
        let (sample_w, sample_h, backdrop) = stage_sample_pixels(
            key.light,
            key.stage_w_px as f32,
            key.stage_h_px as f32,
            key.width_px,
            key.height_px,
            pad,
            (PREVIEW_GRID_CELL_DP * ui_scale).max(1.0),
            (PREVIEW_GRID_LINE_DP * ui_scale).max(0.0),
        );
        if self.preview_pipeline.is_none() {
            self.preview_pipeline = Some(RefractionPipeline::new(&self._d3d_device)?);
        }
        let pipeline = self
            .preview_pipeline
            .as_ref()
            .ok_or_else(|| "预览折射管线不可用".to_string())?;
        unsafe {
            let source_desc = D3D11_TEXTURE2D_DESC {
                Width: sample_w,
                Height: sample_h,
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
            let source_data = D3D11_SUBRESOURCE_DATA {
                pSysMem: backdrop.as_ptr() as *const c_void,
                SysMemPitch: sample_w * 4,
                SysMemSlicePitch: sample_w * sample_h * 4,
            };
            let mut source_tex: Option<ID3D11Texture2D> = None;
            self._d3d_device
                .CreateTexture2D(&source_desc, Some(&source_data), Some(&mut source_tex))
                .map_err(|e| format!("创建预览背景纹理失败: {e}"))?;
            let source_tex =
                source_tex.ok_or_else(|| "创建预览背景纹理失败: 空结果".to_string())?;
            let mut source_srv: Option<ID3D11ShaderResourceView> = None;
            self._d3d_device
                .CreateShaderResourceView(&source_tex, None, Some(&mut source_srv))
                .map_err(|e| format!("创建预览背景视图失败: {e}"))?;
            let source_srv =
                source_srv.ok_or_else(|| "创建预览背景视图失败: 空结果".to_string())?;
            let rendered = pipeline.render_offscreen_ex(
                &self._d3d_device,
                &self._d3d_context,
                &source_srv,
                key.width_px,
                key.height_px,
                px_scale,
                key.blur_percent,
                (sample_w, sample_h),
                (pad as f32, pad as f32),
                (1.0, 1.0),
                key.light,
                key.on,
                false,
                [0.0, 0.0, 0.0, 0.0],
            )?;
            let staging_desc = D3D11_TEXTURE2D_DESC {
                Width: key.width_px,
                Height: key.height_px,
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
            self._d3d_device
                .CreateTexture2D(&staging_desc, None, Some(&mut staging))
                .map_err(|e| format!("创建预览回读纹理失败: {e}"))?;
            let staging = staging.ok_or_else(|| "创建预览回读纹理失败: 空结果".to_string())?;
            let staging_res: ID3D11Resource = staging
                .cast()
                .map_err(|e| format!("转换预览回读纹理失败: {e}"))?;
            let rendered_res: ID3D11Resource = rendered
                .cast()
                .map_err(|e| format!("转换预览结果纹理失败: {e}"))?;
            self._d3d_context.CopyResource(&staging_res, &rendered_res);
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            self._d3d_context
                .Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                .map_err(|e| format!("映射预览回读纹理失败: {e}"))?;
            if mapped.pData.is_null() {
                self._d3d_context.Unmap(&staging, 0);
                return Err("预览回读映射为空".to_string());
            }
            let row_bytes = (key.width_px * 4) as usize;
            let mut pixels = vec![0u8; row_bytes * key.height_px as usize];
            for y in 0..key.height_px as usize {
                let src = (mapped.pData as *const u8).add(y * mapped.RowPitch as usize);
                let dst = pixels.as_mut_ptr().add(y * row_bytes);
                std::ptr::copy_nonoverlapping(src, dst, row_bytes);
            }
            self._d3d_context.Unmap(&staging, 0);
            Ok(PreviewGlass {
                width: key.width_px,
                height: key.height_px,
                pixels,
            })
        }
    }

    fn paint(
        &mut self,
        state: &ViewState<'_>,
        scale: f32,
        wpx: u32,
        hpx: u32,
    ) -> Result<PaintOutput, String> {
        self.refresh_preview_glass(state, scale);
        self.ensure_surface(wpx, hpx)?;
        let surface = self
            .surface
            .as_ref()
            .ok_or_else(|| "设置窗口表面不可用".to_string())?;
        unsafe {
            let mut offset = POINT::default();
            let dxgi_surface: IDXGISurface = surface
                .BeginDraw(None, &mut offset)
                .map_err(|e| format!("设置窗口 BeginDraw 失败: {e}"))?;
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
            let bitmap = self
                .d2d_context
                .CreateBitmapFromDxgiSurface(&dxgi_surface, Some(&bitmap_props))
                .map_err(|e| format!("设置窗口创建 D2D 位图失败: {e}"))?;
            let image: ID2D1Image = bitmap.cast().map_err(|e| format!("位图转换失败: {e}"))?;

            self.d2d_context.SetTarget(&image);
            self.d2d_context.SetDpi(96.0, 96.0);
            self.d2d_context.BeginDraw();
            let transform = Matrix3x2 {
                m11: scale,
                m12: 0.0,
                m21: 0.0,
                m22: scale,
                m31: offset.x as f32,
                m32: offset.y as f32,
            };
            self.d2d_context.SetTransform(&transform);

            // Erase only our atlas region.
            let full = D2D_RECT_F {
                left: 0.0,
                top: 0.0,
                right: state.view_w,
                bottom: state.view_h,
            };
            self.d2d_context
                .SetPrimitiveBlend(D2D1_PRIMITIVE_BLEND_COPY);
            if let Ok(clear) = self
                .d2d_context
                .CreateSolidColorBrush(&D2D1_COLOR_F::default(), None)
            {
                self.d2d_context.FillRectangle(&full, &clear);
            }
            self.d2d_context
                .SetPrimitiveBlend(D2D1_PRIMITIVE_BLEND_SOURCE_OVER);

            let output = view::paint_settings(
                &self.d2d_context,
                &self.dwrite,
                state,
                self.preview_glass.as_ref(),
            );

            let end_result = self.d2d_context.EndDraw(None, None);
            let surface_end = surface.EndDraw();
            self.d2d_context.SetTarget(None::<&ID2D1Image>);
            let identity = Matrix3x2::identity();
            self.d2d_context.SetTransform(&identity);
            end_result.map_err(|e| format!("设置窗口 EndDraw 失败: {e}"))?;
            surface_end.map_err(|e| format!("设置窗口 Surface EndDraw 失败: {e}"))?;
            self.dcomp
                .Commit()
                .map_err(|e| format!("DComp Commit 失败: {e}"))?;
            Ok(output)
        }
    }
}

/// Reads the active high-contrast theme and its system colours. Returns `None`
/// for normal themes so the regular palette stays in charge.
fn high_contrast_colors() -> Option<HighContrastColors> {
    unsafe {
        let mut hc = HIGHCONTRASTW {
            cbSize: size_of::<HIGHCONTRASTW>() as u32,
            dwFlags: HIGHCONTRASTW_FLAGS(0),
            lpszDefaultScheme: windows::core::PWSTR::null(),
        };
        if SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            size_of::<HIGHCONTRASTW>() as u32,
            Some(&mut hc as *mut HIGHCONTRASTW as *mut c_void),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
        .is_err()
        {
            return None;
        }
        if (hc.dwFlags.0 & HCF_HIGHCONTRASTON.0) == 0 {
            return None;
        }
        let color = |index| colorref_to_d2d(GetSysColor(index));
        Some(HighContrastColors {
            window: color(COLOR_WINDOW),
            window_text: color(COLOR_WINDOWTEXT),
            highlight: color(COLOR_HIGHLIGHT),
            highlight_text: color(COLOR_HIGHLIGHTTEXT),
            button_face: color(COLOR_BTNFACE),
            button_text: color(COLOR_BTNTEXT),
            hotlight: color(COLOR_HOTLIGHT),
            window_frame: color(COLOR_WINDOWFRAME),
            info_bg: color(COLOR_INFOBK),
            info_text: color(COLOR_INFOTEXT),
        })
    }
}

fn ui_theme_light(cfg: &Config, system_light: bool) -> bool {
    match cfg.general.theme {
        ThemeMode::System => system_light,
        ThemeMode::Dark => false,
        ThemeMode::Light => true,
    }
}

fn configure_dwm(hwnd: HWND, light: bool) {
    unsafe {
        let dark = BOOL::from(!light);
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &dark as *const BOOL as *const c_void,
            size_of::<BOOL>() as u32,
        );
        let backdrop = DWMSBT_MAINWINDOW;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_SYSTEMBACKDROP_TYPE,
            &backdrop as *const _ as *const c_void,
            size_of::<i32>() as u32,
        );
        let corner = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &corner as *const _ as *const c_void,
            size_of::<i32>() as u32,
        );
        let margins = MARGINS {
            cxLeftWidth: -1,
            cxRightWidth: -1,
            cyTopHeight: -1,
            cyBottomHeight: -1,
        };
        let _ = DwmExtendFrameIntoClientArea(hwnd, &margins);
    }
}

struct SettingsState {
    hwnd: HWND,
    store: Arc<ConfigStore>,
    app_ptr: *mut App,
    gfx: Option<SettingsGfx>,
    dpi: u32,
    page: Page,
    hover: Option<Action>,
    active_slider: Option<SliderKind>,
    preview_key: LockKey,
    preview_on: bool,
    toast: Option<String>,
    hotspots: Vec<Hotspot>,
    tracking_mouse: bool,
    cursor_hand: HCURSOR,
    cursor_arrow: HCURSOR,
    light: bool,
    monitors: Vec<MonitorDescriptor>,
    language_open: bool,
    monitor_open: bool,
    position_open: bool,
    channel_open: bool,
    source_open: bool,
    log_level_open: bool,
    editing_font_size: bool,
    font_size_buffer: String,
    font_size_select_all: bool,
    toggles: [ToggleAnim; TOGGLE_COUNT],
    toggle_timer_active: bool,
    update_phase: u32,
    update_status: UpdateStatus,
    update_shared: Arc<Mutex<UpdateStatus>>,
    update_timer_active: bool,
    view_w: f32,
    view_h: f32,
    maximized: bool,
    sidebar_collapsed: bool,
    sidebar_progress: f32,
    sidebar_anim_from: f32,
    sidebar_anim_to: f32,
    sidebar_anim_start: Option<Instant>,
    scroll_y: f32,
    scroll_drag: Option<f32>,
    focus: Option<Action>,
    focus_visible: bool,
    focus_order: Vec<FocusTarget>,
    high_contrast: Option<HighContrastColors>,
    tooltip_hover: Option<Action>,
    tooltip_start: Option<Instant>,
    tooltip_visible: bool,
    tooltip_timer_active: bool,
    uia: Arc<uia::UiaShared>,
    uia_root: Option<IRawElementProviderSimple>,
    uia_connected: bool,
    uia_last_focus: Option<i32>,
    uia_last_actions: Vec<Action>,
    uia_ready: bool,
}

impl SettingsState {
    fn px_scale(&self) -> f32 {
        self.dpi as f32 / 96.0
    }

    fn current_lang(&self) -> Lang {
        Lang::from_code(&self.store.snapshot().general.language)
    }

    fn paint(&mut self) {
        let tooltip = self.active_tooltip();
        let Some(gfx) = self.gfx.as_mut() else {
            return;
        };
        let cfg = self.store.snapshot();
        let live_status = self.update_shared.lock().clone();
        if live_status != self.update_status {
            self.update_status = live_status;
        }
        let system_light = system_theme_is_light();
        let light = ui_theme_light(&cfg, system_light);
        if light != self.light {
            configure_dwm(self.hwnd, light);
            self.light = light;
        }
        let high_contrast = high_contrast_colors();
        self.high_contrast = high_contrast;
        let content_bottom = view::page_content_bottom(self.page, cfg.general.font_size);
        let max_scroll = (content_bottom + 16.0 - self.view_h).max(0.0);
        self.scroll_y = self.scroll_y.clamp(0.0, max_scroll);
        let page = self.page;
        let hover = self.hover;
        let active = self.active_slider;
        let preview_key = self.preview_key;
        let preview_on = self.preview_on;
        let toast = self.toast.clone();
        let lang = Lang::from_code(&cfg.general.language);
        let monitors = &self.monitors;
        let language_open = self.language_open;
        let monitor_open = self.monitor_open;
        let position_open = self.position_open;
        let channel_open = self.channel_open;
        let source_open = self.source_open;
        let log_level_open = self.log_level_open;
        let editing_font_size = self.editing_font_size;
        let font_size_buffer = self.font_size_buffer.clone();
        let toggles = self.toggles;
        let state = ViewState {
            config: &cfg,
            page,
            hover,
            active,
            preview_key,
            preview_on,
            system_light,
            ui_light: light,
            sidebar_collapsed: self.sidebar_collapsed,
            sidebar_progress: self.sidebar_progress,
            toast: toast.as_deref(),
            lang,
            monitors,
            language_open,
            monitor_open,
            position_open,
            channel_open,
            source_open,
            log_level_open,
            editing_font_size,
            font_size_buffer: font_size_buffer.as_str(),
            toggles,
            checking_update: matches!(self.update_status, UpdateStatus::Checking),
            update_phase: self.update_phase,
            update_status: &self.update_status,
            view_w: self.view_w,
            view_h: self.view_h,
            maximized: self.maximized,
            scroll_y: self.scroll_y,
            focus: if self.focus_visible { self.focus } else { None },
            high_contrast: self.high_contrast,
            tooltip,
        };
        let (w, h) = {
            let s = self.dpi as f32 / 96.0;
            (
                (self.view_w * s).round().max(1.0) as u32,
                (self.view_h * s).round().max(1.0) as u32,
            )
        };
        let scale = self.dpi as f32 / 96.0;
        let mut painted_a11y: Option<Vec<A11yNode>> = None;
        match gfx.paint(&state, scale, w, h) {
            Ok(output) => {
                self.hotspots = output.hotspots;
                self.focus_order = output.focus_order;
                painted_a11y = Some(output.a11y);
            }
            Err(e) => log_error(&format!("设置窗口绘制失败: {e}")),
        }
        if let Some(nodes) = painted_a11y {
            self.update_uia(&nodes);
        }
        self.sync_update_timer();
    }

    fn sync_update_timer(&mut self) {
        let busy = self.update_status.is_busy();
        if busy && !self.update_timer_active {
            unsafe {
                SetTimer(Some(self.hwnd), UPDATE_TIMER_ID, 16, None);
            }
            self.update_timer_active = true;
        } else if !busy && self.update_timer_active {
            unsafe {
                let _ = KillTimer(Some(self.hwnd), UPDATE_TIMER_ID);
            }
            self.update_timer_active = false;
        }
    }

    fn refresh_update(&mut self) {
        if self.hwnd.0.is_null() {
            return;
        }
        let live = self.update_shared.lock().clone();
        if live != self.update_status {
            self.update_status = live;
        }
        self.paint();
    }

    fn to_dp(&self, x: i32, y: i32) -> (f32, f32) {
        let s = self.px_scale();
        (x as f32 / s, y as f32 / s)
    }

    fn hit_test(&self, x: f32, y: f32) -> Option<Hotspot> {
        self.hotspots
            .iter()
            .rev()
            .find(|h| h.contains(x, y))
            .copied()
    }

    fn show_toast(&mut self, text: &str) {
        self.toast = Some(text.to_string());
        unsafe {
            let _ = KillTimer(Some(self.hwnd), TOAST_TIMER_ID);
            SetTimer(Some(self.hwnd), TOAST_TIMER_ID, 2200, None);
        }
    }

    fn apply_config<F: FnOnce(&mut Config)>(&mut self, mutate: F) -> bool {
        let result = if let Some(app) = unsafe { App::settings(self.app_ptr) } {
            app.apply_config(mutate)
        } else {
            self.store.update(mutate)
        };
        match result {
            Ok(_) => true,
            Err(e) => {
                log_error(&format!("设置保存失败: {e}"));
                let text = t(self.current_lang(), "toast.save_failed").to_string();
                self.show_toast(&text);
                false
            }
        }
    }

    fn apply_live<F: FnOnce(&mut Config)>(&mut self, mutate: F) {
        if let Some(app) = unsafe { App::settings(self.app_ptr) } {
            app.apply_config_memory(mutate);
        } else {
            self.store.update_in_memory(mutate);
        }
    }

    fn persist(&mut self) {
        let result = if let Some(app) = unsafe { App::settings(self.app_ptr) } {
            app.persist_config()
        } else {
            self.store.save()
        };
        if let Err(e) = result {
            log_error(&format!("配置保存失败: {e}"));
            let text = t(self.current_lang(), "toast.save_failed").to_string();
            self.show_toast(&text);
        }
    }

    fn finish_sidebar_anim(&mut self) {
        if self.sidebar_anim_start.take().is_some() {
            self.sidebar_progress = if self.sidebar_collapsed { 1.0 } else { 0.0 };
            unsafe {
                let _ = KillTimer(Some(self.hwnd), SIDEBAR_TIMER_ID);
            }
        }
    }

    fn hide(&mut self) {
        self.clear_tooltip();
        if self.editing_font_size {
            self.finish_font_size_edit(true);
        }
        self.tracking_mouse = false;
        self.hover = None;
        self.language_open = false;
        self.monitor_open = false;
        self.position_open = false;
        self.channel_open = false;
        self.source_open = false;
        self.log_level_open = false;
        self.finish_sidebar_anim();
        self.snap_toggle_targets();
        if self.scroll_drag.take().is_some() {
            unsafe {
                let _ = ReleaseCapture();
            }
        }
        if self.active_slider.take().is_some() {
            unsafe {
                let _ = ReleaseCapture();
            }
            self.persist();
        }
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
        trim_working_set();
    }

    fn minimize(&mut self) {
        self.clear_tooltip();
        if self.editing_font_size {
            self.finish_font_size_edit(true);
        }
        self.tracking_mouse = false;
        self.hover = None;
        self.language_open = false;
        self.monitor_open = false;
        self.position_open = false;
        self.channel_open = false;
        self.source_open = false;
        self.log_level_open = false;
        self.finish_sidebar_anim();
        self.snap_toggle_targets();
        if self.active_slider.take().is_some() {
            unsafe {
                let _ = ReleaseCapture();
            }
            self.persist();
        }
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_MINIMIZE);
        }
    }

    fn show(&mut self) {
        unsafe {
            let dpi = GetDpiForWindow(self.hwnd);
            if dpi >= 48 && dpi != self.dpi {
                self.dpi = dpi;
            }
            if IsIconic(self.hwnd).as_bool() {
                let _ = ShowWindow(self.hwnd, SW_RESTORE);
            } else {
                let _ = ShowWindow(self.hwnd, SW_SHOWNORMAL);
            }
            let _ = SetForegroundWindow(self.hwnd);
            let _ = BringWindowToTop(self.hwnd);
        }
        self.editing_font_size = false;
        self.font_size_select_all = false;
        self.font_size_buffer.clear();
        self.clear_tooltip();
        self.scroll_drag = None;
        self.focus = None;
        self.focus_visible = false;
        self.monitors = list_monitors();
        self.snap_toggle_targets();
        self.paint();
    }

    fn toggle_states(&self) -> [bool; TOGGLE_COUNT] {
        let cfg = self.store.snapshot();
        [
            cfg.general.auto_start,
            cfg.osd.keys.caps_lock,
            cfg.osd.keys.num_lock,
            cfg.osd.keys.scroll_lock,
            cfg.osd.real_glass,
            cfg.general.hide_tray_icon,
            cfg.general.run_as_admin,
            cfg.general.auto_check_updates,
            cfg.general.auto_download_updates,
        ]
    }

    fn sync_toggle_targets(&mut self) {
        let states = self.toggle_states();
        let mut changed = false;
        for (i, on) in states.into_iter().enumerate() {
            let target = if on { 1.0 } else { 0.0 };
            if (self.toggles[i].target - target).abs() > 0.001 {
                self.toggles[i].target = target;
                changed = true;
            }
        }
        if changed {
            self.ensure_toggle_timer();
        }
    }

    fn snap_toggle_targets(&mut self) {
        let states = self.toggle_states();
        for (i, on) in states.into_iter().enumerate() {
            self.toggles[i] = ToggleAnim::at(on);
        }
        if self.toggle_timer_active {
            unsafe {
                let _ = KillTimer(Some(self.hwnd), TOGGLE_TIMER_ID);
            }
            self.toggle_timer_active = false;
        }
    }

    fn ensure_toggle_timer(&mut self) {
        if !self.toggle_timer_active {
            unsafe {
                SetTimer(Some(self.hwnd), TOGGLE_TIMER_ID, 16, None);
            }
            self.toggle_timer_active = true;
        }
    }

    fn step_toggles(&mut self) {
        // Damped spring: slight overshoot and velocity stretch give the switch
        // a physical resistance feel while settling.
        const DT: f32 = 1.0 / 60.0;
        const STIFFNESS: f32 = 260.0;
        const DAMPING: f32 = 22.0;
        let mut settled = true;
        for anim in &mut self.toggles {
            let dx = anim.target - anim.pos;
            if dx.abs() < 0.002 && anim.vel.abs() < 0.02 {
                anim.pos = anim.target;
                anim.vel = 0.0;
                continue;
            }
            let accel = STIFFNESS * dx - DAMPING * anim.vel;
            anim.vel += accel * DT;
            anim.pos += anim.vel * DT;
            settled = false;
        }
        if settled {
            unsafe {
                let _ = KillTimer(Some(self.hwnd), TOGGLE_TIMER_ID);
            }
            self.toggle_timer_active = false;
        }
    }

    fn preview_position_osd(&mut self) {
        if let Some(app) = unsafe { App::settings(self.app_ptr) } {
            app.preview_osd(self.preview_key, self.preview_on);
        }
    }

    fn begin_font_size_edit(&mut self) {
        self.language_open = false;
        self.monitor_open = false;
        self.position_open = false;
        self.channel_open = false;
        self.source_open = false;
        self.log_level_open = false;
        self.active_slider = None;
        if self.editing_font_size {
            self.font_size_select_all = true;
            self.paint();
            return;
        }
        self.editing_font_size = true;
        self.font_size_buffer = self
            .store
            .snapshot()
            .general
            .font_size
            .clamp(FONT_SIZE_MIN, FONT_SIZE_MAX)
            .to_string();
        self.font_size_select_all = true;
        self.paint();
    }

    fn finish_font_size_edit(&mut self, commit: bool) {
        if !self.editing_font_size {
            return;
        }
        self.editing_font_size = false;
        self.font_size_select_all = false;
        let buffer = std::mem::take(&mut self.font_size_buffer);
        if commit {
            let trimmed = buffer.trim();
            if !trimmed.is_empty() && trimmed.chars().all(|c| c.is_ascii_digit()) {
                let clamped = trimmed
                    .parse::<u64>()
                    .unwrap_or(u64::MAX)
                    .clamp(FONT_SIZE_MIN as u64, FONT_SIZE_MAX as u64)
                    as u32;
                if self.store.snapshot().general.font_size != clamped {
                    let _ = self.apply_config(|cfg| cfg.general.font_size = clamped);
                }
            }
        }
        self.paint();
    }

    fn handle_font_size_char(&mut self, code: u32) {
        match code {
            0x08 => {
                if self.font_size_select_all {
                    self.font_size_buffer.clear();
                    self.font_size_select_all = false;
                } else {
                    self.font_size_buffer.pop();
                }
                self.paint();
            }
            0x0D => self.finish_font_size_edit(true),
            0x1B => self.finish_font_size_edit(false),
            0x01 => {
                self.font_size_select_all = true;
                self.paint();
            }
            _ => {
                if let Some(c) = char::from_u32(code) {
                    if c.is_ascii_digit() {
                        if self.font_size_select_all {
                            self.font_size_buffer.clear();
                            self.font_size_select_all = false;
                        }
                        if self.font_size_buffer.len() < 5 {
                            self.font_size_buffer.push(c);
                        }
                        self.paint();
                    }
                }
            }
        }
    }

    fn perform_action(&mut self, action: Action) {
        self.clear_tooltip();
        if self.editing_font_size && !matches!(action, Action::FocusFontSize) {
            self.finish_font_size_edit(true);
        }
        if !matches!(
            action,
            Action::ToggleLanguageMenu
                | Action::SelectLanguage(_)
                | Action::ToggleMonitorMenu
                | Action::SelectMonitor(_)
                | Action::SelectMonitorCursor
                | Action::TogglePositionMenu
                | Action::SelectPositionPreset(_)
                | Action::ToggleChannelMenu
                | Action::SelectChannel(_)
                | Action::ToggleSourceMenu
                | Action::SelectSource(_)
                | Action::ToggleLogLevelMenu
                | Action::SelectLogLevel(_)
        ) {
            self.language_open = false;
            self.monitor_open = false;
            self.position_open = false;
            self.channel_open = false;
            self.source_open = false;
            self.log_level_open = false;
        }
        match action {
            Action::Nav(page) => {
                if self.page != page {
                    self.scroll_y = 0.0;
                }
                self.page = page;
                self.hover = None;
                self.active_slider = None;
                self.paint();
            }
            Action::Minimize => {
                self.minimize();
            }
            Action::Close => {
                self.hide();
            }
            Action::Maximize => {
                self.toggle_maximize();
            }
            Action::ToggleAutoStart => {
                let next = !self.store.snapshot().general.auto_start;
                let _ = self.apply_config(|cfg| cfg.general.auto_start = next);
                self.sync_toggle_targets();
                self.paint();
            }
            Action::ToggleLanguageMenu => {
                self.language_open = !self.language_open;
                self.monitor_open = false;
                self.position_open = false;
                self.channel_open = false;
                self.source_open = false;
                self.log_level_open = false;
                self.paint();
            }
            Action::SelectLanguage(index) => {
                if let Some(lang) = Lang::ALL.get(index).copied() {
                    let _ = self.apply_config(|cfg| {
                        cfg.general.language = lang.code().to_string();
                    });
                }
                self.language_open = false;
                self.monitor_open = false;
                self.position_open = false;
                self.channel_open = false;
                self.source_open = false;
                self.log_level_open = false;
                self.paint();
            }
            Action::ToggleMonitorMenu => {
                self.monitor_open = !self.monitor_open;
                self.language_open = false;
                self.position_open = false;
                self.channel_open = false;
                self.source_open = false;
                self.log_level_open = false;
                self.monitors = list_monitors();
                self.paint();
            }
            Action::SelectMonitor(index) => {
                let device = self
                    .monitors
                    .get(index)
                    .map(|m| {
                        if m.primary {
                            String::new()
                        } else {
                            m.device.clone()
                        }
                    })
                    .unwrap_or_default();
                let _ = self.apply_config(|cfg| cfg.osd.monitor = device);
                self.language_open = false;
                self.monitor_open = false;
                self.position_open = false;
                self.channel_open = false;
                self.source_open = false;
                self.log_level_open = false;
                self.paint();
            }
            Action::SelectMonitorCursor => {
                let _ = self.apply_config(|cfg| cfg.osd.monitor = "cursor".to_string());
                self.language_open = false;
                self.monitor_open = false;
                self.position_open = false;
                self.channel_open = false;
                self.source_open = false;
                self.log_level_open = false;
                self.paint();
            }
            Action::TogglePositionMenu => {
                self.position_open = !self.position_open;
                self.language_open = false;
                self.monitor_open = false;
                self.channel_open = false;
                self.source_open = false;
                self.log_level_open = false;
                self.monitors = list_monitors();
                self.paint();
            }
            Action::SelectPositionPreset(index) => {
                if let Some(preset) = PositionPreset::ALL.get(index).copied() {
                    let (x, y) = preset.percent();
                    let _ = self.apply_config(|cfg| {
                        cfg.osd.pos_x_percent = Some(x);
                        cfg.osd.pos_y_percent = Some(y);
                    });
                    self.preview_position_osd();
                }
                self.language_open = false;
                self.monitor_open = false;
                self.position_open = false;
                self.channel_open = false;
                self.source_open = false;
                self.log_level_open = false;
                self.paint();
            }
            Action::Theme(mode) => {
                let _ = self.apply_config(|cfg| cfg.osd.theme = mode);
                self.paint();
            }
            Action::GeneralTheme(mode) => {
                let _ = self.apply_config(|cfg| cfg.general.theme = mode);
                self.paint();
            }
            Action::ToggleChannelMenu => {
                self.channel_open = !self.channel_open;
                self.language_open = false;
                self.monitor_open = false;
                self.position_open = false;
                self.source_open = false;
                self.log_level_open = false;
                self.paint();
            }
            Action::ToggleSourceMenu => {
                self.source_open = !self.source_open;
                self.language_open = false;
                self.monitor_open = false;
                self.position_open = false;
                self.channel_open = false;
                self.log_level_open = false;
                self.paint();
            }
            Action::ToggleLogLevelMenu => {
                self.log_level_open = !self.log_level_open;
                self.language_open = false;
                self.monitor_open = false;
                self.position_open = false;
                self.channel_open = false;
                self.source_open = false;
                self.paint();
            }
            Action::SelectLogLevel(index) => {
                const LEVELS: [&str; 4] = ["error", "warn", "info", "debug"];
                if let Some(level) = LEVELS.get(index) {
                    if self.store.snapshot().advanced.log_level != *level {
                        let _ = self.apply_config(|cfg| cfg.advanced.log_level = level.to_string());
                    }
                }
                self.language_open = false;
                self.monitor_open = false;
                self.position_open = false;
                self.channel_open = false;
                self.source_open = false;
                self.log_level_open = false;
                self.paint();
            }
            Action::SelectSource(index) => {
                let source = match index {
                    0 => UpdateSource::GitHub,
                    _ => UpdateSource::Gitee,
                };
                if self.store.snapshot().general.update_source != source {
                    let _ = self.apply_config(|cfg| cfg.general.update_source = source);
                    self.refresh_update();
                }
                self.language_open = false;
                self.monitor_open = false;
                self.position_open = false;
                self.channel_open = false;
                self.source_open = false;
                self.log_level_open = false;
                self.paint();
            }
            Action::SelectChannel(index) => {
                let channel = match index {
                    0 => UpdateChannel::Stable,
                    _ => UpdateChannel::Preview,
                };
                if self.store.snapshot().general.update_channel != channel {
                    let _ = self.apply_config(|cfg| cfg.general.update_channel = channel);
                    self.refresh_update();
                }
                self.language_open = false;
                self.monitor_open = false;
                self.position_open = false;
                self.channel_open = false;
                self.source_open = false;
                self.log_level_open = false;
                self.paint();
            }
            Action::ToggleHideTray => {
                let next = !self.store.snapshot().general.hide_tray_icon;
                let _ = self.apply_config(|cfg| cfg.general.hide_tray_icon = next);
                if next {
                    let text = t(self.current_lang(), "toast.tray_hidden").to_string();
                    self.show_toast(&text);
                }
                self.sync_toggle_targets();
                self.paint();
            }
            Action::ToggleAutoCheckUpdates => {
                let next = !self.store.snapshot().general.auto_check_updates;
                let _ = self.apply_config(|cfg| cfg.general.auto_check_updates = next);
                self.sync_toggle_targets();
                self.paint();
            }
            Action::ToggleAutoDownloadUpdates => {
                let next = !self.store.snapshot().general.auto_download_updates;
                let _ = self.apply_config(|cfg| cfg.general.auto_download_updates = next);
                self.sync_toggle_targets();
                self.paint();
            }
            Action::ToggleRunAsAdmin => {
                let currently = self.store.snapshot().general.run_as_admin;
                if currently {
                    let _ = self.apply_config(|cfg| cfg.general.run_as_admin = false);
                } else {
                    let _ = self.apply_config(|cfg| cfg.general.run_as_admin = true);
                    if !is_process_elevated() {
                        let restarted = unsafe { App::settings(self.app_ptr) }
                            .is_some_and(|app| app.restart_elevated().is_ok());
                        if !restarted {
                            let _ = self.apply_config(|cfg| cfg.general.run_as_admin = false);
                            let text = t(self.current_lang(), "toast.elevation_failed").to_string();
                            self.show_toast(&text);
                        }
                    }
                }
                self.sync_toggle_targets();
                self.paint();
            }
            Action::FocusFontSize => {
                self.begin_font_size_edit();
            }
            Action::ToggleSidebar => {
                self.sidebar_collapsed = !self.sidebar_collapsed;
                self.sidebar_anim_from = self.sidebar_progress;
                self.sidebar_anim_to = if self.sidebar_collapsed { 1.0 } else { 0.0 };
                self.sidebar_anim_start = Some(Instant::now());
                unsafe {
                    SetTimer(Some(self.hwnd), SIDEBAR_TIMER_ID, 16, None);
                }
                self.language_open = false;
                self.monitor_open = false;
                self.position_open = false;
                self.channel_open = false;
                self.source_open = false;
                self.log_level_open = false;
                self.paint();
            }
            Action::ToggleKey(key) => {
                let _ = self.apply_config(|cfg| match key {
                    LockKey::Caps => cfg.osd.keys.caps_lock = !cfg.osd.keys.caps_lock,
                    LockKey::Num => cfg.osd.keys.num_lock = !cfg.osd.keys.num_lock,
                    LockKey::Scroll => cfg.osd.keys.scroll_lock = !cfg.osd.keys.scroll_lock,
                });
                self.sync_toggle_targets();
                self.paint();
            }
            Action::ToggleRealGlass => {
                let _ = self.apply_config(|cfg| cfg.osd.real_glass = !cfg.osd.real_glass);
                self.sync_toggle_targets();
                self.paint();
            }
            Action::PreviewKey(key) => {
                if self.preview_key == key {
                    self.preview_on = !self.preview_on;
                } else {
                    self.preview_key = key;
                    self.preview_on = true;
                }
                self.paint();
            }
            Action::DesktopPreview => {
                if let Some(app) = unsafe { App::settings(self.app_ptr) } {
                    app.preview_osd(self.preview_key, self.preview_on);
                }
            }
            Action::OpenGithub => {
                open_url("https://github.com/Young-ZJ66/KeyLume");
            }
            Action::OpenChangelog => {
                open_url(crate::update::RELEASES_PAGE_URL);
            }
            Action::OpenFeedback => {
                open_url("https://github.com/Young-ZJ66/KeyLume/issues");
            }
            Action::CheckUpdates => {
                self.update_phase = 0;
                if let Some(app) = unsafe { App::settings(self.app_ptr) } {
                    app.request_update_check(true);
                }
                self.refresh_update();
            }
            Action::DownloadUpdate => {
                if let Some(app) = unsafe { App::settings(self.app_ptr) } {
                    app.start_update_download();
                }
                self.refresh_update();
            }
            Action::CancelDownload => {
                if let Some(app) = unsafe { App::settings(self.app_ptr) } {
                    app.cancel_update_download();
                }
                self.refresh_update();
            }
            Action::RetryUpdate => {
                if let Some(app) = unsafe { App::settings(self.app_ptr) } {
                    app.retry_update_download();
                }
                self.refresh_update();
            }
            Action::InstallUpdate => {
                let result = unsafe { App::settings(self.app_ptr) }
                    .map(|app| app.install_update())
                    .unwrap_or_else(|| Err("核心未就绪".to_string()));
                if let Err(e) = result {
                    log_error(&format!("启动更新安装失败: {e}"));
                    let text = t(self.current_lang(), "toast.install_cancelled").to_string();
                    self.show_toast(&text);
                    self.paint();
                }
            }
            Action::Slider(_) => {}
        }
    }

    fn toggle_maximize(&self) {
        unsafe {
            let command = if IsZoomed(self.hwnd).as_bool() {
                SC_RESTORE
            } else {
                SC_MAXIMIZE
            };
            let _ = DefWindowProcW(
                self.hwnd,
                WM_SYSCOMMAND,
                WPARAM(command as usize),
                LPARAM(0),
            );
        }
    }

    fn slider_track(&self, kind: SliderKind) -> Option<(f32, f32)> {
        self.hotspots.iter().find_map(|h| match h.action {
            Action::Slider(k) if k == kind => h.track,
            _ => None,
        })
    }

    fn update_slider(&mut self, kind: SliderKind, x_dp: f32) {
        let Some((tx, tw)) = self.slider_track(kind) else {
            return;
        };
        let f = ((x_dp - tx) / tw.max(1.0)).clamp(0.0, 1.0);
        match kind {
            SliderKind::Scale => {
                let idx = (f * 14.0).round() as i32;
                let scale = (80 + 5 * idx) as f32 / 100.0;
                self.apply_live(|cfg| cfg.osd.scale = scale);
            }
            SliderKind::Opacity => {
                let pct = ((0.3 + f * 0.7) * 100.0).round().clamp(30.0, 100.0) as u32;
                self.apply_live(|cfg| cfg.osd.opacity = pct as f32 / 100.0);
            }
            SliderKind::Blur => {
                let pct = (f * 100.0).round() as u32;
                self.apply_live(|cfg| cfg.osd.blur_percent = pct);
            }
            SliderKind::Duration => {
                let idx = (f * 26.0).round() as u32;
                let ms = 400 + idx * 100;
                self.apply_live(|cfg| cfg.osd.duration_ms = ms);
            }
            SliderKind::PosX | SliderKind::PosY => {
                let cfg = self.store.snapshot();
                let (cur_x, cur_y) = osd_effective_percent(&cfg.osd);
                let pct = (f * 100.0).round().clamp(0.0, 100.0) as u32;
                let (x, y) = if kind == SliderKind::PosX {
                    (pct, cur_y)
                } else {
                    (cur_x, pct)
                };
                self.apply_live(|cfg| {
                    cfg.osd.pos_x_percent = Some(x);
                    cfg.osd.pos_y_percent = Some(y);
                });
                self.preview_position_osd();
            }
        }
        self.paint();
    }

    fn popup_focus_list(&self) -> Option<(Action, Vec<Action>)> {
        if self.language_open {
            let items = (0..Lang::ALL.len()).map(Action::SelectLanguage).collect();
            Some((Action::ToggleLanguageMenu, items))
        } else if self.monitor_open {
            let count = self.monitors.len().max(1);
            let mut items = Vec::with_capacity(count + 1);
            items.push(Action::SelectMonitorCursor);
            items.extend((0..count).map(Action::SelectMonitor));
            Some((Action::ToggleMonitorMenu, items))
        } else if self.position_open {
            Some((
                Action::TogglePositionMenu,
                (0..PositionPreset::ALL.len())
                    .map(Action::SelectPositionPreset)
                    .collect(),
            ))
        } else if self.channel_open {
            Some((
                Action::ToggleChannelMenu,
                (0..2).map(Action::SelectChannel).collect(),
            ))
        } else if self.source_open {
            Some((
                Action::ToggleSourceMenu,
                (0..2).map(Action::SelectSource).collect(),
            ))
        } else if self.log_level_open {
            Some((
                Action::ToggleLogLevelMenu,
                (0..4).map(Action::SelectLogLevel).collect(),
            ))
        } else {
            None
        }
    }

    fn focus_list(&self) -> Vec<FocusTarget> {
        if let Some((owner, items)) = self.popup_focus_list() {
            let mut list = Vec::with_capacity(items.len() + 1);
            // The owner toggle comes first: Enter on it closes the popup again.
            list.push(FocusTarget {
                action: owner,
                y: 0.0,
                h: 0.0,
                scrollable: false,
            });
            for action in items {
                list.push(FocusTarget {
                    action,
                    y: 0.0,
                    h: 0.0,
                    scrollable: false,
                });
            }
            return list;
        }
        self.focus_order.clone()
    }

    fn current_max_scroll(&self) -> f32 {
        let fs = self.store.snapshot().general.font_size;
        let content_bottom = view::page_content_bottom(self.page, fs);
        (content_bottom + 16.0 - self.view_h).max(0.0)
    }

    fn scroll_by(&mut self, delta: f32) {
        let max_scroll = self.current_max_scroll();
        if max_scroll <= 0.0 {
            return;
        }
        let next = (self.scroll_y + delta).clamp(0.0, max_scroll);
        if (next - self.scroll_y).abs() > 0.01 {
            self.scroll_y = next;
            self.hover = None;
            self.paint();
        }
    }

    fn move_focus(&mut self, dir: i32) {
        let list = self.focus_list();
        if list.is_empty() {
            return;
        }
        let idx = self
            .focus
            .and_then(|f| list.iter().position(|t| t.action == f));
        let next = match (idx, dir >= 0) {
            (Some(i), true) => (i + 1) % list.len(),
            (Some(i), false) => (i + list.len() - 1) % list.len(),
            (None, true) => 0,
            (None, false) => list.len() - 1,
        };
        let target = list[next];
        self.focus = Some(target.action);
        self.focus_visible = true;
        // Keyboard focus must be able to reach controls below the fold: scroll
        // the focused page control into view before painting the ring.
        if target.scrollable {
            self.ensure_focus_visible(target);
        }
        self.paint();
    }

    /// Scrolls the page just enough to bring a focusable page control fully
    /// into view below the custom title bar. Shared by Tab navigation and UIA
    /// `SetFocus` requests.
    fn ensure_focus_visible(&mut self, target: FocusTarget) {
        let max_scroll = self.current_max_scroll();
        let margin = 12.0;
        let top = target.y - self.scroll_y;
        let bottom = target.y + target.h - self.scroll_y;
        if top < TITLE_H + margin {
            self.scroll_y = (target.y - TITLE_H - margin).clamp(0.0, max_scroll);
        } else if bottom > self.view_h - margin {
            self.scroll_y = (target.y + target.h - self.view_h + margin).clamp(0.0, max_scroll);
        }
    }

    fn focus_action(&mut self, action: Action) {
        let target = self.focus_list().into_iter().find(|t| t.action == action);
        self.focus = Some(action);
        self.focus_visible = true;
        if let Some(target) = target {
            if target.scrollable {
                self.ensure_focus_visible(target);
            }
        }
        self.paint();
    }

    fn close_popups(&mut self) -> bool {
        let Some((owner, _)) = self.popup_focus_list() else {
            return false;
        };
        self.language_open = false;
        self.monitor_open = false;
        self.position_open = false;
        self.channel_open = false;
        self.source_open = false;
        self.log_level_open = false;
        self.focus = Some(owner);
        true
    }

    fn activate_focus(&mut self) {
        let Some(action) = self.focus else {
            self.move_focus(1);
            return;
        };
        if matches!(action, Action::Slider(_)) {
            // Sliders are adjusted with the arrow keys (and Home/End).
            return;
        }
        if let Some((owner, _)) = self.popup_focus_list() {
            if action == owner {
                self.close_popups();
            } else {
                self.perform_action(action);
                self.focus = Some(owner);
            }
            self.focus_visible = true;
            self.paint();
            return;
        }
        let opens_menu = matches!(
            action,
            Action::ToggleLanguageMenu
                | Action::ToggleMonitorMenu
                | Action::TogglePositionMenu
                | Action::ToggleChannelMenu
                | Action::ToggleSourceMenu
                | Action::ToggleLogLevelMenu
        );
        self.perform_action(action);
        if opens_menu {
            if let Some((owner, items)) = self.popup_focus_list() {
                self.focus = Some(items.first().copied().unwrap_or(owner));
            }
        }
        self.focus_visible = true;
        self.paint();
    }

    fn nudge_slider(&mut self, kind: SliderKind, dir: i32) {
        let cfg = self.store.snapshot();
        match kind {
            SliderKind::Scale => {
                let idx = (((cfg.osd.scale * 100.0).round() as i32 - 80) / 5).clamp(0, 14) + dir;
                let scale = (80 + 5 * idx.clamp(0, 14)) as f32 / 100.0;
                self.apply_live(|c| c.osd.scale = scale);
            }
            SliderKind::Opacity => {
                let pct = (((cfg.osd.opacity * 100.0).round() as i32).clamp(30, 100) + dir)
                    .clamp(30, 100);
                self.apply_live(|c| c.osd.opacity = pct as f32 / 100.0);
            }
            SliderKind::Blur => {
                let pct = (cfg.osd.blur_percent as i32 + dir).clamp(0, 100) as u32;
                self.apply_live(|c| c.osd.blur_percent = pct);
            }
            SliderKind::Duration => {
                let idx =
                    ((cfg.osd.duration_ms.saturating_sub(400) / 100) as i32).clamp(0, 26) + dir;
                let ms = 400 + idx.clamp(0, 26) as u32 * 100;
                self.apply_live(|c| c.osd.duration_ms = ms);
            }
            SliderKind::PosX | SliderKind::PosY => {
                let (cur_x, cur_y) = osd_effective_percent(&cfg.osd);
                let (x, y) = if kind == SliderKind::PosX {
                    ((cur_x as i32 + dir).clamp(0, 100) as u32, cur_y)
                } else {
                    (cur_x, (cur_y as i32 + dir).clamp(0, 100) as u32)
                };
                self.apply_live(|c| {
                    c.osd.pos_x_percent = Some(x);
                    c.osd.pos_y_percent = Some(y);
                });
                self.preview_position_osd();
            }
        }
        self.persist();
        self.paint();
    }

    fn handle_focus_arrow(&mut self, vk: usize) -> bool {
        if self.popup_focus_list().is_some() {
            let list = self.focus_list();
            if list.is_empty() {
                return false;
            }
            let idx = self
                .focus
                .and_then(|f| list.iter().position(|t| t.action == f))
                .unwrap_or(0);
            let next = match vk {
                VK_LEFT | VK_UP => (idx + list.len() - 1) % list.len(),
                VK_RIGHT | VK_DOWN => (idx + 1) % list.len(),
                VK_HOME => 0,
                VK_END => list.len() - 1,
                _ => return false,
            };
            self.focus = Some(list[next].action);
            self.focus_visible = true;
            self.paint();
            return true;
        }
        if let Some(action) = self.focus {
            if let Action::Slider(kind) = action {
                match vk {
                    VK_LEFT | VK_DOWN => self.nudge_slider(kind, -1),
                    VK_RIGHT | VK_UP => self.nudge_slider(kind, 1),
                    VK_HOME | VK_END => {
                        if let Some((tx, tw)) = self.slider_track(kind) {
                            let x = if vk == VK_END { tx + tw } else { tx };
                            self.update_slider(kind, x);
                            self.persist();
                        }
                    }
                    _ => {}
                }
                if matches!(vk, VK_LEFT | VK_DOWN | VK_RIGHT | VK_UP | VK_HOME | VK_END) {
                    self.focus_visible = true;
                    self.paint();
                    return true;
                }
            }
            let siblings: Vec<Action> = match action {
                Action::Theme(_) => vec![
                    Action::Theme(ThemeMode::System),
                    Action::Theme(ThemeMode::Dark),
                    Action::Theme(ThemeMode::Light),
                ],
                Action::GeneralTheme(_) => vec![
                    Action::GeneralTheme(ThemeMode::System),
                    Action::GeneralTheme(ThemeMode::Dark),
                    Action::GeneralTheme(ThemeMode::Light),
                ],
                _ => Vec::new(),
            };
            if let Some(i) = siblings.iter().position(|a| *a == action) {
                let dir = match vk {
                    VK_LEFT | VK_UP => -1i32,
                    VK_RIGHT | VK_DOWN => 1i32,
                    VK_HOME => -(siblings.len() as i32),
                    VK_END => siblings.len() as i32,
                    _ => 0,
                };
                if dir != 0 {
                    let next = (i as i32 + dir).clamp(0, siblings.len() as i32 - 1) as usize;
                    self.focus = Some(siblings[next]);
                    self.focus_visible = true;
                    self.paint();
                    return true;
                }
            }
        }
        match vk {
            VK_PRIOR => {
                self.scroll_by(-self.view_h * 0.8);
                true
            }
            VK_NEXT => {
                self.scroll_by(self.view_h * 0.8);
                true
            }
            _ => false,
        }
    }

    fn handle_keydown(&mut self, vk: usize) -> bool {
        match vk {
            VK_TAB => {
                let shift = unsafe { (GetKeyState(VK_SHIFT_STATE) as u16 & 0x8000) != 0 };
                self.move_focus(if shift { -1 } else { 1 });
                true
            }
            VK_ESCAPE => {
                if self.close_popups() {
                    self.focus_visible = true;
                    self.paint();
                } else {
                    self.hide();
                }
                true
            }
            VK_RETURN | VK_SPACE => {
                self.activate_focus();
                true
            }
            VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN | VK_HOME | VK_END | VK_PRIOR | VK_NEXT => {
                self.handle_focus_arrow(vk)
            }
            _ => false,
        }
    }

    fn scrollbar_drag_to(&mut self, dy: f32) {
        let Some(grab) = self.scroll_drag else {
            return;
        };
        let fs = self.store.snapshot().general.font_size;
        let content_bottom = view::page_content_bottom(self.page, fs);
        let Some(m) = scroll_bar_metrics(self.view_w, self.view_h, content_bottom, self.scroll_y)
        else {
            return;
        };
        let span = (m.track_h - m.thumb_h).max(0.0);
        if span <= 0.0 {
            return;
        }
        let ty = (dy - grab).clamp(m.track_y, m.track_y + span);
        let new_scroll = ((ty - m.track_y) / span * m.max_scroll).clamp(0.0, m.max_scroll);
        if (new_scroll - self.scroll_y).abs() > 0.01 {
            self.scroll_y = new_scroll;
            self.hover = None;
            self.paint();
        }
    }

    fn scrollbar_mouse_down(&mut self, dx: f32, dy: f32) -> bool {
        let fs = self.store.snapshot().general.font_size;
        let content_bottom = view::page_content_bottom(self.page, fs);
        let Some(m) = scroll_bar_metrics(self.view_w, self.view_h, content_bottom, self.scroll_y)
        else {
            return false;
        };
        // Generous hit zone around the slim visual track (3 dp wide) so the
        // scrollbar is actually draggable with a mouse.
        if dx < m.track_x - 11.0 || dx > m.track_x + 11.0 {
            return false;
        }
        if dy < m.track_y - 4.0 || dy > m.track_y + m.track_h + 4.0 {
            return false;
        }
        let grab = if dy >= m.thumb_y && dy <= m.thumb_y + m.thumb_h {
            dy - m.thumb_y
        } else {
            m.thumb_h * 0.5
        };
        self.scroll_drag = Some(grab);
        self.active_slider = None;
        self.hover = None;
        self.focus_visible = false;
        self.language_open = false;
        self.monitor_open = false;
        self.position_open = false;
        self.channel_open = false;
        self.source_open = false;
        self.log_level_open = false;
        unsafe {
            let _ = SetCapture(self.hwnd);
        }
        self.scrollbar_drag_to(dy);
        true
    }

    fn clear_tooltip(&mut self) -> bool {
        let was_visible = self.tooltip_visible;
        self.tooltip_hover = None;
        self.tooltip_start = None;
        self.tooltip_visible = false;
        if self.tooltip_timer_active {
            self.tooltip_timer_active = false;
            unsafe {
                let _ = KillTimer(Some(self.hwnd), TOOLTIP_TIMER_ID);
            }
        }
        was_visible
    }

    /// Only sidebar destinations (when the sidebar is actually visible) and the
    /// sidebar toggle carry a tooltip; their labels are icon-only otherwise.
    fn tooltip_eligible(&self, action: Action) -> bool {
        match action {
            Action::Nav(_) => self.sidebar_progress >= 0.55,
            Action::ToggleSidebar => true,
            _ => false,
        }
    }

    /// Called on mouse move. Returns whether the visual tooltip state changed.
    fn update_hover_tooltip(&mut self, action: Option<Action>) -> bool {
        let eligible = action.filter(|a| self.tooltip_eligible(*a));
        match eligible {
            Some(a) if self.tooltip_hover == Some(a) => false,
            Some(a) => {
                let was_visible = self.tooltip_visible;
                self.tooltip_hover = Some(a);
                self.tooltip_start = Some(Instant::now());
                self.tooltip_visible = false;
                self.tooltip_timer_active = true;
                unsafe {
                    let _ = SetTimer(
                        Some(self.hwnd),
                        TOOLTIP_TIMER_ID,
                        TOOLTIP_DELAY_MS as u32,
                        None,
                    );
                }
                was_visible
            }
            None => self.clear_tooltip(),
        }
    }

    fn active_tooltip(&self) -> Option<Action> {
        if self.focus_visible {
            if let Some(action) = self.focus.filter(|a| self.tooltip_eligible(*a)) {
                return Some(action);
            }
        }
        if !self.tooltip_visible {
            return None;
        }
        let action = self.tooltip_hover?;
        if self.hover == Some(action) && self.tooltip_eligible(action) {
            Some(action)
        } else {
            None
        }
    }

    /// Publishes the freshly painted control tree to the UI Automation
    /// provider. COM threads only ever read this snapshot; they never touch
    /// window state directly.
    fn update_uia(&mut self, nodes: &[A11yNode]) {
        let mut origin = POINT { x: 0, y: 0 };
        unsafe {
            let _ = ClientToScreen(self.hwnd, &mut origin);
        }
        let scale = self.px_scale() as f64;
        let focused_action = if self.focus_visible { self.focus } else { None };
        let snapshot = uia::build_snapshot(
            nodes,
            origin.x as f64,
            origin.y as f64,
            scale,
            self.view_w as f64 * scale,
            self.view_h as f64 * scale,
            focused_action,
        );
        let focused_id = snapshot.focused;
        let actions: Vec<Action> = snapshot.nodes.iter().map(|n| n.action).collect();
        let structure_changed = !self.uia_ready || actions != self.uia_last_actions;
        *self.uia.snapshot.write() = snapshot;
        self.uia_ready = true;
        self.uia_last_actions = actions;
        // Events are raised only after the window has completed the
        // WM_GETOBJECT handshake. Raising them earlier can make UIA associate
        // a detached provider with the HWND and ignore the provider returned
        // for later client requests.
        if structure_changed && self.uia_connected {
            uia::notify_structure_changed(&self.uia);
        }
        if focused_id != self.uia_last_focus {
            self.uia_last_focus = focused_id;
            if let Some(id) = focused_id {
                if self.uia_connected {
                    uia::notify_focus(&self.uia, id);
                }
            }
        }
    }

    fn drain_uia_commands(&mut self) {
        while let Some(command) = self.uia.take_command() {
            match command {
                uia::UiaCommand::Action(action) => {
                    self.focus_action(action);
                    self.perform_action(action);
                }
                uia::UiaCommand::Focus(action) => self.focus_action(action),
                uia::UiaCommand::SetSlider(kind, value) => self.set_slider_value(kind, value),
                uia::UiaCommand::SetFontSize(value) => self.set_font_size_from_uia(value),
            }
        }
    }

    fn set_slider_value(&mut self, kind: SliderKind, value: f64) {
        if !value.is_finite() {
            return;
        }
        match kind {
            SliderKind::Scale => {
                let pct = (value.clamp(80.0, 150.0) / 5.0).round() * 5.0;
                self.apply_live(|cfg| cfg.osd.scale = (pct / 100.0) as f32);
            }
            SliderKind::Opacity => {
                let pct = value.round().clamp(30.0, 100.0);
                self.apply_live(|cfg| cfg.osd.opacity = (pct / 100.0) as f32);
            }
            SliderKind::Blur => {
                let pct = value.round().clamp(0.0, 100.0) as u32;
                self.apply_live(|cfg| cfg.osd.blur_percent = pct);
            }
            SliderKind::Duration => {
                let ms = ((value.clamp(400.0, 3000.0) / 100.0).round() * 100.0).clamp(400.0, 3000.0)
                    as u32;
                self.apply_live(|cfg| cfg.osd.duration_ms = ms);
            }
            SliderKind::PosX | SliderKind::PosY => {
                let cfg = self.store.snapshot();
                let (cur_x, cur_y) = osd_effective_percent(&cfg.osd);
                let pct = value.round().clamp(0.0, 100.0) as u32;
                let (x, y) = if kind == SliderKind::PosX {
                    (pct, cur_y)
                } else {
                    (cur_x, pct)
                };
                self.apply_live(|cfg| {
                    cfg.osd.pos_x_percent = Some(x);
                    cfg.osd.pos_y_percent = Some(y);
                });
                self.preview_position_osd();
            }
        }
        self.persist();
        self.paint();
    }

    fn set_font_size_from_uia(&mut self, value: f64) {
        if !value.is_finite() {
            return;
        }
        let size = (value.round() as i64).clamp(FONT_SIZE_MIN as i64, FONT_SIZE_MAX as i64) as u32;
        self.apply_config(|cfg| cfg.general.font_size = size);
        self.paint();
    }

    fn on_mouse_down(&mut self, x: i32, y: i32) {
        unsafe {
            let _ = SetFocus(Some(self.hwnd));
        }
        let (dx, dy) = self.to_dp(x, y);
        self.clear_tooltip();
        if self.scrollbar_mouse_down(dx, dy) {
            return;
        }
        let action = self.hit_test(dx, dy).map(|h| h.action);
        if self.editing_font_size && !matches!(action, Some(Action::FocusFontSize)) {
            self.finish_font_size_edit(true);
        }
        self.focus_visible = false;
        self.focus =
            action.filter(|a| !matches!(a, Action::Minimize | Action::Maximize | Action::Close));
        self.hover = action;
        let Some(action) = action else {
            self.active_slider = None;
            self.language_open = false;
            self.monitor_open = false;
            self.position_open = false;
            self.channel_open = false;
            self.source_open = false;
            self.log_level_open = false;
            self.paint();
            return;
        };
        match action {
            Action::Slider(kind) => {
                self.language_open = false;
                self.monitor_open = false;
                self.position_open = false;
                self.channel_open = false;
                self.source_open = false;
                self.log_level_open = false;
                self.active_slider = Some(kind);
                unsafe {
                    SetCapture(self.hwnd);
                }
                self.update_slider(kind, dx);
            }
            other => {
                self.active_slider = None;
                self.perform_action(other);
            }
        }
    }

    fn on_mouse_move(&mut self, x: i32, y: i32) {
        let (dx, dy) = self.to_dp(x, y);
        if self.scroll_drag.is_some() {
            self.scrollbar_drag_to(dy);
            return;
        }
        if let Some(kind) = self.active_slider {
            self.update_slider(kind, dx);
        } else {
            let hover = self.hit_test(dx, dy).map(|h| h.action);
            let hover_changed = hover != self.hover;
            if hover_changed {
                self.hover = hover;
            }
            let tip_changed = self.update_hover_tooltip(hover);
            if hover_changed || tip_changed {
                self.paint();
            }
        }
        if !self.tracking_mouse {
            let mut tme = TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: self.hwnd,
                dwHoverTime: 0,
            };
            unsafe {
                let _ = TrackMouseEvent(&mut tme);
            }
            self.tracking_mouse = true;
        }
    }

    fn on_mouse_up(&mut self) {
        if self.scroll_drag.take().is_some() {
            unsafe {
                let _ = ReleaseCapture();
            }
            self.paint();
            return;
        }
        if self.active_slider.take().is_some() {
            unsafe {
                let _ = ReleaseCapture();
            }
            self.persist();
            self.paint();
        }
    }

    fn on_message(&mut self, hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        match msg {
            WM_NCHITTEST => {
                let sx = lparam.0 as i16 as i32;
                let sy = (lparam.0 >> 16) as i16 as i32;
                let mut pt = POINT { x: sx, y: sy };
                unsafe {
                    let _ = ScreenToClient(hwnd, &mut pt);
                }
                let (dx, dy) = self.to_dp(pt.x, pt.y);
                let (min_b, max_b, close_b) = title_buttons(self.view_w);
                let in_rect = |r: (f32, f32, f32, f32)| {
                    dx >= r.0 && dx <= r.0 + r.2 && dy >= r.1 && dy <= r.1 + r.3
                };
                if in_rect(min_b) || in_rect(close_b) {
                    return LRESULT(HTCLIENT as isize);
                }
                // Report the maximize/restore button as a real caption button so
                // Windows can present its Snap Layouts flyout on hover.
                if in_rect(max_b) {
                    return LRESULT(HTMAXBUTTON as isize);
                }
                if !self.maximized {
                    let b = 6.0;
                    let left = dx < b;
                    let right = dx > self.view_w - b;
                    let top = dy < b;
                    let bottom = dy > self.view_h - b;
                    if top || bottom || left || right {
                        let hit = match (top, bottom, left, right) {
                            (true, _, true, _) => HTTOPLEFT,
                            (true, _, _, true) => HTTOPRIGHT,
                            (_, true, true, _) => HTBOTTOMLEFT,
                            (_, true, _, true) => HTBOTTOMRIGHT,
                            (true, _, _, _) => HTTOP,
                            (_, true, _, _) => HTBOTTOM,
                            (_, _, true, _) => HTLEFT,
                            _ => HTRIGHT,
                        };
                        return LRESULT(hit as isize);
                    }
                }
                if (0.0..TITLE_H).contains(&dy) {
                    LRESULT(HTCAPTION as isize)
                } else {
                    LRESULT(HTCLIENT as isize)
                }
            }
            WM_GETMINMAXINFO => {
                unsafe {
                    let mmi = &mut *(lparam.0 as *mut MINMAXINFO);
                    let s = self.px_scale();
                    mmi.ptMinTrackSize.x = (WINDOW_W * s).round() as i32;
                    mmi.ptMinTrackSize.y = (420.0 * s).round() as i32;
                    let hmon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
                    let mut mi = MONITORINFO {
                        cbSize: size_of::<MONITORINFO>() as u32,
                        rcMonitor: Default::default(),
                        rcWork: Default::default(),
                        dwFlags: 0,
                    };
                    if GetMonitorInfoW(hmon, &mut mi).as_bool() {
                        mmi.ptMaxPosition.x = mi.rcWork.left - mi.rcMonitor.left;
                        mmi.ptMaxPosition.y = mi.rcWork.top - mi.rcMonitor.top;
                        mmi.ptMaxSize.x = mi.rcWork.right - mi.rcWork.left;
                        mmi.ptMaxSize.y = mi.rcWork.bottom - mi.rcWork.top;
                    }
                }
                LRESULT(0)
            }
            WM_NCLBUTTONDBLCLK => {
                let hit = (wparam.0 & 0xFFFF) as u32;
                if hit != HTMAXBUTTON {
                    self.toggle_maximize();
                }
                // The first click of a double-click on the maximize button was
                // already handled in WM_NCLBUTTONDOWN; swallow the second one
                // so the window does not toggle twice.
                LRESULT(0)
            }
            WM_NCLBUTTONDOWN => {
                let hit = (wparam.0 & 0xFFFF) as u32;
                if hit == HTMAXBUTTON {
                    self.hover = Some(Action::Maximize);
                    self.focus_visible = false;
                    self.clear_tooltip();
                    self.toggle_maximize();
                    LRESULT(0)
                } else {
                    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
                }
            }
            WM_NCLBUTTONUP => {
                let hit = (wparam.0 & 0xFFFF) as u32;
                if hit == HTMAXBUTTON {
                    LRESULT(0)
                } else {
                    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
                }
            }
            WM_NCMOUSEMOVE => {
                let hit = (wparam.0 & 0xFFFF) as u32;
                if hit == HTMAXBUTTON {
                    if self.hover != Some(Action::Maximize) {
                        self.hover = Some(Action::Maximize);
                        self.paint();
                    }
                    LRESULT(0)
                } else {
                    if self.hover == Some(Action::Maximize) {
                        self.hover = None;
                        self.paint();
                    }
                    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
                }
            }
            WM_NCMOUSELEAVE => {
                if self.hover == Some(Action::Maximize) {
                    self.hover = None;
                    self.paint();
                }
                LRESULT(0)
            }
            WM_GETOBJECT => {
                // UIA sends OBJID_CLIENT for the client-area fragment and
                // UiaRootObjectId when it probes whether the window itself is a
                // server-side provider (for example UiaHasServerSideProvider).
                // Both are handled by the same raw-element provider; other
                // negative MSAA object ids fall through to DefWindowProc.
                let objid = (lparam.0 & 0xFFFF_FFFF) as i32;
                if objid == OBJID_CLIENT.0 || objid == UiaRootObjectId {
                    if self.uia_root.is_none() {
                        self.uia_root = Some(uia::root_provider(&self.uia));
                    }
                    if let Some(root) = self.uia_root.as_ref() {
                        let result =
                            unsafe { UiaReturnRawElementProvider(hwnd, wparam, lparam, root) };
                        self.uia_connected = true;
                        return result;
                    }
                }
                unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
            }
            uia::UIA_WAKE_MESSAGE => {
                self.drain_uia_commands();
                LRESULT(0)
            }
            WM_ERASEBKGND => LRESULT(1),
            WM_PAINT => {
                unsafe {
                    let _ = ValidateRect(Some(hwnd), None);
                }
                self.paint();
                LRESULT(0)
            }
            WM_SIZE => {
                let wpx = (lparam.0 & 0xFFFF) as i32;
                let hpx = ((lparam.0 >> 16) & 0xFFFF) as i32;
                if wpx > 0 && hpx > 0 {
                    let s = self.px_scale();
                    self.view_w = wpx as f32 / s;
                    self.view_h = hpx as f32 / s;
                    self.maximized = unsafe { IsZoomed(hwnd).as_bool() };
                    // Repaint at the new layout size synchronously so border
                    // dragging stays crisp instead of scaling/stretching content.
                    self.paint();
                }
                LRESULT(0)
            }
            WM_DPICHANGED => {
                let new_dpi = ((wparam.0 >> 16) & 0xFFFF) as u32;
                if new_dpi >= 48 {
                    self.dpi = new_dpi;
                }
                let rect = unsafe { *(lparam.0 as *const RECT) };
                unsafe {
                    let _ = SetWindowPos(
                        hwnd,
                        None,
                        rect.left,
                        rect.top,
                        rect.right - rect.left,
                        rect.bottom - rect.top,
                        SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                }
                let s = self.px_scale();
                self.view_w = (rect.right - rect.left) as f32 / s;
                self.view_h = (rect.bottom - rect.top) as f32 / s;
                self.paint();
                LRESULT(0)
            }
            WM_SETTINGCHANGE => {
                self.paint();
                LRESULT(0)
            }
            WM_MOUSEMOVE => {
                let x = lparam.0 as i16 as i32;
                let y = (lparam.0 >> 16) as i16 as i32;
                self.on_mouse_move(x, y);
                LRESULT(0)
            }
            WM_MOUSEWHEEL => {
                let delta = ((wparam.0 >> 16) & 0xFFFF) as i16 as i32;
                self.scroll_by(-delta as f32 / 120.0 * 64.0);
                LRESULT(0)
            }
            WM_MOUSELEAVE => {
                self.tracking_mouse = false;
                let hover_changed = self.hover.take().is_some();
                let tip_changed = self.clear_tooltip();
                if hover_changed || tip_changed {
                    self.paint();
                }
                LRESULT(0)
            }
            WM_LBUTTONDOWN => {
                let x = lparam.0 as i16 as i32;
                let y = (lparam.0 >> 16) as i16 as i32;
                self.on_mouse_down(x, y);
                LRESULT(0)
            }
            WM_LBUTTONUP => {
                self.on_mouse_up();
                LRESULT(0)
            }
            WM_CAPTURECHANGED => {
                let mut changed = false;
                if self.scroll_drag.take().is_some() {
                    changed = true;
                }
                if self.active_slider.take().is_some() {
                    self.persist();
                    changed = true;
                }
                if changed {
                    self.paint();
                }
                LRESULT(0)
            }
            WM_SETCURSOR => {
                let hit = (lparam.0 & 0xFFFF) as u32;
                if hit == HTCLIENT {
                    let cursor = if self.active_slider.is_some() || self.hover.is_some() {
                        self.cursor_hand
                    } else {
                        self.cursor_arrow
                    };
                    unsafe {
                        SetCursor(Some(cursor));
                    }
                    LRESULT(1)
                } else {
                    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
                }
            }
            WM_KEYDOWN => {
                let vk = wparam.0;
                if self.editing_font_size {
                    if vk == VK_RETURN {
                        self.finish_font_size_edit(true);
                        return LRESULT(0);
                    }
                    if vk == VK_ESCAPE {
                        self.finish_font_size_edit(false);
                        return LRESULT(0);
                    }
                    if vk == VK_TAB {
                        self.finish_font_size_edit(true);
                        let shift = unsafe { (GetKeyState(VK_SHIFT_STATE) as u16 & 0x8000) != 0 };
                        self.move_focus(if shift { -1 } else { 1 });
                        return LRESULT(0);
                    }
                    return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
                }
                if self.handle_keydown(vk) {
                    LRESULT(0)
                } else {
                    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
                }
            }
            WM_CHAR => {
                if self.editing_font_size {
                    self.handle_font_size_char(wparam.0 as u32);
                    LRESULT(0)
                } else {
                    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
                }
            }
            WM_TIMER => {
                if wparam.0 == TOAST_TIMER_ID {
                    unsafe {
                        let _ = KillTimer(Some(hwnd), TOAST_TIMER_ID);
                    }
                    self.toast = None;
                    self.paint();
                    LRESULT(0)
                } else if wparam.0 == TOGGLE_TIMER_ID {
                    self.step_toggles();
                    self.paint();
                    LRESULT(0)
                } else if wparam.0 == UPDATE_TIMER_ID {
                    self.update_phase = self.update_phase.wrapping_add(1);
                    self.paint();
                    LRESULT(0)
                } else if wparam.0 == SIDEBAR_TIMER_ID {
                    if let Some(start) = self.sidebar_anim_start {
                        let t = (start.elapsed().as_secs_f32() * 1000.0 / SIDEBAR_ANIM_MS)
                            .clamp(0.0, 1.0);
                        let eased = 1.0 - (1.0 - t).powi(3);
                        self.sidebar_progress = self.sidebar_anim_from
                            + (self.sidebar_anim_to - self.sidebar_anim_from) * eased;
                        if t >= 1.0 {
                            self.sidebar_progress = self.sidebar_anim_to;
                            self.sidebar_anim_start = None;
                            unsafe {
                                let _ = KillTimer(Some(hwnd), SIDEBAR_TIMER_ID);
                            }
                        }
                        self.paint();
                    } else {
                        unsafe {
                            let _ = KillTimer(Some(hwnd), SIDEBAR_TIMER_ID);
                        }
                    }
                    LRESULT(0)
                } else if wparam.0 == TOOLTIP_TIMER_ID {
                    self.tooltip_timer_active = false;
                    unsafe {
                        let _ = KillTimer(Some(hwnd), TOOLTIP_TIMER_ID);
                    }
                    if let (Some(action), Some(start)) = (self.tooltip_hover, self.tooltip_start) {
                        if self.hover == Some(action)
                            && self.tooltip_eligible(action)
                            && !self.tooltip_visible
                            && start.elapsed().as_millis() >= TOOLTIP_DELAY_MS
                        {
                            self.tooltip_visible = true;
                            self.paint();
                        }
                    }
                    LRESULT(0)
                } else {
                    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
                }
            }
            WM_CLOSE => {
                self.hide();
                LRESULT(0)
            }
            WM_DESTROY => LRESULT(0),
            _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
        }
    }
}

pub struct SettingsWindow {
    state: Box<SettingsState>,
}

impl SettingsWindow {
    pub fn create(
        store: Arc<ConfigStore>,
        app_ptr: *mut App,
        update_shared: Arc<Mutex<UpdateStatus>>,
    ) -> Result<Self, String> {
        register_class()?;
        uia::init_uia();
        let hinstance = module_instance();
        let metrics = crate::platform::monitor_metrics(crate::platform::primary_monitor());
        let s = metrics.dpi as f32 / 96.0;
        let w = (WINDOW_W * s).round() as i32;
        let h = (WINDOW_H * s).round() as i32;
        let work = metrics.work;
        let x = work.left + ((work.right - work.left - w) / 2).max(0);
        let y = work.top + ((work.bottom - work.top - h) / 2).max(0);
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_NOREDIRECTIONBITMAP | WS_EX_APPWINDOW,
                CLASS_NAME,
                w!("KeyLume"),
                WS_OVERLAPPED | WS_THICKFRAME | WS_MINIMIZEBOX | WS_MAXIMIZEBOX,
                x,
                y,
                w,
                h,
                None,
                None,
                Some(hinstance),
                None,
            )
        }
        .map_err(|e| format!("创建设置窗口失败: {e}"))?;
        let initial_cfg = store.snapshot();
        let initial_light = ui_theme_light(&initial_cfg, system_theme_is_light());
        configure_dwm(hwnd, initial_light);

        let cursor_hand = unsafe { LoadCursorW(None, IDC_HAND).unwrap_or_default() };
        let cursor_arrow = unsafe { LoadCursorW(None, IDC_ARROW).unwrap_or_default() };

        let gfx = match SettingsGfx::new(hwnd) {
            Ok(g) => g,
            Err(e) => {
                unsafe {
                    let _ = DestroyWindow(hwnd);
                }
                return Err(e);
            }
        };
        let actual_dpi = unsafe { GetDpiForWindow(hwnd) };
        let dpi = if actual_dpi >= 48 {
            actual_dpi
        } else {
            metrics.dpi.max(48)
        };
        if dpi != metrics.dpi {
            let s = dpi as f32 / 96.0;
            let w2 = (WINDOW_W * s).round() as i32;
            let h2 = (WINDOW_H * s).round() as i32;
            let x2 = work.left + ((work.right - work.left - w2) / 2).max(0);
            let y2 = work.top + ((work.bottom - work.top - h2) / 2).max(0);
            unsafe {
                let _ = SetWindowPos(hwnd, None, x2, y2, w2, h2, SWP_NOZORDER | SWP_NOACTIVATE);
            }
        }

        let mut state = Box::new(SettingsState {
            hwnd,
            store,
            app_ptr,
            gfx: Some(gfx),
            dpi: dpi.max(48),
            page: Page::General,
            hover: None,
            active_slider: None,
            preview_key: LockKey::Caps,
            preview_on: true,
            toast: None,
            hotspots: Vec::new(),
            tracking_mouse: false,
            cursor_hand,
            cursor_arrow,
            light: initial_light,
            monitors: list_monitors(),
            language_open: false,
            monitor_open: false,
            position_open: false,
            channel_open: false,
            source_open: false,
            log_level_open: false,
            editing_font_size: false,
            font_size_buffer: String::new(),
            font_size_select_all: false,
            toggles: [
                ToggleAnim::at(false),
                ToggleAnim::at(true),
                ToggleAnim::at(true),
                ToggleAnim::at(true),
                ToggleAnim::at(false),
                ToggleAnim::at(false),
                ToggleAnim::at(false),
                ToggleAnim::at(true),
                ToggleAnim::at(true),
            ],
            toggle_timer_active: false,
            update_phase: 0,
            update_status: UpdateStatus::UpToDate,
            update_shared,
            update_timer_active: false,
            view_w: WINDOW_W,
            view_h: WINDOW_H,
            maximized: false,
            sidebar_collapsed: false,
            sidebar_progress: 0.0,
            sidebar_anim_from: 0.0,
            sidebar_anim_to: 0.0,
            sidebar_anim_start: None,
            scroll_y: 0.0,
            scroll_drag: None,
            focus: None,
            focus_visible: false,
            focus_order: Vec::new(),
            high_contrast: None,
            tooltip_hover: None,
            tooltip_start: None,
            tooltip_visible: false,
            tooltip_timer_active: false,
            uia: uia::UiaShared::new(hwnd),
            uia_root: None,
            uia_connected: false,
            uia_last_focus: None,
            uia_last_actions: Vec::new(),
            uia_ready: false,
        });
        unsafe {
            SetWindowLongPtrW(
                hwnd,
                GWLP_USERDATA,
                &*state as *const SettingsState as isize,
            );
        }
        state.paint();
        Ok(Self { state })
    }

    pub fn show(&mut self) {
        self.state.show();
    }

    pub fn refresh_update(&mut self) {
        self.state.refresh_update();
    }

    pub fn force_destroy(&mut self) {
        let hwnd = self.state.hwnd;
        if !hwnd.0.is_null() {
            unsafe {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                let _ = DestroyWindow(hwnd);
            }
            self.state.hwnd = HWND::default();
            self.state.gfx = None;
        }
    }
}

fn register_class() -> Result<(), String> {
    let hinstance = module_instance();
    unsafe {
        let cursor = LoadCursorW(None, IDC_ARROW).unwrap_or_default();
        let dpi = GetDpiForSystem();
        let load_icon = |metric_x, metric_y| {
            let cx = GetSystemMetricsForDpi(metric_x, dpi).max(1);
            let cy = GetSystemMetricsForDpi(metric_y, dpi).max(1);
            LoadImageW(
                Some(hinstance),
                w!("IDI_ICON"),
                IMAGE_ICON,
                cx,
                cy,
                LR_DEFAULTCOLOR,
            )
            .ok()
            .map(|handle| HICON(handle.0))
            .filter(|icon| !icon.0.is_null())
            .or_else(|| LoadIconW(Some(hinstance), w!("IDI_ICON")).ok())
            .unwrap_or_default()
        };
        let icon = load_icon(SM_CXICON, SM_CYICON);
        let icon_sm = load_icon(SM_CXSMICON, SM_CYSMICON);
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW | CS_DBLCLKS,
            lpfnWndProc: Some(settings_wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinstance,
            hIcon: icon,
            hCursor: cursor,
            hbrBackground: windows::Win32::Graphics::Gdi::HBRUSH(std::ptr::null_mut()),
            lpszMenuName: PCWSTR::null(),
            lpszClassName: CLASS_NAME,
            hIconSm: icon_sm,
        };
        let atom = RegisterClassExW(&wc);
        if atom == 0 {
            let err = GetLastError();
            if err != windows::Win32::Foundation::ERROR_CLASS_ALREADY_EXISTS {
                return Err(format!("注册设置窗口类失败 (错误 {})", err.0));
            }
        }
        Ok(())
    }
}

unsafe extern "system" fn settings_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // WM_NCCALCSIZE is sent during CreateWindowExW, before GWLP_USERDATA is
    // available, so handle it here to keep the custom full-window client area
    // (and avoid a native caption bar) from the very first calculation.
    if msg == WM_NCCALCSIZE {
        return calc_client_size(hwnd, wparam, lparam);
    }
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut SettingsState;
    if ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let state = &mut *ptr;
    state.on_message(hwnd, msg, wparam, lparam)
}

unsafe fn calc_client_size(hwnd: HWND, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if wparam.0 != 0 {
        if IsZoomed(hwnd).as_bool() {
            let params = unsafe {
                &mut *(lparam.0 as *mut windows::Win32::UI::WindowsAndMessaging::NCCALCSIZE_PARAMS)
            };
            let hmon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
            let mut mi = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                rcMonitor: Default::default(),
                rcWork: Default::default(),
                dwFlags: 0,
            };
            if unsafe { GetMonitorInfoW(hmon, &mut mi) }.as_bool() {
                params.rgrc[0] = mi.rcWork;
            }
        }
        LRESULT(0)
    } else {
        // Window creation sends WM_NCCALCSIZE with wParam == FALSE. Keep the
        // whole window as client area there as well; otherwise Windows leaves
        // a native caption bar above our custom title bar.
        LRESULT(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_grid_alternates_tiles_and_draws_rulings() {
        let base = preview_grid_tile_color(true, 0, 0);
        let neighbour = preview_grid_tile_color(true, 1, 0);
        assert_ne!(base, neighbour);
        assert_eq!(preview_grid_tile_color(true, 2, 0), base);

        let cell = 16.0;
        let centre = preview_grid_sample(true, cell * 1.5, cell * 0.5, cell, 1.0);
        let tile = preview_grid_tile_color(true, 1, 0);
        for c in 0..3 {
            assert!((centre[c] - tile[c]).abs() < 1e-6);
        }
        let on_line = preview_grid_sample(true, cell, cell * 0.5, cell, 1.0);
        let line = preview_grid_line_color(true);
        assert!(on_line[0] < tile[0] && on_line[0] > line[0]);

        let dark = preview_grid_tile_color(false, 1, 0);
        assert!(dark[0] + dark[1] + dark[2] < 1.5);
    }
}
