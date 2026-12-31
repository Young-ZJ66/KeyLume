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
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
    D3D11_SDK_VERSION,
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
    DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM,
};
use windows::Win32::Graphics::Dxgi::{IDXGIAdapter, IDXGIDevice, IDXGISurface};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::Graphics::Gdi::{ScreenToClient, ValidateRect};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows::Win32::UI::Controls::{MARGINS, WM_MOUSELEAVE};
use windows::Win32::UI::HiDpi::{GetDpiForSystem, GetDpiForWindow, GetSystemMetricsForDpi};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    ReleaseCapture, SetCapture, SetFocus, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
};
use windows::Win32::UI::WindowsAndMessaging::GWLP_USERDATA;
use windows::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, CreateWindowExW, DefWindowProcW, DestroyWindow, GetWindowLongPtrW, IsIconic,
    IsZoomed, KillTimer, LoadCursorW, LoadIconW, LoadImageW, RegisterClassExW, SetCursor,
    SetForegroundWindow, SetTimer, SetWindowLongPtrW, SetWindowPos, ShowWindow, CS_DBLCLKS,
    CS_HREDRAW, CS_VREDRAW, HCURSOR, HICON, HTBOTTOM, HTBOTTOMLEFT, HTBOTTOMRIGHT, HTCAPTION,
    HTCLIENT, HTLEFT, HTRIGHT, HTTOP, HTTOPLEFT, HTTOPRIGHT, IDC_ARROW, IDC_HAND, IMAGE_ICON,
    LR_DEFAULTCOLOR, MINMAXINFO, SC_MAXIMIZE, SC_RESTORE, SM_CXICON, SM_CXSMICON, SM_CYICON,
    SM_CYSMICON, SWP_NOACTIVATE, SWP_NOZORDER, SW_HIDE, SW_MINIMIZE, SW_RESTORE, SW_SHOWNORMAL,
    WM_CAPTURECHANGED, WM_CHAR, WM_CLOSE, WM_DESTROY, WM_DPICHANGED, WM_ERASEBKGND,
    WM_GETMINMAXINFO, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL,
    WM_NCCALCSIZE, WM_NCHITTEST, WM_NCLBUTTONDBLCLK, WM_PAINT, WM_SETCURSOR, WM_SETTINGCHANGE,
    WM_SIZE, WM_SYSCOMMAND, WM_TIMER, WNDCLASSEXW, WS_EX_APPWINDOW, WS_EX_NOREDIRECTIONBITMAP,
    WS_MAXIMIZEBOX, WS_MINIMIZEBOX, WS_OVERLAPPED, WS_THICKFRAME,
};

use crate::app::App;
use crate::config::{
    osd_effective_percent, Config, ConfigStore, PositionPreset, ThemeMode, UpdateChannel,
    UpdateSource, FONT_SIZE_MAX, FONT_SIZE_MIN,
};
use crate::i18n::{t, Lang};
use crate::input::LockKey;
use crate::platform::{
    is_process_elevated, list_monitors, log_line, module_instance, open_url, system_theme_is_light,
    trim_working_set, MonitorDescriptor,
};
use crate::update::UpdateStatus;
use view::{
    title_buttons, Action, Hotspot, Page, SliderKind, ToggleAnim, ViewState, TITLE_H, TOGGLE_COUNT,
    WINDOW_H, WINDOW_W,
};

const CLASS_NAME: PCWSTR = w!("KeyLume.Settings");
const TOAST_TIMER_ID: usize = 1;
const TOGGLE_TIMER_ID: usize = 2;
const UPDATE_TIMER_ID: usize = 3;
const SIDEBAR_TIMER_ID: usize = 4;
const SIDEBAR_ANIM_MS: f32 = 200.0;
const VK_ESCAPE: usize = 0x1B;
const VK_RETURN: usize = 0x0D;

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

    fn paint(
        &mut self,
        state: &ViewState<'_>,
        scale: f32,
        wpx: u32,
        hpx: u32,
    ) -> Result<Vec<Hotspot>, String> {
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

            let hotspots = view::paint_settings(&self.d2d_context, &self.dwrite, state);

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
            Ok(hotspots)
        }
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
}

impl SettingsState {
    fn px_scale(&self) -> f32 {
        self.dpi as f32 / 96.0
    }

    fn current_lang(&self) -> Lang {
        Lang::from_code(&self.store.snapshot().general.language)
    }

    fn paint(&mut self) {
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
        };
        let (w, h) = {
            let s = self.dpi as f32 / 96.0;
            (
                (self.view_w * s).round().max(1.0) as u32,
                (self.view_h * s).round().max(1.0) as u32,
            )
        };
        let scale = self.dpi as f32 / 96.0;
        match gfx.paint(&state, scale, w, h) {
            Ok(hotspots) => self.hotspots = hotspots,
            Err(e) => log_line(&format!("设置窗口绘制失败: {e}")),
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
                log_line(&format!("设置保存失败: {e}"));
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
            log_line(&format!("配置保存失败: {e}"));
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
        self.finish_sidebar_anim();
        self.snap_toggle_targets();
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
        if self.editing_font_size && !matches!(action, Action::FocusFontSize) {
            self.finish_font_size_edit(true);
        }
        if !matches!(
            action,
            Action::ToggleLanguageMenu
                | Action::SelectLanguage(_)
                | Action::ToggleMonitorMenu
                | Action::SelectMonitor(_)
                | Action::TogglePositionMenu
                | Action::SelectPositionPreset(_)
                | Action::ToggleChannelMenu
                | Action::SelectChannel(_)
                | Action::ToggleSourceMenu
                | Action::SelectSource(_)
        ) {
            self.language_open = false;
            self.monitor_open = false;
            self.position_open = false;
            self.channel_open = false;
            self.source_open = false;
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
                self.paint();
            }
            Action::ToggleMonitorMenu => {
                self.monitor_open = !self.monitor_open;
                self.language_open = false;
                self.position_open = false;
                self.channel_open = false;
                self.source_open = false;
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
                self.paint();
            }
            Action::TogglePositionMenu => {
                self.position_open = !self.position_open;
                self.language_open = false;
                self.monitor_open = false;
                self.channel_open = false;
                self.source_open = false;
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
                self.paint();
            }
            Action::ToggleSourceMenu => {
                self.source_open = !self.source_open;
                self.language_open = false;
                self.monitor_open = false;
                self.position_open = false;
                self.channel_open = false;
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
                    log_line(&format!("启动更新安装失败: {e}"));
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

    fn on_mouse_down(&mut self, x: i32, y: i32) {
        unsafe {
            let _ = SetFocus(Some(self.hwnd));
        }
        let (dx, dy) = self.to_dp(x, y);
        let action = self.hit_test(dx, dy).map(|h| h.action);
        if self.editing_font_size && !matches!(action, Some(Action::FocusFontSize)) {
            self.finish_font_size_edit(true);
        }
        self.hover = action;
        let Some(action) = action else {
            self.active_slider = None;
            self.language_open = false;
            self.monitor_open = false;
            self.position_open = false;
            self.channel_open = false;
            self.source_open = false;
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
        if let Some(kind) = self.active_slider {
            self.update_slider(kind, dx);
        } else {
            let hover = self.hit_test(dx, dy).map(|h| h.action);
            if hover != self.hover {
                self.hover = hover;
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
                if in_rect(min_b) || in_rect(max_b) || in_rect(close_b) {
                    return LRESULT(HTCLIENT as isize);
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
                self.toggle_maximize();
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
                let content_bottom =
                    view::page_content_bottom(self.page, self.store.snapshot().general.font_size);
                let max_scroll = (content_bottom + 16.0 - self.view_h).max(0.0);
                if max_scroll > 0.0 {
                    self.scroll_y =
                        (self.scroll_y - delta as f32 / 120.0 * 64.0).clamp(0.0, max_scroll);
                    self.hover = None;
                    self.paint();
                }
                LRESULT(0)
            }
            WM_MOUSELEAVE => {
                self.tracking_mouse = false;
                if self.hover.take().is_some() {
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
                if self.active_slider.take().is_some() {
                    self.persist();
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
                if wparam.0 == VK_RETURN && self.editing_font_size {
                    self.finish_font_size_edit(true);
                    LRESULT(0)
                } else if wparam.0 == VK_ESCAPE {
                    if self.editing_font_size {
                        self.finish_font_size_edit(false);
                    } else {
                        self.hide();
                    }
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
