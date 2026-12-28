use std::mem::size_of;
use std::sync::Arc;
use std::time::{Duration, Instant};

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::HBRUSH as GdiHBRUSH;
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DispatchMessageW,
    FindWindowW, GetCursorPos, GetMessageW, GetWindowLongPtrW, LoadCursorW, MessageBoxW,
    PostMessageW, PostQuitMessage, RegisterClassExW, RegisterWindowMessageW, SetForegroundWindow,
    SetWindowLongPtrW, TrackPopupMenuEx, TranslateMessage, CS_HREDRAW, CS_VREDRAW, GWLP_USERDATA,
    HICON, HMENU, IDC_ARROW, MB_ICONINFORMATION, MB_OK, MF_CHECKED, MF_SEPARATOR, MF_STRING, MSG,
    TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON, WINDOW_EX_STYLE, WM_APP, WM_CLOSE,
    WM_CONTEXTMENU, WM_ENDSESSION, WM_INPUT, WM_LBUTTONDBLCLK, WM_NULL, WM_RBUTTONUP, WNDCLASSEXW,
    WS_OVERLAPPEDWINDOW,
};

use crate::config::{config_path, Config, ConfigStore};
use crate::i18n::{t, tf, Lang};
use crate::input::{InputMonitor, LockEvent, LockKey};
use crate::osd::{spawn_render_thread, RenderHandle};
use crate::platform::{
    foreground_window, init_dpi_awareness, log_line, module_instance, set_auto_start,
    system_lock_states, trim_working_set, SingleInstance,
};
use crate::settings::SettingsWindow;
use crate::tray::{menu_label, TrayIcon};

pub const WM_APP_TRAY: u32 = WM_APP + 1;
pub const WM_APP_RECHECK: u32 = WM_APP + 2;
pub const WM_APP_TRAY_RESTORE: u32 = WM_APP + 3;
pub const WM_APP_QUIT: u32 = WM_APP + 4;

const HIDDEN_CLASS: PCWSTR = w!("SmartKey.Hidden");
const SHOW_SETTINGS_MESSAGE: PCWSTR = w!("SmartKey.ShowSettings");
const TASKBAR_CREATED_MESSAGE: PCWSTR = w!("TaskbarCreated");

const ID_ENABLE: u32 = 1001;
const ID_PAUSE: u32 = 1002;
const ID_SETTINGS: u32 = 1003;
const ID_AUTOSTART: u32 = 1004;
const ID_ABOUT: u32 = 1005;
const ID_EXIT: u32 = 1006;

pub struct App {
    pub(crate) store: Arc<ConfigStore>,
    pub(crate) hidden_hwnd: HWND,
    input: InputMonitor,
    render: Option<RenderHandle>,
    tray: TrayIcon,
    paused_until: Option<Instant>,
    settings: Option<SettingsWindow>,
    show_settings_message: u32,
    taskbar_created_message: u32,
    _instance: SingleInstance,
}

fn create_hidden_window() -> Result<HWND, String> {
    let hinstance = module_instance();
    unsafe {
        let cursor = LoadCursorW(None, IDC_ARROW).unwrap_or_default();
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(app_wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinstance,
            hIcon: HICON::default(),
            hCursor: cursor,
            hbrBackground: GdiHBRUSH(std::ptr::null_mut()),
            lpszMenuName: PCWSTR::null(),
            lpszClassName: HIDDEN_CLASS,
            hIconSm: HICON::default(),
        };
        let atom = RegisterClassExW(&wc);
        if atom == 0 {
            let err = windows::Win32::Foundation::GetLastError();
            if err != windows::Win32::Foundation::ERROR_CLASS_ALREADY_EXISTS {
                return Err(format!("注册核心窗口类失败 (错误 {})", err.0));
            }
        }
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            HIDDEN_CLASS,
            w!("SmartKey"),
            WS_OVERLAPPEDWINDOW,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(hinstance),
            None,
        )
        .map_err(|e| format!("创建核心窗口失败: {e}"))
    }
}

impl App {
    pub fn new(instance: SingleInstance) -> Result<Box<Self>, String> {
        init_dpi_awareness();
        let store = Arc::new(ConfigStore::load(config_path()));
        let load_warning = store.load_warning().map(|s| s.to_string());
        let cfg = store.snapshot();
        if cfg.general.auto_start {
            let _ = set_auto_start(true);
        }

        let hidden_hwnd = create_hidden_window()?;
        let input = InputMonitor::register(hidden_hwnd, system_lock_states())?;
        let lang = Lang::from_code(&cfg.general.language);

        let mut tray = TrayIcon::new(hidden_hwnd, WM_APP_TRAY, lang);
        tray.add();

        let show_settings_message = unsafe { RegisterWindowMessageW(SHOW_SETTINGS_MESSAGE) };
        let taskbar_created_message = unsafe { RegisterWindowMessageW(TASKBAR_CREATED_MESSAGE) };

        let render = match spawn_render_thread(store.clone()) {
            Ok(handle) => Some(handle),
            Err(e) => {
                log_line(&format!("OSD 渲染线程启动失败: {e}"));
                None
            }
        };

        if let Some(warning) = load_warning {
            log_line(&format!("配置已重置: {warning}"));
            tray.notify(
                t(lang, "notify.config_reset_title"),
                t(lang, "notify.config_reset_body"),
            );
        }

        log_line("SmartKey 启动完成");
        trim_working_set();
        Ok(Box::new(Self {
            store,
            hidden_hwnd,
            input,
            render,
            tray,
            paused_until: None,
            settings: None,
            show_settings_message,
            taskbar_created_message,
            _instance: instance,
        }))
    }

    pub fn run(app: Box<Self>) -> i32 {
        let ptr = Box::into_raw(app);
        unsafe {
            SetWindowLongPtrW((*ptr).hidden_hwnd, GWLP_USERDATA, ptr as isize);
            let mut msg = MSG::default();
            loop {
                let ret = GetMessageW(&mut msg, None, 0, 0);
                if ret.0 <= 0 {
                    break;
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            let mut app = Box::from_raw(ptr);
            app.shutdown();
        }
        0
    }

    fn shutdown(&mut self) {
        log_line("SmartKey 退出");
        self.tray.remove();
        if let Some(settings) = self.settings.as_mut() {
            settings.force_destroy();
        }
        self.settings = None;
        if let Some(mut render) = self.render.take() {
            render.quit();
        }
    }

    fn lang(&self) -> Lang {
        Lang::from_code(&self.store.snapshot().general.language)
    }

    pub fn about_text(&self) -> String {
        tf(
            self.lang(),
            "about.body",
            &[("version", env!("CARGO_PKG_VERSION"))],
        )
    }

    fn refresh_pause_state(&mut self) {
        if let Some(until) = self.paused_until {
            if Instant::now() >= until {
                self.paused_until = None;
                self.tray.set_paused(false, None);
            }
        }
    }

    fn on_lock_event(&mut self, event: LockEvent) {
        self.refresh_pause_state();
        let cfg = self.store.snapshot();
        if !cfg.osd.enabled {
            return;
        }
        let enabled = match event.key {
            LockKey::Caps => cfg.osd.keys.caps_lock,
            LockKey::Num => cfg.osd.keys.num_lock,
            LockKey::Scroll => cfg.osd.keys.scroll_lock,
        };
        if !enabled || self.paused_until.is_some() {
            return;
        }
        if let Some(render) = &self.render {
            render.show(event.key, event.state, foreground_window());
        }
    }

    fn open_settings(&mut self) {
        if let Some(settings) = self.settings.as_mut() {
            settings.show();
            return;
        }
        let app_ptr = self as *mut App;
        match SettingsWindow::create(self.store.clone(), app_ptr) {
            Ok(mut window) => {
                window.show();
                self.settings = Some(window);
            }
            Err(e) => {
                log_line(&format!("设置窗口创建失败: {e}"));
            }
        }
    }

    fn build_tray_menu(&mut self) -> Option<HMENU> {
        self.refresh_pause_state();
        let cfg = self.store.snapshot();
        let lang = Lang::from_code(&cfg.general.language);
        let paused = self.paused_until.is_some();
        unsafe {
            let menu = CreatePopupMenu().ok()?;
            let add = |flags: windows::Win32::UI::WindowsAndMessaging::MENU_ITEM_FLAGS,
                       id: u32,
                       label: &str| {
                let wide = menu_label(label);
                let _ = AppendMenuW(menu, flags, id as usize, PCWSTR::from_raw(wide.as_ptr()));
            };
            add(
                if cfg.osd.enabled {
                    MF_STRING | MF_CHECKED
                } else {
                    MF_STRING
                },
                ID_ENABLE,
                t(lang, "tray.enable_osd"),
            );
            add(
                MF_STRING,
                ID_PAUSE,
                if paused {
                    t(lang, "tray.resume")
                } else {
                    t(lang, "tray.pause")
                },
            );
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            add(MF_STRING, ID_SETTINGS, t(lang, "tray.settings"));
            add(
                if cfg.general.auto_start {
                    MF_STRING | MF_CHECKED
                } else {
                    MF_STRING
                },
                ID_AUTOSTART,
                t(lang, "tray.autostart"),
            );
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            add(MF_STRING, ID_ABOUT, t(lang, "tray.about"));
            add(MF_STRING, ID_EXIT, t(lang, "tray.exit"));
            Some(menu)
        }
    }

    fn handle_menu_command(&mut self, cmd: u32) {
        match cmd {
            ID_ENABLE => {
                let _ = self.apply_config(|cfg| {
                    cfg.osd.enabled = !cfg.osd.enabled;
                });
            }
            ID_PAUSE => {
                self.refresh_pause_state();
                if self.paused_until.is_some() {
                    self.paused_until = None;
                    self.tray.set_paused(false, None);
                } else {
                    self.paused_until = Some(Instant::now() + Duration::from_secs(3600));
                    self.tray.set_paused(true, Some(60));
                }
            }
            ID_SETTINGS => self.open_settings(),
            ID_AUTOSTART => {
                let next = !self.store.snapshot().general.auto_start;
                match set_auto_start(next) {
                    Ok(()) => {
                        let _ = self.apply_config(|cfg| {
                            cfg.general.auto_start = next;
                        });
                    }
                    Err(e) => {
                        log_line(&format!("开机自启设置失败: {e}"));
                        let lang = self.lang();
                        self.tray.notify(t(lang, "notify.autostart_failed"), &e);
                    }
                }
            }
            ID_EXIT => unsafe {
                let _ = PostMessageW(Some(self.hidden_hwnd), WM_APP_QUIT, WPARAM(0), LPARAM(0));
            },
            _ => {}
        }
    }

    /// Persist a config change and notify dependent components.
    pub fn apply_config<F: FnOnce(&mut Config)>(&mut self, mutate: F) -> Result<Config, String> {
        let previous = self.store.snapshot();
        let updated = self.store.update(mutate)?;
        if previous.general.auto_start != updated.general.auto_start {
            if let Err(e) = set_auto_start(updated.general.auto_start) {
                log_line(&format!("开机自启同步失败: {e}"));
                let lang = Lang::from_code(&updated.general.language);
                self.tray.notify(t(lang, "notify.autostart_failed"), &e);
            }
        }
        if previous.general.language != updated.general.language {
            let lang = Lang::from_code(&updated.general.language);
            self.tray.set_language(lang);
        }
        if let Some(render) = &self.render {
            render.notify_config();
        }
        log_line("配置已更新");
        Ok(updated)
    }

    pub fn preview_osd(&mut self, key: LockKey, state: bool) {
        if let Some(render) = &self.render {
            render.show(key, state, foreground_window());
        }
    }

    /// Update config in memory and refresh live consumers (slider dragging).
    pub fn apply_config_memory<F: FnOnce(&mut Config)>(&mut self, mutate: F) -> Config {
        let updated = self.store.update_in_memory(mutate);
        if let Some(render) = &self.render {
            render.notify_config();
        }
        updated
    }

    /// Persist the current in-memory config after a live edit finishes.
    pub fn persist_config(&mut self) -> Result<(), String> {
        match self.store.save() {
            Ok(()) => {
                log_line("配置已保存");
                Ok(())
            }
            Err(e) => {
                log_line(&format!("配置保存失败: {e}"));
                Err(e)
            }
        }
    }

    /// # Safety
    /// `self_ptr` must be a valid pointer to the live `App` instance.
    pub unsafe fn settings(self_ptr: *mut App) -> Option<&'static mut App> {
        if self_ptr.is_null() {
            None
        } else {
            Some(unsafe { &mut *self_ptr })
        }
    }

    fn handle_message(&mut self, hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        if msg == self.show_settings_message {
            self.open_settings();
            return LRESULT(0);
        }
        if msg == self.taskbar_created_message {
            self.tray.restore();
            return LRESULT(0);
        }
        match msg {
            WM_INPUT => {
                if let Some(event) = self.input.handle_raw_input(lparam) {
                    self.on_lock_event(event);
                }
                unsafe {
                    let _ = PostMessageW(Some(hwnd), WM_APP_RECHECK, WPARAM(0), LPARAM(0));
                }
                LRESULT(0)
            }
            WM_APP_RECHECK => {
                let system = system_lock_states();
                let events = self.input.sync_from_system(system);
                for event in events {
                    self.on_lock_event(event);
                }
                LRESULT(0)
            }
            WM_APP_TRAY_RESTORE => {
                self.tray.restore();
                LRESULT(0)
            }
            WM_APP_QUIT => {
                unsafe {
                    PostQuitMessage(0);
                }
                LRESULT(0)
            }
            WM_CLOSE => {
                unsafe {
                    PostQuitMessage(0);
                }
                LRESULT(0)
            }
            WM_ENDSESSION => {
                if wparam.0 != 0 {
                    self.tray.remove();
                }
                LRESULT(0)
            }
            _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
        }
    }
}

unsafe extern "system" fn app_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut App;
    if ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }

    if msg == WM_APP_TRAY {
        let mouse_message = lparam.0 as u32;
        if mouse_message == WM_RBUTTONUP || mouse_message == WM_CONTEXTMENU {
            let menu = {
                let app = &mut *ptr;
                app.build_tray_menu()
            };
            if let Some(menu) = menu {
                let mut pt = POINT::default();
                let _ = GetCursorPos(&mut pt);
                let _ = SetForegroundWindow(hwnd);
                let cmd = TrackPopupMenuEx(
                    menu,
                    TPM_RIGHTBUTTON.0 | TPM_RETURNCMD.0 | TPM_NONOTIFY.0,
                    pt.x,
                    pt.y,
                    hwnd,
                    None,
                );
                let _ = DestroyMenu(menu);
                let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
                let cmd = cmd.0 as u32;
                if cmd == ID_ABOUT {
                    let (text, title) = {
                        let app = &mut *ptr;
                        (app.about_text(), t(app.lang(), "tray.about").to_string())
                    };
                    let title = menu_label(&title);
                    let body = menu_label(&text);
                    MessageBoxW(
                        Some(hwnd),
                        PCWSTR::from_raw(body.as_ptr()),
                        PCWSTR::from_raw(title.as_ptr()),
                        MB_OK | MB_ICONINFORMATION,
                    );
                } else if cmd != 0 {
                    let app = &mut *ptr;
                    app.handle_menu_command(cmd);
                }
            }
            return LRESULT(0);
        }
        if mouse_message == WM_LBUTTONDBLCLK {
            let app = &mut *ptr;
            app.open_settings();
            return LRESULT(0);
        }
        return LRESULT(0);
    }

    let app = &mut *ptr;
    app.handle_message(hwnd, msg, wparam, lparam)
}

pub fn notify_existing_instance() -> bool {
    let message = unsafe { RegisterWindowMessageW(SHOW_SETTINGS_MESSAGE) };
    for _ in 0..25 {
        match unsafe { FindWindowW(HIDDEN_CLASS, PCWSTR::null()) } {
            Ok(hwnd) if !hwnd.0.is_null() => {
                unsafe {
                    let _ = PostMessageW(Some(hwnd), message, WPARAM(0), LPARAM(0));
                }
                return true;
            }
            _ => std::thread::sleep(Duration::from_millis(40)),
        }
    }
    false
}
