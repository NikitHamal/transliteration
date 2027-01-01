use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Instant;

use tlm_core::{deva_to_roman, spatial_key_hypotheses, Engine, QwertyLayout};

// Minimal zero-dependency JSON parser for reading tests/spatial_glide_parity.json.
#[derive(Debug, Clone)]
enum Json {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Arr(Vec<Json>),
    Obj(HashMap<String, Json>),
}

impl Json {
    fn as_array(&self) -> Option<&[Json]> {
        match self {
            Json::Arr(v) => Some(v),
            _ => None,
        }
    }
    fn as_str(&self) -> Option<&str> {
        match self {
            Json::Str(s) => Some(s),
            _ => None,
        }
    }
    fn as_f64(&self) -> Option<f64> {
        match self {
            Json::Num(n) => Some(*n),
            _ => None,
        }
    }
    fn as_bool(&self) -> Option<bool> {
        match self {
            Json::Bool(b) => Some(*b),
            _ => None,
        }
    }
    fn get(&self, key: &str) -> &Json {
        static NULL: Json = Json::Null;
        match self {
            Json::Obj(m) => m.get(key).unwrap_or(&NULL),
            _ => &NULL,
        }
    }
}

struct JsonParser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> JsonParser<'a> {
    fn new(s: &'a str) -> Self {
        Self {
            bytes: s.as_bytes(),
            pos: 0,
        }
    }

    fn skip_ws(&mut self) {
        while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_whitespace() {
            self.pos += 1;
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn parse_value(&mut self) -> Result<Json, String> {
        self.skip_ws();
        match self.peek() {
            Some(b'{') => self.parse_object(),
            Some(b'[') => self.parse_array(),
            Some(b'"') => self.parse_string().map(Json::Str),
            Some(b't') => {
                self.expect_bytes(b"true")?;
                Ok(Json::Bool(true))
            }
            Some(b'f') => {
                self.expect_bytes(b"false")?;
                Ok(Json::Bool(false))
            }
            Some(b'n') => {
                self.expect_bytes(b"null")?;
                Ok(Json::Null)
            }
            Some(b'-' | b'0'..=b'9') => self.parse_number().map(Json::Num),
            other => Err(format!("unexpected byte {other:?} at {}", self.pos)),
        }
    }

    fn expect_bytes(&mut self, lit: &[u8]) -> Result<(), String> {
        if self.bytes.get(self.pos..self.pos + lit.len()) == Some(lit) {
            self.pos += lit.len();
            Ok(())
        } else {
            Err(format!("expected {:?} at {}", std::str::from_utf8(lit), self.pos))
        }
    }

    fn parse_hex4(&mut self) -> Result<u16, String> {
        if self.pos + 4 > self.bytes.len() {
            return Err("truncated \\u escape".to_string());
        }
        let hex = std::str::from_utf8(&self.bytes[self.pos..self.pos + 4])
            .map_err(|e| e.to_string())?;
        self.pos += 4;
        u16::from_str_radix(hex, 16).map_err(|e| e.to_string())
    }

    fn parse_string(&mut self) -> Result<String, String> {
        if self.peek() != Some(b'"') {
            return Err(format!("expected '\"' at {}", self.pos));
        }
        self.pos += 1;
        let mut out = String::new();
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            if b == b'"' {
                self.pos += 1;
                return Ok(out);
            }
            if b == b'\\' {
                self.pos += 1;
                let esc = *self.bytes.get(self.pos).ok_or("truncated escape")?;
                self.pos += 1;
                match esc {
                    b'"' => out.push('"'),
                    b'\\' => out.push('\\'),
                    b'/' => out.push('/'),
                    b'b' => out.push('\u{0008}'),
                    b'f' => out.push('\u{000C}'),
                    b'n' => out.push('\n'),
                    b'r' => out.push('\r'),
                    b't' => out.push('\t'),
                    b'u' => {
                        let code = self.parse_hex4()?;
                        if (0xD800..=0xDBFF).contains(&code) {
                            self.expect_bytes(b"\\u")?;
                            let low = self.parse_hex4()?;
                            let cp = 0x10000
                                + (((code as u32 - 0xD800) << 10) | (low as u32 - 0xDC00));
                            let ch = char::from_u32(cp).ok_or("invalid surrogate pair")?;
                            out.push(ch);
                        } else {
                            let ch = char::from_u32(code as u32).ok_or("invalid unicode escape")?;
                            out.push(ch);
                        }
                    }
                    other => return Err(format!("invalid escape \\{}", other as char)),
                }
            } else {
                let rest = std::str::from_utf8(&self.bytes[self.pos..])
                    .map_err(|e| e.to_string())?;
                let ch = rest.chars().next().ok_or("unexpected EOF")?;
                out.push(ch);
                self.pos += ch.len_utf8();
            }
        }
        Err("unterminated string".to_string())
    }

    fn parse_number(&mut self) -> Result<f64, String> {
        let start = self.pos;
        if self.peek() == Some(b'-') {
            self.pos += 1;
        }
        while matches!(
            self.peek(),
            Some(b'0'..=b'9' | b'.' | b'e' | b'E' | b'+' | b'-')
        ) {
            self.pos += 1;
        }
        let s = std::str::from_utf8(&self.bytes[start..self.pos]).map_err(|e| e.to_string())?;
        s.parse::<f64>().map_err(|e| format!("bad number {s:?}: {e}"))
    }

    fn parse_array(&mut self) -> Result<Json, String> {
        self.pos += 1; // '['
        let mut items = Vec::new();
        self.skip_ws();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return Ok(Json::Arr(items));
        }
        loop {
            items.push(self.parse_value()?);
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b']') => {
                    self.pos += 1;
                    return Ok(Json::Arr(items));
                }
                other => return Err(format!("expected ',' or ']' at {}, got {other:?}", self.pos)),
            }
        }
    }

    fn parse_object(&mut self) -> Result<Json, String> {
        self.pos += 1; // '{'
        let mut map = HashMap::new();
        self.skip_ws();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Ok(Json::Obj(map));
        }
        loop {
            self.skip_ws();
            let k = self.parse_string()?;
            self.skip_ws();
            if self.peek() != Some(b':') {
                return Err(format!("expected ':' at {}", self.pos));
            }
            self.pos += 1;
            let v = self.parse_value()?;
            map.insert(k, v);
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b'}') => {
                    self.pos += 1;
                    return Ok(Json::Obj(map));
                }
                other => return Err(format!("expected ',' or '}}' at {}, got {other:?}", self.pos)),
            }
        }
    }
}

fn model_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../data")
}

fn parity_json() -> Json {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../tests/spatial_glide_parity.json");
    let raw = std::fs::read_to_string(&p).expect("read spatial_glide_parity.json");
    JsonParser::new(&raw).parse_value().expect("valid parity JSON")
}

fn parse_pts(val: &Json) -> Vec<(f64, f64)> {
    val.as_array()
        .unwrap()
        .iter()
        .map(|pt| {
            let a = pt.as_array().unwrap();
            (a[0].as_f64().unwrap(), a[1].as_f64().unwrap())
        })
        .collect()
}

fn parse_strings(val: &Json) -> Vec<String> {
    val.as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|x| x.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

#[test]
fn geometry_beam_and_deva_to_roman_parity() {
    let v = parity_json();
    let lay = QwertyLayout::standard();

    // 1. Nearest keys parity
    for c in v.get("nearest_key_cases").as_array().unwrap() {
        let name = c.get("name").as_str().unwrap();
        let x = c.get("x").as_f64().unwrap();
        let y = c.get("y").as_f64().unwrap();
        let norm = c.get("normalized").as_bool().unwrap();
        let got = lay.nearest_keys(x, y, norm, 0.55, 0.65, 3, 1.65);
        let exp = c.get("expected").as_array().unwrap();
        assert_eq!(got.len(), exp.len(), "nearest_keys len mismatch for {name}");
        for ((gch, glp, gd), e) in got.iter().zip(exp.iter()) {
            let ea = e.as_array().unwrap();
            let ech = ea[0].as_str().unwrap().chars().next().unwrap();
            let elp = ea[1].as_f64().unwrap();
            let ed = ea[2].as_f64().unwrap();
            assert_eq!(*gch, ech, "char mismatch for {name}: got {got:?}");
            assert!(
                (glp - elp).abs() < 1e-5,
                "lp mismatch for {name}: {glp} vs {elp}"
            );
            assert!(
                (gd - ed).abs() < 1e-5,
                "dist mismatch for {name}: {gd} vs {ed}"
            );
        }
    }

    // 2. Beam hypotheses parity
    for c in v.get("beam_hypothesis_cases").as_array().unwrap() {
        let name = c.get("name").as_str().unwrap();
        let taps = parse_pts(c.get("taps"));
        let hyps = spatial_key_hypotheses(&taps, &lay, false, 0.55, 0.65, 3, 1.65, 32, 6, -6.5);
        assert_eq!(hyps[0].0, c.get("expected_s0").as_str().unwrap());
        assert_eq!(hyps[0].1, 0.0);
        let exp6 = c.get("expected_top6").as_array().unwrap();
        for ((gs, glp), e) in hyps.iter().zip(exp6.iter()) {
            let ea = e.as_array().unwrap();
            let es = ea[0].as_str().unwrap();
            let elp = ea[1].as_f64().unwrap();
            assert_eq!(gs, es, "beam mismatch for {name}: got {hyps:?}");
            assert!((glp - elp).abs() < 1e-5, "beam lp mismatch for {name}");
        }
    }

    // 3. deva_to_roman parity
    for c in v.get("deva_to_roman_cases").as_array().unwrap() {
        let w = c.get("word").as_str().unwrap();
        let exp = c.get("expected").as_str().unwrap();
        assert_eq!(deva_to_roman(w), exp, "deva_to_roman({w:?})");
    }
}

#[test]
fn spatial_glide_parity_and_release_latency() {
    let eng = Engine::load_dir(&model_dir()).expect("load desktop/data model");
    let v = parity_json();

    // 1. Clean tap zero-regression guardrail (eps <= 1e-4)
    for c in v.get("clean_tap_cases").as_array().unwrap() {
        let cid = c.get("id").as_str().unwrap();
        let roman = c.get("roman").as_str().unwrap();
        let taps = parse_pts(c.get("taps"));
        let lctx = parse_strings(c.get("left_context"));
        let rctx = c.get("right_context").as_str();
        let exp_top1 = c.get("expected_top1").as_str().unwrap();

        let base: Vec<(String, f64)> = if !eng.is_word(roman) {
            vec![(roman.to_string(), 0.0)]
        } else {
            eng.rank_with_context(roman, &lctx, rctx, 5)
                .into_iter()
                .map(|r| (r.word, r.score))
                .collect()
        };
        let got = eng.spatial_decode(&taps, &lctx, rctx, 5, false);
        assert_eq!(got.len(), base.len(), "clean len mismatch for {cid}");
        for ((gw, gs), (bw, bs)) in got.iter().zip(base.iter()) {
            assert_eq!(
                gw, bw,
                "clean word mismatch for {cid}: got {got:?} vs base {base:?}"
            );
            assert!((gs - bs).abs() < 1e-6, "clean score mismatch for {cid}");
        }
        assert_eq!(got[0].0, exp_top1, "clean top1 mismatch for {cid}");
    }

    // 2. Fat-finger spatial decode parity vectors
    for c in v.get("spatial_decode_cases").as_array().unwrap() {
        let cid = c.get("id").as_str().unwrap();
        let taps = parse_pts(c.get("taps"));
        let lctx = parse_strings(c.get("left_context"));
        let rctx = c.get("right_context").as_str();
        let targets = parse_strings(c.get("targets"));
        let got = eng.spatial_suggest(&taps, &lctx, rctx, 3, false);
        assert!(
            !got.is_empty() && targets.iter().any(|t| t == &got[0]),
            "spatial_decode failed {cid}: got {got:?}, expected one of {targets:?}"
        );
    }

    // 3. Glide decode parity vectors
    let glide_cases = v.get("glide_decode_cases").as_array().unwrap();
    for c in glide_cases {
        let cid = c.get("id").as_str().unwrap();
        let path = parse_pts(c.get("path"));
        let lctx = parse_strings(c.get("left_context"));
        let rctx = c.get("right_context").as_str();
        let targets = parse_strings(c.get("targets"));
        let norm = c.get("normalized").as_bool().unwrap_or(false);
        let got = eng.glide_suggest(&path, &lctx, rctx, 3, norm);
        assert!(
            !got.is_empty() && targets.iter().any(|t| t == &got[0]),
            "glide_decode failed {cid}: got {got:?}, expected one of {targets:?}"
        );
    }

    // 4. Edge cases + custom pixel layout
    assert!(eng.spatial_decode(&[], &[] as &[&str], None, 3, false).is_empty());
    assert!(eng.glide_decode(&[], &[] as &[&str], None, 3, false).is_empty());
    let px_layout = QwertyLayout::with_dimensions(1000.0, 300.0);
    let px_taps: Vec<(f64, f64)> = "nepal"
        .chars()
        .map(|ch| px_layout.key_center(ch, false).unwrap())
        .collect();
    let px_got = eng.spatial_decode_with_options(
        &px_taps,
        &[] as &[&str],
        None,
        3,
        false,
        0.55,
        0.65,
        Some(&px_layout),
    );
    assert_eq!(px_got[0].0, "नेपाल");

    // 5. Release latency budget: glide_decode p99 < 5.0 ms (GlideIndex already warmed up above)
    let mut glide_ms: Vec<f64> = Vec::with_capacity(glide_cases.len() * 20);
    for _ in 0..20 {
        for c in glide_cases {
            let path = parse_pts(c.get("path"));
            let lctx = parse_strings(c.get("left_context"));
            let rctx = c.get("right_context").as_str();
            let norm = c.get("normalized").as_bool().unwrap_or(false);
            let t0 = Instant::now();
            let _ = eng.glide_decode(&path, &lctx, rctx, 3, norm);
            glide_ms.push(t0.elapsed().as_secs_f64() * 1e3);
        }
    }
    glide_ms.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let g_p50 = glide_ms[glide_ms.len() / 2];
    let g_p99 = glide_ms[(glide_ms.len() * 99) / 100];
    eprintln!(
        "Rust tlm-core glide_decode latency ({} runs): p50={g_p50:.3}ms p99={g_p99:.3}ms",
        glide_ms.len()
    );
    assert!(
        g_p99 < 5.0,
        "Rust release glide_decode p99 ({g_p99:.3} ms) exceeded 5.0 ms budget"
    );
}
