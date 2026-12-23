//! Verifies Rust `tlm_core::preeti` against the shared golden JSON test suite
//! (`tests/preeti_vectors.json`) also exercised by `scripts/test_preeti.mjs`.

use tlm_core::{preeti_to_unicode, unicode_to_preeti};

fn parse_json_string(s: &str) -> (String, usize) {
    let mut out = String::new();
    let mut chars = s.char_indices();
    let mut esc = false;
    while let Some((idx, c)) = chars.next() {
        if esc {
            match c {
                'n' => out.push('\n'),
                'r' => out.push('\r'),
                't' => out.push('\t'),
                '"' => out.push('"'),
                '\\' => out.push('\\'),
                'u' => {
                    let hex: String = chars.by_ref().take(4).map(|(_, ch)| ch).collect();
                    if let Ok(code) = u32::from_str_radix(&hex, 16) {
                        if let Some(uc) = char::from_u32(code) {
                            out.push(uc);
                        }
                    }
                }
                other => out.push(other),
            }
            esc = false;
            continue;
        }
        match c {
            '\\' => esc = true,
            '"' => return (out, idx + 1),
            other => out.push(other),
        }
    }
    panic!("unterminated JSON string");
}

fn extract_field(obj: &str, key: &str) -> String {
    let needle = format!("\"{key}\": \"");
    let start = obj.find(&needle).unwrap_or_else(|| panic!("missing {key} in {obj}")) + needle.len();
    parse_json_string(&obj[start..]).0
}

#[test]
fn golden_preeti_vectors() {
    let raw = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/preeti_vectors.json"))
        .expect("read preeti_vectors.json");

    let mut count = 0usize;
    let mut failures = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if !trimmed.starts_with('{') {
            continue;
        }
        let op = extract_field(trimmed, "op");
        let input = extract_field(trimmed, "in");
        let want = extract_field(trimmed, "out");
        count += 1;

        let got = match op.as_str() {
            "p2u" => preeti_to_unicode(&input),
            "u2p" => unicode_to_preeti(&input),
            "roundtrip" => preeti_to_unicode(&unicode_to_preeti(&input)),
            other => panic!("unknown op: {other}"),
        };
        if got != want {
            failures.push(format!("{op}({input:?}): want {want:?}, got {got:?}"));
        }
    }

    assert!(count >= 100, "expected at least 100 golden vectors, got {count}");
    assert!(
        failures.is_empty(),
        "{} of {count} golden Preeti vectors failed:\n{}",
        failures.len(),
        failures.join("\n")
    );
}
