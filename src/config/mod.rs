pub mod model;
pub mod store;

pub use model::{AdvancedConfig, Config, GeneralConfig, KeySwitches, OsdConfig, ThemeMode};
pub use store::{config_path, ConfigStore};
