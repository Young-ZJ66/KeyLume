use std::ffi::c_void;
use std::mem::size_of;

use windows::core::{BOOL, PCWSTR};
use windows::Win32::Foundation::{
    GetLastError, ERROR_ALREADY_EXISTS, ERROR_SUCCESS, HANDLE, HINSTANCE, HMODULE, HWND, POINT,
    RECT,
};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromPoint, MonitorFromWindow, HMONITOR, MONITORINFO,
    MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTOPRIMARY,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
    HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_DWORD, REG_OPTION_NON_VOLATILE,
    REG_SZ, REG_VALUE_TYPE,
};
use windows::Win32::System::Threading::{
    CreateMutexW, GetCurrentProcess, SetProcessWorkingSetSize,
};
use windows::Win32::UI::HiDpi::{
    GetDpiForMonitor, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    MDT_EFFECTIVE_DPI,
};
use windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState;
use windows::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, GetForegroundWindow, SystemParametersInfoW, SPI_GETCLIENTAREAANIMATION,
    SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
};

use crate::input::{LockStates, VK_CAPITAL};

const RUN_KEY: PCWSTR = windows::core::w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const PERSONALIZE_KEY: PCWSTR =
    windows::core::w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");
const APP_VALUE: PCWSTR = windows::core::w!("SmartKey");

pub fn init_dpi_awareness() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
}

/// Release unused pages from the working set so the idle footprint stays small.
pub fn trim_working_set() {
    unsafe {
        let _ = SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
    }
}

pub fn module_instance() -> HINSTANCE {
    unsafe {
        HINSTANCE(
            GetModuleHandleW(None)
                .map(|m| m.0)
                .unwrap_or(std::ptr::null_mut()),
        )
    }
}

pub fn module_handle() -> HMODULE {
    unsafe { GetModuleHandleW(None).unwrap_or(HMODULE(std::ptr::null_mut())) }
}

pub fn foreground_window() -> HWND {
    unsafe { GetForegroundWindow() }
}

pub fn cursor_monitor() -> HMONITOR {
    unsafe {
        let mut pt = POINT::default();
        if GetCursorPos(&mut pt).is_ok() {
            MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST)
        } else {
            MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY)
        }
    }
}

pub fn monitor_for_window(hwnd: HWND) -> HMONITOR {
    if hwnd.0.is_null() {
        cursor_monitor()
    } else {
        unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) }
    }
}

pub fn primary_monitor() -> HMONITOR {
    unsafe { MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY) }
}

#[derive(Debug, Clone, Copy)]
pub struct MonitorMetrics {
    pub monitor: RECT,
    pub work: RECT,
    pub dpi: u32,
}

pub fn monitor_metrics(hmonitor: HMONITOR) -> MonitorMetrics {
    unsafe {
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let _ = GetMonitorInfoW(hmonitor, &mut info);
        let mut dx = 96u32;
        let mut dy = 96u32;
        let _ = GetDpiForMonitor(hmonitor, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
        MonitorMetrics {
            monitor: info.rcMonitor,
            work: info.rcWork,
            dpi: if dx == 0 { 96 } else { dx },
        }
    }
}

pub fn monitor_from_cursor() -> HMONITOR {
    cursor_monitor()
}

pub fn system_lock_states() -> LockStates {
    unsafe {
        LockStates {
            caps: (GetKeyState(VK_CAPITAL as i32) & 1) != 0,
            num: (GetKeyState(0x90) & 1) != 0,
            scroll: (GetKeyState(0x91) & 1) != 0,
        }
    }
}

pub fn system_theme_is_light() -> bool {
    unsafe {
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PERSONALIZE_KEY,
            None,
            KEY_QUERY_VALUE,
            &mut hkey,
        ) != ERROR_SUCCESS
        {
            return true;
        }
        let mut value: u32 = 1;
        let mut size = size_of::<u32>() as u32;
        let mut ty = REG_DWORD;
        let err = RegQueryValueExW(
            hkey,
            windows::core::w!("AppsUseLightTheme"),
            None,
            Some(&mut ty),
            Some(&mut value as *mut u32 as *mut u8),
            Some(&mut size),
        );
        let _ = RegCloseKey(hkey);
        if err == ERROR_SUCCESS {
            value != 0
        } else {
            true
        }
    }
}

pub fn animations_enabled() -> bool {
    unsafe {
        let mut enabled: BOOL = BOOL(1);
        let ok = SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some(&mut enabled as *mut BOOL as *mut c_void),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        );
        ok.is_ok() && enabled.as_bool()
    }
}

pub fn auto_start_registered() -> bool {
    unsafe {
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, RUN_KEY, None, KEY_QUERY_VALUE, &mut hkey)
            != ERROR_SUCCESS
        {
            return false;
        }
        let mut size = 0u32;
        let err = RegQueryValueExW(hkey, APP_VALUE, None, None, None, Some(&mut size));
        let _ = RegCloseKey(hkey);
        err == ERROR_SUCCESS
    }
}

pub fn set_auto_start(enabled: bool) -> Result<(), String> {
    unsafe {
        if enabled {
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            let command = format!("\"{}\"", exe.display());
            let wide: Vec<u16> = command.encode_utf16().chain(std::iter::once(0)).collect();
            let bytes = std::slice::from_raw_parts(wide.as_ptr() as *const u8, wide.len() * 2);

            let mut hkey = HKEY::default();
            let err = RegCreateKeyExW(
                HKEY_CURRENT_USER,
                RUN_KEY,
                None,
                PCWSTR::null(),
                REG_OPTION_NON_VOLATILE,
                KEY_SET_VALUE,
                None,
                &mut hkey,
                None,
            );
            if err != ERROR_SUCCESS {
                return Err(format!("无法打开开机自启注册表项 (错误 {})", err.0));
            }
            let err = RegSetValueExW(hkey, APP_VALUE, None, REG_SZ, Some(bytes));
            let _ = RegCloseKey(hkey);
            if err != ERROR_SUCCESS {
                return Err(format!("写入开机自启配置失败 (错误 {})", err.0));
            }
        } else {
            let mut hkey = HKEY::default();
            let err = RegOpenKeyExW(HKEY_CURRENT_USER, RUN_KEY, None, KEY_SET_VALUE, &mut hkey);
            if err != ERROR_SUCCESS {
                return Ok(());
            }
            let err = RegDeleteValueW(hkey, APP_VALUE);
            let _ = RegCloseKey(hkey);
            if err != ERROR_SUCCESS && err != windows::Win32::Foundation::ERROR_FILE_NOT_FOUND {
                return Err(format!("移除开机自启配置失败 (错误 {})", err.0));
            }
        }
        Ok(())
    }
}

pub struct SingleInstance {
    _mutex: HANDLE,
}

/// Acquire the per-session single-instance mutex. Returns `None` when another
/// instance already owns it.
pub fn acquire_single_instance() -> Option<SingleInstance> {
    unsafe {
        let handle =
            CreateMutexW(None, false, windows::core::w!("Local\\SmartKey.Singleton")).ok()?;
        let already_exists = GetLastError() == ERROR_ALREADY_EXISTS;
        if already_exists {
            return None;
        }
        Some(SingleInstance { _mutex: handle })
    }
}

pub fn wide_null(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn rect_width(rect: RECT) -> i32 {
    rect.right - rect.left
}

pub fn rect_height(rect: RECT) -> i32 {
    rect.bottom - rect.top
}

pub fn log_line(message: &str) {
    use std::io::Write;
    let base = crate::config::config_path();
    let dir = base.parent().map(|p| p.to_path_buf()).unwrap_or_default();
    let _ = std::fs::create_dir_all(&dir);
    let log_path = dir.join("smartkey.log");
    let timestamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_path)
    {
        let _ = writeln!(file, "[{timestamp}] {message}");
    }
}

pub fn unused(_: &REG_VALUE_TYPE) {}
