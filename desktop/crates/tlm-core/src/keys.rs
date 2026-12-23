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
    let filtered: String = r.chars().filter(|c| c.is_ascii_alphabetic()).map(|c| c.to_ascii_lowercase()).collect();
    let mut s = collapse_lower_runs_3(&filtered);
    for (a, b) in RCL {
        if s.contains(a) {
            s = s.replace(a, b);
        }
    }
    let s: String = s
        .chars()
        .map(|c| match c {
            'x' | 'c' => 'C',
            'f' => 'P',
            'w' | 'v' => 'b',
            'z' => 'j',
            'q' => 'k',
            o => o,
        })
        .collect();
    finish(&s)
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

/// Chat-style rewrites (`ye` to `ya`, `te` to `tya`, `v` to `bh`) so the model can score how people really text.
pub fn alt_roman(w: &str) -> String {
    if w.chars().count() < 4 {
        return w.to_string();
    }
    let b = w.as_bytes();
    let lower = |i: usize| b.get(i).is_some_and(|c| c.is_ascii_lowercase());
    let mut a = w.to_string();
    if w.starts_with("ye") && lower(2) && lower(3) {
        a = format!("ya{}", &w[2..]);
    } else if w.starts_with("te") && matches!(b.get(2), Some(b's' | b'h' | b't')) {
        a = format!("tya{}", &w[2..]);
    }
    a = a.replace('v', "bh");
    if let Some(p) = a.find("irakhe") {
        a.replace_range(p..p + 6, "irahe");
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
    }
}
