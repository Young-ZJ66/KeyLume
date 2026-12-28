pub const VK_CAPITAL: u16 = 0x14;
pub const VK_NUMLOCK: u16 = 0x90;
pub const VK_SCROLL: u16 = 0x91;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LockKey {
    Caps,
    Num,
    Scroll,
}

impl LockKey {
    pub fn from_vk(vk: u16) -> Option<Self> {
        match vk {
            VK_CAPITAL => Some(Self::Caps),
            VK_NUMLOCK => Some(Self::Num),
            VK_SCROLL => Some(Self::Scroll),
            _ => None,
        }
    }

    pub fn vk(self) -> u16 {
        match self {
            Self::Caps => VK_CAPITAL,
            Self::Num => VK_NUMLOCK,
            Self::Scroll => VK_SCROLL,
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Caps => "大写锁定",
            Self::Num => "数字键盘",
            Self::Scroll => "滚动锁定",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LockEvent {
    pub key: LockKey,
    pub state: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LockStates {
    pub caps: bool,
    pub num: bool,
    pub scroll: bool,
}

impl LockStates {
    pub fn get(&self, key: LockKey) -> bool {
        match key {
            LockKey::Caps => self.caps,
            LockKey::Num => self.num,
            LockKey::Scroll => self.scroll,
        }
    }

    pub fn set(&mut self, key: LockKey, value: bool) {
        match key {
            LockKey::Caps => self.caps = value,
            LockKey::Num => self.num = value,
            LockKey::Scroll => self.scroll = value,
        }
    }
}

/// Tracks physical lock-key presses, filters auto-repeat, and keeps the
/// authoritative lock state used to drive OSD events.
#[derive(Debug, Clone)]
pub struct LockStateMachine {
    pressed: [bool; 256],
    states: LockStates,
}

impl LockStateMachine {
    pub fn new(initial: LockStates) -> Self {
        Self {
            pressed: [false; 256],
            states: initial,
        }
    }

    pub fn states(&self) -> LockStates {
        self.states
    }

    /// Process one raw keyboard event.
    ///
    /// `is_break` is true for key-up events (`RI_KEY_BREAK`). Returns an event
    /// only when a lock key transitioned on a fresh key-down.
    pub fn on_key(&mut self, vk: u16, is_break: bool) -> Option<LockEvent> {
        let idx = usize::from(vk);
        if idx >= self.pressed.len() {
            return None;
        }

        if is_break {
            self.pressed[idx] = false;
            return None;
        }

        let key = LockKey::from_vk(vk)?;
        if self.pressed[idx] {
            // Auto-repeat: ignore repeated down events while the key is held.
            return None;
        }
        self.pressed[idx] = true;

        let state = !self.states.get(key);
        self.states.set(key, state);
        Some(LockEvent { key, state })
    }

    /// Reconcile cached state against the system state. Returns events for any
    /// keys whose state changed during reconciliation.
    pub fn sync_from(&mut self, system: LockStates) -> Vec<LockEvent> {
        let mut events = Vec::new();
        for key in [LockKey::Caps, LockKey::Num, LockKey::Scroll] {
            let new_state = system.get(key);
            if self.states.get(key) != new_state {
                self.states.set(key, new_state);
                events.push(LockEvent {
                    key,
                    state: new_state,
                });
            }
        }
        events
    }
}
