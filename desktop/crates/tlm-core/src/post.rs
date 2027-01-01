//! Sentence-level Nepali grammar (Byakaran) & Padayog/Padabiyog post-processing.
//! Mirrors `model/hybrid.py` (`_agree`, `_ma`, `_join`) and `docs/tlm.js` 1:1.

use crate::hybrid::Hybrid;
use crate::keys::norm_roman;

pub(crate) struct Seg {
    pub src: String,
    pub out: String,
    pub word: bool,
}

const MA_NEXT: &[&str] = &["लाई", "ले", "को", "का", "बाट", "भन्दा", "सँग", "सित", "देखि", "सम्म", "प्रति"];
const MA_JOIN_EXEMPT: &[&str] = &["हरू", "हरु", "सम्म"];
const MA_CASE_SUFFIX: &[&str] = &["लाई", "बाट", "देखि"];
const MA_PUNCT: &[&str] = &["।", "?", "!", ",", ";", "\"", "'", "“", "‘", "(", ":", "-", "—"];
const CLAUSE_PUNCT: &[&str] = &["।", "?", "!", ",", ";"];
const CLAUSE_BREAK_PUNCT: &[&str] = &["।", "?", "!", ",", ";", "\"", "'", "“", "”", "‘", "’", "(", ")", ":", "-", "—"];
const WHO_NEXT: &[&str] = &["हो", "हुन्", "हुनुहुन्छ", "होइन", "छ", "छन्", "हुन्छ"];
const PRONOUN: &[&str] = &["तपाईं", "तिमी", "ऊ", "यो", "त्यो", "उनी", "को"];
const SUBJ1P: &[&str] = &["हामी", "हामीले"];
const SUBJ1S: &[&str] = &["म", "मैले"];
const SUBJ2: &[&str] = &["तिमी", "तिमीले"];
const RESET: &[&str] = &["ऊ", "उनी", "उसले", "उनले", "यसले", "त्यसले", "तिनीहरू", "उनीहरू", "यो", "त्यो", "तपाईं", "तपाईंले"];
const NOT_SUBJ_NEXT: &[&str] = &["लाई", "को", "का", "की", "सँग", "बाट", "देखि", "भन्दा", "सित", "प्रति"];
const POSS: &[&str] = &["मेरो", "तिम्रो", "हाम्रो", "उसको", "यसको", "उनको", "तपाईंको", "तिनको", "उहाँको"];
const KHAN_NEXT: &[&str] = &[
    "man", "jana", "jane", "gaye", "gayo", "gayau", "gaya", "janxu", "jaanxu",
    "janchu", "janchhu", "jaanchhu", "jaanchu", "janxa", "janchha", "jaanchha", "gayeko",
];
const KI_FEM_NEXT: &[&str] = &[
    "आमा", "दिदी", "बहिनी", "छोरी", "श्रीमती", "पत्नी", "बुहारी", "भाउजू", "भाउजु", "काकी", "माइजू", "माइजु",
    "फुपू", "फुपु", "सानीमा", "ठूलीआमा", "ठुलीआमा", "हजुरआमा", "बजै", "नातिनी", "भतिजी", "भान्जी", "साली",
    "सासू", "सासु", "नन्द", "आमाजू", "आमाजु", "प्रेमिका", "केटी", "महिला", "नारी", "स्त्री", "युवती", "बालिका",
    "रानी", "राजकुमारी", "देवी", "अभिनेत्री", "गायिका", "लेखिका", "शिक्षिका", "नेत्री", "नायिका", "छात्रा",
    "राम्री", "नराम्री", "सुन्दरी", "प्यारी", "सानी", "ठूली", "ठुली", "काली", "गोरी", "अग्ली", "होची", "मोटी",
    "पातली", "बुढी", "बूढी", "दुलही", "बेहुली", "कुमारी", "गर्भवती", "जेठी", "माइली", "माहिली", "साइली", "साहिली",
    "काइली", "काहिली", "कान्छी", "एक्ली", "बाठी", "लाटी",
    "थिइन्", "थिई", "थिईन्", "छिन्", "हुन्", "रहिछन्", "रहिछिन्", "भइन्", "भई", "भईन्", "भएकी", "गएकी", "आएकी",
    "बसेकी", "पढेकी", "लेखेकी", "देखेकी", "सुनेकी", "गरेकी", "लिएकी", "दिएकी", "बनेकी", "जन्मेकी", "जन्मिएकी",
    "हुर्केकी", "हुर्किएकी", "परेकी", "सकेकी", "पाएकी", "रहेकी",
];
const KI_VERB: &[&str] = &["यो", "छ", "छन्", "हो", "भो", "थियो", "छु", "छौ", "छौं", "छौँ", "एँ", "ला", "हुन्छ", "यौ", "यौं", "यौँ", "छिन्", "ेँ", "ने", "छस्", "नस्", "एस्", "इस्", "नुस्", "ओस्", "ोस्"];
const VERBISH: &[&str] = &[
    "छु", "छ", "छौं", "छौँ", "छौ", "छन्", "यो", "एँ", "ए", "ये", "यौ", "यौं", "यौँ",
    "एको", "थियो", "हुन्छ", "ेर", "दै", "ने", "ला", "ली", "इन्", "इयो", "ेँ",
    "होस्", "नुस्", "नुभयो", "नुहुन्छ", "काले", "एपछि", "सकेपछि",
];
const PARTICLES: &[&str] = &[
    "र", "तर", "कि", "अनि", "भने", "जब", "अब", "त", "नि", "पनि", "के", "कसरी", "किन",
    "भोलि", "आज", "हिजो", "अहिले", "फेरि", "चाहिँ", "बिना", "लागि", "त्यसैले", "किनभने",
    "किनकि", "जसले", "तैपनि", "अर्थात्", "पछि", "अगाडि", "अघि", "गर्दा", "हुँदा", "भनेर",
];
const PANI_PREV: &[&str] = &["यहाँ", "त्यहाँ", "कहाँ", "धारामा", "तातो", "चिसो", "सफा", "फोहोर"];
const PANI_NEXT: &[&str] = &["छ", "छैन", "थियो", "थिएन", "पर्यो", "पर्‍यो", "पर्छ"];
const PANI_PREV2: &[&str] = &["आज", "भोलि", "हिजो", "अहिले", "त", "धेरै", "बिहानै"];
const PANI_NEXT2: &[&str] = &["परेन", "पर्दैन", "परिरहेको", "पर्दै"];
const PAR: &[&str] = &["पर्छ", "पर्दैन", "पर्‍यो", "पर्यो", "पर्ने", "पर्नेछ"];
const HON: &[&str] = &[
    "हुन्छ", "भयो", "भएको", "हुनुभयो", "हुनुहोस्", "हुनुहुन्छ", "भएन", "हुनेछ",
    "हुँदैन", "हुनुहुन्न", "पर्छ", "पर्दैन", "पर्‍यो", "पर्ने", "पर्नेछ",
];
const SAK_PREFIXES: &[&str] = &[
    "सकेको", "सकेका", "सक्यो", "सकियो", "सकेँ", "सक्यौं", "सकेछ", "सक्छ", "सक्छु", "सकेन",
];
const SANGAI_NOT: &[&str] = &["मा", "देखि", "बाट", "सम्म", "लाई", "भन्दा", "एर"];
const PRATI_NOT: &[&str] = &[
    "एक", "दुई", "तीन", "चार", "पाँच", "छ", "सात", "आठ", "नौ", "दस",
    "अन्तिम", "डिजिटल", "नयाँ", "अर्को", "पहिलो", "सक्कल", "छाया",
];
const BHANDA_NOT: &[&str] = &["राम्ररी", "भनेर", "गरेर"];
const MA_JOIN_NOT: &[&str] = &["ले", "लाई", "बाट", "देखि", "सम्म", "होस्", "नुस्", "पछि"];

fn is_ws(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_whitespace())
}

fn is_devl(c: char) -> bool {
    ('\u{0900}'..='\u{0963}').contains(&c) || ('\u{0971}'..='\u{097F}').contains(&c)
}

fn prev_of(segs: &[Seg], i: usize) -> &str {
    for j in (0..i).rev() {
        let o = &segs[j].out;
        if o.contains('\n') {
            return "";
        }
        if !is_ws(o) {
            return o.as_str();
        }
    }
    ""
}

fn next_out(segs: &[Seg], i: usize) -> &str {
    for g in &segs[i + 1..] {
        if !is_ws(&g.out) {
            return g.out.as_str();
        }
    }
    ""
}

fn next_word_src_lower(segs: &[Seg], i: usize) -> Option<String> {
    for g in &segs[i + 1..] {
        if is_ws(&g.out) {
            continue;
        }
        return if g.word { Some(g.src.to_ascii_lowercase()) } else { None };
    }
    None
}

fn drop_last_char(s: &str) -> &str {
    match s.char_indices().next_back() {
        Some((idx, _)) => &s[..idx],
        None => "",
    }
}

fn agree(segs: &mut [Seg], h: &Hybrid) {
    let mut subj: Option<&'static str> = None;
    let mut teach = false;
    let mut last_subj: isize = -9;

    for i in 0..segs.len() {
        if !segs[i].word {
            if CLAUSE_PUNCT.contains(&segs[i].out.as_str()) || segs[i].out.contains('\n') {
                subj = None;
                teach = false;
            }
            continue;
        }
        let src_l = segs[i].src.to_ascii_lowercase();
        let mut t = segs[i].out.clone();

        if src_l == "ma" && (t == "म" || t == "मा") {
            let prev = prev_of(segs, i).to_string();
            let nx = next_out(segs, i).to_string();
            let is_ma = !(prev.ends_with("एको") && (nx == "धन्यवाद" || nx == "आभारी"))
                && (MA_NEXT.contains(&nx.as_str())
                    || nx == "र"
                    || prev.is_empty()
                    || MA_PUNCT.contains(&prev.as_str())
                    || PARTICLES.contains(&prev.as_str())
                    || (h.is_join(&prev) && !MA_JOIN_EXEMPT.contains(&prev.as_str()))
                    || MA_CASE_SUFFIX.iter().any(|s| prev.ends_with(s))
                    || VERBISH.iter().any(|v| prev.ends_with(v)));
            t = if is_ma { "म".to_string() } else { "मा".to_string() };
            segs[i].out = t.clone();
        }

        let nr = norm_roman(&src_l);
        if (nr == "para" || nr == "paraa")
            && matches!(t.as_str(), "पर" | "परा" | "पार" | "पारा")
            && next_word_src_lower(segs, i).as_deref() == Some("ma")
        {
            t = "पारा".to_string();
            segs[i].out = t.clone();
        }

        if src_l == "khana" && (t == "खाना" || t == "खान") {
            if let Some(ns) = next_word_src_lower(segs, i) {
                if KHAN_NEXT.contains(&ns.as_str()) {
                    t = "खान".to_string();
                    segs[i].out = t.clone();
                }
            }
        }

        if src_l == "baba" && t == "बाबा" && prev_of(segs, i) == "र" {
            t = "बुबा".to_string();
            segs[i].out = t.clone();
        }

        if src_l == "pani" && (t == "पनि" || t == "पानी") {
            let prev = prev_of(segs, i);
            let nxt = next_out(segs, i);
            if (PANI_PREV.contains(&prev) && PANI_NEXT.contains(&nxt))
                || (PANI_PREV2.contains(&prev) && PANI_NEXT2.contains(&nxt))
            {
                t = "पानी".to_string();
                segs[i].out = t.clone();
            }
        }

        if t.starts_with("शिक्षक") || t.starts_with("गुरु") || t.starts_with("मास्टर") {
            teach = true;
        }
        if teach && t.starts_with("पठाउ") {
            t = format!("पढाउ{}", &t["पठाउ".len()..]);
            segs[i].out = t.clone();
        }

        if t == "र" && subj == Some("1s") && last_subj == (i as isize) - 2 {
            subj = Some("1p");
            continue;
        }
        if SUBJ1P.contains(&t.as_str()) {
            subj = Some("1p");
            last_subj = i as isize;
            continue;
        }
        if SUBJ1S.contains(&t.as_str()) {
            subj = Some("1s");
            last_subj = i as isize;
            continue;
        }
        if SUBJ2.contains(&t.as_str()) {
            subj = Some("2");
            last_subj = i as isize;
            continue;
        }
        if RESET.contains(&t.as_str()) {
            let nx = next_out(segs, i);
            if !NOT_SUBJ_NEXT.contains(&nx) {
                subj = None;
            }
            continue;
        }

        if subj == Some("1p") && (t.ends_with("छौ") || t.ends_with("यौ") || t.ends_with("ेनौ")) {
            segs[i].out = format!("{t}ँ");
        } else if subj == Some("2")
            && (t.ends_with("छौं")
                || t.ends_with("यौं")
                || t.ends_with("ेनौं")
                || t.ends_with("छौँ")
                || t.ends_with("यौँ")
                || t.ends_with("ेनौँ"))
        {
            segs[i].out = drop_last_char(&t).to_string();
        } else if subj == Some("1s") && t.ends_with("ए") && h.lex_freq(&t) >= 3 && h.lex_freq(&format!("{t}ँ")) >= 1 {
            segs[i].out = format!("{t}ँ");
        } else if (subj == Some("1s") || next_word_src_lower(segs, i).as_deref() == Some("ma"))
            && t.chars().count() >= 3
            && t.ends_with("े")
            && t != "ले"
            && h.lex_freq(&format!("{t}ँ")) >= 1
        {
            let ok_ne = if t.ends_with("ने") {
                let cs: Vec<char> = t.chars().collect();
                cs[cs.len() - 3] != '्' && h.lex_freq(&t) < 50
            } else {
                true
            };
            if ok_ne {
                segs[i].out = format!("{t}ँ");
            }
        } else if subj == Some("1s") && t.chars().count() >= 3 && t.ends_with("थे") {
            segs[i].out = format!("{t}ँ");
        } else if subj == Some("1s") && t.ends_with("ये") {
            let cand = format!("{}एँ", &t[..t.len() - "ये".len()]);
            if h.lex_freq(&cand) >= 20 {
                segs[i].out = cand;
            }
        }

        if t == "की" || t == "कि" {
            let prev = prev_of(segs, i);
            let nx = next_out(segs, i);
            let valid_prev = !prev.is_empty()
                && !CLAUSE_BREAK_PUNCT.contains(&prev)
                && !PARTICLES.contains(&prev)
                && !h.is_join(prev)
                && !KI_VERB.iter().any(|v| prev.ends_with(v));
            segs[i].out = if valid_prev && (KI_FEM_NEXT.contains(&nx) || src_l == "kii" || src_l == "kee") {
                "की".to_string()
            } else {
                "कि".to_string()
            };
        }
    }
}

fn join_segs(segs: &[Seg], h: &Hybrid) -> String {
    let mut res: Vec<String> = Vec::with_capacity(segs.len());
    for (i, g) in segs.iter().enumerate() {
        let n = res.len();
        let t = g.out.as_str();
        if g.word
            && HON.contains(&t)
            && n >= 2
            && res[n - 1] == " "
            && !h.is_join(&res[n - 2])
            && (res[n - 2].ends_with("नु")
                || (PAR.contains(&t)
                    && (res[n - 2].ends_with("्न") || res[n - 2].ends_with("ान") || res[n - 2].ends_with("उन"))))
        {
            res.pop();
            let pv = res.last_mut().unwrap();
            if !pv.ends_with("नु") {
                pv.push('ु');
            }
            pv.push_str(t);
        } else if g.word
            && SAK_PREFIXES.iter().any(|p| t.starts_with(p))
            && n >= 2
            && res[n - 1] == " "
            && (res[n - 2].ends_with('ि') || res[n - 2].ends_with('ी'))
            && res[n - 2].chars().count() >= 4
            && !PARTICLES.contains(&res[n - 2].as_str())
        {
            res.pop();
            let pv = res.last_mut().unwrap();
            if pv.ends_with('ी') {
                let head = drop_last_char(pv).to_string();
                *pv = format!("{head}ि{t}");
            } else {
                pv.push_str(t);
            }
        } else if g.word
            && h.is_join(t)
            && n >= 2
            && is_ws(&res[n - 1])
            && !res[n - 1].contains('\n')
            && res[n - 1].chars().count() == 1
            && res[n - 2].chars().last().is_some_and(is_devl)
            && !h.is_join(&res[n - 2])
        {
            let prev = res[n - 2].as_str();
            let nxt = next_out(segs, i);
            let block = (t == "को" && PRONOUN.contains(&prev) && WHO_NEXT.contains(&nxt))
                || (t == "सँग" && (prev == "राम्रो" || prev == "नराम्रो"))
                || (t == "सँगै" && (SANGAI_NOT.iter().any(|x| prev.ends_with(x)) || PARTICLES.contains(&prev)))
                || (t == "तिर" && POSS.contains(&prev))
                || (t == "प्रति"
                    && (PRATI_NOT.contains(&prev)
                        || prev.ends_with("एको")
                        || prev.ends_with("एका")
                        || prev.ends_with("एकी")
                        || PARTICLES.contains(&prev)))
                || (t == "भन्दा" && (PARTICLES.contains(&prev) || BHANDA_NOT.contains(&prev) || prev.ends_with("एर")))
                || (t == "मा" && (PARTICLES.contains(&prev) || MA_JOIN_NOT.iter().any(|x| prev.ends_with(x))));
            if block {
                res.push(g.out.clone());
            } else {
                res.pop();
                res.last_mut().unwrap().push_str(t);
            }
        } else {
            res.push(g.out.clone());
        }
    }
    res.concat()
}

pub(crate) fn postprocess(segs: &mut [Seg], h: &Hybrid) -> String {
    agree(segs, h);
    join_segs(segs, h)
}
