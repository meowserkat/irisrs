//! Configuration: a single JSON document (import/export settings = copy this file).
use crate::json::Json;
use std::path::Path;

pub const DEFAULT: &str = r#"{
  "system_name": "Unnamed",
  "tz_auto": true,
  "tz_offset_minutes": -300,
  "data_dir": "data",
  "ffmpeg": "ffmpeg",
  "curl": "curl",
  "ffmpeg_auto_download": true,
  "recording": { "chunk_minutes": 15, "folder_layout": "camera/date", "mode": "continuous", "cleanup_days": 30, "pre_event_s": 4, "post_event_s": 0, "audio": true, "manual_minutes": 5, "redundant": true },
  "web": { "bind": "0.0.0.0", "port": 8081, "lan_no_auth": false, "realm": "IrisRS", "public_url": "", "https": true, "http_redirect": true },
  "users": [ { "name": "admin", "password": "admin", "role": "admin", "admin": true, "lan_only": false, "cameras": "*" } ],
  "storage": {
    "new":     { "path": "", "max_gb": 0,  "max_age_days": 0,  "on_full": "move:stored" },
    "stored":  { "path": "", "max_gb": 0,  "max_age_days": 30, "on_full": "delete" },
    "alerts":  { "path": "", "max_gb": 5,  "max_age_days": 30, "on_full": "delete" },
    "exports": { "path": "", "max_gb": 20, "max_age_days": 0,  "on_full": "delete" },
    "evidence":{ "path": "", "max_gb": 0,  "max_age_days": 0,  "on_full": "delete" }
  },
  "ai": {
    "provider": "codeproject",
    "url": "http://127.0.0.1:32168",
    "token": "",
    "regions": "us",
    "mmc": true,
    "min_confidence": 0.5,
    "vehicle_color_fallback": true,
    "embedding_url": ""
  },
  "lpr": { "dedupe_seconds": 60, "fuzzy_merge": 1, "save_images": true },
  "lpv": { "enabled": true, "token": "", "accept_updates": true, "trigger": true },
  "shield": true,
  "profile": 1,
  "profile_names": ["Inactive","Default","Away","Night","Vacation","Profile 5","Profile 6","Profile 7"],
  "schedule": { "enabled": false, "rules": [ { "days": [1,2,3,4,5], "start": "08:00", "end": "17:00", "profile": 2 } ] },
  "location": { "lat": 0, "lon": 0 },
  "groups": { "All cameras": "*" },
  "mqtt": { "host": "", "port": 1883, "user": "", "pass": "", "client_id": "irisrs", "topic_prefix": "irisrs" },
  "email": { "smtp_url": "smtps://smtp.example.com:465", "user": "", "pass": "", "from": "irisrs@example.com" },
  "macros": {},
  "alarms": { "label_rules": {}, "plate_lists": { "badplates": 1 }, "procedures": { "default": "Verify video, then acknowledge. Escalate if a threat is confirmed.", "hotlist": "Hotlist vehicle: verify the plate visually, note direction of travel, contact authorities if required." } },
  "live_audio": { "denoise": false },
  "motion_notify": { "email": false, "email_to": "", "popup": false, "window": false, "sound": true, "sound_file": "", "volume": 80, "cooldown_s": 120 },
  "timestamp": { "enabled": false, "live": true, "recordings": true, "show_name": false, "position": "top-left", "size": 4, "format": "%Y-%m-%d %H:%M:%S" },
  "camera_defaults": {
    "apply_quality": true,
    "recording": { "resolution": "max", "fps": 15, "keyframe_s": 2, "max_kbps": 0, "quality": 0, "codec": "h264" },
    "live": { "resolution": "640x360", "fps": 7, "keyframe_s": 2, "max_kbps": 0, "quality": 0 },
    "record_mode": "inherit", "motion": true, "ai": false, "lpr": false, "group": ""
  },
  "recordings_root": "",
  "storage_mirror": "",
  "rtmp_layouts": [],
  "exports_keep_hours": 12,
  "time": { "source": "system", "servers": "pool.ntp.org, time.windows.com", "sync_minutes": 15, "server_enabled": false, "server_bind": "0.0.0.0", "server_port": 123 },
  "disk_guard": { "enabled": true, "min_free_pct": 10 },
  "federation": [],
  "maps": [],
  "layouts": [],
  "cameras": [],
  "action_sets": {
    "log-alert": { "conditions": {}, "actions": [ { "type": "file", "path": "data/alerts.log", "text": "&TIME &CAM &MEMO\n" } ] }
  }
}"#;

/// Template every camera is filled from (new cameras and upgrades).
pub const CAMERA_TEMPLATE: &str = r#"{
      "short": "",
      "name": "",
      "description": "",
      "logical_id": "",
      "host": "",
      "http_port": 80,
      "https": false,
      "onvif_user": "",
      "onvif_pass": "",
      "onvif_url": "",
      "identity": {},
      "streams": [],
      "video": { "live_fps": 4 },
      "color": { "brightness": 0, "contrast": 100, "saturation": 100, "sharpness": 0, "grayscale": false, "apply_to_recording": false },
      "hardware": { "rotation": 0, "tamper": false, "tamper_min_s": 20, "dark_alarm": false, "dark_level": 12, "storage_alarm": false, "tamper_priority": 2 },
      "enabled": true,
      "url": "",
      "sub_url": "",
      "analysis": { "fps": 5, "width": 320, "height": 180 },
      "record": { "inherit": false, "mode": "continuous", "break_s": 10, "chunk_minutes": 0, "encode": "copy", "folder": "new", "alert_images": true, "audio": true, "redundant": true, "cleanup_days": 0, "pre_event_s": 0, "post_event_s": 0, "manual_minutes": 5 },
      "motion": { "enabled": true, "sensitivity": 60, "min_object_pct": 1.0, "make_ms": 500, "zones": [ { "name": "A", "rects": [[0,0,1,1]] } ], "zone_logic": "" },
      "trigger": { "break_s": 10, "retrigger": true },
      "ai": { "enabled": false, "objects": true, "lpr": false, "confirm": "", "cancel": "", "min_confidence": 0.5, "images": 3, "interval_ms": 750, "lpr_whole_image": false },
      "ptz": { "type": "none", "url": "", "user": "", "pass": "", "profile_token": "", "commands": {} },
      "profiles": [1,2,3,4,5,6,7],
      "watchdog": { "timeout_s": 15, "restart": true },
      "on_trigger": [],
      "on_alert": [],
      "on_plate": [],
      "on_reset": [],
      "alarm_priority": 0,
      "privacy": { "mode": "black", "rects": [] },
      "timestamp": { "inherit": true },
      "motion_notify": { "inherit": true },
      "rtmp": { "enabled": false, "server": "", "stream_key": "", "stream": "main", "encode": false, "kbps": 3000, "audio": true },
      "neighbors": [],
      "location": { "lat": 0, "lon": 0 }
    }"#;
pub fn camera_template() -> Json { Json::parse(CAMERA_TEMPLATE).unwrap() }

/// Default root for recordings when none is chosen: C:\irisrs_recordings on Windows,
/// ./irisrs_recordings elsewhere.
pub fn default_recordings_root() -> String { if cfg!(windows) { "C:\\irisrs_recordings".into() } else { "irisrs_recordings".into() } }
/// Sub-folder (under the recordings root) used for each storage area when its path is blank.
/// Recordings ("new") go straight into the root: <root>\<camera>\<YYYY-MM-DD>\…
pub fn storage_subdir(name: &str) -> &'static str { match name { "new" => "", "stored" => "_long-term", "alerts" => "_snapshots", "exports" => "_exports", "evidence" => "_evidence", _ => "_other" } }

/// Keys whose contents belong to the user: never inject default entries into them.
const USER_MAPS: &[&str] = &["groups", "action_sets", "macros", "commands", "label_rules", "plate_lists", "procedures", "headers"];

/// Add every key that exists in `def` but not in `dst` (recursively for objects). Never overwrites.
fn merge_missing(dst: &mut Json, def: &Json, path: &str, added: &mut Vec<String>) {
    let (Json::Obj(d), Json::Obj(m)) = (dst, def) else { return };
    for (k, v) in m {
        let p = if path.is_empty() { k.clone() } else { format!("{path}.{k}") };
        match d.get_mut(k) {
            None => { d.insert(k.clone(), v.clone()); added.push(p); }
            Some(existing) => if matches!(existing, Json::Obj(_)) && matches!(v, Json::Obj(_)) && !USER_MAPS.contains(&k.as_str()) { merge_missing(existing, v, &p, added) },
        }
    }
}

/// Upgrade an older configuration in place: add new settings with their defaults (globally and
/// per camera) while keeping every existing value. Returns the list of added setting paths.
pub fn migrate(cfg: &mut Json) -> Vec<String> {
    let def = Json::parse(DEFAULT).unwrap();
    let mut added = vec![];
    let cam_tpl = camera_template();
    let mut top = def.clone();
    if let Json::Obj(m) = &mut top { m.remove("cameras"); m.remove("users"); }
    // a brand-new install has these; an upgraded one keeps whatever the user had
    if !cfg.get("groups").is_null() { if let Json::Obj(m) = &mut top { m.remove("groups"); } }
    if !cfg.get("action_sets").is_null() { if let Json::Obj(m) = &mut top { m.remove("action_sets"); } }
    merge_missing(cfg, &top, "", &mut added);
    // the built-in demo test-pattern camera was removed in 0.0.11: drop it from older installs
    if !cfg.get("demo_removed").b(false) {
        if let Json::Obj(m) = cfg {
            if let Some(Json::Arr(cams)) = m.get_mut("cameras") { let n = cams.len(); cams.retain(|c| !(c.get("short").s("") == "demo" && c.get("url").s("").starts_with("lavfi:testsrc"))); if cams.len() != n { added.push("removed demo camera".into()); } }
            if let Some(Json::Obj(g)) = m.get_mut("groups") { if g.get("Demo/Test patterns").map(|v| v.s("") == "demo").unwrap_or(false) { g.remove("Demo/Test patterns"); } }
        }
        cfg.set("demo_removed", true);
    }
    if let Json::Obj(m) = cfg {
        if let Some(Json::Arr(cams)) = m.get_mut("cameras") {
            for c in cams.iter_mut() {
                let short = c.get("short").s("?");
                let mut tpl = cam_tpl.clone();
                if let Json::Obj(t) = &mut tpl { for k in ["short", "name", "url", "on_alert"] { t.remove(k); } }
                merge_missing(c, &tpl, &format!("cameras[{short}]"), &mut added);
            }
        }
    }
    cfg.set("config_version", crate::VERSION);
    added
}

/// The settings file's text; None only when there is no file yet.
fn read_file(path: &Path) -> std::io::Result<Option<String>> {
    match std::fs::read_to_string(path) { Ok(s) => Ok(Some(s)), Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None), Err(e) => Err(e) }
}

pub fn load(path: &Path) -> Json {
    match read_file(path) {
        Ok(Some(s)) => match Json::parse(&s) {
            Ok(mut c) => {
                let old_ver = c.get("config_version").s("0.0.1");
                let added = migrate(&mut c);
                if old_ver != crate::VERSION || !added.is_empty() {
                    // keep a copy of the pre-upgrade file, then write the upgraded one
                    let bak = path.with_file_name(format!("{}.v{}.bak", path.file_name().unwrap().to_string_lossy(), old_ver));
                    if !bak.exists() { let _ = std::fs::write(&bak, &s); }
                    let _ = save(path, &c);
                    let list = if added.is_empty() { String::new() } else if added.len() > 6 { format!(": {} … (+{} more)", added[..6].join(", "), added.len() - 6) } else { format!(": {}", added.join(", ")) };
                    eprintln!("{}", crate::util::console_line(0, "config", &format!("configuration upgraded {old_ver} -> {} (backup: {}); added {} new setting(s){list}", crate::VERSION, bak.display(), added.len())));
                }
                c
            }
            Err(e) => {
                // never silently replace a user's file: preserve it and refuse to overwrite it
                let broken = path.with_file_name(format!("{}.broken-{}", path.file_name().unwrap().to_string_lossy(), crate::util::fmt_file_time(crate::util::now())));
                let _ = std::fs::copy(path, &broken);
                eprintln!("ERROR: {} is not valid JSON ({e}).\nA copy was saved as {}. Fix the file (or delete it to start fresh) and start IrisRS again.", path.display(), broken.display());
                std::process::exit(2);
            }
        },
        Err(e) => {
            eprintln!("ERROR: cannot read {}: {e}\nThe file was left unchanged. Close programs that have it open, save it as UTF-8 text if it was edited, and start IrisRS again.", path.display());
            std::process::exit(2);
        }
        Ok(None) => { let mut d = Json::parse(DEFAULT).unwrap(); d.set("config_version", crate::VERSION); let _ = std::fs::write(path, d.pretty()); d }
    }
}

pub const REDACTED: &str = "********";

/// Build an export document. `secrets=false` replaces passwords/tokens with a placeholder.
pub fn export(cfg: &Json, secrets: bool) -> Json {
    let mut c = cfg.clone();
    if !secrets { redact(&mut c); }
    c.set("_export", Json::obj().with("software", "IrisRS").with("version", crate::VERSION).with("time", crate::util::fmt_time(crate::util::now()))
        .with("system", cfg.get("system_name").s("")).with("secrets_included", secrets));
    c
}
fn is_secret(k: &str) -> bool { let k = k.to_ascii_lowercase(); k == "pw" || k == "secret" || k == "stream_key" || k.ends_with("pass") || k.ends_with("password") || k.ends_with("token") && k != "profile_token" && k != "enc_token" }
/// Remove every secret: password/token fields become ******** and URL passwords are masked.
pub fn redact(j: &mut Json) {
    match j { Json::Obj(m) => for (k, v) in m.iter_mut() { if is_secret(k) && v.str().map(|s| !s.is_empty()).unwrap_or(false) { *v = Json::from(REDACTED) } else { redact(v) } },
        Json::Arr(a) => a.iter_mut().for_each(redact),
        Json::Str(s) => { if s.contains("://") && s.contains('@') { *s = crate::util::mask_creds(s) } }
        _ => {} }
}
/// Public: put current secrets back into data that came from the browser (see restore_secrets).
pub fn restore(imp: &mut Json, cur: &Json) { restore_secrets(imp, cur) }
/// After restore: a user whose password is still the placeholder (renamed, or not on this server).
/// Saving it would make ******** the real password.
pub fn check_passwords(cfg: &Json) -> Result<(), String> {
    match cfg.get("users").arr().iter().find(|u| u.get("password").str() == Some(REDACTED)) {
        Some(u) => Err(format!("user \"{}\" has no password here, only the placeholder {REDACTED}: enter a password for this user (needed after renaming a user, or when the file was exported without passwords)", u.get("name").s(""))),
        None => Ok(()),
    }
}
/// Any URL still masked gets `password` (e.g. the camera login) filled in.
pub fn fill_masked(j: &mut Json, password: &str) {
    match j { Json::Obj(m) => m.values_mut().for_each(|v| fill_masked(v, password)), Json::Arr(a) => a.iter_mut().for_each(|v| fill_masked(v, password)),
        Json::Str(s) => { if s.contains(":********@") { *s = crate::util::unmask_url(s, password) } } _ => {} }
}
/// Put back current secrets wherever the imported file has the placeholder (matched by path).
fn restore_secrets(imp: &mut Json, cur: &Json) {
    match (imp, cur) {
        (Json::Obj(m), Json::Obj(c)) => for (k, v) in m.iter_mut() {
            if v.str() == Some(REDACTED) { *v = c.get(k).cloned().unwrap_or(Json::from("")); }
            else if let (Some(sv), Some(cv)) = (v.str().filter(|x| x.contains(":********@")).map(String::from), c.get(k).and_then(|x| x.str()).and_then(crate::util::url_password)) { *v = Json::from(crate::util::unmask_url(&sv, &cv)); }
            else if let Some(cv) = c.get(k) { restore_secrets(v, cv) }
        },
        (Json::Arr(a), Json::Arr(c)) => for v in a.iter_mut() {
            // match array entries by their identity key (camera short / user name / layout name)
            let id = |x: &Json| [x.get("short"), x.get("name")].iter().find_map(|y| y.str().map(String::from));
            if let Some(i) = id(v) { if let Some(cv) = c.iter().find(|x| id(x).as_deref() == Some(i.as_str())) { restore_secrets(v, cv) } }
        },
        _ => {}
    }
}

/// Apply an imported configuration. mode "replace": the import becomes the configuration.
/// mode "merge": cameras / users / layouts / maps / federation are added or replaced by key,
/// groups / action_sets / macros merged by name, other sections overwritten when present.
pub fn import(current: &Json, incoming: &Json, mode: &str) -> Result<(Json, Vec<String>), String> {
    let mut imp = incoming.clone();
    if let Json::Obj(m) = &mut imp { m.remove("_export"); }
    if !matches!(imp, Json::Obj(_)) { return Err("not a configuration object".into()) }
    for c in imp.get("cameras").arr() { if c.get("short").s("").is_empty() { return Err("every camera needs a \"short\" name".into()) } }
    restore_secrets(&mut imp, current);
    check_passwords(&imp)?;
    let mut notes = vec![];
    let mut out = if mode == "merge" {
        let mut o = current.clone();
        for k in imp.keys() {
            let v = imp.get(&k).clone();
            match k.as_str() {
                "cameras" | "users" | "layouts" | "maps" | "federation" => {
                    let key = if k == "cameras" { "short" } else { "name" };
                    let mut list: Vec<Json> = o.get(&k).arr().to_vec();
                    for item in v.arr() {
                        let id = item.get(key).s("");
                        match list.iter().position(|x| x.get(key).s("") == id) { Some(p) => { list[p] = item.clone(); notes.push(format!("{k}: replaced {id}")) } None => { list.push(item.clone()); notes.push(format!("{k}: added {id}")) } }
                    }
                    o.set(&k, list);
                }
                "groups" | "action_sets" | "macros" => { let mut g = o.get(&k).clone(); for n in v.keys() { g.set(&n, v.get(&n).clone()); notes.push(format!("{k}: {n}")); } o.set(&k, g); }
                _ => { o.set(&k, v); }
            }
        }
        o
    } else { notes.push("configuration replaced".into()); imp };
    if out.get("users").arr().iter().all(|u| role_of(u) != Role::Admin) { return Err("import would leave no admin user; refused".into()) }
    let added = migrate(&mut out);
    if !added.is_empty() { notes.push(format!("{} newer setting(s) filled with defaults", added.len())); }
    Ok((out, notes))
}

/// Write a timestamped backup of the current config next to it; returns the file name.
pub fn backup(path: &Path, cfg: &Json, tag: &str) -> String {
    let stem = format!("{}.{}-{}", path.file_name().unwrap().to_string_lossy(), tag, crate::util::fmt_file_time(crate::util::now()));
    let mut name = format!("{stem}.bak"); let mut n = 2;
    while path.with_file_name(&name).exists() { name = format!("{stem}-{n}.bak"); n += 1; }
    let _ = std::fs::write(path.with_file_name(&name), cfg.pretty());
    name
}
pub fn list_backups(path: &Path) -> Vec<Json> {
    let base = path.file_name().unwrap().to_string_lossy().to_string();
    let dir = path.parent().filter(|p| !p.as_os_str().is_empty()).map(|p| p.to_path_buf()).unwrap_or_else(|| ".".into());
    let mut v: Vec<Json> = std::fs::read_dir(dir).into_iter().flatten().flatten().filter_map(|e| {
        let n = e.file_name().to_string_lossy().to_string();
        if !(n.starts_with(&format!("{base}.")) && (n.ends_with(".bak") || n.contains(".broken-"))) { return None }
        let m = e.metadata().ok()?; let t = m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs() as i64;
        Some(Json::obj().with("name", n).with("time", t).with("bytes", m.len()))
    }).collect();
    v.sort_by_key(|b| -b.get("time").i(0));
    v
}

/// What a user may do. Each role includes everything the one before it can.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Role {
    /// "View only": watch the cameras live (and the map).
    Viewer,
    /// "Review and download": live, plus playback, search, plates, alarms, cases and downloads.
    Reviewer,
    /// "Administrator": everything, including cameras, settings, users, logs and deleting.
    Admin,
}
impl Role {
    pub fn key(self) -> &'static str { match self { Role::Viewer => "viewer", Role::Reviewer => "reviewer", Role::Admin => "admin" } }
}
/// A user's role. Users saved before roles existed have only the "admin" switch: administrators
/// stay administrators and everyone else becomes "review and download", so they keep their access
/// to recordings.
pub fn role_of(u: &Json) -> Role {
    match u.get("role").s("").as_str() {
        "admin" => Role::Admin,
        "reviewer" => Role::Reviewer,
        "viewer" => Role::Viewer,
        "" => if u.get("admin").b(false) { Role::Admin } else { Role::Reviewer },
        _ => Role::Viewer, // a mistyped role gets the least access
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn only_a_missing_file_gives_defaults() {
        let p = std::env::temp_dir().join(format!("irisrs_cfgtest_{}.json", crate::util::rand_hex(6)));
        assert!(read_file(&p).unwrap().is_none());
        std::fs::write(&p, b"{\"system_name\":\"Caf\xe9\"}").unwrap();
        assert!(read_file(&p).is_err());
        let _ = std::fs::remove_file(&p);
    }
    #[test] fn placeholder_never_becomes_a_password() {
        let mut cur = Json::parse(DEFAULT).unwrap();
        cur.set("users", Json::parse(r#"[{"name":"admin","password":"x","role":"admin"},{"name":"bob","password":"secret","role":"viewer"}]"#).unwrap());
        let ex = export(&cur, false);
        assert!(import(&cur, &ex, "replace").is_ok()); // both users known: passwords put back
        for mode in ["replace", "merge"] { assert!(import(&Json::parse(DEFAULT).unwrap(), &ex, mode).unwrap_err().contains("bob")); }
    }
    #[test] fn export_import_roundtrip() {
        let mut cur = Json::parse(DEFAULT).unwrap(); migrate(&mut cur); cur.set("cameras", Json::Arr(vec![camera_template().with("short", "demo").with("name", "Demo").with("url", "x")]));
        let ex = export(&cur, false);
        assert_eq!(ex.get("users").arr()[0].get("password").s(""), REDACTED);
        let (back, _) = import(&cur, &ex, "replace").unwrap();
        assert_eq!(back.get("users").arr()[0].get("password").s(""), "admin");   // secret restored
        assert!(back.get("_export").is_null());
        let inc = Json::parse(r#"{"cameras":[{"short":"gate","name":"Gate","url":"rtsp://g"}],"groups":{"Yard":"gate"}}"#).unwrap();
        let (m, notes) = import(&cur, &inc, "merge").unwrap();
        assert_eq!(m.get("cameras").arr().len(), 2); assert!(!m.get("cameras").arr()[1].get("motion").is_null());
        assert_eq!(m.get("groups").get("Yard").s(""), "gate"); assert!(!notes.is_empty());
        assert!(import(&cur, &Json::parse(r#"{"users":[{"name":"x","admin":false}]}"#).unwrap(), "replace").is_err());
    }
    #[test] fn migrate_keeps_user_values() {
        // a minimal 0.0.1-style config with user changes
        let mut c = Json::parse(r#"{"system_name":"Home","web":{"port":9000},"groups":{"Outside":"front"},"action_sets":{"mine":{"actions":[]}},
            "cameras":[{"short":"front","name":"Front","url":"rtsp://x","record":{"mode":"triggered"},"on_alert":[]}]}"#).unwrap();
        let added = migrate(&mut c);
        assert!(!added.is_empty());
        assert_eq!(c.get("web").get("port").i(0), 9000);                 // kept
        assert_eq!(c.get("web").get("bind").s(""), "0.0.0.0");           // added
        assert!(c.get("groups").get("Demo/Test patterns").is_null());    // no demo group injected
        assert!(c.get("action_sets").get("log-alert").is_null());        // no default action injected
        let cam = &c.get("cameras").arr()[0];
        assert_eq!(cam.get("record").get("mode").s(""), "triggered");    // kept
        assert_eq!(cam.get("record").get("chunk_minutes").i(-1), 0);     // added
        assert!(!cam.get("privacy").is_null() && !cam.get("ai").is_null());
        assert_eq!(cam.get("url").s(""), "rtsp://x");
        assert!(cam.get("on_alert").arr().is_empty());
        assert!(c.get("users").is_null());                               // users never injected into an existing config
        assert_eq!(c.get("config_version").s(""), crate::VERSION);
        assert!(migrate(&mut c).is_empty());                              // idempotent
    }
}

pub fn save(path: &Path, cfg: &Json) -> std::io::Result<()> {
    // write a temporary file, flush it to disk, then swap it in: a crash or power cut can never
    // leave a half-written irisrs.json behind
    use std::io::Write;
    let tmp = path.with_extension("tmp");
    { let mut f = std::fs::File::create(&tmp)?; f.write_all(cfg.pretty().as_bytes())?; f.sync_all()?; }
    std::fs::rename(tmp, path)
}
