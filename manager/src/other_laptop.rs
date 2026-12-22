//! Stand-ins for mac.rs on Linux, enough to run the tests and look at the window.

use std::path::PathBuf;

pub const SHELL: &str = "/bin/bash";
pub const KEY_COMMAND: &str = "cat \"$LLM_HARNESS_HOME/key\"";

pub fn store_key(key: &str) -> Result<(), String> {
    std::fs::write(crate::client::home().join("key"), key).map_err(|e| e.to_string())
}
pub fn computer_name() -> String {
    "Laptop".into()
}
pub fn harness() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..")
}
pub fn open(_url: &str) {}
pub fn at_login() -> bool {
    false
}
pub fn set_at_login(_on: bool) {}
pub fn refresh_at_login() {}
pub fn place_icon() {}
pub fn in_front(_window: isize) -> bool {
    true
}
pub fn log_icon() {}
pub fn close_by_keys() {}
pub fn on_reopen(_action: impl Fn() + 'static) {}
pub fn allow_notifications() {}
pub fn notify(title: &str, body: &str) {
    println!("notification: {title}: {body}");
}
