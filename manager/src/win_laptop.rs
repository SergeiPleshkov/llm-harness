//! The same as mac.rs for a client on Windows.

use crate::win;
use serde_json::{Value, json};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use windows::Data::Xml::Dom::XmlDocument;
use windows::UI::Notifications::{ToastNotification, ToastNotificationManager};
use windows::core::HSTRING;

/// The same as in client/install-windows.ps1.
const APP_ID: &str = "SergeiPleshkov.LLMManager";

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

/// With the program that the user has for such files.
pub fn open_file(file: PathBuf) {
    let _ = Command::new("explorer").arg(file).spawn();
}

pub fn show_file(file: &Path) {
    let _ = Command::new("explorer").raw_arg(format!("/select,\"{}\"", file.display())).spawn();
}

/// Node may have been installed after this program was started, so its folders are named here.
pub fn shell(command: &str) -> Command {
    let mut cmd = Command::new("cmd");
    cmd.raw_arg(format!("/d /s /c \"{command}\""));
    cmd.env("PATH", format!(r"{};{}\nodejs;{}\npm", variable("PATH"), variable("ProgramFiles"), variable("APPDATA")));
    cmd
}

/// client/install-windows.ps1 has put `ask` into the PATH, and it reads the config of the harness. This only starts it.
pub fn install_ask(_url: &str, _model: &str) -> Command {
    shell(&format!("\"{}\" --help", folder().join("bin").join("ask.cmd").display()))
}

/// Windows itself holds notifications back during a game in full screen.
pub fn notify(title: &str, body: &str) {
    let show = || {
        let text = format!("<toast><visual><binding template=\"ToastGeneric\"><text>{}</text><text>{}</text></binding></visual></toast>", xml(title), xml(body));
        let document = XmlDocument::new()?;
        document.LoadXml(&HSTRING::from(text))?;
        let toast = ToastNotification::CreateToastNotification(&document)?;
        ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(APP_ID))?.Show(&toast)
    };
    let shown: windows::core::Result<()> = show();
    if let Err(e) = shown {
        crate::client::log(&format!("notification: {e}"));
    }
}

/// Titles of tasks are free text. XML allows no control characters at all.
fn xml(text: &str) -> String {
    let text: String = text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}
