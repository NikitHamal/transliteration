//! Compact skeleton-keyed Kneser-Ney stem-bigram LM (`subword_lm.tsv`).
//! Mirrors `CompactLM` and `lmSkel` in `docs/tlm.js` for optional previous-word context scoring.

use std::collections::HashMap;
use std::sync::OnceLock;

const NASAL_FOLLOW: &str = "कखगघचछजझटठडढतथदधपफबभ";
const BOS_ID: u32 = u32::MAX;
const EMPTY_SLOT: u32 = 0;
const EMPTY_BIGRAM: u64 = 0;

#[inline]
fn pack_bigram(prev_id: u32, curr_id: u32) -> u64 {
    // Store `curr_id + 1` in the low 32 bits so valid keys are always non-zero (`EMPTY_BIGRAM == 0`).
    ((prev_id as u64) << 32) | ((curr_id as u64) + 1)
}

#[inline]
fn finish_hash(mut h: u32) -> u32 {
    h ^= h >> 16;
    h = h.wrapping_mul(0x85eb_ca6b);
    h ^= h >> 13;
    h
}

#[inline]
fn hash_str(s: &str) -> u32 {
    let mut h = 0x811c_9dc5u32;
    for &b in s.as_bytes() {
        h = (h ^ b as u32).wrapping_mul(0x0100_0193);
    }
    finish_hash(h)
}

#[inline]
fn hash_u64(k: u64) -> usize {
    let x = (k ^ (k >> 33)).wrapping_mul(0xff51_afd7_ed55_8ccd);
    (x >> 32) as usize
}

#[inline]
fn parse_f64_fast(s: &str) -> Option<f64> {
    let bytes = s.as_bytes();
    if !bytes.is_empty() && bytes.len() <= 15 {
        let mut val = 0u64;
        for &b in bytes {
            let d = b.wrapping_sub(b'0');
            if d > 9 {
                return s.parse::<f64>().ok();
            }
            val = val * 10 + d as u64;
        }
        return Some(val as f64);
    }
    s.parse::<f64>().ok()
}

/// Scans a tab-terminated token starting at `pos`, computing its `hash_str` in the same pass.
/// Returns `Some((token_slice, hash))` and advances `pos` past `'\t'`, or `None` if newline/EOF is hit first.
#[inline]
fn scan_tab_hashed<'a>(text: &'a str, bytes: &[u8], pos: &mut usize) -> Option<(&'a str, u32)> {
    let start = *pos;
    let mut i = start;
    let len = bytes.len();
    let mut h = 0x811c_9dc5u32;
    while i < len {
        let b = bytes[i];
        if b <= b'\r' {
            if b == b'\t' {
                *pos = i + 1;
                return Some((&text[start..i], finish_hash(h)));
            }
            if b == b'\n' || b == b'\r' {
                *pos = i;
                return None;
            }
        }
        h = (h ^ b as u32).wrapping_mul(0x0100_0193);
        i += 1;
    }
    *pos = len;
    None
}

/// Scans a tab- or line-terminated `f64` field starting at `pos` with an integer fast path.
/// Advances `pos` past `'\t'` (if `expect_tab`) or leaves `pos` at `'\r'`/`'\n'`/EOF.
#[inline]
fn scan_f64(text: &str, bytes: &[u8], pos: &mut usize, expect_tab: bool) -> Option<f64> {
    let start = *pos;
    let mut i = start;
    let len = bytes.len();
    let mut val = 0u64;
    let mut digits = 0usize;
    let mut all_digits = true;
    while i < len {
        let b = bytes[i];
        let d = b.wrapping_sub(b'0');
        if d <= 9 {
            if digits < 15 {
                val = val * 10 + d as u64;
                digits += 1;
            } else {
                all_digits = false;
            }
            i += 1;
            continue;
        }
        if b == b'\t' {
            *pos = if expect_tab { i + 1 } else { i };
            return if all_digits && digits > 0 {
                Some(val as f64)
            } else {
                text[start..i].parse::<f64>().ok()
            };
        }
        if b == b'\n' || b == b'\r' {
            *pos = i;
            if expect_tab {
                return None;
            }
            return if all_digits && digits > 0 {
                Some(val as f64)
            } else {
                text[start..i].parse::<f64>().ok()
            };
        }
        all_digits = false;
        i += 1;
    }
    *pos = len;
    if expect_tab || start == len {
        return None;
    }
    if all_digits && digits > 0 {
        Some(val as f64)
    } else {
        text[start..len].parse::<f64>().ok()
    }
}

#[inline]
fn skip_to_next_line(bytes: &[u8], pos: &mut usize) {
    let mut i = *pos;
    let len = bytes.len();
    if i < len && bytes[i] == b'\n' {
        *pos = i + 1;
        return;
    }
    while i < len && bytes[i] != b'\n' {
        i += 1;
    }
    if i < len {
        i += 1;
    }
    *pos = i;
}

#[inline]
fn arena_word<'a>(words: &'a str, offs: &[u32], id: u32) -> &'a str {
    let i = id as usize;
    &words[offs[i] as usize..offs[i + 1] as usize]
}

fn grow_index(index: &mut Vec<(u32, u32)>) {
    let new_len = (index.len() * 2).max(32);
    let mask = new_len - 1;
    let mut next = vec![(0u32, EMPTY_SLOT); new_len];
    for &(h, id_plus_1) in index.iter() {
        if id_plus_1 == EMPTY_SLOT {
            continue;
        }
        let mut slot = (h as usize) & mask;
        while next[slot].1 != EMPTY_SLOT {
            slot = (slot + 1) & mask;
        }
        next[slot] = (h, id_plus_1);
    }
    *index = next;
}

#[inline]
fn index_lookup_hashed(words: &str, offs: &[u32], index: &[(u32, u32)], s: &str, h: u32) -> Option<u32> {
    let mask = index.len().checked_sub(1)?;
    let mut slot = (h as usize) & mask;
    loop {
        let (eh, id_plus_1) = index[slot];
        if id_plus_1 == EMPTY_SLOT {
            return None;
        }
        let id = id_plus_1 - 1;
        if eh == h && arena_word(words, offs, id) == s {
            return Some(id);
        }
        slot = (slot + 1) & mask;
    }
}

#[inline]
fn index_lookup(words: &str, offs: &[u32], index: &[(u32, u32)], s: &str) -> Option<u32> {
    index_lookup_hashed(words, offs, index, s, hash_str(s))
}

#[inline]
fn index_intern_hashed(
    words: &mut String,
    offs: &mut Vec<u32>,
    index: &mut Vec<(u32, u32)>,
    count: &mut u32,
    s: &str,
    h: u32,
) -> (u32, bool) {
    if ((*count as usize) + 1) * 5 >= index.len() * 4 {
        grow_index(index);
    }
    let mask = index.len() - 1;
    let mut slot = (h as usize) & mask;
    loop {
        let (eh, id_plus_1) = index[slot];
        if id_plus_1 == EMPTY_SLOT {
            let new_id = *count;
            debug_assert!(new_id < u32::MAX - 1);
            words.push_str(s);
            offs.push(words.len() as u32);
            index[slot] = (h, new_id + 1);
            *count = new_id + 1;
            return (new_id, true);
        }
        let id = id_plus_1 - 1;
        if eh == h && arena_word(words, offs, id) == s {
            return (id, false);
        }
        slot = (slot + 1) & mask;
    }
}

fn grow_bigrams(table: &mut Vec<(u64, f64)>) {
    let new_len = (table.len() * 2).max(32);
    let mask = new_len - 1;
    let mut next = vec![(EMPTY_BIGRAM, 0.0f64); new_len];
    for &(k, v) in table.iter() {
        if k == EMPTY_BIGRAM {
            continue;
        }
        let mut slot = hash_u64(k) & mask;
        while next[slot].0 != EMPTY_BIGRAM {
            slot = (slot + 1) & mask;
        }
        next[slot] = (k, v);
    }
    *table = next;
}

#[inline]
fn bigram_insert(table: &mut Vec<(u64, f64)>, len: &mut usize, key: u64, val: f64) {
    if (*len + 1) * 10 >= table.len() * 7 {
        grow_bigrams(table);
    }
    let mask = table.len() - 1;
    let mut slot = hash_u64(key) & mask;
    loop {
        let k = table[slot].0;
        if k == EMPTY_BIGRAM {
            table[slot] = (key, val);
            *len += 1;
            return;
        }
        if k == key {
            table[slot].1 = val;
            return;
        }
        slot = (slot + 1) & mask;
    }
}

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
    /// `(suffix, char_count, log_prob)` sorted descending by `char_count`.
    suf: Vec<(String, usize, f64)>,
    /// Contiguous UTF-8 arena holding all interned skeleton strings.
    words: String,
    /// Byte offsets into `words` (`offs.len() == token_count + 1`).
    offs: Vec<u32>,
    /// Pre-sized power-of-2 open-addressing `(h32, id)` index (`EMPTY_SLOT` sentinel).
    index: Vec<(u32, u32)>,
    /// Unigram `(count, num_followers, continuation_count)` indexed by `id` for `#U` tokens.
    unigrams: Vec<(f64, f64, f64)>,
    /// Pre-sized power-of-2 open-addressing `(pack_bigram(prev_id, curr_id), count)` table (`EMPTY_BIGRAM` sentinel).
    bigrams: Vec<(u64, f64)>,
    /// Lazily-built inverted index `prev_id -> sorted Vec<(curr_id, count)>` for fast `bigrams_for` lookups.
    by_prev: OnceLock<HashMap<u32, Vec<(u32, f64)>>>,
}

impl CompactLM {
    pub fn parse(text: &str) -> Self {
        let mut n_total = 1.0f64;
        let mut n_bi = 1.0f64;
        let mut discount = 0.75f64;
        let mut suf: Vec<(String, usize, f64)> = Vec::new();

        let est_u = (text.len() / 85).max(16);
        let est_b = (text.len() / 55).max(16);
        let index_cap = (est_u * 2).max(32).next_power_of_two();
        let bigram_cap = (est_b * 10 / 7).max(32).next_power_of_two();

        let mut words = String::with_capacity(text.len() / 4);
        let mut offs: Vec<u32> = Vec::with_capacity(est_u + 1);
        offs.push(0);
        let mut index: Vec<(u32, u32)> = vec![(0, EMPTY_SLOT); index_cap];
        let mut word_count = 0u32;
        let mut unigrams: Vec<(f64, f64, f64)> = Vec::with_capacity(est_u);
        let mut bigrams: Vec<(u64, f64)> = vec![(EMPTY_BIGRAM, 0.0); bigram_cap];
        let mut bigram_len = 0usize;
        let mut sec = 0u8; // 0 = header, 1 = #U, 2 = #B

        let bytes = text.as_bytes();
        let len = bytes.len();
        let mut pos = 0usize;

        while pos < len {
            let b0 = bytes[pos];
            if b0 == b'\n' || b0 == b'\r' {
                pos += 1;
                continue;
            }
            if b0 == b'#' {
                let start = pos;
                let mut end = pos;
                while end < len && bytes[end] != b'\n' && bytes[end] != b'\r' {
                    end += 1;
                }
                let ln = &text[start..end];
                pos = end;
                skip_to_next_line(bytes, &mut pos);
                if let Some(rest) = ln.strip_prefix("#H\t") {
                    let mut p = rest.split('\t');
                    if let (Some(a), Some(c), Some(d)) = (p.next(), p.next(), p.next()) {
                        n_total = parse_f64_fast(a).unwrap_or(1.0);
                        n_bi = parse_f64_fast(c).unwrap_or(1.0);
                        discount = parse_f64_fast(d).unwrap_or(0.75);
                    }
                } else if let Some(rest) = ln.strip_prefix("#S\t") {
                    if let Some((w, v)) = rest.split_once('\t') {
                        if let Ok(iv) = v.parse::<i32>() {
                            suf.push((w.to_string(), w.chars().count(), iv as f64 / 100.0));
                        }
                    }
                } else if ln == "#U" {
                    sec = 1;
                } else if ln == "#B" {
                    sec = 2;
                }
                continue;
            }
            if sec == 1 {
                if let Some((k, h)) = scan_tab_hashed(text, bytes, &mut pos) {
                    if let Some(fa) = scan_f64(text, bytes, &mut pos, true) {
                        if let Some(fc) = scan_f64(text, bytes, &mut pos, true) {
                            if let Some(fd) = scan_f64(text, bytes, &mut pos, false) {
                                let (id, is_new) =
                                    index_intern_hashed(&mut words, &mut offs, &mut index, &mut word_count, k, h);
                                let idx = id as usize;
                                if is_new && idx == unigrams.len() {
                                    unigrams.push((fa, fc, fd));
                                } else if idx < unigrams.len() {
                                    unigrams[idx] = (fa, fc, fd);
                                }
                            }
                        }
                    }
                }
                skip_to_next_line(bytes, &mut pos);
            } else if sec == 2 {
                if let Some((k1, h1)) = scan_tab_hashed(text, bytes, &mut pos) {
                    if let Some((k2, h2)) = scan_tab_hashed(text, bytes, &mut pos) {
                        if let Some(fv) = scan_f64(text, bytes, &mut pos, false) {
                            let prev_id = if k1 == "^" {
                                Some(BOS_ID)
                            } else {
                                index_lookup_hashed(&words, &offs, &index, k1, h1)
                                    .filter(|&id| (id as usize) < unigrams.len())
                            };
                            if let Some(pid) = prev_id {
                                // Intern `k2` even if absent from `#U` so bigram count still applies
                                // while `unigrams.get(cid)` remains `None`.
                                let cid = match index_lookup_hashed(&words, &offs, &index, k2, h2) {
                                    Some(id) => id,
                                    None => {
                                        index_intern_hashed(
                                            &mut words,
                                            &mut offs,
                                            &mut index,
                                            &mut word_count,
                                            k2,
                                            h2,
                                        )
                                        .0
                                    }
                                };
                                bigram_insert(&mut bigrams, &mut bigram_len, pack_bigram(pid, cid), fv);
                            }
                        }
                    }
                }
                skip_to_next_line(bytes, &mut pos);
            } else {
                skip_to_next_line(bytes, &mut pos);
            }
        }
        suf.sort_by_key(|a| std::cmp::Reverse(a.1));
        Self { n_total, n_bi, discount, suf, words, offs, index, unigrams, bigrams, by_prev: OnceLock::new() }
    }

    /// Serialize this `CompactLM` into a flat binary `CLM1` v1 image for sub-2ms cold loads.
    pub fn to_clm1_bytes(&self) -> Vec<u8> {
        let words_b = self.words.as_bytes();
        let suf_bytes: usize = self.suf.iter().map(|(s, _, _)| 4 + s.len() + 4 + 8).sum();
        let total = 56
            + suf_bytes
            + words_b.len()
            + self.offs.len() * 4
            + self.index.len() * 8
            + self.unigrams.len() * 24
            + self.bigrams.len() * 16;
        let mut out = Vec::with_capacity(total);
        out.extend_from_slice(b"CLM1");
        out.extend_from_slice(&1u32.to_le_bytes());
        out.extend_from_slice(&self.n_total.to_le_bytes());
        out.extend_from_slice(&self.n_bi.to_le_bytes());
        out.extend_from_slice(&self.discount.to_le_bytes());
        out.extend_from_slice(&(self.suf.len() as u32).to_le_bytes());
        out.extend_from_slice(&(words_b.len() as u32).to_le_bytes());
        out.extend_from_slice(&(self.offs.len() as u32).to_le_bytes());
        out.extend_from_slice(&(self.index.len() as u32).to_le_bytes());
        out.extend_from_slice(&(self.unigrams.len() as u32).to_le_bytes());
        out.extend_from_slice(&(self.bigrams.len() as u32).to_le_bytes());
        for (s, cc, lp) in &self.suf {
            let sb = s.as_bytes();
            out.extend_from_slice(&(sb.len() as u32).to_le_bytes());
            out.extend_from_slice(sb);
            out.extend_from_slice(&(*cc as u32).to_le_bytes());
            out.extend_from_slice(&lp.to_le_bytes());
        }
        out.extend_from_slice(words_b);
        for &v in &self.offs {
            out.extend_from_slice(&v.to_le_bytes());
        }
        for &(a, b) in &self.index {
            out.extend_from_slice(&a.to_le_bytes());
            out.extend_from_slice(&b.to_le_bytes());
        }
        for &(a, b, c) in &self.unigrams {
            out.extend_from_slice(&a.to_le_bytes());
            out.extend_from_slice(&b.to_le_bytes());
            out.extend_from_slice(&c.to_le_bytes());
        }
        for &(k, v) in &self.bigrams {
            out.extend_from_slice(&k.to_le_bytes());
            out.extend_from_slice(&v.to_le_bytes());
        }
        out
    }

    /// Load a pre-indexed `CLM1` v1 binary language model without TSV parsing or re-hashing.
    pub fn from_clm1_bytes(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() < 56 || &bytes[0..4] != b"CLM1" {
            return Err("invalid CLM1 magic".into());
        }
        let ru32 = |o: usize| u32::from_le_bytes([bytes[o], bytes[o + 1], bytes[o + 2], bytes[o + 3]]);
        let rf64 = |o: usize| f64::from_le_bytes(bytes[o..o + 8].try_into().unwrap());
        let ver = ru32(4);
        if ver != 1 {
            return Err(format!("unsupported CLM1 version {ver}"));
        }
        let n_total = rf64(8);
        let n_bi = rf64(16);
        let discount = rf64(24);
        let suf_len = ru32(32) as usize;
        let words_len = ru32(36) as usize;
        let offs_len = ru32(40) as usize;
        let index_len = ru32(44) as usize;
        let unigrams_len = ru32(48) as usize;
        let bigrams_len = ru32(52) as usize;
        if index_len == 0 || !index_len.is_power_of_two() || bigrams_len == 0 || !bigrams_len.is_power_of_two() {
            return Err("CLM1 hash table sizes must be powers of two".into());
        }
        let mut pos = 56usize;
        let mut suf = Vec::with_capacity(suf_len);
        for _ in 0..suf_len {
            if pos + 4 > bytes.len() {
                return Err("CLM1 truncated suffix".into());
            }
            let slen = ru32(pos) as usize;
            pos += 4;
            if pos + slen + 12 > bytes.len() {
                return Err("CLM1 truncated suffix payload".into());
            }
            let s = std::str::from_utf8(&bytes[pos..pos + slen])
                .map_err(|e| format!("CLM1 invalid suffix UTF-8: {e}"))?
                .to_string();
            pos += slen;
            let cc = ru32(pos) as usize;
            pos += 4;
            let lp = rf64(pos);
            pos += 8;
            suf.push((s, cc, lp));
        }
        let need = words_len
            .checked_add(offs_len.checked_mul(4).ok_or("CLM1 overflow")?)
            .and_then(|v| v.checked_add(index_len.checked_mul(8)?))
            .and_then(|v| v.checked_add(unigrams_len.checked_mul(24)?))
            .and_then(|v| v.checked_add(bigrams_len.checked_mul(16)?))
            .ok_or("CLM1 overflow")?;
        if pos + need != bytes.len() {
            return Err(format!("CLM1 size mismatch: got {}, expected {}", bytes.len(), pos + need));
        }
        let words = std::str::from_utf8(&bytes[pos..pos + words_len])
            .map_err(|e| format!("CLM1 invalid words UTF-8: {e}"))?
            .to_string();
        pos += words_len;
        let mut offs = Vec::with_capacity(offs_len);
        for c in bytes[pos..pos + offs_len * 4].chunks_exact(4) {
            offs.push(u32::from_le_bytes([c[0], c[1], c[2], c[3]]));
        }
        pos += offs_len * 4;
        let mut index = Vec::with_capacity(index_len);
        for c in bytes[pos..pos + index_len * 8].chunks_exact(8) {
            index.push((
                u32::from_le_bytes([c[0], c[1], c[2], c[3]]),
                u32::from_le_bytes([c[4], c[5], c[6], c[7]]),
            ));
        }
        pos += index_len * 8;
        let mut unigrams = Vec::with_capacity(unigrams_len);
        for c in bytes[pos..pos + unigrams_len * 24].chunks_exact(24) {
            unigrams.push((
                f64::from_le_bytes(c[0..8].try_into().unwrap()),
                f64::from_le_bytes(c[8..16].try_into().unwrap()),
                f64::from_le_bytes(c[16..24].try_into().unwrap()),
            ));
        }
        pos += unigrams_len * 24;
        let mut bigrams = Vec::with_capacity(bigrams_len);
        for c in bytes[pos..pos + bigrams_len * 16].chunks_exact(16) {
            bigrams.push((
                u64::from_le_bytes(c[0..8].try_into().unwrap()),
                f64::from_le_bytes(c[8..16].try_into().unwrap()),
            ));
        }
        Ok(CompactLM {
            n_total,
            n_bi,
            discount,
            suf,
            words,
            offs,
            index,
            unigrams,
            bigrams,
            by_prev: OnceLock::new(),
        })
    }

    pub fn is_empty(&self) -> bool {
        self.unigrams.is_empty()
    }

    #[inline]
    fn str_id(&self, s: &str) -> Option<u32> {
        index_lookup(&self.words, &self.offs, &self.index, s)
    }

    #[inline]
    fn unigram(&self, s: &str) -> Option<&(f64, f64, f64)> {
        let id = self.str_id(s)?;
        self.unigrams.get(id as usize)
    }

    #[inline]
    fn pk_by_id(&self, id: u32) -> f64 {
        match self.unigrams.get(id as usize) {
            Some(&(_, _, cont)) => cont.max(0.5) / self.n_bi.max(1.0),
            None => 1e-7,
        }
    }

    #[inline]
    fn pk(&self, s: &str) -> f64 {
        match self.str_id(s) {
            Some(id) => self.pk_by_id(id),
            None => 1e-7,
        }
    }

    #[inline]
    fn bigram_count(&self, prev_id: u32, curr_id: u32) -> f64 {
        let Some(mask) = self.bigrams.len().checked_sub(1) else {
            return 0.0;
        };
        let key = pack_bigram(prev_id, curr_id);
        let mut slot = hash_u64(key) & mask;
        loop {
            let (k, v) = self.bigrams[slot];
            if k == EMPTY_BIGRAM {
                return 0.0;
            }
            if k == key {
                return v;
            }
            slot = (slot + 1) & mask;
        }
    }

    fn kn(&self, ps: &str, s: &str) -> (f64, f64) {
        let (prev_id, c1, nf) = if ps == "^" {
            (BOS_ID, self.n_total / 12.0, self.n_bi / 40.0)
        } else {
            match self.str_id(ps).and_then(|id| self.unigrams.get(id as usize).map(|&u| (id, u))) {
                Some((id, (c1, nf, _))) => (id, c1, nf),
                None => return (self.pk(s).max(1e-8).ln(), 0.0),
            }
        };
        let (c, pk_s) = match self.str_id(s) {
            Some(curr_id) => (self.bigram_count(prev_id, curr_id), self.pk_by_id(curr_id)),
            None => (0.0, 1e-7),
        };
        let prob = ((c - self.discount).max(0.0) + self.discount * nf * pk_s) / c1.max(1.0);
        (prob.max(1e-8).ln(), c)
    }

    /// Log-probability of `cand` given optional previous Devanagari word `prev`.
    pub fn lp(&self, prev: Option<&str>, cand: &str, lam: f64) -> f64 {
        if self.is_empty() {
            return 0.0;
        }
        let ps_owned: String;
        let ps: &str = match prev {
            Some(p) if !p.is_empty() => {
                ps_owned = lm_skel(p);
                &ps_owned
            }
            _ => "^",
        };
        let s = lm_skel(cand);
        let (mut l, c) = self.kn(ps, &s);
        if c <= 0.0 {
            let cand_chars = cand.chars().count();
            for (w, w_chars, slp) in &self.suf {
                if cand_chars >= *w_chars + 2 && cand.ends_with(w.as_str()) {
                    let stem = &cand[..cand.len() - w.len()];
                    let st = lm_skel(stem);
                    if let Some(&(su_c, _, _)) = self.unigram(&st) {
                        if su_c > 20.0 {
                            let wc = self.unigram(&s).map(|x| x.0).unwrap_or(0.0);
                            let (l2, c2) = self.kn(ps, &st);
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

    /// Returns `(next_skel, count)` pairs following `prev_sk`, sorted by descending count then key.
    pub fn bigrams_for(&self, prev_sk: &str) -> Vec<(&str, f64)> {
        if self.is_empty() || prev_sk.is_empty() {
            return Vec::new();
        }
        let Some(prev_id) = self.str_id(prev_sk) else {
            return Vec::new();
        };
        let map = self.by_prev.get_or_init(|| {
            let mut m: HashMap<u32, Vec<(u32, f64)>> = HashMap::new();
            for &(k, v) in &self.bigrams {
                if k == EMPTY_BIGRAM {
                    continue;
                }
                let pid = (k >> 32) as u32;
                let cid = ((k & 0xFFFF_FFFF) - 1) as u32;
                m.entry(pid).or_default().push((cid, v));
            }
            m
        });
        let Some(entries) = map.get(&prev_id) else {
            return Vec::new();
        };
        let mut items: Vec<(&str, f64)> = entries
            .iter()
            .map(|&(cid, v)| (arena_word(&self.words, &self.offs, cid), v))
            .collect();
        items.sort_by(|a, b| {
            b.1.partial_cmp(&a.1)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.0.cmp(b.0))
        });
        items
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::alloc::{GlobalAlloc, Layout, System};
    use std::cell::Cell;
    use std::collections::HashMap;

    thread_local! {
        static COUNTING: Cell<bool> = const { Cell::new(false) };
        static ALLOCS: Cell<usize> = const { Cell::new(0) };
    }

    struct CountingAlloc;

    unsafe impl GlobalAlloc for CountingAlloc {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            COUNTING.with(|active| {
                if active.get() {
                    ALLOCS.with(|n| n.set(n.get() + 1));
                }
            });
            System.alloc(layout)
        }

        unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
            System.dealloc(ptr, layout)
        }

        unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
            COUNTING.with(|active| {
                if active.get() {
                    ALLOCS.with(|n| n.set(n.get() + 1));
                }
            });
            System.realloc(ptr, layout, new_size)
        }
    }

    #[global_allocator]
    static GLOBAL_ALLOC: CountingAlloc = CountingAlloc;

    fn count_allocs<T>(f: impl FnOnce() -> T) -> (T, usize) {
        ALLOCS.with(|n| n.set(0));
        COUNTING.with(|active| active.set(true));
        let out = f();
        COUNTING.with(|active| active.set(false));
        let count = ALLOCS.with(|n| n.get());
        (out, count)
    }

    /// Reference legacy implementation mirroring the original `HashMap<Box<str>>` formula.
    struct LegacyCompactLM {
        n_total: f64,
        n_bi: f64,
        discount: f64,
        suf: Vec<(String, f64)>,
        u: HashMap<Box<str>, (f64, f64, f64)>,
        b: HashMap<Box<str>, f64>,
    }

    impl LegacyCompactLM {
        fn parse(text: &str) -> Self {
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
            suf.sort_by_key(|a| std::cmp::Reverse(a.0.chars().count()));
            Self { n_total, n_bi, discount, suf, u, b }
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

        fn lp(&self, prev: Option<&str>, cand: &str, lam: f64) -> f64 {
            if self.u.is_empty() {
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

    #[test]
    fn parity_with_legacy_formula_across_all_paths() {
        let fixture = "\
#H\t12000\t4000\t0.75
#S\tको\t-243
#S\tहरूबाट\t-974
#S\tमा\t-180
#U
तातो\t200\t50\t40
पानि\t300\t60\t50
पनि\t500\t80\t70
नेपाल\t900\t120\t110
घर\t15\t10\t8
नेपालको\t3\t2\t1
नेपालमा\t50\t15\t10
तातो\t250\t55\t45
#B
तातो\tपानि\t100
तातो\tपानि\t120
^\tनेपाल\t85
^\tअज्ञातबिग्राम\t14
तातो\tअज्ञातबिग्राम\t9
तातो\tनेपाल\t30
अज्ञातप्रिभ\tपानि\t40
";
        let lm = CompactLM::parse(fixture);
        let legacy = LegacyCompactLM::parse(fixture);

        assert!(!lm.is_empty());

        let cases: &[(Option<&str>, &str, f64)] = &[
            // Seen bigram (with duplicate override in #U and #B)
            (Some("तातो"), "पानी", 0.85),
            // Unseen bigram, both tokens in #U
            (Some("तातो"), "पनि", 0.85),
            // Sentence-start `^` seen bigram via None and empty string
            (None, "नेपाल", 0.85),
            (Some(""), "नेपाल", 0.85),
            // Sentence-start `^` unseen bigram
            (None, "पनि", 0.85),
            // Bigram whose second token is absent from #U (both normal prev and BOS `^`)
            (Some("तातो"), "अज्ञातबिग्राम", 0.85),
            (None, "अज्ञातबिग्राम", 0.85),
            // Unseen prev (even if listed in #B) with seen and unseen candidate
            (Some("अज्ञातप्रिभ"), "पानी", 0.85),
            (Some("अज्ञातप्रिभ"), "छैन", 0.85),
            // Suffix backoff: stem "नेपाल" has su_c > 20, c2 > 0 for (तातो, नेपाल), wc < 5 for नेपालको
            (Some("तातो"), "नेपालको", 0.85),
            // Suffix backoff: नेपालहरूबाट (longer suffix matched first), wc == 0 < 5
            (Some("तातो"), "नेपालहरूबाट", 0.85),
            (None, "नेपालहरूबाट", 0.85),
            // Suffix backoff blocked when wc >= 5 and c2 == 0
            (Some("पनि"), "नेपालमा", 0.85),
            // Suffix backoff allowed when c2 > 0 even if wc >= 5
            (Some("तातो"), "नेपालमा", 0.85),
            // Suffix backoff skipped when stem su_c <= 20
            (Some("तातो"), "घरको", 0.85),
            // Suffix backoff skipped when cand_chars < w_chars + 2
            (Some("तातो"), "अको", 0.85),
        ];

        for &(prev, cand, lam) in cases {
            let got = lm.lp(prev, cand, lam);
            let want = legacy.lp(prev, cand, lam);
            assert!(
                (got - want).abs() <= 1e-12,
                "parity mismatch for prev={prev:?} cand={cand:?}: got={got:.15} want={want:.15}"
            );
        }

        // Empty LM parity
        let empty_lm = CompactLM::parse("");
        let empty_legacy = LegacyCompactLM::parse("");
        assert!(empty_lm.is_empty());
        assert_eq!(empty_lm.lp(Some("तातो"), "पानी", 0.85), empty_legacy.lp(Some("तातो"), "पानी", 0.85));
    }

    #[cfg(feature = "bundled")]
    #[test]
    fn parity_with_legacy_on_bundled_lm() {
        let raw = include_str!("../../../data/subword_lm.tsv");
        let lm = CompactLM::parse(raw);
        let legacy = LegacyCompactLM::parse(raw);

        let pairs: &[(Option<&str>, &str)] = &[
            (Some("भएको"), "छ"),
            (Some("गरेको"), "छ"),
            (Some("तातो"), "पानी"),
            (Some("तातो"), "पनि"),
            (Some("नेपाल"), "सरकारको"),
            (Some("मेरो"), "घरमा"),
            (None, "नेपाल"),
            (None, "काठमाडौँमा"),
            (Some("अज्ञातशब्द"), "पानी"),
            (Some("भएको"), "अज्ञातशब्दहरूबाट"),
        ];
        for &(prev, cand) in pairs {
            let got = lm.lp(prev, cand, 0.85);
            let want = legacy.lp(prev, cand, 0.85);
            assert!(
                (got - want).abs() <= 1e-12,
                "bundled parity mismatch for prev={prev:?} cand={cand:?}: got={got:.15} want={want:.15}"
            );
        }
    }

    #[test]
    fn kn_performs_zero_heap_allocations() {
        let fixture = "\
#H\t12000\t4000\t0.75
#S\tको\t-243
#U
तातो\t200\t50\t40
पानि\t300\t60\t50
पनि\t500\t80\t70
नेपाल\t900\t120\t110
#B
तातो\tपानि\t120
^\tनेपाल\t85
तातो\tअज्ञातबिग्राम\t9
";
        let lm = CompactLM::parse(fixture);

        let queries = [
            ("तातो", "पानि"),
            ("तातो", "पनि"),
            ("^", "नेपाल"),
            ("^", "पनि"),
            ("तातो", "अज्ञातबिग्राम"),
            ("अज्ञातप्रिभ", "पानि"),
            ("तातो", "छैन"),
        ];

        for &(ps, s) in &queries {
            let ((lp, c), allocs) = count_allocs(|| lm.kn(ps, s));
            assert!(lp.is_finite());
            assert!(c >= 0.0);
            assert_eq!(
                allocs, 0,
                "expected zero heap allocations in CompactLM::kn({ps:?}, {s:?}), got {allocs}"
            );
        }
    }

    #[test]
    fn clm1_binary_roundtrip_matches_parse() {
        let raw = "#H	1000	200	0.75
#S	को	-1.2
#U	घर	50	3	2
#U	जान	80	2	4
#B	घर	जान	25
";
        let orig = CompactLM::parse(raw);
        let bytes = orig.to_clm1_bytes();
        let loaded = CompactLM::from_clm1_bytes(&bytes).expect("valid CLM1");
        let a = orig.lp(Some("घर"), "जान", 0.85);
        let b = loaded.lp(Some("घर"), "जान", 0.85);
        assert!((a - b).abs() < 1e-12, "lp mismatch: {a} vs {b}");
        assert!(CompactLM::from_clm1_bytes(b"NOPE").is_err());
    }
}
