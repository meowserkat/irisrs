//! Action sets: conditions + ordered actions (web request, MQTT, email, SMS-via-email, push,
//! run program, write file, sound, Sonoff/HA switch, shield, profile, camera command, wait, popup).
use crate::json::Json;
use crate::state::{App, CamCmd};
use crate::util;
use std::process::Command;
use std::sync::Arc;

#[derive(Clone, Default)]
pub struct Ctx { pub cam: String, pub cam_name: String, pub kind: String, pub memo: String, pub plate: String, pub image: String, pub alert_id: i64, pub zones: String, pub extra: Json }

pub fn expand(app: &App, s: &str, c: &Ctx) -> String {
    let cfg = app.cfg();
    let now = util::now(); let (y, mo, d, h, mi, se, _) = util::civil(now);
    let mut o = s.to_string();
    let reps: Vec<(String, String)> = vec![
        ("&CAM".into(), c.cam.clone()), ("&NAME".into(), c.cam_name.clone()), ("&TYPE".into(), c.kind.clone()), ("&MEMO".into(), c.memo.clone()),
        ("&PLATE".into(), c.plate.clone()), ("&ALERT_PATH".into(), c.image.clone()), ("&ALERT_DB".into(), c.alert_id.to_string()), ("&ZONES".into(), c.zones.clone()),
        ("&TIME".into(), util::fmt_time(now)), ("&PROFILE".into(), app.profile().to_string()), ("&SYSTEM".into(), cfg.get("system_name").s("")),
        ("&MAKE".into(), c.extra.get("make").s("")), ("&MODEL".into(), c.extra.get("model").s("")), ("&COLOR".into(), c.extra.get("color").s("")),
        ("%Y".into(), format!("{y:04}")), ("%m".into(), format!("{mo:02}")), ("%d".into(), format!("{d:02}")), ("%H".into(), format!("{h:02}")), ("%M".into(), format!("{mi:02}")), ("%S".into(), format!("{se:02}")),
    ];
    for k in cfg.get("macros").keys().into_iter().rev() { o = o.replace(&format!("&{k}"), &cfg.get("macros").get(&k).s("")); }
    for (k, v) in reps { o = o.replace(&k, &v); }
    o
}

pub fn conditions_ok(app: &App, cond: &Json, c: &Ctx) -> bool {
    if cond.get("require_shield").b(true) && !app.shield() && c.kind != "test" { return false }
    let profs = cond.get("profiles").arr();
    if !profs.is_empty() && !profs.iter().any(|p| p.i(-1) == app.profile()) { return false }
    let cams = cond.get("cameras").arr();
    if !cams.is_empty() && !cams.iter().any(|x| x.str() == Some(&c.cam)) { return false }
    let zones = cond.get("zones").s("");
    if !zones.is_empty() && !zones.chars().any(|z| c.zones.contains(z)) { return false }
    let labels = cond.get("labels").s("");
    if !labels.is_empty() {
        let memo = c.memo.to_lowercase();
        // comma = OR, '+' = AND, ':NN' = min confidence (checked by alert generator)
        let hit = labels.split(',').any(|alt| alt.split('+').all(|l| { let l = l.split(':').next().unwrap_or("").trim().to_lowercase(); !l.is_empty() && memo.contains(&l) }));
        if !hit { return false }
    }
    let notl = cond.get("not_labels").s("");
    if !notl.is_empty() && notl.split(',').any(|l| c.memo.to_lowercase().contains(l.trim().to_lowercase().as_str())) { return false }
    let lists = cond.get("plate_lists").s("");
    if !lists.is_empty() && !lists.split(',').any(|l| l.trim() == c.extra.get("list").s("new")) { return false }
    let (hf, ht) = (cond.get("hour_from").i(-1), cond.get("hour_to").i(-1));
    if hf >= 0 && ht >= 0 { let h = util::civil(util::now()).3 as i64; let inside = if hf <= ht { h >= hf && h < ht } else { h >= hf || h < ht }; if !inside { return false } }
    true
}

/// Run named action sets asynchronously.
pub fn fire(app: &Arc<App>, sets: &[Json], ctx: Ctx) {
    for s in sets {
        let name = s.s("");
        let Some(set) = app.cfg().get("action_sets").get(&name).clone().into_some() else { app.log(1, "actions", &format!("unknown action set {name}")); continue };
        if !conditions_ok(app, set.get("conditions"), &ctx) { continue }
        let (app, ctx) = (app.clone(), ctx.clone());
        std::thread::spawn(move || {
            for a in set.get("actions").arr() { if let Err(e) = run_action(&app, a, &ctx) { app.log(2, &format!("action:{name}"), &e) } }
        });
    }
}
trait IntoSome { fn into_some(self) -> Option<Json>; }
impl IntoSome for Json { fn into_some(self) -> Option<Json> { if self.is_null() { None } else { Some(self) } } }

pub fn run_action(app: &Arc<App>, a: &Json, c: &Ctx) -> Result<(), String> {
    let x = |k: &str| expand(app, &a.get(k).s(""), c);
    match a.get("type").s("").as_str() {
        "web" | "push" => {
            let url = x("url");
            let method = a.get("method").s(if a.get("body").is_null() { "GET" } else { "POST" });
            let mut r = crate::http::ClientReq::new(&method, &url);
            for h in a.get("headers").keys() { r.headers.push((h.clone(), expand(app, &a.get("headers").get(&h).s(""), c))); }
            if !a.get("body").is_null() { r.body = Some(x("body").into_bytes()); }
            if a.get("attach_image").b(false) && !c.image.is_empty() { r.files.push(("image".into(), app.db.thumb_path(&c.image))); }
            let (code, _) = app.client.send(r)?;
            if code >= 400 { return Err(format!("{url} -> HTTP {code}")) }
        }
        "mqtt" => {
            let m = app.cfg().get("mqtt").clone();
            let topic = format!("{}/{}", m.get("topic_prefix").s("irisrs"), x("topic"));
            let payload = if a.get("payload").is_null() { Json::obj().with("camera", c.cam.as_str()).with("type", c.kind.as_str()).with("memo", c.memo.as_str()).with("plate", c.plate.as_str()).with("time", util::now()).dump() } else { x("payload") };
            crate::http::mqtt_publish(&m.get("host").s(""), m.get("port").i(1883) as u16, &m.get("client_id").s("irisrs"), &m.get("user").s(""), &m.get("pass").s(""), &topic, payload.as_bytes(), a.get("retain").b(false)).map_err(|e| e.to_string())?;
        }
        "email" | "sms" => {
            let m = app.cfg().get("email").clone();
            let img = if a.get("attach_image").b(true) && !c.image.is_empty() { Some(app.db.thumb_path(&c.image)) } else { None };
            app.client.smtp(&m.get("smtp_url").s(""), &m.get("user").s(""), &m.get("pass").s(""), &m.get("from").s(""), &x("to"), &x("subject"), &x("body"), if a.get("type").s("") == "sms" { None } else { img.as_deref() }).map(|_| ())?;
        }
        "run" => {
            let mut cmd = Command::new(x("program"));
            for arg in a.get("args").arr() { cmd.arg(expand(app, &arg.s(""), c)); }
            let child = cmd.spawn().map_err(|e| e.to_string())?;
            if a.get("wait").b(false) { let _ = child.wait_with_output(); }
        }
        "sound" => { let p = x("file"); let player = a.get("player").s(if cfg!(windows) { "powershell" } else { "aplay" });
            let mut cmd = Command::new(&player);
            if player == "powershell" { cmd.args(["-NoProfile", "-c", &format!("(New-Object Media.SoundPlayer '{}').PlaySync()", p.replace('\'', "''"))]); } else { cmd.arg(&p); }
            cmd.spawn().map_err(|e| e.to_string())?; }
        "file" => { use std::io::Write; let p = x("path"); if let Some(d) = std::path::Path::new(&p).parent() { let _ = std::fs::create_dir_all(d); }
            let mut f = std::fs::OpenOptions::new().create(true).append(true).open(&p).map_err(|e| e.to_string())?; f.write_all(x("text").as_bytes()).map_err(|e| e.to_string())?; }
        "switch" => { // Sonoff/eWeLink DIY mode or any HTTP-controlled relay
            let url = format!("http://{}/zeroconf/switch", x("host"));
            let mut r = crate::http::ClientReq::new("POST", &url);
            r.headers.push(("Content-Type".into(), "application/json".into()));
            r.body = Some(Json::obj().with("deviceid", "").with("data", Json::obj().with("switch", a.get("state").s("on"))).dump().into_bytes());
            app.client.send(r)?;
        }
        "shield" => { app.cfg.write().unwrap().set("shield", a.get("on").b(true)); let _ = app.save_cfg(); }
        "profile" => { let p = a.get("profile").i(1); app.cfg.write().unwrap().set("profile", p); if a.get("hold").b(false) { app.hold_profile.store(p, std::sync::atomic::Ordering::Relaxed) } let _ = app.save_cfg(); }
        "camera" => {
            let cam = if a.get("camera").is_null() { c.cam.clone() } else { x("camera") };
            let st = app.cam(&cam).ok_or("no such camera")?;
            let cmd = match a.get("cmd").s("trigger").as_str() { "record" => CamCmd::RecToggle, "recstart" => CamCmd::RecStart, "recstop" => CamCmd::RecStop, "snapshot" => CamCmd::Snapshot, "reset" => CamCmd::Reset, _ => CamCmd::Trigger(format!("from {}", c.cam)) };
            if let Some(p) = a.get("ptz_preset").num() { crate::ptz::command(app, &cam, &format!("preset{}", p as i64)).ok(); }
            st.send(cmd);
        }
        "axis_io" => { // drive an Axis camera/door-station output port (relay, siren, light)
            let port = a.get("port").i(1);
            let st = match a.get("state").s("on").as_str() { "off" => "\\".to_string(), "pulse" => format!("/{}\\", a.get("ms").i(500)), _ => "/".to_string() };
            let url = format!("http://{}/axis-cgi/io/port.cgi?action={port}:{st}", x("host"));
            let mut r = crate::http::ClientReq::new("GET", &url);
            if !a.get("user").s("").is_empty() { r.auth = Some((x("user"), x("pass"))); }
            let (code, b) = app.client.send(r)?;
            if code >= 400 { return Err(format!("Axis I/O HTTP {code}: {}", String::from_utf8_lossy(&b).trim())) }
        }
        "wait" => std::thread::sleep(std::time::Duration::from_millis(a.get("ms").i(1000) as u64)),
        "popup" => app.log(3, &c.cam, &x("text")),
        t => return Err(format!("unknown action type {t}")),
    }
    Ok(())
}


// ---------------------------------------------------------------- motion notifications (email; popup/window are done by the browser)

/// Address people use to reach IrisRS: System settings → web.public_url, else this server's LAN address.
pub fn base_url(app: &App) -> String {
    let w = app.cfg().get("web").clone();
    let pu = w.get("public_url").s("").trim().trim_end_matches('/').to_string();
    if !pu.is_empty() { return pu }
    let ip = crate::discovery::local_ipv4().map(|i| i.to_string()).unwrap_or("localhost".into());
    format!("{}://{ip}:{}", if w.get("https").b(true) { "https" } else { "http" }, w.get("port").i(8081))
}

static LAST_MAIL: std::sync::Mutex<Vec<(String, i64)>> = std::sync::Mutex::new(Vec::new());

/// Called for every motion alert. Sends the email (in the background) unless this camera emailed
/// within the cool-down period.
pub fn motion_notify(app: &std::sync::Arc<App>, cfg: &Json, short: &str, alert_id: i64, image: &str) {
    let n = cfg.get("motion_notify").clone();
    if !n.get("email").b(false) { return }
    let to = n.get("email_to").s("").trim().to_string();
    if to.is_empty() { app.log(1, short, "motion email is on but no address is set (Notifications)"); return }
    let now = util::now(); let cool = n.get("cooldown_s").i(120).max(0);
    { let mut g = LAST_MAIL.lock().unwrap(); if let Some(x) = g.iter_mut().find(|x| x.0 == short) { if now - x.1 < cool { return } x.1 = now; } else { g.push((short.to_string(), now)); } }
    let (a, short, name, image) = (app.clone(), short.to_string(), cfg.get("name").s(short), image.to_string());
    std::thread::spawn(move || {
        let base = base_url(&a);
        let body = format!("Motion detected on {name} at {}.\r\n\r\nWatch live:\r\n  {base}/?cam={short}\r\n\r\nDirect video stream (browser, VLC):\r\n  {base}/mjpg/{short}\r\n\r\nThis alert in IrisRS:\r\n  {base}/#alerts\r\n\r\nAlert id {alert_id}. Further motion on this camera is not emailed for {} minute(s).\r\n",
            util::fmt_time(util::now()), (cool + 59) / 60);
        let m = a.cfg().get("email").clone();
        let img = if image.is_empty() { None } else { Some(a.db.thumb_path(&image)) };
        a.log(0, &short, &format!("sending motion email to {to} via {}", crate::http::smtp_url(&m.get("smtp_url").s("")).unwrap_or_default()));
        match a.client.smtp(&m.get("smtp_url").s(""), &m.get("user").s(""), &m.get("pass").s(""), &m.get("from").s(""), &to, &format!("IrisRS: motion on {name}"), &body, img.as_deref()) {
            Ok(reply) => a.log(0, &short, &format!("motion email to {to} accepted by the mail server: {reply}")),
            Err(e) => a.log(2, &short, &format!("motion email failed: {}", util::mask_creds(&e))),
        }
    });
}
