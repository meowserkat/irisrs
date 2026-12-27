//! Recording search (date/time range + camera selection) and export of the results, either as
//! one continuous trimmed MP4 per camera or as the original chunks, packaged as a ZIP.
use crate::json::Json;
use crate::state::App;
use crate::util;
use std::path::PathBuf;
use std::sync::Arc;

/// Running export jobs: cancel flag and the ffmpeg process (so Cancel can stop it at once).
struct Job { cancel: Arc<std::sync::atomic::AtomicBool>, child: Arc<std::sync::Mutex<Option<std::process::Child>>> }
static JOBS: std::sync::Mutex<Vec<(i64, Job)>> = std::sync::Mutex::new(Vec::new());

/// Stop a running export. Returns false if it isn't running.
pub fn cancel(id: i64) -> bool {
    let g = JOBS.lock().unwrap();
    let Some((_, j)) = g.iter().find(|x| x.0 == id) else { return false };
    j.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
    if let Some(c) = j.child.lock().unwrap().as_mut() { let _ = c.kill(); }
    true
}

/// Delete an export: stop it if running, remove its ZIP and folder, and its row.
pub fn delete(app: &App, id: i64) -> Result<(), String> {
    let Some(j) = app.db.clips.get(id) else { return Err("no such export".into()) };
    if j.get("type").s("") != "export" { return Err("not an export".into()) }
    cancel(id);
    let _ = std::fs::remove_file(j.get("path").s(""));
    let dir = j.get("export_dir").s(""); if !dir.is_empty() { let _ = std::fs::remove_dir_all(&dir); }
    let p = j.get("path").s(""); if std::path::Path::new(&p).is_dir() { let _ = std::fs::remove_dir_all(&p); }
    app.db.clips.delete(id);
    Ok(())
}

/// Remove finished/failed exports older than `exports_keep_hours` (0 = keep until deleted).
pub fn prune(app: &App) {
    let h = app.cfg().get("exports_keep_hours").i(12);
    if h <= 0 { return }
    let cutoff = util::now() - h * 3600;
    let old = app.db.clips.query(|c| c.get("type").s("") == "export" && !c.get("range_start").is_null() && c.get("status").s("") != "active" && c.get("status").s("") != "queued" && c.get("end").i(c.get("time").i(0)) < cutoff, 10_000);
    for j in &old { let _ = delete(app, j.get("id").i(0)); }
    if !old.is_empty() { app.log(0, "export", &format!("deleted {} export(s) older than {h} hour(s)", old.len())); }
}

fn clip_end(c: &Json, now: i64) -> i64 {
    if c.get("recording").b(false) { now } else { c.get("end").i(c.get("time").i(0) + c.get("duration").i(0)) }
}

/// Video chunks overlapping [start, end] for the selected cameras (empty = all), oldest first.
pub fn search(app: &App, start: i64, end: i64, cams: &[String]) -> Vec<Json> {
    let now = util::now();
    let mut v = app.db.clips.query(|c| {
        c.get("type").s("") == "video" && c.get("folder").s("") != "exports"
            && (cams.is_empty() || cams.contains(&c.get("camera").s("")))
            && c.get("time").i(0) <= end && clip_end(c, now) >= start
    }, 1_000_000);
    v.sort_by(|a, b| a.get("camera").s("").cmp(&b.get("camera").s("")).then(a.get("time").i(0).cmp(&b.get("time").i(0))));
    v.into_iter().map(|c| { let e = clip_end(&c, now); c.with("end", e).with("exists", true) })
        .filter(|c| std::path::Path::new(&c.get("path").s("")).exists()).collect()
}

pub fn summary(clips: &[Json], start: i64, end: i64) -> Json {
    let mut per: std::collections::BTreeMap<String, (i64, u64, i64)> = Default::default();
    for c in clips {
        let e = per.entry(c.get("camera").s("")).or_default();
        e.0 += 1; e.1 += c.get("size").i(0).max(0) as u64;
        e.2 += (c.get("end").i(0).min(end) - c.get("time").i(0).max(start)).max(0);
    }
    Json::Arr(per.into_iter().map(|(k, (n, b, s))| Json::obj().with("camera", k).with("chunks", n).with("bytes", b).with("seconds", s)).collect())
}

/// Start an export job; returns the job (a clips row of type "export").
pub fn export(app: &Arc<App>, start: i64, end: i64, cams: Vec<String>, mode: &str, user: &str) -> Result<Json, String> {
    if end <= start { return Err("end must be after start".into()) }
    let clips = search(app, start, end, &cams);
    if clips.is_empty() { return Err("no recordings in that range".into()) }
    let name = format!("export_{}_to_{}_{}", util::fmt_stamp(start), util::fmt_stamp(end), util::rand_hex(4));
    let dir = app.folder("exports").join(&name);
    let zip = app.folder("exports").join(format!("{name}.zip"));
    let id = app.db.clips.insert(Json::obj().with("camera", if cams.len() == 1 { cams[0].clone() } else { "multiple".into() }).with("file", format!("{name}.zip"))
        .with("path", zip.to_string_lossy().to_string()).with("folder", "exports").with("type", "export").with("status", "queued").with("progress", "")
        .with("range_start", start).with("range_end", end).with("cameras", cams.clone()).with("mode", mode).with("user", user).with("export_dir", dir.to_string_lossy().to_string()));
    let (app2, mode) = (app.clone(), mode.to_string());
    let job = Job { cancel: Arc::new(std::sync::atomic::AtomicBool::new(false)), child: Arc::new(std::sync::Mutex::new(None)) };
    let (cflag, cchild) = (job.cancel.clone(), job.child.clone());
    JOBS.lock().unwrap().push((id, job));
    std::thread::spawn(move || {
        let r = run_export(&app2, id, start, end, &clips, &mode, &dir, &zip, &cflag, &cchild);
        JOBS.lock().unwrap().retain(|x| x.0 != id);
        if cflag.load(std::sync::atomic::Ordering::Relaxed) {
            let _ = std::fs::remove_dir_all(&dir); let _ = std::fs::remove_file(&zip);
            app2.db.clips.update(id, |c| { c.set("status", "cancelled"); c.set("progress", ""); c.set("percent", Json::Null); c.set("end", util::now()); });
            app2.log(1, "export", &format!("export {id} cancelled")); return
        }
        let size = std::fs::metadata(&zip).map(|m| m.len()).unwrap_or(0);
        app2.db.clips.update(id, |c| match &r {
            Ok(n) => { c.set("status", "done"); c.set("progress", format!("{n} file(s)")); c.set("percent", 100); c.set("size", size); c.set("end", util::now()); }
            Err(e) => { c.set("status", "error"); c.set("error", e.as_str()); c.set("end", util::now()); }
        });
        match r { Ok(_) => app2.log(0, "export", &format!("export {} finished", dir.display())), Err(e) => app2.log(2, "export", &e) }
    });
    Ok(app.db.clips.get(id).unwrap_or_default())
}

#[allow(clippy::too_many_arguments)]
fn run_export(app: &App, id: i64, start: i64, end: i64, clips: &[Json], mode: &str, dir: &PathBuf, zip: &PathBuf,
              cancel: &std::sync::atomic::AtomicBool, child_slot: &std::sync::Mutex<Option<std::process::Child>>) -> Result<usize, String> {
    use std::sync::atomic::Ordering;
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    app.db.clips.update(id, |c| { c.set("status", "active"); c.set("percent", 0); });
    // progress = seconds of video done / seconds in the export (ZIP is the last 5 %)
    let total: f64 = clips.iter().map(|c| (c.get("end").i(0).min(end) - c.get("time").i(0).max(start)).max(1) as f64).sum::<f64>().max(1.0);
    let mut done_s = 0f64;
    let set_pct = |p: f64| { let p = (p * 95.0).clamp(0.0, 95.0).round() as i64; app.db.clips.update(id, |c| { c.set("percent", p); }); };
    let mut cams: Vec<String> = clips.iter().map(|c| c.get("camera").s("")).collect(); cams.dedup();
    let mut outputs: Vec<(PathBuf, String)> = vec![];
    let mut manifest = String::from("camera,file,start,end,bytes,sha256\n");
    // for player.html: each piece of video → camera, file, absolute start/end, offset inside the file
    let mut segs: Vec<Json> = vec![];
    let seg = |cam: &str, file: &str, s: i64, e: i64, off: i64| Json::obj().with("cam", cam).with("file", file).with("s", s).with("e", e).with("off", off);
    for (ci, cam) in cams.iter().enumerate() {
        app.db.clips.update(id, |c| { c.set("progress", format!("camera {}/{}: {}", ci + 1, cams.len(), cam)); });
        let mine: Vec<&Json> = clips.iter().filter(|c| c.get("camera").s("") == *cam).collect();
        if mode == "clips" {
            for c in mine {
                if cancel.load(Ordering::Relaxed) { return Err("cancelled".into()) }
                done_s += (c.get("end").i(0).min(end) - c.get("time").i(0).max(start)).max(1) as f64; set_pct(done_s / total);
                let src = PathBuf::from(c.get("path").s(""));
                let rel = format!("{}/{}/{}", cam, util::fmt_date(c.get("time").i(0)), src.file_name().unwrap().to_string_lossy());
                let dst = dir.join(&rel);
                let _ = std::fs::create_dir_all(dst.parent().unwrap());
                std::fs::copy(&src, &dst).map_err(|e| format!("{}: {e}", src.display()))?;
                segs.push(seg(cam, &rel, c.get("time").i(0), c.get("end").i(0), 0));
                outputs.push((dst, rel));
            }
        } else {
            // one continuous MP4 per camera, trimmed to the requested range, no re-encoding
            let list = dir.join(format!(".{cam}.txt"));
            let mut txt = String::from("ffconcat version 1.0\n");
            let mut off = 0i64; let mut pieces = vec![];
            for c in &mine {
                let (cs, ce) = (c.get("time").i(0), c.get("end").i(0));
                let (ps, pe) = (cs.max(start), ce.min(end)); pieces.push((ps, pe, off)); off += (pe - ps).max(0);
                // absolute path: relative entries would be resolved against the list file's folder
                let abs = std::path::absolute(c.get("path").s("")).map(|p| p.to_string_lossy().to_string()).unwrap_or(c.get("path").s(""));
                txt += &format!("file '{}'\n", abs.replace('\\', "/").replace('\'', "'\\''"));
                if start > cs { txt += &format!("inpoint {}\n", start - cs); }
                if end < ce { txt += &format!("outpoint {}\n", end - cs); }
                // the next recording started before this one stopped: leave out what both contain
                else if let Some(cut) = c.get("cut").num() { txt += &format!("outpoint {cut}\n"); }
            }
            std::fs::write(&list, txt).map_err(|e| e.to_string())?;
            let rel = format!("{}_{}_to_{}.mp4", cam, util::fmt_stamp(start.max(mine[0].get("time").i(0))), util::fmt_stamp(end.min(mine.last().unwrap().get("end").i(0))));
            let out = dir.join(&rel);
            let cam_s: f64 = mine.iter().map(|c| (c.get("end").i(0).min(end) - c.get("time").i(0).max(start)).max(1) as f64).sum();
            let mut ch = std::process::Command::new(app.ffmpeg()).args(["-v", "error", "-y", "-progress", "pipe:1", "-nostats", "-f", "concat", "-safe", "0", "-i"]).arg(&list)
                .args(["-map", "0:v:0", "-map", "0:a?", "-c", "copy", "-movflags", "+faststart"]).arg(&out)
                .stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn().map_err(|e| format!("ffmpeg: {e}"))?;
            let stdout = ch.stdout.take(); let stderr = ch.stderr.take();
            // read the errors at the same time: with nobody reading, ffmpeg stops as soon as the pipe is full
            let errors = std::thread::spawn(move || { let mut b = vec![]; if let Some(mut e) = stderr { use std::io::Read; let _ = e.read_to_end(&mut b); } String::from_utf8_lossy(&b).into_owned() });
            *child_slot.lock().unwrap() = Some(ch);
            // ffmpeg reports "out_time_us=…" as it goes
            if let Some(so) = stdout { use std::io::BufRead; for line in std::io::BufReader::new(so).lines().map_while(Result::ok) {
                if let Some(v) = line.strip_prefix("out_time_us=").or(line.strip_prefix("out_time_ms=")) { if let Ok(us) = v.trim().parse::<f64>() { set_pct((done_s + (us / 1e6).min(cam_s)) / total); } }
            } }
            let err = errors.join().unwrap_or_default();
            let status = child_slot.lock().unwrap().take().map(|mut c| c.wait());
            let _ = std::fs::remove_file(&list);
            if cancel.load(Ordering::Relaxed) { return Err("cancelled".into()) }
            if !status.map(|s| s.map(|s| s.success()).unwrap_or(false)).unwrap_or(false) { return Err(format!("{cam}: {}", err.trim().lines().last().unwrap_or("ffmpeg failed"))) }
            done_s += cam_s; set_pct(done_s / total);
            for (ps, pe, o) in pieces { segs.push(seg(cam, &rel, ps, pe, o)); }
            outputs.push((out, rel));
        }
    }
    app.db.clips.update(id, |c| { c.set("progress", "calculating SHA-256"); });
    for (p, rel) in &outputs {
        if cancel.load(Ordering::Relaxed) { return Err("cancelled".into()) }
        let len = std::fs::metadata(p).map(|m| m.len()).unwrap_or(0);
        let hash = std::fs::File::open(p).and_then(util::sha256_read).map(|h| util::hex(&h)).map_err(|e| format!("{}: {e}", p.display()))?;
        manifest += &format!("{},{},{},{},{},{}\n", rel.split(['/', '_']).next().unwrap_or(""), rel, util::fmt_time(start), util::fmt_time(end), len, hash);
    }
    let mf = dir.join("manifest.csv");
    std::fs::write(&mf, manifest).map_err(|e| e.to_string())?;
    outputs.push((mf, "manifest.csv".into()));
    // synchronized player: open player.html after extracting the ZIP
    let names = Json::Arr(cams.iter().map(|c| Json::obj().with("cam", c.as_str()).with("name", app.cam_cfg(c).map(|x| x.get("name").s(c)).unwrap_or(c.clone()))).collect());
    let data = Json::obj().with("start", start).with("end", end).with("tz", util::tz()).with("system", app.cfg().get("system_name").s("IrisRS")).with("cams", names).with("segs", Json::Arr(segs));
    let ph = dir.join("player.html");
    std::fs::write(&ph, include_str!("player.html").replace("/*DATA*/null", &data.dump().replace("</", "<\\/"))).map_err(|e| e.to_string())?;
    outputs.push((ph, "player.html".into()));
    if cancel.load(Ordering::Relaxed) { return Err("cancelled".into()) }
    app.db.clips.update(id, |c| { c.set("progress", "creating ZIP"); c.set("percent", 96); });
    if let Err(e) = util::write_zip(zip, &outputs) {
        // too large for a ZIP: the files stay available in the export folder
        app.db.clips.update(id, |c| { c.set("path", dir.to_string_lossy().to_string()); c.set("note", e.to_string()); });
    }
    Ok(outputs.len())
}
