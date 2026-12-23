//! Stand-ins for win.rs on other systems, enough to run the tests and look at the window. No games are found there.

use crate::core::Process;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::time::Duration;

#[derive(Default)]
pub struct ProcessWatch;
impl ProcessWatch {
    pub fn scan(&mut self) -> Result<Vec<Process>, String> {
        Ok(Vec::new())
    }
}

pub struct OwnedProcess(Child);
impl OwnedProcess {
    pub fn start(exe: &Path, args: &[&str], dir: &Path, log: &Path, env: (&str, &str)) -> std::io::Result<Self> {
        let log = File::create(log)?;
        Command::new(exe).args(args).current_dir(dir).env(env.0, env.1).stdout(log.try_clone()?).stderr(log).spawn().map(Self)
    }
    pub fn running(&mut self) -> bool {
        matches!(self.0.try_wait(), Ok(None))
    }
}
impl Drop for OwnedProcess {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

pub struct VideoMemory;
impl VideoMemory {
    pub fn open() -> Option<Self> {
        None
    }
    pub fn read(&self) -> Option<(f64, f64)> {
        None
    }
}

pub fn path_of(_id: u32) -> Option<String> {
    None
}
pub fn windowed_programs() -> Vec<String> {
    Vec::new()
}
pub fn fullscreen_process() -> Option<u32> {
    None
}
pub fn measure_3d(_id: u32, _time: Duration) -> Result<f64, String> {
    Ok(0.0)
}
pub fn kill(_id: u32) {}
pub fn single_instance(_show: impl Fn() + Send + 'static) -> Result<bool, String> {
    Ok(true)
}
pub fn steam_folder() -> Option<PathBuf> {
    None
}
pub fn local_time() -> String {
    String::new()
}
pub fn show_error(text: &str) {
    eprintln!("{text}");
}
pub fn menu_open() -> bool {
    false
}
#[cfg_attr(target_os = "macos", allow(dead_code))]
pub fn dress(_window: isize, _background: (u8, u8, u8), _text: (u8, u8, u8)) {}
#[cfg_attr(target_os = "macos", allow(dead_code))]
pub fn bring_to_front(_window: isize) {}
#[cfg_attr(target_os = "macos", allow(dead_code))]
pub fn dress_chat(_window: isize, _background: (u8, u8, u8), _text: (u8, u8, u8)) {}

// --- a new server or client -----------------------------------------------------------------------------------------

pub fn random(bytes: &mut [u8]) {
    std::fs::File::open("/dev/urandom").and_then(|mut f| std::io::Read::read_exact(&mut f, bytes)).expect("no random numbers");
}
pub fn quiet(command: &mut Command) -> &mut Command {
    command
}
pub fn free_space(_folder: &Path) -> Option<u64> {
    None
}
pub fn write_private(file: &Path, text: &str) -> Result<(), String> {
    std::fs::write(file, text).map_err(|e| e.to_string())
}
pub fn unpack(archive: &Path, folder: &Path) -> Result<(), String> {
    let status = Command::new("unzip").args(["-qo"]).arg(archive).arg("-d").arg(folder).status().map_err(|e| e.to_string())?;
    if status.success() { Ok(()) } else { Err(status.to_string()) }
}
pub fn install_server(_root: &Path, _harness: &Path) -> Result<(), String> {
    Ok(())
}
pub fn install_client(_folder: &Path) -> Result<(), String> {
    Ok(())
}
pub fn serve(_root: &Path) -> Result<(), String> {
    Err("Нужен Tailscale.".into())
}
