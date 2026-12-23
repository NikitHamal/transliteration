//! Compact skeleton-keyed Kneser-Ney stem-bigram LM (`subword_lm.tsv`).
//! Mirrors `CompactLM` and `lmSkel` in `docs/tlm.js` for optional previous-word context scoring.

use std::collections::HashMap;

const NASAL_FOLLOW: &str = "कखगघचछजझटठडढतथदधपफबभ";

/// Phonetic/orthographic skeleton for Nepali words used by `subword_lm.tsv`.
pub fn lm_skel(s: &str) -> String {
    let mut tmp = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\u{200d}' | '\u{200c}' => {}
            'ी' => tmp.push('ि'),
            'ू' => tmp.push('ु'),
            'ई' => tmp.push('इ'),
            'ऊ' => tmp.push('उ'),
            'ँ' => tmp.push('ं'),
            'श' | 'ष' => tmp.push('स'),
            'ण' => tmp.push('न'),
            'व' => tmp.push('ब'),
            'ृ' => tmp.push_str("रि"),
            _ => tmp.push(c),
        }
    }
    let tmp = tmp.replace("ङ्", "ं").replace("ञ्", "ं");
    let cs: Vec<char> = tmp.chars().collect();
    let mut out = String::with_capacity(tmp.len());
    for i in 0..cs.len() {
        if cs[i] == 'ं' && cs.get(i + 1).is_some_and(|n| NASAL_FOLLOW.contains(*n)) {
            out.push('न');
        } else {
            out.push(cs[i]);
        }
    }
    while out.ends_with('्') {
        out.pop();
    }
    out
}

pub struct CompactLM {
    n_total: f64,
    n_bi: f64,
    discount: f64,
    suf: Vec<(String, f64)>,
    u: HashMap<Box<str>, (f64, f64, f64)>,
    b: HashMap<Box<str>, f64>,
}

impl CompactLM {
    pub fn parse(text: &str) -> Self {
        let mut n_total = 1.0f64;
        let mut n_bi = 1.0f64;
        let mut discount = 0.75f64;
        let mut suf: Vec<(String, f64)> = Vec::new();
        let mut u: HashMap<Box<str>, (f64, f64, f64)> = HashMap::new();
        let mut b: HashMap<Box<str>, f64> = HashMap::new();
        let mut sec = "";

        for ln in text.lines() {
            if ln.is_empty() {
                continue;
            }
            if let Some(rest) = ln.strip_prefix("#H\t") {
                let mut p = rest.split('\t');
                if let (Some(a), Some(c), Some(d)) = (p.next(), p.next(), p.next()) {
                    n_total = a.parse().unwrap_or(1.0);
                    n_bi = c.parse().unwrap_or(1.0);
                    discount = d.parse().unwrap_or(0.75);
                }
                continue;
            }
            if let Some(rest) = ln.strip_prefix("#S\t") {
                if let Some((w, v)) = rest.split_once('\t') {
                    if let Ok(iv) = v.parse::<i32>() {
                        suf.push((w.to_string(), iv as f64 / 100.0));
                    }
                }
                continue;
            }
            if ln == "#U" || ln == "#B" {
                sec = ln;
                continue;
            }
            if sec == "#U" {
                let mut p = ln.split('\t');
                if let (Some(k), Some(a), Some(c), Some(d)) = (p.next(), p.next(), p.next(), p.next()) {
                    if let (Ok(fa), Ok(fc), Ok(fd)) = (a.parse::<f64>(), c.parse::<f64>(), d.parse::<f64>()) {
                        u.insert(k.into(), (fa, fc, fd));
                    }
                }
            } else if sec == "#B" {
                let mut p = ln.split('\t');
                if let (Some(k1), Some(k2), Some(v)) = (p.next(), p.next(), p.next()) {
                    if let Ok(fv) = v.parse::<f64>() {
                        let mut key = String::with_capacity(k1.len() + 1 + k2.len());
                        key.push_str(k1);
                        key.push('\t');
                        key.push_str(k2);
                        b.insert(key.into_boxed_str(), fv);
                    }
                }
            }
        }
        suf.sort_by(|a, b| b.0.chars().count().cmp(&a.0.chars().count()));
        Self { n_total, n_bi, discount, suf, u, b }
    }

    pub fn is_empty(&self) -> bool {
        self.u.is_empty()
    }

    fn pk(&self, s: &str) -> f64 {
        match self.u.get(s) {
            Some(&(_, _, cont)) => cont.max(0.5) / self.n_bi.max(1.0),
            None => 1e-7,
        }
    }

    fn kn(&self, ps: &str, s: &str) -> (f64, f64) {
        let (c1, nf) = if ps == "^" {
            (self.n_total / 12.0, self.n_bi / 40.0)
        } else {
            match self.u.get(ps) {
                Some(&(c1, nf, _)) => (c1, nf),
                None => return (self.pk(s).max(1e-8).ln(), 0.0),
            }
        };
        let mut key = String::with_capacity(ps.len() + 1 + s.len());
        key.push_str(ps);
        key.push('\t');
        key.push_str(s);
        let c = self.b.get(key.as_str()).copied().unwrap_or(0.0);
        let prob = ((c - self.discount).max(0.0) + self.discount * nf * self.pk(s)) / c1.max(1.0);
        (prob.max(1e-8).ln(), c)
    }

    /// Log-probability of `cand` given optional previous Devanagari word `prev`.
    pub fn lp(&self, prev: Option<&str>, cand: &str, lam: f64) -> f64 {
        if self.is_empty() {
            return 0.0;
        }
        let ps = match prev {
            Some(p) if !p.is_empty() => lm_skel(p),
            _ => "^".to_string(),
        };
        let s = lm_skel(cand);
        let (mut l, c) = self.kn(&ps, &s);
        if c <= 0.0 {
            let cand_chars = cand.chars().count();
            for (w, slp) in &self.suf {
                let w_chars = w.chars().count();
                if cand_chars >= w_chars + 2 && cand.ends_with(w.as_str()) {
                    let stem = &cand[..cand.len() - w.len()];
                    let st = lm_skel(stem);
                    if let Some(&(su_c, _, _)) = self.u.get(st.as_str()) {
                        if su_c > 20.0 {
                            let wc = self.u.get(s.as_str()).map(|x| x.0).unwrap_or(0.0);
                            let (l2, c2) = self.kn(&ps, &st);
                            if c2 > 0.0 || wc < 5.0 {
                                l = l.max(l2 + slp - lam);
                            }
                            break;
                        }
                    }
                }
            }
        }
        l
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skel_normalizes_variants() {
        assert_eq!(lm_skel("पानी"), lm_skel("पानि"));
        assert_eq!(lm_skel("शहर"), lm_skel("सहर"));
        assert_eq!(lm_skel("नेपाल्"), lm_skel("नेपाल"));
    }

    #[test]
    fn compact_lm_prefers_seen_bigram() {
        let data = "#H\t1000\t500\t0.75\n#S\tको\t-243\n#U\nतातो\t200\t50\t40\nपानि\t300\t60\t50\nपनि\t500\t80\t70\n#B\nतातो\tपानि\t120\n";
        let lm = CompactLM::parse(data);
        assert!(!lm.is_empty());
        let lp_water = lm.lp(Some("तातो"), "पानी", 0.85);
        let lp_also = lm.lp(Some("तातो"), "पनि", 0.85);
        assert!(lp_water > lp_also, "expected तातो पानी ({lp_water}) > तातो पनि ({lp_also})");
    }
}
