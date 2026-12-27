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
    /// lines in the file that are superseded updates or deletions (compacted when this grows)
    stale: std::sync::atomic::AtomicUsize,
    /// a row could not be written (disk full…): the file is behind the rows in memory
    behind: std::sync::atomic::AtomicBool,
}

/// Rows are kept in id order, so a row is found by binary search instead of a full scan.
fn find(rows: &[Json], id: i64) -> Option<usize> {
    match rows.binary_search_by_key(&id, |r| r.get("id").i(-1)) { Ok(i) => Some(i), Err(_) => rows.iter().position(|r| r.get("id").i(-1) == id) }
}

/// Starting with an empty table would reuse row numbers and later overwrite the real rows: stop instead.
fn cannot_read(path: &std::path::Path, e: std::io::Error) -> ! {
    eprintln!("ERROR: cannot read {}: {e}\nThe file was left unchanged. Fix the problem and start IrisRS again.", path.display());
    std::process::exit(2);
}

impl Table {
    pub fn open(dir: &PathBuf, name: &str, max_rows: usize) -> Table {
        let path = dir.join(format!("{name}.jsonl"));
        // id -> latest version of the row; later lines (updates, deletions) replace earlier ones.
        // (a map keeps loading fast: scanning the list for every line took minutes on big tables)
        let mut by_id: std::collections::HashMap<i64, Json> = std::collections::HashMap::new();
        let (mut lines, mut bad) = (0usize, 0usize);
        match fs::File::open(&path) {
            Ok(f) => for line in BufReader::new(f).split(b'\n') {
                let line = line.unwrap_or_else(|e| cannot_read(&path, e));
                let text = String::from_utf8_lossy(&line);
                if text.trim().is_empty() { continue }
                // broken characters inside a row that is otherwise fine: keep the row
                if matches!(text, std::borrow::Cow::Owned(_)) { bad += 1; }
                if let Ok(v) = Json::parse(&text) {
                    lines += 1;
                    let id = v.get("id").i(-1);
                    if v.get("_deleted").b(false) { by_id.remove(&id); } else { by_id.insert(id, v); }
                } else if matches!(text, std::borrow::Cow::Borrowed(_)) { bad += 1; }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => cannot_read(&path, e),
        }
        // damaged lines (e.g. after a power cut): keep a copy of the file before it is rewritten without them
        let copied = bad == 0 || {
            let copy = dir.join(format!("{name}.jsonl.broken-{}", util::fmt_file_time(util::now())));
            let r = fs::copy(&path, &copy);
            eprintln!("{}", util::console_line(2, "database", &format!("{}: {bad} damaged line(s), everything else was loaded; {}", path.display(), match &r { Ok(_) => format!("copy of the damaged file: {}", copy.display()), Err(e) => format!("could not copy the damaged file: {e}") })));
            r.is_ok()
        };
        let mut rows: Vec<Json> = by_id.into_values().collect();
        rows.sort_by_key(|r| r.get("id").i(-1));
        if rows.len() > max_rows { let n = rows.len() - max_rows; rows.drain(0..n); }
        let next = rows.iter().map(|r| r.get("id").i(0)).max().unwrap_or(0) + 1;
        let rewrite = copied && (bad > 0 || lines != rows.len());
        let t = Table { path, rows: Mutex::new(rows), next_id: Mutex::new(next), max_rows, stale: std::sync::atomic::AtomicUsize::new(0), behind: false.into() };
        if rewrite { t.compact(); }
        t
    }
    /// Call it while holding the rows lock, so the file gets the changes in the order they were made.
    fn append(&self, v: &Json) {
        let r = OpenOptions::new().create(true).append(true).open(&self.path).and_then(|mut f| f.write_all(format!("{}\n", v.dump()).as_bytes()));
        if r.is_err() { self.behind.store(true, std::sync::atomic::Ordering::Relaxed); }
    }
    /// After failed writes: write the whole table again. None = nothing was missing.
    fn catch_up(&self) -> Option<std::io::Result<()>> { self.behind.load(std::sync::atomic::Ordering::Relaxed).then(|| self.rewrite()) }
    /// One more superseded line in the file; rewrite the file once they outnumber the live rows.
    fn bump_stale(&self, live: usize) {
        let n = self.stale.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
        if n > live.max(10_000) { self.compact(); }
    }
    pub fn insert(&self, mut v: Json) -> i64 {
        let mut rows = self.rows.lock().unwrap();
        // the id is taken while holding the rows lock so rows stay in id order
        let id = { let mut n = self.next_id.lock().unwrap(); let id = *n; *n += 1; id };
        v.set("id", id);
        if v.get("time").is_null() { v.set("time", util::now()); }
        self.append(&v);
        rows.push(v);
        if rows.len() > self.max_rows + self.max_rows / 4 { let n = rows.len() - self.max_rows; rows.drain(0..n); drop(rows); self.compact(); }
        id
    }
    pub fn update(&self, id: i64, f: impl FnOnce(&mut Json)) -> Option<Json> {
        let mut rows = self.rows.lock().unwrap();
        let i = find(&rows, id)?;
        f(&mut rows[i]);
        let c = rows[i].clone(); let live = rows.len();
        self.append(&c); drop(rows);
        self.bump_stale(live);
        Some(c)
    }
    pub fn delete(&self, id: i64) -> bool {
        let mut rows = self.rows.lock().unwrap();
        let hit = match find(&rows, id) { Some(i) => { rows.remove(i); true } None => false };
        let live = rows.len();
        if hit { self.append(&Json::obj().with("id", id).with("_deleted", true)); }
        drop(rows);
        if hit { self.bump_stale(live); }
        hit
    }
    pub fn get(&self, id: i64) -> Option<Json> { let rows = self.rows.lock().unwrap(); find(&rows, id).map(|i| rows[i].clone()) }
    pub fn query(&self, pred: impl Fn(&Json) -> bool, limit: usize) -> Vec<Json> {
        self.rows.lock().unwrap().iter().rev().filter(|r| pred(r)).take(limit).cloned().collect()
    }
    pub fn all(&self) -> Vec<Json> { self.rows.lock().unwrap().clone() }
    pub fn len(&self) -> usize { self.rows.lock().unwrap().len() }
    /// Rewrite the file with only live rows (drops superseded updates / tombstones).
    pub fn compact(&self) { let _ = self.rewrite(); }
    fn rewrite(&self) -> std::io::Result<()> {
        let rows = self.rows.lock().unwrap();
        let tmp = self.path.with_extension("tmp");
        let r = fs::File::create(&tmp).and_then(|f| {
            let mut w = std::io::BufWriter::new(f);
            for r in rows.iter() { writeln!(w, "{}", r.dump())?; }
            w.into_inner().map_err(|e| e.into_error())?.sync_all()
        }).and_then(|_| fs::rename(&tmp, &self.path));
        if r.is_ok() { self.stale.store(0, std::sync::atomic::Ordering::Relaxed); self.behind.store(false, std::sync::atomic::Ordering::Relaxed); }
        else { let _ = fs::remove_file(&tmp); }
        r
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
            // storage clean-up removes old clips; dropping rows here would forget which files are protected
            clips: Table::open(&dir, "clips", 5_000_000),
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
    /// Tables with rows that could not be saved: try again, and say how it went.
    pub fn catch_up(&self) -> Vec<(&'static str, std::io::Result<()>)> {
        [("clips", &self.clips), ("alerts", &self.alerts), ("objects", &self.objects), ("plates", &self.plates), ("known_plates", &self.known_plates), ("log", &self.log), ("alarms", &self.alarms),
            ("bookmarks", &self.bookmarks), ("audit", &self.audit), ("cases", &self.cases), ("health", &self.health), ("motion", &self.motion)].into_iter().filter_map(|(n, t)| t.catch_up().map(|r| (n, r))).collect()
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
    let t = util::now_ms();
    db.log.insert(Json::obj().with("time", t / 1000).with("ms", t % 1000).with("level", level).with("obj", source).with("msg", msg));
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reload_keeps_latest_versions_and_order() {
        let dir = std::env::temp_dir().join(format!("irisrs_dbtest_{}", util::rand_hex(6)));
        let _ = fs::create_dir_all(&dir);
        {
            let t = Table::open(&dir, "t", 100);
            for i in 0..5 { t.insert(Json::obj().with("n", i)); }
            t.update(2, |r| { r.set("n", 20); });
            t.delete(4);
            assert_eq!(t.get(2).unwrap().get("n").i(0), 20);
            assert!(t.get(4).is_none());
        }
        let t = Table::open(&dir, "t", 100);
        assert_eq!(t.len(), 4);
        assert_eq!(t.get(2).unwrap().get("n").i(0), 20);
        assert!(t.get(4).is_none());
        assert_eq!(t.insert(Json::obj()), 6);
        let ids: Vec<i64> = t.all().iter().map(|r| r.get("id").i(0)).collect();
        assert_eq!(ids, vec![1, 2, 3, 5, 6]);
        // the file was compacted on load: one line per live row (+1 for the insert after)
        assert_eq!(fs::read_to_string(dir.join("t.jsonl")).unwrap().lines().count(), 5);
        let _ = fs::remove_dir_all(&dir);
    }
    #[test]
    fn damaged_lines_lose_only_themselves() {
        let dir = std::env::temp_dir().join(format!("irisrs_dbtest_{}", util::rand_hex(6)));
        let _ = fs::create_dir_all(&dir);
        let raw = b"{\"id\":1}\n{\"id\":2,\"n\":\"H\xc3{\"id\":3}\n{\"id\":4,\"n\":\"caf\xe9\"}\n{\"id\":5}\n{\"id\":6,\"n".to_vec();
        fs::write(dir.join("t.jsonl"), &raw).unwrap();
        let t = Table::open(&dir, "t", 100);
        assert_eq!(t.all().iter().map(|r| r.get("id").i(0)).collect::<Vec<_>>(), vec![1, 4, 5]);
        t.insert(Json::obj()); // must not end up on the half-written last line
        assert_eq!(Table::open(&dir, "t", 100).len(), 4);
        let copies: Vec<_> = fs::read_dir(&dir).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().contains(".broken-")).collect();
        assert_eq!(copies.len(), 1);
        assert_eq!(fs::read(copies[0].path()).unwrap(), raw);
        let _ = fs::remove_dir_all(&dir);
    }
    #[test]
    fn last_change_wins_after_a_restart() {
        let dir = std::env::temp_dir().join(format!("irisrs_dbtest_{}", util::rand_hex(6)));
        let _ = fs::create_dir_all(&dir);
        for _ in 0..20 {
            let t = Table::open(&dir, "t", 100);
            let id = t.insert(Json::obj().with("n", 0));
            std::thread::scope(|s| for _ in 0..8 { s.spawn(|| for _ in 0..10 { t.update(id, |r| { r.set("n", r.get("n").i(0) + 1); }); }); });
            assert_eq!(Table::open(&dir, "t", 100).get(id).unwrap().get("n").i(0), 80);
        }
        let _ = fs::remove_dir_all(&dir);
    }
    #[test]
    fn rows_that_could_not_be_written_are_saved_later() {
        let dir = std::env::temp_dir().join(format!("irisrs_dbtest_{}", util::rand_hex(6)));
        let _ = fs::create_dir_all(&dir);
        let t = Table::open(&dir, "t", 100);
        fs::create_dir(dir.join("t.jsonl")).unwrap(); // a folder in the way: writing fails
        t.insert(Json::obj());
        assert!(t.catch_up().unwrap().is_err());
        fs::remove_dir(dir.join("t.jsonl")).unwrap();
        assert!(t.catch_up().unwrap().is_ok());
        assert!(t.catch_up().is_none());
        assert_eq!(Table::open(&dir, "t", 100).len(), 1);
        let _ = fs::remove_dir_all(&dir);
    }
    #[test]
    fn protected_clip_outlives_many_newer_ones() {
        let dir = std::env::temp_dir().join(format!("irisrs_dbtest_{}", util::rand_hex(6)));
        let _ = fs::create_dir_all(&dir);
        let mut s = String::from("{\"id\":1,\"protected\":true}\n");
        for i in 2..=250_100 { s += &format!("{{\"id\":{i}}}\n"); }
        fs::write(dir.join("clips.jsonl"), s).unwrap();
        assert!(Db::open(dir.clone()).clips.get(1).is_some());
        let _ = fs::remove_dir_all(&dir);
    }
}
