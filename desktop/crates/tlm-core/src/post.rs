//! Sentence-level Nepali grammar (Byakaran) & Padayog/Padabiyog post-processing.
//! Mirrors `model/hybrid.py` (`_agree`, `_ma`, `_join`) and `docs/tlm.js` 1:1.

use crate::hybrid::Hybrid;
use crate::keys::norm_roman;
use std::collections::HashMap;

#[derive(Clone)]
pub(crate) struct Seg {
    pub src: String,
    pub out: String,
    pub word: bool,
}

const MA_NEXT: &[&str] = &["लाई", "ले", "को", "का", "बाट", "भन्दा", "सँग", "सित", "देखि", "सम्म", "प्रति"];
const MA_PUNCT: &[&str] = &["।", "?", "!", ",", ";", "\"", "'", "“", "‘", "(", ":", "-", "—"];
const CLAUSE_PUNCT: &[&str] = &["।", "?", "!", ",", ";"];
const WHO_NEXT: &[&str] = &["हो", "हुन्", "हुनुहुन्छ", "होइन", "छ", "छन्", "हुन्छ"];
const PRONOUN: &[&str] = &["तपाईं", "तिमी", "ऊ", "यो", "त्यो", "उनी", "को"];
const SUBJ1P: &[&str] = &["हामी", "हामीले"];
const SUBJ1S: &[&str] = &["म", "मैले"];
const SUBJ2: &[&str] = &["तिमी", "तिमीले"];
const RESET: &[&str] = &["ऊ", "उनी", "उसले", "उनले", "यसले", "त्यसले", "तिनीहरू", "उनीहरू", "यो", "त्यो", "तपाईं", "तपाईंले"];
const DEM_RESET: &[&str] = &["यो", "त्यो"];
const COND_MARKERS: &[&str] = &["यदि", "कदाचित", "सायद"];
const CONC_PARTICLES: &[&str] = &["पनि", "भने", "तापनि", "मात्र", "मात्रै"];
const CLAUSE_END_PUNCT: &[&str] = &["", "।", "?", "!", ",", ";", "\"", "”", "’"];
const HARU_12: &[&str] = &["हामीहरू", "हामीहरु", "तिमीहरू", "तिमीहरु", "तपाईंहरू", "तपाईंहरु", "तपाईँहरू", "तपाईँहरु"];
const CLAUSE_BREAK_PUNCT: &[&str] = &["।", "?", "!", ",", ";", "\"", "'", "“", "”", "‘", "’", "(", ")", ":", "-", "—"];
const NOT_SUBJ_NEXT: &[&str] = &["लाई", "को", "का", "की", "सँग", "बाट", "देखि", "भन्दा", "सित", "प्रति"];
const POSS: &[&str] = &["मेरो", "तिम्रो", "हाम्रो", "उसको", "यसको", "उनको", "तपाईंको", "तिनको", "उहाँको"];
const KHAN_NEXT: &[&str] = &[
    "man", "jana", "jane", "gaye", "gayo", "gayau", "gaya", "janxu", "jaanxu",
    "janchu", "janchhu", "jaanchhu", "jaanchu", "janxa", "janchha", "jaanchha", "gayeko",
];
const KI_SUBJ: &[&str] = &["तिमी", "म", "हामी", "ऊ", "उनी", "तपाईं", "उहाँ", "तिमीले", "हामीले", "मैले", "उनीहरू", "तिनीहरू"];
const KI_VERB: &[&str] = &["यो", "छ", "छन्", "हो", "भो", "थियो", "छु", "छौ", "छौं", "छौँ", "एँ", "ला", "हुन्छ", "यौ", "यौं", "यौँ", "छिन्", "ेँ", "ने"];
const VERBISH: &[&str] = &[
    "छु", "छ", "छौं", "छौँ", "छौ", "छन्", "यो", "एँ", "ए", "ये", "यौ", "यौं", "यौँ",
    "एको", "थियो", "हुन्छ", "ेर", "दै", "ने", "ला", "ली", "इन्", "इयो", "ेँ",
    "होस्", "नुस्", "नुभयो", "नुहुन्छ", "काले", "एपछि", "सकेपछि",
];
const PARTICLES: &[&str] = &[
    "र", "तर", "कि", "अनि", "भने", "जब", "अब", "त", "नि", "पनि", "के", "कसरी", "किन",
    "भोलि", "आज", "हिजो", "अहिले", "फेरि", "चाहिँ", "बिना", "लागि", "त्यसैले", "किनभने",
    "किनकि", "जसले", "तैपनि", "अर्थात्", "पछि", "अगाडि", "अघि", "गर्दा", "हुँदा", "भनेर", "यदि",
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
const SANGAI_NOT: &[&str] = &["मा", "देखि", "बाट", "सम्म", "लाई", "भन्दा", "एर", "हरू"];
const PRATI_NOT: &[&str] = &[
    "एक", "दुई", "तीन", "चार", "पाँच", "छ", "सात", "आठ", "नौ", "दस",
    "अन्तिम", "डिजिटल", "नयाँ", "अर्को", "पहिलो", "सक्कल", "छाया",
];
const BHANDA_NOT: &[&str] = &["राम्ररी", "भनेर", "गरेर", "पहिले"];
const MA_JOIN_NOT: &[&str] = &["ले", "लाई", "बाट", "देखि", "सम्म", "होस्", "नुस्", "पछि"];

fn is_ws(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_whitespace())
}

fn is_devl(c: char) -> bool {
    ('\u{0900}'..='\u{0963}').contains(&c) || ('\u{0971}'..='\u{097F}').contains(&c)
}

fn prev_idx(segs: &[Seg], i: usize) -> Option<usize> {
    for j in (0..i).rev() {
        let o = &segs[j].out;
        if o.contains('\n') {
            return None;
        }
        if !is_ws(o) {
            return Some(j);
        }
    }
    None
}

fn next_idx(segs: &[Seg], i: usize) -> Option<usize> {
    for j in (i + 1)..segs.len() {
        let o = &segs[j].out;
        if o.contains('\n') {
            return None;
        }
        if !is_ws(o) {
            return Some(j);
        }
    }
    None
}

fn prev_of(segs: &[Seg], i: usize) -> &str {
    prev_idx(segs, i).map_or("", |j| segs[j].out.as_str())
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

fn is_e_past_verb(t: &str, prev: &str, nx: &str, h: &Hybrid) -> bool {
    let cs: Vec<char> = t.chars().collect();
    if cs.len() < 3 || !t.ends_with('े') || matches!(t, "ले" | "बारे" | "बजे") || t.ends_with("ये") {
        return false;
    }
    if t.ends_with("ने") {
        if t == "जाने" || cs[cs.len() - 3] == '्' {
            return false;
        }
        if t == "भने" {
            return matches!(nx, "" | "।" | "?" | "!" | "," | ";" | "र")
                && !VERBISH.iter().any(|v| prev.ends_with(v));
        }
        if h.lex_freq(t) >= 50 && h.lex_freq(&format!("{}्यो", drop_last_char(t))) < 1 {
            return false;
        }
    }
    h.lex_freq(&format!("{t}ँ")) >= 1
        || (h.lex_freq(&format!("{t}र")) >= 1 && h.lex_freq(&format!("{t}को")) >= 1)
}

pub(crate) fn agree(segs: &mut [Seg], h: &Hybrid) {
    agree_with_disc(segs, h, None, false);
}

pub(crate) fn agree_with_disc(
    segs: &mut [Seg],
    h: &Hybrid,
    init_disc: Option<&'static str>,
    record_disc: bool,
) -> (HashMap<usize, Option<&'static str>>, Option<&'static str>) {
    let mut subj: Option<&'static str> = None;
    let mut disc: Option<&'static str> = init_disc;
    let mut teach = false;
    let mut cond = false;
    let mut last_subj: isize = -9;
    let mut qstack: Vec<(Option<&'static str>, isize, bool, bool)> = Vec::new();
    let mut straight_q = false;
    let mut disc_map: HashMap<usize, Option<&'static str>> = if record_disc {
        HashMap::with_capacity(segs.len())
    } else {
        HashMap::new()
    };

    for i in 0..segs.len() {
        if !segs[i].word {
            let o = segs[i].out.as_str();
            if o.contains('\n') {
                subj = None;
                disc = None;
                teach = false;
                cond = false;
                last_subj = -9;
                qstack.clear();
                straight_q = false;
            } else if o == "\"" {
                if !straight_q {
                    qstack.push((subj, last_subj, teach, cond));
                    subj = None;
                    teach = false;
                    cond = false;
                    last_subj = -9;
                    straight_q = true;
                } else {
                    if let Some((s, ls, te, co)) = qstack.pop() {
                        subj = s;
                        last_subj = ls;
                        teach = te;
                        cond = co;
                    }
                    straight_q = false;
                }
            } else if o == "“" || o == "‘" {
                qstack.push((subj, last_subj, teach, cond));
                subj = None;
                teach = false;
                cond = false;
                last_subj = -9;
            } else if o == "”" || o == "’" {
                if let Some((s, ls, te, co)) = qstack.pop() {
                    subj = s;
                    last_subj = ls;
                    teach = te;
                    cond = co;
                }
            } else if CLAUSE_PUNCT.contains(&o) {
                subj = None;
                teach = false;
                cond = false;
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
                    || h.is_join(&prev)
                    || VERBISH.iter().any(|v| prev.ends_with(v)));
            t = if is_ma { "म".to_string() } else { "मा".to_string() };
            segs[i].out = t.clone();
        }

        let nr = norm_roman(&src_l);
        if (nr == "para" || nr == "paraa") && matches!(t.as_str(), "पर" | "परा" | "पार" | "पारा") {
            if next_word_src_lower(segs, i).as_deref() == Some("ma") {
                t = "पारा".to_string();
                segs[i].out = t.clone();
            }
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
        if COND_MARKERS.contains(&t.as_str()) {
            cond = true;
        }

        let ni = next_idx(segs, i);
        let nx = ni.map_or("", |j| segs[j].out.as_str()).to_string();
        if record_disc {
            disc_map.insert(i, subj.or(disc));
        }

        if t == "र" && subj == Some("1s") && last_subj == (i as isize) - 2 {
            subj = Some("1p");
            disc = Some("1p");
            continue;
        }
        if SUBJ1P.contains(&t.as_str()) {
            if !NOT_SUBJ_NEXT.contains(&nx.as_str()) {
                subj = Some("1p");
                disc = Some("1p");
                last_subj = i as isize;
            }
            continue;
        }
        if SUBJ1S.contains(&t.as_str()) {
            if !NOT_SUBJ_NEXT.contains(&nx.as_str()) {
                if let Some(pi) = prev_idx(segs, i) {
                    if segs[pi].out == "र" {
                        if let Some(p2i) = prev_idx(segs, pi) {
                            let prev2 = segs[p2i].out.as_str();
                            if !prev2.is_empty()
                                && !CLAUSE_BREAK_PUNCT.contains(&prev2)
                                && !PARTICLES.contains(&prev2)
                                && !VERBISH.iter().any(|v| prev2.ends_with(v))
                            {
                                subj = Some("1p");
                                disc = Some("1p");
                                last_subj = i as isize;
                                continue;
                            }
                        }
                    }
                }
                subj = Some("1s");
                disc = Some("1s");
                last_subj = i as isize;
            }
            continue;
        }
        if SUBJ2.contains(&t.as_str()) {
            if !NOT_SUBJ_NEXT.contains(&nx.as_str()) {
                subj = Some("2");
                disc = Some("2");
                last_subj = i as isize;
            }
            continue;
        }
        if t == "हाम्रो" && subj.is_none() {
            let nx2 = ni.and_then(|j| next_idx(segs, j)).map_or("", |j| segs[j].out.as_str());
            if !nx.is_empty() && !NOT_SUBJ_NEXT.contains(&nx.as_str()) && !NOT_SUBJ_NEXT.contains(&nx2) {
                subj = Some("1p");
                disc = Some("1p");
                last_subj = i as isize;
            }
            continue;
        }
        if RESET.contains(&t.as_str()) {
            if !NOT_SUBJ_NEXT.contains(&nx.as_str()) {
                if DEM_RESET.contains(&t.as_str()) {
                    if subj.is_none() {
                        subj = Some("3");
                        last_subj = i as isize;
                    }
                } else {
                    subj = Some("3");
                    disc = Some("3");
                    last_subj = i as isize;
                }
            }
            continue;
        }
        if (t.ends_with("हरू") || t.ends_with("हरु")) && t.chars().count() >= 5 && !HARU_12.contains(&t.as_str()) {
            if !NOT_SUBJ_NEXT.contains(&nx.as_str()) {
                subj = Some("3");
                disc = Some("3");
                last_subj = i as isize;
            }
            continue;
        }
        if subj.is_none()
            && t.chars().count() >= 4
            && t.ends_with("ले")
            && !PARTICLES.contains(&t.as_str())
            && !["काले", "कोले", "नाले", "ैले", "िले", "उले"].iter().any(|s| t.ends_with(s))
            && h.lex_freq(&format!("{t}र")) == 0
            && h.lex_freq(&format!("{t}को")) == 0
        {
            subj = Some("3");
            last_subj = i as isize;
        }

        let eff = subj.or(disc);
        let prev = prev_of(segs, i).to_string();

        if eff == Some("1p") && (t.ends_with("छौ") || t.ends_with("यौ") || t.ends_with("ेनौ")) {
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
        } else if subj == Some("3")
            && t.chars().count() >= 3
            && (t.ends_with("एँ") || t.ends_with("ेँ"))
            && t != "येँ"
            && h.lex_freq(drop_last_char(&t)) >= 1
            && !segs[i].src.to_ascii_lowercase().ends_with(['n', 'm'])
        {
            segs[i].out = drop_last_char(&t).to_string();
        } else if eff == Some("1s") && t.ends_with("ए") && h.lex_freq(&t) >= 3 && h.lex_freq(&format!("{t}ँ")) >= 1 {
            if !CONC_PARTICLES.contains(&nx.as_str())
                && !(t == "भए" && (cond || !CLAUSE_END_PUNCT.contains(&nx.as_str())))
            {
                segs[i].out = format!("{t}ँ");
            }
        } else if (eff == Some("1s") || next_word_src_lower(segs, i).as_deref() == Some("ma"))
            && is_e_past_verb(&t, &prev, &nx, h)
        {
            segs[i].out = format!("{t}ँ");
        } else if eff == Some("1s") && t.chars().count() >= 3 && t.ends_with("थे") {
            segs[i].out = format!("{t}ँ");
        } else if eff == Some("1s") && t.ends_with("ये") {
            let cand = format!("{}एँ", &t[..t.len() - "ये".len()]);
            if h.lex_freq(&cand) >= 20 {
                segs[i].out = cand;
            }
        }

        if qstack.is_empty() {
            let cur_t = segs[i].out.as_str();
            if cur_t.ends_with("छु")
                || cur_t.ends_with("रहेछु")
                || (subj != Some("3") && cur_t.chars().count() >= 3 && (cur_t.ends_with("एँ") || cur_t.ends_with("ेँ")))
            {
                disc = Some("1s");
            } else if ["छौं", "छौँ", "यौं", "यौँ", "ेनौं", "ेनौँ"].iter().any(|s| cur_t.ends_with(s)) {
                disc = Some("1p");
            }
        }

        if t == "की" || t == "कि" {
            let is_ki = KI_VERB.iter().any(|v| prev.ends_with(v))
                || ((prev.is_empty() || CLAUSE_PUNCT.contains(&prev.as_str())) && KI_SUBJ.contains(&nx.as_str()));
            segs[i].out = if is_ki { "कि".to_string() } else { "की".to_string() };
        }
    }
    (disc_map, disc)
}

pub(crate) fn join_tracked(segs: &[Seg], h: &Hybrid) -> (Vec<String>, HashMap<usize, usize>, HashMap<usize, usize>) {
    let mut res: Vec<String> = Vec::with_capacity(segs.len());
    let mut where_map: HashMap<usize, usize> = HashMap::with_capacity(segs.len());
    let mut head_map: HashMap<usize, usize> = HashMap::with_capacity(segs.len());
    for (i, g) in segs.iter().enumerate() {
        let n = res.len();
        let t = g.out.as_str();
        if h.join_hon()
            && g.word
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
            where_map.insert(i, res.len() - 1);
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
            where_map.insert(i, res.len() - 1);
        } else if g.word
            && h.is_join(t)
            && n >= 2
            && is_ws(&res[n - 1])
            && !res[n - 1].contains('\n')
            && res[n - 1].chars().count() == 1
            && res[n - 2].chars().last().map_or(false, is_devl)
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
                || (t == "भन्दा" && (PARTICLES.contains(&prev) || BHANDA_NOT.contains(&prev) || prev.ends_with("एर") || prev.ends_with("नु")))
                || (t == "मा" && (PARTICLES.contains(&prev) || MA_JOIN_NOT.iter().any(|x| prev.ends_with(x))))
                || (t == "सम्म" && (prev == "कहिले" || prev.ends_with("दा") || prev.ends_with("जेल")));
            if block {
                res.push(g.out.clone());
                let idx = res.len() - 1;
                where_map.insert(i, idx);
                head_map.insert(idx, i);
            } else {
                res.pop();
                res.last_mut().unwrap().push_str(t);
                where_map.insert(i, res.len() - 1);
            }
        } else {
            res.push(g.out.clone());
            let idx = res.len() - 1;
            where_map.insert(i, idx);
            head_map.insert(idx, i);
        }
    }
    (res, where_map, head_map)
}

fn join_segs(segs: &[Seg], h: &Hybrid) -> String {
    join_tracked(segs, h).0.concat()
}

pub(crate) fn postprocess(segs: &mut [Seg], h: &Hybrid) -> String {
    agree(segs, h);
    join_segs(segs, h)
}
