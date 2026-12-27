//! Shared application state.
use crate::db::Db;
use crate::http::Client;
use crate::json::Json;
use crate::util;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, RwLock};

pub enum CamCmd { Trigger(String), RecStart, RecStop, RecToggle, Snapshot, Reset, Analyze }

#[derive(Default)]
pub struct CamStatus {
    pub online: bool,
    pub fps: f32,
    pub motion_level: f32,
    pub zones: String,
    pub error: String,
    pub frames: u64,
    pub restarts: u32,
    pub clip: String,
    pub last_alert: i64,
    pub rec_error: String, // last recording failure (empty = recording fine)
    pub rec_sub: bool,     // recording fell back to the secondary stream
}

pub struct CamState {
    pub short: String,
    pub triggered: AtomicBool,
    pub recording: AtomicBool,
    pub manual_rec: AtomicBool,
    pub paused_until: AtomicI64,
    pub override_profile: AtomicI64, // 0 = follow global
    pub status: Mutex<CamStatus>,
    pub tx: Mutex<Option<Sender<CamCmd>>>,
    pub stop: AtomicBool,
}
impl CamState {
    pub fn new(short: &str) -> Self {
        CamState { short: short.into(), triggered: false.into(), recording: false.into(), manual_rec: false.into(), paused_until: 0.into(), override_profile: 0.into(), status: Default::default(), tx: Mutex::new(None), stop: false.into() }
    }
    pub fn send(&self, c: CamCmd) -> bool { self.tx.lock().unwrap().as_ref().map(|t| t.send(c).is_ok()).unwrap_or(false) }
}

pub struct Session { pub user: String, pub admin: bool, pub last: i64, pub challenge: bool, pub pw: [u8; 32] }

/// The settings, shared copy-on-write: reading takes a cheap reference to the current version
/// instead of copying the whole configuration (cameras, users, layouts…) on every call, which
/// the camera threads and the web server do many times a second.
pub struct CfgCell(RwLock<Arc<Json>>);
pub struct CfgRead<'a>(std::sync::RwLockReadGuard<'a, Arc<Json>>);
pub struct CfgWrite<'a>(std::sync::RwLockWriteGuard<'a, Arc<Json>>);
impl std::ops::Deref for CfgRead<'_> { type Target = Json; fn deref(&self) -> &Json { &self.0 } }
impl std::ops::Deref for CfgWrite<'_> { type Target = Json; fn deref(&self) -> &Json { &self.0 } }
impl std::ops::DerefMut for CfgWrite<'_> { fn deref_mut(&mut self) -> &mut Json { Arc::make_mut(&mut self.0) } }
impl CfgCell {
    pub fn new(j: Json) -> Self { CfgCell(RwLock::new(Arc::new(j))) }
    pub fn read(&self) -> Result<CfgRead<'_>, std::convert::Infallible> { Ok(CfgRead(self.0.read().unwrap_or_else(|e| e.into_inner()))) }
    pub fn write(&self) -> Result<CfgWrite<'_>, std::convert::Infallible> { Ok(CfgWrite(self.0.write().unwrap_or_else(|e| e.into_inner()))) }
    pub fn snapshot(&self) -> Arc<Json> { self.0.read().unwrap_or_else(|e| e.into_inner()).clone() }
}

pub struct App {
    pub cfg: CfgCell,
    pub cfg_path: PathBuf,
    pub db: Db,
    pub data: PathBuf,
    pub cams: RwLock<HashMap<String, Arc<CamState>>>,
    pub sessions: Mutex<HashMap<String, Session>>,
    pub client: Client,
    pub started: i64,
    /// the settings file is behind the settings in memory (last save failed)
    pub unsaved: std::sync::atomic::AtomicBool,
    pub hold_profile: AtomicI64, // >0 = profile held (schedule ignored)
}

impl App {
    /// The current settings (a shared, read-only snapshot; clone it with `(*app.cfg()).clone()` to edit).
    pub fn cfg(&self) -> Arc<Json> { self.cfg.snapshot() }
    /// Camera configuration with "Inherit from system" recording settings resolved.
    pub fn cam_cfg(&self, short: &str) -> Option<Json> {
        let g = self.cfg.read().unwrap();
        let mut c = g.get("cameras").arr().iter().find(|c| c.get("short").str() == Some(short)).cloned()?;
        if c.get("record").get("inherit").b(false) {
            let mut r = c.get("record").clone();
            for k in ["mode", "cleanup_days", "pre_event_s", "post_event_s", "audio", "manual_minutes", "redundant"] { let v = g.get("recording").get(k); if !v.is_null() { r.set(k, v.clone()); } }
            c.set("record", r);
        }
        // motion notifications: "inherit" (default) uses System settings → Notifications
        if c.get("motion_notify").get("inherit").b(true) { let mut t = g.get("motion_notify").clone(); if t.is_null() { t = Json::obj(); } t.set("inherit", true); c.set("motion_notify", t); }
        // date & time stamp: "inherit" (default) uses System settings → Camera defaults
        if c.get("timestamp").get("inherit").b(true) { let mut t = g.get("timestamp").clone(); if t.is_null() { t = Json::obj(); } t.set("inherit", true); c.set("timestamp", t); }
        Some(c)
    }
    /// Raw stored camera configuration (what the settings page edits).
    pub fn cam_cfg_raw(&self, short: &str) -> Option<Json> { self.cfg.read().unwrap().get("cameras").arr().iter().find(|c| c.get("short").str() == Some(short)).cloned() }
    pub fn cam(&self, short: &str) -> Option<Arc<CamState>> { self.cams.read().unwrap().get(short).cloned() }
    /// Write the settings file. A failure is logged and tried again every minute (services); the
    /// returned text is for whoever made the change.
    pub fn save_cfg(&self) -> Result<(), String> {
        let r = crate::config::save(&self.cfg_path, &self.cfg.read().unwrap());
        self.unsaved.store(r.is_err(), Ordering::Relaxed);
        r.map_err(|e| {
            self.log(2, "config", &format!("the settings could not be saved: {e}"));
            format!("The change is active but could not be saved: {e}. IrisRS keeps trying; if it restarts first, the change is lost.")
        })
    }
    /// Resolve ffmpeg: configured path, then next to irisrs.exe (portable), then ./bin, then PATH.
    pub fn ffmpeg(&self) -> String { find_ffmpeg(&self.cfg.read().unwrap().get("ffmpeg").s("")) }
    /// <folder>/<camera>/<YYYY-MM-DD>/ for recordings, snapshots and alerts.
    pub fn cam_dir(&self, folder: &str, cam: &str, ts: i64) -> PathBuf {
        let p = self.folder(folder).join(cam).join(util::fmt_date(ts));
        let _ = std::fs::create_dir_all(&p); p
    }
    pub fn log(&self, level: i64, src: &str, msg: &str) { crate::db::log(&self.db, level, src, msg) }
    pub fn profile(&self) -> i64 { self.cfg.read().unwrap().get("profile").i(1) }
    pub fn shield(&self) -> bool { self.cfg.read().unwrap().get("shield").b(true) }
    pub fn live_dir(&self) -> PathBuf { self.data.join("live") }
    /// Recordings root (chosen in Settings, default C:\irisrs_recordings).
    pub fn recordings_root(&self) -> PathBuf { let r = self.cfg.read().unwrap().get("recordings_root").s(""); PathBuf::from(if r.trim().is_empty() { crate::config::default_recordings_root() } else { r }) }
    /// Path of a storage area: its own path if set, otherwise a sub-folder of the recordings root.
    pub fn folder(&self, name: &str) -> PathBuf {
        let set = self.cfg.read().unwrap().get("storage").get(name).get("path").s("");
        let p = if set.trim().is_empty() { let sub = crate::config::storage_subdir(name); if sub.is_empty() { self.recordings_root() } else { self.recordings_root().join(sub) } } else { PathBuf::from(set) };
        let _ = std::fs::create_dir_all(&p); p
    }
    /// All storage-area paths except `name` (to skip nested folders when scanning).
    pub fn other_folders(&self, name: &str) -> Vec<PathBuf> {
        let keys = self.cfg.read().unwrap().get("storage").keys();
        keys.into_iter().filter(|k| k != name).map(|k| self.folder(&k)).collect()
    }
    /// Is the camera active under the current (or overridden) profile and not paused?
    pub fn cam_active(&self, short: &str) -> bool {
        let (Some(c), Some(st)) = (self.cam_cfg(short), self.cam(short)) else { return false };
        if !c.get("enabled").b(true) || st.paused_until.load(Ordering::Relaxed) > util::now() { return false }
        let ov = st.override_profile.load(Ordering::Relaxed);
        let p = if ov > 0 { ov } else { self.profile() };
        if p == 0 { return false }
        let ps = c.get("profiles").arr();
        ps.is_empty() || ps.iter().any(|x| x.i(-1) == p)
    }
    pub fn uptime(&self) -> i64 { util::now() - self.started }
}

pub fn ffmpeg_exe() -> &'static str { if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" } }
pub fn find_ffmpeg(configured: &str) -> String {
    if !configured.is_empty() && configured != "ffmpeg" && std::path::Path::new(configured).exists() { return configured.to_string() }
    let exe = util::exe_dir();
    for c in [exe.join(ffmpeg_exe()), exe.join("bin").join(ffmpeg_exe()), exe.join("..").join("..").join(ffmpeg_exe()), PathBuf::from(ffmpeg_exe()), PathBuf::from("bin").join(ffmpeg_exe())] {
        if c.is_file() { return c.to_string_lossy().to_string() }
    }
    if !configured.is_empty() { configured.to_string() } else { "ffmpeg".into() }
}
pub fn ffmpeg_works(path: &str) -> bool {
    std::process::Command::new(path).arg("-version").stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status().map(|s| s.success()).unwrap_or(false)
}

#[cfg(test)]
impl App {
    /// An App with default settings that keeps everything in its own temporary folder.
    pub fn for_test() -> (Arc<App>, PathBuf) {
        let d = std::env::temp_dir().join(format!("irisrs_apptest_{}", util::rand_hex(6)));
        std::fs::create_dir_all(&d).unwrap();
        let mut cfg = Json::parse(crate::config::DEFAULT).unwrap(); crate::config::migrate(&mut cfg);
        cfg.set("recordings_root", d.join("rec").to_string_lossy().to_string());
        (Arc::new(App { cfg: CfgCell::new(cfg), cfg_path: d.join("irisrs.json"), db: Db::open(d.join("db")), data: d.clone(), cams: Default::default(), sessions: Default::default(),
            client: Client { curl: "curl".into() }, started: util::now(), unsaved: false.into(), hold_profile: 0.into() }), d)
    }
}
