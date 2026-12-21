//! Hybrid ranking: lexicon and morphology propose candidates, the neural model scores them, and a small set of
//! orthography rules settles spelling variants. This follows the reference implementation used by the web
//! playground and the browser extension, so the three give the same answers.

use crate::keys::{alt_roman, dkey, hdkey, norm_roman, rkey};
use crate::lex::Lex;
use crate::net::{Seq2Seq, Weights};
use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Lex,
    LexNn,
    Comp,
    Comp2,
    Direct,
    Beam,
    Alt,
}

#[derive(Clone, Debug)]
pub struct Ranked {
    pub word: String,
    pub score: f64,
    pub kind: Kind,
}

struct Params {
    lam: f64,
    mu: f64,
    direct: f64,
    direct_step: f64,
    snap_ratio: f64,
    comp2_pen: f64,
    comp_pen: f64,
    nn_pen: f64,
    n_full: usize,
    n_nn: usize,
    n_stem: usize,
    k: usize,
    snap_min: f64,
    beam_thr: f64,
    oov: f64,
    oov_conf: f64,
    conf_lp: f64,
    fmin: f64,
    gate_k: f64,
    gate_d: f64,
    gate_hm: f64,
    gen_max: f64,
    gen_pen: f64,
    alt_pen: f64,
    dfloor: f64,
    sh_tau: f64,
    sh_att: f64,
    sh_beam: f64,
    sh_lock: f64,
    ctx_beta: f64,
    ctx_margin: f64,
    ctx_unk: f64,
    ctx_temp: f64,
    ctx_min_lp: Option<f64>,
    lm_mu: f64,
    lm_skel: f64,
    lm_margin: f64,
    lm_lam: f64,
    join_hon: bool,
}

impl Params {
    fn from(m: &HashMap<String, f64>) -> Params {
        let g = |k: &str, d: f64| m.get(k).copied().unwrap_or(d);
        let raw_temp = g("ctx_temp", 1.0);
        let ctx_temp = if raw_temp.is_finite() && raw_temp > 0.0 { raw_temp } else { 1.0 };
        let ctx_min_lp = m.get("ctx_min_lp").copied().filter(|x| x.is_finite());
        Params {
            lam: g("lam", 0.5),
            mu: g("mu", 2.0),
            direct: g("direct", 8.0),
            direct_step: g("direct_step", 3.0),
            snap_ratio: g("snap_ratio", 0.1),
            comp2_pen: g("comp2_pen", 2.5),
            comp_pen: g("comp_pen", 3.0),
            nn_pen: g("nn_pen", 1.0),
            n_full: g("n_full", 16.0) as usize,
            n_nn: g("n_nn", 6.0) as usize,
            n_stem: g("n_stem", 4.0) as usize,
            k: g("K", 5.0) as usize,
            snap_min: g("snap_min", 30.0),
            beam_thr: g("beam_thr", -1.5),
            oov: g("oov", 0.0),
            oov_conf: g("oov_conf", 0.0),
            conf_lp: g("conf_lp", -0.3),
            fmin: g("fmin", 0.0),
            gate_k: g("gate_k", 0.0),
            gate_d: g("gate_d", 1.0),
            gate_hm: g("gate_hm", 1.0),
            gen_max: g("gen_max", 0.0),
            gen_pen: g("gen_pen", 0.0),
            alt_pen: g("alt_pen", 1.5),
            dfloor: g("dfloor", -4.0),
            sh_tau: g("sh_tau", 1.5),
            sh_att: g("sh_att", 0.0),
            sh_beam: g("sh_beam", -0.3),
            sh_lock: g("sh_lock", 15.0),
            ctx_beta: g("ctx_beta", 1.0),
            ctx_margin: g("ctx_margin", 8.0),
            ctx_unk: g("ctx_unk", 2.0),
            ctx_temp,
            ctx_min_lp,
            lm_mu: g("lm_mu", 0.0),
            lm_skel: g("lm_skel", 0.0),
            lm_margin: g("lm_margin", 4.0),
            lm_lam: g("lm_lam", 0.85),
            join_hon: g("join_hon", 1.0) != 0.0,
        }
    }
}

struct Meta {
    d: usize,
    h: usize,
    enc: usize,
    dec: usize,
    max_src: usize,
    rev: bool,
    rev_src: bool,
    params: HashMap<String, f64>,
    suffixes: Vec<(String, String)>,
    join: HashSet<String>,
    keep: HashSet<String>,
    src: Vec<String>,
    tgt: Vec<String>,
}

fn parse_bool(v: &str) -> Result<bool, &'static str> {
    match v.trim().to_ascii_lowercase().as_str() {
        "1" | "true" => Ok(true),
        "0" | "false" => Ok(false),
        _ => Err("bad bool"),
    }
}

fn parse_meta(text: &str) -> Result<Meta, String> {
    let mut m = Meta {
        d: 0,
        h: 0,
        enc: 0,
        dec: 0,
        max_src: 34,
        rev: false,
        rev_src: false,
        params: HashMap::new(),
        suffixes: vec![],
        join: HashSet::new(),
        keep: HashSet::new(),
        src: vec![],
        tgt: vec![],
    };
    let mut rev_src_opt: Option<bool> = None;
    let mut sec = "";
    for line in text.lines() {
        if line == "#src" || line == "#tgt" {
            sec = &line[1..];
            continue;
        }
        match sec {
            "src" => m.src.push(line.to_string()),
            "tgt" => m.tgt.push(line.to_string()),
            _ => {
                let p: Vec<&str> = line.split('\t').collect();
                match p.as_slice() {
                    ["d", v] => m.d = v.parse().map_err(|_| "bad d")?,
                    ["h", v] => m.h = v.parse().map_err(|_| "bad h")?,
                    ["enc", v] => m.enc = v.parse().map_err(|_| "bad enc")?,
                    ["dec", v] => m.dec = v.parse().map_err(|_| "bad dec")?,
                    ["max_src", v] => m.max_src = v.parse().map_err(|_| "bad max_src")?,
                    ["rev", v] => m.rev = parse_bool(v).map_err(|_| "bad rev")?,
                    ["rev_src", v] => rev_src_opt = Some(parse_bool(v).map_err(|_| "bad rev_src")?),
                    ["p", k, v] => {
                        if let Ok(x) = v.parse::<f64>() {
                            m.params.insert(k.to_string(), x);
                        } else if let Ok(b) = parse_bool(v) {
                            m.params.insert(k.to_string(), if b { 1.0 } else { 0.0 });
                        }
                    }
                    ["s", k, v] => m.suffixes.push((k.to_string(), v.to_string())),
                    ["j", w] => {
                        m.join.insert(w.to_string());
                    }
                    ["k", w] => {
                        m.keep.insert(w.to_string());
                    }
                    _ => {}
                }
            }
        }
    }
    if m.d == 0 || m.src.is_empty() || m.tgt.is_empty() {
        return Err("incomplete model.meta".into());
    }
    m.rev_src = rev_src_opt.unwrap_or(m.rev);
    Ok(m)
}

struct Item {
    n: String,
    kind: Kind,
    f: f64,
    lp: Option<f64>,
}

#[derive(Default)]
struct Pool {
    items: Vec<Item>,
    idx: HashMap<String, usize>,
}

impl Pool {
    fn has(&self, n: &str) -> bool {
        self.idx.contains_key(n)
    }
    fn push(&mut self, n: String, kind: Kind, f: f64, lp: Option<f64>) {
        if let Some(&i) = self.idx.get(&n) {
            self.items[i].kind = kind;
            self.items[i].f = f;
            if lp.is_some() {
                self.items[i].lp = lp;
            }
        } else {
            self.idx.insert(n.clone(), self.items.len());
            self.items.push(Item { n, kind, f, lp });
        }
    }
}

const FSM_OK: [(char, &str); 10] = [('^', "CV"), ('C', "CMHNXZV"), ('V', "CNXV"), ('M', "CNXV"), ('H', "CJ"), ('J', "C"), ('N', "CV"), ('X', "CV"), ('Z', "CMHN"), ('O', "CVO")];

/// Devanagari orthotactic check: a beam result must be a well formed word.
fn fsm_ok(w: &str) -> bool {
    let mut p = '^';
    for c in w.chars() {
        let k = if "कखगघङचछजझञटठडढणतथदधनपफबभमयरलवशषसहळ".contains(c) {
            'C'
        } else if "अआइईउऊऋएऐओऔ".contains(c) {
            'V'
        } else if "ािीुूृेैोौ".contains(c) {
            'M'
        } else if c == '्' {
            'H'
        } else if c == '\u{200d}' {
            'J'
        } else if c == 'ं' || c == 'ँ' {
            'N'
        } else if c == 'ः' {
            'X'
        } else if c == '़' {
            'Z'
        } else {
            'O'
        };
        let ok = FSM_OK.iter().find(|(a, _)| *a == p).map_or(false, |(_, s)| s.contains(k));
        if !ok {
            return false;
        }
        p = k;
    }
    p != '^'
}

fn drop_last(s: &str, n: usize) -> &str {
    let cs = s.chars().count();
    if n >= cs {
        return "";
    }
    let end = s.char_indices().nth(cs - n).map_or(s.len(), |(i, _)| i);
    &s[..end]
}

pub struct Hybrid {
    lex: Lex,
    direct: HashMap<String, Vec<String>>,
    definitive: HashSet<String>,
    net: Seq2Seq,
    p: Params,
    suffixes: Vec<(String, String)>,
    join: HashSet<String>,
    keep: HashSet<String>,
    s2i: HashMap<String, usize>,
    t2i: HashMap<char, usize>,
    tgt: Vec<String>,
    max_src: usize,
    rev: bool,
    rev_src: bool,
    lower: bool,
    cache: Mutex<HashMap<String, Vec<Ranked>>>,
}

const VERB_CHHU: [&str; 5] = ["छौं", "छौँ", "छौ", "छु", "छ"];

impl Hybrid {
    pub fn new(lex_tsv: &str, direct_tsv: &str, meta: &str, weights: Vec<u8>) -> Result<Hybrid, String> {
        Hybrid::with_lex(Lex::parse(lex_tsv), direct_tsv, meta, weights)
    }

    pub fn with_lex(lex: Lex, direct_tsv: &str, meta: &str, weights: Vec<u8>) -> Result<Hybrid, String> {
        let m = parse_meta(meta)?;
        let w = Weights::parse(weights)?;
        let net = Seq2Seq::new(&w, m.d, m.h, m.enc, m.dec, m.tgt.len());
        let mut direct = HashMap::new();
        let mut definitive = HashSet::new();
        for l in direct_tsv.lines() {
            let mut p = l.split('\t');
            let Some(r) = p.next() else { continue };
            let mut v: Vec<String> = p.map(str::to_string).collect();
            if v.is_empty() {
                continue;
            }
            if let Some(rest) = v[0].strip_prefix('!') {
                v[0] = rest.to_string();
                definitive.insert(r.to_string());
            }
            direct.insert(r.to_string(), v);
        }
        let lower = m.src.len() < 50;
        let s2i = m.src.iter().enumerate().map(|(i, c)| (c.clone(), i)).collect();
        let mut t2i = HashMap::new();
        for (i, t) in m.tgt.iter().enumerate() {
            let mut it = t.chars();
            if let (Some(c), None) = (it.next(), it.next()) {
                t2i.insert(c, i);
            }
        }
        Ok(Hybrid {
            lex,
            direct,
            definitive,
            net,
            p: Params::from(&m.params),
            suffixes: m.suffixes,
            join: m.join,
            keep: m.keep,
            s2i,
            t2i,
            tgt: m.tgt,
            max_src: m.max_src,
            rev: m.rev,
            rev_src: m.rev_src,
            lower,
            cache: Mutex::new(HashMap::new()),
        })
    }

    pub fn word_count(&self) -> usize {
        self.lex.len()
    }

    pub fn is_definitive(&self, roman: &str) -> bool {
        self.definitive.contains(roman)
    }

    pub(crate) fn direct_first(&self, roman: &str) -> Option<&str> {
        self.direct.get(roman).and_then(|v| v.first()).map(String::as_str)
    }

    pub(crate) fn ctx_params(&self) -> (f64, f64, f64, f64, Option<f64>) {
        (self.p.ctx_beta, self.p.ctx_margin, self.p.ctx_unk, self.p.ctx_temp, self.p.ctx_min_lp)
    }

    pub(crate) fn lm_params(&self) -> (f64, f64, f64, f64) {
        (self.p.lm_mu, self.p.lm_skel, self.p.lm_margin, self.p.lm_lam)
    }

    // ------------------------------------------------------------ neural primitives

    fn encode_ids(&self, word: &str) -> Vec<usize> {
        encode_src_ids(&self.s2i, word, "<ne>", self.lower, self.rev_src, self.max_src)
    }

    fn encode(&self, word: &str) -> crate::net::Enc {
        let ids = self.encode_ids(word);
        self.net.encode(&ids)
    }

    fn score(&self, e: &crate::net::Enc, cands: &[String]) -> Vec<f64> {
        let mut out = vec![-1e9f64; cands.len()];
        let mut seqs: Vec<Vec<usize>> = Vec::new();
        let mut at: Vec<usize> = Vec::new();
        for (i, c) in cands.iter().enumerate() {
            if let Some(t) = encode_tgt_ids(&self.t2i, c, self.rev) {
                seqs.push(t);
                at.push(i);
            }
        }
        if seqs.is_empty() {
            return out;
        }
        for (s, &i) in self.net.score(e, &seqs).into_iter().zip(&at) {
            out[i] = s as f64;
        }
        out
    }

    fn beam(&self, e: &crate::net::Enc, k: usize) -> Vec<(String, f64)> {
        self.net
            .beam(e, k)
            .into_iter()
            .map(|(ids, s)| (decode_tgt_ids(&self.tgt, &ids, self.rev), s as f64))
            .collect()
    }

    fn fill_scores(&self, pool: &mut Pool, e: &crate::net::Enc) {
        let todo: Vec<usize> = (0..pool.items.len()).filter(|&i| pool.items[i].lp.is_none()).collect();
        if todo.is_empty() {
            return;
        }
        let names: Vec<String> = todo.iter().map(|&i| pool.items[i].n.clone()).collect();
        for (s, &i) in self.score(e, &names).into_iter().zip(&todo) {
            pool.items[i].lp = Some(s);
        }
    }

    // ------------------------------------------------------------ lexicon candidates

    fn lex_cands(&self, roman: &str) -> Vec<(String, Kind, f64)> {
        let p = &self.p;
        let mut out: Vec<(String, Kind, f64)> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        let k = rkey(roman);
        for w in self.lex.full(&k).take(p.n_full) {
            if seen.insert(w.to_string()) {
                out.push((w.to_string(), Kind::Lex, self.lex.freq(w).unwrap_or(0) as f64));
            }
        }
        for w in self.lex.nn(&k).take(p.n_nn) {
            if seen.insert(w.to_string()) {
                out.push((w.to_string(), Kind::LexNn, self.lex.freq(w).unwrap_or(0) as f64));
            }
        }
        let rl: String = roman.to_lowercase().chars().filter(|c| c.is_ascii_lowercase()).collect();
        for (sr, sd) in &self.suffixes {
            if rl.ends_with(sr.as_str()) && rl.len() - sr.len() >= 2 {
                let stem_r = &rl[..rl.len() - sr.len()];
                let sk = rkey(stem_r);
                if sk.is_empty() {
                    continue;
                }
                let mut stems: Vec<&str> = self.lex.full(&sk).take(p.n_stem).collect();
                for w in self.lex.nn(&sk).take(2) {
                    if !stems.contains(&w) {
                        stems.push(w);
                    }
                }
                if let Some(ds) = self.direct.get(stem_r) {
                    for w in ds {
                        let ws = w.as_str();
                        if !stems.contains(&ws) {
                            stems.push(ws);
                        }
                    }
                }
                for st in stems {
                    if self.join.contains(st) {
                        continue;
                    }
                    let w = format!("{st}{sd}");
                    if seen.contains(&w) {
                        continue;
                    }
                    let fs = self.lex.freq(st).map(|x| x as f64).unwrap_or(500.0);
                    let f = match self.lex.freq(&w) {
                        Some(fw) => (fw as f64).max(fs),
                        None => fs,
                    };
                    seen.insert(w.clone());
                    out.push((w, Kind::Comp, f));
                }
            }
        }
        out
    }

    fn comp2_cands(&self, roman: &str) -> Vec<(String, f64)> {
        let rl: String = roman.to_lowercase().chars().filter(|c| c.is_ascii_lowercase()).collect();
        let mut out: Vec<(String, f64)> = Vec::new();
        if rl.len() < 9 {
            return out;
        }
        for i in 3..rl.len() - 2 {
            for x in self.lex.full(&rkey(&rl[..i])).take(2) {
                for y in self.lex.full(&rkey(&rl[i..])).take(2) {
                    let w = format!("{x}{y}");
                    if x.chars().count() >= 2 && y.chars().count() >= 2 && !out.iter().any(|o| o.0 == w) {
                        let f = self.lex.freq(x).unwrap_or(0).min(self.lex.freq(y).unwrap_or(0)) as f64;
                        out.push((w, f));
                    }
                }
            }
        }
        out
    }

    // ------------------------------------------------------------ orthography

    fn freq0(&self, w: &str) -> f64 {
        self.lex.freq(w).unwrap_or(0) as f64
    }

    fn cb_snap(&self, n: &str, w: &str) -> String {
        if !w.is_empty() && n.chars().count() >= 3 && !n.contains('ँ') && !n.contains('ं') {
            if let Some(cb) = self.lex.cbsnap(n) {
                const VERB_END: [&str; 8] = ["छौँ", "यौँ", "ेनौँ", "एँ", "ेँ", "थेँ", "ऊँ", "औँ"];
                if cb != n && !VERB_END.iter().any(|s| cb.ends_with(s)) {
                    if let Some(fa) = self.lex.freq(cb) {
                        let fb = self.lex.freq(n).unwrap_or(0).max(1) as f64;
                        if fa as f64 >= self.p.snap_min && (fa as f64) >= 2.5 * fb {
                            let rk_n = rkey(w).chars().filter(|&c| c == 'n' || c == 'm').count();
                            let dk_n = dkey(n).chars().filter(|&c| c == 'n' || c == 'm').count();
                            if rk_n <= dk_n {
                                return cb.to_string();
                            }
                        }
                    }
                }
            }
        }
        n.to_string()
    }

    fn canon(&self, n0: &str, kind: Kind, w: &str, lp: f64) -> String {
        if kind == Kind::Direct {
            return self.cb_snap(n0, w);
        }
        let mut n = n0.to_string();
        if n == "गरो" {
            return "गाह्रो".to_string();
        }
        if w.contains("irahechh") || w.contains("irahex") {
            for s in VERB_CHHU {
                if let Some(rest) = n.strip_suffix(s) {
                    if rest.ends_with("िरहे") {
                        return format!("{rest}को {s}");
                    }
                    break;
                }
            }
        }
        let wl = w.to_lowercase();
        if wl == "sorry" && n == "सोरी" {
            return "सरी".to_string();
        }
        if n.ends_with("उन्छु") {
            n = format!("{}उँछु", drop_last(&n, 4));
        }
        if let Some(rest) = n.strip_prefix("तपाईँ") {
            return format!("तपाईं{rest}");
        }
        if n.starts_with("तपाई") && !n.starts_with("तपाईं") {
            return format!("तपाईं{}", &n["तपाई".len()..]);
        }
        for s in ["र", "को", "का", "की", "कै", "न", "पछि", "मा", "छ", "थियो", ""] {
            if let Some(rest) = n.strip_suffix(s) {
                if let Some(head) = rest.strip_suffix("ये") {
                    if head.chars().last().map_or(false, |c| "ािीुूगभआ".contains(c)) {
                        let alt = format!("{head}ए{s}");
                        if self.freq0(&alt) >= self.freq0(&n) {
                            n = alt;
                        }
                        break;
                    }
                }
            }
        }
        if n.ends_with("द्") {
            let stem = drop_last(&n, 1);
            if self.freq0(stem) >= 2.0 * self.freq0(&n) && self.freq0(stem) >= 200.0 {
                n = stem.to_string();
            }
        }
        if ["hru", "hrule", "hrulai", "hruko", "hruma", "hrubata"].iter().any(|x| wl.ends_with(x)) && n.chars().count() >= 5 && n.contains("हरु") {
            const SUF: [&str; 12] = ["लाई", "मा", "को", "का", "की", "ले", "बाट", "सँग", "सित", "देखि", "सम्म", "प्रति"];
            let mut from = 0;
            while let Some(pos) = n[from..].find("हरु") {
                let at = from + pos;
                let rest = &n[at + "हरु".len()..];
                if rest.is_empty() || SUF.contains(&rest) {
                    n = format!("{}हरू{}", &n[..at], rest);
                    break;
                }
                from = at + "हरु".len();
            }
        }
        let has_nasal_cluster = {
            let b: Vec<char> = wl.chars().collect();
            b.windows(2).any(|p| p[0] == 'm' && "kgcjtdnpbsh".contains(p[1]))
        };
        if (["ii", "ee", "oo", "uu", "ng"].iter().any(|x| wl.contains(x)) || has_nasal_cluster) && lp > -1.8 {
            return n;
        }
        if wl.contains("sh") && (n.contains('श') || n.contains('ष')) && lp > -1.2 {
            return n;
        }
        if let Some(alt) = self.lex.snap(&hdkey(&n)) {
            if alt != n {
                if let Some(fa) = self.lex.freq(alt) {
                    if fa as f64 >= self.p.snap_min && self.freq0(&n) < self.p.snap_ratio * fa as f64 {
                        return alt.to_string();
                    }
                }
            }
        }
        self.cb_snap(&n, w)
    }

    fn base(&self, f: f64) -> f64 {
        let p = &self.p;
        if f >= p.fmin {
            p.lam * f.ln_1p() + p.mu - if f <= p.gen_max { p.gen_pen } else { 0.0 }
        } else {
            p.oov
        }
    }

    fn prior(&self, w: &str, kind: Kind, f: f64, lp: f64, rk_w: &str, strong: bool) -> f64 {
        let p = &self.p;
        match kind {
            Kind::Beam => match self.lex.freq(w) {
                Some(fw) if !(strong && dkey(w) != rk_w) => self.base(fw as f64),
                _ => p.oov + if lp >= p.conf_lp { p.oov_conf } else { 0.0 },
            },
            Kind::Direct => p.direct - p.direct_step * f + if lp < p.dfloor { p.dfloor - lp } else { 0.0 },
            Kind::Comp2 => self.base(f) - p.comp2_pen,
            Kind::Lex => self.base(f),
            Kind::LexNn => self.base(f) - p.nn_pen,
            Kind::Comp => match self.lex.freq(w) {
                Some(fw) => self.base(fw as f64),
                None => self.base(f) - p.comp_pen,
            },
            Kind::Alt => 0.0,
        }
    }

    fn gate(&self, n: &str, kind: Kind, lp: f64, mx: f64, bk: &str, rk_w: &str, strong: bool) -> f64 {
        let p = &self.p;
        let mut g = 0.0;
        if p.gate_k != 0.0 && matches!(kind, Kind::Lex | Kind::LexNn | Kind::Comp | Kind::Comp2) {
            g = p.gate_k * ((mx - lp) - p.gate_d).max(0.0);
            if hdkey(n) == bk {
                g *= p.gate_hm;
            }
        }
        if kind == Kind::Beam && self.lex.has(n) && !(strong && dkey(n) != rk_w) && dkey(n) != rk_w {
            g += 1.2 * ((mx - lp) - 2.4).max(0.0);
        }
        g
    }

    fn shield(&self, n: &str, kind: Kind, f: f64, pr: f64, lp: f64, mx: f64, sent: bool) -> f64 {
        let p = &self.p;
        if sent && kind != Kind::Direct && pr > 0.0 && (mx - lp) > p.sh_tau {
            let in_lex = self.lex.has(n);
            let locked = in_lex && self.freq0(n) >= p.sh_lock;
            if (!in_lex && matches!(kind, Kind::Comp | Kind::Comp2)) || (f < 15.0 && (mx - lp) > p.sh_tau.max(2.2) && !locked) {
                return pr * p.sh_att;
            }
        }
        pr
    }

    // ------------------------------------------------------------ ranking

    /// Ranked candidates for one roman word, best first (at most 12 are kept).
    pub fn rank(&self, roman: &str, sent: bool) -> Vec<Ranked> {
        let w = norm_roman(&roman.to_lowercase());
        let ck = format!("{}|{}", sent as u8, w);
        if let Some(r) = self.cache.lock().unwrap().get(&ck) {
            return r.clone();
        }
        let res = self.rank_uncached(&w, sent);
        let mut c = self.cache.lock().unwrap();
        if c.len() > 2000 {
            c.clear();
        }
        c.insert(ck, res.clone());
        res
    }

    fn rank_uncached(&self, w: &str, sent: bool) -> Vec<Ranked> {
        let p = &self.p;
        let e = self.encode(w);
        let mut pool = Pool::default();
        for (n, kind, f) in self.lex_cands(w) {
            pool.push(n, kind, f, None);
        }
        if let Some(ds) = self.direct.get(w) {
            for (pos, n) in ds.iter().enumerate() {
                pool.push(n.clone(), Kind::Direct, pos as f64, None);
            }
        }
        self.fill_scores(&mut pool, &e);
        let a = alt_roman(w);
        let alt = a != w;
        let ea = if alt { Some(self.encode(&a)) } else { None };
        if let Some(ea) = &ea {
            for (n, kind, f) in self.lex_cands(&a) {
                if !pool.has(&n) {
                    pool.push(n, kind, f, None);
                }
            }
            self.fill_scores(&mut pool, &e);
            let names: Vec<String> = pool.items.iter().map(|i| i.n.clone()).collect();
            for (s, it) in self.score(ea, &names).into_iter().zip(pool.items.iter_mut()) {
                it.lp = Some(it.lp.unwrap_or(-1e9).max(s - p.alt_pen));
            }
        }
        let mx = pool.items.iter().map(|i| i.lp.unwrap_or(-1e9)).fold(-1e9, f64::max);
        let thr = if sent { p.beam_thr.max(p.sh_beam) } else { p.beam_thr };
        if pool.items.is_empty() || (!sent && pool.items.len() < 3) || mx < thr {
            let c2: Vec<(String, f64)> = self.comp2_cands(w).into_iter().filter(|(n, _)| !pool.has(n)).collect();
            for (n, f) in c2 {
                pool.push(n, Kind::Comp2, f, None);
            }
            self.fill_scores(&mut pool, &e);
            let mut add_w: Vec<String> = Vec::new();
            for (n, lp) in self.beam(&e, p.k) {
                if let Some(&i) = pool.idx.get(&n) {
                    let cur = pool.items[i].lp.unwrap_or(-1e9);
                    pool.items[i].lp = Some(if alt { cur.max(lp) } else { lp });
                } else if fsm_ok(&n) {
                    pool.push(n.clone(), Kind::Beam, 0.0, Some(lp));
                    add_w.push(n);
                }
            }
            if let Some(ea) = &ea {
                let mut add_a: Vec<String> = Vec::new();
                for (n, lp) in self.beam(ea, p.k) {
                    let lp = lp - p.alt_pen;
                    if let Some(&i) = pool.idx.get(&n) {
                        let cur = pool.items[i].lp.unwrap_or(-1e9);
                        pool.items[i].lp = Some(cur.max(lp));
                    } else if fsm_ok(&n) {
                        pool.push(n.clone(), Kind::Beam, 0.0, Some(lp));
                        add_a.push(n);
                    }
                }
                if !add_a.is_empty() {
                    for (s, n) in self.score(&e, &add_a).into_iter().zip(&add_a) {
                        let i = pool.idx[n];
                        pool.items[i].lp = Some(pool.items[i].lp.unwrap_or(-1e9).max(s));
                    }
                }
                if !add_w.is_empty() {
                    for (s, n) in self.score(ea, &add_w).into_iter().zip(&add_w) {
                        let i = pool.idx[n];
                        pool.items[i].lp = Some(pool.items[i].lp.unwrap_or(-1e9).max(s - p.alt_pen));
                    }
                }
            }
        }

        // pick the best-scoring spelling per canonical form
        let (mut gmx, mut gbn) = (-1e9f64, None::<&str>);
        let (mut strong, mut short_nasal, mut chhu) = (false, false, false);
        for it in &pool.items {
            let lp = it.lp.unwrap_or(-1e9);
            if lp > gmx {
                gmx = lp;
                gbn = Some(&it.n);
            }
            if it.kind == Kind::Lex && it.f >= 500.0 && lp >= -1.8 {
                strong = true;
            }
            if it.kind == Kind::Lex && it.f >= 50.0 && !it.n.contains("ाँ") && (it.n.contains('ं') || it.n.contains("ण्ड") || it.n.contains("न्द")) {
                short_nasal = true;
            }
            if it.n.ends_with("छु") || it.n.ends_with("उन्छु") {
                chhu = true;
            }
        }
        let an = {
            let b = w.as_bytes();
            b.windows(3).any(|t| t[0] == b'a' && t[1] == b'n' && matches!(t[2], b's' | b'j' | b'd'))
        };
        short_nasal = short_nasal && !w.contains("aa") && an;
        chhu = chhu && (w.ends_with("chhu") || w.ends_with("xu"));
        let gbk = gbn.map(hdkey).unwrap_or_default();
        let rk_w = rkey(w);
        gmx = gmx.max(-25.0);
        let mut best: Vec<(String, f64, Kind)> = Vec::new();
        let mut bidx: HashMap<String, usize> = HashMap::new();
        let mut set = |best: &mut Vec<(String, f64, Kind)>, key: &str, sc: f64, kind: Kind, margin: f64| {
            match bidx.get(key) {
                None => {
                    bidx.insert(key.to_string(), best.len());
                    best.push((key.to_string(), sc, kind));
                }
                Some(&i) => {
                    if sc - margin > best[i].1 {
                        best[i].1 = sc;
                        best[i].2 = kind;
                    }
                }
            }
        };
        for it in &pool.items {
            let lp = it.lp.unwrap_or(-1e9);
            let m = self.canon(&it.n, it.kind, w, lp);
            let f_eff = if w == "pani" && it.n == "पानी" && it.kind == Kind::Direct && it.f == 0.0 { 1.0 } else { it.f };
            let pr = self.prior(&it.n, it.kind, f_eff, lp, &rk_w, strong);
            let mut sc = lp + self.shield(&it.n, it.kind, f_eff, pr, lp, gmx, sent) - self.gate(&it.n, it.kind, lp, gmx, &gbk, &rk_w, strong);
            if short_nasal && it.n.contains("ाँ") {
                sc -= 1.2;
            }
            if chhu {
                if m.ends_with("छु") {
                    sc += 3.0;
                } else if m.ends_with("ला") {
                    sc -= 8.0;
                }
            }
            if it.kind != Kind::Direct {
                if let Some(g) = gbn {
                    let tail = |s: &str| s.chars().skip(1).collect::<String>();
                    if it.n != g && w.contains('b') && !w.contains('v') && !w.contains('w') {
                        let (gt, nt) = (tail(g), tail(&it.n));
                        if gt.contains('ब') && !gt.contains('व') && nt.contains('व') && !nt.contains('ब') && gmx > -0.65 && (gmx - lp) > 1.2 && it.f < 100.0 {
                            sc -= 2.0 * (gmx - lp);
                        }
                    }
                }
            }
            set(&mut best, &m, sc, it.kind, 0.0);
            if m != it.n {
                set(&mut best, &it.n, sc - 0.15, it.kind, -0.0);
            }
        }
        if !sent && !best.is_empty() {
            let mut top = (best[0].0.clone(), best[0].1);
            for b in &best {
                if b.1 > top.1 {
                    top = (b.0.clone(), b.1);
                }
            }
            if top.0.contains('\u{0901}') {
                let alt_n = top.0.replace('\u{0901}', "\u{0902}");
                if !bidx.contains_key(&alt_n) {
                    best.push((alt_n, top.1 - 0.85, Kind::Alt));
                }
            }
        }
        let mut lst: Vec<Ranked> = best.into_iter().map(|(word, score, kind)| Ranked { word, score, kind }).collect();
        lst.sort_by(|a, b| b.score.partial_cmp(&a.score).unwrap_or(std::cmp::Ordering::Equal));
        lst.truncate(12);
        lst
    }

    pub(crate) fn lex_freq(&self, w: &str) -> u32 {
        self.lex.freq(w).unwrap_or(0)
    }

    pub(crate) fn is_join(&self, w: &str) -> bool {
        self.join.contains(w)
    }

    pub(crate) fn join_hon(&self) -> bool {
        self.p.join_hon
    }

    pub(crate) fn set_join_hon(&mut self, join_hon: bool) {
        self.p.join_hon = join_hon;
    }

    /// Words that should be converted: letters only, not an acronym and not a known English word.
    pub fn is_word(&self, t: &str) -> bool {
        let mut cs = t.chars();
        match cs.next() {
            Some(c) if c.is_ascii_alphabetic() => {}
            _ => return false,
        }
        if !t.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '\'') || t.chars().any(|c| c.is_ascii_digit()) {
            return false;
        }
        if self.keep.contains(t.to_lowercase().trim_end_matches('\'')) {
            return false;
        }
        !(t.chars().count() >= 2 && t == t.to_uppercase())
    }
}

fn encode_src_ids(
    s2i: &HashMap<String, usize>,
    word: &str,
    lang_tag: &str,
    lower: bool,
    rev_src: bool,
    max_src: usize,
) -> Vec<usize> {
    let w = if lower { word.to_lowercase() } else { word.to_string() };
    let mut chars = Vec::new();
    for c in w.chars() {
        if let Some(&i) = s2i.get(c.to_string().as_str()) {
            chars.push(i);
        }
    }
    if rev_src {
        chars.reverse();
    }
    let mut ids = Vec::with_capacity(chars.len() + 1);
    ids.push(s2i[lang_tag]);
    ids.extend(chars);
    ids.truncate(max_src);
    ids
}

fn encode_tgt_ids(t2i: &HashMap<char, usize>, cand: &str, rev: bool) -> Option<Vec<usize>> {
    let mut cs: Vec<char> = cand.chars().collect();
    if rev {
        cs.reverse();
    }
    if cs.len() > 32 {
        return None;
    }
    let mut t = Vec::with_capacity(cs.len() + 2);
    t.push(1);
    for ch in &cs {
        t.push(*t2i.get(ch)?);
    }
    t.push(2);
    Some(t)
}

fn decode_tgt_ids(tgt: &[String], ids: &[usize], rev: bool) -> String {
    let w: String = ids.iter().map(|&t| tgt[t].as_str()).collect();
    if rev {
        w.chars().rev().collect()
    } else {
        w
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_meta(extra: &str) -> String {
        let mut lines = vec![
            "d\t256".to_string(),
            "h\t8".to_string(),
            "enc\t6".to_string(),
            "dec\t2".to_string(),
            "max_src\t34".to_string(),
        ];
        if !extra.is_empty() {
            lines.push(extra.to_string());
        }
        lines.push("#src".to_string());
        for s in ["<pad>", "<ne>", "<hi>"] {
            lines.push(s.to_string());
        }
        for c in 'a'..='z' {
            lines.push(c.to_string());
        }
        lines.push("#tgt".to_string());
        for s in ["<pad>", "<bos>", "<eos>"] {
            lines.push(s.to_string());
        }
        for c in "नमस्तेपालरोधन्यबदवि्ािु".chars() {
            let s = c.to_string();
            if !lines.contains(&s) {
                lines.push(s);
            }
        }
        lines.join("\n")
    }

    #[test]
    fn parse_meta_rev_defaults_and_overrides() {
        let m_default = parse_meta(&sample_meta("")).unwrap();
        assert!(!m_default.rev);
        assert!(!m_default.rev_src);

        let m_rev = parse_meta(&sample_meta("rev\ttrue")).unwrap();
        assert!(m_rev.rev);
        assert!(m_rev.rev_src);

        let m_legacy = parse_meta(&sample_meta("rev\ttrue\nrev_src\tfalse")).unwrap();
        assert!(m_legacy.rev);
        assert!(!m_legacy.rev_src);

        let m_num = parse_meta(&sample_meta("rev\t1\nrev_src\t0")).unwrap();
        assert!(m_num.rev);
        assert!(!m_num.rev_src);
    }

    #[test]
    fn r2l_source_and_target_reversal_parity() {
        let m = parse_meta(&sample_meta("rev\ttrue")).unwrap();
        let s2i: HashMap<String, usize> = m.src.iter().enumerate().map(|(i, c)| (c.clone(), i)).collect();
        let mut t2i = HashMap::new();
        for (i, t) in m.tgt.iter().enumerate() {
            let mut it = t.chars();
            if let (Some(c), None) = (it.next(), it.next()) {
                t2i.insert(c, i);
            }
        }
        let words = [
            ("namaste", "नमस्ते"),
            ("nepal", "नेपाल"),
            ("ramro", "राम्रो"),
            ("dhanyabad", "धन्यवाद"),
            ("bidyalaya", "विद्यालय"),
        ];
        for (roman, dev) in words {
            let ids = encode_src_ids(&s2i, roman, "<ne>", true, true, 34);
            let toks: Vec<&str> = ids.iter().map(|&i| m.src[i].as_str()).collect();
            let mut expected = vec!["<ne>".to_string()];
            for c in roman.chars().rev() {
                expected.push(c.to_string());
            }
            let expected_refs: Vec<&str> = expected.iter().map(String::as_str).collect();
            assert_eq!(toks, expected_refs, "src tokens for {roman}");

            let tgt_ids = encode_tgt_ids(&t2i, dev, true).unwrap();
            assert_eq!(tgt_ids[0], 1);
            assert_eq!(*tgt_ids.last().unwrap(), 2);
            let inner = &tgt_ids[1..tgt_ids.len() - 1];
            assert_eq!(decode_tgt_ids(&m.tgt, inner, true), dev, "tgt roundtrip for {dev}");
        }

        // Exact token check for namaste + uppercase/filter/truncation consistency
        let ids_namaste = encode_src_ids(&s2i, "Namaste!", "<ne>", true, true, 34);
        let toks_namaste: Vec<&str> = ids_namaste.iter().map(|&i| m.src[i].as_str()).collect();
        assert_eq!(toks_namaste, vec!["<ne>", "e", "t", "s", "a", "m", "a", "n"]);

        let ids_trunc = encode_src_ids(&s2i, "Namaste!", "<ne>", true, true, 5);
        let toks_trunc: Vec<&str> = ids_trunc.iter().map(|&i| m.src[i].as_str()).collect();
        assert_eq!(toks_trunc, vec!["<ne>", "e", "t", "s", "a"]);

        // Legacy rev=true, rev_src=false keeps source forward while reversing target
        let ids_legacy = encode_src_ids(&s2i, "namaste", "<ne>", true, false, 34);
        let toks_legacy: Vec<&str> = ids_legacy.iter().map(|&i| m.src[i].as_str()).collect();
        assert_eq!(toks_legacy, vec!["<ne>", "n", "a", "m", "a", "s", "t", "e"]);
    }

    #[test]
    fn fsm_rejects_hindi_candra_o_in_nepali() {
        for bad in ["डॉक्टर", "ऑफिस", "रॉयल", "कॉलेज", "जॉन", "ऑस्ट्रेलिया"] {
            assert!(!fsm_ok(bad), "Nepali fsm_ok should reject {bad}");
        }
        for good in ["डोक्टर", "ओफिस", "रोयल", "कलेज", "भिक्टोरिया", "काठमाडौँ"] {
            assert!(fsm_ok(good), "Nepali fsm_ok should accept {good}");
        }
    }

    #[test]
    fn params_ctx_calibration_and_lm_defaults_and_guards() {
        let m_empty = parse_meta(&sample_meta("")).unwrap();
        let p_def = Params::from(&m_empty.params);
        assert_eq!(p_def.ctx_temp, 1.0);
        assert_eq!(p_def.ctx_min_lp, None);
        assert_eq!(p_def.lm_mu, 0.0);
        assert_eq!(p_def.lm_skel, 0.0);
        assert_eq!(p_def.lm_margin, 4.0);
        assert_eq!(p_def.lm_lam, 0.85);

        let m_cal = parse_meta(&sample_meta(
            "p\tctx_margin\t4.5\np\tctx_temp\t1.25\np\tctx_min_lp\t-4.5\np\tlm_mu\t0.3\np\tlm_skel\t0.2\np\tlm_margin\t5.0\np\tlm_lam\t0.9",
        ))
        .unwrap();
        let p_cal = Params::from(&m_cal.params);
        assert_eq!(p_cal.ctx_margin, 4.5);
        assert_eq!(p_cal.ctx_temp, 1.25);
        assert_eq!(p_cal.ctx_min_lp, Some(-4.5));
        assert_eq!(p_cal.lm_mu, 0.3);
        assert_eq!(p_cal.lm_skel, 0.2);
        assert_eq!(p_cal.lm_margin, 5.0);
        assert_eq!(p_cal.lm_lam, 0.9);

        let m_zero = parse_meta(&sample_meta("p\tctx_temp\t0.0")).unwrap();
        assert_eq!(Params::from(&m_zero.params).ctx_temp, 1.0);
        let m_neg = parse_meta(&sample_meta("p\tctx_temp\t-2.5")).unwrap();
        assert_eq!(Params::from(&m_neg.params).ctx_temp, 1.0);
    }
}
