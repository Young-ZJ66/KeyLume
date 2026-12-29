//! Live desktop mirror for the OSD region using the Windows Magnification API.
//!
//! A `Magnifier` control window is placed just below the OSD card and shows
//! the live desktop region behind it, with our own OSD windows excluded via
//! `MagSetWindowFilterList`. WGC then captures this small window, giving the
//! refraction shader a live, current backdrop everywhere (even over desktop
//! or multiple windows) without hiding the OSD or capturing the full screen.

use std::sync::OnceLock;

use windows::core::w;
use windows::Win32::Foundation::{HINSTANCE, HWND, RECT};
use windows::Win32::Graphics::Gdi::{CreateRoundRectRgn, SetWindowRgn};
use windows::Win32::UI::Magnification::{
    MagInitialize, MagSetWindowFilterList, MagSetWindowSource, MagSetWindowTransform, MAGTRANSFORM,
    MW_FILTERMODE_EXCLUDE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, SetWindowPos, ShowWindow, SWP_NOACTIVATE, SWP_SHOWWINDOW, SW_HIDE,
    SW_SHOWNOACTIVATE, WINDOW_EX_STYLE, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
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
                    (WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT).0,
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
    pub fn show(
        &self,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        scale: f32,
        radius: i32,
        card: HWND,
        glass: HWND,
    ) {
        if width <= 0 || height <= 0 {
            return;
        }
        let scale = scale.clamp(1.0, 1.2);
        unsafe {
            let _ = SetWindowPos(
                self.hwnd,
                Some(card),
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
                v: [scale, 0.0, 0.0, 0.0, scale, 0.0, 0.0, 0.0, 1.0],
            };
            let _ = MagSetWindowTransform(self.hwnd, &mut transform);
            let src_w = ((width as f32) / scale).round().max(1.0) as i32;
            let src_h = ((height as f32) / scale).round().max(1.0) as i32;
            let source = RECT {
                left: x + (width - src_w) / 2,
                top: y + (height - src_h) / 2,
                right: x + (width - src_w) / 2 + src_w,
                bottom: y + (height - src_h) / 2 + src_h,
            };
            if !MagSetWindowSource(self.hwnd, source).as_bool() {
                crate::platform::log_line("MagSetWindowSource 失败");
            }
            let diameter = (radius.max(1)) * 2;
            let region = CreateRoundRectRgn(0, 0, width + 1, height + 1, diameter, diameter);
            if !region.0.is_null() {
                let _ = SetWindowRgn(self.hwnd, Some(region), true);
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
