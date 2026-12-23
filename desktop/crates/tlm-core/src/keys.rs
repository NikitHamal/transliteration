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

pub fn dkey(w: &str) -> String {
    let cs: Vec<char> = w.chars().collect();
    let mut out = String::with_capacity(cs.len());
    let mut i = 0;
    while i < cs.len() {
        let c = cs[i];
        if c == 'क' && cs.get(i + 1) == Some(&'्') && cs.get(i + 2) == Some(&'ष') {
            out.push('C');
            i += 3;
            continue;
        }
        if c == 'ज' && cs.get(i + 1) == Some(&'्') && cs.get(i + 2) == Some(&'ञ') {
            out.push('J');
            i += 3;
            continue;
        }
        if let Some(k) = dev_char(c) {
            out.push_str(k);
        } else if c == 'ं' || c == 'ँ' {
            let labial = matches!(cs.get(i + 1), Some('प' | 'फ' | 'ब' | 'भ' | 'म'));
            out.push(if labial { 'm' } else { 'n' });
        } else if c == 'ः' {
            out.push('h');
        }
        i += 1;
    }
    finish(&out)
}

const RCL: &[(&str, &str)] = &[
    ("kshy", "C"), ("ksh", "C"), ("chh", "C"), ("ch", "C"), ("gny", "J"), ("gy", "J"), ("jny", "J"), ("jn", "J"),
    ("sh", "s"), ("kh", "K"), ("gh", "G"), ("th", "T"), ("dh", "D"), ("ph", "P"), ("bh", "B"), ("jh", "Z"),
    ("ee", "i"), ("ii", "i"), ("oo", "u"), ("uu", "u"), ("ks", "C"),
];

pub fn rkey(r: &str) -> String {
    let has_letter = r.bytes().any(|b| b.is_ascii_alphabetic());
    let mut s: String = r
        .chars()
        .filter(|c| c.is_ascii_alphabetic() || (has_letter && *c == '6'))
        .map(|c| c.to_ascii_lowercase())
        .collect();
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

/// True when `t` uses Nepali chat numeric `6` for `chh` (matches `^[A-Za-z]*6[aeiouAEIOU][A-Za-z']*$` excluding `6am`).
pub(crate) fn is_nepali_6(t: &str) -> bool {
    if t.eq_ignore_ascii_case("6am") {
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
    i += 1;
    if !bytes.get(i).is_some_and(|b| matches!(b.to_ascii_lowercase(), b'a' | b'e' | b'i' | b'o' | b'u')) {
        return false;
    }
    i += 1;
    bytes[i..].iter().all(|b| b.is_ascii_alphabetic() || *b == b'\'')
}

/// Key with nasals removed, used for the looser second lookup.
pub fn nokey(k: &str) -> String {
    k.replace('n', "")
}

/// Spelling-variant key: long/short vowels, sibilants and nasals are folded together.
pub fn hdkey(w: &str) -> String {
    let mapped: Vec<char> = w
        .chars()
        .map(|c| match c {
            'ी' => 'ि',
            'ू' => 'ु',
            'ई' => 'इ',
            'ऊ' => 'उ',
            'ँ' => 'ं',
            'श' | 'ष' => 'स',
            o => o,
        })
        .collect();
    let mut out = String::with_capacity(w.len());
    let mut i = 0;
    while i < mapped.len() {
        if matches!(mapped[i], 'ङ' | 'ञ' | 'ण' | 'न') && mapped.get(i + 1) == Some(&'्') {
            out.push('ं');
            i += 2;
        } else {
            out.push(mapped[i]);
            i += 1;
        }
    }
    out
}

/// Collapses elongated typing (`paraaaa` becomes `paraa`).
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
        let vowel = matches!(cs[i], 'a' | 'e' | 'i' | 'o' | 'u');
        let keep = if run >= 4 { if vowel { 2 } else { 1 } } else { run };
        for _ in 0..keep {
            out.push(cs[i]);
        }
        i = j;
    }
    out
}

/// Chat-style rewrites (`6` to `chh`, `ye` to `ya`, `te` to `tya`, `v` to `bh`, `eo` to `yo`, `-ey` to `-e`) so the model can score how people really text.
pub fn alt_roman(w: &str) -> String {
    let mut a = w.to_string();
    if a.contains('6') && a.bytes().any(|b| b.is_ascii_lowercase()) {
        let bytes = a.as_bytes();
        let mut out = String::with_capacity(a.len() + 2);
        for (i, ch) in a.char_indices() {
            if ch == '6' && bytes.get(i + 1).is_some_and(|b| matches!(b, b'a' | b'e' | b'i' | b'o' | b'u')) {
                out.push_str("chh");
            } else {
                out.push(ch);
            }
        }
        a = out;
    }
    if a.chars().count() >= 4 {
        let b = a.as_bytes();
        let lower = |i: usize| b.get(i).is_some_and(|c| c.is_ascii_lowercase());
        if a.starts_with("ye") && lower(2) && lower(3) {
            a = format!("ya{}", &a[2..]);
        } else if a.starts_with("te") && matches!(b.get(2), Some(b's' | b'h' | b't')) {
            a = format!("tya{}", &a[2..]);
        }
        a = a.replace('v', "bh");
        if let Some(p) = a.find("irakhe") {
            a.replace_range(p..p + 6, "irahe");
        }
        a = a.replace("eo", "yo");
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
    }
    a
}

/// FNV-1a (32 bit), used to index keys without storing the strings. Lookups verify the match.
pub fn h32(s: &str) -> u32 {
    let mut h: u32 = 0x811c9dc5;
    for b in s.bytes() {
        h ^= b as u32;
        h = h.wrapping_mul(0x01000193);
    }
    h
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
        assert_eq!(norm_roman("paraaaaa"), "paraa");
        assert_eq!(norm_roman("hellooo"), "hellooo");
        assert_eq!(alt_roman("yesto"), "yasto");
        assert_eq!(alt_roman("vayo"), "bhayo");
    }
}
