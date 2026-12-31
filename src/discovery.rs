//! Camera discovery and onboarding: ONVIF WS-Discovery, RTSP port scan of the local subnet,
//! ONVIF stream lookup (GetDeviceInformation / GetProfiles / GetStreamUri), brand URL presets,
//! and a connection test that grabs a snapshot with ffmpeg.
use crate::json::Json;
use crate::state::App;
use crate::util;
use std::collections::BTreeMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream, UdpSocket};
use std::time::{Duration, Instant};

// ------------------------------------------------------------------ tiny XML helpers
/// All text contents of elements with local name `name` (namespace prefixes ignored).
pub fn xml_texts(x: &str, name: &str) -> Vec<String> {
    let mut out = vec![]; let mut i = 0;
    while let Some(p) = x[i..].find('<') {
        let s = i + p + 1; let Some(e) = x[s..].find('>') else { break }; let tag = &x[s..s + e];
        i = s + e + 1;
        if tag.starts_with('/') || tag.ends_with('/') { continue }
        let tname = tag.split_whitespace().next().unwrap_or("");
        let local = tname.rsplit(':').next().unwrap_or(tname);
        if local == name {
            let close_pat = format!("</{tname}>");
            if let Some(c) = x[i..].find(&close_pat) { out.push(x[i..i + c].trim().to_string()); }
        }
    }
    out
}
/// Attribute values `attr` on elements with local name `name`.
pub fn xml_attrs(x: &str, name: &str, attr: &str) -> Vec<String> {
    let mut out = vec![]; let mut i = 0;
    while let Some(p) = x[i..].find('<') {
        let s = i + p + 1; let Some(e) = x[s..].find('>') else { break }; let tag = &x[s..s + e]; i = s + e + 1;
        let tname = tag.split_whitespace().next().unwrap_or("");
        if tname.rsplit(':').next() == Some(name) {
            if let Some(a) = tag.find(&format!("{attr}=\"")) { let v = &tag[a + attr.len() + 2..]; if let Some(q) = v.find('"') { out.push(v[..q].to_string()) } }
        }
    }
    out
}
fn unescape(s: &str) -> String { s.replace("&amp;", "&").replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'") }

// ------------------------------------------------------------------ discovery
pub fn local_ipv4() -> Option<Ipv4Addr> {
    let s = UdpSocket::bind("0.0.0.0:0").ok()?; s.connect("192.0.2.1:80").ok()?; // no packet is sent
    match s.local_addr().ok()?.ip() { IpAddr::V4(v) if !v.is_loopback() => Some(v), _ => None }
}

/// This computer's address as seen from `host`: the address of the network interface Windows/Linux
/// would use to reach it (servers often have several — LAN, camera network, VPN). No packet is sent.
pub fn ip_toward(host: &str) -> Option<Ipv4Addr> {
    let h = host.trim(); if h.is_empty() { return None }
    let target = if h.contains(':') { h.to_string() } else { format!("{h}:80") };
    let s = UdpSocket::bind("0.0.0.0:0").ok()?; s.connect(target).ok()?;
    match s.local_addr().ok()?.ip() { IpAddr::V4(v) if !v.is_loopback() && !v.is_unspecified() => Some(v), _ => None }
}

/// ONVIF WS-Discovery: multicast a Probe and collect ProbeMatches for `wait`.
pub fn ws_discovery(wait: Duration) -> Vec<Json> {
    let mut found: BTreeMap<String, Json> = BTreeMap::new();
    let Ok(sock) = UdpSocket::bind("0.0.0.0:0") else { return vec![] };
    let _ = sock.set_read_timeout(Some(Duration::from_millis(200)));
    let _ = sock.set_multicast_ttl_v4(2);
    let id = format!("uuid:{}-{}-4{}-a{}-{}", util::rand_hex(8), util::rand_hex(4), util::rand_hex(3), util::rand_hex(3), util::rand_hex(12));
    for types in ["dn:NetworkVideoTransmitter", "tds:Device"] {
        let probe = format!(r#"<?xml version="1.0" encoding="UTF-8"?><e:Envelope xmlns:e="http://www.w3.org/2003/05/soap-envelope" xmlns:w="http://schemas.xmlsoap.org/ws/2004/08/addressing" xmlns:d="http://schemas.xmlsoap.org/ws/2005/04/discovery" xmlns:dn="http://www.onvif.org/ver10/network/wsdl" xmlns:tds="http://www.onvif.org/ver10/device/wsdl"><e:Header><w:MessageID>{id}</w:MessageID><w:To e:mustUnderstand="true">urn:schemas-xmlsoap-org:ws:2005:04:discovery</w:To><w:Action e:mustUnderstand="true">http://schemas.xmlsoap.org/ws/2005/04/discovery/Probe</w:Action></e:Header><e:Body><d:Probe><d:Types>{types}</d:Types></d:Probe></e:Body></e:Envelope>"#);
        let _ = sock.send_to(probe.as_bytes(), "239.255.255.250:3702");
        // also direct to the subnet broadcast for networks that drop multicast
        if let Some(ip) = local_ipv4() { let o = ip.octets(); let _ = sock.set_broadcast(true); let _ = sock.send_to(probe.as_bytes(), (Ipv4Addr::new(o[0], o[1], o[2], 255), 3702)); }
    }
    let t0 = Instant::now(); let mut buf = vec![0u8; 65535];
    while t0.elapsed() < wait {
        let Ok((n, from)) = sock.recv_from(&mut buf) else { continue };
        let x = String::from_utf8_lossy(&buf[..n]).to_string();
        if !x.contains("ProbeMatch") { continue }
        let xaddrs = xml_texts(&x, "XAddrs").join(" ");
        let scopes = xml_texts(&x, "Scopes").join(" ");
        let scope = |k: &str| scopes.split_whitespace().find_map(|s| s.split(&format!("onvif.org/{k}/")).nth(1).map(|v| util::url_decode(v).replace('_', " ")));
        // prefer the address the device advertises (replies can arrive via another interface/NAT)
        let from_ip = from.ip().to_string();
        let xaddr = xaddrs.split_whitespace().find(|u| u.contains(&from_ip)).or(xaddrs.split_whitespace().find(|u| !u.contains('['))).unwrap_or("").to_string();
        let ip = xaddr.split("//").nth(1).and_then(|r| r.split(['/', ':']).next()).filter(|h| h.parse::<Ipv4Addr>().is_ok()).map(String::from).unwrap_or(from_ip);
        found.insert(ip.clone(), Json::obj().with("ip", ip.as_str()).with("onvif", true).with("xaddr", xaddr)
            .with("name", scope("name").unwrap_or_default()).with("model", scope("hardware").unwrap_or_default())
            .with("manufacturer", scope("mfr").or_else(|| scope("manufacturer")).unwrap_or_default()).with("location", scope("location").unwrap_or_default()).with("source", "onvif"));
    }
    found.into_values().collect()
}

fn port_open(ip: Ipv4Addr, port: u16, ms: u64) -> bool { TcpStream::connect_timeout(&SocketAddr::new(IpAddr::V4(ip), port), Duration::from_millis(ms)).is_ok() }

/// Parse "192.168.1.0/24", "192.168.1.10-60", "192.168.1.*" or empty (= local /24).
pub fn parse_range(r: &str) -> Vec<Ipv4Addr> {
    let r = r.trim();
    let base = |s: &str| -> Option<[u8; 3]> { let p: Vec<u8> = s.split('.').take(3).filter_map(|x| x.parse().ok()).collect(); if p.len() == 3 { Some([p[0], p[1], p[2]]) } else { None } };
    let (b, lo, hi) = if r.is_empty() {
        match local_ipv4() { Some(ip) => { let o = ip.octets(); ([o[0], o[1], o[2]], 1u8, 254u8) } None => return vec![] }
    } else if let Some((ip, _)) = r.split_once('/') { match base(ip) { Some(b) => (b, 1, 254), None => return vec![] } }
    else if let Some((a, z)) = r.split_once('-') { match (base(a), a.rsplit('.').next().and_then(|x| x.parse().ok()), z.rsplit('.').next().and_then(|x| x.parse().ok())) { (Some(b), Some(l), Some(h)) => (b, l, h), _ => return vec![] } }
    else if r.ends_with(".*") { match base(r) { Some(b) => (b, 1, 254), None => return vec![] } }
    else { match r.parse::<Ipv4Addr>() { Ok(ip) => return vec![ip], Err(_) => return vec![] } };
    (lo..=hi.max(lo)).map(|d| Ipv4Addr::new(b[0], b[1], b[2], d)).collect()
}

/// TCP scan for camera ports (RTSP 554/8554, HTTP 80/8000/8080, ONVIF 2020) across a range.
pub fn port_scan(range: &str) -> Vec<Json> {
    let ips = parse_range(range);
    let ports: [u16; 6] = [554, 8554, 80, 8000, 8080, 2020];
    let results = std::sync::Arc::new(std::sync::Mutex::new(vec![]));
    for chunk in ips.chunks(32) {
        let hs: Vec<_> = chunk.iter().map(|&ip| { let res = results.clone(); std::thread::spawn(move || {
            // RTSP first; only probe the other ports on hosts that look like cameras (keeps a /24 scan ~5 s)
            let rtsp: Vec<u16> = [554u16, 8554].into_iter().filter(|&p| port_open(ip, p, 350)).collect();
            if rtsp.is_empty() { return }
            let mut open = rtsp; open.extend(ports.iter().copied().filter(|p| *p != 554 && *p != 8554).filter(|&p| port_open(ip, p, 350)));
            if !open.is_empty() { res.lock().unwrap().push(Json::obj().with("ip", ip.to_string()).with("ports", open.iter().map(|p| *p as i64).collect::<Vec<_>>()).with("rtsp", true).with("source", "scan")); }
        })}).collect();
        for h in hs { let _ = h.join(); }
    }
    let v = results.lock().unwrap().clone(); v
}

/// Full search: WS-Discovery + port scan, merged by IP, flagged if already configured.
pub fn search(app: &App, range: &str, scan: bool) -> Json {
    let t0 = Instant::now();
    let mut by_ip: BTreeMap<String, Json> = BTreeMap::new();
    let scan_thread = if scan { let r = range.to_string(); Some(std::thread::spawn(move || port_scan(&r))) } else { None };
    for d in ws_discovery(Duration::from_millis(3000)) { by_ip.insert(d.get("ip").s(""), d); }
    if let Some(h) = scan_thread { for d in h.join().unwrap_or_default() {
        let ip = d.get("ip").s("");
        match by_ip.get_mut(&ip) { Some(e) => { e.set("rtsp", true); e.set("ports", d.get("ports").clone()); } None => { by_ip.insert(ip, d); } }
    }}
    let cams = app.cfg().get("cameras").clone();
    let mut out: Vec<Json> = by_ip.into_values().map(|mut d| {
        let ip = d.get("ip").s("");
        let existing = cams.arr().iter().find(|c| c.get("host").s("") == ip || crate::camera::stream_urls(c).0.contains(&format!("@{ip}")) || crate::camera::stream_urls(c).0.contains(&format!("//{ip}"))).map(|c| c.get("short").s(""));
        d.set("existing", existing); d.set("brand_guess", guess_brand(&d)); d
    }).collect();
    out.sort_by_key(|d| d.get("ip").s("").split('.').filter_map(|x| x.parse::<u32>().ok()).fold(0u32, |a, b| a * 256 + b));
    Json::obj().with("devices", out).with("ms", t0.elapsed().as_millis() as i64).with("local_ip", local_ipv4().map(|i| i.to_string())).with("range", if range.is_empty() { "local /24".to_string() } else { range.to_string() })
}

fn guess_brand(d: &Json) -> String {
    let m = format!("{} {} {}", d.get("manufacturer").s(""), d.get("model").s(""), d.get("name").s("")).to_lowercase();
    for (k, b) in [("axis", "axis"), ("hikvision", "hikvision"), ("hik", "hikvision"), ("annke", "hikvision"), ("dahua", "dahua"), ("amcrest", "dahua"), ("lorex", "dahua"), ("reolink", "reolink"), ("uniview", "uniview"), ("unv", "uniview"), ("hanwha", "hanwha"), ("wisenet", "hanwha"), ("samsung", "hanwha"), ("foscam", "foscam"), ("tapo", "tapo"), ("tp-link", "tapo"), ("vigi", "tapo"), ("bosch", "bosch"), ("vivotek", "vivotek"), ("mobotix", "generic"), ("ubiquiti", "unifi")] {
        if m.contains(k) { return b.into() }
    }
    if d.get("onvif").b(false) { "onvif".into() } else { "generic".into() }
}

// ------------------------------------------------------------------ brand presets
/// Known RTSP URL patterns. {user} {pass} {host} {port} {ch} are filled in.
pub fn presets() -> Json {
    let p = |id: &str, name: &str, main: &str, sub: &str, ptz: &str, note: &str| Json::obj().with("id", id).with("name", name).with("main", main).with("sub", sub).with("ptz", ptz).with("note", note);
    Json::Arr(vec![
        p("onvif", "Any ONVIF camera (automatic)", "", "", "onvif", "Enter IP and login, then press \"Get streams from camera\"."),
        p("axis", "Axis", "rtsp://{user}:{pass}@{host}:{port}/axis-media/media.amp?camera={ch}&videocodec=h264", "rtsp://{user}:{pass}@{host}:{port}/axis-media/media.amp?camera={ch}&videocodec=h264&resolution=640x360&fps=10", "axis", "Uses VAPIX; PTZ via Axis protocol."),
        p("hikvision", "Hikvision / Annke / HiLook", "rtsp://{user}:{pass}@{host}:{port}/Streaming/Channels/{ch}01", "rtsp://{user}:{pass}@{host}:{port}/Streaming/Channels/{ch}02", "onvif", "NVR channels: 1, 2, 3…"),
        p("dahua", "Dahua / Amcrest / Lorex", "rtsp://{user}:{pass}@{host}:{port}/cam/realmonitor?channel={ch}&subtype=0", "rtsp://{user}:{pass}@{host}:{port}/cam/realmonitor?channel={ch}&subtype=1", "onvif", ""),
        p("reolink", "Reolink", "rtsp://{user}:{pass}@{host}:{port}/h264Preview_0{ch}_main", "rtsp://{user}:{pass}@{host}:{port}/h264Preview_0{ch}_sub", "onvif", "Enable RTSP in the Reolink app (Network → Advanced → Server settings). 4K models: change h264 to h265 if the main stream fails."),
        p("uniview", "Uniview (UNV)", "rtsp://{user}:{pass}@{host}:{port}/unicast/c{ch}/s0/live", "rtsp://{user}:{pass}@{host}:{port}/unicast/c{ch}/s1/live", "onvif", ""),
        p("hanwha", "Hanwha / Wisenet / Samsung", "rtsp://{user}:{pass}@{host}:{port}/profile2/media.smp", "rtsp://{user}:{pass}@{host}:{port}/profile3/media.smp", "onvif", ""),
        p("tapo", "TP-Link Tapo / VIGI", "rtsp://{user}:{pass}@{host}:{port}/stream1", "rtsp://{user}:{pass}@{host}:{port}/stream2", "onvif", "Create a \"camera account\" in the Tapo app (Advanced settings) and use it here."),
        p("foscam", "Foscam", "rtsp://{user}:{pass}@{host}:{port}/videoMain", "rtsp://{user}:{pass}@{host}:{port}/videoSub", "onvif", "Older models use port 88."),
        p("bosch", "Bosch", "rtsp://{user}:{pass}@{host}:{port}/?inst=1", "rtsp://{user}:{pass}@{host}:{port}/?inst=2", "onvif", ""),
        p("vivotek", "Vivotek", "rtsp://{user}:{pass}@{host}:{port}/live1s1.sdp", "rtsp://{user}:{pass}@{host}:{port}/live1s2.sdp", "onvif", ""),
        p("unifi", "Ubiquiti UniFi Protect", "rtsps://{host}:7441/ENTER-STREAM-KEY", "", "none", "Enable RTSP per camera in UniFi Protect and paste the shown URL."),
        p("wyze", "Wyze (RTSP firmware)", "rtsp://{user}:{pass}@{host}:{port}/live", "", "none", "Requires Wyze RTSP firmware or docker-wyze-bridge."),
        p("mjpeg", "Generic MJPEG over HTTP", "http://{user}:{pass}@{host}/video.mjpg", "", "none", ""),
        p("generic", "Other / custom URL", "rtsp://{user}:{pass}@{host}:{port}/", "", "none", "Type the stream address from the camera's manual."),
    ])
}
pub fn fill_preset(tpl: &str, user: &str, pass: &str, host: &str, port: i64, ch: i64) -> String {
    let t = if user.is_empty() { tpl.replace("{user}:{pass}@", "") } else { tpl.to_string() };
    t.replace("{user}", &crate::util::url_encode(user)).replace("{pass}", &crate::util::url_encode(pass)).replace("{host}", host).replace("{port}", &port.to_string()).replace("{ch}", &ch.to_string())
}

// ------------------------------------------------------------------ ONVIF stream lookup
fn soap_call(app: &App, url: &str, user: &str, pass: &str, body: &str) -> Result<String, String> {
    let env = crate::ptz::soap(user, pass, body);
    let mut r = crate::http::ClientReq::new("POST", url);
    r.headers.push(("Content-Type".into(), "application/soap+xml; charset=utf-8".into()));
    r.body = Some(env.into_bytes()); r.timeout_s = 8;
    if !user.is_empty() { r.auth = Some((user.into(), pass.into())); } // some cameras want HTTP digest instead of WS-Security
    let (code, b) = app.client.send(r)?;
    let x = String::from_utf8_lossy(&b).to_string();
    if code == 401 || x.contains("NotAuthorized") || x.contains("not authorized") { return Err("login rejected by camera (check user name / password; ONVIF user may need to be created in the camera's web page)".into()) }
    if code >= 400 && !x.contains("Envelope") { return Err(format!("camera answered HTTP {code}")) }
    if x.contains(":Fault>") { return Err(format!("ONVIF error: {}", xml_texts(&x, "Text").join(" "))) }
    Ok(x)
}

/// A device may only send us to a network stream. Test pictures (lavfi:) and local files, which ffmpeg
/// can also open and which can write files on this computer, are for addresses typed in by an administrator.
fn is_stream_address(u: &str) -> bool { u.split_once("://").is_some_and(|(s, _)| ["rtsp", "rtsps", "http", "https"].iter().any(|k| s.eq_ignore_ascii_case(k))) }

/// Ask an ONVIF device for its identity and every stream (profile) with resolution and RTSP URL.
pub fn onvif_streams(app: &App, host_or_xaddr: &str, user: &str, pass: &str) -> Result<Json, String> {
    let dev = if host_or_xaddr.starts_with("http") { host_or_xaddr.to_string() } else { format!("http://{host_or_xaddr}/onvif/device_service") };
    let host = dev.split("//").nth(1).and_then(|r| r.split('/').next()).unwrap_or("").split(':').next().unwrap_or("").to_string();
    let info = soap_call(app, &dev, user, pass, r#"<GetDeviceInformation xmlns="http://www.onvif.org/ver10/device/wsdl"/>"#)?;
    let caps = soap_call(app, &dev, user, pass, r#"<GetCapabilities xmlns="http://www.onvif.org/ver10/device/wsdl"><Category>All</Category></GetCapabilities>"#).unwrap_or_default();
    // Media XAddr is the XAddr inside the <Media> capability block
    let media = caps.find(":Media>").or_else(|| caps.find("<Media>")).and_then(|p| xml_texts(&caps[p..], "XAddr").into_iter().next()).unwrap_or_else(|| dev.replace("device_service", "media_service"));
    let ptz = caps.find(":PTZ>").or_else(|| caps.find("<PTZ>")).and_then(|p| xml_texts(&caps[p..], "XAddr").into_iter().next());
    let profs = soap_call(app, &media, user, pass, r#"<GetProfiles xmlns="http://www.onvif.org/ver10/media/wsdl"/>"#)?;
    let tokens = xml_attrs(&profs, "Profiles", "token");
    let names = xml_texts(&profs, "Name");
    let mut streams = vec![];
    for (i, tok) in tokens.iter().enumerate() {
        // resolution: first Width/Height after this profile's opening tag
        let seg = profs.find(&format!("token=\"{tok}\"")).map(|p| &profs[p..]).unwrap_or("");
        let seg = &seg[..seg.find(":Profiles>").or_else(|| seg.find("</Profiles>")).unwrap_or(seg.len()).min(seg.len())];
        let w = xml_texts(seg, "Width").first().and_then(|v| v.parse::<i64>().ok()).unwrap_or(0);
        let h = xml_texts(seg, "Height").first().and_then(|v| v.parse::<i64>().ok()).unwrap_or(0);
        let enc = xml_texts(seg, "Encoding").first().cloned().unwrap_or_default();
        let fps = xml_texts(seg, "FrameRateLimit").first().cloned().unwrap_or_default();
        let body = format!(r#"<GetStreamUri xmlns="http://www.onvif.org/ver10/media/wsdl"><StreamSetup><Stream xmlns="http://www.onvif.org/ver10/schema">RTP-Unicast</Stream><Transport xmlns="http://www.onvif.org/ver10/schema"><Protocol>RTSP</Protocol></Transport></StreamSetup><ProfileToken>{tok}</ProfileToken></GetStreamUri>"#);
        let Ok(su) = soap_call(app, &media, user, pass, &body) else { continue };
        let Some(uri) = xml_texts(&su, "Uri").into_iter().next().map(|u| unescape(&u).trim().to_string()).filter(|u| is_stream_address(u)) else { continue };
        // put credentials into the URL so ffmpeg can authenticate
        let uri = if !user.is_empty() && !uri.contains('@') { uri.replacen("://", &format!("://{}:{}@", crate::util::url_encode(user), crate::util::url_encode(pass)), 1) } else { uri };
        let enc_token = xml_attrs(seg, "VideoEncoderConfiguration", "token").into_iter().next().unwrap_or_default();
        streams.push(Json::obj().with("enc_token", enc_token).with("token", tok.as_str()).with("name", names.get(i).cloned().unwrap_or_default()).with("width", w).with("height", h).with("encoding", enc).with("fps", fps).with("url", uri));
    }
    if streams.is_empty() { return Err("the camera returned no video streams".into()) }
    streams.sort_by_key(|s| -(s.get("width").i(0) * s.get("height").i(0)));
    let main = streams.first().map(|s| s.get("url").s("")).unwrap_or_default();
    let sub = if streams.len() > 1 { streams.last().map(|s| s.get("url").s("")).unwrap_or_default() } else { String::new() };
    let mfr = xml_texts(&info, "Manufacturer").first().cloned().unwrap_or_default();
    let model = xml_texts(&info, "Model").first().cloned().unwrap_or_default();
    Ok(Json::obj().with("host", host).with("manufacturer", mfr.as_str()).with("model", model.as_str()).with("firmware", xml_texts(&info, "FirmwareVersion").first().cloned().unwrap_or_default())
        .with("serial", xml_texts(&info, "SerialNumber").first().cloned().unwrap_or_default()).with("ptz", ptz.is_some()).with("ptz_url", ptz).with("profile_token", tokens.first().cloned().unwrap_or_default())
        .with("streams", streams).with("main", main).with("sub", sub).with("device_service", dev).with("brand_guess", guess_brand(&Json::obj().with("manufacturer", mfr).with("model", model).with("onvif", true))))
}

// ------------------------------------------------------------------ per-camera ONVIF management
/// ONVIF device-service URL and credentials for a configured camera.
pub fn cam_onvif(cam: &Json) -> (String, String, String) {
    let user = { let u = cam.get("onvif_user").s(""); if u.is_empty() { cam.get("user").s("") } else { u } };
    let pass = { let p = cam.get("onvif_pass").s(""); if p.is_empty() { cam.get("pass").s("") } else { p } };
    let dev = cam.get("onvif_url").s("");
    let dev = if !dev.is_empty() { dev } else {
        let host = { let h = cam.get("host").s(""); if !h.is_empty() { h } else { crate::camera::stream_urls(cam).0.split("://").nth(1).map(|r| r.rsplit('@').next().unwrap_or(r)).and_then(|r| r.split(['/', ':']).next()).unwrap_or("").to_string() } };
        let port = cam.get("http_port").i(80);
        format!("{}://{}{}/onvif/device_service", if cam.get("https").b(false) { "https" } else { "http" }, host, if port == 80 || port == 443 { String::new() } else { format!(":{port}") })
    };
    (dev, user, pass)
}
fn media_url(app: &App, dev: &str, user: &str, pass: &str) -> String {
    let caps = soap_call(app, dev, user, pass, r#"<GetCapabilities xmlns="http://www.onvif.org/ver10/device/wsdl"><Category>Media</Category></GetCapabilities>"#).unwrap_or_default();
    caps.find(":Media>").or_else(|| caps.find("<Media>")).and_then(|p| xml_texts(&caps[p..], "XAddr").into_iter().next()).unwrap_or_else(|| dev.replace("device_service", "media_service"))
}

/// Identity tab: manufacturer / model / firmware / serial / MAC.
pub fn device_identity(app: &App, cam: &Json) -> Result<Json, String> {
    let (dev, u, p) = cam_onvif(cam);
    let info = soap_call(app, &dev, &u, &p, r#"<GetDeviceInformation xmlns="http://www.onvif.org/ver10/device/wsdl"/>"#)?;
    let net = soap_call(app, &dev, &u, &p, r#"<GetNetworkInterfaces xmlns="http://www.onvif.org/ver10/device/wsdl"/>"#).unwrap_or_default();
    let ntp = soap_call(app, &dev, &u, &p, r#"<GetSystemDateAndTime xmlns="http://www.onvif.org/ver10/device/wsdl"/>"#).unwrap_or_default();
    let g = |x: &str, n: &str| xml_texts(x, n).first().cloned().unwrap_or_default();
    Ok(Json::obj().with("manufacturer", g(&info, "Manufacturer")).with("model", g(&info, "Model")).with("firmware", g(&info, "FirmwareVersion"))
        .with("serial", g(&info, "SerialNumber")).with("hardware_id", g(&info, "HardwareId")).with("mac", g(&net, "HwAddress").to_uppercase().replace(':', "-"))
        .with("dhcp", g(&net, "DHCP")).with("camera_time_zone", g(&ntp, "TZ")).with("refreshed", util::now()))
}

fn enc_block(x: &str, token: &str) -> Option<(String, String, String)> {
    // returns (prefix, open-tag attributes, inner xml) of the <*:Configurations token="…"> element
    let p = x.find(&format!("token=\"{token}\""))?;
    let open_start = x[..p].rfind('<')?;
    let tag = x[open_start + 1..].split_whitespace().next()?.to_string(); // e.g. trt:Configurations
    let open_end = open_start + x[open_start..].find('>')? + 1;
    let close = x[open_end..].find(&format!("</{tag}>"))? + open_end;
    let attrs = x[open_start + 1 + tag.len()..open_end - 1].trim().to_string();
    let inner = x[open_end..close].to_string();
    let prefix = inner.split('<').nth(1).and_then(|t| t.split(':').next()).filter(|p| !p.contains(' ') && !p.contains('>')).unwrap_or("tt").to_string();
    Some((prefix, attrs, inner))
}
fn set_tag(inner: &str, prefix: &str, name: &str, val: &str) -> String {
    let (o, c) = (format!("<{prefix}:{name}>"), format!("</{prefix}:{name}>"));
    match (inner.find(&o), inner.find(&c)) { (Some(a), Some(b)) if b > a => format!("{}{}{}{}", &inner[..a + o.len()], val, &c, &inner[b + c.len()..]), _ => inner.to_string() }
}

/// Video tab: list the camera's encoder configurations (streams) with their options.
pub fn encoder_configs(app: &App, cam: &Json) -> Result<Json, String> {
    let (dev, u, p) = cam_onvif(cam);
    let media = media_url(app, &dev, &u, &p);
    let x = soap_call(app, &media, &u, &p, r#"<GetVideoEncoderConfigurations xmlns="http://www.onvif.org/ver10/media/wsdl"/>"#)?;
    let mut out = vec![];
    for tok in xml_attrs(&x, "Configurations", "token") {
        let Some((_, _, inner)) = enc_block(&x, &tok) else { continue };
        let g = |n: &str| xml_texts(&inner, n).first().cloned().unwrap_or_default();
        let opts = soap_call(app, &media, &u, &p, &format!(r#"<GetVideoEncoderConfigurationOptions xmlns="http://www.onvif.org/ver10/media/wsdl"><ConfigurationToken>{tok}</ConfigurationToken></GetVideoEncoderConfigurationOptions>"#)).unwrap_or_default();
        let enc = g("Encoding");
        let sect = opts.find(&format!(":{}>", if enc.eq_ignore_ascii_case("h265") { "H265" } else if enc.eq_ignore_ascii_case("jpeg") { "JPEG" } else { "H264" })).map(|i| &opts[i..]).unwrap_or(&opts);
        let ws = xml_texts(sect, "Width"); let hs = xml_texts(sect, "Height");
        let mut res: Vec<String> = ws.iter().zip(hs.iter()).map(|(w, h)| format!("{w}x{h}")).collect(); res.dedup();
        let range = |n: &str| sect.find(&format!(":{n}>")).map(|i| (xml_texts(&sect[i..], "Min").first().cloned().unwrap_or_default(), xml_texts(&sect[i..], "Max").first().cloned().unwrap_or_default())).unwrap_or_default();
        let (fmin, fmax) = range("FrameRateRange"); let (gmin, gmax) = range("GovLengthRange");
        let qr = opts.find(":QualityRange>").map(|i| (xml_texts(&opts[i..], "Min").first().cloned().unwrap_or_default(), xml_texts(&opts[i..], "Max").first().cloned().unwrap_or_default())).unwrap_or_default();
        out.push(Json::obj().with("token", tok.as_str()).with("name", g("Name")).with("encoding", enc).with("width", g("Width").parse::<i64>().unwrap_or(0)).with("height", g("Height").parse::<i64>().unwrap_or(0))
            .with("quality", g("Quality").parse::<f64>().unwrap_or(0.0)).with("fps", g("FrameRateLimit").parse::<i64>().unwrap_or(0)).with("bitrate", g("BitrateLimit").parse::<i64>().unwrap_or(0))
            .with("gov", g("GovLength").parse::<i64>().unwrap_or(0)).with("profile", { let a = g("H264Profile"); if a.is_empty() { g("H265Profile") } else { a } })
            .with("resolutions", res).with("fps_range", vec![fmin, fmax]).with("gov_range", vec![gmin, gmax]).with("quality_range", vec![qr.0, qr.1]));
    }
    if out.is_empty() { return Err("the camera reported no video encoder configurations".into()) }
    Ok(Json::Arr(out))
}

/// Video tab "Apply to camera": change resolution / frame rate / bitrate / key-frame interval / quality.
pub fn set_encoder(app: &App, cam: &Json, token: &str, v: &Json) -> Result<(), String> {
    let (dev, u, p) = cam_onvif(cam);
    let media = media_url(app, &dev, &u, &p);
    let x = soap_call(app, &media, &u, &p, r#"<GetVideoEncoderConfigurations xmlns="http://www.onvif.org/ver10/media/wsdl"/>"#)?;
    let (prefix, _attrs, mut inner) = enc_block(&x, token).ok_or("stream not found on camera")?;
    if let Some(res) = v.get("resolution").str() { if let Some((w, h)) = res.split_once('x') { inner = set_tag(&inner, &prefix, "Width", w); inner = set_tag(&inner, &prefix, "Height", h); } }
    for (k, tag) in [("fps", "FrameRateLimit"), ("bitrate", "BitrateLimit"), ("gov", "GovLength"), ("quality", "Quality")] {
        if let Some(n) = v.get(k).num() { inner = set_tag(&inner, &prefix, tag, &if tag == "Quality" { format!("{n}") } else { format!("{}", n as i64) }); }
    }
    let ns = format!(r#"xmlns:{prefix}="http://www.onvif.org/ver10/schema""#);
    let body = format!(r#"<SetVideoEncoderConfiguration xmlns="http://www.onvif.org/ver10/media/wsdl"><Configuration token="{token}" {ns}>{inner}</Configuration><ForcePersistence>true</ForcePersistence></SetVideoEncoderConfiguration>"#);
    soap_call(app, &media, &u, &p, &body).map(|_| ())
}

// ------------------------------------------------------------------ automatic onboarding
fn pick_res(opts: &[String], target: &str, cur: (i64, i64)) -> String {
    let px = |r: &str| r.split_once('x').map(|(w, h)| w.parse::<i64>().unwrap_or(0) * h.parse::<i64>().unwrap_or(0)).unwrap_or(0);
    let w_of = |r: &str| r.split_once('x').and_then(|(w, _)| w.parse::<i64>().ok()).unwrap_or(0);
    if opts.is_empty() { return format!("{}x{}", cur.0, cur.1) }
    match target {
        "max" | "" => opts.iter().max_by_key(|r| px(r)).cloned().unwrap(),
        "min" => opts.iter().min_by_key(|r| px(r)).cloned().unwrap(),
        t => { let tw = w_of(t); opts.iter().min_by_key(|r| (w_of(r) - tw).abs()).cloned().unwrap() }
    }
}

/// Apply the system "camera_defaults" quality profile to a camera's encoders (ONVIF).
/// `main_tok`/`sub_tok` are the encoder configuration tokens used for recording and live.
pub fn apply_quality_defaults(app: &App, cam: &Json, main_tok: &str, sub_tok: &str) -> Vec<String> {
    let d = app.cfg().get("camera_defaults").clone();
    let mut log = vec![];
    let Ok(encs) = encoder_configs(app, cam) else { log.push("camera encoder settings not available over ONVIF — left as they are".into()); return log };
    for (tok, sect, label) in [(main_tok, "recording", "recording stream"), (sub_tok, "live", "live stream")] {
        let Some(e) = encs.arr().iter().find(|e| e.get("token").s("") == tok).cloned() else { continue };
        let p = d.get(sect);
        let res: Vec<String> = e.get("resolutions").arr().iter().map(|x| x.s("")).collect();
        let r = pick_res(&res, &p.get("resolution").s(if sect == "recording" { "max" } else { "640x360" }), (e.get("width").i(0), e.get("height").i(0)));
        let (fmin, fmax) = (e.get("fps_range").arr().first().map(|x| x.f(1.0)).unwrap_or(1.0), e.get("fps_range").arr().get(1).map(|x| x.f(30.0)).unwrap_or(30.0));
        let fps = p.get("fps").f(if sect == "recording" { 15.0 } else { 7.0 }).clamp(fmin, fmax.max(fmin));
        let gov = (fps * p.get("keyframe_s").f(2.0)).round().max(1.0);
        let mut v = Json::obj().with("resolution", r.as_str()).with("fps", fps).with("gov", gov).with("bitrate", p.get("max_kbps").i(0));
        if let Some(q) = p.get("quality").num() { if q > 0.0 { v.set("quality", q); } }
        match set_encoder(app, cam, tok, &v) {
            Ok(()) => log.push(format!("{label}: {} {r} @ {fps} fps, key frame every {gov} frames{}", e.get("encoding").s(""), if p.get("max_kbps").i(0) > 0 { format!(", max {} kbps", p.get("max_kbps").i(0)) } else { String::new() })),
            Err(err) => log.push(format!("{label}: camera refused the quality change ({err}) — kept camera settings")),
        }
    }
    log
}

fn axis_info(app: &App, host: &str, user: &str, pass: &str, https: bool) -> Option<Json> {
    let url = format!("{}://{host}/axis-cgi/basicdeviceinfo.cgi", if https { "https" } else { "http" });
    let mut r = crate::http::ClientReq::new("POST", &url);
    if !user.is_empty() { r.auth = Some((user.into(), pass.into())); } r.timeout_s = 6;
    r.headers.push(("Content-Type".into(), "application/json".into()));
    if https { r.headers.push(("X-Insecure".into(), "1".into())); }
    r.body = Some(br#"{"apiVersion":"1.0","method":"getAllProperties"}"#.to_vec());
    let (code, b) = app.client.send(r).ok()?;
    if code != 200 { return None }
    let j = Json::parse(&String::from_utf8_lossy(&b)).ok()?;
    let p = j.get("data").get("propertyList").clone();
    if p.is_null() { None } else { Some(p) }
}

/// One-step onboarding: only host + login are required. Detects the camera (ONVIF → Axis VAPIX →
/// brand URL patterns), chooses streams, applies the default quality profile, reads identity,
/// configures PTZ, names it and returns a ready camera object plus a step-by-step log.
pub fn auto_configure(app: &App, b: &Json) -> Result<(Json, Vec<String>), String> {
    let host = b.get("host").s("").trim().trim_start_matches("http://").trim_start_matches("https://").trim_end_matches('/').to_string();
    if host.is_empty() { return Err("enter the camera's IP address".into()) }
    let (user, pass) = (b.get("user").s(""), b.get("pass").s(""));
    let https = b.get("https").b(false);
    let port = b.get("http_port").i(if https { 443 } else { 80 });
    let hostport = if (port == 80 && !https) || (port == 443 && https) { host.clone() } else { format!("{host}:{port}") };
    let defaults = app.cfg().get("camera_defaults").clone();
    let mut steps = vec![];
    let mut cam = Json::obj().with("host", host.as_str()).with("http_port", port).with("https", https).with("user", user.as_str()).with("pass", pass.as_str());
    let ip_tail = host.rsplit('.').next().unwrap_or("").to_string();
    // 1) ONVIF
    let dev = format!("{}://{hostport}/onvif/device_service", if https { "https" } else { "http" });
    match onvif_streams(app, &dev, &user, &pass) {
        Ok(o) => {
            steps.push(format!("found {} {} (ONVIF), firmware {}", o.get("manufacturer").s(""), o.get("model").s(""), o.get("firmware").s("")));
            let streams = o.get("streams").arr().to_vec();
            let main = streams.first().cloned().unwrap_or_default();
            // live stream: the profile closest to the configured live width (default 640)
            let lw = defaults.get("live").get("resolution").s("640x360").split('x').next().and_then(|w| w.parse::<i64>().ok()).unwrap_or(640);
            let sub = if streams.len() > 1 { streams.iter().skip(1).min_by_key(|s| (s.get("width").i(0) - lw).abs()).cloned().unwrap_or_default() } else { Json::Null };
            cam.set("url", main.get("url").s("")); cam.set("sub_url", sub.get("url").s(""));
            cam.set("streams", Json::Arr(streams.iter().map(|s| Json::obj().with("name", s.get("name").s(&s.get("token").s(""))).with("url", s.get("url").s("")).with("width", s.get("width").i(0)).with("height", s.get("height").i(0)).with("encoding", s.get("encoding").s("")).with("token", s.get("token").s("")).with("enc_token", s.get("enc_token").s(""))).collect()));
            cam.set("onvif_url", o.get("device_service").s(&dev));
            let brand = o.get("brand_guess").s("onvif"); cam.set("brand", brand.as_str());
            if o.get("ptz").b(false) { cam.set("ptz", Json::obj().with("type", if brand == "axis" { "axis" } else { "onvif" }).with("url", format!("{}://{hostport}", if https { "https" } else { "http" })).with("user", user.as_str()).with("pass", pass.as_str()).with("profile_token", o.get("profile_token").s("")).with("speed", 50).with("pulse_ms", 400)); steps.push("PTZ detected and configured".into()); }
            let model = { let m = o.get("model").s(""); if m.is_empty() { "Camera".into() } else { m } };
            let mfr = o.get("manufacturer").s("");
            let label = if model.to_lowercase().starts_with(&mfr.to_lowercase()) || mfr.is_empty() { model.clone() } else { format!("{mfr} {model}") };
            cam.set("name", format!("{label} ({host})"));
            cam.set("short", sanitize_short(&format!("{}_{}", model.replace("AXIS ", ""), ip_tail)));
            if defaults.get("apply_quality").b(true) {
                let c2 = cam.clone();
                steps.extend(apply_quality_defaults(app, &c2, &main.get("enc_token").s(""), &sub.get("enc_token").s("")));
                // stream URIs may embed resolution: refresh them after changing encoders
                if let Ok(o2) = onvif_streams(app, &dev, &user, &pass) {
                    let tok_url = |t: &str| o2.get("streams").arr().iter().find(|s| s.get("token").s("") == t).map(|s| s.get("url").s(""));
                    if let Some(u) = tok_url(&main.get("token").s("")) { cam.set("url", u); }
                    if let Some(u) = tok_url(&sub.get("token").s("")) { cam.set("sub_url", u); }
                }
            } else { steps.push("kept the camera's own stream quality (apply-defaults is off)".into()); }
            if let Ok(id) = device_identity(app, &cam) { if !id.get("mac").s("").is_empty() { steps.push(format!("MAC {}", id.get("mac").s(""))); } cam.set("identity", id); }
        }
        Err(onvif_err) => {
            // 2) Axis VAPIX
            if let Some(p) = axis_info(app, &hostport, &user, &pass, https) {
                let model = p.get("ProdNbr").s(&p.get("ProdShortName").s("AXIS"));
                steps.push(format!("found {} {} (Axis VAPIX), firmware {}", p.get("Brand").s("AXIS"), model, p.get("Version").s("")));
                let r = defaults.get("recording"); let l = defaults.get("live");
                let codec = if r.get("codec").s("h264") == "h265" { "h265" } else { "h264" };
                let rf = r.get("fps").i(15); let lf = l.get("fps").i(7);
                let mut main_params = format!("videocodec={codec}&fps={rf}&videokeyframeinterval={}", (rf as f64 * r.get("keyframe_s").f(2.0)).round() as i64);
                if r.get("resolution").s("max") != "max" { main_params += &format!("&resolution={}", r.get("resolution").s("")); }
                if r.get("max_kbps").i(0) > 0 { main_params += &format!("&videomaxbitrate={}", r.get("max_kbps").i(0)); }
                let sub_params = format!("videocodec=h264&resolution={}&fps={lf}&videokeyframeinterval={}", l.get("resolution").s("640x360"), (lf as f64 * l.get("keyframe_s").f(2.0)).round() as i64);
                cam.set("type", "axis"); cam.set("url", ""); cam.set("brand", "axis"); cam.set("main_params", main_params.as_str()); cam.set("sub_params", sub_params.as_str());
                steps.push(format!("recording stream: {main_params}")); steps.push(format!("live stream: {sub_params}"));
                cam.set("name", format!("{model} ({host})")); cam.set("short", sanitize_short(&format!("{}_{}", model.replace("AXIS ", ""), ip_tail)));
                cam.set("identity", Json::obj().with("manufacturer", "Axis").with("model", model.as_str()).with("firmware", p.get("Version").s("")).with("serial", p.get("SerialNumber").s("")).with("mac", { let s = p.get("SerialNumber").s(""); if s.len() == 12 { s.as_bytes().chunks(2).map(|c| String::from_utf8_lossy(c).to_string()).collect::<Vec<_>>().join("-") } else { String::new() } }).with("refreshed", util::now()));
                steps.push("tip: enable ONVIF on the camera to read and change encoder settings from the Video tab".into());
            } else {
                // 3) brand URL patterns, tried in parallel
                steps.push(format!("ONVIF not available ({onvif_err}); trying known stream addresses…"));
                let rtsp = b.get("rtsp_port").i(554);
                let cands: Vec<(String, String, String)> = presets().arr().iter().filter(|p| !p.get("main").s("").is_empty() && p.get("main").s("").starts_with("rtsp://{user}"))
                    .map(|p| (p.get("id").s(""), fill_preset(&p.get("main").s(""), &user, &pass, &host, rtsp, 1), fill_preset(&p.get("sub").s(""), &user, &pass, &host, rtsp, 1))).filter(|c| c.0 != "generic" && c.0 != "wyze").collect();
                let results = std::sync::Arc::new(std::sync::Mutex::new(vec![]));
                std::thread::scope(|sc| { for (i, c) in cands.iter().enumerate() { let res = results.clone(); sc.spawn(move || { let t = test_stream_t(app, &c.1, 8); if t.get("ok").b(false) { res.lock().unwrap().push((i, t)); } }); } });
                let mut ok = results.lock().unwrap().clone(); ok.sort_by_key(|x| x.0);
                let Some((i, t)) = ok.into_iter().next() else { return Err(format!("could not find a video stream on {host}. Check the IP and login, enable ONVIF or RTSP on the camera, or use Advanced (manual URL).")) };
                let (brand, main, sub) = cands[i].clone();
                steps.push(format!("stream found using the {brand} pattern ({} {})", t.get("codec").s(""), t.get("resolution").s("")));
                cam.set("url", main); cam.set("sub_url", sub); cam.set("brand", brand.as_str());
                cam.set("name", format!("Camera {host}")); cam.set("short", sanitize_short(&format!("cam_{ip_tail}")));
                steps.push("camera-side quality settings need ONVIF; using the camera's current stream settings".into());
            }
        }
    }
    // 4) verify
    let test_url = crate::camera::stream_urls(&cam).0;
    let t = test_stream_t(app, &test_url, 12);
    if t.get("ok").b(false) { steps.push(format!("connection test OK: {} {}", t.get("codec").s(""), t.get("resolution").s(""))); }
    else { steps.push(format!("warning: connection test failed ({}); the camera was added and will keep retrying", t.get("error").s(""))); }
    // 5) system defaults for new cameras
    let rec_mode = defaults.get("record_mode").s("inherit");
    cam.set("record", if rec_mode == "inherit" { Json::obj().with("inherit", true) } else { Json::obj().with("inherit", false).with("mode", rec_mode.as_str()) });
    cam.set("motion", Json::obj().with("enabled", defaults.get("motion").b(true)));
    cam.set("ai", Json::obj().with("enabled", defaults.get("ai").b(false) || defaults.get("lpr").b(false)).with("objects", defaults.get("ai").b(false)).with("lpr", defaults.get("lpr").b(false)));
    if !b.get("name").s("").trim().is_empty() { cam.set("name", b.get("name").s("").trim()); cam.set("short", sanitize_short(&b.get("name").s(""))); }
    Ok((cam.with("_snapshot", t.get("image").clone()), steps))
}

// ------------------------------------------------------------------ connection test
/// Open a stream with ffmpeg, grab one frame and report codec/resolution. Times out after ~15 s.
pub fn test_stream(app: &App, url: &str) -> Json { test_stream_t(app, url, 15) }
pub fn test_stream_t(app: &App, url: &str, secs: u64) -> Json {
    let tmp = std::env::temp_dir().join(format!("irisrs_test_{}.jpg", util::rand_hex(8)));
    let mut args: Vec<String> = vec!["-hide_banner".into(), "-y".into()];
    args.extend(crate::camera::input_args(url).into_iter().filter(|a| a != "-re"));
    args.extend(["-frames:v", "1", "-q:v", "4", "-f", "image2"].map(String::from)); args.push(tmp.to_string_lossy().into());
    let t0 = Instant::now();
    let child = std::process::Command::new(app.ffmpeg()).args(&args).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::piped()).spawn();
    let mut child = match child { Ok(c) => c, Err(e) => return Json::obj().with("ok", false).with("error", format!("cannot run ffmpeg: {e}")) };
    let mut err = child.stderr.take().unwrap();
    let h = std::thread::spawn(move || { let mut s = String::new(); use std::io::Read; let _ = err.read_to_string(&mut s); s });
    let mut timed_out = false;
    loop { if let Ok(Some(_)) = child.try_wait() { break } if t0.elapsed() > Duration::from_secs(secs) { let _ = child.kill(); timed_out = true; break } std::thread::sleep(Duration::from_millis(100)); }
    let _ = child.wait();
    let log = h.join().unwrap_or_default();
    let jpeg = std::fs::read(&tmp).ok(); let _ = std::fs::remove_file(&tmp);
    let video = log.lines().find(|l| l.contains("Video:")).unwrap_or("").trim().to_string();
    let codec = video.split("Video:").nth(1).and_then(|v| v.split_whitespace().next()).unwrap_or("").trim_end_matches(',').to_string();
    let res = video.split(|c: char| c == ',' || c == ' ').find(|t| { let p: Vec<&str> = t.split('x').collect(); p.len() == 2 && p.iter().all(|n| n.parse::<u32>().is_ok()) }).unwrap_or("").to_string();
    match jpeg {
        Some(j) if j.len() > 100 => Json::obj().with("ok", true).with("codec", codec).with("resolution", res).with("ms", t0.elapsed().as_millis() as i64).with("image", format!("data:image/jpeg;base64,{}", util::b64(&j))),
        _ => {
            let last = log.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("").to_string();
            let hint = if timed_out { "no answer within 15 s (wrong address/port, or camera unreachable)" } else if log.contains("401") || log.contains("Unauthorized") { "login rejected: check user name and password" }
                else if log.contains("404") || log.contains("Not Found") { "the camera doesn't know this stream path: check the URL / channel" } else if log.contains("Connection refused") { "connection refused: RTSP may be disabled or on another port" }
                else if log.contains("No route") || log.contains("timed out") { "camera not reachable from this PC" } else { "could not open the stream" };
            Json::obj().with("ok", false).with("error", hint).with("detail", util::mask_creds(&last))
        }
    }
}

// ------------------------------------------------------------------ camera CRUD helpers
pub fn sanitize_short(s: &str) -> String {
    let t: String = s.trim().chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c.to_ascii_lowercase() } else { '_' }).collect();
    t.trim_matches('_').chars().take(32).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn devices_only_give_network_streams() {
        for u in ["rtsp://10.0.0.5/s1", "RTSPS://cam/x", "http://cam/video.mjpg", "https://cam/v"] { assert!(is_stream_address(u), "{u}"); }
        for u in ["lavfi:testsrc", "lavfi:movie=a://b", "C:\\x.mp4", "/etc/passwd", "file:///c:/x", "concat:http://a", "rtsp:x", ""] { assert!(!is_stream_address(u), "{u}"); }
    }
    #[test] fn xml_and_presets() {
        let x = r#"<s:Body><trt:GetProfilesResponse><trt:Profiles token="P1" fixed="true"><tt:Name>main</tt:Name><tt:Resolution><tt:Width>1920</tt:Width><tt:Height>1080</tt:Height></tt:Resolution></trt:Profiles><trt:Profiles token="P2"><tt:Name>sub</tt:Name></trt:Profiles></trt:GetProfilesResponse>"#;
        assert_eq!(xml_attrs(x, "Profiles", "token"), vec!["P1", "P2"]);
        assert_eq!(xml_texts(x, "Name"), vec!["main", "sub"]);
        assert_eq!(xml_texts(x, "Width"), vec!["1920"]);
        assert_eq!(fill_preset("rtsp://{user}:{pass}@{host}:{port}/Streaming/Channels/{ch}01", "admin", "p@ss", "10.0.0.5", 554, 1), "rtsp://admin:p%40ss@10.0.0.5:554/Streaming/Channels/101");
        assert_eq!(fill_preset("rtsp://{user}:{pass}@{host}:{port}/stream1", "", "", "h", 554, 1), "rtsp://h:554/stream1");
        assert_eq!(parse_range("192.168.1.10-12").len(), 3);
        assert_eq!(parse_range("10.0.0.0/24").len(), 254);
        assert_eq!(sanitize_short(" Front Door! "), "front_door");
    }
}
