//! Lightweight embedded database: append-only JSON-lines tables held in memory,
//! with compaction. Two-tier like the original: critical records (`*.jsonl`) and
//! replaceable preview images stored separately under `thumbs/`.
use crate::json::Json;
use crate::util;
use std::fs::{self, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::sync::Mutex;

pub struct Table {
    path: PathBuf,
    pub rows: Mutex<Vec<Json>>,
    next_id: Mutex<i64>,
    max_rows: usize,
}

impl Table {
    pub fn open(dir: &PathBuf, name: &str, max_rows: usize) -> Table {
        let path = dir.join(format!("{name}.jsonl"));
        let mut rows = vec![];
        if let Ok(f) = fs::File::open(&path) {
            for line in BufReader::new(f).lines().map_while(Result::ok) {
                if let Ok(v) = Json::parse(&line) {
                    // tombstones / updates: later record with same id replaces earlier
                    let id = v.get("id").i(-1);
                    if v.get("_deleted").b(false) { rows.retain(|r: &Json| r.get("id").i(-2) != id); continue; }
                    if let Some(p) = rows.iter().position(|r: &Json| r.get("id").i(-2) == id) { rows[p] = v } else { rows.push(v) }
                }
            }
        }
        let next = rows.iter().map(|r| r.get("id").i(0)).max().unwrap_or(0) + 1;
        let t = Table { path, rows: Mutex::new(rows), next_id: Mutex::new(next), max_rows };
        t.compact();
        t
    }
    fn append(&self, v: &Json) {
        if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&self.path) { let _ = writeln!(f, "{}", v.dump()); }
    }
    pub fn insert(&self, mut v: Json) -> i64 {
        let id = { let mut n = self.next_id.lock().unwrap(); let id = *n; *n += 1; id };
        v.set("id", id);
        if v.get("time").is_null() { v.set("time", util::now()); }
        self.append(&v);
        let mut rows = self.rows.lock().unwrap();
        rows.push(v);
        if rows.len() > self.max_rows + self.max_rows / 4 { let n = rows.len() - self.max_rows; rows.drain(0..n); drop(rows); self.compact(); }
        id
    }
    pub fn update(&self, id: i64, f: impl FnOnce(&mut Json)) -> Option<Json> {
        let mut rows = self.rows.lock().unwrap();
        let r = rows.iter_mut().find(|r| r.get("id").i(-1) == id)?;
        f(r);
        let c = r.clone(); drop(rows);
        self.append(&c);
        Some(c)
    }
    pub fn delete(&self, id: i64) -> bool {
        let mut rows = self.rows.lock().unwrap();
        let before = rows.len(); rows.retain(|r| r.get("id").i(-1) != id);
        let hit = rows.len() != before; drop(rows);
        if hit { self.append(&Json::obj().with("id", id).with("_deleted", true)); }
        hit
    }
    pub fn get(&self, id: i64) -> Option<Json> { self.rows.lock().unwrap().iter().find(|r| r.get("id").i(-1) == id).cloned() }
    pub fn query(&self, pred: impl Fn(&Json) -> bool, limit: usize) -> Vec<Json> {
        self.rows.lock().unwrap().iter().rev().filter(|r| pred(r)).take(limit).cloned().collect()
    }
    pub fn all(&self) -> Vec<Json> { self.rows.lock().unwrap().clone() }
    pub fn len(&self) -> usize { self.rows.lock().unwrap().len() }
    /// Rewrite the file with only live rows (drops superseded updates / tombstones).
    pub fn compact(&self) {
        let rows = self.rows.lock().unwrap();
        let tmp = self.path.with_extension("tmp");
        if let Ok(mut f) = fs::File::create(&tmp) { for r in rows.iter() { let _ = writeln!(f, "{}", r.dump()); } let _ = fs::rename(&tmp, &self.path); }
    }
}

pub struct Db {
    pub dir: PathBuf,
    pub clips: Table,
    pub alerts: Table,
    pub objects: Table,
    pub plates: Table,       // every plate sighting
    pub known_plates: Table, // unique plates w/ list membership + counters
    pub log: Table,
    pub alarms: Table,
    pub bookmarks: Table,
    pub audit: Table,
    pub cases: Table,
    pub health: Table,
    pub motion: Table,       // per-minute motion activity (archive timeline histogram)
}

impl Db {
    pub fn open(dir: PathBuf) -> Db {
        let _ = fs::create_dir_all(dir.join("thumbs"));
        Db {
            clips: Table::open(&dir, "clips", 200_000),
            alerts: Table::open(&dir, "alerts", 200_000),
            objects: Table::open(&dir, "objects", 500_000),
            plates: Table::open(&dir, "plates", 500_000),
            known_plates: Table::open(&dir, "known_plates", 100_000),
            log: Table::open(&dir, "log", 20_000),
            alarms: Table::open(&dir, "alarms", 100_000),
            bookmarks: Table::open(&dir, "bookmarks", 100_000),
            audit: Table::open(&dir, "audit", 500_000),
            cases: Table::open(&dir, "cases", 20_000),
            health: Table::open(&dir, "health", 50_000),
            motion: Table::open(&dir, "motion", 600_000),
            dir,
        }
    }
    pub fn thumb_path(&self, name: &str) -> PathBuf { self.dir.join("thumbs").join(name) }
    pub fn save_thumb(&self, jpeg: &[u8], prefix: &str) -> String {
        let name = format!("{}_{}_{}.jpg", prefix, util::fmt_file_time(util::now()), util::rand_hex(6));
        let _ = fs::write(self.thumb_path(&name), jpeg);
        name
    }
    pub fn rebuild_report(&self) -> Json {
        Json::obj().with("clips", self.clips.len()).with("alerts", self.alerts.len()).with("objects", self.objects.len())
            .with("plate_sightings", self.plates.len()).with("known_plates", self.known_plates.len()).with("log", self.log.len())
    }
}

/// Global logger writing to stderr and the DB log table.
pub fn log(db: &Db, level: i64, source: &str, msg: &str) {
    let masked = util::mask_creds(msg); let msg = masked.as_str();
    eprintln!("{}", util::console_line(level, source, msg));
    db.log.insert(Json::obj().with("level", level).with("obj", source).with("msg", msg));
}
