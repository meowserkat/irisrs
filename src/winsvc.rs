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
pub fn install(cfg_path: &std::path::Path) -> Result<String, String> {
    need_admin()?;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut cfg = std::path::absolute(cfg_path).map_err(|e| e.to_string())?;
    let exists = sc(&["query", NAME]).0;
    let mut notes = String::new();
    // first install by the setup program on a server that ran IrisRS from a folder before (e.g. D:\irisrs):
    // keep using those settings instead of starting empty
    if !exists && !cfg.is_file() && under_env(&cfg, &["ProgramData"]) {
        if let Some(old) = ('C'..='Z').map(|d| std::path::PathBuf::from(format!("{d}:\\irisrs\\irisrs.json"))).find(|p| p.is_file()) {
            // settings can name programs to run, and the service runs with full system rights: only
            // take them over from a file that an administrator or the person installing made
            if owned_by_installer(&old) { cfg = old; }
            else {
                // locking the program's folder below makes administrators the owner of everything in it:
                // set the file aside first, or the next setup would take it for a trusted one
                let mut old = old;
                if exe.parent().is_some_and(|d| old.starts_with(d)) || old.parent().is_some_and(|d| exe.starts_with(d)) {
                    let aside = old.with_file_name("irisrs.other-user.json");
                    std::fs::rename(&old, &aside).map_err(|e| format!("could not set aside {}, which belongs to another Windows user: {e}", old.display()))?;
                    old = aside;
                }
                notes += &format!("\nFound {} but did not use it, because it belongs to another Windows user. To use it anyway: irisrs.exe --install-service \"{}\"", old.display(), old.display());
            }
        }
    }
    // upgrade: keep using the settings file the existing service uses (cameras, users, database stay)
    if exists { if let Some(old) = existing_config() { if old.is_file() && old != cfg && !cfg.is_file() { cfg = old; } } }
    for d in service_folders(&exe, &cfg) {
        // locking a link doesn't lock the folder it points to: whoever made the link could still change what the service runs
        if let Some(l) = d.ancestors().last().and_then(|top| crate::util::find_link(&d, top)) {
            let m = format!("{} is a link to another folder, which another Windows user may be able to change. Use the real folder instead, or remove the link and install again.", l.display());
            // an upgrade goes on: refusing it would leave the cameras unrecorded
            if exists { notes += &format!("\nWARNING: {m}"); } else { return Err(m) }
        }
        if let Some(p) = exposed_parent(&d) { notes += &format!("\nWARNING: other Windows users may be able to rename or replace {p}, and with it {}, which the service runs from. Move IrisRS to a folder directly on the drive, such as C:\\irisrs, and install the service again.", d.display()); }
    }
    if exists { stop_and_wait(); }
    // the service runs with full system rights: no other Windows user may change its program or settings
    for d in service_folders(&exe, &cfg) { if let Err(e) = lock_folder(&d) { notes += &format!("\nWARNING: {e}"); } }
    let port = crate::config::load(&cfg).get("web").get("port").i(8081);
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
    Ok(format!("Service \"{NAME}\" installed: starts automatically with Windows and restarts if it stops unexpectedly.\nProgram: {}\nSettings: {}\n{}\nWeb interface: http://localhost:{port}/{notes}",
        exe.display(), cfg.display(), if started { "The service is running.".to_string() } else { format!("The service did not start: {out}") }))
}

/// Folders whose contents decide what the service runs: the program's (the whole IrisRS folder when
/// it was built there) and the settings file's.
fn service_folders(exe: &std::path::Path, cfg: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut v = vec![];
    if let Some(d) = exe.parent() {
        let root = d.parent().and_then(|p| p.parent()).filter(|r| r.join("Cargo.toml").is_file());
        v.push(root.unwrap_or(d).to_path_buf());
    }
    if let Some(d) = cfg.parent() { if !v.iter().any(|x| d.starts_with(x)) { v.push(d.to_path_buf()); } }
    v
}

/// Is this a folder of IrisRS's own ("irisrs" in its name)? Only those are locked: taking everyone
/// else's access to, say, a drive or a shared folder would break other things.
fn is_own_folder(dir: &std::path::Path) -> bool { dir.parent().is_some() && dir.file_name().map(|n| n.to_string_lossy().to_lowercase().contains("irisrs")).unwrap_or(false) }

/// Under one of these environment folders (Program Files, ProgramData)?
fn under_env(dir: &std::path::Path, vars: &[&str]) -> bool {
    let low = |p: &std::path::Path| std::path::PathBuf::from(p.to_string_lossy().to_lowercase());
    vars.iter().filter_map(std::env::var_os).any(|v| !v.is_empty() && low(dir).starts_with(low(std::path::Path::new(&v))))
}

/// A program that comes with Windows, by full path (another "whoami" may come first on the PATH).
fn system32(name: &str) -> std::path::PathBuf { std::path::PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into())).join("System32").join(name) }

/// SID of the Windows user running this.
fn my_sid() -> Option<String> {
    let o = std::process::Command::new(system32("whoami.exe")).args(["/user", "/fo", "csv", "/nh"]).output().ok()?;
    let t = String::from_utf8_lossy(&o.stdout).to_string();
    t.trim().rsplit(',').next().map(|s| s.trim().trim_matches('"').to_string()).filter(|s| s.starts_with("S-1-"))
}

const SYSTEM: &str = "S-1-5-18";
const ADMINS: &str = "S-1-5-32-544";

/// Let only the service (Local System), administrators and the person installing change (or read:
/// the settings hold passwords) this folder. New folders on a drive can be changed by every user
/// of the computer by default.
fn lock_folder(dir: &std::path::Path) -> Result<(), String> {
    if under_env(dir, &["ProgramFiles", "ProgramW6432", "ProgramFiles(x86)"]) { return Ok(()) } // Windows protects these
    if !is_own_folder(dir) { return Err(format!("other Windows users may be able to change {}, which the service runs from. Move IrisRS to its own folder, such as C:\\irisrs, and install the service again.", dir.display())) }
    std::fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    let icacls = |args: &[&str]| std::process::Command::new(system32("icacls.exe")).arg(dir).args(args).output();
    // take over files other users made there, and drop permissions set on single files
    let _ = icacls(&["/setowner", &format!("*{ADMINS}"), "/T", "/C", "/L", "/Q"]);
    let _ = icacls(&["/reset", "/T", "/C", "/L", "/Q"]);
    let mut grants = vec![format!("*{SYSTEM}:(OI)(CI)F"), format!("*{ADMINS}:(OI)(CI)F")];
    // in a folder like C:\irisrs the person installing keeps their access, to build or unzip updates there
    if !under_env(dir, &["ProgramData"]) { if let Some(me) = my_sid().filter(|s| s != SYSTEM) { grants.push(format!("*{me}:(OI)(CI)M")); } }
    let mut a = vec!["/inheritance:r", "/grant:r"]; a.extend(grants.iter().map(|s| s.as_str())); a.push("/Q");
    match icacls(&a) {
        Ok(o) if o.status.success() => Ok(()),
        Ok(o) => Err(format!("could not restrict access to {}: {}", dir.display(), String::from_utf8_lossy(&o.stderr).trim())),
        Err(e) => Err(format!("could not restrict access to {}: {e}", dir.display())),
    }
}

/// First folder above `dir` that a Windows user other than an administrator or the person installing can
/// rename or replace, which moves `dir` aside however well it is locked itself. Every user may usually do
/// that with a folder made directly on a drive, such as C:\tools. The drive itself can't be renamed.
fn exposed_parent(dir: &std::path::Path) -> Option<String> {
    const SCRIPT: &str = "$ErrorActionPreference='Stop'; $sid=[Security.Principal.SecurityIdentifier]; \
        $ok='S-1-5-18','S-1-5-32-544','S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464',[Security.Principal.WindowsIdentity]::GetCurrent().User.Value; \
        $p=[IO.Directory]::GetParent($env:IRISRS_DIR); \
        while($p){ $n=$p.FullName; try { $a=[IO.Directory]::GetAccessControl($n); \
        $mask=0x100C0040; if($p.Parent){ $mask=$mask -bor 0x10000 }; \
        $bad=$ok -notcontains $a.GetOwner($sid).Value; \
        foreach($r in $a.GetAccessRules($true,$true,$sid)){ if($r.AccessControlType -eq 'Allow' -and -not ([int]$r.PropagationFlags -band 2) -and ([int]$r.FileSystemRights -band $mask) -and $ok -notcontains $r.IdentityReference.Value){ $bad=$true } } } catch { $bad=$true }; \
        if($bad){ [Console]::Out.Write($n); break }; $p=$p.Parent }";
    let o = std::process::Command::new(system32("WindowsPowerShell\\v1.0\\powershell.exe")).args(["-NoProfile", "-NonInteractive", "-Command", SCRIPT]).env("IRISRS_DIR", dir).output();
    match o { Ok(o) if o.status.success() => Some(String::from_utf8_lossy(&o.stdout).trim().to_string()).filter(|s| !s.is_empty()), _ => Some("the folders above it (they could not be checked)".into()) }
}

/// Does this file belong to an administrator, Windows itself or the person installing?
fn owned_by_installer(p: &std::path::Path) -> bool {
    // .NET directly instead of Get-Acl: that needs a module Windows PowerShell can't load when it is started from PowerShell 7
    let o = std::process::Command::new(system32("WindowsPowerShell\\v1.0\\powershell.exe")).args(["-NoProfile", "-NonInteractive", "-Command", "[System.IO.File]::GetAccessControl($env:IRISRS_FILE).GetOwner([System.Security.Principal.SecurityIdentifier]).Value"]).env("IRISRS_FILE", p).output();
    let owner = o.map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default();
    owner == SYSTEM || owner == ADMINS || (!owner.is_empty() && my_sid().as_deref() == Some(owner.as_str()))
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    #[test]
    fn only_own_folders_are_locked() {
        assert!(is_own_folder(Path::new("/irisrs")));
        assert!(is_own_folder(Path::new("/data/IrisRS-Portable")));
        assert!(!is_own_folder(Path::new("/")));
        assert!(!is_own_folder(Path::new("/shared")));
    }
    #[cfg(windows)]
    #[test]
    fn folders_above_that_others_can_replace() {
        assert_eq!(exposed_parent(&system32("drivers")), None);
        let d = std::env::temp_dir().join(format!("irisrs_parent_{}", crate::util::rand_hex(6))); let sub = d.join("tools").join("irisrs"); std::fs::create_dir_all(&sub).unwrap();
        let run = |a: &[&str]| assert!(std::process::Command::new(system32("icacls.exe")).arg(d.join("tools")).args(a).output().unwrap().status.success());
        let tools = d.join("tools").to_string_lossy().to_string();
        assert_ne!(exposed_parent(&sub), Some(tools.clone()));
        run(&["/grant", "*S-1-5-11:(OI)(CI)(IO)M"]); assert_ne!(exposed_parent(&sub), Some(tools.clone())); // for new files only
        run(&["/grant", "*S-1-5-11:(OI)(CI)M"]); assert_eq!(exposed_parent(&sub), Some(tools));
        // a link is found, also above the folder and with a \ at the end
        let l = d.join("link"); assert!(std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(&l).arg(d.join("tools")).output().unwrap().status.success());
        for p in [l.clone(), l.join("irisrs"), std::path::PathBuf::from(format!("{}\\", l.display()))] { assert_eq!(crate::util::find_link(&p, &d), Some(l.clone())); }
        assert_eq!(crate::util::find_link(&sub, &d), None);
        std::fs::remove_dir(&l).unwrap(); let _ = std::fs::remove_dir_all(d);
    }
    #[test]
    fn folders_of_the_service() {
        // settings inside the program's folder: one folder; elsewhere: both
        assert_eq!(service_folders(Path::new("/irisrs/irisrs.exe"), Path::new("/irisrs/irisrs.json")), vec![Path::new("/irisrs").to_path_buf()]);
        assert_eq!(service_folders(Path::new("/pf/IrisRS/irisrs.exe"), Path::new("/irisrs/irisrs.json")).len(), 2);
    }
}
