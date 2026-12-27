//! IrisRS — a Blue-Iris-style video surveillance NVR written in Rust (std only + ffmpeg).
mod actions;
mod ai;
mod camera;
mod config;
mod db;
mod discovery;
mod export;
mod http;
mod json;
mod lpr;
mod lpv;
mod motion;
mod ntp;
mod portable;
mod ptz;
mod recordings;
mod rtmp;
mod cpai;
mod search;
mod security;
mod services;
mod state;
mod util;
mod web;
mod tls;
mod winsvc;

use state::{App, CamState};
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, RwLock};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Start workers for new cameras, stop removed ones.
pub fn sync_cameras(app: &Arc<App>) {
    let shorts: Vec<String> = app.cfg().get("cameras").arr().iter().map(|c| c.get("short").s("")).filter(|s| !s.is_empty()).collect();
    let mut cams = app.cams.write().unwrap();
    cams.retain(|k, st| { let keep = shorts.contains(k); if !keep { st.stop.store(true, Ordering::Relaxed); } keep });
    for s in shorts {
        if !cams.contains_key(&s) {
            let st = Arc::new(CamState::new(&s));
            cams.insert(s.clone(), st.clone());
            camera::spawn(app.clone(), st);
        }
    }
}

/// Set when running as a Windows service (shown in the web interface).
pub static AS_SERVICE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn main() {
    let args: Vec<String> = std::env::args().collect();
    winsvc::kill_children_on_exit();
    if args.iter().any(|a| a == "--service") {
        // started by Windows (services start in System32): work in the settings file's folder
        // (C:\ProgramData\IrisRS when installed by the setup program), else the program's folder
        let cfgdir = args.iter().position(|a| a == "--config").and_then(|i| args.get(i + 1)).and_then(|c| PathBuf::from(c).parent().map(|p| p.to_path_buf())).filter(|p| p.is_absolute());
        let _ = std::fs::create_dir_all(cfgdir.clone().unwrap_or_default());
        if let Some(d) = cfgdir.or_else(|| std::env::current_exe().ok().and_then(|e| e.parent().map(|p| p.to_path_buf()))) { let _ = std::env::set_current_dir(d); }
        AS_SERVICE.store(true, Ordering::Relaxed);
        let a2 = args.clone();
        let r = winsvc::run(Box::new(move || run(a2.clone())), Box::new(|| { rtmp::stop_all(); }));
        if let Err(e) = r { eprintln!("{e}\nUse --install-service to install IrisRS as a Windows service."); std::process::exit(1) }
        return;
    }
    run(args)
}

fn cfg_path_of(args: &[String]) -> PathBuf {
    let takes_value = ["--export-config", "--import-config", "--analyze", "--config"];
    let explicit = args.iter().position(|a| a == "--config").and_then(|i| args.get(i + 1)).cloned();
    PathBuf::from(explicit.unwrap_or_else(|| args.iter().enumerate().skip(1)
        .find(|(i, a)| !a.starts_with("--") && a.ends_with(".json") && !takes_value.contains(&args[i - 1].as_str())).map(|(_, a)| a.clone()).unwrap_or("irisrs.json".into())))
}

fn run(args: Vec<String>) {
    let svc = |r: Result<String, String>| { match r { Ok(m) => println!("{m}"), Err(e) => { eprintln!("{e}"); std::process::exit(1) } } };
    if args.iter().any(|a| a == "--install-service") {
        // don't create the settings file here: install() first looks for the ones an earlier version used
        return svc(winsvc::install(&cfg_path_of(&args)));
    }
    if args.iter().any(|a| a == "--uninstall-service") { return svc(winsvc::uninstall()) }
    if args.iter().any(|a| a == "--start-service") { return svc(winsvc::control("start")) }
    if args.iter().any(|a| a == "--stop-service") { return svc(winsvc::control("stop")) }
    if args.iter().any(|a| a == "--service-status") { return svc(winsvc::control("query")) }
    if args.iter().any(|a| a == "--version" || a == "-V") { println!("irisrs {VERSION}"); return }
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!("irisrs {VERSION}\nUsage: irisrs [config.json] [--analyze image.jpg]\n  Starts the NVR (web UI on the configured port, default 8081).\n  --analyze  run the configured AI provider on one image and print objects/plates.\n  --print-default-config  print the default configuration.\n  --install-ffmpeg  download a portable ffmpeg into the IrisRS folder (Windows).\n  --export-config [file] [--no-secrets]  save the configuration to a file.\n  --import-config file [--merge]        load a configuration (replace, or merge cameras/groups/etc.).\n\nWindows service (administrator command prompt):\n  --install-service [config.json]  install IrisRS as a service that starts with Windows (and start it)\n  --uninstall-service              remove the service (settings and recordings are kept)\n  --start-service / --stop-service / --service-status");
        return;
    }
    if args.iter().any(|a| a == "--print-default-config") { println!("{}", config::DEFAULT); return }
    if args.iter().any(|a| a == "--install-ffmpeg") { match portable::install_ffmpeg() { Ok(p) => println!("ffmpeg ready: {p}"), Err(e) => { eprintln!("{e}"); std::process::exit(1) } } return }
    // config file = first *.json argument that is not the value of an option
    let cfg_path = cfg_path_of(&args);
    util::apply_tz(&json::Json::obj()); // computer's time zone for the first log lines
    let cfg = config::load(&cfg_path);
    util::apply_tz(&cfg);
    let data = PathBuf::from(cfg.get("data_dir").s("data"));
    let _ = std::fs::create_dir_all(&data);
    let app = Arc::new(App {
        client: http::Client { curl: cfg.get("curl").s("curl") },
        db: db::Db::open(data.join("db")),
        cfg: crate::state::CfgCell::new(cfg), cfg_path, data,
        cams: RwLock::new(Default::default()), sessions: Mutex::new(Default::default()),
        started: util::now(), unsaved: false.into(), hold_profile: 0.into(),
    });
    let _ = http::MAIL_LOG.set(app.db.dir.join("email.log")); // full conversation of the last emails (Maintenance → Log)
    if let Some(i) = args.iter().position(|a| a == "--export-config") {
        let out = args.get(i + 1).cloned().unwrap_or("irisrs-config-export.json".into());
        let secrets = !args.iter().any(|a| a == "--no-secrets");
        match std::fs::write(&out, config::export(&app.cfg(), secrets).pretty()) { Ok(_) => println!("exported configuration to {out}{}", if secrets { "" } else { " (passwords removed)" }), Err(e) => { eprintln!("export failed: {e}"); std::process::exit(1) } }
        return;
    }
    let server_mode = !args.iter().any(|a| a == "--export-config" || a == "--import-config" || a == "--analyze");
    // only one running copy; importing also requires IrisRS to be stopped (it would overwrite the file)
    let _instance_lock = if server_mode || args.iter().any(|a| a == "--import-config") { portable::single_instance(app.cfg().get("web").get("port").i(8081)) } else { None };
    if server_mode {
        let auto = app.cfg().get("ffmpeg_auto_download").b(true);
        match portable::ensure_ffmpeg(&app.cfg().get("ffmpeg").s(""), auto) {
            Ok(p) => app.log(0, "system", &format!("using ffmpeg: {p}")),
            Err(e) => app.log(2, "system", &format!("{e} Cameras cannot start until ffmpeg is available.")),
        }
    }
    if let Some(i) = args.iter().position(|a| a == "--import-config") {
        let file = args.get(i + 1).expect("--import-config needs a file");
        let mode = if args.iter().any(|a| a == "--merge") { "merge" } else { "replace" };
        let inc = std::fs::read_to_string(file).map_err(|e| e.to_string()).and_then(|s| json::Json::parse(&s));
        match inc.and_then(|j| config::import(&app.cfg(), &j, mode)) {
            Ok((c, notes)) => { let b = config::backup(&app.cfg_path, &app.cfg(), "pre-import"); let _ = config::save(&app.cfg_path, &c); println!("imported ({mode}); previous configuration saved as {b}"); for n in notes { println!("  {n}") } }
            Err(e) => { eprintln!("import failed: {e}"); std::process::exit(1) }
        }
        return;
    }
    if let Some(i) = args.iter().position(|a| a == "--analyze") {
        let p = PathBuf::from(args.get(i + 1).expect("--analyze needs an image path"));
        let r = ai::analyze(&app, &p, true, true, true);
        for o in &r.objects { println!("object  {:<14} {:>5.1}%  color={:<8} bbox={:?}", o.label, o.confidence * 100.0, o.color, o.bbox); }
        for pl in &r.plates { println!("plate   {:<10} {:>5.1}%  {} {} {} ({})", pl.plate, pl.confidence * 100.0, pl.color, pl.make, pl.model, pl.vehicle_type); }
        if !r.error.is_empty() { eprintln!("error: {}", r.error) }
        return;
    }
    app.log(0, "system", &format!("IrisRS {VERSION} starting{}", if AS_SERVICE.load(Ordering::Relaxed) { " as a Windows service" } else { "" }));
    // chunks left "recording" by a crash / power loss / killed process: close them using the file itself
    for c in app.db.clips.query(|c| c.get("recording").b(false), 100_000) {
        let m = std::fs::metadata(c.get("path").s("")).ok();
        let end = m.as_ref().and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs() as i64).unwrap_or(c.get("time").i(0));
        let size = m.map(|m| m.len()).unwrap_or(0);
        app.db.clips.update(c.get("id").i(0), |x| { x.set("recording", false); x.set("end", end.max(x.get("time").i(0))); x.set("duration", (end - x.get("time").i(0)).max(0)); x.set("size", size); x.set("recovered", true); });
    }
    sync_cameras(&app);
    lpv::ensure_token(&app);
    services::start(app.clone());
    rtmp::start(app.clone());
    // keep the clock offset current: daylight-saving changes and time-zone setting changes apply without a restart
    { let a = app.clone(); std::thread::spawn(move || loop { std::thread::sleep(std::time::Duration::from_secs(120)); util::apply_tz(&a.cfg()); }); }
    ntp::start(app.clone());
    let w = app.cfg().get("web").clone();
    let addr = format!("{}:{}", w.get("bind").s("0.0.0.0"), w.get("port").i(8081));
    {
        // HTTPS (on by default): certificate loaded or created on first use; turning it off/on in settings applies at once
        let a = app.clone();
        let _ = http::HTTPS.set(Box::new(move || {
            let w = a.cfg().get("web").clone();
            http::HTTP_REDIRECT.store(w.get("http_redirect").b(true), Ordering::Relaxed);
            if !w.get("https").b(true) { return None }
            if tls::current().is_none() {
                static TRIED: std::sync::Mutex<i64> = std::sync::Mutex::new(0);
                let mut t = TRIED.lock().unwrap();
                if util::now() - *t > 60 { *t = util::now(); if let Err(e) = tls::init(&a.data, &a.cfg().get("system_name").s("IrisRS")) { a.log(2, "web", &format!("HTTPS is not available: {e}")); } }
            }
            tls::current()
        }));
    }
    let https = http::HTTPS.get().and_then(|f| f()).is_some();
    app.log(0, "web", &format!("web server listening on {}://{addr}/{}", if https { "https" } else { "http" }, if https { " (plain http:// on the same port is redirected)" } else { "" }));
    if https { if let Some(d) = tls::days_left() { if d < 30 { app.log(if d < 0 { 2 } else { 1 }, "web", &if d < 0 { "the HTTPS certificate has expired — upload a new one or create a new self-signed one (System settings → Web server)".to_string() } else { format!("the HTTPS certificate expires in {d} day(s)") }); } } }
    if let Err(e) = http::serve(&addr, web::handler(app.clone())) { let why = if e.kind() == std::io::ErrorKind::AddrInUse { " — another program is already using this port. IrisRS may already be running (check the 'IrisRS NVR' service in services.msc); otherwise change the port in System settings → Web server" } else { "" };
        app.log(2, "web", &format!("cannot bind {addr}: {e}{why}")); std::process::exit(1) }
}
