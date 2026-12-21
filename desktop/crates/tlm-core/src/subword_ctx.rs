//! Zero-OOV SentencePiece Unigram Viterbi tokenizer and SubwordCtx scorer abstraction.
//! Mirrors `model/subword_ctx.py` and `docs/tlm.js`.

use std::collections::HashMap;
use unicode_normalization::UnicodeNormalization;

/// Pure-Rust SentencePiece Unigram Viterbi tokenizer (`sp_ne_8k.tsv`).
#[derive(Clone, Debug)]
pub struct UnigramTokenizer {
    vocab: HashMap<String, (usize, f64)>,
    max_chars: usize,
    pub unk_id: usize,
    pub mask_id: usize,
    pub num_id: usize,
    pub lat_id: usize,
}

impl UnigramTokenizer {
    pub fn from_tsv(tsv: &str) -> Self {
        let mut vocab = HashMap::new();
        let mut piece_to_id = HashMap::new();
        let mut max_chars = 1usize;
        let mut unk_id = 1usize;
        for (idx, raw) in tsv.lines().enumerate() {
            let l = raw.trim_end_matches('\r');
            if l.is_empty() {
                continue;
            }
            let mut parts = l.split('\t');
            let Some(piece) = parts.next() else { continue };
            let Some(sc_str) = parts.next() else { continue };
            let score: f64 = sc_str.parse().unwrap_or(0.0);
            let kind: u8 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
            piece_to_id.insert(piece.to_string(), idx);
            if kind == 2 {
                unk_id = idx;
            } else if kind == 0 {
                let clen = piece.chars().count();
                if clen > max_chars {
                    max_chars = clen;
                }
                vocab.insert(piece.to_string(), (idx, score));
            }
        }
        let mask_id = *piece_to_id.get("<mask>").unwrap_or(&4);
        let num_id = *piece_to_id.get("<num>").unwrap_or(&5);
        let lat_id = *piece_to_id.get("<lat>").unwrap_or(&6);
        Self { vocab, max_chars, unk_id, mask_id, num_id, lat_id }
    }

    /// Encode a single Devanagari/context token to at most 8 subword IDs.
    pub fn encode(&self, w: &str) -> Vec<usize> {
        if w == "<num>" {
            return vec![self.num_id];
        }
        if w == "<lat>" {
            return vec![self.lat_id];
        }
        let mut s = String::with_capacity(w.len() + 4);
        s.push('\u{2581}');
        for ch in w.nfkc() {
            if ch == ' ' {
                s.push('\u{2581}');
            } else {
                s.push(ch);
            }
        }
        let char_offsets: Vec<usize> = s.char_indices().map(|(b, _)| b).chain(std::iter::once(s.len())).collect();
        let n = char_offsets.len() - 1;
        let mut dp = vec![-1e18_f64; n + 1];
        let mut bt_prev = vec![0usize; n + 1];
        let mut bt_id = vec![self.unk_id; n + 1];
        dp[0] = 0.0;
        for i in 0..n {
            if dp[i] <= -1e17 {
                continue;
            }
            let mut matched = false;
            let end = (i + self.max_chars).min(n);
            for j in (i + 1)..=end {
                let sub = &s[char_offsets[i]..char_offsets[j]];
                if let Some(&(pid, sc)) = self.vocab.get(sub) {
                    let cand = dp[i] + sc;
                    if cand > dp[j] {
                        dp[j] = cand;
                        bt_prev[j] = i;
                        bt_id[j] = pid;
                    }
                    matched = true;
                }
            }
            if !matched {
                let cand = dp[i] - 100.0;
                if cand > dp[i + 1] {
                    dp[i + 1] = cand;
                    bt_prev[i + 1] = i;
                    bt_id[i + 1] = self.unk_id;
                }
            }
        }
        let mut ids = Vec::new();
        let mut cur = n;
        while cur > 0 {
            ids.push(bt_id[cur]);
            cur = bt_prev[cur];
        }
        ids.reverse();
        if ids.is_empty() {
            vec![self.unk_id]
        } else {
            ids.truncate(8);
            ids
        }
    }
}

/// Zero-OOV subword context rescorer trait (mirrors `SubwordOnnxCtx` / `BlendedSubwordCtx`).
pub trait SubwordCtxScorer: Send + Sync {
    fn log_probs(&self, lw: &[&str], rw: &[&str], cand_words: &[String], temp: f64, min_lp: f64) -> Vec<f64>;
}

/// Weighted ensemble of multiple `SubwordCtxScorer` implementations.
pub struct BlendedSubwordCtx {
    models: Vec<(Box<dyn SubwordCtxScorer>, f64)>,
}

impl BlendedSubwordCtx {
    pub fn new(models: Vec<(Box<dyn SubwordCtxScorer>, f64)>) -> Self {
        let tot: f64 = models.iter().map(|(_, w)| *w).sum();
        let norm = if tot > 0.0 { tot } else { 1.0 };
        Self {
            models: models.into_iter().map(|(m, w)| (m, w / norm)).collect(),
        }
    }
}

impl SubwordCtxScorer for BlendedSubwordCtx {
    fn log_probs(&self, lw: &[&str], rw: &[&str], cand_words: &[String], temp: f64, min_lp: f64) -> Vec<f64> {
        if cand_words.is_empty() {
            return Vec::new();
        }
        let mut acc = vec![0.0_f64; cand_words.len()];
        for (m, w) in &self.models {
            let lps = m.log_probs(lw, rw, cand_words, temp, min_lp);
            for (i, v) in lps.into_iter().enumerate() {
                if i < acc.len() {
                    acc[i] += w * v;
                }
            }
        }
        acc
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct MockSw(Vec<f64>);
    impl SubwordCtxScorer for MockSw {
        fn log_probs(&self, _lw: &[&str], _rw: &[&str], _cand_words: &[String], _temp: f64, _min_lp: f64) -> Vec<f64> {
            self.0.clone()
        }
    }

    #[test]
    fn unigram_viterbi_encodes_tokens() {
        let tsv = "<pad>\t0\t1\n<unk>\t0\t2\n<s>\t0\t1\n</s>\t0\t1\n<mask>\t0\t1\n<num>\t0\t1\n<lat>\t0\t1\n\u{2581}घर\t-2.0\t0\n\u{2581}\t-5.0\t0\nघ\t-4.0\t0\nर\t-4.0\t0\n";
        let tok = UnigramTokenizer::from_tsv(tsv);
        assert_eq!(tok.mask_id, 4);
        assert_eq!(tok.encode("घर"), vec![7]);
        assert_eq!(tok.encode("<num>"), vec![5]);
        assert_eq!(tok.encode("<lat>"), vec![6]);
    }

    #[test]
    fn blended_subword_ctx_weights_log_probs() {
        let b = BlendedSubwordCtx::new(vec![
            (Box::new(MockSw(vec![-1.0, -3.0])), 1.0),
            (Box::new(MockSw(vec![-2.0, -1.0])), 1.0),
        ]);
        let lp = b.log_probs(&["मेरो"], &["छ"], &["घर".into(), "घार".into()], 1.15, -4.5);
        assert!((lp[0] - (-1.5)).abs() < 1e-6);
        assert!((lp[1] - (-2.0)).abs() < 1e-6);
    }
}
