use serde::{Deserialize, Serialize};

pub const CONFIG_VERSION: u32 = 1;

pub const DURATION_MS_RANGE: std::ops::RangeInclusive<u32> = 400..=3000;
pub const SCALE_RANGE: std::ops::RangeInclusive<f32> = 0.8..=1.5;
pub const OPACITY_RANGE: std::ops::RangeInclusive<f32> = 0.3..=1.0;
pub const BLUR_PERCENT_RANGE: std::ops::RangeInclusive<u32> = 0..=100;
pub const OFFSET_BOTTOM_DP_RANGE: std::ops::RangeInclusive<i32> = 0..=400;

pub const POSITION_DP_RANGE: std::ops::RangeInclusive<i32> = 0..=10000;
pub const POSITION_MARGIN_DP: f32 = 72.0;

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
}

fn position_bounds(work_w_dp: f32, work_h_dp: f32, scale: f32) -> (f32, f32) {
    let card_w = 180.0 * scale;
    let card_h = 140.0 * scale;
    ((work_w_dp - card_w).max(0.0), (work_h_dp - card_h).max(0.0))
}

/// Top-left coordinate of the OSD card in logical dp within the monitor work area.
pub fn osd_preset_coords(
    preset: PositionPreset,
    work_w_dp: f32,
    work_h_dp: f32,
    scale: f32,
) -> (i32, i32) {
    let (max_x, max_y) = position_bounds(work_w_dp, work_h_dp, scale);
    let left = POSITION_MARGIN_DP.min(max_x);
    let top = POSITION_MARGIN_DP.min(max_y);
    let center_x = max_x * 0.5;
    let center_y = max_y * 0.5;
    let right = (max_x - POSITION_MARGIN_DP).max(0.0);
    let bottom = (max_y - POSITION_MARGIN_DP).max(0.0);
    let (x, y) = match preset {
        PositionPreset::TopLeft => (left, top),
        PositionPreset::TopCenter => (center_x, top),
        PositionPreset::TopRight => (right, top),
        PositionPreset::MiddleLeft => (left, center_y),
        PositionPreset::Center => (center_x, center_y),
        PositionPreset::MiddleRight => (right, center_y),
        PositionPreset::BottomLeft => (left, bottom),
        PositionPreset::BottomCenter => (center_x, bottom),
        PositionPreset::BottomRight => (right, bottom),
    };
    (
        x.round().clamp(0.0, max_x) as i32,
        y.round().clamp(0.0, max_y) as i32,
    )
}

/// Effective top-left coordinate, preserving the legacy bottom-center placement
/// when explicit X/Y coordinates have not been set yet.
pub fn osd_effective_position(cfg: &OsdConfig, work_w_dp: f32, work_h_dp: f32) -> (i32, i32) {
    let (max_x, max_y) = position_bounds(work_w_dp, work_h_dp, cfg.scale);
    let (x, y) = match (cfg.pos_x_dp, cfg.pos_y_dp) {
        (Some(x), Some(y)) => (x as f32, y as f32),
        _ => (max_x * 0.5, max_y - cfg.offset_bottom_dp as f32),
    };
    (
        x.clamp(0.0, max_x).round() as i32,
        y.clamp(0.0, max_y).round() as i32,
    )
}

pub fn osd_matching_preset(
    cfg: &OsdConfig,
    work_w_dp: f32,
    work_h_dp: f32,
) -> Option<PositionPreset> {
    let pos = osd_effective_position(cfg, work_w_dp, work_h_dp);
    PositionPreset::ALL
        .into_iter()
        .find(|&preset| osd_preset_coords(preset, work_w_dp, work_h_dp, cfg.scale) == pos)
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

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct GeneralConfig {
    pub auto_start: bool,
    pub language: String,
}

impl Default for GeneralConfig {
    fn default() -> Self {
        Self {
            auto_start: false,
            language: "zh-CN".to_string(),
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
    pub offset_bottom_dp: i32,
    /// Top-left position in logical dp within the monitor work area. `None`
    /// falls back to the legacy bottom-center placement using `offset_bottom_dp`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pos_x_dp: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pos_y_dp: Option<i32>,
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
            offset_bottom_dp: 72,
            pos_x_dp: None,
            pos_y_dp: None,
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

        if !OFFSET_BOTTOM_DP_RANGE.contains(&self.osd.offset_bottom_dp) {
            let old = self.osd.offset_bottom_dp;
            self.osd.offset_bottom_dp = self.osd.offset_bottom_dp.clamp(
                *OFFSET_BOTTOM_DP_RANGE.start(),
                *OFFSET_BOTTOM_DP_RANGE.end(),
            );
            fixed.push(format!(
                "osd.offsetBottomDp {} -> {}",
                old, self.osd.offset_bottom_dp
            ));
        }

        if let Some(x) = self.osd.pos_x_dp {
            if !POSITION_DP_RANGE.contains(&x) {
                self.osd.pos_x_dp =
                    Some(x.clamp(*POSITION_DP_RANGE.start(), *POSITION_DP_RANGE.end()));
                fixed.push(format!("osd.posXDp {x} clamped"));
            }
        }
        if let Some(y) = self.osd.pos_y_dp {
            if !POSITION_DP_RANGE.contains(&y) {
                self.osd.pos_y_dp =
                    Some(y.clamp(*POSITION_DP_RANGE.start(), *POSITION_DP_RANGE.end()));
                fixed.push(format!("osd.posYDp {y} clamped"));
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

        let trimmed_monitor = self.osd.monitor.trim().to_string();
        let normalized_monitor = match trimmed_monitor.as_str() {
            "foreground" | "primary" | "cursor" => String::new(),
            _ => trimmed_monitor.chars().take(64).collect(),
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
