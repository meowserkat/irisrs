//! Per-camera worker: ingest via ffmpeg (RTSP/HTTP/MJPEG/file/lavfi), motion sensing,
//! triggers, AI confirmation + object/plate logging, recording (continuous / triggered /
//! manual), snapshots and watchdog restarts.
use crate::actions::{self, Ctx};
use crate::json::Json;
use crate::motion::MotionDetector;
use crate::state::{App, CamCmd, CamState};
use crate::util;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::Ordering;
use std::sync::mpsc::{channel, RecvTimeoutError};
use std::sync::Arc;
use std::time::Duration;

fn enc(s: &str) -> String { s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { (b as char).to_string() } else { format!("%{:02X}", b) }).collect() }

/// Resolve (main, analysis) stream URLs. `type: "axis"` builds VAPIX RTSP URLs from host/user/pass.
pub fn stream_urls(cfg: &Json) -> (String, String) {
    let url = cfg.get("url").s(""); let sub = cfg.get("sub_url").s("");
    if cfg.get("type").s("") == "axis" && url.is_empty() {
        let host = cfg.get("host").s("192.168.0.90");
        let cred = if cfg.get("user").s("").is_empty() { String::new() } else { format!("{}:{}@", enc(&cfg.get("user").s("")), enc(&cfg.get("pass").s(""))) };
        let port = cfg.get("rtsp_port").i(554);
        let ch = cfg.get("channel").i(1);
        // Axis sends sound only when asked: record it with the recording stream when "Record audio" is on
        let mp = cfg.get("main_params").s("videocodec=h264");
        let mp = if cfg.get("record").get("audio").b(true) && !mp.contains("audio=") { format!("{mp}&audio=1") } else { mp };
        let main = format!("rtsp://{cred}{host}:{port}/axis-media/media.amp?camera={ch}&{mp}");
        // the live stream is recorded when the recording stream fails: ask for sound there too
        let sp = cfg.get("sub_params").s("videocodec=h264&resolution=640x360&fps=10");
        let sp = if cfg.get("record").get("audio").b(true) && !sp.contains("audio=") { format!("{sp}&audio=1") } else { sp };
        let s2 = format!("rtsp://{cred}{host}:{port}/axis-media/media.amp?camera={ch}&{sp}");
        return (main, if sub.is_empty() { s2 } else { sub });
    }
    let s2 = if sub.is_empty() { url.clone() } else { sub };
    (url, s2)
}

pub fn input_args(url: &str) -> Vec<String> {
    let mut a: Vec<String> = vec![];
    if let Some(spec) = url.strip_prefix("lavfi:") { a.extend(["-re", "-f", "lavfi", "-i", spec].map(String::from)); }
    else if url.starts_with("rtsp") { a.extend(["-rtsp_transport", "tcp", "-timeout", "10000000", "-i", url].map(String::from)); }
    else if url.contains("://") { a.extend(["-i", url].map(String::from)); }
    else { a.extend(["-re", "-stream_loop", "-1", "-i", url].map(String::from)); } // local file: loop in real time (testing)
    a
}

/// `opened_ms`: when the first video arrived (0 = not known)
struct Rec { child: Child, clip_id: i64, start: i64, opened_ms: i64, path: PathBuf, err: Arc<std::sync::Mutex<String>> }

/// A file name that isn't taken: when the clocks go back, the same local time comes twice.
fn free_name(dir: &std::path::Path, stem: &str, ext: &str) -> String {
    let mut name = format!("{stem}.{ext}"); let mut n = 2;
    while dir.join(&name).exists() { name = format!("{stem}_{n}.{ext}"); n += 1; }
    name
}

fn start_rec(app: &App, cfg: &Json, reason: &str, use_sub: bool) -> Option<Rec> {
    let short = cfg.get("short").s("cam");
    let r = cfg.get("record");
    let folder = r.get("folder").s("new");
    let start = util::now();
    let dir = app.cam_dir(&folder, &short, start);
    let file = free_name(&dir, &format!("{}_{}", short, util::fmt_stamp(start)), "mp4");
    let path = dir.join(&file);
    let (main, sub) = stream_urls(cfg);
    let url = if use_sub { sub } else { main };
    let mut args: Vec<String> = ["-hide_banner", "-loglevel", "error", "-y"].map(String::from).to_vec();
    args.extend(input_args(&url));
    // rotation / colour (if "apply to recordings") / privacy masks force a re-encode
    let mut parts = vec![crate::security::rotate_filter(cfg)];
    if cfg.get("color").get("apply_to_recording").b(false) { parts.push(crate::security::color_filter(cfg)); }
    parts.push(crate::security::privacy_filter(cfg, false));
    parts.push(crate::security::timestamp_filter(cfg, true));
    let pf = parts.into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(",");
    if url.starts_with("lavfi:") || r.get("encode").s("copy") != "copy" || !pf.is_empty() {
        if !pf.is_empty() { args.extend(["-vf".to_string(), pf.clone()]); }
        let enc = r.get("encode").s("libx264");
        let enc = if enc == "copy" { "libx264".to_string() } else { enc };
        args.extend(["-map", "0:v:0", "-c:v", &enc, "-preset", "veryfast", "-pix_fmt", "yuv420p"].map(String::from));
        // a key frame every 2 s: video is written (and playable, scrubbable) in 2-second pieces
        args.extend(["-force_key_frames", "expr:gte(t,n_forced*2)"].map(String::from));
        if let Some(q) = r.get("crf").num() { args.extend(["-crf".into(), q.to_string()]); }
        // keep the sound when the picture is re-encoded (rotation, time stamp, masks, colour)
        if r.get("audio").b(true) { args.extend(["-map", "0:a?", "-c:a", "aac"].map(String::from)); } else { args.push("-an".into()); }
    } else {
        if r.get("audio").b(true) { args.extend(["-map", "0:v:0", "-map", "0:a?", "-c:v", "copy", "-c:a", "aac"].map(String::from)); }
        else { args.extend(["-map", "0:v:0", "-c:v", "copy", "-an"].map(String::from)); }
    }
    args.extend(["-movflags", "+frag_keyframe+empty_moov+default_base_moof", "-f", "mp4"].map(String::from));
    args.push(path.to_string_lossy().into());
    match Command::new(app.ffmpeg()).args(&args).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn() {
        Ok(mut child) => {
            // keep ffmpeg's error output: it says why a recording failed (bad stream, refused login, disk)
            let err = Arc::new(std::sync::Mutex::new(String::new()));
            if let Some(mut e) = child.stderr.take() { let eb = err.clone(); std::thread::spawn(move || { let mut buf = [0u8; 2048]; while let Ok(n) = e.read(&mut buf) { if n == 0 { break } let mut g = eb.lock().unwrap(); g.push_str(&String::from_utf8_lossy(&buf[..n])); if g.len() > 4000 { let cut = g.len() - 2000; let cut = (cut..g.len()).find(|&i| g.is_char_boundary(i)).unwrap_or(0); g.drain(..cut); } } }); }
            let clip_id = app.db.clips.insert(Json::obj().with("camera", short.as_str()).with("file", file.as_str()).with("path", path.to_string_lossy().to_string())
                .with("time", start).with("folder", folder.as_str()).with("type", "video").with("recording", true).with("reason", reason).with("alerts", 0));
            Some(Rec { child, clip_id, start, opened_ms: 0, path, err })
        }
        Err(e) => { app.log(2, &short, &format!("record start failed: {e}")); None }
    }
}

/// Stop a recording. Returns Err(reason) when nothing usable was written; the empty chunk is
/// then removed from disk and from the database so the timeline never shows video that isn't there.
fn stop_rec(app: &App, mut r: Rec) -> Result<(), String> {
    if let Some(mut s) = r.child.stdin.take() { let _ = s.write_all(b"q"); }
    for _ in 0..50 { if let Ok(Some(_)) = r.child.try_wait() { break } std::thread::sleep(Duration::from_millis(100)); }
    let _ = r.child.kill(); let _ = r.child.wait();
    // redundant archiving (failover copy) to a mirror folder, e.g. a second disk or NAS
    let mirror = app.cfg().get("storage_mirror").s("");
    let cam_redundant = app.db.clips.get(r.clip_id).and_then(|c| app.cam_cfg(&c.get("camera").s(""))).map(|c| c.get("record").get("redundant").b(true)).unwrap_or(true);
    if !mirror.is_empty() && cam_redundant { let (src, dst) = (r.path.clone(), std::path::PathBuf::from(&mirror).join(r.path.file_name().unwrap())); std::thread::spawn(move || { let _ = std::fs::create_dir_all(dst.parent().unwrap()); let _ = std::fs::copy(src, dst); }); }
    let size = std::fs::metadata(&r.path).map(|m| m.len()).unwrap_or(0);
    let end = util::now();
    if size < 8192 {
        let _ = std::fs::remove_file(&r.path);
        app.db.clips.delete(r.clip_id);
        let e = r.err.lock().unwrap().trim().to_string();
        let last = e.lines().filter(|l| !l.trim().is_empty()).last().unwrap_or("").to_string();
        return Err(util::mask_creds(if last.is_empty() { "recorder stopped without writing any video" } else { &last }));
    }
    app.db.clips.update(r.clip_id, |c| { c.set("recording", false); c.set("end", end); c.set("duration", end - r.start); c.set("size", size); });
    Ok(())
}

fn latest_jpeg(app: &App, short: &str) -> Option<Vec<u8>> { std::fs::read(app.live_dir().join(format!("{short}.jpg"))).ok() }

pub fn spawn(app: Arc<App>, st: Arc<CamState>) {
    std::thread::spawn(move || run(app, st));
}

fn run(app: Arc<App>, st: Arc<CamState>) {
    let short = st.short.clone();
    let (ctx_tx, crx) = channel::<CamCmd>();
    *st.tx.lock().unwrap() = Some(ctx_tx);
    let _ = std::fs::create_dir_all(app.live_dir());
    let mut rs = RecState::default();
    let mut last_urls = (String::new(), String::new());
    while !st.stop.load(Ordering::Relaxed) {
        let Some(cfg) = app.cam_cfg(&short) else { break };
        let mut cfg = cfg;
        // new stream addresses: try the recording stream again from scratch
        let urls = stream_urls(&cfg); if urls != last_urls { if !last_urls.0.is_empty() { rs.use_sub = false; rs.fails = 0; rs.retry_at = 0; rs.diagnosed = false; rs.overlap_after = 0; st.status.lock().unwrap().rec_error.clear(); } last_urls = urls; }
        if !cfg.get("enabled").b(true) {
            st.status.lock().unwrap().online = false;
            for r in rs.rec.take().into_iter().chain(rs.next.take()) { let _ = stop_rec(&app, r); }
            std::thread::sleep(Duration::from_secs(1)); continue;
        }
        let an = cfg.get("analysis");
        let (w, h, fps) = (an.get("width").i(320) as usize & !3, an.get("height").i(180) as usize & !3, an.get("fps").f(5.0));
        let url = stream_urls(&cfg).1;
        let live = app.live_dir().join(format!("{short}.jpg"));
        let mut args: Vec<String> = ["-hide_banner", "-loglevel", "error"].map(String::from).to_vec();
        // live view / motion: don't buffer the network stream (keeps the picture close to real time, which
        // matters when steering a PTZ camera); recordings keep ffmpeg's normal buffering
        if url.contains("://") && !url.starts_with("lavfi:") { args.extend(["-fflags", "nobuffer", "-flags", "low_delay"].map(String::from)); }
        args.extend(input_args(&url));
        let rot = crate::security::rotate_filter(&cfg);
        let rot_c = if rot.is_empty() { String::new() } else { format!("{rot},") };
        args.extend(["-map".into(), "0:v:0".into(), "-vf".into(), format!("fps={fps},{rot_c}scale={w}:{h},format=gray"), "-f".into(), "rawvideo".into(), "pipe:1".into()]);
        let pf = crate::security::image_chain(&cfg);
        let live_fps = cfg.get("video").get("live_fps").f(4.0).clamp(1.0, 15.0);
        args.extend(["-map".to_string(), "0:v:0".to_string(), "-vf".to_string(), if pf.is_empty() { format!("fps={live_fps}") } else { format!("fps={live_fps},{pf}") }]);
        args.extend([ "-q:v", "5", "-f", "image2", "-update", "1", "-y"].map(String::from));
        args.push(live.to_string_lossy().into());
        let mut child = match Command::new(app.ffmpeg()).args(&args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn() {
            Ok(c) => c,
            Err(e) => { st.status.lock().unwrap().error = format!("ffmpeg: {e}"); app.log(2, &short, &format!("cannot start ffmpeg: {e}")); std::thread::sleep(Duration::from_secs(5)); continue }
        };
        let (ftx, frx) = channel::<Vec<u8>>();
        let mut out = child.stdout.take().unwrap();
        std::thread::spawn(move || { loop { let mut buf = vec![0u8; w * h]; if out.read_exact(&mut buf).is_err() { break } if ftx.send(buf).is_err() { break } } });
        let mut err = child.stderr.take().unwrap();
        let errbuf = Arc::new(std::sync::Mutex::new(String::new()));
        { let eb = errbuf.clone(); std::thread::spawn(move || { let mut s = String::new(); let _ = err.read_to_string(&mut s); *eb.lock().unwrap() = s; }); }

        let mut md = MotionDetector::new(w, h, cfg.get("motion"));
        let wd = cfg.get("watchdog").get("timeout_s").i(15) * 1000;
        let mut last_frame = util::now_ms();
        let mut fps_count = (0u32, util::now_ms());
        let mut trig_start = 0i64; let mut last_motion = 0i64; let mut alert_id = 0i64;
        { let mut s = st.status.lock().unwrap(); s.online = false; s.error.clear(); }
        let mut restart_reason = String::new();
        let mut tamper = Tamper::default();
                let mut cfg_ver = cfg.dump();
        let mut mmin = (util::now() / 60, 0f32, 0f32, 0u32); // minute, max, sum, n (motion histogram)
        loop {
            if st.stop.load(Ordering::Relaxed) { break }
            let now_ms = util::now_ms();
            match frx.recv_timeout(Duration::from_millis(100)) {
                Ok(frame) => {
                    if now_ms - last_frame > 3000 || !st.status.lock().unwrap().online { let mut s = st.status.lock().unwrap(); s.online = true; s.error.clear(); }
                    last_frame = now_ms;
                    fps_count.0 += 1;
                    if now_ms - fps_count.1 >= 2000 { let mut s = st.status.lock().unwrap(); s.fps = fps_count.0 as f32 * 1000.0 / (now_ms - fps_count.1) as f32; s.online = true; fps_count = (0, now_ms); }
                    st.status.lock().unwrap().frames += 1;
                    tamper_check(&app, &short, &cfg, &mut tamper, &frame, now_ms);
                    if cfg.get("motion").get("enabled").b(true) && app.cam_active(&short) {
                        let r = md.feed(&frame, now_ms);
                        { let mut s = st.status.lock().unwrap(); s.motion_level = r.level; s.zones = r.zones.clone(); }
                        let m = util::now() / 60;
                        if m != mmin.0 { if mmin.1 >= 1.0 { app.db.motion.insert(Json::obj().with("camera", short.as_str()).with("time", mmin.0 * 60).with("max", (mmin.1 * 10.0).round() / 10.0).with("avg", ((mmin.2 / mmin.3.max(1) as f32) * 10.0).round() / 10.0)); } mmin = (m, 0.0, 0.0, 0); }
                        mmin.1 = mmin.1.max(r.level); mmin.2 += r.level; mmin.3 += 1;
                        if r.triggered {
                            if !st.triggered.load(Ordering::Relaxed) { alert_id = trigger(&app, &st, &cfg, "motion", &r.zones, &mut rs.rec); trig_start = now_ms; }
                            if cfg.get("trigger").get("retrigger").b(true) || last_motion < trig_start { last_motion = now_ms; }
                        }
                    }
                }
                Err(RecvTimeoutError::Disconnected) => { restart_reason = format!("stream ended: {}", errbuf.lock().unwrap().trim()); std::thread::sleep(Duration::from_millis(300)); if restart_reason.len() < 16 { restart_reason = format!("stream ended: {}", errbuf.lock().unwrap().trim()); } break }
                Err(RecvTimeoutError::Timeout) => {}
            }
            // commands
            while let Ok(c) = crx.try_recv() {
                match c {
                    CamCmd::Trigger(memo) => { if !st.triggered.load(Ordering::Relaxed) { alert_id = trigger(&app, &st, &cfg, &format!("external {memo}"), "", &mut rs.rec); trig_start = util::now_ms(); } last_motion = util::now_ms(); }
                    CamCmd::RecStart => st.manual_rec.store(true, Ordering::Relaxed),
                    CamCmd::RecStop => st.manual_rec.store(false, Ordering::Relaxed),
                    CamCmd::RecToggle => { let v = !st.manual_rec.load(Ordering::Relaxed); st.manual_rec.store(v, Ordering::Relaxed) }
                    CamCmd::Snapshot => snapshot(&app, &short),
                    CamCmd::Reset => { restart_reason = "reset requested".into(); }
                    CamCmd::Analyze => { let (a, s2, c2) = (app.clone(), st.clone(), cfg.clone()); std::thread::spawn(move || ai_pass(&a, &s2, &c2, 0, 1)); }
                }
            }
            if !restart_reason.is_empty() { break }
            // trigger end
            let brk = cfg.get("trigger").get("break_s").i(10) * 1000;
            if st.triggered.load(Ordering::Relaxed) && util::now_ms() - last_motion > brk {
                st.triggered.store(false, Ordering::Relaxed);
                if let Some(r) = &rs.rec { app.db.alerts.update(alert_id, |a| { a.set("end", util::now()); a.set("clip", r.clip_id); }); }
                actions::fire(&app, cfg.get("on_reset").arr(), Ctx { cam: short.clone(), cam_name: cfg.get("name").s(""), kind: "reset".into(), alert_id, ..Default::default() });
            }
            rec_tick(&app, &st, &cfg, &short, &mut rs, alert_id);
            if util::now_ms() - last_frame > 3000 { let mut s = st.status.lock().unwrap(); if s.online { s.online = false; s.error = "no video from camera — waiting…".into(); } }
            // watchdog
            if util::now_ms() - last_frame > wd { restart_reason = format!("watchdog: no frames for {}s", wd / 1000); break }
            // live config change -> restart
            if let Some(c2) = app.cam_cfg(&short) { if c2.dump() != cfg_ver { if stream_urls(&c2) != stream_urls(&cfg) || c2.get("analysis") != cfg.get("analysis") || c2.get("motion") != cfg.get("motion") || c2.get("enabled") != cfg.get("enabled")
                    || crate::security::image_chain(&c2) != crate::security::image_chain(&cfg) || c2.get("video").get("live_fps") != cfg.get("video").get("live_fps")
                    || c2.get("color").get("apply_to_recording") != cfg.get("color").get("apply_to_recording") || c2.get("record").get("encode") != cfg.get("record").get("encode")
                    || crate::security::timestamp_filter(&c2, true) != crate::security::timestamp_filter(&cfg, true) { restart_reason = "configuration changed".into(); break }
                // other changes (recording mode, chunk length, triggers…) apply immediately
                cfg_ver = c2.dump(); cfg = c2; rs.use_sub = false; rs.fails = 0; rs.retry_at = 0; st.status.lock().unwrap().rec_error.clear(); } } else { break }
        }
        let _ = child.kill(); let _ = child.wait();
        let _ = std::fs::remove_file(app.live_dir().join(format!("{short}.jpg"))); // never show a frozen picture while offline
        for r in rs.rec.take().into_iter().chain(rs.next.take()) { let _ = stop_rec(&app, r); }
        st.recording.store(false, Ordering::Relaxed);
        { let mut s = st.status.lock().unwrap(); s.online = false; s.restarts += 1; s.error = util::mask_creds(&restart_reason); }
        if !st.stop.load(Ordering::Relaxed) {
            app.log(1, &short, &format!("restarting camera: {restart_reason}"));
            crate::security::health_event(&app, &short, if restart_reason.contains("watchdog") || restart_reason.contains("ended") { "offline" } else { "restart" }, &restart_reason);
            std::thread::sleep(Duration::from_secs(if restart_reason.contains("stream ended") { 5 } else { 1 }));
        }
    }
    app.log(0, &short, "camera worker stopped");
}

/// Camera tampering (sustained whole-image change: covered, moved, sprayed) and dark-image alarms.
fn tamper_check(app: &App, short: &str, cfg: &Json, t: &mut Tamper, frame: &[u8], now_ms: i64) {
    let hw = cfg.get("hardware");
    if hw.get("tamper").b(false) || hw.get("dark_alarm").b(false) {
        let mean = frame.iter().map(|&v| v as u64).sum::<u64>() as f64 / frame.len().max(1) as f64;
        let min_ms = hw.get("tamper_min_s").i(20).max(1) * 1000;
        if hw.get("tamper").b(false) && t.covered(frame, min_ms, now_ms) {
            crate::security::raise_alarm(app, short, hw.get("tamper_priority").i(2), &format!("Camera tampering suspected on {}", cfg.get("name").s(short)), "tamper", 0, ""); crate::security::health_event(app, short, "tamper", "whole-image change"); }
        let dark = mean < hw.get("dark_level").f(12.0);
        if hw.get("dark_alarm").b(false) && dark { t.dark_since.get_or_insert(now_ms); } else { t.dark_since = None; t.dark_fired = false; }
        if let Some(t0) = t.dark_since { if !t.dark_fired && now_ms - t0 >= min_ms {
            t.dark_fired = true; crate::security::raise_alarm(app, short, hw.get("tamper_priority").i(2), &format!("Dark image on {} (covered or no light)", cfg.get("name").s(short)), "dark", 0, ""); crate::security::health_event(app, short, "dark", &format!("mean luminance {mean:.0}")); } }
    }
}

/// Can ffmpeg open this stream? (a few seconds at most)
fn stream_opens(app: &App, url: &str) -> bool {
    let mut a: Vec<String> = ["-hide_banner", "-loglevel", "error"].map(String::from).to_vec(); a.extend(input_args(url));
    a.extend(["-frames:v", "1", "-f", "null", "-"].map(String::from));
    Command::new(app.ffmpeg()).args(&a).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().map(|s| s.success()).unwrap_or(false)
}

/// The camera refused the recording stream (HTTP 400): try it without each setting in turn, keep the
/// settings it accepts, save them and reconnect. Logs exactly which setting the camera rejected.
fn axis_fix_params(app: &Arc<App>, short: &str) {
    let Some(cfg) = app.cam_cfg_raw(short) else { return };
    let params = cfg.get("main_params").s("videocodec=h264");
    let parts: Vec<String> = params.split('&').filter(|p| !p.is_empty()).map(String::from).collect();
    let url_with = |p: &str| { let mut c = cfg.clone(); c.set("main_params", p); stream_urls(&c).0 };
    app.log(1, short, &format!("camera refused the recording stream settings ({params}) — checking which one it does not accept"));
    let mut fixed: Option<(String, Vec<String>)> = None;
    for i in 0..parts.len() {
        if parts[i].starts_with("videocodec=") { continue }
        let without: Vec<String> = parts.iter().enumerate().filter(|(j, _)| *j != i).map(|(_, p)| p.clone()).collect();
        if stream_opens(app, &url_with(&without.join("&"))) { fixed = Some((without.join("&"), vec![parts[i].clone()])); break }
    }
    if fixed.is_none() {
        for base in ["videocodec=h264", ""] {
            if stream_opens(app, &url_with(base)) { fixed = Some((base.to_string(), parts.iter().filter(|p| !base.contains(p.as_str())).cloned().collect())); break }
        }
    }
    match fixed {
        Some((good, dropped)) => {
            { let mut g = app.cfg.write().unwrap(); let mut cams = g.get("cameras").arr().to_vec();
              for c in cams.iter_mut() { if c.get("short").s("") == short { c.set("main_params", good.as_str()); } }
              g.set("cameras", Json::Arr(cams)); }
            let _ = app.save_cfg();
            app.log(1, short, &format!("the camera does not accept {} — removed it; recording stream is now: {}", dropped.join(", "), if good.is_empty() { "camera default" } else { &good }));
        }
        None => app.log(2, short, "the recording stream is refused even with the camera's default settings — check the camera's stream/encoder settings in its own web page"),
    }
}

#[derive(Default)]
struct RecState { rec: Option<Rec>, fails: u32, retry_at: i64, use_sub: bool, manual_since: Option<i64>, diagnosed: bool,
    /// the recorder that takes over from `rec` as soon as it has video, so no seconds are missing
    next: Option<Rec>,
    /// this camera refused a second connection: stop before starting until then
    overlap_after: i64 }

/// Time for a new chunk: start its recorder beside the running one. True when the running one can stop.
fn next_ready(app: &App, cfg: &Json, short: &str, reason: &str, rs: &mut RecState) -> bool {
    if util::now() < rs.overlap_after { return true }
    if rs.next.is_none() { rs.next = start_rec(app, cfg, reason, rs.use_sub); return rs.next.is_none() }
    let n = rs.next.as_mut().unwrap();
    let size = std::fs::metadata(&n.path).map(|m| m.len()).unwrap_or(0);
    if n.opened_ms == 0 && size > 0 { n.opened_ms = util::now_ms(); n.start = n.opened_ms / 1000; let s = n.start; app.db.clips.update(n.clip_id, |c| { c.set("time", s); }); }
    let dead = matches!(n.child.try_wait(), Ok(Some(_)));
    // ffmpeg opens the file once the camera sends video, but may write that video only seconds later
    if !dead && n.opened_ms > 0 { return util::now_ms() - n.opened_ms >= 2000 }
    if !dead && util::now() - n.start < 15 { return false }
    rs.overlap_after = util::now() + 86400;
    app.log(1, short, "the camera did not give a second connection to change recording files without a gap; the next 24 hours have a short gap at each new file");
    if let Some(n) = rs.next.take() { let _ = stop_rec(app, n); }
    true
}

/// Recording state machine: start/stop/rotate chunks, failure handling and fallback stream.
fn rec_tick(app: &Arc<App>, st: &CamState, cfg: &Json, short: &str, rs: &mut RecState, alert_id: i64) {
    // recording state machine
    let mode = cfg.get("record").get("mode").s("triggered");
    // manual recording stops by itself after the default manual length (Recording tab)
    if st.manual_rec.load(Ordering::Relaxed) { let since = *rs.manual_since.get_or_insert(util::now()); let lim = cfg.get("record").get("manual_minutes").i(5) * 60; if lim > 0 && util::now() - since >= lim { st.manual_rec.store(false, Ordering::Relaxed); rs.manual_since = None; app.log(0, short, "manual recording reached its default length and stopped"); } } else { rs.manual_since = None; }
    // "triggered" with a pre-event time records continuously in short pieces; housekeeping keeps only pieces near events
    let pre_event = mode == "triggered" && cfg.get("record").get("pre_event_s").i(0) > 0;
    let want = st.manual_rec.load(Ordering::Relaxed) || (app.cam_active(short) && match mode.as_str() {
        "continuous" | "continuous_alerts" => true, "triggered" => pre_event || st.triggered.load(Ordering::Relaxed), _ => false });
    // chunk length: camera "chunk_minutes" override, else global recording.chunk_minutes (default 15)
    let chunk = if pre_event { 60 } else { let c = cfg.get("record").get("chunk_minutes").f(0.0); let g = app.cfg().get("recording").get("chunk_minutes").f(15.0); ((if c > 0.0 { c } else { g }) * 60.0).max(60.0) as i64 };
    let reason = if st.manual_rec.load(Ordering::Relaxed) { "manual" } else { &mode };
    if let Some(r) = &mut rs.rec {
        let dead = matches!(r.child.try_wait(), Ok(Some(_)));
        // rotate on clock-aligned boundaries (e.g. :00 :15 :30 :45) and at local midnight (new date folder)
        let now_l = util::now() + util::tz(); let start_l = r.start + util::tz();
        let crossed = now_l / chunk != start_l / chunk || now_l / 86400 != start_l / 86400;
        // recording folder changed in Storage settings: start the next piece in the new folder now
        let moved = !r.path.starts_with(app.folder(&cfg.get("record").get("folder").s("new")));
        if moved && rs.next.is_none() { app.log(0, short, "recording folder changed — continuing in the new folder"); }
        let due = crossed || moved || util::now() - r.start >= chunk;
        if !want || dead || due && next_ready(app, cfg, short, reason, rs) {
            let r = rs.rec.take().unwrap(); let ran = util::now() - r.start;
            let (id, start, start_ms) = (r.clip_id, r.start, if r.opened_ms > 0 { r.opened_ms } else { r.start * 1000 });
            let res = stop_rec(app, r);
            // both files contain the seconds of the change: on the timeline this one ends where the next begins
            if let (Ok(()), false, Some(n)) = (&res, dead, rs.next.as_ref().filter(|n| want && n.opened_ms > 0)) {
                app.db.clips.update(id, |c| { c.set("end", n.start); c.set("duration", n.start - start); c.set("cut", (n.opened_ms - start_ms) as f64 / 1000.0); });
            }
            match res {
                Ok(()) if !dead || ran >= 20 => { if rs.fails > 0 || !st.status.lock().unwrap().rec_error.is_empty() { app.log(0, short, if rs.use_sub { "recording is working (secondary stream)" } else { "recording is working again" }); } rs.fails = 0; st.status.lock().unwrap().rec_error.clear(); }
                res => {
                    // recorder died early or wrote nothing: report it, wait, and after two failures try the secondary stream
                    rs.fails += 1;
                    let why = match res { Err(e) => e, Ok(()) => format!("recorder stopped after {ran}s") };
                    if rs.fails == 1 || rs.fails % 20 == 0 { app.log(2, short, &format!("recording failed: {why}")); }
                    rs.retry_at = util::now() + if rs.fails < 3 { 5 } else { 30 };
                    if rs.fails == 2 && !rs.use_sub && stream_urls(cfg).0 != stream_urls(cfg).1 { rs.use_sub = true; app.log(1, short, "main stream could not be recorded — recording the secondary stream instead"); }
                    else if rs.fails >= 4 && rs.use_sub { rs.use_sub = false; rs.fails = 0; }
                    // Axis "400 Bad Request": one of the stream settings is not accepted — find and remove it
                    if why.contains("400") && cfg.get("type").s("") == "axis" && cfg.get("url").s("").is_empty() && !rs.diagnosed {
                        rs.diagnosed = true; let (a, sh) = (app.clone(), short.to_string()); std::thread::spawn(move || axis_fix_params(&a, &sh));
                    }
                    let mut s = st.status.lock().unwrap(); s.rec_error = why; s.rec_sub = rs.use_sub;
                }
            }
        }
    }
    if !want { if let Some(n) = rs.next.take() { let _ = stop_rec(app, n); } }
    if want && rs.rec.is_none() && (rs.next.is_some() || util::now() >= rs.retry_at) {
        let storage_alarm = cfg.get("hardware").get("storage_alarm").b(false);
        rs.rec = rs.next.take().or_else(|| start_rec(app, cfg, reason, rs.use_sub));
        if rs.rec.is_none() && storage_alarm { crate::security::raise_alarm(app, short, 2, &format!("Recording failed to start on {} (storage error)", cfg.get("name").s(short)), "storage", 0, ""); }
        if let Some(r) = &rs.rec { if pre_event { let cid = r.clip_id; app.db.clips.update(cid, |c| { c.set("prune_unless_event", true); }); } }
        if let (Some(r), true) = (&rs.rec, st.triggered.load(Ordering::Relaxed) && alert_id > 0) {
            let cid = r.clip_id;
            app.db.alerts.update(alert_id, |a| { if a.get("clip").is_null() { a.set("clip", cid); } });
            app.db.clips.update(cid, |c| { c.set("alerts", c.get("alerts").i(0) + 1); });
        }
    }
    // a recording that has been writing for 20 s is healthy: clear the failure message
    if let Some(r) = &rs.rec { if util::now() - r.start >= 20 && rs.fails > 0 && std::fs::metadata(&r.path).map(|m| m.len() > 8192).unwrap_or(false) { rs.fails = 0; let mut s = st.status.lock().unwrap(); if !s.rec_error.is_empty() { s.rec_error.clear(); app.log(0, short, if rs.use_sub { "recording is working (secondary stream)" } else { "recording is working again" }); } } }
    { let mut s = st.status.lock().unwrap(); s.clip = rs.rec.as_ref().map(|r| r.path.file_name().unwrap().to_string_lossy().to_string()).unwrap_or_default(); }
    st.recording.store(rs.rec.is_some(), Ordering::Relaxed);
}

fn snapshot(app: &App, short: &str) {
    if let Some(j) = latest_jpeg(app, short) {
        let dir = app.cam_dir("alerts", short, util::now());
        let file = free_name(&dir, &format!("{}_{}", short, util::fmt_stamp(util::now())), "jpg");
        let p = dir.join(&file);
        let _ = std::fs::write(&p, &j);
        app.db.clips.insert(Json::obj().with("camera", short).with("file", file.as_str()).with("path", p.to_string_lossy().to_string()).with("folder", "alerts").with("type", "snapshot").with("size", j.len()));
    }
}

/// Begin a trigger: alert record, actions, and (optionally) AI confirmation in the background.
fn trigger(app: &Arc<App>, st: &Arc<CamState>, cfg: &Json, why: &str, zones: &str, rec: &mut Option<Rec>) -> i64 {
    let short = st.short.clone();
    st.triggered.store(true, Ordering::Relaxed);
    let ai_on = cfg.get("ai").get("enabled").b(false) && app.cfg().get("ai").get("provider").s("none") != "none";
    let thumb = latest_jpeg(app, &short).map(|j| app.db.save_thumb(&j, &format!("alert_{short}")));
    let id = app.db.alerts.insert(Json::obj().with("camera", short.as_str()).with("reason", why).with("zones", zones).with("image", thumb.clone())
        .with("memo", "").with("confirmed", !ai_on).with("cancelled", false).with("flagged", false).with("clip", rec.as_ref().map(|r| r.clip_id)));
    st.status.lock().unwrap().last_alert = util::now();
    if let Some(r) = rec.as_ref() { app.db.clips.update(r.clip_id, |c| { c.set("alerts", c.get("alerts").i(0) + 1); }); }
    let ctx = Ctx { cam: short.clone(), cam_name: cfg.get("name").s(""), kind: "trigger".into(), memo: why.into(), image: thumb.clone().unwrap_or_default(), alert_id: id, zones: zones.into(), ..Default::default() };
    actions::fire(app, cfg.get("on_trigger").arr(), ctx.clone());
    if why.starts_with("motion") { actions::motion_notify(app, cfg, &short, id, &thumb.clone().unwrap_or_default()); }
    if ai_on {
        let (a, s2, c2) = (app.clone(), st.clone(), cfg.clone());
        let n = cfg.get("ai").get("images").i(3).max(1);
        std::thread::spawn(move || ai_pass(&a, &s2, &c2, id, n));
    } else {
        app.log(3, &short, &format!("alert: {why} {zones}"));
        crate::security::alarm_for_alert(app, cfg, why, id, &thumb.clone().unwrap_or_default());
        actions::fire(app, cfg.get("on_alert").arr(), Ctx { kind: "alert".into(), ..ctx });
    }
    id
}

/// Analyse `n` frames, log objects & plates, then confirm/cancel the alert.
pub fn ai_pass(app: &Arc<App>, st: &Arc<CamState>, cfg: &Json, alert_id: i64, n: i64) {
    let short = st.short.clone();
    let ai = cfg.get("ai");
    let interval = ai.get("interval_ms").i(750) as u64;
    let mut best: std::collections::BTreeMap<String, f64> = Default::default();
    let mut best_img: Option<(f64, Vec<u8>)> = None;
    let mut plates_seen: Vec<String> = vec![];
    let mut answered = false; // did the AI analyse at least one picture?
    for i in 0..n {
        if i > 0 { std::thread::sleep(Duration::from_millis(interval)); }
        let Some(jpeg) = latest_jpeg(app, &short) else { continue };
        let tmp = std::env::temp_dir().join(format!("irisrs_ai_{}_{}.jpg", short, util::rand_hex(6)));
        if std::fs::write(&tmp, &jpeg).is_err() { continue }
        let res = crate::ai::analyze(app, &tmp, ai.get("objects").b(true), ai.get("lpr").b(false), ai.get("lpr_whole_image").b(false));
        let _ = std::fs::remove_file(&tmp);
        if !res.error.is_empty() { app.log(1, &short, &format!("AI: {}", res.error)); } else { answered = true; }
        if res.objects.is_empty() && res.plates.is_empty() { continue }
        let img = app.db.save_thumb(&jpeg, &format!("obj_{short}"));
        let top = res.objects.iter().map(|o| o.confidence).fold(0.0, f64::max);
        if best_img.as_ref().map(|b| top > b.0).unwrap_or(true) { best_img = Some((top, jpeg.clone())); }
        for o in &res.objects {
            let e = best.entry(o.label.clone()).or_insert(0.0); if o.confidence > *e { *e = o.confidence }
            app.db.objects.insert(o.to_json().with("camera", short.as_str()).with("alert", alert_id).with("image", img.as_str()).with("ms", res.ms));
        }
        for p in &res.plates {
            let (sight, new) = crate::lpr::record(app, &short, p, Some(&jpeg), alert_id);
            if new {
                crate::security::alarm_for_plate(app, &short, &sight);
                plates_seen.push(sight.get("plate").s(""));
                app.log(0, &short, &format!("plate {} ({} {} {}) list={}", sight.get("plate").s(""), sight.get("color").s(""), sight.get("make").s(""), sight.get("model").s(""), sight.get("list").s("")));
                actions::fire(app, cfg.get("on_plate").arr(), Ctx { cam: short.clone(), cam_name: cfg.get("name").s(""), kind: "plate".into(), memo: format!("licenseplate {}", sight.get("list").s("")), plate: sight.get("plate").s(""), image: sight.get("image").s(""), alert_id, extra: sight.clone(), ..Default::default() });
            }
        }
    }
    if alert_id == 0 { return }
    let memo: Vec<String> = best.iter().map(|(l, c)| format!("{}:{:.0}", l, c * 100.0)).collect();
    let mut memo = memo.join(",");
    for p in &plates_seen { memo += &format!(",plate:{p}"); }
    let confirm = ai.get("confirm").s(""); let cancel = ai.get("cancel").s("");
    let minc = ai.get("min_confidence").f(0.5);
    let has = |spec: &str| spec.split(',').filter(|s| !s.trim().is_empty()).any(|alt| alt.split('+').all(|l| {
        let mut it = l.trim().split(':'); let lab = it.next().unwrap_or("").to_lowercase(); let mc = it.next().and_then(|x| x.parse::<f64>().ok()).map(|x| x / 100.0).unwrap_or(minc);
        if lab == "myplates" || lab == "badplates" || lab == "notmyplates" { return plates_seen.iter().any(|p| { let li = crate::lpr::list_of(app, p); if lab == "notmyplates" { li != "myplates" } else { li == lab } }) }
        best.iter().any(|(k, c)| (*k == lab || (lab == "vehicle" && crate::ai::is_vehicle(k))) && *c >= mc)
    }));
    let cancelled = !cancel.is_empty() && has(&cancel);
    // no answer is not "nothing found": without the AI, motion counts as an alert, as it does with AI off
    let unavailable = !answered && best.is_empty() && plates_seen.is_empty();
    if unavailable { memo = "AI unavailable".into(); }
    let confirmed = unavailable || !cancelled && if confirm.is_empty() { !best.is_empty() } else { has(&confirm) };
    let img = best_img.map(|b| app.db.save_thumb(&b.1, &format!("alert_{short}")));
    let a = app.db.alerts.update(alert_id, |a| { a.set("memo", memo.as_str()); a.set("confirmed", confirmed); a.set("cancelled", !confirmed); if let Some(i) = &img { a.set("image", i.as_str()); } });
    if confirmed {
        app.log(3, &short, &format!("alert confirmed: {memo}"));
        crate::security::alarm_for_alert(app, cfg, &memo, alert_id, &img.clone().unwrap_or_default());
        actions::fire(app, cfg.get("on_alert").arr(), Ctx { cam: short.clone(), cam_name: cfg.get("name").s(""), kind: "alert".into(), memo, plate: plates_seen.join(","), image: a.map(|a| a.get("image").s("")).unwrap_or_default(), alert_id, ..Default::default() });
    } else { app.log(0, &short, &format!("alert cancelled by AI ({})", if memo.is_empty() { "nothing found" } else { &memo })); }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn names_are_never_reused() {
        let (app, d) = App::for_test();
        assert_eq!(free_name(&d, "cam_2026-11-01_01-00-00", "mp4"), "cam_2026-11-01_01-00-00.mp4");
        for f in ["cam_2026-11-01_01-00-00.mp4", "cam_2026-11-01_01-00-00_2.mp4"] { std::fs::write(d.join(f), b"x").unwrap(); }
        assert_eq!(free_name(&d, "cam_2026-11-01_01-00-00", "mp4"), "cam_2026-11-01_01-00-00_3.mp4");
        drop(app); let _ = std::fs::remove_dir_all(d);
    }
    #[test] fn alert_survives_a_failing_ai() {
        let (app, d) = App::for_test();
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        { let mut c = app.cfg.write().unwrap(); let mut ai = c.get("ai").clone(); ai.set("provider", "codeproject"); ai.set("url", format!("http://127.0.0.1:{port}")); c.set("ai", ai); }
        std::fs::create_dir_all(app.live_dir()).unwrap(); std::fs::write(app.live_dir().join("x.jpg"), [0xFFu8; 500]).unwrap();
        let st = Arc::new(CamState::new("x")); let cam = Json::parse(r#"{"short":"x","ai":{"enabled":true}}"#).unwrap();
        let run = || { let id = app.db.alerts.insert(Json::obj().with("camera", "x")); ai_pass(&app, &st, &cam, id, 1); let a = app.db.alerts.get(id).unwrap(); (a.get("confirmed").b(false), a.get("memo").s("")) };
        assert_eq!(run(), (true, "AI unavailable".into())); // nothing listens on the port
        let code = Arc::new(std::sync::atomic::AtomicU16::new(500)); let c2 = code.clone();
        std::thread::spawn(move || crate::http::serve(&format!("127.0.0.1:{port}"), Arc::new(move |_| crate::http::Response::new(c2.load(Ordering::Relaxed), "application/json", r#"{"success":true,"predictions":[]}"#))));
        for _ in 0..50 { if std::net::TcpStream::connect(("127.0.0.1", port)).is_ok() { break } std::thread::sleep(Duration::from_millis(50)); }
        assert_eq!(run(), (true, "AI unavailable".into())); // error answer
        code.store(200, Ordering::Relaxed);
        assert_eq!(run(), (false, String::new())); // a real "nothing found" still cancels
        drop(app); let _ = std::fs::remove_dir_all(d);
    }
    #[test] fn covered_camera_is_reported_after_the_set_time() {
        let mut t = Tamper::default(); let scene: Vec<u8> = (0..1000).map(|i| 100 + (i % 100) as u8).collect(); let black = vec![5u8; 1000];
        for s in 0..60 { assert!(!t.covered(&scene, 20_000, s * 1000)); }
        for s in 60..70 { assert!(!t.covered(&black, 20_000, s * 1000)); } // 10 s: too short
        for s in 70..80 { assert!(!t.covered(&scene, 20_000, s * 1000)); }
        let hits: Vec<i64> = (80..200).filter(|s| t.covered(&black, 20_000, s * 1000)).collect();
        assert_eq!(hits, vec![100]); // once, 20 s after it was covered
    }
    #[test] fn new_chunk_starts_before_the_old_one_stops() {
        let (app, d) = App::for_test();
        if !crate::state::ffmpeg_works(&app.ffmpeg()) { eprintln!("skipped: needs ffmpeg"); return }
        let cfg = Json::parse(r#"{"short":"x","url":"lavfi:testsrc=size=640x360:rate=10","record":{"mode":"continuous","audio":false,"encode":"libx264"}}"#).unwrap();
        app.cfg.write().unwrap().set("cameras", Json::Arr(vec![cfg.clone()]));
        let st = CamState::new("x"); st.manual_rec.store(true, Ordering::Relaxed); let mut rs = RecState::default();
        let tick = |rs: &mut RecState| { rec_tick(&app, &st, &cfg, "x", rs, 0); std::thread::sleep(Duration::from_millis(100)); };
        for _ in 0..80 { tick(&mut rs); }
        let first = rs.rec.as_ref().unwrap().clip_id;
        { let r = rs.rec.as_mut().unwrap(); r.opened_ms = r.start * 1000; r.start -= 3600; } // the chunk is full
        let t0 = std::time::Instant::now();
        while rs.rec.as_ref().unwrap().clip_id == first { assert!(t0.elapsed().as_secs() < 14); tick(&mut rs); }
        assert_eq!(rs.overlap_after, 0);
        let (a, b) = (app.db.clips.get(first).unwrap(), app.db.clips.get(rs.rec.as_ref().unwrap().clip_id).unwrap());
        assert_eq!(a.get("end").i(0), b.get("time").i(0)); assert!((7.0..22.0).contains(&a.get("cut").f(0.0)), "{}", a.dump());
        assert!(!a.get("recording").b(true) && b.get("recording").b(false));
        if let Some(r) = rs.rec.take() { let _ = stop_rec(&app, r); }
        drop(app); let _ = std::fs::remove_dir_all(d);
    }
    #[test] fn axis_urls() {
        let c = Json::parse(r#"{"type":"axis","host":"10.0.0.5","user":"root","pass":"p@ss"}"#).unwrap();
        let (m, s) = stream_urls(&c);
        // sound is requested for the recording stream ("Record audio" is on by default)
        assert_eq!(m, "rtsp://root:p%40ss@10.0.0.5:554/axis-media/media.amp?camera=1&videocodec=h264&audio=1");
        assert!(s.ends_with("resolution=640x360&fps=10&audio=1"));
        let c = Json::parse(r#"{"type":"axis","host":"10.0.0.5","record":{"audio":false}}"#).unwrap();
        assert!(!stream_urls(&c).0.contains("audio="));
        let c = Json::parse(r#"{"type":"axis","host":"10.0.0.5","main_params":"videocodec=h264&audio=0"}"#).unwrap();
        assert!(stream_urls(&c).0.ends_with("audio=0"));
    }
}

#[derive(Default)]
struct Tamper { normal: Vec<f32>, since: Option<i64>, dark_since: Option<i64>, dark_fired: bool }
impl Tamper {
    /// True once when the whole picture has differed from the normal one for `min_ms`. Works without
    /// motion detection. The normal picture follows slow changes, but not while tampering is suspected.
    fn covered(&mut self, frame: &[u8], min_ms: i64, now_ms: i64) -> bool {
        if self.normal.len() != frame.len() { self.normal = frame.iter().map(|&v| v as f32).collect(); self.since = None; return false }
        let n = frame.len().max(1) as f32;
        let (mut changed, mut diff) = (0u32, 0f32);
        for (v, b) in frame.iter().zip(&self.normal) { let d = *v as f32 - b; diff += d; if d.abs() > 36.0 { changed += 1; } }
        let pct = changed as f32 * 100.0 / n;
        if pct < 85.0 && !(pct >= 50.0 && (diff / n).abs() > 60.0) {
            self.since = None;
            for (v, b) in frame.iter().zip(self.normal.iter_mut()) { *b += 0.02 * (*v as f32 - *b); }
            return false
        }
        if now_ms - *self.since.get_or_insert(now_ms) < min_ms { return false }
        // reported: what the camera shows now is the new normal, so a later change is noticed too
        self.normal.clear(); self.since = None; true
    }
}
