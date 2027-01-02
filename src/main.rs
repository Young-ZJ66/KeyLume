#![windows_subsystem = "windows"]

use std::time::Duration;

use keylume::app::{notify_existing_instance, App};
use keylume::config::run_as_admin_requested;
use keylume::platform::{
    acquire_single_instance, is_process_elevated, launch_elevated_self, log_error, log_warn,
};

fn main() {
    if let Some(code) = keylume::update::maybe_run_portable_apply() {
        std::process::exit(code);
    }
    let args: Vec<String> = std::env::args().collect();
    let elevated_restart = args.iter().any(|arg| arg == "--elevated-restart");
    let after_update = args.iter().any(|arg| arg == "--after-update");
    let open_settings_flag = after_update && args.iter().any(|arg| arg == "--open-settings");
    if !elevated_restart && !is_process_elevated() && run_as_admin_requested() {
        match launch_elevated_self() {
            Ok(()) => return,
            Err(err) => log_error(&format!("自动提权启动失败: {err}")),
        }
    }

    let instance = if elevated_restart || after_update {
        // Give the old instance time to release the mutex after spawning us.
        let mut acquired = None;
        for _ in 0..300 {
            if let Some(instance) = acquire_single_instance() {
                acquired = Some(instance);
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        match acquired {
            Some(instance) => instance,
            None => {
                log_warn("等待旧实例退出超时，尝试唤醒现有实例");
                notify_existing_instance();
                return;
            }
        }
    } else {
        let Some(instance) = acquire_single_instance() else {
            notify_existing_instance();
            return;
        };
        instance
    };

    match App::new(instance) {
        Ok(mut app) => {
            if elevated_restart || open_settings_flag {
                app.open_settings();
            }
            let code = App::run(app);
            std::process::exit(code);
        }
        Err(err) => {
            log_error(&format!("KeyLume 启动失败: {err}"));
        }
    }
}
