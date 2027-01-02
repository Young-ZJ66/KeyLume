use std::ffi::c_void;
use std::mem::{size_of, ManuallyDrop};
use std::sync::mpsc;
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use windows::core::{w, Interface, BOOL, PCWSTR};
use windows::Foundation::Numerics::Matrix3x2;
use windows::Win32::Foundation::{
    GetLastError, HANDLE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT, D2D_RECT_F, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateDevice, ID2D1Bitmap1, ID2D1Device, ID2D1DeviceContext, ID2D1Image,
    D2D1_BITMAP_OPTIONS_CANNOT_DRAW, D2D1_BITMAP_OPTIONS_NONE, D2D1_BITMAP_OPTIONS_TARGET,
    D2D1_BITMAP_PROPERTIES1, D2D1_DEVICE_CONTEXT_OPTIONS_NONE, D2D1_INTERPOLATION_MODE_LINEAR,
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
    DCompositionCreateDevice, IDCompositionDevice, IDCompositionEffectGroup, IDCompositionSurface,
    IDCompositionTarget, IDCompositionVisual,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, DWRITE_FACTORY_TYPE_SHARED,
};
use windows::Win32::Graphics::Dwm::{
    DwmGetWindowAttribute, DwmSetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXCLUDED_FROM_PEEK,
    DWMWA_EXTENDED_FRAME_BOUNDS,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM,
};
use windows::Win32::Graphics::Dxgi::{IDXGIAdapter, IDXGIDevice, IDXGISurface};
use windows::Win32::Graphics::Gdi::{CreateRoundRectRgn, SetWindowRgn, ValidateRect, HMONITOR};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
use windows::Win32::System::Threading::{
    CancelWaitableTimer, CreateWaitableTimerExW, GetCurrentProcessId, SetWaitableTimer,
    CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, TIMER_ALL_ACCESS,
};
use windows::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW, HIGHCONTRASTW_FLAGS};
use windows::Win32::UI::Shell::{SHQueryUserNotificationState, QUNS_RUNNING_D3D_FULL_SCREEN};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetClassNameW, GetCursorPos, GetShellWindow,
    GetSystemMetrics, GetTopWindow, GetWindow, GetWindowRect, GetWindowThreadProcessId, IsIconic,
    IsWindowVisible, LoadCursorW, PeekMessageW, RegisterClassExW, SetWindowPos, ShowWindow,
    SystemParametersInfoW, TranslateMessage, CS_HREDRAW, CS_VREDRAW, GW_HWNDNEXT, GW_HWNDPREV,
    HWND_TOPMOST, IDC_ARROW, MSG, PM_NOREMOVE, PM_REMOVE, QS_ALLINPUT, SM_REMOTESESSION,
    SPI_GETHIGHCONTRAST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW,
    SW_HIDE, SW_SHOWNOACTIVATE, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, WM_APP, WM_DISPLAYCHANGE,
    WM_DPICHANGED, WM_ERASEBKGND, WM_MOUSEACTIVATE, WM_NCHITTEST, WM_PAINT, WM_QUIT,
    WM_SETTINGCHANGE, WM_THEMECHANGED, WNDCLASSEXW, WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    MsgWaitForMultipleObjectsEx, HTTRANSPARENT, MA_NOACTIVATE, MWMO_INPUTAVAILABLE,
};

use crate::config::{Config, ConfigStore, ThemeMode};
use crate::i18n::Lang;
use crate::input::LockKey;
use crate::osd::glass::render_backdrop;
use crate::osd::host_glass::{create_glass_window, HostBackdrop};
use crate::osd::magnifier::MagnifierHost;
use crate::osd::paint::{
    paint_surface, surface_dims, PaintParams, SHADOW_PAD_TOP_DP, SHADOW_PAD_X_DP,
};
use crate::osd::refract::{
    choose_dark_ink_tracked, visible_window_rect, CaptureRegion, RefractionCapture,
    RefractionPipeline, DEFAULT_LIGHT_DIR,
};
use crate::platform::{
    foreground_window, module_instance, monitor_for_selection, monitor_metrics,
    system_theme_is_light, trim_working_set,
};

pub const WM_APP_OSD_SHOW: u32 = WM_APP + 10;
pub const WM_APP_OSD_CONFIG: u32 = WM_APP + 11;
pub const WM_APP_OSD_QUIT: u32 = WM_APP + 12;

const CLASS_NAME: PCWSTR = w!("KeyLume.Osd");
/// Undocumented DWM composition attribute that excludes a window from DXGI
/// Desktop Duplication only, while keeping it visible to GDI/WGC capture.
const WCA_EXCLUDED_FROM_DDA: u32 = 24;

#[repr(C)]
struct WindowCompositionAttribData {
    attrib: u32,
    pv_data: *mut c_void,
    cb_data: usize,
}

/// Excludes a window from our own DXGI Desktop Duplication input without
/// hiding it from ordinary screenshots/recordings. Display affinity alone is
/// ignored for these DirectComposition no-redirection windows by DDA.
fn exclude_window_from_dda(hwnd: HWND) -> bool {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetModuleHandleW(module_name: *const u16) -> *mut c_void;
        fn GetProcAddress(module: *mut c_void, proc_name: *const u8) -> *mut c_void;
    }
    type SetWindowCompositionAttributeFn =
        unsafe extern "system" fn(HWND, *mut WindowCompositionAttribData) -> BOOL;
    // The export exists in user32.dll but is absent from the SDK import
    // library, so resolve it dynamically.
    let module = unsafe { GetModuleHandleW(w!("user32.dll").0) };
    if module.is_null() {
        return false;
    }
    let proc = unsafe {
        GetProcAddress(
            module,
            c"SetWindowCompositionAttribute".as_ptr().cast::<u8>(),
        )
    };
    if proc.is_null() {
        return false;
    }
    let set_window_composition_attribute: SetWindowCompositionAttributeFn =
        unsafe { std::mem::transmute::<*mut c_void, SetWindowCompositionAttributeFn>(proc) };
    let mut enabled = BOOL(1);
    let mut data = WindowCompositionAttribData {
        attrib: WCA_EXCLUDED_FROM_DDA,
        pv_data: &mut enabled as *mut BOOL as *mut c_void,
        cb_data: size_of::<BOOL>(),
    };
    unsafe { set_window_composition_attribute(hwnd, &mut data).as_bool() }
}

const REFRACTION_FADE_MS: f32 = 140.0;
const FADE_IN_MS: f32 = 190.0;
const FADE_OUT_MS: f32 = 170.0;
/// The OSD enters from a compact horizontal droplet and blooms vertically.
const DROPLET_SCALE_X: f32 = 0.56;
const DROPLET_SCALE_Y: f32 = 0.22;
/// Under-damped spring used for the entrance bloom and key-change pulse.
const ENTER_SPRING_MS: f32 = 520.0;
const ENTER_OMEGA_X: f32 = 24.0;
const ENTER_ZETA_X: f32 = 0.62;
const ENTER_OMEGA_Y: f32 = 22.0;
const ENTER_ZETA_Y: f32 = 0.72;
const PULSE_MS: f32 = 420.0;
const PULSE_OMEGA_X: f32 = 28.0;
const PULSE_ZETA_X: f32 = 0.58;
const PULSE_OMEGA_Y: f32 = 26.0;
const PULSE_ZETA_Y: f32 = 0.60;
const PULSE_AMP_X: f32 = 0.042;
const PULSE_AMP_Y: f32 = 0.052;
/// One diagonal specular sweep while the card morphs.
const SWEEP_MS: f32 = 640.0;
/// Crossfade between two key states.
const CROSSFADE_MS: f32 = 130.0;
/// Minimum interval between specular-only redraws while no new frame arrives.
const SPEC_REDRAW_MS: u64 = 8;
const POINTER_LIGHT_BLEND: f32 = 0.55;
const POINTER_LIGHT_RANGE_DP: f32 = 260.0;
/// Spring-damper constants for the pointer-following key light. The light
/// trails the pointer briefly like a heavy liquid and settles without wobble.
const POINTER_LIGHT_OMEGA: f32 = 17.0;
const POINTER_LIGHT_ZETA: f32 = 0.72;
/// While clear glass is visible the backdrop is re-probed at this interval so
/// the ink polarity can follow scene changes with hysteresis.
const INK_PROBE_INTERVAL: Duration = Duration::from_millis(250);
/// High-resolution timer period used only while the OSD is animating.
const ANIMATION_TICK_MS: u32 = 6;
/// Polling period for DXGI Desktop Duplication while holding (it exposes no
/// waitable frame event). Kept well below a 165 Hz refresh interval so a new
/// desktop frame is picked up with minimal quantization delay.
const DESKTOP_POLL_MS: u32 = 2;
/// Slow poll used once the desktop has been static for a while. The first new
/// frame (or any animation) immediately switches back to the 2 ms cadence.
const DESKTOP_IDLE_POLL_MS: u32 = 16;
const DESKTOP_FRESH_GRACE_MS: u64 = 48;
/// Safety refresh for the selective DDA exclusion attribute. The attribute is
/// re-applied immediately when the window directly above changes; this bound
/// only covers any DWM state that changes without a z-order transition.
const DDA_REFRESH_INTERVAL: Duration = Duration::from_millis(750);
/// How often a visible OSD checks for an exclusive-fullscreen application.
const FULLSCREEN_CHECK_INTERVAL: Duration = Duration::from_millis(250);
/// Grace period for the first captured frame before falling back to window capture.
const FIRST_FRAME_TIMEOUT_MS: u64 = 450;

#[derive(Clone, Copy, PartialEq, Eq)]
struct RefractionKey {
    window: HWND,
    monitor: isize,
    desktop: bool,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    offset_x: u32,
    offset_y: u32,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Phase {
    Idle,
    FadeIn,
    Hold,
    FadeOut,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum TimerMode {
    Disarmed,
    /// Periodic 6 ms wake-ups while an entrance/exit/crossfade animation runs.
    Animate,
    /// One-shot wake-up for the hold deadline or first-frame timeout.
    Deadline(Instant),
    /// Periodic wake-ups to poll DXGI Desktop Duplication while holding. The
    /// period adapts between low-latency and static-desktop cadences.
    Poll(u32),
}

#[derive(Clone, Copy)]
struct PointerLight {
    dir: [f32; 2],
    velocity: [f32; 2],
    energy: f32,
}

impl PointerLight {
    fn new() -> Self {
        Self {
            dir: DEFAULT_LIGHT_DIR,
            velocity: [0.0, 0.0],
            energy: 0.0,
        }
    }

    /// Snaps the key light to the pointer direction without lag, used when the
    /// card first appears so the entrance highlight is anchored immediately.
    fn prime(&mut self, target: &TargetInfo) -> [f32; 2] {
        self.dir = normalize_dir(pointer_light_desired(target));
        self.velocity = [0.0, 0.0];
        self.energy = 0.0;
        self.dir
    }

    /// Advances a damped spring toward the pointer direction. The key light
    /// trails quick pointer moves like a heavy liquid and settles smoothly.
    fn advance(&mut self, target: &TargetInfo, dt_ms: f32) -> [f32; 2] {
        self.advance_toward(pointer_light_desired(target), dt_ms)
    }

    fn advance_toward(&mut self, desired: [f32; 2], dt_ms: f32) -> [f32; 2] {
        let desired = normalize_dir(desired);
        let dt = (dt_ms / 1000.0).clamp(0.0, 0.05);
        let omega = POINTER_LIGHT_OMEGA;
        let zeta = POINTER_LIGHT_ZETA;
        for i in 0..2 {
            let accel =
                omega * omega * (desired[i] - self.dir[i]) - 2.0 * zeta * omega * self.velocity[i];
            self.velocity[i] += accel * dt;
            self.dir[i] += self.velocity[i] * dt;
        }
        let len = (self.dir[0] * self.dir[0] + self.dir[1] * self.dir[1]).sqrt();
        if len > 0.001 {
            self.dir = [self.dir[0] / len, self.dir[1] / len];
        } else {
            self.dir = DEFAULT_LIGHT_DIR;
            self.velocity = [0.0, 0.0];
        }
        // Pointer speed drives the specular highlight: quick moves brighten
        // the glass rim, then the energy releases smoothly once the pointer
        // settles instead of snapping off.
        let speed =
            (self.velocity[0] * self.velocity[0] + self.velocity[1] * self.velocity[1]).sqrt();
        let target = (speed / 1.8).clamp(0.0, 1.0);
        let rate = if target > self.energy { 18.0 } else { 6.0 };
        let blend = 1.0 - (-rate * dt).exp();
        self.energy += (target - self.energy) * blend;
        self.dir
    }

    fn energy(&self) -> f32 {
        self.energy
    }
}

fn normalize_dir(v: [f32; 2]) -> [f32; 2] {
    let len = (v[0] * v[0] + v[1] * v[1]).sqrt();
    if len > 0.001 {
        [v[0] / len, v[1] / len]
    } else {
        DEFAULT_LIGHT_DIR
    }
}

#[derive(Clone, Copy, PartialEq)]
struct TargetInfo {
    px_scale: f32,
    width: i32,
    height: i32,
    x: i32,
    y: i32,
    monitor: HMONITOR,
}

struct SurfaceSet {
    width: u32,
    height: u32,
    px_scale: f32,
    lang: Lang,
    surfaces: Vec<IDCompositionSurface>,
}

struct Graphics {
    d3d_device: ID3D11Device,
    d3d_context: ID3D11DeviceContext,
    dcomp: IDCompositionDevice,
    _target: IDCompositionTarget,
    root: IDCompositionVisual,
    root_effect: IDCompositionEffectGroup,
    backdrop_visual: IDCompositionVisual,
    backdrop_surface: Option<IDCompositionSurface>,
    backdrop_dims: (u32, u32),
    refract_visual: IDCompositionVisual,
    refract_effect: IDCompositionEffectGroup,
    refract_surface: Option<IDCompositionSurface>,
    refract_dims: (u32, u32),
    refract_pipeline: Option<RefractionPipeline>,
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
                Ok(_) => {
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

            let backdrop_visual = dcomp.CreateVisual().map_err(|e| e.to_string())?;

            let refract_visual = dcomp.CreateVisual().map_err(|e| e.to_string())?;
            let refract_effect = dcomp.CreateEffectGroup().map_err(|e| e.to_string())?;
            refract_visual
                .SetEffect(&refract_effect)
                .map_err(|e| e.to_string())?;
            refract_effect.SetOpacity2(0.0).map_err(|e| e.to_string())?;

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

            root.AddVisual(&backdrop_visual, true, None::<&IDCompositionVisual>)
                .map_err(|e| e.to_string())?;
            root.AddVisual(&refract_visual, true, Some(&backdrop_visual))
                .map_err(|e| e.to_string())?;
            root.AddVisual(&current_visual, true, Some(&refract_visual))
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
                d3d_device,
                d3d_context,
                dcomp,
                _target: target,
                root,
                root_effect,
                backdrop_visual,
                backdrop_surface: None,
                backdrop_dims: (0, 0),
                refract_visual,
                refract_effect,
                refract_surface: None,
                refract_dims: (0, 0),
                refract_pipeline: None,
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
        lang: Lang,
    ) -> Result<SurfaceSet, String> {
        // Both ink polarities are prepared once. Selection happens by swapping
        // a DComp surface without paying a D2D repaint mid-animation.
        let mut surfaces = Vec::with_capacity(12);
        for light in [true, false] {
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
                                lang,
                            },
                        )
                        .map_err(|e| format!("绘制 {key:?} on={on} 失败: {e}"))?;
                    }
                    surfaces.push(surface);
                }
            }
        }
        Ok(SurfaceSet {
            width,
            height,
            px_scale,
            lang,
            surfaces,
        })
    }

    fn update_backdrop(&mut self, width: u32, height: u32, pixels: &[u8]) -> Result<(), String> {
        unsafe {
            if self.backdrop_dims != (width, height) || self.backdrop_surface.is_none() {
                let surface = self
                    .dcomp
                    .CreateSurface(
                        width,
                        height,
                        DXGI_FORMAT_B8G8R8A8_UNORM,
                        DXGI_ALPHA_MODE_PREMULTIPLIED,
                    )
                    .map_err(|e| format!("创建背景 Surface 失败: {e}"))?;
                self.backdrop_visual
                    .SetContent(&surface)
                    .map_err(|e| format!("设置背景内容失败: {e}"))?;
                self.backdrop_surface = Some(surface);
                self.backdrop_dims = (width, height);
            }
            let Some(surface) = self.backdrop_surface.clone() else {
                return Err("背景 Surface 缺失".to_string());
            };
            let mut offset = windows::Win32::Foundation::POINT::default();
            let dxgi_surface: IDXGISurface = surface
                .BeginDraw(None, &mut offset)
                .map_err(|e| format!("背景 BeginDraw 失败: {e}"))?;
            let target_props = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.0,
                dpiY: 96.0,
                bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
                colorContext: ManuallyDrop::new(None),
            };
            let target_bitmap: ID2D1Bitmap1 = self
                .d2d_context
                .CreateBitmapFromDxgiSurface(&dxgi_surface, Some(&target_props))
                .map_err(|e| format!("创建背景目标位图失败: {e}"))?;
            let target_image: ID2D1Image = target_bitmap.cast().map_err(|e| e.to_string())?;
            self.d2d_context.SetTarget(Some(&target_image));
            self.d2d_context.SetDpi(96.0, 96.0);
            self.d2d_context.BeginDraw();
            let local = D2D_RECT_F {
                left: offset.x as f32,
                top: offset.y as f32,
                right: (offset.x as u32 + width) as f32,
                bottom: (offset.y as u32 + height) as f32,
            };
            let full = D2D_RECT_F {
                left: 0.0,
                top: 0.0,
                right: width as f32,
                bottom: height as f32,
            };
            self.d2d_context
                .SetPrimitiveBlend(D2D1_PRIMITIVE_BLEND_COPY);
            let transparent = D2D1_COLOR_F {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.0,
            };
            let clear_brush = self
                .d2d_context
                .CreateSolidColorBrush(&transparent, None)
                .map_err(|e| e.to_string())?;
            self.d2d_context.FillRectangle(&local, &clear_brush);
            self.d2d_context
                .SetPrimitiveBlend(D2D1_PRIMITIVE_BLEND_SOURCE_OVER);
            let source_props = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.0,
                dpiY: 96.0,
                bitmapOptions: D2D1_BITMAP_OPTIONS_NONE,
                colorContext: ManuallyDrop::new(None),
            };
            let source = self
                .d2d_context
                .CreateBitmap(
                    D2D_SIZE_U { width, height },
                    Some(pixels.as_ptr() as *const c_void),
                    width * 4,
                    &source_props,
                )
                .map_err(|e| format!("创建背景源位图失败: {e}"))?;
            self.d2d_context.DrawBitmap(
                &source,
                Some(&local),
                1.0,
                D2D1_INTERPOLATION_MODE_LINEAR,
                Some(&full),
                None,
            );
            let end_result = self.d2d_context.EndDraw(None, None);
            let surface_end = surface.EndDraw();
            self.d2d_context.SetTarget(None::<&ID2D1Image>);
            end_result.map_err(|e| format!("背景 EndDraw 失败: {e}"))?;
            surface_end.map_err(|e| format!("背景 Surface EndDraw 失败: {e}"))?;
            self.dcomp
                .Commit()
                .map_err(|e| format!("背景 Commit 失败: {e}"))?;
        }
        Ok(())
    }

    fn warm_refraction(&mut self) {
        if self.refract_pipeline.is_none() {
            match RefractionPipeline::new(&self.d3d_device) {
                Ok(pipeline) => self.refract_pipeline = Some(pipeline),
                Err(e) => log_warn(&format!("折射着色器预热失败: {e}")),
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn update_refraction(
        &mut self,
        width: u32,
        height: u32,
        src_size: (u32, u32),
        src_offset: (f32, f32),
        src_scale: (f32, f32),
        srv: &windows::Win32::Graphics::Direct3D11::ID3D11ShaderResourceView,
        px_scale: f32,
        blur_percent: u32,
        light_theme: bool,
        on: bool,
        spec: [f32; 4],
        motion: [f32; 4],
    ) -> Result<(), String> {
        if self.refract_pipeline.is_none() {
            let pipeline = RefractionPipeline::new(&self.d3d_device)?;
            self.refract_pipeline = Some(pipeline);
        }
        unsafe {
            if self.refract_dims != (width, height) || self.refract_surface.is_none() {
                let surface = self
                    .dcomp
                    .CreateSurface(
                        width,
                        height,
                        DXGI_FORMAT_B8G8R8A8_UNORM,
                        DXGI_ALPHA_MODE_PREMULTIPLIED,
                    )
                    .map_err(|e| format!("创建折射 Surface 失败: {e}"))?;
                self.refract_visual
                    .SetContent(&surface)
                    .map_err(|e| format!("设置折射内容失败: {e}"))?;
                self.refract_visual
                    .SetOffsetX2(SHADOW_PAD_X_DP * px_scale)
                    .map_err(|e| format!("设置折射偏移失败: {e}"))?;
                self.refract_visual
                    .SetOffsetY2(SHADOW_PAD_TOP_DP * px_scale)
                    .map_err(|e| format!("设置折射偏移失败: {e}"))?;
                self.refract_surface = Some(surface);
                self.refract_dims = (width, height);
            }
            let Some(surface) = self.refract_surface.clone() else {
                return Err("折射 Surface 缺失".to_string());
            };
            let Some(pipeline) = self.refract_pipeline.as_ref() else {
                return Err("折射管线缺失".to_string());
            };
            let result = pipeline.render(
                &self.d3d_device,
                &self.d3d_context,
                srv,
                &surface,
                width,
                height,
                px_scale,
                blur_percent,
                src_size,
                src_offset,
                src_scale,
                light_theme,
                on,
                spec,
                // The whole-card WCAG veil and per-glyph halos are both
                // disabled at runtime so the lens and lettering stay clean.
                false,
                motion,
            );
            match result {
                // The caller presents the refraction frame together with the
                // root opacity/transform in a single DComp Commit.
                Ok(_) => Ok(()),
                Err(e) => {
                    let _ = self.refract_effect.SetOpacity2(0.0);
                    Err(e)
                }
            }
        }
    }

    /// Updates the refraction layer's opacity without committing; the next
    /// `apply_root` commit presents it together with the root animation.
    fn set_refraction_opacity(&self, opacity: f32) {
        unsafe {
            let _ = self.refract_effect.SetOpacity2(opacity.clamp(0.0, 1.0));
        }
    }

    fn disable_refraction(&mut self) {
        unsafe {
            let _ = self.refract_effect.SetOpacity2(0.0);
            let _ = self.dcomp.Commit();
        }
    }

    /// Deforms the outgoing and incoming text surfaces around the card centre
    /// during a state change so the swap reads as one liquid body exchanging
    /// contents rather than a plain opacity crossfade.
    fn set_liquid_morph(
        &self,
        current_sx: f32,
        current_sy: f32,
        incoming_sx: f32,
        incoming_sy: f32,
        px_scale: f32,
    ) {
        let cx = (SHADOW_PAD_X_DP + 90.0) * px_scale;
        let cy = (SHADOW_PAD_TOP_DP + 70.0) * px_scale;
        let matrix = |sx: f32, sy: f32| Matrix3x2 {
            m11: sx,
            m12: 0.0,
            m21: 0.0,
            m22: sy,
            m31: cx * (1.0 - sx),
            m32: cy * (1.0 - sy),
        };
        unsafe {
            let _ = self
                .current_visual
                .SetTransform2(&matrix(current_sx, current_sy));
            let _ = self
                .incoming_visual
                .SetTransform2(&matrix(incoming_sx, incoming_sy));
        }
    }

    fn reset_liquid_morph(&self) {
        let identity = Matrix3x2::identity();
        unsafe {
            let _ = self.current_visual.SetTransform2(&identity);
            let _ = self.incoming_visual.SetTransform2(&identity);
        }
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

/// `ink_on_light` selects the dark-ink bank; its opposite selects light ink.
fn surface_index(ink_on_light: bool, key: LockKey, state: bool) -> usize {
    let bank = if ink_on_light { 0 } else { 6 };
    bank + state_index(key, state)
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

fn smoothstep01(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Under-damped spring step (0 → 1 with a small overshoot). `elapsed_ms` and
/// `omega` (rad/s) drive the response; `zeta` is the damping ratio.
fn spring_step(elapsed_ms: f32, omega: f32, zeta: f32) -> f32 {
    if elapsed_ms <= 0.0 {
        return 0.0;
    }
    let t = elapsed_ms / 1000.0;
    let decay = (-zeta * omega * t).exp();
    let damped = omega * (1.0 - zeta * zeta).sqrt();
    let phase = damped * t;
    1.0 - decay * (phase.cos() + (zeta * omega / damped) * phase.sin())
}

/// Child-surface deformation for the crossfade: `(current_x, current_y,
/// incoming_x, incoming_y)`. At both ends the outgoing surface is undistorted
/// and the incoming surface settles to exact identity, so the DComp visual
/// reset never produces a visible snap.
fn liquid_morph_scales(t: f32) -> (f32, f32, f32, f32) {
    let t = t.clamp(0.0, 1.0);
    let e = smoothstep01(t);
    let out_grow = 0.050 * e * (1.0 - t);
    let in_rest = 1.0 - ease_out_cubic(t);
    (
        1.0 + out_grow,
        1.0 - out_grow * 0.92,
        1.0 - 0.065 * in_rest,
        1.0 + 0.075 * in_rest,
    )
}

/// Screen-space direction toward the key light. The default upper-left key
/// gently follows the pointer when it is near the card so edge highlights
/// respond like real glass; far away it relaxes to the studio default.
fn pointer_light_desired(target: &TargetInfo) -> [f32; 2] {
    let mut desired = DEFAULT_LIGHT_DIR;
    let mut point = POINT::default();
    if unsafe { GetCursorPos(&mut point) }.is_ok() {
        let s = target.px_scale.max(0.1);
        let cx = target.x as f32 + 90.0 * s;
        let cy = target.y as f32 + 70.0 * s;
        let dx = point.x as f32 - cx;
        let dy = point.y as f32 - cy;
        let dist = (dx * dx + dy * dy).sqrt();
        let range = POINTER_LIGHT_RANGE_DP * s;
        let near = 1.0 - smoothstep01(dist / range);
        if dist > 0.5 && near > 0.0 {
            let mix = POINTER_LIGHT_BLEND * near;
            desired = [
                DEFAULT_LIGHT_DIR[0] + (dx / dist - DEFAULT_LIGHT_DIR[0]) * mix,
                DEFAULT_LIGHT_DIR[1] + (dy / dist - DEFAULT_LIGHT_DIR[1]) * mix,
            ];
        }
    }
    desired
}

fn spec_differs(a: &[f32; 4], b: &[f32; 4]) -> bool {
    (a[0] - b[0]).abs() > 0.0005
        || (a[1] - b[1]).abs() > 0.0005
        || (a[2] - b[2]).abs() > 0.003
        || (a[3] - b[3]).abs() > 0.003
}

fn motion_differs(a: &[f32; 4], b: &[f32; 4]) -> bool {
    (a[0] - b[0]).abs() > 0.004 || (a[1] - b[1]).abs() > 0.01
}

/// Signed spring displacement of the state-change pulse: starts at 1.0
/// (squeeze), swings slightly negative on the rebound, then settles to 0.
fn pulse_squeeze(elapsed_ms: f32) -> f32 {
    if elapsed_ms < 0.0 || elapsed_ms >= PULSE_MS {
        return 0.0;
    }
    1.0 - spring_step(elapsed_ms, PULSE_OMEGA_X, PULSE_ZETA_X)
}

fn resolve_theme(cfg: &Config) -> bool {
    match cfg.osd.theme {
        ThemeMode::System => system_theme_is_light(),
        ThemeMode::Dark => false,
        ThemeMode::Light => true,
    }
}

fn target_scale_and_size(dpi: u32, user_scale: f32) -> (f32, i32, i32) {
    let px_scale = dpi as f32 / 96.0 * user_scale;
    let width = (180.0 * px_scale).round().max(1.0) as i32;
    let height = (140.0 * px_scale).round().max(1.0) as i32;
    (px_scale, width, height)
}

fn compute_target(cfg: &Config) -> TargetInfo {
    let hmonitor = monitor_for_selection(&cfg.osd.monitor);
    let metrics = monitor_metrics(hmonitor);
    // Always size the OSD from the monitor's effective DPI. GetDpiForWindow
    // reports the system DPI for DPI-unaware foreground apps (96 on a 125%
    // monitor), which shrank the glass and misaligned its capture region.
    let (px_scale, width, height) = target_scale_and_size(metrics.dpi, cfg.osd.scale);
    let work = metrics.work;
    let (x_percent, y_percent) = crate::config::osd_effective_percent(&cfg.osd);
    let max_x = (work.right - work.left - width).max(0) as f32;
    let max_y = (work.bottom - work.top - height).max(0) as f32;
    let x = work.left + (max_x * x_percent as f32 / 100.0).round() as i32;
    let y = work.top + (max_y * (100 - y_percent) as f32 / 100.0).round() as i32;
    TargetInfo {
        px_scale,
        width,
        height,
        x,
        y,
        monitor: hmonitor,
    }
}

fn window_covers_osd(hwnd: HWND, x: i32, y: i32, width: i32, height: i32) -> bool {
    if hwnd.0.is_null() {
        return false;
    }
    unsafe {
        if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
            return false;
        }
        let mut cloaked: u32 = 0;
        if DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            &mut cloaked as *mut u32 as *mut c_void,
            size_of::<u32>() as u32,
        )
        .is_ok()
            && cloaked != 0
        {
            return false;
        }
    }
    let rect = visible_window_rect(hwnd);
    rect.left <= x && rect.top <= y && rect.right >= x + width && rect.bottom >= y + height
}

/// Picks the visible window that actually sits behind the OSD area. Prefers
/// the foreground window when it fully covers the OSD, otherwise walks the
/// z-order (including the desktop shell window) so non-fullscreen foreground
/// windows still get live refraction.
fn pick_capture_window(
    target: &TargetInfo,
    foreground: HWND,
    self_hwnd: HWND,
    glass_hwnd: HWND,
) -> HWND {
    if window_covers_osd(foreground, target.x, target.y, target.width, target.height) {
        return foreground;
    }
    let self_pid = unsafe { GetCurrentProcessId() };
    let mut hwnd = unsafe { GetTopWindow(None) }.unwrap_or_default();
    while !hwnd.0.is_null() {
        if hwnd != self_hwnd && hwnd != glass_hwnd {
            let mut pid = 0u32;
            unsafe {
                GetWindowThreadProcessId(hwnd, Some(&mut pid));
            }
            if pid != self_pid
                && window_covers_osd(hwnd, target.x, target.y, target.width, target.height)
            {
                return hwnd;
            }
        }
        hwnd = match unsafe { GetWindow(hwnd, GW_HWNDNEXT) } {
            Ok(next) => next,
            Err(_) => break,
        };
    }
    HWND::default()
}

fn configure_dwm(hwnd: HWND, _light: bool) {
    unsafe {
        // No DWM backdrop/frame: the glass is rendered by the app itself so
        // DWM must not draw an extra border, shadow plate or tint layer.
        let excluded = BOOL::from(true);
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_EXCLUDED_FROM_PEEK,
            &excluded as *const BOOL as *const c_void,
            size_of::<BOOL>() as u32,
        );
    }
}

#[allow(dead_code)]
fn apply_window_region(hwnd: HWND, width: i32, height: i32, px_scale: f32) {
    unsafe {
        let diameter = (40.0 * px_scale * 2.0).round().max(1.0) as i32;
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

fn magnifier_capture_region(target: &TargetInfo) -> CaptureRegion {
    let bounds = monitor_metrics(target.monitor).monitor;
    CaptureRegion::for_target(
        target.x,
        target.y,
        target.width,
        target.height,
        target.px_scale,
        bounds,
    )
}

fn window_capture_region(target: &TargetInfo, window: HWND) -> CaptureRegion {
    let bounds = visible_window_rect(window);
    CaptureRegion::for_target(
        target.x,
        target.y,
        target.width,
        target.height,
        target.px_scale,
        bounds,
    )
}

/// Refraction is a decorative live capture. Honour system preferences that
/// ask for less transparency, reduced motion/contrast needs, or a remote
/// session; the caller then keeps the standard real-glass card instead.
pub(crate) fn refraction_system_block_reason() -> Option<&'static str> {
    if unsafe { GetSystemMetrics(SM_REMOTESESSION) } != 0 {
        return Some("远程桌面会话");
    }
    let mut hc = HIGHCONTRASTW {
        cbSize: size_of::<HIGHCONTRASTW>() as u32,
        dwFlags: HIGHCONTRASTW_FLAGS(0),
        lpszDefaultScheme: windows::core::PWSTR::null(),
    };
    let hc_ok = unsafe {
        SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            size_of::<HIGHCONTRASTW>() as u32,
            Some(&mut hc as *mut HIGHCONTRASTW as *mut c_void),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    }
    .is_ok();
    if hc_ok && (hc.dwFlags.0 & HCF_HIGHCONTRASTON.0) != 0 {
        return Some("系统高对比度模式");
    }
    let mut transparency = 1u32;
    let mut size = size_of::<u32>() as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            w!("EnableTransparency"),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut transparency as *mut u32 as *mut c_void),
            Some(&mut size),
        )
    };
    if status.0 == 0 && transparency == 0 {
        return Some("系统透明效果已关闭");
    }
    None
}

/// True while a Direct3D fullscreen application owns the display exclusively;
/// the OSD ducks out instead of fighting such apps.
fn fullscreen_exclusive_active() -> bool {
    unsafe {
        SHQueryUserNotificationState()
            .map(|state| state == QUNS_RUNNING_D3D_FULL_SCREEN)
            .unwrap_or(false)
    }
}

fn window_class_name(hwnd: HWND) -> String {
    let mut buffer = [0u16; 128];
    let len = unsafe { GetClassNameW(hwnd, &mut buffer) };
    if len <= 0 {
        String::new()
    } else {
        String::from_utf16_lossy(&buffer[..len as usize])
    }
}

fn is_shell_window(hwnd: HWND) -> bool {
    if hwnd == unsafe { GetShellWindow() } {
        return true;
    }
    matches!(
        window_class_name(hwnd).as_str(),
        "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
    )
}

/// A borderless fullscreen app covers the whole target monitor. Normal
/// maximized windows stop above the taskbar and desktop shell windows
/// (Progman/WorkerW/taskbar) must never be mistaken for fullscreen apps.
fn foreground_covers_monitor(
    foreground: HWND,
    target: &TargetInfo,
    own_hwnd: HWND,
    glass_hwnd: HWND,
) -> bool {
    if foreground.0.is_null() || foreground == own_hwnd || foreground == glass_hwnd {
        return false;
    }
    if !unsafe { IsWindowVisible(foreground).as_bool() } || is_shell_window(foreground) {
        return false;
    }
    let mut pid = 0u32;
    unsafe {
        GetWindowThreadProcessId(foreground, Some(&mut pid));
    }
    if pid != 0 && pid == unsafe { GetCurrentProcessId() } {
        return false;
    }
    let monitor = monitor_metrics(target.monitor).monitor;
    let rect = visible_window_rect(foreground);
    rect.left <= monitor.left
        && rect.top <= monitor.top
        && rect.right >= monitor.right
        && rect.bottom >= monitor.bottom
}

struct RenderThread {
    store: Arc<ConfigStore>,
    hwnd: HWND,
    glass_hwnd: HWND,
    host_glass: Option<HostBackdrop>,
    glass_blur: u32,
    graphics: Graphics,
    timer: HANDLE,
    timer_mode: TimerMode,
    phase: Phase,
    surfaces: Option<SurfaceSet>,
    current: Option<(LockKey, bool)>,
    incoming: Option<(LockKey, bool)>,
    cross_start: Option<Instant>,
    fade_start: Instant,
    fade_from: f32,
    hold_deadline: Instant,
    last_alpha: f32,
    last_scale_x: f32,
    last_scale_y: f32,
    fade_scale_from_x: f32,
    fade_scale_from_y: f32,
    last_cfg_opacity: f32,
    last_foreground: HWND,
    current_light: bool,
    ink_on_light: bool,
    ink_probed: bool,
    ink_dynamic: bool,
    ink_probe_at: Instant,
    /// Set when the scene changed without a fresh frame (config/theme update
    /// or a z-order change above the card) so the next shade re-probes ink.
    ink_force_probe: bool,
    pointer_light: PointerLight,
    last_pointer_at: Instant,
    dda_refresh_at: Option<Instant>,
    last_above: Option<HWND>,
    last_fullscreen_check: Option<Instant>,
    current_width: i32,
    current_height: i32,
    current_px_scale: f32,
    backdrop_rect: Option<(i32, i32, i32, i32, f32)>,
    backdrop_blur: u32,
    refract: Option<RefractionCapture>,
    refract_key: Option<RefractionKey>,
    refract_attempt: Option<RefractionKey>,
    refract_started: Option<Instant>,
    refract_fade_start: Option<Instant>,
    light_dir: [f32; 2],
    last_spec: [f32; 4],
    last_motion: [f32; 4],
    last_spec_draw: Option<Instant>,
    sweep_start: Option<Instant>,
    pulse_start: Option<Instant>,
    capture_region: Option<CaptureRegion>,
    magnifier: Option<MagnifierHost>,
    magnifier_active: bool,
    magnifier_failed: bool,
    desktop_failed: bool,
    refraction_frame_logged: bool,
    refraction_gate_logged: bool,
    current_target: Option<TargetInfo>,
    present_count: u32,
    present_intervals: u32,
    present_interval_sum_ms: f64,
    present_work_sum_ms: f64,
    last_present_at: Option<Instant>,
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

        let glass_hwnd = match create_glass_window(hinstance) {
            Ok(h) => h,
            Err(e) => {
                log_warn(&format!("创建实时玻璃窗口失败，回退抓屏玻璃: {e}"));
                HWND::default()
            }
        };
        let host_glass = if glass_hwnd.0.is_null() {
            None
        } else {
            match HostBackdrop::new(glass_hwnd) {
                Ok(glass) => {
                    log_info("实时玻璃 HostBackdrop 初始化成功");
                    Some(glass)
                }
                Err(e) => {
                    log_warn(&format!("实时玻璃初始化失败，回退抓屏玻璃: {e}"));
                    None
                }
            }
        };

        // Desktop Duplication samples the composited desktop, so our own
        // DirectComposition windows must be excluded from DDA specifically;
        // otherwise the lens captures its own glyphs and status dot. When the
        // selective exclusion is unavailable, fall back to window capture.
        let mut desktop_excluded = exclude_window_from_dda(hwnd);
        if !desktop_excluded {
            log_warn("OSD 窗口无法排除出桌面复制采样，停用桌面复制采样");
        }
        if !glass_hwnd.0.is_null() && !exclude_window_from_dda(glass_hwnd) {
            log_warn("实时玻璃窗口无法排除出桌面复制采样，停用桌面复制采样");
            desktop_excluded = false;
        }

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
            glass_hwnd,
            host_glass,
            glass_blur: 50,
            graphics,
            timer,
            timer_mode: TimerMode::Disarmed,
            phase: Phase::Idle,
            surfaces: None,
            current: None,
            incoming: None,
            cross_start: None,
            fade_start: now,
            fade_from: 0.0,
            hold_deadline: now,
            last_alpha: 0.0,
            last_scale_x: 1.0,
            last_scale_y: 1.0,
            fade_scale_from_x: DROPLET_SCALE_X,
            fade_scale_from_y: DROPLET_SCALE_Y,
            last_cfg_opacity: 1.0,
            last_foreground: HWND::default(),
            current_light: light,
            ink_on_light: light,
            ink_probed: false,
            ink_dynamic: false,
            ink_probe_at: now,
            ink_force_probe: false,
            pointer_light: PointerLight::new(),
            last_pointer_at: now,
            dda_refresh_at: None,
            last_above: None,
            last_fullscreen_check: None,
            current_width: 180,
            current_height: 140,
            current_px_scale: 1.0,
            backdrop_rect: None,
            backdrop_blur: 0,
            refract: None,
            refract_key: None,
            refract_attempt: None,
            refract_started: None,
            refract_fade_start: None,
            light_dir: DEFAULT_LIGHT_DIR,
            last_spec: [0.0, 0.0, DEFAULT_LIGHT_DIR[0], DEFAULT_LIGHT_DIR[1]],
            last_motion: [0.0, 0.0, 0.0, 0.0],
            last_spec_draw: None,
            sweep_start: None,
            pulse_start: None,
            capture_region: None,
            magnifier: None,
            magnifier_active: false,
            magnifier_failed: false,
            desktop_failed: !desktop_excluded,
            refraction_frame_logged: false,
            refraction_gate_logged: false,
            current_target: None,
            present_count: 0,
            present_intervals: 0,
            present_interval_sum_ms: 0.0,
            present_work_sum_ms: 0.0,
            last_present_at: None,
        };
        // Pre-render the six lock-key states once so the first key press can
        // present a frame immediately.
        let cfg = render.store.snapshot();
        let target = compute_target(&cfg);
        let target_light = resolve_theme(&cfg);
        let lang = Lang::from_code(&cfg.general.language);
        if let Err(e) = render.ensure_surfaces(&target, target_light, lang) {
            log_error(&format!("OSD 表面预热失败: {e}"));
        }
        if cfg.osd.real_glass {
            render.graphics.warm_refraction();
        }
        Ok(render)
    }

    fn prepare_host_glass(&mut self, target: &TargetInfo, blur: u32) {
        self.glass_blur = blur;
        if let Some(glass) = &mut self.host_glass {
            if let Err(e) = glass.resize(
                target.width as f32,
                target.height as f32,
                30.0 * target.px_scale,
            ) {
                log_error(&format!("实时玻璃尺寸更新失败: {e}"));
            }
        }
    }

    fn clear_refraction_layer(&mut self) {
        self.refract_attempt = None;
        self.refract_started = None;
        self.refract_fade_start = None;
        self.capture_region = None;
        if self.refract.is_some() {
            self.refract = None;
            self.graphics.disable_refraction();
        }
        self.reset_present_stats();
        self.use_theme_ink();
    }

    fn reset_present_stats(&mut self) {
        self.present_count = 0;
        self.present_intervals = 0;
        self.present_interval_sum_ms = 0.0;
        self.present_work_sum_ms = 0.0;
        self.last_present_at = None;
    }

    fn stop_refraction(&mut self) {
        self.refract_key = None;
        self.refract_attempt = None;
        self.refract_started = None;
        self.desktop_failed = false;
        self.sweep_start = None;
        self.pulse_start = None;
        self.last_spec_draw = None;
        self.magnifier_active = false;
        if let Some(mag) = &self.magnifier {
            mag.hide();
        }
        self.clear_refraction_layer();
        self.graphics.disable_refraction();
    }

    fn prepare_magnifier(&mut self, target: &TargetInfo) -> Option<HWND> {
        if self.magnifier_failed {
            return None;
        }
        if self.magnifier.is_none() {
            match MagnifierHost::new() {
                Ok(mag) => {
                    log_info("液态玻璃背景采样初始化成功");
                    self.magnifier = Some(mag);
                }
                Err(e) => {
                    log_warn(&format!("液态玻璃背景采样初始化失败，回退窗口采样: {e}"));
                    self.magnifier_failed = true;
                    self.magnifier_active = false;
                    return None;
                }
            }
        }
        let hwnd = self
            .magnifier
            .as_ref()
            .map(|m| m.hwnd())
            .unwrap_or_default();
        let region = magnifier_capture_region(target);
        if let Some(mag) = &self.magnifier {
            if !mag.show(
                region.x,
                region.y,
                region.width as i32,
                region.height as i32,
                self.hwnd,
                self.glass_hwnd,
            ) {
                log_warn("液态玻璃背景采样启动失败，回退窗口采样");
                mag.hide();
                self.magnifier_failed = true;
                self.magnifier_active = false;
                return None;
            }
            self.magnifier_active = true;
            Some(hwnd)
        } else {
            self.magnifier_active = false;
            None
        }
    }

    fn can_use_refraction(&mut self) -> bool {
        match refraction_system_block_reason() {
            Some(reason) => {
                if !self.refraction_gate_logged {
                    self.refraction_gate_logged = true;
                    log_warn(&format!("液态玻璃折射已停用：{reason}，保持标准实时玻璃"));
                }
                false
            }
            None => {
                self.refraction_gate_logged = false;
                true
            }
        }
    }

    /// Starts refraction capture. DXGI Desktop Duplication is preferred because
    /// it reads the already composited desktop with the lowest latency; when it
    /// is unavailable the invisible Magnifier mirror and finally a covering
    /// window are used as WGC fallbacks.
    fn begin_refraction(&mut self, target: &TargetInfo, foreground: HWND, allow_mirror: bool) {
        if !self.desktop_failed {
            if self.ensure_desktop_capture(target) {
                return;
            }
            self.desktop_failed = true;
        }
        let fg = if foreground.0.is_null() {
            foreground_window()
        } else {
            foreground
        };
        if allow_mirror && !self.magnifier_failed {
            if let Some(mag) = self.prepare_magnifier(target) {
                if self.ensure_refraction_capture(target, mag) {
                    return;
                }
                log_warn("液态玻璃背景采样捕获创建失败，回退窗口采样");
                self.magnifier_failed = true;
                self.magnifier_active = false;
                if let Some(m) = &self.magnifier {
                    m.hide();
                }
                self.refract = None;
                self.refract_key = None;
                self.refract_attempt = None;
                self.refract_started = None;
                self.refract_fade_start = None;
                self.capture_region = None;
                self.graphics.disable_refraction();
            }
        }
        let window = pick_capture_window(target, fg, self.hwnd, self.glass_hwnd);
        if window.0.is_null() {
            self.stop_refraction();
        } else {
            self.ensure_refraction_capture(target, window);
        }
    }

    fn ensure_desktop_capture(&mut self, target: &TargetInfo) -> bool {
        let bounds = monitor_metrics(target.monitor).monitor;
        let region = CaptureRegion::for_target(
            target.x,
            target.y,
            target.width,
            target.height,
            target.px_scale,
            bounds,
        );
        let (ox, oy) = region.content_offset(target.x, target.y);
        let key = RefractionKey {
            window: HWND::default(),
            monitor: target.monitor.0 as isize,
            desktop: true,
            x: region.x,
            y: region.y,
            width: region.width as i32,
            height: region.height as i32,
            offset_x: ox,
            offset_y: oy,
        };
        if self.refract.is_some() && self.refract_key == Some(key) {
            self.capture_region = Some(region);
            return true;
        }
        if self.refract.is_none() && self.refract_attempt == Some(key) {
            return false;
        }
        self.refract = None;
        self.refract_key = None;
        self.refract_started = None;
        self.refract_fade_start = None;
        self.capture_region = None;
        self.graphics.disable_refraction();
        self.refract_attempt = Some(key);
        match RefractionCapture::start_desktop(
            &self.graphics.d3d_device,
            target.monitor,
            target.x,
            target.y,
            target.width as u32,
            target.height as u32,
            target.px_scale,
        ) {
            Ok(cap) => {
                log_info("桌面复制低延迟采样已启用");
                self.refract = Some(cap);
                self.refract_key = Some(key);
                self.refract_started = Some(Instant::now());
                self.capture_region = Some(region);
                self.ink_probed = false;
                self.ink_dynamic = false;
                self.ink_probe_at = Instant::now();
                self.reset_present_stats();
                self.last_spec_draw = None;
                true
            }
            Err(e) => {
                log_warn(&format!("桌面复制初始化失败，回退窗口采样: {e}"));
                false
            }
        }
    }

    fn ensure_refraction_capture(&mut self, target: &TargetInfo, window: HWND) -> bool {
        if window.0.is_null() || window == self.hwnd || window == self.glass_hwnd {
            self.stop_refraction();
            return false;
        }
        let is_mirror = self
            .magnifier
            .as_ref()
            .is_some_and(|mag| mag.hwnd() == window);
        let region = if is_mirror {
            magnifier_capture_region(target)
        } else {
            window_capture_region(target, window)
        };
        let (ox, oy) = region.content_offset(target.x, target.y);
        let (cap_x, cap_y, cap_w, cap_h, offset_x, offset_y) = if is_mirror {
            let rect = visible_window_rect(window);
            let width = (rect.right - rect.left).max(1) as u32;
            let height = (rect.bottom - rect.top).max(1) as u32;
            // The mirror window is resized to the capture region; tolerate a
            // one-pixel DWM rounding difference by scaling the content offset.
            let sx = width as f32 / region.width.max(1) as f32;
            let sy = height as f32 / region.height.max(1) as f32;
            (
                rect.left,
                rect.top,
                width,
                height,
                ox as f32 * sx,
                oy as f32 * sy,
            )
        } else {
            (
                region.x,
                region.y,
                region.width,
                region.height,
                ox as f32,
                oy as f32,
            )
        };
        // OSD card rectangle in the captured window's coordinate space. WGC
        // frames cover the whole window, so zero-copy sampling needs the card
        // itself rather than the padded capture region.
        let (card_x, card_y, card_w, card_h) = if is_mirror {
            let rect = visible_window_rect(window);
            let win_w = (rect.right - rect.left).max(1) as u32;
            let win_h = (rect.bottom - rect.top).max(1) as u32;
            let sx = win_w as f32 / region.width.max(1) as f32;
            let sy = win_h as f32 / region.height.max(1) as f32;
            (
                rect.left + offset_x.round() as i32,
                rect.top + offset_y.round() as i32,
                (target.width as f32 * sx).round().max(1.0) as u32,
                (target.height as f32 * sy).round().max(1.0) as u32,
            )
        } else {
            (
                target.x,
                target.y,
                target.width.max(1) as u32,
                target.height.max(1) as u32,
            )
        };
        let key = RefractionKey {
            window,
            monitor: 0,
            desktop: false,
            x: cap_x,
            y: cap_y,
            width: cap_w as i32,
            height: cap_h as i32,
            offset_x: offset_x.round().max(0.0) as u32,
            offset_y: offset_y.round().max(0.0) as u32,
        };
        if self.refract.is_some() && self.refract_key == Some(key) {
            // A moved OSD can reuse the same sized mirror/source window while
            // pointing at a different screen rectangle; keep the tick refresh
            // target in sync with what `prepare_magnifier` just configured.
            self.capture_region = Some(region);
            return true;
        }
        if self.refract.is_none() && self.refract_attempt == Some(key) {
            return false;
        }
        self.refract = None;
        self.refract_key = None;
        self.refract_started = None;
        self.refract_fade_start = None;
        self.capture_region = None;
        self.graphics.disable_refraction();
        self.refract_attempt = Some(key);
        match RefractionCapture::start_window(
            &self.graphics.d3d_device,
            window,
            card_x,
            card_y,
            card_w,
            card_h,
        ) {
            Ok(cap) => {
                self.refract = Some(cap);
                self.refract_key = Some(key);
                self.refract_started = Some(Instant::now());
                self.capture_region = Some(region);
                self.ink_probed = false;
                self.ink_dynamic = false;
                self.ink_probe_at = Instant::now();
                self.reset_present_stats();
                self.last_spec_draw = None;
                true
            }
            Err(e) => {
                log_warn(&format!("实时折射初始化失败，继续使用实时玻璃: {e}"));
                false
            }
        }
    }

    fn fail_refraction(&mut self, target: &TargetInfo, message: String) {
        log_warn(&message);
        let was_desktop = self.refract.as_ref().is_some_and(|cap| cap.is_desktop());
        let was_mirror = self.magnifier_active;
        self.refract = None;
        self.refract_key = None;
        self.refract_started = None;
        self.refract_fade_start = None;
        self.capture_region = None;
        self.graphics.disable_refraction();
        self.use_theme_ink();
        if was_desktop {
            self.desktop_failed = true;
            self.refract_attempt = None;
            self.begin_refraction(target, foreground_window(), true);
        } else if was_mirror {
            self.magnifier_failed = true;
            self.magnifier_active = false;
            if let Some(mag) = &self.magnifier {
                mag.hide();
            }
            self.refract_attempt = None;
            self.begin_refraction(target, foreground_window(), false);
        }
    }

    /// Builds the current highlight parameters: sweep position/strength plus
    /// the smoothed key-light direction.
    fn spec_at(&self, now: Instant) -> [f32; 4] {
        let (pos, strength) = match self.sweep_start {
            Some(start) => {
                let elapsed = now.saturating_duration_since(start).as_secs_f32() * 1000.0;
                let t = (elapsed / SWEEP_MS).clamp(0.0, 1.0);
                let env = smoothstep01(t / 0.18) * (1.0 - smoothstep01((t - 0.42) / 0.58));
                (-1.35 + 2.7 * ease_out_cubic(t), env)
            }
            None => (0.0, 0.0),
        };
        [pos, strength, self.light_dir[0], self.light_dir[1]]
    }

    /// Extra optical forces sent to the shader: x = state-change pulse
    /// squeeze (drives edge refraction rebound), y = pointer speed energy
    /// (drives the specular highlight).
    fn motion_at(&self, now: Instant) -> [f32; 4] {
        let pulse = match self.pulse_start {
            Some(start) => {
                let elapsed = now.saturating_duration_since(start).as_secs_f32() * 1000.0;
                pulse_squeeze(elapsed)
            }
            None => 0.0,
        };
        [pulse, self.pointer_light.energy(), 0.0, 0.0]
    }

    /// Polls the active capture. Fresh desktop frames always draw. When no new
    /// frame arrives but the sweep or pointer light changed, the cached frame
    /// is re-shaded at a bounded cadence so highlights stay alive even over a
    /// static background.
    fn poll_refraction(&mut self, target: &TargetInfo, blur: u32, on: bool) -> bool {
        if self.refract.is_none() {
            return false;
        }
        self.keep_dda_excluded(Instant::now(), false);
        let poll_at = Instant::now();
        let poll = match self.refract.as_mut() {
            Some(cap) => cap.poll(&self.graphics.d3d_device, &self.graphics.d3d_context),
            None => return false,
        };
        match poll {
            Ok(true) => return self.draw_refraction(target, blur, on, poll_at, true),
            Ok(false) => {}
            Err(e) => {
                self.fail_refraction(target, format!("实时折射帧获取失败，回退实时玻璃: {e}"));
                return false;
            }
        }
        let spec = self.spec_at(poll_at);
        let motion = self.motion_at(poll_at);
        let force = self.ink_force_probe;
        if !force
            && !spec_differs(&spec, &self.last_spec)
            && !motion_differs(&motion, &self.last_motion)
        {
            return false;
        }
        let throttled = !force
            && self.last_spec_draw.is_some_and(|at| {
                poll_at.saturating_duration_since(at) < Duration::from_millis(SPEC_REDRAW_MS)
            });
        let has_frame = self
            .refract
            .as_ref()
            .is_some_and(|cap| cap.frame_time().is_some() && cap.srv().is_some());
        if throttled || !has_frame {
            return false;
        }
        self.draw_refraction(target, blur, on, poll_at, false)
    }

    /// Shades and presents the refraction layer. Returns true when the frame
    /// was drawn (and, for fresh frames, accounted in the diagnostics).
    fn draw_refraction(
        &mut self,
        target: &TargetInfo,
        blur: u32,
        on: bool,
        draw_at: Instant,
        fresh: bool,
    ) -> bool {
        let spec = self.spec_at(draw_at);
        let motion = self.motion_at(draw_at);
        // Both clear and frosted glass are adaptive materials: sample the
        // backdrop and choose the ink polarity from the main glyph region.
        // The footer and status-dot regions are only logged: topmost popups
        // such as taskbar previews overlap the lower/right card first without
        // changing the backdrop behind the large lettering. Neither the lens
        // nor the lettering carries a gray veil or halo.
        let due = self.ink_force_probe
            || !self.ink_probed
            || !self.ink_dynamic
            || draw_at.saturating_duration_since(self.ink_probe_at) >= INK_PROBE_INTERVAL;
        if due {
            let occluders = self.occluder_rects(target);
            if let Some(luma) = self.refract.as_ref().and_then(|cap| {
                cap.sample_backdrop_luma(
                    &self.graphics.d3d_device,
                    &self.graphics.d3d_context,
                    &occluders,
                )
            }) {
                self.ink_force_probe = false;
                let had_history = self.ink_probed && self.ink_dynamic;
                self.ink_probed = true;
                self.ink_dynamic = true;
                self.ink_probe_at = draw_at;
                let previous = if had_history {
                    Some(self.ink_on_light)
                } else {
                    None
                };
                let wanted = choose_dark_ink_tracked(&luma, self.current_light, on, previous);
                let ink_changed = wanted != self.ink_on_light;
                if ink_changed {
                    self.ink_on_light = wanted;
                    self.refresh_ink_surfaces();
                }
                if ink_changed {
                    log_debug(&format!(
                        "液态玻璃按背景选择墨色: 字形区 {:.3}..{:.3}（中位 {:.3}），页脚区 {:.3}..{:.3}（中位 {:.3}），状态点 {:.3}..{:.3}，{}",
                        luma.glyph.min,
                        luma.glyph.max,
                        luma.glyph.median,
                        luma.footer.min,
                        luma.footer.max,
                        luma.footer.median,
                        luma.dot.min,
                        luma.dot.max,
                        if wanted { "深色墨" } else { "浅色墨" }
                    ));
                }
            }
        }
        let source = self.refract.as_ref().and_then(|cap| {
            cap.srv().cloned().map(|srv| {
                let (src_size, src_offset, src_scale) = cap.source_info();
                (srv, src_size, src_offset, src_scale)
            })
        });
        let Some((srv, src_size, src_offset, src_scale)) = source else {
            return false;
        };
        match self.graphics.update_refraction(
            target.width as u32,
            target.height as u32,
            src_size,
            src_offset,
            src_scale,
            &srv,
            target.px_scale,
            blur,
            self.ink_on_light,
            on,
            spec,
            motion,
        ) {
            Ok(()) => {
                if self.refract_fade_start.is_none() {
                    self.refract_fade_start = Some(draw_at);
                }
                if !self.refraction_frame_logged {
                    self.refraction_frame_logged = true;
                    log_info("液态玻璃实时折射首帧已生效");
                }
                self.update_refraction_fade(draw_at);
                if fresh {
                    self.record_present(draw_at);
                }
                self.last_spec = spec;
                self.last_motion = motion;
                self.last_spec_draw = Some(draw_at);
                true
            }
            Err(e) => {
                self.fail_refraction(target, format!("实时折射绘制失败，回退实时玻璃: {e}"));
                false
            }
        }
    }

    /// Accumulates frame interval and render-work statistics and logs a
    /// compact diagnostic line every 60 presented frames.
    fn record_present(&mut self, started_at: Instant) {
        let now = Instant::now();
        let work_ms = now.saturating_duration_since(started_at).as_secs_f64() * 1000.0;
        if let Some(previous) = self.last_present_at {
            self.present_interval_sum_ms +=
                now.saturating_duration_since(previous).as_secs_f64() * 1000.0;
            self.present_intervals += 1;
        }
        self.last_present_at = Some(now);
        self.present_work_sum_ms += work_ms;
        self.present_count += 1;
        if self.present_count >= 60 {
            let interval = if self.present_intervals > 0 {
                self.present_interval_sum_ms / self.present_intervals as f64
            } else {
                0.0
            };
            log_debug(&format!(
                "液态玻璃帧诊断: 平均帧间隔 {:.2} ms，平均处理耗时 {:.2} ms（{} 帧）",
                interval,
                self.present_work_sum_ms / self.present_count as f64,
                self.present_count
            ));
            self.present_count = 0;
            self.present_intervals = 0;
            self.present_interval_sum_ms = 0.0;
            self.present_work_sum_ms = 0.0;
        }
    }

    fn update_refraction_fade(&mut self, now: Instant) {
        let Some(start) = self.refract_fade_start else {
            return;
        };
        let t = (now.saturating_duration_since(start).as_secs_f32() * 1000.0 / REFRACTION_FADE_MS)
            .clamp(0.0, 1.0);
        self.graphics.set_refraction_opacity(ease_out_cubic(t));
    }

    fn show_windows(&mut self, target: &TargetInfo) {
        let s = target.px_scale;
        let pad_x = (SHADOW_PAD_X_DP * s).round() as i32;
        let pad_top = (SHADOW_PAD_TOP_DP * s).round() as i32;
        let (win_w, win_h) = surface_dims(s);
        let was_visible = unsafe { IsWindowVisible(self.hwnd).as_bool() };
        unsafe {
            if !was_visible {
                let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
                let _ = SetWindowPos(
                    self.hwnd,
                    Some(HWND_TOPMOST),
                    target.x - pad_x,
                    target.y - pad_top,
                    win_w as i32,
                    win_h as i32,
                    SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
                if self.host_glass.is_some() {
                    let _ = ShowWindow(self.glass_hwnd, SW_SHOWNOACTIVATE);
                    let _ = SetWindowPos(
                        self.glass_hwnd,
                        Some(self.hwnd),
                        target.x,
                        target.y,
                        target.width,
                        target.height,
                        SWP_NOACTIVATE | SWP_SHOWWINDOW,
                    );
                }
                // Keep the invisible mirror above our own windows; an occluded
                // layered window stops presenting fresh frames to WGC.
                if let Some(mag) = &self.magnifier {
                    let _ = SetWindowPos(
                        mag.hwnd(),
                        Some(HWND_TOPMOST),
                        0,
                        0,
                        0,
                        0,
                        SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
                    );
                    mag.refresh_filters(self.hwnd, self.glass_hwnd);
                }
            } else {
                let _ = SetWindowPos(
                    self.hwnd,
                    None,
                    target.x - pad_x,
                    target.y - pad_top,
                    win_w as i32,
                    win_h as i32,
                    SWP_NOACTIVATE | SWP_NOZORDER | SWP_SHOWWINDOW,
                );
                if self.host_glass.is_some() {
                    let _ = SetWindowPos(
                        self.glass_hwnd,
                        None,
                        target.x,
                        target.y,
                        target.width,
                        target.height,
                        SWP_NOACTIVATE | SWP_NOZORDER | SWP_SHOWWINDOW,
                    );
                }
            }
        }
        // Re-assert selective DDA exclusion after every show/reposition.
        self.keep_dda_excluded(Instant::now(), true);
    }

    /// Window stacked directly above the OSD in z-order (another topmost
    /// window such as a taskbar thumbnail preview), or null when the OSD is on
    /// top.
    fn window_above(&self) -> HWND {
        unsafe { GetWindow(self.hwnd, GW_HWNDPREV).unwrap_or_default() }
    }

    /// Visible windows of other processes stacked above the OSD, expressed as
    /// normalized card-space rects. The ink probe skips grid cells covered by
    /// these rects so a transient popup cannot decide the glyph polarity.
    fn occluder_rects(&self, target: &TargetInfo) -> Vec<[f32; 4]> {
        let self_pid = unsafe { GetCurrentProcessId() };
        let card_w = target.width.max(1) as f32;
        let card_h = target.height.max(1) as f32;
        let mut rects = Vec::new();
        let mut current = self.hwnd;
        for _ in 0..64 {
            let above = match unsafe { GetWindow(current, GW_HWNDPREV) } {
                Ok(h) if !h.0.is_null() => h,
                _ => break,
            };
            current = above;
            if above == self.hwnd || above == self.glass_hwnd {
                continue;
            }
            let mut pid = 0u32;
            unsafe {
                GetWindowThreadProcessId(above, Some(&mut pid));
            }
            if pid == self_pid || !unsafe { IsWindowVisible(above).as_bool() } {
                continue;
            }
            let mut cloaked: u32 = 0;
            if unsafe {
                DwmGetWindowAttribute(
                    above,
                    DWMWA_CLOAKED,
                    &mut cloaked as *mut u32 as *mut c_void,
                    size_of::<u32>() as u32,
                )
            }
            .is_ok()
                && cloaked != 0
            {
                continue;
            }
            let mut rect = RECT::default();
            let extended = unsafe {
                DwmGetWindowAttribute(
                    above,
                    DWMWA_EXTENDED_FRAME_BOUNDS,
                    &mut rect as *mut RECT as *mut c_void,
                    size_of::<RECT>() as u32,
                )
            };
            if extended.is_err() || rect.right <= rect.left || rect.bottom <= rect.top {
                rect = RECT::default();
                if unsafe { GetWindowRect(above, &mut rect) }.is_err()
                    || rect.right <= rect.left
                    || rect.bottom <= rect.top
                {
                    continue;
                }
            }
            let nx0 = (rect.left - target.x) as f32 / card_w;
            let ny0 = (rect.top - target.y) as f32 / card_h;
            let nx1 = (rect.right - target.x) as f32 / card_w;
            let ny1 = (rect.bottom - target.y) as f32 / card_h;
            if nx1 <= 0.0 || ny1 <= 0.0 || nx0 >= 1.0 || ny0 >= 1.0 {
                continue;
            }
            rects.push([
                nx0.clamp(0.0, 1.0),
                ny0.clamp(0.0, 1.0),
                nx1.clamp(0.0, 1.0),
                ny1.clamp(0.0, 1.0),
            ]);
        }
        rects
    }

    /// DWM drops `WCA_EXCLUDED_FROM_DDA` when another topmost window (such as
    /// a taskbar thumbnail preview) changes the z-order. Re-applying the
    /// attribute is throttled: it runs immediately when the window directly
    /// above the OSD changes (or when forced after show/reposition), and only
    /// at `DDA_REFRESH_INTERVAL` otherwise, instead of on every frame. A
    /// z-order change above the card also re-probes the ink immediately.
    fn keep_dda_excluded(&mut self, now: Instant, force: bool) {
        let above = self.window_above();
        let changed = self.last_above != Some(above);
        if changed {
            self.last_above = Some(above);
            if self.phase != Phase::Idle && self.refract.is_some() {
                self.ink_force_probe = true;
            }
        }
        let stale = self
            .dda_refresh_at
            .is_none_or(|at| now.saturating_duration_since(at) >= DDA_REFRESH_INTERVAL);
        if !(force || changed || stale) {
            return;
        }
        let _ = exclude_window_from_dda(self.hwnd);
        if !self.glass_hwnd.0.is_null() {
            let _ = exclude_window_from_dda(self.glass_hwnd);
        }
        self.dda_refresh_at = Some(now);
    }
    fn hide_windows(&self) {
        if let Some(mag) = &self.magnifier {
            mag.hide();
        }
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
            if self.host_glass.is_some() {
                let _ = ShowWindow(self.glass_hwnd, SW_HIDE);
            }
        }
    }

    fn backdrop_matches(&self, target: &TargetInfo, blur: u32) -> bool {
        self.backdrop_blur == blur
            && self.backdrop_rect.is_some_and(|(x, y, w, h, s)| {
                x == target.x
                    && y == target.y
                    && w == target.width
                    && h == target.height
                    && (s - target.px_scale).abs() < 0.001
            })
    }

    fn refresh_backdrop(&mut self, target: &TargetInfo, blur: u32) -> Result<(), String> {
        let pixels = render_backdrop(
            target.x,
            target.y,
            target.width as u32,
            target.height as u32,
            target.px_scale,
            blur,
        )?;
        unsafe {
            let pad_x = SHADOW_PAD_X_DP * target.px_scale;
            let pad_top = SHADOW_PAD_TOP_DP * target.px_scale;
            let _ = self.graphics.backdrop_visual.SetOffsetX2(pad_x);
            let _ = self.graphics.backdrop_visual.SetOffsetY2(pad_top);
        }
        self.graphics
            .update_backdrop(target.width as u32, target.height as u32, &pixels)?;
        self.backdrop_rect = Some((
            target.x,
            target.y,
            target.width,
            target.height,
            target.px_scale,
        ));
        self.backdrop_blur = blur;
        Ok(())
    }

    fn set_timer(&mut self, mode: TimerMode) {
        if self.timer_mode == mode {
            return;
        }
        unsafe {
            match mode {
                TimerMode::Disarmed => {
                    let _ = CancelWaitableTimer(self.timer);
                    self.timer_mode = TimerMode::Disarmed;
                }
                TimerMode::Animate => {
                    let due: i64 = -1;
                    match SetWaitableTimer(
                        self.timer,
                        &due,
                        ANIMATION_TICK_MS as i32,
                        None,
                        None,
                        false,
                    ) {
                        Ok(()) => self.timer_mode = mode,
                        Err(e) => log_error(&format!("SetWaitableTimer 失败: {e}")),
                    }
                }
                TimerMode::Deadline(deadline) => {
                    let remaining = deadline.saturating_duration_since(Instant::now());
                    let units = (remaining.as_nanos() / 100).max(1).min(i64::MAX as u128);
                    let due: i64 = -(units as i64);
                    match SetWaitableTimer(self.timer, &due, 0, None, None, false) {
                        Ok(()) => self.timer_mode = mode,
                        Err(e) => log_error(&format!("SetWaitableTimer 失败: {e}")),
                    }
                }
                TimerMode::Poll(period) => {
                    let due: i64 = -1;
                    match SetWaitableTimer(self.timer, &due, period as i32, None, None, false) {
                        Ok(()) => self.timer_mode = mode,
                        Err(e) => log_error(&format!("SetWaitableTimer 失败: {e}")),
                    }
                }
            }
        }
    }

    /// One-shot wake-up needed while holding: the fade-out deadline, or the
    /// first-frame grace period while a capture has not delivered yet.
    fn next_deadline(&self) -> Option<Instant> {
        let mut deadline = match self.phase {
            Phase::Hold => Some(self.hold_deadline),
            _ => None,
        };
        if self.magnifier_active {
            if let (Some(started), Some(cap)) = (self.refract_started, self.refract.as_ref()) {
                if cap.frame_time().is_none() {
                    let timeout = started + Duration::from_millis(FIRST_FRAME_TIMEOUT_MS);
                    deadline = Some(deadline.map_or(timeout, |d| d.min(timeout)));
                }
            }
        }
        deadline
    }

    /// Keeps the waitable timer aligned with the current phase: periodic ticks
    /// only while animating, one-shot wake-ups while holding, disarmed when idle.
    fn sync_timer(&mut self, now: Instant) {
        if self.phase == Phase::Idle {
            self.set_timer(TimerMode::Disarmed);
            return;
        }
        let spring_active = self.phase == Phase::Hold
            && now.saturating_duration_since(self.fade_start).as_secs_f32() * 1000.0
                < ENTER_SPRING_MS;
        let animating = matches!(self.phase, Phase::FadeIn | Phase::FadeOut)
            || self.cross_start.is_some()
            || self.pulse_start.is_some()
            || self.sweep_start.is_some()
            || self.pointer_light.energy() > 0.01
            || spring_active;
        if self.refract.as_ref().is_some_and(|cap| cap.is_desktop()) {
            // The duplication poll drives entrance/pulse/sweep animation
            // smoothly at 2 ms while frames are moving, then relaxes to a
            // 16 ms cadence once the desktop has been static for a while. The
            // first new frame switches back to 2 ms immediately.
            let fresh = self
                .refract
                .as_ref()
                .and_then(|cap| cap.frame_time())
                .is_some_and(|at| {
                    now.saturating_duration_since(at)
                        < Duration::from_millis(DESKTOP_FRESH_GRACE_MS)
                });
            let period = if animating || fresh {
                DESKTOP_POLL_MS
            } else {
                DESKTOP_IDLE_POLL_MS
            };
            self.set_timer(TimerMode::Poll(period));
        } else if animating {
            self.set_timer(TimerMode::Animate);
        } else if let Some(deadline) = self.next_deadline() {
            self.set_timer(TimerMode::Deadline(deadline));
        } else {
            self.set_timer(TimerMode::Disarmed);
        }
    }

    fn ensure_surfaces(
        &mut self,
        target: &TargetInfo,
        light: bool,
        lang: Lang,
    ) -> Result<(), String> {
        let (surf_w, surf_h) = surface_dims(target.px_scale);
        let needs_rebuild = match &self.surfaces {
            Some(set) => {
                set.width != surf_w
                    || set.height != surf_h
                    || (set.px_scale - target.px_scale).abs() > 0.001
                    || set.lang != lang
            }
            None => true,
        };
        if needs_rebuild {
            let set = self
                .graphics
                .build_surfaces(surf_w, surf_h, target.px_scale, lang)?;
            self.surfaces = Some(set);
            if let Some(set) = &self.surfaces {
                if let Some((key, on)) = self.current {
                    let idx = surface_index(self.ink_on_light, key, on);
                    let _ = self.graphics.set_current_surface(&set.surfaces[idx]);
                }
                if let Some((key, on)) = self.incoming {
                    let idx = surface_index(self.ink_on_light, key, on);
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
        }
        Ok(())
    }

    fn refresh_ink_surfaces(&mut self) {
        if let Some(set) = &self.surfaces {
            if let Some((key, on)) = self.current {
                let idx = surface_index(self.ink_on_light, key, on);
                let _ = self.graphics.set_current_surface(&set.surfaces[idx]);
            }
            if let Some((key, on)) = self.incoming {
                let idx = surface_index(self.ink_on_light, key, on);
                let _ = self.graphics.set_incoming_surface(&set.surfaces[idx]);
            }
        }
    }

    /// Material-only fallback (no live refraction): follow the user's theme.
    fn use_theme_ink(&mut self) {
        if self.ink_on_light != self.current_light {
            self.ink_on_light = self.current_light;
            self.refresh_ink_surfaces();
        }
        self.ink_probed = false;
        self.ink_dynamic = false;
    }

    fn apply_root(&mut self, alpha: f32, scale_x: f32, scale_y: f32, cfg_opacity: f32) {
        let opacity = (alpha * cfg_opacity).clamp(0.0, 1.0);
        let cx = (SHADOW_PAD_X_DP + 90.0) * self.current_px_scale;
        let cy = (SHADOW_PAD_TOP_DP + 70.0) * self.current_px_scale;
        let matrix = Matrix3x2 {
            m11: scale_x,
            m12: 0.0,
            m21: 0.0,
            m22: scale_y,
            m31: cx * (1.0 - scale_x),
            m32: cy * (1.0 - scale_y),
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
        if let Some(glass) = &self.host_glass {
            // Once the refraction layer owns the card pixels, stop blurring
            // the backdrop underneath it: otherwise the frosted HostBackdrop
            // shows through the rim as a second, mismatched blur.
            let refract_live = self
                .refract
                .as_ref()
                .is_some_and(|cap| cap.frame_time().is_some());
            let glass_blur = if refract_live { 0 } else { self.glass_blur };
            if let Err(e) = glass.apply(opacity, scale_x, scale_y, glass_blur) {
                log_error(&format!("实时玻璃参数更新失败: {e}"));
            }
        }
        self.last_alpha = alpha;
        self.last_scale_x = scale_x;
        self.last_scale_y = scale_y;
        self.last_cfg_opacity = cfg_opacity;
    }

    fn finish_crossfade(&mut self) {
        if let Some(incoming) = self.incoming.take() {
            if let Some(set) = &self.surfaces {
                let idx = surface_index(self.ink_on_light, incoming.0, incoming.1);
                let _ = self.graphics.set_current_surface(&set.surfaces[idx]);
            }
            self.current = Some(incoming);
        }
        self.cross_start = None;
        self.graphics.reset_liquid_morph();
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
        // An exclusive-fullscreen app owns the display; do not intrude.
        if fullscreen_exclusive_active() {
            return;
        }
        let target = compute_target(&cfg);
        if foreground_covers_monitor(foreground, &target, self.hwnd, self.glass_hwnd) {
            return;
        }
        let now = Instant::now();
        let duration = Duration::from_millis(cfg.osd.duration_ms as u64);
        // Live position feedback / repeated triggers for the same state only
        // refresh the hold deadline; avoid rebuilding capture and surfaces.
        if matches!(self.phase, Phase::FadeIn | Phase::Hold)
            && self.current_target == Some(target)
            && self.current == Some((key, on))
            && self.incoming.is_none()
            && self.cross_start.is_none()
        {
            self.last_foreground = foreground;
            self.hold_deadline = now + duration;
            self.sync_timer(now);
            return;
        }
        let light = resolve_theme(&cfg);
        let lang = Lang::from_code(&cfg.general.language);
        if self.phase == Phase::Idle || cfg.osd.blur_percent > 0 {
            self.ink_on_light = light;
            self.ink_probed = false;
            self.ink_dynamic = false;
        }
        if let Err(e) = self.ensure_surfaces(&target, light, lang) {
            log_error(&format!("OSD 表面准备失败: {e}"));
            return;
        }
        self.last_foreground = foreground;
        self.last_cfg_opacity = cfg.osd.opacity;
        let was_visible = self.phase != Phase::Idle;
        let blur = cfg.osd.blur_percent;
        if self.host_glass.is_some() {
            self.prepare_host_glass(&target, blur);
        } else if !was_visible || !self.backdrop_matches(&target, blur) {
            if was_visible {
                unsafe {
                    let _ = ShowWindow(self.hwnd, SW_HIDE);
                }
            }
            if let Err(e) = self.refresh_backdrop(&target, blur) {
                log_error(&format!("OSD 背景抓取失败: {e}"));
            }
        }
        self.current_target = Some(target);
        if cfg.osd.real_glass && self.can_use_refraction() {
            self.begin_refraction(&target, foreground, true);
            self.poll_refraction(&target, blur, on);
        } else {
            if !cfg.osd.real_glass {
                self.refraction_gate_logged = false;
            }
            self.stop_refraction();
        }
        let idx = surface_index(self.ink_on_light, key, on);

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
                self.graphics.reset_liquid_morph();
                self.fade_from = 0.0;
                self.fade_scale_from_x = DROPLET_SCALE_X;
                self.fade_scale_from_y = DROPLET_SCALE_Y;
                // Capture setup and the first refraction frame happen before
                // this branch. Anchor the entrance after that work so a slow
                // first frame cannot skip straight to the fully bloomed card.
                let anim_start = Instant::now();
                self.fade_start = anim_start;
                self.sweep_start = Some(anim_start);
                self.pulse_start = None;
                self.last_pointer_at = anim_start;
                self.light_dir = self.pointer_light.prime(&target);
                self.hold_deadline = anim_start + duration;
                self.phase = Phase::FadeIn;
                self.apply_root(0.0, DROPLET_SCALE_X, DROPLET_SCALE_Y, cfg.osd.opacity);
                self.show_windows(&target);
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
                self.graphics.reset_liquid_morph();
                self.fade_from = self.last_alpha.clamp(0.0, 1.0);
                self.fade_scale_from_x = self.last_scale_x;
                self.fade_scale_from_y = self.last_scale_y;
                let anim_start = Instant::now();
                self.fade_start = anim_start;
                self.sweep_start = Some(anim_start);
                self.pulse_start = None;
                self.last_pointer_at = anim_start;
                self.light_dir = self.pointer_light.prime(&target);
                self.hold_deadline = anim_start + duration;
                self.phase = Phase::FadeIn;
                self.show_windows(&target);
                self.apply_root(
                    self.last_alpha,
                    self.last_scale_x,
                    self.last_scale_y,
                    cfg.osd.opacity,
                );
            }
            Phase::FadeIn | Phase::Hold => {
                self.hold_deadline = now + duration;
                self.show_windows(&target);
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
                    self.pulse_start = Some(now);
                    self.sweep_start = Some(now);
                }
                self.apply_root(
                    self.last_alpha,
                    self.last_scale_x,
                    self.last_scale_y,
                    cfg.osd.opacity,
                );
            }
        }
        self.sync_timer(now);
    }

    fn handle_config_changed(&mut self) {
        let cfg = self.store.snapshot();
        let light = resolve_theme(&cfg);
        if cfg.osd.real_glass {
            self.graphics.warm_refraction();
        }
        // A theme, display, DPI or settings change must re-probe the backdrop
        // immediately instead of waiting for the periodic probe interval.
        self.ink_force_probe = true;
        if matches!(self.phase, Phase::Idle | Phase::FadeOut) {
            return;
        }
        let target = compute_target(&cfg);
        let target_changed = self.current_target != Some(target);
        let lang = Lang::from_code(&cfg.general.language);
        if let Err(e) = self.ensure_surfaces(&target, light, lang) {
            log_error(&format!("OSD 配置刷新失败: {e}"));
            return;
        }
        let blur = cfg.osd.blur_percent;
        if self.host_glass.is_some() {
            self.prepare_host_glass(&target, blur);
        } else if target_changed && !self.backdrop_matches(&target, blur) {
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
            if let Err(e) = self.refresh_backdrop(&target, blur) {
                log_error(&format!("OSD 背景刷新失败: {e}"));
            }
        }
        self.current_target = Some(target);
        let on = self
            .incoming
            .map(|(_, on)| on)
            .or(self.current.map(|(_, on)| on))
            .unwrap_or(false);
        if cfg.osd.real_glass && self.can_use_refraction() {
            self.begin_refraction(&target, self.last_foreground, true);
            self.poll_refraction(&target, blur, on);
        } else {
            if !cfg.osd.real_glass {
                self.refraction_gate_logged = false;
            }
            self.stop_refraction();
        }
        self.last_cfg_opacity = cfg.osd.opacity;
        self.apply_root(
            self.last_alpha,
            self.last_scale_x,
            self.last_scale_y,
            cfg.osd.opacity,
        );
        if target_changed {
            self.show_windows(&target);
        }
        self.sync_timer(Instant::now());
    }
    fn tick(&mut self, now: Instant) {
        if self.phase == Phase::Idle {
            self.set_timer(TimerMode::Disarmed);
            return;
        }
        self.keep_dda_excluded(now, false);
        let phase_before = self.phase;
        if let Some(target) = self.current_target {
            let dt_ms = now
                .saturating_duration_since(self.last_pointer_at)
                .as_secs_f32()
                * 1000.0;
            self.last_pointer_at = now;
            self.light_dir = self.pointer_light.advance(&target, dt_ms);
        }
        if let Some(start) = self.sweep_start {
            let elapsed = now.saturating_duration_since(start).as_secs_f32() * 1000.0;
            if elapsed >= SWEEP_MS {
                self.sweep_start = None;
            }
        }
        if self.refract.is_some() || self.refract_attempt.is_some() {
            if let Some(target) = self.current_target {
                if self.magnifier_active {
                    if let Some(mag) = &self.magnifier {
                        if let Some(region) = self.capture_region {
                            mag.refresh_source(
                                region.x,
                                region.y,
                                region.width as i32,
                                region.height as i32,
                            );
                        }
                    }
                    if self.refract.is_none() {
                        self.magnifier_failed = true;
                        self.magnifier_active = false;
                        if let Some(mag) = &self.magnifier {
                            mag.hide();
                        }
                        self.refract_attempt = None;
                        self.refract_key = None;
                        self.begin_refraction(&target, foreground_window(), false);
                    } else {
                        let never_got_frame = self
                            .refract
                            .as_ref()
                            .is_some_and(|cap| cap.frame_time().is_none())
                            && self.refract_started.is_some_and(|started| {
                                now.saturating_duration_since(started)
                                    > Duration::from_millis(FIRST_FRAME_TIMEOUT_MS)
                            });
                        if never_got_frame {
                            log_warn("液态玻璃背景采样超过 0.45 秒未收到首帧，回退窗口采样");
                            self.refract = None;
                            self.refract_key = None;
                            self.refract_started = None;
                            self.refract_fade_start = None;
                            self.capture_region = None;
                            self.magnifier_failed = true;
                            self.magnifier_active = false;
                            if let Some(mag) = &self.magnifier {
                                mag.hide();
                            }
                            self.refract_attempt = None;
                            self.graphics.disable_refraction();
                            self.use_theme_ink();
                            self.begin_refraction(&target, foreground_window(), false);
                        }
                    }
                }
            }
        }
        // Duck out of the way of exclusive-fullscreen games and presentations.
        if self.phase != Phase::FadeOut
            && self
                .last_fullscreen_check
                .is_none_or(|at| now.saturating_duration_since(at) >= FULLSCREEN_CHECK_INTERVAL)
        {
            self.last_fullscreen_check = Some(now);
            let fullscreen = fullscreen_exclusive_active()
                || self.current_target.is_some_and(|target| {
                    foreground_covers_monitor(
                        foreground_window(),
                        &target,
                        self.hwnd,
                        self.glass_hwnd,
                    )
                });
            if fullscreen {
                self.phase = Phase::FadeOut;
                self.fade_start = now;
                self.fade_from = self.last_alpha.clamp(0.0, 1.0);
            }
        }
        if self.phase == Phase::Hold && now >= self.hold_deadline {
            self.phase = Phase::FadeOut;
            self.fade_start = self.hold_deadline;
            self.fade_from = 1.0;
        }

        let mut alpha = self.last_alpha;
        let mut scale_x = self.last_scale_x;
        let mut scale_y = self.last_scale_y;

        match self.phase {
            Phase::FadeIn => {
                let elapsed = now.saturating_duration_since(self.fade_start).as_secs_f32() * 1000.0;
                let t = (elapsed / FADE_IN_MS).clamp(0.0, 1.0);
                alpha = self.fade_from + (1.0 - self.fade_from) * ease_out_cubic(t);
                let sx = spring_step(elapsed, ENTER_OMEGA_X, ENTER_ZETA_X);
                let sy = spring_step(elapsed, ENTER_OMEGA_Y, ENTER_ZETA_Y);
                scale_x = self.fade_scale_from_x + (1.0 - self.fade_scale_from_x) * sx;
                scale_y = self.fade_scale_from_y + (1.0 - self.fade_scale_from_y) * sy;
                if t >= 1.0 {
                    alpha = 1.0;
                    self.phase = Phase::Hold;
                }
            }
            Phase::Hold => {
                alpha = 1.0;
                let elapsed = now.saturating_duration_since(self.fade_start).as_secs_f32() * 1000.0;
                if elapsed < ENTER_SPRING_MS {
                    let sx = spring_step(elapsed, ENTER_OMEGA_X, ENTER_ZETA_X);
                    let sy = spring_step(elapsed, ENTER_OMEGA_Y, ENTER_ZETA_Y);
                    scale_x = self.fade_scale_from_x + (1.0 - self.fade_scale_from_x) * sx;
                    scale_y = self.fade_scale_from_y + (1.0 - self.fade_scale_from_y) * sy;
                } else {
                    scale_x = 1.0;
                    scale_y = 1.0;
                }
            }
            Phase::FadeOut => {
                let t = ((now.saturating_duration_since(self.fade_start).as_secs_f32() * 1000.0)
                    / FADE_OUT_MS)
                    .clamp(0.0, 1.0);
                if t >= 1.0 {
                    self.apply_root(0.0, 1.0, 1.0, self.last_cfg_opacity);
                    self.stop_refraction();
                    self.current_target = None;
                    self.hide_windows();
                    self.phase = Phase::Idle;
                    self.current = None;
                    self.incoming = None;
                    self.cross_start = None;
                    self.last_alpha = 0.0;
                    self.last_scale_x = 1.0;
                    self.last_scale_y = 1.0;
                    self.set_timer(TimerMode::Disarmed);
                    trim_working_set();
                    return;
                } else {
                    let collapse = ease_in(t);
                    alpha = self.fade_from * (1.0 - collapse);
                    scale_x = 1.0 - (1.0 - DROPLET_SCALE_X) * collapse;
                    scale_y = 1.0 - (1.0 - DROPLET_SCALE_Y) * collapse;
                }
            }
            Phase::Idle => {}
        }

        // A state change pulses the card with a quick spring dip-and-bounce.
        let mut pulse_active = false;
        if let Some(start) = self.pulse_start {
            let elapsed = now.saturating_duration_since(start).as_secs_f32() * 1000.0;
            if elapsed >= PULSE_MS {
                self.pulse_start = None;
            } else {
                pulse_active = true;
                let sx = spring_step(elapsed, PULSE_OMEGA_X, PULSE_ZETA_X);
                let sy = spring_step(elapsed, PULSE_OMEGA_Y, PULSE_ZETA_Y);
                scale_x *= 1.0 - PULSE_AMP_X * (1.0 - sx);
                scale_y *= 1.0 - PULSE_AMP_Y * (1.0 - sy);
            }
        }
        let sweep_active = self.sweep_start.is_some();

        if let Some(start) = self.cross_start {
            let t = ((now.saturating_duration_since(start).as_secs_f32() * 1000.0) / CROSSFADE_MS)
                .clamp(0.0, 1.0);
            let e = smoothstep01(t);
            // The outgoing surface stretches slightly as it dissolves while
            // the incoming one condenses from a taller, narrower droplet.
            // Both return exactly to identity when the crossfade completes.
            let (out_sx, out_sy, in_sx, in_sy) = liquid_morph_scales(t);
            self.graphics
                .set_liquid_morph(out_sx, out_sy, in_sx, in_sy, self.current_px_scale);
            unsafe {
                let _ = self.graphics.current_effect.SetOpacity2(1.0 - e);
                let _ = self.graphics.incoming_effect.SetOpacity2(e);
            }
            if t >= 1.0 {
                self.finish_crossfade();
            }
        }

        let mut frame_presented = false;
        if self.refract.is_some() {
            // Both capture kinds re-shade here: desktop duplication always
            // polls, while window capture only receives ticks during animation,
            // which lets the pulse and pointer energy reach the shader too.
            // `poll_refraction` skips redraws when neither spec nor motion moved.
            if let Some(target) = self.current_target {
                let on = self
                    .incoming
                    .map(|(_, on)| on)
                    .or(self.current.map(|(_, on)| on))
                    .unwrap_or(false);
                frame_presented = self.poll_refraction(&target, self.glass_blur, on);
            }
        }
        self.update_refraction_fade(now);
        let refract_fading = self.refract_fade_start.is_some_and(|start| {
            now.saturating_duration_since(start) < Duration::from_millis(REFRACTION_FADE_MS as u64)
        });
        let spring_active = self.phase == Phase::Hold
            && now.saturating_duration_since(self.fade_start).as_secs_f32() * 1000.0
                < ENTER_SPRING_MS;
        let animating = phase_before != self.phase
            || matches!(self.phase, Phase::FadeIn | Phase::FadeOut)
            || self.cross_start.is_some()
            || pulse_active
            || sweep_active
            || self.pointer_light.energy() > 0.01
            || spring_active;
        if animating || frame_presented || refract_fading {
            self.apply_root(alpha, scale_x, scale_y, self.last_cfg_opacity);
        }
        self.sync_timer(now);
    }

    /// Wakes when Windows Graphics Capture signals a fresh frame. The frame is
    /// polled, rendered and presented together with the root state in one
    /// DComp Commit, so no fixed 6 ms polling loop is needed while holding.
    fn on_frame(&mut self, now: Instant) {
        if self.phase == Phase::Idle {
            return;
        }
        let Some(target) = self.current_target else {
            return;
        };
        if self.refract.is_none() {
            return;
        }
        if self.magnifier_active {
            if let Some(mag) = &self.magnifier {
                if let Some(region) = self.capture_region {
                    mag.refresh_source(
                        region.x,
                        region.y,
                        region.width as i32,
                        region.height as i32,
                    );
                }
            }
        } else {
            // Fallback: follow the window behind the OSD when the mirror is
            // unavailable, re-evaluated on each delivered frame.
            let fg = foreground_window();
            let desired = pick_capture_window(&target, fg, self.hwnd, self.glass_hwnd);
            if desired.0.is_null() {
                self.stop_refraction();
                return;
            }
            let changed = match &self.refract {
                Some(cap) => cap.window() != desired,
                None => self.refract_attempt.map(|a| a.window) != Some(desired),
            };
            if changed {
                self.ensure_refraction_capture(&target, desired);
                if self.refract.is_none() {
                    return;
                }
            }
        }
        let on = self
            .incoming
            .map(|(_, on)| on)
            .or(self.current.map(|(_, on)| on))
            .unwrap_or(false);
        self.poll_refraction(&target, self.glass_blur, on);
        if self.refract.is_some() {
            self.update_refraction_fade(now);
            self.apply_root(
                self.last_alpha,
                self.last_scale_x,
                self.last_scale_y,
                self.last_cfg_opacity,
            );
        }
        self.sync_timer(now);
    }

    fn run(&mut self) {
        loop {
            let mut handles: Vec<HANDLE> = Vec::with_capacity(2);
            let timer_index = if self.timer_mode != TimerMode::Disarmed {
                let idx = handles.len();
                handles.push(self.timer);
                Some(idx)
            } else {
                None
            };
            let frame_index = match self.refract.as_ref().and_then(|cap| cap.wait_handle()) {
                Some(handle) => {
                    let idx = handles.len();
                    handles.push(handle);
                    Some(idx)
                }
                None => None,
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
            let base = windows::Win32::Foundation::WAIT_OBJECT_0.0;
            if let Some(idx) = timer_index {
                if wait.0 == base + idx as u32 {
                    let now = Instant::now();
                    self.tick(now);
                    continue;
                }
            }
            if let Some(idx) = frame_index {
                if wait.0 == base + idx as u32 {
                    let now = Instant::now();
                    self.on_frame(now);
                    continue;
                }
            }

            let mut msg = MSG::default();
            let mut saw_quit = false;
            unsafe {
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    if msg.message == WM_QUIT {
                        saw_quit = true;
                        break;
                    }
                    let mut handled = true;
                    if msg.hwnd == self.hwnd {
                        match msg.message {
                            WM_APP_OSD_SHOW => {
                                self.handle_show(msg.wParam.0, HWND(msg.lParam.0 as *mut c_void));
                            }
                            WM_APP_OSD_CONFIG => {
                                // Coalesce queued config updates; they all read the
                                // latest shared ConfigStore snapshot.
                                while PeekMessageW(
                                    &mut msg,
                                    Some(self.hwnd),
                                    WM_APP_OSD_CONFIG,
                                    WM_APP_OSD_CONFIG,
                                    PM_REMOVE,
                                )
                                .as_bool()
                                {}
                                self.handle_config_changed();
                            }
                            WM_APP_OSD_QUIT => {
                                saw_quit = true;
                                break;
                            }
                            WM_SETTINGCHANGE | WM_THEMECHANGED | WM_DISPLAYCHANGE
                            | WM_DPICHANGED => {
                                self.handle_config_changed();
                            }
                            _ => {
                                handled = false;
                            }
                        }
                    } else {
                        handled = false;
                    }
                    if !handled {
                        let _ = TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }
            }
            if saw_quit {
                self.set_timer(TimerMode::Disarmed);
                self.stop_refraction();
                self.hide_windows();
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
            w!("KeyLume OSD"),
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
        Ok(hwnd)
    }
}

fn log_error(message: &str) {
    crate::platform::log_error(message);
}

fn log_warn(message: &str) {
    crate::platform::log_warn(message);
}

fn log_info(message: &str) {
    crate::platform::log_line(message);
}

fn log_debug(message: &str) {
    crate::platform::log_debug(message);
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
        .name("KeyLume.Render".to_string())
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn osd_physical_size_tracks_effective_monitor_dpi() {
        assert_eq!(target_scale_and_size(96, 1.0), (1.0, 180, 140));
        assert_eq!(target_scale_and_size(120, 1.0), (1.25, 225, 175));
        assert_eq!(target_scale_and_size(144, 1.0), (1.5, 270, 210));
        assert_eq!(target_scale_and_size(120, 0.8), (1.0, 180, 140));
        // A DPI-unaware foreground's reported 96 must no longer reach this
        // calculation: the target monitor's 120 DPI still yields 225x175.
        assert_ne!(
            target_scale_and_size(120, 1.0),
            target_scale_and_size(96, 1.0)
        );
    }

    #[test]
    fn entrance_spring_blooms_with_a_gentle_overshoot_and_settles() {
        assert_eq!(spring_step(0.0, ENTER_OMEGA_X, ENTER_ZETA_X), 0.0);
        let mut peak_x: f32 = 0.0;
        let mut peak_y: f32 = 0.0;
        for step in 0..=ENTER_SPRING_MS as u32 {
            let ms = step as f32;
            let sx = spring_step(ms, ENTER_OMEGA_X, ENTER_ZETA_X);
            let sy = spring_step(ms, ENTER_OMEGA_Y, ENTER_ZETA_Y);
            peak_x = peak_x.max(sx);
            peak_y = peak_y.max(sy);
        }
        // Visible, Apple-like overshoot: the card actually blooms past 100%
        // and settles back instead of stopping with a hard clamp.
        assert!(peak_x > 1.02 && peak_x < 1.12, "peak_x={peak_x}");
        assert!(peak_y > 1.01 && peak_y < 1.08, "peak_y={peak_y}");
        // Overshoot stays inside the transparent shadow padding so the fixed
        // OSD window never clips the card silhouette.
        let max_scale_x = DROPLET_SCALE_X + (1.0 - DROPLET_SCALE_X) * peak_x;
        let max_scale_y = DROPLET_SCALE_Y + (1.0 - DROPLET_SCALE_Y) * peak_y;
        assert!(180.0 * (max_scale_x - 1.0) / 2.0 <= SHADOW_PAD_X_DP);
        assert!(140.0 * (max_scale_y - 1.0) / 2.0 <= SHADOW_PAD_TOP_DP);
        // Spring cadence is faster on X (horizontal spread) than Y (bloom).
        let early_x = spring_step(80.0, ENTER_OMEGA_X, ENTER_ZETA_X);
        let early_y = spring_step(80.0, ENTER_OMEGA_Y, ENTER_ZETA_Y);
        assert!(early_x > early_y);
        let settled = spring_step(ENTER_SPRING_MS, ENTER_OMEGA_X, ENTER_ZETA_X);
        assert!((settled - 1.0).abs() < 0.01, "settled={settled}");
    }

    #[test]
    fn state_change_pulse_dips_then_recovers() {
        let dip_x = 1.0 - PULSE_AMP_X * (1.0 - spring_step(0.0, PULSE_OMEGA_X, PULSE_ZETA_X));
        let dip_y = 1.0 - PULSE_AMP_Y * (1.0 - spring_step(0.0, PULSE_OMEGA_Y, PULSE_ZETA_Y));
        assert!(dip_x < 0.97 && dip_y < 0.96);
        let mut peak = 0.0f32;
        for step in 0..=PULSE_MS as u32 {
            let ms = step as f32;
            let sx = spring_step(ms, PULSE_OMEGA_X, PULSE_ZETA_X);
            let scale = 1.0 - PULSE_AMP_X * (1.0 - sx);
            peak = peak.max(scale);
        }
        assert!(peak > 1.0 && peak < 1.012, "peak={peak}");
    }

    #[test]
    fn liquid_morph_is_continuous_and_returns_to_identity() {
        let (cx0, cy0, ix0, iy0) = liquid_morph_scales(0.0);
        assert_eq!((cx0, cy0), (1.0, 1.0));
        assert!(ix0 < 0.94 && ix0 > 0.93, "incoming x start={ix0}");
        assert!(iy0 > 1.07 && iy0 < 1.08, "incoming y start={iy0}");
        let mid = liquid_morph_scales(0.45);
        assert!(
            mid.0 > 1.0 && mid.1 < 1.0,
            "outgoing should stretch: {mid:?}"
        );
        assert!(
            mid.2 > ix0 && mid.2 < 1.0,
            "incoming should condense: {mid:?}"
        );
        let (cx1, cy1, ix1, iy1) = liquid_morph_scales(1.0);
        for value in [cx1, cy1, ix1, iy1] {
            assert!((value - 1.0).abs() < 1e-6, "end scale was {value}");
        }
    }

    #[test]
    fn pulse_squeeze_starts_compressed_and_settles() {
        assert!((pulse_squeeze(0.0) - 1.0).abs() < 1e-6);
        assert!(pulse_squeeze(80.0) > 0.05);
        assert_eq!(pulse_squeeze(-1.0), 0.0);
        assert_eq!(pulse_squeeze(PULSE_MS), 0.0);
        let trough = (1..PULSE_MS as u32)
            .map(|ms| pulse_squeeze(ms as f32))
            .fold(f32::MAX, f32::min);
        assert!(trough < -0.001, "rebound trough={trough}");
        assert!(pulse_squeeze(PULSE_MS - 1.0).abs() < 0.02);
    }

    #[test]
    fn pointer_energy_tracks_speed_and_releases_smoothly() {
        let mut light = PointerLight::new();
        assert_eq!(light.energy(), 0.0);
        // Start pointing opposite the target so the spring builds high speed.
        light.dir = [-DEFAULT_LIGHT_DIR[0], -DEFAULT_LIGHT_DIR[1]];
        for _ in 0..30 {
            light.advance_toward(DEFAULT_LIGHT_DIR, 8.0);
        }
        let peak = light.energy();
        assert!(peak > 0.5 && peak <= 1.0, "peak={peak}");
        // Once settled, velocity and energy release smoothly toward zero.
        for _ in 0..240 {
            light.advance_toward(DEFAULT_LIGHT_DIR, 8.0);
        }
        assert!(light.energy() < peak * 0.1, "rest={}", light.energy());
        assert!(light.velocity[0].abs() < 1e-3 && light.velocity[1].abs() < 1e-3);
        // Direction settles on the normalized target.
        assert!((light.dir[0] - DEFAULT_LIGHT_DIR[0]).abs() < 0.01);
        assert!((light.dir[1] - DEFAULT_LIGHT_DIR[1]).abs() < 0.01);
    }
}
