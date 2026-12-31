use std::ffi::c_void;
use std::mem::{size_of, MaybeUninit};

use windows::Win32::Foundation::{HWND, LPARAM};
use windows::Win32::UI::Input::{
    GetRawInputData, RegisterRawInputDevices, HRAWINPUT, RAWINPUT, RAWINPUTDEVICE, RAWINPUTHEADER,
    RIDEV_INPUTSINK, RID_INPUT, RIM_TYPEKEYBOARD,
};

use super::lock_state::{LockEvent, LockKey, LockStateMachine, LockStates};

/// `RAWKEYBOARD::Flags` bit set when the key is released.
const RI_KEY_BREAK: u16 = 0x0001;

/// Registers a Raw Input keyboard sink on the hidden message window and turns
/// WM_INPUT packets into lock-key events.
pub struct InputMonitor {
    machine: LockStateMachine,
}

impl InputMonitor {
    pub fn register(hwnd: HWND, initial: LockStates) -> Result<Self, String> {
        let device = RAWINPUTDEVICE {
            usUsagePage: 0x01, // Generic Desktop Controls
            usUsage: 0x06,     // Keyboard
            dwFlags: RIDEV_INPUTSINK,
            hwndTarget: hwnd,
        };
        unsafe {
            RegisterRawInputDevices(&[device], size_of::<RAWINPUTDEVICE>() as u32)
                .map_err(|e| format!("注册 Raw Input 失败: {e}"))?;
        }
        Ok(Self {
            machine: LockStateMachine::new(initial),
        })
    }

    pub fn states(&self) -> LockStates {
        self.machine.states()
    }

    pub fn sync_from_system(&mut self, system: LockStates) -> Vec<LockEvent> {
        self.machine.sync_from(system)
    }

    pub fn verify_key(&mut self, key: LockKey, system: LockStates) -> Option<LockEvent> {
        self.machine.verify_key(key, system)
    }

    /// Handle `WM_INPUT`. Uses a stack buffer and performs no heap allocation.
    /// Returns a fresh lock-key press; callers verify it against OS state.
    pub fn handle_raw_input(&mut self, lparam: LPARAM) -> Option<LockKey> {
        unsafe {
            let mut raw = MaybeUninit::<RAWINPUT>::zeroed();
            let mut size = size_of::<RAWINPUT>() as u32;
            let copied = GetRawInputData(
                HRAWINPUT(lparam.0 as *mut c_void),
                RID_INPUT,
                Some(raw.as_mut_ptr().cast()),
                &mut size,
                size_of::<RAWINPUTHEADER>() as u32,
            );
            if copied == u32::MAX || copied == 0 {
                return None;
            }
            let raw = raw.assume_init();
            if raw.header.dwType != RIM_TYPEKEYBOARD.0 {
                return None;
            }
            let kb = raw.data.keyboard;
            if kb.VKey == 0 || kb.VKey == 0xFF {
                return None;
            }
            let is_break = (kb.Flags & RI_KEY_BREAK) != 0;
            self.machine.on_key_down(kb.VKey, is_break)
        }
    }
}
