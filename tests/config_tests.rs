use std::fs;

use keylume::config::{Config, ConfigStore};

fn temp_dir(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "keylume-test-{}-{}-{}",
        name,
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn missing_file_uses_defaults() {
    let dir = temp_dir("missing");
    let store = ConfigStore::load(dir.join("config.json"));
    assert!(store.load_warning().is_none());
    assert_eq!(store.snapshot(), Config::default());
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn corrupt_file_is_backed_up_and_defaults_loaded() {
    let dir = temp_dir("corrupt");
    let path = dir.join("config.json");
    fs::write(&path, "{ not valid json").unwrap();

    let store = ConfigStore::load(&path);
    assert!(store.load_warning().is_some());
    assert_eq!(store.snapshot(), Config::default());
    assert!(!path.exists());

    let backups: Vec<_> = fs::read_dir(&dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with("config.bad-"))
        .collect();
    assert_eq!(backups.len(), 1);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn missing_fields_keep_defaults_and_out_of_range_are_clamped() {
    let dir = temp_dir("compat");
    let path = dir.join("config.json");
    fs::write(
        &path,
        r#"{
          "version": 1,
          "osd": {
            "durationMs": 9999,
            "scale": 0.1,
            "opacity": 2.0,
            "keys": { "capsLock": false }
          }
        }"#,
    )
    .unwrap();

    let store = ConfigStore::load(&path);
    assert!(store.load_warning().is_some());
    let cfg = store.snapshot();
    assert_eq!(cfg.osd.duration_ms, 3000);
    assert_eq!(cfg.osd.scale, 0.8);
    assert_eq!(cfg.osd.opacity, 1.0);
    assert!(!cfg.osd.keys.caps_lock);
    // Missing fields filled from defaults.
    assert!(cfg.osd.keys.num_lock);
    assert_eq!(cfg.osd.blur_percent, 20);
    assert_eq!(cfg.osd.theme, keylume::config::ThemeMode::System);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn update_persists_atomically_and_roundtrips() {
    let dir = temp_dir("save");
    let path = dir.join("config.json");
    let store = ConfigStore::load(&path);

    let updated = store
        .update(|cfg| {
            cfg.osd.duration_ms = 1500;
            cfg.osd.scale = 1.25;
            cfg.osd.theme = keylume::config::ThemeMode::Dark;
        })
        .expect("save succeeds");
    assert_eq!(updated.osd.duration_ms, 1500);
    assert_eq!(updated.osd.scale, 1.25);
    assert!(!path.with_extension("json.tmp").exists());

    let reloaded = ConfigStore::load(&path);
    assert!(reloaded.load_warning().is_none());
    assert_eq!(reloaded.snapshot().osd.duration_ms, 1500);
    assert_eq!(reloaded.snapshot().osd.scale, 1.25);
    assert_eq!(
        reloaded.snapshot().osd.theme,
        keylume::config::ThemeMode::Dark
    );

    let _ = fs::remove_dir_all(dir);
}

#[test]
fn update_clamps_invalid_input_before_saving() {
    let dir = temp_dir("clamp");
    let path = dir.join("config.json");
    let store = ConfigStore::load(&path);

    let updated = store
        .update(|cfg| {
            cfg.osd.duration_ms = 1;
            cfg.osd.blur_percent = 300;
        })
        .unwrap();
    assert_eq!(updated.osd.duration_ms, 400);
    assert_eq!(updated.osd.blur_percent, 100);

    let reloaded = ConfigStore::load(&path);
    assert!(reloaded.load_warning().is_none());
    assert_eq!(reloaded.snapshot().osd.duration_ms, 400);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn new_fields_normalize_language_and_monitor() {
    let dir = temp_dir("normalize");
    let path = dir.join("config.json");
    fs::write(
        &path,
        r#"{
          "version": 1,
          "general": { "reducedMotion": true, "language": "EN_us" },
          "osd": { "monitor": "foreground" }
        }"#,
    )
    .unwrap();

    let store = ConfigStore::load(&path);
    assert!(store.load_warning().is_some());
    let cfg = store.snapshot();
    assert_eq!(cfg.general.language, "en-US");
    assert_eq!(cfg.osd.monitor, "");
    assert!(!serde_json::to_string(&cfg)
        .unwrap()
        .contains("reducedMotion"));

    // The corrected config was saved, so the next launch is silent.
    let reloaded = ConfigStore::load(&path);
    assert!(reloaded.load_warning().is_none());
    assert_eq!(reloaded.snapshot().general.language, "en-US");
    assert_eq!(reloaded.snapshot().osd.monitor, "");
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn position_presets_and_legacy_fallback() {
    use keylume::config::{osd_effective_percent, osd_matching_preset, Config, PositionPreset};
    let mut cfg = Config::default().osd;
    assert_eq!(osd_effective_percent(&cfg), (50, 0));
    assert_eq!(
        osd_matching_preset(&cfg),
        Some(PositionPreset::BottomCenter)
    );
    assert_eq!(PositionPreset::TopLeft.percent(), (0, 100));
    assert_eq!(PositionPreset::Center.percent(), (50, 50));
    assert_eq!(PositionPreset::BottomRight.percent(), (100, 0));
    cfg.pos_x_percent = Some(20);
    cfg.pos_y_percent = Some(30);
    assert_eq!(osd_matching_preset(&cfg), None);
    cfg.pos_x_percent = Some(100);
    cfg.pos_y_percent = Some(0);
    assert_eq!(osd_matching_preset(&cfg), Some(PositionPreset::BottomRight));
    cfg.pos_x_percent = Some(200);
    cfg.pos_y_percent = Some(999);
    let mut full = Config {
        osd: cfg,
        ..Config::default()
    };
    let fixed = full.sanitize();
    assert!(!fixed.is_empty());
    assert_eq!(full.osd.pos_x_percent, Some(100));
    assert_eq!(full.osd.pos_y_percent, Some(100));
}
#[test]
fn general_theme_and_hide_tray_roundtrip() {
    use keylume::config::{ThemeMode, UpdateChannel, FONT_SIZE_DEFAULT};
    let dir = temp_dir("general-ui");
    let path = dir.join("config.json");
    let store = ConfigStore::load(&path);
    let defaults = store.snapshot();
    assert_eq!(defaults.general.theme, ThemeMode::System);
    assert_eq!(defaults.general.font_size, FONT_SIZE_DEFAULT);
    assert_eq!(defaults.general.font_size, 13);
    assert!(!defaults.general.hide_tray_icon);
    assert!(!defaults.general.run_as_admin);
    assert!(defaults.general.auto_check_updates);
    assert!(defaults.general.auto_download_updates);
    assert_eq!(defaults.general.update_channel, UpdateChannel::Stable);
    assert!(defaults.general.update_mirror.is_empty());

    store
        .update(|cfg| {
            cfg.general.theme = ThemeMode::Light;
            cfg.general.font_size = 16;
            cfg.general.hide_tray_icon = true;
            cfg.general.run_as_admin = true;
            cfg.general.auto_check_updates = false;
            cfg.general.auto_download_updates = false;
            cfg.general.update_channel = UpdateChannel::Preview;
            cfg.general.update_mirror =
                " https://mirror.example.com/Young-ZJ66/KeyLume/ ".to_string();
        })
        .unwrap();
    let reloaded = ConfigStore::load(&path);
    assert!(reloaded.load_warning().is_none());
    assert_eq!(reloaded.snapshot().general.theme, ThemeMode::Light);
    assert_eq!(reloaded.snapshot().general.font_size, 16);
    assert!(reloaded.snapshot().general.hide_tray_icon);
    assert!(reloaded.snapshot().general.run_as_admin);
    assert!(!reloaded.snapshot().general.auto_check_updates);
    assert!(!reloaded.snapshot().general.auto_download_updates);
    assert_eq!(
        reloaded.snapshot().general.update_channel,
        UpdateChannel::Preview
    );
    assert_eq!(
        reloaded.snapshot().general.update_mirror,
        "https://mirror.example.com/Young-ZJ66/KeyLume"
    );
    let raw = fs::read_to_string(&path).unwrap();
    assert!(raw.contains("autoCheckUpdates"));
    assert!(raw.contains("autoDownloadUpdates"));
    assert!(raw.contains("\"updateChannel\": \"preview\""));
    assert!(raw.contains("\"updateMirror\""));
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn font_size_is_clamped() {
    use keylume::config::{Config, FONT_SIZE_MAX, FONT_SIZE_MIN};
    let mut cfg = Config::default();
    cfg.general.font_size = 4;
    let fixed = cfg.sanitize();
    assert!(!fixed.is_empty());
    assert_eq!(cfg.general.font_size, FONT_SIZE_MIN);
    cfg.general.font_size = 99;
    let fixed = cfg.sanitize();
    assert!(!fixed.is_empty());
    assert_eq!(cfg.general.font_size, FONT_SIZE_MAX);
}

#[test]
fn utf8_bom_is_accepted() {
    use keylume::config::Config;
    let dir = temp_dir("bom");
    let path = dir.join("config.json");
    let json = serde_json::to_string(&Config::default()).unwrap();
    fs::write(&path, format!("\u{feff}{json}")).unwrap();
    let store = ConfigStore::load(&path);
    assert!(store.load_warning().is_none());
    assert_eq!(store.snapshot().general.font_size, 13);
    let _ = fs::remove_dir_all(dir);
}
