use keylume::config::{Config, ThemeMode};
use keylume::input::{LockKey, LockStateMachine, LockStates, VK_CAPITAL};

#[test]
fn lock_key_mapping_is_stable() {
    assert_eq!(LockKey::from_vk(VK_CAPITAL), Some(LockKey::Caps));
    assert_eq!(LockKey::from_vk(0x90), Some(LockKey::Num));
    assert_eq!(LockKey::from_vk(0x91), Some(LockKey::Scroll));
    assert_eq!(LockKey::from_vk(0x41), None);
    assert_eq!(LockKey::Caps.vk(), VK_CAPITAL);
}

#[test]
fn fresh_key_down_toggles_once() {
    let mut machine = LockStateMachine::new(LockStates::default());

    let event = machine
        .on_key(VK_CAPITAL, false)
        .expect("first down toggles");
    assert_eq!(event.key, LockKey::Caps);
    assert!(event.state);

    // Auto-repeat while held: no event, state unchanged.
    assert!(machine.on_key(VK_CAPITAL, false).is_none());
    assert!(machine.on_key(VK_CAPITAL, false).is_none());
    assert!(machine.states().caps);

    // Key up is ignored; next down toggles off.
    assert!(machine.on_key(VK_CAPITAL, true).is_none());
    let event = machine
        .on_key(VK_CAPITAL, false)
        .expect("second down toggles");
    assert!(!event.state);
    assert!(!machine.states().caps);
}

#[test]
fn three_keys_are_independent() {
    let mut machine = LockStateMachine::new(LockStates::default());

    assert!(machine.on_key(0x90, false).unwrap().state);
    assert!(machine.on_key(0x91, false).unwrap().state);
    assert!(machine.on_key(0x14, false).unwrap().state);
    assert!(machine.states().num);
    assert!(machine.states().scroll);
    assert!(machine.states().caps);

    // Non-lock keys never emit events or alter state.
    assert!(machine.on_key(0x41, false).is_none());
    assert!(machine.states().num && machine.states().scroll && machine.states().caps);
}

#[test]
fn out_of_range_vk_is_ignored() {
    let mut machine = LockStateMachine::new(LockStates::default());
    assert!(machine.on_key(300, false).is_none());
    assert!(machine.on_key(u16::MAX, true).is_none());
}

#[test]
fn sync_from_system_emits_only_changes() {
    let mut machine = LockStateMachine::new(LockStates::default());
    let events = machine.sync_from(LockStates {
        caps: true,
        num: false,
        scroll: true,
    });
    assert_eq!(events.len(), 2);
    assert!(machine.states().caps);
    assert!(machine.states().scroll);

    let events = machine.sync_from(LockStates {
        caps: true,
        num: false,
        scroll: true,
    });
    assert!(events.is_empty());
}

#[test]
fn config_defaults_match_spec() {
    let config = Config::default();
    assert_eq!(config.version, 1);
    assert!(config.osd.enabled);
    assert!(config.osd.keys.caps_lock);
    assert!(config.osd.keys.num_lock);
    assert!(config.osd.keys.scroll_lock);
    assert_eq!(config.osd.duration_ms, 1000);
    assert_eq!(config.osd.scale, 1.0);
    assert_eq!(config.osd.opacity, 1.0);
    assert_eq!(config.osd.blur_percent, 20);
    assert!(!config.osd.real_glass);
    assert!(!config.osd.win2d_glass);
    assert_eq!(config.osd.theme, ThemeMode::System);
    assert_eq!(config.osd.offset_bottom_dp, 72);
}

#[test]
fn config_sanitize_clamps_values() {
    let mut config = Config::default();
    config.osd.duration_ms = 50;
    config.osd.scale = 9.0;
    config.osd.opacity = 0.0;
    config.osd.blur_percent = 500;
    config.osd.offset_bottom_dp = -10;

    let fixed = config.sanitize();
    assert!(!fixed.is_empty());
    assert_eq!(config.osd.duration_ms, 400);
    assert_eq!(config.osd.scale, 1.5);
    assert_eq!(config.osd.opacity, 0.3);
    assert_eq!(config.osd.blur_percent, 100);
    assert_eq!(config.osd.offset_bottom_dp, 0);
}
