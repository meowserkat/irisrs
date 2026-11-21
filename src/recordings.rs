//! Recording search (date/time range + camera selection) and export of the results, either as
//! one continuous trimmed MP4 per camera or as the original chunks, packaged as a ZIP.
use crate::json::Json;
use crate::state::App;
use crate::util;
use std::path::PathBuf;
use std::sync::Arc;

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
    std::thread::spawn(move || {
        let r = run_export(&app2, id, start, end, &clips, &mode, &dir, &zip);
        let size = std::fs::metadata(&zip).map(|m| m.len()).unwrap_or(0);
        app2.db.clips.update(id, |c| match &r {
            Ok(n) => { c.set("status", "done"); c.set("progress", format!("{n} file(s)")); c.set("size", size); c.set("end", util::now()); }
            Err(e) => { c.set("status", "error"); c.set("error", e.as_str()); }
        });
        match r { Ok(_) => app2.log(0, "export", &format!("export {} finished", dir.display())), Err(e) => app2.log(2, "export", &e) }
    });
    Ok(app.db.clips.get(id).unwrap_or_default())
}

#[allow(clippy::too_many_arguments)]
fn run_export(app: &App, id: i64, start: i64, end: i64, clips: &[Json], mode: &str, dir: &PathBuf, zip: &PathBuf) -> Result<usize, String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    app.db.clips.update(id, |c| { c.set("status", "active"); });
    let mut cams: Vec<String> = clips.iter().map(|c| c.get("camera").s("")).collect(); cams.dedup();
    let mut outputs: Vec<(PathBuf, String)> = vec![];
    let mut manifest = String::from("camera,file,start,end,bytes,sha256\n");
    for (ci, cam) in cams.iter().enumerate() {
        app.db.clips.update(id, |c| { c.set("progress", format!("camera {}/{}: {}", ci + 1, cams.len(), cam)); });
        let mine: Vec<&Json> = clips.iter().filter(|c| c.get("camera").s("") == *cam).collect();
        if mode == "clips" {
            for c in mine {
                let src = PathBuf::from(c.get("path").s(""));
                let rel = format!("{}/{}/{}", cam, util::fmt_date(c.get("time").i(0)), src.file_name().unwrap().to_string_lossy());
                let dst = dir.join(&rel);
                let _ = std::fs::create_dir_all(dst.parent().unwrap());
                std::fs::copy(&src, &dst).map_err(|e| format!("{}: {e}", src.display()))?;
                outputs.push((dst, rel));
            }
        } else {
            // one continuous MP4 per camera, trimmed to the requested range, no re-encoding
            let list = dir.join(format!(".{cam}.txt"));
            let mut txt = String::from("ffconcat version 1.0\n");
            for c in &mine {
                let (cs, ce) = (c.get("time").i(0), c.get("end").i(0));
                // absolute path: relative entries would be resolved against the list file's folder
                let abs = std::path::absolute(c.get("path").s("")).map(|p| p.to_string_lossy().to_string()).unwrap_or(c.get("path").s(""));
                txt += &format!("file '{}'\n", abs.replace('\\', "/").replace('\'', "'\\''"));
                if start > cs { txt += &format!("inpoint {}\n", start - cs); }
                if end < ce { txt += &format!("outpoint {}\n", end - cs); }
            }
            std::fs::write(&list, txt).map_err(|e| e.to_string())?;
            let rel = format!("{}_{}_to_{}.mp4", cam, util::fmt_stamp(start.max(mine[0].get("time").i(0))), util::fmt_stamp(end.min(mine.last().unwrap().get("end").i(0))));
            let out = dir.join(&rel);
            let o = std::process::Command::new(app.ffmpeg()).args(["-v", "error", "-y", "-f", "concat", "-safe", "0", "-i"]).arg(&list)
                .args(["-map", "0:v:0", "-map", "0:a?", "-c", "copy", "-movflags", "+faststart"]).arg(&out).output().map_err(|e| format!("ffmpeg: {e}"))?;
            let _ = std::fs::remove_file(&list);
            if !o.status.success() { return Err(format!("{cam}: {}", String::from_utf8_lossy(&o.stderr).trim())) }
            outputs.push((out, rel));
        }
    }
    for (p, rel) in &outputs {
        let len = std::fs::metadata(p).map(|m| m.len()).unwrap_or(0);
        let hash = if len <= 512 << 20 { std::fs::read(p).map(|d| util::hex(&util::sha256(&d))).unwrap_or_default() } else { String::new() };
        manifest += &format!("{},{},{},{},{},{}\n", rel.split(['/', '_']).next().unwrap_or(""), rel, util::fmt_time(start), util::fmt_time(end), len, hash);
    }
    let mf = dir.join("manifest.csv");
    std::fs::write(&mf, manifest).map_err(|e| e.to_string())?;
    outputs.push((mf, "manifest.csv".into()));
    app.db.clips.update(id, |c| { c.set("progress", "creating ZIP"); });
    if let Err(e) = util::write_zip(zip, &outputs) {
        // too large for a ZIP: the files stay available in the export folder
        app.db.clips.update(id, |c| { c.set("path", dir.to_string_lossy().to_string()); c.set("note", e.to_string()); });
    }
    Ok(outputs.len())
}
