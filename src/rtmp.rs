//! RTMP relay: push camera streams, or a whole live layout composited into one picture, to an
//! external RTMP server (YouTube Live, Twitch, nginx-rtmp, MediaMTX, Wowza, …).
//!
//! * Per camera (Camera settings → Video → "Stream to an RTMP server"): the camera's main or live
//!   stream is passed through without re-encoding (H.264), or re-encoded when asked (needed for H.265
//!   cameras, which classic RTMP/FLV cannot carry).
//! * Layout streams (Live view → "📡 Stream layout", System settings → Integrations): every tile's
//!   live stream is scaled into its cell and the grid is encoded once as H.264 + AAC.
//!
//! A supervisor checks every 5 s: starts what is wanted, restarts what died (with back-off), stops
//! what was turned off, and rebuilds a layout stream when one of its cameras goes on/offline.
use crate::json::Json;
use crate::state::App;
use crate::util;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};

struct Job { child: Child, sig: String, started: i64, err: Arc<Mutex<String>> }
#[derive(Clone, Default)]
struct Info { state: String, since: i64, error: String, restarts: u32, retry_at: i64 }

static JOBS: Mutex<Vec<(String, Job)>> = Mutex::new(Vec::new());
static INFO: Mutex<Vec<(String, Info)>> = Mutex::new(Vec::new());

fn info_mut<F: FnOnce(&mut Info)>(key: &str, f: F) { let mut g = INFO.lock().unwrap(); if let Some(x) = g.iter_mut().find(|x| x.0 == key) { f(&mut x.1) } else { let mut i = Info::default(); f(&mut i); g.push((key.to_string(), i)) } }

/// Full RTMP address from server URL + stream key.
pub fn target(server: &str, key: &str) -> String {
    let s = server.trim().trim_end_matches('/');
    if key.trim().is_empty() { s.to_string() } else { format!("{s}/{}", key.trim()) }
}

fn cam_args(app: &App, c: &Json) -> Option<Vec<String>> {
    let r = c.get("rtmp");
    if !r.get("enabled").b(false) || !c.get("enabled").b(true) { return None }
    let url = target(&r.get("server").s(""), &r.get("stream_key").s(""));
    if !url.starts_with("rtmp") { return None }
    let (main, sub) = crate::camera::stream_urls(c);
    let src = if r.get("stream").s("main") == "live" { sub } else { main };
    let mut a: Vec<String> = ["-hide_banner", "-loglevel", "error"].map(String::from).to_vec();
    a.extend(crate::camera::input_args(&src));
    if r.get("encode").b(false) {
        let kbps = r.get("kbps").i(3000).max(300);
        a.extend(["-map", "0:v:0", "-c:v", "libx264", "-preset", "veryfast", "-tune", "zerolatency", "-pix_fmt", "yuv420p"].map(String::from));
        a.extend(["-b:v".into(), format!("{kbps}k"), "-maxrate".into(), format!("{kbps}k"), "-bufsize".into(), format!("{}k", kbps * 2), "-force_key_frames".into(), "expr:gte(t,n_forced*2)".into()]);
    } else { a.extend(["-map", "0:v:0", "-c:v", "copy"].map(String::from)); }
    if r.get("audio").b(true) { a.extend(["-map", "0:a?", "-c:a", "aac", "-ar", "44100", "-b:a", "128k"].map(String::from)); } else { a.push("-an".into()); }
    a.extend(["-f".into(), "flv".into(), url]);
    let _ = app; Some(a)
}

fn layout_args(app: &App, l: &Json) -> Option<Vec<String>> {
    if !l.get("enabled").b(false) { return None }
    let url = target(&l.get("server").s(""), &l.get("stream_key").s(""));
    if !url.starts_with("rtmp") { return None }
    let (w, h) = (l.get("width").i(1920).max(160) & !1, l.get("height").i(1080).max(90) & !1);
    let fps = l.get("fps").i(15).clamp(1, 60);
    let (cols, rows) = (l.get("cols").i(2).max(1), l.get("rows").i(2).max(1));
    let cells = l.get("cells").arr().to_vec(); if cells.is_empty() { return None }
    let mut a: Vec<String> = ["-hide_banner", "-loglevel", "error"].map(String::from).to_vec();
    let mut f = String::new(); let mut lay = vec![];
    for (i, cell) in cells.iter().enumerate() {
        // cell rectangle in pixels (grid units → pixels, even numbers for yuv420)
        let px = |v: i64, tot: i64, n: i64| (v * tot / n) & !1;
        let (x, y) = (px(cell.get("x").i(0), w, cols), px(cell.get("y").i(0), h, rows));
        let (cw, ch) = (px(cell.get("x").i(0) + cell.get("w").i(1), w, cols) - x, px(cell.get("y").i(0) + cell.get("h").i(1), h, rows) - y);
        let short = cell.get("cam").s("");
        let cam = if short.is_empty() { None } else { app.cam_cfg(&short) };
        let online = cam.is_some() && app.cam(&short).map(|s| s.status.lock().unwrap().online).unwrap_or(false);
        let label = cam.as_ref().map(|c| c.get("name").s(&short)).unwrap_or_default().chars().filter(|c| !"':\\%{}".contains(*c)).collect::<String>();
        if online {
            let src = crate::camera::stream_urls(cam.as_ref().unwrap()).1;
            if src.contains("://") { a.extend(["-fflags", "nobuffer"].map(String::from)); }
            a.extend(crate::camera::input_args(&src));
            f += &format!("[{i}:v:0]fps={fps},scale={cw}:{ch}:force_original_aspect_ratio=decrease,pad={cw}:{ch}:(ow-iw)/2:(oh-ih)/2,setsar=1");
        } else {
            a.extend(["-f".into(), "lavfi".into(), "-i".into(), format!("color=c=0x1c2027:s={cw}x{ch}:r={fps}")]);
            f += &format!("[{i}:v:0]null");
            if !short.is_empty() { f += &format!(",drawtext=text='{} — offline':x=(w-tw)/2:y=(h-th)/2:fontsize=h/14:fontcolor=0xe5a524", if label.is_empty() { short.clone() } else { label.clone() }); }
        }
        if l.get("labels").b(true) && online && !label.is_empty() { f += &format!(",drawtext=text='{label}':x=8:y=8:fontsize=h/18:fontcolor=white:box=1:boxcolor=black@0.5:boxborderw=4"); }
        f += &format!("[v{i}];");
        lay.push(format!("{x}_{y}"));
    }
    let n = cells.len();
    // silent audio track: many services (YouTube, Twitch) refuse a stream without audio
    a.extend(["-f", "lavfi", "-i", "anullsrc=channel_layout=stereo:sample_rate=44100"].map(String::from));
    if n == 1 { f += "[v0]null[out]"; } else { for i in 0..n { f += &format!("[v{i}]"); } f += &format!("xstack=inputs={n}:layout={}:fill=black[out]", lay.join("|")); }
    let kbps = l.get("kbps").i(4000).max(300);
    a.extend(["-filter_complex".into(), f, "-map".into(), "[out]".into(), "-map".into(), format!("{n}:a")]);
    a.extend(["-c:v", "libx264", "-preset", "veryfast", "-tune", "zerolatency", "-pix_fmt", "yuv420p"].map(String::from));
    a.extend(["-r".into(), fps.to_string(), "-g".into(), (fps * 2).to_string(), "-b:v".into(), format!("{kbps}k"), "-maxrate".into(), format!("{kbps}k"), "-bufsize".into(), format!("{}k", kbps * 2)]);
    a.extend(["-c:a", "aac", "-b:a", "96k", "-f", "flv"].map(String::from)); a.push(url);
    Some(a)
}

/// What should be running now: key → ffmpeg arguments.
fn wanted(app: &App) -> Vec<(String, Vec<String>)> {
    let cfg = app.cfg();
    let mut v = vec![];
    for c in cfg.get("cameras").arr() { let s = c.get("short").s(""); if let Some(r) = app.cam_cfg(&s) { if let Some(a) = cam_args(app, &r) { v.push((format!("cam:{s}"), a)); } } }
    // give cameras time to connect after start-up, so a layout doesn't start with every tile offline and immediately rebuild
    if app.uptime() < 15 { return v }
    for l in cfg.get("rtmp_layouts").arr() { if let Some(a) = layout_args(app, l) { v.push((format!("layout:{}", l.get("name").s("")), a)); } }
    v
}

pub fn start(app: Arc<App>) {
    std::thread::spawn(move || loop { tick(&app); std::thread::sleep(std::time::Duration::from_secs(5)); });
}

fn tick(app: &App) {
    let want = wanted(app);
    let now = util::now();
    let mut jobs = JOBS.lock().unwrap();
    // stop what is no longer wanted, or whose settings changed
    jobs.retain_mut(|(k, j)| {
        let keep = want.iter().any(|(wk, a)| wk == k && a.join("\u{1}") == j.sig);
        if !keep { let _ = j.child.kill(); let _ = j.child.wait(); info_mut(k, |i| { i.state = "stopped".into(); i.since = now; }); }
        keep
    });
    // notice what died
    jobs.retain_mut(|(k, j)| match j.child.try_wait() {
        Ok(Some(_)) => {
            let e = util::mask_creds(j.err.lock().unwrap().trim().lines().filter(|l| !l.trim().is_empty()).last().unwrap_or("ffmpeg stopped"));
            let ran = now - j.started;
            app.log(2, "rtmp", &format!("{k}: stream stopped: {e}"));
            info_mut(k, |i| { i.state = "error".into(); i.error = e.clone(); i.since = now; i.restarts += 1; i.retry_at = now + if ran > 60 { 5 } else { 30 }; });
            false
        }
        _ => true,
    });
    // start what is wanted and not running
    for (k, a) in want {
        if jobs.iter().any(|(jk, _)| *jk == k) { continue }
        let retry = INFO.lock().unwrap().iter().find(|x| x.0 == k).map(|x| x.1.retry_at).unwrap_or(0);
        if now < retry { continue }
        match Command::new(app.ffmpeg()).args(&a).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn() {
            Ok(mut child) => {
                let err = Arc::new(Mutex::new(String::new()));
                if let Some(mut e) = child.stderr.take() { let eb = err.clone(); std::thread::spawn(move || { use std::io::Read; let mut buf = [0u8; 2048]; while let Ok(n) = e.read(&mut buf) { if n == 0 { break } let mut g = eb.lock().unwrap(); g.push_str(&String::from_utf8_lossy(&buf[..n])); if g.len() > 4000 { let c = g.len() - 2000; let c = (c..g.len()).find(|&i| g.is_char_boundary(i)).unwrap_or(0); g.drain(..c); } } }); }
                app.log(0, "rtmp", &format!("{k}: streaming started"));
                info_mut(&k, |i| { i.state = "streaming".into(); i.since = now; i.error.clear(); });
                jobs.push((k, Job { child, sig: a.join("\u{1}"), started: now, err }));
            }
            Err(e) => info_mut(&k, |i| { i.state = "error".into(); i.error = format!("cannot start ffmpeg: {e}"); i.retry_at = now + 30; }),
        }
    }
}

/// Status of every stream (for the settings pages).
pub fn status() -> Json {
    let g = INFO.lock().unwrap();
    Json::Arr(g.iter().map(|(k, i)| Json::obj().with("key", k.as_str()).with("state", i.state.as_str()).with("since", i.since).with("error", i.error.as_str()).with("restarts", i.restarts)).collect())
}

/// Stop everything (program exit).
#[allow(dead_code)]
pub fn stop_all() { for (_, mut j) in JOBS.lock().unwrap().drain(..) { let _ = j.child.kill(); let _ = j.child.wait(); } }
