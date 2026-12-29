pub mod model;
pub mod store;

pub use model::{
    osd_effective_percent, osd_matching_preset, AdvancedConfig, Config, GeneralConfig, KeySwitches,
    OsdConfig, PositionPreset, ThemeMode,
};
pub use store::{config_path, run_as_admin_requested, ConfigStore};
