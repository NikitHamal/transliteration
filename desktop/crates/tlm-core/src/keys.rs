//! Phonetic skeleton keys. A roman word and its Devanagari spelling reduce to the same key,
//! which is how typed words are matched against the lexicon whatever the typist's habits are.

fn dev_char(c: char) -> Option<&'static str> {
    Some(match c {
        'क' | '\u{0958}' => "k",
        'ख' | '\u{0959}' => "K",
        'ग' | '\u{095A}' => "g",
        'घ' => "G",
        'ङ' | 'ञ' | 'ण' | 'न' => "n",
        'च' | 'छ' => "C",
        'ज' | '\u{095B}' => "j",
        'झ' => "Z",
        'ट' | 'त' => "t",
        'ठ' | 'थ' => "T",
        'ड' | 'द' | '\u{095C}' => "d",
        'ढ' | 'ध' | '\u{095D}' => "D",
        'प' => "p",
        'फ' | '\u{095E}' => "P",
        'ब' | 'व' => "b",
        'भ' => "B",
        'म' => "m",
        'य' => "y",
        'र' => "r",
        'ल' | 'ळ' => "l",
        'श' | 'ष' | 'स' => "s",
        'ह' => "h",
        'अ' | 'आ' | 'ा' => "a",
        'इ' | 'ई' | 'ि' | 'ी' => "i",
        'उ' | 'ऊ' | 'ु' | 'ू' => "u",
        'ऋ' | 'ृ' => "ri",
        'ए' | 'े' => "e",
        'ऐ' | 'ै' => "ai",
        'ओ' | 'ो' | 'ॉ' => "o",
        'औ' | 'ौ' => "au",
        _ => return None,
    })
}

/// Drops every `a` after the first letter and collapses repeated letters.
fn finish(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut prev = '\0';
    for (i, c) in s.chars().enumerate() {
        if i > 0 && c == 'a' {
            continue;
        }
        if c == prev {
            continue;
        }
        out.push(c);
        prev = c;
    }
    out
}

#[inline]
fn for_each_dkey_byte(w: &str, mut emit: impl FnMut(u8)) {
    let mut prev = 0u8;
    let mut push = |b: u8| {
        if prev != 0 && b == b'a' {
            return;
        }
        if b == prev {
            return;
        }
        prev = b;
        emit(b);
    };
    let mut chars = w.chars();
    let mut c0 = chars.next();
    let mut c1 = chars.next();
    let mut c2 = chars.next();
    while let Some(c) = c0 {
        if c == 'क' && c1 == Some('्') && c2 == Some('ष') {
            push(b'C');
            c0 = chars.next();
            c1 = chars.next();
            c2 = chars.next();
            continue;
        }
        if c == 'ज' && c1 == Some('्') && c2 == Some('ञ') {
            push(b'J');
            c0 = chars.next();
            c1 = chars.next();
            c2 = chars.next();
            continue;
        }
        if let Some(k) = dev_char(c) {
            for &b in k.as_bytes() {
                push(b);
            }
        } else if c == 'ं' || c == 'ँ' {
            let labial = matches!(c1, Some('प' | 'फ' | 'ब' | 'भ' | 'म'));
            push(if labial { b'm' } else { b'n' });
        } else if c == 'ः' {
            push(b'h');
        }
        c0 = c1;
        c1 = c2;
        c2 = chars.next();
    }
}

pub fn dkey(w: &str) -> String {
    let mut out = String::with_capacity(w.len().div_ceil(2));
    for_each_dkey_byte(w, |b| out.push(b as char));
    out
}

pub(crate) fn hash_dkey_and_nokey(w: &str) -> (u32, u32) {
    let mut full = Fnv32::new();
    let mut nn = Fnv32::new();
    for_each_dkey_byte(w, |b| {
        full.write_byte(b);
        if b != b'n' {
            nn.write_byte(b);
        }
    });
    (full.finish(), nn.finish())
}

const RCL: &[(&str, &str)] = &[
    ("kshy", "C"), ("ksh", "C"), ("chh", "C"), ("ch", "C"), ("gny", "J"), ("gy", "J"), ("jny", "J"), ("jn", "J"),
    ("sh", "s"), ("kh", "K"), ("gh", "G"), ("th", "T"), ("dh", "D"), ("ph", "P"), ("bh", "B"), ("jh", "Z"),
    ("ee", "i"), ("ii", "i"), ("oo", "u"), ("uu", "u"), ("ks", "C"),
];

fn collapse_lower_runs_3(s: &str) -> String {
    let bs = s.as_bytes();
    let mut out = String::with_capacity(bs.len());
    let mut i = 0;
    while i < bs.len() {
        let b = bs[i];
        let mut j = i + 1;
        while j < bs.len() && bs[j] == b {
            j += 1;
        }
        let keep = if j - i >= 3 && b.is_ascii_lowercase() { 1 } else { j - i };
        for _ in 0..keep {
            out.push(b as char);
        }
        i = j;
    }
    out
}

pub fn rkey(r: &str) -> String {
    let has_letter = r.bytes().any(|b| b.is_ascii_alphabetic());
    let filtered: String = r
        .chars()
        .filter(|c| c.is_ascii_alphabetic() || (has_letter && *c == '6'))
        .map(|c| c.to_ascii_lowercase())
        .collect();
    let mut s = collapse_lower_runs_3(&filtered);
    for (a, b) in RCL {
        if s.contains(a) {
            s = s.replace(a, b);
        }
    }
    let s: String = s
        .chars()
        .map(|c| match c {
            'x' | 'c' | '6' => 'C',
            'f' => 'P',
            'w' | 'v' => 'b',
            'z' => 'j',
            'q' => 'k',
            o => o,
        })
        .collect();
    finish(&s)
}

/// True when `t` uses Nepali chat numeric `6` for `chh`/`chha`
/// (pre-vowel `6`, `6` before `n`, or trailing `6` after 2+ letters, excluding `6am` and `ipv6`).
pub(crate) fn is_nepali_6(t: &str) -> bool {
    if t.eq_ignore_ascii_case("6am") || t.eq_ignore_ascii_case("ipv6") {
        return false;
    }
    let bytes = t.as_bytes();
    let mut i = 0;
    while i < bytes.len() && bytes[i].is_ascii_alphabetic() {
        i += 1;
    }
    if bytes.get(i) != Some(&b'6') {
        return false;
    }
    if i + 1 == bytes.len() {
        return i >= 2;
    }
    i += 1;
    if !bytes.get(i).is_some_and(|b| matches!(b.to_ascii_lowercase(), b'a' | b'e' | b'i' | b'o' | b'u' | b'n')) {
        return false;
    }
    i += 1;
    t[i..].chars().all(|c| c.is_ascii_alphabetic() || c == '\'' || c == '\u{2019}')
}

fn is_nepali_counter_word_suf(suf_lower: &str) -> bool {
    matches!(
        suf_lower,
        "tai" | "ta" | "ota" | "otai" | "wata" | "watai" | "wota" | "wotai" | "jana" | "janai"
    )
}

fn is_nepali_num_extra_suf(suf_lower: &str) -> bool {
    matches!(
        suf_lower,
        "arba"
            | "arab"
            | "kharba"
            | "kharab"
            | "karod"
            | "crore"
            | "lakh"
            | "laakh"
            | "hajar"
            | "hajaar"
            | "khoka"
            | "rupiya"
            | "paisa"
            | "din"
            | "baje"
            | "ghanta"
            | "hapta"
            | "mahina"
            | "barsa"
            | "barsha"
            | "sal"
            | "saal"
            | "gate"
            | "gatey"
            | "ma"
            | "mai"
            | "ko"
            | "ka"
            | "ki"
            | "le"
            | "lai"
            | "bata"
            | "dekhi"
            | "samma"
            | "sanga"
            | "tira"
    )
}

fn scan_nepali_num_parts(t: &str) -> Option<(&str, &str)> {
    let bs = t.as_bytes();
    if bs.len() < 3 || !(b'1'..=b'9').contains(&bs[0]) {
        return None;
    }
    let mut dlen = 1;
    while dlen < bs.len() && bs[dlen].is_ascii_digit() {
        dlen += 1;
    }
    if dlen >= bs.len() {
        return None;
    }
    Some((&t[..dlen], &t[dlen..]))
}

/// True when `t` is a Nepali digit-suffix token (`2tai`, `2wota`, `100jana`, `7arba`, `2082ma`, etc.).
pub(crate) fn is_nepali_num_suf(t: &str) -> bool {
    let Some((_, raw_suf)) = scan_nepali_num_parts(t) else {
        return false;
    };
    let suf = raw_suf.to_ascii_lowercase();
    if suf == "ma" && raw_suf != "ma" && raw_suf != "MA" {
        return false;
    }
    is_nepali_counter_word_suf(&suf) || is_nepali_num_extra_suf(&suf)
}

/// Splits multi-digit counters (`10ta`, `100jana`, `20wata`) and scale/time/vibhakti tokens
/// (`7arba`, `18khoka`, `2din`, `2082ma`) into `(digits, lowercase_suffix)` before ranking.
pub(crate) fn split_nepali_num_suf(t: &str) -> Option<(&str, String)> {
    let (digits, raw_suf) = scan_nepali_num_parts(t)?;
    let suf = raw_suf.to_ascii_lowercase();
    if suf == "ma" && raw_suf != "ma" && raw_suf != "MA" {
        return None;
    }
    if is_nepali_num_extra_suf(&suf) || (digits.len() >= 2 && is_nepali_counter_word_suf(&suf)) {
        Some((digits, suf))
    } else {
        None
    }
}

pub(crate) fn nepali_num_split_map(suf_lower: &str) -> Option<&'static str> {
    match suf_lower {
        "ta" => Some("टा"),
        "tai" => Some("टै"),
        "ota" => Some("ओटा"),
        "otai" => Some("ओटै"),
        "wata" | "wota" => Some("वटा"),
        "watai" | "wotai" => Some("वटै"),
        "jana" => Some("जना"),
        "janai" => Some("जनै"),
        "din" => Some("दिन"),
        "baje" => Some("बजे"),
        "ma" => Some("मा"),
        "mai" => Some("मै"),
        "ko" => Some("को"),
        "ka" => Some("का"),
        "ki" => Some("की"),
        "le" => Some("ले"),
        "lai" => Some("लाई"),
        _ => None,
    }
}

fn nepali_num_word(d: u8) -> &'static str {
    match d {
        b'1' => "ek",
        b'2' => "dui",
        b'3' => "tin",
        b'4' => "char",
        b'5' => "panch",
        b'6' => "chha",
        b'7' => "sat",
        b'8' => "aath",
        b'9' => "nau",
        _ => "",
    }
}

/// Key with nasals removed, used for the looser second lookup.
pub fn nokey(k: &str) -> String {
    k.replace('n', "")
}

#[inline]
fn map_hdkey_char(c: char) -> char {
    match c {
        'ी' => 'ि',
        'ू' => 'ु',
        'ई' => 'इ',
        'ऊ' => 'उ',
        'ँ' => 'ं',
        'श' | 'ष' => 'स',
        o => o,
    }
}

#[inline]
fn for_each_hdkey_char(w: &str, mut emit: impl FnMut(char)) {
    let mut chars = w.chars();
    let mut c0 = chars.next();
    let mut c1 = chars.next();
    while let Some(c) = c0 {
        if matches!(c, 'ङ' | 'ञ' | 'ण' | 'न') && c1 == Some('्') {
            emit('ं');
            c0 = chars.next();
            c1 = chars.next();
        } else {
            emit(map_hdkey_char(c));
            c0 = c1;
            c1 = chars.next();
        }
    }
}

/// Spelling-variant key: long/short vowels, sibilants and nasals are folded together.
pub fn hdkey(w: &str) -> String {
    let mut out = String::with_capacity(w.len());
    for_each_hdkey_char(w, |c| out.push(c));
    out
}

pub(crate) fn hash_hdkey(w: &str) -> u32 {
    let mut h = Fnv32::new();
    for_each_hdkey_char(w, |c| h.write_char(c));
    h.finish()
}

/// Collapses 3+ repeated ASCII letter runs to one character (`paraaaaa` -> `para`, `hellooo` -> `hello`).
pub fn norm_roman(w: &str) -> String {
    let cs: Vec<char> = w.chars().collect();
    let mut out = String::with_capacity(w.len());
    let mut i = 0;
    while i < cs.len() {
        let mut j = i;
        while j < cs.len() && cs[j] == cs[i] {
            j += 1;
        }
        let run = j - i;
        let keep = if run >= 3 && cs[i].is_ascii_alphabetic() { 1 } else { run };
        for _ in 0..keep {
            out.push(cs[i]);
        }
        i = j;
    }
    out
}

const EN_V_SUFFIXES: &[&str] = &[
    "ive", "ice", "ve", "ves", "ved", "ving", "ver", "vers", "very", "vel", "vey",
    "ment", "tion", "sion", "ble", "ous", "ity", "ize", "ise", "vent", "view",
];
const EN_V_PREFIXES: &[&str] = &[
    "over", "ever", "very", "video", "visit", "value", "valid", "verify",
    "virtual", "visual", "virus", "voice", "vote",
];
const EN_V_CLUSTERS: &[&str] = &["lv", "nv", "cv", "dv", "vl", "vr", "vt"];

fn is_english_v_word(w: &str) -> bool {
    let al = w.to_ascii_lowercase();
    EN_V_SUFFIXES.iter().any(|s| al.ends_with(s))
        || EN_V_PREFIXES.iter().any(|p| al.starts_with(p))
        || EN_V_CLUSTERS.iter().any(|cl| al.contains(cl))
}

/// Caps 3+ repeated ASCII letter runs to two characters to preserve Nepali digraphs/geminates (`aaako` -> `aako`, `pakkka` -> `pakka`).
pub fn norm_roman2(w: &str) -> String {
    let cs: Vec<char> = w.chars().collect();
    let mut out = String::with_capacity(w.len());
    let mut i = 0;
    while i < cs.len() {
        let mut j = i;
        while j < cs.len() && cs[j] == cs[i] {
            j += 1;
        }
        let run = j - i;
        let keep = if run >= 3 && cs[i].is_ascii_alphabetic() { 2 } else { run };
        for _ in 0..keep {
            out.push(cs[i]);
        }
        i = j;
    }
    out
}

/// True when `w` contains a 3+ repeated ASCII letter run followed by at least one ASCII letter.
pub(crate) fn has_non_trailing_run3(w: &str) -> bool {
    let bs = w.as_bytes();
    let mut i = 0;
    while i < bs.len() {
        let mut j = i;
        while j < bs.len() && bs[j] == bs[i] {
            j += 1;
        }
        if j - i >= 3 && bs[i].is_ascii_alphabetic() && j < bs.len() && bs[j].is_ascii_alphabetic() {
            return true;
        }
        i = j;
    }
    false
}

/// Chat-style rewrites (`6` to `chh`/`chha`, `ye` to `ya`, `te` to `tya`, `v` to `bh`, `eo` to `yo`, `-ey` to `-e`, `-Cw` to `-Ca`, digit-suffix) so the model can score how people really text.
pub fn alt_roman(w: &str) -> String {
    let bs = w.as_bytes();
    if bs.len() >= 3 && (b'1'..=b'9').contains(&bs[0]) && !bs[1].is_ascii_digit() {
        let suf = w[1..].to_ascii_lowercase();
        if is_nepali_counter_word_suf(&suf) {
            let norm_suf = match suf.as_str() {
                "wota" => "wata",
                "wotai" => "watai",
                s => s,
            };
            return format!("{}{}", nepali_num_word(bs[0]), norm_suf);
        }
    }
    let mut a = w.to_string();
    if a.eq_ignore_ascii_case("6am") || a.eq_ignore_ascii_case("ipv6") {
        return a;
    }
    if a.contains('6') && a.bytes().any(|b| b.is_ascii_alphabetic()) {
        let bytes = a.as_bytes();
        let mut out = String::with_capacity(a.len() + 3);
        for (i, ch) in a.char_indices() {
            if ch == '6' {
                if bytes.get(i + 1).is_some_and(|b| matches!(b, b'a' | b'e' | b'i' | b'o' | b'u')) {
                    out.push_str("chh");
                } else if bytes.get(i + 1).is_some_and(|b| matches!(b, b'n' | b'N'))
                    || (i + 1 == bytes.len() && i >= 2 && bytes[..i].iter().all(|b| b.is_ascii_alphabetic()))
                {
                    out.push_str("chha");
                } else {
                    out.push(ch);
                }
            } else {
                out.push(ch);
            }
        }
        a = out;
    }
    let ab = a.as_bytes();
    if ab.len() >= 3
        && ab[ab.len() - 1] == ab[ab.len() - 2]
        && matches!(ab[ab.len() - 1], b'a' | b'e' | b'i' | b'o' | b'u')
    {
        a.pop();
    }
    if a.chars().count() >= 4 {
        let b = a.as_bytes();
        let lower = |i: usize| b.get(i).is_some_and(|c| c.is_ascii_lowercase());
        if a.starts_with("ye") && lower(2) && lower(3) {
            a = format!("ya{}", &a[2..]);
        } else if a.starts_with("te") && matches!(b.get(2), Some(b's' | b'h' | b't')) {
            a = format!("tya{}", &a[2..]);
        }
        if a.contains('v') && !is_english_v_word(&a) {
            let bs = a.as_bytes();
            let mut out = String::with_capacity(a.len() + 2);
            let mut i = 0;
            while i < bs.len() {
                if bs[i] == b'v' {
                    out.push_str("bh");
                    i += if bs.get(i + 1) == Some(&b'h') { 2 } else { 1 };
                } else {
                    let ch = a[i..].chars().next().unwrap();
                    out.push(ch);
                    i += ch.len_utf8();
                }
            }
            a = out;
        }
        if let Some(p) = a.find("irakhe") {
            a.replace_range(p..p + 6, "irahe");
        }
        a = a.replace("eo", "yo");
        let is_cons = |b: u8| b.is_ascii_lowercase() && !matches!(b, b'a' | b'e' | b'i' | b'o' | b'u' | b'y');
        if a.ends_with("ayera") {
            let bs = a.as_bytes();
            if bs.len() >= 6 && is_cons(bs[bs.len() - 6]) {
                a.truncate(bs.len() - 5);
                a.push_str("aera");
            }
        }
        if a.ends_with("iyenan") {
            let bs = a.as_bytes();
            if bs.len() >= 7 && is_cons(bs[bs.len() - 7]) {
                a.truncate(bs.len() - 6);
                a.push_str("ienan");
            }
        } else if a.ends_with("iyena") {
            let bs = a.as_bytes();
            if bs.len() >= 6 && is_cons(bs[bs.len() - 6]) {
                a.truncate(bs.len() - 5);
                a.push_str("iena");
            }
        }
        if a.ends_with("nubhako") || a.ends_with("nubhaka") || a.ends_with("nubhaki") {
            let last = a.pop().unwrap();
            let new_len = a.len() - 6;
            a.truncate(new_len);
            a.push_str("nubhaek");
            a.push(last);
        }
    }
    if a.chars().count() >= 3 {
        let bytes = a.as_bytes();
        let is_cons = |b: u8| b.is_ascii_lowercase() && !matches!(b, b'a' | b'e' | b'i' | b'o' | b'u' | b'y');
        let mut out = String::with_capacity(a.len());
        let mut i = 0;
        while i < bytes.len() {
            if is_cons(bytes[i])
                && bytes.get(i + 1) == Some(&b'e')
                && bytes.get(i + 2) == Some(&b'y')
                && bytes.get(i + 3).is_none_or(|&b| is_cons(b))
            {
                out.push(bytes[i] as char);
                out.push('e');
                i += 3;
            } else {
                let ch = a[i..].chars().next().unwrap();
                out.push(ch);
                i += ch.len_utf8();
            }
        }
        a = out;
        let bs = a.as_bytes();
        if bs.len() >= 3
            && is_cons(bs[bs.len() - 3])
            && bs[bs.len() - 2] == b'a'
            && matches!(bs[bs.len() - 1], b'y' | b'e')
        {
            a.truncate(bs.len() - 2);
            a.push('e');
        }
        let bs = a.as_bytes();
        if bs.len() >= 3
            && bs[bs.len() - 1] == b'w'
            && is_cons(bs[bs.len() - 2])
            && bs[bs.len() - 2] != b'w'
            && bs.iter().any(|&b| matches!(b, b'a' | b'e' | b'i' | b'o' | b'u'))
        {
            a.pop();
            a.push('a');
        }
    }
    a
}

struct Fnv32(u32);

impl Fnv32 {
    #[inline]
    fn new() -> Self {
        Self(0x811c9dc5)
    }

    #[inline]
    fn write_byte(&mut self, b: u8) {
        self.0 ^= b as u32;
        self.0 = self.0.wrapping_mul(0x01000193);
    }

    #[inline]
    fn write_bytes(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.write_byte(b);
        }
    }

    #[inline]
    fn write_char(&mut self, c: char) {
        let mut buf = [0u8; 4];
        self.write_bytes(c.encode_utf8(&mut buf).as_bytes());
    }

    #[inline]
    fn finish(self) -> u32 {
        self.0
    }
}

/// FNV-1a (32 bit), used to index keys without storing the strings. Lookups verify the match.
pub fn h32(s: &str) -> u32 {
    let mut h = Fnv32::new();
    h.write_bytes(s.as_bytes());
    h.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roman_and_devanagari_agree() {
        assert_eq!(rkey("namaste"), dkey("नमस्ते"));
        assert_eq!(rkey("kshama"), dkey("क्षमा"));
        assert_eq!(rkey("dhanyabad"), dkey("धन्यवाद"));
    }

    #[test]
    fn elongation_and_chat_forms() {
        assert_eq!(norm_roman("paraaaaa"), "para");
        assert_eq!(norm_roman("hellooo"), "hello");
        assert_eq!(norm_roman("merooo"), "mero");
        assert_eq!(norm_roman("thyooo"), "thyo");
        assert_eq!(norm_roman("parneeeee"), "parne");
        assert_eq!(norm_roman("ayoooo"), "ayo");
        assert_eq!(norm_roman("lathiii"), "lathi");
        assert_eq!(norm_roman("haruuu"), "haru");
        assert_eq!(norm_roman("dhanyabaadddd"), "dhanyabaad");
        assert_eq!(norm_roman("phool"), "phool");
        assert_eq!(norm_roman("geet"), "geet");
        assert_eq!(norm_roman("shree"), "shree");
        assert_eq!(norm_roman("paraa"), "paraa");
        assert_eq!(norm_roman("1000"), "1000");
        assert_eq!(norm_roman("..."), "...");
        assert_eq!(rkey("merooo"), dkey("मेरो"));
        assert_eq!(rkey("thyooo"), dkey("थ्यो"));
        assert_eq!(rkey("parneeeee"), dkey("पर्ने"));
        assert_eq!(rkey("ayoooo"), dkey("आयो"));
        assert_eq!(rkey("lathiii"), dkey("लाठी"));
        assert_eq!(rkey("haruuu"), dkey("हरू"));
        assert_eq!(rkey("dhanyabaadddd"), dkey("धन्यवाद"));
        assert_eq!(rkey("phool"), dkey("फूल"));
        assert_eq!(rkey("geet"), dkey("गीत"));
        assert_eq!(rkey("shree"), dkey("श्री"));
        assert_eq!(alt_roman("yesto"), "yasto");
        assert_eq!(alt_roman("vayo"), "bhayo");
        assert_eq!(alt_roman("garnay"), "garne");
        assert_eq!(alt_roman("garay"), "gare");
        assert_eq!(alt_roman("mailay"), "maile");
        assert_eq!(alt_roman("lay"), "le");
        assert_eq!(alt_roman("lae"), "le");
        assert_eq!(alt_roman("prachandae"), "prachande");
        assert_eq!(alt_roman("ay"), "ay");
        assert_eq!(alt_roman("ae"), "ae");
        assert_eq!(alt_roman("aay"), "aay");
        assert_eq!(alt_roman("shreya"), "shreya");
        assert_eq!(rkey("gyan"), dkey("ज्ञान"));
        assert_eq!(rkey("bigyan"), dkey("विज्ञान"));
        assert_eq!(rkey("haroo"), dkey("हरू"));

        // 2-char capped collapse for 3+ runs & non-trailing detection
        assert_eq!(norm_roman2("aaako"), "aako");
        assert_eq!(norm_roman2("pakkka"), "pakka");
        assert_eq!(norm_roman2("paaako"), "paako");
        assert_eq!(norm_roman2("chhhha"), "chha");
        assert_eq!(norm_roman2("merooo"), "meroo");
        assert_eq!(norm_roman2("paraaaa"), "paraa");
        assert_eq!(norm_roman2("phool"), "phool");
        assert!(has_non_trailing_run3("aaako"));
        assert!(has_non_trailing_run3("pakkka"));
        assert!(has_non_trailing_run3("paaako"));
        assert!(!has_non_trailing_run3("merooo"));
        assert!(!has_non_trailing_run3("paraaaa"));

        // 2x trailing-vowel expansion in alt_roman
        assert_eq!(alt_roman("hoo"), "ho");
        assert_eq!(alt_roman("yoo"), "yo");
        assert_eq!(alt_roman("kastoo"), "kasto");
        assert_eq!(alt_roman("estoo"), "esto");
        assert_eq!(alt_roman("chaiyoo"), "chaiyo");
        assert_eq!(alt_roman("haii"), "hai");
        assert_eq!(alt_roman("yeii"), "yei");
        assert_eq!(alt_roman("vayenaa"), "bhayena");
        assert_eq!(alt_roman("laagxaa"), "laagxa");
        assert_eq!(alt_roman("hunnaa"), "hunna");
        assert_eq!(alt_roman("thyoo"), "thyo");
        assert_eq!(alt_roman("aa"), "aa");
    }

    #[test]
    fn digit_6_and_numeral_counter_filters() {
        for tok in ["6a", "6u", "6aina", "hun6", "gar6", "par6", "lag6", "6n", "hun6n"] {
            assert!(is_nepali_6(tok), "expected is_nepali_6({tok:?}) == true");
        }
        for tok in ["6am", "6AM", "6pm", "v6", "i6", "a6", "ipv6", "6", "60", "2026", "4k", "mp3"] {
            assert!(!is_nepali_6(tok), "expected is_nepali_6({tok:?}) == false");
        }

        for tok in [
            "2tai", "2ta", "4jana", "2wata", "2wota", "2watai", "2wotai",
            "10ta", "12jana", "20wata", "20wota", "2din", "5baje",
            "100ta", "100jana", "7arba", "18khoka", "5lakh", "50hajar", "3barsa", "2082ma", "2082MA",
        ] {
            assert!(is_nepali_num_suf(tok), "expected is_nepali_num_suf({tok:?}) == true");
        }
        for tok in [
            "0ta", "0x10", "6am", "6pm", "v6", "mp3", "4k", "2026", "50k", "15k", "300k",
            "12months", "5g", "100mb", "1st", "2nd", "3rd", "1080p", "500mA", "500Ma",
        ] {
            assert!(!is_nepali_num_suf(tok), "expected is_nepali_num_suf({tok:?}) == false");
        }

        assert_eq!(alt_roman("hun6"), "hunchha");
        assert_eq!(alt_roman("gar6"), "garchha");
        assert_eq!(alt_roman("par6"), "parchha");
        assert_eq!(alt_roman("lag6"), "lagchha");
        assert_eq!(alt_roman("6n"), "chhan");
        assert_eq!(alt_roman("hun6n"), "hunchhan");
        assert_eq!(alt_roman("v6"), "v6");
        assert_eq!(alt_roman("ipv6"), "ipv6");
        assert_eq!(alt_roman("2wata"), "duiwata");
        assert_eq!(alt_roman("2wota"), "duiwata");
        assert_eq!(alt_roman("2wotai"), "duiwatai");
        assert_eq!(alt_roman("10ta"), "10ta");
        assert_eq!(alt_roman("2din"), "2din");
        assert_eq!(alt_roman("5baje"), "5baje");

        assert_eq!(split_nepali_num_suf("2wota"), None);
        assert_eq!(split_nepali_num_suf("500mA"), None);
        assert_eq!(split_nepali_num_suf("10ta"), Some(("10", "ta".to_string())));
        assert_eq!(split_nepali_num_suf("100ta"), Some(("100", "ta".to_string())));
        assert_eq!(split_nepali_num_suf("12jana"), Some(("12", "jana".to_string())));
        assert_eq!(split_nepali_num_suf("100jana"), Some(("100", "jana".to_string())));
        assert_eq!(split_nepali_num_suf("20wata"), Some(("20", "wata".to_string())));
        assert_eq!(split_nepali_num_suf("2din"), Some(("2", "din".to_string())));
        assert_eq!(split_nepali_num_suf("5baje"), Some(("5", "baje".to_string())));
        assert_eq!(split_nepali_num_suf("7arba"), Some(("7", "arba".to_string())));
        assert_eq!(split_nepali_num_suf("18khoka"), Some(("18", "khoka".to_string())));
        assert_eq!(split_nepali_num_suf("5lakh"), Some(("5", "lakh".to_string())));
        assert_eq!(split_nepali_num_suf("50hajar"), Some(("50", "hajar".to_string())));
        assert_eq!(split_nepali_num_suf("3barsa"), Some(("3", "barsa".to_string())));
        assert_eq!(split_nepali_num_suf("2082ma"), Some(("2082", "ma".to_string())));
        assert_eq!(nepali_num_split_map("ta"), Some("टा"));
        assert_eq!(nepali_num_split_map("wota"), Some("वटा"));
        assert_eq!(nepali_num_split_map("din"), Some("दिन"));
        assert_eq!(nepali_num_split_map("baje"), Some("बजे"));
        assert_eq!(nepali_num_split_map("ma"), Some("मा"));
        assert_eq!(nepali_num_split_map("mai"), Some("मै"));
        assert_eq!(nepali_num_split_map("ko"), Some("को"));
        assert_eq!(nepali_num_split_map("ka"), Some("का"));
        assert_eq!(nepali_num_split_map("ki"), Some("की"));
        assert_eq!(nepali_num_split_map("le"), Some("ले"));
        assert_eq!(nepali_num_split_map("lai"), Some("लाई"));
    }

    #[test]
    fn streaming_hashes_match_string_keys() {
        let samples = [
            "",
            "123",
            "hello",
            "😀",
            "अ",
            "आ",
            "अआ",
            "ऐ",
            "औ",
            "्अ",
            "1आ",
            "क",
            "काक",
            "कैक",
            "कौक",
            "रऋ",
            "क्ष",
            "क्षमा",
            "कक्षा",
            "ज्ञ",
            "ज्ञान",
            "विज्ञापन",
            "क्स",
            "ज्न",
            "कंप",
            "कँप",
            "कंफ",
            "कंब",
            "कंभ",
            "कंम",
            "कंत",
            "कं",
            "कँ",
            "दुःख",
            "नमस्ते",
            "धन्यवाद",
            "काठमाडौँ",
            "संसार",
            "शहर",
            "षड्यन्त्र",
            "ईश्वर",
            "ऊर्जा",
            "न्",
            "न्त",
            "न्न्",
            "ङ्क",
            "ञ्च",
            "ण्ड",
            "न",
            "कनक",
            "नेपाल",
            "मिस्रित123😀",
        ];
        for w in samples {
            let dk = dkey(w);
            let nk = nokey(&dk);
            let hk = hdkey(w);
            assert_eq!(hash_dkey_and_nokey(w), (h32(&dk), h32(&nk)), "dkey/nokey hash mismatch for {w:?}");
            assert_eq!(hash_hdkey(w), h32(&hk), "hdkey hash mismatch for {w:?}");
        }

        // Verify key edge-case semantics directly.
        assert_eq!(dkey("अआ"), "a");
        assert_eq!(dkey("्अ"), "a");
        assert_eq!(dkey("ऐ"), "ai");
        assert_eq!(dkey("कैक"), "kik");
        assert_eq!(dkey("काक"), "k");
        assert_eq!(dkey("कनक"), "knk");
        assert_eq!(nokey(&dkey("कनक")), "kk");
        assert_eq!(dkey("क्ष"), "C");
        assert_eq!(dkey("ज्ञ"), "J");
        assert_eq!(dkey("कंप"), "kmp");
        assert_eq!(dkey("कंत"), "knt");
        assert_eq!(hdkey("शहर"), "सहर");
        assert_eq!(hdkey("न्त"), "ंत");
        assert_eq!(hdkey("न्न्"), "ंं");
    }

    #[test]
    fn alt_roman_verb_suffix_rules() {
        assert_eq!(alt_roman("lagayera"), "lagaera");
        assert_eq!(alt_roman("dekhayera"), "dekhaera");
        assert_eq!(alt_roman("ghatayera"), "ghataera");
        assert_eq!(alt_roman("ayera"), "ayera");
        assert_eq!(alt_roman("thiyena"), "thiena");
        assert_eq!(alt_roman("thiyenan"), "thienan");
        assert_eq!(alt_roman("garnubhako"), "garnubhaeko");
        assert_eq!(alt_roman("garnuvako"), "garnubhaeko");
        assert_eq!(alt_roman("farkinubhako"), "farkinubhaeko");
        assert_eq!(alt_roman("khatinubhako"), "khatinubhaeko");
        assert_eq!(alt_roman("bitaunubhako"), "bitaunubhaeko");
        assert_eq!(alt_roman("garnubhaka"), "garnubhaeka");
        assert_eq!(alt_roman("garnubhaki"), "garnubhaeki");
    }
}
