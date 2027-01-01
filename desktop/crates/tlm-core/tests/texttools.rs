//! Writing tools must match the reference engine (and the web, extension, npm and Android ports) byte for byte.
#[cfg(feature = "bundled")]
use std::sync::Arc;
use tlm_core::{CompactLM, TextTools};
#[cfg(feature = "bundled")]
use tlm_core::{Engine, Lex};

#[cfg(feature = "bundled")]
#[test]
fn shared_vectors() {
    let raw = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/texttools_vectors.json")).unwrap();
    check(&TextTools::bundled(), &raw, 200);
    // a larger set from scripts/texttools_vectors.py can be checked with TLM_TEXTTOOLS_VECTORS=<file>
    if let Ok(p) = std::env::var("TLM_TEXTTOOLS_VECTORS") {
        check(&TextTools::bundled(), &std::fs::read_to_string(p).unwrap(), 1);
    }
}

#[cfg(feature = "bundled")]
#[test]
fn shared_lex_matches_texttools_new_on_all_vectors() {
    let raw = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/texttools_vectors.json")).unwrap();
    let engine = Engine::bundled();
    let tools = TextTools::from_lex(engine.lex()).expect("from_lex should succeed");
    check(&tools, &raw, 200);
}

#[cfg(feature = "bundled")]
#[test]
fn shared_lex_reuses_arc_and_releases_on_drop() {
    let data_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data");
    let engine = Engine::load_dir(&data_dir).expect("load_dir should succeed");
    let lex = engine.lex();
    let weak = Arc::downgrade(&lex);
    let tools = TextTools::from_lex(Arc::clone(&lex)).expect("from_lex should succeed");

    assert_eq!(tools.fix("नेपाल को राजधानी काठमाडौं हो |"), "नेपालको राजधानी काठमाडौं हो।");
    assert_eq!(tools.formal("तिमी कहाँ जान्छौ?"), "तपाईं कहाँ जानुहुन्छ?");
    assert_eq!(tools.formal("हामी भोलि जान्छौं।"), "हामी भोलि जान्छौं।");

    // Engine constructed via load_dir_with_lex shares the exact same Arc<Lex>
    let engine2 = Engine::load_dir_with_lex(&data_dir, Arc::clone(&lex)).expect("load_dir_with_lex should succeed");
    assert!(Arc::ptr_eq(&lex, &engine2.lex()));
    assert_eq!(engine.best("namaste"), engine2.best("namaste"));

    drop(engine);
    drop(engine2);
    drop(tools);
    drop(lex);
    assert!(weak.upgrade().is_none(), "all Arc<Lex> references should be released");

    // Verify Lex::parse + from_lex matches TextTools::new on tie-breaking and frequency lookups
    let sample = "कखगघ\t50\nकखगघ्\t500\nपढ्छन\t5\nपढ्छन्\t500\n";
    let from_tsv = TextTools::new(sample).unwrap();
    let from_lex = TextTools::from_lex(Arc::new(Lex::parse(sample))).unwrap();
    assert_eq!(from_tsv.fix("पढ्छन"), from_lex.fix("पढ्छन"));
}

fn parse_vector_cases(raw: &str) -> Vec<(String, String, String)> {
    let mut out = Vec::new();
    for case in raw.split("\n  {").skip(1) {
        let field = |k: &str| -> String {
            let start = case.find(&format!("\"{k}\": \"")).unwrap() + k.len() + 5;
            let mut s = String::new();
            let mut esc = false;
            for c in case[start..].chars() {
                if esc {
                    s.push(match c {
                        'n' => '\n',
                        't' => '\t',
                        x => x,
                    });
                    esc = false;
                    continue;
                }
                match c {
                    '\\' => esc = true,
                    '"' => break,
                    x => s.push(x),
                }
            }
            s
        };
        out.push((field("tool"), field("in"), field("out")));
    }
    out
}

#[cfg(feature = "bundled")]
fn check(tools: &TextTools, raw: &str, min: usize) {
    let cases = parse_vector_cases(raw);
    let n = cases.len();
    let mut bad = Vec::new();
    for (tool, input, want) in cases {
        let got = tools.run(&tool, &input).unwrap();
        if got != want {
            bad.push(format!("{tool}: {input}\n  want {want}\n  got  {got}"));
        }
    }
    assert!(n >= min, "read {n} cases");
    eprintln!("{n} cases checked");
    assert!(
        bad.is_empty(),
        "{} of {n} differ:\n{}",
        bad.len(),
        bad.iter().take(5).cloned().collect::<Vec<_>>().join("\n")
    );
}

#[cfg(feature = "bundled")]
#[test]
fn examples() {
    let t = TextTools::bundled();
    assert_eq!(t.fix("नेपाल को राजधानी काठमाडौं हो |"), "नेपालको राजधानी काठमाडौं हो।");
    assert_eq!(t.formal("तिमी कहाँ जान्छौ?"), "तपाईं कहाँ जानुहुन्छ?");
    assert_eq!(t.formal("हामी भोलि जान्छौं।"), "हामी भोलि जान्छौं।");
}

const BYAKARAN_LEX: &str = "\
गर्नु\t5000
जानु\t5000
खानु\t5000
आउनु\t5000
भन्नु\t5000
पढ्नु\t5000
लेख्नु\t5000
बस्नु\t5000
हेर्नु\t5000
बुझ्नु\t5000
दिनु\t5000
लिनु\t5000
बनाउनु\t5000
चलाउनु\t5000
सक्नु\t5000
हुनु\t5000
पर्नु\t5000
लाग्नु\t5000
राख्नु\t5000
बोल्नु\t5000
नेपाली\t5000
नेपालि\t2
पढ्छन्\t500
पढ्छन\t5
आफु\t100
प्रसंग\t100
";

#[test]
fn contextual_byakaran_agreement_and_guardrails() {
    let tt = TextTools::new(BYAKARAN_LEX).unwrap();

    // Pre-join कि / की disambiguation
    assert_eq!(tt.fix("उसले भन्यो की ऊ आउँछ।"), "उसले भन्यो कि ऊ आउँछ।");
    assert_eq!(tt.fix("तिमी आउँछौ की आउँदैनौ?"), "तिमी आउँछौ कि आउँदैनौ?");
    assert_eq!(tt.fix("राम कि बहिनी आयो।"), "रामकी बहिनी आयो।");

    // Genitive & possessive agreement
    assert_eq!(tt.fix("मेरो आमा घरमा हुनुहुन्छ।"), "मेरी आमा घरमा हुनुहुन्छ।");
    assert_eq!(tt.fix("रामको आमा आयो।"), "रामकी आमा आयो।");
    assert_eq!(tt.fix("रामको छोरीलाई किताब देऊ।"), "रामकी छोरीलाई किताब देऊ।");
    assert_eq!(tt.fix("मेरो साथीहरू आए।"), "मेरा साथीहरू आए।");
    assert_eq!(tt.fix("उहाँको विचारहरू राम्रा छन्।"), "उहाँका विचारहरू राम्रा छन्।");

    // Institutional & participle guardrails
    assert_eq!(tt.fix("नेपालको आमा समूह सक्रिय छ।"), "नेपालको आमा समूह सक्रिय छ।");
    assert_eq!(tt.fix("उसले बनाएको आमा प्रतिमा सुन्दर छ।"), "उसले बनाएको आमा प्रतिमा सुन्दर छ।");

    // Intra-clause subject-verb agreement
    assert_eq!(tt.fix("म घर जान्छ।"), "म घर जान्छु।");
    assert_eq!(tt.fix("मैले खाना खायो।"), "मैले खाना खाएँ।");
    assert_eq!(tt.fix("हामी घर जान्छौ।"), "हामी घर जान्छौं।");
    assert_eq!(tt.fix("म र राम बजार जान्छौ।"), "म र राम बजार जान्छौं।");
    assert_eq!(tt.fix("राम र म बजार जान्छौ।"), "राम र म बजार जान्छौं।");
    assert_eq!(tt.fix("तिमी र म बजार जान्छौ।"), "तिमी र म बजार जान्छौं।");
    assert_eq!(tt.fix("तिमी कहाँ जान्छु?"), "तिमी कहाँ जान्छौ?");
    assert_eq!(tt.fix("तँ के गर्छौ?"), "तँ के गर्छस्?");
    assert_eq!(tt.fix("तपाईं कहाँ जान्छौ?"), "तपाईं कहाँ जानुहुन्छ?");
    assert_eq!(tt.fix("ऊ घर जान्छन्।"), "ऊ घर जान्छ।");
    assert_eq!(tt.fix("उनी घर जान्छ।"), "उनी घर जान्छन्।");
    assert_eq!(tt.fix("उहाँ घर जान्छ।"), "उहाँ घर जानुहुन्छ।");
    assert_eq!(tt.fix("उहाँले काम गर्यो।"), "उहाँले काम गर्नुभयो।");

    // Negative guardrails
    let clean = [
        "मैले भनेको कुरा ठीक छ।",
        "हामीले बनाएको घर ठूलो छ।",
        "मैले भनें \"ऊ आउँछ\"।",
        "तिमी र ऊ बजार जान्छौ।",
        "यदि म गए भने खबर गर्छु।",
        "म त्यहाँ भए राम्रो हुन्थ्यो।",
        "उहाँले काम गर्नुभएको छ।",
        "तपाईंले पुस्तक लेख्नुभएको छ।",
        "मलाई चिया मन पर्छ।",
        "उहाँको घर ठूलो छ।",
        "उनी डाक्टर छिन्।",
        "उनले काम गरिसकेकी छिन्।",
    ];
    for s in clean {
        assert_eq!(tt.fix(s), s, "unexpected edit on clean sentence: {s}");
    }
}

#[test]
fn shared_byakaran_vectors_match_in_rust() {
    let raw = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/texttools_vectors.json")).unwrap();
    let cases = parse_vector_cases(&raw);
    let sum_idx = cases.iter().position(|(t, _, _)| t == "summary").expect("summary case present");
    let byakaran = &cases[sum_idx + 1..];
    assert!(byakaran.len() >= 30, "expected >= 30 Byakaran vectors, got {}", byakaran.len());
    let tt = TextTools::new(BYAKARAN_LEX).unwrap();
    for (tool, input, want) in byakaran {
        assert_eq!(tool, "fix");
        assert_eq!(tt.fix(input), *want, "mismatch on: {input}");
    }
}

#[test]
fn synthetic_lm_contextual_override_and_unigram_fallback() {
    let lex = "शन्तान\t1\nसन्तान\t600\nसंतान\t400\nअसली\t500\nप्रेम\t500\n";

    // Unigram fallback selects highest-frequency fixkey spelling (सन्तान)
    let unigram = TextTools::new(lex).unwrap();
    assert_eq!(unigram.fix("असली शन्तान प्रेम"), "असली सन्तान प्रेम");

    // Synthetic CompactLM strongly preferring (असलि -> सनतान -> प्रेम) overrides to संतान
    let lm_tsv = "\
#H\t10000\t4000\t0.75
#U
असलि\t200\t20\t20
सन्तान\t300\t30\t30
सनतान\t300\t30\t30
प्रेम\t300\t30\t30
#B
असलि\tसनतान\t190
सनतान\tप्रेम\t280
";
    let lm = CompactLM::parse(lm_tsv);
    let contextual = TextTools::new(lex).unwrap().with_lm(lm);
    assert_eq!(contextual.fix("असली शन्तान प्रेम"), "असली संतान प्रेम");
}

