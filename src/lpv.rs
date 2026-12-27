//! Receiver for AXIS License Plate Verifier (ALPV) "Push events".
//!
//! The camera reads plates itself and POSTs each reading to
//!   http://<irisrs-pc>:<port>/axis/lpv?key=<token>
//! (camera: AXIS License Plate Verifier → Integration → Push events → Protocol "HTTP POST").
//! Both plain JSON and multipart (JSON + JPEG images) bodies are accepted; base64 images in
//! `imageArray` / `ImageArray` are decoded. Readings go through the same plate log, plate lists,
//! alarms and on_plate actions as AI plate reads.
use crate::ai::PlateRead;
use crate::http::{Request, Response};
use crate::json::Json;
use crate::state::{App, CamCmd};
use crate::util;
use std::sync::Mutex;

/// Last activity, shown on the settings page so the user can see the camera reaching IrisRS.
pub static STATS: Mutex<Option<Json>> = Mutex::new(None);
fn note(k: &str, v: Json) { let mut g = STATS.lock().unwrap(); let s = g.get_or_insert_with(Json::obj); s.set(k, v); }
fn bump(k: &str) { let mut g = STATS.lock().unwrap(); let s = g.get_or_insert_with(Json::obj); let n = s.get(k).i(0) + 1; s.set(k, n); }

pub fn stats() -> Json { STATS.lock().unwrap().clone().unwrap_or_else(Json::obj) }

/// Make sure a receiver key exists (generated once, stored in irisrs.json as lpv.token).
pub fn ensure_token(app: &App) {
    let has = !app.cfg().get("lpv").get("token").s("").is_empty();
    if !has {
        let mut c = app.cfg.write().unwrap();
        let mut l = c.get("lpv").clone(); if l.is_null() { l = Json::obj(); }
        l.set("token", util::rand_hex(16)); c.set("lpv", l);
        drop(c); let _ = app.save_cfg();
    }
}

fn reply(status: u16, msg: &str) -> Response {
    Response::new(status, "application/json", Json::obj().with("result", if status == 200 { "ok" } else { "error" }).with("message", msg).dump())
}

pub fn handle(app: &std::sync::Arc<App>, r: &Request) -> Response {
    let cfg = app.cfg().get("lpv").clone();
    bump("requests"); note("last_request", Json::from(util::now())); note("last_peer", Json::from(r.peer.as_str()));
    if !cfg.get("enabled").b(true) { note("last_error", Json::from("receiver is turned off in System settings")); return reply(403, "AXIS plate receiver is turned off in IrisRS") }
    // key: ?key=… in the URL, or the camera's Auth-Header field ("Bearer <key>", "X-Api-Key: <key>", or just the key)
    let token = cfg.get("token").s("");
    let hdr = r.header("authorization").or(r.header("x-api-key")).or(r.header("auth-header")).unwrap_or("").trim().to_string();
    let hdr = hdr.strip_prefix("Bearer ").or(hdr.strip_prefix("bearer ")).unwrap_or(&hdr).trim().to_string();
    let ok_key = !token.is_empty() && (r.q("key") == Some(token.as_str()) || hdr == token);
    if !ok_key { bump("rejected"); note("last_error", Json::from(format!("wrong or missing key from {}", r.peer))); return reply(401, "wrong or missing key — copy the receiver URL from IrisRS System settings → AI & license plates") }
    if r.method != "POST" { return reply(200, "IrisRS AXIS plate receiver is ready (send readings with HTTP POST)") }

    let (json, images) = parse_body(r);
    let Some(ev) = json else { bump("bad"); note("last_error", Json::from("request had no JSON reading")); return reply(400, "no JSON reading in request") };
    // the camera's "Test" button may send an empty / test object: answer OK
    let plate_raw = ["plateUTF8", "plateUnicode", "plateText", "plateASCII"].iter().map(|k| ev.get(k).s("")).find(|s| !s.trim().is_empty()).unwrap_or_default();
    if plate_raw.is_empty() { note("last_test", Json::from(util::now())); note("last_error", Json::Null); return reply(200, "received (no plate in this message)") }
    let state = ev.get("carState").s("new").to_lowercase();
    if state == "lost" || (state == "update" && !cfg.get("accept_updates").b(true)) { bump("ignored"); return reply(200, "ignored") }

    let cam = match_camera(app, r, &ev);
    let cam_short = cam.as_ref().map(|c| c.get("short").s("")).unwrap_or_else(|| {
        let ci = ev.get("camera_info");
        format!("axis-{}", ci.get("SerialNumber").s(&ci.get("IPAddress").s(&r.peer)).replace(':', ""))
    });
    let mut conf = ev.get("plateConfidence").f(0.9); if conf > 1.0 { conf /= 100.0; }
    let vi = ev.get("vehicle_info");
    let region = { let reg = ev.get("plateRegion").s(""); let c = ev.get("plateCountry").s(""); if reg.is_empty() { c } else if c.is_empty() { reg } else { format!("{reg}, {c}") } };
    let pr = PlateRead { plate: plate_raw.clone(), confidence: conf, region, vehicle_type: vi.get("type").s("").to_lowercase(), color: vi.get("color").s("").to_lowercase(), ..Default::default() };
    // picture: the largest image sent (vehicle / full frame), else the camera's live frame
    let jpeg = images.into_iter().max_by_key(|i| i.len()).or_else(|| cam.as_ref().and_then(|_| std::fs::read(app.live_dir().join(format!("{cam_short}.jpg"))).ok()));

    let (sight, new) = crate::lpr::record(app, &cam_short, &pr, jpeg.as_deref(), 0);
    bump("readings"); note("last_plate", Json::from(sight.get("plate").s(""))); note("last_reading", Json::from(util::now())); note("last_camera", Json::from(cam_short.as_str())); note("last_error", Json::Null);
    if cam.is_none() { note("unmatched", Json::from(format!("{} (add this camera to IrisRS or set its serial number on the camera's Identity tab)", cam_short))); }
    if !ev.get("plateList").s("").is_empty() { app.db.plates.update(sight.get("id").i(0), |s| { s.set("axis_list", ev.get("plateList").s("")); s.set("axis_list_mode", ev.get("plateListMode").s("")); }); }
    if new {
        let name = cam.as_ref().map(|c| c.get("name").s(&cam_short)).unwrap_or(cam_short.clone());
        app.log(0, &cam_short, &format!("AXIS plate {} ({} {}) {} list={}", sight.get("plate").s(""), sight.get("color").s(""), sight.get("vehicle").s(&pr.vehicle_type), ev.get("carMoveDirection").s(""), sight.get("list").s("")));
        crate::security::alarm_for_plate(app, &cam_short, &sight);
        if let Some(c) = &cam {
            crate::actions::fire(app, c.get("on_plate").arr(), crate::actions::Ctx { cam: cam_short.clone(), cam_name: name, kind: "plate".into(), memo: format!("licenseplate {}", sight.get("list").s("")), plate: sight.get("plate").s(""), image: sight.get("image").s(""), extra: sight.clone(), ..Default::default() });
            // optional: treat a plate as a camera trigger (alert + recording in "on motion / event" mode)
            if cfg.get("trigger").b(true) { if let Some(st) = app.cam(&cam_short) { st.send(CamCmd::Trigger(format!("plate {}", sight.get("plate").s("")))); } }
        }
    }
    reply(200, "received")
}

/// Which IrisRS camera sent this: ?camera=<short>, then the camera's IP, then serial / MAC.
fn match_camera(app: &App, r: &Request, ev: &Json) -> Option<Json> {
    let cams = app.cfg().get("cameras").arr().to_vec();
    if let Some(s) = r.q("camera") { if let Some(c) = cams.iter().find(|c| c.get("short").s("") == s) { return Some(c.clone()) } }
    let ci = ev.get("camera_info");
    let norm = |s: &str| s.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_uppercase();
    let serial = norm(&ci.get("SerialNumber").s("")); let mac = norm(&ci.get("MACAddress").s(""));
    if !serial.is_empty() || !mac.is_empty() {
        if let Some(c) = cams.iter().find(|c| { let ids = [c.get("identity").get("serial").s(""), c.get("identity").get("mac").s(""), c.get("lpv_serial").s("")]; ids.iter().map(|x| norm(x)).any(|x| !x.is_empty() && (x == serial || x == mac)) }) { return Some(c.clone()) }
    }
    let peer_ip = r.peer.rsplit_once(':').map(|(h, _)| h.trim_matches(['[', ']'])).unwrap_or(&r.peer).to_string();
    for ip in [ci.get("IPAddress").s(""), peer_ip] {
        if ip.is_empty() { continue }
        if let Some(c) = cams.iter().find(|c| c.get("host").s("") == ip || [c.get("url").s(""), c.get("sub_url").s("")].iter().any(|u| url_host(u) == ip)) { return Some(c.clone()) }
    }
    None
}

fn url_host(u: &str) -> String {
    let rest = u.split_once("://").map(|x| x.1).unwrap_or("");
    let auth = rest.split('/').next().unwrap_or("");
    let hostport = auth.rsplit_once('@').map(|x| x.1).unwrap_or(auth);
    hostport.split(':').next().unwrap_or("").to_string()
}

/// (reading JSON, JPEG images) from a JSON or multipart body.
fn parse_body(r: &Request) -> (Option<Json>, Vec<Vec<u8>>) {
    let ct = r.header("content-type").unwrap_or("").to_string();
    let mut images = vec![];
    let mut json = None;
    if let Some(b) = ct.split(';').find_map(|p| p.trim().strip_prefix("boundary=")).map(|b| b.trim_matches('"').to_string()) {
        let delim = format!("--{b}").into_bytes();
        for part in split_bytes(&r.body, &delim) {
            let Some(he) = find(part, b"\r\n\r\n") else { continue };
            let head = String::from_utf8_lossy(&part[..he]).to_lowercase();
            let mut data = &part[he + 4..];
            if data.ends_with(b"\r\n") { data = &data[..data.len() - 2]; }
            if head.contains("image/") || data.starts_with(&[0xFF, 0xD8]) { images.push(data.to_vec()); }
            else if json.is_none() { if let Some(j) = Json::parse_request(String::from_utf8_lossy(data).trim()) .ok() { if matches!(j, Json::Obj(_)) { json = Some(j) } } }
        }
    } else {
        json = Json::parse_request(String::from_utf8_lossy(&r.body).trim()).ok().filter(|j| matches!(j, Json::Obj(_)));
    }
    if let Some(j) = &json {
        for k in ["imageArray", "ImageArray"] {
            let v = j.get(k);
            let items: Vec<Json> = match v { Json::Arr(a) => a.clone(), Json::Obj(_) => vec![v.clone()], _ => vec![] };
            for it in items { for f in ["BinaryImage", "binaryImage", "Image", "image"] { let s = it.get(f).s(""); if s.len() > 100 { let d = util::b64_decode(&s); if d.starts_with(&[0xFF, 0xD8]) { images.push(d); } } } }
        }
    }
    (json, images)
}

fn find(h: &[u8], n: &[u8]) -> Option<usize> { h.windows(n.len()).position(|w| w == n) }
fn split_bytes<'a>(h: &'a [u8], d: &[u8]) -> Vec<&'a [u8]> {
    let mut out = vec![]; let mut rest = h;
    while let Some(i) = find(rest, d) { if i > 0 { out.push(&rest[..i]); } rest = &rest[i + d.len()..]; if rest.starts_with(b"--") { break } }
    out.into_iter().map(|p| p.strip_prefix(b"\r\n").unwrap_or(p)).collect()
}

// ---------------------------------------------------------------- camera analytics events (AXIS Object Analytics, VMD, any camera that can call a URL)
//
// Camera rule:  condition = Object Analytics scenario (or any event), action = "Send notification through HTTP"
//   http://<irisrs>:<port>/axis/event?key=<receiver key>&label=person
// IrisRS turns each call into searchable detections ("person", "car", "cat"…) attached to the camera's
// current motion alert, or a new alert when there is none.

fn canon_label(l: &str) -> String {
    match l.trim().to_lowercase().as_str() {
        "human" | "humans" | "person" | "people" | "persons" | "face" => "person".into(),
        "vehicle" | "vehicles" | "car" | "cars" => "car".into(),
        "truck" | "trucks" | "lorry" => "truck".into(), "bus" | "buses" => "bus".into(),
        "bike" | "bicycle" | "bicycles" => "bicycle".into(), "motorcycle" | "motorcycles" | "motorbike" => "motorcycle".into(),
        "animal" | "animals" => "animal".into(), "cat" | "cats" => "cat".into(), "dog" | "dogs" => "dog".into(),
        "licenseplate" | "license_plate" | "plate" => "licenseplate".into(),
        other => other.chars().filter(|c| c.is_ascii_alphanumeric() || *c == ' ').collect(),
    }
}

pub fn handle_event(app: &std::sync::Arc<App>, r: &Request) -> Response {
    let cfg = app.cfg().get("lpv").clone();
    bump("events");
    let token = cfg.get("token").s("");
    let hdr = r.header("authorization").or(r.header("x-api-key")).unwrap_or("").trim().to_string();
    let hdr = hdr.strip_prefix("Bearer ").unwrap_or(&hdr).trim().to_string();
    if token.is_empty() || !(r.q("key") == Some(token.as_str()) || hdr == token) { bump("rejected"); note("last_error", Json::from(format!("camera event with wrong or missing key from {}", r.peer))); return reply(401, "wrong or missing key") }
    // parameters may come in the URL (Axis "Send notification through HTTP"), as a form, or as JSON
    let body = String::from_utf8_lossy(&r.body).to_string();
    let jb = Json::parse_request(body.trim()).ok().unwrap_or(Json::Null);
    let is_form = r.header("content-type").map(|c| c.to_ascii_lowercase().contains("x-www-form-urlencoded")).unwrap_or(false);
    let form: Vec<(String, String)> = if jb.is_null() && is_form { body.split('&').filter_map(|kv| kv.split_once('=').map(|(k, v)| (k.to_string(), util::url_decode(v)))).collect() } else { vec![] };
    let p = |k: &str| r.q(k).map(|s| s.to_string()).or_else(|| form.iter().find(|x| x.0 == k).map(|x| x.1.clone())).or_else(|| { let v = jb.get(k).s(""); if v.is_empty() { None } else { Some(v) } }).unwrap_or_default();
    let state = p("state").to_lowercase();
    if ["0", "false", "inactive", "off", "stop", "end"].contains(&state.as_str()) { return reply(200, "ignored (event ended)") }
    let labels: Vec<String> = { let l = p("label"); let l = if l.is_empty() { p("labels") } else { l }; let l = if l.is_empty() { p("class") } else { l }; let l = if l.is_empty() { "person".into() } else { l };
        let mut v: Vec<String> = l.split([',', ';', '|', '+']).map(canon_label).filter(|x| !x.is_empty()).collect(); v.dedup(); v };
    let Some(cam) = match_camera(app, r, &Json::obj()) else {
        let names: Vec<String> = app.cfg().get("cameras").arr().iter().map(|c| c.get("short").s("")).collect();
        let given = r.q("camera").unwrap_or("").to_string();
        let msg = if given.is_empty() { format!("event from {} — add &camera=<name> to the URL; cameras: {}", r.peer, names.join(", ")) } else { format!("event for camera={given} from {} — no camera has that name; use one of: {}", r.peer, names.join(", ")) };
        note("unmatched", Json::from(msg.as_str())); app.log(1, "camera-event", &msg);
        return reply(404, &msg)
    };
    let short = cam.get("short").s("");
    let conf = { let c = p("confidence").parse::<f64>().unwrap_or(0.9); if c > 1.0 { c / 100.0 } else { c } };
    let now = util::now();
    // attach to the camera's current alert (last 30 s), otherwise raise one and wait briefly for it
    // the camera's current alert: its newest one, if the camera is still triggered or it began in the last 30 s
    let recent = |a: &App| { let trig = a.cam(&short).map(|s| s.triggered.load(std::sync::atomic::Ordering::Relaxed)).unwrap_or(false);
        a.db.alerts.query(|x| x.get("camera").s("") == short, 1).into_iter().next().filter(|x| trig || x.get("time").i(0) >= now - 30) };
    let mut alert = recent(app);
    if alert.is_none() {
        if let Some(st) = app.cam(&short) { st.send(crate::state::CamCmd::Trigger(format!("camera detected {}", labels.join(", ")))); }
        for _ in 0..40 { std::thread::sleep(std::time::Duration::from_millis(150)); alert = recent(app); if alert.is_some() { break } }
    }
    let alert_id = alert.as_ref().map(|a| a.get("id").i(0)).unwrap_or(0);
    let sent_jpeg: Option<Vec<u8>> = { let b = &r.body; b.windows(2).position(|w| w == [0xFF, 0xD8]).map(|st| { let rest = &b[st..]; let en = rest.windows(2).rposition(|w| w == [0xFF, 0xD9]).map(|e| e + 2).unwrap_or(rest.len()); rest[..en].to_vec() }).filter(|j| j.len() > 1000) };
    if let (Some(j), Some(a)) = (&sent_jpeg, &alert) { if a.get("image").s("").is_empty() || a.get("reason").s("").starts_with("external") { let name = app.db.save_thumb(j, &format!("event_{short}")); app.db.alerts.update(a.get("id").i(0), |x| { x.set("image", name.as_str()); }); } }
    let img = sent_jpeg.as_ref().map(|j| app.db.save_thumb(j, &format!("event_{short}"))).or_else(|| alert.as_ref().map(|a| a.get("image").s("")).filter(|s| !s.is_empty()))
        .or_else(|| std::fs::read(app.live_dir().join(format!("{short}.jpg"))).ok().map(|j| app.db.save_thumb(&j, &format!("event_{short}")))).unwrap_or_default();
    let mut added = vec![];
    for l in &labels {
        // one detection per label per alert (cameras repeat events while the object stays)
        if alert_id > 0 && !app.db.objects.query(|o| o.get("alert").i(0) == alert_id && o.get("label").s("") == *l, 1).is_empty() { continue }
        app.db.objects.insert(Json::obj().with("label", l.as_str()).with("confidence", conf).with("bbox", Json::Arr(vec![])).with("color", "").with("camera", short.as_str()).with("alert", alert_id).with("image", img.as_str()).with("source", "camera").with("scenario", p("scenario").as_str()));
        added.push(l.clone());
    }
    if alert_id > 0 && !added.is_empty() {
        app.db.alerts.update(alert_id, |a| { let m = a.get("memo").s(""); let add = added.join(", "); a.set("memo", if m.is_empty() { format!("{add} (camera)") } else { format!("{m}, {add} (camera)") }); a.set("confirmed", true); });
        app.log(0, &short, &format!("camera detected: {}", added.join(", ")));
    }
    note("last_event", Json::from(format!("{} on {short} at {}", labels.join(", "), util::fmt_time(now))));
    reply(200, &format!("recorded: {}", if added.is_empty() { "already noted".into() } else { added.join(", ") }))
}
