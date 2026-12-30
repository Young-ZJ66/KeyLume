use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use parking_lot::RwLock;

use super::model::Config;

#[derive(Debug)]
pub struct ConfigStore {
    path: PathBuf,
    config: RwLock<Config>,
    load_warning: Option<String>,
}

fn strip_bom(text: &str) -> &str {
    text.strip_prefix('\u{feff}').unwrap_or(text)
}

/// Lightweight startup check used before the app creates its single-instance
/// mutex: returns whether the config asks for elevated startup.
pub fn run_as_admin_requested() -> bool {
    fs::read_to_string(config_path())
        .ok()
        .and_then(|text| serde_json::from_str::<Config>(strip_bom(&text)).ok())
        .is_some_and(|cfg| cfg.general.run_as_admin)
}

pub fn config_path() -> PathBuf {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            if dir.join("portable.flag").exists() {
                return dir.join("config.json");
            }
        }
    }

    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    let dir = base.join("KeyLume");
    let path = dir.join("config.json");
    // One-time migration from the old SmartKey config location.
    let legacy = base.join("SmartKey").join("config.json");
    if !path.exists() && legacy.exists() {
        let _ = fs::create_dir_all(&dir);
        let _ = fs::copy(&legacy, &path);
    }
    path
}

impl ConfigStore {
    pub fn load(path: impl AsRef<Path>) -> Self {
        let path = path.as_ref().to_path_buf();
        let mut warning = None;
        let mut sanitized = false;

        let config = match fs::read_to_string(&path) {
            Ok(text) => match serde_json::from_str::<Config>(strip_bom(&text)) {
                Ok(mut config) => {
                    let fixed = config.sanitize();
                    if !fixed.is_empty() {
                        sanitized = true;
                        warning = Some(format!("配置参数已修正：{}", fixed.join(", ")));
                    }
                    config
                }
                Err(err) => {
                    let backup = backup_corrupt(&path);
                    warning = Some(match backup {
                        Ok(Some(b)) => format!(
                            "配置文件解析失败（{err}），已备份为 {} 并使用默认配置",
                            b.display()
                        ),
                        Ok(None) => format!("配置文件解析失败（{err}），已使用默认配置"),
                        Err(io) => {
                            format!("配置文件解析失败（{err}），备份失败（{io}），已使用默认配置")
                        }
                    });
                    Config::default()
                }
            },
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Config::default(),
            Err(err) => {
                warning = Some(format!("读取配置失败（{err}），使用默认配置"));
                Config::default()
            }
        };

        let store = Self {
            path,
            config: RwLock::new(config),
            load_warning: warning,
        };
        if sanitized {
            // Persist clamped values so the same correction is not reported again next launch.
            let _ = store.save();
        }
        store
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn load_warning(&self) -> Option<&str> {
        self.load_warning.as_deref()
    }

    pub fn take_load_warning(&mut self) -> Option<String> {
        self.load_warning.take()
    }

    pub fn snapshot(&self) -> Config {
        self.config.read().clone()
    }

    pub fn update<F>(&self, f: F) -> Result<Config, String>
    where
        F: FnOnce(&mut Config),
    {
        let mut guard = self.config.write();
        f(&mut guard);
        let fixed = guard.sanitize();
        let config = guard.clone();
        self.save_to(&self.path, &config)?;
        drop(guard);
        let _ = fixed;
        Ok(config)
    }

    pub fn save(&self) -> Result<(), String> {
        let config = self.snapshot();
        self.save_to(&self.path, &config)
    }

    /// Update the in-memory config without writing to disk. Used while
    /// dragging sliders; call `save()` on release.
    pub fn update_in_memory<F>(&self, f: F) -> Config
    where
        F: FnOnce(&mut Config),
    {
        let mut guard = self.config.write();
        f(&mut guard);
        let _ = guard.sanitize();
        guard.clone()
    }

    fn save_to(&self, path: &Path, config: &Config) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("创建配置目录失败：{e}"))?;
        }

        let mut bytes =
            serde_json::to_vec_pretty(config).map_err(|e| format!("序列化配置失败：{e}"))?;
        bytes.push(b'\n');

        let tmp = path.with_extension("json.tmp");
        {
            let mut file =
                fs::File::create(&tmp).map_err(|e| format!("创建临时配置文件失败：{e}"))?;
            file.write_all(&bytes)
                .map_err(|e| format!("写入临时配置文件失败：{e}"))?;
            file.sync_all()
                .map_err(|e| format!("刷新临时配置文件失败：{e}"))?;
        }

        fs::rename(&tmp, path).map_err(|e| {
            let _ = fs::remove_file(&tmp);
            format!("替换配置文件失败：{e}")
        })
    }
}

fn backup_corrupt(path: &Path) -> std::io::Result<Option<PathBuf>> {
    if !path.exists() {
        return Ok(None);
    }
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let mut backup = path.to_path_buf();
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("config.json");
    // config.json -> config.bad-<ts>.json
    let stem = file_name.strip_suffix(".json").unwrap_or(file_name);
    backup.set_file_name(format!("{stem}.bad-{ts}.json"));
    if backup.exists() {
        let mut n = 1;
        loop {
            let candidate = backup.with_file_name(format!("{stem}.bad-{ts}-{n}.json"));
            if !candidate.exists() {
                fs::rename(path, &candidate)?;
                return Ok(Some(candidate));
            }
            n += 1;
        }
    }
    fs::rename(path, &backup)?;
    Ok(Some(backup))
}
