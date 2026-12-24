//! What LLM Manager needs from macOS on a laptop.

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool, NSObject};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, class, define_class, msg_send, sel};
use objc2_app_kit::{
    NSAppearance, NSAppearanceCustomization, NSAppearanceNameDarkAqua, NSApplication, NSColor, NSEvent, NSEventMask,
    NSEventModifierFlags, NSScreen, NSView, NSWindow, NSWindowButton, NSWindowCollectionBehavior, NSWindowOcclusionState, NSWindowStyleMask, NSWorkspace,
};
use objc2_foundation::{NSBundle, NSError, NSPoint, NSRect, NSSize, NSString, NSURL, NSUserDefaults, ns_string};
use objc2_user_notifications::{UNAuthorizationOptions, UNMutableNotificationContent, UNNotificationRequest, UNUserNotificationCenter};
use serde_json::{Value, json};
use slint::winit_030::winit::dpi::LogicalPosition;
use slint::winit_030::winit::platform::macos::WindowAttributesExtMacOS;
use slint::winit_030::winit::window::Theme;
use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, Ordering};

/// Reads the key from the Keychain; the hooks and skills run the same command.
const KEY_COMMAND: &str = "security find-generic-password -a \"$USER\" -s llm-harness -w";

pub fn key_source() -> Value {
    json!({ "keyCommand": KEY_COMMAND })
}

/// A login shell: a program started from the Finder has a short PATH, without node.
pub fn shell(command: &str) -> Command {
    let mut shell = Command::new("/bin/zsh");
    shell.args(["-lc", command]);
    shell
}

/// Installs `ask` for the Terminal; to be run in the folder of the scripts.
pub fn install_ask(url: &str, model: &str) -> Command {
    shell(&format!("LLM_MODEL=\"{model}\" sh client/install-mac.sh \"{url}\""))
}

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

/// With the program that the user has for such files; without one, as for 3D models, in its folder.
pub fn open_file(file: PathBuf) {
    std::thread::spawn(move || {
        if !Command::new("/usr/bin/open").arg(&file).status().is_ok_and(|s| s.success()) {
            show_file(&file);
        }
    });
}

pub fn show_file(file: &Path) {
    let _ = Command::new("/usr/bin/open").arg("-R").arg(file).status();
}

// --- start at login -------------------------------------------------------------------------------------------------

fn agent() -> PathBuf {
    PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join("Library/LaunchAgents/io.github.sergeipleshkov.llm-manager.plist")
}

pub fn at_login() -> bool {
    agent().exists()
}

/// The application may have moved, or an older version wrote the file.
pub fn refresh_at_login() {
    if at_login() {
        set_at_login(true);
    }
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
  <key>ProgramArguments</key><array><string>/usr/bin/open</string><string>-g</string><string>-a</string><string>{app}</string><string>--args</string><string>--tray</string></array>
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
        let mut osascript = Command::new("/usr/bin/osascript");
        osascript.args(script).args([title, body]);
        // It may wait for an answer to a question of macOS; the state of the desktop must not wait with it.
        std::thread::spawn(move || osascript.status());
        return;
    }
    let content = UNMutableNotificationContent::new();
    content.setTitle(&NSString::from_str(title));
    content.setBody(&NSString::from_str(body));
    let id = NSString::from_str(&format!("{:?}", std::time::SystemTime::now()));
    let request = UNNotificationRequest::requestWithIdentifier_content_trigger(&id, &content, None);
    UNUserNotificationCenter::currentNotificationCenter().addNotificationRequest_withCompletionHandler(&request, None);
}

// --- the icon -------------------------------------------------------------------------------------------------------

/// macOS puts a new icon to the left of all others, and there a notch or a full bar hides it. Once, before the icon is
/// made, it gets a place next to the system's icons; where the user drags it later is kept.
pub fn place_icon() {
    let defaults = NSUserDefaults::standardUserDefaults();
    let done = ns_string!("iconPlaced");
    if !defaults.boolForKey(done) {
        defaults.setDouble_forKey(1.0, ns_string!("NSStatusItem Preferred Position Item-0"));
        defaults.setBool_forKey(true, done);
    }
}

/// For questions about a missing icon.
pub fn log_icon() {
    let Some(mtm) = MainThreadMarker::new() else { return };
    let screens: Vec<_> = NSScreen::screens(mtm).iter().map(|s| (s.frame().origin.x, s.frame().size.width)).collect();
    for window in NSApplication::sharedApplication(mtm).windows().iter() {
        if window.class().name().to_string_lossy().contains("StatusBar") {
            let frame = window.frame();
            let shown = window.occlusionState().contains(NSWindowOcclusionState::Visible);
            crate::client::log(&format!("icon: x {}, y {}, width {}, shown {shown}, screens {screens:?}", frame.origin.x, frame.origin.y, frame.size.width));
        }
    }
}

// --- the window -----------------------------------------------------------------------------------------------------

define_class!(
    // SAFETY: NSObject has no requirements for subclasses, and this one has no Drop.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Box<dyn Fn()>]
    struct Reopen;

    impl Reopen {
        #[unsafe(method(reopen:reply:))]
        fn reopen(&self, _event: &AnyObject, _reply: &AnyObject) {
            (self.ivars())();
        }
    }
);

/// Calls `action` when the user opens the application that already runs: from the Finder, Spotlight or Launchpad.
/// To be called in the event loop, because AppKit sets its own handler when that starts.
pub fn on_reopen(action: impl Fn() + 'static) {
    let Some(mtm) = MainThreadMarker::new() else { return };
    let handler = Reopen::alloc(mtm).set_ivars(Box::new(action));
    // SAFETY: the signatures are those of NSObject and NSAppleEventManager; the manager does not retain the handler, so it
    // is kept for as long as the program runs.
    unsafe {
        let handler: Retained<Reopen> = msg_send![super(handler), init];
        let manager: Retained<AnyObject> = msg_send![class!(NSAppleEventManager), sharedAppleEventManager];
        let (class, id) = (u32::from_be_bytes(*b"aevt"), u32::from_be_bytes(*b"rapp"));
        let _: () = msg_send![&*manager, setEventHandler: &*handler, andSelector: sel!(reopen:reply:), forEventClass: class, andEventID: id];
        std::mem::forget(handler);
    }
}

fn window_of(view: isize) -> Option<Retained<NSWindow>> {
    MainThreadMarker::new()?;
    // SAFETY: the view of an open window of winit, on the main thread.
    let view = unsafe { Retained::retain(view as *mut NSView) }?;
    view.window()
}

/// The names under which AppKit keeps the places of the windows.
pub const MAIN: &str = "LLM Manager";
pub const CHAT: &str = "LLM Manager Chat";

thread_local!(static NEXT: Cell<&'static str> = const { Cell::new(MAIN) });

/// Which window is made next: `prepare_windows` cannot tell them apart.
pub fn next_window(name: &'static str) {
    NEXT.set(name);
}

/// `dress` reaches a window only after it has been shown, so what would be seen to change is set before.
pub fn prepare_windows(selector: slint::BackendSelector) -> slint::BackendSelector {
    selector.with_winit_window_attributes_hook(|attributes| {
        let attributes = attributes.with_titlebar_transparent(true).with_theme(Some(Theme::Dark));
        match last_place(NEXT.get()) {
            Some((x, y, _)) => attributes.with_position(LogicalPosition::new(x, y)),
            None => attributes, // in the centre
        }
    })
}

/// The size of what the window contained when it was last open.
pub fn last_size(name: &str) -> Option<slint::LogicalSize> {
    last_place(name).map(|(_, _, size)| size)
}

/// The upper left corner of what the window contained when it was last open, from the upper left corner of the first
/// screen, and its size. None if its screen is not connected.
fn last_place(name: &str) -> Option<(f64, f64, slint::LogicalSize)> {
    let saved = NSUserDefaults::standardUserDefaults().stringForKey(&NSString::from_str(&format!("NSWindow Frame {name}")))?.to_string();
    // The frame of the window and that of its screen, from the lower left corner.
    let numbers: Vec<f64> = saved.split_whitespace().map_while(|n| n.parse().ok()).collect();
    let [x, y, width, height, ..] = numbers[..] else { return None };
    let mtm = MainThreadMarker::new()?;
    let screens = NSScreen::screens(mtm);
    let on = |s: &NSScreen| {
        let f = s.frame();
        (f.origin.x..f.origin.x + f.size.width).contains(&(x + width / 2.0)) && (f.origin.y..f.origin.y + f.size.height).contains(&(y + height - 1.0))
    };
    screens.iter().find(|s| on(s))?;
    let content = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(width, height));
    let title_bar = NSWindow::frameRectForContentRect_styleMask(content, NSWindowStyleMask::Titled, mtm).size.height - height;
    let size = slint::LogicalSize::new(width as f32, (height - title_bar) as f32);
    Some((x, screens.firstObject()?.frame().size.height - (y + height) + title_bar, size))
}

/// A dark title bar of the window's own colour. Both the red and the yellow button put the window away into the menu bar.
pub fn dress(view: isize, background: (u8, u8, u8), _text: (u8, u8, u8)) {
    dress_as(view, background, MAIN);
}

pub fn dress_chat(view: isize, background: (u8, u8, u8), _text: (u8, u8, u8)) {
    dress_as(view, background, CHAT);
}

fn dress_as(view: isize, (r, g, b): (u8, u8, u8), name: &str) {
    let Some(window) = window_of(view) else { return };
    let part = |v: u8| v as f64 / 255.0;
    window.setTitlebarAppearsTransparent(true);
    window.setBackgroundColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(part(r), part(g), part(b), 1.0)));
    // SAFETY: a constant of AppKit.
    window.setAppearance(NSAppearance::appearanceNamed(unsafe { NSAppearanceNameDarkAqua }).as_deref());
    // It opens on the desktop the user is on, not on the one where it was last.
    window.setCollectionBehavior(NSWindowCollectionBehavior::MoveToActiveSpace);
    if let Some(button) = window.standardWindowButton(NSWindowButton::MiniaturizeButton) {
        // SAFETY: performClose: is a method of the window, and the window owns the button.
        unsafe {
            button.setTarget(Some(&window));
            button.setAction(Some(sel!(performClose:)));
        }
    }
    // The place where the user left it, on whatever screen.
    let fixed_height = name == MAIN;
    let name = &NSString::from_str(name);
    let shown = window.frame();
    let height = shown.size.height;
    if window.setFrameUsingName_force(name, true) {
        let mut frame = window.frame();
        // The main window was higher or lower then: only its upper edge stays.
        if fixed_height {
            frame.origin.y += frame.size.height - height;
            frame.size.height = height;
            window.setFrame_display(frame, true);
        }
        let moved = (frame.origin.x - shown.origin.x, frame.origin.y - shown.origin.y);
        if moved.0.abs() > 1.0 || moved.1.abs() > 1.0 {
            crate::client::log(&format!("the window jumped by {moved:?}"));
        }
    } else {
        window.center();
    }
    window.setFrameAutosaveName(name);
}

/// Esc, Command-W and Command-M close the window, Command-V pastes into the chat. By the place of the key, so that they work
/// with a Russian layout too, and by the event itself: programs that keep a history of the clipboard send Command-V without
/// pressing Command, and Slint types a "v" then.
pub fn listen_to_keys() {
    const W: u16 = 13;
    const M: u16 = 46;
    const V: u16 = 9;
    const ESC: u16 = 53;
    let handler = RcBlock::new(|event: NonNull<NSEvent>| {
        // SAFETY: AppKit gives a valid event for the time of the call.
        let pressed = unsafe { event.as_ref() };
        let command = pressed.modifierFlags().contains(NSEventModifierFlags::Command);
        let closes = matches!((pressed.keyCode(), command), (W | M, true) | (ESC, false));
        let window = MainThreadMarker::new().and_then(|mtm| NSApplication::sharedApplication(mtm).keyWindow());
        let Some(window) = window else { return event.as_ptr() };
        if closes {
            window.performClose(None);
        } else if (pressed.keyCode(), command) == (V, true) && window.title().to_string() == "Чат" {
            crate::with_ui(|ui| ui.chat_window.iter().for_each(|w| w.invoke_paste()));
        } else {
            return event.as_ptr();
        }
        std::ptr::null_mut()
    });
    // SAFETY: the block returns the event it got, or null. AppKit keeps the monitor until the application ends.
    let _ = unsafe { NSEvent::addLocalMonitorForEventsMatchingMask_handler(NSEventMask::KeyDown, &handler) };
}

/// Does the user work with this window now?
pub fn in_front(view: isize) -> bool {
    window_of(view).is_some_and(|w| w.isKeyWindow())
}

pub fn bring_to_front(view: isize) {
    let (Some(window), Some(mtm)) = (window_of(view), MainThreadMarker::new()) else { return };
    #[allow(deprecated)] // activate() does not take the focus from another application
    NSApplication::sharedApplication(mtm).activateIgnoringOtherApps(true);
    window.makeKeyAndOrderFront(None);
}
