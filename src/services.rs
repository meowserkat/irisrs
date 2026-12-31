//! Background services: profile scheduler, storage housekeeping (move/delete by size & age),
//! and DB compaction.
use crate::json::Json;
use crate::state::App;
use crate::util;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

pub fn start(app: Arc<App>) {
    let a = app.clone();
    std::thread::spawn(move || loop { scheduler_tick(&a); std::thread::sleep(Duration::from_secs(20)); });
    let a = app.clone();
    std::thread::spawn(move || loop { std::thread::sleep(Duration::from_secs(60)); housekeeping(&a); retry_saves(&a); });
    std::thread::spawn(move || loop { std::thread::sleep(Duration::from_secs(3600)); for t in [&app.db.clips, &app.db.alerts, &app.db.plates, &app.db.known_plates] { t.compact() } });
}

/// Settings and database rows that could not be saved (disk full, drive offline…): try again.
pub fn retry_saves(app: &App) {
    if app.unsaved.load(Ordering::Relaxed) && app.save_cfg().is_ok() { app.log(0, "config", "the settings are saved again"); }
    for (name, r) in app.db.catch_up() {
        match r { Ok(()) => app.log(0, "database", &format!("{name}: saved again, nothing is missing")), Err(e) => app.log(2, "database", &format!("{name}: changes cannot be saved and would be lost at a restart: {e}")) }
    }
}

/// Delete a recording's file. Already gone counts as deleted.
pub fn remove_video(path: &str) -> std::io::Result<()> {
    match std::fs::remove_file(path) { Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e), _ => Ok(()) }
}

fn hm(s: &str) -> i64 { let (h, m) = s.split_once(':').unwrap_or((s, "0")); h.parse::<i64>().unwrap_or(0) * 60 + m.parse::<i64>().unwrap_or(0) }

/// Profile in effect at `ts` according to schedule rules (None = no rule matches).
pub fn scheduled_profile(sched: &Json, ts: i64) -> Option<i64> {
    let (_, _, _, h, m, _, wd) = util::civil(ts);
    let mins = (h * 60 + m) as i64;
    for r in sched.get("rules").arr() {
        let days = r.get("days").arr();
        let (s, e) = (hm(&r.get("start").s("00:00")), hm(&r.get("end").s("24:00")));
        let day_ok = |d: u32| days.is_empty() || days.iter().any(|x| x.i(-1) == d as i64);
        let hit = if s <= e { day_ok(wd) && mins >= s && mins < e } else { (day_ok(wd) && mins >= s) || (day_ok((wd + 6) % 7) && mins < e) };
        if hit { return Some(r.get("profile").i(1)) }
    }
    sched.get("default_profile").num().map(|x| x as i64)
}

fn scheduler_tick(app: &App) {
    let cfg = app.cfg();
    if !cfg.get("schedule").get("enabled").b(false) || app.hold_profile.load(Ordering::Relaxed) > 0 { return }
    if let Some(p) = scheduled_profile(cfg.get("schedule"), util::now()) {
        if p != app.profile() {
            app.cfg.write().unwrap().set("profile", p); let _ = app.save_cfg();
            app.log(0, "schedule", &format!("profile changed to {p}"));
        }
    }
}

/// Per-camera rules: "automatic cleanup after N days" and pruning of event-only recording pieces.
pub fn camera_retention(app: &App) {
    let now = util::now();
    for raw in app.cfg().get("cameras").arr() {
        let short = raw.get("short").s("");
        let Some(cam) = app.cam_cfg(&short) else { continue };
        let days = cam.get("record").get("cleanup_days").i(0);
        let pre = cam.get("record").get("pre_event_s").i(0);
        let post = cam.get("trigger").get("break_s").i(10) + cam.get("record").get("post_event_s").i(0);
        for c in app.db.clips.query(|c| c.get("camera").s("") == short && c.get("type").s("") == "video" && !c.get("recording").b(false) && !c.get("protected").b(false), 1_000_000) {
            let (cs, ce) = (c.get("time").i(0), c.get("end").i(c.get("time").i(0)));
            let mut del = days > 0 && now - cs > days * 86400;
            if !del && c.get("prune_unless_event").b(false) && now - ce > pre + 120 {
                let near = app.db.alerts.query(|a| a.get("camera").s("") == short && { let at = a.get("time").i(0); let ae = a.get("end").i(at); ae + post >= cs && at - pre <= ce }, 1);
                if near.is_empty() { del = true } else { app.db.clips.update(c.get("id").i(0), |x| { x.set("prune_unless_event", false); x.set("kept_for_event", true); }); }
            }
            if del && remove_video(&c.get("path").s("")).is_ok() { app.db.clips.delete(c.get("id").i(0)); } // else: next minute
        }
    }
}

/// May the clean-up move or delete this file? When the storage folder is a link, or was swapped for one
/// (`real` is where it was when the clean-up started), only files in the list of recordings: another
/// Windows user could point the folder at files that aren't ours, and the service may delete anything.
fn may_clean(app: &App, dir: &std::path::Path, real: &std::path::Path, p: &std::path::Path, listed: bool) -> bool {
    listed || (util::find_link(dir, &app.recordings_root()).is_none() && util::real_path(p).starts_with(real))
}

pub fn housekeeping(app: &App) {
    camera_retention(app);
    crate::recordings::prune(app);
    disk_guard(app);
    let st = app.cfg().get("storage").clone();
    for name in st.keys() {
        let f = st.get(&name);
        if !matches!(f, Json::Obj(_)) { continue }
        let dir = app.folder(&name);
        let max_bytes = (f.get("max_gb").f(0.0) * 1e9) as u64;
        let max_age = f.get("max_age_days").f(0.0) * 86400.0;
        let action = f.get("on_full").s("delete");
        if !f.get("path").is_null() && f.get("path").str().is_none() { continue }
        let real = util::real_path(&dir);
        // recordings live in <folder>/<camera>/<date>/ — scan recursively
        let mut paths = vec![]; util::walk_files_skip(&dir, 3, &app.other_folders(&name), &mut paths);
        let mut files: Vec<(std::path::PathBuf, u64, i64)> = paths.into_iter().filter_map(|p| {
            let m = std::fs::metadata(&p).ok()?;
            let t = m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs() as i64;
            Some((p, m.len(), t))
        }).collect();
        files.sort_by_key(|f| f.2);
        let mut total: u64 = files.iter().map(|f| f.1).sum();
        let now = util::now();
        let (mut failed, mut why) = (0, String::new());
        for (p, sz, t) in files {
            let too_old = max_age > 0.0 && (now - t) as f64 > max_age;
            let too_big = max_bytes > 0 && total > max_bytes;
            if !too_old && !too_big { break }
            // never touch a clip that is currently recording
            let path_s = p.to_string_lossy().to_string();
            let clip = app.db.clips.query(|c| c.get("path").s("") == path_s, 1).pop();
            if clip.as_ref().map(|c| c.get("recording").b(false) || c.get("protected").b(false)).unwrap_or(false) { continue }
            if !may_clean(app, &dir, &real, &p, clip.is_some()) { failed += 1; why = "the folder is a link to another folder, so only files in the list of recordings are removed; choose the real folder in System settings".into(); continue }
            if let Some(dest) = action.strip_prefix("move:") {
                // keep the <camera>/<date>/ structure in the destination folder
                let rel = p.strip_prefix(&dir).map(|r| r.to_path_buf()).unwrap_or_else(|_| p.file_name().unwrap().into());
                let np = app.folder(dest).join(rel);
                if let Some(parent) = np.parent() { let _ = std::fs::create_dir_all(parent); }
                if std::fs::rename(&p, &np).is_err() {
                    if let Err(e) = std::fs::copy(&p, &np) { let _ = std::fs::remove_file(&np); failed += 1; why = e.to_string(); continue }
                    let _ = std::fs::remove_file(&p);
                }
                if let Some(c) = clip { app.db.clips.update(c.get("id").i(0), |c| { c.set("path", np.to_string_lossy().to_string()); c.set("folder", dest); }); }
            } else {
                if let Err(e) = remove_video(&path_s) { failed += 1; why = e.to_string(); continue }
                if let Some(c) = clip { app.db.clips.delete(c.get("id").i(0)); }
            }
            total = total.saturating_sub(sz);
        }
        if failed > 0 { app.log(2, "storage", &format!("{}: {failed} old file(s) could not be moved or deleted ({why})", dir.display())); }
        if util::find_link(&dir, &app.recordings_root()).is_none() { util::prune_empty_dirs(&dir); }
        for f in app.other_folders(&name) { let _ = std::fs::create_dir_all(f); }
    }
    // thumbnails older than the oldest alert retention, except pictures that cases and bookmarks use
    let mut used: std::collections::HashSet<String> = app.db.bookmarks.all().iter().map(|b| b.get("image").s("")).collect();
    for c in app.db.cases.all() { for i in c.get("items").arr() {
        let t = match i.get("kind").s("").as_str() { "alert" => &app.db.alerts, "plate" => &app.db.plates, _ => continue };
        if let Some(r) = t.get(i.get("id").i(0)) { used.insert(r.get("image").s("")); }
    } }
    let keep = st.get("alerts").get("max_age_days").f(30.0) * 86400.0;
    if keep > 0.0 { for e in std::fs::read_dir(app.db.dir.join("thumbs")).into_iter().flatten().flatten() {
        if used.contains(e.file_name().to_string_lossy().as_ref()) { continue }
        if let Ok(m) = e.metadata() { if let Ok(t) = m.modified() { if t.elapsed().map(|d| d.as_secs_f64() > keep).unwrap_or(false) { let _ = std::fs::remove_file(e.path()); } } }
    }}
}

/// Keep a minimum share of each recording drive free. When a drive holding Recordings or
/// Long-term storage drops below the limit, the oldest video on that drive is deleted (never a
/// chunk that is recording or protected) until the drive is back above the limit plus 1%.
pub fn disk_guard(app: &App) {
    let g = app.cfg().get("disk_guard").clone();
    if !g.get("enabled").b(true) { return }
    let pct = g.get("min_free_pct").f(10.0).clamp(1.0, 90.0);
    let folders: Vec<std::path::PathBuf> = ["new", "stored"].iter().map(|k| app.folder(k)).collect();
    // group the video folders by drive (same total size and free space = same drive)
    let mut drives: Vec<((u64, u64), Vec<std::path::PathBuf>)> = vec![];
    for f in &folders { if let Some(ds) = util::disk_space(f) { if let Some(d) = drives.iter_mut().find(|d| d.0 == ds) { d.1.push(f.clone()) } else { drives.push((ds, vec![f.clone()])) } } }
    for ((total, free), dirs) in drives {
        let target = (total as f64 * (pct + 1.0) / 100.0) as u64;
        if free as f64 >= total as f64 * pct / 100.0 { continue }
        let mut need = target.saturating_sub(free);
        let mut files: Vec<(std::path::PathBuf, u64, i64)> = vec![];
        let real: Vec<_> = dirs.iter().map(|d| (d, util::real_path(d))).collect();
        for d in &dirs { let mut p = vec![]; util::walk_files_skip(d, 3, &app.other_folders("new").into_iter().chain(app.other_folders("stored")).filter(|o| !dirs.contains(o)).collect::<Vec<_>>(), &mut p);
            for x in p { if x.extension().map(|e| e == "mp4").unwrap_or(false) { if let Ok(m) = std::fs::metadata(&x) { let t = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs() as i64).unwrap_or(0); files.push((x, m.len(), t)); } } } }
        files.sort_by_key(|f| f.2); files.dedup_by(|a, b| a.0 == b.0);
        let (mut n, mut freed) = (0, 0u64);
        for (p, sz, _) in files {
            if need == 0 { break }
            let ps = p.to_string_lossy().to_string();
            let clip = app.db.clips.query(|c| c.get("path").s("") == ps, 1).pop();
            if clip.as_ref().map(|c| c.get("recording").b(false) || c.get("protected").b(false)).unwrap_or(false) { continue }
            if !real.iter().any(|(d, r)| p.starts_with(d) && may_clean(app, d, r, &p, clip.is_some())) { continue }
            if std::fs::remove_file(&p).is_ok() { if let Some(c) = clip { app.db.clips.delete(c.get("id").i(0)); } need = need.saturating_sub(sz); freed += sz; n += 1; }
        }
        for d in &dirs { if util::find_link(d, &app.recordings_root()).is_none() { util::prune_empty_dirs(d); } }
        let drive = dirs[0].display().to_string();
        if n > 0 { app.log(1, "storage", &format!("drive of {drive} had less than {pct}% free: deleted the {n} oldest recording(s), {:.1} GB", freed as f64 / 1e9)); }
        else { app.log(2, "storage", &format!("drive of {drive} has less than {pct}% free and no recordings can be deleted (other files are filling it)")); }
    }
}

pub fn folder_usage(app: &App) -> Json {
    // counting every recording file takes a while on a full disk and the status bar asks every
    // few seconds: re-count at most every 60 s (storage settings changes re-count right away)
    static CACHE: std::sync::Mutex<Option<(std::time::Instant, String, Json)>> = std::sync::Mutex::new(None);
    let key = { let c = app.cfg(); format!("{}{}", c.get("storage").dump(), c.get("recordings_root").dump()) };
    if let Some((t, k, v)) = &*CACHE.lock().unwrap() { if *k == key && t.elapsed().as_secs() < 60 { return v.clone() } }
    let o = folder_usage_now(app);
    *CACHE.lock().unwrap() = Some((std::time::Instant::now(), key, o.clone()));
    o
}

/// Count files and bytes in every storage area now (no cache).
pub fn folder_usage_now(app: &App) -> Json {
    let mut o = Json::obj();
    let st = app.cfg().get("storage").clone();
    for name in st.keys() {
        let (mut n, mut b) = (0u64, 0u64);
        let mut ps = vec![]; util::walk_files_skip(&app.folder(&name), 3, &app.other_folders(&name), &mut ps);
        for p in ps { if let Ok(m) = std::fs::metadata(&p) { n += 1; b += m.len() } }
        o.set(&name, Json::obj().with("files", n).with("bytes", b).with("max_gb", st.get(&name).get("max_gb").f(0.0)));
    }
    o
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(windows)]
    #[test] fn cleanup_does_not_follow_a_link_to_other_files() {
        let (app, d) = App::for_test();
        let other = d.join("other"); std::fs::create_dir_all(other.join("sub/empty")).unwrap();
        let root = d.join("rec"); std::fs::create_dir_all(&root).unwrap();
        let link = root.join(crate::config::storage_subdir("stored"));
        assert!(std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(&link).arg(&other).output().unwrap().status.success());
        let old = |p: &std::path::Path| { std::fs::write(p, b"x").unwrap(); std::fs::File::options().write(true).open(p).unwrap().set_modified(std::time::SystemTime::now() - Duration::from_secs(90 * 86400)).unwrap(); };
        old(&other.join("private.mp4")); old(&other.join("sub/private.txt")); old(&other.join("clip.mp4"));
        // recordings of our own are still cleaned up when the owner uses a link on purpose
        app.db.clips.insert(Json::obj().with("camera", "cam").with("type", "video").with("path", link.join("clip.mp4").to_string_lossy().to_string()).with("end", 1));
        let real = app.folder("new").join("cam"); std::fs::create_dir_all(&real).unwrap();
        assert!(std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(real.join("link")).arg(&other).output().unwrap().status.success());
        housekeeping(&app);
        assert!(other.join("private.mp4").exists() && other.join("sub/private.txt").exists() && other.join("sub/empty").exists());
        assert!(!other.join("clip.mp4").exists());
        assert!(app.db.log.all().iter().any(|l| l.dump().contains("link to another folder")));
        std::fs::remove_dir(&link).unwrap(); std::fs::remove_dir(real.join("link")).unwrap();
        // the same file in a real folder is removed
        std::fs::create_dir(&link).unwrap(); old(&link.join("ours.mp4")); housekeeping(&app);
        assert!(!link.join("ours.mp4").exists());
        drop(app); let _ = std::fs::remove_dir_all(d);
    }
    #[test] fn a_failed_move_keeps_the_recording() {
        let (app, d) = App::for_test();
        std::fs::write(d.join("nas"), b"a file where the folder should be").unwrap();
        { let mut c = app.cfg.write().unwrap(); let mut s = c.get("storage").clone();
          let mut n = s.get("new").clone(); n.set("max_age_days", 1); n.set("on_full", "move:stored"); s.set("new", n);
          let mut t = s.get("stored").clone(); t.set("path", d.join("nas").to_string_lossy().to_string()); s.set("stored", t); c.set("storage", s); }
        let p = app.cam_dir("new", "cam", util::now()).join("cam_a.mp4"); std::fs::write(&p, b"video").unwrap();
        std::fs::File::options().write(true).open(&p).unwrap().set_modified(std::time::SystemTime::now() - Duration::from_secs(2 * 86400)).unwrap();
        let ps = p.to_string_lossy().to_string();
        let id = app.db.clips.insert(Json::obj().with("camera", "cam").with("type", "video").with("path", ps.as_str()).with("end", util::now()));
        housekeeping(&app);
        assert!(p.exists()); assert_eq!(app.db.clips.get(id).unwrap().get("path").s(""), ps);
        { let mut c = app.cfg.write().unwrap(); let mut s = c.get("storage").clone(); let mut t = s.get("stored").clone(); t.set("path", d.join("ok").to_string_lossy().to_string()); s.set("stored", t); c.set("storage", s); }
        housekeeping(&app);
        assert!(!p.exists() && std::path::Path::new(&app.db.clips.get(id).unwrap().get("path").s("")).exists());
        drop(app); let _ = std::fs::remove_dir_all(d);
    }
    #[test] fn sched() {
        let s = Json::parse(r#"{"rules":[{"days":[5],"start":"22:00","end":"06:00","profile":3},{"days":[],"start":"08:00","end":"17:00","profile":2}],"default_profile":1}"#).unwrap();
        assert_eq!(scheduled_profile(&s, util::from_civil(2026, 10, 30, 23, 0, 0)), Some(3)); // Fri 23:00
        assert_eq!(scheduled_profile(&s, util::from_civil(2026, 10, 31, 3, 0, 0)), Some(3));  // Sat 03:00 (overnight)
        assert_eq!(scheduled_profile(&s, util::from_civil(2026, 10, 31, 9, 0, 0)), Some(2));
        assert_eq!(scheduled_profile(&s, util::from_civil(2026, 10, 31, 18, 0, 0)), Some(1));
    }
}
