//! Writing tools must match the reference engine (and the web, extension, npm and Android ports) byte for byte.
use tlm_core::TextTools;

#[test]
fn shared_vectors() {
    check(&std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/texttools_vectors.json")).unwrap(), 200);
    // a larger set from scripts/texttools_vectors.py can be checked with TLM_TEXTTOOLS_VECTORS=<file>
    if let Ok(p) = std::env::var("TLM_TEXTTOOLS_VECTORS") {
        check(&std::fs::read_to_string(p).unwrap(), 1);
    }
}

fn check(raw: &str, min: usize) {
    let tools = TextTools::bundled();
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
