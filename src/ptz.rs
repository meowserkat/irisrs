//! PTZ control: ONVIF (ContinuousMove/Stop/GotoPreset/SetPreset/GotoHome with WS-Security
//! UsernameToken digest) or generic HTTP URL templates per command.
use crate::state::App;
use crate::util;

#[allow(dead_code)]
pub const COMMANDS: &[&str] = &["left", "right", "up", "down", "upleft", "upright", "downleft", "downright", "zoomin", "zoomout", "stop", "home", "preset1..20", "setpreset1..20", "focusnear", "focusfar", "irisopen", "irisclose"];

pub fn command(app: &App, cam: &str, cmd: &str) -> Result<String, String> {
    let c = app.cam_cfg(cam).ok_or("no such camera")?;
    let p = c.get("ptz");
    match p.get("type").s("none").as_str() {
        "axis" => {
            let host = { let u = p.get("url").s(""); if u.is_empty() { format!("http://{}", c.get("host").s("")) } else { u.trim_end_matches('/').to_string() } };
            let (user, pass) = (if p.get("user").s("").is_empty() { c.get("user").s("") } else { p.get("user").s("") }, if p.get("pass").s("").is_empty() { c.get("pass").s("") } else { p.get("pass").s("") });
            let sp = p.get("speed").i(50);
            let ch = c.get("channel").i(1);
            let q = match cmd {
                "left" => format!("continuouspantiltmove=-{sp},0"), "right" => format!("continuouspantiltmove={sp},0"),
                "up" => format!("continuouspantiltmove=0,{sp}"), "down" => format!("continuouspantiltmove=0,-{sp}"),
                "upleft" => format!("continuouspantiltmove=-{sp},{sp}"), "upright" => format!("continuouspantiltmove={sp},{sp}"),
                "downleft" => format!("continuouspantiltmove=-{sp},-{sp}"), "downright" => format!("continuouspantiltmove={sp},-{sp}"),
                "zoomin" => format!("continuouszoommove={sp}"), "zoomout" => format!("continuouszoommove=-{sp}"),
                "focusnear" => format!("continuousfocusmove=-{sp}"), "focusfar" => format!("continuousfocusmove={sp}"),
                "irisopen" => format!("continuousirismove={sp}"), "irisclose" => format!("continuousirismove=-{sp}"),
                "stop" => "continuouspantiltmove=0,0&continuouszoommove=0".into(), "home" => "move=home".into(), "autofocus" => "autofocus=on".into(),
                x if x.starts_with("setpreset") => format!("setserverpresetno={}", &x[9..]),
                x if x.starts_with("preset") => format!("gotoserverpresetno={}", &x[6..]),
                x => return Err(format!("unsupported Axis PTZ command {x}")),
            };
            let url = format!("{host}/axis-cgi/com/ptz.cgi?camera={ch}&{q}");
            let (code, b) = crate::http::fast(&app.client, "GET", &url, if user.is_empty() { None } else { Some((user.as_str(), pass.as_str())) }, "", b"", 6)?;
            if code >= 400 || String::from_utf8_lossy(&b).contains("Error") { return Err(format!("Axis PTZ HTTP {code}: {}", String::from_utf8_lossy(&b).trim())) }
            if q.starts_with("continuous") && cmd != "stop" { let pulse = p.get("pulse_ms").i(400); if pulse > 0 { std::thread::sleep(std::time::Duration::from_millis(pulse as u64)); let _ = command(app, cam, "stop"); } }
            Ok("ok".into())
        }
        "http" => {
            let t = p.get("commands").get(cmd).s("");
            let t = if t.is_empty() && cmd.starts_with("preset") { p.get("commands").get("preset").s("").replace("{n}", &cmd[6..]) } else { t };
            if t.is_empty() { return Err(format!("no HTTP template for {cmd}")) }
            let url = t.replace("{user}", &p.get("user").s("")).replace("{pass}", &p.get("pass").s(""));
            let full = if url.starts_with("http") { url } else { format!("{}{}", p.get("url").s("").trim_end_matches('/'), url) };
            let mut r = crate::http::ClientReq::new("GET", &full);
            if !p.get("user").s("").is_empty() { r.headers.push(("Authorization".into(), format!("Basic {}", util::b64(format!("{}:{}", p.get("user").s(""), p.get("pass").s("")).as_bytes())))); }
            let (code, _) = app.client.send(r)?;
            Ok(format!("HTTP {code}"))
        }
        "onvif" => {
            let tok = p.get("profile_token").s("Profile_1");
            let spd = 0.5;
            let (x, y, z) = match cmd { "left" => (-spd, 0.0, 0.0), "right" => (spd, 0.0, 0.0), "up" => (0.0, spd, 0.0), "down" => (0.0, -spd, 0.0),
                "upleft" => (-spd, spd, 0.0), "upright" => (spd, spd, 0.0), "downleft" => (-spd, -spd, 0.0), "downright" => (spd, -spd, 0.0),
                "zoomin" => (0.0, 0.0, spd), "zoomout" => (0.0, 0.0, -spd), _ => (9.0, 0.0, 0.0) };
            let body = if x != 9.0 {
                format!(r#"<ContinuousMove xmlns="http://www.onvif.org/ver20/ptz/wsdl"><ProfileToken>{tok}</ProfileToken><Velocity><PanTilt xmlns="http://www.onvif.org/ver10/schema" x="{x}" y="{y}"/><Zoom xmlns="http://www.onvif.org/ver10/schema" x="{z}"/></Velocity></ContinuousMove>"#)
            } else if cmd == "stop" { format!(r#"<Stop xmlns="http://www.onvif.org/ver20/ptz/wsdl"><ProfileToken>{tok}</ProfileToken><PanTilt>true</PanTilt><Zoom>true</Zoom></Stop>"#) }
            else if cmd == "home" { format!(r#"<GotoHomePosition xmlns="http://www.onvif.org/ver20/ptz/wsdl"><ProfileToken>{tok}</ProfileToken></GotoHomePosition>"#) }
            else if let Some(n) = cmd.strip_prefix("setpreset") { format!(r#"<SetPreset xmlns="http://www.onvif.org/ver20/ptz/wsdl"><ProfileToken>{tok}</ProfileToken><PresetToken>{n}</PresetToken></SetPreset>"#) }
            else if let Some(n) = cmd.strip_prefix("preset") { format!(r#"<GotoPreset xmlns="http://www.onvif.org/ver20/ptz/wsdl"><ProfileToken>{tok}</ProfileToken><PresetToken>{n}</PresetToken></GotoPreset>"#) }
            else { return Err(format!("unsupported ONVIF command {cmd}")) };
            let url = format!("{}/onvif/ptz_service", p.get("url").s("").trim_end_matches('/'));
            let env = soap(&p.get("user").s(""), &p.get("pass").s(""), &body);
            let mut r = crate::http::ClientReq::new("POST", &url);
            r.headers.push(("Content-Type".into(), "application/soap+xml; charset=utf-8".into()));
            r.body = Some(env.into_bytes());
            let (code, b) = app.client.send(r)?;
            if code >= 400 { return Err(format!("ONVIF HTTP {code}: {}", String::from_utf8_lossy(&b).chars().take(300).collect::<String>())) }
            // auto-stop continuous moves after a short pulse, like a joystick tap
            if x != 9.0 { let pulse = p.get("pulse_ms").i(400); if pulse > 0 { std::thread::sleep(std::time::Duration::from_millis(pulse as u64)); let _ = command(app, cam, "stop"); } }
            Ok("ok".into())
        }
        _ => Err("PTZ not configured for this camera".into()),
    }
}

pub fn soap(user: &str, pass: &str, body: &str) -> String {
    let sec = if user.is_empty() { String::new() } else {
        let nonce: Vec<u8> = (0..16).map(|_| util::rand_u64() as u8).collect();
        let (y, mo, d, h, mi, s, _) = { let t = util::now() - util::tz(); util::civil(t) };
        let created = format!("{y:04}-{mo:02}-{d:02}T{h:02}:{mi:02}:{s:02}Z");
        let mut buf = nonce.clone(); buf.extend_from_slice(created.as_bytes()); buf.extend_from_slice(pass.as_bytes());
        let digest = util::b64(&util::sha1(&buf));
        format!(r#"<s:Header><Security xmlns="http://docs.oasis-open.org/wss/2004/01/oasis-200401-wss-wssecurity-secext-1.0.xsd" s:mustUnderstand="1"><UsernameToken><Username>{user}</Username><Password Type="http://docs.oasis-open.org/wss/2004/01/oasis-200401-wss-username-token-profile-1.0#PasswordDigest">{digest}</Password><Nonce EncodingType="http://docs.oasis-open.org/wss/2004/01/oasis-200401-wss-soap-message-security-1.0#Base64Binary">{}</Nonce><Created xmlns="http://docs.oasis-open.org/wss/2004/01/oasis-200401-wss-wssecurity-utility-1.0.xsd">{created}</Created></UsernameToken></Security></s:Header>"#, util::b64(&nonce))
    };
    format!(r#"<?xml version="1.0" encoding="UTF-8"?><s:Envelope xmlns:s="http://www.w3.org/2003/05/soap-envelope">{sec}<s:Body>{body}</s:Body></s:Envelope>"#)
}

// ---------------------------------------------------------------- live-view PTZ (click / drag / zoom slider)

fn axis_req(app: &App, c: &crate::json::Json, q: &str) -> Result<String, String> {
    let p = c.get("ptz");
    let host = { let u = p.get("url").s(""); if u.is_empty() { format!("http://{}", c.get("host").s("")) } else { u.trim_end_matches('/').to_string() } };
    let (user, pass) = (if p.get("user").s("").is_empty() { c.get("user").s("") } else { p.get("user").s("") }, if p.get("pass").s("").is_empty() { c.get("pass").s("") } else { p.get("pass").s("") });
    let url = format!("{host}/axis-cgi/com/ptz.cgi?camera={}&{q}", c.get("channel").i(1));
    let (code, b) = crate::http::fast(&app.client, "GET", &url, if user.is_empty() { None } else { Some((user.as_str(), pass.as_str())) }, "", b"", 6)?;
    let body = String::from_utf8_lossy(&b).to_string();
    if code >= 400 || body.contains("Error") { return Err(format!("Axis PTZ HTTP {code}: {}", body.trim())) }
    Ok(body)
}

fn onvif_req(app: &App, c: &crate::json::Json, body: &str) -> Result<String, String> {
    let p = c.get("ptz");
    let url = format!("{}/onvif/ptz_service", p.get("url").s("").trim_end_matches('/'));
    let env = soap(&p.get("user").s(""), &p.get("pass").s(""), body);
    let (code, b) = crate::http::fast(&app.client, "POST", &url, None, "Content-Type: application/soap+xml; charset=utf-8\r\n", env.as_bytes(), 6)?;
    let s = String::from_utf8_lossy(&b).to_string();
    if code >= 400 { return Err(format!("ONVIF HTTP {code}: {}", s.chars().take(300).collect::<String>())) }
    Ok(s)
}

/// Point the camera at a spot in the picture: fx, fy = 0..1 from the top-left corner.
pub fn center(app: &App, cam: &str, fx: f64, fy: f64) -> Result<String, String> {
    let c = app.cam_cfg(cam).ok_or("no such camera")?;
    let (fx, fy) = (fx.clamp(0.0, 1.0), fy.clamp(0.0, 1.0));
    match c.get("ptz").get("type").s("none").as_str() {
        // Axis does this exactly: it knows its own field of view at every zoom level
        "axis" => axis_req(app, &c, &format!("center={},{}&imagewidth=1000&imageheight=1000", (fx * 1000.0).round(), (fy * 1000.0).round())).map(|_| "ok".into()),
        "onvif" => {
            // ONVIF: relative move scaled by an adjustable gain (cameras differ; "center_gain" on the PTZ settings)
            let g = c.get("ptz").get("center_gain").f(0.25);
            let (x, y) = ((fx - 0.5) * 2.0 * g, (0.5 - fy) * 2.0 * g);
            let tok = c.get("ptz").get("profile_token").s("Profile_1");
            onvif_req(app, &c, &format!(r#"<RelativeMove xmlns="http://www.onvif.org/ver20/ptz/wsdl"><ProfileToken>{tok}</ProfileToken><Translation><PanTilt xmlns="http://www.onvif.org/ver10/schema" x="{x:.4}" y="{y:.4}"/></Translation></RelativeMove>"#)).map(|_| "ok (approximate)".into())
        }
        _ => Err("click-to-center needs an Axis or ONVIF PTZ camera".into()),
    }
}

/// Last time a moving (drag) command arrived per camera: the camera stops by itself if the browser goes quiet.
static MOVING: std::sync::Mutex<Vec<(String, i64)>> = std::sync::Mutex::new(Vec::new());

/// Continuous move at a speed: pan, tilt, zoom each -1..1 (0,0,0 = stop). Used by click-and-drag.
pub fn velocity(app: &std::sync::Arc<App>, cam: &str, pan: f64, tilt: f64, zoom: f64) -> Result<String, String> {
    let c = app.cam_cfg(cam).ok_or("no such camera")?;
    let (pan, tilt, zoom) = (pan.clamp(-1.0, 1.0), tilt.clamp(-1.0, 1.0), zoom.clamp(-1.0, 1.0));
    let stop = pan == 0.0 && tilt == 0.0 && zoom == 0.0;
    let r = match c.get("ptz").get("type").s("none").as_str() {
        "axis" => axis_req(app, &c, &format!("continuouspantiltmove={},{}&continuouszoommove={}", (pan * 100.0).round(), (tilt * 100.0).round(), (zoom * 100.0).round())),
        "onvif" => {
            let tok = c.get("ptz").get("profile_token").s("Profile_1");
            if stop { onvif_req(app, &c, &format!(r#"<Stop xmlns="http://www.onvif.org/ver20/ptz/wsdl"><ProfileToken>{tok}</ProfileToken><PanTilt>true</PanTilt><Zoom>true</Zoom></Stop>"#)) }
            else { onvif_req(app, &c, &format!(r#"<ContinuousMove xmlns="http://www.onvif.org/ver20/ptz/wsdl"><ProfileToken>{tok}</ProfileToken><Velocity><PanTilt xmlns="http://www.onvif.org/ver10/schema" x="{pan:.3}" y="{tilt:.3}"/><Zoom xmlns="http://www.onvif.org/ver10/schema" x="{zoom:.3}"/></Velocity></ContinuousMove>"#)) }
        }
        _ => return Err("drag-to-move needs an Axis or ONVIF PTZ camera".into()),
    };
    r?;
    // safety: if no new command arrives within 1.5 s (browser closed, network lost) stop the camera
    let now = util::now_ms();
    { let mut m = MOVING.lock().unwrap(); m.retain(|x| x.0 != cam); if !stop { m.push((cam.to_string(), now)); } }
    if !stop {
        let (a, cam2) = (app.clone(), cam.to_string());
        std::thread::spawn(move || { std::thread::sleep(std::time::Duration::from_millis(1500));
            let still = MOVING.lock().unwrap().iter().any(|x| x.0 == cam2 && x.1 == now);
            if still { MOVING.lock().unwrap().retain(|x| x.0 != cam2); let _ = velocity(&a, &cam2, 0.0, 0.0, 0.0); } });
    }
    Ok("ok".into())
}

/// Zoom position 0..1 (0 = widest). `set` = Some(z) moves there; returns the position afterwards (or now).
pub fn zoom(app: &App, cam: &str, set: Option<f64>) -> Result<f64, String> {
    let c = app.cam_cfg(cam).ok_or("no such camera")?;
    match c.get("ptz").get("type").s("none").as_str() {
        "axis" => {
            if let Some(z) = set { axis_req(app, &c, &format!("zoom={}", (1.0 + z.clamp(0.0, 1.0) * 9998.0).round()))?; return Ok(z) }
            let b = axis_req(app, &c, "query=position")?;
            let z = b.lines().find_map(|l| l.trim().strip_prefix("zoom=")).and_then(|v| v.trim().parse::<f64>().ok()).ok_or("camera did not report a zoom position")?;
            Ok(((z - 1.0) / 9998.0).clamp(0.0, 1.0))
        }
        "onvif" => {
            let tok = c.get("ptz").get("profile_token").s("Profile_1");
            if let Some(z) = set {
                onvif_req(app, &c, &format!(r#"<AbsoluteMove xmlns="http://www.onvif.org/ver20/ptz/wsdl"><ProfileToken>{tok}</ProfileToken><Position><Zoom xmlns="http://www.onvif.org/ver10/schema" x="{:.3}"/></Position></AbsoluteMove>"#, z.clamp(0.0, 1.0)))?; return Ok(z)
            }
            let b = onvif_req(app, &c, &format!(r#"<GetStatus xmlns="http://www.onvif.org/ver20/ptz/wsdl"><ProfileToken>{tok}</ProfileToken></GetStatus>"#))?;
            // <tt:Zoom x="0.25" .../>
            let z = b.split("Zoom").skip(1).find_map(|s| s.split("x=\"").nth(1).and_then(|v| v.split('"').next()).and_then(|v| v.parse::<f64>().ok())).ok_or("camera did not report a zoom position")?;
            Ok(z.clamp(0.0, 1.0))
        }
        _ => Err("zoom slider needs an Axis or ONVIF PTZ camera".into()),
    }
}
