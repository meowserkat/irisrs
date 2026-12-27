//! CodeProject.AI Server management from IrisRS (System settings → AI & license plates):
//! status, one-click install (Docker, or the official Windows installer), start/stop, and
//! installing the License Plate Reader (ALPR) module — all on the machine IrisRS runs on, so it
//! can be done from any browser.
use crate::json::Json;
use crate::state::App;
use crate::util;
use std::process::{Command, Stdio};
use std::sync::Mutex;

const IMAGE: &str = "codeproject/ai-server";
const CONTAINER: &str = "CodeProject.AI";
const SERVICE: &str = "CodeProject.AI Server";
const WIN_ZIP: &str = "https://codeproject-ai-bunny.b-cdn.net/server/installers/win/CodeProject.AI-Server_2.9.5_win_x64.zip";

/// Progress of a running install (shown on the settings page).
static JOB: Mutex<(String, bool, String)> = Mutex::new((String::new(), false, String::new())); // (step, running, error)
/// Set by "Cancel": the install thread stops at its next check.
static CANCEL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
fn cancelled() -> bool { CANCEL.load(std::sync::atomic::Ordering::Relaxed) }

/// Stop waiting for an install (the page gets its Install button back).
pub fn cancel() { CANCEL.store(true, std::sync::atomic::Ordering::Relaxed); let mut g = JOB.lock().unwrap(); if g.1 { g.1 = false; g.0 = "cancelled".into(); g.2 = "install cancelled".into(); } }

const SAC_HINT: &str = "Windows did not run the CodeProject.AI installer. Smart App Control (or SmartScreen / antivirus) most likely blocked it, because the installer isn't signed in a way Windows trusts. To install anyway: (1) use Docker instead — install Docker Desktop on the server, then press Install again and IrisRS uses Docker; or (2) install CodeProject.AI by hand — download it from codeproject.com, right-click the file → Properties → Unblock, run it, and allow it when Windows asks. Smart App Control can only be switched off, not told to allow one program (Windows Security → App & browser control → Smart App Control), and on most PCs it cannot be turned back on afterwards.";
fn step(s: &str) { let mut g = JOB.lock().unwrap(); g.0 = s.to_string(); }

fn run(cmd: &str, args: &[&str]) -> Option<String> {
    let mut c = Command::new(cmd); c.args(args).stdin(Stdio::null());
    #[cfg(windows)] { use std::os::windows::process::CommandExt; c.creation_flags(0x0800_0000); }
    let o = c.output().ok()?;
    if !o.status.success() { return None }
    Some(String::from_utf8_lossy(&o.stdout).trim().to_string())
}
fn base(app: &App) -> String { app.cfg().get("ai").get("url").s("http://127.0.0.1:32168").trim_end_matches('/').to_string() }
fn get(app: &App, path: &str) -> Option<Json> {
    let (code, b) = crate::http::fast(&app.client, "GET", &format!("{}{path}", base(app)), None, "", b"", 4).ok()?;
    if code != 200 { return None }
    Json::parse(String::from_utf8_lossy(&b).trim()).ok()
}
fn post(app: &App, path: &str, body: &str) -> Result<Json, String> {
    let (code, b) = crate::http::fast(&app.client, "POST", &format!("{}{path}", base(app)), None, "Content-Type: application/x-www-form-urlencoded\r\n", body.as_bytes(), 30)?;
    let j = Json::parse(String::from_utf8_lossy(&b).trim()).unwrap_or(Json::Null);
    if code >= 400 || j.get("success").b(true) == false { return Err(format!("HTTP {code} {}", j.get("error").s(""))) }
    Ok(j)
}

fn docker_ok() -> bool { run("docker", &["version", "--format", "{{.Server.Version}}"]).map(|v| !v.is_empty()).unwrap_or(false) }
fn container_state() -> Option<String> { run("docker", &["ps", "-a", "--filter", &format!("name=^{CONTAINER}$"), "--format", "{{.State}}"]).filter(|s| !s.is_empty()) }
fn service_state() -> Option<String> {
    if !cfg!(windows) { return None }
    let o = run("sc", &["query", SERVICE])?;
    o.lines().find(|l| l.contains("STATE")).map(|l| if l.contains("RUNNING") { "running".into() } else if l.contains("STOPPED") { "stopped".into() } else { l.split_whitespace().last().unwrap_or("").to_lowercase() })
}

/// Is the License Plate Reader module installed / running?
fn alpr(app: &App) -> (bool, String) {
    // the dashboard's module list (installed modules with their status)
    for p in ["/v1/module/list/status", "/v1/module/list/installed"] {
        if let Some(j) = get(app, p) {
            let list = if j.get("modules").is_null() { j.get("statuses").clone() } else { j.get("modules").clone() };
            for m in list.arr() {
                let id = m.get("moduleId").s(&m.get("ModuleId").s(""));
                if id.eq_ignore_ascii_case("ALPR") || id.to_lowercase().contains("alpr") || m.get("name").s("").to_lowercase().contains("plate") {
                    return (true, m.get("status").s(&m.get("Status").s("installed")))
                }
            }
            return (false, String::new())
        }
    }
    (false, "unknown".into())
}

pub fn status(app: &App) -> Json {
    let ver = get(app, "/v1/status/version").map(|j| j.get("version").get("version").s(&j.get("message").s(&j.get("version").s("")))).unwrap_or_default();
    let up = get(app, "/v1/status/ping").is_some() || !ver.is_empty();
    let (alpr_installed, alpr_status) = if up { alpr(app) } else { (false, String::new()) };
    let docker = docker_ok();
    let (step, running, error) = JOB.lock().unwrap().clone();
    Json::obj().with("running", up).with("version", ver.as_str()).with("url", base(app).as_str())
        .with("alpr", alpr_installed).with("alpr_status", alpr_status.as_str())
        .with("enabled", app.cfg().get("ai").get("provider").s("none") == "codeproject")
        .with("docker", docker).with("container", if docker { container_state().unwrap_or_default() } else { String::new() })
        .with("service", service_state().unwrap_or_default()).with("windows", cfg!(windows))
        .with("job", Json::obj().with("step", step.as_str()).with("running", running).with("error", error.as_str()))
}

/// Install the License Plate Reader module through the server's own module installer.
pub fn install_alpr(app: &App) -> Result<String, String> {
    if get(app, "/v1/status/ping").is_none() { return Err("CodeProject.AI Server is not running".into()) }
    if alpr(app).0 { return Ok("License Plate Reader is already installed".into()) }
    // the version on offer comes from the server's module catalogue
    let ver = get(app, "/v1/module/list").and_then(|j| j.get("modules").arr().iter().find(|m| m.get("moduleId").s("").eq_ignore_ascii_case("ALPR")).map(|m| m.get("version").s(""))).unwrap_or_default();
    let paths = if ver.is_empty() { vec!["/v1/module/install/ALPR".to_string()] } else { vec![format!("/v1/module/install/ALPR/{ver}/false/info"), format!("/v1/module/install/ALPR/{ver}"), "/v1/module/install/ALPR".into()] };
    let mut last = String::new();
    for p in &paths { match post(app, p, "") { Ok(_) => return Ok(format!("installing License Plate Reader{} — this takes a few minutes", if ver.is_empty() { String::new() } else { format!(" {ver}") })), Err(e) => last = e } }
    Err(format!("the server did not accept the install request ({last}). Open the CodeProject.AI dashboard → Install Modules → License Plate Reader → Install."))
}

/// One-click install in the background. method: "docker" or "windows".
pub fn install(app: std::sync::Arc<App>, method: &str) -> Result<(), String> {
    { let mut g = JOB.lock().unwrap(); if g.1 { return Err("an install is already running".into()) } *g = ("starting".into(), true, String::new()); }
    CANCEL.store(false, std::sync::atomic::Ordering::Relaxed);
    let method = method.to_string();
    std::thread::spawn(move || {
        let r = (|| -> Result<(), String> {
            if method == "docker" {
                if !docker_ok() { return Err("Docker is not installed or not running on this server".into()) }
                step("downloading the CodeProject.AI image (about 1–2 GB, several minutes)…");
                run("docker", &["pull", IMAGE]).ok_or("docker pull failed")?;
                let (data, modules) = if cfg!(windows) { ("C:\\ProgramData\\CodeProject\\AI\\docker\\data", "C:\\ProgramData\\CodeProject\\AI\\docker\\modules") } else { ("/etc/codeproject/ai", "/opt/codeproject/ai") };
                let _ = std::fs::create_dir_all(data); let _ = std::fs::create_dir_all(modules);
                if container_state().is_some() { let _ = run("docker", &["rm", "-f", CONTAINER]); }
                step("starting the container…");
                run("docker", &["run", "--name", CONTAINER, "-d", "--restart", "unless-stopped", "-p", "32168:32168",
                    "--mount", &format!("type=bind,source={data},target=/etc/codeproject/ai"), "--mount", &format!("type=bind,source={modules},target=/app/modules"), IMAGE]).ok_or("docker run failed")?;
            } else {
                if !cfg!(windows) { return Err("the Windows installer only works on Windows — use Docker on this server".into()) }
                let work = std::env::temp_dir().join(format!("irisrs-cpai-{}", util::rand_hex(4)));
                std::fs::create_dir_all(&work).map_err(|e| e.to_string())?;
                let zip = work.join("cpai.zip");
                step("downloading the CodeProject.AI installer…");
                let sys = std::env::var("SystemRoot").unwrap_or("C:\\Windows".into());
                let curl = format!("{sys}\\System32\\curl.exe"); let tar = format!("{sys}\\System32\\tar.exe");
                run(&curl, &["-L", "--fail", "--retry", "3", "-o", &zip.to_string_lossy(), WIN_ZIP]).ok_or("download failed")?;
                step("unpacking…");
                run(&tar, &["-xf", &zip.to_string_lossy(), "-C", &work.to_string_lossy()]).ok_or("could not unpack the installer")?;
                let mut files = vec![]; util::walk_files(&work, 3, &mut files);
                let setup = files.into_iter().find(|p| { let n = p.to_string_lossy().to_lowercase(); n.ends_with(".msi") || (n.ends_with(".exe") && !n.contains("vc_redist")) }).ok_or("no installer found in the download")?;
                step("running the installer — approve the Windows permission prompt on the server if one appears…");
                let s = setup.to_string_lossy().replace('\'', "''");
                let ps = if s.to_lowercase().ends_with(".msi") { format!("Start-Process msiexec -ArgumentList '/i','\"{s}\"','/qn','/norestart' -Verb RunAs -Wait") }
                         else { format!("Start-Process '{s}' -ArgumentList '/VERYSILENT','/SUPPRESSMSGBOXES','/NORESTART' -Verb RunAs -Wait") };
                run("powershell", &["-NoProfile", "-NonInteractive", "-Command", &ps]).ok_or(SAC_HINT)?;
            }
            step("waiting for CodeProject.AI Server to start…");
            // a blocked installer leaves nothing behind: no service, no answer. Give up after 60 s then, with an explanation.
            let mut up = false;
            for i in 0..80 {
                if cancelled() { return Err("install cancelled".into()) }
                if get(&app, "/v1/status/ping").is_some() { up = true; break }
                if i == 20 && method == "windows" && service_state().is_none() { return Err(SAC_HINT.into()) }
                std::thread::sleep(std::time::Duration::from_secs(3));
            }
            if !up { return Err("installed, but the server did not answer on port 32168 within 4 minutes — check Windows Services for \"CodeProject.AI Server\"".into()) }
            // use it
            { let mut c = app.cfg.write().unwrap(); let mut ai = c.get("ai").clone(); ai.set("provider", "codeproject"); if ai.get("url").s("").is_empty() { ai.set("url", "http://127.0.0.1:32168"); } c.set("ai", ai); }
            let _ = app.save_cfg();
            step("installing the License Plate Reader module…");
            match install_alpr(&app) { Ok(m) => step(&m), Err(e) => step(&format!("server installed; plate reader module: {e}")) }
            Ok(())
        })();
        let mut g = JOB.lock().unwrap(); g.1 = false; if cancelled() { return }
        match r { Ok(()) => { app.log(0, "ai", &format!("CodeProject.AI Server installed ({method})")); } Err(e) => { app.log(2, "ai", &format!("CodeProject.AI install: {e}")); g.2 = e; g.0 = "failed".into(); } }
    });
    Ok(())
}

/// Turn CodeProject.AI on/off: IrisRS uses it (or not), and the container / Windows service is started or stopped.
pub fn enable(app: &App, on: bool) -> String {
    { let mut c = app.cfg.write().unwrap(); let mut ai = c.get("ai").clone(); ai.set("provider", if on { "codeproject" } else { "none" }); c.set("ai", ai); }
    let _ = app.save_cfg();
    let mut note = String::new();
    if docker_ok() && container_state().is_some() {
        if run("docker", &[if on { "start" } else { "stop" }, CONTAINER]).is_none() { note = "could not start/stop the Docker container".into(); }
    } else if service_state().is_some() {
        if run("sc", &[if on { "start" } else { "stop" }, SERVICE]).is_none() { note = format!("IrisRS has no permission to {} the Windows service \"{SERVICE}\" — do it in services.msc, or run IrisRS as administrator", if on { "start" } else { "stop" }); }
    }
    app.log(0, "ai", &format!("CodeProject.AI {} {}", if on { "enabled" } else { "disabled" }, if note.is_empty() { String::new() } else { format!("({note})") }));
    note
}
