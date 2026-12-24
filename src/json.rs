//! Minimal, dependency-free JSON value, parser and serializer.
use std::collections::BTreeMap;
use std::fmt::Write;

#[derive(Clone, Debug, PartialEq, Default)]
pub enum Json {
    #[default]
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Arr(Vec<Json>),
    Obj(BTreeMap<String, Json>),
}

impl Json {
    pub fn obj() -> Json { Json::Obj(BTreeMap::new()) }
    pub fn get(&self, k: &str) -> &Json {
        static NULL: Json = Json::Null;
        match self { Json::Obj(m) => m.get(k).unwrap_or(&NULL), _ => &NULL }
    }
    pub fn set(&mut self, k: &str, v: impl Into<Json>) -> &mut Self {
        if !matches!(self, Json::Obj(_)) { *self = Json::obj(); }
        if let Json::Obj(m) = self { m.insert(k.to_string(), v.into()); }
        self
    }
    pub fn with(mut self, k: &str, v: impl Into<Json>) -> Self { self.set(k, v); self }
    pub fn push(&mut self, v: impl Into<Json>) {
        if !matches!(self, Json::Arr(_)) { *self = Json::Arr(vec![]); }
        if let Json::Arr(a) = self { a.push(v.into()); }
    }
    pub fn str(&self) -> Option<&str> { if let Json::Str(s) = self { Some(s) } else { None } }
    pub fn s(&self, def: &str) -> String { self.str().unwrap_or(def).to_string() }
    pub fn num(&self) -> Option<f64> {
        match self { Json::Num(n) => Some(*n), Json::Str(s) => s.parse().ok(), Json::Bool(b) => Some(*b as i32 as f64), _ => None }
    }
    pub fn f(&self, def: f64) -> f64 { self.num().unwrap_or(def) }
    pub fn i(&self, def: i64) -> i64 { self.num().map(|n| n as i64).unwrap_or(def) }
    pub fn b(&self, def: bool) -> bool {
        match self { Json::Bool(b) => *b, Json::Num(n) => *n != 0.0, Json::Str(s) => s == "true" || s == "1", _ => def }
    }
    pub fn arr(&self) -> &[Json] { if let Json::Arr(a) = self { a } else { &[] } }
    pub fn is_null(&self) -> bool { matches!(self, Json::Null) }
    pub fn keys(&self) -> Vec<String> { if let Json::Obj(m) = self { m.keys().cloned().collect() } else { vec![] } }

    /// Parse JSON from files and other servers (up to 200 levels of nesting).
    pub fn parse(s: &str) -> Result<Json, String> { Self::parse_depth(s, 200) }
    /// Parse JSON sent to the web server. The limit is lower than for files, so anything accepted
    /// here and stored inside a database row can always be read back.
    pub fn parse_request(s: &str) -> Result<Json, String> { Self::parse_depth(s, 64) }
    fn parse_depth(s: &str, max: usize) -> Result<Json, String> {
        let mut p = P { b: s.as_bytes(), i: 0, left: max };
        p.ws();
        let v = p.val()?;
        p.ws();
        if p.i != p.b.len() { return Err(format!("trailing data at {}", p.i)); }
        Ok(v)
    }
    pub fn dump(&self) -> String { let mut s = String::new(); self.write(&mut s, None, 0); s }
    pub fn pretty(&self) -> String { let mut s = String::new(); self.write(&mut s, Some(2), 0); s }
    fn write(&self, o: &mut String, ind: Option<usize>, lvl: usize) {
        let nl = |o: &mut String, l: usize| if let Some(n) = ind { o.push('\n'); for _ in 0..n * l { o.push(' ') } };
        match self {
            Json::Null => o.push_str("null"),
            Json::Bool(b) => o.push_str(if *b { "true" } else { "false" }),
            Json::Num(n) => {
                if n.is_finite() { if n.fract() == 0.0 && n.abs() < 1e15 { let _ = write!(o, "{}", *n as i64); } else { let _ = write!(o, "{}", n); } } else { o.push_str("null") }
            }
            Json::Str(s) => esc(o, s),
            Json::Arr(a) => {
                o.push('[');
                for (i, v) in a.iter().enumerate() { if i > 0 { o.push(',') } nl(o, lvl + 1); v.write(o, ind, lvl + 1); }
                if !a.is_empty() { nl(o, lvl) }
                o.push(']');
            }
            Json::Obj(m) => {
                o.push('{');
                for (i, (k, v)) in m.iter().enumerate() {
                    if i > 0 { o.push(',') } nl(o, lvl + 1); esc(o, k); o.push(':'); if ind.is_some() { o.push(' ') } v.write(o, ind, lvl + 1);
                }
                if !m.is_empty() { nl(o, lvl) }
                o.push('}');
            }
        }
    }
}

fn esc(o: &mut String, s: &str) {
    o.push('"');
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""), '\\' => o.push_str("\\\\"), '\n' => o.push_str("\\n"), '\r' => o.push_str("\\r"), '\t' => o.push_str("\\t"),
            c if (c as u32) < 0x20 => { let _ = write!(o, "\\u{:04x}", c as u32); }
            c => o.push(c),
        }
    }
    o.push('"');
}

/// `left`: how many more levels of [ and { may be opened. Each level uses stack space, so without a
/// limit a short text of nothing but brackets would overflow the stack and end the whole program.
struct P<'a> { b: &'a [u8], i: usize, left: usize }
impl<'a> P<'a> {
    fn ws(&mut self) { while self.i < self.b.len() && (self.b[self.i] as char).is_ascii_whitespace() { self.i += 1 } }
    fn peek(&self) -> u8 { *self.b.get(self.i).unwrap_or(&0) }
    fn lit(&mut self, l: &str, v: Json) -> Result<Json, String> {
        if self.b[self.i..].starts_with(l.as_bytes()) { self.i += l.len(); Ok(v) } else { Err(format!("bad literal at {}", self.i)) }
    }
    fn val(&mut self) -> Result<Json, String> {
        if !matches!(self.peek(), b'[' | b'{') { return self.val_inner() }
        if self.left == 0 { return Err(format!("nested too deeply at {}", self.i)) }
        self.left -= 1;
        let v = self.val_inner();
        self.left += 1;
        v
    }
    fn val_inner(&mut self) -> Result<Json, String> {
        match self.peek() {
            b'n' => self.lit("null", Json::Null), b't' => self.lit("true", Json::Bool(true)), b'f' => self.lit("false", Json::Bool(false)),
            b'"' => Ok(Json::Str(self.string()?)),
            b'[' => {
                self.i += 1; let mut a = vec![]; self.ws();
                if self.peek() == b']' { self.i += 1; return Ok(Json::Arr(a)); }
                loop { self.ws(); a.push(self.val()?); self.ws(); match self.peek() { b',' => self.i += 1, b']' => { self.i += 1; return Ok(Json::Arr(a)) } _ => return Err(format!("expected , or ] at {}", self.i)) } }
            }
            b'{' => {
                self.i += 1; let mut m = BTreeMap::new(); self.ws();
                if self.peek() == b'}' { self.i += 1; return Ok(Json::Obj(m)); }
                loop {
                    self.ws(); let k = self.string()?; self.ws();
                    if self.peek() != b':' { return Err(format!("expected : at {}", self.i)); }
                    self.i += 1; self.ws(); let v = self.val()?; m.insert(k, v); self.ws();
                    match self.peek() { b',' => self.i += 1, b'}' => { self.i += 1; return Ok(Json::Obj(m)) } _ => return Err(format!("expected , or }} at {}", self.i)) }
                }
            }
            _ => {
                let st = self.i;
                while self.i < self.b.len() && matches!(self.b[self.i], b'-' | b'+' | b'.' | b'e' | b'E' | b'0'..=b'9') { self.i += 1 }
                std::str::from_utf8(&self.b[st..self.i]).ok().and_then(|s| s.parse().ok()).map(Json::Num).ok_or(format!("bad value at {}", st))
            }
        }
    }
    fn string(&mut self) -> Result<String, String> {
        if self.peek() != b'"' { return Err(format!("expected string at {}", self.i)); }
        self.i += 1;
        let mut out: Vec<u8> = vec![];
        loop {
            let c = *self.b.get(self.i).ok_or("unterminated string")?; self.i += 1;
            match c {
                b'"' => break,
                b'\\' => {
                    let e = *self.b.get(self.i).ok_or("bad escape")?; self.i += 1;
                    match e {
                        b'n' => out.push(b'\n'), b't' => out.push(b'\t'), b'r' => out.push(b'\r'), b'b' => out.push(8), b'f' => out.push(12),
                        b'u' => {
                            let h = std::str::from_utf8(self.b.get(self.i..self.i + 4).ok_or("bad \\u")?).map_err(|_| "bad \\u")?;
                            let mut cp = u32::from_str_radix(h, 16).map_err(|_| "bad \\u")?; self.i += 4;
                            if (0xD800..0xDC00).contains(&cp) && self.b.get(self.i..self.i + 2) == Some(b"\\u") {
                                if let Some(lo) = self.b.get(self.i + 2..self.i + 6).and_then(|x| std::str::from_utf8(x).ok()).and_then(|x| u32::from_str_radix(x, 16).ok()) {
                                    cp = 0x10000 + ((cp - 0xD800) << 10) + (lo - 0xDC00); self.i += 6;
                                }
                            }
                            let mut buf = [0u8; 4]; out.extend_from_slice(char::from_u32(cp).unwrap_or('?').encode_utf8(&mut buf).as_bytes());
                        }
                        x => out.push(x),
                    }
                }
                x => out.push(x),
            }
        }
        String::from_utf8(out).map_err(|_| "invalid utf8".into())
    }
}

impl From<&str> for Json { fn from(s: &str) -> Self { Json::Str(s.into()) } }
impl From<String> for Json { fn from(s: String) -> Self { Json::Str(s) } }
impl From<&String> for Json { fn from(s: &String) -> Self { Json::Str(s.clone()) } }
impl From<bool> for Json { fn from(b: bool) -> Self { Json::Bool(b) } }
impl From<f64> for Json { fn from(n: f64) -> Self { Json::Num(n) } }
impl From<f32> for Json { fn from(n: f32) -> Self { Json::Num(n as f64) } }
impl From<i64> for Json { fn from(n: i64) -> Self { Json::Num(n as f64) } }
impl From<i32> for Json { fn from(n: i32) -> Self { Json::Num(n as f64) } }
impl From<u32> for Json { fn from(n: u32) -> Self { Json::Num(n as f64) } }
impl From<u64> for Json { fn from(n: u64) -> Self { Json::Num(n as f64) } }
impl From<usize> for Json { fn from(n: usize) -> Self { Json::Num(n as f64) } }
impl<T: Into<Json>> From<Vec<T>> for Json { fn from(v: Vec<T>) -> Self { Json::Arr(v.into_iter().map(Into::into).collect()) } }
impl<T: Into<Json>> From<Option<T>> for Json { fn from(v: Option<T>) -> Self { v.map(Into::into).unwrap_or(Json::Null) } }

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn roundtrip() {
        let s = r#"{"a":[1,2.5,"x\né"],"b":{"c":true,"d":null}}"#;
        let v = Json::parse(s).unwrap();
        assert_eq!(v.get("a").arr()[1].f(0.0), 2.5);
        assert_eq!(Json::parse(&v.dump()).unwrap(), v);
        assert_eq!(v.get("a").arr()[2].s(""), "x\né");
    }
}

#[cfg(test)]
mod depth_tests {
    use super::Json;
    #[test]
    fn nesting_is_limited() {
        let nest = |n: usize| format!("{}{}", "[".repeat(n), "]".repeat(n));
        assert!(Json::parse(&nest(200)).is_ok());
        assert!(Json::parse(&nest(201)).is_err());
        assert!(Json::parse_request(&nest(64)).is_ok());
        assert!(Json::parse_request(&nest(65)).is_err());
        assert!(Json::parse(&"[".repeat(1_000_000)).is_err());
        assert!(Json::parse(&"{\"a\":".repeat(1_000_000)).is_err());
        // the limit is on depth, not on the number of lists
        assert!(Json::parse_request(&format!("[{}[]]", "[],".repeat(1000))).is_ok());
    }
}
