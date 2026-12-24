//! Stand-ins for mac.rs on Linux, enough to run the tests and look at the window.

use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::Command;

pub fn key_source() -> Value {
    json!({ "keyCommand": "cat \"$LLM_HARNESS_HOME/key\"" })
}
pub fn shell(command: &str) -> Command {
    let mut shell = Command::new("/bin/bash");
    shell.args(["-lc", command]);
    shell
}
pub fn install_ask(url: &str, model: &str) -> Command {
    shell(&format!("LLM_MODEL=\"{model}\" sh client/install-mac.sh \"{url}\""))
}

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
pub fn open_file(_file: PathBuf) {}
pub fn show_file(_file: &Path) {}
pub fn at_login() -> bool {
    false
}
pub fn set_at_login(_on: bool) {}
pub fn refresh_at_login() {}
pub const MAIN: &str = "";
pub const CHAT: &str = "";
pub fn next_window(_name: &'static str) {}
pub fn last_size(_name: &str) -> Option<slint::LogicalSize> {
    None
}
pub fn place_icon() {}
pub fn prepare_windows(selector: slint::BackendSelector) -> slint::BackendSelector {
    selector
}
pub fn in_front(_window: isize) -> bool {
    true
}
pub fn log_icon() {}
pub fn listen_to_keys() {}
pub fn on_reopen(_action: impl Fn() + 'static) {}
pub fn allow_notifications() {}
pub fn notify(title: &str, body: &str) {
    println!("notification: {title}: {body}");
}
