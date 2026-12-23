//! Compact frequency lexicon. Words are stored once, in frequency order, and found through sorted hash tables
//! of their phonetic keys, so 147k words fit in a few MB and load in a few tens of milliseconds.

use crate::keys::{dkey, h32, hash_dkey_and_nokey, hash_hdkey, hdkey, nokey};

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

    /// Words with exactly this skeleton key, most frequent first.
    pub fn full<'a>(&'a self, key: &str) -> impl Iterator<Item = &'a str> + 'a {
        let key = key.to_string();
        run(&self.full, &key).map(|i| self.word(i)).filter(move |w| dkey(w) == key).collect::<Vec<_>>().into_iter()
    }

    /// Words whose nasal-free key matches.
    pub fn nn<'a>(&'a self, nk: &str) -> impl Iterator<Item = &'a str> + 'a {
        let nk = nk.to_string();
        run(&self.nn, &nk).map(|i| self.word(i)).filter(move |w| nokey(&dkey(w)) == nk).collect::<Vec<_>>().into_iter()
    }

    /// Most frequent word in a spelling-variant class.
    pub fn snap<'a>(&'a self, hkey: &str) -> Option<&'a str> {
        run(&self.snap, hkey).map(|i| self.word(i)).find(|w| hdkey(w) == hkey)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
