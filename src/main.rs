#![windows_subsystem = "windows"]

use std::time::Duration;

use keylume::app::{notify_existing_instance, App};
use keylume::config::run_as_admin_requested;
use keylume::platform::{
    acquire_single_instance, is_process_elevated, launch_elevated_self, log_line,
};

fn main() {
    let elevated_restart = std::env::args().any(|arg| arg == "--elevated-restart");
    if !elevated_restart && !is_process_elevated() && run_as_admin_requested() {
        match launch_elevated_self() {
            Ok(()) => return,
            Err(err) => log_line(&format!("自动提权启动失败: {err}")),
        }
    }

    let instance = if elevated_restart {
        // Give the old instance time to release the mutex after spawning us.
        let mut acquired = None;
        for _ in 0..80 {
            if let Some(instance) = acquire_single_instance() {
                acquired = Some(instance);
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        match acquired {
            Some(instance) => instance,
            None => {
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
            if elevated_restart {
                app.open_settings();
            }
            let code = App::run(app);
            std::process::exit(code);
        }
        Err(err) => {
            log_line(&format!("KeyLume 启动失败: {err}"));
        }
    }
}
