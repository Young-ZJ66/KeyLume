use serde::{Deserialize, Serialize};

pub const CONFIG_VERSION: u32 = 1;

pub const DURATION_MS_RANGE: std::ops::RangeInclusive<u32> = 400..=3000;
pub const SCALE_RANGE: std::ops::RangeInclusive<f32> = 0.8..=1.5;
pub const OPACITY_RANGE: std::ops::RangeInclusive<f32> = 0.3..=1.0;
pub const BLUR_PERCENT_RANGE: std::ops::RangeInclusive<u32> = 0..=100;
pub const POSITION_PERCENT_RANGE: std::ops::RangeInclusive<u32> = 0..=100;
pub const FONT_SIZE_MIN: u32 = 10;
pub const FONT_SIZE_MAX: u32 = 18;
pub const FONT_SIZE_DEFAULT: u32 = 13;
pub const FONT_SIZE_RANGE: std::ops::RangeInclusive<u32> = FONT_SIZE_MIN..=FONT_SIZE_MAX;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PositionPreset {
    TopLeft,
    TopCenter,
    TopRight,
    MiddleLeft,
    Center,
    MiddleRight,
    BottomLeft,
    BottomCenter,
    BottomRight,
}

impl PositionPreset {
    pub const ALL: [PositionPreset; 9] = [
        PositionPreset::TopLeft,
        PositionPreset::TopCenter,
        PositionPreset::TopRight,
        PositionPreset::MiddleLeft,
        PositionPreset::Center,
        PositionPreset::MiddleRight,
        PositionPreset::BottomLeft,
        PositionPreset::BottomCenter,
        PositionPreset::BottomRight,
    ];

    pub fn key(self) -> &'static str {
        match self {
            PositionPreset::TopLeft => "osd.position.top_left",
            PositionPreset::TopCenter => "osd.position.top_center",
            PositionPreset::TopRight => "osd.position.top_right",
            PositionPreset::MiddleLeft => "osd.position.middle_left",
            PositionPreset::Center => "osd.position.center",
            PositionPreset::MiddleRight => "osd.position.middle_right",
            PositionPreset::BottomLeft => "osd.position.bottom_left",
            PositionPreset::BottomCenter => "osd.position.bottom_center",
            PositionPreset::BottomRight => "osd.position.bottom_right",
        }
    }

    /// Position in percentage of the available travel range; origin is the
    /// bottom-left corner (X grows right, Y grows up).
    pub fn percent(self) -> (u32, u32) {
        match self {
            PositionPreset::TopLeft => (0, 100),
            PositionPreset::TopCenter => (50, 100),
            PositionPreset::TopRight => (100, 100),
            PositionPreset::MiddleLeft => (0, 50),
            PositionPreset::Center => (50, 50),
            PositionPreset::MiddleRight => (100, 50),
            PositionPreset::BottomLeft => (0, 0),
            PositionPreset::BottomCenter => (50, 0),
            PositionPreset::BottomRight => (100, 0),
        }
    }
}

/// Effective X/Y percentages with the bottom-center default.
pub fn osd_effective_percent(cfg: &OsdConfig) -> (u32, u32) {
    (
        cfg.pos_x_percent.unwrap_or(50).min(100),
        cfg.pos_y_percent.unwrap_or(0).min(100),
    )
}

pub fn osd_matching_preset(cfg: &OsdConfig) -> Option<PositionPreset> {
    let pos = osd_effective_percent(cfg);
    PositionPreset::ALL
        .into_iter()
        .find(|preset| preset.percent() == pos)
}

fn default_version() -> u32 {
    CONFIG_VERSION
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Config {
    pub version: u32,
    pub general: GeneralConfig,
    pub osd: OsdConfig,
    pub advanced: AdvancedConfig,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            version: default_version(),
            general: GeneralConfig::default(),
            osd: OsdConfig::default(),
            advanced: AdvancedConfig::default(),
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum UpdateChannel {
    #[default]
    Stable,
    Preview,
}

/// Where release metadata and update packages are downloaded from.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum UpdateSource {
    #[default]
    GitHub,
    Gitee,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct GeneralConfig {
    pub auto_start: bool,
    pub language: String,
    pub theme: ThemeMode,
    pub font_size: u32,
    pub hide_tray_icon: bool,
    pub run_as_admin: bool,
    pub auto_check_updates: bool,
    pub auto_download_updates: bool,
    pub update_channel: UpdateChannel,
    pub update_source: UpdateSource,
}

impl Default for GeneralConfig {
    fn default() -> Self {
        Self {
            auto_start: false,
            language: "zh-CN".to_string(),
            theme: ThemeMode::System,
            font_size: FONT_SIZE_DEFAULT,
            hide_tray_icon: false,
            run_as_admin: false,
            auto_check_updates: true,
            auto_download_updates: true,
            update_channel: UpdateChannel::Stable,
            update_source: UpdateSource::GitHub,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct AdvancedConfig {
    pub log_level: String,
}

impl Default for AdvancedConfig {
    fn default() -> Self {
        Self {
            log_level: "info".to_string(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct KeySwitches {
    pub caps_lock: bool,
    pub num_lock: bool,
    pub scroll_lock: bool,
}

impl Default for KeySwitches {
    fn default() -> Self {
        Self {
            caps_lock: true,
            num_lock: true,
            scroll_lock: true,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[derive(Default)]
pub enum ThemeMode {
    #[default]
    System,
    Dark,
    Light,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct OsdConfig {
    pub enabled: bool,
    pub keys: KeySwitches,
    pub duration_ms: u32,
    pub scale: f32,
    pub opacity: f32,
    pub blur_percent: u32,
    pub real_glass: bool,
    pub theme: ThemeMode,
    /// Monitor device name such as `\\.\DISPLAY1`; empty means the primary display.
    pub monitor: String,
    /// Position percentage over the available travel range; origin is the
    /// bottom-left corner (X grows right, Y grows up).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pos_x_percent: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pos_y_percent: Option<u32>,
}

impl Default for OsdConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            keys: KeySwitches::default(),
            duration_ms: 1000,
            scale: 1.0,
            opacity: 1.0,
            blur_percent: 20,
            real_glass: false,
            theme: ThemeMode::System,
            monitor: String::new(),
            pos_x_percent: None,
            pos_y_percent: None,
        }
    }
}

impl Config {
    /// Clamp out-of-range values and return a list of fields that were corrected.
    pub fn sanitize(&mut self) -> Vec<String> {
        let mut fixed = Vec::new();

        if self.version != CONFIG_VERSION {
            // Future versions are accepted as-is; older versions are upgraded in place.
            if self.version < CONFIG_VERSION {
                fixed.push(format!("version {} -> {}", self.version, CONFIG_VERSION));
                self.version = CONFIG_VERSION;
            }
        }

        if !DURATION_MS_RANGE.contains(&self.osd.duration_ms) {
            let old = self.osd.duration_ms;
            self.osd.duration_ms = self
                .osd
                .duration_ms
                .clamp(*DURATION_MS_RANGE.start(), *DURATION_MS_RANGE.end());
            fixed.push(format!(
                "osd.durationMs {} -> {}",
                old, self.osd.duration_ms
            ));
        }

        if !self.osd.scale.is_finite() || !SCALE_RANGE.contains(&self.osd.scale) {
            let old = self.osd.scale;
            self.osd.scale = if self.osd.scale.is_finite() {
                self.osd
                    .scale
                    .clamp(*SCALE_RANGE.start(), *SCALE_RANGE.end())
            } else {
                1.0
            };
            fixed.push(format!("osd.scale {} -> {}", old, self.osd.scale));
        }

        if !self.osd.opacity.is_finite() || !OPACITY_RANGE.contains(&self.osd.opacity) {
            let old = self.osd.opacity;
            self.osd.opacity = if self.osd.opacity.is_finite() {
                self.osd
                    .opacity
                    .clamp(*OPACITY_RANGE.start(), *OPACITY_RANGE.end())
            } else {
                0.8
            };
            fixed.push(format!("osd.opacity {} -> {}", old, self.osd.opacity));
        }

        if !BLUR_PERCENT_RANGE.contains(&self.osd.blur_percent) {
            let old = self.osd.blur_percent;
            self.osd.blur_percent = self
                .osd
                .blur_percent
                .clamp(*BLUR_PERCENT_RANGE.start(), *BLUR_PERCENT_RANGE.end());
            fixed.push(format!(
                "osd.blurPercent {} -> {}",
                old, self.osd.blur_percent
            ));
        }

        if let Some(x) = self.osd.pos_x_percent {
            if !POSITION_PERCENT_RANGE.contains(&x) {
                self.osd.pos_x_percent = Some(x.clamp(
                    *POSITION_PERCENT_RANGE.start(),
                    *POSITION_PERCENT_RANGE.end(),
                ));
                fixed.push(format!("osd.posXPercent {x} clamped"));
            }
        }
        if let Some(y) = self.osd.pos_y_percent {
            if !POSITION_PERCENT_RANGE.contains(&y) {
                self.osd.pos_y_percent = Some(y.clamp(
                    *POSITION_PERCENT_RANGE.start(),
                    *POSITION_PERCENT_RANGE.end(),
                ));
                fixed.push(format!("osd.posYPercent {y} clamped"));
            }
        }

        let canonical_lang = crate::i18n::Lang::from_code(&self.general.language).code();
        if self.general.language != canonical_lang {
            fixed.push(format!(
                "general.language {} -> {}",
                self.general.language, canonical_lang
            ));
            self.general.language = canonical_lang.to_string();
        }

        if !FONT_SIZE_RANGE.contains(&self.general.font_size) {
            let old = self.general.font_size;
            self.general.font_size = self
                .general
                .font_size
                .clamp(*FONT_SIZE_RANGE.start(), *FONT_SIZE_RANGE.end());
            fixed.push(format!(
                "general.fontSize {} -> {}",
                old, self.general.font_size
            ));
        }

        let trimmed_monitor = self.osd.monitor.trim().to_string();
        let normalized_monitor = if trimmed_monitor.eq_ignore_ascii_case("cursor") {
            "cursor".to_string()
        } else if trimmed_monitor.is_empty()
            || trimmed_monitor.eq_ignore_ascii_case("foreground")
            || trimmed_monitor.eq_ignore_ascii_case("primary")
        {
            String::new()
        } else {
            trimmed_monitor.chars().take(64).collect()
        };
        if self.osd.monitor != normalized_monitor {
            fixed.push("osd.monitor -> normalized".to_string());
            self.osd.monitor = normalized_monitor;
        }

        if self.advanced.log_level.trim().is_empty() {
            self.advanced.log_level = AdvancedConfig::default().log_level;
            fixed.push("advanced.logLevel -> info".to_string());
        }

        fixed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_preserves_follow_cursor_monitor_and_normalizes_aliases() {
        let mut cfg = Config::default();
        cfg.osd.monitor = " Cursor ".to_string();
        let fixed = cfg.sanitize();
        assert_eq!(cfg.osd.monitor, "cursor");
        assert!(fixed.iter().any(|f| f.contains("osd.monitor")));
        // Already canonical values are not rewritten or reported.
        assert!(cfg.sanitize().is_empty());
        cfg.osd.monitor = "foreground".to_string();
        cfg.sanitize();
        assert_eq!(cfg.osd.monitor, "");
        cfg.osd.monitor = "primary".to_string();
        cfg.sanitize();
        assert_eq!(cfg.osd.monitor, "");
        cfg.osd.monitor = "\\\\.\\DISPLAY2".to_string();
        cfg.sanitize();
        assert_eq!(cfg.osd.monitor, "\\\\.\\DISPLAY2");
    }
}
