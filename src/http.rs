//! Minimal threaded HTTP/1.1 server and a curl-backed HTTP client (HTTPS, multipart, SMTP).
use crate::util;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

pub struct Request {
    pub method: String,
    pub path: String,
    pub query: HashMap<String, String>,
    pub headers: HashMap<String, String>,
    pub body: Vec<u8>,
    pub peer: String,
    /// arrived over HTTPS
    pub tls: bool,
}
impl Request {
    pub fn q(&self, k: &str) -> Option<&str> { self.query.get(k).map(|s| s.as_str()) }
    pub fn header(&self, k: &str) -> Option<&str> { self.headers.get(&k.to_ascii_lowercase()).map(|s| s.as_str()) }
    pub fn cookie(&self, k: &str) -> Option<String> {
        self.header("cookie")?.split(';').filter_map(|c| c.trim().split_once('=')).find(|(n, _)| *n == k).map(|(_, v)| v.to_string())
    }
    /// Passed on by a reverse proxy or tunnel: the peer address is then the proxy's, not the client's.
    fn proxied(&self) -> bool { ["forwarded", "via", "x-forwarded-for", "x-forwarded-host", "x-forwarded-proto", "x-real-ip", "cf-connecting-ip"].iter().any(|h| self.headers.contains_key(*h)) }
    /// From a browser or program on this computer, opened by a local name (another name may be a web site pointing at 127.0.0.1).
    pub fn is_local(&self) -> bool {
        (self.peer.starts_with("127.") || self.peer.starts_with("[::1]")) && !self.proxied()
            && self.header("host").map(|h| { let h = h.to_ascii_lowercase(); ["localhost", "127.0.0.1", "[::1]"].iter().any(|n| h.strip_prefix(n).is_some_and(|r| r.is_empty() || r.starts_with(':'))) }).unwrap_or(true)
    }
    pub fn is_lan(&self) -> bool {
        if self.proxied() { return false }
        let ip = self.peer.rsplit_once(':').map(|x| x.0).unwrap_or(&self.peer).trim_matches(|c| c == '[' || c == ']');
        ip.starts_with("127.") || ip.starts_with("10.") || ip.starts_with("192.168.") || ip == "::1"
            || (ip.starts_with("172.") && ip.split('.').nth(1).and_then(|x| x.parse::<u8>().ok()).map(|x| (16..32).contains(&x)).unwrap_or(false))
    }
}

pub type Streamer = Box<dyn FnOnce(&mut dyn Write) + Send>;
pub enum Body { Bytes(Vec<u8>), Stream(Streamer) }
pub struct Response { pub status: u16, pub ctype: String, pub headers: Vec<(String, String)>, pub body: Body }
impl Response {
    pub fn new(status: u16, ctype: &str, body: impl Into<Vec<u8>>) -> Self { Response { status, ctype: ctype.into(), headers: vec![], body: Body::Bytes(body.into()) } }
    pub fn json(j: &crate::json::Json) -> Self { Self::new(200, "application/json", j.dump()) }
    pub fn text(s: &str) -> Self { Self::new(200, "text/plain; charset=utf-8", s) }
    pub fn not_found() -> Self { Self::new(404, "text/plain", "not found") }
    pub fn header(mut self, k: &str, v: &str) -> Self { self.headers.push((k.into(), v.into())); self }
}

fn reason(c: u16) -> &'static str { match c { 200 => "OK", 206 => "Partial Content", 302 => "Found", 304 => "Not Modified", 400 => "Bad Request", 401 => "Unauthorized", 403 => "Forbidden", 404 => "Not Found", 413 => "Payload Too Large", 416 => "Range Not Satisfiable", 429 => "Too Many Requests", _ => "Error" } }

/// A browser connection: plain TCP or TLS (HTTPS).
enum Conn { Plain(TcpStream), Tls(Box<rustls::StreamOwned<rustls::ServerConnection, TcpStream>>) }
impl Read for Conn { fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> { match self { Conn::Plain(s) => s.read(b), Conn::Tls(s) => s.read(b) } } }
impl Write for Conn {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> { match self { Conn::Plain(s) => s.write(b), Conn::Tls(s) => s.write(b) } }
    fn flush(&mut self) -> std::io::Result<()> { match self { Conn::Plain(s) => s.flush(), Conn::Tls(s) => s.flush() } }
}
impl Conn {
    fn tcp(&self) -> &TcpStream { match self { Conn::Plain(s) => s, Conn::Tls(s) => &s.sock } }
    fn is_tls(&self) -> bool { matches!(self, Conn::Tls(_)) }
}

/// HTTPS settings for `serve`: when `https()` returns Some, the port speaks TLS; plain-HTTP
/// browser requests on the same port are redirected to https://, other plain requests (cameras
/// posting events, scripts) are still answered.
pub static HTTPS: std::sync::OnceLock<Box<dyn Fn() -> Option<Arc<rustls::ServerConfig>> + Send + Sync>> = std::sync::OnceLock::new();
/// Redirect plain-HTTP browser requests to HTTPS (when HTTPS is on).
pub static HTTP_REDIRECT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// Most browser/camera connections served at once (each one is a thread; live MJPEG views and
/// playback streams hold theirs open). Further connections are closed straight away instead of
/// letting a flood of connections exhaust memory.
const MAX_CONNECTIONS: usize = 512;
static OPEN_CONNECTIONS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
struct ConnSlot;
impl Drop for ConnSlot { fn drop(&mut self) { OPEN_CONNECTIONS.fetch_sub(1, std::sync::atomic::Ordering::Relaxed); } }
/// Longest request line / header line accepted, and most header lines per request.
const MAX_LINE: usize = 16 * 1024;
const MAX_HEADERS: usize = 100;
/// Largest request body (configuration imports, certificate and sound uploads, floor plans).
const MAX_BODY: usize = 64 << 20;
/// A client that takes no data for this long is disconnected (pages only: a paused video may wait).
const WRITE_TIMEOUT: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 30 });

/// read_line with a length limit: a client sending an endless line can't use up memory.
fn read_line_limited<R: BufRead>(r: &mut R, out: &mut String) -> std::io::Result<usize> {
    let n = r.take(MAX_LINE as u64 + 1).read_line(out)?;
    if n > MAX_LINE { return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "line too long")) }
    Ok(n)
}

pub fn serve(addr: &str, handler: Arc<dyn Fn(Request) -> Response + Send + Sync>) -> std::io::Result<()> {
    let l = TcpListener::bind(addr)?;
    for s in l.incoming().flatten() {
        if OPEN_CONNECTIONS.fetch_add(1, std::sync::atomic::Ordering::Relaxed) >= MAX_CONNECTIONS {
            OPEN_CONNECTIONS.fetch_sub(1, std::sync::atomic::Ordering::Relaxed);
            drop(s); continue
        }
        let slot = ConnSlot;
        let h = handler.clone();
        std::thread::spawn(move || {
            let _slot = slot;
            let _ = s.set_read_timeout(Some(Duration::from_secs(30)));
            let _ = s.set_write_timeout(Some(WRITE_TIMEOUT));
            let tls = HTTPS.get().and_then(|f| f());
            // a TLS connection starts with a handshake record (0x16); anything else is plain HTTP
            let mut first = [0u8; 1];
            let is_tls = matches!(s.peek(&mut first), Ok(1) if first[0] == 0x16);
            let conn = match (tls, is_tls) {
                (Some(cfg), true) => match rustls::ServerConnection::new(cfg) { Ok(c) => Conn::Tls(Box::new(rustls::StreamOwned::new(c, s))), Err(_) => return },
                (None, true) => return, // HTTPS turned off: nothing to talk TLS with
                (tls, false) => { let _ = tls; Conn::Plain(s) }
            };
            let _ = handle(conn, h);
        });
    }
    Ok(())
}

fn parse_query(q: &str, m: &mut HashMap<String, String>) {
    for kv in q.split('&').filter(|s| !s.is_empty()) {
        let (k, v) = kv.split_once('=').unwrap_or((kv, ""));
        m.insert(util::url_decode(k), util::url_decode(v));
    }
}

fn handle(s: Conn, h: Arc<dyn Fn(Request) -> Response + Send + Sync>) -> std::io::Result<()> {
    let peer = s.tcp().peer_addr().map(|a| a.to_string()).unwrap_or_default();
    let https_on = HTTPS.get().and_then(|f| f()).is_some() && HTTP_REDIRECT.load(std::sync::atomic::Ordering::Relaxed);
    let tls = s.is_tls();
    let mut r = BufReader::new(s);
    loop {
        let mut line = String::new();
        if read_line_limited(&mut r, &mut line)? == 0 { return Ok(()) }
        let mut parts = line.split_whitespace();
        let (method, target) = (parts.next().unwrap_or("").to_string(), parts.next().unwrap_or("/").to_string());
        let mut headers = HashMap::new();
        let mut n_headers = 0;
        loop {
            let mut hl = String::new();
            if read_line_limited(&mut r, &mut hl)? == 0 { return Ok(()) }
            let hl = hl.trim_end(); if hl.is_empty() { break }
            n_headers += 1; if n_headers > MAX_HEADERS { return Ok(()) }
            if let Some((k, v)) = hl.split_once(':') { headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string()); }
        }
        let len: usize = headers.get("content-length").and_then(|v| v.parse().ok()).unwrap_or(0);
        if len > MAX_BODY {
            let s = r.get_mut(); let _ = s.write_all(b"HTTP/1.1 413 Payload Too Large\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"); return Ok(())
        }
        // read the body as it arrives instead of reserving the announced size up front
        let mut body = Vec::with_capacity(len.min(1 << 20));
        if (&mut r).take(len as u64).read_to_end(&mut body)? < len { return Ok(()) }
        if headers.get("transfer-encoding").map(|t| t.to_ascii_lowercase().contains("chunked")).unwrap_or(false) {
            // e.g. cameras pushing events: <hex size>\r\n<data>\r\n … 0\r\n\r\n
            loop {
                let mut sz = String::new(); read_line_limited(&mut r, &mut sz)?;
                let n = usize::from_str_radix(sz.trim().split(';').next().unwrap_or("0"), 16).unwrap_or(0);
                if n == 0 { let mut end = String::new(); let _ = read_line_limited(&mut r, &mut end); break }
                if body.len() + n > MAX_BODY { return Ok(()) }
                let mut chunk = vec![0; n]; r.read_exact(&mut chunk)?; body.extend_from_slice(&chunk);
                let mut crlf = [0u8; 2]; r.read_exact(&mut crlf)?;
            }
        }
        let (path, qs) = target.split_once('?').unwrap_or((&target, ""));
        let mut query = HashMap::new(); parse_query(qs, &mut query);
        if headers.get("content-type").map(|c| c.starts_with("application/x-www-form-urlencoded")).unwrap_or(false) { parse_query(&String::from_utf8_lossy(&body), &mut query); }
        let keep = headers.get("connection").map(|c| !c.eq_ignore_ascii_case("close")).unwrap_or(true);
        // plain HTTP while HTTPS is on: send browsers (pages) to https://, answer everything else
        let browser = headers.get("accept").map(|a| a.contains("text/html")).unwrap_or(false) && (method == "GET" || method == "HEAD");
        if https_on && !tls && browser {
            let host = headers.get("host").cloned().unwrap_or_default();
            let loc = format!("https://{host}{target}");
            let msg = format!("HTTP/1.1 301 Moved Permanently\r\nLocation: {loc}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            let s = r.get_mut(); s.write_all(msg.as_bytes())?; s.flush()?; return Ok(())
        }
        let req = Request { method, path: util::url_decode(path), query, headers, body, peer: peer.clone(), tls };
        let resp = h(req);
        let mut head = format!("HTTP/1.1 {} {}\r\nContent-Type: {}\r\nX-Content-Type-Options: nosniff\r\nX-Frame-Options: SAMEORIGIN\r\nReferrer-Policy: no-referrer\r\n", resp.status, reason(resp.status), resp.ctype);
        if !resp.headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("cache-control")) { head += "Cache-Control: no-cache\r\n"; }
        // header values never contain line breaks (no response splitting through file names etc.)
        for (k, v) in &resp.headers { head += &format!("{k}: {}\r\n", v.replace(['\r', '\n'], " ")); }
        match resp.body {
            Body::Bytes(b) => {
                head += &format!("Content-Length: {}\r\n{}\r\n", b.len(), if keep { "" } else { "Connection: close\r\n" });
                let s = r.get_mut();
                s.write_all(head.as_bytes())?; s.write_all(&b)?; s.flush()?;
                if !keep { if let Conn::Tls(t) = s { t.conn.send_close_notify(); let _ = t.flush(); } return Ok(()) }
            }
            Body::Stream(f) => { head += "Connection: close\r\n\r\n"; let s = r.get_mut(); s.write_all(head.as_bytes())?; s.tcp().set_read_timeout(None)?; s.tcp().set_write_timeout(None)?; f(s); let _ = s.flush(); return Ok(()) }
        }
    }
}

/// Outgoing request via the system `curl` (bundled with Windows 10+, macOS, most Linux).
pub struct Client { pub curl: String }
/// Where the SMTP conversation of every email is written (data/email.log, newest at the end, kept short).
pub static MAIL_LOG: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
pub struct ClientReq<'a> {
    pub method: &'a str, pub url: &'a str,
    pub headers: Vec<(String, String)>,
    pub body: Option<Vec<u8>>,
    pub form: Vec<(String, String)>,       // -F name=value
    pub files: Vec<(String, std::path::PathBuf)>, // -F name=@path
    pub timeout_s: u32,
    pub auth: Option<(String, String)>, // HTTP Basic/Digest (curl --anyauth), needed for Axis VAPIX
}
impl<'a> ClientReq<'a> {
    pub fn new(method: &'a str, url: &'a str) -> Self { ClientReq { method, url, headers: vec![], body: None, form: vec![], files: vec![], timeout_s: 20, auth: None } }
}
impl Client {
    pub fn send(&self, r: ClientReq) -> Result<(u16, Vec<u8>), String> {
        let mut c = Command::new(&self.curl);
        // only web addresses: a typed or configured "file://" or "dict://" address must not make curl
        // read local files or talk other protocols (also for redirects)
        c.args(["-sS", "--proto", "=http,https", "--proto-redir", "=http,https", "-X", r.method, "--max-time", &r.timeout_s.to_string(), "-w", "\n%{http_code}"]);
        // logins and headers (which carry passwords and API keys) go to curl on its standard input,
        // never on the command line, where any program on the computer could read them
        let mut conf = String::new();
        if let Some((u, p)) = &r.auth { c.arg("--anyauth"); conf += &format!("user = {}\n", curl_quote(&format!("{u}:{p}"))); }
        if r.url.starts_with("https") && r.headers.iter().any(|(k, v)| k == "X-Insecure" && v == "1") { c.arg("-k"); }
        if let Ok(ca) = std::env::var("CURL_CA_BUNDLE") { c.args(["--cacert", &ca]); }
        for (k, v) in &r.headers { if k != "X-Insecure" { conf += &format!("header = {}\n", curl_quote(&format!("{k}: {v}"))); } }
        // --form-string: a value starting with @ or < is sent as text, never read from a file
        for (k, v) in &r.form { c.arg("--form-string").arg(format!("{k}={v}")); }
        for (k, p) in &r.files { c.arg("-F").arg(format!("{k}=@{}", p.display())); }
        let mut tmp = None;
        if let Some(b) = &r.body {
            let p = std::env::temp_dir().join(format!("irisrs_body_{}", util::rand_hex(10)));
            std::fs::write(&p, b).map_err(|e| e.to_string())?;
            c.arg("--data-binary").arg(format!("@{}", p.display())); tmp = Some(p);
        }
        c.arg("--url").arg(r.url);
        let out = run_with_config(c, &conf).map_err(|e| format!("curl: {e}"));
        if let Some(p) = tmp { let _ = std::fs::remove_file(p); }
        let out = out?;
        if !out.status.success() && out.stdout.is_empty() { return Err(String::from_utf8_lossy(&out.stderr).trim().to_string()) }
        let mut b = out.stdout;
        let pos = b.iter().rposition(|&x| x == b'\n').unwrap_or(0);
        let code = String::from_utf8_lossy(&b[pos..]).trim().parse().unwrap_or(0);
        b.truncate(pos);
        Ok((code, b))
    }
    pub fn get(&self, url: &str) -> Result<(u16, Vec<u8>), String> { self.send(ClientReq::new("GET", url)) }
    /// Send mail via curl's SMTP support.
    pub fn smtp(&self, url: &str, user: &str, pass: &str, from: &str, to: &str, subject: &str, body: &str, attach: Option<&std::path::Path>) -> Result<String, String> {
        let url = smtp_url(url)?; let url = url.as_str();
        // envelope sender must be a bare address ("IrisRS <cams@x.com>" → cams@x.com); fall back to the login name
        let from_addr = { let f = if from.trim().is_empty() { user } else { from }; f.rsplit_once('<').map(|x| x.1.trim_end_matches('>').trim()).unwrap_or(f.trim()).to_string() };
        if from_addr.is_empty() { return Err("no From address set (System settings → Notifications → Email)".into()) }
        let rcpts: Vec<String> = to.split([',', ';']).map(|r| { let r = r.trim(); r.rsplit_once('<').map(|x| x.1.trim_end_matches('>').trim()).unwrap_or(r).to_string() }).filter(|r| r.contains('@')).collect();
        if rcpts.is_empty() { return Err("no valid recipient address".into()) }
        let from = if from.trim().is_empty() { from_addr.as_str() } else { from };
        // no line breaks in header fields: a camera name or plate text can't add mail headers
        let one_line = |s: &str| s.replace(['\r', '\n'], " ");
        let (from, to, subject) = (one_line(from), one_line(to), one_line(subject));
        let boundary = format!("b{}", util::rand_hex(16));
        let mut msg = format!("From: {from}\r\nTo: {to}\r\nSubject: {subject}\r\nMIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary={boundary}\r\n\r\n--{boundary}\r\nContent-Type: text/plain; charset=utf-8\r\n\r\n{body}\r\n");
        if let Some(p) = attach { if let Ok(d) = std::fs::read(p) {
            msg += &format!("--{boundary}\r\nContent-Type: image/jpeg\r\nContent-Transfer-Encoding: base64\r\nContent-Disposition: attachment; filename=\"alert.jpg\"\r\n\r\n");
            for ch in util::b64(&d).as_bytes().chunks(76) { msg += std::str::from_utf8(ch).unwrap(); msg += "\r\n"; }
        }}
        msg += &format!("--{boundary}--\r\n");
        let p = std::env::temp_dir().join(format!("irisrs_mail_{}", util::rand_hex(8)));
        std::fs::write(&p, msg).map_err(|e| e.to_string())?;
        let mut c = Command::new(&self.curl);
        // smtps:// = TLS from the start; smtp:// = STARTTLS, required when a password is sent (plain only for relays without login)
        c.args(["-sS", "--connect-timeout", "15", "--max-time", "60", if url.starts_with("smtps://") || !user.is_empty() { "--ssl-reqd" } else { "--ssl" }, "--url", url, "--mail-from", &from_addr]);
        for rc in &rcpts { c.args(["--mail-rcpt", rc]); }
        let conf = if user.is_empty() { String::new() } else { format!("user = {}\n", curl_quote(&format!("{user}:{pass}"))) };
        c.arg("-T").arg(&p).arg("-v");
        let out = run_with_config(c, &conf).map_err(|e| e.to_string());
        let _ = std::fs::remove_file(&p);
        let out = out?;
        // conversation with the mail server, password lines hidden
        let err = String::from_utf8_lossy(&out.stderr).to_string();
        let convo: Vec<String> = err.lines().filter(|l| (l.starts_with("< ") || l.starts_with("> ") || l.starts_with("* ") || l.starts_with("curl:")) && !l.contains("proxy env") && !l.contains("no_proxy"))
            .map(|l| if l.to_ascii_uppercase().contains("AUTH ") || (l.starts_with("> ") && !l[2..].contains(' ') && l.len() > 12) { "> [login hidden]".to_string() } else { l.to_string() }).collect();
        if let Some(path) = MAIL_LOG.get() {
            let old = std::fs::read_to_string(path).unwrap_or_default();
            let keep: String = old.lines().rev().take(1500).collect::<Vec<_>>().into_iter().rev().map(|l| format!("{l}\n")).collect();
            let _ = std::fs::write(path, format!("{keep}===== {} {url} to {} =====\n{}\n", util::fmt_time(util::now()), rcpts.join(", "), convo.join("\n")));
        }
        // the mail server's last answer says what happened ("250 OK id=…", "550 sender not verified", …)
        let last = convo.iter().rev().find(|l| l.starts_with("< ") && l[2..].chars().next().map(|c| c.is_ascii_digit()).unwrap_or(false)).map(|l| l[2..].trim().to_string()).unwrap_or_default();
        if out.status.success() { Ok(last) } else {
            let curl_err = err.lines().filter(|l| l.starts_with("curl:")).last().unwrap_or("").to_string();
            Err(if last.is_empty() || last.starts_with('2') || last.starts_with('3') { curl_err } else { format!("mail server said: {last}  ({curl_err})") })
        }
    }
}

/// Quote a value for a curl config file ("..." with \\ and \" escaped, no line breaks).
fn curl_quote(v: &str) -> String {
    let mut o = String::from("\"");
    for ch in v.chars() { match ch { '\\' => o.push_str("\\\\"), '"' => o.push_str("\\\""), '\r' | '\n' => o.push(' '), '\t' => o.push_str("\\t"), c => o.push(c) } }
    o.push('"'); o
}

/// Run curl, handing it `conf` (curl config lines: logins, headers) on standard input with `-K -`.
fn run_with_config(mut c: Command, conf: &str) -> std::io::Result<std::process::Output> {
    use std::process::Stdio;
    if conf.is_empty() { return c.stdin(Stdio::null()).output() }
    c.args(["-K", "-"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = c.spawn()?;
    if let Some(mut si) = child.stdin.take() { let _ = si.write_all(conf.as_bytes()); }
    child.wait_with_output()
}

/// Minimal MQTT 3.1.1 publish (QoS 0) over plain TCP.
pub fn mqtt_publish(host: &str, port: u16, client_id: &str, user: &str, pass: &str, topic: &str, payload: &[u8], retain: bool) -> std::io::Result<()> {
    fn rl(mut n: usize, o: &mut Vec<u8>) { loop { let mut b = (n % 128) as u8; n /= 128; if n > 0 { b |= 128 } o.push(b); if n == 0 { break } } }
    fn st(s: &str, o: &mut Vec<u8>) { o.extend_from_slice(&(s.len() as u16).to_be_bytes()); o.extend_from_slice(s.as_bytes()); }
    let mut s = TcpStream::connect((host, port))?;
    s.set_read_timeout(Some(Duration::from_secs(5)))?;
    let mut v = vec![]; st("MQTT", &mut v); v.push(4);
    let mut flags = 0x02u8; if !user.is_empty() { flags |= 0x80 } if !pass.is_empty() { flags |= 0x40 }
    v.push(flags); v.extend_from_slice(&30u16.to_be_bytes()); st(client_id, &mut v);
    if !user.is_empty() { st(user, &mut v) } if !pass.is_empty() { st(pass, &mut v) }
    let mut pk = vec![0x10]; rl(v.len(), &mut pk); pk.extend(v); s.write_all(&pk)?;
    let mut ack = [0u8; 4]; s.read_exact(&mut ack)?;
    if ack[3] != 0 { return Err(std::io::Error::other(format!("mqtt connack {}", ack[3]))) }
    let mut v = vec![]; st(topic, &mut v); v.extend_from_slice(payload);
    let mut pk = vec![0x30 | retain as u8]; rl(v.len(), &mut pk); pk.extend(v); s.write_all(&pk)?;
    s.write_all(&[0xE0, 0])?;
    Ok(())
}

// ---------------------------------------------------------------- fast camera requests (PTZ)
// curl costs a process start plus, with Digest, a second round trip on every call. PTZ commands
// need to be instant, so plain-HTTP camera calls go straight over a socket and reuse the camera's
// Digest challenge (nonce) so each command is one round trip.

struct AuthCache { scheme: String, realm: String, nonce: String, qop: String, opaque: String, nc: u32 }
static AUTH: std::sync::Mutex<Vec<(String, AuthCache)>> = std::sync::Mutex::new(Vec::new());

fn param(h: &str, k: &str) -> String {
    let key = format!("{k}=");
    let Some(i) = h.find(&key) else { return String::new() };
    let r = &h[i + key.len()..];
    if let Some(r) = r.strip_prefix('"') { r.split('"').next().unwrap_or("").to_string() } else { r.split([',', ' ']).next().unwrap_or("").to_string() }
}

/// One HTTP request over a fresh socket (plain http only). Returns (status, headers, body).
fn raw(method: &str, host: &str, port: u16, path: &str, extra: &str, body: &[u8], timeout_s: u64) -> Result<(u16, String, Vec<u8>), String> {
    use std::io::{Read, Write};
    use std::net::ToSocketAddrs;
    let addr = (host, port).to_socket_addrs().map_err(|e| e.to_string())?.next().ok_or("bad address")?;
    let t = std::time::Duration::from_secs(timeout_s);
    let mut s = std::net::TcpStream::connect_timeout(&addr, t).map_err(|e| e.to_string())?;
    let _ = s.set_read_timeout(Some(t)); let _ = s.set_nodelay(true);
    let req = format!("{method} {path} HTTP/1.1\r\nHost: {host}:{port}\r\nConnection: close\r\nUser-Agent: IrisRS\r\nContent-Length: {}\r\n{extra}\r\n", body.len());
    s.write_all(req.as_bytes()).and_then(|_| s.write_all(body)).map_err(|e| e.to_string())?;
    let mut buf = vec![]; let _ = s.read_to_end(&mut buf);
    let he = buf.windows(4).position(|w| w == b"\r\n\r\n").ok_or("bad response")?;
    let head = String::from_utf8_lossy(&buf[..he]).to_string();
    let code = head.split_whitespace().nth(1).and_then(|c| c.parse().ok()).unwrap_or(0);
    let mut b = buf[he + 4..].to_vec();
    if head.to_ascii_lowercase().contains("transfer-encoding: chunked") {
        let mut out = vec![]; let mut rest = &b[..];
        while let Some(p) = rest.windows(2).position(|w| w == b"\r\n") {
            let n = usize::from_str_radix(String::from_utf8_lossy(&rest[..p]).trim(), 16).unwrap_or(0);
            if n == 0 || rest.len() < p + 2 + n { break }
            out.extend_from_slice(&rest[p + 2..p + 2 + n]); rest = &rest[(p + 4 + n).min(rest.len())..];
        }
        b = out;
    }
    Ok((code, head, b))
}

fn auth_header(key: &str, method: &str, uri: &str, user: &str, pass: &str) -> String {
    let mut g = AUTH.lock().unwrap();
    let Some((_, a)) = g.iter_mut().find(|x| x.0 == key) else { return String::new() };
    if a.scheme == "basic" { return format!("Authorization: Basic {}\r\n", util::b64(format!("{user}:{pass}").as_bytes())) }
    a.nc += 1;
    let (nc, cnonce) = (format!("{:08x}", a.nc), util::rand_hex(16));
    let ha1 = util::md5_hex(&format!("{user}:{}:{pass}", a.realm)); let ha2 = util::md5_hex(&format!("{method}:{uri}"));
    let (resp, q) = if a.qop.split(',').any(|x| x.trim() == "auth") {
        (util::md5_hex(&format!("{ha1}:{}:{nc}:{cnonce}:auth:{ha2}", a.nonce)), format!(", qop=auth, nc={nc}, cnonce=\"{cnonce}\""))
    } else { (util::md5_hex(&format!("{ha1}:{}:{ha2}", a.nonce)), String::new()) };
    let op = if a.opaque.is_empty() { String::new() } else { format!(", opaque=\"{}\"", a.opaque) };
    format!("Authorization: Digest username=\"{user}\", realm=\"{}\", nonce=\"{}\", uri=\"{uri}\", response=\"{resp}\", algorithm=MD5{q}{op}\r\n", a.realm, a.nonce)
}

/// Fast camera request: plain HTTP, Basic/Digest with a cached challenge. Falls back to curl for https.
pub fn fast(client: &Client, method: &str, url: &str, auth: Option<(&str, &str)>, extra_headers: &str, body: &[u8], timeout_s: u64) -> Result<(u16, Vec<u8>), String> {
    let Some(rest) = url.strip_prefix("http://") else {
        let mut r = ClientReq::new(method, url); r.timeout_s = timeout_s as u32; if let Some((u, p)) = auth { r.auth = Some((u.into(), p.into())); }
        if !body.is_empty() { r.body = Some(body.to_vec()); }
        for l in extra_headers.lines() { if let Some((k, v)) = l.split_once(':') { r.headers.push((k.trim().into(), v.trim().into())); } }
        return client.send(r)
    };
    let (hostport, path) = rest.split_once('/').map(|(h, p)| (h, format!("/{p}"))).unwrap_or((rest, "/".into()));
    let hostport = hostport.rsplit_once('@').map(|x| x.1).unwrap_or(hostport);
    let (host, port) = match hostport.rsplit_once(':') { Some((h, p)) if p.parse::<u16>().is_ok() => (h.to_string(), p.parse().unwrap()), _ => (hostport.to_string(), 80) };
    let key = format!("{host}:{port}");
    let (user, pass) = auth.unwrap_or(("", ""));
    for attempt in 0..2 {
        let ah = if user.is_empty() { String::new() } else { auth_header(&key, method, &path, user, pass) };
        let (code, head, b) = raw(method, &host, port, &path, &format!("{extra_headers}{ah}"), body, timeout_s)?;
        if code != 401 || user.is_empty() || attempt == 1 { return Ok((code, b)) }
        // learn (or refresh) the camera's challenge and retry once
        let ch = head.lines().find(|l| l.to_ascii_lowercase().starts_with("www-authenticate:")).map(|l| l[17..].trim().to_string()).unwrap_or_default();
        let scheme = if ch.to_ascii_lowercase().starts_with("digest") { "digest" } else { "basic" };
        let a = AuthCache { scheme: scheme.into(), realm: param(&ch, "realm"), nonce: param(&ch, "nonce"), qop: param(&ch, "qop"), opaque: param(&ch, "opaque"), nc: 0 };
        let mut g = AUTH.lock().unwrap(); g.retain(|x| x.0 != key); g.push((key.clone(), a));
    }
    Err("authentication failed".into())
}


/// Turn what people type as a mail server into a URL curl sends mail to:
/// "smtp.gmail.com:587" → smtp://smtp.gmail.com:587, "mail.x.com:465" → smtps://…:465,
/// "mail.x.com" → smtp://mail.x.com:587, http(s):// is corrected to smtp(s)://.
pub fn smtp_url(u: &str) -> Result<String, String> {
    let u = u.trim().trim_end_matches('/');
    if u.is_empty() { return Err("no mail server set (System settings → Notifications → Email → Server URL)".into()) }
    let (scheme, rest) = match u.split_once("://") { Some((s, r)) => (s.to_ascii_lowercase(), r.to_string()), None => (String::new(), u.to_string()) };
    let host_port = rest.split('/').next().unwrap_or("").to_string();
    let port = host_port.rsplit_once(':').and_then(|(_, p)| p.parse::<u16>().ok());
    let scheme = match scheme.as_str() {
        "smtp" | "smtps" => scheme,
        "" | "http" | "https" => if port == Some(465) || scheme == "https" && port.is_none() { "smtps".into() } else { "smtp".into() },
        other => return Err(format!("mail server URL must start with smtp:// or smtps:// (not {other}://)")),
    };
    let hp = if port.is_none() { format!("{host_port}:{}", if scheme == "smtps" { 465 } else { 587 }) } else { host_port };
    Ok(format!("{scheme}://{hp}"))
}

#[cfg(test)]
mod smtp_tests {
    use super::*;
    #[test]
    fn no_password_without_encryption() {
        // a mail server that offers a login but no encryption
        let l = TcpListener::bind("127.0.0.1:0").unwrap(); let port = l.local_addr().unwrap().port();
        let seen = std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap(); let _ = s.set_read_timeout(Some(Duration::from_secs(10)));
            let _ = s.write_all(b"220 test\r\n"); let mut all = String::new();
            for line in BufReader::new(s.try_clone().unwrap()).lines().map_while(Result::ok) {
                all += &line; all += "\n";
                let _ = s.write_all(if line.starts_with("EHLO") { b"250-test\r\n250 AUTH PLAIN LOGIN\r\n" } else if line.starts_with("QUIT") { b"221 bye\r\n" } else { b"500 no\r\n" });
            }
            all
        });
        let r = Client { curl: "curl".into() }.smtp(&format!("smtp://127.0.0.1:{port}"), "me", "secret", "a@x.com", "b@x.com", "s", "b", None);
        assert!(r.is_err());
        let seen = seen.join().unwrap();
        assert!(seen.contains("EHLO") && !seen.contains("AUTH"), "{seen}");
    }
    #[test]
    fn a_client_that_never_reads_is_dropped() {
        const N: usize = 20 << 20;
        let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        std::thread::spawn(move || serve(&format!("127.0.0.1:{port}"), Arc::new(|r| {
            let mut resp = Response::new(200, "text/plain", vec![0u8; if r.path == "/page" { N } else { 0 }]);
            if r.path == "/video" { resp.body = Body::Stream(Box::new(|s| { for _ in 0..5 * N / 65536 { if s.write_all(&[0u8; 65536]).is_err() { return } } })); }
            resp
        })));
        let get = |path: &str| { let mut s = loop { if let Ok(s) = TcpStream::connect(("127.0.0.1", port)) { break s } std::thread::sleep(Duration::from_millis(20)); };
            for _ in 0..5 { s.write_all(format!("GET {path} HTTP/1.1\r\n\r\n").as_bytes()).unwrap(); } // Windows takes one whole page at once: ask for five
            std::thread::sleep(Duration::from_secs(3)); let mut n = 0; let mut b = vec![0u8; 1 << 16]; while let Ok(k) = s.read(&mut b) { if k == 0 { break } n += k; } n };
        assert!(get("/page") < 5 * N);
        assert!(get("/video") >= 5 * N); // a paused video goes on
    }
    #[test]
    fn smtp_urls() {
        assert_eq!(smtp_url("smtp.gmail.com:587").unwrap(), "smtp://smtp.gmail.com:587");
        assert_eq!(smtp_url("mail.x.com:465").unwrap(), "smtps://mail.x.com:465");
        assert_eq!(smtp_url("mail.x.com").unwrap(), "smtp://mail.x.com:587");
        assert_eq!(smtp_url("smtps://smtp.gmail.com:465").unwrap(), "smtps://smtp.gmail.com:465");
        assert_eq!(smtp_url("http://mail.x.com:25/").unwrap(), "smtp://mail.x.com:25");
        assert_eq!(smtp_url(" 10.0.0.5:25 ").unwrap(), "smtp://10.0.0.5:25");
        assert!(smtp_url("").is_err());
        assert!(smtp_url("ftp://x").is_err());
    }
}
