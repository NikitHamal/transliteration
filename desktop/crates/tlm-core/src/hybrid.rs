//! Hybrid ranking: lexicon and morphology propose candidates, the neural model scores them, and a small set of
//! orthography rules settles spelling variants. This follows the reference implementation used by the web
//! playground and the browser extension, so the three give the same answers.

use crate::freqtab::FreqTab;
use crate::keys::{
    alt_roman, dkey, has_non_trailing_run3, hdkey, is_nepali_6, is_nepali_num_suf, nepali_num_split_map, nokey,
    norm_roman, norm_roman2, rkey, split_nepali_num_suf,
};
use crate::lex::Lex;
use crate::lm::CompactLM;
use crate::net::{Seq2Seq, Weights};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Lex,
    LexNn,
    Comp,
    Comp2,
    Direct,
    KeepComp,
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
    direct_sent: f64,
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
    lm_mu: f64,
    lm_lam: f64,
    lm_margin: f64,
    ft_lam: f64,
    ft_unk: f64,
    ft_cmp: f64,
    ft_cmin: f64,
    ft_lex: f64,
    ft_off: f64,
    ft_gate: f64,
    ft_gap: f64,
}

impl Params {
    fn from(m: &HashMap<String, f64>) -> Params {
        let g = |k: &str, d: f64| m.get(k).copied().unwrap_or(d);
        let direct = g("direct", 8.0);
        Params {
            lam: g("lam", 0.5),
            mu: g("mu", 2.0),
            direct,
            direct_sent: g("direct_sent", direct).max(7.0_f64.min(direct)),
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
            dfloor: g("dfloor", -1.5).max(-1.5),
            sh_tau: g("sh_tau", 1.5),
            sh_att: g("sh_att", 0.0),
            sh_beam: g("sh_beam", -0.3),
            sh_lock: g("sh_lock", 15.0),
            lm_mu: g("lm_mu", 0.3),
            lm_lam: g("lm_lam", 0.85),
            lm_margin: g("lm_margin", 4.0),
            ft_lam: g("ft_lam", 0.6),
            ft_unk: g("ft_unk", -1.5),
            ft_cmp: g("ft_cmp", -1.5),
            ft_cmin: g("ft_cmin", 500.0),
            ft_lex: g("ft_lex", 0.0),
            ft_off: g("ft_off", 0.0),
            ft_gate: g("ft_gate", 0.0),
            ft_gap: g("ft_gap", 1.5),
        }
    }
}

struct Meta {
    model_name: Option<String>,
    d: usize,
    h: usize,
    enc: usize,
    dec: usize,
    max_src: usize,
    params: HashMap<String, f64>,
    suffixes: Vec<(String, String)>,
    join: HashSet<String>,
    keep: HashSet<String>,
    chat_keep: HashSet<String>,
    src: Vec<String>,
    tgt: Vec<String>,
}

fn parse_meta(text: &str) -> Result<Meta, String> {
    let mut m = Meta {
        model_name: None,
        d: 0,
        h: 0,
        enc: 0,
        dec: 0,
        max_src: 34,
        params: HashMap::new(),
        suffixes: vec![],
        join: HashSet::new(),
        keep: HashSet::new(),
        chat_keep: HashSet::new(),
        src: vec![],
        tgt: vec![],
    };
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
                    ["model", v] => m.model_name = Some(v.to_string()),
                    ["d", v] => m.d = v.parse().map_err(|_| "bad d")?,
                    ["h", v] => m.h = v.parse().map_err(|_| "bad h")?,
                    ["enc", v] => m.enc = v.parse().map_err(|_| "bad enc")?,
                    ["dec", v] => m.dec = v.parse().map_err(|_| "bad dec")?,
                    ["max_src", v] => m.max_src = v.parse().map_err(|_| "bad max_src")?,
                    ["p", k, v] => {
                        if let Ok(x) = v.parse::<f64>() {
                            m.params.insert(k.to_string(), x);
                        }
                    }
                    ["s", k, v] => m.suffixes.push((k.to_string(), v.to_string())),
                    ["j", w] => {
                        m.join.insert(w.to_string());
                    }
                    ["k", w] => {
                        m.keep.insert(w.to_string());
                    }
                    ["kc", w] => {
                        m.chat_keep.insert(w.to_string());
                    }
                    _ => {}
                }
            }
        }
    }
    if m.d == 0 || m.src.is_empty() || m.tgt.is_empty() {
        return Err("incomplete model.meta".into());
    }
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
    let mut prev_vf: u8 = 0;
    for c in w.chars() {
        let k = if "कखगघङचछजझञटठडढणतथदधनपफबभमयरलवशषसहळ".contains(c) {
            'C'
        } else if "अआइईउऊऋएऐओऔ".contains(c) {
            'V'
        } else if "ािीुूृेैोौॉ".contains(c) {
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
        let ok = FSM_OK.iter().find(|(a, _)| *a == p).is_some_and(|(_, s)| s.contains(k));
        if !ok {
            return false;
        }
        let vf: u8 = match c {
            'अ' => 1,
            'इ' | 'ई' => 2,
            'उ' | 'ऊ' => 3,
            'ऋ' => 4,
            'ए' | 'ऐ' => 5,
            'ओ' | 'औ' | 'ऑ' => 6,
            _ => 0,
        };
        if vf != 0 {
            if vf == prev_vf {
                return false;
            }
            prev_vf = vf;
        } else if c == 'आ' {
            if prev_vf == 7 {
                return false;
            }
            prev_vf = if prev_vf == 8 { 7 } else { 8 };
        } else if k == 'N' {
            if prev_vf == 8 {
                prev_vf = 7;
            }
        } else {
            prev_vf = 0;
        }
        p = k;
    }
    p != '^'
}

fn should_skip_doubled_suffix(st: &str, sd: &str, sk: &str, srk: &str) -> bool {
    (sd.starts_with("हरू") && (st.ends_with("हरू") || st.ends_with("हरु")))
        || (st.ends_with(sd) && (srk.is_empty() || !sk.ends_with(srk)))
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
    model_name: Option<String>,
    lex: Arc<Lex>,
    lm: Option<CompactLM>,
    freq_tab: Option<FreqTab>,
    direct: HashMap<String, Vec<String>>,
    definitive: HashSet<String>,
    net: Seq2Seq,
    p: Params,
    suffixes: Vec<(String, String)>,
    join: HashSet<String>,
    keep: HashSet<String>,
    chat_keep_words: HashSet<String>,
    chat_keep: AtomicBool,
    s2i: HashMap<String, usize>,
    t2i: HashMap<char, usize>,
    tgt: Vec<String>,
    max_src: usize,
    cache: Mutex<HashMap<String, Vec<Ranked>>>,
    #[cfg(test)]
    alt_beam_calls: std::sync::atomic::AtomicUsize,
}

const VERB_CHHU: [&str; 5] = ["छौं", "छौँ", "छौ", "छु", "छ"];

impl Hybrid {
    pub fn new(lex_tsv: &str, direct_tsv: &str, meta: &str, weights: Vec<u8>) -> Result<Hybrid, String> {
        Hybrid::with_lex(Arc::new(Lex::parse(lex_tsv)), direct_tsv, meta, weights)
    }

    pub fn with_lex(lex: impl Into<Arc<Lex>>, direct_tsv: &str, meta: &str, weights: Vec<u8>) -> Result<Hybrid, String> {
        let lex = lex.into();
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
        let s2i = m.src.iter().enumerate().map(|(i, c)| (c.clone(), i)).collect();
        let mut t2i = HashMap::new();
        for (i, t) in m.tgt.iter().enumerate() {
            let mut it = t.chars();
            if let (Some(c), None) = (it.next(), it.next()) {
                t2i.insert(c, i);
            }
        }
        Ok(Hybrid {
            model_name: m.model_name,
            lex,
            lm: None,
            freq_tab: None,
            direct,
            definitive,
            net,
            p: Params::from(&m.params),
            suffixes: m.suffixes,
            join: m.join,
            keep: m.keep,
            chat_keep_words: m.chat_keep,
            chat_keep: AtomicBool::new(true),
            s2i,
            t2i,
            tgt: m.tgt,
            max_src: m.max_src,
            cache: Mutex::new(HashMap::new()),
            #[cfg(test)]
            alt_beam_calls: std::sync::atomic::AtomicUsize::new(0),
        })
    }

    pub fn with_lm(mut self, lm: Option<CompactLM>) -> Self {
        self.lm = lm.filter(|m| !m.is_empty());
        self
    }

    pub fn with_freq_tab(mut self, freq_tab: Option<FreqTab>) -> Self {
        self.freq_tab = freq_tab;
        self
    }

    pub fn model_name(&self) -> Option<&str> {
        self.model_name.as_deref()
    }

    pub fn has_lm(&self) -> bool {
        self.lm.is_some()
    }

    pub(crate) fn lm(&self) -> Option<&CompactLM> {
        self.lm.as_ref()
    }

    pub fn has_freq_tab(&self) -> bool {
        self.freq_tab.is_some()
    }

    pub fn word_count(&self) -> usize {
        self.lex.len()
    }

    pub fn lex(&self) -> Arc<Lex> {
        Arc::clone(&self.lex)
    }

    pub fn is_definitive(&self, roman: &str) -> bool {
        self.definitive.contains(roman)
    }

    pub(crate) fn direct_map(&self) -> &HashMap<String, Vec<String>> {
        &self.direct
    }

    pub(crate) fn has_suffix_roman(&self, suf: &str) -> bool {
        self.suffixes.iter().any(|(r, _)| r == suf)
    }

    // ------------------------------------------------------------ neural primitives

    fn encode(&self, word: &str) -> crate::net::Enc {
        let mut ids = vec![self.s2i["<ne>"]];
        for c in word.to_lowercase().chars() {
            if let Some(&i) = self.s2i.get(c.to_string().as_str()) {
                ids.push(i);
            }
        }
        ids.truncate(self.max_src);
        self.net.encode(&ids)
    }

    fn score(&self, e: &crate::net::Enc, cands: &[String]) -> Vec<f64> {
        let mut out = vec![-1e9f64; cands.len()];
        let mut seqs: Vec<Vec<usize>> = Vec::new();
        let mut at: Vec<usize> = Vec::new();
        for (i, c) in cands.iter().enumerate() {
            let cs: Vec<char> = c.chars().collect();
            if cs.len() > 32 {
                continue;
            }
            let mut t = Vec::with_capacity(cs.len() + 2);
            t.push(1);
            let mut ok = true;
            for ch in &cs {
                match self.t2i.get(ch) {
                    Some(&id) => t.push(id),
                    None => {
                        ok = false;
                        break;
                    }
                }
            }
            if ok {
                t.push(2);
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
            .map(|(ids, s)| (ids.iter().map(|&t| self.tgt[t].as_str()).collect::<String>(), s as f64))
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

    fn is_active_keep(&self, k: &str) -> bool {
        self.keep.contains(k) || (self.chat_keep() && self.chat_keep_words.contains(k))
    }

    pub fn keep_stem_split(&self, roman: &str) -> Option<(String, String)> {
        let rl: String = roman.to_lowercase().chars().filter(|c| c.is_ascii_alphanumeric()).collect();
        if rl.len() < 5 || self.direct.contains_key(&rl) {
            return None;
        }
        if let Some((_, top_f)) = self.lex.full_with_freq(&rkey(&rl)).next() {
            if top_f >= 500 {
                return None;
            }
        }
        let mut best: Option<(&str, &str, &str)> = None;
        for (sr, sd) in &self.suffixes {
            if rl.ends_with(sr.as_str()) && rl.len() - sr.len() >= 3 {
                let stem_r = &rl[..rl.len() - sr.len()];
                if self.is_active_keep(stem_r)
                    && (self.chat_keep() || !self.direct.contains_key(stem_r))
                    && best.is_none_or(|(bsr, _, _)| sr.len() > bsr.len())
                {
                    best = Some((sr.as_str(), stem_r, sd.as_str()));
                }
            }
        }
        best.map(|(_, st, sd)| (st.to_string(), sd.to_string()))
    }

    fn lex_cands(&self, roman: &str) -> Vec<(String, Kind, f64)> {
        let p = &self.p;
        let mut out: Vec<(String, Kind, f64)> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        let k = rkey(roman);
        let rl: String = roman.to_lowercase().chars().filter(|c| c.is_ascii_lowercase()).collect();
        let mut keys = vec![k.clone()];
        if rl.contains("gy") && k.contains('J') {
            keys.push(k.replace('J', "gy"));
        }
        if rl.ends_with("oo") && !rl.ends_with("ooo") && k.ends_with('u') {
            let extra: Vec<String> = keys
                .iter()
                .filter(|x| x.ends_with('u'))
                .map(|x| format!("{}o", &x[..x.len() - 1]))
                .collect();
            keys.extend(extra);
        }
        if rl.len() >= 4 && rl.ends_with("am") {
            let ka = rkey(&format!("{}aun", &rl[..rl.len() - 2]));
            if !ka.is_empty() && !keys.contains(&ka) {
                keys.push(ka.clone());
            }
            if ka.ends_with('n') && ka.len() > 1 {
                let kn = ka[..ka.len() - 1].to_string();
                if !keys.contains(&kn) {
                    keys.push(kn);
                }
            }
        }
        if rl.len() >= 4 && rl.ends_with("em") {
            for suf in ["yaun", "en"] {
                let alt_k = rkey(&format!("{}{}", &rl[..rl.len() - 2], suf));
                if !alt_k.is_empty() && !keys.contains(&alt_k) {
                    keys.push(alt_k);
                }
            }
        }
        for kk in &keys {
            for (w, freq) in self.lex.full_with_freq(kk).take(p.n_full) {
                if seen.insert(w.to_string()) {
                    out.push((w.to_string(), Kind::Lex, freq as f64));
                }
            }
            for (w, freq) in self.lex.nn_with_freq(&nokey(kk)).take(p.n_nn) {
                if seen.insert(w.to_string()) {
                    out.push((w.to_string(), Kind::LexNn, freq as f64));
                }
            }
        }
        if rl.len() >= 5 && rl.ends_with("nus") {
            let nk = rkey(&format!("{}nuhos", &rl[..rl.len() - 3]));
            if !nk.is_empty() {
                let mut nh_hits: Vec<(&str, u32)> = self.lex.full_with_freq(&nk).take(p.n_full).collect();
                for (w, f) in self.lex.nn_with_freq(&nokey(&nk)).take(p.n_nn) {
                    if !nh_hits.iter().any(|(hw, _)| *hw == w) {
                        nh_hits.push((w, f));
                    }
                }
                for (w, sf) in nh_hits {
                    if let Some(stem) = w.strip_suffix("नुहोस्") {
                        let cw = format!("{stem}नुस्");
                        if seen.insert(cw.clone()) {
                            let cf = self.lex.freq(&cw).unwrap_or(0).max(sf);
                            out.push((cw, Kind::Lex, cf as f64));
                        }
                    }
                }
            }
        }
        let top_lex_freq = self.lex.full_with_freq(&k).next().map(|(_, f)| f).unwrap_or(0);
        for (sr, sd) in &self.suffixes {
            if rl.ends_with(sr.as_str()) && rl.len() - sr.len() >= 2 {
                let stem_r = &rl[..rl.len() - sr.len()];
                let sk = rkey(stem_r);
                if sk.is_empty() {
                    continue;
                }
                let dir_stems = self.direct.get(stem_r);
                let mut stems: Vec<(&str, Option<u32>, Option<usize>)> = Vec::new();
                if let Some(ds) = dir_stems {
                    for (idx, w) in ds.iter().enumerate() {
                        let ws = w.as_str();
                        if !stems.iter().any(|(s, _, _)| *s == ws) {
                            stems.push((ws, None, Some(idx)));
                        }
                    }
                }
                for (w, f) in self.lex.full_with_freq(&sk).take(p.n_stem) {
                    if !stems.iter().any(|(s, _, _)| *s == w) {
                        stems.push((w, Some(f), None));
                    }
                }
                for (w, f) in self.lex.nn_with_freq(&nokey(&sk)).take(2) {
                    if !stems.iter().any(|(s, _, _)| *s == w) {
                        stems.push((w, Some(f), None));
                    }
                }
                let promote_direct = dir_stems.is_some_and(|ds| !ds.is_empty())
                    && stem_r.len() >= 3
                    && !self.direct.contains_key(&rl)
                    && top_lex_freq < 100;
                let srk = rkey(sr);
                for (st, st_freq, dir_idx) in stems {
                    if self.join.contains(st) {
                        continue;
                    }
                    if should_skip_doubled_suffix(st, sd.as_str(), sk.as_str(), srk.as_str()) {
                        continue;
                    }
                    let w = format!("{st}{sd}");
                    if let (true, Some(idx)) = (promote_direct, dir_idx) {
                        if let Some(existing) = out.iter_mut().find(|(ow, _, _)| *ow == w) {
                            if existing.1 != Kind::Direct {
                                existing.1 = Kind::Direct;
                                existing.2 = idx as f64;
                            }
                        } else {
                            seen.insert(w.clone());
                            out.push((w, Kind::Direct, idx as f64));
                        }
                        continue;
                    }
                    if seen.contains(&w) {
                        continue;
                    }
                    let fs = st_freq.or_else(|| self.lex.freq(st)).map(|x| x as f64).unwrap_or(500.0);
                    let f = match self.lex.freq(&w) {
                        Some(fw) => (fw as f64).max(fs),
                        None => fs,
                    };
                    seen.insert(w.clone());
                    out.push((w, Kind::Comp, f));
                }
            }
        }
        if let Some((st, sd)) = self.keep_stem_split(roman) {
            let w = format!("{st}{sd}");
            if seen.insert(w.clone()) {
                out.push((w, Kind::KeepComp, 0.0));
            }
        }
        out
    }

    fn comp2_cands(&self, roman: &str) -> Vec<(String, f64)> {
        comp2_cands_with(&self.lex, roman)
    }

    // ------------------------------------------------------------ orthography

    fn freq0(&self, w: &str) -> f64 {
        self.lex.freq(w).unwrap_or(0) as f64
    }

    fn canon(&self, n0: &str, kind: Kind, w: &str, lp: f64) -> String {
        canon_with(&self.lex, &self.p, n0, kind, w, lp)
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
            Kind::KeepComp => p.direct,
            Kind::Alt => 0.0,
        }
    }

    fn gate(&self, it: &Item, lp: f64, mx: f64, bk: &str, rk_w: &str, strong: bool) -> f64 {
        let (n, kind) = (it.n.as_str(), it.kind);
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

    fn shield(&self, it: &Item, f: f64, pr: f64, lp: f64, mx: f64, sent: bool) -> f64 {
        let (n, kind) = (it.n.as_str(), it.kind);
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
        let rl = roman.to_lowercase();
        let w1 = norm_roman(&rl);
        let w2 = norm_roman2(&rl);
        let (w, elong_alt): (String, Option<String>) = if w2 != w1 {
            if (self.direct.contains_key(&w2) && !self.direct.contains_key(&w1))
                || (!self.direct.contains_key(&w1) && has_non_trailing_run3(&rl))
            {
                (w2, Some(w1))
            } else {
                (w1, Some(w2))
            }
        } else {
            (w1, None)
        };
        if let Some((digits, suf)) = split_nepali_num_suf(&w) {
            let prefix: String = digits
                .chars()
                .map(|c| if c.is_ascii_digit() { crate::DEV_DIGITS[(c as u8 - b'0') as usize] } else { c })
                .collect();
            if let Some(mapped) = nepali_num_split_map(&suf) {
                return vec![Ranked { word: format!("{prefix}{mapped}"), score: 0.0, kind: Kind::Direct }];
            }
            return self
                .rank(&suf, sent)
                .into_iter()
                .map(|mut r| {
                    r.word = format!("{prefix}{}", r.word);
                    r
                })
                .collect();
        }
        if is_nepali_num_suf(&w) && !self.direct.contains_key(&w) {
            let expanded = alt_roman(&w);
            if expanded != w {
                return self.rank(&expanded, sent);
            }
        }
        let ck = match &elong_alt {
            Some(ea) => format!("{}|{}|{}", sent as u8, w, ea),
            None => format!("{}|{}", sent as u8, w),
        };
        if let Some(r) = self.cache.lock().unwrap().get(&ck) {
            return r.clone();
        }
        let res = self.rank_uncached(&w, elong_alt.as_deref(), sent);
        let mut c = self.cache.lock().unwrap();
        if c.len() > 2000 {
            c.clear();
        }
        c.insert(ck, res.clone());
        res
    }

    /// Ranked candidates with optional previous Devanagari word context rescoring (v8 bigram LM).
    pub fn rank_with_context(&self, roman: &str, prev_word: Option<&str>, sent: bool) -> Vec<Ranked> {
        let mut cands = self.rank(roman, sent);
        let Some(prev) = prev_word.filter(|p| !p.is_empty()) else {
            return cands;
        };
        let Some(lm) = &self.lm else {
            return cands;
        };
        if self.p.lm_mu <= 0.0 || cands.len() < 2 || self.join.contains(&cands[0].word) {
            return cands;
        }
        let rl = roman.to_ascii_lowercase();
        if matches!(rl.as_str(), "ma" | "k" | "baba" | "paani" | "sir") {
            return cands;
        }
        if self.definitive.contains(&rl)
            && self.direct.get(&rl).and_then(|v| v.first()).map(String::as_str) == Some(cands[0].word.as_str())
        {
            return cands;
        }
        let top = cands[0].score;
        let mut eligible = 0usize;
        for c in cands.iter_mut() {
            if eligible >= 5 {
                break;
            }
            if top - c.score <= self.p.lm_margin && !self.join.contains(&c.word) {
                c.score += self.p.lm_mu * lm.lp(Some(prev), &c.word, self.p.lm_lam);
                eligible += 1;
            }
        }
        if eligible > 1 {
            cands.sort_by(|a, b| b.score.partial_cmp(&a.score).unwrap_or(std::cmp::Ordering::Equal));
        }
        cands
    }

    /// Fast neural-free path for exact curated `direct_ne.tsv` words with no alternate roman view.
    /// Preserves 100% Top-1 agreement across all 944 `direct_ne.tsv` entries while keeping
    /// homograph competitors from `lex_cands` in Top-8 for `rerank_candidates`, cutting
    /// uncached latency on common Nepali words from ~3.0ms -> <0.05ms.
    fn try_direct_fast_path(&self, w: &str, elong_alt: Option<&str>, sent: bool) -> Option<Vec<Ranked>> {
        if elong_alt.is_some() {
            return None;
        }
        let ds = self.direct.get(w)?;
        if ds.is_empty() {
            return None;
        }
        let a = alt_roman(w);
        let wb = w.as_bytes();
        let is_direct_trail_vv = wb.len() >= 3
            && wb[wb.len() - 1] == wb[wb.len() - 2]
            && matches!(wb[wb.len() - 1], b'a' | b'e' | b'i' | b'o' | b'u')
            && a == w[..w.len() - 1];
        if a != w && !is_direct_trail_vv {
            return None;
        }

        let mut best: Vec<(String, f64, Kind)> = Vec::with_capacity(12);
        let mut seen: HashMap<String, usize> = HashMap::with_capacity(16);

        // Curated direct entries lead with clean spacing so contextual reranker can still flip homographs.
        let top_base = 10.0f64;
        for (pos, n) in ds.iter().enumerate() {
            let eff_pos = if w == "pani" && n == "पानी" && pos == 0 { 1.0 } else { pos as f64 };
            let sc = top_base - 0.85 * eff_pos;
            if !seen.contains_key(n) {
                seen.insert(n.clone(), best.len());
                best.push((n.clone(), sc, Kind::Direct));
            }
        }

        // Include phonetic lexicon candidates so homographs (जान/जना, काम/कम, कता/कथा, आए/आएँ) stay in Top-8.
        let lex_cap = if sent { top_base - 3.00 } else { top_base - 2.20 };
        for (n, kind, f) in self.lex_cands(w) {
            let m = self.canon(&n, kind, w, -0.5);
            if seen.contains_key(&m) {
                continue;
            }
            let lf = self
                .freq_tab
                .as_ref()
                .and_then(|ft| ft.logf(&n))
                .unwrap_or_else(|| f.max(1.0).ln());
            // Keep high-frequency homographs within ~0.7..2.5 of top_base so contextual deltas (+3.0..+6.5) win cleanly.
            let sc = (5.4 + 0.18 * lf).min(lex_cap);
            seen.insert(m.clone(), best.len());
            best.push((m, sc, kind));
        }

        if !sent && !best.is_empty() {
            let top_word = best[0].0.clone();
            let top_sc = best[0].1;
            if top_word.contains('\u{0901}') {
                let alt_n = top_word.replace('\u{0901}', "\u{0902}");
                if !seen.contains_key(&alt_n) {
                    best.push((alt_n, top_sc - 0.85, Kind::Alt));
                }
            }
        }

        let mut lst: Vec<Ranked> = best
            .into_iter()
            .map(|(word, score, kind)| Ranked { word, score, kind })
            .collect();
        lst.sort_by(|a, b| b.score.partial_cmp(&a.score).unwrap_or(std::cmp::Ordering::Equal));
        lst.truncate(12);
        Some(lst)
    }

    fn rank_uncached(&self, w: &str, elong_alt: Option<&str>, sent: bool) -> Vec<Ranked> {
        if let Some(fast) = self.try_direct_fast_path(w, elong_alt, sent) {
            return fast;
        }
        let p = &self.p;
        let e = self.encode(w);
        let mut pool = Pool::default();
        for (n, kind, f) in self.lex_cands(w) {
            let lp = if kind == Kind::KeepComp { Some(0.0) } else { None };
            pool.push(n, kind, f, lp);
        }
        if let Some(ds) = self.direct.get(w) {
            for (pos, n) in ds.iter().enumerate() {
                pool.push(n.clone(), Kind::Direct, pos as f64, None);
            }
        }
        self.fill_scores(&mut pool, &e);
        let mut alt_views: Vec<String> = Vec::new();
        if let Some(ea_w) = elong_alt {
            if ea_w != w {
                alt_views.push(ea_w.to_string());
            }
        }
        let a = alt_roman(w);
        let wb = w.as_bytes();
        let is_direct_trail_vv = self.direct.contains_key(w)
            && wb.len() >= 3
            && wb[wb.len() - 1] == wb[wb.len() - 2]
            && matches!(wb[wb.len() - 1], b'a' | b'e' | b'i' | b'o' | b'u')
            && a == w[..w.len() - 1];
        if a != w && !is_direct_trail_vv && !alt_views.contains(&a) {
            alt_views.push(a);
        }
        if !alt_views.is_empty() {
            for av in &alt_views {
                for (n, kind, f) in self.lex_cands(av) {
                    if !pool.has(&n) {
                        let lp = if kind == Kind::KeepComp { Some(0.0) } else { None };
                        pool.push(n, kind, f, lp);
                    }
                }
                if let Some(ds) = self.direct.get(av.as_str()) {
                    for (pos, n) in ds.iter().enumerate() {
                        if let Some(&i) = pool.idx.get(n) {
                            if pos == 0 && pool.items[i].kind != Kind::Direct {
                                pool.items[i].kind = Kind::Direct;
                                pool.items[i].f = 0.0;
                            }
                        } else {
                            pool.push(n.clone(), Kind::Direct, pos as f64, None);
                        }
                    }
                }
            }
            self.fill_scores(&mut pool, &e);
        }
        let mut mx = pool.items.iter().map(|i| i.lp.unwrap_or(-1e9)).fold(-1e9, f64::max);
        let mut active_eas = Vec::new();
        for av in &alt_views {
            if pool.items.is_empty()
                || mx < -p.alt_pen
                || self.direct.contains_key(av.as_str())
            {
                let ea = self.encode(av);
                let idx_score: Vec<usize> = (0..pool.items.len()).filter(|&i| pool.items[i].kind != Kind::KeepComp).collect();
                let names: Vec<String> = idx_score.iter().map(|&i| pool.items[i].n.clone()).collect();
                if !names.is_empty() {
                    for (s, &i) in self.score(&ea, &names).into_iter().zip(&idx_score) {
                        let it = &mut pool.items[i];
                        it.lp = Some(it.lp.unwrap_or(-1e9).max(s - p.alt_pen));
                    }
                }
                active_eas.push(ea);
            }
        }
        if !active_eas.is_empty() {
            mx = pool.items.iter().map(|i| i.lp.unwrap_or(-1e9)).fold(-1e9, f64::max);
        }
        let thr = if sent { p.beam_thr.max(p.sh_beam) } else { p.beam_thr };
        let run_full_beam = pool.items.is_empty() || mx < thr;
        let beam_k = if !sent { p.k.max(12) } else { p.k };
        if run_full_beam {
            let c2: Vec<(String, f64)> = self.comp2_cands(w).into_iter().filter(|(n, _)| !pool.has(n)).collect();
            for (n, f) in c2 {
                pool.push(n, Kind::Comp2, f, None);
            }
            self.fill_scores(&mut pool, &e);
            let mut add_w: Vec<String> = Vec::new();
            for (n, lp) in self.beam(&e, beam_k) {
                if let Some(&i) = pool.idx.get(&n) {
                    let cur = pool.items[i].lp.unwrap_or(-1e9);
                    pool.items[i].lp = Some(if !active_eas.is_empty() { cur.max(lp) } else { lp });
                } else if fsm_ok(&n) {
                    pool.push(n.clone(), Kind::Beam, 0.0, Some(lp));
                    add_w.push(n);
                }
            }
            mx = pool.items.iter().map(|i| i.lp.unwrap_or(-1e9)).fold(-1e9, f64::max);
            if mx < -p.alt_pen {
                for ea in &active_eas {
                    #[cfg(test)]
                    self.alt_beam_calls.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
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
        } else if !sent {
            for (n, lp) in self.beam(&e, beam_k) {
                if !pool.idx.contains_key(&n) && fsm_ok(&n) {
                    pool.push(n, Kind::Beam, 0.0, Some(lp.min(mx - 0.5)));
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
            let mut sc = if let (Some(ft), true) = (self.freq_tab.as_ref(), it.kind != Kind::Direct && it.kind != Kind::KeepComp) {
                let unseen = if it.kind == Kind::Comp && f_eff >= self.p.ft_cmin { self.p.ft_cmp } else { self.p.ft_unk };
                let ft_val = ft.logf(&it.n).map_or(unseen, |lf| self.p.ft_lam * lf);
                let lex_bonus = if self.lex.freq(&it.n).is_some() { self.p.ft_lex } else { 0.0 };
                lp + self.p.ft_off + ft_val + lex_bonus - self.p.ft_gate * (gmx - lp - self.p.ft_gap).max(0.0)
            } else {
                let pr = self.prior(&it.n, it.kind, f_eff, lp, &rk_w, strong)
                    + if sent && it.kind == Kind::Direct { self.p.direct_sent - self.p.direct } else { 0.0 };
                lp + self.shield(it, f_eff, pr, lp, gmx, sent) - self.gate(it, lp, gmx, &gbk, &rk_w, strong)
            };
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
            if it.kind != Kind::Direct && it.kind != Kind::KeepComp {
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

    pub fn chat_keep(&self) -> bool {
        self.chat_keep.load(Ordering::Relaxed)
    }

    pub fn set_chat_keep(&self, enabled: bool) {
        let prev = self.chat_keep.swap(enabled, Ordering::Relaxed);
        if prev != enabled {
            self.cache.lock().unwrap().clear();
        }
    }

    pub fn keeps_latin(&self, t: &str) -> bool {
        keeps_latin_with(&self.keep, &self.chat_keep_words, self.chat_keep(), &self.direct, t)
    }

    /// Words that should be converted: letters (or Nepali numeric `6`/digit-suffix words), not an acronym and not a known English/chat-keep word.
    pub fn is_word(&self, t: &str) -> bool {
        let bs = t.as_bytes();
        let starts_ok = match bs.first() {
            Some(&c) if c.is_ascii_alphabetic() => true,
            Some(&c) if c.is_ascii_digit() => {
                let mut k = 1;
                while k < bs.len() && bs[k].is_ascii_digit() {
                    k += 1;
                }
                bs.get(k).is_some_and(|b| b.is_ascii_alphabetic())
            }
            _ => false,
        };
        if !starts_ok || !t.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '\'' || c == '\u{2019}') {
            return false;
        }
        if self.keeps_latin(t) {
            return false;
        }
        if t.chars().any(|c| c.is_ascii_digit()) && !(is_nepali_6(t) || is_nepali_num_suf(t) || self.keep_stem_split(t).is_some()) {
            return false;
        }
        true
    }

    /// Returns a boolean mask aligned with `raw_toks` marking tokens that belong to a
    /// preserved multi-word English clause (O(N) with sorted-slice / hash-set lookups).
    pub fn english_clause_mask(&self, raw_toks: &[(String, bool)]) -> Vec<bool> {
        english_clause_mask_with(raw_toks, |k| self.is_active_keep(k))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Engine;

    fn make_stub_meta(include_chat: bool, base_keep: &[&str], chat_keep: &[&str]) -> String {
        let mut lines = vec![
            "d\t4".to_string(),
            "h\t1".to_string(),
            "enc\t1".to_string(),
            "dec\t1".to_string(),
            "max_src\t34".to_string(),
        ];
        for w in base_keep {
            lines.push(format!("k\t{w}"));
        }
        if include_chat {
            for w in chat_keep {
                lines.push(format!("kc\t{w}"));
            }
        }
        lines.push("#src".to_string());
        lines.push("<ne>".to_string());
        lines.push("#tgt".to_string());
        lines.push("क".to_string());
        lines.join("\n")
    }

    fn keeps_latin_with_meta(m: &Meta, direct: &HashMap<String, Vec<String>>, chat_keep_enabled: bool, t: &str) -> bool {
        keeps_latin_with(&m.keep, &m.chat_keep, chat_keep_enabled, direct, t)
    }

    fn is_word_with_meta(m: &Meta, direct: &HashMap<String, Vec<String>>, chat_keep_enabled: bool, t: &str) -> bool {
        let bs = t.as_bytes();
        let starts_ok = match bs.first() {
            Some(&c) if c.is_ascii_alphabetic() => true,
            Some(&c) if c.is_ascii_digit() => {
                let mut k = 1;
                while k < bs.len() && bs[k].is_ascii_digit() {
                    k += 1;
                }
                bs.get(k).is_some_and(|b| b.is_ascii_alphabetic())
            }
            _ => false,
        };
        if !starts_ok || !t.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '\'' || c == '\u{2019}') {
            return false;
        }
        if keeps_latin_with_meta(m, direct, chat_keep_enabled, t) {
            return false;
        }
        if t.chars().any(|c| c.is_ascii_digit()) && !(is_nepali_6(t) || is_nepali_num_suf(t)) {
            return false;
        }
        true
    }

    fn parse_str_array(raw: &str, key: &str) -> Vec<String> {
        let pat = format!("\"{key}\"");
        let start = raw.find(&pat).expect("key missing") + pat.len();
        let lb = raw[start..].find('[').unwrap() + start + 1;
        let rb = raw[lb..].find(']').unwrap() + lb;
        let mut out = Vec::new();
        let mut it = raw[lb..rb].chars();
        while let Some(c) = it.next() {
            if c == '"' {
                let mut s = String::new();
                while let Some(ch) = it.next() {
                    if ch == '"' {
                        break;
                    }
                    s.push(ch);
                }
                out.push(s);
            }
        }
        out
    }

    fn parse_str_pairs(raw: &str, key: &str) -> Vec<(String, String)> {
        let pat = format!("\"{key}\"");
        let start = raw.find(&pat).expect("key missing") + pat.len();
        let lb = raw[start..].find('[').unwrap() + start + 1;
        let mut depth = 1usize;
        let mut end = lb;
        for (i, b) in raw[lb..].bytes().enumerate() {
            if b == b'[' {
                depth += 1;
            } else if b == b']' {
                depth -= 1;
                if depth == 0 {
                    end = lb + i;
                    break;
                }
            }
        }
        let mut out = Vec::new();
        let mut strings = Vec::new();
        let mut it = raw[lb..end].chars();
        while let Some(c) = it.next() {
            if c == '"' {
                let mut s = String::new();
                while let Some(ch) = it.next() {
                    if ch == '"' {
                        break;
                    }
                    s.push(ch);
                }
                strings.push(s);
                if strings.len() == 2 {
                    out.push((strings[0].clone(), strings[1].clone()));
                    strings.clear();
                }
            }
        }
        out
    }

    fn parse_str_bool_pairs(raw: &str, key: &str) -> Vec<(String, bool)> {
        let pat = format!("\"{key}\"");
        let start = raw.find(&pat).expect("key missing") + pat.len();
        let lb = raw[start..].find('[').unwrap() + start + 1;
        let mut depth = 1usize;
        let mut end = lb;
        for (i, b) in raw[lb..].bytes().enumerate() {
            if b == b'[' {
                depth += 1;
            } else if b == b']' {
                depth -= 1;
                if depth == 0 {
                    end = lb + i;
                    break;
                }
            }
        }
        let mut out = Vec::new();
        for line in raw[lb..end].lines() {
            let line = line.trim();
            if let Some(q1) = line.find('"') {
                if let Some(q2) = line[q1 + 1..].find('"') {
                    let tok = line[q1 + 1..q1 + 1 + q2].to_string();
                    let rest = &line[q1 + 1 + q2 + 1..];
                    let val = if rest.contains("true") {
                        true
                    } else if rest.contains("false") {
                        false
                    } else {
                        continue;
                    };
                    out.push((tok, val));
                }
            }
        }
        out
    }

    #[test]
    fn fsm_rejects_duplicate_independent_vowels() {
        for bad in [
            "आउउँछु", "आउउँछौ", "गाउउँछु", "पाउउँछु", "आउउछु", "आउऊँछु", "आउँउछु", "आउंउछु",
            "आइइरहेको", "आइइरहेछ", "खाइइरहेछु", "इइ", "इई", "ईइ", "ईई", "इँइ", "इंई",
            "आएएको", "ल्याएएको", "एए", "एऐ", "ऐए", "ऐऐ", "एँए",
            "अअ", "अंअ", "ऋऋ", "ओओ", "ओऔ", "औओ", "औऔ", "ओंओ",
            "आँआ", "आंआ", "आआआ",
        ] {
            assert!(!fsm_ok(bad), "fsm_ok should reject duplicate vowel in {bad}");
        }
        for good in [
            "आउँछु", "आउँछौ", "आउँछ", "आउछु", "गाउँछु", "पाउँछु", "आउ", "आए",
            "आआफ्नो", "आआफ्ना", "आआफ्नै", "आइरहेको", "आएको", "ल्याएको",
            "खाइए", "बनाइएका", "एउटा", "ओइरो", "ठाउँअनुसार", "गर्\u{200d}यो", "उनी",
        ] {
            assert!(fsm_ok(good), "fsm_ok should accept valid {good}");
        }
    }

    #[test]
    fn canon_unchhu_does_not_duplicate_u() {
        let lex = Lex::parse(
            "आउँछु\t400\nआउँछ\t2115\nआउँछौ\t200\nआउँछन्\t725\nआउँछिन्\t100\n\
             आउँछस्\t50\nआउँछौं\t100\nआउँछौँ\t100\n\
             पाउँछु\t400\nपाउँछ\t403\nखाउँछु\t100\nलाउँछु\t100\nगाउँछु\t100\n\
             बनाउँछ\t1613\nधुन्छु\t50\nहुन्छ\t5000\n",
        );
        let p = Params::from(&HashMap::new());
        for (bad, want) in [
            ("आउन्छु", "आउँछु"),
            ("आउन्छ", "आउँछ"),
            ("आउन्छौ", "आउँछौ"),
            ("आउन्छन्", "आउँछन्"),
            ("आउन्छिन्", "आउँछिन्"),
            ("आउन्छस्", "आउँछस्"),
            ("आउन्छौं", "आउँछौं"),
            ("आउन्छौँ", "आउँछौँ"),
            ("पाउन्छु", "पाउँछु"),
            ("पाउन्छ", "पाउँछ"),
            ("खाउन्छु", "खाउँछु"),
            ("लाउन्छु", "लाउँछु"),
            ("गाउन्छु", "गाउँछु"),
            ("बनाउन्छ", "बनाउँछ"),
            ("उन्छु", "उँछु"),
            ("धुन्छु", "धुन्छु"),
            ("हुन्छ", "हुन्छ"),
        ] {
            assert_eq!(
                canon_with(&lex, &p, bad, Kind::Beam, "auxu", -99.0),
                want,
                "canon_with({bad:?})"
            );
        }
    }

    #[test]
    fn doubled_suffix_guard_blocks_clipped_stems_and_preserves_repeated_syllables() {
        // Clipped direct stems that already end in को must not get को appended again
        for (rom_stem, dev_stem, sr, sd) in [
            ("herira", "हेरिरहेको", "ko", "को"),
            ("lagira", "लागिरहेको", "ko", "को"),
            ("basira", "बसिरहेको", "ko", "को"),
            ("sochira", "सोचिरहेको", "ko", "को"),
            ("tinaru", "तिनीहरू", "haru", "हरू"),
            ("unaru", "उनीहरू", "haru", "हरू"),
            ("uniharu", "उनीहरू", "haru", "हरू"),
            ("uniharu", "उनीहरु", "haru", "हरू"),
            ("uniharu", "उनीहरू", "harulai", "हरूलाई"),
        ] {
            let sk = rkey(rom_stem);
            let srk = rkey(sr);
            assert!(
                should_skip_doubled_suffix(dev_stem, sd, &sk, &srk),
                "should skip {dev_stem} + {sd} for {rom_stem}{sr}"
            );
        }
        // Genuine noun stems ending in the same syllable where Roman also has it must be preserved
        for (rom_stem, dev_stem, sr, sd) in [
            ("tauko", "टाउको", "ko", "को"),
            ("amerika", "अमेरिका", "ka", "का"),
            ("sima", "सीमा", "ma", "मा"),
            ("gaunle", "गाउँले", "le", "ले"),
        ] {
            let sk = rkey(rom_stem);
            let srk = rkey(sr);
            assert!(
                !should_skip_doubled_suffix(dev_stem, sd, &sk, &srk),
                "should preserve {dev_stem} + {sd} for {rom_stem}{sr}"
            );
        }
    }

    #[test]
    fn comp2_cands_filters_invalid_orthotactic_concatenations() {
        let lex = Lex::parse("आइ\t200\nइरहेको\t200\nराम्रो\t500\nमान्छे\t500\n");
        let bad = comp2_cands_with(&lex, "aaiiraheko");
        assert!(
            !bad.iter().any(|(w, _)| w == "आइइरहेको"),
            "comp2_cands should reject आइइरहेको, got {bad:?}"
        );
        let good = comp2_cands_with(&lex, "ramromanchhe");
        assert!(
            good.iter().any(|(w, _)| w == "राम्रोमान्छे"),
            "comp2_cands should accept राम्रों/राम्रोमान्छे, got {good:?}"
        );
    }

    #[test]
    fn shared_chat_parity_fixture() {
        let fixture = include_str!("../../../../tests/chat_parity_cases.json");
        let base_keep = parse_str_array(fixture, "base_keep");
        let chat_keep = parse_str_array(fixture, "chat_keep_words");
        assert_eq!(chat_keep.len(), 25);

        for (inp, exp) in parse_str_pairs(fixture, "rkey") {
            assert_eq!(rkey(&inp), exp, "rkey({inp:?})");
        }
        for (inp, exp) in parse_str_pairs(fixture, "alt_roman") {
            assert_eq!(alt_roman(&inp), exp, "alt_roman({inp:?})");
        }

        let bk_refs: Vec<&str> = base_keep.iter().map(String::as_str).collect();
        let ck_refs: Vec<&str> = chat_keep.iter().map(String::as_str).collect();
        let meta = parse_meta(&make_stub_meta(true, &bk_refs, &ck_refs)).expect("valid meta with kc");
        assert_eq!(meta.chat_keep.len(), 25);

        let direct_words = parse_str_array(fixture, "direct_words");
        let direct: HashMap<String, Vec<String>> = direct_words
            .into_iter()
            .map(|w| (w, vec!["ने".to_string()]))
            .collect();

        for (tok, exp) in parse_str_bool_pairs(fixture, "is_word_chat_on") {
            assert_eq!(is_word_with_meta(&meta, &direct, true, &tok), exp, "chat_on is_word({tok:?})");
        }
        for (tok, exp) in parse_str_bool_pairs(fixture, "is_word_chat_off") {
            assert_eq!(is_word_with_meta(&meta, &direct, false, &tok), exp, "chat_off is_word({tok:?})");
        }

        // Backward compatibility: older model.meta without kc lines still loads cleanly
        let legacy = parse_meta(&make_stub_meta(false, &bk_refs, &ck_refs)).expect("valid legacy meta");
        assert!(legacy.chat_keep.is_empty());
        assert!(!is_word_with_meta(&legacy, &direct, true, "preeti"));
        assert!(is_word_with_meta(&legacy, &direct, true, "bro"));

        // Tokenizer parity for numeric 6 and pure numbers
        let toks: Vec<String> = Engine::tokenize_text("6a garey bro lol 6 60 2080 6am")
            .into_iter()
            .map(|(t, _)| t)
            .collect();
        assert_eq!(toks, vec!["6a", " ", "garey", " ", "bro", " ", "lol", " ", "6", " ", "60", " ", "2080", " ", "6am"]);
    }

    #[test]
    fn meta_parses_informal_suffixes_and_keep_terms() {
        let raw = make_stub_meta(true, &["exam", "intern", "daraz"], &["bro"]).replace(
            "#src",
            "s\tmai\tमै\ns\tpachi\tपछि\ns\thrubata\tहरूबाट\ns\tma\tमा\n#src",
        );
        let meta = parse_meta(&raw).expect("meta with informal suffixes parses");
        assert!(meta.suffixes.iter().any(|(r, d)| r == "mai" && d == "मै"));
        assert!(meta.suffixes.iter().any(|(r, d)| r == "pachi" && d == "पछि"));
        assert!(meta.suffixes.iter().any(|(r, d)| r == "hrubata" && d == "हरूबाट"));
        assert!(meta.keep.contains("exam"));
        assert!(meta.keep.contains("intern"));
        assert!(meta.keep.contains("daraz"));
        assert!(meta.chat_keep.contains("bro"));
    }

    #[test]
    fn hyphenated_keep_compounds_and_nepali_reduplications() {
        let base = ["gen-z", "wi-fi", "wifi", "t-shirt", "pre-payment", "check-in", "e-commerce", "x-ray"];
        let chat = ["e-sewa", "esewa"];
        let meta = parse_meta(&make_stub_meta(true, &base, &chat)).expect("valid meta");
        let empty_direct: HashMap<String, Vec<String>> = HashMap::new();
        let keeps = |m: &Meta, chat_on: bool, t: &str| keeps_latin_with_meta(m, &empty_direct, chat_on, t);

        // Single internal hyphens stay intact in tokenize_text; leading, trailing, and double hyphens split
        let toks = |s: &str| -> Vec<String> { Engine::tokenize_text(s).into_iter().map(|(t, _)| t).collect() };
        assert_eq!(toks("gen-z e-sewa wi-fi t-shirt pre-payment check-in e-commerce x-ray"), vec![
            "gen-z", " ", "e-sewa", " ", "wi-fi", " ", "t-shirt", " ",
            "pre-payment", " ", "check-in", " ", "e-commerce", " ", "x-ray",
        ]);
        assert_eq!(toks("-ghar"), vec!["-", "ghar"]);
        assert_eq!(toks("ghar-"), vec!["ghar", "-"]);
        assert_eq!(toks("a--b"), vec!["a", "-", "-", "b"]);

        // Kept compounds (including case variants) stay intact after expansion
        for tok in ["gen-z", "e-sewa", "wi-fi", "t-shirt", "pre-payment", "check-in", "e-commerce", "x-ray", "Gen-Z", "E-Sewa", "Wi-Fi", "X-Ray"] {
            assert!(keeps(&meta, true, tok), "expected keeps({tok:?}) == true");
            let expanded: Vec<String> = Engine::expand_tokens_with(Engine::tokenize_text(tok), |t| keeps(&meta, true, t))
                .into_iter()
                .map(|(t, _)| t)
                .collect();
            assert_eq!(expanded, vec![tok]);
        }

        // Nepali reduplications are not kept and expand back into [part, "-", part]
        for (inp, exp) in [
            ("ram-ram", vec!["ram", "-", "ram"]),
            ("ghar-ghar", vec!["ghar", "-", "ghar"]),
            ("sano-sano", vec!["sano", "-", "sano"]),
            ("aaja-bholi", vec!["aaja", "-", "bholi"]),
        ] {
            assert!(!keeps(&meta, true, inp), "expected keeps({inp:?}) == false");
            let expanded: Vec<String> = Engine::expand_tokens_with(Engine::tokenize_text(inp), |t| keeps(&meta, true, t))
                .into_iter()
                .map(|(t, _)| t)
                .collect();
            assert_eq!(expanded, exp);
        }

        // Hyphen-stripped fallback matches wifi / esewa even without hyphenated entries in meta
        let stripped_meta = parse_meta(&make_stub_meta(true, &["wifi"], &["esewa"])).expect("valid meta");
        assert!(keeps(&stripped_meta, true, "wi-fi"));
        assert!(keeps(&stripped_meta, true, "Wi-Fi"));
        assert!(keeps(&stripped_meta, true, "e-sewa"));
        assert!(keeps(&stripped_meta, true, "E-Sewa"));

        // When chat_keep is off, e-sewa splits while base keep compounds stay intact
        assert!(keeps(&meta, false, "gen-z"));
        assert!(keeps(&meta, false, "wi-fi"));
        assert!(!keeps(&meta, false, "e-sewa"));
        let expanded_off: Vec<String> = Engine::expand_tokens_with(Engine::tokenize_text("e-sewa"), |t| keeps(&meta, false, t))
            .into_iter()
            .map(|(t, _)| t)
            .collect();
        assert_eq!(expanded_off, vec!["e", "-", "sewa"]);
    }

    #[cfg(feature = "bundled")]
    #[test]
    fn samvidhan_skips_alt_beam_when_primary_beats_alt_pen() {
        let mut h = Hybrid::new(
            include_str!("../../../data/lex_ne.tsv"),
            include_str!("../../../data/direct_ne.tsv"),
            include_str!("../../../data/model.meta"),
            include_bytes!("../../../data/s2s.tlmw").to_vec(),
        )
        .expect("bundled model is valid");
        let lm_raw = include_str!("../../../data/subword_lm.tsv");
        if !lm_raw.is_empty() {
            h = h.with_lm(Some(CompactLM::parse(lm_raw)));
        }
        let ft_raw = include_bytes!("../../../data/freq_ne.bin");
        if !ft_raw.is_empty() {
            if let Ok(ft) = FreqTab::parse(ft_raw) {
                h = h.with_freq_tab(Some(ft));
            }
        }

        assert_eq!(alt_roman("samvidhan"), "sambhidhan");
        let ranked = h.rank_uncached("samvidhan", None, false);
        assert!(!ranked.is_empty());
        assert_eq!(ranked[0].word, "संविधान");
        assert_eq!(
            h.alt_beam_calls.load(std::sync::atomic::Ordering::Relaxed),
            0,
            "samvidhan should skip alternate beam decoding once primary beam beats -alt_pen"
        );
    }

    #[test]
    fn alt_roman_v_guard_skips_english_oovs_and_keeps_nepali_v_to_bh() {
        for en_v in ["live", "service", "active", "device", "server", "delivery", "level", "positive"] {
            assert_eq!(alt_roman(en_v), en_v, "expected alt_roman({en_v:?}) unchanged");
        }
        assert!(!alt_roman("survey").contains("bh"));
        for (ne_v, want) in [
            ("vanda", "bhanda"),
            ("vayo", "bhayo"),
            ("vannu", "bhannu"),
            ("gharvanda", "gharbhanda"),
            ("vayerw", "bhayera"),
        ] {
            assert_eq!(alt_roman(ne_v), want, "expected alt_roman({ne_v:?}) == {want:?}");
        }
    }

    #[cfg(feature = "bundled")]
    #[test]
    fn keep_stem_split_direct_precedence_and_comp2_guards() {
        let mut h = Hybrid::new(
            include_str!("../../../data/lex_ne.tsv"),
            include_str!("../../../data/direct_ne.tsv"),
            include_str!("../../../data/model.meta"),
            include_bytes!("../../../data/s2s.tlmw").to_vec(),
        )
        .expect("bundled hybrid");
        h.chat_keep_words.insert("app".to_string());
        h.chat_keep_words.insert("link".to_string());
        h.chat_keep_words.insert("file".to_string());
        h.direct.insert("app".to_string(), vec!["एप".to_string()]);
        h.direct.insert("link".to_string(), vec!["लिङ्क".to_string(), "लिंक".to_string()]);
        h.direct.insert("file".to_string(), vec!["फाइल".to_string()]);

        // chat_keep=true: keep_stem_split matches active keep stems even when in direct
        h.set_chat_keep(true);
        assert_eq!(h.keep_stem_split("appma"), Some(("app".to_string(), "मा".to_string())));
        assert_eq!(h.keep_stem_split("linkko"), Some(("link".to_string(), "को".to_string())));

        // chat_keep=false: direct-stem precedence emits Direct for एपमा, लिङ्कको, फाइलको
        h.set_chat_keep(false);
        assert_eq!(h.keep_stem_split("appma"), None);
        let appma_cands = h.lex_cands("appma");
        assert!(appma_cands.iter().any(|(w, k, _)| w == "एपमा" && *k == Kind::Direct));
        let linkko_cands = h.lex_cands("linkko");
        assert!(linkko_cands.iter().any(|(w, k, _)| w == "लिङ्कको" && *k == Kind::Direct));
        let fileko_cands = h.lex_cands("fileko");
        assert!(fileko_cands.iter().any(|(w, k, _)| w == "फाइलको" && *k == Kind::Direct));

        // comp2_cands guards: block English OOV fabrications while preserving genuine Nepali compounds
        assert!(h.comp2_cands("terrorist").is_empty());
        assert!(h.comp2_cands("spiritual").is_empty());
        assert!(h.comp2_cands("shreebhagawan").iter().any(|(w, _)| w == "श्रीभगवान"));
    }

    #[test]
    fn shared_english_clause_parity_fixture() {
        let raw = include_str!("../../../../tests/english_clause_parity_cases.json");
        let keep_vec = parse_str_array(raw, "keep");
        let keep_set: HashSet<String> = keep_vec.into_iter().collect();

        // Extract each case object from "cases": [ { ... }, ... ]
        let cases_start = raw.find("\"cases\"").expect("cases key missing");
        let lb = raw[cases_start..].find('[').unwrap() + cases_start + 1;
        let mut idx = lb;
        let bytes = raw.as_bytes();
        let mut case_count = 0usize;
        while idx < bytes.len() {
            let Some(obj_rel) = raw[idx..].find('{') else { break; };
            let obj_start = idx + obj_rel;
            let mut depth = 0usize;
            let mut in_str = false;
            let mut esc = false;
            let mut obj_end = obj_start;
            for (off, &b) in bytes[obj_start..].iter().enumerate() {
                if in_str {
                    if esc {
                        esc = false;
                    } else if b == b'\\' {
                        esc = true;
                    } else if b == b'"' {
                        in_str = false;
                    }
                    continue;
                }
                match b {
                    b'"' => in_str = true,
                    b'{' => depth += 1,
                    b'}' => {
                        depth -= 1;
                        if depth == 0 {
                            obj_end = obj_start + off + 1;
                            break;
                        }
                    }
                    _ => {}
                }
            }
            let obj = &raw[obj_start..obj_end];
            idx = obj_end;
            case_count += 1;

            let parse_str_field = |key: &str| -> String {
                let pat = format!("\"{key}\"");
                let p = obj.find(&pat).expect("field missing") + pat.len();
                let q1 = obj[p..].find('"').unwrap() + p + 1;
                let mut out = String::new();
                let mut it = obj[q1..].chars();
                while let Some(c) = it.next() {
                    if c == '\\' {
                        if let Some(n) = it.next() {
                            out.push(n);
                        }
                    } else if c == '"' {
                        break;
                    } else {
                        out.push(c);
                    }
                }
                out
            };

            let id = parse_str_field("id");
            let text = parse_str_field("text");
            let expected = parse_str_array(obj, "expected_preserved");

            let raw_toks = Engine::expand_tokens_with(Engine::tokenize_text(&text), |tok| {
                let lower = tok.replace('\u{2019}', "'").to_lowercase();
                let k = lower.trim_end_matches('\'');
                keep_set.contains(k)
                    || (k.contains('-') && {
                        let s = k.replace('-', "");
                        !s.is_empty() && keep_set.contains(&s)
                    })
                    || is_english_contraction(k)
                    || (tok.chars().count() >= 2 && tok == tok.to_uppercase())
            });
            let mask = english_clause_mask_with(&raw_toks, |k| keep_set.contains(k));
            let preserved: Vec<String> = raw_toks
                .iter()
                .enumerate()
                .filter(|(i, _)| mask[*i])
                .map(|(_, (t, _))| t.clone())
                .collect();
            assert_eq!(preserved, expected, "English clause span mismatch for case {id}");
        }
        assert!(case_count >= 25, "Expected at least 25 parity cases, parsed {case_count}");
        assert!(EN_CLAUSE_FUNC.len() >= 80 && EN_CLAUSE_FUNC.len() <= 120);
        for w in EN_CLAUSE_FUNC {
            assert!(!is_en_clause_veto(w), "Overlap between EN_CLAUSE_FUNC and EN_CLAUSE_VETO: {w}");
        }
    }

    #[test]
    fn uppercase_latin_guard_acronyms_vs_nepali_words() {
        let base = [
            "pm", "qr", "npl", "ai", "rsp", "otp", "nepse", "covid",
            "http", "https", "json", "html", "ntc", "pdf", "id", "neb",
        ];
        let chat = ["bro", "vat"];
        let meta = parse_meta(&make_stub_meta(true, &base, &chat)).expect("valid meta");
        let direct: HashMap<String, Vec<String>> = [
            ("namaste", "नमस्ते"),
            ("kathmandu", "काठमाडौँ"),
            ("nepal", "नेपाल"),
            ("natak", "नाटक"),
            ("chha", "छ"),
            ("ko", "को"),
            ("bro", "ब्रो"),
            ("vat", "भात"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), vec![v.to_string()]))
        .collect();

        for tok in [
            "PM", "QR", "NPL", "AI", "CAN", "NTA", "RSP", "NEA", "IME",
            "OTP", "NEPSE", "COVID", "CCTV", "HTTP", "HTTPS", "JSON", "HTML", "USA",
        ] {
            assert!(keeps_latin_with_meta(&meta, &direct, true, tok), "expected acronym {tok:?} to stay Latin");
            assert!(!is_word_with_meta(&meta, &direct, true, tok), "expected acronym {tok:?} not to be a word");
        }

        for tok in [
            "NAMASTE", "KATHMANDU", "NEPAL", "SAHAKARI", "GAJEDI",
            "NATAK", "CHEPARE", "DEUBA", "BALEN", "CHHA", "KO",
        ] {
            assert!(!keeps_latin_with_meta(&meta, &direct, true, tok), "expected uppercase Nepali {tok:?} not to stay Latin");
            assert!(is_word_with_meta(&meta, &direct, true, tok), "expected uppercase Nepali {tok:?} to be a word");
        }

        // Short 2-4 letter uppercase words absent from direct stay Latin; pure digits fail ASCII letter check
        assert!(keeps_latin_with_meta(&meta, &direct, true, "ABA"));
        assert!(keeps_latin_with_meta(&meta, &direct, true, "THUG"));
        assert!(!keeps_latin_with_meta(&meta, &direct, true, "2080"));
        assert!(!is_word_with_meta(&meta, &direct, true, "2080"));

        // Chat-keep uppercase tokens check keep before direct
        assert!(keeps_latin_with_meta(&meta, &direct, true, "BRO"));
        assert!(keeps_latin_with_meta(&meta, &direct, true, "VAT"));
        assert!(!keeps_latin_with_meta(&meta, &direct, false, "BRO"));
        assert!(!keeps_latin_with_meta(&meta, &direct, false, "VAT"));
        assert!(is_word_with_meta(&meta, &direct, false, "BRO"));
        assert!(is_word_with_meta(&meta, &direct, false, "VAT"));
    }
}

const EN_CLAUSE_FUNC: &[&str] = &[
    "a", "about", "after", "all", "also", "am", "an", "and", "another", "any", "are", "as", "at",
    "be", "because", "been", "before", "being", "between", "both", "but", "by",
    "can", "cannot", "could",
    "did", "do", "does",
    "each", "every",
    "for", "from",
    "go",
    "had", "has", "have", "he", "here", "him", "his", "how",
    "i", "if", "in", "into", "is", "it", "its",
    "just",
    "know",
    "let",
    "many", "may", "me", "might", "more", "most", "much", "must", "my",
    "no", "not", "now",
    "of", "off", "on", "only", "or", "other", "our", "out", "over",
    "please",
    "ready",
    "shall", "she", "should", "some", "such",
    "than", "thank", "thanks", "that", "the", "their", "them", "then", "there", "these", "they", "this", "those", "through", "to", "too",
    "under", "until", "up",
    "very",
    "was", "we", "well", "were", "what", "when", "where", "which", "while", "who", "why", "will", "with", "without", "would",
    "you", "your", "yours",
];

const EN_CLAUSE_VETO: &[&str] = &[
    "bata", "bhayo", "chha", "chhaina", "chhan", "dekhi", "garchha", "garna",
    "haina", "hami", "hamro", "haru", "ho", "hola", "hun", "ka", "kasto", "ki",
    "ko", "lai", "le", "ma", "malai", "mero", "na", "ni", "pani", "ra", "raicha",
    "ramro", "sanga", "ta", "tapai", "thiyo", "timi", "timro", "vayo", "xa", "xaina",
];

#[inline]
fn is_en_clause_func(k: &str) -> bool {
    EN_CLAUSE_FUNC.binary_search(&k).is_ok()
}

#[inline]
fn is_en_clause_veto(k: &str) -> bool {
    EN_CLAUSE_VETO.binary_search(&k).is_ok()
}

fn is_en_clause_word(t: &str) -> bool {
    let mut chars = t.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !first.is_ascii_alphabetic() {
        return false;
    }
    chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '\'' || c == '\u{2019}' || c == '-')
}

pub fn english_clause_mask_with<F>(raw_toks: &[(String, bool)], is_keep: F) -> Vec<bool>
where
    F: Fn(&str) -> bool,
{
    struct SpanItem {
        idx: usize,
        key: String,
        is_c: bool,
        is_f: bool,
        is_sig: bool,
    }

    let mut mask = vec![false; raw_toks.len()];
    let mut span: Vec<SpanItem> = Vec::new();

    let flush = |span: &mut Vec<SpanItem>, mask: &mut [bool]| {
        let n = span.len();
        if n < 2 {
            span.clear();
            return;
        }
        let mut cond_a = false;
        let mut func_cnt = 0usize;
        let mut sig_cnt = 0usize;
        let mut distinct_sig: HashSet<&str> = HashSet::new();
        for j in 0..n {
            if span[j].is_c && ((j > 0 && span[j - 1].is_sig) || (j + 1 < n && span[j + 1].is_sig)) {
                cond_a = true;
            }
            if span[j].is_f {
                func_cnt += 1;
            }
            if span[j].is_sig {
                sig_cnt += 1;
                distinct_sig.insert(span[j].key.as_str());
            }
        }
        let cond_b = func_cnt >= 1 && distinct_sig.len() >= 2 && sig_cnt * 5 >= n * 2;
        if cond_a || cond_b {
            for item in span.iter() {
                mask[item.idx] = true;
            }
        }
        span.clear();
    };

    for (i, (tok, _)) in raw_toks.iter().enumerate() {
        let is_boundary = tok == "."
            || tok == "?"
            || tok == "!"
            || tok == "।"
            || tok == "॥"
            || tok.contains('\n')
            || tok.contains('\r')
            || tok.chars().any(|c| ('\u{0900}'..='\u{097F}').contains(&c));
        if is_boundary {
            flush(&mut span, &mut mask);
            continue;
        }
        if !is_en_clause_word(tok) {
            continue;
        }
        let lower = tok.replace('\u{2019}', "'").to_lowercase();
        let key = lower.trim_end_matches('\'');
        if key.is_empty() {
            continue;
        }
        if is_en_clause_veto(key) {
            flush(&mut span, &mut mask);
            continue;
        }
        let is_c = key.contains('\'') && is_english_contraction(key);
        let is_f = is_en_clause_func(key);
        let is_k = is_keep(key)
            || (key.contains('-') && {
                let stripped = key.replace('-', "");
                !stripped.is_empty() && is_keep(&stripped)
            });
        span.push(SpanItem {
            idx: i,
            key: key.to_string(),
            is_c,
            is_f,
            is_sig: is_f || is_k || is_c,
        });
    }
    flush(&mut span, &mut mask);
    mask
}

fn keeps_latin_with(
    base_keep: &HashSet<String>,
    chat_keep: &HashSet<String>,
    chat_keep_enabled: bool,
    direct: &HashMap<String, Vec<String>>,
    t: &str,
) -> bool {
    let lower = t.replace('\u{2019}', "'").to_lowercase();
    let k = lower.trim_end_matches('\'');
    let in_active = |s: &str| base_keep.contains(s) || (chat_keep_enabled && chat_keep.contains(s));
    let in_active_norm = |s: &str| -> bool {
        if s.is_empty() {
            return false;
        }
        if in_active(s) {
            return true;
        }
        let n1 = norm_roman(s);
        if n1 != s {
            if in_active(&n1) {
                return true;
            }
            let n2 = norm_roman2(s);
            if n2 != n1 && in_active(&n2) {
                return true;
            }
        }
        false
    };
    if in_active_norm(k) {
        return true;
    }
    if k.contains('-') {
        let stripped = k.replace('-', "");
        if in_active_norm(&stripped) {
            return true;
        }
    }
    if is_english_contraction(k) {
        return true;
    }
    if t.chars().count() >= 2 && t == t.to_uppercase() && t.bytes().any(|b| b.is_ascii_uppercase()) {
        if direct.contains_key(k) {
            return false;
        }
        return k.chars().count() <= 4 || !k.bytes().any(|b| matches!(b, b'a' | b'e' | b'i' | b'o' | b'u'));
    }
    false
}

fn comp2_cands_with(lex: &Lex, roman: &str) -> Vec<(String, f64)> {
    const EN_COMP2_SUFFIXES: &[&str] = &[
        "tion", "sion", "ment", "ness", "able", "ible", "ical", "ious", "eous",
        "tial", "cial", "ual", "ist", "ism", "ity", "ive", "ize", "ise", "ing",
        "ous", "ful", "less", "ship", "ward",
    ];
    const COMP2_MIN_FREQ: u32 = 50;
    let rl: String = roman.to_lowercase().chars().filter(|c| c.is_ascii_lowercase()).collect();
    let mut out: Vec<(String, f64)> = Vec::new();
    if rl.len() < 9 || EN_COMP2_SUFFIXES.iter().any(|s| rl.ends_with(s)) {
        return out;
    }
    for i in 3..rl.len() - 2 {
        let left: Vec<(&str, u32)> = lex.full_with_freq(&rkey(&rl[..i])).take(2).collect();
        if left.is_empty() {
            continue;
        }
        let right: Vec<(&str, u32)> = lex.full_with_freq(&rkey(&rl[i..])).take(2).collect();
        for &(x, fx) in &left {
            for &(y, fy) in &right {
                let mf = fx.min(fy);
                let w = format!("{x}{y}");
                if mf >= COMP2_MIN_FREQ && x.chars().count() >= 2 && y.chars().count() >= 2 && fsm_ok(&w) && !out.iter().any(|o| o.0 == w) {
                    out.push((w, mf as f64));
                }
            }
        }
    }
    out
}

fn canon_with(lex: &Lex, p: &Params, n0: &str, kind: Kind, w: &str, lp: f64) -> String {
    if kind == Kind::KeepComp || kind == Kind::Direct {
        return n0.to_string();
    }
    let freq0 = |s: &str| lex.freq(s).unwrap_or(0) as f64;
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
    if n.contains("उन्छ") {
        for s in ["िन्", "ौं", "ौँ", "न्", "स्", "ु", "ौ", ""] {
            if let Some(rest) = n.strip_suffix(s) {
                if let Some(stem) = rest.strip_suffix("उन्छ") {
                    n = format!("{stem}उँछ{s}");
                    break;
                }
            }
        }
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
                if head.chars().last().is_some_and(|c| "ािीुूगभआ".contains(c)) {
                    let alt = format!("{head}ए{s}");
                    if freq0(&alt) >= freq0(&n) {
                        n = alt;
                    }
                    break;
                }
            }
        }
    }
    if n.ends_with("द्") {
        let stem = drop_last(&n, 1);
        if freq0(stem) >= 2.0 * freq0(&n) && freq0(stem) >= 200.0 {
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
        b.windows(2).any(|pair| pair[0] == 'm' && "kgcjtdnpbsh".contains(pair[1]))
    };
    if (["ii", "ee", "oo", "uu", "ng"].iter().any(|x| wl.contains(x)) || has_nasal_cluster) && lp > -1.8 {
        return n;
    }
    if wl.contains("sh") && (n.contains('श') || n.contains('ष')) && lp > -1.2 {
        return n;
    }
    if let Some(alt) = lex.snap(&hdkey(&n)) {
        if alt != n {
            if let Some(fa) = lex.freq(alt) {
                if fa as f64 >= p.snap_min && freq0(&n) < p.snap_ratio * fa as f64 {
                    return alt.to_string();
                }
            }
        }
    }
    n
}

fn is_english_contraction(norm: &str) -> bool {
    let Some((head, tail)) = norm.split_once('\'') else {
        return false;
    };
    if head.is_empty() || tail.is_empty() {
        return false;
    }
    if !head.bytes().all(|b| b.is_ascii_alphabetic()) || !tail.bytes().all(|b| b.is_ascii_alphabetic()) {
        return false;
    }
    if head.len() >= 2 && head.ends_with('n') && tail.bytes().all(|b| b == b't') {
        return true;
    }
    if tail.bytes().all(|b| b == b's')
        || tail.bytes().all(|b| b == b'm')
        || tail.bytes().all(|b| b == b'd')
        || (tail.len() >= 2 && tail.bytes().all(|b| b == b'l'))
        || (tail.len() >= 2 && tail.starts_with('r') && tail[1..].bytes().all(|b| b == b'e'))
        || (tail.len() >= 2 && tail.starts_with('v') && tail[1..].bytes().all(|b| b == b'e'))
    {
        return true;
    }
    if head == "y" {
        let a_len = tail.bytes().take_while(|&b| b == b'a').count();
        let l_len = tail.len() - a_len;
        if a_len >= 1 && l_len >= 2 && tail[a_len..].bytes().all(|b| b == b'l') {
            return true;
        }
    }
    false
}
