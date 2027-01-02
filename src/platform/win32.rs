use std::mem::size_of;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, Ordering};

use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, ERROR_SUCCESS, HANDLE, HINSTANCE, HMODULE,
    HWND, LPARAM, POINT, RECT,
};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, MonitorFromPoint, MonitorFromWindow, HDC, HMONITOR,
    MONITORINFO, MONITORINFOEXW, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTOPRIMARY,
};
use windows::Win32::Security::{
    GetTokenInformation, TokenElevation, TokenLinkedToken, TOKEN_DUPLICATE, TOKEN_ELEVATION,
    TOKEN_LINKED_TOKEN, TOKEN_QUERY,
};
use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_DWORD,
    REG_OPTION_NON_VOLATILE, REG_SZ, REG_VALUE_TYPE,
};
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::System::Threading::{
    CreateMutexW, CreateProcessWithTokenW, GetCurrentProcess, OpenProcessToken,
    SetProcessWorkingSetSize, LOGON_WITH_PROFILE, PROCESS_CREATION_FLAGS, PROCESS_INFORMATION,
    STARTUPINFOW,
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
    if device.eq_ignore_ascii_case("cursor") {
        return cursor_monitor();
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
        // The low-order bit of GetKeyState is the toggle state (Caps/Num/
        // Scroll Lock on/off). GetAsyncKeyState's low bit means "pressed since
        // the last call", not the toggle state, so it must not be used here.
        // The hidden UI thread runs a full message loop, so its key state is
        // kept up to date even while another window is in the foreground.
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

pub fn is_portable() -> bool {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("portable.flag").is_file()))
        .unwrap_or(false)
}

pub fn disk_free_bytes(path: &Path) -> Option<u64> {
    let wide = wide_null(&path.to_string_lossy());
    let mut free = 0u64;
    unsafe {
        GetDiskFreeSpaceExW(PCWSTR(wide.as_ptr()), Some(&mut free), None, None).ok()?;
    }
    Some(free)
}

fn shell_execute(verb: &str, exe: &Path, args: &str) -> Result<(), String> {
    let verb = wide_null(verb);
    let file = wide_null(&exe.to_string_lossy());
    let params = wide_null(args);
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
        Err(format!("启动程序失败 (错误码 {})", result.0 as isize))
    } else {
        Ok(())
    }
}

/// Starts a process with the non-elevated linked token of the current elevated
/// process, so an update launched from an elevated KeyLume can still come back
/// as a normal user process when `runAsAdmin` is false.
fn launch_process_with_linked_token(exe: &Path, args: &str) -> Result<(), String> {
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_QUERY | TOKEN_DUPLICATE,
            &mut token,
        )
        .map_err(|e| format!("获取进程令牌失败: {e}"))?;
        let mut linked = TOKEN_LINKED_TOKEN::default();
        let mut returned = 0u32;
        let result = GetTokenInformation(
            token,
            TokenLinkedToken,
            Some(&mut linked as *mut _ as *mut core::ffi::c_void),
            size_of::<TOKEN_LINKED_TOKEN>() as u32,
            &mut returned,
        );
        let _ = CloseHandle(token);
        result.map_err(|e| format!("获取降权令牌失败: {e}"))?;
        let linked_token = linked.LinkedToken;
        let exe_wide = wide_null(&exe.to_string_lossy());
        let mut cmd = wide_null(&format!(
            "\"{}\"{}{}",
            exe.display(),
            if args.is_empty() { "" } else { " " },
            args
        ));
        let si = STARTUPINFOW {
            cb: size_of::<STARTUPINFOW>() as u32,
            ..Default::default()
        };
        let mut pi = PROCESS_INFORMATION::default();
        let result = CreateProcessWithTokenW(
            linked_token,
            LOGON_WITH_PROFILE,
            PCWSTR(exe_wide.as_ptr()),
            Some(PWSTR(cmd.as_mut_ptr())),
            PROCESS_CREATION_FLAGS(0),
            None,
            PCWSTR::null(),
            &si,
            &mut pi,
        );
        let _ = CloseHandle(linked_token);
        result.map_err(|e| format!("以普通权限启动程序失败: {e}"))?;
        let _ = CloseHandle(pi.hProcess);
        let _ = CloseHandle(pi.hThread);
    }
    Ok(())
}

pub fn launch_with_privilege(exe: &Path, args: &str, want_admin: bool) -> Result<(), String> {
    if want_admin {
        shell_execute("runas", exe, args)
    } else if is_process_elevated() {
        launch_process_with_linked_token(exe, args)
    } else {
        shell_execute("open", exe, args)
    }
}

pub fn launch_target_after_update(
    target: &Path,
    run_as_admin: bool,
    open_settings: bool,
) -> Result<(), String> {
    let args = if open_settings {
        "--after-update --open-settings"
    } else {
        "--after-update"
    };
    launch_with_privilege(target, args, run_as_admin)
}

pub fn launch_installer_update(
    setup: &Path,
    install_dir: &Path,
    run_as_admin: bool,
) -> Result<(), String> {
    let args = format!(
        "/SILENT /SUPPRESSMSGBOXES /NORESTART /CLOSEAPPLICATIONS /DIR=\"{}\"",
        install_dir.display()
    );
    launch_with_privilege(setup, &args, run_as_admin)
}

pub fn launch_portable_helper(
    staged_exe: &Path,
    staging: &Path,
    app_dir: &Path,
    old_pid: u32,
    run_as_admin: bool,
    relaunch: bool,
    open_settings: bool,
) -> Result<(), String> {
    let args = format!(
        "--portable-apply \"{}\" \"{}\" {} {} {} {}",
        staging.display(),
        app_dir.display(),
        old_pid,
        if run_as_admin { 1 } else { 0 },
        if relaunch { 1 } else { 0 },
        if open_settings { 1 } else { 0 }
    );
    shell_execute("open", staged_exe, &args)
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

const AUTOSTART_TASK_NAME: &str = "KeyLume AutoStart";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn set_run_key(enabled: bool) -> Result<(), String> {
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

fn autostart_task_exists() -> bool {
    std::process::Command::new("schtasks.exe")
        .args(["/Query", "/TN", AUTOSTART_TASK_NAME])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .is_ok_and(|out| out.status.success())
}

fn create_autostart_task() -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| format!("获取程序路径失败: {e}"))?;
    let task_run = format!("\"{}\" --autostart", exe.display());
    let output = std::process::Command::new("schtasks.exe")
        .args([
            "/Create",
            "/TN",
            AUTOSTART_TASK_NAME,
            "/TR",
            &task_run,
            "/SC",
            "ONLOGON",
            "/RL",
            "HIGHEST",
            "/F",
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("调用 schtasks 失败: {e}"))?;
    if output.status.success() {
        Ok(())
    } else {
        let detail = String::from_utf8_lossy(&output.stderr).trim().to_string();
        Err(format!("创建开机自启计划任务失败: {detail}"))
    }
}

fn remove_autostart_task() -> Result<(), String> {
    if !autostart_task_exists() {
        return Ok(());
    }
    let output = std::process::Command::new("schtasks.exe")
        .args(["/Delete", "/TN", AUTOSTART_TASK_NAME, "/F"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("调用 schtasks 失败: {e}"))?;
    if output.status.success() {
        Ok(())
    } else {
        let detail = String::from_utf8_lossy(&output.stderr).trim().to_string();
        Err(format!("删除开机自启计划任务失败: {detail}"))
    }
}

/// Configure login auto-start. When elevated startup is requested, a highest-
/// privilege ONLOGON scheduled task is used so Windows does not show a UAC
/// prompt at every sign-in; otherwise the per-user HKCU Run value is used.
pub fn set_auto_start(enabled: bool, elevated: bool) -> Result<(), String> {
    if !enabled {
        let run_result = set_run_key(false);
        let task_result = remove_autostart_task();
        return run_result.and(task_result);
    }
    if elevated {
        match create_autostart_task() {
            Ok(()) => {
                let _ = set_run_key(false);
                Ok(())
            }
            Err(error) => {
                // Fall back to the Run key so auto-start still works; the app
                // will request elevation at sign-in via `runAsAdmin`.
                let _ = set_run_key(true);
                Err(error)
            }
        }
    } else {
        set_run_key(true)?;
        let _ = remove_autostart_task();
        Ok(())
    }
}

pub struct SingleInstance {
    _mutex: HANDLE,
}

impl Drop for SingleInstance {
    fn drop(&mut self) {
        if !self._mutex.0.is_null() {
            unsafe {
                let _ = CloseHandle(self._mutex);
            }
        }
    }
}
fn acquire_single_instance_named(name: PCWSTR) -> Option<SingleInstance> {
    unsafe {
        let handle = CreateMutexW(None, false, name).ok()?;
        let already_exists = GetLastError() == ERROR_ALREADY_EXISTS;
        if already_exists {
            // Close our duplicate handle; otherwise the named mutex stays alive
            // even after the original owner exits, and handoff retries never
            // succeed.
            let _ = CloseHandle(handle);
            return None;
        }
        Some(SingleInstance { _mutex: handle })
    }
}

/// Acquire the per-session single-instance mutex. Returns `None` when another
/// instance already owns it.
pub fn acquire_single_instance() -> Option<SingleInstance> {
    acquire_single_instance_named(windows::core::w!("Local\\KeyLume.Singleton"))
}

pub fn unnecessary_placeholder() {}

pub fn wide_null(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn rect_width(rect: RECT) -> i32 {
    rect.right - rect.left
}

pub fn rect_height(rect: RECT) -> i32 {
    rect.bottom - rect.top
}

/// Log verbosity, ordered from quietest to most verbose. `advanced.log_level`
/// in the config selects the active threshold; unknown values fall back to
/// `Info` so a hand-edited config never silences startup diagnostics.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogLevel {
    Error = 0,
    Warn = 1,
    Info = 2,
    Debug = 3,
}

impl LogLevel {
    pub fn parse(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "error" => Self::Error,
            "warn" | "warning" => Self::Warn,
            "debug" | "trace" => Self::Debug,
            _ => Self::Info,
        }
    }
}

static ACTIVE_LOG_LEVEL: AtomicU8 = AtomicU8::new(LogLevel::Info as u8);

/// Maximum size of the active log file before it rolls over to `keylume.log.1`.
/// One backup plus the active file bounds the log directory at roughly 2 MiB.
const LOG_MAX_BYTES: u64 = 1024 * 1024;
const LOG_BACKUP_NAME: &str = "keylume.log.1";

pub fn set_log_level(level: &str) {
    ACTIVE_LOG_LEVEL.store(LogLevel::parse(level) as u8, Ordering::Relaxed);
}

pub fn active_log_level() -> LogLevel {
    match ACTIVE_LOG_LEVEL.load(Ordering::Relaxed) {
        0 => LogLevel::Error,
        1 => LogLevel::Warn,
        3 => LogLevel::Debug,
        _ => LogLevel::Info,
    }
}

fn log_path() -> PathBuf {
    let base = crate::config::config_path();
    let dir = base.parent().map(|p| p.to_path_buf()).unwrap_or_default();
    let _ = std::fs::create_dir_all(&dir);
    dir.join("keylume.log")
}

/// Writes one line at `level` when the configured threshold allows it.
pub fn write_log(level: LogLevel, message: &str) {
    if !level_enabled(level, active_log_level()) {
        return;
    }
    let local = unsafe { GetLocalTime() };
    let timestamp = format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        local.wYear, local.wMonth, local.wDay, local.wHour, local.wMinute, local.wSecond
    );
    append_log_line(
        &log_path(),
        &format!("[{timestamp}] {message}"),
        LOG_MAX_BYTES,
    );
}

fn level_enabled(level: LogLevel, active: LogLevel) -> bool {
    level as u8 <= active as u8
}

fn append_log_line(path: &Path, line: &str, max_bytes: u64) {
    use std::io::Write;
    if std::fs::metadata(path).is_ok_and(|meta| meta.len() >= max_bytes) {
        let backup = path.with_file_name(LOG_BACKUP_NAME);
        let _ = std::fs::remove_file(&backup);
        let _ = std::fs::rename(path, &backup);
    }
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let _ = writeln!(file, "{line}");
    }
}

pub fn log_error(message: &str) {
    write_log(LogLevel::Error, message);
}

pub fn log_line(message: &str) {
    write_log(LogLevel::Info, message);
}

pub fn log_debug(message: &str) {
    write_log(LogLevel::Debug, message);
}

pub fn log_warn(message: &str) {
    write_log(LogLevel::Warn, message);
}

pub fn unused(_: &REG_VALUE_TYPE) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_instance_mutex_handoff_does_not_leak_handles() {
        let name = format!("Local\\KeyLume.Test.{}.{}", std::process::id(), 1);
        let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
        let pcwstr = PCWSTR(wide.as_ptr());
        let first = acquire_single_instance_named(pcwstr).expect("first acquire");
        assert!(acquire_single_instance_named(pcwstr).is_none());
        assert!(acquire_single_instance_named(pcwstr).is_none());
        drop(first);
        let second = acquire_single_instance_named(pcwstr).expect("acquire after release");
        drop(second);
    }

    #[test]
    fn log_level_filters_and_rotates_at_one_megabyte() {
        assert_eq!(LogLevel::parse("error"), LogLevel::Error);
        assert_eq!(LogLevel::parse("WARN"), LogLevel::Warn);
        assert_eq!(LogLevel::parse("debug"), LogLevel::Debug);
        assert_eq!(LogLevel::parse("trace"), LogLevel::Debug);
        assert_eq!(LogLevel::parse("bogus"), LogLevel::Info);
        assert_eq!(LogLevel::parse(""), LogLevel::Info);
        assert!(level_enabled(LogLevel::Error, LogLevel::Error));
        assert!(!level_enabled(LogLevel::Warn, LogLevel::Error));
        assert!(!level_enabled(LogLevel::Debug, LogLevel::Info));
        assert!(level_enabled(LogLevel::Info, LogLevel::Info));
        assert!(level_enabled(LogLevel::Warn, LogLevel::Debug));

        let dir = std::env::temp_dir().join(format!("keylume-log-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("keylume.log");
        // Below the limit the file only grows.
        append_log_line(&path, "first", 32);
        append_log_line(&path, "second", 32);
        append_log_line(&path, "third-line-over-limit", 32);
        assert!(!dir.join(LOG_BACKUP_NAME).exists());
        // Once the active file has reached the limit, the next write rolls it
        // into the single backup and starts a fresh active file.
        append_log_line(&path, "fresh", 32);
        let backup = std::fs::read_to_string(dir.join(LOG_BACKUP_NAME)).unwrap();
        let active = std::fs::read_to_string(&path).unwrap();
        assert!(backup.contains("first") && backup.contains("second"));
        assert!(backup.contains("third-line-over-limit"));
        assert_eq!(active.trim(), "fresh");
        // A second rollover replaces the old backup instead of accumulating.
        append_log_line(&path, "again", 1);
        let active = std::fs::read_to_string(&path).unwrap();
        let backup = std::fs::read_to_string(dir.join(LOG_BACKUP_NAME)).unwrap();
        assert_eq!(active.trim(), "again");
        assert!(backup.contains("fresh"));
        assert!(!backup.contains("first"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
