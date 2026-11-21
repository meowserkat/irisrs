//! Portability helpers: single-instance lock and a self-contained ffmpeg next to the program.
use crate::state::{ffmpeg_exe, ffmpeg_works, find_ffmpeg};
use crate::util;
use std::fs::File;
use std::path::PathBuf;
use std::process::Command;

/// Hold an exclusive OS lock for the life of the process. A second copy of IrisRS (from any
/// folder, for this user) finds the lock taken and exits. The lock is released automatically by
/// the OS if IrisRS crashes, so a stale lock file never blocks a restart.
pub fn single_instance(port: i64) -> Option<File> {
    let path = std::env::temp_dir().join("irisrs.instance.lock");
    let f = File::options().create(true).truncate(false).write(true).read(true).open(&path).ok()?;
    match f.try_lock() {
        Ok(()) => {
            use std::io::Write;
            let _ = f.set_len(0);
            let _ = writeln!(&f, "pid={} started={} folder={}", std::process::id(), util::fmt_time(util::now()), std::env::current_dir().map(|d| d.display().to_string()).unwrap_or_default());
            Some(f)
        }
        Err(_) => {
            let who = std::fs::read_to_string(&path).unwrap_or_default();
            eprintln!("IrisRS is already running ({}).\nOnly one copy may run at a time. Open http://localhost:{port}/ to use the running copy,\nor close it first.", who.trim());
            std::process::exit(3);
        }
    }
}

/// Make sure ffmpeg is available. Order: configured path, next to irisrs.exe, .\bin, the IrisRS
/// folder, PATH. If none works and `auto` is set (Windows), download a portable copy into the
/// program folder once. Returns the path in use.
pub fn ensure_ffmpeg(configured: &str, auto: bool) -> Result<String, String> {
    let f = find_ffmpeg(configured);
    if ffmpeg_works(&f) { return Ok(f) }
    if !auto { return Err(format!("ffmpeg not found. Put {} next to irisrs (or run: irisrs --install-ffmpeg).", ffmpeg_exe())) }
    install_ffmpeg()
}

/// Download a static ffmpeg build and place ffmpeg(.exe) in the IrisRS folder.
/// Windows: uses curl.exe and tar.exe that ship with Windows 10/11 (no installation needed).
pub fn install_ffmpeg() -> Result<String, String> {
    let dest_dir = install_dir();
    let dest = dest_dir.join(ffmpeg_exe());
    if !cfg!(windows) {
        return Err("Automatic ffmpeg download is available on Windows. On Linux/macOS install ffmpeg with your package manager (apt install ffmpeg / brew install ffmpeg) or place a static ffmpeg binary next to irisrs.".into());
    }
    let work = std::env::temp_dir().join(format!("irisrs-ffmpeg-{}", util::rand_hex(6)));
    std::fs::create_dir_all(&work).map_err(|e| e.to_string())?;
    let zip = work.join("ffmpeg.zip");
    let url = "https://www.gyan.dev/ffmpeg/builds/ffmpeg-release-essentials.zip";
    eprintln!("Downloading portable ffmpeg from {url} (about 100 MB, one time only)…");
    let sys = std::env::var("SystemRoot").unwrap_or("C:\\Windows".into());
    let curl = PathBuf::from(&sys).join("System32").join("curl.exe");
    let tar = PathBuf::from(&sys).join("System32").join("tar.exe");
    let ok = Command::new(if curl.exists() { curl.as_os_str().to_owned() } else { "curl".into() }).args(["-L", "--fail", "--retry", "3", "-o"]).arg(&zip).arg(url).status().map(|s| s.success()).unwrap_or(false);
    if !ok { return Err(format!("download failed. Download {url} manually, open it, and copy bin\\ffmpeg.exe into {}", dest_dir.display())) }
    let ok = Command::new(if tar.exists() { tar.as_os_str().to_owned() } else { "tar".into() }).arg("-xf").arg(&zip).arg("-C").arg(&work).status().map(|s| s.success()).unwrap_or(false);
    if !ok { return Err("could not extract the ffmpeg archive".into()) }
    let mut files = vec![]; util::walk_files(&work, 4, &mut files);
    let src = files.into_iter().find(|p| p.file_name().map(|n| n.eq_ignore_ascii_case("ffmpeg.exe")).unwrap_or(false)).ok_or("ffmpeg.exe not found in archive")?;
    std::fs::copy(&src, &dest).map_err(|e| format!("copy to {}: {e}", dest.display()))?;
    let _ = std::fs::remove_dir_all(&work);
    eprintln!("ffmpeg installed at {}", dest.display());
    Ok(dest.to_string_lossy().to_string())
}

/// Where a downloaded ffmpeg goes: the IrisRS folder (the one with Cargo.toml when running
/// from target\release, otherwise the folder of the executable).
fn install_dir() -> PathBuf {
    let exe = util::exe_dir();
    let root = exe.join("..").join("..");
    if root.join("Cargo.toml").exists() { root } else { exe }
}
