use keylume::config::{Config, ThemeMode};
use keylume::input::{LockEvent, LockKey, LockStateMachine, LockStates, VK_CAPITAL};

#[test]
fn lock_key_mapping_is_stable() {
    assert_eq!(LockKey::from_vk(VK_CAPITAL), Some(LockKey::Caps));
    assert_eq!(LockKey::from_vk(0x90), Some(LockKey::Num));
    assert_eq!(LockKey::from_vk(0x91), Some(LockKey::Scroll));
    assert_eq!(LockKey::from_vk(0x41), None);
    assert_eq!(LockKey::Caps.vk(), VK_CAPITAL);
}

#[test]
fn fresh_key_down_reports_once_without_toggling_cache() {
    let mut machine = LockStateMachine::new(LockStates::default());

    let key = machine
        .on_key_down(VK_CAPITAL, false)
        .expect("first down reports key");
    assert_eq!(key, LockKey::Caps);
    // Raw Input alone must not change the authoritative cached state.
    assert!(!machine.states().caps);

    // Auto-repeat while held: no second press, state unchanged.
    assert_eq!(machine.on_key_down(VK_CAPITAL, false), None);
    assert_eq!(machine.on_key_down(VK_CAPITAL, false), None);
    assert!(!machine.states().caps);

    // Key up is ignored; next down reports another fresh press.
    assert_eq!(machine.on_key_down(VK_CAPITAL, true), None);
    assert_eq!(machine.on_key_down(VK_CAPITAL, false), Some(LockKey::Caps));
}

#[test]
fn verify_key_follows_system_toggle_state() {
    let mut machine = LockStateMachine::new(LockStates::default());

    let event = machine
        .verify_key(
            LockKey::Caps,
            LockStates {
                caps: true,
                ..LockStates::default()
            },
        )
        .expect("system toggled on");
    assert_eq!(
        event,
        LockEvent {
            key: LockKey::Caps,
            state: true
        }
    );
    assert!(machine.states().caps);

    // A remote-control tool that consumed the key leaves the OS toggle bit
    // unchanged: verification must not emit an OSD event or alter the cache.
    let mut machine = LockStateMachine::new(LockStates::default());
    assert_eq!(machine.on_key_down(VK_CAPITAL, false), Some(LockKey::Caps));
    assert_eq!(
        machine.verify_key(LockKey::Caps, LockStates::default()),
        None
    );
    assert!(!machine.states().caps);

    let mut machine = LockStateMachine::new(LockStates {
        caps: true,
        ..LockStates::default()
    });
    let event = machine
        .verify_key(LockKey::Caps, LockStates::default())
        .expect("system toggled off");
    assert_eq!(
        event,
        LockEvent {
            key: LockKey::Caps,
            state: false
        }
    );
    assert!(!machine.states().caps);
}

#[test]
fn verify_key_only_updates_the_verified_key() {
    let mut machine = LockStateMachine::new(LockStates::default());
    let system = LockStates {
        caps: true,
        num: true,
        scroll: false,
    };
    let event = machine.verify_key(LockKey::Caps, system).unwrap();
    assert_eq!(
        event,
        LockEvent {
            key: LockKey::Caps,
            state: true
        }
    );
    assert!(machine.states().caps);
    assert!(!machine.states().num);
}

#[test]
fn three_keys_are_independent() {
    let mut machine = LockStateMachine::new(LockStates::default());

    assert_eq!(machine.on_key_down(0x90, false), Some(LockKey::Num));
    assert_eq!(machine.on_key_down(0x91, false), Some(LockKey::Scroll));
    assert_eq!(machine.on_key_down(0x14, false), Some(LockKey::Caps));
    let system = LockStates {
        caps: true,
        num: true,
        scroll: true,
    };
    assert!(machine.verify_key(LockKey::Caps, system).is_some());
    assert!(machine.verify_key(LockKey::Num, system).is_some());
    assert!(machine.verify_key(LockKey::Scroll, system).is_some());
    assert!(machine.states().num && machine.states().scroll && machine.states().caps);

    // Non-lock keys never emit events or alter state.
    assert_eq!(machine.on_key_down(0x41, false), None);
    assert!(machine.states().num && machine.states().scroll && machine.states().caps);
}

#[test]
fn out_of_range_vk_is_ignored() {
    let mut machine = LockStateMachine::new(LockStates::default());
    assert_eq!(machine.on_key_down(300, false), None);
    assert_eq!(machine.on_key_down(u16::MAX, true), None);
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
    assert_eq!(config.osd.theme, ThemeMode::System);
    assert!(!serde_json::to_string(&config)
        .unwrap()
        .contains("offsetBottomDp"));
}

#[test]
fn config_sanitize_clamps_values() {
    let mut config = Config::default();
    config.osd.duration_ms = 50;
    config.osd.scale = 9.0;
    config.osd.opacity = 0.0;
    config.osd.blur_percent = 500;

    let fixed = config.sanitize();
    assert!(!fixed.is_empty());
    assert_eq!(config.osd.duration_ms, 400);
    assert_eq!(config.osd.scale, 1.5);
    assert_eq!(config.osd.opacity, 0.3);
    assert_eq!(config.osd.blur_percent, 100);
}
