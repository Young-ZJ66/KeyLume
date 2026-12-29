use std::ffi::c_void;
use std::mem::size_of;

use windows::core::{w, Interface, BOOL, PCWSTR};
use windows::Foundation::Numerics::{Vector2, Vector3};
use windows::System::DispatcherQueueController;
use windows::Win32::Foundation::{GetLastError, HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMWA_EXCLUDED_FROM_PEEK, DWMWA_USE_HOSTBACKDROPBRUSH,
};
use windows::Win32::Graphics::Gdi::ValidateRect;
use windows::Win32::System::WinRT::Composition::ICompositorDesktopInterop;
use windows::Win32::System::WinRT::{
    CreateDispatcherQueueController, DispatcherQueueOptions, DQTAT_COM_STA, DQTYPE_THREAD_CURRENT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, LoadCursorW, RegisterClassExW, HTTRANSPARENT, IDC_ARROW,
    MA_NOACTIVATE, WM_ERASEBKGND, WM_MOUSEACTIVATE, WM_NCHITTEST, WM_PAINT, WNDCLASSEXW,
    WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows::UI::Composition::{
    CompositionBackdropBrush, CompositionEffectBrush, Compositor, ContainerVisual, SpriteVisual,
};

const GLASS_CLASS: PCWSTR = w!("KeyLume.OsdGlass");

unsafe extern "system" fn glass_wnd_proc(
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

/// Creates the click-through window that hosts the live host-backdrop brush.
pub fn create_glass_window(hinstance: HINSTANCE) -> Result<HWND, String> {
    unsafe {
        let cursor = LoadCursorW(None, IDC_ARROW).unwrap_or_default();
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: Default::default(),
            lpfnWndProc: Some(glass_wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinstance,
            hIcon: Default::default(),
            hCursor: cursor,
            hbrBackground: windows::Win32::Graphics::Gdi::HBRUSH(std::ptr::null_mut()),
            lpszMenuName: PCWSTR::null(),
            lpszClassName: GLASS_CLASS,
            hIconSm: Default::default(),
        };
        let atom = RegisterClassExW(&wc);
        if atom == 0 {
            let err = GetLastError();
            if err != windows::Win32::Foundation::ERROR_CLASS_ALREADY_EXISTS {
                return Err(format!("注册 OSD 玻璃窗口类失败 (错误 {})", err.0));
            }
        }
        // Host backdrop requires NOREDIRECTIONBITMAP, and must NOT carry
        // WS_EX_NOACTIVATE / WS_EX_TRANSPARENT, otherwise the brush is not
        // rendered. Click-through is implemented in the window procedure.
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOREDIRECTIONBITMAP,
            GLASS_CLASS,
            w!("KeyLume OSD Glass"),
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
        .map_err(|e| format!("创建 OSD 玻璃窗口失败: {e}"))?;

        let excluded = BOOL::from(true);
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_EXCLUDED_FROM_PEEK,
            &excluded as *const BOOL as *const c_void,
            size_of::<BOOL>() as u32,
        );
        let enabled = BOOL::from(true);
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_HOSTBACKDROPBRUSH,
            &enabled as *const BOOL as *const c_void,
            size_of::<BOOL>() as u32,
        )
        .map_err(|e| format!("启用 HostBackdropBrush 失败: {e}"))?;

        Ok(hwnd)
    }
}

/// Live, compositor-backed blur of whatever is behind the window.
pub struct HostBackdrop {
    _controller: DispatcherQueueController,
    compositor: Compositor,
    _target: DesktopWindowTarget,
    root: ContainerVisual,
    sprite: SpriteVisual,
    base_brush: CompositionBackdropBrush,
    effect_brush: Option<CompositionEffectBrush>,
    win2d_params: Option<(u32, f32)>,
    win2d_active: bool,
    dims: (f32, f32),
}

impl HostBackdrop {
    pub fn new(hwnd: HWND) -> Result<Self, String> {
        unsafe {
            let options = DispatcherQueueOptions {
                dwSize: size_of::<DispatcherQueueOptions>() as u32,
                threadType: DQTYPE_THREAD_CURRENT,
                apartmentType: DQTAT_COM_STA,
            };
            let controller = CreateDispatcherQueueController(options)
                .map_err(|e| format!("初始化 DispatcherQueue 失败: {e}"))?;
            let compositor = Compositor::new().map_err(|e| format!("创建 Compositor 失败: {e}"))?;
            let interop: ICompositorDesktopInterop = compositor
                .cast()
                .map_err(|e| format!("获取 ICompositorDesktopInterop 失败: {e}"))?;
            let target = interop
                .CreateDesktopWindowTarget(hwnd, true)
                .map_err(|e| format!("创建 DesktopWindowTarget 失败: {e}"))?;
            let root = compositor
                .CreateContainerVisual()
                .map_err(|e| format!("创建根 Visual 失败: {e}"))?;
            target
                .SetRoot(&root)
                .map_err(|e| format!("设置根 Visual 失败: {e}"))?;
            let sprite = compositor
                .CreateSpriteVisual()
                .map_err(|e| format!("创建背景 Sprite 失败: {e}"))?;
            let brush = compositor
                .CreateHostBackdropBrush()
                .map_err(|e| format!("创建 HostBackdropBrush 失败: {e}"))?;
            sprite
                .SetBrush(&brush)
                .map_err(|e| format!("设置 HostBackdropBrush 失败: {e}"))?;
            root.Children()
                .and_then(|children| children.InsertAtTop(&sprite))
                .map_err(|e| format!("挂载背景 Sprite 失败: {e}"))?;

            let mut backdrop = Self {
                _controller: controller,
                compositor,
                _target: target,
                root,
                sprite,
                base_brush: brush,
                effect_brush: None,
                win2d_params: None,
                win2d_active: false,
                dims: (0.0, 0.0),
            };
            backdrop.resize(180.0, 140.0, 40.0)?;
            Ok(backdrop)
        }
    }

    pub fn resize(&mut self, width: f32, height: f32, radius: f32) -> Result<(), String> {
        if (self.dims.0 - width).abs() < 0.01 && (self.dims.1 - height).abs() < 0.01 {
            return Ok(());
        }
        self.sprite
            .SetSize(Vector2 {
                x: width,
                y: height,
            })
            .map_err(|e| format!("设置背景尺寸失败: {e}"))?;
        self.root
            .SetSize(Vector2 {
                x: width,
                y: height,
            })
            .map_err(|e| format!("设置根尺寸失败: {e}"))?;
        let rr = Vector2 {
            x: radius,
            y: radius,
        };
        let clip = self
            .compositor
            .CreateRectangleClipWithSidesAndRadius(0.0, 0.0, width, height, rr, rr, rr, rr)
            .map_err(|e| format!("创建圆角裁剪失败: {e}"))?;
        self.sprite
            .SetClip(&clip)
            .map_err(|e| format!("设置圆角裁剪失败: {e}"))?;
        self.dims = (width, height);
        Ok(())
    }

    /// Enables or disables the Win2D GaussianBlur + Saturation effect chain
    /// applied to the live HostBackdropBrush. Falls back to the plain brush if
    /// Win2D is unavailable.
    pub fn set_win2d(&mut self, enabled: bool, blur_percent: u32) -> Result<(), String> {
        let saturation = 1.1;
        if !enabled {
            if self.win2d_active {
                self.sprite
                    .SetBrush(&self.base_brush)
                    .map_err(|e| format!("恢复 HostBackdropBrush 失败: {e}"))?;
                self.effect_brush = None;
                self.win2d_params = None;
                self.win2d_active = false;
            }
            return Ok(());
        }
        if self.win2d_active && self.win2d_params == Some((blur_percent, saturation)) {
            return Ok(());
        }
        match crate::osd::win2d::build_brush(
            &self.compositor,
            &self.base_brush,
            blur_percent,
            saturation,
        ) {
            Ok(brush) => {
                self.sprite
                    .SetBrush(&brush)
                    .map_err(|e| format!("设置 Win2D 效果画刷失败: {e}"))?;
                self.effect_brush = Some(brush);
                self.win2d_params = Some((blur_percent, saturation));
                self.win2d_active = true;
                Ok(())
            }
            Err(e) => {
                if self.win2d_active {
                    let _ = self.sprite.SetBrush(&self.base_brush);
                    self.effect_brush = None;
                    self.win2d_params = None;
                    self.win2d_active = false;
                }
                Err(e)
            }
        }
    }

    /// Applies fade/opacity/scale and blur strength. `opacity` already includes
    /// the user opacity setting; `blur_percent` 0..=100 fades the blurred layer
    /// in over the sharp desktop visible through the transparent window.
    pub fn apply(&self, opacity: f32, scale: f32, blur_percent: u32) -> Result<(), String> {
        // The host backdrop provides one fixed system blur level. Fade it in
        // over the first 40% of the slider, then keep full blur so common
        // settings (e.g. the 50% default) never leak crisp text through.
        // Fade the backdrop layer in over the sharp desktop visible through
        // the transparent window; applies to both plain HostBackdrop and the
        // Win2D effect chain so low blur settings stay transparent.
        let strength = if blur_percent == 0 {
            0.0
        } else {
            (blur_percent as f32 / 40.0).clamp(0.0, 1.0)
        };
        self.root
            .SetCenterPoint(Vector3 {
                x: self.dims.0 / 2.0,
                y: self.dims.1 / 2.0,
                z: 0.0,
            })
            .map_err(|e| format!("设置背景中心点失败: {e}"))?;
        self.root
            .SetScale(Vector3 {
                x: scale,
                y: scale,
                z: 1.0,
            })
            .map_err(|e| format!("设置背景缩放失败: {e}"))?;
        self.root
            .SetOpacity(opacity.clamp(0.0, 1.0))
            .map_err(|e| format!("设置背景透明度失败: {e}"))?;
        self.sprite
            .SetOpacity(strength)
            .map_err(|e| format!("设置模糊强度失败: {e}"))?;
        Ok(())
    }
}
