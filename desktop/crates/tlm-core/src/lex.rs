//! Compact frequency lexicon. Words are stored once, in frequency order, and found through sorted hash tables
//! of their phonetic keys, so 147k words fit in a few MB and load in a few tens of milliseconds.

use crate::keys::{dkey, dkey_nodiac, h32, hdkey};

type Index = Vec<(u32, u32)>;

pub struct Lex {
    words: String,
    offs: Vec<u32>,
    freq: Vec<u32>,
    full: Index,
    nn: Index,
    snap: Index,
    cbsnap: Index,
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
        rows.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
        let mut words = String::with_capacity(text.len() / 2);
        let mut offs = Vec::with_capacity(rows.len() + 1);
        let mut freq = Vec::with_capacity(rows.len());
        let (mut full, mut nn, mut snap, mut cbsnap, mut byw) = (Index::new(), Index::new(), Index::new(), Index::new(), Index::new());
        for (i, (w, c)) in rows.iter().enumerate() {
            let i = i as u32;
            offs.push(words.len() as u32);
            words.push_str(w);
            freq.push(*c);
            let k = dkey(w);
            nn.push((h32(&dkey_nodiac(w)), i));
            full.push((h32(&k), i));
            snap.push((h32(&hdkey(w)), i));
            if w.contains('ँ') {
                let cb = w.replace('ँ', "");
                cbsnap.push((h32(&cb), i));
            }
            byw.push((h32(w), i));
        }
        offs.push(words.len() as u32);
        full.sort_unstable();
        nn.sort_unstable();
        snap.sort_unstable();
        cbsnap.sort_unstable();
        byw.sort_unstable();
        Lex { words, offs, freq, full, nn, snap, cbsnap, byw }
    }

    pub fn len(&self) -> usize {
        self.freq.len()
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

    /// Words whose diacritic-free nasal skeleton key matches.
    pub fn nn<'a>(&'a self, nk: &str) -> impl Iterator<Item = &'a str> + 'a {
        let nk = nk.to_string();
        run(&self.nn, &nk).map(|i| self.word(i)).filter(move |w| dkey_nodiac(w) == nk).collect::<Vec<_>>().into_iter()
    }

    /// Most frequent word in a spelling-variant class.
    pub fn snap<'a>(&'a self, hkey: &str) -> Option<&'a str> {
        run(&self.snap, hkey).map(|i| self.word(i)).find(|w| hdkey(w) == hkey)
    }

    /// Most frequent chandrabindu-bearing word matching the given chandrabindu-free base.
    pub fn cbsnap<'a>(&'a self, base: &str) -> Option<&'a str> {
        run(&self.cbsnap, base)
            .map(|i| self.word(i))
            .find(|w| w.replace('ँ', "") == base)
    }
}
