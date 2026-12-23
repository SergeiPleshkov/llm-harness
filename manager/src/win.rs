//! Windows calls: programs, full-screen check, 3D load, job object, video memory, single instance, look of the window.

use crate::core::Process;
use std::collections::HashMap;
use std::ffi::c_void;
use std::fs::File;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicIsize, Ordering};
use std::time::Duration;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Security::Cryptography::*;
use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
use windows::Win32::System::JobObjects::*;
use windows::Win32::System::LibraryLoader::*;
use windows::Win32::System::Performance::*;
use windows::Win32::System::ProcessStatus::EnumProcesses;
use windows::Win32::System::Registry::*;
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, PCWSTR, PWSTR, Result, s, w};

// --- programs -------------------------------------------------------------------------------------------------------

pub fn path_of(id: u32) -> Option<String> {
    let mut name = [0u16; 1024];
    let mut size = name.len() as u32;
    unsafe {
        // This right is granted also for processes guarded by an anti-cheat.
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, id).ok()?;
        let result = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(name.as_mut_ptr()), &mut size);
        let _ = CloseHandle(process);
        result.ok()?;
    }
    Some(String::from_utf16_lossy(&name[..size as usize]))
}

/// Lists running programs. Only new process ids are opened, so a scan costs next to nothing.
#[derive(Default)]
pub struct ProcessWatch(HashMap<u32, Option<String>>);

impl ProcessWatch {
    pub fn scan(&mut self) -> std::result::Result<Vec<Process>, String> {
        let mut ids = [0u32; 4096];
        let mut bytes = 0;
        unsafe { EnumProcesses(ids.as_mut_ptr(), size_of_val(&ids) as u32, &mut bytes) }.map_err(|e| format!("EnumProcesses: {e}"))?;
        let mut old = std::mem::take(&mut self.0);
        self.0 = ids[..bytes as usize / 4].iter().map(|&id| (id, old.remove(&id).unwrap_or_else(|| path_of(id)))).collect();
        Ok(self.0.iter().map(|(&id, path)| Process { id, path: path.clone() }).collect())
    }
}

/// Programs with a window, one path each, sorted by name.
pub fn windowed_programs() -> Vec<String> {
    unsafe extern "system" fn visit(window: HWND, list: LPARAM) -> BOOL {
        unsafe {
            let ids = &mut *(list.0 as *mut Vec<u32>);
            let own = GetWindow(window, GW_OWNER).is_ok_and(|w| !w.is_invalid());
            if IsWindowVisible(window).as_bool() && !own && GetWindowTextLengthW(window) > 0 {
                let mut id = 0;
                GetWindowThreadProcessId(window, Some(&mut id));
                ids.push(id);
            }
        }
        true.into()
    }
    let mut ids: Vec<u32> = Vec::new();
    let _ = unsafe { EnumWindows(Some(visit), LPARAM(&raw mut ids as isize)) };
    let mut paths: Vec<_> = ids.into_iter().filter(|&id| id != std::process::id()).filter_map(path_of).collect();
    paths.sort_by_cached_key(|p| (crate::core::program_name(p).to_lowercase(), p.to_lowercase()));
    paths.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
    paths
}

// --- games outside the known folders: a program that covers a whole monitor and keeps the 3D engine busy -------------------

pub fn fullscreen_process() -> Option<u32> {
    unsafe {
        let window = GetForegroundWindow();
        if window.is_invalid() || window == GetShellWindow() {
            return None;
        }
        let mut r = RECT::default();
        GetWindowRect(window, &mut r).ok()?;
        let m = monitor(window)?.rcMonitor;
        if r.left > m.left || r.top > m.top || r.right < m.right || r.bottom < m.bottom {
            return None;
        }
        let mut id = 0;
        GetWindowThreadProcessId(window, Some(&mut id));
        (id != 0 && id != std::process::id()).then_some(id)
    }
}

fn monitor(window: HWND) -> Option<MONITORINFO> {
    let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    unsafe { GetMonitorInfoW(MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST), &mut info) }.as_bool().then_some(info)
}

/// Average load of the 3D engine by one process over the given time, in percent. Blocks for that time.
pub fn measure_3d(id: u32, time: Duration) -> std::result::Result<f64, String> {
    let check = |code: u32, call: &str| if code == 0 { Ok(()) } else { Err(format!("{call}: {code:#x}")) };
    unsafe {
        let mut query = PDH_HQUERY::default();
        check(PdhOpenQueryW(None, 0, &mut query), "PdhOpenQuery")?;
        let result = (|| {
            let mut counter = PDH_HCOUNTER::default();
            let path = w!(r"\GPU Engine(*)\Utilization Percentage");
            check(PdhAddEnglishCounterW(query, path, 0, &mut counter), "PdhAddEnglishCounter")?;
            check(PdhCollectQueryData(query), "PdhCollectQueryData")?;
            std::thread::sleep(time);
            check(PdhCollectQueryData(query), "PdhCollectQueryData")?;
            let (mut bytes, mut count) = (0, 0);
            PdhGetFormattedCounterArrayW(counter, PDH_FMT_DOUBLE, &mut bytes, &mut count, None);
            // Names are stored behind the items, inside the same buffer.
            let mut items = vec![PDH_FMT_COUNTERVALUE_ITEM_W::default(); (bytes as usize).div_ceil(size_of::<PDH_FMT_COUNTERVALUE_ITEM_W>())];
            let code = PdhGetFormattedCounterArrayW(counter, PDH_FMT_DOUBLE, &mut bytes, &mut count, Some(items.as_mut_ptr()));
            check(code, "PdhGetFormattedCounterArray")?;
            let prefix = format!("pid_{id}_");
            let own = items[..count as usize].iter().filter(|i| {
                let name = i.szName.to_string().unwrap_or_default();
                i.FmtValue.CStatus <= 1 && name.starts_with(&prefix) && name.ends_with("engtype_3D")
            });
            Ok(own.map(|i| i.FmtValue.Anonymous.doubleValue).sum())
        })();
        PdhCloseQuery(query);
        result
    }
}

// --- llama-swap -----------------------------------------------------------------------------------------------------

/// Runs llama-swap inside a job object: when LLM Manager ends for any reason, Windows ends llama-swap and the models too.
pub struct OwnedProcess {
    job: HANDLE,
    child: Child,
}

// A job handle may be used from any thread.
unsafe impl Send for OwnedProcess {}

impl OwnedProcess {
    pub fn start(exe: &Path, args: &[&str], dir: &Path, log: &Path, env: (&str, &str)) -> std::io::Result<Self> {
        let log = File::create(log)?;
        let mut command = Command::new(exe);
        command.args(args).current_dir(dir).env(env.0, env.1).stdin(Stdio::null()).stdout(log.try_clone()?).stderr(log);
        command.creation_flags(CREATE_NO_WINDOW.0);
        unsafe {
            let job = CreateJobObjectW(None, None)?;
            let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let size = size_of_val(&info) as u32;
            let started = SetInformationJobObject(job, JobObjectExtendedLimitInformation, (&raw const info).cast(), size)
                .map_err(std::io::Error::from)
                .and_then(|()| command.spawn());
            let mut child = match started {
                Ok(child) => child,
                Err(e) => {
                    let _ = CloseHandle(job);
                    return Err(e);
                }
            };
            if let Err(e) = AssignProcessToJobObject(job, HANDLE(child.as_raw_handle())) {
                let _ = child.kill();
                let _ = CloseHandle(job);
                return Err(e.into());
            }
            Ok(Self { job, child })
        }
    }

    pub fn running(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }
}

impl Drop for OwnedProcess {
    fn drop(&mut self) {
        unsafe {
            let _ = TerminateJobObject(self.job, 1);
            WaitForSingleObject(HANDLE(self.child.as_raw_handle()), 3000);
            let _ = CloseHandle(self.job);
        }
    }
}

/// Ends a llama-server that llmctl.ps1 has started.
pub fn kill(id: u32) {
    unsafe {
        if let Ok(process) = OpenProcess(PROCESS_TERMINATE | PROCESS_SYNCHRONIZE, false, id) {
            let _ = TerminateProcess(process, 1);
            WaitForSingleObject(process, 5000);
            let _ = CloseHandle(process);
        }
    }
}

// --- video memory ---------------------------------------------------------------------------------------------------

#[repr(C)]
#[derive(Default)]
struct NvmlMemory {
    total: u64,
    free: u64,
    used: u64,
}

/// NVML: a direct call instead of starting nvidia-smi. Open only while the window needs it.
pub struct VideoMemory {
    library: HMODULE,
    device: *mut c_void,
    read: unsafe extern "C" fn(*mut c_void, *mut NvmlMemory) -> i32,
    shutdown: unsafe extern "C" fn() -> i32,
}

impl VideoMemory {
    pub fn open() -> Option<Self> {
        unsafe {
            let library = LoadLibraryExW(w!("nvml.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?;
            let opened = (|| {
                type Get = unsafe extern "C" fn(u32, *mut *mut c_void) -> i32;
                let init: unsafe extern "C" fn() -> i32 = std::mem::transmute(GetProcAddress(library, s!("nvmlInit_v2"))?);
                let shutdown = std::mem::transmute(GetProcAddress(library, s!("nvmlShutdown"))?);
                let get: Get = std::mem::transmute(GetProcAddress(library, s!("nvmlDeviceGetHandleByIndex_v2"))?);
                let read = std::mem::transmute(GetProcAddress(library, s!("nvmlDeviceGetMemoryInfo"))?);
                if init() != 0 {
                    return None;
                }
                let mut memory = Self { library, device: std::ptr::null_mut(), read, shutdown };
                let code = get(0, &mut memory.device);
                Some((memory, code))
            })();
            match opened {
                Some((memory, 0)) => Some(memory),
                Some(_) => None, // dropping it closes the library
                None => {
                    let _ = FreeLibrary(library);
                    None
                }
            }
        }
    }

    /// Used and total, in GiB.
    pub fn read(&self) -> Option<(f64, f64)> {
        let mut m = NvmlMemory::default();
        let gib = |bytes: u64| bytes as f64 / (1u64 << 30) as f64;
        (unsafe { (self.read)(self.device, &mut m) } == 0).then(|| (gib(m.used), gib(m.total)))
    }
}

impl Drop for VideoMemory {
    fn drop(&mut self) {
        unsafe {
            (self.shutdown)();
            let _ = FreeLibrary(self.library);
        }
    }
}

// --- a new server or client -----------------------------------------------------------------------------------------

pub fn random(bytes: &mut [u8]) {
    unsafe { BCryptGenRandom(None, bytes, BCRYPT_USE_SYSTEM_PREFERRED_RNG) }.ok().expect("no random numbers");
}

/// Without this a console window flashes up.
pub fn quiet(command: &mut Command) -> &mut Command {
    command.creation_flags(CREATE_NO_WINDOW.0)
}

pub fn free_space(folder: &Path) -> Option<u64> {
    let folder: Vec<u16> = folder.as_os_str().encode_wide().chain([0]).collect();
    let mut free = 0;
    unsafe { GetDiskFreeSpaceExW(PCWSTR(folder.as_ptr()), Some(&mut free), None, None) }.ok()?;
    Some(free)
}

fn system(name: &str) -> PathBuf {
    Path::new(&std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into())).join("System32").join(name)
}

fn run(command: &mut Command) -> std::result::Result<String, String> {
    crate::client::output(command)
}

/// Only this user can read it. The rights are set before the secret is written.
pub fn write_private(file: &Path, text: &str) -> std::result::Result<(), String> {
    let say = |e: std::io::Error| format!("{}: {e}", file.display());
    std::fs::create_dir_all(file.parent().unwrap()).map_err(say)?;
    std::fs::write(file, "").map_err(say)?;
    let user = format!("{}\\{}:F", std::env::var("USERDOMAIN").unwrap_or_default(), std::env::var("USERNAME").unwrap_or_default());
    run(Command::new(system("icacls.exe")).arg(file).args(["/inheritance:r", "/grant:r", &user]))?;
    std::fs::write(file, text).map_err(say)
}

/// tar is a part of Windows 10 and 11 and reads zip archives.
pub fn unpack(archive: &Path, folder: &Path) -> std::result::Result<(), String> {
    run(Command::new(system("tar.exe")).arg("-xf").arg(archive).arg("-C").arg(folder)).map(drop)
}

fn script(file: &Path, args: &[(&str, &Path)]) -> std::result::Result<(), String> {
    let mut command = Command::new(system(r"WindowsPowerShell\v1.0\powershell.exe"));
    command.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"]).arg(file);
    for (name, value) in args {
        command.arg(name).arg(value);
    }
    run(&mut command).map(drop)
}

/// The program, the server's scripts, the shortcuts and the ports in Tailscale.
pub fn install_server(root: &Path, harness: &Path) -> std::result::Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    script(&harness.join("server").join("install-shortcuts.ps1"), &[("-Root", root), ("-Exe", &exe)])
}

pub fn install_client(folder: &Path) -> std::result::Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    script(&folder.join("harness").join("client").join("install-windows.ps1"), &[("-Root", folder), ("-Exe", &exe)])
}

pub fn tailscale() -> PathBuf {
    Path::new(&std::env::var("ProgramFiles").unwrap_or_default()).join("Tailscale").join("tailscale.exe")
}

/// Lets the clients reach the models and the task list.
pub fn serve(root: &Path) -> std::result::Result<(), String> {
    let tailscale = tailscale();
    if !tailscale.exists() {
        return Err("Чтобы подключать другие компьютеры, установите Tailscale с tailscale.com и войдите в него.".into());
    }
    let port = crate::core::port(&crate::core::read_config(root)?)?;
    for port in [port, port + 1] {
        let target = format!("tcp://127.0.0.1:{port}");
        run(Command::new(&tailscale).args(["serve", "--bg", "--tcp", &port.to_string(), &target])).map_err(|_| "Войдите в Tailscale, иначе другие компьютеры не подключатся.".to_owned())?;
    }
    Ok(())
}

// --- the program itself ---------------------------------------------------------------------------------------------

/// Calls `show` whenever the program is started once more. False when this process is that second start.
/// The names are those of the PowerShell version, so the two never run together.
pub fn single_instance(show: impl Fn() + Send + 'static) -> Result<bool> {
    unsafe {
        let _mutex = CreateMutexW(None, true, w!(r"Local\LlmManager"))?; // the handle stays open until the process ends
        let first = GetLastError() != ERROR_ALREADY_EXISTS;
        let signal = CreateEventW(None, false, false, w!(r"Local\LlmManagerShow"))?;
        if !first {
            let _ = AllowSetForegroundWindow(ASFW_ANY);
            SetEvent(signal)?;
            return Ok(false);
        }
        let signal = signal.0 as usize;
        std::thread::spawn(move || {
            while WaitForSingleObject(HANDLE(signal as *mut c_void), INFINITE) == WAIT_OBJECT_0 {
                show();
            }
        });
        Ok(true)
    }
}

pub fn steam_folder() -> Option<PathBuf> {
    let mut path = [0u16; 512];
    let mut bytes = size_of_val(&path) as u32;
    let (key, value) = (w!(r"Software\Valve\Steam"), w!("SteamPath"));
    let result = unsafe { RegGetValueW(HKEY_CURRENT_USER, key, value, RRF_RT_REG_SZ, None, Some(path.as_mut_ptr().cast()), Some(&mut bytes)) };
    result.ok().ok()?;
    let path = String::from_utf16_lossy(&path[..(bytes as usize / 2).saturating_sub(1)]);
    (!path.is_empty()).then(|| path.replace('/', "\\").into())
}

pub fn local_time() -> String {
    let t = unsafe { GetLocalTime() };
    format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond)
}

pub fn show_error(text: &str) {
    let text: Vec<u16> = text.encode_utf16().chain([0]).collect();
    unsafe { MessageBoxW(None, PCWSTR(text.as_ptr()), w!("LLM Manager"), MB_ICONERROR) };
}

/// True while the tray menu is on screen. Changing it then would pull it from under the user's pointer.
pub fn menu_open() -> bool {
    let mut info = GUITHREADINFO { cbSize: size_of::<GUITHREADINFO>() as u32, ..Default::default() };
    let known = unsafe { GetGUIThreadInfo(GetCurrentThreadId(), &mut info) }.is_ok();
    known && (info.flags & (GUI_INMENUMODE | GUI_POPUPMENUMODE)) != GUITHREADINFO_FLAGS(0)
}

/// Where a window with this content, in logical pixels, will be put by `dress`: opened there at once it does not jump.
pub fn first_place(width: f32, height: f32) -> Option<(i32, i32)> {
    // The usual frame: 8 pixels at the sides and below, 31 above.
    by_the_tray(|scale| (((width + 16.0) * scale) as i32, ((height + 39.0) * scale) as i32))
}

/// The corner of the screen where the clock and the tray are. `size` gets the scale of that screen.
fn by_the_tray(size: impl Fn(f32) -> (i32, i32)) -> Option<(i32, i32)> {
    let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    let (mut dpi, mut dpi_y) = (96, 96);
    unsafe {
        let screen = MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY);
        GetMonitorInfoW(screen, &mut info).ok().ok()?;
        let _ = GetDpiForMonitor(screen, MDT_EFFECTIVE_DPI, &mut dpi, &mut dpi_y);
    }
    let scale = dpi as f32 / 96.0;
    // 12 pixels from the edge. At the sides and below 7 of them are the invisible part of the window's frame.
    let (edge, top_edge) = ((5.0 * scale) as i32, (12.0 * scale) as i32);
    let ((width, height), work, screen) = (size(scale), info.rcWork, info.rcMonitor);
    let x = if work.left > screen.left { work.left + edge } else { work.right - edge - width };
    let y = if work.top > screen.top { work.top + top_edge } else { work.bottom - edge - height };
    Some((x.max(work.left), y.max(work.top)))
}

static WINIT_PROC: AtomicIsize = AtomicIsize::new(0);

/// The window changes its height with what it shows. In the lower half of the screen, so next to the tray, it does that
/// at its upper edge, in the same step as the size, so that it does not jump.
unsafe extern "system" fn keep_lower_edge(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let winit: WNDPROC = std::mem::transmute(WINIT_PROC.load(Ordering::Relaxed));
        let result = CallWindowProcW(winit, window, message, w, l);
        if message != WM_WINDOWPOSCHANGING {
            return result;
        }
        let new = &mut *(l.0 as *mut WINDOWPOS);
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let mut now = RECT::default();
        if new.flags.contains(SWP_NOMOVE)
            && !new.flags.contains(SWP_NOSIZE)
            && !IsIconic(window).as_bool()
            && GetWindowRect(window, &mut now).is_ok()
            && now.bottom - now.top != new.cy
            && GetMonitorInfoW(MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST), &mut info).as_bool()
            && now.top + now.bottom > info.rcWork.top + info.rcWork.bottom
        {
            (new.x, new.y) = (now.left, (now.bottom - new.cy).max(info.rcWork.top));
            new.flags &= !SWP_NOMOVE;
        }
        result
    }
}

/// The title bar takes the colour of the window.
pub fn dress_chat(window: isize, background: (u8, u8, u8), text: (u8, u8, u8)) {
    let window = HWND(window as *mut c_void);
    let rgb = |(r, g, b): (u8, u8, u8)| u32::from_le_bytes([r, g, b, 0]);
    unsafe {
        // Windows 10 knows only the first of these; there the title bar is simply dark.
        for (attribute, value) in [(DWMWA_USE_IMMERSIVE_DARK_MODE, 1), (DWMWA_CAPTION_COLOR, rgb(background)), (DWMWA_TEXT_COLOR, rgb(text))] {
            let _ = DwmSetWindowAttribute(window, attribute, (&raw const value).cast(), 4);
        }
    }
}

/// The title bar as above, the window goes next to the tray and gets no maximize button.
pub fn dress(window: isize, background: (u8, u8, u8), text: (u8, u8, u8)) {
    dress_chat(window, background, text);
    let window = HWND(window as *mut c_void);
    unsafe {
        SetWindowLongW(window, GWL_STYLE, GetWindowLongW(window, GWL_STYLE) & !(WS_MAXIMIZEBOX.0 as i32));
        let _ = SetWindowPos(window, None, 0, 0, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED | SWP_NOMOVE);
        let winit = SetWindowLongPtrW(window, GWLP_WNDPROC, keep_lower_edge as *const () as isize);
        WINIT_PROC.store(winit, Ordering::Relaxed);
        // Coming from a monitor with another scale the window changes its size on the way: then once more.
        for _ in 0..2 {
            let mut r = RECT::default();
            if GetWindowRect(window, &mut r).is_err() {
                return;
            }
            let Some((x, y)) = by_the_tray(|_| (r.right - r.left, r.bottom - r.top)) else { return };
            if (x, y) == (r.left, r.top) {
                return;
            }
            let _ = SetWindowPos(window, None, x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
        }
    }
}

pub fn bring_to_front(window: isize) {
    let window = HWND(window as *mut c_void);
    unsafe {
        if IsIconic(window).as_bool() {
            let _ = ShowWindow(window, SW_RESTORE);
        }
        let _ = SetForegroundWindow(window);
    }
}
