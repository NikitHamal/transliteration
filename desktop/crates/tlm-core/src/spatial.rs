//! Zero-dependency 2D QWERTY spatial touch correction and glide typing (swipe-to-type).
//!
//! Mirrored 1:1 with `docs/tlm.js`.

use crate::lex::Lex;
use std::collections::{HashMap, HashSet};

pub const GRID_WIDTH: f64 = 10.0;
pub const GRID_HEIGHT: f64 = 3.0;
pub const GLIDE_RESAMPLE_N: usize = 24;
pub const GLIDE_MAX_LEX_WORDS: usize = 12_000;

/// Standard staggered 3-row QWERTY key centers on `[0..10] x [0..3]`, indexed by `b'a'..=b'z'`.
pub const DEFAULT_QWERTY_COORDS: [(f64, f64); 26] = [
    (0.75, 1.5), // a
    (5.25, 2.5), // b
    (3.25, 2.5), // c
    (2.75, 1.5), // d
    (2.5, 0.5),  // e
    (3.75, 1.5), // f
    (4.75, 1.5), // g
    (5.75, 1.5), // h
    (7.5, 0.5),  // i
    (6.75, 1.5), // j
    (7.75, 1.5), // k
    (8.75, 1.5), // l
    (7.25, 2.5), // m
    (6.25, 2.5), // n
    (8.5, 0.5),  // o
    (9.5, 0.5),  // p
    (0.5, 0.5),  // q
    (3.5, 0.5),  // r
    (1.75, 1.5), // s
    (4.5, 0.5),  // t
    (6.5, 0.5),  // u
    (4.25, 2.5), // v
    (1.5, 0.5),  // w
    (2.25, 2.5), // x
    (5.5, 0.5),  // y
    (1.25, 2.5), // z
];

#[derive(Clone, Debug)]
pub struct QwertyLayout {
    pub width: f64,
    pub height: f64,
    /// Key centers normalized to `[0..10] x [0..3]` canonical key-width units.
    keys: [Option<(f64, f64)>; 26],
}

impl Default for QwertyLayout {
    fn default() -> Self {
        Self::standard()
    }
}

impl QwertyLayout {
    pub fn standard() -> Self {
        let mut keys = [None; 26];
        for (i, &pt) in DEFAULT_QWERTY_COORDS.iter().enumerate() {
            keys[i] = Some(pt);
        }
        Self {
            width: GRID_WIDTH,
            height: GRID_HEIGHT,
            keys,
        }
    }

    pub fn with_dimensions(width: f64, height: f64) -> Self {
        let w = if width > 0.0 { width } else { GRID_WIDTH };
        let h = if height > 0.0 { height } else { GRID_HEIGHT };
        let mut lay = Self::standard();
        lay.width = w;
        lay.height = h;
        lay
    }

    pub fn from_custom(keys_map: &HashMap<char, (f64, f64)>, width: f64, height: f64) -> Self {
        let w = if width > 0.0 { width } else { GRID_WIDTH };
        let h = if height > 0.0 { height } else { GRID_HEIGHT };
        let sx = GRID_WIDTH / w;
        let sy = GRID_HEIGHT / h;
        let mut keys = [None; 26];
        for (&ch, &(x, y)) in keys_map {
            let lc = ch.to_ascii_lowercase();
            if lc.is_ascii_lowercase() {
                keys[(lc as u8 - b'a') as usize] = Some((x * sx, y * sy));
            }
        }
        Self {
            width: w,
            height: h,
            keys,
        }
    }

    #[inline]
    pub fn to_grid(&self, x: f64, y: f64, normalized: bool) -> (f64, f64) {
        if normalized {
            (x * GRID_WIDTH, y * GRID_HEIGHT)
        } else {
            (x * (GRID_WIDTH / self.width), y * (GRID_HEIGHT / self.height))
        }
    }

    #[inline]
    pub fn key_center_grid(&self, ch: char) -> Option<(f64, f64)> {
        let lc = ch.to_ascii_lowercase();
        if !lc.is_ascii_lowercase() {
            return None;
        }
        self.keys[(lc as u8 - b'a') as usize]
    }

    pub fn key_center(&self, ch: char, normalized: bool) -> Option<(f64, f64)> {
        let (gx, gy) = self.key_center_grid(ch)?;
        if normalized {
            Some((gx / GRID_WIDTH, gy / GRID_HEIGHT))
        } else {
            Some((gx * (self.width / GRID_WIDTH), gy * (self.height / GRID_HEIGHT)))
        }
    }

    /// Return up to `max_keys` nearest keys as `(char, rel_log_prob, euclid_dist)`.
    /// Rank-0 always has `rel_log_prob == 0.0`.
    #[allow(clippy::too_many_arguments)]
    pub fn nearest_keys(
        &self,
        x: f64,
        y: f64,
        normalized: bool,
        sigma_x: f64,
        sigma_y: f64,
        max_keys: usize,
        max_dist: f64,
    ) -> Vec<(char, f64, f64)> {
        let (gx, gy) = self.to_grid(x, y, normalized);
        let sx = if sigma_x > 1e-6 { sigma_x } else { 0.55 };
        let sy = if sigma_y > 1e-6 { sigma_y } else { 0.65 };
        let inv_sx2 = 1.0 / (sx * sx);
        let inv_sy2 = 1.0 / (sy * sy);

        let mut scored: Vec<(f64, f64, char)> = Vec::with_capacity(26);
        for (i, pt) in self.keys.iter().enumerate() {
            let Some((kx, ky)) = *pt else { continue };
            let dx = gx - kx;
            let dy = gy - ky;
            let dist = dx.hypot(dy);
            let d2 = dx * dx * inv_sx2 + dy * dy * inv_sy2;
            scored.push((d2, dist, (b'a' + i as u8) as char));
        }
        if scored.is_empty() {
            return Vec::new();
        }
        scored.sort_by(|a, b| {
            a.0.partial_cmp(&b.0)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))
                .then_with(|| a.2.cmp(&b.2))
        });
        let best_d2 = scored[0].0;
        let limit = max_keys.max(1);
        let mut out = Vec::with_capacity(limit);
        for (idx, (d2, dist, ch)) in scored.into_iter().enumerate() {
            if idx > 0 && dist > max_dist {
                continue;
            }
            let rel_lp = -0.5 * (d2 - best_d2);
            out.push((ch, rel_lp, dist));
            if out.len() >= limit {
                break;
            }
        }
        out
    }

    pub fn nearest_string(
        &self,
        taps: &[(f64, f64)],
        normalized: bool,
        sigma_x: f64,
        sigma_y: f64,
    ) -> (String, f64) {
        let mut s = String::with_capacity(taps.len());
        let mut max_d = 0.0f64;
        for &(x, y) in taps {
            let nk = self.nearest_keys(x, y, normalized, sigma_x, sigma_y, 1, 1.65);
            if let Some(&(ch, _, d)) = nk.first() {
                s.push(ch);
                if d > max_d {
                    max_d = d;
                }
            }
        }
        (s, max_d)
    }

    pub fn is_clean_tap_sequence(
        &self,
        taps: &[(f64, f64)],
        normalized: bool,
        eps: f64,
    ) -> (bool, String) {
        let (s, max_d) = self.nearest_string(taps, normalized, 0.55, 0.65);
        (max_d <= eps, s)
    }
}

/// Bounded beam search over per-tap Gaussian key probabilities.
/// Always preserves the exact nearest-key string at rank-0 with `0.0` spatial penalty.
#[allow(clippy::too_many_arguments)]
pub fn spatial_key_hypotheses(
    taps: &[(f64, f64)],
    layout: &QwertyLayout,
    normalized: bool,
    sigma_x: f64,
    sigma_y: f64,
    max_keys_per_tap: usize,
    max_dist: f64,
    beam_width: usize,
    max_hypotheses: usize,
    min_rel_lp: f64,
) -> Vec<(String, f64)> {
    if taps.is_empty() {
        return Vec::new();
    }
    let mut per_tap: Vec<Vec<(char, f64)>> = Vec::with_capacity(taps.len());
    let mut s0 = String::with_capacity(taps.len());
    for &(x, y) in taps {
        let nk = layout.nearest_keys(x, y, normalized, sigma_x, sigma_y, max_keys_per_tap, max_dist);
        if nk.is_empty() {
            continue;
        }
        s0.push(nk[0].0);
        let choices: Vec<(char, f64)> = nk
            .into_iter()
            .filter(|&(_, lp, _)| lp >= min_rel_lp)
            .map(|(ch, lp, _)| (ch, lp))
            .collect();
        per_tap.push(choices);
    }
    if per_tap.is_empty() {
        return Vec::new();
    }

    let bw = beam_width.max(1);
    let mut beam: Vec<(f64, String)> = vec![(0.0, String::new())];
    for choices in &per_tap {
        let mut nxt: HashMap<String, f64> = HashMap::with_capacity(beam.len() * choices.len());
        for (prev_lp, prev_s) in &beam {
            let next_len = prev_s.len() + 1;
            for &(ch, rel_lp) in choices {
                let new_lp = prev_lp + rel_lp;
                let mut cand = String::with_capacity(next_len);
                cand.push_str(prev_s);
                cand.push(ch);
                if new_lp < min_rel_lp && cand != s0[..next_len] {
                    continue;
                }
                match nxt.get_mut(&cand) {
                    Some(old) => {
                        if new_lp > *old {
                            *old = new_lp;
                        }
                    }
                    None => {
                        nxt.insert(cand, new_lp);
                    }
                }
            }
        }
        let mut items: Vec<(f64, String)> = nxt.into_iter().map(|(s, lp)| (lp, s)).collect();
        items.sort_by(|a, b| {
            b.0.partial_cmp(&a.0)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.1.cmp(&b.1))
        });
        items.truncate(bw);
        beam = items;
    }

    let mut by_str: HashMap<String, f64> = beam.into_iter().map(|(lp, s)| (s, lp)).collect();
    by_str.insert(s0.clone(), 0.0);
    let mut ordered: Vec<(String, f64)> = by_str.into_iter().collect();
    ordered.sort_by(|a, b| {
        b.1.partial_cmp(&a.1)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| (a.0 != s0).cmp(&(b.0 != s0)))
            .then_with(|| a.0.cmp(&b.0))
    });
    ordered.truncate(max_hypotheses.max(1));
    ordered
}

// ----------------------------------------------------------------------------- Glide Typing

fn deva_cons(c: char) -> Option<&'static str> {
    Some(match c {
        'क' => "k",
        'ख' => "kh",
        'ग' => "g",
        'घ' => "gh",
        'ङ' => "ng",
        'च' => "ch",
        'छ' => "chh",
        'ज' => "j",
        'झ' => "jh",
        'ञ' => "n",
        'ट' => "t",
        'ठ' => "th",
        'ड' => "d",
        'ढ' => "dh",
        'ण' => "n",
        'त' => "t",
        'थ' => "th",
        'द' => "d",
        'ध' => "dh",
        'न' => "n",
        'प' => "p",
        'फ' => "ph",
        'ब' => "b",
        'भ' => "bh",
        'म' => "m",
        'य' => "y",
        'र' => "r",
        'ल' => "l",
        'व' => "b",
        'श' => "sh",
        'ष' => "sh",
        'स' => "s",
        'ह' => "h",
        'ळ' => "l",
        _ => return None,
    })
}

fn deva_indep_vowel(c: char) -> Option<&'static str> {
    Some(match c {
        'अ' | 'आ' => "a",
        'इ' | 'ई' => "i",
        'उ' | 'ऊ' => "u",
        'ऋ' => "ri",
        'ए' => "e",
        'ऐ' => "ai",
        'ओ' => "o",
        'औ' => "au",
        _ => return None,
    })
}

fn deva_matra(c: char) -> Option<&'static str> {
    Some(match c {
        'ा' => "a",
        'ि' | 'ी' => "i",
        'ु' | 'ू' => "u",
        'ृ' => "ri",
        'े' => "e",
        'ै' => "ai",
        'ो' | 'ॉ' => "o",
        'ौ' => "au",
        _ => return None,
    })
}

fn is_labial(c: char) -> bool {
    matches!(c, 'प' | 'फ' | 'ब' | 'भ' | 'म')
}

/// Deterministic Devanagari -> canonical Romanized Nepali spelling (1:1 parity with Python & JS).
pub fn deva_to_roman(word: &str) -> String {
    // Strip nukta (U+093C) and fold precomposed nukta consonants.
    let mut chars: Vec<char> = Vec::with_capacity(word.chars().count());
    for c in word.chars() {
        let mapped = match c {
            '\u{093C}' => continue,
            '\u{0958}' => 'क',
            '\u{0959}' => 'ख',
            '\u{095A}' => 'ग',
            '\u{095B}' => 'ज',
            '\u{095C}' => 'ड',
            '\u{095D}' => 'ढ',
            '\u{095E}' => 'फ',
            _ => c,
        };
        chars.push(mapped);
    }

    let n = chars.len();
    let mut out = String::with_capacity(n * 2);
    let mut i = 0usize;
    while i < n {
        let ch = chars[i];
        if i + 2 < n && ch == 'क' && chars[i + 1] == '्' && chars[i + 2] == 'ष' {
            out.push_str("ksh");
            i += 3;
            if i < n {
                if let Some(m) = deva_matra(chars[i]) {
                    out.push_str(m);
                    i += 1;
                } else if chars[i] == '्' {
                    i += 1;
                } else {
                    out.push('a');
                }
            }
            continue;
        }
        if i + 2 < n && ch == 'ज' && chars[i + 1] == '्' && chars[i + 2] == 'ञ' {
            out.push_str("gy");
            i += 3;
            if i < n {
                if let Some(m) = deva_matra(chars[i]) {
                    out.push_str(m);
                    i += 1;
                } else if chars[i] == '्' {
                    i += 1;
                } else {
                    out.push('a');
                }
            }
            continue;
        }
        if let Some(cs) = deva_cons(ch) {
            out.push_str(cs);
            let nxt = chars.get(i + 1).copied();
            if nxt == Some('्') {
                i += 2;
            } else if let Some(m) = nxt.and_then(deva_matra) {
                out.push_str(m);
                i += 2;
            } else {
                let is_last = (i + 1 == n)
                    || (i + 2 == n && matches!(chars[i + 1], 'ं' | 'ँ' | 'ः'));
                let prev_was_halant = i >= 1 && chars[i - 1] == '्';
                if !is_last || prev_was_halant || ch == 'य' {
                    out.push('a');
                }
                i += 1;
            }
        } else if let Some(v) = deva_indep_vowel(ch) {
            out.push_str(v);
            i += 1;
        } else if ch == 'ं' || ch == 'ँ' {
            let nxt = chars.get(i + 1).copied();
            if ch == 'ं' {
                out.push(if nxt.is_some_and(is_labial) { 'm' } else { 'n' });
            } else if nxt.is_some_and(is_labial) {
                out.push('m');
            } else if i + 1 < n {
                out.push('n');
            }
            i += 1;
        } else if ch == 'ः' {
            out.push('h');
            i += 1;
        } else {
            i += 1;
        }
    }
    out.retain(|c| c.is_ascii_lowercase());
    out
}

fn dedup_consecutive(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut prev: Option<char> = None;
    for ch in s.chars() {
        if prev != Some(ch) {
            out.push(ch);
            prev = Some(ch);
        }
    }
    out
}

pub fn resample_polyline(points: &[(f64, f64)]) -> ([(f64, f64); GLIDE_RESAMPLE_N], f64) {
    let mut out = [(0.0, 0.0); GLIDE_RESAMPLE_N];
    if points.is_empty() {
        return (out, 0.0);
    }
    let mut clean: Vec<(f64, f64)> = Vec::with_capacity(points.len());
    clean.push(points[0]);
    for &(x, y) in &points[1..] {
        let last = *clean.last().unwrap();
        if (x - last.0).hypot(y - last.1) > 1e-6 {
            clean.push((x, y));
        }
    }
    if clean.len() == 1 {
        for slot in &mut out {
            *slot = clean[0];
        }
        return (out, 0.0);
    }

    let mut cum: Vec<f64> = Vec::with_capacity(clean.len());
    cum.push(0.0);
    for i in 1..clean.len() {
        let seg = (clean[i].0 - clean[i - 1].0).hypot(clean[i].1 - clean[i - 1].1);
        cum.push(cum[i - 1] + seg);
    }
    let total = *cum.last().unwrap();
    if total <= 1e-6 {
        for slot in &mut out {
            *slot = clean[0];
        }
        return (out, 0.0);
    }

    let step = total / (GLIDE_RESAMPLE_N - 1) as f64;
    let mut seg_idx = 0usize;
    for (k, slot) in out.iter_mut().enumerate() {
        let target = (k as f64 * step).min(total);
        while seg_idx + 1 < cum.len() - 1 && cum[seg_idx + 1] < target {
            seg_idx += 1;
        }
        let d0 = cum[seg_idx];
        let d1 = cum[seg_idx + 1];
        let denom = d1 - d0;
        let t = if denom > 1e-9 { (target - d0) / denom } else { 0.0 };
        let (x0, y0) = clean[seg_idx];
        let (x1, y1) = clean[seg_idx + 1];
        *slot = (x0 + t * (x1 - x0), y0 + t * (y1 - y0));
    }
    (out, total)
}

pub fn normalize_shape(points: &[(f64, f64); GLIDE_RESAMPLE_N]) -> [(f64, f64); GLIDE_RESAMPLE_N] {
    let mut cx = 0.0;
    let mut cy = 0.0;
    let mut min_x = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for &(x, y) in points {
        cx += x;
        cy += y;
        if x < min_x { min_x = x; }
        if x > max_x { max_x = x; }
        if y < min_y { min_y = y; }
        if y > max_y { max_y = y; }
    }
    let inv_n = 1.0 / GLIDE_RESAMPLE_N as f64;
    cx *= inv_n;
    cy *= inv_n;
    let scale = (max_x - min_x).max(max_y - min_y).max(1.0);
    let inv_s = 1.0 / scale;
    let mut out = [(0.0, 0.0); GLIDE_RESAMPLE_N];
    for i in 0..GLIDE_RESAMPLE_N {
        out[i] = ((points[i].0 - cx) * inv_s, (points[i].1 - cy) * inv_s);
    }
    out
}

pub fn detect_corners(resampled: &[(f64, f64); GLIDE_RESAMPLE_N], cos_thresh: f64) -> Vec<(f64, f64)> {
    let mut corners = Vec::with_capacity(12);
    corners.push(resampled[0]);
    for i in 2..(GLIDE_RESAMPLE_N - 2) {
        let vx1 = resampled[i].0 - resampled[i - 2].0;
        let vy1 = resampled[i].1 - resampled[i - 2].1;
        let vx2 = resampled[i + 2].0 - resampled[i].0;
        let vy2 = resampled[i + 2].1 - resampled[i].1;
        let l1 = vx1.hypot(vy1);
        let l2 = vx2.hypot(vy2);
        if l1 > 1e-4 && l2 > 1e-4 {
            let cos_a = (vx1 * vx2 + vy1 * vy2) / (l1 * l2);
            if cos_a < cos_thresh {
                let last = *corners.last().unwrap();
                if (resampled[i].0 - last.0).hypot(resampled[i].1 - last.1) >= 0.45 {
                    corners.push(resampled[i]);
                }
            }
        }
    }
    let end = resampled[GLIDE_RESAMPLE_N - 1];
    let last = *corners.last().unwrap();
    if (end.0 - last.0).hypot(end.1 - last.1) > 1e-4 {
        corners.push(end);
    }
    corners
}

pub fn elastic_key_align(key_pts: &[(f64, f64)], path_pts: &[(f64, f64); GLIDE_RESAMPLE_N]) -> f64 {
    let k_len = key_pts.len();
    if k_len == 0 {
        return 10.0;
    }
    if k_len == 1 {
        let (kx, ky) = key_pts[0];
        return path_pts
            .iter()
            .map(|&(px, py)| (kx - px).hypot(ky - py))
            .fold(f64::INFINITY, f64::min);
    }
    let mut prev = [0.0f64; GLIDE_RESAMPLE_N];
    let (kx0, ky0) = key_pts[0];
    for j in 0..GLIDE_RESAMPLE_N {
        prev[j] = (kx0 - path_pts[j].0).hypot(ky0 - path_pts[j].1) + 0.35 * (j as f64);
    }
    let mut cur = [0.0f64; GLIDE_RESAMPLE_N];
    for &(kx, ky) in &key_pts[1..] {
        let mut running_min = prev[0];
        for j in 0..GLIDE_RESAMPLE_N {
            if prev[j] < running_min {
                running_min = prev[j];
            }
            cur[j] = running_min + (kx - path_pts[j].0).hypot(ky - path_pts[j].1);
        }
        prev = cur;
    }
    let best = prev[GLIDE_RESAMPLE_N - 1].min(prev[GLIDE_RESAMPLE_N - 2] + 0.35);
    best / (k_len as f64)
}

#[derive(Clone)]
pub struct GlideTemplate {
    pub roman: String,
    pub word: String,
    pub freq: u32,
    pub is_direct: bool,
    pub start_key: u8,
    pub end_key: u8,
    pub key_pts: Vec<(f64, f64)>,
    pub pts: [(f64, f64); GLIDE_RESAMPLE_N],
    pub norm_pts: [(f64, f64); GLIDE_RESAMPLE_N],
    pub path_len: f64,
}

pub struct GlideIndex {
    layout: QwertyLayout,
    buckets: Vec<Vec<GlideTemplate>>,
    single_key: Vec<GlideTemplate>,
}

impl GlideIndex {
    pub fn build(
        lex: &Lex,
        direct: &HashMap<String, Vec<String>>,
        layout: QwertyLayout,
        max_lex_words: usize,
    ) -> Self {
        let mut buckets: Vec<Vec<GlideTemplate>> = (0..(26 * 26)).map(|_| Vec::new()).collect();
        let mut single_key: Vec<GlideTemplate> = Vec::new();
        let mut seen: HashSet<(String, String)> = HashSet::with_capacity(max_lex_words);

        let mut add = |roman: &str, word: &str, freq: u32, is_direct: bool| {
            let rl: String = roman
                .chars()
                .map(|c| c.to_ascii_lowercase())
                .filter(|c| c.is_ascii_lowercase())
                .collect();
            if rl.is_empty() {
                return;
            }
            let geom = dedup_consecutive(&rl);
            if geom.is_empty() {
                return;
            }
            let mut key_pts = Vec::with_capacity(geom.len());
            for ch in geom.chars() {
                let Some(pt) = layout.key_center_grid(ch) else {
                    return;
                };
                key_pts.push(pt);
            }
            if !seen.insert((geom.clone(), word.to_string())) {
                return;
            }
            let bytes = geom.as_bytes();
            let start_key = bytes[0] - b'a';
            let end_key = bytes[bytes.len() - 1] - b'a';
            let (pts, path_len) = resample_polyline(&key_pts);
            let norm_pts = normalize_shape(&pts);
            let tpl = GlideTemplate {
                roman: rl,
                word: word.to_string(),
                freq,
                is_direct,
                start_key,
                end_key,
                key_pts,
                pts,
                norm_pts,
                path_len,
            };
            if bytes.len() == 1 {
                single_key.push(tpl);
            } else {
                buckets[start_key as usize * 26 + end_key as usize].push(tpl);
            }
        };

        // 1. Direct dictionary entries (deterministic sorted key order).
        let mut direct_keys: Vec<&String> = direct.keys().collect();
        direct_keys.sort_unstable();
        for rom in direct_keys {
            if !rom.bytes().all(|b| b.is_ascii_alphabetic()) {
                continue;
            }
            let Some(targets) = direct.get(rom) else { continue };
            let Some(w0) = targets.first() else { continue };
            if w0.contains(' ') {
                continue;
            }
            let f0 = lex.freq(w0).unwrap_or(500).max(500);
            add(rom, w0, f0, true);
        }

        // 2. Top-N lexicon words converted via deterministic deva_to_roman.
        for (w, f) in lex.iter_words().take(max_lex_words) {
            if w.chars().count() < 2 {
                continue;
            }
            let rom = deva_to_roman(w);
            if rom.len() >= 2 {
                add(&rom, w, f, false);
                if w.contains('व') && rom.contains('b') {
                    add(&rom.replace('b', "w"), w, f, false);
                }
                if w.contains('फ') && rom.contains("ph") {
                    add(&rom.replace("ph", "f"), w, f, false);
                }
            }
        }

        Self {
            layout,
            buckets,
            single_key,
        }
    }

    pub fn decode_path(
        &self,
        path: &[(f64, f64)],
        normalized: bool,
        limit: usize,
    ) -> Vec<(String, f64, String)> {
        if path.is_empty() {
            return Vec::new();
        }
        let grid_pts: Vec<(f64, f64)> = path
            .iter()
            .map(|&(x, y)| self.layout.to_grid(x, y, normalized))
            .collect();
        let (resampled, total_len) = resample_polyline(&grid_pts);
        let start_pt = resampled[0];
        let end_pt = resampled[GLIDE_RESAMPLE_N - 1];

        let start_keys = self.layout.nearest_keys(start_pt.0, start_pt.1, false, 0.55, 0.65, 4, 1.85);
        let end_keys = self.layout.nearest_keys(end_pt.0, end_pt.1, false, 0.55, 0.65, 4, 1.85);
        if start_keys.is_empty() || end_keys.is_empty() {
            return Vec::new();
        }

        let mut cands: Vec<&GlideTemplate> = Vec::with_capacity(256);
        if total_len < 0.75 {
            for tpl in &self.single_key {
                if start_keys.iter().take(2).any(|&(ch, _, _)| (ch as u8 - b'a') == tpl.start_key) {
                    cands.push(tpl);
                }
            }
        }
        for &(sk_ch, _, _) in &start_keys {
            let si = (sk_ch as u8 - b'a') as usize * 26;
            for &(ek_ch, _, _) in &end_keys {
                let ei = (ek_ch as u8 - b'a') as usize;
                for tpl in &self.buckets[si + ei] {
                    cands.push(tpl);
                }
            }
        }
        if cands.is_empty() {
            return Vec::new();
        }

        // Stage 1: Fast location + endpoint + length-ratio pruning to top 36 templates.
        let inv_n = 1.0 / GLIDE_RESAMPLE_N as f64;
        let (sx0, sy0) = start_pt;
        let (ex0, ey0) = end_pt;
        let mut stage1: Vec<(f64, &GlideTemplate, f64, f64, f64)> = Vec::with_capacity(cands.len());
        for tpl in cands {
            let (t0x, t0y) = tpl.key_pts[0];
            let (t1x, t1y) = tpl.key_pts[tpl.key_pts.len() - 1];
            let d_anchor2 = (sx0 - t0x).powi(2)
                + (sy0 - t0y).powi(2)
                + (ex0 - t1x).powi(2)
                + (ey0 - t1y).powi(2);
            let mut loc_sum = 0.0;
            for i in 0..GLIDE_RESAMPLE_N {
                loc_sum += (resampled[i].0 - tpl.pts[i].0).hypot(resampled[i].1 - tpl.pts[i].1);
            }
            let loc_dist = loc_sum * inv_n;
            let denom = total_len.max(tpl.path_len).max(1.0);
            let len_ratio = (total_len - tpl.path_len).abs() / denom;
            let s1 = -1.6 * d_anchor2
                - 2.2 * loc_dist
                - 3.5 * len_ratio
                + 0.22 * (tpl.freq as f64).ln_1p()
                + if tpl.is_direct { 0.6 } else { 0.0 };
            stage1.push((s1, tpl, d_anchor2, loc_dist, len_ratio));
        }

        stage1.sort_by(|a, b| {
            b.0.partial_cmp(&a.0)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.1.word.cmp(&b.1.word))
        });
        stage1.truncate(36);

        // Stage 2: Precise elastic key alignment + reverse corner coverage + shape channel.
        let q_norm = normalize_shape(&resampled);
        let corners = detect_corners(&resampled, 0.72);
        let mut best_by_word: HashMap<&str, (f64, &str)> = HashMap::with_capacity(stage1.len());

        for (_, tpl, d_anchor2, loc_dist, len_ratio) in stage1 {
            let el_dist = elastic_key_align(&tpl.key_pts, &resampled);
            let corner_dist = if corners.is_empty() {
                0.0
            } else {
                let mut c_sum = 0.0;
                for &(cx, cy) in &corners {
                    let mut min_d = f64::INFINITY;
                    for &(kx, ky) in &tpl.key_pts {
                        let d = (cx - kx).hypot(cy - ky);
                        if d < min_d {
                            min_d = d;
                        }
                    }
                    c_sum += min_d;
                }
                c_sum / (corners.len() as f64)
            };
            let mut sh_sum = 0.0;
            for i in 0..GLIDE_RESAMPLE_N {
                sh_sum += (q_norm[i].0 - tpl.norm_pts[i].0).hypot(q_norm[i].1 - tpl.norm_pts[i].1);
            }
            let shape_dist = sh_sum * inv_n;

            let score = -1.8 * d_anchor2
                - 1.9 * loc_dist
                - 2.8 * el_dist
                - 2.0 * corner_dist
                - 1.5 * shape_dist
                - 3.4 * len_ratio
                + 0.22 * (tpl.freq as f64).ln_1p()
                + if tpl.is_direct { 0.75 } else { 0.0 };

            match best_by_word.get_mut(tpl.word.as_str()) {
                Some(prev) => {
                    if score > prev.0 {
                        *prev = (score, tpl.roman.as_str());
                    }
                }
                None => {
                    best_by_word.insert(tpl.word.as_str(), (score, tpl.roman.as_str()));
                }
            }
        }

        let mut ranked: Vec<(String, f64, String)> = best_by_word
            .into_iter()
            .map(|(w, (sc, rom))| (w.to_string(), sc, rom.to_string()))
            .collect();
        ranked.sort_by(|a, b| {
            b.1.partial_cmp(&a.1)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.0.cmp(&b.0))
        });
        ranked.truncate(limit.max(1));
        ranked
    }
}
