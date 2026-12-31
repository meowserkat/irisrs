//! Small self-contained helpers: hashing (MD5/SHA-1), base64, time & date formatting, ids.
use std::time::{SystemTime, UNIX_EPOCH};

/// Correction (ms) added to the computer's clock when the time source is NTP (see ntp.rs).
static CLOCK_OFFSET: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);
pub fn set_clock_offset(ms: i64) { CLOCK_OFFSET.store(ms, std::sync::atomic::Ordering::Relaxed) }
pub fn clock_offset() -> i64 { CLOCK_OFFSET.load(std::sync::atomic::Ordering::Relaxed) }
/// The computer's own clock, uncorrected.
pub fn sys_ms() -> i64 { SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0) }
pub fn now_ms() -> i64 { sys_ms() + clock_offset() }
pub fn now() -> i64 { now_ms().div_euclid(1000) }

/// Local-time offset in seconds (configured, since std has no TZ database).
static TZ: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);
pub fn set_tz_offset_minutes(m: i64) { TZ.store(m * 60, std::sync::atomic::Ordering::Relaxed) }
pub fn tz() -> i64 { TZ.load(std::sync::atomic::Ordering::Relaxed) }

/// Run a short PowerShell command (no window) and return its trimmed output.
#[cfg(windows)]
fn powershell(cmd: &str) -> Option<String> {
    use std::os::windows::process::CommandExt;
    let o = std::process::Command::new("powershell").args(["-NoProfile", "-NonInteractive", "-Command", cmd]).creation_flags(0x0800_0000).output().ok()?;
    if !o.status.success() { return None }
    Some(String::from_utf8_lossy(&o.stdout).trim().to_string())
}
/// The computer's current UTC offset in minutes (follows daylight saving), if it can be read.
#[cfg(windows)]
pub fn system_tz_offset_minutes() -> Option<i64> {
    powershell("[int][System.TimeZoneInfo]::Local.GetUtcOffset([DateTime]::Now).TotalMinutes")?.parse::<i64>().ok()
}
#[cfg(not(windows))]
pub fn system_tz_offset_minutes() -> Option<i64> {
    let o = std::process::Command::new("date").arg("+%z").output().ok()?;
    let s = String::from_utf8_lossy(&o.stdout).trim().to_string();
    if s.len() != 5 { return None }
    let sign = if s.starts_with('-') { -1 } else { 1 };
    Some(sign * (s[1..3].parse::<i64>().ok()? * 60 + s[3..5].parse::<i64>().ok()?))
}
/// (total bytes, free bytes) of the drive holding `path`.
#[cfg(windows)]
pub fn disk_space(path: &std::path::Path) -> Option<(u64, u64)> {
    let p = std::path::absolute(path).ok()?.to_string_lossy().replace('\'', "''");
    let out = powershell(&format!("$d = New-Object System.IO.DriveInfo([System.IO.Path]::GetPathRoot('{p}')); \"$($d.TotalSize) $($d.AvailableFreeSpace)\""))?;
    let mut it = out.split_whitespace();
    let t = it.next()?.parse::<u64>().ok()?; let f = it.next()?.parse::<u64>().ok()?;
    if t == 0 { None } else { Some((t, f)) }
}
#[cfg(not(windows))]
pub fn disk_space(path: &std::path::Path) -> Option<(u64, u64)> {
    let o = std::process::Command::new("df").arg("-Pk").arg(path).output().ok()?;
    let s = String::from_utf8_lossy(&o.stdout);
    let f: Vec<&str> = s.lines().nth(1)?.split_whitespace().collect();
    let total = f.get(1)?.parse::<u64>().ok()? * 1024; let free = f.get(3)?.parse::<u64>().ok()? * 1024;
    if total == 0 { None } else { Some((total, free)) }
}
/// Apply the configured time zone: the computer's own (default, follows daylight saving) or a fixed offset.
pub fn apply_tz(cfg: &crate::json::Json) {
    let auto = cfg.get("tz_auto").b(true);
    let m = if auto { system_tz_offset_minutes().unwrap_or(cfg.get("tz_offset_minutes").i(0)) } else { cfg.get("tz_offset_minutes").i(0) };
    set_tz_offset_minutes(m);
}

/// (year, month, day, hour, min, sec, weekday 0=Sun) in local time
pub fn civil(ts: i64) -> (i64, u32, u32, u32, u32, u32, u32) {
    let t = ts + tz();
    let days = t.div_euclid(86400);
    let secs = t.rem_euclid(86400);
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let wd = (days + 4).rem_euclid(7) as u32;
    (if m <= 2 { y + 1 } else { y }, m, d, (secs / 3600) as u32, ((secs % 3600) / 60) as u32, (secs % 60) as u32, wd)
}
/// Local midnight-based timestamp from civil date
pub fn from_civil(y: i64, m: u32, d: u32, hh: u32, mm: u32, ss: u32) -> i64 {
    let y2 = if m <= 2 { y - 1 } else { y };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let mp = if m > 2 { m - 3 } else { m + 9 } as i64;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    days * 86400 + (hh * 3600 + mm * 60 + ss) as i64 - tz()
}
pub fn fmt_time(ts: i64) -> String {
    let (y, mo, d, h, mi, s, _) = civil(ts);
    format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02}", y, mo, d, h, mi, s)
}
pub fn fmt_file_time(ts: i64) -> String {
    let (y, mo, d, h, mi, s, _) = civil(ts);
    format!("{:04}{:02}{:02}_{:02}{:02}{:02}", y, mo, d, h, mi, s)
}
pub fn start_of_day(ts: i64) -> i64 { let (y, m, d, ..) = civil(ts); from_civil(y, m, d, 0, 0, 0) }

/// Fill `b` from the operating system's cryptographic random source (session ids, keys, tokens).
/// There is no fallback: without secure random numbers nobody may be logged in.
#[cfg(windows)]
pub fn secure_random(b: &mut [u8]) {
    #[link(name = "bcrypt")]
    extern "system" { fn BCryptGenRandom(alg: *mut std::ffi::c_void, buf: *mut u8, len: u32, flags: u32) -> i32; }
    const USE_SYSTEM_PREFERRED_RNG: u32 = 2;
    let r = unsafe { BCryptGenRandom(std::ptr::null_mut(), b.as_mut_ptr(), b.len() as u32, USE_SYSTEM_PREFERRED_RNG) };
    assert!(r >= 0, "Windows could not provide secure random numbers (0x{r:08x})");
}
#[cfg(not(windows))]
pub fn secure_random(b: &mut [u8]) {
    use std::io::Read;
    std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(b)).expect("no secure random numbers from /dev/urandom");
}
pub fn rand_u64() -> u64 { let mut b = [0u8; 8]; secure_random(&mut b); u64::from_le_bytes(b) }
pub fn rand_hex(n: usize) -> String { let mut s = String::new(); while s.len() < n { s += &format!("{:016x}", rand_u64()); } s.truncate(n); s }

/// Replace the password in every `scheme://user:password@host` inside `s` with ********.
pub fn mask_creds(s: &str) -> String {
    let mut out = String::with_capacity(s.len()); let mut rest = s;
    while let Some(p) = rest.find("://") {
        out.push_str(&rest[..p + 3]); rest = &rest[p + 3..];
        let end = rest.find(|c: char| c == '/' || c.is_whitespace() || c == '"' || c == '\'' ).unwrap_or(rest.len());
        let auth = &rest[..end];
        if let Some(at) = auth.rfind('@') {
            let ui = &auth[..at];
            match ui.find(':') { Some(c) if c + 1 < ui.len() => { out.push_str(&ui[..c + 1]); out.push_str("********"); out.push_str(&auth[at..]); } _ => out.push_str(auth) }
        } else { out.push_str(auth) }
        rest = &rest[end..];
    }
    out.push_str(rest); out
}
/// Seconds since a file was last modified (None if missing).
pub fn file_age(p: &std::path::Path) -> Option<f64> { std::fs::metadata(p).ok()?.modified().ok()?.elapsed().ok().map(|d| d.as_secs_f64()) }
/// Percent-encode everything but unreserved characters (for one URL path segment or query value).
pub fn url_encode(s: &str) -> String { pct(s) }
fn pct(s: &str) -> String { s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { (b as char).to_string() } else { format!("%{:02X}", b) }).collect() }
/// The user name inside a `scheme://user:password@host` URL, if any.
pub fn url_user(s: &str) -> Option<String> {
    let r = &s[s.find("://")? + 3..]; let end = r.find('/').unwrap_or(r.len()); let auth = &r[..end];
    let ui = &auth[..auth.rfind('@')?]; Some(url_decode(ui.split(':').next().unwrap_or("")))
}
/// Replace the login inside a URL with `user`/`password` (percent-encoded). URLs without a login are unchanged.
pub fn url_set_login(s: &str, user: &str, password: &str) -> String {
    let Some(p) = s.find("://") else { return s.to_string() };
    let (head, r) = s.split_at(p + 3); let end = r.find('/').unwrap_or(r.len()); let (auth, tail) = r.split_at(end);
    match auth.rfind('@') { Some(at) => format!("{head}{}:{}@{}{tail}", pct(user), pct(password), &auth[at + 1..]), None => s.to_string() }
}
/// The password inside a `scheme://user:password@host` URL, if any.
pub fn url_password(s: &str) -> Option<String> {
    let r = &s[s.find("://")? + 3..]; let end = r.find('/').unwrap_or(r.len()); let auth = &r[..end];
    let ui = &auth[..auth.rfind('@')?]; ui.find(':').map(|c| ui[c + 1..].to_string())
}
/// Put `password` back where a URL has the ******** mask.
pub fn unmask_url(s: &str, password: &str) -> String { s.replace(":********@", &format!(":{password}@")) }

/// Folder containing the running executable (portable installs keep ffmpeg etc. next to it).
pub fn exe_dir() -> std::path::PathBuf { std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.to_path_buf())).unwrap_or_else(|| ".".into()) }
pub fn fmt_date(ts: i64) -> String { let (y, mo, d, ..) = civil(ts); format!("{:04}-{:02}-{:02}", y, mo, d) }
pub fn fmt_stamp(ts: i64) -> String { let (y, mo, d, h, mi, s, _) = civil(ts); format!("{:04}-{:02}-{:02}_{:02}-{:02}-{:02}", y, mo, d, h, mi, s) }

pub fn crc32_update(mut crc: u32, data: &[u8]) -> u32 {
    static TABLE: std::sync::OnceLock<[u32; 256]> = std::sync::OnceLock::new();
    let t = TABLE.get_or_init(|| { let mut t = [0u32; 256]; for i in 0..256u32 { let mut c = i; for _ in 0..8 { c = if c & 1 != 0 { 0xEDB88320 ^ (c >> 1) } else { c >> 1 } } t[i as usize] = c } t });
    crc = !crc; for &b in data { crc = t[((crc ^ b as u32) & 0xFF) as usize] ^ (crc >> 8) } !crc
}

/// Write an uncompressed ("stored") ZIP of `files` (path on disk, name in archive). Video is
/// already compressed, so storing is as small as deflating and much faster. Limit 4 GB.
pub fn write_zip(out: &std::path::Path, files: &[(std::path::PathBuf, String)]) -> std::io::Result<u64> {
    use std::io::{Read, Write};
    let mut f = std::io::BufWriter::new(std::fs::File::create(out)?);
    let mut central = vec![]; let mut off: u64 = 0; let n = files.len() as u16;
    let (dt, dd) = { let (y, mo, d, h, mi, s, _) = civil(now()); ((h << 11 | mi << 5 | s / 2) as u16, (((y - 1980).max(0) as u32) << 9 | mo << 5 | d) as u16) };
    for (path, name) in files {
        let mut crc = 0u32; let mut size: u64 = 0; let mut buf = vec![0u8; 1 << 20];
        let mut r = std::fs::File::open(path)?; loop { let k = r.read(&mut buf)?; if k == 0 { break } crc = crc32_update(crc, &buf[..k]); size += k as u64; }
        if off + size > 0xFFFF_FFF0 { return Err(std::io::Error::other("export larger than 4 GB: use the export folder instead of the ZIP")) }
        let nb = name.replace('\\', "/").into_bytes();
        let mut h = vec![]; h.extend_from_slice(&0x04034b50u32.to_le_bytes()); h.extend_from_slice(&[20, 0, 0, 0x08, 0, 0]); // ver, flags(utf8), method=store
        h.extend_from_slice(&dt.to_le_bytes()); h.extend_from_slice(&dd.to_le_bytes()); h.extend_from_slice(&crc.to_le_bytes());
        h.extend_from_slice(&(size as u32).to_le_bytes()); h.extend_from_slice(&(size as u32).to_le_bytes()); h.extend_from_slice(&(nb.len() as u16).to_le_bytes()); h.extend_from_slice(&[0, 0]); h.extend_from_slice(&nb);
        f.write_all(&h)?;
        let mut r = std::fs::File::open(path)?; std::io::copy(&mut r, &mut f)?;
        let mut c = vec![]; c.extend_from_slice(&0x02014b50u32.to_le_bytes()); c.extend_from_slice(&[20, 0, 20, 0, 0, 0x08, 0, 0]);
        c.extend_from_slice(&dt.to_le_bytes()); c.extend_from_slice(&dd.to_le_bytes()); c.extend_from_slice(&crc.to_le_bytes());
        c.extend_from_slice(&(size as u32).to_le_bytes()); c.extend_from_slice(&(size as u32).to_le_bytes()); c.extend_from_slice(&(nb.len() as u16).to_le_bytes());
        c.extend_from_slice(&[0u8; 8]); c.extend_from_slice(&[0u8; 4]); c.extend_from_slice(&(off as u32).to_le_bytes()); c.extend_from_slice(&nb);
        central.extend(c); off += h.len() as u64 + size;
    }
    let cs = central.len() as u32; f.write_all(&central)?;
    let mut e = vec![]; e.extend_from_slice(&0x06054b50u32.to_le_bytes()); e.extend_from_slice(&[0, 0, 0, 0]); e.extend_from_slice(&n.to_le_bytes()); e.extend_from_slice(&n.to_le_bytes());
    e.extend_from_slice(&cs.to_le_bytes()); e.extend_from_slice(&(off as u32).to_le_bytes()); e.extend_from_slice(&[0, 0]); f.write_all(&e)?; f.flush()?;
    Ok(off + cs as u64 + 22)
}

/// Recursively list regular files under `dir` (depth-limited).
pub fn walk_files(dir: &std::path::Path, depth: u32, out: &mut Vec<std::path::PathBuf>) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path(); match e.file_type() { Ok(t) if t.is_dir() && depth > 0 => walk_files(&p, depth - 1, out), Ok(t) if t.is_file() => out.push(p), _ => {} }
    }
}
/// Like walk_files but never descends into any of `skip` (other storage areas nested in the root).
pub fn walk_files_skip(dir: &std::path::Path, depth: u32, skip: &[std::path::PathBuf], out: &mut Vec<std::path::PathBuf>) {
    let skip: Vec<std::path::PathBuf> = skip.iter().map(|p| real_path(p)).collect();
    fn rec(d: &std::path::Path, depth: u32, skip: &[std::path::PathBuf], out: &mut Vec<std::path::PathBuf>) {
        for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
            let p = e.path();
            match e.file_type() {
                Ok(t) if t.is_dir() && depth > 0 => { let c = real_path(&p); if !skip.iter().any(|s| *s == c) { rec(&p, depth - 1, skip, out) } }
                Ok(t) if t.is_file() => out.push(p),
                _ => {}
            }
        }
    }
    rec(dir, depth, &skip, out)
}
/// The full path with links followed (the path itself when that fails).
pub fn real_path(p: &std::path::Path) -> std::path::PathBuf { std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf()) }
/// First link (Windows junction or symbolic link) at `dir` or in the folders above it, up to and including `top`.
pub fn find_link(dir: &std::path::Path, top: &std::path::Path) -> Option<std::path::PathBuf> {
    let (dir, top): (std::path::PathBuf, std::path::PathBuf) = (dir.components().collect(), top.components().collect()); // a path ending in \ would be followed
    let x = dir.ancestors().take_while(|a| **a == *dir || a.starts_with(&top)).find(|a| std::fs::symlink_metadata(a).map(|m| m.file_type().is_symlink()).unwrap_or(false)).map(|a| a.to_path_buf()); x
}
/// Remove empty sub-folders (not `root` itself). Links are left alone.
pub fn prune_empty_dirs(root: &std::path::Path) {
    for e in std::fs::read_dir(root).into_iter().flatten().flatten() {
        let p = e.path(); if e.file_type().map(|t| t.is_dir()).unwrap_or(false) { prune_empty_dirs(&p); let _ = std::fs::remove_dir(&p); } // remove_dir fails if not empty
    }
}

pub fn hex(b: &[u8]) -> String { b.iter().map(|x| format!("{:02x}", x)).collect() }

pub fn md5(input: &[u8]) -> [u8; 16] {
    const S: [u32; 64] = [7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 5, 9, 14, 20, 5, 9, 14, 20, 5, 9, 14, 20, 5, 9, 14, 20, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21];
    let k: Vec<u32> = (0..64).map(|i| ((i as f64 + 1.0).sin().abs() * 4294967296.0) as u32).collect();
    let (mut a0, mut b0, mut c0, mut d0) = (0x67452301u32, 0xefcdab89u32, 0x98badcfeu32, 0x10325476u32);
    let mut msg = input.to_vec();
    let bl = (input.len() as u64).wrapping_mul(8);
    msg.push(0x80);
    while msg.len() % 64 != 56 { msg.push(0) }
    msg.extend_from_slice(&bl.to_le_bytes());
    for ch in msg.chunks(64) {
        let m: Vec<u32> = ch.chunks(4).map(|w| u32::from_le_bytes([w[0], w[1], w[2], w[3]])).collect();
        let (mut a, mut b, mut c, mut d) = (a0, b0, c0, d0);
        for i in 0..64 {
            let (f, g) = match i / 16 { 0 => ((b & c) | (!b & d), i), 1 => ((d & b) | (!d & c), (5 * i + 1) % 16), 2 => (b ^ c ^ d, (3 * i + 5) % 16), _ => (c ^ (b | !d), (7 * i) % 16) };
            let f2 = f.wrapping_add(a).wrapping_add(k[i]).wrapping_add(m[g]);
            a = d; d = c; c = b; b = b.wrapping_add(f2.rotate_left(S[i]));
        }
        a0 = a0.wrapping_add(a); b0 = b0.wrapping_add(b); c0 = c0.wrapping_add(c); d0 = d0.wrapping_add(d);
    }
    let mut out = [0u8; 16];
    for (i, v) in [a0, b0, c0, d0].iter().enumerate() { out[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes()) }
    out
}
pub fn md5_hex(s: &str) -> String { hex(&md5(s.as_bytes())) }

pub fn sha1(input: &[u8]) -> [u8; 20] {
    let mut h: [u32; 5] = [0x67452301, 0xEFCDAB89, 0x98BADCFE, 0x10325476, 0xC3D2E1F0];
    let mut msg = input.to_vec();
    let bl = (input.len() as u64).wrapping_mul(8);
    msg.push(0x80);
    while msg.len() % 64 != 56 { msg.push(0) }
    msg.extend_from_slice(&bl.to_be_bytes());
    for ch in msg.chunks(64) {
        let mut w = [0u32; 80];
        for i in 0..16 { w[i] = u32::from_be_bytes([ch[i * 4], ch[i * 4 + 1], ch[i * 4 + 2], ch[i * 4 + 3]]) }
        for i in 16..80 { w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1) }
        let (mut a, mut b, mut c, mut d, mut e) = (h[0], h[1], h[2], h[3], h[4]);
        for (i, wi) in w.iter().enumerate() {
            let (f, k) = match i / 20 { 0 => ((b & c) | (!b & d), 0x5A827999), 1 => (b ^ c ^ d, 0x6ED9EBA1), 2 => ((b & c) | (b & d) | (c & d), 0x8F1BBCDC), _ => (b ^ c ^ d, 0xCA62C1D6u32) };
            let t = a.rotate_left(5).wrapping_add(f).wrapping_add(e).wrapping_add(k).wrapping_add(*wi);
            e = d; d = c; c = b.rotate_left(30); b = a; a = t;
        }
        h[0] = h[0].wrapping_add(a); h[1] = h[1].wrapping_add(b); h[2] = h[2].wrapping_add(c); h[3] = h[3].wrapping_add(d); h[4] = h[4].wrapping_add(e);
    }
    let mut out = [0u8; 20];
    for (i, v) in h.iter().enumerate() { out[i * 4..i * 4 + 4].copy_from_slice(&v.to_be_bytes()) }
    out
}

pub fn sha256(input: &[u8]) -> [u8; 32] { sha256_read(input).expect("reading from memory cannot fail") }
/// SHA-256 of everything `r` delivers, read in small pieces (files of any size).
pub fn sha256_read(mut r: impl std::io::Read) -> std::io::Result<[u8; 32]> {
    use std::io::Read;
    const PIECE: usize = 1 << 16; // a multiple of the 64-byte block
    const K: [u32; 64] = [0x428a2f98,0x71374491,0xb5c0fbcf,0xe9b5dba5,0x3956c25b,0x59f111f1,0x923f82a4,0xab1c5ed5,0xd807aa98,0x12835b01,0x243185be,0x550c7dc3,0x72be5d74,0x80deb1fe,0x9bdc06a7,0xc19bf174,0xe49b69c1,0xefbe4786,0x0fc19dc6,0x240ca1cc,0x2de92c6f,0x4a7484aa,0x5cb0a9dc,0x76f988da,0x983e5152,0xa831c66d,0xb00327c8,0xbf597fc7,0xc6e00bf3,0xd5a79147,0x06ca6351,0x14292967,0x27b70a85,0x2e1b2138,0x4d2c6dfc,0x53380d13,0x650a7354,0x766a0abb,0x81c2c92e,0x92722c85,0xa2bfe8a1,0xa81a664b,0xc24b8b70,0xc76c51a3,0xd192e819,0xd6990624,0xf40e3585,0x106aa070,0x19a4c116,0x1e376c08,0x2748774c,0x34b0bcb5,0x391c0cb3,0x4ed8aa4a,0x5b9cca4f,0x682e6ff3,0x748f82ee,0x78a5636f,0x84c87814,0x8cc70208,0x90befffa,0xa4506ceb,0xbef9a3f7,0xc67178f2];
    let mut h: [u32; 8] = [0x6a09e667,0xbb67ae85,0x3c6ef372,0xa54ff53a,0x510e527f,0x9b05688c,0x1f83d9ab,0x5be0cd19];
    let (mut msg, mut len) = (vec![], 0u64);
    loop {
    msg.clear(); let n = r.by_ref().take(PIECE as u64).read_to_end(&mut msg)?; len += n as u64;
    if n < PIECE { msg.push(0x80); while msg.len() % 64 != 56 { msg.push(0) } msg.extend_from_slice(&len.wrapping_mul(8).to_be_bytes()); }
    for ch in msg.chunks(64) {
        let mut w = [0u32; 64];
        for i in 0..16 { w[i] = u32::from_be_bytes([ch[i*4], ch[i*4+1], ch[i*4+2], ch[i*4+3]]) }
        for i in 16..64 { let s0 = w[i-15].rotate_right(7) ^ w[i-15].rotate_right(18) ^ (w[i-15] >> 3); let s1 = w[i-2].rotate_right(17) ^ w[i-2].rotate_right(19) ^ (w[i-2] >> 10); w[i] = w[i-16].wrapping_add(s0).wrapping_add(w[i-7]).wrapping_add(s1); }
        let mut v = h;
        for i in 0..64 {
            let s1 = v[4].rotate_right(6) ^ v[4].rotate_right(11) ^ v[4].rotate_right(25); let chf = (v[4] & v[5]) ^ (!v[4] & v[6]);
            let t1 = v[7].wrapping_add(s1).wrapping_add(chf).wrapping_add(K[i]).wrapping_add(w[i]);
            let s0 = v[0].rotate_right(2) ^ v[0].rotate_right(13) ^ v[0].rotate_right(22); let maj = (v[0] & v[1]) ^ (v[0] & v[2]) ^ (v[1] & v[2]);
            let t2 = s0.wrapping_add(maj);
            v = [t1.wrapping_add(t2), v[0], v[1], v[2], v[3].wrapping_add(t1), v[4], v[5], v[6]];
        }
        for i in 0..8 { h[i] = h[i].wrapping_add(v[i]) }
    }
    if n < PIECE { break }
    }
    let mut out = [0u8; 32]; for (i, x) in h.iter().enumerate() { out[i*4..i*4+4].copy_from_slice(&x.to_be_bytes()) } Ok(out)
}
pub fn hmac_sha256(key: &[u8], msg: &[u8]) -> [u8; 32] {
    let mut k = if key.len() > 64 { sha256(key).to_vec() } else { key.to_vec() }; k.resize(64, 0);
    let mut i: Vec<u8> = k.iter().map(|b| b ^ 0x36).collect(); i.extend_from_slice(msg);
    let mut o: Vec<u8> = k.iter().map(|b| b ^ 0x5c).collect(); o.extend_from_slice(&sha256(&i));
    sha256(&o)
}

const B64: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
pub fn b64(data: &[u8]) -> String {
    let mut s = String::new();
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 { if i <= c.len() { s.push(B64[(n >> (18 - 6 * i) & 63) as usize] as char) } else { s.push('=') } }
    }
    s
}
pub fn b64_decode(s: &str) -> Vec<u8> {
    let mut out = vec![]; let mut buf = 0u32; let mut bits = 0;
    for c in s.bytes() {
        let v = match B64.iter().position(|&x| x == c) { Some(v) => v as u32, None => continue };
        buf = buf << 6 | v; bits += 6;
        if bits >= 8 { bits -= 8; out.push((buf >> bits) as u8); }
    }
    out
}

pub fn url_decode(s: &str) -> String {
    let b = s.as_bytes(); let mut o = vec![]; let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'+' => o.push(b' '),
            // work on bytes: slicing the str here panicked when a multi-byte character followed '%'
            b'%' if i + 2 < b.len() => { let h = |c: u8| (c as char).to_digit(16); match (h(b[i + 1]), h(b[i + 2])) { (Some(x), Some(y)) => { o.push((x * 16 + y) as u8); i += 2 } _ => o.push(b'%') } }
            x => o.push(x),
        }
        i += 1;
    }
    String::from_utf8_lossy(&o).into_owned()
}

/// Levenshtein distance (used for fuzzy plate merging / search)
pub fn lev(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect(); let b: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for i in 1..=a.len() {
        let mut cur = vec![i; b.len() + 1];
        for j in 1..=b.len() { cur[j] = (prev[j] + 1).min(cur[j - 1] + 1).min(prev[j - 1] + (a[i - 1] != b[j - 1]) as usize); }
        prev = cur;
    }
    prev[b.len()]
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn hashes() {
        assert_eq!(md5_hex(""), "d41d8cd98f00b204e9800998ecf8427e");
        assert_eq!(md5_hex("The quick brown fox jumps over the lazy dog"), "9e107d9d372bb6826bd81d3542a419d6");
        assert_eq!(hex(&sha1(b"abc")), "a9993e364706816aba3e25717850c26c9cd0d89d");
        assert_eq!(hex(&sha256(b"abc")), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        // around the size of one piece
        for (n, want) in [(0, "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"), (65535, "6e1bebca6a8229364a162a72ef064826c4cd7457bf54f190ef782bd9deff3e42"), (65536, "bf718b6f653bebc184e1479f1935b8da974d701b893afcf49e701f3e2f9f9c5a"), (65537, "008ffc88d3c96a9f307524eb361e47c5222a887fc45fa0c1fb8d429c5c23b430"), (1_000_000, "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0")] { assert_eq!(hex(&sha256(&vec![b'a'; n])), want, "{n}"); }
        assert_eq!(hex(&hmac_sha256(b"key", b"The quick brown fox jumps over the lazy dog")), "f7bc83f430538424b13298e6aa6fb143ef4d59a14946175997479dbc2d1a3cd8");
        assert_eq!(crc32_update(0, b"123456789"), 0xCBF43926);
        assert_eq!(mask_creds("rtsp://root:p%40ss@10.0.0.5:554/x and http://a@b/ ok"), "rtsp://root:********@10.0.0.5:554/x and http://a@b/ ok");
        assert_eq!(url_password("rtsp://root:BGP@10.0.0.5/x").as_deref(), Some("BGP"));
        assert_eq!(unmask_url("rtsp://root:********@h/x", "pw"), "rtsp://root:pw@h/x");
        assert_eq!(b64(b"hello"), "aGVsbG8="); assert_eq!(b64_decode("aGVsbG8="), b"hello");
    }
    #[test] fn dates() {
        assert_eq!(fmt_time(0), "1970-01-01 00:00:00");
        let t = from_civil(2026, 10, 30, 19, 9, 0); assert_eq!(fmt_time(t), "2026-10-30 19:09:00");
        assert_eq!(civil(t).6, 5); // Friday
        assert_eq!(lev("ABC123", "A8C123"), 1);
    }
}


// ---------------------------------------------------------------- coloured console output
static COLOR: std::sync::OnceLock<bool> = std::sync::OnceLock::new();

/// Turn on ANSI colours for the console. Windows 10+ needs "virtual terminal processing" switched on
/// for the classic console window; Windows Terminal / PowerShell 7 already have it. Respects NO_COLOR
/// and switches colours off when output is redirected to a file.
pub fn console_color() -> bool {
    *COLOR.get_or_init(|| {
        use std::io::IsTerminal;
        if std::env::var_os("NO_COLOR").is_some() || !std::io::stderr().is_terminal() { return false }
        #[cfg(windows)]
        {
            #[link(name = "kernel32")] extern "system" { fn GetStdHandle(n: u32) -> isize; fn GetConsoleMode(h: isize, m: *mut u32) -> i32; fn SetConsoleMode(h: isize, m: u32) -> i32; }
            // STD_OUTPUT_HANDLE = -11, STD_ERROR_HANDLE = -12; ENABLE_VIRTUAL_TERMINAL_PROCESSING = 4
            let mut ok = false;
            for n in [-11i32 as u32, -12i32 as u32] { unsafe { let h = GetStdHandle(n); let mut m = 0u32; if h != 0 && h != -1 && GetConsoleMode(h, &mut m) != 0 { ok |= m & 4 != 0 || SetConsoleMode(h, m | 4) != 0; } } }
            ok
        }
        #[cfg(not(windows))]
        { true }
    })
}

/// "2026-11-03 19:23:10.131 -06:00  INFO cam_1: message", coloured like common Rust services.
pub fn console_line(level: i64, source: &str, msg: &str) -> String {
    // one line per entry: multi-line ffmpeg errors are joined
    let joined: String = msg.lines().map(|l| l.trim()).filter(|l| !l.is_empty()).collect::<Vec<_>>().join(" · ");
    // drop ffmpeg's internal tags like "[tcp @ 0x55d26705a540] "
    let mut clean = String::new(); let mut rest = joined.as_str();
    while let Some(i) = rest.find('[') { match rest[i..].find(']') { Some(j) if rest[i..i + j].contains(" @ 0x") => { clean += &rest[..i]; rest = rest[i + j + 1..].trim_start(); } _ => { clean += &rest[..=i]; rest = &rest[i + 1..]; } } }
    clean += rest;
    let msg = clean.as_str();
    let ms = now_ms();
    let (y, mo, d, h, mi, s, _) = civil(ms / 1000);
    let stamp = format!("{y:04}-{mo:02}-{d:02} {h:02}:{mi:02}:{s:02}.{:03}", ms % 1000);
    let (name, col) = match level { 1 => ("WARN", "33"), 2 => ("ERROR", "31"), 3 => ("ALERT", "35"), _ => ("INFO", "32") };
    if console_color() {
        // message itself: plain for info, tinted for problems so they stand out
        let mcol = match level { 1 => "\x1b[33m", 2 => "\x1b[91m", 3 => "\x1b[95m", _ => "" };
        format!("\x1b[2m{stamp}\x1b[0m \x1b[1;{col}m{name:>5}\x1b[0m \x1b[36m{source}\x1b[0m\x1b[2m:\x1b[0m {mcol}{msg}\x1b[0m")
    } else {
        format!("{stamp} {name:>5} {source}: {msg}")
    }
}

#[cfg(test)]
mod url_tests {
    #[test]
    fn url_decode_odd_input() {
        assert_eq!(super::url_decode("a%20b+c"), "a b c");
        assert_eq!(super::url_decode("100%"), "100%");
        let _ = super::url_decode("x%\u{fffd}\u{fffd}y%4"); // must not panic
    }
}
