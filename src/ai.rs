//! AI providers: object detection + license plate recognition (ALPR) incl. vehicle make/model/color.
//!
//! Providers:
//!  * `codeproject` / `deepstack` – local CodeProject.AI Server or DeepStack-compatible API
//!    (`/v1/vision/detection`, `/v1/vision/alpr`). Runs fully on-premises.
//!  * `platerecognizer` – Plate Recognizer Snapshot API (cloud or on-prem SDK); returns plate,
//!    region, vehicle type, make/model (MMC) and color.
//!  * `none`
//! When a provider can't supply color, IrisRS estimates the vehicle/object color itself by
//! averaging the detection box (via ffmpeg) and naming it in HSV space.
use crate::json::Json;
use crate::state::App;
use std::path::Path;
use std::process::Command;

#[derive(Clone, Debug, Default)]
pub struct Detection { pub label: String, pub confidence: f64, pub bbox: [f64; 4], pub color: String }

#[derive(Clone, Debug, Default)]
pub struct PlateRead {
    pub plate: String, pub confidence: f64, pub region: String,
    pub vehicle_type: String, pub make: String, pub model: String, pub color: String,
    pub bbox: [f64; 4], pub vehicle_bbox: [f64; 4],
}

#[derive(Default, Debug)]
pub struct AiResult { pub objects: Vec<Detection>, pub plates: Vec<PlateRead>, pub error: String, pub ms: i64 }

/// Canonical labels (COCO-80 + ALPR / face extras), used by the natural-language search.
pub const LABELS: &[&str] = &["person","bicycle","car","motorcycle","airplane","bus","train","truck","boat","traffic light","fire hydrant","stop sign","parking meter","bench","bird","cat","dog","horse","sheep","cow","elephant","bear","zebra","giraffe","backpack","umbrella","handbag","tie","suitcase","frisbee","skis","snowboard","sports ball","kite","baseball bat","baseball glove","skateboard","surfboard","tennis racket","bottle","wine glass","cup","fork","knife","spoon","bowl","banana","apple","sandwich","orange","broccoli","carrot","hot dog","pizza","donut","cake","chair","couch","potted plant","bed","dining table","toilet","tv","laptop","mouse","remote","keyboard","cell phone","microwave","oven","toaster","sink","refrigerator","book","clock","vase","scissors","teddy bear","hair drier","toothbrush","licenseplate","face","package","deer","raccoon","fox","squirrel","rabbit","coyote","van","suv","pickup"];

fn image_size(jpeg: &[u8]) -> (f64, f64) {
    // parse JPEG SOF marker for dimensions
    let mut i = 2;
    while i + 9 < jpeg.len() {
        if jpeg[i] != 0xFF { i += 1; continue }
        let m = jpeg[i + 1];
        let len = ((jpeg[i + 2] as usize) << 8) | jpeg[i + 3] as usize;
        if (0xC0..=0xCF).contains(&m) && m != 0xC4 && m != 0xC8 && m != 0xCC {
            let h = ((jpeg[i + 5] as usize) << 8) | jpeg[i + 6] as usize;
            let w = ((jpeg[i + 7] as usize) << 8) | jpeg[i + 8] as usize;
            return (w as f64, h as f64);
        }
        i += 2 + len;
    }
    (1.0, 1.0)
}

pub fn analyze(app: &App, jpeg_path: &Path, objects: bool, lpr: bool, lpr_whole: bool) -> AiResult {
    let cfg = app.cfg().get("ai").clone();
    let t0 = crate::util::now_ms();
    let mut res = AiResult::default();
    let Ok(jpeg) = std::fs::read(jpeg_path) else { res.error = "no image".into(); return res };
    let (w, h) = image_size(&jpeg);
    let minc = cfg.get("min_confidence").f(0.4);
    let provider = cfg.get("provider").s("none");
    let url = cfg.get("url").s("http://127.0.0.1:32168");
    let token = cfg.get("token").s("");
    match provider.as_str() {
        "codeproject" | "deepstack" => {
            if objects || (lpr && !lpr_whole) {
                let mut r = crate::http::ClientReq::new("POST", "");
                let u = format!("{}/v1/vision/detection", url.trim_end_matches('/'));
                r.url = &u; r.files.push(("image".into(), jpeg_path.into())); r.form.push(("min_confidence".into(), minc.to_string()));
                match app.client.send(r) {
                    Ok((code, b)) => {
                        let j = Json::parse(&String::from_utf8_lossy(&b)).unwrap_or_default();
                        for p in j.get("predictions").arr() {
                            let bb = [p.get("x_min").f(0.0) / w, p.get("y_min").f(0.0) / h, (p.get("x_max").f(0.0) - p.get("x_min").f(0.0)) / w, (p.get("y_max").f(0.0) - p.get("y_min").f(0.0)) / h];
                            res.objects.push(Detection { label: p.get("label").s("?").to_lowercase(), confidence: p.get("confidence").f(0.0), bbox: bb, color: String::new() });
                        }
                        if code >= 400 || j.is_null() || !j.get("success").b(true) { res.error = j.get("error").s(&format!("detection failed (HTTP {code})")) }
                    }
                    Err(e) => res.error = e,
                }
            }
            let has_vehicle = res.objects.iter().any(|o| is_vehicle(&o.label));
            if lpr && (lpr_whole || has_vehicle) {
                let mut r = crate::http::ClientReq::new("POST", "");
                let u = format!("{}/v1/vision/alpr", url.trim_end_matches('/'));
                r.url = &u; r.files.push(("upload".into(), jpeg_path.into())); r.files.push(("image".into(), jpeg_path.into()));
                let sent = app.client.send(r);
                // plates are all that was asked for: a failed request must not look like "no plate"
                if !objects && lpr_whole { match &sent { Err(e) => res.error = e.clone(), Ok((code, _)) if *code >= 400 => res.error = format!("plate reader failed (HTTP {code})"), _ => {} } }
                if let Ok((_, b)) = sent {
                    let j = Json::parse(&String::from_utf8_lossy(&b)).unwrap_or_default();
                    for p in j.get("predictions").arr() {
                        let plate = p.get("plate").str().map(String::from).unwrap_or_else(|| p.get("label").s("").trim_start_matches("Plate:").trim().to_string());
                        if plate.is_empty() { continue }
                        let bb = [p.get("x_min").f(0.0) / w, p.get("y_min").f(0.0) / h, (p.get("x_max").f(0.0) - p.get("x_min").f(0.0)) / w, (p.get("y_max").f(0.0) - p.get("y_min").f(0.0)) / h];
                        // attach to the vehicle that contains the plate
                        let veh = res.objects.iter().filter(|o| is_vehicle(&o.label)).find(|o| contains(&o.bbox, &bb)).cloned();
                        res.plates.push(PlateRead { plate, confidence: p.get("confidence").f(0.0), bbox: bb,
                            vehicle_type: veh.as_ref().map(|v| v.label.clone()).unwrap_or_default(), vehicle_bbox: veh.map(|v| v.bbox).unwrap_or(bb), ..Default::default() });
                    }
                }
            }
        }
        "platerecognizer" => {
            let u = if url.contains("platerecognizer") || url.contains("plate-reader") { url.clone() } else { "https://api.platerecognizer.com/v1/plate-reader/".to_string() };
            let mut r = crate::http::ClientReq::new("POST", &u);
            if !token.is_empty() { r.headers.push(("Authorization".into(), format!("Token {token}"))); }
            r.files.push(("upload".into(), jpeg_path.into()));
            for reg in cfg.get("regions").s("").split(',').filter(|s| !s.trim().is_empty()) { r.form.push(("regions".into(), reg.trim().into())); }
            if cfg.get("mmc").b(true) { r.form.push(("mmc".into(), "true".into())); }
            match app.client.send(r) {
                Ok((code, b)) => {
                    let j = Json::parse(&String::from_utf8_lossy(&b)).unwrap_or_default();
                    if code >= 400 { res.error = format!("plate recognizer HTTP {code}: {}", j.get("detail").s("")) }
                    let bx = |b: &Json| [b.get("xmin").f(0.0) / w, b.get("ymin").f(0.0) / h, (b.get("xmax").f(0.0) - b.get("xmin").f(0.0)) / w, (b.get("ymax").f(0.0) - b.get("ymin").f(0.0)) / h];
                    for p in j.get("results").arr() {
                        let v = p.get("vehicle");
                        let mm = p.get("model_make").arr().first().cloned().unwrap_or_default();
                        let col = p.get("color").arr().first().map(|c| c.get("color").s("")).unwrap_or_default();
                        let vt = v.get("type").s("car").to_lowercase();
                        let pr = PlateRead {
                            plate: p.get("plate").s("").to_uppercase(), confidence: p.get("score").f(0.0), region: p.get("region").get("code").s(""),
                            vehicle_type: vt.clone(), make: mm.get("make").s(""), model: mm.get("model").s(""), color: col,
                            bbox: bx(p.get("box")), vehicle_bbox: if v.get("box").is_null() { bx(p.get("box")) } else { bx(v.get("box")) },
                        };
                        res.objects.push(Detection { label: map_vehicle(&vt), confidence: v.get("score").f(pr.confidence), bbox: pr.vehicle_bbox, color: pr.color.clone() });
                        res.objects.push(Detection { label: "licenseplate".into(), confidence: pr.confidence, bbox: pr.bbox, color: String::new() });
                        res.plates.push(pr);
                    }
                }
                Err(e) => res.error = e,
            }
        }
        _ => {}
    }
    res.objects.retain(|o| o.confidence >= minc);
    // colour estimation fallback
    if cfg.get("vehicle_color_fallback").b(true) {
        let ff = app.ffmpeg();
        for o in res.objects.iter_mut().filter(|o| o.color.is_empty() && (is_vehicle(&o.label) || o.label == "person")).take(6) {
            // for people, sample the torso (upper-middle part of the box)
            let b = if o.label == "person" { [o.bbox[0] + o.bbox[2] * 0.25, o.bbox[1] + o.bbox[3] * 0.2, o.bbox[2] * 0.5, o.bbox[3] * 0.3] } else { [o.bbox[0] + o.bbox[2] * 0.15, o.bbox[1] + o.bbox[3] * 0.25, o.bbox[2] * 0.7, o.bbox[3] * 0.4] };
            if let Some(c) = region_color(&ff, jpeg_path, b) { o.color = c }
        }
        for p in res.plates.iter_mut().filter(|p| p.color.is_empty()) {
            if let Some(o) = res.objects.iter().find(|o| is_vehicle(&o.label) && contains(&o.bbox, &p.bbox) && !o.color.is_empty()) { p.color = o.color.clone() }
            else if let Some(c) = region_color(&ff, jpeg_path, p.vehicle_bbox) { p.color = c }
        }
    }
    res.ms = crate::util::now_ms() - t0;
    res
}

pub fn is_vehicle(l: &str) -> bool { matches!(l, "car" | "truck" | "bus" | "motorcycle" | "van" | "suv" | "pickup" | "vehicle") }
fn map_vehicle(t: &str) -> String { match t { "sedan" | "car" | "big car" => "car".into(), "suv" => "suv".into(), "van" => "van".into(), "pickup truck" | "pickup" => "pickup".into(), "big truck" | "truck" => "truck".into(), "bus" => "bus".into(), "motorcycle" | "motorbike" => "motorcycle".into(), x => x.into() } }
fn contains(outer: &[f64; 4], inner: &[f64; 4]) -> bool {
    let (cx, cy) = (inner[0] + inner[2] / 2.0, inner[1] + inner[3] / 2.0);
    cx >= outer[0] && cx <= outer[0] + outer[2] && cy >= outer[1] && cy <= outer[1] + outer[3]
}

/// Average colour of a normalised region of an image, named.
pub fn region_color(ffmpeg: &str, img: &Path, b: [f64; 4]) -> Option<String> {
    let f = |v: f64| v.clamp(0.0, 1.0);
    let vf = format!("crop=iw*{:.4}:ih*{:.4}:iw*{:.4}:ih*{:.4},scale=8:8,scale=1:1:flags=area", f(b[2]).max(0.01), f(b[3]).max(0.01), f(b[0]), f(b[1]));
    let out = Command::new(ffmpeg).args(["-v", "error", "-i"]).arg(img).args(["-vf", &vf, "-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "rgb24", "pipe:1"]).output().ok()?;
    if out.stdout.len() < 3 { return None }
    Some(color_name(out.stdout[0], out.stdout[1], out.stdout[2]).to_string())
}

pub fn color_name(r: u8, g: u8, b: u8) -> &'static str {
    let (r, g, b) = (r as f64 / 255.0, g as f64 / 255.0, b as f64 / 255.0);
    let mx = r.max(g).max(b); let mn = r.min(g).min(b); let d = mx - mn;
    let v = mx; let s = if mx > 0.0 { d / mx } else { 0.0 };
    if v < 0.18 { return "black" }
    if s < 0.18 { return if v > 0.82 { "white" } else if v > 0.55 { "silver" } else { "gray" } }
    let h = if d == 0.0 { 0.0 } else if mx == r { 60.0 * (((g - b) / d) % 6.0) } else if mx == g { 60.0 * ((b - r) / d + 2.0) } else { 60.0 * ((r - g) / d + 4.0) };
    let h = if h < 0.0 { h + 360.0 } else { h };
    if (h < 40.0) && v < 0.55 && s < 0.7 { return "brown" }
    match h as u32 { 0..=14 | 345..=360 => "red", 15..=40 => "orange", 41..=68 => "yellow", 69..=165 => "green", 166..=200 => if v < 0.5 { "blue" } else { "teal" }, 201..=255 => "blue", 256..=290 => "purple", _ => "pink" }
}

impl Detection { pub fn to_json(&self) -> Json { Json::obj().with("label", &self.label).with("confidence", self.confidence).with("bbox", self.bbox.to_vec()).with("color", &self.color) } }

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn colors() {
        assert_eq!(color_name(200, 20, 20), "red"); assert_eq!(color_name(240, 240, 240), "white");
        assert_eq!(color_name(10, 10, 12), "black"); assert_eq!(color_name(30, 60, 200), "blue"); assert_eq!(color_name(150, 150, 155), "silver");
    }
}
