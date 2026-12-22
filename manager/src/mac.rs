//! What LLM Manager needs from macOS on a laptop.

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::Bool;
use objc2::MainThreadMarker;
use objc2_app_kit::{NSColor, NSEvent, NSScreen, NSView, NSWorkspace};
use objc2_foundation::{NSBundle, NSError, NSString, NSURL};
use objc2_user_notifications::{UNAuthorizationOptions, UNMutableNotificationContent, UNNotificationRequest, UNUserNotificationCenter};
use slint::winit_030::winit::dpi::LogicalPosition;
use slint::winit_030::winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use slint::winit_030::winit::window::Window;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};

pub const SHELL: &str = "/bin/zsh";
/// Reads the key from the Keychain; the hooks and skills run the same command.
pub const KEY_COMMAND: &str = "security find-generic-password -a \"$USER\" -s llm-harness -w";

pub fn store_key(key: &str) -> Result<(), String> {
    let user = std::env::var("USER").unwrap_or_default();
    if user.is_empty() || !user.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b)) {
        return Err("Не удалось узнать имя пользователя.".into());
    }
    // Through stdin: arguments are visible to every program.
    let command = format!("add-generic-password -U -a \"{user}\" -s llm-harness -w \"{key}\"\n");
    let _ = crate::client::run_with_input("/usr/bin/security", &["-i"], &command);
    let stored = Command::new("/bin/sh").args(["-c", KEY_COMMAND]).output().map_err(|e| e.to_string())?;
    if String::from_utf8_lossy(&stored.stdout).trim() == key { Ok(()) } else { Err("Ключ не сохранился в Связке ключей.".into()) }
}

pub fn computer_name() -> String {
    let name = Command::new("/usr/sbin/scutil").args(["--get", "ComputerName"]).output();
    let name = name.map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned()).unwrap_or_default();
    if name.is_empty() { "Mac".into() } else { name }
}

/// The scripts for Claude Code inside the application.
pub fn harness() -> PathBuf {
    let exe = std::env::current_exe().unwrap_or_default();
    exe.parent().and_then(|p| p.parent()).unwrap_or(&exe).join("Resources/harness")
}

pub fn open(url: &str) {
    if let Some(url) = NSURL::URLWithString(&NSString::from_str(url)) {
        NSWorkspace::sharedWorkspace().openURL(&url);
    }
}

// --- start at login -------------------------------------------------------------------------------------------------

fn agent() -> PathBuf {
    PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join("Library/LaunchAgents/io.github.sergeipleshkov.llm-manager.plist")
}

pub fn at_login() -> bool {
    agent().exists()
}

pub fn set_at_login(on: bool) {
    let file = agent();
    if !on {
        let _ = std::fs::remove_file(file);
        return;
    }
    // ...app/Contents/MacOS/llm-manager; a program that is not in an application is not started at login
    let exe = std::env::current_exe().unwrap_or_default();
    let Some(app) = exe.ancestors().nth(3).filter(|p| p.extension().is_some_and(|e| e == "app")) else { return };
    let app = app.display().to_string().replace('&', "&amp;").replace('<', "&lt;");
    let text = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>Label</key><string>io.github.sergeipleshkov.llm-manager</string>
  <key>ProgramArguments</key><array><string>/usr/bin/open</string><string>-a</string><string>{app}</string><string>--args</string><string>--tray</string></array>
  <key>RunAtLoad</key><true/>
</dict></plist>
"#
    );
    let _ = std::fs::create_dir_all(file.parent().unwrap());
    let _ = std::fs::write(file, text);
}

// --- notifications --------------------------------------------------------------------------------------------------

/// macOS has not registered this program (yet, or refused to), so notifications go through osascript.
static UNREGISTERED: AtomicBool = AtomicBool::new(true);

fn in_application() -> bool {
    NSBundle::mainBundle().bundleIdentifier().is_some()
}

/// The first time macOS asks the user.
pub fn allow_notifications() {
    if !in_application() {
        return;
    }
    let done = RcBlock::new(|granted: Bool, error: *mut NSError| {
        // SAFETY: null or an error that lives until this block returns.
        let reason = unsafe { error.as_ref() }.map(|e| format!(", {}", e.localizedDescription())).unwrap_or_default();
        crate::client::log(&format!("notifications: allowed {}{reason}", granted.as_bool()));
        // Without an error the user has answered, and a no is kept.
        UNREGISTERED.store(!error.is_null(), Ordering::Relaxed);
    });
    let options = UNAuthorizationOptions::Alert | UNAuthorizationOptions::Sound;
    UNUserNotificationCenter::currentNotificationCenter().requestAuthorizationWithOptions_completionHandler(options, &done);
}

pub fn notify(title: &str, body: &str) {
    if UNREGISTERED.load(Ordering::Relaxed) {
        let script = ["-e", "on run argv", "-e", "display notification (item 2 of argv) with title (item 1 of argv)", "-e", "end run"];
        let _ = Command::new("/usr/bin/osascript").args(script).args([title, body]).status();
        return;
    }
    let content = UNMutableNotificationContent::new();
    content.setTitle(&NSString::from_str(title));
    content.setBody(&NSString::from_str(body));
    let id = NSString::from_str(&format!("{:?}", std::time::SystemTime::now()));
    let request = UNNotificationRequest::requestWithIdentifier_content_trigger(&id, &content, None);
    UNUserNotificationCenter::currentNotificationCenter().addNotificationRequest_withCompletionHandler(&request, None);
}

// --- the window -----------------------------------------------------------------------------------------------------

/// Round corners, and a place under the icon: `clicked` says that the pointer is on it now.
pub fn dress(window: &Window, clicked: bool) {
    let Some(mtm) = MainThreadMarker::new() else { return };
    let Ok(handle) = window.window_handle() else { return };
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else { return };
    // SAFETY: winit's view lives as long as its window, which is borrowed here.
    let Some(view) = (unsafe { Retained::retain(handle.ns_view.as_ptr().cast::<NSView>()) }) else { return };
    if let Some(window) = view.window() {
        window.setOpaque(false);
        window.setBackgroundColor(Some(&NSColor::clearColor()));
        window.setHasShadow(true);
        view.setWantsLayer(true);
        if let Some(layer) = view.layer() {
            layer.setCornerRadius(12.0);
            layer.setMasksToBounds(true);
        }
        window.invalidateShadow();
    }

    let pointer = NSEvent::mouseLocation();
    let screens = NSScreen::screens(mtm);
    let Some(primary) = screens.firstObject() else { return };
    let on = |s: &NSScreen| {
        let f = s.frame();
        (f.origin.x..=f.origin.x + f.size.width).contains(&pointer.x) && (f.origin.y..=f.origin.y + f.size.height).contains(&pointer.y)
    };
    let screen = screens.iter().find(|s| clicked && on(s)).unwrap_or_else(|| primary.clone());
    let free = screen.visibleFrame(); // without the menu bar; y grows upwards from the bottom of the primary screen
    let width = window.outer_size().to_logical::<f64>(window.scale_factor()).width;
    let right = free.origin.x + free.size.width - width - 8.0;
    let left = if clicked { (pointer.x - width / 2.0).clamp(free.origin.x + 8.0, right) } else { right };
    let top = primary.frame().size.height - (free.origin.y + free.size.height) + 6.0;
    window.set_outer_position(LogicalPosition::new(left, top));
    window.focus_window();
}
