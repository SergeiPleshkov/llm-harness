//! The same as mac.rs for a client on Windows.

use crate::win;
use serde_json::{Value, json};
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;

/// `ask` for the Terminal is a script for sh.
pub const ASK: bool = false;

fn variable(name: &str) -> String {
    std::env::var(name).unwrap_or_default()
}

pub fn folder() -> PathBuf {
    PathBuf::from(variable("LOCALAPPDATA")).join("LLM Manager")
}

pub fn harness() -> PathBuf {
    folder().join("harness")
}

fn key_file() -> PathBuf {
    crate::client::home().join("api-key.txt")
}

pub fn key_source() -> Value {
    json!({ "keyFile": key_file() })
}

pub fn store_key(key: &str) -> Result<(), String> {
    win::write_private(&key_file(), key)
}

pub fn computer_name() -> String {
    Some(variable("COMPUTERNAME")).filter(|name| !name.is_empty()).unwrap_or_else(|| "PC".into())
}

pub fn open(url: &str) {
    let _ = Command::new("explorer").arg(url).spawn();
}

/// Node may have been installed after this program was started, so its folders are named here.
pub fn shell(command: &str) -> Command {
    let mut cmd = Command::new("cmd");
    cmd.raw_arg(format!("/d /s /c \"{command}\""));
    cmd.env("PATH", format!(r"{};{}\nodejs;{}\npm", variable("PATH"), variable("ProgramFiles"), variable("APPDATA")));
    cmd
}

/// The tray shows the state; there are no messages about finished tasks yet.
pub fn notify(_title: &str, _body: &str) {}
