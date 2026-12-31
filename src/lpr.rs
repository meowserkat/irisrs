//! License plate tracking: de-duplication, fuzzy merging of OCR variants, sighting log
//! (plate, time, camera, make/model/color), and plate lists (myplates / badplates / custom).
use crate::ai::PlateRead;
use crate::json::Json;
use crate::state::App;
use crate::util;

pub fn normalize(p: &str) -> String { p.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_uppercase() }

/// Record one plate read. Returns (sighting json, is_new_sighting).
pub fn record(app: &App, cam: &str, r: &PlateRead, jpeg: Option<&[u8]>, alert_id: i64) -> (Json, bool) {
    let cfg = app.cfg().get("lpr").clone();
    let plate = normalize(&r.plate);
    let dedupe = cfg.get("dedupe_seconds").i(60);
    let fuzzy = cfg.get("fuzzy_merge").i(1) as usize;
    let now = util::now();

    // match to a known plate (exact first, then fuzzy)
    let known = app.db.known_plates.all();
    let kp = known.iter().find(|k| k.get("plate").s("") == plate)
        .or_else(|| if fuzzy > 0 && plate.len() >= 5 { known.iter().filter(|k| k.get("plate").s("").len() == plate.len()).find(|k| util::lev(&k.get("plate").s(""), &plate) <= fuzzy) } else { None })
        .cloned();
    let canonical = kp.as_ref().map(|k| k.get("plate").s(&plate)).unwrap_or(plate.clone());

    // de-duplicate: same plate on the same camera within the window just refines the existing sighting
    let recent = app.db.plates.query(|s| s.get("camera").str() == Some(cam) && s.get("plate").s("") == canonical && now - s.get("last_seen").i(0) <= dedupe, 1);
    let thumb = if cfg.get("save_images").b(true) { jpeg.map(|j| app.db.save_thumb(j, &format!("plate_{canonical}"))) } else { None };
    let sighting = if let Some(s) = recent.first() {
        let better = r.confidence > s.get("confidence").f(0.0);
        let s2 = app.db.plates.update(s.get("id").i(0), |x| {
            x.set("last_seen", now); x.set("reads", x.get("reads").i(1) + 1);
            if better { x.set("confidence", r.confidence); if let Some(t) = &thumb { x.set("image", t.as_str()); } }
            for (k, v) in [("make", &r.make), ("model", &r.model), ("color", &r.color), ("vehicle", &r.vehicle_type), ("region", &r.region)] {
                if x.get(k).s("").is_empty() && !v.is_empty() { x.set(k, v.as_str()); }
            }
        }).unwrap();
        return (s2, false);
    } else {
        Json::obj().with("plate", canonical.as_str()).with("raw", r.plate.as_str()).with("camera", cam).with("time", now).with("last_seen", now)
            .with("confidence", r.confidence).with("region", r.region.as_str()).with("vehicle", r.vehicle_type.as_str())
            .with("make", r.make.as_str()).with("model", r.model.as_str()).with("color", r.color.as_str()).with("reads", 1)
            .with("image", thumb.clone()).with("alert", alert_id).with("bbox", r.bbox.to_vec())
    };
    let id = app.db.plates.insert(sighting.clone());
    let mut sighting = sighting; sighting.set("id", id);

    // known plates table: counters, last seen, auto-add as "new"
    match kp {
        Some(k) => { app.db.known_plates.update(k.get("id").i(0), |x| {
            x.set("count", x.get("count").i(0) + 1); x.set("last_seen", now); x.set("last_camera", cam);
            if let Some(t) = &thumb { x.set("image", t.as_str()); }
            for (kk, v) in [("make", &r.make), ("model", &r.model), ("color", &r.color)] { if x.get(kk).s("").is_empty() && !v.is_empty() { x.set(kk, v.as_str()); } }
        }); }
        None => { app.db.known_plates.insert(Json::obj().with("plate", canonical.as_str()).with("list", "new").with("name", "").with("notes", "")
            .with("count", 1).with("first_seen", now).with("last_seen", now).with("last_camera", cam)
            .with("make", r.make.as_str()).with("model", r.model.as_str()).with("color", r.color.as_str()).with("image", thumb)); }
    }
    let list = list_of(app, &canonical);
    sighting.set("list", list.as_str());
    (sighting, true)
}

pub fn list_of(app: &App, plate: &str) -> String {
    app.db.known_plates.query(|k| k.get("plate").s("") == plate, 1).first().map(|k| k.get("list").s("new")).unwrap_or("new".into())
}

/// Query plate sightings with optional filters.
pub fn search(app: &App, q: &Json) -> Vec<Json> {
    if q.get("plate").s("").chars().count() > 64 { return vec![] } // no plate is that long, and comparing it with every row takes long
    let plate = normalize(&q.get("plate").s(""));
    let fuzzy = q.get("fuzzy").i(1) as usize;
    let cam = q.get("camera").s("");
    let (start, end) = (q.get("start").i(0), q.get("end").i(i64::MAX));
    let list = q.get("list").s("");
    let color = q.get("color").s("").to_lowercase(); let make = q.get("make").s("").to_lowercase();
    let wildcard = plate.contains('*') || q.get("plate").s("").contains('*');
    let pat = q.get("plate").s("").to_uppercase();
    app.db.plates.query(|s| {
        let p = s.get("plate").s("");
        (plate.is_empty() || if wildcard { glob(&pat, &p) } else { p.contains(&plate) || (plate.len() >= 4 && util::lev(&p, &plate) <= fuzzy) })
            && (cam.is_empty() || s.get("camera").s("") == cam)
            && s.get("time").i(0) >= start && s.get("time").i(0) <= end
            && (color.is_empty() || s.get("color").s("").to_lowercase() == color)
            && (make.is_empty() || s.get("make").s("").to_lowercase().contains(&make))
            && (list.is_empty() || list_of(app, &p) == list)
    }, q.get("limit").i(500) as usize).into_iter().map(|mut s| { let l = list_of(app, &s.get("plate").s("")); s.set("list", l); s }).collect()
}

pub fn glob(pat: &str, s: &str) -> bool {
    let (p, s): (Vec<char>, Vec<char>) = (pat.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '*' || *c == '?').collect(), s.chars().collect());
    // after a mismatch, let the last * take one more character (no recursion: a long pattern must not crash or hang)
    let (mut i, mut j, mut star) = (0, 0, None);
    while j < s.len() {
        if p.get(i) == Some(&'*') { star = Some((i, j)); i += 1; }
        else if p.get(i) == Some(&'?') || p.get(i) == Some(&s[j]) { i += 1; j += 1; }
        else if let Some((pi, sj)) = star { star = Some((pi, sj + 1)); i = pi + 1; j = sj + 1; }
        else { return false }
    }
    p[i..].iter().all(|c| *c == '*')
}

#[cfg(test)]
mod tests { use super::*; #[test] fn g() { assert!(glob("AB*3", "ABC123")); assert!(!glob("AB?3", "ABC123"));
    for (p, s, r) in [("", "", true), ("*", "", true), ("?", "", false), ("AB", "ABC", false), ("ABC", "AB", false), ("*C*3", "ABC123", true), ("*12", "A1212", true), ("A*1?3*", "ABC123", true), ("*4*", "ABC123", false)] { assert_eq!(glob(p, s), r, "{p} {s}"); }
    assert!(!glob(&("*".repeat(1_000_000) + "X"), "ABC123")); assert!(!glob(&("*A".repeat(30) + "X"), &"A".repeat(60)));
    assert_eq!(normalize("ab-c 123"), "ABC123"); } }
