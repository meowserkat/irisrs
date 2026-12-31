//! Webserver: browser UI, Blue-Iris-style JSON interface (/json), HTTP interface
//! (/image, /mjpg, /admin, /clip, /thumb), users & sessions (MD5 challenge login, Basic auth).
use crate::config::{role_of, Role};
use crate::http::{Body, Request, Response};
use crate::json::Json;
use crate::state::{App, CamCmd, Session};
use crate::util;
use std::io::{Read, Seek, SeekFrom};
use std::sync::atomic::Ordering;
use std::sync::Arc;

const UI: &str = include_str!("ui.html");

struct Auth { user: String, role: Role, admin: bool, cams: String }

fn find_user(app: &App, name: &str) -> Option<Json> { app.cfg().get("users").arr().iter().find(|u| u.get("name").s("") == name).cloned() }

/// Compare secrets in constant time (no timing hints about how much of a password was right).
fn same_secret(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let mut d = (a.len() != b.len()) as u8;
    for i in 0..a.len().max(b.len()) { d |= a.get(i).copied().unwrap_or(0) ^ b.get(i).copied().unwrap_or(1); }
    d == 0
}

// ---------------------------------------------------------------- login throttling
// After 10 wrong passwords from one address within 10 minutes, that address is refused for
// 10 minutes (password guessing would otherwise be unlimited).
const FAIL_LIMIT: u32 = 10;
const FAIL_WINDOW: i64 = 600;
static FAILS: std::sync::Mutex<Vec<(String, u32, i64)>> = std::sync::Mutex::new(Vec::new());
fn peer_ip(r: &Request) -> String { r.peer.rsplit_once(':').map(|x| x.0).unwrap_or(&r.peer).trim_matches(|c| c == '[' || c == ']').to_string() }
fn locked_out(r: &Request) -> bool {
    let ip = peer_ip(r); let now = util::now();
    FAILS.lock().unwrap().iter().any(|(i, n, t)| *i == ip && *n >= FAIL_LIMIT && now - t < FAIL_WINDOW)
}
fn note_failure(app: &App, r: &Request) {
    let ip = peer_ip(r); let now = util::now();
    let mut f = FAILS.lock().unwrap();
    f.retain(|(_, _, t)| now - t < FAIL_WINDOW);
    let n = match f.iter_mut().find(|x| x.0 == ip) { Some(x) => { x.1 += 1; x.2 = now; x.1 } None => { if f.len() < 10_000 { f.push((ip.clone(), 1, now)); } 1 } };
    if n == FAIL_LIMIT { drop(f); app.log(2, "web", &format!("{FAIL_LIMIT} failed logins from {ip}: this address is blocked for {} minutes", FAIL_WINDOW / 60)); }
}
fn note_success(r: &Request) { let ip = peer_ip(r); FAILS.lock().unwrap().retain(|x| x.0 != ip); }

/// A request sent by another web site (cross-site), per the browser's Origin / Sec-Fetch-Site headers.
/// Such requests are not allowed to ride on the browser's saved login (cookie, remembered Basic
/// login, or "no login on the LAN"); they must carry their own session or user/password.
fn cross_site(r: &Request) -> bool {
    if r.header("sec-fetch-site") == Some("cross-site") { return true }
    let Some(o) = r.header("origin") else { return false };
    let oh = o.split_once("://").map(|x| x.1).unwrap_or(o);
    // behind a reverse proxy the original host arrives in X-Forwarded-Host
    ![r.header("host"), r.header("x-forwarded-host")].into_iter().flatten().any(|h| h.eq_ignore_ascii_case(oh))
}

/// The login every new install starts with.
fn is_default_login(u: &Json) -> bool { u.get("name").s("") == "admin" && u.get("password").s("") == "admin" }
/// Everyone knows the default password: it only works in a browser on the server itself, until it is changed.
fn default_login_blocked(u: &Json, r: &Request) -> bool { is_default_login(u) && (!r.is_local() || cross_site(r)) }
const DEFAULT_LOGIN_MSG: &str = "the default password only works on the server itself: open https://localhost:8081/ there (with your port), log in and change the password";

/// Camera / file name taken from a URL: letters, digits, space, - _ . only (no folders, no "..").
fn safe_name(s: &str) -> bool { !s.is_empty() && s.len() <= 128 && !s.starts_with('.') && s.chars().all(|c| c.is_ascii_alphanumeric() || " -_.".contains(c)) }

/// Remembers which password a session was opened with, without keeping the password itself.
fn pw_mark(u: &Json) -> [u8; 32] { util::sha256(u.get("password").s("").as_bytes()) }
/// The session a request was sent with (in the address or the browser cookie).
fn session_id(r: &Request) -> Option<String> { r.q("session").map(String::from).or_else(|| r.cookie("session")) }
/// After an administrator saves the settings: whoever saved them stays logged in, even if they
/// changed their own password. Every other session of a user whose password changed ends.
fn keep_own_session(app: &App, r: &Request, user: &str) {
    let (Some(sid), Some(u)) = (session_id(r), find_user(app, user)) else { return };
    if let Some(s) = app.sessions.lock().unwrap().get_mut(&sid) { if !s.challenge && s.user == user { s.pw = pw_mark(&u); } }
}

fn authenticate(app: &App, r: &Request, body: &Json) -> Option<Auth> {
    let mk = |u: &Json| { let role = role_of(u); Auth { user: u.get("name").s(""), role, admin: role == Role::Admin, cams: u.get("cameras").s("*") } };
    let ok_user = |u: &Json| (!u.get("lan_only").b(false) || r.is_lan()) && !default_login_blocked(u, r);
    let ambient_ok = !cross_site(r);
    // session (sent explicitly in the request, or as the browser cookie for same-site requests)
    let sid = body.get("session").str().map(String::from).or_else(|| r.q("session").map(String::from)).or_else(|| if ambient_ok { r.cookie("session") } else { None });
    if let Some(sid) = sid {
        let mut ss = app.sessions.lock().unwrap();
        if let Some(s) = ss.get_mut(&sid) { if !s.challenge && util::now() - s.last < 7 * 86400 { s.last = util::now(); let u = find_user(app, &s.user)?;
            // the password was changed since this login: the session ends
            if s.pw != pw_mark(&u) { ss.remove(&sid); return None }
            return if ok_user(&u) { Some(mk(&u)) } else { None } } }
    }
    // basic auth / query credentials
    let basic = if ambient_ok { r.header("authorization").and_then(|h| h.strip_prefix("Basic ")).map(|b| String::from_utf8_lossy(&util::b64_decode(b)).to_string())
        .and_then(|s| s.split_once(':').map(|(a, b)| (a.to_string(), b.to_string()))) } else { None };
    let creds = basic.or_else(|| Some((r.q("user")?.to_string(), r.q("pw")?.to_string())));
    if let Some((u, p)) = creds {
        if locked_out(r) { return None }
        match find_user(app, &u) {
            Some(us) if same_secret(&us.get("password").s("\0"), &p) && ok_user(&us) => { note_success(r); return Some(mk(&us)) }
            _ => note_failure(app, r),
        }
    }
    if ambient_ok && app.cfg().get("web").get("lan_no_auth").b(false) && r.is_lan() { return Some(Auth { user: "local".into(), role: Role::Admin, admin: true, cams: "*".into() }) }
    None
}

/// The least role needed for a JSON command. Anything not listed needs an administrator, so a new
/// command is never open to other users by accident.
fn cmd_role(cmd: &str, b: &Json) -> Role {
    match cmd {
        // live viewing (alertlist is limited to the last few minutes for view-only users)
        "logout" | "status" | "camlist" | "layouts" | "maps" | "rtmpstatus" | "alertlist" => Role::Viewer,
        // reviewing and downloading
        "alarmlist" | "alarm" | "alertflag" | "clipflag" | "cliplist" | "timeline" | "recdays" | "recsearch" | "recexport" | "exportjobs" | "exportcancel" | "exportdelete" | "export"
        | "objects" | "search" | "plates" | "bookmark" | "bookmarks" | "cases" | "case" => Role::Reviewer,
        "platelist" if b.get("op").s("list") == "list" => Role::Reviewer,
        _ => Role::Admin,
    }
}

/// The same for the page and file addresses (first part of the path).
fn path_role(seg: &[&str]) -> Role {
    match seg {
        ["image", ..] | ["mjpg", ..] | ["audio", ..] | ["fed", ..] | ["sound", ..] | ["thumb", ..] | ["api", "map", ..] => Role::Viewer,
        ["frame", ..] | ["playback", ..] | ["clip", ..] | ["alertvideo", ..] | ["plates.csv"] | ["api", "event", ..] => Role::Reviewer,
        _ => Role::Admin, // /admin, /api/config, log and audit exports, anything new
    }
}

fn can_see(a: &Auth, cam: &str) -> bool { a.cams == "*" || a.cams.split(',').any(|c| c.trim() == cam) }

pub fn handler(app: Arc<App>) -> Arc<dyn Fn(Request) -> Response + Send + Sync> {
    Arc::new(move |r: Request| route(&app, r))
}

fn route(app: &Arc<App>, r: Request) -> Response {
    let path = r.path.clone();
    if path == "/" || path == "/ui" || path == "/index.html" {
        // the page only changes with a new version: let the browser keep its copy (304) until then
        let etag = format!("\"{}-{:x}\"", crate::VERSION, UI.len());
        if r.header("if-none-match") == Some(etag.as_str()) { return Response::new(304, "text/html; charset=utf-8", Vec::new()).header("ETag", &etag) }
        return Response::new(200, "text/html; charset=utf-8", UI).header("ETag", &etag).header("Cache-Control", "no-cache")
    }
    if path == "/json" {
        let body = Json::parse_request(&String::from_utf8_lossy(&r.body)).unwrap_or_default();
        return Response::json(&json_cmd(app, &r, &body));
    }
    if path == "/axis/lpv" || path == "/lpv" { return crate::lpv::handle(app, &r) }
    if path == "/axis/event" || path == "/camera/event" { return crate::lpv::handle_event(app, &r) }
    let Some(auth) = authenticate(app, &r, &Json::Null) else {
        return Response::new(401, "text/plain", "authentication required").header("WWW-Authenticate", &format!("Basic realm=\"{}\"", app.cfg().get("web").get("realm").s("IrisRS")));
    };
    let seg: Vec<&str> = path.trim_matches('/').split('/').collect();
    // camera and file names in the address: no folders, no "..", no drive letters
    if seg.len() >= 2 && ["image", "mjpg", "audio", "frame", "playback", "thumb", "sound"].contains(&seg[0]) && !safe_name(seg[1]) { return Response::not_found() }
    if auth.role < path_role(&seg) { return Response::new(403, "text/plain", "your user role does not allow this") }
    match seg.as_slice() {
        ["image", cam] => {
            if !can_see(&auth, cam) { return Response::new(403, "text/plain", "forbidden") }
            if *cam == "index" || app.cfg().get("groups").get(cam).str().is_some() { return Response::not_found() }
            let p = app.live_dir().join(format!("{cam}.jpg"));
            if crate::util::file_age(&p).map(|a| a > 5.0).unwrap_or(true) { return Response::new(404, "text/plain", "camera offline") }
            match std::fs::read(&p) { Ok(b) => Response::new(200, "image/jpeg", b), Err(_) => Response::not_found() }
        }
        ["mjpg", cam] | ["mjpg", cam, ..] => {
            if !can_see(&auth, cam) { return Response::new(403, "text/plain", "forbidden") }
            let p = app.live_dir().join(format!("{cam}.jpg"));
            let fps = r.q("fps").and_then(|f| f.parse::<f64>().ok()).unwrap_or(4.0).clamp(0.2, 15.0);
            Response { status: 200, ctype: "multipart/x-mixed-replace; boundary=irisframe".into(), headers: vec![], body: Body::Stream(Box::new(move |s| {
                let mut last = Vec::new(); let mut stale_since: Option<std::time::Instant> = None;
                loop {
                    // stop streaming a frozen picture: end the stream once the camera has sent nothing for 10 s
                    if crate::util::file_age(&p).map(|a| a > 3.0).unwrap_or(true) { let t = *stale_since.get_or_insert_with(std::time::Instant::now); if t.elapsed().as_secs() >= 300 { return } std::thread::sleep(std::time::Duration::from_millis(300)); continue } else { stale_since = None; }
                    if let Ok(b) = std::fs::read(&p) { if b.len() > 100 && b != last && b.ends_with(&[0xFF, 0xD9]) {
                        let h = format!("--irisframe\r\nContent-Type: image/jpeg\r\nContent-Length: {}\r\n\r\n", b.len());
                        if s.write_all(h.as_bytes()).and_then(|_| s.write_all(&b)).and_then(|_| s.write_all(b"\r\n")).is_err() { return }
                        last = b;
                    }}
                    std::thread::sleep(std::time::Duration::from_secs_f64(1.0 / fps));
                }
            }))}
        }
        ["audio", cam] => {
            // live sound: the camera's audio converted to MP3 for the browser (one ffmpeg per listener, ends when they stop)
            if !can_see(&auth, cam) { return Response::new(403, "text/plain", "forbidden") }
            let Some(c) = app.cam_cfg(cam) else { return Response::not_found() };
            let mut c2 = c.clone();
            // Axis only sends sound when asked for it in the stream address
            if c.get("type").s("") == "axis" { for k in ["sub_params", "main_params"] { let p = c.get(k).s(""); if !p.contains("audio=") { c2.set(k, format!("{p}{}audio=1", if p.is_empty() { "" } else { "&" }).as_str()); } } }
            let (main, sub) = crate::camera::stream_urls(&c2);
            let src = if r.q("hq").is_some() { main } else { sub };
            let mut args: Vec<String> = ["-hide_banner", "-loglevel", "error"].map(String::from).to_vec();
            // no "nobuffer" here: audio needs its jitter buffer, without it timing gaps are heard as crackle
            args.extend(crate::camera::input_args(&src));
            // fill timing gaps smoothly (aresample async), optional hiss reduction (System settings → Camera defaults)
            let la = app.cfg().get("live_audio").clone();
            let mut af = String::from("aresample=async=1000:first_pts=0");
            if la.get("denoise").b(false) { af += ",highpass=f=100,afftdn=nr=12:nf=-40"; }
            args.extend(["-vn".into(), "-map".into(), "0:a:0".into(), "-af".into(), af]);
            args.extend(["-c:a", "libmp3lame", "-b:a", "96k", "-ar", "44100", "-ac", "1", "-flush_packets", "1", "-f", "mp3", "-"].map(String::from));
            let ff = app.ffmpeg();
            let cam_s = cam.to_string(); let app2 = app.clone();
            Response { status: 200, ctype: "audio/mpeg".into(), headers: vec![("Cache-Control".into(), "no-store".into())], body: Body::Stream(Box::new(move |s| {
                use std::io::Read;
                let Ok(mut child) = std::process::Command::new(&ff).args(&args).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn() else { return };
                let mut out = child.stdout.take().unwrap(); let mut buf = [0u8; 4096]; let mut sent = 0usize;
                loop { match out.read(&mut buf) { Ok(0) | Err(_) => break, Ok(n) => { if s.write_all(&buf[..n]).is_err() { break } sent += n; } } }
                let _ = child.kill(); let _ = child.wait();
                if sent == 0 {
                    let mut e = String::new(); if let Some(mut er) = child.stderr.take() { let _ = er.read_to_string(&mut e); }
                    app2.log(1, &cam_s, &format!("live audio: {}", if e.contains("matches no streams") || e.contains("does not contain any stream") { "this camera's stream has no sound (turn the microphone/audio on in the camera)".to_string() } else { crate::util::mask_creds(e.trim()) }));
                }
            }))}
        }
        ["fed", server, "image", cam] if auth.cams == "*" => match crate::security::federated_image(app, server, cam) { Some(b) => Response::new(200, "image/jpeg", b), None => Response::not_found() },
        ["api", "map", name] => {
            if name.contains("..") || name.contains('/') || name.contains('\\') { return Response::not_found() }
            let p = app.data.join("maps").join(format!("{name}.img"));
            if r.method == "POST" { if !auth.admin { return Response::new(403, "text/plain", "admin required") } let _ = std::fs::create_dir_all(p.parent().unwrap()); return match std::fs::write(&p, &r.body) { Ok(_) => Response::text("saved"), Err(e) => Response::new(500, "text/plain", e.to_string()) } }
            match std::fs::read(&p) { Ok(b) => Response::new(200, if b.starts_with(b"<svg") || b.starts_with(b"<?xml") { "image/svg+xml" } else if b.starts_with(&[0x89, b'P']) { "image/png" } else { "image/jpeg" }, b), Err(_) => Response::not_found() }
        }
        ["sound", name] => {
            // notification sounds uploaded in Settings (data/sounds)
            if name.contains("..") || name.contains('/') || name.contains('\\') { return Response::not_found() }
            let ct = match name.rsplit('.').next().unwrap_or("").to_ascii_lowercase().as_str() { "wav" => "audio/wav", "mp3" => "audio/mpeg", "aac" => "audio/aac", "m4a" => "audio/mp4", "ogg" | "oga" => "audio/ogg", "flac" => "audio/flac", _ => "application/octet-stream" };
            match std::fs::read(app.db.dir.join("sounds").join(name)) { Ok(b) => Response::new(200, ct, b), Err(_) => Response::not_found() }
        }
        ["thumb", name] => {
            // view-only users get the pictures of motion pop-ups, nothing else
            if auth.role == Role::Viewer && !name.starts_with("alert_") { return Response::new(403, "text/plain", "your user role does not allow this") }
            if name.contains("..") || name.contains('/') || name.contains('\\') { return Response::not_found() }
            // pictures are named <kind>_<camera>_<time>; users limited to some cameras get only theirs
            // (plate pictures carry the plate instead of the camera: look up the sighting)
            if auth.cams != "*" && !if name.starts_with("plate_") { !app.db.plates.query(|p| p.get("image").str() == Some(*name) && can_see(&auth, &p.get("camera").s("")), 1).is_empty() }
                else { thumb_camera(name).map(|c| can_see(&auth, c)).unwrap_or(false) } { return Response::new(403, "text/plain", "forbidden") }
            match std::fs::read(app.db.thumb_path(name)) { Ok(b) => Response::new(200, "image/jpeg", b), Err(_) => Response::not_found() }
        }
        ["frame", cam] => {
            // one JPEG frame from the recordings at unix time `t` (timeline scrub preview)
            if !can_see(&auth, cam) { return Response::new(403, "text/plain", "forbidden") }
            let t: f64 = r.q("t").and_then(|x| x.parse().ok()).unwrap_or(0.0);
            let w: i64 = r.q("w").and_then(|x| x.parse().ok()).unwrap_or(480).clamp(120, 1920);
            let cam_s = cam.to_string(); let now = util::now();
            let c = app.db.clips.query(|c| c.get("camera").s("") == cam_s && c.get("type").s("") == "video" && c.get("folder").s("") != "exports"
                && (t as i64) >= c.get("time").i(0) && (t as i64) < if c.get("recording").b(false) { now } else { c.get("end").i(c.get("time").i(0) + c.get("duration").i(0)) }, 1).pop();
            let Some(c) = c else { return Response::new(404, "text/plain", "no recording at that time") };
            let off = (t - c.get("time").i(0) as f64).max(0.0);
            let out = std::process::Command::new(app.ffmpeg()).args(["-v", "error", "-ss", &format!("{off:.2}"), "-i", &c.get("path").s(""), "-frames:v", "1", "-vf", &format!("scale={w}:-2"), "-q:v", "6", "-f", "image2", "pipe:1"]).output();
            match out { Ok(o) if o.stdout.len() > 100 => Response::new(200, "image/jpeg", o.stdout).header("X-Frame-Time", &format!("{t:.1}")), _ => Response::new(404, "text/plain", "frame not available") }
        }
        ["playback", cam] => {
            // Scroll-back: stream recorded video for `cam` starting at unix time `t` (server-side seek).
            if !can_see(&auth, cam) { return Response::new(403, "text/plain", "forbidden") }
            let t: f64 = r.q("t").and_then(|x| x.parse().ok()).unwrap_or(0.0);
            let cam_s = cam.to_string();
            let mut clips = app.db.clips.query(|c| c.get("camera").s("") == cam_s && c.get("type").s("") == "video" && c.get("folder").s("") != "exports", 100_000);
            clips.sort_by_key(|c| c.get("time").i(0));
            let now = util::now();
            let end_of = |c: &Json| if c.get("recording").b(false) { now } else { c.get("end").i(c.get("time").i(0) + c.get("duration").i(0)) };
            let Some(c) = clips.iter().find(|c| (t as i64) >= c.get("time").i(0) && (t as i64) < end_of(c)).or_else(|| clips.iter().find(|c| c.get("time").i(0) as f64 >= t)).cloned()
                else { return Response::new(404, "text/plain", "no recording at that time") };
            let off = (t - c.get("time").i(0) as f64).max(0.0);
            let path = c.get("path").s(""); let ff = app.ffmpeg();
            Response { status: 200, ctype: "video/mp4".into(), headers: vec![("X-Clip-Start".into(), c.get("time").i(0).to_string()), ("X-Clip-Offset".into(), format!("{off:.2}")), ("X-Clip-Id".into(), c.get("id").i(0).to_string()), ("Access-Control-Expose-Headers".into(), "X-Clip-Start,X-Clip-Offset,X-Clip-Id".into())],
                body: Body::Stream(Box::new(move |s| {
                    let mut child = match std::process::Command::new(ff).args(["-v", "error", "-ss", &format!("{off:.2}"), "-i", &path, "-map", "0:v:0", "-map", "0:a?", "-c", "copy", "-movflags", "frag_keyframe+empty_moov+default_base_moof", "-f", "mp4", "pipe:1"])
                        .stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null()).stdin(std::process::Stdio::null()).spawn() { Ok(c) => c, Err(_) => return };
                    let mut out = child.stdout.take().unwrap(); let mut buf = vec![0u8; 64 * 1024];
                    loop { match out.read(&mut buf) { Ok(0) | Err(_) => break, Ok(n) => if s.write_all(&buf[..n]).is_err() { break } } }
                    let _ = child.kill(); let _ = child.wait();
                }))}
        }
        ["clip", id] => serve_clip(app, &r, &auth, id.trim_end_matches(".mp4").parse().unwrap_or(-1)),
        ["alertvideo", id] => alert_video(app, &r, &auth, id.trim_end_matches(".mp4").parse().unwrap_or(-1)),
        _ => route_more(app, r, &auth, &seg),
    }
}

/// Download the video of one alert as a single MP4: a few seconds before it until a few seconds after
/// it ended, cut from the recording chunks without re-encoding (picture and sound).
fn alert_video(app: &Arc<App>, r: &Request, auth: &Auth, id: i64) -> Response {
    let Some(a) = app.db.alerts.get(id) else { return Response::not_found() };
    let cam = a.get("camera").s("");
    if !can_see(auth, &cam) { return Response::new(403, "text/plain", "forbidden") }
    let pre = r.q("pre").and_then(|v| v.parse::<i64>().ok()).unwrap_or(10).clamp(0, 300);
    let post = r.q("post").and_then(|v| v.parse::<i64>().ok()).unwrap_or(15).clamp(0, 600);
    let t = a.get("time").i(0);
    let end = a.get("end").i(t + 30).max(t + 5);
    let (s, e) = (t - pre, (end + post).min(t + 900));
    let clips = crate::recordings::search(app, s, e, &[cam.clone()]);
    if clips.is_empty() { return Response::new(404, "text/plain; charset=utf-8", "No recording covers this alert (recording was off, or the video has been deleted).") }
    let dir = std::env::temp_dir().join(format!("irisrs-alert-{}", util::rand_hex(6)));
    let _ = std::fs::create_dir_all(&dir);
    let list = dir.join("list.txt"); let out = dir.join("alert.mp4");
    let mut txt = String::from("ffconcat version 1.0\n");
    for c in &clips {
        let (cs, ce) = (c.get("time").i(0), c.get("end").i(0));
        let abs = std::path::absolute(c.get("path").s("")).map(|p| p.to_string_lossy().to_string()).unwrap_or(c.get("path").s(""));
        txt += &format!("file '{}'\n", abs.replace('\\', "/").replace('\'', "'\\''"));
        if s > cs { txt += &format!("inpoint {}\n", s - cs); }
        if e < ce { txt += &format!("outpoint {}\n", e - cs); } else if let Some(cut) = c.get("cut").num() { txt += &format!("outpoint {cut}\n"); }
    }
    let _ = std::fs::write(&list, txt);
    let ok = std::process::Command::new(app.ffmpeg()).args(["-v", "error", "-y", "-f", "concat", "-safe", "0", "-i"]).arg(&list)
        .args(["-map", "0:v:0", "-map", "0:a?", "-c", "copy", "-movflags", "+faststart"]).arg(&out).stdin(std::process::Stdio::null()).output().map(|o| o.status.success()).unwrap_or(false);
    let data = if ok { std::fs::read(&out).ok() } else { None };
    let _ = std::fs::remove_dir_all(&dir);
    let Some(data) = data else { return Response::new(500, "text/plain", "could not cut the video") };
    let name = format!("{cam}_alert_{}.mp4", util::fmt_file_time(t));
    app.log(0, &cam, &format!("alert {id} video downloaded by {} ({:.1} MB)", auth.user, data.len() as f64 / 1e6));
    Response::new(200, "video/mp4", data).header("Content-Disposition", &format!("attachment; filename=\"{name}\""))
}

/// Second half of the URL routes (split so no single function is huge to optimize).
#[allow(unused_variables)]
fn route_more(app: &Arc<App>, r: Request, auth: &Auth, seg: &[&str]) -> Response {
    let auth = auth;
    match seg {
        ["admin"] => {
            if !auth.admin { return Response::new(403, "text/plain", "admin required") }
            let mut msg = vec![];
            if let Some(cam) = r.q("camera") {
                if let Some(st) = app.cam(cam) {
                    for (k, c) in [("trigger", CamCmd::Trigger("http".into())), ("snapshot", CamCmd::Snapshot), ("manrec", CamCmd::RecToggle), ("reset", CamCmd::Reset)] { if r.query.contains_key(k) { st.send(c); msg.push(k) } }
                    if let Some(e) = r.q("enable") { if let Err(e) = set_cam_field(app, cam, "enabled", Json::Bool(e == "1")) { return Response::new(500, "text/plain; charset=utf-8", e) } msg.push("enable") }
                    if let Some(p) = r.q("pause") { st.paused_until.store(if p == "0" { 0 } else { util::now() + p.parse::<i64>().unwrap_or(-1).max(0) * 60 + if p == "-1" { 365 * 86400 } else { 0 } }, Ordering::Relaxed); msg.push("pause") }
                    if let Some(p) = r.q("profile") { st.override_profile.store(p.parse().unwrap_or(0), Ordering::Relaxed); msg.push("profile") }
                } else { return Response::not_found() }
            }
            if let Some(p) = r.q("profile") { if r.q("camera").is_none() { app.cfg.write().unwrap().set("profile", p.parse::<i64>().unwrap_or(1)); if let Err(e) = app.save_cfg() { return Response::new(500, "text/plain; charset=utf-8", e) } msg.push("profile") } }
            if let Some(s) = r.q("signal") { app.cfg.write().unwrap().set("shield", s != "0"); if let Err(e) = app.save_cfg() { return Response::new(500, "text/plain; charset=utf-8", e) } msg.push("signal") }
            Response::text(&format!("ok {}", msg.join(",")))
        }
        ["api", "config", op] => {
            if !auth.admin { return Response::new(403, "text/plain", "admin required") }
            match *op {
                "export" => {
                    let secrets = r.q("secrets") != Some("0");
                    let ex = crate::config::export(&app.cfg(), secrets);
                    let sys: String = app.cfg().get("system_name").s("irisrs").chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect();
                    crate::security::audit(app, &auth.user, &r.peer, "config_export", &Json::obj().with("secrets", secrets));
                    Response::new(200, "application/json", ex.pretty()).header("Content-Disposition", &format!("attachment; filename=\"irisrs-config-{}-{}.json\"", sys, util::fmt_file_time(util::now())))
                }
                "import" => {
                    let mode = r.q("mode").unwrap_or("replace").to_string();
                    let inc = match Json::parse_request(&String::from_utf8_lossy(&r.body)) { Ok(j) => j, Err(e) => return Response::new(400, "text/plain", format!("invalid JSON: {e}")) };
                    match crate::config::import(&app.cfg(), &inc, &mode) {
                        Ok((newc, notes)) => {
                            let bak = crate::config::backup(&app.cfg_path, &app.cfg(), "pre-import");
                            *app.cfg.write().unwrap() = newc; crate::sync_cameras(app); if let Err(e) = app.save_cfg() { return Response::new(500, "text/plain; charset=utf-8", e) }
                            app.log(0, "config", &format!("configuration imported ({mode}) by {}; backup {bak}", auth.user));
                            crate::security::audit(app, &auth.user, &r.peer, "config_import", &Json::obj().with("mode", mode.as_str()).with("backup", bak.as_str()));
                            Response::json(&Json::obj().with("result", "success").with("backup", bak).with("notes", notes))
                        }
                        Err(e) => Response::new(400, "text/plain", e),
                    }
                }
                "backups" => Response::json(&Json::Arr(crate::config::list_backups(&app.cfg_path))),
                "restore" => {
                    let name = r.q("name").unwrap_or("").to_string();
                    if name.contains('/') || name.contains('\\') || name.contains("..") || !crate::config::list_backups(&app.cfg_path).iter().any(|b| b.get("name").s("") == name) { return Response::not_found() }
                    let txt = std::fs::read_to_string(app.cfg_path.with_file_name(&name)).unwrap_or_default();
                    let inc = match Json::parse(&txt) { Ok(j) => j, Err(e) => return Response::new(400, "text/plain", format!("backup is not valid JSON: {e}")) };
                    match crate::config::import(&app.cfg(), &inc, "replace") {
                        Ok((newc, _)) => { let bak = crate::config::backup(&app.cfg_path, &app.cfg(), "pre-restore"); *app.cfg.write().unwrap() = newc; crate::sync_cameras(app); if let Err(e) = app.save_cfg() { return Response::new(500, "text/plain; charset=utf-8", e) }
                            crate::security::audit(app, &auth.user, &r.peer, "config_restore", &Json::obj().with("from", name.as_str()));
                            Response::json(&Json::obj().with("result", "success").with("backup", bak)) }
                        Err(e) => Response::new(400, "text/plain", e),
                    }
                }
                "download" => {
                    let name = r.q("name").unwrap_or("").to_string();
                    if !crate::config::list_backups(&app.cfg_path).iter().any(|b| b.get("name").s("") == name) { return Response::not_found() }
                    match std::fs::read(app.cfg_path.with_file_name(&name)) { Ok(b) => Response::new(200, "application/json", b).header("Content-Disposition", &format!("attachment; filename=\"{name}.json\"")), Err(_) => Response::not_found() }
                }
                _ => Response::not_found(),
            }
        }
        ["api", "config"] => {
            if !auth.admin { return Response::new(403, "text/plain", "admin required") }
            if r.method == "POST" {
                match Json::parse_request(&String::from_utf8_lossy(&r.body)) {
                    Ok(c) if c.get("users").arr().iter().all(|u| role_of(u) != Role::Admin) => Response::new(400, "text/plain", "at least one user must have the Administrator role"),
                    Ok(mut c) if c.get("cameras").arr().iter().all(|c| !c.get("short").s("").is_empty()) => { crate::config::restore(&mut c, &app.cfg()); if let Err(e) = crate::config::check_passwords(&c) { return Response::new(400, "text/plain", e) } crate::config::backup(&app.cfg_path, &app.cfg(), "pre-edit"); *app.cfg.write().unwrap() = c; keep_own_session(app, &r, &auth.user); crate::sync_cameras(app); if let Err(e) = app.save_cfg() { return Response::new(500, "text/plain; charset=utf-8", e) } app.log(0, "config", &format!("configuration updated by {}", auth.user)); Response::text("saved") }
                    Ok(_) => Response::new(400, "text/plain", "every camera needs a short name"),
                    Err(e) => Response::new(400, "text/plain", format!("invalid JSON: {e}")),
                }
            } else { let mut c = (*app.cfg()).clone(); crate::config::redact(&mut c); Response::new(200, "application/json", c.pretty()) } // passwords never leave the server (use Export for a full copy)
        }
        ["api", "event", cam] => {
            // Generic camera event webhook (Axis Event/Action rules "Send notification", AXIS License Plate Verifier, etc.)
            if !can_see(auth, cam) { return Response::new(403, "text/plain", "forbidden") }
            let Some(st) = app.cam(cam) else { return Response::not_found() };
            let body = Json::parse_request(&String::from_utf8_lossy(&r.body)).unwrap_or_default();
            let pick = |keys: &[&str]| -> String { for k in keys { if let Some(v) = r.q(k) { return v.to_string() } let sv = |v: &Json| match v { Json::Str(s) => Some(s.clone()), Json::Num(n) => Some(n.to_string()), _ => None }; if let Some(s) = sv(body.get(k)) { return s } for sub in ["data", "event", "result", "plate"] { if let Some(s) = sv(body.get(sub).get(k)) { return s } } } String::new() };
            let plate = pick(&["plate", "plateText", "plateUTF8", "licensePlate", "license_plate", "text"]);
            if !plate.is_empty() {
                let pr = crate::ai::PlateRead { plate: plate.clone(), confidence: pick(&["confidence", "score"]).parse::<f64>().map(|c| if c > 1.0 { c / 100.0 } else { c }).unwrap_or(0.9),
                    region: pick(&["region", "country", "plateRegion", "plateCountry"]), vehicle_type: pick(&["vehicle", "vehicleType", "carType"]).to_lowercase(),
                    make: pick(&["make", "carMake", "vehicleMake"]), model: pick(&["model", "carModel", "vehicleModel"]), color: pick(&["color", "colour", "carColor", "vehicleColor"]).to_lowercase(), ..Default::default() };
                let jpeg = body.get("image").str().map(util::b64_decode).filter(|j| j.len() > 100).or_else(|| std::fs::read(app.live_dir().join(format!("{cam}.jpg"))).ok());
                let (sight, new) = crate::lpr::record(app, cam, &pr, jpeg.as_deref(), 0);
                if new { crate::security::alarm_for_plate(app, cam, &sight); }
                if new { if let Some(cc) = app.cam_cfg(cam) { crate::actions::fire(app, cc.get("on_plate").arr(), crate::actions::Ctx { cam: cam.to_string(), cam_name: cc.get("name").s(""), kind: "plate".into(), memo: format!("licenseplate {}", sight.get("list").s("")), plate: sight.get("plate").s(""), image: sight.get("image").s(""), extra: sight.clone(), ..Default::default() }); } }
                return Response::json(&ok(sight));
            }
            let memo = { let m = pick(&["memo", "event", "topic", "name"]); if m.is_empty() { "camera event".to_string() } else { m } };
            st.send(CamCmd::Trigger(memo));
            Response::text("ok")
        }
        ["export", "log.txt"] => {
            let mut rows = app.db.log.all();
            rows.sort_by_key(|x| (x.get("time").i(0), x.get("ms").i(0), x.get("id").i(0)));
            let lines = rows.into_iter().map(|mut e| {
                crate::config::redact(&mut e);
                let level = match e.get("level").i(0) { 1 => "WARN", 2 => "ERROR", 3 => "ALERT", _ => "INFO" };
                format!("{}.{:03} {level:>5} {}: {}", util::fmt_time(e.get("time").i(0)), e.get("ms").i(0), e.get("obj").s(""), crate::util::mask_creds(&e.get("msg").s("")))
            });
            text_download(app, &r, auth, "log", lines)
        }
        ["export", "audit.txt"] => {
            let lines = app.db.audit.all().into_iter().map(|x| format!("{}  user={}  ip={}  action={}  detail={}",
                util::fmt_time(x.get("time").i(0)), x.get("user").s(""), x.get("ip").s(""), x.get("action").s(""), x.get("detail").dump()));
            text_download(app, &r, auth, "audit", lines)
        }
        ["plates.csv"] => {
            let mut s = String::from("time,last_seen,plate,camera,list,confidence,vehicle,make,model,color,region,reads\n");
            // cells are quoted, and text starting with = + - @ is prefixed with ' so spreadsheet programs
            // never run plate text (which can come from outside) as a formula
            let cell = |v: String| { let v = if v.starts_with(['=', '+', '-', '@', '\t', '\r']) { format!("'{v}") } else { v }; format!("\"{}\"", v.replace('"', "\"\"")) };
            for p in crate::lpr::search(app, &Json::obj().with("limit", 100000)).into_iter().filter(|p| can_see(auth, &p.get("camera").s(""))) {
                s += &format!("{},{},{},{},{},{:.2},{},{},{},{},{},{}\n", util::fmt_time(p.get("time").i(0)), util::fmt_time(p.get("last_seen").i(0)), cell(p.get("plate").s("")), cell(p.get("camera").s("")), cell(p.get("list").s("")), p.get("confidence").f(0.0), cell(p.get("vehicle").s("")), cell(p.get("make").s("")), cell(p.get("model").s("")), cell(p.get("color").s("")), cell(p.get("region").s("")), p.get("reads").i(1));
            }
            Response::new(200, "text/csv", s).header("Content-Disposition", "attachment; filename=plates.csv")
        }
        _ => Response::not_found(),
    }
}

/// A list of lines as a text file download (Windows line endings, so Notepad shows it properly).
fn text_download(app: &Arc<App>, r: &Request, auth: &Auth, what: &str, lines: impl Iterator<Item = String>) -> Response {
    let mut body = String::new();
    for l in lines { body.push_str(&l.replace(['\r', '\n'], " ")); body.push_str("\r\n"); }
    crate::security::audit(app, &auth.user, &r.peer, &format!("{what}_export"), &Json::obj());
    Response::new(200, "text/plain; charset=utf-8", body).header("Content-Disposition", &format!("attachment; filename=\"irisrs-{what}-{}.txt\"", util::fmt_file_time(util::now())))
}

/// The camera in a picture name: <kind>_<camera>_<yyyymmdd>_<hhmmss>_<random>.jpg
fn thumb_camera(name: &str) -> Option<&str> {
    let mut p = name.rsplitn(4, '_');
    let (_, time, date) = (p.next()?, p.next()?, p.next()?);
    let digits = |s: &str, n: usize| s.len() == n && s.bytes().all(|c| c.is_ascii_digit());
    if !digits(time, 6) || !digits(date, 8) { return None }
    p.next()?.split_once('_').map(|x| x.1).filter(|c| !c.is_empty())
}

/// May this user open this recording, snapshot or export? An export of several cameras needs all of them.
fn can_see_clip(a: &Auth, c: &Json) -> bool {
    let cams = c.get("cameras").arr();
    if c.get("type").s("") == "export" && !cams.is_empty() { return cams.iter().all(|x| can_see(a, &x.s(""))) }
    can_see(a, &c.get("camera").s(""))
}

fn case_item_camera(app: &App, kind: &str, id: i64) -> Option<String> {
    let t = match kind { "clip" => &app.db.clips, "alert" => &app.db.alerts, "plate" => &app.db.plates, "bookmark" => &app.db.bookmarks, _ => return None };
    t.get(id).map(|x| x.get("camera").s(""))
}
fn can_see_case_item(app: &App, a: &Auth, kind: &str, id: i64) -> bool {
    if kind == "clip" { return app.db.clips.get(id).map(|c| can_see_clip(a, &c)).unwrap_or(false) }
    case_item_camera(app, kind, id).map(|c| can_see(a, &c)).unwrap_or(false)
}
/// Users limited to some cameras may open the cases they made, and cases whose evidence is all from
/// their cameras. Everyone else with the role sees every case.
fn can_see_case(app: &App, a: &Auth, c: &Json) -> bool {
    if a.admin || a.cams == "*" || c.get("owner").s("") == a.user { return true }
    let items = c.get("items").arr();
    !items.is_empty() && items.iter().all(|i| can_see_case_item(app, a, &i.get("kind").s(""), i.get("id").i(0)))
}

/// Cameras for a recordings search or export: the requested ones the user may see, or all of theirs
/// when none were named. An empty answer means "none", never "all".
fn allowed_cams(app: &App, a: &Auth, b: &Json) -> Vec<String> {
    let asked = b.get("cameras").arr();
    if asked.is_empty() { app.cfg().get("cameras").arr().iter().map(|c| c.get("short").s("")).filter(|c| can_see(a, c)).collect() }
    else { asked.iter().map(|x| x.s("")).filter(|c| !c.is_empty() && can_see(a, c)).collect() }
}

/// The plate list as a user limited to some cameras may see it: only plates read by their cameras,
/// with the counts, times and picture of those reads.
fn plates_for(app: &App, a: &Auth, rows: Vec<Json>) -> Vec<Json> {
    if a.cams == "*" { return rows }
    let mut seen: std::collections::HashMap<String, (i64, i64, Json)> = Default::default(); // plate -> reads, first seen, newest sighting
    for s in app.db.plates.query(|s| can_see(a, &s.get("camera").s("")), usize::MAX) { // newest first
        let t = s.get("time").i(0);
        let e = seen.entry(s.get("plate").s("")).or_insert_with(|| (0, t, s)); e.0 += 1; e.1 = e.1.min(t);
    }
    rows.into_iter().filter_map(|mut k| {
        let (n, first, s) = seen.get(&k.get("plate").s(""))?;
        k.set("count", *n); k.set("first_seen", *first); k.set("last_seen", s.get("last_seen").clone()); k.set("last_camera", s.get("camera").clone()); k.set("image", s.get("image").clone());
        Some(k)
    }).collect()
}

fn serve_clip(app: &App, r: &Request, auth: &Auth, id: i64) -> Response {
    let Some(c) = app.db.clips.get(id) else { return Response::not_found() };
    if !can_see_clip(auth, &c) { return Response::new(403, "text/plain", "forbidden") }
    let path = c.get("path").s("");
    let Ok(mut f) = std::fs::File::open(&path) else { return Response::not_found() };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    let ctype = if path.ends_with(".jpg") { "image/jpeg" } else { "video/mp4" };
    // "bytes=a-b", "bytes=a-" or the last n bytes "bytes=-n"
    let range = r.header("range").and_then(|h| h.strip_prefix("bytes=")).and_then(|x| x.split(',').next()).and_then(|x| x.trim().split_once('-'));
    let (start, end) = match range {
        Some(("", n)) => { let n: u64 = n.parse().unwrap_or(0).min(len); (len - n, len.saturating_sub(1)) }
        Some((a, b)) => (a.parse().unwrap_or(0), b.parse().unwrap_or(len.saturating_sub(1)).min(len.saturating_sub(1))),
        None => (0, len.saturating_sub(1)),
    };
    if r.header("range").is_some() && (start >= len || end < start) {
        return Response::new(416, "text/plain", "range not satisfiable").header("Content-Range", &format!("bytes */{len}"))
    }
    let ctype = if path.ends_with(".zip") { "application/zip" } else { ctype };
    if r.header("range").is_none() && len > (8 << 20) {
        // large file without Range (downloads, ZIP exports): stream it instead of buffering
        let name: String = c.get("file").s("download").chars().filter(|c| !"\"\\\r\n".contains(*c)).collect();
        return Response { status: 200, ctype: ctype.into(), headers: vec![("Content-Length".into(), len.to_string()), ("Content-Disposition".into(), format!("{}; filename=\"{}\"", if r.q("dl").is_some() || path.ends_with(".zip") { "attachment" } else { "inline" }, name))],
            body: Body::Stream(Box::new(move |s| { let _ = std::io::copy(&mut f, s); })) };
    }
    let n = (end + 1).saturating_sub(start).min(32 << 20);
    let mut buf = vec![0; n as usize];
    let _ = f.seek(SeekFrom::Start(start)); let _ = f.read_exact(&mut buf);
    let partial = r.header("range").is_some();
    let mut resp = Response::new(if partial { 206 } else { 200 }, ctype, buf).header("Accept-Ranges", "bytes");
    if partial { resp = resp.header("Content-Range", &format!("bytes {}-{}/{}", start, start + n - 1, len)); }
    if r.q("dl").is_some() { resp = resp.header("Content-Disposition", &format!("attachment; filename=\"{}\"", c.get("file").s("clip.mp4").chars().filter(|c| !"\"\\\r\n".contains(*c)).collect::<String>())); }
    resp
}

fn set_cam_field(app: &App, cam: &str, key: &str, v: Json) -> Result<(), String> {
    let mut cfg = app.cfg.write().unwrap();
    if let Json::Obj(m) = &mut *cfg { if let Some(Json::Arr(cs)) = m.get_mut("cameras") { for c in cs.iter_mut() { if c.get("short").s("") == cam { c.set(key, v.clone()); } } } }
    drop(cfg); app.save_cfg()
}

fn ok(data: impl Into<Json>) -> Json { Json::obj().with("result", "success").with("data", data.into()) }
fn fail(reason: &str) -> Json { Json::obj().with("result", "fail").with("data", Json::obj().with("reason", reason)) }

fn time_filter(b: &Json) -> (i64, i64) { (b.get("startdate").i(0), { let e = b.get("enddate").i(0); if e == 0 { i64::MAX } else { e } }) }

fn cam_filter(app: &App, b: &Json) -> Vec<String> {
    let c = b.get("camera").s("");
    if c.is_empty() || c == "index" || c == "Index" { return vec![] }
    match app.cfg().get("groups").get(&c) {
        Json::Str(s) if s == "*" => vec![],
        Json::Str(s) => s.split(',').map(|x| x.trim().to_string()).collect(),
        Json::Arr(a) => a.iter().map(|x| x.s("")).collect(),
        _ => vec![c],
    }
}

pub fn json_cmd(app: &Arc<App>, r: &Request, b: &Json) -> Json {
    let cmd = b.get("cmd").s("");
    if cmd == "login" {
        if locked_out(r) { return fail("too many failed logins from this address; try again in 10 minutes") }
        let mut ss = app.sessions.lock().unwrap();
        // logged-in sessions last 7 days of inactivity; unanswered login challenges 2 minutes
        let now = util::now();
        ss.retain(|_, s| now - s.last < if s.challenge { 120 } else { 7 * 86400 });
        if ss.len() > 20_000 { return fail("server busy, try again shortly") }
        if let (Some(sid), Some(resp)) = (b.get("session").str(), b.get("response").str()) {
            if ss.get(sid).map(|s| s.challenge).unwrap_or(false) {
                for u in app.cfg().get("users").arr() {
                    let expect = util::md5_hex(&format!("{}:{}:{}", u.get("name").s(""), sid, u.get("password").s("")));
                    if same_secret(&expect, resp) && (!u.get("lan_only").b(false) || r.is_lan()) {
                        if default_login_blocked(u, r) { return fail(DEFAULT_LOGIN_MSG) }
                        note_success(r);
                        ss.insert(sid.to_string(), Session { user: u.get("name").s(""), admin: role_of(u) == Role::Admin, last: util::now(), challenge: false, pw: pw_mark(u) });
                        app.log(0, "web", &format!("user {} logged in from {}", u.get("name").s(""), r.peer));
                        return Json::obj().with("result", "success").with("session", sid).with("data", Json::obj().with("admin", role_of(u) == Role::Admin).with("role", role_of(u).key()).with("system name", app.cfg().get("system_name").s(""))
                            .with("version", crate::VERSION).with("profiles", app.cfg().get("profile_names").clone()));
                    }
                }
                ss.remove(sid); drop(ss);
                app.log(1, "web", &format!("failed login from {}", r.peer));
                note_failure(app, r);
                return fail("invalid credentials");
            }
        }
        // plain username/password convenience
        if let (Some(u), Some(p)) = (b.get("user").str(), b.get("pw").str()) {
            if let Some(us) = find_user(app, u) { if same_secret(&us.get("password").s("\0"), p) && (!us.get("lan_only").b(false) || r.is_lan()) {
                if default_login_blocked(&us, r) { return fail(DEFAULT_LOGIN_MSG) }
                note_success(r);
                let sid = util::rand_hex(24);
                ss.insert(sid.clone(), Session { user: u.into(), admin: role_of(&us) == Role::Admin, last: util::now(), challenge: false, pw: pw_mark(&us) });
                drop(ss); app.log(0, "web", &format!("user {u} logged in from {}", r.peer));
                return Json::obj().with("result", "success").with("session", sid).with("data", Json::obj().with("admin", role_of(&us) == Role::Admin).with("role", role_of(&us).key()).with("version", crate::VERSION));
            }}
            drop(ss); app.log(1, "web", &format!("failed login from {}", r.peer)); note_failure(app, r);
            return fail("invalid credentials");
        }
        let sid = util::rand_hex(24);
        ss.insert(sid.clone(), Session { user: String::new(), admin: false, last: util::now(), challenge: true, pw: [0; 32] });
        return Json::obj().with("result", "fail").with("session", sid);
    }
    let Some(a) = authenticate(app, r, b) else { return fail("authentication required") };
    macro_rules! need_admin { ($e:expr) => { if a.admin { $e } else { fail("admin required") } } }
    const READ_ONLY: &[&str] = &["svcstatus", "timestatus", "soundlist", "rtmpstatus", "recdays", "fsbrowse", "campresets", "presetfill", "camget", "recsearch", "exportjobs", "timeline", "layouts", "status", "camlist", "alertlist", "cliplist", "objects", "plates", "log", "dbreport", "alarmlist", "health", "stats", "audit", "bookmarks", "cases"];
    if !READ_ONLY.contains(&cmd.as_str()) || (cmd == "status" && (!b.get("signal").is_null() || !b.get("profile").is_null())) || cmd == "search" {
        let mut d = b.clone(); if let Json::Obj(m) = &mut d { m.remove("session"); m.remove("response"); for k in ["pw", "pass", "key", "cert", "pfx", "data"] { m.remove(k); } } crate::config::redact(&mut d);
        crate::security::audit(app, &a.user, &r.peer, &cmd, &d);
    }
    if a.role < cmd_role(&cmd, b) { return fail("your user role does not allow this") }
    match cmd.as_str() {
        "logout" => { if let Some(s) = b.get("session").str() { app.sessions.lock().unwrap().remove(s); } app.log(0, "web", &format!("user {} logged out", a.user)); ok(Json::Null) }
        "maps" => ok(app.cfg().get("maps").clone()),
        "status" => {
            if a.admin {
                if let Some(s) = b.get("signal").num() { app.cfg.write().unwrap().set("shield", s != 0.0); if let Err(e) = app.save_cfg() { return fail(&e) } }
                if let Some(p) = b.get("profile").num() { app.cfg.write().unwrap().set("profile", p as i64); if b.get("hold").b(false) { app.hold_profile.store(p as i64, Ordering::Relaxed) } else { app.hold_profile.store(0, Ordering::Relaxed) } if let Err(e) = app.save_cfg() { return fail(&e) } }
            }
            let load = std::fs::read_to_string("/proc/loadavg").ok().and_then(|s| s.split_whitespace().next().map(String::from)).unwrap_or_default();
            ok(Json::obj().with("signal", if app.shield() { "1" } else { "0" }).with("profile", app.profile()).with("lock", app.hold_profile.load(Ordering::Relaxed) > 0)
                .with("uptime", app.uptime()).with("version", crate::VERSION).with("system name", app.cfg().get("system_name").s("")).with("load", load)
                .with("clips", app.db.clips.len()).with("alerts", app.db.alerts.len()).with("storage", crate::services::folder_usage(app))
                .with("profile_names", app.cfg().get("profile_names").clone())
                .with("user", a.user.as_str()).with("role", a.role.key())
                .with("default_password", a.admin && app.cfg().get("users").arr().iter().any(is_default_login)))
        }
        "camlist" => {
            let mut out = vec![];
            for g in app.cfg().get("groups").keys().into_iter().filter(|g| !app.cfg().get("groups").get(g).s("x").trim().is_empty()) { out.push(Json::obj().with("optionDisplay", g.as_str()).with("optionValue", g.as_str()).with("group", app.cfg().get("groups").get(&g).clone())); }
            for c in app.cfg().get("cameras").arr() {
                let s = c.get("short").s(""); if !can_see(&a, &s) { continue }
                let st = app.cam(&s);
                let (online, fps, lvl, mut err, zones, clip, restarts) = st.as_ref().map(|x| { let t = x.status.lock().unwrap(); (t.online, t.fps, t.motion_level, t.error.clone(), t.zones.clone(), t.clip.clone(), t.restarts) }).unwrap_or_default();
                let age = util::file_age(&app.live_dir().join(format!("{s}.jpg"))).unwrap_or(9999.0);
                let online = online && age < 5.0;
                if !online && age < 9000.0 && err.is_empty() { err = format!("no picture from the camera for {:.0} s (camera restarting or network problem)", age); }
                out.push(Json::obj().with("optionDisplay", c.get("name").s(&s)).with("optionValue", s.as_str()).with("isEnabled", c.get("enabled").b(true)).with("isOnline", online)
                    .with("isTriggered", st.as_ref().map(|x| x.triggered.load(Ordering::Relaxed)).unwrap_or(false)).with("isRecording", st.as_ref().map(|x| x.recording.load(Ordering::Relaxed)).unwrap_or(false))
                    .with("isManRec", st.as_ref().map(|x| x.manual_rec.load(Ordering::Relaxed)).unwrap_or(false)).with("isPaused", st.as_ref().map(|x| x.paused_until.load(Ordering::Relaxed) > util::now()).unwrap_or(false))
                    .with("isActive", app.cam_active(&s)).with("FPS", fps).with("motionLevel", lvl).with("zones", zones).with("error", err).with("clip", clip).with("restarts", restarts)
                    .with("ptz", c.get("ptz").get("type").s("none") != "none").with("ai", c.get("ai").get("enabled").b(false)).with("lpr", c.get("ai").get("lpr").b(false))
                    .with("width", c.get("analysis").get("width").i(320)).with("height", c.get("analysis").get("height").i(180)).with("recmode", app.cam_cfg(&s).map(|r| r.get("record").get("mode").s("")).unwrap_or_default())
                    .with("notify", app.cam_cfg(&s).map(|r| { let n = r.get("motion_notify"); Json::obj().with("popup", n.get("popup").b(false)).with("window", n.get("window").b(false)).with("sound", n.get("sound").b(true)).with("sound_file", n.get("sound_file").s("")).with("volume", n.get("volume").i(80)).with("cooldown", n.get("cooldown_s").i(120)) }).unwrap_or(Json::Null))
                    .with("recError", st.as_ref().map(|x| x.status.lock().unwrap().rec_error.clone()).unwrap_or_default()).with("recSub", st.as_ref().map(|x| x.status.lock().unwrap().rec_sub).unwrap_or(false)));
            }
            if b.get("federated").b(true) { out.extend(crate::security::federated_cameras(app)); }
            ok(out)
        }
        "camconfig" => need_admin!({
            let cam = b.get("camera").s(""); let Some(st) = app.cam(&cam) else { return fail("no such camera") };
            if let Some(v) = b.get("enable").num() { if let Err(e) = set_cam_field(app, &cam, "enabled", Json::Bool(v != 0.0)) { return fail(&e) } }
            if let Some(v) = b.get("pause").num() { st.paused_until.store(if v == 0.0 { 0 } else if v < 0.0 { util::now() + 365 * 86400 } else { util::now() + v as i64 }, Ordering::Relaxed); }
            if b.get("reset").b(false) { st.send(CamCmd::Reset); }
            if let Some(v) = b.get("manrec").num() { st.send(if v != 0.0 { CamCmd::RecStart } else { CamCmd::RecStop }); }
            if let Some(v) = b.get("profile").num() { st.override_profile.store(v as i64, Ordering::Relaxed); }
            if b.get("snapshot").b(false) { st.send(CamCmd::Snapshot); }
            if b.get("analyze").b(false) { st.send(CamCmd::Analyze); }
            ok(app.cam_cfg(&cam).map(|mut c| { crate::config::redact(&mut c); c }))
        }),
        "trigger" => need_admin!({ let cam = b.get("camera").s(""); match app.cam(&cam) { Some(st) => { st.send(CamCmd::Trigger(b.get("memo").s("json"))); ok(Json::Null) } None => fail("no such camera") } }),
        "ptz" => { let cam = b.get("camera").s(""); if !can_see(&a, &cam) { return fail("forbidden") }
            let button = b.get("button").s(&b.get("command").s("stop"));
            let c = match button.parse::<i64>() { Ok(n) => ["left", "right", "up", "down", "home", "zoomin", "zoomout"].get(n as usize).map(|s| s.to_string()).unwrap_or(format!("preset{}", n - 100)), Err(_) => button };
            match crate::ptz::command(app, &cam, &c) { Ok(m) => ok(m.as_str()), Err(e) => fail(&e) } }
        "alertlist" => {
            let cams = cam_filter(app, b); let (s, e) = time_filter(b);
            let show_cancelled = b.get("view").s("") == "all" || b.get("cancelled").b(false);
            let flagged = b.get("view").s("") == "flagged";
            if a.role == Role::Viewer {
                // only what a motion pop-up needs: the last few minutes, without the recording
                let since = util::now() - 300;
                return ok(app.db.alerts.query(|x| can_see(&a, &x.get("camera").s("")) && x.get("time").i(0) >= since && !x.get("cancelled").b(false), 20).into_iter()
                    .map(|mut x| { x.set("clip", Json::Null); x }).collect::<Vec<_>>());
            }
            ok(app.db.alerts.query(|x| (cams.is_empty() || cams.contains(&x.get("camera").s(""))) && can_see(&a, &x.get("camera").s("")) && x.get("time").i(0) >= s && x.get("time").i(0) <= e
                && (show_cancelled || !x.get("cancelled").b(false)) && (!flagged || x.get("flagged").b(false)), b.get("limit").i(500) as usize))
        }
        "alertflag" | "clipflag" => { let id = b.get("id").i(0); let t = if cmd == "alertflag" { &app.db.alerts } else { &app.db.clips };
            if !t.get(id).map(|x| can_see(&a, &x.get("camera").s(""))).unwrap_or(false) { return fail("not found") }
            match t.update(id, |x| { x.set("flagged", b.get("flag").b(true)); x.set("protected", b.get("flag").b(true)); }) { Some(v) => ok(v), None => fail("not found") } }
        "cliplist" => {
            let cams = cam_filter(app, b); let (s, e) = time_filter(b);
            let ty = b.get("type").s("");
            ok(app.db.clips.query(|x| (cams.is_empty() || cams.contains(&x.get("camera").s(""))) && can_see(&a, &x.get("camera").s("")) && x.get("time").i(0) >= s && x.get("time").i(0) <= e && (ty.is_empty() || x.get("type").s("") == ty), b.get("limit").i(500) as usize))
        }
        "delclip" | "delalert" => need_admin!({
            let id = b.get("id").i(0);
            if cmd == "delclip" { if let Some(c) = app.db.clips.get(id) { if let Err(e) = crate::services::remove_video(&c.get("path").s("")) { return fail(&format!("the file could not be deleted: {e}")) } } app.db.clips.delete(id); } else { app.db.alerts.delete(id); }
            ok(Json::Null)
        }),
        "objects" => { let cams = cam_filter(app, b); let (s, e) = time_filter(b); let label = b.get("label").s("");
            ok(app.db.objects.query(|x| (cams.is_empty() || cams.contains(&x.get("camera").s(""))) && can_see(&a, &x.get("camera").s("")) && x.get("time").i(0) >= s && x.get("time").i(0) <= e && (label.is_empty() || x.get("label").s("") == label), b.get("limit").i(500) as usize)) }
        "search" => { let mut res = crate::search::run(app, &b.get("query").s(""), b.get("limit").i(200) as usize);
            if a.cams != "*" { if let Json::Obj(m) = &mut res { for v in m.values_mut() { if let Json::Arr(items) = v { items.retain(|x| x.get("camera").is_null() || can_see(&a, &x.get("camera").s(""))); } } } }
            ok(res) }
        "plates" => { let mut q = b.clone(); if q.get("start").is_null() { q.set("start", b.get("startdate").i(0)); } ok(crate::lpr::search(app, &q).into_iter().filter(|p| can_see(&a, &p.get("camera").s(""))).collect::<Vec<_>>()) }
        "platelist" => {
            match b.get("op").s("list").as_str() {
                "list" => { let l = b.get("list").s(""); ok(plates_for(app, &a, app.db.known_plates.query(|k| l.is_empty() || k.get("list").s("") == l, 100000))) }
                "add" | "update" => need_admin!({
                    let plate = crate::lpr::normalize(&b.get("plate").s(""));
                    if plate.is_empty() { return fail("plate required") }
                    let ex = app.db.known_plates.query(|k| k.get("plate").s("") == plate, 1).pop();
                    let apply = |k: &mut Json| { for f in ["list", "name", "notes", "make", "model", "color"] { if !b.get(f).is_null() { k.set(f, b.get(f).clone()); } } };
                    match ex { Some(k) => ok(app.db.known_plates.update(k.get("id").i(0), apply)),
                        None => { let mut k = Json::obj().with("plate", plate.as_str()).with("list", "new").with("count", 0).with("first_seen", Json::Null); apply(&mut k); let id = app.db.known_plates.insert(k); ok(app.db.known_plates.get(id)) } }
                }),
                "delete" => need_admin!({ for id in b.get("ids").arr() { app.db.known_plates.delete(id.i(0)); } ok(Json::Null) }),
                "zero" => need_admin!({ for id in b.get("ids").arr() { app.db.known_plates.update(id.i(0), |k| { k.set("count", 0); k.set("image", Json::Null); }); } ok(Json::Null) }),
                _ => fail("unknown op"),
            }
        }
        "log" => ok(app.db.log.query(|_| true, b.get("limit").i(300) as usize).into_iter().map(|mut e| { crate::config::redact(&mut e); let m = crate::util::mask_creds(&e.get("msg").s("")); e.set("msg", m); e }).collect::<Vec<_>>()),
        "sysconfig" => need_admin!({
            if let Some(v) = b.get("schedule").num() { let mut c = app.cfg.write().unwrap(); let mut s = c.get("schedule").clone(); s.set("enabled", v != 0.0); c.set("schedule", s); drop(c); if let Err(e) = app.save_cfg() { return fail(&e) } }
            let c = app.cfg(); ok(Json::obj().with("schedule", c.get("schedule").get("enabled").b(false)).with("shield", c.get("shield").b(true)).with("profile", c.get("profile").i(1)).with("ai", c.get("ai").get("provider").s("")))
        }),
        "testaction" => need_admin!({
            let set = b.get("set").s("");
            crate::actions::fire(app, &[Json::from(set.as_str())], crate::actions::Ctx { cam: b.get("camera").s("test"), kind: "test".into(), memo: "test".into(), ..Default::default() });
            ok(Json::Null)
        }),
        "axisprobe" => need_admin!({ let mut v = axis_probe(app, b); crate::config::redact(&mut v); v }),
        _ => json_cmd_more(app, r, b, &a, &cmd),
    }
}

/// Query an Axis device (VAPIX) for model/firmware/PTZ and return a ready-to-use camera config.
fn axis_probe(app: &App, b: &Json) -> Json {
    let (host, user, pass) = (b.get("host").s(""), b.get("user").s(""), b.get("pass").s(""));
    if host.is_empty() { return fail("host required") }
    let auth = if user.is_empty() { None } else { Some((user.clone(), pass.clone())) };
    let url = format!("http://{host}/axis-cgi/basicdeviceinfo.cgi");
    let mut r = crate::http::ClientReq::new("POST", &url);
    r.auth = auth.clone(); r.timeout_s = 8;
    r.headers.push(("Content-Type".into(), "application/json".into()));
    r.body = Some(br#"{"apiVersion":"1.0","method":"getAllProperties"}"#.to_vec());
    let info = match app.client.send(r) { Ok((200, b)) => Json::parse(&String::from_utf8_lossy(&b)).unwrap_or_default(), Ok((c, _)) => return fail(&format!("device answered HTTP {c} (check user/password)")), Err(e) => return fail(&e) };
    let p = info.get("data").get("propertyList").clone();
    let purl = format!("http://{host}/axis-cgi/param.cgi?action=list&group=Properties.PTZ.PTZ,Properties.Image.Resolution,ImageSource.NbrOfSources");
    let mut r2 = crate::http::ClientReq::new("GET", &purl); r2.auth = auth; r2.timeout_s = 8;
    let params = app.client.send(r2).map(|(_, b)| String::from_utf8_lossy(&b).to_string()).unwrap_or_default();
    let val = |k: &str| params.lines().find(|l| l.trim_start_matches("root.").starts_with(k)).and_then(|l| l.split_once('=')).map(|x| x.1.trim().to_string()).unwrap_or_default();
    let ptz = val("Properties.PTZ.PTZ") == "yes";
    let model = p.get("ProdNbr").s(&p.get("ProdShortName").s("axis"));
    let short = format!("axis{}", host.rsplit('.').next().unwrap_or("1"));
    let cam = crate::config::camera_template()
        .with("short", short.as_str()).with("name", format!("{} {}", p.get("Brand").s("AXIS"), model)).with("type", "axis").with("url", "")
        .with("host", host.as_str()).with("user", user.as_str()).with("pass", pass.as_str())
        .with("ptz", Json::obj().with("type", if ptz { "axis" } else { "none" }).with("speed", 50).with("pulse_ms", 400));
    ok(Json::obj().with("model", model).with("product", p.get("ProdFullName").s("")).with("serial", p.get("SerialNumber").s("")).with("firmware", p.get("Version").s(""))
        .with("ptz", ptz).with("resolutions", val("Properties.Image.Resolution")).with("sources", val("ImageSource.NbrOfSources")).with("camera_config", cam))
}

trait IntoOk { fn into_ok(self) -> Json; }
impl IntoOk for Json { fn into_ok(self) -> Json { ok(self) } }

/// Second half of the JSON command set (split so no single function is huge to optimize).
fn json_cmd_more(app: &Arc<App>, r: &Request, b: &Json, a: &Auth, cmd: &str) -> Json {
    macro_rules! need_admin { ($e:expr) => { if a.admin { $e } else { fail("admin required") } } }
    match cmd {
        "alarmlist" => { let st = b.get("state").s("open");
            let mut v = app.db.alarms.query(|x| match st.as_str() { "open" => x.get("state").s("") != "closed", "all" => true, s => x.get("state").s("") == s } && can_see(&a, &x.get("camera").s("")), b.get("limit").i(500) as usize);
            v.sort_by(|x, y| x.get("state").s("").eq("active").cmp(&y.get("state").s("").eq("active")).reverse().then(x.get("priority").i(99).cmp(&y.get("priority").i(99))).then(y.get("time").i(0).cmp(&x.get("time").i(0))));
            ok(v) }
        "alarm" => { if !app.db.alarms.get(b.get("id").i(0)).map(|x| can_see(&a, &x.get("camera").s(""))).unwrap_or(false) { return fail("bad id") }
            match crate::security::alarm_action(app, b.get("id").i(0), &b.get("action").s(""), &a.user, &b.get("comment").s("")) { Some(v) => ok(v), None => fail("bad id or action (ack|investigate|close|reopen|forward)") } }
        "raisealarm" => need_admin!({ let id = crate::security::raise_alarm(app, &b.get("camera").s(""), b.get("priority").i(5), &b.get("title").s("Manual alarm"), "manual", 0, &b.get("image").s("")); ok(app.db.alarms.get(id)) }),
        "bookmark" => { let cam = b.get("camera").s(""); if !can_see(&a, &cam) { return fail("forbidden") }
            let img = Some(&cam).filter(|c| safe_name(c)).and_then(|c| std::fs::read(app.live_dir().join(format!("{c}.jpg"))).ok()).map(|j| app.db.save_thumb(&j, &format!("bm_{cam}")));
            let t = b.get("time").i(util::now());
            let clip = app.db.clips.query(|c| c.get("camera").s("") == cam && c.get("time").i(0) <= t && (c.get("recording").b(false) || c.get("end").i(0) >= t), 1).pop().map(|c| c.get("id").i(0));
            let id = app.db.bookmarks.insert(Json::obj().with("camera", cam.as_str()).with("time", t).with("text", b.get("text").s("")).with("user", a.user.as_str()).with("image", img).with("clip", clip).with("protected", true));
            if let Some(c) = clip { app.db.clips.update(c, |x| { x.set("protected", true); }); }
            ok(app.db.bookmarks.get(id)) }
        "bookmarks" => { let cams = cam_filter(app, b); let (s, e) = time_filter(b); let txt = b.get("text").s("").to_lowercase();
            ok(app.db.bookmarks.query(|x| (cams.is_empty() || cams.contains(&x.get("camera").s(""))) && can_see(&a, &x.get("camera").s("")) && x.get("time").i(0) >= s && x.get("time").i(0) <= e && (txt.is_empty() || x.get("text").s("").to_lowercase().contains(&txt)), 1000)) }
        "delbookmark" => need_admin!({ app.db.bookmarks.delete(b.get("id").i(0)); ok(Json::Null) }),
        "audit" => need_admin!(ok(app.db.audit.query(|x| { let u = b.get("user").s(""); let c = b.get("action").s(""); (u.is_empty() || x.get("user").s("") == u) && (c.is_empty() || x.get("action").s("") == c) && x.get("time").i(0) >= b.get("startdate").i(0) }, b.get("limit").i(1000) as usize))),
        "health" => ok(crate::security::health_report(app)),
        "stats" => { let (s, e) = time_filter(b); let s = if s == 0 { util::now() - 86400 } else { s }; ok(crate::security::stats(app, &b.get("camera").s(""), s, e, b.get("bucket").i(3600))) }
        "cases" => ok(app.db.cases.query(|c| can_see_case(app, a, c) && (b.get("state").s("").is_empty() || c.get("state").s("") == b.get("state").s("")), 1000)),
        "case" => {
            if b.get("op").s("get") != "create" && !app.db.cases.get(b.get("id").i(0)).map(|c| can_see_case(app, a, &c)).unwrap_or(false) { return fail("case not found") }
            match b.get("op").s("get").as_str() {
                "create" => { let id = app.db.cases.insert(Json::obj().with("title", b.get("title").s("Untitled case")).with("description", b.get("description").s("")).with("state", "open").with("owner", a.user.as_str()).with("items", Json::Arr(vec![])).with("notes", Json::Arr(vec![])).with("custody", Json::Arr(vec![])));
                    crate::security::case_log(app, id, &a.user, "create", ""); ok(app.db.cases.get(id)) }
                "get" => match app.db.cases.get(b.get("id").i(0)) { Some(c) => ok(c), None => fail("not found") },
                "add" | "remove" => { let (id, kind, iid) = (b.get("id").i(0), b.get("kind").s(""), b.get("item").i(0));
                    if !["clip", "alert", "plate", "bookmark"].contains(&kind.as_str()) { return fail("kind must be clip|alert|plate|bookmark") }
                    let add = b.get("op").s("") == "add";
                    if add && !can_see_case_item(app, a, &kind, iid) { return fail(&format!("{kind} not found")) }
                    let r2 = app.db.cases.update(id, |c| { let mut items: Vec<Json> = c.get("items").arr().iter().filter(|x| !(x.get("kind").s("") == kind && x.get("id").i(0) == iid)).cloned().collect(); if add { items.push(Json::obj().with("kind", kind.as_str()).with("id", iid)); } c.set("items", items); });
                    if add && kind == "clip" { app.db.clips.update(iid, |x| { x.set("protected", true); }); }
                    crate::security::case_log(app, id, &a.user, &b.get("op").s(""), &format!("{kind} #{iid}")); match r2 { Some(_) => ok(app.db.cases.get(id)), None => fail("case not found") } }
                "note" => { let id = b.get("id").i(0); app.db.cases.update(id, |c| { let mut n = c.get("notes").clone(); n.push(Json::obj().with("time", util::now()).with("user", a.user.as_str()).with("text", b.get("text").s(""))); c.set("notes", n); });
                    crate::security::case_log(app, id, &a.user, "note", ""); ok(app.db.cases.get(id)) }
                "close" | "reopen" => { let id = b.get("id").i(0); let s = if b.get("op").s("") == "close" { "closed" } else { "open" }; app.db.cases.update(id, |c| { c.set("state", s); }); crate::security::case_log(app, id, &a.user, s, ""); ok(app.db.cases.get(id)) }
                "export" => need_admin!(match crate::security::export_case(app, b.get("id").i(0), &a.user, b.get("blur").b(false)) { Ok(v) => ok(v), Err(e) => fail(&e) }),
                _ => fail("op must be create|get|add|remove|note|close|reopen|export"),
            }
        }
        "verify" => need_admin!(ok(crate::security::verify_package(app, &b.get("folder").s("")))),
        "hotlist" => need_admin!(ok(Json::obj().with("imported", crate::security::import_hotlist(app, &b.get("csv").s(""), &b.get("list").s("badplates"))))),
        "timeline" => {
            // recorded segments + alert markers for a camera over [start,end]
            let cam = b.get("camera").s(""); if !can_see(&a, &cam) { return fail("forbidden") }
            let now = util::now(); let (s, e) = (b.get("start").i(now - 3600), b.get("end").i(now));
            let segs: Vec<Json> = app.db.clips.query(|c| c.get("camera").s("") == cam && c.get("type").s("") == "video" && c.get("folder").s("") != "exports" && c.get("time").i(0) <= e
                && (c.get("recording").b(false) || c.get("end").i(0) >= s), 10_000).into_iter()
                .filter(|c| std::path::Path::new(&c.get("path").s("")).exists())
                .map(|c| Json::obj().with("id", c.get("id").i(0)).with("start", c.get("time").i(0)).with("end", if c.get("recording").b(false) { now } else { c.get("end").i(0) }).with("recording", c.get("recording").b(false))).collect();
            let alerts: Vec<Json> = app.db.alerts.query(|x| x.get("camera").s("") == cam && x.get("time").i(0) >= s && x.get("time").i(0) <= e && !x.get("cancelled").b(false), 2000).into_iter()
                .map(|x| Json::obj().with("time", x.get("time").i(0)).with("memo", x.get("memo").s(&x.get("reason").s(""))).with("id", x.get("id").i(0))).collect();
            let bms: Vec<Json> = app.db.bookmarks.query(|x| x.get("camera").s("") == cam && x.get("time").i(0) >= s && x.get("time").i(0) <= e, 2000).into_iter()
                .map(|x| Json::obj().with("time", x.get("time").i(0)).with("text", x.get("text").s(""))).collect();
            let motion: Vec<Json> = app.db.motion.query(|x| x.get("camera").s("") == cam && x.get("time").i(0) >= s - 60 && x.get("time").i(0) <= e, 100_000).into_iter()
                .map(|x| Json::obj().with("time", x.get("time").i(0)).with("max", x.get("max").f(0.0)).with("avg", x.get("avg").f(0.0))).collect();
            ok(Json::obj().with("camera", cam.as_str()).with("start", s).with("end", e).with("now", now).with("segments", segs).with("motion", motion).with("alerts", alerts).with("bookmarks", bms))
        }
        "layouts" => ok(app.cfg().get("layouts").clone()),
        "layout" => need_admin!({
            // save | delete a named layout: {name, pattern, tiles:[short|null,...]}
            let name = b.get("name").s(""); if name.is_empty() { return fail("name required") }
            let mut cfg = app.cfg.write().unwrap();
            let mut ls: Vec<Json> = cfg.get("layouts").arr().iter().filter(|l| l.get("name").s("") != name).cloned().collect();
            if b.get("op").s("save") == "save" { ls.push(Json::obj().with("name", name.as_str()).with("pattern", b.get("pattern").s("4")).with("tiles", b.get("tiles").clone()).with("user", a.user.as_str())); }
            ls.sort_by_key(|l| l.get("name").s(""));
            cfg.set("layouts", ls.clone()); drop(cfg); if let Err(e) = app.save_cfg() { return fail(&e) }
            ok(ls)
        }),
        "recsearch" => {
            let (st, en) = (b.get("start").i(util::now() - 3600), b.get("end").i(util::now()));
            let cams = allowed_cams(app, a, b);
            // an administrator without any configured cameras can still find recordings of deleted ones
            let all = a.cams == "*" && b.get("cameras").arr().is_empty();
            let clips = if cams.is_empty() && !all { vec![] } else { crate::recordings::search(app, st, en, &cams) };
            ok(Json::obj().with("start", st).with("end", en).with("summary", crate::recordings::summary(&clips, st, en)).with("clips", clips))
        }
        "recexport" => {
            let cams = allowed_cams(app, a, b);
            if cams.is_empty() && !(a.cams == "*" && b.get("cameras").arr().is_empty()) { return fail("no recordings in that range") }
            match crate::recordings::export(app, b.get("start").i(0), b.get("end").i(0), cams, &b.get("mode").s("joined"), &a.user) { Ok(j) => ok(j), Err(e) => fail(&e) }
        }
        "exportjobs" => ok(Json::obj().with("jobs", app.db.clips.query(|c| c.get("type").s("") == "export" && !c.get("range_start").is_null() && (a.admin || c.get("user").s("") == a.user), 50)).with("keep_hours", app.cfg().get("exports_keep_hours").i(12))),
        "exportcancel" | "exportdelete" if !a.admin && app.db.clips.get(b.get("id").i(-1)).map(|c| c.get("user").s("") != a.user).unwrap_or(true) => fail("only an administrator or the user who made this export can do that"),
        "exportcancel" => { let id = b.get("id").i(-1); if crate::recordings::cancel(id) { ok("cancelling") } else { fail("this export is not running") } }
        "exportdelete" => match crate::recordings::delete(app, b.get("id").i(-1)) { Ok(()) => { app.log(0, "export", &format!("export {} deleted by {}", b.get("id").i(-1), a.user)); ok(Json::Null) } Err(e) => fail(&e) },
        "exportkeep" => need_admin!({ let h = b.get("hours").i(12).clamp(0, 24 * 365); { let mut c = app.cfg.write().unwrap(); c.set("exports_keep_hours", h); } if let Err(e) = app.save_cfg() { return fail(&e) } crate::recordings::prune(app); ok(h) }),
        "storagecfg" => need_admin!({
            // get / set the recordings root, per-area folders (blank = inside the root), limits and chunk length
            let writable = |p: &str| -> Result<(), String> { let test = std::path::Path::new(p).join(".irisrs-write-test"); std::fs::create_dir_all(p).and_then(|_| std::fs::write(&test, b"ok")).map(|_| { let _ = std::fs::remove_file(&test); }).map_err(|e| format!("cannot write to {p}: {e}")) };
            if b.get("op").s("get") == "set" {
                let mut errs = vec![];
                let mut cfg = (*app.cfg()).clone();
                if let Some(root) = b.get("root").str() {
                    let eff = if root.trim().is_empty() { crate::config::default_recordings_root() } else { root.trim().to_string() };
                    match writable(&eff) { Ok(()) => cfg.set("recordings_root", root.trim()), Err(e) => { errs.push(format!("recordings root: {e}")); &mut cfg } };
                }
                let mut st = cfg.get("storage").clone();
                for k in ["new", "stored", "alerts", "exports", "evidence"] {
                    let mut f = st.get(k).clone(); if f.is_null() { f = Json::obj().with("max_gb", 0).with("max_age_days", 0).with("on_full", "delete"); }
                    if b.get("all_under_root").b(false) { f.set("path", ""); }
                    else if let Some(p) = b.get("paths").get(k).str() { let p = p.trim(); if p.is_empty() { f.set("path", ""); } else { match writable(p) { Ok(()) => { f.set("path", p); } Err(e) => errs.push(format!("{k}: {e}")) } } }
                    for key in ["max_gb", "max_age_days"] { if let Some(v) = b.get(key).get(k).num() { f.set(key, v); } }
                    if let Some(v) = b.get("on_full").get(k).str() { if v == "delete" || (v == "move:stored" && k != "stored") { f.set("on_full", v); } }
                    st.set(k, f);
                }
                if !errs.is_empty() { return fail(&errs.join("; ")) }
                cfg.set("storage", st);
                if !b.get("disk_guard").is_null() { let dg = b.get("disk_guard"); cfg.set("disk_guard", Json::obj().with("enabled", dg.get("enabled").b(true)).with("min_free_pct", dg.get("min_free_pct").f(10.0).clamp(1.0, 90.0))); }
                if let Some(m) = b.get("chunk_minutes").num() { let mut r = cfg.get("recording").clone(); r.set("chunk_minutes", m.clamp(1.0, 1440.0)); cfg.set("recording", r); }
                crate::config::backup(&app.cfg_path, &app.cfg(), "pre-edit");
                *app.cfg.write().unwrap() = cfg; if let Err(e) = app.save_cfg() { return fail(&e) }
            }
            let c = app.cfg();
            let mut paths = Json::obj();
            for k in ["new", "stored", "alerts", "exports", "evidence"] { let f = c.get("storage").get(k); paths.set(k, Json::obj().with("path", f.get("path").s("")).with("effective", app.folder(k).to_string_lossy().to_string()).with("max_gb", f.get("max_gb").f(0.0)).with("max_age_days", f.get("max_age_days").f(0.0)).with("on_full", f.get("on_full").s("delete"))); }
            ok(Json::obj().with("root", c.get("recordings_root").s("")).with("root_effective", app.recordings_root().to_string_lossy().to_string()).with("root_default", crate::config::default_recordings_root())
                .with("paths", paths).with("chunk_minutes", c.get("recording").get("chunk_minutes").f(15.0)).with("usage", crate::services::folder_usage(app)).with("ffmpeg", app.ffmpeg())
                .with("disk_guard", if c.get("disk_guard").is_null() { Json::obj().with("enabled", true).with("min_free_pct", 10) } else { c.get("disk_guard").clone() })
                .with("drive", util::disk_space(&app.folder("new")).map(|(t, f)| Json::obj().with("total", t).with("free", f)).unwrap_or(Json::Null)))
        }),
        "fsbrowse" => need_admin!({
            // server-side folder browser for choosing recording folders (drives + sub-folders)
            let path = b.get("path").s("");
            if b.get("mkdir").s("") != "" {
                let np = std::path::Path::new(&path).join(b.get("mkdir").s(""));
                if let Err(e) = std::fs::create_dir_all(&np) { return fail(&format!("cannot create {}: {e}", np.display())) }
            }
            if path.is_empty() {
                let mut roots = vec![];
                if cfg!(windows) { for d in b'A'..=b'Z' { let r = format!("{}:\\", d as char); if std::path::Path::new(&r).exists() { roots.push(Json::obj().with("name", r.clone()).with("path", r)); } } }
                else { roots.push(Json::obj().with("name", "/").with("path", "/")); if let Ok(h) = std::env::var("HOME") { roots.push(Json::obj().with("name", format!("Home ({h})")).with("path", h)); } }
                let cwd = std::env::current_dir().map(|d| d.to_string_lossy().to_string()).unwrap_or_default();
                roots.push(Json::obj().with("name", format!("IrisRS folder ({cwd})")).with("path", cwd));
                return ok(Json::obj().with("path", "").with("parent", Json::Null).with("dirs", roots).with("drives", true))
            }
            let p = std::path::Path::new(&path);
            let rd = match std::fs::read_dir(p) { Ok(r) => r, Err(e) => return fail(&format!("cannot open {path}: {e}")) };
            let mut dirs: Vec<Json> = rd.flatten().filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false))
                .map(|e| { let n = e.file_name().to_string_lossy().to_string(); Json::obj().with("name", n.as_str()).with("path", e.path().to_string_lossy().to_string()) })
                .filter(|j| { let n = j.get("name").s(""); !n.starts_with('$') && n != "System Volume Information" }).collect();
            dirs.sort_by_key(|d| d.get("name").s("").to_lowercase());
            let free = std::fs::metadata(p).is_ok();
            ok(Json::obj().with("path", p.to_string_lossy().to_string()).with("parent", p.parent().map(|x| x.to_string_lossy().to_string())).with("dirs", dirs).with("ok", free))
        }),
        "lpvinfo" => need_admin!({
            // AXIS License Plate Verifier receiver: URL to paste into the camera, key, activity
            if b.get("op").s("") == "newkey" { { let mut c = app.cfg.write().unwrap(); let mut l = c.get("lpv").clone(); l.set("token", util::rand_hex(16)); c.set("lpv", l); } if let Err(e) = app.save_cfg() { return fail(&e) } }
            let c = app.cfg(); let port = c.get("web").get("port").i(8081);
            let ip = crate::discovery::local_ipv4().map(|i| i.to_string()).unwrap_or("<this-pc-ip>".into());
            let token = c.get("lpv").get("token").s("");
            // ready-made addresses per camera, using the server address that camera can actually reach
            let cams: Vec<Json> = c.get("cameras").arr().iter().map(|cam| {
                let host = cam.get("host").s("");
                let host = if host.is_empty() { cam.get("url").s("").split("://").nth(1).and_then(|r| r.split('/').next()).map(|h| h.rsplit_once('@').map(|x| x.1).unwrap_or(h).split(':').next().unwrap_or("").to_string()).unwrap_or_default() } else { host };
                let sip = crate::discovery::ip_toward(&host).map(|i| i.to_string()).unwrap_or(ip.clone());
                let short = cam.get("short").s("");
                Json::obj().with("camera", short.as_str()).with("name", cam.get("name").s(&short)).with("camera_ip", host.as_str()).with("server_ip", sip.as_str())
                    .with("event_url", format!("http://{sip}:{port}/axis/event?key={token}&camera={short}&label=person")).with("lpv_url", format!("http://{sip}:{port}/axis/lpv?key={token}&camera={short}"))
            }).collect();
            ok(Json::obj().with("cameras", Json::Arr(cams)).with("url", format!("http://{ip}:{port}/axis/lpv?key={token}")).with("token", token.as_str()).with("enabled", c.get("lpv").get("enabled").b(true)).with("stats", crate::lpv::stats()))
        }),
        "recdays" => {
            // dates (YYYY-MM-DD, local) that have recordings for a camera within [start, end]
            let cam = b.get("camera").s(""); if !can_see(&a, &cam) { return fail("forbidden") }
            let (st, en) = (b.get("start").i(0), b.get("end").i(util::now()));
            let now = util::now(); let mut days = std::collections::BTreeSet::new();
            for c in app.db.clips.query(|c| c.get("camera").s("") == cam && c.get("type").s("") == "video" && c.get("folder").s("") != "exports" && c.get("time").i(0) <= en, 1_000_000) {
                if !std::path::Path::new(&c.get("path").s("")).exists() { continue }
                let (cs, ce) = (c.get("time").i(0).max(st), if c.get("recording").b(false) { now } else { c.get("end").i(c.get("time").i(0)) }.min(en));
                let mut d = util::start_of_day(cs); while d <= ce { days.insert(util::fmt_date(d)); d += 86400; }
            }
            ok(days.into_iter().collect::<Vec<_>>())
        }
        _ => json_cmd_tools(app, r, b, a, cmd),
    }
}

/// Third part of the JSON command set: cameras (discovery, setup, settings) and maintenance.
#[allow(unused_variables)]
fn json_cmd_tools(app: &Arc<App>, r: &Request, b: &Json, a: &Auth, cmd: &str) -> Json {
    macro_rules! need_admin { ($e:expr) => { if a.admin { $e } else { fail("admin required") } } }
    match cmd {
        "discover" => need_admin!(crate::discovery::search(app, &b.get("range").s(""), b.get("scan").b(true)).into_ok()),
        "onvifstreams" => need_admin!(match crate::discovery::onvif_streams(app, &b.get("host").s(&b.get("xaddr").s("")), &b.get("user").s(""), &b.get("pass").s("")) { Ok(mut v) => { crate::config::redact(&mut v); ok(v) } Err(e) => fail(&e) }),
        "campresets" => ok(crate::discovery::presets()),
        "presetfill" => { let ps = crate::discovery::presets(); let p = ps.arr().iter().find(|p| p.get("id").s("") == b.get("preset").s("")).cloned().unwrap_or_default();
            let f = |t: &str| if t.is_empty() { String::new() } else { crate::discovery::fill_preset(t, &b.get("user").s(""), &b.get("pass").s(""), &b.get("host").s(""), b.get("port").i(554), b.get("channel").i(1)) };
            ok(Json::obj().with("main", crate::util::mask_creds(&f(&p.get("main").s("")))).with("sub", crate::util::mask_creds(&f(&p.get("sub").s("")))).with("ptz", p.get("ptz").s("none")).with("note", p.get("note").s(""))) }
        "camtest" => need_admin!({
            let cam = app.cam_cfg(&b.get("camera").s(""));
            let mut url = if !b.get("url").s("").is_empty() { b.get("url").s("") } else { cam.as_ref().map(|c| crate::camera::stream_urls(c).0).unwrap_or_default() };
            if url.contains(":********@") {
                // masked address from the browser: use the matching stored URL / camera password
                let stored = cam.as_ref().map(|c| [c.get("url").s(""), c.get("sub_url").s("")].into_iter().chain(c.get("streams").arr().iter().map(|s| s.get("url").s(""))).collect::<Vec<_>>()).unwrap_or_default();
                if let Some(real) = stored.iter().find(|u| crate::util::mask_creds(u) == url) { url = real.clone(); }
                else { let pw = if !b.get("pass").s("").is_empty() && b.get("pass").s("") != crate::config::REDACTED { b.get("pass").s("") } else { cam.as_ref().map(|c| c.get("pass").s("")).unwrap_or_default() }; url = crate::util::unmask_url(&url, &pw); }
            }
            if url.is_empty() { return fail("no stream URL") }
            ok(crate::discovery::test_stream(app, &url))
        }),
        "ptzcenter" => { let cam = b.get("camera").s(""); if !can_see(&a, &cam) { return fail("forbidden") }
            match crate::ptz::center(app, &cam, b.get("x").f(0.5), b.get("y").f(0.5)) { Ok(m) => ok(m.as_str()), Err(e) => fail(&e) } }
        "ptzmove" => { let cam = b.get("camera").s(""); if !can_see(&a, &cam) { return fail("forbidden") }
            match crate::ptz::velocity(app, &cam, b.get("pan").f(0.0), b.get("tilt").f(0.0), b.get("zoom").f(0.0)) { Ok(m) => ok(m.as_str()), Err(e) => fail(&e) } }
        "ptzzoom" => { let cam = b.get("camera").s(""); if !can_see(&a, &cam) { return fail("forbidden") }
            match crate::ptz::zoom(app, &cam, b.get("set").num()) { Ok(z) => ok(Json::obj().with("zoom", z)), Err(e) => fail(&e) } }
        "testemail" => need_admin!({
            let m = app.cfg().get("email").clone();
            let to = { let t = b.get("to").s(""); if t.trim().is_empty() { app.cfg().get("motion_notify").get("email_to").s("") } else { t } };
            match crate::http::smtp_url(&m.get("smtp_url").s("")).and_then(|u| app.client.smtp(&u, &m.get("user").s(""), &m.get("pass").s(""), &m.get("from").s(""), &to, "IrisRS test email",
                &format!("This is a test email from IrisRS.\r\n\r\nIf you can read it, motion emails will arrive too.\r\n\r\nWatch live: {}/\r\n", crate::actions::base_url(app)), None).map(|r| (u, r))) {
                Ok((u, reply)) => { app.log(0, "email", &format!("test email to {to} via {u} accepted by the mail server: {reply}")); ok(format!("The mail server ({u}) accepted the test email for {to}.\n\nIts answer: {reply}\n\nIf it doesn't arrive, check the spam folder and the mail service's own activity/log page (for example a sender address that isn't verified there).").as_str()) }
                Err(e) => fail(&format!("could not send: {}", util::mask_creds(e.trim()))),
            }
        }),
        "emaillog" => need_admin!(ok(std::fs::read_to_string(app.db.dir.join("email.log")).map(|t| { let v: Vec<&str> = t.lines().collect(); v[v.len().saturating_sub(400)..].join("\n") }).unwrap_or_else(|_| "No emails sent yet.".into()).as_str())),
        "soundlist" => { let mut v: Vec<String> = std::fs::read_dir(app.db.dir.join("sounds")).map(|d| d.flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect()).unwrap_or_default(); v.sort(); ok(Json::Arr(v.into_iter().map(Json::from).collect())) }
        "soundupload" => need_admin!({
            let name: String = b.get("name").s("").rsplit(['/', '\\']).next().unwrap_or("").chars().map(|c| if c.is_ascii_alphanumeric() || "._- ".contains(c) { c } else { '_' }).collect();
            let ext = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
            if !["wav", "mp3", "aac", "m4a", "ogg", "oga", "flac"].contains(&ext.as_str()) || name.starts_with('.') { return fail("use a .wav, .mp3, .aac, .m4a, .ogg or .flac file") }
            let data = util::b64_decode(&b.get("data").s(""));
            if data.is_empty() || data.len() > 5 << 20 { return fail("the sound file must be under 5 MB") }
            let dir = app.db.dir.join("sounds"); let _ = std::fs::create_dir_all(&dir);
            match std::fs::write(dir.join(&name), data) { Ok(()) => { app.log(0, "config", &format!("notification sound {name} uploaded by {}", a.user)); ok(name.as_str()) } Err(e) => fail(&e.to_string()) }
        }),
        "sounddelete" => need_admin!({ let n = b.get("name").s(""); if n.contains("..") || n.contains('/') || n.contains('\\') { return fail("bad name") } let _ = std::fs::remove_file(app.db.dir.join("sounds").join(&n)); ok(Json::Null) }),
        "cpaistatus" => need_admin!(ok(crate::cpai::status(app))),
        "cpaiinstall" => need_admin!(match crate::cpai::install(app.clone(), &b.get("method").s("docker")) { Ok(()) => ok(crate::cpai::status(app)), Err(e) => fail(&e) }),
        "cpaicancel" => need_admin!({ crate::cpai::cancel(); ok(crate::cpai::status(app)) }),
        "cpaialpr" => need_admin!(match crate::cpai::install_alpr(app) { Ok(m) => ok(m.as_str()), Err(e) => fail(&e) }),
        "cpaienable" => need_admin!({ let note = crate::cpai::enable(app, b.get("on").b(true)); ok(crate::cpai::status(app).with("note", note.as_str())) }),
        "readplate" => {
            // read plates now: grab one full-resolution frame from the recording stream and send it to the plate reader
            let cam = b.get("camera").s(""); if !can_see(&a, &cam) { return fail("forbidden") }
            let Some(c) = app.cam_cfg(&cam) else { return fail("no such camera") };
            let prov = app.cfg().get("ai").get("provider").s("none");
            if prov == "none" || prov.is_empty() { return fail("no plate reader set up — choose one in System settings → AI & license plates (for example CodeProject.AI Server with its License Plate Reader module)") }
            let tmp = std::env::temp_dir().join(format!("irisrs-plate-{}.jpg", util::rand_hex(6)));
            let mut args: Vec<String> = ["-hide_banner", "-loglevel", "error", "-y"].map(String::from).to_vec();
            args.extend(crate::camera::input_args(&crate::camera::stream_urls(&c).0));
            args.extend(["-frames:v", "1", "-q:v", "2"].map(String::from)); args.push(tmp.to_string_lossy().to_string());
            let grabbed = std::process::Command::new(app.ffmpeg()).args(&args).stdin(std::process::Stdio::null()).output().map(|o| o.status.success()).unwrap_or(false) && tmp.exists();
            // fall back to the live picture
            if !grabbed { let _ = std::fs::copy(app.live_dir().join(format!("{cam}.jpg")), &tmp); }
            let res = crate::ai::analyze(app, &tmp, false, true, true);
            let jpeg = std::fs::read(&tmp).ok(); let _ = std::fs::remove_file(&tmp);
            if !res.error.is_empty() && res.plates.is_empty() { return fail(&format!("plate reader: {}", util::mask_creds(&res.error))) }
            let mut out = vec![];
            for p in &res.plates {
                let (sight, new) = crate::lpr::record(app, &cam, p, jpeg.as_deref(), 0);
                if new { crate::security::alarm_for_plate(app, &cam, &sight); app.log(0, &cam, &format!("plate {} read on request by {}", sight.get("plate").s(""), a.user)); }
                out.push(sight.with("confidence", p.confidence));
            }
            ok(Json::obj().with("plates", Json::Arr(out)).with("ms", res.ms).with("full_resolution", grabbed))
        }
        "camrtmp" => need_admin!({
            // switch a camera's RTMP stream on/off (Cameras page)
            let short = b.get("camera").s(""); let on = b.get("enabled").b(false);
            let mut cfg = app.cfg.write().unwrap(); let mut cams = cfg.get("cameras").arr().to_vec(); let mut found = false;
            for c in cams.iter_mut() { if c.get("short").s("") == short {
                if on && !c.get("rtmp").get("server").s("").starts_with("rtmp") { return fail("set the RTMP server address on the camera's Streaming tab first") }
                let mut r = c.get("rtmp").clone(); if r.is_null() { r = Json::obj(); } r.set("enabled", on); c.set("rtmp", r); found = true; } }
            if !found { return fail("no such camera") }
            cfg.set("cameras", Json::Arr(cams)); drop(cfg); if let Err(e) = app.save_cfg() { return fail(&e) }
            app.log(0, "config", &format!("RTMP streaming for {short} {} by {}", if on { "on" } else { "off" }, a.user)); ok(Json::Null)
        }),
        "rtmpstatus" => ok(crate::rtmp::status()),
        "timestatus" => ok(crate::ntp::status(app)),
        "tlsinfo" => need_admin!(ok(crate::tls::info().with("enabled", app.cfg().get("web").get("https").b(true)).with("this_https", r.tls))),
        "tlsupload" => need_admin!({
            let d = |k: &str| util::b64_decode(&b.get(k).s(""));
            match crate::tls::upload(&d("cert"), &d("key"), &d("pfx"), &b.get("password").s("")) {
                Ok(i) => { app.log(1, "web", &format!("HTTPS certificate replaced by {} ({})", a.user, i.get("subject").s(""))); ok(i) }
                Err(e) => fail(&e),
            }
        }),
        "tlsselfsigned" => need_admin!(match crate::tls::make_self_signed(&app.cfg().get("system_name").s("IrisRS")) {
            Ok(()) => { app.log(1, "web", &format!("new self-signed HTTPS certificate created by {}", a.user)); ok(crate::tls::info()) }
            Err(e) => fail(&e),
        }),
        "svcstatus" => ok(Json::obj().with("as_service", crate::AS_SERVICE.load(Ordering::Relaxed)).with("installed", crate::winsvc::state()).with("windows", cfg!(windows))),
        "timesync" => need_admin!(match crate::ntp::sync(app) { Ok(j) => ok(j), Err(e) => fail(&e) }),
        "timetest" => need_admin!(match crate::ntp::query(&b.get("server").s("")) { Ok((o, d, s)) => ok(Json::obj().with("offset_ms", o).with("delay_ms", d).with("stratum", s as i64)), Err(e) => fail(&e) }),
        "axistime" => need_admin!(axis_time(app, &b.get("camera").s(""))),
        "rtmplayout" => need_admin!({
            // save / delete / enable / disable a layout stream {op, layout:{name, server, stream_key, width, height, fps, kbps, labels, cols, rows, cells:[{cam,x,y,w,h}], enabled}}
            let op = b.get("op").s("save"); let mut l = b.get("layout").clone(); let name = l.get("name").s(b.get("name").s("").as_str()).trim().to_string();
            if name.is_empty() { return fail("give the stream a name") }
            let mut cfg = app.cfg.write().unwrap(); let mut list = cfg.get("rtmp_layouts").arr().to_vec();
            let old = list.iter().find(|x| x.get("name").s("") == name).cloned();
            match op.as_str() {
                "delete" => list.retain(|x| x.get("name").s("") != name),
                "enable" | "disable" => { for x in list.iter_mut() { if x.get("name").s("") == name { x.set("enabled", op == "enable"); } } }
                _ => {
                    if !l.get("server").s("").starts_with("rtmp") { return fail("server address must start with rtmp:// or rtmps://") }
                    if l.get("cells").arr().is_empty() { return fail("the layout has no tiles") }
                    // masked key from the browser: keep the stored one
                    if l.get("stream_key").s("").contains("****") { l.set("stream_key", old.as_ref().map(|o| o.get("stream_key").s("")).unwrap_or_default()); }
                    l.set("name", name.as_str()); list.retain(|x| x.get("name").s("") != name); list.push(l);
                }
            }
            cfg.set("rtmp_layouts", Json::Arr(list)); drop(cfg); if let Err(e) = app.save_cfg() { return fail(&e) }
            app.log(0, "config", &format!("layout stream {name}: {op} by {}", a.user));
            let mut out = app.cfg().get("rtmp_layouts").clone(); crate::config::redact(&mut out); ok(out)
        }),
        "axiscaps" => need_admin!(match app.cam_cfg(&b.get("camera").s("")) {
            // Axis (VAPIX): what the camera can stream — resolutions and codecs — for the quality editor
            Some(c) => {
                let host = c.get("host").s(""); if host.is_empty() { return fail("camera has no IP address (Properties tab)") }
                let port = c.get("http_port").i(80); let scheme = if c.get("https").b(false) { "https" } else { "http" };
                let url = format!("{scheme}://{host}:{port}/axis-cgi/param.cgi?action=list&group=Properties.Image.Resolution,Properties.Image.Format,Properties.Image.Rotation");
                let mut q = crate::http::ClientReq::new("GET", &url); q.timeout_s = 8;
                if !c.get("user").s("").is_empty() { q.auth = Some((c.get("user").s(""), c.get("pass").s(""))); }
                match app.client.send(q) {
                    Ok((200, body)) => {
                        let t = String::from_utf8_lossy(&body).to_string();
                        let val = |k: &str| t.lines().find(|l| l.trim_start_matches("root.").starts_with(k)).and_then(|l| l.split_once('=')).map(|x| x.1.trim().to_string()).unwrap_or_default();
                        let list = |s: String| Json::Arr(s.split(',').map(|x| x.trim()).filter(|x| !x.is_empty()).map(Json::from).collect());
                        ok(Json::obj().with("resolutions", list(val("Properties.Image.Resolution"))).with("formats", list(val("Properties.Image.Format"))))
                    }
                    Ok((401, _)) => fail("camera refused the login (check user name / password on the Properties tab)"),
                    Ok((code, _)) => fail(&format!("camera answered HTTP {code}")),
                    Err(e) => fail(&util::mask_creds(&e)),
                }
            }
            None => fail("no such camera"),
        }),
        "axisrotate" => need_admin!(match app.cam_cfg_raw(&b.get("camera").s("")) {
            // rotate the picture in the Axis camera itself (all streams), then IrisRS stops rotating it
            Some(c) => {
                let rot = b.get("rotation").i(0); if ![0, 90, 180, 270].contains(&rot) { return fail("rotation must be 0, 90, 180 or 270") }
                let host = c.get("host").s(""); if host.is_empty() { return fail("camera has no IP address (Properties tab)") }
                let scheme = if c.get("https").b(false) { "https" } else { "http" };
                let url = format!("{scheme}://{host}:{}/axis-cgi/param.cgi?action=update&Image.I{}.Appearance.Rotation={rot}", c.get("http_port").i(80), (c.get("channel").i(1) - 1).max(0));
                let mut q = crate::http::ClientReq::new("GET", &url); q.timeout_s = 10;
                if !c.get("user").s("").is_empty() { q.auth = Some((c.get("user").s(""), c.get("pass").s(""))); }
                match app.client.send(q) {
                    Ok((200, body)) if String::from_utf8_lossy(&body).trim().starts_with("OK") => {
                        let short = c.get("short").s("");
                        { let mut g = app.cfg.write().unwrap(); let mut cams = g.get("cameras").arr().to_vec();
                          for cam in cams.iter_mut() { if cam.get("short").s("") == short { let mut h = cam.get("hardware").clone(); h.set("rotation", 0); h.set("camera_rotation", rot); cam.set("hardware", h); } }
                          g.set("cameras", Json::Arr(cams)); }
                        if let Some(s) = app.cam(&short) { s.send(CamCmd::Reset); } if let Err(e) = app.save_cfg() { return fail(&e) }
                        app.log(0, &short, &format!("picture rotated {rot}° in the camera"));
                        ok(Json::obj().with("rotation", rot))
                    }
                    Ok((200, body)) => fail(&format!("camera did not accept the rotation: {}", String::from_utf8_lossy(&body).trim().chars().take(160).collect::<String>())),
                    Ok((401, _)) => fail("camera refused the login (an administrator account is needed to change camera settings)"),
                    Ok((code, _)) => fail(&format!("camera answered HTTP {code}")),
                    Err(e) => fail(&util::mask_creds(&e)),
                }
            }
            None => fail("no such camera"),
        }),
        "camidentity" => need_admin!(match app.cam_cfg(&b.get("camera").s("")) { Some(c) => match crate::discovery::device_identity(app, &c) {
            Ok(id) => { let short = b.get("camera").s(""); let mut cfg = (*app.cfg()).clone(); if let Json::Obj(m) = &mut cfg { if let Some(Json::Arr(cs)) = m.get_mut("cameras") { for x in cs.iter_mut() { if x.get("short").s("") == short { x.set("identity", id.clone()); } } } } *app.cfg.write().unwrap() = cfg; if let Err(e) = app.save_cfg() { return fail(&e) } ok(id) }
            Err(e) => fail(&e) }, None => fail("no such camera") }),
        "camencoders" => need_admin!(match app.cam_cfg(&b.get("camera").s("")) { Some(c) => match crate::discovery::encoder_configs(app, &c) { Ok(v) => ok(v), Err(e) => fail(&e) }, None => fail("no such camera") }),
        "camencoderset" => need_admin!(match app.cam_cfg(&b.get("camera").s("")) { Some(c) => match crate::discovery::set_encoder(app, &c, &b.get("token").s(""), b.get("values")) {
            Ok(()) => { app.log(0, &b.get("camera").s(""), &format!("encoder {} changed by {}", b.get("token").s(""), a.user)); if let Some(st) = app.cam(&b.get("camera").s("")) { st.send(CamCmd::Reset); } ok(Json::Null) }
            Err(e) => fail(&e) }, None => fail("no such camera") }),
        "camautoadd" => need_admin!({
            match crate::discovery::auto_configure(app, b) {
                Err(e) => fail(&e),
                Ok((mut cam, mut steps)) => {
                    let snap = cam.get("_snapshot").clone(); if let Json::Obj(m) = &mut cam { m.remove("_snapshot"); }
                    // unique short name
                    let base = cam.get("short").s("cam"); let mut short = base.clone(); let mut n = 2;
                    let existing: Vec<String> = app.cfg().get("cameras").arr().iter().map(|c| c.get("short").s("")).collect();
                    if let Some(dup) = app.cfg().get("cameras").arr().iter().find(|c| c.get("host").s("") == cam.get("host").s("") && !cam.get("host").s("").is_empty() && c.get("http_port").i(80) == cam.get("http_port").i(80) && c.get("channel").i(1) == b.get("channel").i(1)) { return fail(&format!("this camera is already added as \"{}\"", dup.get("name").s(""))) }
                    while existing.contains(&short) { short = format!("{base}_{n}"); n += 1; }
                    cam.set("short", short.as_str());
                    let mut groups: Vec<Json> = b.get("groups").arr().to_vec();
                    let dg = app.cfg().get("camera_defaults").get("group").s(""); if !dg.is_empty() && groups.is_empty() { groups.push(Json::from(dg)); }
                    let body = Json::obj().with("cmd", "camadd").with("camera", cam).with("groups", groups);
                    let r = json_cmd(app, r, &body);
                    if r.get("result").s("") != "success" { return r }
                    steps.push("recording started".into());
                    app.log(0, "config", &format!("camera {short} added automatically by {}: {}", a.user, steps.join("; ")));
                    ok(Json::obj().with("camera", { let mut c = r.get("data").clone(); crate::config::redact(&mut c); c }).with("steps", steps).with("snapshot", snap))
                }
            }
        }),
        "camapplydefaults" => need_admin!(match app.cam_cfg_raw(&b.get("camera").s("")) {
            Some(c) => { let st = c.get("streams").arr();
                let tok = |u: &str| st.iter().find(|s| s.get("url").s("") == u).map(|s| s.get("enc_token").s("")).unwrap_or_default();
                let (mt, stok) = (tok(&c.get("url").s("")), tok(&c.get("sub_url").s("")));
                if mt.is_empty() && stok.is_empty() { return fail("encoder tokens unknown — press \"Get streams from camera\" on the Video tab first") }
                let log = crate::discovery::apply_quality_defaults(app, &c, &mt, &stok);
                if let Some(s) = app.cam(&c.get("short").s("")) { s.send(CamCmd::Reset); } ok(log) }
            None => fail("no such camera") }),
        "camget" => need_admin!(match app.cam_cfg_raw(&b.get("camera").s("")) { Some(mut c) => { crate::config::redact(&mut c); ok(c) } None => fail("no such camera") }),
        "camadd" | "camupdate" => need_admin!({
            let mut inc = b.get("camera").clone();
            let is_add = cmd == "camadd";
            // secrets arrive masked from the browser: restore them from the stored camera, then fill any
            // still-masked URL with the camera password
            if let Some(cur) = app.cam_cfg_raw(&b.get("original").s(&inc.get("short").s(""))) { crate::config::restore(&mut inc, &cur);
                let pw = if inc.get("pass").str().map(|p| p != crate::config::REDACTED).unwrap_or(false) { inc.get("pass").s("") } else { cur.get("pass").s("") }; crate::config::fill_masked(&mut inc, &pw); }
            else { let pw = inc.get("pass").s(""); crate::config::fill_masked(&mut inc, &pw); }
            let mut cfg = (*app.cfg()).clone();
            let mut cams: Vec<Json> = cfg.get("cameras").arr().to_vec();
            let short = { let s = crate::discovery::sanitize_short(&inc.get("short").s(""));
                if !s.is_empty() { s } else if !is_add && inc.get("short").is_null() && !b.get("original").s("").is_empty() { b.get("original").s("") } else { crate::discovery::sanitize_short(&inc.get("name").s("")) } };
            if short.is_empty() { return fail("enter a camera name") }
            let target = if is_add { None } else { Some(b.get("original").s(&short)) };
            if is_add && cams.iter().any(|c| c.get("short").s("") == short) { return fail(&format!("a camera with the short name \"{short}\" already exists")) }
            if let Some(t) = &target { if t != &short && cams.iter().any(|c| c.get("short").s("") == short) { return fail(&format!("short name \"{short}\" is already used")) } }
            let mut cam = match &target { Some(t) => match cams.iter().find(|c| c.get("short").s("") == *t) { Some(c) => c.clone(), None => return fail("no such camera") },
                None => { let mut tpl = crate::config::camera_template(); tpl.set("on_alert", Json::Arr(vec![])); tpl } };
            // merge: one level deep for objects (record, ai, ptz, motion…), replace for everything else
            for k in inc.keys() {
                let v = inc.get(&k).clone();
                if let (Json::Obj(_), Json::Obj(_)) = (&v, cam.get(&k)) { let mut sub = cam.get(&k).clone(); for kk in v.keys() { sub.set(&kk, v.get(&kk).clone()); } cam.set(&k, sub); } else { cam.set(&k, v); }
            }
            cam.set("short", short.as_str());
            if cam.get("name").s("").is_empty() { cam.set("name", short.as_str()); }
            if cam.get("type").s("") != "axis" && cam.get("url").s("").is_empty() { return fail("enter a stream URL (or use a preset / Get streams)") }
            match &target { Some(t) => { if let Some(p) = cams.iter().position(|c| c.get("short").s("") == *t) { cams[p] = cam.clone(); } } None => cams.push(cam.clone()) }
            cfg.set("cameras", cams);
            // group membership
            if let Json::Arr(gs) = b.get("groups") {
                let mut groups = cfg.get("groups").clone();
                for g in groups.keys() {
                    let v = groups.get(&g).s(""); if v == "*" { continue }
                    let mut m: Vec<String> = v.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty() && *x != short && Some(x.as_str()) != target.as_deref()).collect();
                    if gs.iter().any(|x| x.s("") == g) { m.push(short.clone()); }
                    groups.set(&g, m.join(","));
                }
                for g in gs { let g = g.s(""); if !g.is_empty() && groups.get(&g).is_null() { groups.set(&g, short.as_str()); } }
                cfg.set("groups", groups);
            }
            if let Some(t) = &target { if t != &short { // renamed: fix groups that referenced the old name
                let mut groups = cfg.get("groups").clone();
                for g in groups.keys() { let v = groups.get(&g).s(""); if v != "*" { groups.set(&g, v.split(',').map(|x| if x.trim() == t { short.clone() } else { x.trim().to_string() }).collect::<Vec<_>>().join(",")); } }
                cfg.set("groups", groups);
            }}
            { let mut groups = cfg.get("groups").clone(); if let Json::Obj(m) = &mut groups { m.retain(|_, v| !v.s("").trim().is_empty()); } cfg.set("groups", groups); }
            crate::config::migrate(&mut cfg);
            // login changed? rewrite it inside every stream URL / PTZ / ONVIF login that used the old one
            let mut reconnect = false;
            if let Some(old) = target.as_ref().and_then(|t| app.cam_cfg_raw(t)) {
                let (ou, op) = (old.get("user").s(""), old.get("pass").s(""));
                if let Json::Obj(m) = &mut cfg { if let Some(Json::Arr(cs)) = m.get_mut("cameras") { if let Some(c) = cs.iter_mut().find(|c| c.get("short").s("") == short) {
                    let (nu, np) = (c.get("user").s(""), c.get("pass").s(""));
                    if nu != ou || np != op {
                        let fix = |u: &str| -> String { match crate::util::url_user(u) { Some(uu) if uu == ou || uu.is_empty() || crate::util::url_password(u).map(|p| crate::util::url_decode(&p) == op).unwrap_or(false) => crate::util::url_set_login(u, &nu, &np), _ => u.to_string() } };
                        for k in ["url", "sub_url"] { let u = c.get(k).s(""); if !u.is_empty() { c.set(k, fix(&u)); } }
                        if let Json::Arr(st) = c.get("streams").clone() { c.set("streams", st.into_iter().map(|mut s| { let u = s.get("url").s(""); s.set("url", fix(&u)); s }).collect::<Vec<_>>()); }
                        let mut ptz = c.get("ptz").clone(); if ptz.get("user").s("") == ou || ptz.get("user").s("").is_empty() { ptz.set("user", nu.as_str()); } if ptz.get("pass").s("") == op || ptz.get("pass").s("").is_empty() { ptz.set("pass", np.as_str()); } c.set("ptz", ptz);
                        if c.get("onvif_pass").s("") == op && !op.is_empty() { c.set("onvif_pass", np.as_str()); }
                        reconnect = true;
                    }
                    for k in ["host", "url", "sub_url", "type", "rtsp_port", "http_port", "https", "channel", "main_params", "sub_params", "enabled"] { if c.get(k) != old.get(k) { reconnect = true; } }
                }}}
            }
            crate::config::backup(&app.cfg_path, &app.cfg(), "pre-edit");
            *app.cfg.write().unwrap() = cfg; crate::sync_cameras(app); if let Err(e) = app.save_cfg() { return fail(&e) }
            if reconnect { if let Some(st) = app.cam(&short) { st.send(CamCmd::Reset); } app.log(0, &short, "connection settings changed — reconnecting"); }
            app.log(0, "config", &format!("camera {short} {} by {}", if is_add { "added" } else { "updated" }, a.user));
            ok(app.cam_cfg(&short).map(|mut c| { crate::config::redact(&mut c); c }))
        }),
        "camdelete" => need_admin!({
            let short = b.get("camera").s("");
            let mut cfg = (*app.cfg()).clone();
            let cams: Vec<Json> = cfg.get("cameras").arr().iter().filter(|c| c.get("short").s("") != short).cloned().collect();
            if cams.len() == cfg.get("cameras").arr().len() { return fail("no such camera") }
            cfg.set("cameras", cams);
            let mut groups = cfg.get("groups").clone();
            for g in groups.keys() { let v = groups.get(&g).s(""); if v != "*" { groups.set(&g, v.split(',').map(|x| x.trim()).filter(|x| *x != short && !x.is_empty()).collect::<Vec<_>>().join(",")); } }
            if let Json::Obj(m) = &mut groups { m.retain(|_, v| !v.s("").trim().is_empty()); }
            cfg.set("groups", groups);
            crate::config::backup(&app.cfg_path, &app.cfg(), "pre-edit");
            *app.cfg.write().unwrap() = cfg; crate::sync_cameras(app); if let Err(e) = app.save_cfg() { return fail(&e) }
            app.log(0, "config", &format!("camera {short} deleted by {} (recordings kept)", a.user));
            ok(Json::Null)
        }),
        "dbreport" => ok(app.db.rebuild_report()),
        "housekeeping" => need_admin!({ crate::services::housekeeping(app); ok(crate::services::folder_usage_now(app)) }),
        "export" => { let id = b.get("id").i(0);
            if !app.db.clips.get(id).map(|c| can_see(&a, &c.get("camera").s(""))).unwrap_or(false) { return fail("not found") }
            match crate::export::export(app, id, b) { Ok(v) => ok(v), Err(e) => fail(&e) } }
        _ => fail("unknown command"),
    }
}

/// Point an Axis camera at IrisRS's time server (NTP, manual server = this computer's address toward the camera).
fn axis_time(app: &App, short: &str) -> Json {
    let Some(c) = app.cam_cfg_raw(short) else { return fail("no such camera") };
    let t = app.cfg().get("time").clone();
    if !t.get("server_enabled").b(false) { return fail("turn on the time server first (System settings → General → Time)") }
    if t.get("server_port").i(123) != 123 { return fail("cameras only use NTP port 123 — set the time server port to 123") }
    let host = c.get("host").s(""); if host.is_empty() { return fail("camera has no IP address (Properties tab)") }
    let Some(me) = crate::discovery::ip_toward(&host) else { return fail("cannot work out this computer's address toward the camera") };
    let scheme = if c.get("https").b(false) { "https" } else { "http" };
    let base = format!("{scheme}://{host}:{}/axis-cgi/param.cgi?action=update", c.get("http_port").i(80));
    let send = |q: &str| { let u = format!("{base}&{q}"); let mut r = crate::http::ClientReq::new("GET", &u); r.timeout_s = 10;
        if !c.get("user").s("").is_empty() { r.auth = Some((c.get("user").s(""), c.get("pass").s(""))); } app.client.send(r) };
    // newer firmware: Time.ObtainFromDHCP + Time.NTP.Server; older: Network.NTP.ServerAddress
    let tries = [format!("Time.SyncSource=NTP&Time.ObtainFromDHCP=no&Time.NTP.Server={me}"), format!("Time.SyncSource=NTP&Network.NTP.NTPDHCP=no&Network.NTP.ServerAddress={me}"), format!("Time.SyncSource=NTP&Network.NTP.ServerAddress={me}")];
    let mut last = String::new();
    for q in &tries { match send(q) {
        Ok((200, body)) if String::from_utf8_lossy(&body).trim().starts_with("OK") => { app.log(0, short, &format!("camera set to get its time from IrisRS ({me})")); return ok(Json::obj().with("server", me.to_string())) }
        Ok((200, body)) => last = String::from_utf8_lossy(&body).trim().chars().take(160).collect(),
        Ok((401, _)) => return fail("camera refused the login (an administrator account is needed to change camera settings)"),
        Ok((code, _)) => last = format!("camera answered HTTP {code}"),
        Err(e) => return fail(&util::mask_creds(&e)),
    } }
    fail(&format!("camera did not accept the NTP setting ({last}) — set it by hand: camera web page → System → Date and time → NTP server {me}"))
}

#[cfg(test)]
mod audit_tests {
    use super::*;
    #[test] fn audit_log_has_no_keys_and_stays_small() {
        let (app, d) = App::for_test();
        let req = Request { method: "POST".into(), path: "/json".into(), query: [("user".to_string(), "admin".to_string()), ("pw".to_string(), "admin".to_string())].into(), headers: Default::default(), body: vec![], peer: "127.0.0.1:5".into(), tls: true };
        json_cmd(&app, &req, &Json::obj().with("cmd", "tlsupload").with("cert", "CERT").with("key", "PRIVATE").with("pfx", "").with("password", "pfxpass"));
        json_cmd(&app, &req, &Json::obj().with("cmd", "x".repeat(100_000)).with("text", "é".repeat(100_000)));
        let rows = app.db.audit.all();
        assert_eq!(rows.len(), 2);
        for secret in ["PRIVATE", "CERT", "pfxpass"] { assert!(!rows[0].dump().contains(secret)); }
        assert!(rows[1].dump().len() < 8192);
        drop(app); let _ = std::fs::remove_dir_all(d);
    }
}

#[cfg(test)]
mod access_tests {
    use super::*;
    fn user(role: Role, cams: &str) -> Auth { Auth { user: "u".into(), role, admin: role == Role::Admin, cams: cams.into() } }
    #[test] fn roles() {
        let j = Json::obj();
        for c in ["status", "camlist", "alertlist"] { assert_eq!(cmd_role(c, &j), Role::Viewer, "{c}"); }
        for c in ["cliplist", "recexport", "case", "search", "platelist"] { assert_eq!(cmd_role(c, &j), Role::Reviewer, "{c}"); }
        for c in ["delclip", "delalert", "camupdate", "camdelete", "tlsupload", "audit", "log", "ptz", "storagecfg", "something new"] { assert_eq!(cmd_role(c, &j), Role::Admin, "{c}"); }
        assert_eq!(cmd_role("platelist", &Json::obj().with("op", "add")), Role::Admin);
        assert_eq!(path_role(&["image", "cam"]), Role::Viewer);
        assert_eq!(path_role(&["clip", "1"]), Role::Reviewer);
        for p in [&["api", "config"][..], &["export", "audit.txt"], &["admin"], &["something new"]] { assert_eq!(path_role(p), Role::Admin, "{p:?}"); }
    }
    #[test] fn cameras() {
        let (app, d) = App::for_test();
        let a = user(Role::Reviewer, "front, yard");
        assert!(can_see(&a, "front") && can_see(&a, "yard") && !can_see(&a, "front_door") && !can_see(&a, "") && can_see(&user(Role::Viewer, "*"), "any"));
        assert!(can_see_clip(&a, &Json::parse(r#"{"camera":"yard"}"#).unwrap()));
        assert!(!can_see_clip(&a, &Json::parse(r#"{"type":"export","cameras":["yard","gate"]}"#).unwrap()));
        let mine = app.db.clips.insert(Json::obj().with("camera", "front")); let other = app.db.clips.insert(Json::obj().with("camera", "gate"));
        let case = |ids: &[i64]| Json::obj().with("owner", "x").with("items", Json::Arr(ids.iter().map(|i| Json::obj().with("kind", "clip").with("id", *i)).collect()));
        assert!(can_see_case(&app, &a, &case(&[mine])) && !can_see_case(&app, &a, &case(&[mine, other])) && !can_see_case(&app, &a, &case(&[])));
        drop(app); let _ = std::fs::remove_dir_all(d);
    }
    #[test] fn default_password_and_proxies() {
        let (app, d) = App::for_test();
        let req = |peer: &str, h: &[(&str, &str)]| Request { method: "POST".into(), path: "/json".into(), query: Default::default(), headers: h.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(), body: vec![], peer: peer.into(), tls: true };
        let login = |r: &Request, pw: &str| json_cmd(&app, r, &Json::obj().with("cmd", "login").with("user", "admin").with("pw", pw)).get("result").s("");
        let (here, lan) = (req("127.0.0.1:5", &[("host", "localhost:8081")]), req("192.168.7.7:5", &[]));
        let proxy = req("127.0.0.1:5", &[("x-forwarded-for", "203.0.113.9")]);
        assert_eq!(login(&here, "admin"), "success");
        assert_eq!(login(&req("[::1]:5", &[]), "admin"), "success");
        let bad = [&lan, &proxy, &req("127.0.0.1:5", &[("host", "evil.example")]), &req("127.0.0.1:5", &[("host", "localhost.evil.example")]), &req("127.0.0.1:5", &[("host", "localhost:8081"), ("origin", "https://evil.example")])];
        for r in bad { assert_eq!(login(r, "admin"), "fail"); }
        // the login with a challenge, and a session opened on the server but used elsewhere
        let sid = json_cmd(&app, &lan, &Json::obj().with("cmd", "login")).get("session").s("");
        let hash = util::md5_hex(&format!("admin:{sid}:admin"));
        assert!(json_cmd(&app, &lan, &Json::obj().with("cmd", "login").with("session", sid.as_str()).with("response", hash)).dump().contains("localhost"));
        let sid = json_cmd(&app, &here, &Json::obj().with("cmd", "login").with("user", "admin").with("pw", "admin")).get("session").s("");
        let b = Json::obj().with("session", sid);
        assert!(authenticate(&app, &here, &b).is_some() && authenticate(&app, &lan, &b).is_none());
        { let mut c = app.cfg.write().unwrap(); let mut us = c.get("users").arr().to_vec(); us[0].set("password", "changed"); c.set("users", us); let mut w = c.get("web").clone(); w.set("lan_no_auth", true); c.set("web", w); }
        assert_eq!(login(&lan, "changed"), "success");
        // "no login on the local network" is not for clients behind a proxy
        assert!(authenticate(&app, &lan, &Json::obj()).is_some() && authenticate(&app, &proxy, &Json::obj()).is_none());
        drop(app); let _ = std::fs::remove_dir_all(d);
    }
    #[test] fn a_viewer_cannot_delete_and_failed_saves_are_reported() {
        let (app, d) = App::for_test();
        { let mut c = app.cfg.write().unwrap(); let mut us = c.get("users").arr().to_vec(); us.push(Json::parse(r#"{"name":"view","password":"v","role":"viewer","cameras":"*"}"#).unwrap()); c.set("users", us); }
        let run = |u: &str, p: &str, b: Json| json_cmd(&app, &Request { method: "POST".into(), path: "/json".into(), query: [("user".to_string(), u.to_string()), ("pw".to_string(), p.to_string())].into(), headers: Default::default(), body: vec![], peer: "127.0.0.1:5".into(), tls: true }, &b);
        let id = app.db.clips.insert(Json::obj().with("camera", "front").with("path", d.join("gone.mp4").to_string_lossy().to_string()));
        let del = Json::obj().with("cmd", "delclip").with("id", id);
        assert_eq!(run("view", "v", del.clone()).get("result").s(""), "fail");
        assert!(app.db.clips.get(id).is_some());
        assert_eq!(run("admin", "admin", del).get("result").s(""), "success");
        assert!(app.db.clips.get(id).is_none());
        std::fs::create_dir(&app.cfg_path).unwrap(); // a folder in the way: saving fails
        let keep = Json::obj().with("cmd", "exportkeep").with("hours", 5);
        assert!(run("admin", "admin", keep.clone()).dump().contains("could not be saved"));
        std::fs::remove_dir(&app.cfg_path).unwrap();
        crate::services::retry_saves(&app);
        assert!(std::fs::read_to_string(&app.cfg_path).unwrap().contains("\"exports_keep_hours\": 5"));
        assert_eq!(run("admin", "admin", keep).get("result").s(""), "success");
        drop(app); let _ = std::fs::remove_dir_all(d);
    }
}
