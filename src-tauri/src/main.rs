#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

fn main() {
    plugin_log_collector::early_init("repos_control.log");
    plugin_log_collector::early_log("INFO", "=== запуск Repos Control ===");
    repos_control_lib::run();
}