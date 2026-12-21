//! Writing tools must match the reference engine (and the web, extension, npm and Android ports) byte for byte.
use std::sync::Arc;
use tlm_core::{Engine, Lex, TextTools};

#[test]
fn shared_vectors() {
    let raw = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/texttools_vectors.json")).unwrap();
    check(&TextTools::bundled(), &raw, 200);
    // a larger set from scripts/texttools_vectors.py can be checked with TLM_TEXTTOOLS_VECTORS=<file>
    if let Ok(p) = std::env::var("TLM_TEXTTOOLS_VECTORS") {
        check(&TextTools::bundled(), &std::fs::read_to_string(p).unwrap(), 1);
    }
}

#[test]
fn shared_lex_matches_texttools_new_on_all_vectors() {
    let raw = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/texttools_vectors.json")).unwrap();
    let engine = Engine::bundled();
    let tools = TextTools::from_lex(engine.lex()).expect("from_lex should succeed");
    check(&tools, &raw, 200);
}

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

fn check(tools: &TextTools, raw: &str, min: usize) {
    let mut n = 0;
    let mut bad = Vec::new();
    // the vector file is a flat list of {"tool", "in", "out"} objects; reuse the engine's own reader through run()
    for case in raw.split("\n  {").skip(1) {
        let field = |k: &str| -> String {
            let start = case.find(&format!("\"{k}\": \"")).unwrap() + k.len() + 5;
            let mut out = String::new();
            let mut esc = false;
            for c in case[start..].chars() {
                if esc { out.push(match c { 'n' => '\n', 't' => '\t', x => x }); esc = false; continue; }
                match c { '\\' => esc = true, '"' => break, x => out.push(x) }
            }
            out
        };
        let (tool, input, want) = (field("tool"), field("in"), field("out"));
        n += 1;
        let got = tools.run(&tool, &input).unwrap();
        if got != want { bad.push(format!("{tool}: {input}\n  want {want}\n  got  {got}")); }
    }
    assert!(n >= min, "read {n} cases");
    eprintln!("{n} cases checked");
    assert!(bad.is_empty(), "{} of {n} differ:\n{}", bad.len(), bad.iter().take(5).cloned().collect::<Vec<_>>().join("\n"));
}

#[test]
fn examples() {
    let t = TextTools::bundled();
    assert_eq!(t.fix("नेपाल को राजधानी काठमाडौं हो |"), "नेपालको राजधानी काठमाडौं हो।");
    assert_eq!(t.formal("तिमी कहाँ जान्छौ?"), "तपाईं कहाँ जानुहुन्छ?");
    assert_eq!(t.formal("हामी भोलि जान्छौं।"), "हामी भोलि जान्छौं।");
}
