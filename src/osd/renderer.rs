use std::ffi::c_void;
use std::mem::size_of;
use std::sync::mpsc;
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use windows::core::{w, Interface, BOOL, PCWSTR};
use windows::Foundation::Numerics::Matrix3x2;
use windows::Win32::Foundation::{GetLastError, HANDLE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateDevice, ID2D1Device, ID2D1DeviceContext, D2D1_DEVICE_CONTEXT_OPTIONS_NONE,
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
    DCompositionCreateDevice, IDCompositionDevice, IDCompositionEffectGroup, IDCompositionSurface,
    IDCompositionTarget, IDCompositionVisual,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, DWRITE_FACTORY_TYPE_SHARED,
};
use windows::Win32::Graphics::Dwm::{
    DwmExtendFrameIntoClientArea, DwmSetWindowAttribute, DWMSBT_TRANSIENTWINDOW,
    DWMWA_EXCLUDED_FROM_PEEK, DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_USE_IMMERSIVE_DARK_MODE,
    DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM,
};
use windows::Win32::Graphics::Dxgi::{IDXGIAdapter, IDXGIDevice};
use windows::Win32::Graphics::Gdi::{CreateRoundRectRgn, SetWindowRgn, ValidateRect, HMONITOR};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows::Win32::System::Threading::{
    CancelWaitableTimer, CreateWaitableTimerExW, SetWaitableTimer,
    CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, TIMER_ALL_ACCESS,
};
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, LoadCursorW, PeekMessageW, RegisterClassExW,
    SetWindowPos, ShowWindow, TranslateMessage, CS_HREDRAW, CS_VREDRAW, HWND_TOPMOST, IDC_ARROW,
    MSG, PM_NOREMOVE, PM_REMOVE, QS_ALLINPUT, SWP_NOACTIVATE, SWP_SHOWWINDOW, SW_HIDE,
    SW_SHOWNOACTIVATE, WM_APP, WM_ERASEBKGND, WM_MOUSEACTIVATE, WM_NCHITTEST, WM_PAINT, WM_QUIT,
    WM_SETTINGCHANGE, WNDCLASSEXW, WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    MsgWaitForMultipleObjectsEx, HTTRANSPARENT, MA_NOACTIVATE, MWMO_INPUTAVAILABLE,
};

use crate::config::{Config, ConfigStore, MonitorStrategy, ThemeMode};
use crate::input::LockKey;
use crate::osd::paint::{paint_surface, PaintParams};
use crate::platform::{
    animations_enabled, foreground_window, module_instance, monitor_for_window,
    monitor_from_cursor, monitor_metrics, primary_monitor, system_theme_is_light, trim_working_set,
};

pub const WM_APP_OSD_SHOW: u32 = WM_APP + 10;
pub const WM_APP_OSD_CONFIG: u32 = WM_APP + 11;
pub const WM_APP_OSD_QUIT: u32 = WM_APP + 12;

const CLASS_NAME: PCWSTR = w!("SmartKey.Osd");

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Phase {
    Idle,
    FadeIn,
    Hold,
    FadeOut,
}

#[derive(Clone, Copy)]
struct TargetInfo {
    px_scale: f32,
    width: i32,
    height: i32,
    x: i32,
    y: i32,
}

struct SurfaceSet {
    width: u32,
    height: u32,
    px_scale: f32,
    light: bool,
    surfaces: Vec<IDCompositionSurface>,
}

struct Graphics {
    _d3d_device: ID3D11Device,
    _d3d_context: ID3D11DeviceContext,
    dcomp: IDCompositionDevice,
    _target: IDCompositionTarget,
    root: IDCompositionVisual,
    root_effect: IDCompositionEffectGroup,
    current_visual: IDCompositionVisual,
    current_effect: IDCompositionEffectGroup,
    incoming_visual: IDCompositionVisual,
    incoming_effect: IDCompositionEffectGroup,
    _d2d_device: ID2D1Device,
    d2d_context: ID2D1DeviceContext,
    dwrite: IDWriteFactory,
}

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
    Err(format!("D3D11 设备创建失败: {last_error}"))
}

impl Graphics {
    fn new(hwnd: HWND) -> Result<Self, String> {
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
                .map_err(|e| format!("DComp 创建 root visual 失败: {e}"))?;
            let root_effect = dcomp
                .CreateEffectGroup()
                .map_err(|e| format!("DComp 创建 effect group 失败: {e}"))?;
            root.SetEffect(&root_effect)
                .map_err(|e| format!("设置 root effect 失败: {e}"))?;

            let current_visual = dcomp.CreateVisual().map_err(|e| e.to_string())?;
            let current_effect = dcomp.CreateEffectGroup().map_err(|e| e.to_string())?;
            current_visual
                .SetEffect(&current_effect)
                .map_err(|e| e.to_string())?;
            current_effect.SetOpacity2(1.0).map_err(|e| e.to_string())?;

            let incoming_visual = dcomp.CreateVisual().map_err(|e| e.to_string())?;
            let incoming_effect = dcomp.CreateEffectGroup().map_err(|e| e.to_string())?;
            incoming_visual
                .SetEffect(&incoming_effect)
                .map_err(|e| e.to_string())?;
            incoming_effect
                .SetOpacity2(0.0)
                .map_err(|e| e.to_string())?;

            root.AddVisual(&current_visual, true, None::<&IDCompositionVisual>)
                .map_err(|e| e.to_string())?;
            root.AddVisual(&incoming_visual, true, Some(&current_visual))
                .map_err(|e| e.to_string())?;
            target.SetRoot(&root).map_err(|e| e.to_string())?;
            dcomp.Commit().map_err(|e| e.to_string())?;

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
                root_effect,
                current_visual,
                current_effect,
                incoming_visual,
                incoming_effect,
                _d2d_device: d2d_device,
                d2d_context,
                dwrite,
            })
        }
    }

    fn build_surfaces(
        &self,
        width: u32,
        height: u32,
        px_scale: f32,
        light: bool,
    ) -> Result<SurfaceSet, String> {
        let mut surfaces = Vec::with_capacity(6);
        for key in [LockKey::Caps, LockKey::Num, LockKey::Scroll] {
            for on in [false, true] {
                let surface = unsafe {
                    self.dcomp
                        .CreateSurface(
                            width,
                            height,
                            DXGI_FORMAT_B8G8R8A8_UNORM,
                            DXGI_ALPHA_MODE_PREMULTIPLIED,
                        )
                        .map_err(|e| format!("创建 DComp Surface 失败: {e}"))?
                };
                unsafe {
                    paint_surface(
                        &surface,
                        &self.d2d_context,
                        &self.dwrite,
                        &PaintParams {
                            scale: px_scale,
                            light,
                            key,
                            on,
                        },
                    )?;
                }
                surfaces.push(surface);
            }
        }
        Ok(SurfaceSet {
            width,
            height,
            px_scale,
            light,
            surfaces,
        })
    }

    fn set_current_surface(&self, surface: &IDCompositionSurface) -> Result<(), String> {
        unsafe {
            self.current_visual
                .SetContent(surface)
                .map_err(|e| format!("切换 current surface 失败: {e}"))
        }
    }

    fn set_incoming_surface(&self, surface: &IDCompositionSurface) -> Result<(), String> {
        unsafe {
            self.incoming_visual
                .SetContent(surface)
                .map_err(|e| format!("切换 incoming surface 失败: {e}"))
        }
    }
}

fn state_index(key: LockKey, state: bool) -> usize {
    let k = match key {
        LockKey::Caps => 0,
        LockKey::Num => 1,
        LockKey::Scroll => 2,
    };
    k * 2 + usize::from(state)
}

fn decode_show(payload: usize) -> Option<(LockKey, bool)> {
    let key = match payload / 2 {
        0 => LockKey::Caps,
        1 => LockKey::Num,
        2 => LockKey::Scroll,
        _ => return None,
    };
    Some((key, payload % 2 == 1))
}

fn ease_out_cubic(t: f32) -> f32 {
    let inv = 1.0 - t;
    1.0 - inv * inv * inv
}

fn ease_in(t: f32) -> f32 {
    t * t
}

fn resolve_theme(cfg: &Config) -> bool {
    match cfg.osd.theme {
        ThemeMode::System => system_theme_is_light(),
        ThemeMode::Dark => false,
        ThemeMode::Light => true,
    }
}

fn compute_target(cfg: &Config, foreground: HWND) -> TargetInfo {
    let hmonitor: HMONITOR = match cfg.osd.monitor {
        MonitorStrategy::Foreground => monitor_for_window(foreground),
        MonitorStrategy::Primary => primary_monitor(),
        MonitorStrategy::Cursor => monitor_from_cursor(),
    };
    let metrics = monitor_metrics(hmonitor);
    let dpi = metrics.dpi;
    let dpi_scale = dpi as f32 / 96.0;
    let px_scale = dpi_scale * cfg.osd.scale;
    let width = (180.0 * px_scale).round().max(1.0) as i32;
    let height = (140.0 * px_scale).round().max(1.0) as i32;
    let work = metrics.work;
    let x = work.left + (work.right - work.left - width) / 2;
    let offset = (cfg.osd.offset_bottom_dp as f32 * dpi_scale).round() as i32;
    let y = (work.bottom - offset - height).max(work.top);
    TargetInfo {
        px_scale,
        width,
        height,
        x,
        y,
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
        let backdrop = DWMSBT_TRANSIENTWINDOW;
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
        let excluded = BOOL::from(true);
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_EXCLUDED_FROM_PEEK,
            &excluded as *const BOOL as *const c_void,
            size_of::<BOOL>() as u32,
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

fn apply_window_region(hwnd: HWND, width: i32, height: i32, px_scale: f32) {
    unsafe {
        let diameter = (24.0 * px_scale * 2.0).round().max(1.0) as i32;
        let region = CreateRoundRectRgn(0, 0, width + 1, height + 1, diameter, diameter);
        if !region.0.is_null() {
            SetWindowRgn(hwnd, Some(region), true);
        }
    }
}

unsafe extern "system" fn osd_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            let _ = ValidateRect(Some(hwnd), None);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

struct RenderThread {
    store: Arc<ConfigStore>,
    hwnd: HWND,
    graphics: Graphics,
    timer: HANDLE,
    timer_armed: bool,
    phase: Phase,
    surfaces: Option<SurfaceSet>,
    current: Option<(LockKey, bool)>,
    incoming: Option<(LockKey, bool)>,
    cross_start: Option<Instant>,
    fade_start: Instant,
    fade_from: f32,
    hold_deadline: Instant,
    last_alpha: f32,
    last_scale: f32,
    last_cfg_opacity: f32,
    last_foreground: HWND,
    reduced_motion: bool,
    current_light: bool,
    current_width: i32,
    current_height: i32,
    current_px_scale: f32,
}

impl RenderThread {
    fn new(store: Arc<ConfigStore>) -> Result<Self, String> {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        let hinstance = module_instance();
        let hwnd = create_osd_window(hinstance)?;
        let light = resolve_theme(&store.snapshot());
        configure_dwm(hwnd, light);

        let graphics = Graphics::new(hwnd)?;
        let timer = unsafe {
            CreateWaitableTimerExW(
                None,
                None,
                CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                TIMER_ALL_ACCESS.0,
            )
            .map_err(|e| format!("创建高精度计时器失败: {e}"))?
        };

        // Make sure the thread message queue exists before the core thread
        // starts posting messages to our window.
        let mut msg = MSG::default();
        unsafe {
            let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
        }

        let now = Instant::now();
        let mut render = Self {
            store,
            hwnd,
            graphics,
            timer,
            timer_armed: false,
            phase: Phase::Idle,
            surfaces: None,
            current: None,
            incoming: None,
            cross_start: None,
            fade_start: now,
            fade_from: 0.0,
            hold_deadline: now,
            last_alpha: 0.0,
            last_scale: 1.0,
            last_cfg_opacity: 0.92,
            last_foreground: HWND::default(),
            reduced_motion: false,
            current_light: light,
            current_width: 180,
            current_height: 140,
            current_px_scale: 1.0,
        };
        // Pre-render the six lock-key states once so the first key press can
        // present a frame immediately.
        let cfg = render.store.snapshot();
        let target = compute_target(&cfg, foreground_window());
        let target_light = resolve_theme(&cfg);
        if let Err(e) = render.ensure_surfaces(&target, target_light) {
            log_error(&format!("OSD 表面预热失败: {e}"));
        }
        Ok(render)
    }

    fn arm_timer(&mut self) {
        if self.timer_armed {
            return;
        }
        unsafe {
            let due: i64 = -1;
            match SetWaitableTimer(self.timer, &due, 16, None, None, false) {
                Ok(()) => self.timer_armed = true,
                Err(e) => log_error(&format!("SetWaitableTimer 失败: {e}")),
            }
        }
    }

    fn disarm_timer(&mut self) {
        if !self.timer_armed {
            return;
        }
        unsafe {
            let _ = CancelWaitableTimer(self.timer);
        }
        self.timer_armed = false;
    }

    fn ensure_surfaces(&mut self, target: &TargetInfo, light: bool) -> Result<(), String> {
        let needs_rebuild = match &self.surfaces {
            Some(set) => {
                set.width != target.width as u32
                    || set.height != target.height as u32
                    || (set.px_scale - target.px_scale).abs() > 0.001
                    || set.light != light
            }
            None => true,
        };
        if needs_rebuild {
            let set = self.graphics.build_surfaces(
                target.width as u32,
                target.height as u32,
                target.px_scale,
                light,
            )?;
            self.surfaces = Some(set);
            if let Some(set) = &self.surfaces {
                if let Some((key, on)) = self.current {
                    let idx = state_index(key, on);
                    let _ = self.graphics.set_current_surface(&set.surfaces[idx]);
                }
                if let Some((key, on)) = self.incoming {
                    let idx = state_index(key, on);
                    let _ = self.graphics.set_incoming_surface(&set.surfaces[idx]);
                }
            }
        }
        if light != self.current_light {
            configure_dwm(self.hwnd, light);
            self.current_light = light;
        }
        if target.width != self.current_width
            || target.height != self.current_height
            || (target.px_scale - self.current_px_scale).abs() > 0.001
        {
            self.current_width = target.width;
            self.current_height = target.height;
            self.current_px_scale = target.px_scale;
            apply_window_region(self.hwnd, target.width, target.height, target.px_scale);
        }
        Ok(())
    }

    fn apply_root(&mut self, alpha: f32, scale: f32, cfg_opacity: f32) {
        let opacity = (alpha * cfg_opacity).clamp(0.0, 1.0);
        let s = if self.reduced_motion { 1.0 } else { scale };
        let cx = self.current_width as f32 / 2.0;
        let cy = self.current_height as f32 / 2.0;
        let matrix = Matrix3x2 {
            m11: s,
            m12: 0.0,
            m21: 0.0,
            m22: s,
            m31: cx * (1.0 - s),
            m32: cy * (1.0 - s),
        };
        unsafe {
            if let Err(e) = self.graphics.root_effect.SetOpacity2(opacity) {
                log_error(&format!("SetOpacity2 失败: {e}"));
            }
            if let Err(e) = self.graphics.root.SetTransform2(&matrix) {
                log_error(&format!("SetTransform2 失败: {e}"));
            }
            if let Err(e) = self.graphics.dcomp.Commit() {
                log_error(&format!("DComp Commit 失败: {e}"));
            }
        }
        self.last_alpha = alpha;
        self.last_scale = s;
        self.last_cfg_opacity = cfg_opacity;
    }

    fn finish_crossfade(&mut self) {
        if let Some(incoming) = self.incoming.take() {
            if let Some(set) = &self.surfaces {
                let idx = state_index(incoming.0, incoming.1);
                let _ = self.graphics.set_current_surface(&set.surfaces[idx]);
            }
            self.current = Some(incoming);
        }
        self.cross_start = None;
        unsafe {
            let _ = self.graphics.current_effect.SetOpacity2(1.0);
            let _ = self.graphics.incoming_effect.SetOpacity2(0.0);
        }
    }

    fn handle_show(&mut self, payload: usize, foreground: HWND) {
        let Some((key, on)) = decode_show(payload) else {
            return;
        };
        let cfg = self.store.snapshot();
        if !cfg.osd.enabled {
            return;
        }
        let key_enabled = match key {
            LockKey::Caps => cfg.osd.keys.caps_lock,
            LockKey::Num => cfg.osd.keys.num_lock,
            LockKey::Scroll => cfg.osd.keys.scroll_lock,
        };
        if !key_enabled {
            return;
        }
        let target = compute_target(&cfg, foreground);
        let light = resolve_theme(&cfg);
        let reduced = !animations_enabled();
        if let Err(e) = self.ensure_surfaces(&target, light) {
            log_error(&format!("OSD 表面准备失败: {e}"));
            return;
        }
        self.reduced_motion = reduced;
        self.last_foreground = foreground;
        self.last_cfg_opacity = cfg.osd.opacity;
        let now = Instant::now();
        let duration = Duration::from_millis(cfg.osd.duration_ms as u64);
        let idx = state_index(key, on);

        match self.phase {
            Phase::Idle => {
                if let Some(set) = &self.surfaces {
                    if let Err(e) = self.graphics.set_current_surface(&set.surfaces[idx]) {
                        log_error(&format!("set_current_surface 失败: {e}"));
                    }
                }
                unsafe {
                    let _ = self.graphics.current_effect.SetOpacity2(1.0);
                    let _ = self.graphics.incoming_effect.SetOpacity2(0.0);
                }
                self.current = Some((key, on));
                self.incoming = None;
                self.cross_start = None;
                self.fade_from = 0.0;
                self.fade_start = now;
                self.hold_deadline = now + duration;
                self.phase = Phase::FadeIn;
                self.apply_root(0.0, if reduced { 1.0 } else { 0.94 }, cfg.osd.opacity);
                unsafe {
                    let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
                    let _ = SetWindowPos(
                        self.hwnd,
                        Some(HWND_TOPMOST),
                        target.x,
                        target.y,
                        target.width,
                        target.height,
                        SWP_NOACTIVATE | SWP_SHOWWINDOW,
                    );
                }
                self.arm_timer();
            }
            Phase::FadeOut => {
                if let Some(set) = &self.surfaces {
                    let _ = self.graphics.set_current_surface(&set.surfaces[idx]);
                }
                unsafe {
                    let _ = self.graphics.current_effect.SetOpacity2(1.0);
                    let _ = self.graphics.incoming_effect.SetOpacity2(0.0);
                }
                self.current = Some((key, on));
                self.incoming = None;
                self.cross_start = None;
                self.fade_from = self.last_alpha.clamp(0.0, 1.0);
                self.fade_start = now;
                self.hold_deadline = now + duration;
                self.phase = Phase::FadeIn;
                unsafe {
                    let _ = SetWindowPos(
                        self.hwnd,
                        Some(HWND_TOPMOST),
                        target.x,
                        target.y,
                        target.width,
                        target.height,
                        SWP_NOACTIVATE,
                    );
                }
                self.arm_timer();
            }
            Phase::FadeIn | Phase::Hold => {
                self.hold_deadline = now + duration;
                unsafe {
                    let _ = SetWindowPos(
                        self.hwnd,
                        Some(HWND_TOPMOST),
                        target.x,
                        target.y,
                        target.width,
                        target.height,
                        SWP_NOACTIVATE,
                    );
                }
                if self.current != Some((key, on)) {
                    if self.cross_start.is_some() {
                        self.finish_crossfade();
                    }
                    if let Some(set) = &self.surfaces {
                        let _ = self.graphics.set_incoming_surface(&set.surfaces[idx]);
                    }
                    unsafe {
                        let _ = self.graphics.incoming_effect.SetOpacity2(0.0);
                    }
                    self.incoming = Some((key, on));
                    self.cross_start = Some(now);
                }
            }
        }
    }

    fn handle_config_changed(&mut self) {
        let cfg = self.store.snapshot();
        let light = resolve_theme(&cfg);
        if self.phase == Phase::Idle {
            if let Some(set) = &self.surfaces {
                if set.light != light {
                    // Surfaces will be rebuilt on next show.
                }
            }
            return;
        }
        let target = compute_target(&cfg, self.last_foreground);
        if let Err(e) = self.ensure_surfaces(&target, light) {
            log_error(&format!("OSD 配置刷新失败: {e}"));
            return;
        }
        self.last_cfg_opacity = cfg.osd.opacity;
        unsafe {
            let _ = SetWindowPos(
                self.hwnd,
                Some(HWND_TOPMOST),
                target.x,
                target.y,
                target.width,
                target.height,
                SWP_NOACTIVATE,
            );
        }
        self.apply_root(self.last_alpha, self.last_scale, cfg.osd.opacity);
    }

    fn tick(&mut self, now: Instant) {
        if self.phase == Phase::Idle {
            self.disarm_timer();
            return;
        }
        let fade_in_ms = if self.reduced_motion { 100.0 } else { 120.0 };
        let fade_out_ms = if self.reduced_motion { 100.0 } else { 180.0 };

        if self.phase == Phase::Hold && now >= self.hold_deadline {
            self.phase = Phase::FadeOut;
            self.fade_start = self.hold_deadline;
            self.fade_from = 1.0;
        }

        let mut alpha = self.last_alpha;
        let mut scale = self.last_scale;

        match self.phase {
            Phase::FadeIn => {
                let t = ((now.saturating_duration_since(self.fade_start).as_secs_f32() * 1000.0)
                    / fade_in_ms)
                    .clamp(0.0, 1.0);
                if t >= 1.0 {
                    alpha = 1.0;
                    scale = 1.0;
                    self.phase = Phase::Hold;
                } else {
                    let e = ease_out_cubic(t);
                    alpha = self.fade_from + (1.0 - self.fade_from) * e;
                    scale = if self.reduced_motion {
                        1.0
                    } else {
                        0.94 + 0.06 * e
                    };
                }
            }
            Phase::Hold => {
                alpha = 1.0;
                scale = 1.0;
            }
            Phase::FadeOut => {
                let t = ((now.saturating_duration_since(self.fade_start).as_secs_f32() * 1000.0)
                    / fade_out_ms)
                    .clamp(0.0, 1.0);
                if t >= 1.0 {
                    self.apply_root(0.0, 1.0, self.last_cfg_opacity);
                    unsafe {
                        let _ = ShowWindow(self.hwnd, SW_HIDE);
                    }
                    self.phase = Phase::Idle;
                    self.current = None;
                    self.incoming = None;
                    self.cross_start = None;
                    self.last_alpha = 0.0;
                    self.last_scale = 1.0;
                    self.disarm_timer();
                    trim_working_set();
                    return;
                } else {
                    alpha = self.fade_from * (1.0 - ease_in(t));
                    scale = 1.0;
                }
            }
            Phase::Idle => {}
        }

        if let Some(start) = self.cross_start {
            let t = ((now.saturating_duration_since(start).as_secs_f32() * 1000.0) / 80.0)
                .clamp(0.0, 1.0);
            let e = ease_out_cubic(t);
            unsafe {
                let _ = self.graphics.current_effect.SetOpacity2(1.0 - e);
                let _ = self.graphics.incoming_effect.SetOpacity2(e);
            }
            if t >= 1.0 {
                self.finish_crossfade();
            }
        }

        self.apply_root(alpha, scale, self.last_cfg_opacity);
    }

    fn run(&mut self) {
        loop {
            let handles = if self.timer_armed {
                vec![self.timer]
            } else {
                Vec::new()
            };
            let wait = unsafe {
                MsgWaitForMultipleObjectsEx(
                    if handles.is_empty() {
                        None
                    } else {
                        Some(handles.as_slice())
                    },
                    u32::MAX,
                    QS_ALLINPUT,
                    MWMO_INPUTAVAILABLE,
                )
            };

            if !handles.is_empty() && wait == windows::Win32::Foundation::WAIT_OBJECT_0 {
                self.tick(Instant::now());
                continue;
            }

            let mut msg = MSG::default();
            let mut saw_quit = false;
            unsafe {
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    if msg.message == WM_QUIT {
                        saw_quit = true;
                        break;
                    }
                    if msg.hwnd == self.hwnd {
                        match msg.message {
                            WM_APP_OSD_SHOW => {
                                self.handle_show(msg.wParam.0, HWND(msg.lParam.0 as *mut c_void));
                                continue;
                            }
                            WM_APP_OSD_CONFIG => {
                                self.handle_config_changed();
                                continue;
                            }
                            WM_APP_OSD_QUIT => {
                                saw_quit = true;
                                break;
                            }
                            WM_SETTINGCHANGE => {
                                self.handle_config_changed();
                                continue;
                            }
                            _ => {}
                        }
                    }
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
            if saw_quit {
                self.disarm_timer();
                unsafe {
                    let _ = ShowWindow(self.hwnd, SW_HIDE);
                }
                return;
            }
        }
    }
}

fn create_osd_window(hinstance: windows::Win32::Foundation::HINSTANCE) -> Result<HWND, String> {
    unsafe {
        let cursor = LoadCursorW(None, IDC_ARROW).unwrap_or_default();
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(osd_wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinstance,
            hIcon: windows::Win32::UI::WindowsAndMessaging::HICON::default(),
            hCursor: cursor,
            hbrBackground: windows::Win32::Graphics::Gdi::HBRUSH(std::ptr::null_mut()),
            lpszMenuName: PCWSTR::null(),
            lpszClassName: CLASS_NAME,
            hIconSm: windows::Win32::UI::WindowsAndMessaging::HICON::default(),
        };
        let atom = RegisterClassExW(&wc);
        if atom == 0 {
            let err = GetLastError();
            if err != windows::Win32::Foundation::ERROR_CLASS_ALREADY_EXISTS {
                return Err(format!("注册 OSD 窗口类失败 (错误 {})", err.0));
            }
        }
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW
                | WS_EX_TOPMOST
                | WS_EX_NOACTIVATE
                | WS_EX_TRANSPARENT
                | WS_EX_NOREDIRECTIONBITMAP,
            CLASS_NAME,
            w!("SmartKey OSD"),
            WS_POPUP,
            0,
            0,
            180,
            140,
            None,
            None,
            Some(hinstance),
            None,
        )
        .map_err(|e| format!("创建 OSD 窗口失败: {e}"))?;
        apply_window_region(hwnd, 180, 140, 1.0);
        Ok(hwnd)
    }
}

fn log_error(message: &str) {
    crate::platform::log_line(message);
}

pub struct RenderHandle {
    hwnd: isize,
    join: Option<JoinHandle<()>>,
}

impl RenderHandle {
    pub fn show(&self, key: LockKey, state: bool, foreground: HWND) {
        let payload = state_index(key, state);
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(
                Some(HWND(self.hwnd as *mut c_void)),
                WM_APP_OSD_SHOW,
                WPARAM(payload),
                LPARAM(foreground.0 as isize),
            );
        }
    }

    pub fn notify_config(&self) {
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(
                Some(HWND(self.hwnd as *mut c_void)),
                WM_APP_OSD_CONFIG,
                WPARAM(0),
                LPARAM(0),
            );
        }
    }

    pub fn quit(&mut self) {
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(
                Some(HWND(self.hwnd as *mut c_void)),
                WM_APP_OSD_QUIT,
                WPARAM(0),
                LPARAM(0),
            );
        }
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

impl Drop for RenderHandle {
    fn drop(&mut self) {
        if self.join.is_some() {
            self.quit();
        }
    }
}

pub fn spawn_render_thread(store: Arc<ConfigStore>) -> Result<RenderHandle, String> {
    let (tx, rx) = mpsc::channel::<Result<isize, String>>();
    let join = thread::Builder::new()
        .name("SmartKey.Render".to_string())
        .spawn(move || match RenderThread::new(store) {
            Ok(mut renderer) => {
                let hwnd = renderer.hwnd.0 as isize;
                let _ = tx.send(Ok(hwnd));
                renderer.run();
            }
            Err(e) => {
                let _ = tx.send(Err(e));
            }
        })
        .map_err(|e| format!("启动渲染线程失败: {e}"))?;

    let hwnd = rx
        .recv_timeout(Duration::from_secs(8))
        .map_err(|_| "渲染线程初始化超时".to_string())??;
    Ok(RenderHandle {
        hwnd,
        join: Some(join),
    })
}

pub struct RenderConfigSnapshot {
    pub monitor: MonitorStrategy,
}
