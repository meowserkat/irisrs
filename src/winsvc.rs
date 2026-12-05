//! Windows service support: install / uninstall / start / stop IrisRS as a service that starts
//! with Windows (before anyone logs in), and the service runtime itself (`--service`).
//!
//! Uses the Windows service API directly (advapi32), no extra crates. Installing uses `sc.exe`
//! and needs an administrator command prompt.
//!
//! Also: on Windows every ffmpeg started by IrisRS is put in a "job" that Windows closes when
//! IrisRS exits, so no ffmpeg is left running (holding cameras or files) after a stop or crash.

pub const NAME: &str = "IrisRS";

#[cfg(windows)]
mod ffi {
    use std::ffi::c_void;
    #[repr(C)] pub struct TableEntry { pub name: *mut u16, pub proc_: Option<unsafe extern "system" fn(u32, *mut *mut u16)> }
    #[repr(C)] #[derive(Default)] pub struct Status { pub kind: u32, pub state: u32, pub accepted: u32, pub exit: u32, pub specific: u32, pub checkpoint: u32, pub wait_hint: u32 }
    pub type Handler = unsafe extern "system" fn(u32, u32, *mut c_void, *mut c_void) -> u32;
    #[link(name = "advapi32")]
    extern "system" {
        pub fn StartServiceCtrlDispatcherW(t: *const TableEntry) -> i32;
        pub fn RegisterServiceCtrlHandlerExW(name: *const u16, h: Handler, ctx: *mut c_void) -> isize;
        pub fn SetServiceStatus(h: isize, s: *mut Status) -> i32;
    }
    #[link(name = "kernel32")]
    extern "system" {
        pub fn CreateJobObjectW(attr: *mut c_void, name: *const u16) -> isize;
        pub fn SetInformationJobObject(job: isize, class: i32, info: *mut c_void, len: u32) -> i32;
        pub fn AssignProcessToJobObject(job: isize, process: isize) -> i32;
        pub fn GetCurrentProcess() -> isize;
    }
}

#[cfg(windows)]
mod imp {
    use super::ffi::*;
    use std::sync::{Condvar, Mutex, OnceLock};
    const OWN_PROCESS: u32 = 0x10;
    const STOPPED: u32 = 1; const START_PENDING: u32 = 2; const STOP_PENDING: u32 = 3; const RUNNING: u32 = 4;

    static HANDLE: Mutex<isize> = Mutex::new(0);
    static STOP: (Mutex<bool>, Condvar) = (Mutex::new(false), Condvar::new());
    static WORK: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();
    static ON_STOP: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();

    fn wide(s: &str) -> Vec<u16> { s.encode_utf16().chain(Some(0)).collect() }
    fn report(state: u32, hint: u32) {
        let h = *HANDLE.lock().unwrap(); if h == 0 { return }
        let mut s = Status { kind: OWN_PROCESS, state, accepted: if state == RUNNING { 1 | 4 } else { 0 }, wait_hint: hint, ..Default::default() };
        unsafe { SetServiceStatus(h, &mut s); }
    }
    unsafe extern "system" fn handler(ctrl: u32, _: u32, _: *mut std::ffi::c_void, _: *mut std::ffi::c_void) -> u32 {
        match ctrl {
            1 | 5 => { report(STOP_PENDING, 15000); let (m, c) = &STOP; *m.lock().unwrap() = true; c.notify_all(); 0 } // stop, shutdown
            4 => 0, // interrogate
            _ => 120, // ERROR_CALL_NOT_IMPLEMENTED
        }
    }
    unsafe extern "system" fn service_main(_: u32, _: *mut *mut u16) {
        let n = wide(super::NAME);
        *HANDLE.lock().unwrap() = RegisterServiceCtrlHandlerExW(n.as_ptr(), handler, std::ptr::null_mut());
        report(START_PENDING, 10000);
        std::thread::spawn(|| (WORK.get().unwrap())());
        report(RUNNING, 0);
        let (m, c) = &STOP; let mut g = m.lock().unwrap(); while !*g { g = c.wait(g).unwrap(); } drop(g);
        if let Some(f) = ON_STOP.get() { f() }
        report(STOPPED, 0);
        std::process::exit(0); // the job object then ends every ffmpeg
    }
    /// Run `work` as the service. Returns Err if not started by the Service Control Manager.
    pub fn run(work: Box<dyn Fn() + Send + Sync>, on_stop: Box<dyn Fn() + Send + Sync>) -> Result<(), String> {
        let _ = WORK.set(work); let _ = ON_STOP.set(on_stop);
        let mut n = wide(super::NAME);
        let t = [TableEntry { name: n.as_mut_ptr(), proc_: Some(service_main) }, TableEntry { name: std::ptr::null_mut(), proc_: None }];
        if unsafe { StartServiceCtrlDispatcherW(t.as_ptr()) } == 0 { return Err(format!("not started by Windows services ({})", std::io::Error::last_os_error())) }
        Ok(())
    }
    /// Child processes (ffmpeg, curl) die with IrisRS.
    pub fn kill_children_on_exit() {
        unsafe {
            let job = CreateJobObjectW(std::ptr::null_mut(), std::ptr::null());
            if job == 0 { return }
            // JOBOBJECT_EXTENDED_LIMIT_INFORMATION (144 bytes on 64-bit); LimitFlags at offset 16
            let mut info = [0u8; 144];
            info[16..20].copy_from_slice(&0x2000u32.to_le_bytes()); // JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
            if SetInformationJobObject(job, 9, info.as_mut_ptr() as _, info.len() as u32) != 0 { AssignProcessToJobObject(job, GetCurrentProcess()); }
            // the handle is deliberately kept open until the process ends
        }
    }
}

#[cfg(windows)]
pub use imp::{kill_children_on_exit, run};
#[cfg(not(windows))]
pub fn run(_: Box<dyn Fn() + Send + Sync>, _: Box<dyn Fn() + Send + Sync>) -> Result<(), String> { Err("Windows services are only available on Windows".into()) }
#[cfg(not(windows))]
pub fn kill_children_on_exit() {}

fn sc(args: &[&str]) -> (bool, String) {
    match std::process::Command::new("sc.exe").args(args).output() {
        Ok(o) => (o.status.success(), format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)).trim().to_string()),
        Err(e) => (false, e.to_string()),
    }
}
fn is_admin() -> bool { std::process::Command::new("net").arg("session").output().map(|o| o.status.success()).unwrap_or(false) }
fn need_admin() -> Result<(), String> {
    if cfg!(not(windows)) { return Err("Windows services are only available on Windows".into()) }
    if is_admin() { Ok(()) } else { Err("this needs an administrator command prompt (right-click Command Prompt → Run as administrator), or use install-service.cmd".into()) }
}

/// Install (or reinstall) the service: automatic (delayed) start, restart on failure, firewall rule for the web port.
pub fn install(cfg_path: &std::path::Path, port: i64) -> Result<String, String> {
    need_admin()?;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut cfg = std::path::absolute(cfg_path).map_err(|e| e.to_string())?;
    let exists = sc(&["query", NAME]).0;
    // first install by the setup program on a server that ran IrisRS from a folder before (e.g. D:\irisrs):
    // keep using those settings instead of starting empty
    if !exists && !cfg.is_file() {
        if let Some(old) = ('C'..='Z').map(|d| std::path::PathBuf::from(format!("{d}:\\irisrs\\irisrs.json"))).find(|p| p.is_file()) { cfg = old; }
    }
    if exists {
        // upgrade: keep using the settings file the existing service uses (cameras, users, database stay)
        if let Some(old) = existing_config() { if old.is_file() && old != cfg && !cfg.is_file() { cfg = old; } }
        stop_and_wait();
    }
    let bin = format!("\"{}\" --service --config \"{}\"", exe.display(), cfg.display());
    if exists {
        // change the existing service in place (deleting and re-creating fails while anything still has it open)
        let (ok, out) = sc(&["config", NAME, "binPath=", &bin, "start=", "delayed-auto", "DisplayName=", "IrisRS NVR"]);
        if !ok { return Err(format!("could not update the service: {out}")) }
    } else {
        let mut last = String::new();
        for _ in 0..15 {
            let (ok, out) = sc(&["create", NAME, "binPath=", &bin, "start=", "delayed-auto", "DisplayName=", "IrisRS NVR"]);
            if ok { last.clear(); break }
            last = out;
            // 1072 = still "marked for deletion": wait for Windows to finish removing the old one
            if !last.contains("1072") { break }
            std::thread::sleep(std::time::Duration::from_secs(2));
        }
        if !last.is_empty() { return Err(format!("could not create the service: {last}{}", if last.contains("1072") { " — close the Services window (services.msc) and Task Manager, or restart Windows, then run setup again" } else { "" })) }
    }
    let _ = sc(&["description", NAME, "IrisRS video surveillance (NVR): records cameras and serves the web interface."]);
    // restart after 10 s, 10 s, then 60 s; the failure count resets after a day
    let _ = sc(&["failure", NAME, "reset=", "86400", "actions=", "restart/10000/restart/10000/restart/60000"]);
    let _ = sc(&["failureflag", NAME, "1"]);
    let _ = std::process::Command::new("netsh").args(["advfirewall", "firewall", "delete", "rule", "name=IrisRS"]).output();
    let _ = std::process::Command::new("netsh").args(["advfirewall", "firewall", "add", "rule", "name=IrisRS", "dir=in", "action=allow", &format!("program={}", exe.display()), "enable=yes"]).output();
    let (mut started, mut out) = (false, String::new());
    for _ in 0..3 { (started, out) = sc(&["start", NAME]); if started || out.contains("1056") { started = true; break } std::thread::sleep(std::time::Duration::from_secs(3)); } // 1056 = already running
    Ok(format!("Service \"{NAME}\" installed: starts automatically with Windows and restarts if it stops unexpectedly.\nProgram: {}\nSettings: {}\n{}\nWeb interface: http://localhost:{port}/",
        exe.display(), cfg.display(), if started { "The service is running.".to_string() } else { format!("The service did not start: {out}") }))
}

/// Settings file of the installed service (from its "--config" argument), if any.
fn existing_config() -> Option<std::path::PathBuf> {
    let (ok, out) = sc(&["qc", NAME]); if !ok { return None }
    let line = out.lines().find(|l| l.contains("BINARY_PATH_NAME"))?;
    let rest = line.split_once("--config")?.1.trim();
    let p = rest.strip_prefix('"').map(|r| r.split('"').next().unwrap_or("")).unwrap_or(rest.split_whitespace().next().unwrap_or(""));
    if p.is_empty() { None } else { Some(std::path::PathBuf::from(p)) }
}

/// Stop the service and wait (up to 30 s) until Windows reports it stopped.
fn stop_and_wait() {
    let _ = sc(&["stop", NAME]);
    for _ in 0..30 { if sc(&["query", NAME]).1.contains("STOPPED") { return } std::thread::sleep(std::time::Duration::from_secs(1)); }
}

pub fn uninstall() -> Result<String, String> {
    need_admin()?;
    if !sc(&["query", NAME]).0 { return Ok(format!("Service \"{NAME}\" is not installed.")) }
    stop_and_wait();
    let (ok, out) = sc(&["delete", NAME]);
    let _ = std::process::Command::new("netsh").args(["advfirewall", "firewall", "delete", "rule", "name=IrisRS"]).output();
    if ok { Ok(format!("Service \"{NAME}\" removed. Your settings and recordings are untouched.")) } else { Err(out) }
}

pub fn control(cmd: &str) -> Result<String, String> {
    if cmd != "query" { need_admin()?; }
    let (ok, out) = sc(&[cmd, NAME]);
    if ok || cmd == "query" { Ok(out) } else { Err(out) }
}

/// "running" / "stopped" / "" (not installed) — for the web interface.
pub fn state() -> String {
    if cfg!(not(windows)) { return String::new() }
    let (ok, out) = sc(&["query", NAME]);
    if !ok { return String::new() }
    if out.contains("RUNNING") { "running".into() } else if out.contains("STOPPED") { "stopped".into() } else { "pending".into() }
}
