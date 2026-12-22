//! Motion sensor: background-model frame differencing on a downscaled grayscale
//! image, with zone masks (A–H), sensitivity, minimum object size and make-time.
use crate::json::Json;

pub struct Zone { pub name: String, pub mask: Vec<bool>, /** 4×4 blocks that touch this zone */ blocks: Vec<usize> }

const BS: usize = 4;

pub struct MotionDetector {
    w: usize, h: usize,
    bg: Vec<f32>,
    pub zones: Vec<Zone>,
    sensitivity: f32, // 0..100
    min_pct: f32,
    make_ms: i64,
    motion_since: Option<i64>,
    pub last_level: f32,
    pub last_bbox: Option<(f32, f32, f32, f32)>,
    pub last_zones: String,
    /// changed pixels per 4×4 block of the latest frame (reused between frames)
    block_counts: Vec<u16>,
}

#[allow(dead_code)]
pub struct MotionResult { pub triggered: bool, pub level: f32, pub zones: String, pub bbox: Option<(f32, f32, f32, f32)> }

impl MotionDetector {
    pub fn new(w: usize, h: usize, cfg: &Json) -> Self {
        let mut zones = vec![];
        for z in cfg.get("zones").arr() {
            let mut mask = vec![false; w * h];
            for r in z.get("rects").arr() {
                let a = r.arr(); if a.len() < 4 { continue }
                let (x0, y0) = ((a[0].f(0.0) * w as f64) as usize, (a[1].f(0.0) * h as f64) as usize);
                let (x1, y1) = (((a[0].f(0.0) + a[2].f(1.0)) * w as f64).min(w as f64) as usize, ((a[1].f(0.0) + a[3].f(1.0)) * h as f64).min(h as f64) as usize);
                for y in y0..y1 { for x in x0..x1 { mask[y * w + x] = true } }
            }
            zones.push(Zone { name: z.get("name").s("A"), mask, blocks: vec![] });
        }
        if zones.is_empty() { zones.push(Zone { name: "A".into(), mask: vec![true; w * h], blocks: vec![] }) }
        // which blocks each zone covers is worked out once here, not for every frame
        let (bw, bh) = (w / BS, h / BS);
        for z in zones.iter_mut() {
            z.blocks = (0..bw * bh).filter(|&b| { let (bx, by) = (b % bw, b / bw); (by * BS..(by + 1) * BS).any(|y| (bx * BS..(bx + 1) * BS).any(|x| z.mask[y * w + x])) }).collect();
        }
        MotionDetector {
            w, h, bg: vec![], zones,
            sensitivity: cfg.get("sensitivity").f(60.0) as f32,
            min_pct: cfg.get("min_object_pct").f(1.0) as f32,
            make_ms: cfg.get("make_ms").i(500),
            motion_since: None, last_level: 0.0, last_bbox: None, last_zones: String::new(), block_counts: vec![],
        }
    }

    /// Feed one grayscale frame (w*h bytes). Returns whether motion has persisted past make-time.
    pub fn feed(&mut self, frame: &[u8], t_ms: i64) -> MotionResult {
        let n = self.w * self.h;
        if frame.len() < n { return MotionResult { triggered: false, level: 0.0, zones: String::new(), bbox: None } }
        if self.bg.len() != n { self.bg = frame[..n].iter().map(|&v| v as f32).collect(); }
        // pixel threshold derived from sensitivity: 100 -> 8 levels, 0 -> 80 levels
        let thr = 80.0 - 0.72 * self.sensitivity.clamp(0.0, 100.0);
        let bs = BS; let (bw, bh) = (self.w / bs, self.h / bs);
        self.block_counts.clear(); self.block_counts.resize(bw * bh, 0);
        for i in 0..n {
            let v = frame[i] as f32;
            let changed = (v - self.bg[i]).abs() > thr;
            // slow background adaptation (faster where there is no change)
            let a = if changed { 0.01 } else { 0.08 };
            self.bg[i] += a * (v - self.bg[i]);
            if changed { let (x, y) = (i % self.w / bs, i / self.w / bs); if x < bw && y < bh { self.block_counts[y * bw + x] += 1; } }
        }
        // noise filter: a 4×4 block counts as moving when at least half of its pixels changed
        let mut best = 0.0f32; let mut zones = String::new();
        let (mut minx, mut miny, mut maxx, mut maxy) = (usize::MAX, usize::MAX, 0, 0);
        for z in &self.zones {
            let mut blocks = 0;
            for &b in &z.blocks {
                if self.block_counts[b] as usize * 2 >= bs * bs { blocks += 1; let (bx, by) = (b % bw, b / bw); minx = minx.min(bx); miny = miny.min(by); maxx = maxx.max(bx); maxy = maxy.max(by); }
            }
            let total = z.blocks.len();
            let pct = if total > 0 { blocks as f32 * 100.0 / total as f32 } else { 0.0 };
            if pct >= self.min_pct { zones.push_str(&z.name) }
            best = best.max(pct);
        }
        self.last_level = best;
        let bbox = if maxx >= minx && minx != usize::MAX { Some((minx as f32 / bw as f32, miny as f32 / bh as f32, (maxx - minx + 1) as f32 / bw as f32, (maxy - miny + 1) as f32 / bh as f32)) } else { None };
        self.last_bbox = bbox;
        let moving = !zones.is_empty() && best < 85.0; // >85% is a global light change, ignore
        if moving { self.motion_since.get_or_insert(t_ms); } else { self.motion_since = None }
        let triggered = self.motion_since.map(|s| t_ms - s >= self.make_ms).unwrap_or(false);
        self.last_zones = zones.clone();
        MotionResult { triggered, level: best, zones, bbox }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn detects_moving_square() {
        let cfg = Json::parse(r#"{"sensitivity":60,"min_object_pct":1,"make_ms":0}"#).unwrap();
        let mut m = MotionDetector::new(64, 64, &cfg);
        let blank = vec![20u8; 64 * 64];
        assert!(!m.feed(&blank, 0).triggered);
        let mut f = blank.clone();
        for y in 10..30 { for x in 10..30 { f[y * 64 + x] = 220 } }
        let r = m.feed(&f, 100);
        assert!(r.triggered); assert_eq!(r.zones, "A");
        let b = r.bbox.unwrap(); assert!(b.0 > 0.1 && b.0 < 0.2);
    }
}
