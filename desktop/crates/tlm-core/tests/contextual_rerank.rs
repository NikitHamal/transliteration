use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Instant;

use tlm_core::{
    is_valid_next_word, rerank_candidates, serialize_ctx1, Ctx1Table, Engine, NextWordPredictor,
};

fn model_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../data")
}

#[test]
fn rerank_candidates_parity_vectors() {
    type RerankCase<'a> = (&'a str, Vec<(&'a str, f64)>, Vec<&'a str>, Option<&'a str>, &'a str, &'a str);
    let cases: Vec<RerankCase<'_>> = vec![
        ("jana_right_modal", vec![("जना", -2.0), ("जान", -3.8)], vec!["भोलि", "एयरपोर्ट"], Some("पर्छ"), "jana", "जान"),
        ("jana_left_quantifier", vec![("जान", -2.0), ("जना", -3.2)], vec!["दुई"], None, "jana", "जना"),
        ("pani_water_cold", vec![("पनि", -1.5), ("पानी", -3.5)], vec!["चिसो"], None, "pani", "पानी"),
        ("pani_also_pronoun", vec![("पानी", -1.8), ("पनि", -3.0)], vec!["म"], None, "pani", "पनि"),
        ("ful_flower_red", vec![("फुल", -2.0), ("फूल", -3.5)], vec!["रातो"], None, "ful", "फूल"),
        ("ful_egg_chicken", vec![("फूल", -2.0), ("फुल", -3.5)], vec!["कुखुरा", "को"], None, "ful", "फुल"),
        ("jun_moon_sky", vec![("जुन", -1.8), ("जून", -3.5)], vec!["आकाशमा"], None, "jun", "जून"),
        ("pura_complete_work", vec![("पुरा", -2.0), ("पूरा", -3.2)], vec!["काम"], Some("भयो"), "pura", "पूरा"),
        ("tir_arrow_bow", vec![("तिर", -1.8), ("तीर", -3.5)], vec!["धनुष", "र"], None, "tir", "तीर"),
        ("ki_possessive_mother", vec![("कि", -1.5), ("की", -3.5)], vec!["सीता"], Some("आमा"), "ki", "की"),
        ("khana_eat_modal", vec![("खाना", -1.8), ("खान", -3.2)], vec!["खाना"], Some("पर्छ"), "khana", "खान"),
        ("basna_aroma_sweet", vec![("बस्न", -1.5), ("बास्ना", -3.5)], vec!["मीठो"], Some("आयो"), "basna", "बास्ना"),
        ("empty_context_noop", vec![("जना", -2.0), ("जान", -3.0)], vec![], None, "jana", "जना"),
    ];

    for (name, cands, left, right, roman, expected) in cases {
        let c: Vec<(String, f64)> = cands.into_iter().map(|(w, s)| (w.to_string(), s)).collect();
        let l: Vec<String> = left.into_iter().map(str::to_string).collect();
        let out = rerank_candidates(&c, &l, right, Some(roman), None, None);
        assert_eq!(out[0].0, expected, "rerank case {name}: got {out:?}");
    }
}

#[test]
fn ctx1_binary_roundtrip_and_zero_copy_lookup() {
    let mut uni: HashMap<String, Vec<(String, f64)>> = HashMap::new();
    uni.insert(
        "एयरपोर्ट".to_string(),
        vec![("जान".to_string(), 10.0), ("पुग्यो".to_string(), 4.0)],
    );
    let mut tri: HashMap<(String, String), Vec<(String, f64)>> = HashMap::new();
    tri.insert(
        ("भोलि".to_string(), "एयरपोर्ट".to_string()),
        vec![("जान".to_string(), 15.0), ("जाँदै".to_string(), 5.0)],
    );
    let blob = serialize_ctx1(&uni, Some(&tri), 4);
    assert_eq!(&blob[0..4], b"CTX1");
    let tbl = Ctx1Table::from_bytes(blob).expect("valid CTX1");
    let bi = tbl.lookup_bigram("एयरपोर्ट");
    assert_eq!(bi[0].0, "जान");
    let tr = tbl.lookup_trigram("भोलि", "एयरपोर्ट");
    assert_eq!(tr[0].0, "जान");

    let nwp = NextWordPredictor::from_lex_iter(std::iter::empty());
    let preds = nwp.predict_next(&["भोलि", "एयरपोर्ट"], 3, None, Some(&tbl));
    assert_eq!(preds[0], "जान");
}

#[test]
fn ime_transliterate_and_next_word_parity_and_latency() {
    let eng = Engine::load_dir(&model_dir()).expect("load desktop/data model");

    // Empty context exact no-op guarantee.
    for w in ["jana", "pani", "bidyarthiharuko", "tapaile", "khana", "ful", "din"] {
        let base = eng.suggest(w, 5);
        let empty: Vec<String> = eng
            .suggest_with_full_context(w, &[] as &[&str], None, 5);
        assert_eq!(base, empty, "empty context must match baseline for {w}");
    }

    // IME multi-word contextual parity cases (matching Python & JS).
    let ime_cases = [
        ("bholi airport jana parxa", "भोलि एयरपोर्ट जान पर्छ"),
        ("dui jana", "दुई जना"),
        ("tin jana", "तीन जना"),
        ("chiso pani", "चिसो पानी"),
        ("ma pani janxu", "म पनि जान्छु"),
        ("khana khana man lagyo", "खाना खान मन लाग्यो"),
        ("din dukhi", "दीन दुखी"),
        ("kukhura ko ful", "कुखुरा को फुल"),
        ("rato ful", "रातो फूल"),
        ("aakashma jun", "आकाशमा जून"),
        ("dhanush ra tir", "धनुष र तीर"),
        ("sita ki aama", "सित की आमा"),
        ("mitho basna aayo", "मीठो बास्ना आयो"),
        ("gmail pdf wifi", "gmail pdf wifi"),
        ("bidyarthiharuko tapaile", "विद्यार्थीहरूको तपाईंले"),
    ];
    for (inp, exp) in ime_cases {
        let got = eng.ime_transliterate(inp);
        assert_eq!(got, exp, "ime_transliterate({inp:?})");
    }

    // Next-word prediction parity cases.
    let nwp_cases: Vec<(Vec<&str>, Vec<&str>)> = vec![
        (vec![], vec!["म", "यो", "आज"]),
        (vec!["नमस्ते"], vec!["कस्तो", "सञ्चै", "हजुर"]),
        (vec!["तपाईं"], vec!["कस्तो", "पनि", "आफ्नो"]),
        (vec!["चिसो"], vec!["पानी", "मौसम", "हावा"]),
        (vec!["दुई"], vec!["जना", "सय", "हजार"]),
        (vec!["जान"], vec!["पर्छ", "लागेको", "सक्छ"]),
        (vec!["रातो"], vec!["फूल", "रङ", "टीका"]),
        (vec!["आकाशमा"], vec!["जून", "तारा", "बादल"]),
    ];
    for (left, expected) in &nwp_cases {
        let preds = eng.predict_next(left, 3);
        assert_eq!(preds.len(), 3, "expected 3 predictions for {left:?}: {preds:?}");
        for p in &preds {
            assert!(is_valid_next_word(p), "invalid next word {p:?} for {left:?}");
        }
        for exp in expected {
            assert!(
                preds.iter().any(|p| p == exp),
                "expected {exp:?} in predict_next({left:?}), got {preds:?}"
            );
        }
    }

    // Latency check: predict_next and rerank_candidates must be < 0.5 ms p99 in release mode.
    // Warm up once so OnceLock<NextWordPredictor> is initialized.
    let _ = eng.predict_next(&["चिसो"], 3);
    let _ = eng.predict_next(&["नेपाल"], 3);

    let queries: &[&[&str]] = &[
        &["चिसो"],
        &["तपाईं", "कहाँ"],
        &["म", "घर"],
        &["भोलि", "एयरपोर्ट"],
        &["नेपाल"],
        &["दुई"],
    ];
    let mut nwp_us: Vec<f64> = Vec::with_capacity(600);
    for i in 0..600 {
        let q = queries[i % queries.len()];
        let t0 = Instant::now();
        let _ = eng.predict_next(q, 3);
        nwp_us.push(t0.elapsed().as_secs_f64() * 1e6);
    }
    nwp_us.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let nwp_p50_us = nwp_us[nwp_us.len() / 2];
    let nwp_p99_us = nwp_us[(nwp_us.len() * 99) / 100];

    let sample_cands = vec![
        ("जना".to_string(), -2.0),
        ("जान".to_string(), -3.5),
        ("जाना".to_string(), -4.5),
    ];
    let sample_left = vec!["भोलि".to_string(), "एयरपोर्ट".to_string()];
    let mut rr_us: Vec<f64> = Vec::with_capacity(600);
    for _ in 0..600 {
        let t0 = Instant::now();
        let _ = rerank_candidates(
            &sample_cands,
            &sample_left,
            Some("पर्छ"),
            Some("jana"),
            None,
            None,
        );
        rr_us.push(t0.elapsed().as_secs_f64() * 1e6);
    }
    rr_us.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let rr_p50_us = rr_us[rr_us.len() / 2];
    let rr_p99_us = rr_us[(rr_us.len() * 99) / 100];

    eprintln!(
        "Rust tlm-core latency: predict_next p50={nwp_p50_us:.1}us p99={nwp_p99_us:.1}us | rerank p50={rr_p50_us:.1}us p99={rr_p99_us:.1}us"
    );
    assert!(
        nwp_p99_us < 500.0,
        "predict_next p99 ({nwp_p99_us:.1} us) exceeded 500 us budget"
    );
    assert!(
        rr_p99_us < 500.0,
        "rerank_candidates p99 ({rr_p99_us:.1} us) exceeded 500 us budget"
    );
}
