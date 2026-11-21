//! Trim / convert / export clips (H.264, H.265 or stream copy), with optional timestamp overlay.
use crate::json::Json;
use crate::state::App;
use crate::util;
use std::process::Command;
use std::sync::Arc;

pub fn export(app: &Arc<App>, clip_id: i64, b: &Json) -> Result<Json, String> {
    let clip = app.db.clips.get(clip_id).ok_or("clip not found")?;
    let src = clip.get("path").s("");
    let start = b.get("start").f(0.0); let dur = b.get("duration").f(0.0);
    let codec = b.get("codec").s("copy"); // copy | h264 | h265
    let file = format!("{}.export.{}.mp4", clip.get("camera").s("cam"), util::fmt_file_time(util::now()));
    let out = app.folder("exports").join(&file);
    let id = app.db.clips.insert(Json::obj().with("camera", clip.get("camera").clone()).with("file", file.as_str()).with("path", out.to_string_lossy().to_string())
        .with("folder", "exports").with("type", "export").with("status", "queued").with("source", clip_id));
    let (app2, overlay) = (app.clone(), b.get("timestamp").b(false));
    std::thread::spawn(move || {
        app2.db.clips.update(id, |c| { c.set("status", "active"); });
        let mut a: Vec<String> = vec!["-hide_banner".into(), "-loglevel".into(), "error".into(), "-y".into()];
        if start > 0.0 { a.extend(["-ss".into(), start.to_string()]); }
        a.extend(["-i".into(), src]);
        if dur > 0.0 { a.extend(["-t".into(), dur.to_string()]); }
        match codec.as_str() {
            "h264" | "h265" => {
                a.extend(["-c:v".into(), if codec == "h265" { "libx265".into() } else { "libx264".into() }, "-preset".into(), "veryfast".into(), "-pix_fmt".into(), "yuv420p".into()]);
                if overlay { a.extend(["-vf".into(), "drawtext=text='%{pts\\:localtime\\:0}':x=10:y=10:fontcolor=white:box=1:boxcolor=black@0.5".into()]); }
                a.extend(["-c:a".into(), "aac".into()]);
            }
            _ => a.extend(["-c".into(), "copy".into()]),
        }
        a.extend(["-movflags".into(), "+faststart".into(), out.to_string_lossy().into()]);
        let r = Command::new(app2.ffmpeg()).args(&a).output();
        let okk = r.as_ref().map(|o| o.status.success()).unwrap_or(false);
        let size = std::fs::metadata(&out).map(|m| m.len()).unwrap_or(0);
        app2.db.clips.update(id, |c| { c.set("status", if okk { "done" } else { "error" }); c.set("size", size); if !okk { c.set("error", r.map(|o| String::from_utf8_lossy(&o.stderr).to_string()).unwrap_or_else(|e| e.to_string())); } });
    });
    Ok(Json::obj().with("id", id).with("status", "queued"))
}
