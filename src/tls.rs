//! HTTPS for the web interface.
//!
//! * On first start a self-signed certificate is created (data/tls/cert.pem + key.pem) for this
//!   computer's name, "localhost" and its IP addresses.
//! * Your own certificate can be uploaded (System settings → Web server): PEM certificate (with its
//!   chain) + private key, or a PKCS#12 / .pfx file with its password. It takes effect immediately.
//! * The same port answers both: HTTPS, and plain HTTP that redirects browsers to HTTPS (cameras and
//!   scripts posting events over plain HTTP keep working).
use crate::json::Json;
use crate::util;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

static CONFIG: RwLock<Option<Arc<rustls::ServerConfig>>> = RwLock::new(None);
static DIR: RwLock<Option<PathBuf>> = RwLock::new(None);

/// Current TLS settings (None = HTTPS off or not loaded).
pub fn current() -> Option<Arc<rustls::ServerConfig>> { CONFIG.read().unwrap().clone() }

fn dir() -> PathBuf { DIR.read().unwrap().clone().unwrap_or_else(|| PathBuf::from("data/tls")) }
fn cert_path() -> PathBuf { dir().join("cert.pem") }
fn key_path() -> PathBuf { dir().join("key.pem") }

fn build(certs: Vec<CertificateDer<'static>>, key: PrivateKeyDer<'static>) -> Result<Arc<rustls::ServerConfig>, String> {
    if certs.is_empty() { return Err("no certificate found".into()) }
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let mut c = rustls::ServerConfig::builder_with_provider(provider).with_safe_default_protocol_versions().map_err(|e| e.to_string())?
        .with_no_client_auth().with_single_cert(certs, key).map_err(|e| format!("certificate and key do not fit together or are not supported: {e}"))?;
    c.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok(Arc::new(c))
}

fn parse_pem(cert_pem: &[u8], key_pem: &[u8]) -> Result<(Vec<CertificateDer<'static>>, PrivateKeyDer<'static>), String> {
    let certs: Vec<CertificateDer<'static>> = rustls_pemfile::certs(&mut &cert_pem[..]).collect::<Result<_, _>>().map_err(|e| format!("certificate: {e}"))?;
    if certs.is_empty() { return Err("the certificate file has no \"BEGIN CERTIFICATE\" block".into()) }
    let key = rustls_pemfile::private_key(&mut &key_pem[..]).map_err(|e| format!("private key: {e}"))?
        .ok_or("the key file has no private key (\"BEGIN PRIVATE KEY\" / \"BEGIN RSA PRIVATE KEY\" / \"BEGIN EC PRIVATE KEY\"); encrypted keys are not supported — upload a .pfx instead")?;
    Ok((certs, key))
}

fn pem(label: &str, der: &[u8]) -> String {
    let b = util::b64(der);
    let mut s = format!("-----BEGIN {label}-----\n");
    for ch in b.as_bytes().chunks(64) { s += std::str::from_utf8(ch).unwrap(); s.push('\n'); }
    s + &format!("-----END {label}-----\n")
}

/// Names for the self-signed certificate: computer name, localhost, IP addresses.
fn host_names() -> Vec<String> {
    let mut v = vec!["localhost".to_string(), "127.0.0.1".to_string()];
    for k in ["COMPUTERNAME", "HOSTNAME"] { if let Ok(h) = std::env::var(k) { if !h.is_empty() { v.push(h.to_lowercase()); } } }
    if let Some(ip) = crate::discovery::local_ipv4() { v.push(ip.to_string()); }
    v.dedup(); let mut seen = vec![]; v.retain(|x| if seen.contains(x) { false } else { seen.push(x.clone()); true }); v
}

/// Create a new self-signed certificate (valid 10 years) and save it.
pub fn make_self_signed(system: &str) -> Result<(), String> {
    let names = host_names();
    let mut p = rcgen::CertificateParams::new(names.clone()).map_err(|e| e.to_string())?;
    p.distinguished_name = rcgen::DistinguishedName::new();
    p.distinguished_name.push(rcgen::DnType::CommonName, names.get(2).cloned().unwrap_or("IrisRS".into()));
    p.distinguished_name.push(rcgen::DnType::OrganizationName, format!("IrisRS {system} (self-signed)"));
    let now = util::now();
    let (y, mo, d, ..) = util::civil(now - 86400);
    p.not_before = rcgen::date_time_ymd(y as i32, mo as u8, d as u8);
    p.not_after = rcgen::date_time_ymd(y as i32 + 10, mo as u8, d.min(28) as u8);
    let key = rcgen::KeyPair::generate().map_err(|e| e.to_string())?;
    let cert = p.self_signed(&key).map_err(|e| e.to_string())?;
    save(cert.pem().as_bytes(), key.serialize_pem().as_bytes(), "self-signed")
}

fn save(cert_pem: &[u8], key_pem: &[u8], source: &str) -> Result<(), String> {
    let (certs, key) = parse_pem(cert_pem, key_pem)?;
    let cfg = build(certs, key)?;
    std::fs::create_dir_all(dir()).map_err(|e| e.to_string())?;
    // keep the previous certificate, in case the new one is wrong
    if cert_path().exists() { let _ = std::fs::copy(cert_path(), dir().join("cert.previous.pem")); let _ = std::fs::copy(key_path(), dir().join("key.previous.pem")); }
    std::fs::write(cert_path(), cert_pem).map_err(|e| e.to_string())?;
    std::fs::write(key_path(), key_pem).map_err(|e| e.to_string())?;
    let _ = std::fs::write(dir().join("source.txt"), source);
    *CONFIG.write().unwrap() = Some(cfg);
    Ok(())
}

/// Install an uploaded certificate: PEM certificate (+ chain) and key, or a .pfx/.p12 with password.
pub fn upload(cert: &[u8], key: &[u8], pfx: &[u8], password: &str) -> Result<Json, String> {
    if !pfx.is_empty() {
        let ks = p12_keystore::KeyStore::from_pkcs12(pfx, password, p12_keystore::Pkcs12ImportPolicy::Relaxed).map_err(|e| { let d = format!("{e:?}"); if d.contains("Mac") { "wrong password for the .pfx file".to_string() } else { format!("cannot read the .pfx file: {d}") } })?;
        let (_, chain) = ks.private_key_chain().ok_or("the .pfx file has no private key — export it again with \"Yes, export the private key\"")?;
        let mut certs: Vec<&p12_keystore::Certificate> = chain.certs().iter().collect();
        if certs.is_empty() { return Err("the .pfx file has no certificate for its private key".into()) }
        // the server's own certificate (not the issuer of any other in the file) must come first
        let issuers: Vec<String> = certs.iter().filter(|c| c.subject() != c.issuer()).map(|c| c.issuer().to_string()).collect();
        certs.sort_by_key(|c| issuers.iter().any(|i| i == c.subject()));
        let mut cp = String::new();
        for c in &certs { cp += &pem("CERTIFICATE", c.as_der()); }
        let kp = pem("PRIVATE KEY", chain.key().as_der());
        save(cp.as_bytes(), kp.as_bytes(), "uploaded (.pfx)")?;
    } else {
        if cert.is_empty() || key.is_empty() { return Err("choose the certificate file and the private key file (or a .pfx file)".into()) }
        save(cert, key, "uploaded")?;
    }
    Ok(info())
}

/// Load the saved certificate, or create a self-signed one. Called at start-up when HTTPS is on.
pub fn init(data_dir: &Path, system: &str) -> Result<(), String> {
    *DIR.write().unwrap() = Some(data_dir.join("tls"));
    if cert_path().is_file() && key_path().is_file() {
        let c = std::fs::read(cert_path()).map_err(|e| e.to_string())?; let k = std::fs::read(key_path()).map_err(|e| e.to_string())?;
        match parse_pem(&c, &k).and_then(|(c, k)| build(c, k)) {
            Ok(cfg) => { *CONFIG.write().unwrap() = Some(cfg); return Ok(()) }
            Err(e) => { eprintln!("{}", crate::util::console_line(2, "web", &format!("saved HTTPS certificate cannot be used ({e}) — creating a new self-signed one"))); }
        }
    }
    make_self_signed(system)
}


/// Certificate details for the settings page.
pub fn info() -> Json {
    let c = std::fs::read(cert_path()).unwrap_or_default();
    let mut o = Json::obj().with("active", current().is_some()).with("source", std::fs::read_to_string(dir().join("source.txt")).unwrap_or("self-signed".into()).trim());
    if let Some(Ok(der)) = rustls_pemfile::certs(&mut &c[..]).next() {
        let d = der_info(der.as_ref());
        o.set("subject", d.0); o.set("issuer", d.1); o.set("not_before", d.2); o.set("not_after", d.3); o.set("names", Json::Arr(d.4.into_iter().map(Json::from).collect()));
        o.set("chain", rustls_pemfile::certs(&mut &c[..]).count() as i64);
    }
    o
}

/// Days until the certificate expires (None if unknown).
pub fn days_left() -> Option<i64> { let t = info().get("not_after").i(0); if t == 0 { None } else { Some((t - util::now()) / 86400) } }

// ---- minimal X.509 reading (names and dates only) ----
fn tlv(b: &[u8]) -> Option<(u8, &[u8], &[u8])> {
    let (&tag, r) = b.split_first()?; let (&l0, mut r) = r.split_first()?;
    let len = if l0 < 0x80 { l0 as usize } else { let n = (l0 & 0x7f) as usize; if n > 4 || r.len() < n { return None } let mut l = 0usize; for &x in &r[..n] { l = l << 8 | x as usize } r = &r[n..]; l };
    if r.len() < len { return None } Some((tag, &r[..len], &r[len..]))
}
fn children(mut b: &[u8]) -> Vec<(u8, &[u8])> { let mut v = vec![]; while let Some((t, c, r)) = tlv(b) { v.push((t, c)); b = r; } v }
fn name_str(name: &[u8]) -> String {
    // RDNSequence → SET → SEQ(OID, value); show CN, O
    let mut parts = vec![];
    for (_, set) in children(name) { for (_, atv) in children(set) { let ch = children(atv); if ch.len() == 2 {
        let label = match ch[0].1 { [0x55, 0x04, 0x03] => "CN", [0x55, 0x04, 0x0a] => "O", [0x55, 0x04, 0x0b] => "OU", _ => continue };
        parts.push(format!("{label}={}", String::from_utf8_lossy(ch[1].1)));
    } } }
    parts.join(", ")
}
fn der_time(tag: u8, b: &[u8]) -> i64 {
    let s = String::from_utf8_lossy(b); let n = |a: usize, l: usize| s.get(a..a + l).and_then(|x| x.parse::<i64>().ok()).unwrap_or(0);
    let (y, o) = if tag == 0x17 { let y = n(0, 2); (if y < 50 { 2000 + y } else { 1900 + y }, 2) } else { (n(0, 4), 4) };
    util::from_civil(y, n(o, 2) as u32, n(o + 2, 2) as u32, n(o + 4, 2) as u32, n(o + 6, 2) as u32, n(o + 8, 2) as u32) - util::tz()
}
fn der_info(cert: &[u8]) -> (String, String, i64, i64, Vec<String>) {
    let mut out = (String::new(), String::new(), 0, 0, vec![]);
    let Some((_, c, _)) = tlv(cert) else { return out };
    let Some((_, tbs, _)) = tlv(c) else { return out };
    let mut f = children(tbs);
    if f.first().map(|x| x.0) == Some(0xa0) { f.remove(0); } // version
    // serial, signature, issuer, validity, subject, spki, [3] extensions
    if f.len() < 6 { return out }
    out.1 = name_str(f[2].1);
    let v = children(f[3].1); if v.len() == 2 { out.2 = der_time(v[0].0, v[0].1); out.3 = der_time(v[1].0, v[1].1); }
    out.0 = name_str(f[4].1);
    // subjectAltName (2.5.29.17): dNSName [2], iPAddress [7]
    if let Some((_, ext)) = f.iter().find(|x| x.0 == 0xa3) { for (_, exts) in children(ext) { for (_, e) in children(exts) {
        let ch = children(e); if ch.first().map(|x| x.1) != Some(&[0x55, 0x1d, 0x11][..]) { continue }
        if let Some((_, san)) = ch.last().and_then(|x| tlv(x.1).map(|t| (t.0, t.1))) { for (t, v) in children(san) {
            if t == 0x82 { out.4.push(String::from_utf8_lossy(v).into()) } else if t == 0x87 && v.len() == 4 { out.4.push(format!("{}.{}.{}.{}", v[0], v[1], v[2], v[3])) }
        } }
    } } }
    out
}
