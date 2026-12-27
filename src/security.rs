//! Enterprise VMS features inspired by Genetec Security Center / Omnicast:
//! alarm management, bookmarks, audit trail, health monitoring, cases with chain of custody,
//! tamper-evident (signed) evidence export, privacy masking, hotlist import, statistics
//! (people/vehicle counting), visual-tracking neighbours, maps and federation.
use crate::json::Json;
use crate::state::App;
use crate::util;
use std::path::PathBuf;

// ---------------------------------------------------------------- alarms
/// Raise an alarm (priority 1 = highest .. 255). De-duplicates identical open alarms within 30 s.
pub fn raise_alarm(app: &App, cam: &str, priority: i64, title: &str, source: &str, alert_id: i64, image: &str) -> i64 {
    let now = util::now();
    if let Some(a) = app.db.alarms.query(|a| a.get("camera").s("") == cam && a.get("title").s("") == title && a.get("state").s("") == "active" && now - a.get("time").i(0) < 30, 1).pop() {
        app.db.alarms.update(a.get("id").i(0), |x| { x.set("count", x.get("count").i(1) + 1); x.set("last", now); });
        return a.get("id").i(0);
    }
    let cfg = app.cfg();
    let proc_ = cfg.get("alarms").get("procedures").get(source).s(&cfg.get("alarms").get("procedures").get("default").s(""));
    let id = app.db.alarms.insert(Json::obj().with("camera", cam).with("priority", priority).with("title", title).with("source", source).with("alert", alert_id)
        .with("image", image).with("state", "active").with("procedure", proc_).with("count", 1).with("history", Json::Arr(vec![Json::obj().with("time", now).with("state", "active").with("user", "system")])));
    app.log(3, cam, &format!("ALARM p{priority}: {title}"));
    id
}

/// Change alarm state: acknowledge | investigate | close | forward. Records who/when/comment.
pub fn alarm_action(app: &App, id: i64, action: &str, user: &str, comment: &str) -> Option<Json> {
    let state = match action { "ack" | "acknowledge" => "acknowledged", "investigate" => "investigating", "close" | "resolve" => "closed", "nack" | "reopen" => "active", "forward" => "forwarded", _ => return None };
    app.db.alarms.update(id, |a| {
        a.set("state", state);
        let mut h = a.get("history").clone();
        h.push(Json::obj().with("time", util::now()).with("state", state).with("user", user).with("comment", comment));
        a.set("history", h);
        if state == "acknowledged" { a.set("ack_by", user); a.set("ack_time", util::now()); }
    })
}

/// Should an alert/plate raise an alarm? Uses per-camera `alarm_priority` and global `alarms` rules.
pub fn alarm_for_alert(app: &App, cam_cfg: &Json, memo: &str, alert_id: i64, image: &str) {
    let p = cam_cfg.get("alarm_priority").i(0);
    let rules = app.cfg().get("alarms").get("label_rules").clone(); // {"person": 2, "car": 5}
    let mut best: Option<(i64, String)> = if p > 0 { Some((p, format!("Alert on {}", cam_cfg.get("name").s("")))) } else { None };
    for k in rules.keys() {
        if memo.to_lowercase().contains(&k.to_lowercase()) {
            let rp = rules.get(&k).i(100);
            if best.as_ref().map(|b| rp < b.0).unwrap_or(true) { best = Some((rp, format!("{k} detected on {}", cam_cfg.get("name").s("")))); }
        }
    }
    if let Some((p, t)) = best { raise_alarm(app, &cam_cfg.get("short").s(""), p, &t, "alert", alert_id, image); }
}
/// Hotlist hit (AutoVu style): plate on a list configured as an alarm list.
pub fn alarm_for_plate(app: &App, cam: &str, sighting: &Json) {
    let list = sighting.get("list").s("new");
    let lists = app.cfg().get("alarms").get("plate_lists").clone(); // {"badplates": 1, "stolen": 1}
    let p = lists.get(&list).i(if list == "badplates" { 1 } else { 0 });
    if p > 0 {
        let t = format!("Hotlist hit: {} ({}) {} {} {}", sighting.get("plate").s(""), list, sighting.get("color").s(""), sighting.get("make").s(""), sighting.get("model").s(""));
        raise_alarm(app, cam, p, t.trim(), "hotlist", sighting.get("alert").i(0), &sighting.get("image").s(""));
    }
}

// ---------------------------------------------------------------- audit trail
pub fn audit(app: &App, user: &str, ip: &str, action: &str, detail: &Json) {
    // commands are logged before the role check, so their size must be limited
    let action: String = action.chars().take(100).collect();
    let text = detail.dump();
    let detail = if text.len() > 4096 { Json::from(format!("{}… ({} bytes)", text.chars().take(1000).collect::<String>(), text.len())) } else { detail.clone() };
    app.db.audit.insert(Json::obj().with("user", user).with("ip", ip).with("action", action).with("detail", detail));
}

// ---------------------------------------------------------------- health monitoring
pub fn health_event(app: &App, cam: &str, kind: &str, msg: &str) {
    app.db.health.insert(Json::obj().with("camera", cam).with("kind", kind).with("msg", crate::util::mask_creds(msg)));
}
pub fn health_report(app: &App) -> Json {
    let now = util::now(); let day = now - 86400;
    let mut cams = vec![];
    for c in app.cfg().get("cameras").arr() {
        let s = c.get("short").s("");
        let st = app.cam(&s);
        let (online, fps, restarts, err) = st.as_ref().map(|x| { let t = x.status.lock().unwrap(); (t.online, t.fps, t.restarts, t.error.clone()) }).unwrap_or_default();
        let events = app.db.health.query(|h| h.get("camera").s("") == s && h.get("time").i(0) > day, 1000);
        let offline = events.iter().filter(|e| e.get("kind").s("") == "offline").count();
        let target = c.get("analysis").get("fps").f(5.0);
        let score = if !c.get("enabled").b(true) { -1.0 } else if !online { 0.0 } else { (100.0 - offline as f64 * 5.0 - if (fps as f64) < target * 0.6 { 20.0 } else { 0.0 }).max(0.0) };
        cams.push(Json::obj().with("camera", s.as_str()).with("online", online).with("fps", fps).with("restarts", restarts).with("last_error", err).with("offline_24h", offline).with("health", score)
            .with("last_frame_ok", online).with("recording", st.map(|x| x.recording.load(std::sync::atomic::Ordering::Relaxed)).unwrap_or(false)));
    }
    let disk = crate::services::folder_usage(app);
    Json::obj().with("cameras", cams).with("storage", disk).with("events", app.db.health.query(|_| true, 200).into_iter().map(|mut e| { let m = crate::util::mask_creds(&e.get("msg").s("")); e.set("msg", m); e }).collect::<Vec<_>>()).with("uptime", app.uptime())
        .with("open_alarms", app.db.alarms.query(|a| a.get("state").s("") != "closed", 10000).len())
}

// ---------------------------------------------------------------- statistics / counting
/// Count detections per hour per label (people counting, vehicle counting) and plates per hour.
pub fn stats(app: &App, cam: &str, start: i64, end: i64, bucket: i64) -> Json {
    let bucket = bucket.max(300);
    let mut m: std::collections::BTreeMap<i64, std::collections::BTreeMap<String, i64>> = Default::default();
    // count each alert's distinct labels once (an event), max count of label within one image as "count"
    let objs = app.db.objects.query(|o| (cam.is_empty() || o.get("camera").s("") == cam) && o.get("time").i(0) >= start && o.get("time").i(0) <= end, 1_000_000);
    let mut per_img: std::collections::HashMap<(String, String), i64> = Default::default();
    let mut img_time: std::collections::HashMap<String, i64> = Default::default();
    for o in &objs { *per_img.entry((o.get("image").s(""), o.get("label").s(""))).or_default() += 1; img_time.insert(o.get("image").s(""), o.get("time").i(0)); }
    let mut per_alert: std::collections::HashMap<(i64, String), (i64, i64)> = Default::default();
    for o in &objs {
        let k = (o.get("alert").i(-o.get("id").i(0)), o.get("label").s(""));
        let c = per_img[&(o.get("image").s(""), o.get("label").s(""))];
        let e = per_alert.entry(k).or_insert((0, o.get("time").i(0))); e.0 = e.0.max(c);
    }
    for ((_, label), (cnt, t)) in per_alert { *m.entry(t / bucket * bucket).or_default().entry(label).or_default() += cnt; }
    for p in app.db.plates.query(|p| (cam.is_empty() || p.get("camera").s("") == cam) && p.get("time").i(0) >= start && p.get("time").i(0) <= end, 1_000_000) {
        *m.entry(p.get("time").i(0) / bucket * bucket).or_default().entry("plates".into()).or_default() += 1;
    }
    let mut totals: std::collections::BTreeMap<String, i64> = Default::default();
    let rows: Vec<Json> = m.into_iter().map(|(t, ls)| { let mut o = Json::obj().with("time", t).with("label", util::fmt_time(t)); for (k, v) in ls { *totals.entry(k.clone()).or_default() += v; o.set(&k, v); } o }).collect();
    let mut tj = Json::obj(); for (k, v) in totals { tj.set(&k, v); }
    Json::obj().with("bucket_s", bucket).with("rows", rows).with("totals", tj)
}

// ---------------------------------------------------------------- cases & evidence
pub fn case_log(app: &App, case_id: i64, user: &str, action: &str, detail: &str) {
    app.db.cases.update(case_id, |c| {
        let mut h = c.get("custody").clone();
        h.push(Json::obj().with("time", util::now()).with("user", user).with("action", action).with("detail", detail));
        c.set("custody", h);
    });
}

/// Key that signs evidence packages. Keys made before 0.0.57 (evidence.key) did not come from a
/// secure random source on Windows, so they are only used to check packages signed back then.
fn server_key(app: &App) -> Result<Vec<u8>, String> {
    let p = app.db.dir.join("evidence-v2.key");
    match std::fs::read(&p) {
        Ok(k) if k.len() >= 32 => return Ok(k),
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(format!("cannot read the evidence key: {e}")),
        _ => {}
    }
    let k: Vec<u8> = util::rand_hex(64).into_bytes();
    std::fs::write(&p, &k).map_err(|e| format!("cannot save the evidence key: {e}"))?;
    Ok(k)
}
fn old_server_key(app: &App) -> Option<Vec<u8>> { std::fs::read(app.db.dir.join("evidence.key")).ok().filter(|k| k.len() >= 32) }

/// Export a case to a folder: copies media, writes manifest.json with SHA-256 of each file and an
/// HMAC-SHA256 signature over the manifest (tamper evidence), optional privacy blur on video.
pub fn export_case(app: &App, case_id: i64, user: &str, blur: bool) -> Result<Json, String> {
    let case = app.db.cases.get(case_id).ok_or("case not found")?;
    let dir = app.folder("evidence").join(format!("case{}_{}", case_id, util::fmt_file_time(util::now())));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let mut files = vec![];
    let mut add = |src: PathBuf, name: String, kind: &str, meta: Json| -> Result<(), String> {
        let dst = dir.join(&name);
        if blur && kind == "video" {
            let cam = meta.get("camera").s("");
            let vf = app.cam_cfg(&cam).map(|c| privacy_filter(&c, true)).unwrap_or_default();
            let vf = if vf.is_empty() { "null".to_string() } else { vf };
            let o = std::process::Command::new(app.ffmpeg()).args(["-v", "error", "-y", "-i"]).arg(&src).args(["-vf", &vf, "-c:v", "libx264", "-preset", "veryfast", "-pix_fmt", "yuv420p", "-c:a", "copy"]).arg(&dst).output().map_err(|e| e.to_string())?;
            if !o.status.success() { return Err(String::from_utf8_lossy(&o.stderr).into()) }
        } else { std::fs::copy(&src, &dst).map_err(|e| format!("{}: {e}", src.display()))?; }
        let data = std::fs::read(&dst).map_err(|e| e.to_string())?;
        files.push(Json::obj().with("file", name).with("kind", kind).with("bytes", data.len()).with("sha256", util::hex(&util::sha256(&data))).with("meta", meta));
        Ok(())
    };
    let (mut extra, mut missing) = (vec![], vec![]);
    for it in case.get("items").arr() {
        let (kind, id) = (it.get("kind").s(""), it.get("id").i(0));
        let found = match kind.as_str() {
            "clip" => app.db.clips.get(id).map(|c| (PathBuf::from(c.get("path").s("")), format!("clip{}_{}", id, c.get("file").s("")), if c.get("type").s("") == "snapshot" { "image" } else { "video" }, c)),
            "alert" => app.db.alerts.get(id).map(|a| (app.db.thumb_path(&a.get("image").s("")), format!("alert{}.jpg", id), "image", a)),
            "plate" => app.db.plates.get(id).map(|p| (app.db.thumb_path(&p.get("image").s("")), format!("plate{}_{}.jpg", id, p.get("plate").s("")), "image", p)),
            "bookmark" => { if let Some(b) = app.db.bookmarks.get(id) { extra.push(Json::obj().with("kind", "bookmark").with("meta", b)); continue } None }
            _ => continue,
        };
        match found {
            Some((src, name, k, meta)) if src.is_file() => add(src, name, k, meta)?,
            // one lost file must not block the rest of the evidence: list it in the manifest and the answer
            f => { missing.push(format!("{kind} #{id}")); extra.push(Json::obj().with("kind", kind.as_str()).with("id", id).with("missing", true).with("meta", f.map(|f| f.3).unwrap_or_default())); }
        }
    }
    drop(add);
    files.extend(extra);
    let manifest = Json::obj().with("system", app.cfg().get("system_name").s("")).with("software", format!("IrisRS {}", crate::VERSION))
        .with("case", case.clone()).with("exported_by", user).with("exported_at", util::fmt_time(util::now())).with("privacy_blur", blur).with("files", files);
    let body = manifest.dump();
    let sig = util::hex(&util::hmac_sha256(&server_key(app)?, body.as_bytes()));
    std::fs::write(dir.join("manifest.json"), &body).map_err(|e| e.to_string())?;
    std::fs::write(dir.join("manifest.sig"), &sig).map_err(|e| e.to_string())?;
    std::fs::write(dir.join("README.txt"), format!("Evidence package for case #{case_id} \"{}\".\nmanifest.json lists every file with its SHA-256 hash.\nmanifest.sig is an HMAC-SHA256 signature by the exporting IrisRS server; verify with the 'verify' command.\n", case.get("title").s(""))).ok();
    case_log(app, case_id, user, "export", &dir.to_string_lossy());
    Ok(Json::obj().with("folder", dir.to_string_lossy().to_string()).with("signature", sig).with("missing", missing))
}

/// Verify an exported package: every file hash + manifest signature.
pub fn verify_package(app: &App, folder: &str) -> Json {
    let dir = PathBuf::from(folder);
    let body = std::fs::read_to_string(dir.join("manifest.json")).unwrap_or_default();
    let sig = std::fs::read_to_string(dir.join("manifest.sig")).unwrap_or_default();
    let signed_by = |k: Vec<u8>| !body.is_empty() && util::hex(&util::hmac_sha256(&k, body.as_bytes())) == sig.trim();
    let new_ok = server_key(app).map(signed_by).unwrap_or(false);
    let old_ok = !new_ok && old_server_key(app).map(signed_by).unwrap_or(false);
    let sig_ok = new_ok || old_ok;
    let m = Json::parse(&body).unwrap_or_default();
    let mut bad = vec![];
    for f in m.get("files").arr() {
        if f.get("file").is_null() { continue }
        let ok = std::fs::read(dir.join(f.get("file").s(""))).map(|d| util::hex(&util::sha256(&d)) == f.get("sha256").s("")).unwrap_or(false);
        if !ok { bad.push(f.get("file").s("")); }
    }
    Json::obj().with("signature_valid", sig_ok).with("signed_with_old_key", old_ok).with("files_checked", m.get("files").arr().len()).with("tampered_or_missing", bad.clone()).with("authentic", sig_ok && bad.is_empty())
}

// ---------------------------------------------------------------- privacy masking
/// ffmpeg filter that masks privacy regions (rects 0..1). `blur` = pixelate/blur instead of black boxes.
/// Date & time stamp burned into the picture (ffmpeg drawtext), for the live view or recordings.
pub fn timestamp_filter(cam: &Json, for_recording: bool) -> String {
    let t = cam.get("timestamp");
    if !t.get("enabled").b(false) || !t.get(if for_recording { "recordings" } else { "live" }).b(true) { return String::new() }
    // strftime format: ':' must be escaped twice inside the drawtext expansion; drop characters that would break the filter
    let fmt: String = t.get("format").s("%Y-%m-%d %H:%M:%S").chars().filter(|c| !"'\\{}".contains(*c)).collect();
    let fmt = fmt.replace(':', "\\\\\\:");
    let name: String = if t.get("show_name").b(false) { cam.get("name").s(&cam.get("short").s("")).chars().filter(|c| !"':\\%{}".contains(*c)).collect() } else { String::new() };
    let text = if name.is_empty() { format!("%{{localtime\\:{fmt}}}") } else { format!("%{{localtime\\:{fmt}}}   {name}") };
    let size = t.get("size").f(4.0).clamp(1.0, 15.0);
    let (x, y) = match t.get("position").s("top-left").as_str() {
        "top-right" => ("w-tw-h/60", "h/60"), "bottom-left" => ("h/60", "h-th-h/60"), "bottom-right" => ("w-tw-h/60", "h-th-h/60"), "top-center" => ("(w-tw)/2", "h/60"), "bottom-center" => ("(w-tw)/2", "h-th-h/60"), _ => ("h/60", "h/60") };
    let font = timestamp_font().map(|f| format!(":fontfile='{}'", f.replace('\\', "/").replace(':', "\\:"))).unwrap_or_default();
    format!("drawtext=text='{text}':x={x}:y={y}:fontsize=h*{:.3}:fontcolor=white:box=1:boxcolor=black@0.55:boxborderw=4{font}", size / 100.0)
}
fn timestamp_font() -> Option<String> {
    let c: &[&str] = if cfg!(windows) { &["C:\\Windows\\Fonts\\consola.ttf", "C:\\Windows\\Fonts\\arial.ttf", "C:\\Windows\\Fonts\\segoeui.ttf"] }
        else { &["/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf", "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf", "/usr/share/fonts/opentype/inter/Inter-Regular.otf", "/System/Library/Fonts/Menlo.ttc"] };
    c.iter().find(|p| std::path::Path::new(p).exists()).map(|s| s.to_string())
}

pub fn privacy_filter(cam: &Json, force_blur: bool) -> String {
    let p = cam.get("privacy");
    let rects = p.get("rects").arr();
    if rects.is_empty() { return String::new() }
    let blur = force_blur || p.get("mode").s("black") == "blur";
    let mut parts = vec![];
    if blur {
        // split -> blur crop -> overlay, chained per rect
        let mut chain = String::from("null[v0]"); // NOTE: must be the last element of a chain (see image_chain)
        for (i, r) in rects.iter().enumerate() {
            let a = r.arr(); if a.len() < 4 { continue }
            let (x, y, w, h) = (a[0].f(0.0), a[1].f(0.0), a[2].f(0.1), a[3].f(0.1));
            chain += &format!(";[v{i}]split[b{i}][c{i}];[c{i}]crop=iw*{w}:ih*{h}:iw*{x}:ih*{y},boxblur=20:4[m{i}];[b{i}][m{i}]overlay=W*{x}:H*{y}[v{}]", i + 1);
        }
        return format!("{chain};[v{}]null", rects.len());
    }
    for r in rects { let a = r.arr(); if a.len() < 4 { continue }
        parts.push(format!("drawbox=x=iw*{}:y=ih*{}:w=iw*{}:h=ih*{}:color=black:t=fill", a[0].f(0.0), a[1].f(0.0), a[2].f(0.1), a[3].f(0.1))); }
    parts.join(",")
}

// ---------------------------------------------------------------- hotlist import
/// Import plates from CSV text: plate[,list[,name[,notes]]] (AutoVu-style hotlist).
pub fn import_hotlist(app: &App, csv: &str, default_list: &str) -> usize {
    let mut n = 0;
    for line in csv.lines() {
        let f: Vec<&str> = line.split(',').map(|s| s.trim().trim_matches('"')).collect();
        let plate = crate::lpr::normalize(f.first().copied().unwrap_or(""));
        if plate.len() < 2 || plate == "PLATE" { continue }
        let list = f.get(1).filter(|s| !s.is_empty()).copied().unwrap_or(default_list);
        let ex = app.db.known_plates.query(|k| k.get("plate").s("") == plate, 1).pop();
        let set = |k: &mut Json| { k.set("list", list); if let Some(v) = f.get(2) { k.set("name", *v); } if let Some(v) = f.get(3) { k.set("notes", *v); } };
        match ex { Some(k) => { app.db.known_plates.update(k.get("id").i(0), set); }
            None => { let mut k = Json::obj().with("plate", plate.as_str()).with("count", 0); set(&mut k); app.db.known_plates.insert(k); } }
        n += 1;
    }
    n
}

// ---------------------------------------------------------------- federation
/// Fetch camera list from federated IrisRS servers (Security Center Federation™ style).
pub fn federated_cameras(app: &App) -> Vec<Json> {
    // every open browser asks for the camera list every few seconds: ask the other servers at
    // most every 10 s instead of making each request wait for them
    static CACHE: std::sync::Mutex<Option<(std::time::Instant, String, Vec<Json>)>> = std::sync::Mutex::new(None);
    let fed = app.cfg().get("federation").clone();
    if fed.arr().is_empty() { return vec![] }
    let key = fed.dump();
    if let Some((t, k, v)) = &*CACHE.lock().unwrap() { if *k == key && t.elapsed().as_secs() < 10 { return v.clone() } }
    let out = federated_cameras_now(app, &fed);
    *CACHE.lock().unwrap() = Some((std::time::Instant::now(), key, out.clone()));
    out
}

fn federated_cameras_now(app: &App, fed: &Json) -> Vec<Json> {
    let mut out = vec![];
    for f in fed.arr() {
        let (name, url) = (f.get("name").s("remote"), f.get("url").s(""));
        if url.is_empty() { continue }
        let u = format!("{}/json", url.trim_end_matches('/'));
        let mut r = crate::http::ClientReq::new("POST", &u);
        r.headers.push(("Authorization".into(), format!("Basic {}", util::b64(format!("{}:{}", f.get("user").s(""), f.get("pass").s("")).as_bytes())))); r.timeout_s = 4;
        r.body = Some(Json::obj().with("cmd", "camlist").with("federated", false).dump().into_bytes());
        if let Ok((200, b)) = app.client.send(r) {
            for c in Json::parse(&String::from_utf8_lossy(&b)).unwrap_or_default().get("data").arr() {
                if !c.get("group").is_null() || !c.get("federated").is_null() { continue }
                let mut c = c.clone();
                let short = c.get("optionValue").s("");
                c.set("optionValue", format!("{name}:{short}")); c.set("optionDisplay", format!("[{name}] {}", c.get("optionDisplay").s(""))); c.set("federated", name.as_str());
                out.push(c);
            }
        }
    }
    out
}
pub fn federated_image(app: &App, server: &str, cam: &str) -> Option<Vec<u8>> {
    let f = app.cfg().get("federation").arr().iter().find(|f| f.get("name").s("") == server)?.clone();
    let u = format!("{}/image/{}", f.get("url").s("").trim_end_matches('/'), util::url_encode(cam));
    let mut r = crate::http::ClientReq::new("GET", &u);
    r.headers.push(("Authorization".into(), format!("Basic {}", util::b64(format!("{}:{}", f.get("user").s(""), f.get("pass").s("")).as_bytes())))); r.timeout_s = 5;
    match app.client.send(r) { Ok((200, b)) if b.len() > 100 => Some(b), _ => None }
}

/// Rotation (Hardware tab) as an ffmpeg filter, or "" for none.
pub fn rotate_filter(cam: &Json) -> String {
    match cam.get("hardware").get("rotation").i(0) { 90 => "transpose=1".into(), 180 => "hflip,vflip".into(), 270 => "transpose=2".into(), _ => String::new() }
}
/// Colour adjustment (Color tab): brightness -100..100, contrast/saturation 0..200 (100 = unchanged), sharpness 0..100.
pub fn color_filter(cam: &Json) -> String {
    let c = cam.get("color");
    let (b, ct, sa, sh) = (c.get("brightness").f(0.0), c.get("contrast").f(100.0), c.get("saturation").f(100.0), c.get("sharpness").f(0.0));
    let mut f = vec![];
    if b != 0.0 || ct != 100.0 || sa != 100.0 { f.push(format!("eq=brightness={:.2}:contrast={:.2}:saturation={:.2}", b / 100.0 * 0.5, ct / 100.0, sa / 100.0)); }
    if sh > 0.0 { f.push(format!("unsharp=5:5:{:.2}", sh / 100.0 * 1.5)); }
    if c.get("grayscale").b(false) { f.push("hue=s=0".into()); }
    f.join(",")
}
/// Full display/recording filter chain: rotate → colour → privacy masks.
pub fn image_chain(cam: &Json) -> String {
    [rotate_filter(cam), color_filter(cam), privacy_filter(cam, false), timestamp_filter(cam, false)].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(",")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn old_case_pictures_stay_and_a_lost_one_does_not_block_the_export() {
        let (app, d) = App::for_test();
        let old = |n: &str| { let i = app.db.save_thumb(b"jpeg", n); std::fs::File::options().write(true).open(app.db.thumb_path(&i)).unwrap().set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(400 * 86400)).unwrap(); i };
        let (used, marked, unused) = (old("alert_x"), old("bm_x"), old("alert_x"));
        app.db.bookmarks.insert(Json::obj().with("image", marked.as_str()));
        let al = app.db.alerts.insert(Json::obj().with("image", used.as_str()));
        let case = app.db.cases.insert(Json::obj().with("items", Json::Arr(vec![Json::obj().with("kind", "alert").with("id", al), Json::obj().with("kind", "clip").with("id", 99)])));
        crate::services::housekeeping(&app);
        assert!(app.db.thumb_path(&used).exists() && app.db.thumb_path(&marked).exists() && !app.db.thumb_path(&unused).exists());
        let r = export_case(&app, case, "u", false).unwrap();
        assert_eq!(r.get("missing").dump(), r#"["clip #99"]"#);
        let v = verify_package(&app, &r.get("folder").s(""));
        assert!(v.get("authentic").b(false), "{}", v.dump());
        drop(app); let _ = std::fs::remove_dir_all(d);
    }
}
