use std::ffi::c_void;
use std::mem::{size_of, ManuallyDrop};
use std::sync::mpsc;
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use windows::core::{w, Interface, BOOL, PCWSTR};
use windows::Foundation::Numerics::Matrix3x2;
use windows::Win32::Foundation::{GetLastError, HANDLE, HWND, LPARAM, LRESULT, WPARAM};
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
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetSystemMetrics, GetTopWindow, GetWindow,
    GetWindowThreadProcessId, IsIconic, IsWindowVisible, LoadCursorW, PeekMessageW,
    RegisterClassExW, SetWindowPos, ShowWindow, SystemParametersInfoW, TranslateMessage,
    CS_HREDRAW, CS_VREDRAW, GW_HWNDNEXT, HWND_TOPMOST, IDC_ARROW, MSG, PM_NOREMOVE, PM_REMOVE,
    QS_ALLINPUT, SM_REMOTESESSION, SPI_GETHIGHCONTRAST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    SWP_NOZORDER, SWP_SHOWWINDOW, SW_HIDE, SW_SHOWNOACTIVATE, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
    WM_APP, WM_ERASEBKGND, WM_MOUSEACTIVATE, WM_NCHITTEST, WM_PAINT, WM_QUIT, WM_SETTINGCHANGE,
    WNDCLASSEXW, WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_EX_TRANSPARENT, WS_POPUP,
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
    visible_window_rect, CaptureRegion, RefractionCapture, RefractionPipeline,
};
use crate::platform::{
    foreground_window, module_instance, monitor_for_selection, monitor_for_window, monitor_metrics,
    system_theme_is_light, trim_working_set,
};

pub const WM_APP_OSD_SHOW: u32 = WM_APP + 10;
pub const WM_APP_OSD_CONFIG: u32 = WM_APP + 11;
pub const WM_APP_OSD_QUIT: u32 = WM_APP + 12;

const CLASS_NAME: PCWSTR = w!("KeyLume.Osd");
const REFRACTION_FADE_MS: f32 = 140.0;
const REFRACTION_POLL_INTERVAL: Duration = Duration::from_millis(16);

#[derive(Clone, Copy, PartialEq, Eq)]
struct RefractionKey {
    window: HWND,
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
    light: bool,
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
        light: bool,
        lang: Lang,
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
                            lang,
                        },
                    )
                    .map_err(|e| format!("绘制 {key:?} on={on} 失败: {e}"))?;
                }
                surfaces.push(surface);
            }
        }
        Ok(SurfaceSet {
            width,
            height,
            px_scale,
            light,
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
                Err(e) => log_error(&format!("折射着色器预热失败: {e}")),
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
        srv: &windows::Win32::Graphics::Direct3D11::ID3D11ShaderResourceView,
        px_scale: f32,
        blur_percent: u32,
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
            );
            match result {
                Ok(()) => {
                    self.dcomp
                        .Commit()
                        .map_err(|e| format!("折射 Commit 失败: {e}"))?;
                    Ok(())
                }
                Err(e) => {
                    let _ = self.refract_effect.SetOpacity2(0.0);
                    let _ = self.dcomp.Commit();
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
    let hmonitor = monitor_for_selection(&cfg.osd.monitor);
    let metrics = monitor_metrics(hmonitor);
    let mut dpi = metrics.dpi;
    if !foreground.0.is_null() && monitor_for_window(foreground) == hmonitor {
        let window_dpi = unsafe { GetDpiForWindow(foreground) };
        if window_dpi > 0 {
            dpi = window_dpi;
        }
    }
    let dpi_scale = dpi as f32 / 96.0;
    let px_scale = dpi_scale * cfg.osd.scale;
    let width = (180.0 * px_scale).round().max(1.0) as i32;
    let height = (140.0 * px_scale).round().max(1.0) as i32;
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
fn refraction_system_block_reason() -> Option<&'static str> {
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

struct RenderThread {
    store: Arc<ConfigStore>,
    hwnd: HWND,
    glass_hwnd: HWND,
    host_glass: Option<HostBackdrop>,
    glass_blur: u32,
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
    current_light: bool,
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
    last_refract_poll: Option<Instant>,
    capture_region: Option<CaptureRegion>,
    magnifier: Option<MagnifierHost>,
    magnifier_active: bool,
    magnifier_failed: bool,
    refraction_frame_logged: bool,
    refraction_gate_logged: bool,
    current_target: Option<TargetInfo>,
    last_tick: Instant,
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
                log_error(&format!("创建实时玻璃窗口失败，回退抓屏玻璃: {e}"));
                HWND::default()
            }
        };
        let host_glass = if glass_hwnd.0.is_null() {
            None
        } else {
            match HostBackdrop::new(glass_hwnd) {
                Ok(glass) => {
                    log_error("实时玻璃 HostBackdrop 初始化成功");
                    Some(glass)
                }
                Err(e) => {
                    log_error(&format!("实时玻璃初始化失败，回退抓屏玻璃: {e}"));
                    None
                }
            }
        };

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
            last_cfg_opacity: 1.0,
            last_foreground: HWND::default(),
            current_light: light,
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
            last_refract_poll: None,
            capture_region: None,
            magnifier: None,
            magnifier_active: false,
            magnifier_failed: false,
            refraction_frame_logged: false,
            refraction_gate_logged: false,
            current_target: None,
            last_tick: Instant::now(),
        };
        // Pre-render the six lock-key states once so the first key press can
        // present a frame immediately.
        let cfg = render.store.snapshot();
        let target = compute_target(&cfg, foreground_window());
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
        self.last_refract_poll = None;
        self.capture_region = None;
        if self.refract.is_some() {
            self.refract = None;
            self.graphics.disable_refraction();
        }
    }

    fn stop_refraction(&mut self) {
        self.refract_key = None;
        self.refract_attempt = None;
        self.refract_started = None;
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
                    log_error("液态玻璃背景采样初始化成功");
                    self.magnifier = Some(mag);
                }
                Err(e) => {
                    log_error(&format!("液态玻璃背景采样初始化失败，回退窗口采样: {e}"));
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
                log_error("液态玻璃背景采样启动失败，回退窗口采样");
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
                    log_error(&format!("液态玻璃折射已停用：{reason}，保持标准实时玻璃"));
                }
                false
            }
            None => {
                self.refraction_gate_logged = false;
                true
            }
        }
    }

    /// Starts refraction capture, preferring the invisible Magnifier mirror and
    /// falling back to capturing a covering window whenever the mirror or its
    /// WGC capture fails on the current machine.
    fn begin_refraction(&mut self, target: &TargetInfo, foreground: HWND, allow_mirror: bool) {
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
                log_error("液态玻璃背景采样捕获创建失败，回退窗口采样");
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
                self.last_refract_poll = None;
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
        let key = RefractionKey {
            window,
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
        self.last_refract_poll = None;
        self.capture_region = None;
        self.graphics.disable_refraction();
        self.refract_attempt = Some(key);
        match RefractionCapture::start(
            &self.graphics.d3d_device,
            window,
            cap_x,
            cap_y,
            cap_w,
            cap_h,
            offset_x,
            offset_y,
        ) {
            Ok(cap) => {
                self.refract = Some(cap);
                self.refract_key = Some(key);
                self.refract_started = Some(Instant::now());
                self.capture_region = Some(region);
                true
            }
            Err(e) => {
                log_error(&format!("实时折射初始化失败，继续使用实时玻璃: {e}"));
                false
            }
        }
    }

    fn fail_refraction(&mut self, target: &TargetInfo, message: String) {
        log_error(&message);
        let was_mirror = self.magnifier_active;
        self.refract = None;
        self.refract_key = None;
        self.refract_started = None;
        self.refract_fade_start = None;
        self.last_refract_poll = None;
        self.capture_region = None;
        self.graphics.disable_refraction();
        if was_mirror {
            self.magnifier_failed = true;
            self.magnifier_active = false;
            if let Some(mag) = &self.magnifier {
                mag.hide();
            }
            self.refract_attempt = None;
            self.begin_refraction(target, foreground_window(), false);
        }
    }

    fn poll_refraction(&mut self, target: &TargetInfo, blur: u32) {
        if self.refract.is_none() {
            return;
        }
        let poll_at = Instant::now();
        self.last_refract_poll = Some(poll_at);
        let poll = match self.refract.as_mut() {
            Some(cap) => cap.poll(&self.graphics.d3d_device, &self.graphics.d3d_context),
            None => return,
        };
        match poll {
            Ok(true) => {
                let source = self.refract.as_ref().and_then(|cap| {
                    cap.srv().cloned().map(|srv| {
                        let (src_size, src_offset) = cap.source_info();
                        (srv, src_size, src_offset)
                    })
                });
                if let Some((srv, src_size, src_offset)) = source {
                    match self.graphics.update_refraction(
                        target.width as u32,
                        target.height as u32,
                        src_size,
                        src_offset,
                        &srv,
                        target.px_scale,
                        blur,
                    ) {
                        Ok(()) => {
                            if self.refract_fade_start.is_none() {
                                self.refract_fade_start = Some(poll_at);
                            }
                            if !self.refraction_frame_logged {
                                self.refraction_frame_logged = true;
                                log_error("液态玻璃实时折射首帧已生效");
                            }
                            self.update_refraction_fade(poll_at);
                        }
                        Err(e) => {
                            self.fail_refraction(
                                target,
                                format!("实时折射绘制失败，回退实时玻璃: {e}"),
                            );
                        }
                    }
                }
            }
            Ok(false) => {}
            Err(e) => {
                self.fail_refraction(target, format!("实时折射帧获取失败，回退实时玻璃: {e}"));
            }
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

    fn refraction_poll_due(&self, now: Instant) -> bool {
        self.last_refract_poll
            .is_none_or(|last| now.saturating_duration_since(last) >= REFRACTION_POLL_INTERVAL)
    }

    fn show_windows(&self, target: &TargetInfo) {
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

    fn arm_timer(&mut self) {
        if self.timer_armed {
            return;
        }
        unsafe {
            let due: i64 = -1;
            // 6 ms matches a 165 Hz display frame; the timer is only armed
            // while the OSD is visible and disarmed when idle.
            match SetWaitableTimer(self.timer, &due, 6, None, None, false) {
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
                    || set.light != light
                    || set.lang != lang
            }
            None => true,
        };
        if needs_rebuild {
            let set = self
                .graphics
                .build_surfaces(surf_w, surf_h, target.px_scale, light, lang)?;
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
        }
        Ok(())
    }

    fn apply_root(&mut self, alpha: f32, scale: f32, cfg_opacity: f32) {
        let opacity = (alpha * cfg_opacity).clamp(0.0, 1.0);
        let s = scale;
        let cx = (SHADOW_PAD_X_DP + 90.0) * self.current_px_scale;
        let cy = (SHADOW_PAD_TOP_DP + 70.0) * self.current_px_scale;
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
        if let Some(glass) = &self.host_glass {
            if let Err(e) = glass.apply(opacity, s, self.glass_blur) {
                log_error(&format!("实时玻璃参数更新失败: {e}"));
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
            return;
        }
        let light = resolve_theme(&cfg);
        let lang = Lang::from_code(&cfg.general.language);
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
            self.poll_refraction(&target, blur);
        } else {
            if !cfg.osd.real_glass {
                self.refraction_gate_logged = false;
            }
            self.stop_refraction();
        }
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
                self.apply_root(0.0, 0.94, cfg.osd.opacity);
                self.show_windows(&target);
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
                self.show_windows(&target);
                self.arm_timer();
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
                }
            }
        }
    }

    fn handle_config_changed(&mut self) {
        let cfg = self.store.snapshot();
        let light = resolve_theme(&cfg);
        if cfg.osd.real_glass {
            self.graphics.warm_refraction();
        }
        if matches!(self.phase, Phase::Idle | Phase::FadeOut) {
            return;
        }
        let target = compute_target(&cfg, self.last_foreground);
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
        if cfg.osd.real_glass && self.can_use_refraction() {
            self.begin_refraction(&target, self.last_foreground, true);
            self.poll_refraction(&target, blur);
        } else {
            if !cfg.osd.real_glass {
                self.refraction_gate_logged = false;
            }
            self.stop_refraction();
        }
        self.last_cfg_opacity = cfg.osd.opacity;
        self.apply_root(self.last_alpha, self.last_scale, cfg.osd.opacity);
        if target_changed {
            self.show_windows(&target);
        }
    }
    fn tick(&mut self, now: Instant) {
        if self.phase == Phase::Idle {
            self.disarm_timer();
            return;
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
                                now.saturating_duration_since(started) > Duration::from_millis(450)
                            });
                        if never_got_frame {
                            log_error("液态玻璃背景采样超过 0.45 秒未收到首帧，回退窗口采样");
                            self.refract = None;
                            self.refract_key = None;
                            self.refract_started = None;
                            self.refract_fade_start = None;
                            self.last_refract_poll = None;
                            self.capture_region = None;
                            self.magnifier_failed = true;
                            self.magnifier_active = false;
                            if let Some(mag) = &self.magnifier {
                                mag.hide();
                            }
                            self.refract_attempt = None;
                            self.graphics.disable_refraction();
                            self.begin_refraction(&target, foreground_window(), false);
                        }
                    }
                } else {
                    // Fallback: re-evaluate the window behind the OSD every tick
                    // when the Magnification API mirror is unavailable.
                    let fg = foreground_window();
                    let desired = pick_capture_window(&target, fg, self.hwnd, self.glass_hwnd);
                    if desired.0.is_null() {
                        if self.refract.is_some() {
                            self.stop_refraction();
                        }
                    } else {
                        let changed = match &self.refract {
                            Some(cap) => cap.window() != desired,
                            None => self.refract_attempt.map(|a| a.window) != Some(desired),
                        };
                        if changed {
                            self.ensure_refraction_capture(&target, desired);
                        }
                    }
                }
                if self.refract.is_some() && self.refraction_poll_due(now) {
                    self.poll_refraction(&target, self.glass_blur);
                }
            }
        }
        const FADE_IN_MS: f32 = 120.0;
        const FADE_OUT_MS: f32 = 180.0;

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
                    / FADE_IN_MS)
                    .clamp(0.0, 1.0);
                if t >= 1.0 {
                    alpha = 1.0;
                    scale = 1.0;
                    self.phase = Phase::Hold;
                } else {
                    let e = ease_out_cubic(t);
                    alpha = self.fade_from + (1.0 - self.fade_from) * e;
                    scale = 0.94 + 0.06 * e;
                }
            }
            Phase::Hold => {
                alpha = 1.0;
                scale = 1.0;
            }
            Phase::FadeOut => {
                let t = ((now.saturating_duration_since(self.fade_start).as_secs_f32() * 1000.0)
                    / FADE_OUT_MS)
                    .clamp(0.0, 1.0);
                if t >= 1.0 {
                    self.apply_root(0.0, 1.0, self.last_cfg_opacity);
                    self.stop_refraction();
                    self.current_target = None;
                    self.hide_windows();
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

        self.update_refraction_fade(now);
        self.apply_root(alpha, scale, self.last_cfg_opacity);
    }

    fn run(&mut self) {
        const TICK_MS: u64 = 6;
        loop {
            let now = Instant::now();
            if self.timer_armed && now.duration_since(self.last_tick).as_millis() as u64 >= TICK_MS
            {
                self.last_tick = now;
                self.tick(now);
            }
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
                let now = Instant::now();
                self.last_tick = now;
                self.tick(now);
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
                            WM_SETTINGCHANGE => {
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
                    if self.timer_armed {
                        let now = Instant::now();
                        if now.duration_since(self.last_tick).as_millis() as u64 >= TICK_MS {
                            self.last_tick = now;
                            self.tick(now);
                        }
                    }
                }
            }
            if saw_quit {
                self.disarm_timer();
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
