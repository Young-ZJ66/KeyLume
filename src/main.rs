#![windows_subsystem = "windows"]

use keylume::app::{notify_existing_instance, App};
use keylume::platform::{acquire_single_instance, log_line};

fn main() {
    let Some(instance) = acquire_single_instance() else {
        notify_existing_instance();
        return;
    };
    match App::new(instance) {
        Ok(app) => {
            let code = App::run(app);
            std::process::exit(code);
        }
        Err(err) => {
            log_line(&format!("KeyLume 启动失败: {err}"));
        }
    }
}
