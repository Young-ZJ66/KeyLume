//! Invisible live desktop mirror for the OSD region using the Windows
//! Magnification API.
//!
//! This is an internal background-sampling helper for the liquid-glass
//! refraction shader, not a user-facing magnifier feature. A fully transparent
//! topmost `Magnifier` control window is
//! kept outside its own source rectangle (otherwise the mirror feeds back into
//! itself and leaves echo rings). It mirrors the live composited desktop area
//! behind the OSD card, with our own OSD windows excluded via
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
    CreateWindowExW, GetSystemMetrics, SetLayeredWindowAttributes, SetWindowPos, ShowWindow,
    HWND_TOPMOST, LAYERED_WINDOW_ATTRIBUTES_FLAGS, SM_CXSCREEN, SM_CYSCREEN, SWP_NOACTIVATE,
    SWP_SHOWWINDOW, SW_HIDE, SW_SHOWNOACTIVATE, WINDOW_EX_STYLE, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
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
        .map_err(|e| format!("创建液态玻璃背景采样窗口失败: {e}"))?;
        if hwnd.0.is_null() {
            return Err("创建液态玻璃背景采样窗口失败: 空句柄".to_string());
        }
        unsafe {
            // Effectively invisible (1/255 alpha) and click-through, but still
            // composited by DWM so Windows Graphics Capture reliably receives
            // frames on every Windows build.
            let _ = SetLayeredWindowAttributes(
                hwnd,
                COLORREF(0),
                1,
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

    /// Places the invisible mirror output outside the source region, excludes
    /// all our OSD windows from the magnified source and points it at the live
    /// screen region behind the OSD card.
    #[allow(clippy::too_many_arguments)]
    pub fn show(&self, x: i32, y: i32, width: i32, height: i32, card: HWND, glass: HWND) -> bool {
        if width <= 0 || height <= 0 {
            return false;
        }
        // The mirror must sit outside its own source rectangle; otherwise the
        // Magnifier output feeds back into the source and leaves coloured
        // echo rings. WGC captures the whole output window regardless of its
        // screen position, and layered alpha 1 keeps it invisible.
        let screen_w = unsafe { GetSystemMetrics(SM_CXSCREEN) };
        let screen_h = unsafe { GetSystemMetrics(SM_CYSCREEN) };
        let candidates = [
            (0, 0),
            (screen_w - width, 0),
            (0, screen_h - height),
            (screen_w - width, screen_h - height),
        ];
        let overlaps = |ox: i32, oy: i32| {
            ox < x + width && ox + width > x && oy < y + height && oy + height > y
        };
        let (out_x, out_y) = candidates
            .iter()
            .copied()
            .find(|&(ox, oy)| !overlaps(ox, oy))
            .unwrap_or((0, 0));
        unsafe {
            // Keep the invisible mirror at the top of the z-order so DWM keeps
            // rendering it; layered alpha keeps it virtually invisible to the
            // user while WGC can still capture its content.
            let _ = SetWindowPos(
                self.hwnd,
                Some(HWND_TOPMOST),
                out_x,
                out_y,
                width,
                height,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
            let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);

            let filters_ok = self.apply_filters(card, glass);
            let mut transform = MAGTRANSFORM {
                v: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
            };
            let transform_ok = MagSetWindowTransform(self.hwnd, &mut transform).as_bool();
            let source = RECT {
                left: x,
                top: y,
                right: x + width,
                bottom: y + height,
            };
            let source_ok = MagSetWindowSource(self.hwnd, source).as_bool();
            if !source_ok {
                crate::platform::log_line("液态玻璃背景采样失败（MagSetWindowSource）");
            }
            filters_ok && transform_ok && source_ok
        }
    }

    fn apply_filters(&self, card: HWND, glass: HWND) -> bool {
        let mut filters = Vec::with_capacity(3);
        filters.push(card);
        if !glass.0.is_null() {
            filters.push(glass);
        }
        filters.push(self.hwnd);
        let ok = unsafe {
            MagSetWindowFilterList(
                self.hwnd,
                MW_FILTERMODE_EXCLUDE,
                filters.len() as i32,
                filters.as_mut_ptr(),
            )
            .as_bool()
        };
        if !ok {
            crate::platform::log_line("液态玻璃背景采样失败（MagSetWindowFilterList）");
        }
        ok
    }

    /// Re-applies the exclusion list once the OSD windows are actually shown;
    /// hidden windows are ignored by the Magnifier at the time of the call.
    pub fn refresh_filters(&self, card: HWND, glass: HWND) {
        self.apply_filters(card, glass);
    }

    /// Re-arms the Magnifier source rectangle so DWM presents a fresh frame
    /// even when the desktop changes without our window repainting.
    pub fn refresh_source(&self, x: i32, y: i32, width: i32, height: i32) {
        if width <= 0 || height <= 0 {
            return;
        }
        let source = RECT {
            left: x,
            top: y,
            right: x + width,
            bottom: y + height,
        };
        unsafe {
            let _ = MagSetWindowSource(self.hwnd, source);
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
