//! Compact frequency lexicon. Words are stored once, in frequency order, and found through sorted hash tables
//! of their phonetic keys, so 147k words fit in a few MB and load in a few tens of milliseconds.

use crate::keys::{dkey, h32, hash_dkey_and_nokey, hash_hdkey, hdkey, nokey};

/// Stack-allocated key buffer avoiding heap allocations on hot phonetic lookups (99.9% <= 48B).
enum SmallKey {
    Inline([u8; 48], u8),
    Heap(String),
}

impl SmallKey {
    #[inline]
    fn from_str(s: &str) -> Self {
        let b = s.as_bytes();
        if b.len() <= 48 {
            let mut buf = [0u8; 48];
            buf[..b.len()].copy_from_slice(b);
            SmallKey::Inline(buf, b.len() as u8)
        } else {
            SmallKey::Heap(s.to_string())
        }
    }

    #[inline]
    fn as_str(&self) -> &str {
        match self {
            SmallKey::Inline(buf, len) => {
                // SAFETY: constructed strictly from valid UTF-8 &str bytes.
                unsafe { std::str::from_utf8_unchecked(&buf[..*len as usize]) }
            }
            SmallKey::Heap(s) => s.as_str(),
        }
    }
}

type Index = Vec<(u32, u32)>;

pub struct Lex {
    words: String,
    offs: Vec<u32>,
    freq: Vec<u32>,
    full: Index,
    nn: Index,
    snap: Index,
    byw: Index,
}

fn run<'a>(ix: &'a [(u32, u32)], key: &str) -> impl Iterator<Item = u32> + 'a {
    let h = h32(key);
    let start = ix.partition_point(|e| e.0 < h);
    ix[start..].iter().take_while(move |e| e.0 == h).map(|e| e.1)
}

impl Lex {
    pub fn parse(text: &str) -> Lex {
        let mut rows: Vec<(&str, u32)> = Vec::with_capacity(text.len() / 24);
        for l in text.lines() {
            let mut p = l.split('\t');
            let (Some(w), Some(c)) = (p.next(), p.next()) else { continue };
            if w.is_empty() {
                continue;
            }
            rows.push((w, c.trim().parse().unwrap_or(1)));
        }
        rows.sort_unstable_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
        let n = rows.len();
        let mut words = String::with_capacity(text.len() / 2);
        let mut offs = Vec::with_capacity(n + 1);
        let mut freq = Vec::with_capacity(n);
        let mut full = Vec::with_capacity(n);
        let mut nn = Vec::with_capacity(n);
        let mut snap = Vec::with_capacity(n);
        let mut byw = Vec::with_capacity(n);
        for (i, (w, c)) in rows.iter().enumerate() {
            let i = i as u32;
            offs.push(words.len() as u32);
            words.push_str(w);
            freq.push(*c);
            let (full_h, nn_h) = hash_dkey_and_nokey(w);
            nn.push((nn_h, i));
            full.push((full_h, i));
            snap.push((hash_hdkey(w), i));
            byw.push((h32(w), i));
        }
        offs.push(words.len() as u32);
        full.sort_unstable();
        nn.sort_unstable();
        snap.sort_unstable();
        byw.sort_unstable();
        Lex { words, offs, freq, full, nn, snap, byw }
    }

    pub fn len(&self) -> usize {
        self.freq.len()
    }

    pub fn is_empty(&self) -> bool {
        self.freq.is_empty()
    }

    /// Iterates over `(word, freq)` pairs in descending frequency, ascending word order.
    pub fn iter(&self) -> impl Iterator<Item = (&str, u32)> + '_ {
        (0..self.freq.len()).map(|i| (self.word(i as u32), self.freq[i]))
    }

    /// Alias for [`iter`](Self::iter) yielding `(word, freq)` pairs across the lexicon.
    pub fn iter_words(&self) -> impl Iterator<Item = (&str, u32)> + '_ {
        self.iter()
    }

    pub fn word(&self, i: u32) -> &str {
        &self.words[self.offs[i as usize] as usize..self.offs[i as usize + 1] as usize]
    }

    fn find(&self, w: &str) -> Option<u32> {
        run(&self.byw, w).find(|&i| self.word(i) == w)
    }

    pub fn freq(&self, w: &str) -> Option<u32> {
        self.find(w).map(|i| self.freq[i as usize])
    }

    pub fn has(&self, w: &str) -> bool {
        self.find(w).is_some()
    }

    /// Serialize this lexicon into a flat, zero-sort binary `TLXB` v1 image.
    pub fn to_tlxb_bytes(&self) -> Vec<u8> {
        let n = self.freq.len();
        let words_bytes = self.words.as_bytes();
        // Header (32B) + offs ((n+1)*4) + freq (n*4) + 4 indexes (4*n*8) + words
        let total = 32 + (n + 1) * 4 + n * 4 + n * 32 + words_bytes.len();
        let mut out = Vec::with_capacity(total);
        out.extend_from_slice(b"TLXB");
        out.extend_from_slice(&1u32.to_le_bytes());
        out.extend_from_slice(&(n as u32).to_le_bytes());
        out.extend_from_slice(&(words_bytes.len() as u32).to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes()); // flags
        out.extend_from_slice(&[0u8; 12]); // reserved
        for &v in &self.offs {
            out.extend_from_slice(&v.to_le_bytes());
        }
        for &v in &self.freq {
            out.extend_from_slice(&v.to_le_bytes());
        }
        for ix in [&self.full, &self.nn, &self.snap, &self.byw] {
            for &(a, b) in ix {
                out.extend_from_slice(&a.to_le_bytes());
                out.extend_from_slice(&b.to_le_bytes());
            }
        }
        out.extend_from_slice(words_bytes);
        out
    }

    /// Load a pre-indexed `TLXB` v1 binary lexicon with zero TSV parsing, hashing, or sorting.
    pub fn from_tlxb_bytes(bytes: &[u8]) -> Result<Lex, String> {
        if bytes.len() < 32 || &bytes[0..4] != b"TLXB" {
            return Err("invalid TLXB magic".into());
        }
        let read_u32 = |off: usize| -> u32 {
            u32::from_le_bytes([bytes[off], bytes[off + 1], bytes[off + 2], bytes[off + 3]])
        };
        let ver = read_u32(4);
        if ver != 1 {
            return Err(format!("unsupported TLXB version {ver}"));
        }
        let n = read_u32(8) as usize;
        let words_len = read_u32(12) as usize;
        let expected = 32usize
            .checked_add((n + 1).checked_mul(4).ok_or("TLXB size overflow")?)
            .and_then(|v| v.checked_add(n.checked_mul(36)?))
            .and_then(|v| v.checked_add(words_len))
            .ok_or("TLXB size overflow")?;
        if bytes.len() != expected {
            return Err(format!("TLXB size mismatch: got {}, expected {expected}", bytes.len()));
        }
        let mut pos = 32usize;
        let read_u32_vec = |count: usize, p: &mut usize| -> Vec<u32> {
            let mut v = Vec::with_capacity(count);
            for chunk in bytes[*p..*p + count * 4].chunks_exact(4) {
                v.push(u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]));
            }
            *p += count * 4;
            v
        };
        let read_pair_vec = |count: usize, p: &mut usize| -> Index {
            let mut v = Vec::with_capacity(count);
            for chunk in bytes[*p..*p + count * 8].chunks_exact(8) {
                let a = u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
                let b = u32::from_le_bytes([chunk[4], chunk[5], chunk[6], chunk[7]]);
                v.push((a, b));
            }
            *p += count * 8;
            v
        };
        let offs = read_u32_vec(n + 1, &mut pos);
        let freq = read_u32_vec(n, &mut pos);
        let full = read_pair_vec(n, &mut pos);
        let nn = read_pair_vec(n, &mut pos);
        let snap = read_pair_vec(n, &mut pos);
        let byw = read_pair_vec(n, &mut pos);
        let words = std::str::from_utf8(&bytes[pos..pos + words_len])
            .map_err(|e| format!("TLXB invalid UTF-8: {e}"))?
            .to_string();
        if offs.first().copied().unwrap_or(1) != 0 || offs.last().copied().unwrap_or(0) as usize != words.len() {
            return Err("TLXB invalid offset table".into());
        }
        for w in offs.windows(2) {
            if w[0] > w[1] || !words.is_char_boundary(w[0] as usize) {
                return Err("TLXB non-monotonic or misaligned word offset".into());
            }
        }
        Ok(Lex { words, offs, freq, full, nn, snap, byw })
    }

    /// Words and frequencies with exactly this skeleton key, most frequent first.
    pub fn full_with_freq<'a>(&'a self, key: &str) -> impl Iterator<Item = (&'a str, u32)> + 'a {
        let iter = run(&self.full, key);
        let key_small = SmallKey::from_str(key);
        iter.filter_map(move |i| {
            let w = self.word(i);
            (dkey(w) == key_small.as_str()).then_some((w, self.freq[i as usize]))
        })
    }

    /// Words with exactly this skeleton key, most frequent first.
    pub fn full<'a>(&'a self, key: &str) -> impl Iterator<Item = &'a str> + 'a {
        self.full_with_freq(key).map(|(w, _)| w)
    }

    /// Words and frequencies whose nasal-free key matches, most frequent first.
    pub fn nn_with_freq<'a>(&'a self, nk: &str) -> impl Iterator<Item = (&'a str, u32)> + 'a {
        let iter = run(&self.nn, nk);
        let nk_small = SmallKey::from_str(nk);
        iter.filter_map(move |i| {
            let w = self.word(i);
            (nokey(&dkey(w)) == nk_small.as_str()).then_some((w, self.freq[i as usize]))
        })
    }

    /// Words whose nasal-free key matches.
    pub fn nn<'a>(&'a self, nk: &str) -> impl Iterator<Item = &'a str> + 'a {
        self.nn_with_freq(nk).map(|(w, _)| w)
    }

    /// Most frequent word in a spelling-variant class.
    pub fn snap<'a>(&'a self, hkey: &str) -> Option<&'a str> {
        run(&self.snap, hkey).map(|i| self.word(i)).find(|w| hdkey(w) == hkey)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    #[test]
    fn full_and_nn_with_freq_match_order_and_freqs() {
        // Words sharing dkey "kr" or nasal-free key "kr"
        let text = "\
कर\t100
कार\t500
करन\t300
किरण\t250
कर्ण\t400
कनार\t200
नमस्ते\t900
";
        let lex = Lex::parse(text);

        let full_words: Vec<&str> = lex.full("kr").collect();
        let full_wf: Vec<(&str, u32)> = lex.full_with_freq("kr").collect();
        assert_eq!(full_words, vec!["कार", "कर"]);
        assert_eq!(full_wf, vec![("कार", 500), ("कर", 100)]);
        for (w, f) in &full_wf {
            assert_eq!(lex.freq(w), Some(*f));
        }

        let nn_words: Vec<&str> = lex.nn("kr").collect();
        let nn_wf: Vec<(&str, u32)> = lex.nn_with_freq("kr").collect();
        assert_eq!(nn_words, vec!["कार", "कर्ण", "करन", "कनार", "कर"]);
        assert_eq!(
            nn_wf,
            vec![("कार", 500), ("कर्ण", 400), ("करन", 300), ("कनार", 200), ("कर", 100)]
        );
        for (w, f) in &nn_wf {
            assert_eq!(lex.freq(w), Some(*f));
        }
    }

    #[test]
    fn empty_and_missing_keys_return_empty() {
        let empty = Lex::parse("");
        assert_eq!(empty.full("kr").count(), 0);
        assert_eq!(empty.full_with_freq("kr").count(), 0);
        assert_eq!(empty.nn("kr").count(), 0);
        assert_eq!(empty.nn_with_freq("kr").count(), 0);

        let lex = Lex::parse("नमस्ते\t100\nनेपाल\t200\n");
        assert_eq!(lex.full("nonexistent").count(), 0);
        assert_eq!(lex.full_with_freq("nonexistent").count(), 0);
        assert_eq!(lex.nn("nonexistent").count(), 0);
        assert_eq!(lex.nn_with_freq("nonexistent").count(), 0);
    }

    #[test]
    fn lazy_take_scales_with_k_not_bucket_size() {
        // Build two lexicons whose "kr" bucket has 30 entries vs 1,500 entries by padding with halant/zwj
        // or repeated 'ा' (all reducing to dkey "kr" and nokey "kr").
        fn build_kr_lex(n: usize) -> Lex {
            let mut buf = String::with_capacity(n * 32);
            for i in 0..n {
                // "क" + (i + 1) copies of 'ा' + "र" -> dkey is always "kr" (finish drops 'a' after first char)
                buf.push('क');
                for _ in 0..=(i % 12) {
                    buf.push('ा');
                }
                for _ in 0..(i / 12) {
                    buf.push('्');
                }
                buf.push('र');
                buf.push('\t');
                buf.push_str(&(n - i + 10).to_string());
                buf.push('\n');
            }
            Lex::parse(&buf)
        }

        let small = build_kr_lex(30);
        let large = build_kr_lex(1500);

        assert_eq!(small.full("kr").count(), 30);
        assert_eq!(large.full("kr").count(), 1500);
        assert_eq!(small.full_with_freq("kr").take(2).count(), 2);
        assert_eq!(large.full_with_freq("kr").take(2).count(), 2);
        assert_eq!(small.nn_with_freq("kr").take(2).count(), 2);
        assert_eq!(large.nn_with_freq("kr").take(2).count(), 2);

        // In release builds, verify take(2) is O(K) rather than scaling 50x with bucket size.
        #[cfg(not(debug_assertions))]
        {
            let iters = 2_000;
            let measure = |f: &dyn Fn() -> u64| {
                let t0 = Instant::now();
                let mut acc = 0u64;
                for _ in 0..iters {
                    acc = acc.wrapping_add(f());
                }
                std::hint::black_box(acc);
                t0.elapsed()
            };

            let full_small = measure(&|| small.full("kr").take(2).map(|w| w.len() as u64).sum());
            let full_large = measure(&|| large.full("kr").take(2).map(|w| w.len() as u64).sum());
            assert!(
                full_large.as_nanos() < full_small.as_nanos().saturating_mul(10).max(50_000),
                "expected O(K) scaling for full().take(2): small={full_small:?}, large={full_large:?}"
            );

            let nn_small = measure(&|| small.nn("kr").take(2).map(|w| w.len() as u64).sum());
            let nn_large = measure(&|| large.nn("kr").take(2).map(|w| w.len() as u64).sum());
            assert!(
                nn_large.as_nanos() < nn_small.as_nanos().saturating_mul(10).max(50_000),
                "expected O(K) scaling for nn().take(2): small={nn_small:?}, large={nn_large:?}"
            );
        }
        let _ = Instant::now();
    }

    #[test]
    fn parse_indexes_match_reference_hashes_and_lookups() {
        let tsv = "\
नमस्ते\t500
क्षमा\t300
ज्ञान\t300
कंप\t200
कंत\t150
शहर\t100
सहर\t250
अआ\t50
";
        let lex = Lex::parse(tsv);
        assert_eq!(lex.len(), 8);
        assert_eq!(lex.freq("नमस्ते"), Some(500));
        assert!(lex.has("क्षमा"));
        assert!(!lex.has("छैन"));
        // Frequency ties sort ascending by word.
        let ordered: Vec<(&str, u32)> = lex.iter().collect();
        assert_eq!(ordered[1], ("क्षमा", 300));
        assert_eq!(ordered[2], ("ज्ञान", 300));

        // Every indexed entry matches reference h32 over string keys.
        let mut expected_full: Vec<(u32, u32)> = Vec::new();
        let mut expected_nn: Vec<(u32, u32)> = Vec::new();
        let mut expected_snap: Vec<(u32, u32)> = Vec::new();
        let mut expected_byw: Vec<(u32, u32)> = Vec::new();
        for (i, (w, _)) in lex.iter().enumerate() {
            let i = i as u32;
            let k = dkey(w);
            expected_full.push((h32(&k), i));
            expected_nn.push((h32(&nokey(&k)), i));
            expected_snap.push((h32(&hdkey(w)), i));
            expected_byw.push((h32(w), i));
        }
        expected_full.sort_unstable();
        expected_nn.sort_unstable();
        expected_snap.sort_unstable();
        expected_byw.sort_unstable();
        assert_eq!(lex.full, expected_full);
        assert_eq!(lex.nn, expected_nn);
        assert_eq!(lex.snap, expected_snap);
        assert_eq!(lex.byw, expected_byw);

        // Lookup methods agree with the rebuilt indexes.
        assert_eq!(lex.full(&dkey("नमस्ते")).collect::<Vec<_>>(), vec!["नमस्ते"]);
        assert_eq!(lex.nn(&nokey(&dkey("कंत"))).collect::<Vec<_>>(), vec!["कंत"]);
        assert_eq!(lex.snap(&hdkey("शहर")), Some("सहर"));
    }

    #[cfg(feature = "bundled")]
    #[test]
    fn bundled_lex_streaming_hashes_match_string_hashes() {
        let text = include_str!("../../../data/lex_ne.tsv");
        let lex = Lex::parse(text);
        assert!(lex.len() > 100_000);
        for (w, _) in lex.iter() {
            let k = dkey(w);
            assert_eq!(hash_dkey_and_nokey(w), (h32(&k), h32(&nokey(&k))), "mismatch for {w}");
            assert_eq!(hash_hdkey(w), h32(&hdkey(w)), "hdkey mismatch for {w}");
        }
    }

    #[test]
    fn tlxb_binary_roundtrip_matches_parse() {
        let text = "नमस्ते\t900\nकार\t500\nकर्ण\t400\nकरन\t300\nकिरण\t250\nकनार\t200\nकर\t100\n";
        let orig = Lex::parse(text);
        let bytes = orig.to_tlxb_bytes();
        let loaded = Lex::from_tlxb_bytes(&bytes).expect("valid TLXB");
        assert_eq!(loaded.len(), orig.len());
        assert_eq!(loaded.full("kr").collect::<Vec<_>>(), orig.full("kr").collect::<Vec<_>>());
        assert_eq!(loaded.nn("kr").collect::<Vec<_>>(), orig.nn("kr").collect::<Vec<_>>());
        assert_eq!(loaded.freq("नमस्ते"), Some(900));
        assert!(Lex::from_tlxb_bytes(b"BAD!").is_err());
    }
}
