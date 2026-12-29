use std::mem::size_of;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, ERROR_SUCCESS, HANDLE, HINSTANCE, HMODULE,
    HWND, LPARAM, POINT, RECT,
};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, MonitorFromPoint, MonitorFromWindow, HDC, HMONITOR,
    MONITORINFO, MONITORINFOEXW, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTOPRIMARY,
};
use windows::Win32::Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_DWORD,
    REG_OPTION_NON_VOLATILE, REG_SZ, REG_VALUE_TYPE,
};
use windows::Win32::System::Threading::{
    CreateMutexW, GetCurrentProcess, OpenProcessToken, SetProcessWorkingSetSize,
};
use windows::Win32::UI::HiDpi::{
    GetDpiForMonitor, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    MDT_EFFECTIVE_DPI,
};
use windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, GetForegroundWindow, SW_SHOWNORMAL};

use crate::input::{LockStates, VK_CAPITAL};

const RUN_KEY: PCWSTR = windows::core::w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const PERSONALIZE_KEY: PCWSTR =
    windows::core::w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");
const APP_VALUE: PCWSTR = windows::core::w!("KeyLume");
const LEGACY_APP_VALUE: PCWSTR = windows::core::w!("SmartKey");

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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MonitorDescriptor {
    pub device: String,
    pub width: u32,
    pub height: u32,
    pub work_width: u32,
    pub work_height: u32,
    pub dpi: u32,
    pub primary: bool,
}

impl MonitorDescriptor {
    pub fn work_width_dp(&self) -> f32 {
        self.work_width as f32 * 96.0 / self.dpi.max(1) as f32
    }

    pub fn work_height_dp(&self) -> f32 {
        self.work_height as f32 * 96.0 / self.dpi.max(1) as f32
    }
}

unsafe extern "system" fn enum_monitor_proc(
    hmonitor: HMONITOR,
    _hdc: HDC,
    _rect: *mut RECT,
    lparam: LPARAM,
) -> windows::core::BOOL {
    let list = &mut *(lparam.0 as *mut Vec<MonitorDescriptor>);
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    if GetMonitorInfoW(hmonitor, &mut info.monitorInfo).as_bool() {
        let len = info
            .szDevice
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(info.szDevice.len());
        let device = String::from_utf16_lossy(&info.szDevice[..len]);
        let rect = info.monitorInfo.rcMonitor;
        let work = info.monitorInfo.rcWork;
        let mut dx = 96u32;
        let mut dy = 96u32;
        let _ = GetDpiForMonitor(hmonitor, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
        list.push(MonitorDescriptor {
            device,
            width: (rect.right - rect.left).max(0) as u32,
            height: (rect.bottom - rect.top).max(0) as u32,
            work_width: (work.right - work.left).max(0) as u32,
            work_height: (work.bottom - work.top).max(0) as u32,
            dpi: if dx == 0 { 96 } else { dx },
            primary: (info.monitorInfo.dwFlags & 1) != 0,
        });
    }
    windows::core::BOOL(1)
}

pub fn list_monitors() -> Vec<MonitorDescriptor> {
    let mut list: Vec<MonitorDescriptor> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(
            None,
            None,
            Some(enum_monitor_proc),
            LPARAM(&mut list as *mut Vec<MonitorDescriptor> as isize),
        );
    }
    list.sort_by(|a, b| {
        b.primary
            .cmp(&a.primary)
            .then_with(|| a.device.cmp(&b.device))
    });
    list
}

/// Resolve a saved monitor device name to a live monitor. Falls back to the
/// primary display when the saved device is empty or no longer connected.
pub fn monitor_for_selection(device: &str) -> HMONITOR {
    if device.is_empty() {
        return primary_monitor();
    }
    unsafe extern "system" fn find_proc(
        hmonitor: HMONITOR,
        _hdc: HDC,
        _rect: *mut RECT,
        lparam: LPARAM,
    ) -> windows::core::BOOL {
        let (target, slot) = &mut *(lparam.0 as *mut (String, Option<HMONITOR>));
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        if GetMonitorInfoW(hmonitor, &mut info.monitorInfo).as_bool() {
            let len = info
                .szDevice
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(info.szDevice.len());
            let device = String::from_utf16_lossy(&info.szDevice[..len]);
            if device.eq_ignore_ascii_case(target) {
                *slot = Some(hmonitor);
            }
        }
        windows::core::BOOL(1)
    }
    unsafe {
        let mut payload = (device.to_string(), None);
        let _ = EnumDisplayMonitors(
            None,
            None,
            Some(find_proc),
            LPARAM(&mut payload as *mut (String, Option<HMONITOR>) as isize),
        );
        let payload = payload.1;
        payload.unwrap_or_else(primary_monitor)
    }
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

fn reg_read_string(hkey: HKEY, name: PCWSTR, buf: &mut [u16]) -> Option<String> {
    unsafe {
        let mut size = (buf.len() * 2) as u32;
        let mut ty = REG_SZ;
        let err = RegQueryValueExW(
            hkey,
            name,
            None,
            Some(&mut ty),
            Some(buf.as_mut_ptr() as *mut u8),
            Some(&mut size),
        );
        if err != ERROR_SUCCESS {
            return None;
        }
        let len = (size as usize / 2).min(buf.len());
        let end = buf[..len].iter().position(|&c| c == 0).unwrap_or(len);
        Some(String::from_utf16_lossy(&buf[..end]))
    }
}

fn reg_read_dword(hkey: HKEY, name: PCWSTR) -> Option<u32> {
    unsafe {
        let mut value: u32 = 0;
        let mut size = size_of::<u32>() as u32;
        let mut ty = REG_DWORD;
        let err = RegQueryValueExW(
            hkey,
            name,
            None,
            Some(&mut ty),
            Some(&mut value as *mut u32 as *mut u8),
            Some(&mut size),
        );
        (err == ERROR_SUCCESS).then_some(value)
    }
}

/// Current Windows version, e.g. "Windows 11 26H2 (Build 26300.1234)".
pub fn windows_version_string() -> String {
    const KEY: PCWSTR = windows::core::w!("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion");
    unsafe {
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(HKEY_LOCAL_MACHINE, KEY, None, KEY_QUERY_VALUE, &mut hkey) != ERROR_SUCCESS
        {
            return "Windows 11".to_string();
        }
        let mut buf = [0u16; 256];
        let display = reg_read_string(hkey, windows::core::w!("DisplayVersion"), &mut buf)
            .unwrap_or_default();
        let build_text = reg_read_string(hkey, windows::core::w!("CurrentBuildNumber"), &mut buf)
            .unwrap_or_default();
        let build = build_text
            .parse::<u32>()
            .ok()
            .or_else(|| reg_read_dword(hkey, windows::core::w!("CurrentBuildNumber")));
        let ubr = reg_read_dword(hkey, windows::core::w!("UBR"));
        let _ = RegCloseKey(hkey);

        let mut out = match build {
            Some(b) if b >= 22000 => "Windows 11".to_string(),
            Some(b) if b > 0 => "Windows 10".to_string(),
            _ => "Windows".to_string(),
        };
        if !display.trim().is_empty() {
            out.push(' ');
            out.push_str(display.trim());
        }
        if let Some(b) = build.filter(|b| *b > 0) {
            out.push_str(&format!(" (Build {}", b));
            if let Some(u) = ubr.filter(|u| *u > 0) {
                out.push_str(&format!(".{u}"));
            }
            out.push(')');
        }
        out
    }
}

/// Opens an external http(s) link in the user's default browser.
pub fn open_url(url: &str) {
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return;
    }
    let op = wide_null("open");
    let file = wide_null(url);
    unsafe {
        let _ = ShellExecuteW(
            None,
            PCWSTR(op.as_ptr()),
            PCWSTR(file.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
}

pub fn is_process_elevated() -> bool {
    unsafe {
        let mut token = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
            return false;
        }
        let mut elevation = TOKEN_ELEVATION { TokenIsElevated: 0 };
        let mut returned = 0u32;
        let result = GetTokenInformation(
            token,
            TokenElevation,
            Some(&mut elevation as *mut _ as *mut core::ffi::c_void),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut returned,
        );
        let _ = CloseHandle(token);
        result.is_ok() && elevation.TokenIsElevated != 0
    }
}

/// Relaunches this executable with UAC elevation, passing the internal
/// `--elevated-restart` marker so the new instance waits for our mutex and
/// reopens the settings window.
pub fn launch_elevated_self() -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| format!("获取程序路径失败: {e}"))?;
    let verb = wide_null("runas");
    let file = wide_null(&exe.to_string_lossy());
    let params = wide_null("--elevated-restart");
    let result = unsafe {
        ShellExecuteW(
            None,
            PCWSTR(verb.as_ptr()),
            PCWSTR(file.as_ptr()),
            PCWSTR(params.as_ptr()),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    if result.0 as isize <= 32 {
        Err(format!(
            "提权请求被取消或失败 (错误码 {})",
            result.0 as isize
        ))
    } else {
        Ok(())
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
            if err == ERROR_SUCCESS {
                // Clean up the auto-start entry created by older SmartKey builds.
                let _ = RegDeleteValueW(hkey, LEGACY_APP_VALUE);
            }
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
            let _ = RegDeleteValueW(hkey, LEGACY_APP_VALUE);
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
            CreateMutexW(None, false, windows::core::w!("Local\\KeyLume.Singleton")).ok()?;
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
    let log_path = dir.join("keylume.log");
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
