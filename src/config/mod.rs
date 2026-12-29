pub mod model;
pub mod store;

pub use model::{
    osd_effective_position, osd_matching_preset, osd_preset_coords, AdvancedConfig, Config,
    GeneralConfig, KeySwitches, OsdConfig, PositionPreset, ThemeMode, POSITION_MARGIN_DP,
};
pub use store::{config_path, ConfigStore};
