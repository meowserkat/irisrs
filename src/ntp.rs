//! Time: where IrisRS gets its clock from, and an NTP server for the cameras.
//!
//! * Time source (`time.source`): "system" = this computer's clock (default), or "ntp" = ask the
//!   listed NTP servers every `sync_minutes` and correct IrisRS's own clock by the measured offset
//!   (the Windows clock is not changed — that would need administrator rights).
//! * Time server (`time.server_enabled`): answers SNTP requests on UDP port 123 (configurable) with
//!   IrisRS's time, so cameras without internet access can stay in sync with the recordings.
use crate::json::Json;
use crate::state::App;
use crate::util;
use std::net::UdpSocket;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const NTP_EPOCH: i64 = 2_208_988_800; // seconds between 1900-01-01 and 1970-01-01

#[derive(Clone, Default)]
struct St { last_sync: i64, server_used: String, offset_ms: i64, delay_ms: i64, stratum: u8, error: String,
            srv_state: String, srv_error: String, srv_requests: u64, srv_last_client: String, srv_key: String }
static ST: Mutex<Option<St>> = Mutex::new(None);
fn st<R>(f: impl FnOnce(&mut St) -> R) -> R { let mut g = ST.lock().unwrap(); f(g.get_or_insert_with(St::default)) }

fn to_ntp(ms: i64) -> [u8; 8] {
    let s = (ms.div_euclid(1000) + NTP_EPOCH) as u32;
    let f = ((ms.rem_euclid(1000) as u64) << 32) / 1000;
    let mut b = [0u8; 8]; b[..4].copy_from_slice(&s.to_be_bytes()); b[4..].copy_from_slice(&(f as u32).to_be_bytes()); b
}
fn from_ntp(b: &[u8]) -> i64 {
    let s = u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as i64; let f = u32::from_be_bytes([b[4], b[5], b[6], b[7]]) as i64;
    (s - NTP_EPOCH) * 1000 + ((f * 1000) >> 32)
}

/// Ask one NTP server: (offset ms, round-trip ms, stratum). Uses the raw system clock.
pub fn query(server: &str) -> Result<(i64, i64, u8), String> {
    let addr = if server.contains(':') { server.to_string() } else { format!("{server}:123") };
    let sock = UdpSocket::bind("0.0.0.0:0").map_err(|e| e.to_string())?;
    sock.set_read_timeout(Some(Duration::from_secs(3))).ok();
    sock.connect(&addr).map_err(|e| format!("{server}: {e}"))?;
    let mut req = [0u8; 48]; req[0] = 0x23; // LI 0, version 4, client
    let t1 = util::sys_ms(); req[40..48].copy_from_slice(&to_ntp(t1));
    sock.send(&req).map_err(|e| format!("{server}: {e}"))?;
    let mut r = [0u8; 48];
    let n = sock.recv(&mut r).map_err(|_| format!("{server}: no answer (UDP port 123 blocked?)"))?;
    let t4 = util::sys_ms();
    if n < 48 || r[0] & 7 != 4 { return Err(format!("{server}: not an NTP answer")) }
    if r[1] == 0 { return Err(format!("{server}: refused (kiss-of-death)")) }
    if r[24..32] != req[40..48] { return Err(format!("{server}: answer does not match the request")) }
    let (t2, t3) = (from_ntp(&r[32..40]), from_ntp(&r[40..48]));
    Ok((((t2 - t1) + (t3 - t4)) / 2, (t4 - t1) - (t3 - t2), r[1]))
}

/// Sync now from the configured servers (first that answers). Applies the offset when source = ntp.
pub fn sync(app: &App) -> Result<Json, String> {
    let t = app.cfg().get("time").clone();
    let list = t.get("servers").s("pool.ntp.org, time.windows.com");
    let mut errs = vec![];
    for s in list.split([',', ' ', ';']).map(str::trim).filter(|s| !s.is_empty()) {
        match query(s) {
            Ok((off, delay, strat)) => {
                let apply = t.get("source").s("system") == "ntp";
                util::set_clock_offset(if apply { off } else { 0 });
                st(|x| { x.last_sync = util::now(); x.server_used = s.into(); x.offset_ms = off; x.delay_ms = delay; x.stratum = strat; x.error.clear(); });
                if off.abs() > 2000 { app.log(1, "time", &format!("this computer's clock is {:.1} s {} than {s}{}", off.abs() as f64 / 1000.0, if off > 0 { "behind" } else { "ahead" }, if apply { " — IrisRS corrected its time" } else { "" })); }
                return Ok(status(app))
            }
            Err(e) => errs.push(e),
        }
    }
    let e = if errs.is_empty() { "no NTP servers configured".to_string() } else { errs.join("; ") };
    st(|x| x.error = e.clone());
    Err(e)
}

pub fn status(app: &App) -> Json {
    let t = app.cfg().get("time").clone();
    let s = st(|x| x.clone());
    Json::obj().with("source", t.get("source").s("system")).with("now_ms", util::now_ms()).with("system_ms", util::sys_ms()).with("applied_offset_ms", util::clock_offset())
        .with("last_sync", s.last_sync).with("server_used", s.server_used).with("offset_ms", s.offset_ms).with("delay_ms", s.delay_ms).with("stratum", s.stratum as i64).with("error", s.error)
        .with("server", Json::obj().with("enabled", t.get("server_enabled").b(false)).with("state", s.srv_state).with("error", s.srv_error).with("requests", s.srv_requests as i64).with("last_client", s.srv_last_client)
            .with("port", t.get("server_port").i(123)).with("ip", crate::discovery::local_ipv4().map(|i| i.to_string()).unwrap_or_default()))
}

pub fn start(app: Arc<App>) {
    let a = app.clone();
    std::thread::spawn(move || { let mut next = 0i64; loop {
        let t = a.cfg().get("time").clone();
        if t.get("source").s("system") == "ntp" {
            if util::sys_ms() / 1000 >= next {
                let ok = sync(&a).is_ok();
                next = util::sys_ms() / 1000 + if ok { t.get("sync_minutes").i(15).clamp(1, 1440) * 60 } else { 120 };
                if !ok { a.log(2, "time", &format!("time sync failed: {}", st(|x| x.error.clone()))); }
            }
        } else { if util::clock_offset() != 0 { util::set_clock_offset(0) } next = 0; }
        std::thread::sleep(Duration::from_secs(5));
    } });
    std::thread::spawn(move || server_loop(&app));
}

/// SNTP server: rebinds when the settings change.
fn server_loop(app: &App) {
    let mut sock: Option<UdpSocket> = None;
    loop {
        let t = app.cfg().get("time").clone();
        let key = if t.get("server_enabled").b(false) { format!("{}:{}", t.get("server_bind").s("0.0.0.0"), t.get("server_port").i(123)) } else { String::new() };
        if key != st(|x| x.srv_key.clone()) {
            sock = None;
            st(|x| { x.srv_key = key.clone(); x.srv_error.clear(); x.srv_state = if key.is_empty() { "off".into() } else { String::new() }; });
            if !key.is_empty() { match UdpSocket::bind(&key) {
                Ok(s) => { s.set_read_timeout(Some(Duration::from_secs(1))).ok(); sock = Some(s); st(|x| x.srv_state = "running".into()); app.log(0, "time", &format!("time server listening on UDP {key}")); }
                Err(e) => {
                    let hint = if e.kind() == std::io::ErrorKind::AddrInUse || e.raw_os_error() == Some(10048) || e.raw_os_error() == Some(10013) { " — another program is using this port; on Windows this is usually the Windows Time service (run as administrator: sc stop w32time & sc config w32time start= disabled), or choose another port" } else { "" };
                    let m = format!("cannot open UDP {key}: {e}{hint}"); app.log(2, "time", &m); st(|x| { x.srv_state = "error".into(); x.srv_error = m; });
                }
            } }
        }
        let Some(s) = sock.as_ref() else { std::thread::sleep(Duration::from_secs(2)); if st(|x| x.srv_state == "error") { st(|x| x.srv_key.clear()); std::thread::sleep(Duration::from_secs(28)); } continue };
        let mut b = [0u8; 512];
        let Ok((n, from)) = s.recv_from(&mut b) else { continue };
        let rx = util::now_ms();
        if n < 48 || !matches!(b[0] & 7, 3 | 1) { continue } // client or symmetric-active requests only
        let synced = st(|x| x.last_sync) > 0 && util::now() - st(|x| x.last_sync) < 3 * 3600;
        let up = st(|x| x.stratum);
        let mut r = [0u8; 48];
        r[0] = (b[0] & 0x38) | 4; // keep the client's version, mode = server
        r[1] = if synced && up > 0 && up < 15 { up + 1 } else { 3 };
        r[2] = b[2]; // poll copied; precision 2^-20 s
        r[3] = (-20i8) as u8;
        r[8..12].copy_from_slice(&[0, 0, 0x10, 0]); // root dispersion ~ 0.0625 s
        r[12..16].copy_from_slice(b"LOCL");
        if synced { if let Ok(ip) = st(|x| x.server_used.clone()).parse::<std::net::Ipv4Addr>() { r[12..16].copy_from_slice(&ip.octets()) } else { r[12..16].copy_from_slice(b"NTP\0") } }
        let refts = if synced { st(|x| x.last_sync) * 1000 } else { rx - 60_000 };
        r[16..24].copy_from_slice(&to_ntp(refts));
        r[24..32].copy_from_slice(&b[40..48]); // originate = client's transmit
        r[32..40].copy_from_slice(&to_ntp(rx));
        r[40..48].copy_from_slice(&to_ntp(util::now_ms()));
        let _ = s.send_to(&r, from);
        st(|x| { x.srv_requests += 1; x.srv_last_client = from.ip().to_string(); });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn ntp_ts() { for ms in [0i64, 1_790_000_000_123, 1_234_567_890_999] { assert!((from_ntp(&to_ntp(ms)) - ms).abs() <= 1); } }
}
