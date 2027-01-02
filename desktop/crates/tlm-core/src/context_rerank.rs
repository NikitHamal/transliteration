//! Fast IME-time Nepali contextual homograph/homophone reranker, CTX1 zero-copy binary table,
//! and top-3 spacebar next-word predictor.
//!
//! Mirrors `docs/tlm.js` 1:1 for strict cross-runtime parity.

use crate::lm::{lm_skel, CompactLM};
use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

pub const CTX1_MAGIC: &[u8; 4] = b"CTX1";
pub const CTX1_VERSION: u16 = 1;

const NEXT_WORD_BLOCK_JOIN: &[&str] = &[
    "ले", "लाई", "मा", "बाट", "देखि", "सम्म", "सँग", "सँगै", "भन्दा",
    "हरू", "हरु", "का", "की", "को", "हरूलाई", "हरूमा", "हरूको", "हरूले",
    "हरूका", "हरूबाट", "हरूसँग", "प्रति", "तिर", "मै",
];

const VALID_SINGLE_CHAR_WORDS: &[&str] = &["म", "र", "त", "छ", "ऊ", "न"];

const DEFAULT_STARTERS: &[&str] = &["म", "यो", "आज", "तपाईं", "हामी", "नेपाल", "के", "अहिले"];
const DEFAULT_FALLBACK_NEXT: &[&str] = &["पनि", "छ", "र", "हो", "नै", "त", "यो", "छैन"];

const JANA_MODAL_NEXT: &[&str] = &[
    "पर्छ", "पर्दैन", "पर्‍यो", "पर्यो", "पर्ने", "परेको", "पर्ला", "पर्थ्यो",
    "पाइँदैन", "पाइदैन", "पाइन्छ", "पाइँछ",
    "थाल्यो", "थाले", "थालेको", "थालेका", "थालिन्", "थाल्छ", "थाल्छु",
    "सकिन्छ", "सकिँदैन", "सक्छ", "सक्छु", "सक्ने", "सक्दिन", "सक्दैन", "सकेन", "सकिएन", "सक्ला", "सक्थ्यो",
    "हुँदैन", "हुदैन", "हुन्छ", "हुने",
    "मन", "लाग्यो", "लाग्छ", "लागेको", "लागेका", "लाग्दैन",
    "खोजेको", "खोजेँ", "खोजे", "खोज्दै", "खोज्छ", "खोज्छु",
    "चाहन्छु", "चाहन्छ", "चाहन्छन्", "चाहेको", "चाहन्थेँ",
    "मिल्छ", "मिल्दैन", "तयार",
    "दिनुहोस्", "दिनुस्", "देऊ", "नदिनु", "दिन्छु", "दिएँ", "दिएन",
    "भनेको", "भन्यो", "भनेर", "आटेको", "आँटेको", "लागेकी",
];

const QUANTIFIER_WORDS: &[&str] = &[
    "एक", "दुई", "दुइ", "तीन", "तिन", "चार", "पाँच", "पाच", "छ", "सात", "आठ", "नौ",
    "दस", "दश", "एघार", "बाह्र", "तेह्र", "चौध", "पन्ध्र", "सोह्र", "सत्र", "अठार", "उन्नाइस",
    "बीस", "बिस", "तीस", "तिस", "चालीस", "चालिस", "पचास", "साठी", "सत्तरी", "असी", "नब्बे",
    "सय", "हजार", "लाख", "करोड", "दर्जन",
    "कति", "धेरै", "थोरै", "केही", "केहि", "सबै", "प्रत्येक", "जम्मा", "अरू", "अरु", "अर्को",
    "दुवै", "तिनै", "चारै", "पाँचै", "कयौँ", "कयौं", "अनेक", "सयौँ", "हजारौँ", "कतिपय", "दुइटा",
];

const JANA_VERB_FRAME_LEFT: &[&str] = &[
    "घर", "एयरपोर्ट", "अफिस", "कार्यालय", "स्कुल", "विद्यालय", "कलेज", "बजार", "अस्पताल",
    "काठमाडौँ", "काठमाडौं", "पोखरा", "ललितपुर", "भक्तपुर", "विदेश", "नेपाल", "भारत", "अमेरिका",
    "त्यहाँ", "यहाँ", "कहाँ", "उता", "यता", "बाहिर", "भित्र", "माथि", "तल", "टाढा", "नजिक",
    "गाउँ", "सहर", "मन्दिर", "होटल", "रेस्टुरेन्ट", "सिनेमा", "पार्क", "बैंक", "थाना", "स्टेशन",
    "भोलि", "आज", "अहिले", "छिट्टै", "सँगै", "एक्लै", "फेरि", "चाँडै", "बिहान", "बेलुका",
    "मलाई", "हामीलाई", "तिमीलाई", "तपाईंलाई", "उसलाई", "उनलाई", "घुम्न", "भेट्न", "पढ्न", "काम",
];

const PANI_LEFT_TRIGGERS: &[&str] = &[
    "चिसो", "तातो", "पिउने", "खाने", "शुद्ध", "वर्षा", "बर्सा", "सफा", "फोहोर",
    "गिलास", "बोतल", "धारा", "धारामा", "इनार", "नदी", "खोला", "कुवा", "ट्याङ्की",
    "मनतातो", "उमालेको", "फिल्टर", "मिनरल", "नुहाउने", "झरी", "बर्सात", "खोलाको",
    "नदीको", "धाराको", "इनारको", "वर्षाको", "हल्का", "मीठो", "मिठो", "नुनिलो", "गहिरो",
    "बरफ", "हिउँ", "बर्षा",
];

const PANI_RIGHT_TRIGGERS: &[&str] = &[
    "पर्‍यो", "पर्यो", "पर्छ", "पर्दै", "परिरहेको", "परेन", "पर्दैन", "पर्ने", "परेको",
    "पिउनु", "पिउन", "पिउँछु", "पिएँ", "पिउँदै", "पिएर", "पिउँछ",
    "ल्याउनु", "ल्याऊ", "ल्याइदिनुहोस्", "ल्याइदिनुस्", "ल्याइदेऊ",
    "दिनुहोस्", "दिनुस्", "चाहियो", "चाहिएको", "बग्यो", "बग्छ", "बग्दै",
    "भर्नु", "भरेँ", "सकियो", "चिसो", "तातो", "उमाल्नु", "तताउनु", "खन्याउनु", "छर्कनु",
];

const PANI_GENERAL_SUBJ: &[&str] = &["म", "तिमी", "हामी", "तपाईं", "ऊ", "उनी", "यो", "त्यो", "उनीहरू", "तिनीहरू"];
const DEEN_CONTEXT: &[&str] = &["दुःखी", "दुखी", "दुःख", "हीन", "असहाय", "गरीब", "गरिब", "दयाल", "बन्धु", "नाथ", "दरिद्र"];
const EGG_LEFT: &[&str] = &["कुखुराको", "हाँसको", "उसिनेको", "उसिनेर", "तारेको", "काँचो", "अण्डा", "कुखुरा", "हाँस"];
const EGG_RIGHT: &[&str] = &["पार्नु", "पार्छ", "पार्‍यो", "पारेको", "पार्दै", "उसिन", "उसिन्नु", "तार्नु", "फुट्यो"];
const FLOWER_CONTEXT: &[&str] = &[
    "रातो", "पहेँलो", "पहेलो", "सेतो", "नीलो", "गुलाबी", "गुलाबको", "सयपत्री", "मखमली",
    "कमलको", "बगैँचाको", "बगैंचाको", "सुन्दर", "सुगन्धित", "ताजा", "फुल्छ", "फुल्यो",
    "फुलेको", "फुल्दै", "चढाउनु", "माला", "बगैँचा", "बगैंचा", "पुजा", "पूजा", "थुँगा",
];
const MOON_CONTEXT: &[&str] = &[
    "आकाशमा", "आकाशको", "आकाश", "रातको", "राति", "पूर्णिमाको", "पूर्णिमा", "चम्किलो",
    "तारा", "उदायो", "उदाउँछ", "उदाएको", "किरण", "उज्यालो", "चाँदनी", "गगनमा",
];
const PURA_COMPLETE_LEFT: &[&str] = &[
    "काम", "सपना", "इच्छा", "आशा", "लक्ष्य", "योजना", "वाचा", "कोर्स", "पाठ", "अध्ययन",
    "तयारी", "प्रक्रिया", "जिम्मेवारी", "कर्तव्य", "अवधि", "समय", "जीवन",
];
const PURA_COMPLETE_RIGHT: &[&str] = &[
    "भयो", "भएन", "गर्नु", "गर्छु", "गरेँ", "गर्‍यो", "गर्यो", "हुन्छ", "हुनेछ", "गरेको",
    "गर्न", "गर्दै", "पार्नु", "पारेँ", "दिन", "रात", "वर्ष", "महिना", "हप्ता", "समय", "जीवन",
];
const ARROW_BANK_CONTEXT: &[&str] = &[
    "धनुष", "धनु", "बाण", "कमान", "नदीको", "नदी", "खोलाको", "खोला", "समुद्रको", "गङ्गाको", "बागमतीको",
    "हान्नु", "हान्यो", "हान्दै", "चलाउनु", "चलायो", "लाग्यो", "निशाना",
];
const KI_FEM_NEXT: &[&str] = &[
    "आमा", "दिदी", "बहिनी", "छोरी", "श्रीमती", "पत्नी", "बुहारी", "भाउजू", "भाउजु",
    "काकी", "माइजू", "माइजु", "फुपू", "फुपु", "सानीमा", "ठूलीआमा", "ठुलीआमा", "हजुरआमा",
    "नातिनी", "भतिजी", "भान्जी", "साली", "सासू", "सासु", "नन्द", "प्रेमिका", "केटी",
    "महिला", "नारी", "युवती", "बालिका", "रानी", "राजकुमारी", "देवी", "शिक्षिका", "छात्रा",
    "राम्री", "नराम्री", "सुन्दरी", "प्यारी", "सानी", "ठूली", "ठुली", "काली", "गोरी",
    "जेठी", "माइली", "साइली", "कान्छी", "एक्ली", "थिइन्", "छिन्", "भइन्", "गएकी", "आएकी",
];
const KI_NON_POSS_PREV: &[&str] = &[
    "", "हो", "होइन", "छ", "छैन", "थियो", "भन्यो", "भनेँ", "भन्छन्", "सोध्यो", "थाहा",
    "र", "तर", "अनि", "पनि", "त", "कि", "वा", "अथवा",
];
const KHAN_EXTRA_NEXT: &[&str] = &[
    "जान्छु", "गएँ", "गयौँ", "गयो", "गएको", "आएँ", "आऊ", "आयो", "आउनुहोस्", "बसेँ", "बस्यो",
];
const KHANA_NOUN_LEFT: &[&str] = &[
    "मिठो", "मीठो", "तातो", "चिसो", "बिहानको", "बेलुकाको", "दिउँसोको", "नेपाली", "घरको", "होटलको", "रातिको",
];
const KHANA_NOUN_RIGHT: &[&str] = &[
    "खायो", "खाएँ", "खान्छु", "खाँदै", "खाएर", "खानुहोस्", "खानु", "खान",
    "पकाउनु", "पकाएँ", "पकाउँदै", "पकायो", "पकाउने", "बनाउनु", "तयार", "पाक्यो", "मिठो", "मीठो",
];
const BASNA_AROMA_LEFT: &[&str] = &[
    "मिठो", "मीठो", "राम्रो", "नमिठो", "सुगन्धित", "फूलको", "अत्तरको", "चियाको", "खानाको", "धूपको", "कफीको", "माटोको",
];
const BASNA_AROMA_RIGHT: &[&str] = &["आयो", "आउँछ", "आइरहेको", "आउँदै", "चल्छ", "चल्यो", "फैलियो"];
const SUBJ_1S: &[&str] = &["म", "मैले"];
const SUBJ_2: &[&str] = &["तिमी", "तिमीले"];
const SUBJ_1P: &[&str] = &["हामी", "हामीले", "हामीहरू", "हामीहरूले"];
const SUBJ_3P: &[&str] = &["उनीहरू", "तिनीहरू", "तपाईंहरू", "सबै", "मानिसहरू", "विद्यार्थीहरू", "बच्चाहरू", "नेताहरू", "साथीहरू", "उनी", "उहाँ"];
const KAM_LESS_LEFT: &[&str] = &[
    "पैसा", "बजेट", "समय", "मूल्य", "दाम", "भार", "तौल", "उमेर", "तापक्रम", "संख्या",
    "खर्च", "दूरी", "लम्बाइ", "उचाइ", "शक्ति", "क्षमता", "सम्भावना", "अलि", "एकदम", "धेरै",
];
const KAM_LESS_RIGHT: &[&str] = &[
    "पर्‍यो", "पर्यो", "पर्छ", "भयो", "हुन्छ", "छ", "छैन", "गर्नु", "गर्न", "गरेको", "हुँदै", "मात्र", "मात्रा",
];
const KAAM_WORK_LEFT: &[&str] = &[
    "मेरो", "तिम्रो", "हाम्रो", "तपाईंको", "उसको", "उनको", "अफिसको", "घरको", "नयाँ", "ठूलो", "जरुरी", "सरकारी",
];
const KAAM_WORK_RIGHT: &[&str] = &[
    "सकियो", "बाँकी", "बाकी", "गर्न", "गर्नु", "गर्छु", "गरेँ", "गरे", "गर्दै", "छ", "पाएँ", "खोज्दै",
];
const PAST_3P_PLURAL_PAIRS: &[(&str, &str)] = &[
    ("आए", "आएँ"),
    ("गए", "गएँ"),
    ("खाए", "खाएँ"),
    ("भए", "भएँ"),
    ("बसे", "बसेँ"),
];
const KATA_WHERE_RIGHT: &[&str] = &[
    "जान", "जाने", "गए", "गयो", "गयौ", "गयौं", "गयौँ", "गएँ", "गएको", "गएकी",
    "जान्छु", "जान्छौ", "जान्छ", "जाँदै", "हिँडेको", "हिँड्यौ", "पुग्यौ", "पुग्यो",
    "तिर", "बाट", "पट्टि", "आएको",
];
const KATHA_STORY_CTX: &[&str] = &[
    "सुनाउ", "सुनाऊ", "सुनाउनु", "पढ्न", "पढेँ", "पढ्यो", "लेख्न", "लेख्यो",
    "राम्रो", "रोचक", "लामो", "छोटो", "लोक", "पुस्तक", "किताब", "भन", "भन्नु",
];

const COPULA_SET: &[&str] = &["छ", "छु", "छन्", "छौ", "छौँ", "छौं"];

fn academy_norm(w: &str) -> &str {
    match w {
        "छन" => "छन्",
        "हुन" => "हुन्",
        "छैनन" => "छैनन्",
        "थिएनन" => "थिएनन्",
        "गर्छन" => "गर्छन्",
        "जान्छन" => "जान्छन्",
        "आउँछन" => "आउँछन्",
        "सक्छन" => "सक्छन्",
        "पर्छन" => "पर्छन्",
        "हुन्छन" => "हुन्छन्",
        "बस्छन" => "बस्छन्",
        "खान्छन" => "खान्छन्",
        "हेर्नुहोस" => "हेर्नुहोस्",
        "आउनुहोस" => "आउनुहोस्",
        "गर्नुहोस" => "गर्नुहोस्",
        "दिनुहोस" => "दिनुहोस्",
        "बस्नुहोस" => "बस्नुहोस्",
        "लिनुहोस" => "लिनुहोस्",
        "भन्नुहोस" => "भन्नुहोस्",
        "जानुहोस" => "जानुहोस्",
        "तपाई" => "तपाईं",
        _ => w,
    }
}

fn roman_lookahead_to_dev(tok_lower: &str) -> &'static str {
    match tok_lower {
        "parxa" | "parchha" | "parcha" => "पर्छ",
        "pardaina" => "पर्दैन",
        "paryo" => "पर्‍यो",
        "parne" => "पर्ने",
        "pareko" => "परेको",
        "parla" => "पर्ला",
        "paidaina" | "paaidaina" => "पाइँदैन",
        "painxa" | "painchha" => "पाइन्छ",
        "thalyo" => "थाल्यो",
        "thale" => "थाले",
        "thaleko" => "थालेको",
        "thalin" => "थालिन्",
        "sakinxa" | "sakinchha" | "sakincha" => "सकिन्छ",
        "sakxa" | "sakchha" | "sakcha" => "सक्छ",
        "sakne" => "सक्ने",
        "sakdina" => "सक्दिन",
        "sakena" => "सकेन",
        "sakiena" => "सकिएन",
        "sakla" => "सक्ला",
        "hudaina" | "hundaina" => "हुँदैन",
        "hunxa" | "hunchha" | "huncha" => "हुन्छ",
        "man" | "mann" => "मन",
        "lagyo" => "लाग्यो",
        "lagxa" | "lagchha" => "लाग्छ",
        "lageko" => "लागेको",
        "lageka" => "लागेका",
        "khojeko" => "खोजेको",
        "khoje" => "खोजेँ",
        "khojdai" => "खोज्दै",
        "chahanxu" | "chahanchhu" => "चाहन्छु",
        "chahanxa" | "chahanchha" => "चाहन्छ",
        "milxa" | "milchha" => "मिल्छ",
        "mildaina" => "मिल्दैन",
        "dinuhos" => "दिनुहोस्",
        "dinus" => "दिनुस्",
        "deu" => "देऊ",
        "nadinu" => "नदिनु",
        "tayar" | "tayaar" => "तयार",
        "pardai" => "पर्दै",
        "pariraheko" => "परिरहेको",
        "parena" => "परेन",
        "piunu" => "पिउनु",
        "piun" => "पिउन",
        "piuxu" | "piuchhu" => "पिउँछु",
        "piye" => "पिएँ",
        "lyaunu" => "ल्याउनु",
        "lyau" => "ल्याऊ",
        "chahiyo" => "चाहियो",
        "chahiyeko" => "चाहिएको",
        "bagyo" => "बग्यो",
        "bharnu" => "भर्नु",
        "sakiyo" => "सकियो",
        "khayo" => "खायो",
        "khaye" => "खाएँ",
        "khanxu" | "khanchhu" => "खान्छु",
        "pakaunu" => "पकाउनु",
        "pakaye" => "पकाएँ",
        "janxu" | "janchhu" | "jaanchhu" => "जान्छु",
        "gaye" => "गएँ",
        "gayau" => "गयौँ",
        "gayo" => "गयो",
        "aaye" => "आएँ",
        "aau" => "आऊ",
        "aayo" => "आयो",
        "auxa" | "aauchha" => "आउँछ",
        "aairaheko" => "आइरहेको",
        "dukhi" => "दुःखी",
        "hin" | "heen" => "हीन",
        "fulyo" | "phulyo" => "फुल्यो",
        "fulxa" | "phulchha" => "फुल्छ",
        "mala" => "माला",
        "parnu" => "पार्नु",
        "parxa_egg" => "पार्छ",
        "tara" => "तारा",
        "udayo" => "उदायो",
        "udauxa" => "उदाउँछ",
        "kiran" => "किरण",
        "ujyalo" => "उज्यालो",
        "bhayo" => "भयो",
        "garnu" => "गर्नु",
        "garxu" | "garchhu" => "गर्छु",
        "garyo" => "गर्‍यो",
        "gareko" => "गरेको",
        "hanyo" => "हान्यो",
        "hannu" => "हान्नु",
        "chalaunu" => "चलाउनु",
        "aama" | "ama" => "आमा",
        "didi" => "दिदी",
        "bahini" => "बहिनी",
        "chhori" | "xori" => "छोरी",
        "shrimati" => "श्रीमती",
        "keti" => "केटी",
        "ramri" => "राम्री",
        "sani" => "सानी",
        "chhin" => "छिन्",
        "thiin" => "थिइन्",
        _ => "",
    }
}

fn curated_trigrams(sk2: &str, sk1: &str) -> &'static [(&'static str, f64)] {
    match (sk2, sk1) {
        ("म", "घर") => &[("जान्छु", 12.0), ("गएँ", 10.0), ("आएँ", 8.0)],
        ("म", "पनि") => &[("जान्छु", 12.0), ("आउँछु", 10.0), ("गर्छु", 8.0)],
        ("म", "आज") => &[("घर", 11.0), ("अफिस", 9.0), ("बजार", 8.0)],
        ("म", "भोलि") => &[("जान्छु", 11.0), ("आउँछु", 9.5), ("बिहान", 8.5)],
        ("मलाइ", "चिसो") => &[("पानी", 13.0), ("लाग्यो", 10.0), ("छ", 7.0)],
        ("मलाइ", "तातो") => &[("पानी", 13.0), ("चिया", 10.5), ("खाना", 8.0)],
        ("तपाइं", "कस्तो") => &[("हुनुहुन्छ", 14.0), ("छ", 8.0), ("लाग्यो", 6.0)],
        ("तपाइं", "कहां") => &[("हुनुहुन्छ", 13.0), ("जानुहुन्छ", 10.5), ("बस्नुहुन्छ", 8.5)],
        ("तिमि", "कहां") => &[("छौ", 13.0), ("जान्छौ", 10.5), ("गयौ", 8.5)],
        ("तिमि", "कस्तो") => &[("छौ", 14.0), ("लाग्यो", 8.0), ("छ", 6.0)],
        ("हामि", "भोलि") => &[("जान्छौँ", 12.0), ("भेटौँला", 10.0), ("बिहान", 8.5)],
        ("हामि", "घर") => &[("जान्छौँ", 12.0), ("गयौँ", 10.0), ("आउँछौँ", 8.0)],
        ("भोलि", "एयरपोर्ट") => &[("जान", 13.0), ("पुग्न", 9.5), ("जाने", 8.0)],
        ("एयरपोर्ट", "जान") => &[("पर्छ", 13.0), ("लागेको", 10.0), ("सक्छ", 8.0)],
        ("घर", "जान") => &[("पर्छ", 12.5), ("मन", 11.0), ("लाग्यो", 9.0)],
        ("चिसो", "पानि") => &[("पिउन", 12.0), ("खान", 10.0), ("छ", 8.5)],
        ("तातो", "पानि") => &[("पिउन", 12.0), ("खान", 10.0), ("छ", 8.5)],
        ("दुइ", "जना") => &[("मान्छे", 12.0), ("साथी", 10.5), ("आए", 9.0)],
        ("एक", "जना") => &[("मान्छे", 12.0), ("साथी", 10.5), ("व्यक्ति", 9.0)],
        ("सबै", "जना") => &[("आए", 11.5), ("मिलेर", 10.5), ("खुसी", 8.5)],
        ("खाना", "खान") => &[("मन", 12.0), ("जान्छु", 10.0), ("पर्छ", 9.0)],
        ("काम", "गर्न") => &[("पर्छ", 13.0), ("सकिन्छ", 10.5), ("मन", 9.0)],
        ("काम", "पुरा") => &[("भयो", 13.0), ("गर्न", 10.5), ("गरेँ", 9.0)],
        ("के", "गर्दै") => &[("हुनुहुन्छ", 13.0), ("छौ", 11.0), ("छ", 9.0)],
        ("के", "खबर") => &[("छ", 14.0), ("हो", 9.0), ("सुनाउनुहोस्", 7.5)],
        ("कस्तो", "राम्रो") => &[("छ", 13.0), ("दिन", 10.5), ("लाग्यो", 9.0)],
        ("आज", "पानि") => &[("पर्छ", 12.5), ("पर्‍यो", 11.0), ("पर्दै", 9.5)],
        ("आकासमा", "जुन") => &[("उदायो", 12.0), ("तारा", 10.5), ("लाग्यो", 9.0)],
        ("मेरो", "नाम") => &[("हो", 11.0), ("र", 8.0), ("पनि", 7.0)],
        ("धन्यबाद", "तपाइंलाइ") => &[("धेरै", 11.0), ("पनि", 9.5), ("हजुर", 8.0)],
        _ => &[],
    }
}

fn curated_bigrams(sk1: &str) -> &'static [(&'static str, f64)] {
    match sk1 {
        "चिसो" => &[("पानी", 9.5), ("मौसम", 8.5), ("हावा", 7.5)],
        "तातो" => &[("पानी", 10.0), ("चिया", 9.0), ("खाना", 8.0)],
        "पिउने" => &[("पानी", 11.0), ("गिलास", 7.0), ("चिया", 6.5)],
        "सुद्ध" => &[("पानी", 10.0), ("हावा", 8.0), ("नेपाली", 7.0)],
        "दुइ" => &[("जना", 10.0), ("सय", 8.5), ("हजार", 8.0)],
        "एक" => &[("जना", 9.5), ("दिन", 9.0), ("पटक", 8.5)],
        "तिन" => &[("जना", 9.5), ("दिन", 8.5), ("वटा", 8.0)],
        "कति" => &[("जना", 9.5), ("बजे", 9.0), ("पर्छ", 8.5)],
        "जान" => &[("पर्छ", 10.0), ("लागेको", 9.0), ("सक्छ", 8.5)],
        "गर्न" => &[("पर्छ", 10.0), ("सकिन्छ", 9.0), ("सक्छ", 8.5)],
        "खान" => &[("मन", 9.5), ("पर्छ", 9.0), ("जान्छु", 8.0)],
        "बस्न" => &[("पर्छ", 9.5), ("सकिन्छ", 9.0), ("मन", 8.5)],
        "नमस्ते" => &[("कस्तो", 9.5), ("सञ्चै", 9.0), ("हजुर", 8.0)],
        "कस्तो" => &[("छ", 10.0), ("हुनुहुन्छ", 9.5), ("राम्रो", 8.5)],
        "के" => &[("छ", 10.0), ("हो", 9.5), ("भयो", 8.5)],
        "तपाइं" => &[("कस्तो", 9.5), ("पनि", 8.5), ("आफ्नो", 8.0)],
        "भोलि" => &[("बिहान", 9.5), ("नै", 8.5), ("भेटौँला", 8.0)],
        "रातो" => &[("फूल", 9.5), ("रङ", 8.0), ("टीका", 7.5)],
        "आकासमा" => &[("जून", 9.5), ("तारा", 9.0), ("बादल", 8.5)],
        _ => &[],
    }
}

pub fn is_valid_next_word(w: &str) -> bool {
    if w.is_empty() || NEXT_WORD_BLOCK_JOIN.contains(&w) {
        return false;
    }
    let mut chars = 0usize;
    for c in w.chars() {
        chars += 1;
        let ok = ('\u{0900}'..='\u{0963}').contains(&c)
            || ('\u{0971}'..='\u{097F}').contains(&c)
            || c == '\u{200c}'
            || c == '\u{200d}';
        if !ok {
            return false;
        }
    }
    if chars == 1 && !VALID_SINGLE_CHAR_WORDS.contains(&w) {
        return false;
    }
    if w.ends_with('्') && chars <= 2 {
        return false;
    }
    true
}

fn is_quantifier(tok: &str) -> bool {
    if tok.is_empty() {
        return false;
    }
    if QUANTIFIER_WORDS.contains(&tok) {
        return true;
    }
    if tok.chars().any(|c| c.is_ascii_digit() || ('\u{0966}'..='\u{096F}').contains(&c)) {
        return true;
    }
    let chars = tok.chars().count();
    chars >= 4 && (tok.ends_with("वटा") || tok.ends_with("ओटा") || tok.ends_with("टा"))
}

fn is_verb_frame_left(prev1: &str, left: &[&str]) -> bool {
    if prev1.is_empty() {
        return false;
    }
    if JANA_VERB_FRAME_LEFT.contains(&prev1) {
        return true;
    }
    if prev1.chars().count() >= 3
        && ["तिर", "मा", "बाट", "सम्म", "तर्फ", "अगाडि", "पछाडि", "भित्र", "बाहिर"]
            .iter()
            .any(|s| prev1.ends_with(s))
    {
        return true;
    }
    left.iter().any(|w| JANA_VERB_FRAME_LEFT.contains(w))
}

fn resolve_right_context(right_context: Option<&str>) -> String {
    let Some(raw) = right_context else { return String::new() };
    let Some(tok) = raw.split_whitespace().next() else { return String::new() };
    if tok.is_ascii() {
        roman_lookahead_to_dev(&tok.to_ascii_lowercase()).to_string()
    } else {
        tok.to_string()
    }
}

fn rule_delta(
    cand: &str,
    cand_set: &HashSet<&str>,
    prev1: &str,
    left: &[&str],
    nxt: &str,
) -> f64 {
    let mut delta = 0.0f64;
    let left_has_quant = is_quantifier(prev1);
    let left_verb_frame = is_verb_frame_left(prev1, left);
    let last2 = &left[left.len().saturating_sub(2)..];
    let last3 = &left[left.len().saturating_sub(3)..];

    if cand == "जान" || cand == "जना" {
        if left_has_quant {
            delta += if cand == "जना" { 4.5 } else { -2.5 };
        } else if JANA_MODAL_NEXT.contains(&nxt) {
            delta += if cand == "जान" { 4.5 } else { -3.0 };
        } else if left_verb_frame {
            delta += if cand == "जान" { 3.0 } else { -2.0 };
        }
    }
    if cand == "पानी" || cand == "पनि" {
        let water_left = PANI_LEFT_TRIGGERS.contains(&prev1) || last2.iter().any(|w| PANI_LEFT_TRIGGERS.contains(w));
        let water_right = PANI_RIGHT_TRIGGERS.contains(&nxt);
        if water_left || water_right {
            delta += if cand == "पानी" { 4.5 } else { -2.0 };
        } else if PANI_GENERAL_SUBJ.contains(&prev1) {
            delta += if cand == "पनि" { 1.8 } else { -0.5 };
        }
    }
    if (cand == "दिन" || cand == "दीन")
        && (DEEN_CONTEXT.contains(&prev1) || DEEN_CONTEXT.contains(&nxt) || last2.iter().any(|w| DEEN_CONTEXT.contains(w)))
    {
        delta += if cand == "दीन" { 12.0 } else { -2.0 };
    }
    if cand == "फुल" || cand == "फूल" {
        let egg_ctx = EGG_LEFT.contains(&prev1) || EGG_RIGHT.contains(&nxt) || last2.iter().any(|w| EGG_LEFT.contains(w));
        let flower_ctx = FLOWER_CONTEXT.contains(&prev1) || FLOWER_CONTEXT.contains(&nxt) || last2.iter().any(|w| FLOWER_CONTEXT.contains(w));
        if egg_ctx && !flower_ctx {
            delta += if cand == "फुल" { 4.0 } else { -2.0 };
        } else if flower_ctx && !egg_ctx {
            delta += if cand == "फूल" { 4.0 } else { -2.0 };
        }
    }
    if (cand == "जुन" || cand == "जून")
        && (MOON_CONTEXT.contains(&prev1) || MOON_CONTEXT.contains(&nxt) || last2.iter().any(|w| MOON_CONTEXT.contains(w)))
    {
        delta += if cand == "जून" { 6.5 } else { -2.0 };
    }
    if (cand == "पूरा" || cand == "पुरा")
        && (PURA_COMPLETE_LEFT.contains(&prev1) || PURA_COMPLETE_RIGHT.contains(&nxt) || last2.iter().any(|w| PURA_COMPLETE_LEFT.contains(w)))
    {
        delta += if cand == "पूरा" { 3.5 } else { -1.5 };
    }
    if (cand == "तिर" || cand == "तीर")
        && (ARROW_BANK_CONTEXT.contains(&prev1) || ARROW_BANK_CONTEXT.contains(&nxt) || last3.iter().any(|w| ARROW_BANK_CONTEXT.contains(w)))
    {
        delta += if cand == "तीर" { 5.0 } else { -2.0 };
    }
    if cand == "कि" || cand == "की" {
        if KI_FEM_NEXT.contains(&nxt) && !prev1.is_empty() && !KI_NON_POSS_PREV.contains(&prev1) {
            delta += if cand == "की" { 4.5 } else { -2.0 };
        } else if !nxt.is_empty() && !KI_FEM_NEXT.contains(&nxt) && KI_NON_POSS_PREV.contains(&prev1) && cand == "कि" {
            delta += 1.5;
        }
    }
    if cand == "गर्न" || cand == "गर्ना" {
        if cand == "गर्न" && (JANA_MODAL_NEXT.contains(&nxt) || !prev1.is_empty()) {
            delta += 2.0;
        } else if cand == "गर्ना" {
            delta -= 3.5;
        }
    }
    if cand == "खान" || cand == "खाना" || cand == "खना" {
        if cand == "खना" {
            delta -= 4.5;
        } else if JANA_MODAL_NEXT.contains(&nxt) || KHAN_EXTRA_NEXT.contains(&nxt) {
            delta += if cand == "खान" { 7.5 } else { -2.0 };
        } else if (KHANA_NOUN_LEFT.contains(&prev1) || KHANA_NOUN_RIGHT.contains(&nxt)) && cand == "खाना" {
            delta += 3.0;
        }
    }
    if cand == "बस्न" || cand == "बास्ना" || cand == "बासना" || cand == "वासना" {
        let aroma_ctx = BASNA_AROMA_LEFT.contains(&prev1)
            || BASNA_AROMA_RIGHT.contains(&nxt)
            || last2.iter().any(|w| BASNA_AROMA_LEFT.contains(w));
        if aroma_ctx {
            delta += match cand {
                "बास्ना" => 5.0,
                "बासना" => 3.5,
                _ => -2.0,
            };
        } else if JANA_MODAL_NEXT.contains(&nxt) {
            delta += if cand == "बस्न" { 3.0 } else { -1.5 };
        }
    }
    if (cand == "कता" || cand == "कथा") && cand_set.contains("कता") && cand_set.contains("कथा") {
        let where_right = KATA_WHERE_RIGHT.contains(&nxt);
        let story_ctx = KATHA_STORY_CTX.contains(&prev1)
            || KATHA_STORY_CTX.contains(&nxt)
            || last2.iter().any(|w| KATHA_STORY_CTX.contains(w));
        if where_right && !story_ctx {
            delta += if cand == "कता" { 4.5 } else { -2.0 };
        } else if story_ctx && !where_right {
            delta += if cand == "कथा" { 3.5 } else { -1.5 };
        }
    }
    if cand == "कम" || cand == "काम" {
        let less_left = KAM_LESS_LEFT.contains(&prev1) || last2.iter().any(|w| KAM_LESS_LEFT.contains(w));
        let less_right = KAM_LESS_RIGHT.contains(&nxt);
        let work_left = KAAM_WORK_LEFT.contains(&prev1) || last2.iter().any(|w| KAAM_WORK_LEFT.contains(w));
        let work_right = KAAM_WORK_RIGHT.contains(&nxt);
        if less_left && less_right && !work_left && !work_right {
            delta += if cand == "कम" { 6.5 } else { -3.0 };
        } else if (work_left || work_right) && !(less_left && less_right) {
            delta += if cand == "काम" { 3.0 } else { -1.5 };
        }
    }
    for &(p3, p1) in PAST_3P_PLURAL_PAIRS {
        if (cand == p3 || cand == p1) && cand_set.contains(p3) && cand_set.contains(p1) {
            let mut subj_is_1s = false;
            let mut subj_is_3p = false;
            for &w in left.iter().rev() {
                if SUBJ_1S.contains(&w) {
                    subj_is_1s = true;
                    break;
                }
                if SUBJ_3P.contains(&w)
                    || w == "जना"
                    || w == "मान्छे"
                    || w == "साथी"
                    || (w.chars().count() >= 5 && (w.ends_with("हरू") || w.ends_with("हरु")))
                {
                    subj_is_3p = true;
                    break;
                }
            }
            if subj_is_3p {
                delta += if cand == p3 { 3.5 } else { -2.5 };
            } else if subj_is_1s {
                delta += if cand == p1 { 2.5 } else { -1.5 };
            }
        }
    }
    if COPULA_SET.contains(&cand) {
        let cop_cnt = COPULA_SET.iter().filter(|c| cand_set.contains(*c)).count();
        if cop_cnt >= 2 {
            let mut subj: Option<&str> = None;
            for &w in left.iter().rev() {
                if SUBJ_1S.contains(&w) {
                    subj = Some("1s");
                    break;
                }
                if SUBJ_2.contains(&w) {
                    subj = Some("2");
                    break;
                }
                if SUBJ_1P.contains(&w) {
                    subj = Some("1p");
                    break;
                }
                if SUBJ_3P.contains(&w)
                    || (w.chars().count() >= 5 && (w.ends_with("हरू") || w.ends_with("हरु")))
                {
                    subj = Some("3p");
                    break;
                }
            }
            match (subj, cand) {
                (Some("1s"), "छु") => delta += 1.8,
                (Some("2"), "छौ") => delta += 1.8,
                (Some("1p"), "छौँ" | "छौं") => delta += 1.8,
                (Some("3p"), "छन्") => delta += 1.8,
                _ => {}
            }
        }
    }
    delta
}

/// Fast IME-time contextual reranker over `(word, score)` candidates.
/// Exact no-op when both `left_context` and `right_context` are empty.
pub fn rerank_candidates(
    cands: &[(String, f64)],
    left_context: &[String],
    right_context: Option<&str>,
    roman: Option<&str>,
    lm: Option<&CompactLM>,
    ctx_table: Option<&Ctx1Table>,
) -> Vec<(String, f64)> {
    let left_trimmed: Vec<&str> = left_context
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect();
    let left: &[&str] = if left_trimmed.len() > 4 {
        &left_trimmed[left_trimmed.len() - 4..]
    } else {
        &left_trimmed
    };
    let nxt = resolve_right_context(right_context);
    if cands.len() < 2 || (left.is_empty() && nxt.is_empty()) {
        return cands.to_vec();
    }

    let prev1 = left.last().copied().unwrap_or("");
    let prev2 = if left.len() >= 2 { left[left.len() - 2] } else { "" };
    let roman_l = roman.map(|r| r.to_ascii_lowercase()).unwrap_or_default();

    let mut work: Vec<(String, f64)> = cands.to_vec();
    let top_sc = work[0].1;
    let has_word = |w: &str, list: &[(String, f64)]| list.iter().any(|(x, _)| x == w);

    if (roman_l == "din" || roman_l == "deen") && has_word("दिन", &work) && !has_word("दीन", &work) {
        let last2 = &left[left.len().saturating_sub(2)..];
        if DEEN_CONTEXT.contains(&prev1) || DEEN_CONTEXT.contains(&nxt.as_str()) || last2.iter().any(|w| DEEN_CONTEXT.contains(w)) {
            work.push(("दीन".to_string(), top_sc - 9.5));
        }
    } else if (roman_l == "basna" || roman_l == "baasna")
        && has_word("बस्न", &work)
        && !has_word("बास्ना", &work)
        && (BASNA_AROMA_LEFT.contains(&prev1) || BASNA_AROMA_RIGHT.contains(&nxt.as_str()))
    {
        work.push(("बास्ना".to_string(), top_sc - 2.5));
    }

    let cand_set: HashSet<&str> = work.iter().map(|(w, _)| w.as_str()).collect();
    let mut tri_boost: HashMap<String, f64> = HashMap::new();
    if !prev2.is_empty() && !prev1.is_empty() {
        let sk2 = lm_skel(prev2);
        let sk1 = lm_skel(prev1);
        for &(w, _) in curated_trigrams(&sk2, &sk1) {
            tri_boost.insert(w.to_string(), 0.85);
        }
        if let Some(tbl) = ctx_table {
            for (w, q) in tbl.lookup_trigram(prev2, prev1) {
                let b = 0.75 * (q as f64 / 65535.0);
                let e = tri_boost.entry(w.to_string()).or_insert(0.0);
                if b > *e {
                    *e = b;
                }
            }
        }
    }

    let mut scored: Vec<(f64, usize, String)> = Vec::with_capacity(work.len());
    for (idx, (w, sc)) in work.iter().enumerate() {
        let mut adj = *sc + rule_delta(w, &cand_set, prev1, left, &nxt);
        if let Some(&b) = tri_boost.get(w) {
            adj += b;
        }
        if let Some(lm_ref) = lm {
            if !prev1.is_empty() {
                adj += 0.35 * lm_ref.lp(Some(prev1), w, 0.85);
            }
            if !nxt.is_empty() {
                adj += 0.30 * lm_ref.lp(Some(w), &nxt, 0.85);
            }
        }
        if (roman_l == "kti" && w == "केटी") || (roman_l == "kta" && w == "केटा") {
            adj += 2.5;
        }
        scored.push((adj, idx, w.clone()));
    }
    scored.sort_by(|a, b| {
        b.0.partial_cmp(&a.0)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.1.cmp(&b.1))
    });
    scored.into_iter().map(|(sc, _, w)| (w, sc)).collect()
}

// -----------------------------------------------------------------------------
// CTX1: Zero-copy / mmap-friendly binary context table (TLX2-ready)
// -----------------------------------------------------------------------------

pub type TrigramNextMap = HashMap<(String, String), Vec<(String, f64)>>;
type Ctx1KeyRecords = Vec<(Vec<u8>, Vec<(u32, u16)>)>;

pub fn serialize_ctx1(
    unigram_next: &HashMap<String, Vec<(String, f64)>>,
    trigram_next: Option<&TrigramNextMap>,
    max_per_key: usize,
) -> Vec<u8> {
    let mut vocab_id: HashMap<String, u32> = HashMap::new();
    let mut vocab_list: Vec<String> = Vec::new();
    let mut intern = |w: &str| -> u32 {
        if let Some(&id) = vocab_id.get(w) {
            return id;
        }
        let id = vocab_list.len() as u32;
        vocab_id.insert(w.to_string(), id);
        vocab_list.push(w.to_string());
        id
    };

    let mut uni_items: Ctx1KeyRecords = Vec::new();
    for (k, vals) in unigram_next {
        if k.is_empty() || vals.is_empty() {
            continue;
        }
        let mut top = vals.clone();
        top.sort_by(|a, b| {
            b.1.partial_cmp(&a.1)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.0.cmp(&b.0))
        });
        top.truncate(max_per_key);
        let mx = top.iter().map(|x| x.1).fold(0.0f64, f64::max);
        let scale = if mx > 0.0 { 65535.0 / mx } else { 1.0 };
        let recs: Vec<(u32, u16)> = top
            .iter()
            .map(|(w, v)| (intern(w), (v * scale).round().clamp(1.0, 65535.0) as u16))
            .collect();
        uni_items.push((k.as_bytes().to_vec(), recs));
    }
    uni_items.sort_by(|a, b| a.0.cmp(&b.0));

    let mut bi_items: Ctx1KeyRecords = Vec::new();
    if let Some(tri) = trigram_next {
        for ((k2, k1), vals) in tri {
            if k2.is_empty() || k1.is_empty() || vals.is_empty() {
                continue;
            }
            let mut top = vals.clone();
            top.sort_by(|a, b| {
                b.1.partial_cmp(&a.1)
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then_with(|| a.0.cmp(&b.0))
            });
            top.truncate(max_per_key);
            let mx = top.iter().map(|x| x.1).fold(0.0f64, f64::max);
            let scale = if mx > 0.0 { 65535.0 / mx } else { 1.0 };
            let recs: Vec<(u32, u16)> = top
                .iter()
                .map(|(w, v)| (intern(w), (v * scale).round().clamp(1.0, 65535.0) as u16))
                .collect();
            bi_items.push((format!("{k2}\t{k1}").into_bytes(), recs));
        }
    }
    bi_items.sort_by(|a, b| a.0.cmp(&b.0));

    let mut pool: Vec<u8> = Vec::new();
    let mut push_pool = |bytes: &[u8]| -> (u32, u16) {
        let off = pool.len() as u32;
        pool.extend_from_slice(bytes);
        (off, bytes.len() as u16)
    };
    let vocab_spans: Vec<(u32, u16)> = vocab_list.iter().map(|w| push_pool(w.as_bytes())).collect();
    let uni_key_spans: Vec<(u32, u16)> = uni_items.iter().map(|(kb, _)| push_pool(kb)).collect();
    let bi_key_spans: Vec<(u32, u16)> = bi_items.iter().map(|(kb, _)| push_pool(kb)).collect();

    let mut recs_buf: Vec<u8> = Vec::new();
    let mut uni_rec_spans: Vec<(u32, u8)> = Vec::with_capacity(uni_items.len());
    for (_, recs) in &uni_items {
        let off = recs_buf.len() as u32;
        for &(wid, q) in recs {
            recs_buf.extend_from_slice(&wid.to_le_bytes());
            recs_buf.extend_from_slice(&q.to_le_bytes());
        }
        uni_rec_spans.push((off, recs.len() as u8));
    }
    let mut bi_rec_spans: Vec<(u32, u8)> = Vec::with_capacity(bi_items.len());
    for (_, recs) in &bi_items {
        let off = recs_buf.len() as u32;
        for &(wid, q) in recs {
            recs_buf.extend_from_slice(&wid.to_le_bytes());
            recs_buf.extend_from_slice(&q.to_le_bytes());
        }
        bi_rec_spans.push((off, recs.len() as u8));
    }

    let vocab_off = 40u32;
    let uni_off = vocab_off + (vocab_spans.len() as u32) * 6;
    let bi_off = uni_off + (uni_items.len() as u32) * 12;
    let recs_off = bi_off + (bi_items.len() as u32) * 12;
    let pool_off = recs_off + recs_buf.len() as u32;

    let mut out: Vec<u8> = Vec::with_capacity(pool_off as usize + pool.len());
    out.extend_from_slice(CTX1_MAGIC);
    out.extend_from_slice(&CTX1_VERSION.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&(vocab_spans.len() as u32).to_le_bytes());
    out.extend_from_slice(&(uni_items.len() as u32).to_le_bytes());
    out.extend_from_slice(&(bi_items.len() as u32).to_le_bytes());
    out.extend_from_slice(&vocab_off.to_le_bytes());
    out.extend_from_slice(&uni_off.to_le_bytes());
    out.extend_from_slice(&bi_off.to_le_bytes());
    out.extend_from_slice(&recs_off.to_le_bytes());
    out.extend_from_slice(&pool_off.to_le_bytes());

    for (off, ln) in vocab_spans {
        out.extend_from_slice(&off.to_le_bytes());
        out.extend_from_slice(&ln.to_le_bytes());
    }
    for ((koff, kln), (roff, rcnt)) in uni_key_spans.into_iter().zip(uni_rec_spans) {
        out.extend_from_slice(&koff.to_le_bytes());
        out.extend_from_slice(&kln.to_le_bytes());
        out.extend_from_slice(&roff.to_le_bytes());
        out.push(rcnt);
        out.push(0);
    }
    for ((koff, kln), (roff, rcnt)) in bi_key_spans.into_iter().zip(bi_rec_spans) {
        out.extend_from_slice(&koff.to_le_bytes());
        out.extend_from_slice(&kln.to_le_bytes());
        out.extend_from_slice(&roff.to_le_bytes());
        out.push(rcnt);
        out.push(0);
    }
    out.extend_from_slice(&recs_buf);
    out.extend_from_slice(&pool);
    out
}

/// Zero-copy reader for `CTX1` binary context tables (mmap / TLX2-ready).
#[derive(Clone)]
pub struct Ctx1Table {
    buf: Vec<u8>,
    n_vocab: usize,
    n_uni: usize,
    n_bi: usize,
    vocab_off: usize,
    uni_off: usize,
    bi_off: usize,
    recs_off: usize,
    pool_off: usize,
}

impl Ctx1Table {
    pub fn from_bytes(buf: Vec<u8>) -> Result<Self, String> {
        if buf.len() < 40 || &buf[0..4] != CTX1_MAGIC {
            return Err("Invalid CTX1 magic".into());
        }
        let u16_at = |o: usize| u16::from_le_bytes([buf[o], buf[o + 1]]);
        let u32_at = |o: usize| u32::from_le_bytes([buf[o], buf[o + 1], buf[o + 2], buf[o + 3]]) as usize;
        let ver = u16_at(4);
        if ver != CTX1_VERSION {
            return Err(format!("Unsupported CTX1 version: {ver}"));
        }
        let n_vocab = u32_at(8);
        let n_uni = u32_at(12);
        let n_bi = u32_at(16);
        let vocab_off = u32_at(20);
        let uni_off = u32_at(24);
        let bi_off = u32_at(28);
        let recs_off = u32_at(32);
        let pool_off = u32_at(36);
        if !(40 <= vocab_off
            && vocab_off <= uni_off
            && uni_off <= bi_off
            && bi_off <= recs_off
            && recs_off <= pool_off
            && pool_off <= buf.len())
        {
            return Err("Corrupt CTX1 section offsets".into());
        }
        Ok(Self {
            buf,
            n_vocab,
            n_uni,
            n_bi,
            vocab_off,
            uni_off,
            bi_off,
            recs_off,
            pool_off,
        })
    }

    #[inline]
    fn u16_at(&self, o: usize) -> u16 {
        u16::from_le_bytes([self.buf[o], self.buf[o + 1]])
    }

    #[inline]
    fn u32_at(&self, o: usize) -> usize {
        u32::from_le_bytes([self.buf[o], self.buf[o + 1], self.buf[o + 2], self.buf[o + 3]]) as usize
    }

    fn vocab_word(&self, wid: usize) -> &str {
        if wid >= self.n_vocab {
            return "";
        }
        let base = self.vocab_off + wid * 6;
        let off = self.u32_at(base);
        let ln = self.u16_at(base + 4) as usize;
        let start = self.pool_off + off;
        std::str::from_utf8(&self.buf[start..start + ln]).unwrap_or("")
    }

    fn bsearch(&self, table_off: usize, count: usize, key_bytes: &[u8]) -> Vec<(&str, u16)> {
        if count == 0 {
            return Vec::new();
        }
        let (mut lo, mut hi) = (0usize, count);
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            let base = table_off + mid * 12;
            let koff = self.u32_at(base);
            let kln = self.u16_at(base + 4) as usize;
            let start = self.pool_off + koff;
            let mid_key = &self.buf[start..start + kln];
            match mid_key.cmp(key_bytes) {
                std::cmp::Ordering::Equal => {
                    let roff = self.u32_at(base + 6);
                    let rcnt = self.buf[base + 10] as usize;
                    let mut out = Vec::with_capacity(rcnt);
                    for i in 0..rcnt {
                        let rb = self.recs_off + roff + i * 6;
                        let wid = self.u32_at(rb);
                        let q = self.u16_at(rb + 4);
                        out.push((self.vocab_word(wid), q));
                    }
                    return out;
                }
                std::cmp::Ordering::Less => lo = mid + 1,
                std::cmp::Ordering::Greater => hi = mid,
            }
        }
        Vec::new()
    }

    pub fn lookup_bigram(&self, prev1: &str) -> Vec<(&str, u16)> {
        if prev1.is_empty() || self.n_uni == 0 {
            return Vec::new();
        }
        let sk = lm_skel(prev1);
        self.bsearch(self.uni_off, self.n_uni, sk.as_bytes())
    }

    pub fn lookup_trigram(&self, prev2: &str, prev1: &str) -> Vec<(&str, u16)> {
        if prev2.is_empty() || prev1.is_empty() || self.n_bi == 0 {
            return Vec::new();
        }
        let key = format!("{}\t{}", lm_skel(prev2), lm_skel(prev1));
        self.bsearch(self.bi_off, self.n_bi, key.as_bytes())
    }
}

// -----------------------------------------------------------------------------
// Top-3 Spacebar Next-Word Predictor
// -----------------------------------------------------------------------------

pub struct NextWordPredictor {
    skel_surface: HashMap<String, String>,
    bigram_cache: Mutex<HashMap<String, Vec<(String, f64)>>>,
}

impl NextWordPredictor {
    pub fn from_lex_iter<'a>(iter: impl Iterator<Item = (&'a str, u32)>) -> Self {
        let mut best: HashMap<String, (String, u64)> = HashMap::with_capacity(32_768);
        for (raw_w, freq) in iter {
            let w = academy_norm(raw_w);
            if !is_valid_next_word(w) {
                continue;
            }
            let sk = lm_skel(w);
            let eff_freq = freq as u64 + u64::from(w != raw_w);
            match best.get_mut(&sk) {
                Some((cur_w, cur_f)) => {
                    if eff_freq > *cur_f || (eff_freq == *cur_f && w < cur_w.as_str()) {
                        *cur_w = w.to_string();
                        *cur_f = eff_freq;
                    }
                }
                None => {
                    best.insert(sk, (w.to_string(), eff_freq));
                }
            }
        }
        let skel_surface = best.into_iter().map(|(k, (w, _))| (k, w)).collect();
        Self {
            skel_surface,
            bigram_cache: Mutex::new(HashMap::new()),
        }
    }

    fn lm_bigrams_for_skel(&self, lm: &CompactLM, prev_sk: &str) -> Vec<(String, f64)> {
        if let Some(hit) = self.bigram_cache.lock().unwrap().get(prev_sk) {
            return hit.clone();
        }
        let mut out: Vec<(String, f64)> = Vec::new();
        let items = lm.bigrams_for(prev_sk);
        if !items.is_empty() {
            let mut seen: HashSet<String> = HashSet::new();
            for (nsk, cnt) in items {
                let surf = self.skel_surface.get(nsk).cloned().or_else(|| {
                    let cand = academy_norm(nsk);
                    if is_valid_next_word(cand) {
                        Some(cand.to_string())
                    } else {
                        None
                    }
                });
                if let Some(s) = surf {
                    if is_valid_next_word(&s) && seen.insert(s.clone()) {
                        out.push((s, (cnt + 1.0).ln()));
                        if out.len() >= 12 {
                            break;
                        }
                    }
                }
            }
        }
        let mut cache = self.bigram_cache.lock().unwrap();
        if cache.len() > 16_384 {
            cache.clear();
        }
        cache.insert(prev_sk.to_string(), out.clone());
        out
    }

    pub fn predict_next<S: AsRef<str>>(
        &self,
        left_context: &[S],
        limit: usize,
        lm: Option<&CompactLM>,
        ctx_table: Option<&Ctx1Table>,
    ) -> Vec<String> {
        let k = limit.max(1);
        let left: Vec<&str> = left_context
            .iter()
            .map(|s| s.as_ref().trim())
            .filter(|s| !s.is_empty())
            .collect();
        if left.is_empty() {
            return DEFAULT_STARTERS.iter().take(k).map(|s| (*s).to_string()).collect();
        }

        let prev1 = left[left.len() - 1];
        let prev2 = if left.len() >= 2 { left[left.len() - 2] } else { "" };
        let sk1 = lm_skel(prev1);
        let sk2 = if !prev2.is_empty() { lm_skel(prev2) } else { String::new() };

        let mut scores: HashMap<String, f64> = HashMap::new();
        let mut add_cand = |raw_w: &str, sc: f64| {
            let w = academy_norm(raw_w);
            if !is_valid_next_word(w) || w == prev1 {
                return;
            }
            *scores.entry(w.to_string()).or_insert(0.0) += sc;
        };

        if !sk2.is_empty() {
            for &(w, sc) in curated_trigrams(&sk2, &sk1) {
                add_cand(w, 3.0 * sc);
            }
            if let Some(tbl) = ctx_table {
                for (w, q) in tbl.lookup_trigram(prev2, prev1) {
                    add_cand(w, 25.0 * (q as f64 / 65535.0));
                }
            }
        }

        for &(w, sc) in curated_bigrams(&sk1) {
            add_cand(w, 2.0 * sc);
        }

        if let Some(tbl) = ctx_table {
            for (w, q) in tbl.lookup_bigram(prev1) {
                add_cand(w, 12.0 * (q as f64 / 65535.0));
            }
        } else if let Some(lm_ref) = lm {
            for (w, sc) in self.lm_bigrams_for_skel(lm_ref, &sk1) {
                add_cand(&w, sc);
            }
        }

        let mut ranked: Vec<(String, f64)> = scores.into_iter().collect();
        ranked.sort_by(|a, b| {
            b.1.partial_cmp(&a.1)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.0.cmp(&b.0))
        });
        let mut out: Vec<String> = ranked.into_iter().take(k).map(|(w, _)| w).collect();
        if out.len() < k {
            for &fb in DEFAULT_FALLBACK_NEXT {
                if fb != prev1 && !out.iter().any(|x| x == fb) {
                    out.push(fb.to_string());
                    if out.len() >= k {
                        break;
                    }
                }
            }
        }
        out
    }
}
