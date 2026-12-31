pub mod model;
pub mod store;

pub use model::{
    osd_effective_percent, osd_matching_preset, AdvancedConfig, Config, GeneralConfig, KeySwitches,
    OsdConfig, PositionPreset, ThemeMode, UpdateChannel, UpdateSource, FONT_SIZE_DEFAULT,
    FONT_SIZE_MAX, FONT_SIZE_MIN, FONT_SIZE_RANGE,
};
pub use store::{config_path, run_as_admin_requested, ConfigStore};
