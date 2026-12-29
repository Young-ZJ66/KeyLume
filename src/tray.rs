use std::mem::size_of;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HINSTANCE, HWND};
use windows::Win32::UI::HiDpi::{GetDpiForSystem, GetSystemMetricsForDpi};
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_INFO, NIM_ADD, NIM_DELETE,
    NIM_MODIFY, NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    LoadIconW, LoadImageW, HICON, IMAGE_ICON, LR_DEFAULTCOLOR, SM_CXSMICON, SM_CYSMICON,
};

use crate::i18n::{tf, Lang};
use crate::platform::module_instance;

pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

fn copy_wide(dest: &mut [u16], text: &str) {
    dest.fill(0);
    for (slot, unit) in dest.iter_mut().zip(text.encode_utf16()) {
        *slot = unit;
    }
}

fn load_small_icon(hinstance: HINSTANCE, name: PCWSTR) -> Option<HICON> {
    unsafe {
        let dpi = GetDpiForSystem();
        let cx = GetSystemMetricsForDpi(SM_CXSMICON, dpi).max(1);
        let cy = GetSystemMetricsForDpi(SM_CYSMICON, dpi).max(1);
        LoadImageW(Some(hinstance), name, IMAGE_ICON, cx, cy, LR_DEFAULTCOLOR)
            .ok()
            .map(|handle| HICON(handle.0))
            .filter(|icon| !icon.0.is_null())
            .or_else(|| LoadIconW(Some(hinstance), name).ok())
    }
}

pub struct TrayIcon {
    hwnd: HWND,
    callback_message: u32,
    icon_normal: HICON,
    icon_paused: HICON,
    added: bool,
    wanted: bool,
    paused: bool,
    tip: String,
    lang: Lang,
}

impl TrayIcon {
    pub fn new(hwnd: HWND, callback_message: u32, lang: Lang) -> Self {
        let hinstance: HINSTANCE = module_instance();
        let icon_normal = load_small_icon(hinstance, w!("IDI_ICON")).unwrap_or_else(|| unsafe {
            LoadIconW(
                None,
                windows::Win32::UI::WindowsAndMessaging::IDI_APPLICATION,
            )
            .unwrap_or_default()
        });
        let icon_paused = load_small_icon(hinstance, w!("IDI_ICON_PAUSED")).unwrap_or(icon_normal);
        let tip = normal_tip(lang);
        Self {
            hwnd,
            callback_message,
            icon_normal,
            icon_paused,
            added: false,
            wanted: true,
            paused: false,
            tip,
            lang,
        }
    }

    pub fn set_language(&mut self, lang: Lang) {
        self.lang = lang;
        self.tip = if self.paused {
            tf(lang, "tray.tip_paused", &[("version", APP_VERSION)])
        } else {
            normal_tip(lang)
        };
        self.refresh();
    }

    fn base_data(&self) -> NOTIFYICONDATAW {
        NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: 1,
            uCallbackMessage: self.callback_message,
            ..Default::default()
        }
    }

    pub fn add(&mut self) {
        let mut data = self.base_data();
        data.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        data.hIcon = if self.paused {
            self.icon_paused
        } else {
            self.icon_normal
        };
        copy_wide(&mut data.szTip, &self.tip);
        let ok = unsafe { Shell_NotifyIconW(NIM_ADD, &data) };
        self.added = ok.as_bool();
    }

    pub fn remove(&mut self) {
        if self.added {
            let data = self.base_data();
            unsafe {
                let _ = Shell_NotifyIconW(NIM_DELETE, &data);
            }
            self.added = false;
        }
    }

    pub fn restore(&mut self) {
        if self.wanted {
            self.added = false;
            self.add();
        }
    }

    pub fn set_visible(&mut self, visible: bool) {
        self.wanted = visible;
        if visible {
            self.add();
        } else {
            self.remove();
        }
    }

    fn refresh(&mut self) {
        if !self.added {
            self.add();
            return;
        }
        let mut data = self.base_data();
        data.uFlags = NIF_ICON | NIF_TIP;
        data.hIcon = if self.paused {
            self.icon_paused
        } else {
            self.icon_normal
        };
        copy_wide(&mut data.szTip, &self.tip);
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &data);
        }
    }

    pub fn set_paused(&mut self, paused: bool, remaining_minutes: Option<u64>) {
        self.paused = paused;
        self.tip = if paused {
            match remaining_minutes {
                Some(minutes) if minutes > 0 => tf(
                    self.lang,
                    "tray.tip_paused_remaining",
                    &[("version", APP_VERSION), ("minutes", &minutes.to_string())],
                ),
                _ => tf(self.lang, "tray.tip_paused", &[("version", APP_VERSION)]),
            }
        } else {
            normal_tip(self.lang)
        };
        self.refresh();
    }

    pub fn notify(&mut self, title: &str, text: &str) {
        if !self.added {
            return;
        }
        let mut data = self.base_data();
        data.uFlags = NIF_INFO;
        copy_wide(&mut data.szInfoTitle, title);
        copy_wide(&mut data.szInfo, text);
        data.dwInfoFlags = NIIF_INFO;
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &data);
        }
    }
}

fn normal_tip(lang: Lang) -> String {
    tf(lang, "tray.tip_running", &[("version", APP_VERSION)])
}

pub fn menu_label(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn pcwstr_from(wide: &[u16]) -> PCWSTR {
    PCWSTR::from_raw(wide.as_ptr())
}
