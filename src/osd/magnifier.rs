//! Invisible live desktop mirror for the OSD region using the Windows
//! Magnification API.
//!
//! A fully transparent (`alpha = 0`) topmost `Magnifier` control window is
//! positioned over the OSD card. It mirrors the live composited desktop area
//! behind the card, with our own OSD windows excluded via
//! `MagSetWindowFilterList`. Windows Graphics Capture then captures this
//! invisible window and feeds the refraction shader, so the SVG lens effect
//! works everywhere (desktop, small windows, multiple windows) without hiding
//! the OSD or capturing the full screen.

use std::sync::OnceLock;

use windows::core::w;
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, RECT};
use windows::Win32::UI::Magnification::{
    MagInitialize, MagSetWindowFilterList, MagSetWindowSource, MagSetWindowTransform, MAGTRANSFORM,
    MW_FILTERMODE_EXCLUDE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, SetLayeredWindowAttributes, SetWindowPos, ShowWindow, HWND_TOPMOST,
    LAYERED_WINDOW_ATTRIBUTES_FLAGS, SWP_NOACTIVATE, SWP_SHOWWINDOW, SW_HIDE, SW_SHOWNOACTIVATE,
    WINDOW_EX_STYLE, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_EX_TRANSPARENT, WS_POPUP,
};

static MAG_INIT: OnceLock<bool> = OnceLock::new();

pub struct MagnifierHost {
    hwnd: HWND,
}

impl MagnifierHost {
    pub fn new() -> Result<Self, String> {
        let initialized = *MAG_INIT.get_or_init(|| unsafe { MagInitialize().as_bool() });
        if !initialized {
            return Err("MagInitialize 失败".to_string());
        }
        let hwnd = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(
                    (WS_EX_TOPMOST
                        | WS_EX_TOOLWINDOW
                        | WS_EX_NOACTIVATE
                        | WS_EX_TRANSPARENT
                        | WS_EX_LAYERED)
                        .0,
                ),
                w!("Magnifier"),
                w!(""),
                WS_POPUP,
                0,
                0,
                1,
                1,
                None,
                None,
                Some(HINSTANCE::default()),
                None,
            )
        }
        .map_err(|e| format!("创建放大镜窗口失败: {e}"))?;
        if hwnd.0.is_null() {
            return Err("创建放大镜窗口失败: 空句柄".to_string());
        }
        unsafe {
            // Completely invisible and click-through; only WGC reads its
            // mirrored desktop content.
            let _ = SetLayeredWindowAttributes(
                hwnd,
                COLORREF(0),
                0,
                LAYERED_WINDOW_ATTRIBUTES_FLAGS(0x2),
            );
        }
        let mut identity = MAGTRANSFORM {
            v: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
        };
        let ok = unsafe { MagSetWindowTransform(hwnd, &mut identity).as_bool() };
        if !ok {
            return Err("MagSetWindowTransform 失败".to_string());
        }
        Ok(Self { hwnd })
    }

    pub fn hwnd(&self) -> HWND {
        self.hwnd
    }

    /// Positions the mirror behind the OSD card, excludes all our OSD windows
    /// from the magnified source and points it at the live screen region.
    #[allow(clippy::too_many_arguments)]
    pub fn show(&self, x: i32, y: i32, width: i32, height: i32, card: HWND, glass: HWND) {
        if width <= 0 || height <= 0 {
            return;
        }
        unsafe {
            // Keep the invisible mirror at the top of the z-order so DWM keeps
            // rendering it; layered alpha 0 keeps it hidden from the user and
            // from screenshots, while WGC can still capture its content.
            let _ = SetWindowPos(
                self.hwnd,
                Some(HWND_TOPMOST),
                x,
                y,
                width,
                height,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
            let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);

            let mut filters = Vec::with_capacity(3);
            filters.push(card);
            if !glass.0.is_null() {
                filters.push(glass);
            }
            filters.push(self.hwnd);
            if !MagSetWindowFilterList(
                self.hwnd,
                MW_FILTERMODE_EXCLUDE,
                filters.len() as i32,
                filters.as_mut_ptr(),
            )
            .as_bool()
            {
                crate::platform::log_line("MagSetWindowFilterList 失败");
            }
            let mut transform = MAGTRANSFORM {
                v: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
            };
            let _ = MagSetWindowTransform(self.hwnd, &mut transform);
            let source = RECT {
                left: x,
                top: y,
                right: x + width,
                bottom: y + height,
            };
            if !MagSetWindowSource(self.hwnd, source).as_bool() {
                crate::platform::log_line("MagSetWindowSource 失败");
            }
        }
    }

    pub fn hide(&self) {
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
    }
}

impl Drop for MagnifierHost {
    fn drop(&mut self) {
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::DestroyWindow(self.hwnd);
        }
    }
}
