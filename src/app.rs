use std::mem::size_of;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::HBRUSH as GdiHBRUSH;
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, ChangeWindowMessageFilterEx, CreatePopupMenu, CreateWindowExW, DefWindowProcW,
    DestroyMenu, DispatchMessageW, FindWindowW, GetCursorPos, GetMessageW, GetWindowLongPtrW,
    KillTimer, LoadCursorW, PostMessageW, PostQuitMessage, RegisterClassExW,
    RegisterWindowMessageW, SetForegroundWindow, SetTimer, SetWindowLongPtrW, TrackPopupMenuEx,
    TranslateMessage, CS_HREDRAW, CS_VREDRAW, GWLP_USERDATA, HICON, HMENU, IDC_ARROW, MF_CHECKED,
    MF_STRING, MSG, MSGFLT_ALLOW, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON, WINDOW_EX_STYLE,
    WM_APP, WM_CLOSE, WM_CONTEXTMENU, WM_ENDSESSION, WM_INPUT, WM_LBUTTONDBLCLK, WM_NULL,
    WM_RBUTTONUP, WM_TIMER, WNDCLASSEXW, WS_OVERLAPPEDWINDOW,
};

use crate::config::{config_path, Config, ConfigStore};
use crate::i18n::{t, Lang};
use crate::input::{InputMonitor, LockEvent, LockKey};
use crate::osd::{spawn_render_thread, RenderHandle};
use crate::platform::{
    foreground_window, init_dpi_awareness, is_portable, is_process_elevated,
    launch_installer_update, launch_portable_helper, log_error, log_line, log_warn,
    module_instance, set_auto_start, set_log_level, system_lock_states, trim_working_set,
    SingleInstance,
};
use crate::settings::SettingsWindow;
use crate::tray::{menu_label, TrayIcon};
use crate::update::{
    self, CheckOutcome, DownloadResult, UpdateKind, UpdateOffer, UpdateStateFile, UpdateStatus,
};

pub const WM_APP_TRAY: u32 = WM_APP + 1;
pub const WM_APP_TRAY_RESTORE: u32 = WM_APP + 3;
pub const WM_APP_QUIT: u32 = WM_APP + 4;

const SYNC_TIMER_ID: usize = 1;
const SYNC_POLL_MS: u32 = 400;
const UPDATE_TIMER_ID: usize = 2;
const UPDATE_PUMP_TIMER_ID: usize = 3;
const UPDATE_PUMP_MS: u32 = 50;
const MANUAL_CHECK_MIN_MS: u64 = 2000;
const VERIFY_TIMER_ID: usize = 4;
const VERIFY_POLL_MS: u32 = 10;
const VERIFY_DELAY_MS: u64 = 25;

enum UpdateEvent {
    Checked {
        generation: u64,
        manual: bool,
        outcome: Result<CheckOutcome, String>,
    },
    Downloaded {
        generation: u64,
        version: String,
        result: Result<DownloadResult, String>,
    },
}

const HIDDEN_CLASS: PCWSTR = w!("KeyLume.Hidden");
const SHOW_SETTINGS_MESSAGE: PCWSTR = w!("KeyLume.ShowSettings");
const TASKBAR_CREATED_MESSAGE: PCWSTR = w!("TaskbarCreated");

const ID_ENABLE: u32 = 1001;
const ID_SETTINGS: u32 = 1003;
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
    pending_verify: [Option<Instant>; 3],
    verify_timer_active: bool,
    update_shared: Arc<Mutex<UpdateStatus>>,
    update_state: UpdateStateFile,
    update_offer: Option<UpdateOffer>,
    update_busy: bool,
    update_generation: u64,
    update_check_started: Option<Instant>,
    deferred_check: Option<(Instant, UpdateEvent)>,
    update_cancel: Option<Arc<AtomicBool>>,
    update_tx: Sender<UpdateEvent>,
    update_rx: Receiver<UpdateEvent>,
    update_pump_active: bool,
    updating_exiting: bool,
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
            w!("KeyLume"),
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
        set_log_level(&cfg.advanced.log_level);
        if let Err(e) = set_auto_start(cfg.general.auto_start, cfg.general.run_as_admin) {
            log_warn(&format!("开机自启同步失败: {e}"));
        }

        let hidden_hwnd = create_hidden_window()?;
        let input = InputMonitor::register(hidden_hwnd, system_lock_states())?;
        let lang = Lang::from_code(&cfg.general.language);

        let mut tray = TrayIcon::new(hidden_hwnd, WM_APP_TRAY, lang);
        tray.set_visible(!cfg.general.hide_tray_icon);

        unsafe {
            let _ = SetTimer(Some(hidden_hwnd), SYNC_TIMER_ID, SYNC_POLL_MS, None);
        }
        let show_settings_message = unsafe { RegisterWindowMessageW(SHOW_SETTINGS_MESSAGE) };
        unsafe {
            let _ =
                ChangeWindowMessageFilterEx(hidden_hwnd, show_settings_message, MSGFLT_ALLOW, None);
        }
        let taskbar_created_message = unsafe { RegisterWindowMessageW(TASKBAR_CREATED_MESSAGE) };

        let render = match spawn_render_thread(store.clone()) {
            Ok(handle) => Some(handle),
            Err(e) => {
                log_error(&format!("OSD 渲染线程启动失败: {e}"));
                None
            }
        };

        if let Some(warning) = load_warning {
            log_warn(&format!("配置已重置: {warning}"));
            tray.notify(
                t(lang, "notify.config_reset_title"),
                t(lang, "notify.config_reset_body"),
            );
        }

        let mut update_state = update::load_state();
        let mut initial_status = UpdateStatus::UpToDate;
        if let Some(pending) = update_state.pending.clone() {
            let still_newer = update::is_newer_version(&pending.version, update::CURRENT_VERSION);
            if !still_newer || !update::pending_is_valid(&pending) {
                update_state.pending = None;
                update::save_state(&update_state);
                update::cleanup_update_artifacts();
            } else {
                initial_status = match UpdateKind::parse(&pending.kind) {
                    Some(UpdateKind::Installer) => UpdateStatus::ReadyInstall {
                        version: pending.version.clone(),
                    },
                    Some(UpdateKind::Portable) => UpdateStatus::ReadyPortable {
                        version: pending.version.clone(),
                    },
                    None => UpdateStatus::UpToDate,
                };
            }
        }
        let update_shared = Arc::new(Mutex::new(initial_status));
        let (update_tx, update_rx) = mpsc::channel();

        log_line("KeyLume 启动完成");
        trim_working_set();
        let mut app = Box::new(Self {
            store,
            hidden_hwnd,
            input,
            render,
            tray,
            paused_until: None,
            settings: None,
            show_settings_message,
            taskbar_created_message,
            pending_verify: [None; 3],
            verify_timer_active: false,
            update_shared,
            update_state,
            update_offer: None,
            update_busy: false,
            update_generation: 0,
            update_check_started: None,
            deferred_check: None,
            update_cancel: None,
            update_tx,
            update_rx,
            update_pump_active: false,
            updating_exiting: false,
            _instance: instance,
        });
        app.schedule_update_timer();
        Ok(app)
    }

    pub fn update_status(&self) -> UpdateStatus {
        self.update_shared.lock().clone()
    }

    fn set_update_status(&mut self, status: UpdateStatus) {
        *self.update_shared.lock() = status;
    }

    fn update_kind(&self) -> UpdateKind {
        if is_portable() {
            UpdateKind::Portable
        } else {
            UpdateKind::Installer
        }
    }

    fn notify_settings_update(&mut self) {
        if let Some(settings) = self.settings.as_mut() {
            settings.refresh_update();
        }
    }

    fn schedule_update_timer(&mut self) {
        unsafe {
            let _ = KillTimer(Some(self.hidden_hwnd), UPDATE_TIMER_ID);
        }
        if self.updating_exiting || !self.store.snapshot().general.auto_check_updates {
            return;
        }
        let delay = update::next_auto_check_delay(&self.update_state, update::unix_now());
        let ms = delay.saturating_mul(1000).clamp(1000, u32::MAX as u64) as u32;
        unsafe {
            let _ = SetTimer(Some(self.hidden_hwnd), UPDATE_TIMER_ID, ms, None);
        }
    }

    fn ensure_update_pump(&mut self) {
        if !self.update_pump_active {
            unsafe {
                SetTimer(
                    Some(self.hidden_hwnd),
                    UPDATE_PUMP_TIMER_ID,
                    UPDATE_PUMP_MS,
                    None,
                );
            }
            self.update_pump_active = true;
        }
    }

    fn on_update_timer(&mut self) {
        if self.update_busy || self.update_state.pending.is_some() {
            return;
        }
        if !self.store.snapshot().general.auto_check_updates {
            return;
        }
        self.request_update_check(false);
    }

    pub fn request_update_check(&mut self, manual: bool) {
        if self.update_busy || self.update_state.pending.is_some() {
            self.notify_settings_update();
            return;
        }
        if !manual {
            unsafe {
                let _ = KillTimer(Some(self.hidden_hwnd), UPDATE_TIMER_ID);
            }
        }
        self.update_busy = true;
        self.update_generation = self.update_generation.wrapping_add(1);
        let generation = self.update_generation;
        self.update_check_started = if manual { Some(Instant::now()) } else { None };
        self.deferred_check = None;
        self.set_update_status(UpdateStatus::Checking);
        self.ensure_update_pump();
        self.notify_settings_update();
        let tx = self.update_tx.clone();
        let kind = self.update_kind();
        let snapshot = self.store.snapshot();
        let channel = snapshot.general.update_channel;
        let source = snapshot.general.update_source;
        std::thread::spawn(move || {
            let outcome = update::check_for_update(kind, channel, source);
            let _ = tx.send(UpdateEvent::Checked {
                generation,
                manual,
                outcome,
            });
        });
    }

    fn on_update_channel_changed(&mut self) {
        if let Some(cancel) = self.update_cancel.take() {
            cancel.store(true, Ordering::SeqCst);
        }
        // Invalidate any in-flight check/download and drop artifacts from the
        // previous channel before checking the newly selected channel.
        self.update_generation = self.update_generation.wrapping_add(1);
        self.update_busy = false;
        self.update_check_started = None;
        self.deferred_check = None;
        self.update_offer = None;
        self.update_state.pending = None;
        update::save_state(&self.update_state);
        update::cleanup_update_artifacts();
        self.set_update_status(UpdateStatus::UpToDate);
        self.schedule_update_timer();
        self.notify_settings_update();
        // Treat an explicit channel switch like a manual check: never start a
        // download automatically, just present the "update available" state.
        self.request_update_check(true);
    }

    fn on_update_source_changed(&mut self) {
        if self.update_state.pending.is_some() {
            // Keep an already downloaded update; the source only affects
            // future checks/downloads.
            self.notify_settings_update();
            return;
        }
        if let Some(cancel) = self.update_cancel.take() {
            cancel.store(true, Ordering::SeqCst);
        }
        self.update_generation = self.update_generation.wrapping_add(1);
        self.update_busy = false;
        self.update_check_started = None;
        self.deferred_check = None;
        self.update_offer = None;
        update::cleanup_update_artifacts();
        self.set_update_status(UpdateStatus::UpToDate);
        self.notify_settings_update();
        self.request_update_check(true);
    }

    pub fn start_update_download(&mut self) {
        if self.update_busy {
            return;
        }
        let Some(offer) = self.update_offer.clone() else {
            return;
        };
        if !update::can_auto_download(&offer) {
            self.set_update_status(UpdateStatus::DownloadFailed {
                version: offer.version.clone(),
            });
            self.notify_settings_update();
            return;
        }
        self.update_busy = true;
        self.update_generation = self.update_generation.wrapping_add(1);
        let generation = self.update_generation;
        let cancel = Arc::new(AtomicBool::new(false));
        self.update_cancel = Some(cancel.clone());
        let version = offer.version.clone();
        self.set_update_status(UpdateStatus::Downloading {
            version: version.clone(),
            percent: 0,
        });
        self.ensure_update_pump();
        self.notify_settings_update();
        let tx = self.update_tx.clone();
        let shared = Arc::clone(&self.update_shared);
        let progress_version = version.clone();
        std::thread::spawn(move || {
            let result = update::download_update(
                &offer,
                |pct| {
                    *shared.lock() = UpdateStatus::Downloading {
                        version: progress_version.clone(),
                        percent: pct.min(100),
                    };
                },
                &cancel,
            );
            let _ = tx.send(UpdateEvent::Downloaded {
                generation,
                version,
                result,
            });
        });
    }

    pub fn retry_update_download(&mut self) {
        if self.update_offer.is_some() {
            self.start_update_download();
        } else {
            self.request_update_check(true);
        }
    }

    pub fn cancel_update_download(&mut self) {
        if let Some(cancel) = &self.update_cancel {
            cancel.store(true, Ordering::SeqCst);
        }
    }

    pub fn install_update(&mut self) -> Result<(), String> {
        let Some(pending) = self.update_state.pending.clone() else {
            return Err("没有待安装的更新".to_string());
        };
        let kind = UpdateKind::parse(&pending.kind).ok_or("更新类型无效")?;
        let cfg = self.store.snapshot();
        let exe = std::env::current_exe().map_err(|e| format!("获取程序路径失败: {e}"))?;
        let app_dir = exe.parent().map(PathBuf::from).ok_or("无法确定程序目录")?;
        match kind {
            UpdateKind::Installer => {
                let setup = PathBuf::from(&pending.path);
                launch_installer_update(&setup, &app_dir, cfg.general.run_as_admin)?;
                log_line("已启动更新安装程序");
            }
            UpdateKind::Portable => {
                let staging = PathBuf::from(&pending.path);
                let staged_exe = staging.join("keylume.exe");
                let open_settings = self.settings.is_some();
                launch_portable_helper(
                    &staged_exe,
                    &staging,
                    &app_dir,
                    std::process::id(),
                    cfg.general.run_as_admin,
                    true,
                    open_settings,
                )?;
                log_line("已启动便携版更新助手");
            }
        }
        self.updating_exiting = true;
        unsafe {
            let _ = PostMessageW(Some(self.hidden_hwnd), WM_APP_QUIT, WPARAM(0), LPARAM(0));
        }
        Ok(())
    }

    fn on_update_pump(&mut self) {
        // Manual checks keep the spinner visible for a consistent minimum time,
        // even when the request completes quickly from cached DNS/connections.
        let mut events = Vec::new();
        if let Some((deadline, event)) = self.deferred_check.take() {
            if Instant::now() >= deadline {
                events.push(event);
            } else {
                self.deferred_check = Some((deadline, event));
            }
        }
        while let Ok(event) = self.update_rx.try_recv() {
            if let UpdateEvent::Checked {
                generation, manual, ..
            } = &event
            {
                if *generation != self.update_generation {
                    continue;
                }
                if *manual {
                    if let Some(start) = self.update_check_started {
                        let deadline = start + Duration::from_millis(MANUAL_CHECK_MIN_MS);
                        if Instant::now() < deadline {
                            self.deferred_check = Some((deadline, event));
                            continue;
                        }
                    }
                }
            }
            events.push(event);
        }
        for event in events {
            match event {
                UpdateEvent::Checked {
                    generation,
                    manual,
                    outcome,
                } => {
                    if generation != self.update_generation {
                        continue;
                    }
                    self.update_busy = false;
                    self.update_check_started = None;
                    self.deferred_check = None;
                    let now = update::unix_now();
                    match outcome {
                        Ok(CheckOutcome::UpToDate) => {
                            self.update_state.last_checked_unix = now;
                            self.update_state.last_failed_unix = 0;
                            update::save_state(&self.update_state);
                            self.update_offer = None;
                            self.set_update_status(UpdateStatus::UpToDate);
                        }
                        Ok(CheckOutcome::Available(offer)) => {
                            self.update_state.last_checked_unix = now;
                            self.update_state.last_failed_unix = 0;
                            update::save_state(&self.update_state);
                            let version = offer.version.clone();
                            self.update_offer = Some(offer.clone());
                            let auto_download = self.store.snapshot().general.auto_download_updates;
                            // Manual checks always stop at "update available" and
                            // wait for an explicit click on the download button.
                            if !manual && auto_download && update::can_auto_download(&offer) {
                                self.start_update_download();
                            } else {
                                self.set_update_status(UpdateStatus::Available { version });
                            }
                        }
                        Err(e) => {
                            log_warn(&format!("检查更新失败，按已是最新版本处理: {e}"));
                            self.update_state.last_failed_unix = now;
                            update::save_state(&self.update_state);
                            self.set_update_status(UpdateStatus::UpToDate);
                        }
                    }
                    if !manual {
                        self.schedule_update_timer();
                    }
                    self.notify_settings_update();
                }
                UpdateEvent::Downloaded {
                    generation,
                    version,
                    result,
                } => {
                    if generation != self.update_generation {
                        continue;
                    }
                    self.update_busy = false;
                    self.update_cancel = None;
                    match result {
                        Ok(download) => {
                            let sha_path = download.archive.as_deref().unwrap_or(&download.path);
                            match update::sha256_file(sha_path) {
                                Ok(sha) => {
                                    let pending = update::make_pending(&download, sha);
                                    if !update::pending_is_valid(&pending) {
                                        log_error("更新文件校验失败");
                                        self.set_update_status(UpdateStatus::DownloadFailed {
                                            version,
                                        });
                                    } else {
                                        self.update_state.pending = Some(pending);
                                        update::save_state(&self.update_state);
                                        self.update_offer = None;
                                        let status = match download.kind {
                                            UpdateKind::Installer => UpdateStatus::ReadyInstall {
                                                version: version.clone(),
                                            },
                                            UpdateKind::Portable => UpdateStatus::ReadyPortable {
                                                version: version.clone(),
                                            },
                                        };
                                        log_line(&format!("更新 {version} 已下载就绪"));
                                        self.set_update_status(status);
                                    }
                                }
                                Err(e) => {
                                    log_error(&format!("计算更新文件校验值失败: {e}"));
                                    self.set_update_status(UpdateStatus::DownloadFailed {
                                        version,
                                    });
                                }
                            }
                        }
                        Err(e) if e == "已取消" => {
                            log_line("更新下载已取消");
                            let status = self
                                .update_offer
                                .as_ref()
                                .map(|offer| UpdateStatus::Available {
                                    version: offer.version.clone(),
                                })
                                .unwrap_or(UpdateStatus::UpToDate);
                            self.set_update_status(status);
                        }
                        Err(e) => {
                            log_warn(&format!("更新下载失败: {e}"));
                            self.set_update_status(UpdateStatus::DownloadFailed { version });
                        }
                    }
                    self.notify_settings_update();
                }
            }
        }
        if !self.update_busy && self.update_pump_active && self.deferred_check.is_none() {
            unsafe {
                let _ = KillTimer(Some(self.hidden_hwnd), UPDATE_PUMP_TIMER_ID);
            }
            self.update_pump_active = false;
        }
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
        log_line("KeyLume 退出");
        if !self.updating_exiting {
            if let Some(pending) = self.update_state.pending.clone() {
                if UpdateKind::parse(&pending.kind) == Some(UpdateKind::Portable)
                    && update::pending_is_valid(&pending)
                {
                    if let Ok(exe) = std::env::current_exe() {
                        if let Some(app_dir) = exe.parent() {
                            let staging = PathBuf::from(&pending.path);
                            let staged_exe = staging.join("keylume.exe");
                            let cfg = self.store.snapshot();
                            if let Err(e) = launch_portable_helper(
                                &staged_exe,
                                &staging,
                                app_dir,
                                std::process::id(),
                                cfg.general.run_as_admin,
                                false,
                                false,
                            ) {
                                log_error(&format!("退出时启动便携版更新助手失败: {e}"));
                            } else {
                                log_line("已安排退出后应用便携版更新");
                            }
                        }
                    }
                }
            }
        }
        self.tray.remove();
        if let Some(settings) = self.settings.as_mut() {
            settings.force_destroy();
        }
        self.settings = None;
        if let Some(mut render) = self.render.take() {
            render.quit();
        }
    }

    fn refresh_pause_state(&mut self) {
        if let Some(until) = self.paused_until {
            if Instant::now() >= until {
                self.paused_until = None;
                self.tray.set_paused(false, None);
            }
        }
    }

    fn ensure_verify_timer(&mut self) {
        if !self.verify_timer_active {
            unsafe {
                let _ = SetTimer(
                    Some(self.hidden_hwnd),
                    VERIFY_TIMER_ID,
                    VERIFY_POLL_MS,
                    None,
                );
            }
            self.verify_timer_active = true;
        }
    }

    fn stop_verify_timer(&mut self) {
        if self.verify_timer_active {
            unsafe {
                let _ = KillTimer(Some(self.hidden_hwnd), VERIFY_TIMER_ID);
            }
            self.verify_timer_active = false;
        }
    }

    fn on_sync_timer(&mut self) {
        // Do not let the silent periodic reconcile race an in-flight raw key
        // verification; it would update the cache before we can show the OSD.
        if self.pending_verify.iter().any(Option::is_some) {
            return;
        }
        let system = system_lock_states();
        // Reconcile silently: repairs cached state after remote-control tools,
        // UIPI/elevated windows, lock screen or external lock-key changes. It
        // must not emit OSD events on its own.
        let _ = self.input.sync_from_system(system);
    }

    fn on_raw_lock_key(&mut self, key: LockKey) {
        let system = system_lock_states();
        if let Some(event) = self.input.verify_key(key, system) {
            self.pending_verify[key.index()] = None;
            if self.pending_verify.iter().all(Option::is_none) {
                self.stop_verify_timer();
            }
            self.on_lock_event(event);
            return;
        }
        // The OS toggle bit is the source of truth. If it has not changed yet,
        // check once more shortly: a local key press can lag Raw Input by a
        // few milliseconds, while a remote-control tool that consumed the key
        // never changes the local state and will be ignored on the recheck.
        self.pending_verify[key.index()] =
            Some(Instant::now() + Duration::from_millis(VERIFY_DELAY_MS));
        self.ensure_verify_timer();
    }

    fn on_verify_timer(&mut self) {
        let now = Instant::now();
        let due: [bool; 3] =
            std::array::from_fn(|i| self.pending_verify[i].is_some_and(|deadline| now >= deadline));
        if !due.contains(&true) {
            if self.pending_verify.iter().all(Option::is_none) {
                self.stop_verify_timer();
            }
            return;
        }
        let system = system_lock_states();
        for key in [LockKey::Caps, LockKey::Num, LockKey::Scroll] {
            let index = key.index();
            if !due[index] {
                continue;
            }
            self.pending_verify[index] = None;
            if let Some(event) = self.input.verify_key(key, system) {
                self.on_lock_event(event);
            }
        }
        if self.pending_verify.iter().all(Option::is_none) {
            self.stop_verify_timer();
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

    pub fn open_settings(&mut self) {
        if let Some(settings) = self.settings.as_mut() {
            settings.show();
            return;
        }
        let app_ptr = self as *mut App;
        match SettingsWindow::create(self.store.clone(), app_ptr, Arc::clone(&self.update_shared)) {
            Ok(mut window) => {
                window.show();
                self.settings = Some(window);
            }
            Err(e) => {
                log_error(&format!("设置窗口创建失败: {e}"));
            }
        }
    }

    fn build_tray_menu(&mut self) -> Option<HMENU> {
        self.refresh_pause_state();
        let cfg = self.store.snapshot();
        let lang = Lang::from_code(&cfg.general.language);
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
            add(MF_STRING, ID_SETTINGS, t(lang, "tray.open"));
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
            ID_SETTINGS => self.open_settings(),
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
        let auto_reg_changed = previous.general.auto_start != updated.general.auto_start
            || previous.general.run_as_admin != updated.general.run_as_admin;
        if auto_reg_changed {
            // Enabling elevated startup from a non-elevated process restarts
            // elevated; the new elevated instance will migrate auto-start to
            // the scheduled task during App::new.
            let defer_migration = !previous.general.run_as_admin
                && updated.general.run_as_admin
                && !is_process_elevated();
            if !defer_migration {
                if let Err(e) =
                    set_auto_start(updated.general.auto_start, updated.general.run_as_admin)
                {
                    log_warn(&format!("开机自启同步失败: {e}"));
                    let lang = Lang::from_code(&updated.general.language);
                    self.tray.notify(t(lang, "notify.autostart_failed"), &e);
                }
            }
        }
        if previous.general.language != updated.general.language {
            let lang = Lang::from_code(&updated.general.language);
            self.tray.set_language(lang);
        }
        if previous.general.hide_tray_icon != updated.general.hide_tray_icon {
            self.tray.set_visible(!updated.general.hide_tray_icon);
        }
        if previous.general.update_channel != updated.general.update_channel {
            self.on_update_channel_changed();
        } else if previous.general.update_source != updated.general.update_source {
            self.on_update_source_changed();
        }
        if previous.general.auto_check_updates != updated.general.auto_check_updates {
            self.schedule_update_timer();
        }
        if !previous.general.auto_download_updates
            && updated.general.auto_download_updates
            && matches!(self.update_status(), UpdateStatus::Available { .. })
        {
            self.start_update_download();
        }
        if let Some(render) = &self.render {
            render.notify_config();
        }
        if previous.advanced.log_level != updated.advanced.log_level {
            set_log_level(&updated.advanced.log_level);
        }
        log_line("配置已更新");
        Ok(updated)
    }

    /// Spawns an elevated copy of KeyLume (UAC) and schedules this instance to
    /// exit so the new process can take over the single-instance mutex.
    pub fn restart_elevated(&mut self) -> Result<(), String> {
        log_line("请求以管理员身份重启");
        if let Err(e) = crate::platform::launch_elevated_self() {
            log_error(&format!("请求管理员重启失败: {e}"));
            return Err(e);
        }
        log_line("已启动管理员实例，当前实例即将退出");
        unsafe {
            let _ = PostMessageW(Some(self.hidden_hwnd), WM_APP_QUIT, WPARAM(0), LPARAM(0));
        }
        Ok(())
    }

    pub fn preview_osd(&mut self, key: LockKey, state: bool) {
        if let Some(render) = &self.render {
            render.show(key, state, foreground_window());
        }
    }

    /// Update config in memory and refresh live consumers (slider dragging).
    pub fn apply_config_memory<F: FnOnce(&mut Config)>(&mut self, mutate: F) -> Config {
        let updated = self.store.update_in_memory(mutate);
        set_log_level(&updated.advanced.log_level);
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
                log_error(&format!("配置保存失败: {e}"));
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
                if let Some(key) = self.input.handle_raw_input(lparam) {
                    self.on_raw_lock_key(key);
                }
                LRESULT(0)
            }
            WM_APP_TRAY_RESTORE => {
                self.tray.restore();
                LRESULT(0)
            }
            WM_TIMER if wparam.0 == SYNC_TIMER_ID => {
                self.on_sync_timer();
                LRESULT(0)
            }
            WM_TIMER if wparam.0 == UPDATE_TIMER_ID => {
                self.on_update_timer();
                LRESULT(0)
            }
            WM_TIMER if wparam.0 == UPDATE_PUMP_TIMER_ID => {
                self.on_update_pump();
                LRESULT(0)
            }
            WM_TIMER if wparam.0 == VERIFY_TIMER_ID => {
                self.on_verify_timer();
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
                if cmd != 0 {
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
