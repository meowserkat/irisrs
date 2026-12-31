//! Natural-language search over detected objects, plates and alerts.
//!
//! Examples: "red truck in the driveway yesterday", "person with a dog last night",
//! "white Toyota after 5pm", "plate ABC*12", "packages this week", "animals on backyard cam".
use crate::json::Json;
use crate::state::App;
use crate::util;

/// Phrase/synonym -> canonical labels
const SYN: &[(&str, &[&str])] = &[
    ("people", &["person"]), ("person", &["person"]), ("persons", &["person"]), ("human", &["person"]), ("humans", &["person"]), ("man", &["person"]), ("men", &["person"]),
    ("woman", &["person"]), ("women", &["person"]), ("kid", &["person"]), ("kids", &["person"]), ("child", &["person"]), ("children", &["person"]), ("someone", &["person"]),
    ("somebody", &["person"]), ("intruder", &["person"]), ("visitor", &["person"]), ("pedestrian", &["person"]), ("delivery", &["person", "package", "truck", "van"]), ("mailman", &["person"]), ("courier", &["person"]),
    ("car", &["car"]), ("cars", &["car"]), ("sedan", &["car"]), ("coupe", &["car"]), ("automobile", &["car"]), ("vehicle", &["car", "truck", "bus", "motorcycle", "van", "suv", "pickup"]),
    ("vehicles", &["car", "truck", "bus", "motorcycle", "van", "suv", "pickup"]), ("truck", &["truck", "pickup"]), ("trucks", &["truck", "pickup"]), ("pickup", &["pickup", "truck"]),
    ("lorry", &["truck"]), ("semi", &["truck"]), ("van", &["van", "truck", "car"]), ("vans", &["van"]), ("suv", &["suv", "car"]), ("suvs", &["suv", "car"]), ("bus", &["bus"]),
    ("motorcycle", &["motorcycle"]), ("motorbike", &["motorcycle"]), ("scooter", &["motorcycle"]), ("bike", &["bicycle", "motorcycle"]), ("bicycle", &["bicycle"]), ("cyclist", &["bicycle", "person"]),
    ("boat", &["boat"]), ("dog", &["dog"]), ("dogs", &["dog"]), ("puppy", &["dog"]), ("cat", &["cat"]), ("cats", &["cat"]), ("kitten", &["cat"]), ("bird", &["bird"]), ("birds", &["bird"]),
    ("animal", &["animal", "dog", "cat", "bird", "horse", "sheep", "cow", "bear", "deer", "raccoon", "fox", "squirrel", "rabbit", "coyote"]),
    ("animals", &["animal", "dog", "cat", "bird", "horse", "sheep", "cow", "bear", "deer", "raccoon", "fox", "squirrel", "rabbit", "coyote"]),
    ("pet", &["dog", "cat", "animal"]), ("pets", &["dog", "cat", "animal"]),
    ("wildlife", &["bird", "bear", "deer", "raccoon", "fox", "squirrel", "rabbit", "coyote"]), ("deer", &["deer"]), ("raccoon", &["raccoon"]), ("fox", &["fox"]), ("bear", &["bear"]),
    ("horse", &["horse"]), ("cow", &["cow"]), ("package", &["package", "suitcase", "handbag", "backpack"]), ("packages", &["package", "suitcase", "handbag", "backpack"]),
    ("parcel", &["package", "suitcase"]), ("box", &["package", "suitcase"]), ("bag", &["backpack", "handbag", "suitcase"]), ("backpack", &["backpack"]), ("suitcase", &["suitcase"]),
    ("umbrella", &["umbrella"]), ("plate", &["licenseplate"]), ("plates", &["licenseplate"]), ("license", &["licenseplate"]), ("face", &["face"]), ("faces", &["face"]),
    ("phone", &["cell phone"]), ("skateboard", &["skateboard"]), ("ball", &["sports ball"]), ("chair", &["chair"]), ("bench", &["bench"]),
];
const COLORS: &[(&str, &str)] = &[("red", "red"), ("maroon", "red"), ("orange", "orange"), ("yellow", "yellow"), ("gold", "yellow"), ("green", "green"), ("blue", "blue"), ("navy", "blue"),
    ("teal", "teal"), ("purple", "purple"), ("pink", "pink"), ("brown", "brown"), ("tan", "brown"), ("beige", "brown"), ("black", "black"), ("dark", "black"), ("white", "white"),
    ("silver", "silver"), ("grey", "gray"), ("gray", "gray")];
pub const MAKES: &[&str] = &["toyota", "honda", "ford", "chevrolet", "chevy", "nissan", "jeep", "dodge", "ram", "gmc", "subaru", "hyundai", "kia", "mazda", "volkswagen", "vw", "bmw", "mercedes", "audi", "lexus", "tesla", "acura", "infiniti", "cadillac", "buick", "lincoln", "chrysler", "volvo", "porsche", "mitsubishi", "mini", "jaguar", "land rover", "rivian", "fiat", "genesis"];
const STOP: &[&str] = &["a", "an", "the", "with", "and", "or", "in", "on", "at", "of", "from", "show", "me", "find", "all", "any", "near", "by", "camera", "cam", "seen", "was", "were", "there", "that", "who", "which", "is", "are", "for", "my", "to", "clips", "alerts", "video", "videos", "between", "during"];

#[derive(Debug, Default)]
pub struct Query {
    pub groups: Vec<Vec<String>>, // each group is OR of labels; groups are AND ("person with dog")
    pub colors: Vec<String>, pub cameras: Vec<String>, pub makes: Vec<String>, pub plate: String,
    pub start: i64, pub end: i64, pub hour_from: Option<u32>, pub hour_to: Option<u32>, pub unmatched: Vec<String>,
}

pub fn parse(app: &App, text: &str, now: i64) -> Query {
    let mut q = Query { end: i64::MAX, ..Default::default() };
    let cams: Vec<(String, String)> = app.cfg().get("cameras").arr().iter().map(|c| (c.get("short").s("").to_lowercase(), c.get("name").s("").to_lowercase())).collect();
    let lower = text.to_lowercase();
    // camera names (multi-word) first
    for (s, n) in &cams {
        if (!n.is_empty() && lower.contains(n.as_str())) || lower.split(|c: char| !c.is_alphanumeric()).any(|w| w == s) { q.cameras.push(s.clone()); }
    }
    let toks: Vec<String> = text.split(|c: char| c.is_whitespace() || c == ',').filter(|s| !s.is_empty()).map(|s| s.to_string()).collect();
    let low: Vec<String> = toks.iter().map(|t| t.to_lowercase().trim_matches(|c: char| !c.is_alphanumeric() && c != '*' && c != '?').to_string()).collect();
    let day = 86400; let sod = util::start_of_day(now);
    let mut i = 0;
    while i < low.len() {
        let w = low[i].as_str(); let next = low.get(i + 1).map(|s| s.as_str()).unwrap_or("");
        let mut used = 1;
        match w {
            "today" => { q.start = sod; }
            "yesterday" => { q.start = sod - day; q.end = sod; }
            "tonight" => { q.start = sod + 18 * 3600; }
            "morning" => { q.hour_from = Some(5); q.hour_to = Some(12); if low.get(i.wrapping_sub(1)).map(|s| s == "this").unwrap_or(false) { q.start = sod } }
            "afternoon" => { q.hour_from = Some(12); q.hour_to = Some(17); }
            "evening" => { q.hour_from = Some(17); q.hour_to = Some(22); }
            "night" | "overnight" => { q.hour_from = Some(21); q.hour_to = Some(6); if low.get(i.wrapping_sub(1)).map(|s| s == "last").unwrap_or(false) { q.start = sod - 3 * 3600; q.end = sod + 7 * 3600; q.hour_from = None; q.hour_to = None; } }
            "week" if i > 0 && (low[i - 1] == "this" || low[i - 1] == "last" || low[i - 1] == "past") => { q.start = now - 7 * day; }
            "month" if i > 0 && (low[i - 1] == "this" || low[i - 1] == "last" || low[i - 1] == "past") => { q.start = now - 30 * day; }
            "last" | "past" if next.parse::<i64>().is_ok() => {
                let n: i64 = next.parse().unwrap(); let unit = low.get(i + 2).map(|s| s.as_str()).unwrap_or("hours");
                let secs = if unit.starts_with("min") { 60 } else if unit.starts_with("day") { day } else if unit.starts_with("week") { 7 * day } else { 3600 };
                q.start = now - n * secs; used = 3;
            }
            "last" | "past" if next == "hour" => { q.start = now - 3600; used = 2; }
            "after" | "since" | "before" | "until" if parse_hour(next).is_some() => {
                let h = parse_hour(next).unwrap(); if w == "after" || w == "since" { q.hour_from = Some(h) } else { q.hour_to = Some(h) } used = 2;
            }
            "sunday" | "monday" | "tuesday" | "wednesday" | "thursday" | "friday" | "saturday" => {
                let target = ["sunday", "monday", "tuesday", "wednesday", "thursday", "friday", "saturday"].iter().position(|d| *d == w).unwrap() as i64;
                let today = util::civil(now).6 as i64; let back = (today - target).rem_euclid(7);
                q.start = sod - back * day; q.end = q.start + day;
            }
            "plate" | "tag" | "license" if !next.is_empty() && next.chars().any(|c| c.is_ascii_digit() || c == '*') => { q.plate = toks[i + 1].to_uppercase(); used = 2; }
            _ => {
                if let Some((_, c)) = COLORS.iter().find(|(n, _)| *n == w) { if !q.colors.contains(&c.to_string()) { q.colors.push(c.to_string()) } }
                else if let Some((_, l)) = SYN.iter().find(|(n, _)| *n == w) { q.groups.push(l.iter().map(|s| s.to_string()).collect()); }
                else if crate::ai::LABELS.contains(&w) { q.groups.push(vec![w.to_string()]); }
                else if let Some(m) = MAKES.iter().find(|m| **m == w) { q.makes.push(match *m { "chevy" => "chevrolet", "vw" => "volkswagen", x => x }.to_string()); }
                else if w.len() >= 4 && w.chars().any(|c| c.is_ascii_digit()) && w.chars().any(|c| c.is_ascii_alphabetic() || c == '*') && parse_hour(w).is_none() { q.plate = toks[i].to_uppercase(); }
                else if cams.iter().any(|(s, n)| s == w || n.split_whitespace().any(|x| x == w)) || STOP.contains(&w) || w.is_empty() || ["this", "last", "past", "hours", "days", "ago"].contains(&w) {}
                else if !w.ends_with('s') || SYN.iter().all(|(n, _)| *n != &w[..w.len() - 1]) { q.unmatched.push(w.to_string()) }
                else if let Some((_, l)) = SYN.iter().find(|(n, _)| *n == &w[..w.len() - 1]) { q.groups.push(l.iter().map(|s| s.to_string()).collect()); }
            }
        }
        i += used;
    }
    q
}

fn parse_hour(s: &str) -> Option<u32> {
    let s = s.to_lowercase(); let pm = s.ends_with("pm"); let am = s.ends_with("am");
    let n = s.trim_end_matches("pm").trim_end_matches("am");
    let h: u32 = n.split(':').next()?.parse().ok()?;
    if !(pm || am || n.contains(':')) { return None }
    Some(if pm && h < 12 { h + 12 } else if am && h == 12 { 0 } else { h }.min(23))
}

fn hour_ok(q: &Query, ts: i64) -> bool {
    let h = util::civil(ts).3;
    match (q.hour_from, q.hour_to) {
        (Some(a), Some(b)) if a > b => h >= a || h < b,
        (Some(a), Some(b)) => h >= a && h < b,
        (Some(a), None) => h >= a, (None, Some(b)) => h < b, _ => true,
    }
}

/// Run a natural-language search. Results are grouped per event (alert) so one hit per moment.
pub fn run(app: &App, text: &str, limit: usize) -> Json {
    let text: String = text.chars().take(200).collect(); // a very long text would keep the tables locked
    let q = parse(app, &text, util::now());
    let mut out: Vec<Json> = vec![];
    let base = |r: &Json| { let t = r.get("time").i(0); t >= q.start && t <= q.end && hour_ok(&q, t) && (q.cameras.is_empty() || q.cameras.contains(&r.get("camera").s("").to_lowercase())) };
    let want_plates = !q.plate.is_empty() || !q.makes.is_empty();
    if want_plates || q.groups.iter().any(|g| g.iter().any(|l| crate::ai::is_vehicle(l) || l == "licenseplate")) {
        for p in app.db.plates.query(|p| base(p)
            && (q.plate.is_empty() || if q.plate.contains('*') || q.plate.contains('?') { crate::lpr::glob(&q.plate, &p.get("plate").s("")) } else { p.get("plate").s("").contains(&crate::lpr::normalize(&q.plate)) || util::lev(&p.get("plate").s(""), &crate::lpr::normalize(&q.plate)) <= 1 })
            && (q.makes.is_empty() || q.makes.iter().any(|m| p.get("make").s("").to_lowercase().contains(m.as_str())))
            && (q.colors.is_empty() || q.colors.contains(&p.get("color").s("").to_lowercase())), limit) {
            out.push(p.clone().with("kind", "plate").with("label", format!("{} {} {} {}", p.get("color").s(""), p.get("make").s(""), p.get("model").s(""), p.get("vehicle").s("")).split_whitespace().collect::<Vec<_>>().join(" ")).with("score", 1.0));
        }
    }
    if !want_plates || !q.groups.is_empty() {
        // group objects by alert id; every label-group must be satisfied within one event
        let objs = app.db.objects.query(|o| base(o), 50_000);
        let mut events: std::collections::BTreeMap<i64, Vec<&Json>> = Default::default();
        for o in &objs { events.entry(o.get("alert").i(-o.get("id").i(0))).or_default().push(o); }
        for (_, os) in events.iter().rev() {
            let mut hits = vec![];
            let ok = q.groups.iter().all(|g| {
                let m: Vec<&&Json> = os.iter().filter(|o| g.contains(&o.get("label").s("")) && (q.colors.is_empty() || q.colors.contains(&o.get("color").s("").to_lowercase()) || o.get("label").s("") != g[0] && q.groups.len() > 1)).collect();
                if let Some(b) = m.iter().max_by(|a, b| a.get("confidence").f(0.0).total_cmp(&b.get("confidence").f(0.0))) { hits.push((**b).clone()); true } else { false }
            });
            if !ok { continue }
            let colors_ok = q.colors.is_empty() || hits.iter().chain(os.iter().copied()).any(|o| q.colors.contains(&o.get("color").s("").to_lowercase()));
            if !colors_ok { continue }
            let first = if hits.is_empty() { os[0].clone() } else { hits[0].clone() };
            let score = hits.iter().map(|h| h.get("confidence").f(0.0)).sum::<f64>() / hits.len().max(1) as f64;
            let labels: Vec<String> = os.iter().map(|o| format!("{}{}", if o.get("color").s("").is_empty() { String::new() } else { format!("{} ", o.get("color").s("")) }, o.get("label").s(""))).collect::<std::collections::BTreeSet<_>>().into_iter().collect();
            out.push(first.with("kind", "object").with("labels", labels).with("score", score));
            if out.len() >= limit { break }
        }
    }
    out.sort_by(|a, b| b.get("time").i(0).cmp(&a.get("time").i(0)));
    out.truncate(limit);
    // nothing found: say whether anything has ever been labelled, so "0 results" isn't a mystery
    let note = if !out.is_empty() || q.groups.is_empty() { String::new() } else if app.db.objects.query(|_| true, 1).is_empty() {
        "No people, animals or vehicles have been recognised yet. Motion alone doesn't say what moved: turn on AI (CodeProject.AI) for the camera, or let the camera send its own detections (System settings → AI & license plates → Camera detections).".into()
    } else if app.db.objects.query(|o| base(o), 1).is_empty() { "Nothing was recognised on these cameras in this time range.".into() } else { String::new() };
    Json::obj().with("query", text).with("interpreted", Json::obj()
        .with("objects", q.groups.iter().map(|g| g.join("|")).collect::<Vec<_>>()).with("colors", q.colors.clone()).with("cameras", q.cameras.clone())
        .with("makes", q.makes.clone()).with("plate", q.plate.as_str()).with("start", if q.start > 0 { Json::from(util::fmt_time(q.start)) } else { Json::Null })
        .with("end", if q.end < i64::MAX { Json::from(util::fmt_time(q.end)) } else { Json::Null })
        .with("hours", format!("{:?}-{:?}", q.hour_from, q.hour_to)).with("ignored", q.unmatched.clone()))
        .with("results", out).with("note", note.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn hours() { assert_eq!(parse_hour("5pm"), Some(17)); assert_eq!(parse_hour("12am"), Some(0)); assert_eq!(parse_hour("17:30"), Some(17)); assert_eq!(parse_hour("abc"), None); }
}
