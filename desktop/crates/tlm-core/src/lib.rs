//! tlm-core: Romanized Nepali to Devanagari.
//!
//! A lexicon with phonetic keys and morphology proposes candidates, a small int8 transformer scores them and
//! beam-searches unknown words, and spelling rules pick the final form. No runtime dependencies.

mod hybrid;
mod keys;
mod lex;
mod lm;
mod net;
mod post;
pub mod subword_ctx;
mod texttools;

pub use hybrid::{Hybrid, Kind, Ranked};
pub use keys::{dkey, rkey};
pub use lm::{lm_skel, CompactLM};
pub use net::{CtxNet, Weights};
pub use subword_ctx::{BlendedSubwordCtx, SubwordCtxScorer, UnigramTokenizer};
pub use texttools::TextTools;
use lex::Lex;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::sync::Once;

const DEV_DIGITS: [char; 10] = ['०', '१', '२', '३', '४', '५', '६', '७', '८', '९'];
const CTX_PUNCT: [&str; 6] = [",", ";", ":", "।", "?", "!"];
const CTX_SKIP_ROMAN: [&str; 5] = ["ma", "k", "baba", "paani", "sir"];

static MISSING_CTX_WARN: Once = Once::new();
static MISSING_LM_WARN: Once = Once::new();

fn calibrated_ctx_log_probs(
    logits: &[f32],
    cid: &[usize],
    known: &[usize],
    ctx_temp: f64,
    ctx_min_lp: Option<f64>,
    ctx_unk: f64,
) -> Vec<f64> {
    let temp = if ctx_temp.is_finite() && ctx_temp > 0.0 { ctx_temp } else { 1.0 };
    let slg: Vec<f64> = logits.iter().map(|&x| (x as f64) / temp).collect();
    let mx = known.iter().map(|&j| slg[j]).fold(f64::NEG_INFINITY, f64::max);
    let z = mx + known.iter().map(|&j| (slg[j] - mx).exp()).sum::<f64>().ln();
    let mut lp: Vec<Option<f64>> = Vec::with_capacity(cid.len());
    let mut min_known = f64::INFINITY;
    for (j, &x) in cid.iter().enumerate() {
        if x != 1 {
            let mut v = slg[j] - z;
            if let Some(min_lp) = ctx_min_lp {
                if v < min_lp {
                    v = min_lp;
                }
            }
            if v < min_known {
                min_known = v;
            }
            lp.push(Some(v));
        } else {
            lp.push(None);
        }
    }
    let floor = min_known - ctx_unk;
    lp.into_iter().map(|v| v.unwrap_or(floor)).collect()
}

fn is_devl(c: char) -> bool {
    ('\u{0900}'..='\u{0963}').contains(&c) || ('\u{0971}'..='\u{097F}').contains(&c)
}

fn is_ctx_digit(c: char) -> bool {
    c.is_ascii_digit() || ('\u{0966}'..='\u{096F}').contains(&c)
}

fn ctx_token_id(ctx: &CtxNet, p: &str) -> Option<usize> {
    let first = p.chars().next()?;
    if CTX_PUNCT.contains(&p) {
        ctx.vocab_id(p)
    } else if is_ctx_digit(first) {
        ctx.vocab_id("<num>")
    } else if first.is_ascii_alphabetic() {
        ctx.vocab_id("<lat>")
    } else if is_devl(first) {
        Some(ctx.vocab_id(p).unwrap_or(1))
    } else {
        None
    }
}

fn ctx_seq(res: &[String], ctx: &CtxNet) -> (Vec<usize>, Vec<usize>, HashMap<usize, usize>) {
    let mut ids = Vec::new();
    let mut sid = Vec::new();
    let mut pos = HashMap::new();
    let mut s = 0usize;
    let mut fresh = true;
    let bos = ctx.vocab_id("<bos>").unwrap_or(3);
    for (k, p) in res.iter().enumerate() {
        if !p.is_empty() && p.chars().all(|c| c.is_whitespace()) {
            if p.contains('\n') && !fresh {
                s += 1;
                fresh = true;
            }
            continue;
        }
        let Some(t) = ctx_token_id(ctx, p) else { continue };
        if fresh {
            ids.push(bos);
            sid.push(s);
            fresh = false;
        }
        pos.insert(k, ids.len());
        ids.push(t);
        sid.push(s);
        if matches!(p.as_str(), "।" | "?" | "!") {
            s += 1;
            fresh = true;
        }
    }
    (ids, sid, pos)
}

fn sw_ctx_windows(res: &[String], k: usize) -> (Vec<&str>, Vec<&str>) {
    let mut lw: Vec<&str> = Vec::with_capacity(6);
    for j in (0..k).rev() {
        let t = res[j].as_str();
        if t.chars().all(|ch| ch.is_whitespace()) {
            if t.contains('\n') { break; }
            continue;
        }
        if t == "।" || t == "?" || t == "!" { break; }
        if let Some(first) = t.chars().next() {
            if CTX_PUNCT.contains(&t) { lw.push(t); }
            else if is_ctx_digit(first) { lw.push("<num>"); }
            else if first.is_ascii_alphabetic() { lw.push("<lat>"); }
            else if is_devl(first) { lw.push(t); }
        }
        if lw.len() >= 6 { break; }
    }
    lw.reverse();
    let mut rw: Vec<&str> = Vec::with_capacity(6);
    for t_s in res.iter().skip(k + 1) {
        let t = t_s.as_str();
        if t.chars().all(|ch| ch.is_whitespace()) {
            if t.contains('\n') { break; }
            continue;
        }
        if t == "।" || t == "?" || t == "!" { rw.push(t); break; }
        if let Some(first) = t.chars().next() {
            if CTX_PUNCT.contains(&t) { rw.push(t); }
            else if is_ctx_digit(first) { rw.push("<num>"); }
            else if first.is_ascii_alphabetic() { rw.push("<lat>"); }
            else if is_devl(first) { rw.push(t); }
        }
        if rw.len() >= 6 { break; }
    }
    (lw, rw)
}

pub struct Engine {
    h: Hybrid,
    ctx: Option<CtxNet>,
    lm: Option<CompactLM>,
    sw_ctx: Option<Box<dyn SubwordCtxScorer>>,
    sw_w: f64,
    sw_temp: f64,
    user: HashMap<String, String>,
}

impl Engine {
    /// Engine with the model embedded in the binary (feature `bundled`).
    #[cfg(feature = "bundled")]
    pub fn bundled() -> Engine {
        Engine::from_parts_with_ctx_and_lm(
            include_str!("../../../data/lex_ne.tsv"),
            include_str!("../../../data/direct_ne.tsv"),
            include_str!("../../../data/model.meta"),
            include_bytes!("../../../data/s2s.tlmw").to_vec(),
            Some(include_bytes!("../../../data/ctx.tlmw").to_vec()),
            Some(include_str!("../../../data/ctx_vocab.txt")),
            Some(include_str!("../../../data/subword_lm.tsv")),
        )
        .expect("bundled model is valid")
    }

    pub fn from_parts(lex: &str, direct: &str, meta: &str, weights: Vec<u8>) -> Result<Engine, String> {
        Engine::from_parts_with_ctx(lex, direct, meta, weights, None, None)
    }

    pub fn from_parts_with_ctx(
        lex: &str,
        direct: &str,
        meta: &str,
        weights: Vec<u8>,
        ctx_weights: Option<Vec<u8>>,
        ctx_vocab: Option<&str>,
    ) -> Result<Engine, String> {
        Engine::from_parts_with_ctx_and_lm(lex, direct, meta, weights, ctx_weights, ctx_vocab, None)
    }

    pub fn from_parts_with_ctx_and_lm(
        lex: &str,
        direct: &str,
        meta: &str,
        weights: Vec<u8>,
        ctx_weights: Option<Vec<u8>>,
        ctx_vocab: Option<&str>,
        lm_tsv: Option<&str>,
    ) -> Result<Engine, String> {
        let h = Hybrid::new(lex, direct, meta, weights)?;
        let ctx = match (ctx_weights, ctx_vocab) {
            (Some(cw), Some(cv)) => {
                let w = Weights::parse(cw)?;
                Some(CtxNet::new(&w, cv)?)
            }
            _ => None,
        };
        let lm = match lm_tsv {
            Some(tsv) => Some(CompactLM::parse(tsv)?),
            None => None,
        };
        Ok(Engine { h, ctx, lm, sw_ctx: None, sw_w: 0.40, sw_temp: 1.15, user: HashMap::new() })
    }

    /// Loads `lex_ne.tsv`, `direct_ne.tsv`, `model.meta`, `s2s.tlmw`, and (when present)
    /// `ctx.tlmw` + `ctx_vocab.txt` and `subword_lm.tsv` from a directory.
    pub fn load_dir(dir: &Path) -> Result<Engine, String> {
        let text = |n: &str| std::fs::read_to_string(dir.join(n)).map_err(|e| format!("{}: {e}", dir.join(n).display()));
        // the lexicon text is parsed and dropped before the weights are read, which keeps the peak low
        let lex = Lex::parse(&text("lex_ne.tsv")?);
        let weights = std::fs::read(dir.join("s2s.tlmw")).map_err(|e| format!("s2s.tlmw: {e}"))?;
        let h = Hybrid::with_lex(lex, &text("direct_ne.tsv")?, &text("model.meta")?, weights)?;
        let ctx_path = dir.join("ctx.tlmw");
        let vocab_path = dir.join("ctx_vocab.txt");
        let ctx = if ctx_path.is_file() && vocab_path.is_file() {
            match (std::fs::read(&ctx_path), std::fs::read_to_string(&vocab_path)) {
                (Ok(cw), Ok(cv)) => match Weights::parse(cw).and_then(|w| CtxNet::new(&w, &cv)) {
                    Ok(c) => Some(c),
                    Err(err) => {
                        MISSING_CTX_WARN.call_once(|| {
                            eprintln!("tlm-core: failed to load ctx.tlmw ({err}); falling back to word-by-word ranking");
                        });
                        None
                    }
                },
                _ => {
                    MISSING_CTX_WARN.call_once(|| {
                        eprintln!("tlm-core: failed to read ctx.tlmw/ctx_vocab.txt; falling back to word-by-word ranking");
                    });
                    None
                }
            }
        } else {
            MISSING_CTX_WARN.call_once(|| {
                eprintln!("tlm-core: ctx.tlmw or ctx_vocab.txt missing in {}; falling back to word-by-word ranking", dir.display());
            });
            None
        };
        let lm_path = dir.join("subword_lm.tsv");
        let lm = if lm_path.is_file() {
            match std::fs::read_to_string(&lm_path) {
                Ok(tsv) => match CompactLM::parse(&tsv) {
                    Ok(parsed) => Some(parsed),
                    Err(err) => {
                        MISSING_LM_WARN.call_once(|| {
                            eprintln!("tlm-core: failed to parse subword_lm.tsv ({err}); skipping Stage-1.5 LM");
                        });
                        None
                    }
                },
                Err(err) => {
                    MISSING_LM_WARN.call_once(|| {
                        eprintln!("tlm-core: failed to read subword_lm.tsv ({err}); skipping Stage-1.5 LM");
                    });
                    None
                }
            }
        } else {
            MISSING_LM_WARN.call_once(|| {
                eprintln!("tlm-core: subword_lm.tsv missing in {}; skipping Stage-1.5 LM", dir.display());
            });
            None
        };
        Ok(Engine { h, ctx, lm, sw_ctx: None, sw_w: 0.40, sw_temp: 1.15, user: HashMap::new() })
    }

    pub fn has_ctx(&self) -> bool {
        self.ctx.is_some()
    }

    pub fn has_lm(&self) -> bool {
        self.lm.is_some()
    }

    pub fn word_count(&self) -> usize {
        self.h.word_count()
    }

    /// Remember the word the user chose for this roman spelling.
    /// Attach an optional zero-OOV SubwordCtx rescorer (blended with CtxNet at `sw_w`).
    pub fn set_subword_ctx(&mut self, sw: Box<dyn SubwordCtxScorer>, sw_w: f64) {
        self.sw_ctx = Some(sw);
        self.sw_w = sw_w;
    }

    pub fn learn(&mut self, roman: &str, word: &str) {
        self.user.insert(roman.to_ascii_lowercase(), word.to_string());
    }

    pub fn forget(&mut self, roman: &str) {
        self.user.remove(&roman.to_ascii_lowercase());
    }

    pub fn learned(&self) -> impl Iterator<Item = (&String, &String)> {
        self.user.iter()
    }

    /// Enables or disables Padayog joining of `-नु` verbs with honorific auxiliaries (`join_hon`).
    pub fn set_join_hon(&mut self, join_hon: bool) {
        self.h.set_join_hon(join_hon);
    }

    /// True when a typed token should be converted (not an acronym, number or known English word).
    pub fn is_word(&self, token: &str) -> bool {
        self.h.is_word(token)
    }

    pub fn is_definitive(&self, roman: &str) -> bool {
        self.h.is_definitive(&roman.to_ascii_lowercase())
    }

    /// Up to `n` Devanagari candidates, best first.
    pub fn suggest(&self, roman: &str, n: usize) -> Vec<String> {
        self.suggest_in(roman, n, false)
    }

    /// Like [`suggest`](Self::suggest); `sentence` ranks the way multi-word input is ranked.
    pub fn suggest_in(&self, roman: &str, n: usize, sentence: bool) -> Vec<String> {
        if !roman.chars().any(|c| c.is_ascii_alphabetic()) {
            return vec![roman.to_string()];
        }
        let mut out: Vec<String> = Vec::with_capacity(n + 1);
        if let Some(w) = self.user.get(&roman.to_ascii_lowercase()) {
            out.push(w.clone());
        }
        for r in self.h.rank(roman, sentence) {
            if !out.contains(&r.word) {
                out.push(r.word);
            }
        }
        out.truncate(n.max(1));
        out
    }

    /// Up to `n` Devanagari candidates for live typing, disambiguated with up to 5 recent left Devanagari words.
    pub fn suggest_with_context(&self, roman: &str, left_words: &[String], n: usize) -> Vec<String> {
        if !roman.chars().any(|c| c.is_ascii_alphabetic()) {
            return vec![roman.to_string()];
        }
        let tl = roman.to_ascii_lowercase();
        let has_user = self.user.contains_key(&tl);
        let sentence = !left_words.is_empty();
        let mut ranked = self.h.rank(roman, sentence);

        if !has_user && sentence {
            if let Some(ctx) = &self.ctx {
                if ranked.len() >= 2
                    && !CTX_SKIP_ROMAN.contains(&tl.as_str())
                    && !(self.h.is_definitive(&tl) && self.h.direct_first(&tl) == Some(ranked[0].word.as_str()))
                {
                    let (ctx_beta, ctx_margin, ctx_unk, ctx_temp, ctx_min_lp) = self.h.ctx_params();
                    let top = ranked[0].score;
                    let cs: Vec<usize> = if self.h.is_join(&ranked[0].word) {
                        let tmp: Vec<usize> = ranked
                            .iter()
                            .enumerate()
                            .filter(|(_, c)| top - c.score <= ctx_margin)
                            .take(5)
                            .map(|(idx, _)| idx)
                            .collect();
                        if tmp.iter().any(|&idx| !self.h.is_join(&ranked[idx].word)) { tmp } else { Vec::new() }
                    } else {
                        ranked
                            .iter()
                            .enumerate()
                            .filter(|(_, c)| top - c.score <= ctx_margin && !self.h.is_join(&c.word))
                            .take(5)
                            .map(|(idx, _)| idx)
                            .collect()
                    };

                    if cs.len() >= 2 {
                        let cid: Vec<usize> = cs.iter().map(|&idx| ctx.vocab_id(&ranked[idx].word).unwrap_or(1)).collect();
                        let known: Vec<usize> = cid.iter().enumerate().filter(|(_, &x)| x != 1).map(|(j, _)| j).collect();
                        if !known.is_empty() {
                            let bos = ctx.vocab_id("<bos>").unwrap_or(3);
                            let mut left_ids: Vec<usize> = Vec::with_capacity(left_words.len() + 1);
                            left_ids.push(bos);
                            for w in left_words {
                                if let Some(id) = ctx_token_id(ctx, w) {
                                    left_ids.push(id);
                                }
                            }
                            let mut win = [0usize; 11];
                            win[5] = 2; // <mask>
                            for (k, &id) in left_ids.iter().rev().take(5).enumerate() {
                                win[4 - k] = id;
                            }
                            let lg = ctx.score(&win, &cid);
                            let lp = calibrated_ctx_log_probs(&lg, &cid, &known, ctx_temp, ctx_min_lp, ctx_unk);
                            let mut scored: Vec<(usize, f64)> = cs
                                .iter()
                                .enumerate()
                                .map(|(j, &idx)| (idx, ranked[idx].score + ctx_beta * lp[j]))
                                .collect();
                            scored.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
                            let mut reordered: Vec<Ranked> = Vec::with_capacity(ranked.len());
                            for (idx, sc) in &scored {
                                let mut item = ranked[*idx].clone();
                                item.score = *sc;
                                reordered.push(item);
                            }
                            for (idx, item) in ranked.into_iter().enumerate() {
                                if !cs.contains(&idx) {
                                    reordered.push(item);
                                }
                            }
                            ranked = reordered;
                        }
                    }
                }
            }
        }

        let mut out: Vec<String> = Vec::with_capacity(n + 1);
        if let Some(w) = self.user.get(&tl) {
            out.push(w.clone());
        }
        for r in ranked {
            if !out.contains(&r.word) {
                out.push(r.word);
            }
        }
        out.truncate(n.max(1));
        out
    }

    /// Single best conversion of one roman word.
    pub fn best(&self, roman: &str) -> String {
        self.suggest(roman, 1).into_iter().next().unwrap_or_else(|| roman.to_string())
    }

    /// Stage 1.5: skeleton-clustered consensus + compact stem-bigram Kneser-Ney Viterbi
    /// over non-join word chains (`model/hybrid.py:_lm_adjust`).
    fn lm_adjust(&self, segs: &mut [post::Seg], ranked: &mut BTreeMap<usize, Vec<Ranked>>) {
        let Some(lm) = &self.lm else { return };
        let (mu, bs, marg, lam) = self.h.lm_params();
        if mu <= 0.0 && bs <= 0.0 {
            return;
        }
        struct Node {
            idx: usize,
            st: Vec<Ranked>,
            free: bool,
        }
        let mut chains: Vec<Vec<Node>> = Vec::new();
        let mut cur: Vec<Node> = Vec::new();
        let mut last: Option<usize> = None;

        for (&i, cands) in ranked.iter() {
            if let Some(prev_i) = last {
                if segs[prev_i + 1..i].iter().any(|g| !g.src.trim().is_empty() || g.src.contains('\n')) {
                    chains.push(cur);
                    cur = Vec::new();
                }
            }
            last = Some(i);
            if cands.is_empty() || self.h.is_join(&cands[0].word) {
                continue;
            }
            let tl = segs[i].src.to_ascii_lowercase();
            let locked = cands.len() < 2
                || CTX_SKIP_ROMAN.contains(&tl.as_str())
                || (self.h.is_definitive(&tl) && self.h.direct_first(&tl) == Some(cands[0].word.as_str()));
            let top = cands[0].score;
            let st: Vec<Ranked> = if locked {
                vec![cands[0].clone()]
            } else {
                cands
                    .iter()
                    .filter(|c| top - c.score <= marg && !self.h.is_join(&c.word))
                    .take(5)
                    .cloned()
                    .collect()
            };
            if st.is_empty() {
                continue;
            }
            let free = st.len() > 1;
            cur.push(Node { idx: i, st, free });
        }
        chains.push(cur);

        for ch in chains {
            if !ch.iter().any(|node| node.free) {
                continue;
            }
            let mut em: Vec<Vec<f64>> = Vec::with_capacity(ch.len());
            for node in &ch {
                if node.free && bs > 0.0 {
                    let top = node.st[0].score;
                    let pr: Vec<f64> = node.st.iter().map(|c| (c.score - top).exp()).collect();
                    let z: f64 = pr.iter().sum();
                    let sk: Vec<String> = node.st.iter().map(|c| lm.sk(&c.word)).collect();
                    let mut mass: HashMap<&str, f64> = HashMap::new();
                    for (k, &p) in sk.iter().zip(&pr) {
                        *mass.entry(k.as_str()).or_insert(0.0) += p;
                    }
                    em.push(
                        node.st
                            .iter()
                            .zip(&sk)
                            .map(|(c, k)| c.score + bs * (mass[k.as_str()] / z).ln())
                            .collect(),
                    );
                } else {
                    em.push(node.st.iter().map(|c| c.score).collect());
                }
            }
            let n = ch.len();
            let mut fw: Vec<Vec<f64>> = Vec::with_capacity(n);
            for t in 0..n {
                let cs = &ch[t].st;
                if t == 0 {
                    fw.push(
                        cs.iter()
                            .enumerate()
                            .map(|(j, c)| em[0][j] + mu * lm.lp(None, &c.word, lam))
                            .collect(),
                    );
                } else {
                    let pc = &ch[t - 1].st;
                    let mut f = Vec::with_capacity(cs.len());
                    for (j, c) in cs.iter().enumerate() {
                        let best_prev = pc
                            .iter()
                            .enumerate()
                            .map(|(q, p)| fw[t - 1][q] + mu * lm.lp(Some(&p.word), &c.word, lam))
                            .fold(f64::NEG_INFINITY, f64::max);
                        f.push(em[t][j] + best_prev);
                    }
                    fw.push(f);
                }
            }
            let mut bw: Vec<Vec<f64>> = vec![Vec::new(); n];
            bw[n - 1] = vec![0.0; ch[n - 1].st.len()];
            for t in (0..n.saturating_sub(1)).rev() {
                let cs = &ch[t].st;
                let nx = &ch[t + 1].st;
                bw[t] = cs
                    .iter()
                    .map(|c| {
                        nx.iter()
                            .enumerate()
                            .map(|(q, x)| mu * lm.lp(Some(&c.word), &x.word, lam) + em[t + 1][q] + bw[t + 1][q])
                            .fold(f64::NEG_INFINITY, f64::max)
                    })
                    .collect();
            }
            for (t, node) in ch.iter().enumerate() {
                if !node.free {
                    continue;
                }
                let mm: Vec<f64> = (0..node.st.len()).map(|j| fw[t][j] + bw[t][j]).collect();
                let mb = mm.iter().copied().fold(f64::NEG_INFINITY, f64::max);
                let top = ranked[&node.idx][0].score;
                let mut new_cands: Vec<Ranked> = node
                    .st
                    .iter()
                    .enumerate()
                    .map(|(j, c)| Ranked {
                        word: c.word.clone(),
                        score: top + mm[j] - mb,
                        kind: c.kind,
                    })
                    .collect();
                new_cands.sort_by(|a, b| b.score.partial_cmp(&a.score).unwrap_or(std::cmp::Ordering::Equal));
                let seen: HashSet<String> = new_cands.iter().map(|c| c.word.clone()).collect();
                for old in &ranked[&node.idx] {
                    if !seen.contains(&old.word) {
                        new_cands.push(old.clone());
                    }
                }
                segs[node.idx].out = new_cands[0].word.clone();
                ranked.insert(node.idx, new_cands);
            }
        }
    }

    fn ctx_rescore(&self, segs: &mut [post::Seg], ranked: &BTreeMap<usize, Vec<Ranked>>) {
        if self.ctx.is_none() && self.sw_ctx.is_none() {
            return;
        }
        if ranked.is_empty() {
            return;
        }
        let mut start = 0usize;
        let mut local: BTreeMap<usize, &Vec<Ranked>> = BTreeMap::new();
        let mut disc: Option<&'static str> = None;
        for i in 0..segs.len() {
            if let Some(cands) = ranked.get(&i) {
                local.insert(i - start, cands);
            }
            if !segs[i].word && matches!(segs[i].out.as_str(), "।" | "?" | "!") {
                if !local.is_empty() {
                    disc = self.ctx_rescore_sentence(&mut segs[start..=i], &local, disc);
                } else {
                    let mut clone = segs[start..=i].to_vec();
                    disc = post::agree_with_disc(&mut clone, &self.h, disc, false).1;
                }
                start = i + 1;
                local.clear();
            }
        }
        if !local.is_empty() {
            self.ctx_rescore_sentence(&mut segs[start..], &local, disc);
        }
    }

    fn ctx_rescore_sentence(
        &self,
        segs: &mut [post::Seg],
        ranked: &BTreeMap<usize, &Vec<Ranked>>,
        init_disc: Option<&'static str>,
    ) -> Option<&'static str> {
        let (ctx_beta, ctx_margin, ctx_unk, ctx_temp, ctx_min_lp) = self.h.ctx_params();
        struct Cached {
            clone: Vec<post::Seg>,
            disc_map: HashMap<usize, Option<&'static str>>,
            end_disc: Option<&'static str>,
            res: Vec<String>,
            where_map: HashMap<usize, usize>,
            head_map: HashMap<usize, usize>,
            ids: Vec<usize>,
            sid: Vec<usize>,
            pos: HashMap<usize, usize>,
        }
        let mut cached: Option<Cached> = None;

        for (&i, &cands) in ranked {
            let tl = segs[i].src.to_ascii_lowercase();
            if cands.len() < 2 || CTX_SKIP_ROMAN.contains(&tl.as_str()) {
                continue;
            }
            if self.h.is_definitive(&tl) && self.h.direct_first(&tl) == Some(cands[0].word.as_str()) {
                continue;
            }
            let top = cands[0].score;
            let cs: Vec<&Ranked> = if self.h.is_join(&cands[0].word) {
                let tmp: Vec<&Ranked> = cands.iter().filter(|c| top - c.score <= ctx_margin).take(5).collect();
                if !tmp.iter().any(|c| !self.h.is_join(&c.word)) {
                    continue;
                }
                tmp
            } else {
                cands.iter().filter(|c| top - c.score <= ctx_margin && !self.h.is_join(&c.word)).take(5).collect()
            };
            if cs.len() < 2 {
                continue;
            }
            if cached.is_none() {
                let mut clone = segs.to_vec();
                let (disc_map, end_disc) = post::agree_with_disc(&mut clone, &self.h, init_disc, true);
                let (res, where_map, head_map) = post::join_tracked(&clone, &self.h);
                let (ids, sid, pos) = match self.ctx.as_ref() {
                    Some(ctx) => ctx_seq(&res, ctx),
                    None => (Vec::new(), Vec::new(), HashMap::new()),
                };
                cached = Some(Cached { clone, disc_map, end_disc, res, where_map, head_map, ids, sid, pos });
            }
            let c = cached.as_ref().unwrap();
            let mut own = c.clone[i].out.clone();
            let override_join = if self.h.is_join(&own) {
                let mut tmp = c.clone.clone();
                if let Some(non_join) = cs.iter().find(|cand| !self.h.is_join(&cand.word)) {
                    tmp[i].out = non_join.word.clone();
                }
                let (res, where_map, head_map) = post::join_tracked(&tmp, &self.h);
                let (ids, sid, pos) = match self.ctx.as_ref() {
                    Some(ctx) => ctx_seq(&res, ctx),
                    None => (Vec::new(), Vec::new(), HashMap::new()),
                };
                own = tmp[i].out.clone();
                Some((res, where_map, head_map, ids, sid, pos))
            } else {
                None
            };
            let (res, where_map, head_map, ids, sid, pos) = match &override_join {
                Some((r, w, h, id, s, p)) => (r, w, h, id, s, p),
                None => (&c.res, &c.where_map, &c.head_map, &c.ids, &c.sid, &c.pos),
            };
            let Some(&k) = where_map.get(&i) else { continue };
            if head_map.get(&k) != Some(&i) {
                continue;
            }
            let suffix = res[k].strip_prefix(&own).unwrap_or("");

            let lp_cx: Option<Vec<f64>> = if let Some(ctx) = self.ctx.as_ref() {
                if let Some(&p) = pos.get(&k) {
                    let mut win = [0usize; 11];
                    for o in -5isize..=5 {
                        let idx = (o + 5) as usize;
                        if o == 0 {
                            win[idx] = 2;
                        } else {
                            let q = p as isize + o;
                            if q >= 0 && (q as usize) < ids.len() && sid[q as usize] == sid[p] {
                                win[idx] = ids[q as usize];
                            }
                        }
                    }
                    let cid: Vec<usize> = cs
                        .iter()
                        .map(|cand| {
                            if suffix.is_empty() {
                                ctx.vocab_id(&cand.word).unwrap_or(1)
                            } else {
                                let joined = format!("{}{}", cand.word, suffix);
                                ctx.vocab_id(&joined).unwrap_or(1)
                            }
                        })
                        .collect();
                    let known: Vec<usize> = cid.iter().enumerate().filter(|(_, &x)| x != 1).map(|(j, _)| j).collect();
                    if known.is_empty() {
                        None
                    } else {
                        let lg = ctx.score(&win, &cid);
                        Some(calibrated_ctx_log_probs(&lg, &cid, &known, ctx_temp, ctx_min_lp, ctx_unk))
                    }
                } else {
                    None
                }
            } else {
                None
            };

            let lp_sw: Option<Vec<f64>> = if let Some(sw) = self.sw_ctx.as_deref() {
                let (lw, rw) = sw_ctx_windows(res, k);
                let cand_words: Vec<String> = cs.iter().map(|c| format!("{}{}", c.word, suffix)).collect();
                let res_lp = sw.log_probs(&lw, &rw, &cand_words, self.sw_temp, -4.5);
                if res_lp.len() == cs.len() { Some(res_lp) } else { None }
            } else {
                None
            };

            let lp_blend: Vec<f64> = match (lp_cx, lp_sw) {
                (Some(mut cx_lp), Some(sw_lp)) => {
                    for j in 0..cs.len() {
                        cx_lp[j] = (1.0 - self.sw_w) * cx_lp[j] + self.sw_w * sw_lp[j];
                    }
                    cx_lp
                }
                (Some(cx_lp), None) => cx_lp,
                (None, Some(sw_lp)) => sw_lp,
                (None, None) => continue,
            };
            let mut best_j = 0usize;
            let mut best_sc = cs[0].score + ctx_beta * lp_blend[0];
            for j in 1..cs.len() {
                let sc = cs[j].score + ctx_beta * lp_blend[j];
                if sc > best_sc {
                    best_sc = sc;
                    best_j = j;
                }
            }
            if cs[best_j].word != segs[i].out {
                if c.disc_map.get(&i).copied().flatten() == Some("1s")
                    && (segs[i].out.ends_with("एँ") || segs[i].out.ends_with("ेँ"))
                    && segs[i].out.strip_suffix('ँ') == Some(cs[best_j].word.as_str())
                {
                    continue;
                }
                segs[i].out = cs[best_j].word.clone();
                cached = None;
            }
        }
        if let Some(c) = cached {
            return c.end_disc;
        }
        let mut clone = segs.to_vec();
        post::agree_with_disc(&mut clone, &self.h, init_disc, false).1
    }

    /// Converts running text with Nepali grammar (Byakaran) agreement and Padayog/Padabiyog joining.
    /// Roman words are converted, ASCII digits are preserved by default, and a full stop after Devanagari becomes a danda.
    pub fn convert_text(&self, text: &str) -> String {
        self.convert_text_with_digits(text, false)
    }

    /// Like [`convert_text`](Self::convert_text), optionally converting ASCII digits to Devanagari numerals when `devanagari_digits` is true.
    pub fn convert_text_with_digits(&self, text: &str, devanagari_digits: bool) -> String {
        let cs: Vec<char> = text.chars().collect();
        let mut raw_toks: Vec<(String, bool)> = Vec::new();
        let mut i = 0;
        while i < cs.len() {
            if cs[i].is_ascii_alphabetic() {
                let mut j = i;
                while j < cs.len() && (cs[j].is_ascii_alphanumeric() || cs[j] == '_' || cs[j] == '\'') {
                    j += 1;
                }
                raw_toks.push((cs[i..j].iter().collect(), true));
                i = j;
            } else if cs[i].is_whitespace() {
                let mut j = i;
                while j < cs.len() && cs[j].is_whitespace() {
                    j += 1;
                }
                raw_toks.push((cs[i..j].iter().collect(), false));
                i = j;
            } else if cs[i].is_ascii_digit() {
                let mut j = i;
                while j < cs.len() && (cs[j].is_ascii_digit() || ((cs[j] == '.' || cs[j] == ',') && cs.get(j + 1).map_or(false, |c| c.is_ascii_digit()))) {
                    j += 1;
                }
                raw_toks.push((cs[i..j].iter().collect(), false));
                i = j;
            } else {
                raw_toks.push((cs[i].to_string(), false));
                i += 1;
            }
        }
        let sentence = raw_toks.iter().filter(|(t, is_alpha)| *is_alpha && self.is_word(t)).count() >= 2;
        let mut segs: Vec<post::Seg> = Vec::with_capacity(raw_toks.len());
        let mut ranked: BTreeMap<usize, Vec<Ranked>> = BTreeMap::new();
        for (idx, (tok, is_alpha)) in raw_toks.iter().enumerate() {
            if *is_alpha && self.is_word(tok) {
                let out = if let Some(u) = self.user.get(&tok.to_ascii_lowercase()) {
                    u.clone()
                } else {
                    let mut r = self.h.rank(tok, sentence);
                    r.truncate(5);
                    let pick = r.first().map(|x| x.word.clone()).unwrap_or_else(|| tok.clone());
                    ranked.insert(segs.len(), r);
                    pick
                };
                segs.push(post::Seg { src: tok.clone(), out, word: true });
            } else if devanagari_digits && !*is_alpha && tok.chars().next().map_or(false, |c| c.is_ascii_digit()) {
                let out: String = tok.chars().map(|c| if c.is_ascii_digit() { DEV_DIGITS[(c as u8 - b'0') as usize] } else { c }).collect();
                segs.push(post::Seg { src: tok.clone(), out, word: false });
            } else if tok == "." {
                let nxt_ws = raw_toks.get(idx + 1).map_or(true, |(n, _)| n.chars().all(|c| c.is_whitespace()));
                let prev_deva = segs.iter().rev().take_while(|g| !g.out.contains('\n'))
                    .find(|g| !g.out.chars().all(|c| c.is_whitespace()))
                    .map_or(false, |g| g.out.chars().last().map_or(false, |p| ('\u{0900}'..='\u{097F}').contains(&p)));
                let out = if nxt_ws && prev_deva { "।".to_string() } else { ".".to_string() };
                segs.push(post::Seg { src: tok.clone(), out, word: false });
            } else {
                segs.push(post::Seg { src: tok.clone(), out: tok.clone(), word: false });
            }
        }
        self.lm_adjust(&mut segs, &mut ranked);
        self.ctx_rescore(&mut segs, &ranked);
        post::postprocess(&mut segs, &self.h)
    }
}

#[cfg(all(test, feature = "bundled"))]
mod tests {
    use super::*;

    #[test]
    fn common_words() {
        let e = Engine::bundled();
        assert!(e.word_count() > 100_000);
        assert_eq!(e.best("ma"), "म");
        assert_eq!(e.best("nepal"), "नेपाल");
        assert!(e.suggest("namaste", 5).contains(&"नमस्ते".to_string()));
        assert_eq!(e.best("ramro"), "राम्रो");
    }

    #[test]
    fn unknown_words_use_the_model() {
        let e = Engine::bundled();
        assert!(!e.best("kathmandubasi").is_empty());
        assert_eq!(e.convert_text("2080 sal"), "2080 साल");
    }

    #[test]
    fn pruned_loanwords_and_numeral_flag() {
        let e = Engine::bundled();
        assert_eq!(e.convert_text("computer"), "कम्प्युटर");
        assert_eq!(e.convert_text("file"), "फाइल");
        assert_eq!(e.convert_text("app"), "अप");
        assert_eq!(e.convert_text("internet"), "इन्टरनेट");
        assert_eq!(e.convert_text("password"), "पासवर्ड");
        assert_eq!(e.convert_text("computer file app internet password"), "कम्प्युटर फाइल अप इन्टरनेट पासवर्ड");

        assert_eq!(e.convert_text("2.5"), "2.5");
        assert_eq!(e.convert_text("2.5 km"), "2.5 km");
        assert_eq!(e.convert_text("6:30"), "6:30");
        assert_eq!(e.convert_text("1. ghar"), "1. घर");
        assert_eq!(e.convert_text("gmail API HTML mp3 v6"), "gmail API HTML mp3 v6");

        assert_eq!(e.convert_text_with_digits("2080 sal", true), "२०८० साल");
        assert_eq!(e.convert_text_with_digits("2.5 km", true), "२.५ km");
        assert_eq!(e.convert_text_with_digits("6:30", true), "६:३०");
        assert_eq!(e.convert_text_with_digits("2080 sal", false), "2080 साल");
    }

    #[test]
    fn learning_wins() {
        let mut e = Engine::bundled();
        e.learn("kam", "कम");
        assert_eq!(e.best("kam"), "कम");
    }

    #[test]
    fn calibrated_ctx_log_probs_scales_clamps_and_floors() {
        let logits = [10.0f32, 0.0f32, 5.0f32];
        let cid = [42usize, 100usize, 1usize]; // index 2 is <unk> (id=1)
        let known = [0usize, 1usize];

        // Uncalibrated (temp=1.0, min_lp=None)
        let raw = calibrated_ctx_log_probs(&logits, &cid, &known, 1.0, None, 1.0);
        assert!(raw[1] < -9.9);
        assert!((raw[2] - (raw[1] - 1.0)).abs() < 1e-12);

        // Calibrated (temp=1.25, min_lp=Some(-4.5), unk=1.0)
        let cal = calibrated_ctx_log_probs(&logits, &cid, &known, 1.25, Some(-4.5), 1.0);
        assert!(cal[0] > -0.01 && cal[0] <= 0.0);
        assert_eq!(cal[1], -4.5);
        assert_eq!(cal[2], -5.5);

        // Non-positive temp falls back to 1.0
        let guarded = calibrated_ctx_log_probs(&logits, &cid, &known, 0.0, None, 1.0);
        assert!((guarded[0] - raw[0]).abs() < 1e-12);
        assert!((guarded[1] - raw[1]).abs() < 1e-12);
    }

    #[test]
    fn subword_ctx_parity_fixtures() {
        let raw = include_str!("../../../../tests/subword_ctx_parity_cases.json");
        let v: serde_json::Value = serde_json::from_str(raw).expect("valid parity JSON");

        // 1. Default sw_w and sw_temp parity
        let bundled = Engine::bundled();
        let want_sw_w = v["defaults"]["sw_w"].as_f64().unwrap();
        let want_sw_temp = v["defaults"]["sw_temp"].as_f64().unwrap();
        assert!((bundled.sw_w - want_sw_w).abs() < 1e-9);
        assert!((bundled.sw_temp - want_sw_temp).abs() < 1e-9);

        // 2. UnigramTokenizer + NFKC (U+0958 -> U+0915 U+093C) parity
        let tok = UnigramTokenizer::from_tsv(v["tokenizer"]["tsv"].as_str().unwrap());
        for tc in v["tokenizer"]["cases"].as_array().unwrap() {
            let name = tc["name"].as_str().unwrap();
            let input = tc["input"].as_str().unwrap();
            let want: Vec<usize> = tc["expected_ids"]
                .as_array()
                .unwrap()
                .iter()
                .map(|x| x.as_u64().unwrap() as usize)
                .collect();
            assert_eq!(tok.encode(input), want, "tokenizer mismatch for {name}");
        }

        // 3. Multi-sentence punctuation window parity
        for wc in v["window_cases"].as_array().unwrap() {
            let name = wc["name"].as_str().unwrap();
            let tokens: Vec<String> = wc["tokens"]
                .as_array()
                .unwrap()
                .iter()
                .map(|x| x.as_str().unwrap().to_string())
                .collect();
            let k = wc["k"].as_u64().unwrap() as usize;
            let want_lw: Vec<&str> = wc["expected_lw"].as_array().unwrap().iter().map(|x| x.as_str().unwrap()).collect();
            let want_rw: Vec<&str> = wc["expected_rw"].as_array().unwrap().iter().map(|x| x.as_str().unwrap()).collect();
            let (got_lw, got_rw) = sw_ctx_windows(&tokens, k);
            assert_eq!(got_lw, want_lw, "lw mismatch for {name}");
            assert_eq!(got_rw, want_rw, "rw mismatch for {name}");
        }

        // 4. Empty candidate list in BlendedSubwordCtx
        struct PanicSw;
        impl SubwordCtxScorer for PanicSw {
            fn log_probs(&self, _lw: &[&str], _rw: &[&str], _cand_words: &[String], _temp: f64, _min_lp: f64) -> Vec<f64> {
                panic!("must not be called on empty cand_words");
            }
        }
        let empty_blend = BlendedSubwordCtx::new(vec![(Box::new(PanicSw), 1.0)]);
        assert!(empty_blend.log_probs(&[], &[], &[], 1.15, -4.5).is_empty());

        struct FixedSw(Vec<f64>);
        impl SubwordCtxScorer for FixedSw {
            fn log_probs(&self, _lw: &[&str], _rw: &[&str], _cand_words: &[String], _temp: f64, _min_lp: f64) -> Vec<f64> {
                self.0.clone()
            }
        }

        // 5. Standalone SubwordCtx (self.ctx is None)
        let standalone = v["blend_cases"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["name"] == "standalone_subword_ctx")
            .unwrap();
        let lp_sw: Vec<f64> = standalone["lp_sw"].as_array().unwrap().iter().map(|x| x.as_f64().unwrap()).collect();
        let base: Vec<f64> = standalone["base_scores"].as_array().unwrap().iter().map(|x| x.as_f64().unwrap()).collect();
        let winner = standalone["expected_winner"].as_u64().unwrap() as usize;

        let mut no_ctx = Engine::from_parts(
            include_str!("../../../data/lex_ne.tsv"),
            include_str!("../../../data/direct_ne.tsv"),
            include_str!("../../../data/model.meta"),
            include_bytes!("../../../data/s2s.tlmw").to_vec(),
        )
        .expect("from_parts succeeds");
        assert!(!no_ctx.has_ctx());
        no_ctx.set_subword_ctx(Box::new(FixedSw(lp_sw)), want_sw_w);
        let mut segs = vec![
            post::Seg { src: "mero".into(), out: "मेरो".into(), word: true },
            post::Seg { src: " ".into(), out: " ".into(), word: false },
            post::Seg { src: "ghar".into(), out: "घार".into(), word: true },
            post::Seg { src: " ".into(), out: " ".into(), word: false },
            post::Seg { src: "chha".into(), out: "छ".into(), word: true },
        ];
        let mut ranked = BTreeMap::new();
        ranked.insert(
            2,
            vec![
                Ranked { word: "घर".into(), score: base[0], kind: Kind::Lex },
                Ranked { word: "घार".into(), score: base[1], kind: Kind::Lex },
            ],
        );
        no_ctx.ctx_rescore(&mut segs, &ranked);
        assert_eq!(segs[2].out, ["घर", "घार"][winner], "standalone SubwordCtx must rescore when self.ctx is None");

        // 6. All-OOV fallback (self.ctx is Some, all candidates are OOV in CtxNet vocab)
        let oov_case = v["blend_cases"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["name"] == "all_oov_fallback")
            .unwrap();
        let oov_lp_sw: Vec<f64> = oov_case["lp_sw"].as_array().unwrap().iter().map(|x| x.as_f64().unwrap()).collect();
        let oov_base: Vec<f64> = oov_case["base_scores"].as_array().unwrap().iter().map(|x| x.as_f64().unwrap()).collect();
        let oov_winner = oov_case["expected_winner"].as_u64().unwrap() as usize;

        let mut with_ctx = Engine::bundled();
        assert!(with_ctx.has_ctx());
        let ctx_ref = with_ctx.ctx.as_ref().unwrap();
        assert!(ctx_ref.vocab_id("दुर्लभक").is_none() && ctx_ref.vocab_id("दुर्लभख").is_none());
        with_ctx.set_subword_ctx(Box::new(FixedSw(oov_lp_sw)), want_sw_w);
        let mut oov_segs = vec![
            post::Seg { src: "mero".into(), out: "मेरो".into(), word: true },
            post::Seg { src: " ".into(), out: " ".into(), word: false },
            post::Seg { src: "rare".into(), out: "दुर्लभक".into(), word: true },
            post::Seg { src: " ".into(), out: " ".into(), word: false },
            post::Seg { src: "chha".into(), out: "छ".into(), word: true },
        ];
        let mut oov_ranked = BTreeMap::new();
        oov_ranked.insert(
            2,
            vec![
                Ranked { word: "दुर्लभक".into(), score: oov_base[0], kind: Kind::Beam },
                Ranked { word: "दुर्लभख".into(), score: oov_base[1], kind: Kind::Beam },
            ],
        );
        with_ctx.ctx_rescore(&mut oov_segs, &oov_ranked);
        assert_eq!(oov_segs[2].out, ["दुर्लभक", "दुर्लभख"][oov_winner], "all-OOV candidates must fall back to SubwordCtx");
    }
}

/// Hands freed heap pages back to the OS (glibc only). Call after dropping an engine.
pub fn release_memory() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        extern "C" {
            fn malloc_trim(pad: usize) -> i32;
        }
        // SAFETY: plain libc call without pointers.
        unsafe {
            malloc_trim(0);
        }
    }
}
