//! Writing tools for Devanagari text that is already typed:
//!
//! * `fix`     spelling (hrasva/dirgha, ब/व, dropped halanta, हरु), postpositions and honorific verbs written apart,
//!             danda and punctuation spacing
//! * `formal`  तिमी/तँ and ऊ/उनी speech raised to the तपाईं/उहाँ register, verbs conjugated to match
//! * `summary` extractive summary that keeps the sentences carrying the paragraph's main words
//!
//! Rules are embedded (`texttools.json`, shared with the web app, extension, npm package and Android keyboard);
//! word frequencies come from the lexicon. Output is byte-identical to the other engines (tests/texttools.rs).

use crate::lex::Lex;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, OnceLock};

const RULES: &str = include_str!("../texttools.json");

// ---------------------------------------------------------------- minimal JSON (keeps object key order)

#[derive(Debug, Clone)]
#[allow(dead_code)]
enum J {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Arr(Vec<J>),
    Obj(Vec<(String, J)>),
}

impl J {
    fn get(&self, k: &str) -> &J {
        match self {
            J::Obj(v) => v.iter().find(|(a, _)| a == k).map(|(_, b)| b).unwrap_or(&J::Null),
            _ => &J::Null,
        }
    }
    fn s(&self) -> &str {
        if let J::Str(s) = self { s } else { "" }
    }
    fn n(&self) -> f64 {
        if let J::Num(n) = self { *n } else { 0.0 }
    }
    fn arr(&self) -> &[J] {
        if let J::Arr(v) = self { v } else { &[] }
    }
    fn strs(&self) -> Vec<String> {
        self.arr().iter().map(|x| x.s().to_string()).collect()
    }
    fn pairs(&self) -> Vec<(String, String)> {
        if let J::Obj(v) = self { v.iter().map(|(a, b)| (a.clone(), b.s().to_string())).collect() } else { Vec::new() }
    }
    fn map(&self) -> HashMap<String, String> {
        self.pairs().into_iter().collect()
    }
}

struct P<'a> {
    s: &'a [u8],
    i: usize,
}

impl P<'_> {
    fn ws(&mut self) {
        while self.i < self.s.len() && self.s[self.i] <= b' ' {
            self.i += 1;
        }
    }
    fn value(&mut self) -> Result<J, String> {
        self.ws();
        let c = *self.s.get(self.i).ok_or("unexpected end of JSON")?;
        match c {
            b'{' => {
                self.i += 1;
                let mut v = Vec::new();
                self.ws();
                if self.s[self.i] == b'}' {
                    self.i += 1;
                    return Ok(J::Obj(v));
                }
                loop {
                    self.ws();
                    let k = self.string()?;
                    self.ws();
                    if self.s[self.i] != b':' { return Err(format!("expected ':' at {}", self.i)); }
                    self.i += 1;
                    let x = self.value()?;
                    v.push((k, x));
                    self.ws();
                    match self.s[self.i] {
                        b',' => self.i += 1,
                        b'}' => { self.i += 1; return Ok(J::Obj(v)); }
                        _ => return Err(format!("bad object at {}", self.i)),
                    }
                }
            }
            b'[' => {
                self.i += 1;
                let mut v = Vec::new();
                self.ws();
                if self.s[self.i] == b']' {
                    self.i += 1;
                    return Ok(J::Arr(v));
                }
                loop {
                    v.push(self.value()?);
                    self.ws();
                    match self.s[self.i] {
                        b',' => self.i += 1,
                        b']' => { self.i += 1; return Ok(J::Arr(v)); }
                        _ => return Err(format!("bad array at {}", self.i)),
                    }
                }
            }
            b'"' => Ok(J::Str(self.string()?)),
            b't' => { self.i += 4; Ok(J::Bool(true)) }
            b'f' => { self.i += 5; Ok(J::Bool(false)) }
            b'n' => { self.i += 4; Ok(J::Null) }
            _ => {
                let st = self.i;
                while self.i < self.s.len() && matches!(self.s[self.i], b'-' | b'+' | b'.' | b'e' | b'E' | b'0'..=b'9') {
                    self.i += 1;
                }
                std::str::from_utf8(&self.s[st..self.i]).ok().and_then(|t| t.parse().ok()).map(J::Num).ok_or_else(|| format!("bad number at {st}"))
            }
        }
    }
    fn string(&mut self) -> Result<String, String> {
        if self.s[self.i] != b'"' { return Err(format!("expected string at {}", self.i)); }
        self.i += 1;
        let mut out: Vec<u8> = Vec::new();
        let mut units: Vec<u16> = Vec::new();
        loop {
            let c = *self.s.get(self.i).ok_or("unterminated string")?;
            self.i += 1;
            if c != b'\\' && !units.is_empty() {
                out.extend(String::from_utf16_lossy(&units).as_bytes());
                units.clear();
            }
            match c {
                b'"' => break,
                b'\\' => {
                    let e = self.s[self.i];
                    self.i += 1;
                    if e == b'u' {
                        let h = std::str::from_utf8(&self.s[self.i..self.i + 4]).map_err(|e| e.to_string())?;
                        units.push(u16::from_str_radix(h, 16).map_err(|e| e.to_string())?);
                        self.i += 4;
                        continue;
                    }
                    if !units.is_empty() {
                        out.extend(String::from_utf16_lossy(&units).as_bytes());
                        units.clear();
                    }
                    out.push(match e { b'n' => b'\n', b't' => b'\t', b'r' => b'\r', b'b' => 8, b'f' => 12, x => x });
                }
                x => out.push(x),
            }
        }
        if !units.is_empty() {
            out.extend(String::from_utf16_lossy(&units).as_bytes());
        }
        String::from_utf8(out).map_err(|e| e.to_string())
    }
}

fn parse_json(s: &str) -> Result<J, String> {
    let mut p = P { s: s.as_bytes(), i: 0 };
    let v = p.value()?;
    p.ws();
    if p.i != s.len() { return Err(format!("trailing JSON at {}", p.i)); }
    Ok(v)
}

// ---------------------------------------------------------------- text helpers (mirror the reference regexes)

fn is_word_char(c: char) -> bool {
    ('\u{0900}'..='\u{0963}').contains(&c) || ('\u{0971}'..='\u{097F}').contains(&c)
}
fn is_tok_word_char(c: char) -> bool {
    is_word_char(c) || c == '\u{200C}' || c == '\u{200D}'
}
fn is_digit_char(c: char) -> bool {
    c.is_ascii_digit() || ('\u{0966}'..='\u{096F}').contains(&c)
}

/// Devanagari runs, digit runs, whitespace runs, then single characters.
pub fn tokens(s: &str) -> Vec<String> {
    let cs: Vec<char> = s.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < cs.len() {
        let c = cs[i];
        let class: Option<fn(char) -> bool> = if is_tok_word_char(c) {
            Some(is_tok_word_char)
        } else if is_digit_char(c) {
            Some(is_digit_char)
        } else if c.is_whitespace() {
            Some(char::is_whitespace)
        } else {
            None
        };
        let mut j = i + 1;
        if let Some(f) = class {
            while j < cs.len() && f(cs[j]) {
                j += 1;
            }
        }
        out.push(cs[i..j].iter().collect());
        i = j;
    }
    out
}

fn is_word(t: &str) -> bool {
    !t.is_empty() && t.chars().all(is_word_char)
}
fn is_space(t: &str) -> bool {
    !t.is_empty() && t.chars().all(char::is_whitespace)
}
fn clen(s: &str) -> usize {
    s.chars().count()
}

fn ccc(c: char) -> u8 {
    match c {
        '\u{093C}' => 7,
        '\u{094D}' => 9,
        '\u{0952}' => 220,
        '\u{0951}' | '\u{0953}' | '\u{0954}' => 230,
        _ => 0,
    }
}

/// Unicode NFC as it applies to Devanagari (std has no normalizer): क़-style letters are composition exclusions and
/// decompose, nukta/virama/stress marks are put in canonical order, and only ऩ ऱ ऴ recompose. Then the eyelash ra loses its joiner.
fn norm(s: &str) -> String {
    let mut d: Vec<char> = Vec::with_capacity(s.len());
    for c in s.chars() {
        let base = match c {
            '\u{0958}' => 'क', '\u{0959}' => 'ख', '\u{095A}' => 'ग', '\u{095B}' => 'ज',
            '\u{095C}' => 'ड', '\u{095D}' => 'ढ', '\u{095E}' => 'फ', '\u{095F}' => 'य',
            '\u{0929}' => 'न', '\u{0931}' => 'र', '\u{0934}' => 'ळ',
            _ => { d.push(c); continue; }
        };
        d.push(base);
        d.push('\u{093C}');
    }
    // canonical ordering of each run of combining marks
    let mut i = 0;
    while i < d.len() {
        if ccc(d[i]) == 0 { i += 1; continue; }
        let mut j = i;
        while j < d.len() && ccc(d[j]) != 0 { j += 1; }
        d[i..j].sort_by_key(|&c| ccc(c));
        i = j;
    }
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < d.len() {
        if i + 1 < d.len() && d[i + 1] == '\u{093C}' {
            if let Some(x) = match d[i] { 'न' => Some('ऩ'), 'र' => Some('ऱ'), 'ळ' => Some('ऴ'), _ => None } {
                out.push(x);
                i += 2;
                continue;
            }
        }
        out.push(d[i]);
        i += 1;
    }
    out.replace("र्\u{200D}", "र्")
}

pub fn hdkey(w: &str) -> String {
    let m: String = norm(w)
        .chars()
        .map(|c| match c { 'ी' => 'ि', 'ू' => 'ु', 'ई' => 'इ', 'ऊ' => 'उ', 'ँ' => 'ं', 'श' | 'ष' => 'स', x => x })
        .collect();
    let mut out = String::with_capacity(m.len());
    let cs: Vec<char> = m.chars().collect();
    let mut i = 0;
    while i < cs.len() {
        if i + 1 < cs.len() && matches!(cs[i], 'ङ' | 'ञ' | 'ण' | 'न') && cs[i + 1] == '्' {
            out.push('ं');
            i += 2;
        } else {
            out.push(cs[i]);
            i += 1;
        }
    }
    out
}

pub fn fixkey(w: &str) -> String {
    hdkey(w).replace('ब', "व")
}

fn sentences(toks: &[String]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut start = 0;
    for (i, t) in toks.iter().enumerate() {
        if SENT_END.contains(&t.as_str()) || t.contains('\n') {
            out.push((start, i + 1));
            start = i + 1;
        }
    }
    if start < toks.len() {
        out.push((start, toks.len()));
    }
    out
}

/// Splits after sentence-final punctuation followed by whitespace, and at newline runs.
fn split_sentences(t: &str) -> Vec<String> {
    let cs: Vec<char> = t.chars().collect();
    let mut parts = Vec::new();
    let (mut start, mut i) = (0, 0);
    while i < cs.len() {
        if i > 0 && matches!(cs[i - 1], '।' | '?' | '!' | '॥') && cs[i].is_whitespace() {
            let mut j = i;
            while j < cs.len() && cs[j].is_whitespace() { j += 1; }
            parts.push(cs[start..i].iter().collect());
            start = j;
            i = j;
        } else if cs[i] == '\n' {
            let mut j = i;
            while j < cs.len() && cs[j] == '\n' { j += 1; }
            parts.push(cs[start..i].iter().collect());
            start = j;
            i = j;
        } else {
            i += 1;
        }
    }
    parts.push(cs[start..].iter().collect());
    parts
}

/// Distinct words of a bag in code-point order (summation order is fixed so every port scores identically).
fn uniq(bag: &[String]) -> Vec<&String> {
    let mut u: Vec<&String> = bag.iter().collect::<HashSet<_>>().into_iter().collect();
    u.sort();
    u
}

const SENT_END: [&str; 5] = ["।", "?", "!", "\n", "॥"];
const FINAL_NEXT: [&str; 5] = ["न", "है", "ल", "त", ","];
const AFTER_PUNCT: [&str; 4] = ["।", "?", "!", ","];
const SUBJ_EXCLUDE: [&str; 5] = ["को", "का", "की", "लाई", "सँग"];
const PERFECT_AUX3: [&str; 4] = ["छ", "छन्", "थियो", "थिए"];
const PARTICIPLES: [(&str, bool); 6] = [("ेको", true), ("ेका", true), ("ेकी", true), ("एको", false), ("एका", false), ("एकी", false)];

struct Ending {
    suffix: String,
    consonant: bool,
    high: String,
}

fn endings(j: &J) -> Vec<Ending> {
    let mut v: Vec<Ending> = j
        .arr()
        .iter()
        .map(|e| {
            let a = e.arr();
            Ending { suffix: a[0].s().to_string(), consonant: a[1].s() == "c", high: a[2].s().to_string() }
        })
        .collect();
    v.sort_by_key(|e| std::cmp::Reverse(clen(&e.suffix)));   // stable, like the reference
    v
}

enum FreqSource {
    Map(HashMap<String, u32>),
    Lex(Arc<Lex>),
}

impl FreqSource {
    fn get(&self, w: &str) -> u32 {
        match self {
            FreqSource::Map(m) => m.get(w).copied().unwrap_or(0),
            FreqSource::Lex(l) => l.freq(w).unwrap_or(0),
        }
    }
}

pub struct TextTools {
    freq: FreqSource,
    best: OnceLock<HashMap<String, String>>,
    pron2: Vec<(String, String)>,
    pron2_special: HashMap<String, String>,
    pron3: Vec<(String, String)>,
    pron3_special: HashMap<String, String>,
    pron_suffixes: HashSet<String>,
    copula2: HashMap<String, String>,
    copula3: HashMap<String, String>,
    endings2: Vec<Ending>,
    endings3: Vec<Ending>,
    irregular2: HashMap<String, String>,
    irregular3: HashMap<String, String>,
    imperative: HashMap<String, String>,
    perfect_aux2: HashMap<String, String>,
    inf_min: u32,
    first_person_plural: HashSet<String>,
    postpositions: HashSet<String>,
    honorific_aux: HashSet<String>,
    replace: HashMap<String, String>,
    suffix_replace: Vec<(String, String)>,
    snap_max_src: u32,
    snap_min_tgt: u32,
    snap_ratio: f64,
    snap_protect: u32,
    suffix_min_stem: u32,
    halanta_min: u32,
    space_before_punct: HashSet<String>,
    question_ko: HashSet<String>,
    copula_after_question: HashSet<String>,
    stop: HashSet<String>,
    strip_suffixes: Vec<String>,
    sum_ratio: f64,
    sum_max: usize,
    lead_bonus: f64,
}

impl TextTools {
    /// Tools over the embedded rules and a `word<TAB>count` lexicon.
    pub fn new(lex_tsv: &str) -> Result<TextTools, String> {
        let mut freq = HashMap::new();
        for l in lex_tsv.lines() {
            let mut p = l.split('\t');
            if let (Some(w), Some(c)) = (p.next(), p.next()) {
                if let Ok(c) = c.trim().parse::<u32>() {
                    freq.insert(w.to_string(), c);
                }
            }
        }
        TextTools::with_rules(RULES, freq)
    }

    /// Tools over the embedded rules and an already parsed shared lexicon.
    pub fn from_lex(lex: Arc<Lex>) -> Result<TextTools, String> {
        TextTools::with_rules_and_lex(RULES, lex)
    }

    /// Tools over custom rules and an already parsed shared lexicon.
    pub fn with_rules_and_lex(rules: &str, lex: Arc<Lex>) -> Result<TextTools, String> {
        TextTools::from_rules(rules, FreqSource::Lex(lex))
    }

    /// Tools over the lexicon embedded in the binary (feature `bundled`).
    #[cfg(feature = "bundled")]
    pub fn bundled() -> TextTools {
        TextTools::new(include_str!("../../../data/lex_ne.tsv")).expect("bundled rules are valid")
    }

    pub fn with_rules(rules: &str, freq: HashMap<String, u32>) -> Result<TextTools, String> {
        TextTools::from_rules(rules, FreqSource::Map(freq))
    }

    fn from_rules(rules: &str, freq: FreqSource) -> Result<TextTools, String> {
        let r = parse_json(rules)?;
        let (f, x, s) = (r.get("formal"), r.get("fix"), r.get("summary"));
        let set = |j: &J| j.strs().into_iter().collect::<HashSet<String>>();
        Ok(TextTools {
            best: OnceLock::new(),
            pron2: f.get("pron2").pairs(),
            pron2_special: f.get("pron2_special").map(),
            pron3: f.get("pron3").pairs(),
            pron3_special: f.get("pron3_special").map(),
            pron_suffixes: set(f.get("pron_suffixes")),
            copula2: f.get("copula2").map(),
            copula3: f.get("copula3").map(),
            endings2: endings(f.get("endings2")),
            endings3: endings(f.get("endings3")),
            irregular2: f.get("irregular2").map(),
            irregular3: f.get("irregular3").map(),
            imperative: f.get("imperative").map(),
            perfect_aux2: f.get("perfect_aux2").map(),
            inf_min: f.get("infinitive_min_freq").n() as u32,
            first_person_plural: set(f.get("first_person_plural")),
            postpositions: set(x.get("postpositions")),
            honorific_aux: set(x.get("honorific_aux")),
            replace: x.get("replace").map(),
            suffix_replace: x.get("suffix_replace").arr().iter().map(|p| (p.arr()[0].s().to_string(), p.arr()[1].s().to_string())).collect(),
            snap_max_src: x.get("snap_max_src_freq").n() as u32,
            snap_min_tgt: x.get("snap_min_tgt_freq").n() as u32,
            snap_ratio: x.get("snap_ratio").n(),
            snap_protect: x.get("snap_protect_freq").n() as u32,
            suffix_min_stem: x.get("suffix_min_stem_freq").n() as u32,
            halanta_min: x.get("halanta_min_freq").n() as u32,
            space_before_punct: set(x.get("space_before_punct")),
            question_ko: set(x.get("question_ko")),
            copula_after_question: set(x.get("copula_after_question")),
            stop: set(s.get("stop")),
            strip_suffixes: s.get("strip_suffixes").strs(),
            sum_ratio: s.get("ratio").n(),
            sum_max: s.get("max_sentences").n() as usize,
            lead_bonus: s.get("lead_bonus").n(),
            freq,
        })
    }

    fn best_index(&self) -> &HashMap<String, String> {
        self.best.get_or_init(|| {
            // fixkey -> most frequent spelling; only words that can win a snap or out-rank a halanta candidate matter
            let floor = self.snap_min_tgt.min(self.halanta_min);
            match &self.freq {
                FreqSource::Map(freq) => {
                    let mut rows: Vec<(&String, u32)> = freq.iter().filter(|(_, &c)| c >= floor).map(|(w, &c)| (w, c)).collect();
                    rows.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
                    let mut best = HashMap::with_capacity(rows.len());
                    for (w, _) in rows {
                        best.entry(fixkey(w)).or_insert_with(|| w.clone());
                    }
                    best
                }
                FreqSource::Lex(lex) => {
                    // Lex is already sorted by descending frequency, then ascending word.
                    let mut best = HashMap::with_capacity(lex.len() / 5);
                    for (w, c) in lex.iter() {
                        if c < floor {
                            break;
                        }
                        best.entry(fixkey(w)).or_insert_with(|| w.to_string());
                    }
                    best
                }
            }
        })
    }

    fn f(&self, w: &str) -> u32 {
        self.freq.get(w)
    }

    pub fn run(&self, tool: &str, text: &str) -> Option<String> {
        match tool {
            "fix" => Some(self.fix(text)),
            "formal" => Some(self.formal(text)),
            "summary" => Some(self.summary(text)),
            _ => None,
        }
    }

    // ------------------------------------------------------------ Formal

    fn inf_ok(&self, stem: &str) -> bool {
        self.f(&format!("{stem}नु")) >= self.inf_min
    }

    fn conj(&self, w: &str, ends: &[Ending]) -> Option<String> {
        for e in ends {
            if clen(w) > clen(&e.suffix) && w.ends_with(&e.suffix) {
                let pre = &w[..w.len() - e.suffix.len()];
                let stem = if e.consonant { format!("{pre}्") } else { pre.to_string() };
                if self.inf_ok(&stem) {
                    return Some(stem + &e.high);
                }
            }
        }
        None
    }

    fn pron(&self, w: &str, base: &[(String, String)], special: &HashMap<String, String>) -> Option<String> {
        if let Some(v) = special.get(w) { return Some(v.clone()); }
        if let Some((_, v)) = base.iter().find(|(b, _)| b == w) { return Some(v.clone()); }
        for (b, tgt) in base {
            if let Some(rest) = w.strip_prefix(b.as_str()) {
                if self.pron_suffixes.contains(rest) {
                    return Some(format!("{tgt}{}", rest.replace("हरु", "हरू")));
                }
            }
        }
        None
    }

    fn participle(&self, w: &str) -> Option<String> {
        for (suf, c) in PARTICIPLES {
            if clen(w) > clen(suf) && w.ends_with(suf) {
                let pre = &w[..w.len() - suf.len()];
                let stem = if c { format!("{pre}्") } else { pre.to_string() };
                if self.inf_ok(&stem) {
                    return Some(stem + "नुभएको");
                }
            }
        }
        None
    }

    pub fn formal(&self, text: &str) -> String {
        let toks = tokens(&norm(text));
        let mut nw = toks.clone();
        for (a, b) in sentences(&toks) {
            let idx: Vec<usize> = (a..b).filter(|&i| is_word(&toks[i])).collect();
            let p2: HashMap<usize, Option<String>> = idx.iter().map(|&i| (i, self.pron(&toks[i], &self.pron2, &self.pron2_special))).collect();
            let p3: HashMap<usize, Option<String>> = idx.iter().map(|&i| (i, self.pron(&toks[i], &self.pron3, &self.pron3_special))).collect();
            let has2 = idx.iter().any(|i| p2[i].is_some());
            let has3 = idx.iter().any(|i| p3[i].is_some() && !SUBJ_EXCLUDE.iter().any(|s| toks[*i].ends_with(s)));
            let has1pl = idx.iter().any(|&i| self.first_person_plural.contains(&toks[i]));
            for &i in &idx {
                if let Some(v) = &p2[&i] { nw[i] = v.clone(); } else if let Some(v) = &p3[&i] { nw[i] = v.clone(); }
            }
            for (k, &i) in idx.iter().enumerate() {
                let w = toks[i].as_str();
                if p2[&i].is_some() || p3[&i].is_some() { continue; }
                let nxt = (i + 1..b).map(|j| toks[j].as_str()).find(|t| !is_space(t));
                let fin = match nxt { None => true, Some(n) => SENT_END.contains(&n) || FINAL_NEXT.contains(&n) };
                let prev = if k > 0 { Some(idx[k - 1]) } else { None };
                if let Some(pv) = prev {
                    if let Some(aux) = self.perfect_aux2.get(w) {
                        if !has1pl && p2[&pv].is_none() && p3[&pv].is_none() {
                            if let Some(part) = self.participle(&toks[pv]) {
                                nw[pv] = part;
                                nw[i] = aux.clone();
                                continue;
                            }
                        }
                    }
                }
                if let Some(v) = self.irregular2.get(w) { nw[i] = v.clone(); continue; }
                if let Some(v) = self.copula2.get(w) {
                    if !(has1pl && w.ends_with('ौ')) { nw[i] = v.clone(); continue; }
                }
                if !(has1pl && (w.ends_with('ौ') || w.ends_with("ौं"))) {
                    if let Some(c) = self.conj(w, &self.endings2) { nw[i] = c; continue; }
                }
                if fin {
                    let neg = w.strip_prefix('न').filter(|r| self.imperative.contains_key(*r));
                    if let Some(v) = self.imperative.get(w) {
                        nw[i] = v.clone();
                    } else if let Some(r) = neg {
                        nw[i] = format!("न{}", self.imperative[r]);
                    }
                }
            }
            // third person: raise the clause-final verb when the subject is ऊ/उनी and no second-person subject
            if has3 && !has2 && !idx.is_empty() {
                let i = *idx.last().unwrap();
                let w = toks[i].as_str();
                if nw[i] == w {
                    let prev = if idx.len() > 1 { Some(idx[idx.len() - 2]) } else { None };
                    let part = prev.filter(|&p| PERFECT_AUX3.contains(&w) && nw[p] == toks[p]).and_then(|p| self.participle(&toks[p]));
                    if let (Some(p), Some(part)) = (prev, part) {
                        nw[p] = part;
                        nw[i] = if w == "छ" || w == "छन्" { "छ".into() } else { "थियो".into() };
                    } else if let Some(v) = self.irregular3.get(w) {
                        nw[i] = v.clone();
                    } else if let Some(v) = self.copula3.get(w) {
                        nw[i] = v.clone();
                    } else if let Some(c) = self.conj(w, &self.endings3) {
                        nw[i] = c;
                    }
                }
            }
        }
        nw.concat()
    }

    // ------------------------------------------------------------ Fix

    fn fix_word(&self, w0: &str) -> String {
        if let Some(v) = self.replace.get(w0) { return v.clone(); }
        let mut w = w0.to_string();
        for (a, b) in &self.suffix_replace {
            if let Some(j) = w.find(a.as_str()) {
                if j > 0 {
                    let rest = w[j + a.len()..].to_string();
                    // हरु is never right; संग only after a word that stands on its own: आफूसंग -> आफूसँग, but प्रसंग stays
                    if (rest.is_empty() || self.postpositions.contains(&rest))
                        && (a == "हरु" || (self.f(&w) < self.suffix_min_stem && self.f(&w[..j]) >= self.suffix_min_stem))
                    {
                        w = format!("{}{}{}", &w[..j], b, rest);
                    }
                }
            }
        }
        let fw = self.f(&w);
        if fw < self.snap_protect && clen(&w) >= 4 {
            let t = self.best_index().get(&fixkey(&w));
            let h = format!("{w}्");   // a dropped halanta: पढ्छन -> पढ्छन्
            let fh = self.f(&h);
            let ft = t.map_or(0, |t| self.f(t));
            if matches!(w.chars().last(), Some('न' | 'त' | 'द' | 'म' | 'क')) && fh >= self.halanta_min && fh as f64 >= self.snap_ratio * fw as f64 && fh > ft {
                return h;
            }
            // a rare spelling snaps to a far more common one with the same sounds; an anusvara/chandrabindu swap is a style choice
            if let Some(t) = t {
                if *t != w && ft >= self.snap_min_tgt && (fw <= self.snap_max_src || ft as f64 >= self.snap_ratio * fw as f64)
                    && t.replace('ँ', "ं") != w.replace('ँ', "ं")
                {
                    return t.clone();
                }
            }
        }
        w
    }

    pub fn fix(&self, text: &str) -> String {
        let toks = tokens(&norm(text));
        let n = toks.len();
        let mut nw = toks.clone();
        for i in 0..n {
            let w = toks[i].as_str();
            if is_word(w) {
                nw[i] = self.fix_word(w);
            } else if (w == "|" || w == ".") && i > 0 && (i + 1 == n || is_space(&toks[i + 1])) {
                // a pipe or full stop closing a Devanagari sentence is a danda
                let j = if !is_space(&toks[i - 1]) || w == "." { i as isize - 1 } else { i as isize - 2 };
                if j >= 0 && is_word(&toks[j as usize]) && !(w == "." && j != i as isize - 1) {
                    nw[i] = "।".into();
                }
            }
        }
        // join postpositions and honorific auxiliaries written apart (नेपाल को -> नेपालको, गर्नु भयो -> गर्नुभयो)
        for i in 2..n {
            if !is_word(&nw[i]) || nw[i - 1] != " " { continue; }
            let mut j = i as isize - 2;
            while j >= 0 && nw[j as usize].is_empty() { j -= 1; }
            if j < 0 || !is_word(&nw[j as usize]) { continue; }
            let pw = nw[j as usize].clone();
            let w = nw[i].clone();
            let nx = (i + 1..n).map(|k| nw[k].as_str()).find(|t| !t.is_empty() && !is_space(t));
            if self.question_ko.contains(&w) && nx.is_none_or(|x| self.copula_after_question.contains(x) || x == "?" || x == "।") {
                continue;   // interrogative को
            }
            if self.postpositions.contains(&w) && !self.postpositions.contains(&pw) {
                nw[i - 1] = String::new();
                nw[i] = w.replace("हरु", "हरू").replace("संग", "सँग");
            } else if self.honorific_aux.contains(&w) && pw.ends_with("नु") && clen(&pw) > 3 {
                nw[i - 1] = String::new();
            }
        }
        // spacing around punctuation
        for i in 0..n {
            let w = nw[i].clone();
            if self.space_before_punct.contains(&w) && i > 0 && is_space(&nw[i - 1]) && !nw[i - 1].contains('\n') {
                nw[i - 1] = String::new();
            } else if is_space(&w) && !w.contains('\n') && clen(&w) > 1 {
                nw[i] = " ".into();
            } else if AFTER_PUNCT.contains(&w.as_str()) && i + 1 < n && is_word(&nw[i + 1]) {
                nw[i] = format!("{w} ");
            }
        }
        nw.concat()
    }

    // ------------------------------------------------------------ Summary (extractive)

    fn stem<'a>(&self, w: &'a str) -> &'a str {
        for s in &self.strip_suffixes {
            if w.ends_with(s.as_str()) && clen(w) > clen(s) + 1 {
                return &w[..w.len() - s.len()];
            }
        }
        w
    }

    pub fn summary(&self, text: &str) -> String {
        let normed = norm(text);
        let t = normed.trim();
        let parts: Vec<String> = split_sentences(t).into_iter().map(|p| p.trim().to_string()).filter(|p| !p.is_empty()).collect();
        if parts.len() <= 2 {
            return t.to_string();
        }
        let bags: Vec<Vec<String>> = parts
            .iter()
            .map(|p| {
                let mut words = Vec::new();
                let mut cur = String::new();
                for c in p.chars().chain(std::iter::once(' ')) {
                    if is_word_char(c) { cur.push(c); } else if !cur.is_empty() { words.push(std::mem::take(&mut cur)); }
                }
                words.into_iter().filter(|w| !self.stop.contains(w) && clen(w) > 1).map(|w| self.stem(&w).to_string()).collect()
            })
            .collect();
        let mut tf: HashMap<&String, u32> = HashMap::new();
        for bag in &bags {
            for w in uniq(bag) {
                *tf.entry(w).or_insert(0) += 1;
            }
        }
        let scores: Vec<f64> = bags
            .iter()
            .enumerate()
            .map(|(k, bag)| {
                let mut s = 0.0;
                for w in uniq(bag) {
                    let c = tf[w];
                    if c > 1 { s += (c as f64).ln_1p(); }
                }
                s /= (bag.len().max(4) as f64).sqrt();
                if k == 0 { s += self.lead_bonus * (1.0 + s); }
                s
            })
            .collect();
        let n = 1.max(self.sum_max.min((parts.len() as f64 * self.sum_ratio).round_ties_even() as usize));
        let mut order: Vec<usize> = (0..parts.len()).collect();
        order.sort_by(|&a, &b| scores[b].partial_cmp(&scores[a]).unwrap_or(std::cmp::Ordering::Equal).then(a.cmp(&b)));
        let mut keep: Vec<usize> = order.into_iter().take(n).collect();
        keep.sort();
        keep.iter().map(|&k| parts[k].as_str()).collect::<Vec<_>>().join(" ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_LEX: &str = "नेपालि\t2\nनेपाली\t500\nपढ्छन\t5\nपढ्छन्\t500\nजान\t500\nजानु\t500\n";

    #[test]
    fn texttools_is_send_and_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<TextTools>();
    }

    #[test]
    fn formal_and_summary_skip_best_index_initialization() {
        let from_map = TextTools::new(SAMPLE_LEX).unwrap();
        let from_lex = TextTools::from_lex(Arc::new(Lex::parse(SAMPLE_LEX))).unwrap();

        for tools in [&from_map, &from_lex] {
            assert!(tools.best.get().is_none(), "best index should start uninitialized");

            assert_eq!(tools.formal("तिमी कहाँ जान्छौ?"), "तपाईं कहाँ जानुहुन्छ?");
            assert!(tools.best.get().is_none(), "formal must not initialize best index");

            let text = "नेपाल सुन्दर देश हो। नेपाल हिमाली देश हो। यहाँ धेरै हिमाल छन्।";
            let _ = tools.summary(text);
            assert!(tools.best.get().is_none(), "summary must not initialize best index");
        }
    }

    #[test]
    fn fix_initializes_best_index_lazily_once_and_matches_across_sources() {
        let from_map = TextTools::new(SAMPLE_LEX).unwrap();
        let from_lex = TextTools::from_lex(Arc::new(Lex::parse(SAMPLE_LEX))).unwrap();

        for tools in [&from_map, &from_lex] {
            assert!(tools.best.get().is_none());

            // Phonetic snap triggers lazy initialization
            assert_eq!(tools.fix("नेपालि"), "नेपाली");
            let first_ptr = tools.best.get().expect("best index should be initialized after snap") as *const _;

            // Subsequent fix calls reuse the exact same cached map
            assert_eq!(tools.fix("पढ्छन"), "पढ्छन्");
            let second_ptr = tools.best.get().expect("best index should remain initialized") as *const _;
            assert_eq!(first_ptr, second_ptr);
        }
    }

    #[test]
    fn concurrent_fix_initializes_best_index_safely() {
        let tools = Arc::new(TextTools::from_lex(Arc::new(Lex::parse(SAMPLE_LEX))).unwrap());
        assert!(tools.best.get().is_none());

        let handles: Vec<_> = (0..4)
            .map(|_| {
                let t = Arc::clone(&tools);
                std::thread::spawn(move || {
                    assert_eq!(t.fix("नेपालि"), "नेपाली");
                    assert_eq!(t.fix("पढ्छन"), "पढ्छन्");
                })
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
        assert!(tools.best.get().is_some());
    }
}
