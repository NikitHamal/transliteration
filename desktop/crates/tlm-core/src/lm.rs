//! Compact skeleton-keyed Kneser-Ney stem-bigram LM (`subword_lm.tsv`).
//! Mirrors `lm_skel` and `CompactLM` in `model/hybrid.py` and `docs/tlm.js` with zero runtime dependencies.

use std::collections::HashMap;
use std::sync::Mutex;

const ANUSVARA_FOLLOW: &str = "कखगघचछजझटठडढतथदधपफबभ";

/// Phonetic/orthographic skeleton used by `CompactLM` (`model/hybrid.py:lm_skel`).
pub fn lm_skel(s: &str) -> String {
    let mut tmp = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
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
            'ङ' | 'ञ' if chars.peek() == Some(&'्') => {
                chars.next();
                tmp.push('ं');
            }
            _ => tmp.push(c),
        }
    }
    let cs: Vec<char> = tmp.chars().collect();
    let mut out = String::with_capacity(tmp.len());
    for i in 0..cs.len() {
        let c = cs[i];
        if c == 'ं' && cs.get(i + 1).map_or(false, |&nx| ANUSVARA_FOLLOW.contains(nx)) {
            out.push('न');
        } else if c == 'ृ' {
            out.push_str("रि");
        } else {
            out.push(c);
        }
    }
    while out.ends_with('्') {
        out.pop();
    }
    out
}

/// Skeleton-keyed Kneser-Ney (d=0.75) stem-bigram LM with productive-suffix backoff.
pub struct CompactLM {
    n: f64,
    nb: f64,
    d: f64,
    u: HashMap<String, (f64, f64, f64)>,
    b: HashMap<String, HashMap<String, f64>>,
    suf: Vec<(String, usize, f64)>,
    sk_cache: Mutex<HashMap<String, String>>,
    lp_cache: Mutex<HashMap<(Option<String>, String, u64), f64>>,
}

impl CompactLM {
    pub fn parse(text: &str) -> Result<CompactLM, String> {
        let mut n = 0.0f64;
        let mut nb = 0.0f64;
        let mut d = 0.75f64;
        let mut has_header = false;
        let mut u: HashMap<String, (f64, f64, f64)> = HashMap::new();
        let mut b: HashMap<String, HashMap<String, f64>> = HashMap::new();
        let mut suf: Vec<(String, usize, f64)> = Vec::new();
        let mut sec = "";

        for ln in text.lines() {
            if ln.is_empty() {
                continue;
            }
            if ln.starts_with("#H") {
                let p: Vec<&str> = ln.split('\t').collect();
                if p.len() < 4 {
                    return Err("malformed #H line in subword_lm.tsv".into());
                }
                n = p[1].parse::<f64>().map_err(|_| "bad N in subword_lm.tsv")?;
                nb = p[2].parse::<f64>().map_err(|_| "bad NB in subword_lm.tsv")?;
                d = p[3].parse::<f64>().map_err(|_| "bad d in subword_lm.tsv")?;
                has_header = true;
                continue;
            }
            if ln.starts_with("#S") {
                let p: Vec<&str> = ln.split('\t').collect();
                if p.len() < 3 {
                    return Err("malformed #S line in subword_lm.tsv".into());
                }
                let q = p[2].parse::<i64>().map_err(|_| "bad #S score in subword_lm.tsv")?;
                let w = p[1].to_string();
                let w_chars = w.chars().count();
                suf.push((w, w_chars, q as f64 / 100.0));
                continue;
            }
            if ln == "#U" || ln == "#B" {
                sec = ln;
                continue;
            }
            let p: Vec<&str> = ln.split('\t').collect();
            match sec {
                "#U" => {
                    if p.len() < 4 {
                        return Err("malformed #U line in subword_lm.tsv".into());
                    }
                    let c1 = p[1].parse::<f64>().map_err(|_| "bad #U c1")?;
                    let nf = p[2].parse::<f64>().map_err(|_| "bad #U nf")?;
                    let cont = p[3].parse::<f64>().map_err(|_| "bad #U cont")?;
                    u.insert(p[0].to_string(), (c1, nf, cont));
                }
                "#B" => {
                    if p.len() < 3 {
                        return Err("malformed #B line in subword_lm.tsv".into());
                    }
                    let c = p[2].parse::<f64>().map_err(|_| "bad #B count")?;
                    b.entry(p[0].to_string()).or_default().insert(p[1].to_string(), c);
                }
                _ => return Err("unexpected data before #U/#B section in subword_lm.tsv".into()),
            }
        }

        if !has_header || !n.is_finite() || !nb.is_finite() || !d.is_finite() || n <= 0.0 || nb <= 0.0 || u.is_empty() {
            return Err("incomplete or invalid subword_lm.tsv".into());
        }
        suf.sort_by(|a, b| b.1.cmp(&a.1));

        Ok(CompactLM {
            n,
            nb,
            d,
            u,
            b,
            suf,
            sk_cache: Mutex::new(HashMap::new()),
            lp_cache: Mutex::new(HashMap::new()),
        })
    }

    pub fn sk(&self, w: &str) -> String {
        if let Some(r) = self.sk_cache.lock().unwrap().get(w) {
            return r.clone();
        }
        let r = lm_skel(w);
        let mut cache = self.sk_cache.lock().unwrap();
        if cache.len() > 100_000 {
            cache.clear();
        }
        cache.insert(w.to_string(), r.clone());
        r
    }

    fn pk(&self, s: &str) -> f64 {
        match self.u.get(s) {
            Some(&(_, _, cont)) => cont.max(0.5) / self.nb,
            None => 1e-7,
        }
    }

    fn kn(&self, ps: &str, s: &str) -> (f64, f64) {
        let (c1, nf) = if ps == "^" {
            (self.n / 12.0, self.nb / 40.0)
        } else {
            match self.u.get(ps) {
                Some(&(c1, nf, _)) => (c1, nf),
                None => return (self.pk(s).max(1e-8).ln(), 0.0),
            }
        };
        let c = self.b.get(ps).and_then(|m| m.get(s)).copied().unwrap_or(0.0);
        let prob = ((c - self.d).max(0.0) + self.d * nf * self.pk(s)) / c1.max(1.0);
        (prob.max(1e-8).ln(), c)
    }

    pub fn lp(&self, prev: Option<&str>, cand: &str, lam: f64) -> f64 {
        let key = (prev.map(str::to_string), cand.to_string(), lam.to_bits());
        if let Some(&r) = self.lp_cache.lock().unwrap().get(&key) {
            return r;
        }
        let ps = match prev {
            None => "^".to_string(),
            Some(p) => self.sk(p),
        };
        let s = self.sk(cand);
        let (mut l, c) = self.kn(&ps, &s);
        if c <= 0.0 {
            let cand_chars = cand.chars().count();
            for (w, w_chars, slp) in &self.suf {
                if cand_chars >= w_chars + 2 {
                    if let Some(stem) = cand.strip_suffix(w.as_str()) {
                        let st = self.sk(stem);
                        if let Some(&(su0, _, _)) = self.u.get(&st) {
                            if su0 > 20.0 {
                                let wc = self.u.get(&s).map_or(0.0, |u| u.0);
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
        }
        let mut cache = self.lp_cache.lock().unwrap();
        if cache.len() > 400_000 {
            cache.clear();
        }
        cache.insert(key, l);
        l
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lm_skel_normalizes_nepali_variants() {
        assert_eq!(lm_skel("पानी"), "पानि");
        assert_eq!(lm_skel("पूरा"), "पुरा");
        assert_eq!(lm_skel("ईश्वर"), "इस्बर");
        assert_eq!(lm_skel("ऊर्जा"), "उर्जा");
        assert_eq!(lm_skel("सङ्घ"), "सनघ");
        assert_eq!(lm_skel("संवाद"), "सनबाद");
        assert_eq!(lm_skel("अञ्जन"), "अनजन");
        assert_eq!(lm_skel("कृषि"), "करिसि");
        assert_eq!(lm_skel("गर्\u{200d}यो"), "गर्यो");
        assert_eq!(lm_skel("पर्\u{200c}छ"), "पर्छ");
        assert_eq!(lm_skel("जान्"), "जान");
        assert_eq!(lm_skel("बाँकीले"), "बानकिले");
    }

    #[test]
    fn compact_lm_kneser_ney_and_suffix_backoff() {
        let tsv = "\
#H\t1000\t200\t0.75
#S\tले\t-326
#S\tहरूलाई\t-751
#U
म\t100\t20\t15
बानकि\t50\t10\t8
पनि\t200\t40\t30
#B
म\tबानकि\t12
^\tम\t25
";
        let lm = CompactLM::parse(tsv).unwrap();

        // Direct bigram hit should beat unseen unigram backoff
        let hit = lm.lp(Some("म"), "बाँकी", 0.85);
        let miss = lm.lp(Some("म"), "अज्ञात", 0.85);
        assert!(hit > miss, "expected bigram hit ({hit}) > miss ({miss})");

        // Productive suffix backoff: "बाँकीले" (6 chars) >= "ले" (2 chars) + 2, stem "बाँकी" -> skel "बानकि" (count 50 > 20)
        // Bigram ("म", "बानकि") has c2 = 12 > 0, so backoff applies: l2 + (-3.26) - 0.85
        let suffixed = lm.lp(Some("म"), "बाँकीले", 0.85);
        let expected = hit - 3.26 - 0.85;
        assert!((suffixed - expected).abs() < 1e-9, "got {suffixed}, expected {expected}");

        // Short word check uses Unicode scalar count (chars().count()), not UTF-8 bytes:
        // "मले" has 3 chars < 2 + 2 = 4, even though UTF-8 byte length is 9 >= 6 + 2 = 8.
        let short_no_backoff = lm.lp(Some("म"), "मले", 0.85);
        let raw_unseen = lm.kn("म", "मले").0;
        assert!((short_no_backoff - raw_unseen).abs() < 1e-12);
    }

    #[test]
    fn compact_lm_rejects_malformed_input() {
        assert!(CompactLM::parse("").is_err());
        assert!(CompactLM::parse("#H\t100\t50\t0.75\n").is_err());
        assert!(CompactLM::parse("garbage\tline\n").is_err());
    }

    #[cfg(feature = "bundled")]
    #[test]
    fn bundled_subword_lm_matches_python_reference_lp() {
        let lm = CompactLM::parse(include_str!("../../../data/subword_lm.tsv")).unwrap();
        let cases = [
            (Some("नयाँ"), "मोज", -14.732747),
            (Some("नयाँ"), "मोजा", -14.771213),
            (Some("मोज"), "हरायो", -12.152284),
            (Some("मोजा"), "हरायो", -11.788087),
            (Some("तातो"), "मोज", -13.643761),
            (Some("तातो"), "मोजा", -13.682227),
            (Some("मोज"), "लगाउनु", -11.622344),
            (Some("मोजा"), "लगाउनु", -11.258147),
        ];
        for (prev, cand, want) in cases {
            let got = lm.lp(prev, cand, 0.85);
            assert!((got - want).abs() < 1e-5, "lp({prev:?}, {cand}) = {got}, want {want}");
        }
    }
}
