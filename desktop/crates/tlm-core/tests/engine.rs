use tlm_core::Engine;

fn top(e: &Engine, roman: &str) -> String {
    e.suggest(roman, 5).into_iter().next().unwrap_or_default()
}

#[test]
fn common_words() {
    let e = Engine::bundled();
    for (roman, want) in [
        ("namaste", "नमस्ते"),
        ("nepal", "नेपाल"),
        ("ramro", "राम्रो"),
        ("dhanyabad", "धन्यवाद"),
        ("bidyalaya", "विद्यालय"),
    ] {
        assert_eq!(top(&e, roman), want, "{roman}");
    }
}

#[test]
fn candidates_are_unique_and_bounded() {
    let e = Engine::bundled();
    let c = e.suggest("kathmandu", 5);
    assert!(!c.is_empty() && c.len() <= 5);
    let mut seen = std::collections::HashSet::new();
    assert!(c.iter().all(|w| seen.insert(w.clone())));
}

#[test]
fn sentences_keep_punctuation_and_latin_words() {
    let e = Engine::bundled();
    assert_eq!(e.convert_text("mero nam nikit ho"), "मेरो नाम निकित हो");
    assert_eq!(e.convert_text("ma bholi kathmandu jaanchu."), "म भोलि काठमाडौँ जान्छु।");
    assert_eq!(e.convert_text("gmail API"), "gmail API");
}

#[test]
fn learned_words_win_until_forgotten() {
    let mut e = Engine::bundled();
    let before = top(&e, "ramro");
    e.learn("ramro", "रम्रो");
    assert_eq!(top(&e, "ramro"), "रम्रो");
    e.forget("ramro");
    assert_eq!(top(&e, "ramro"), before);
}

#[test]
fn empty_and_non_letter_input_pass_through() {
    let e = Engine::bundled();
    assert_eq!(e.suggest("", 5), vec![String::new()]);
    assert_eq!(e.suggest("123", 5), vec!["123".to_string()]);
    assert_eq!(e.convert_text(""), "");
}

#[test]
fn sentence_grammar_and_padayog_parity() {
    let e = Engine::bundled();
    assert_eq!(e.convert_text("mero ghar kathmandu ma chha."), "मेरो घर काठमाडौँमा छ।");
    assert_eq!(e.convert_text("uthna parchha"), "उठ्नुपर्छ");
    assert_eq!(e.convert_text("ek prati"), "एक प्रति");
    assert_eq!(e.convert_text("tyasaile ma ghar gaye."), "त्यसैले म घर गएँ।");
    assert_eq!(e.convert_text("usle bhanyo ki ma aauchhu."), "उसले भन्यो कि म आउँछु।");
    assert_eq!(top(&e, "aile"), "अहिले");
    assert_eq!(top(&e, "joro"), "ज्वरो");
    assert_eq!(top(&e, "aagan"), "आँगन");
    assert_eq!(top(&e, "banda"), "बन्द");
    assert_eq!(top(&e, "sarak"), "सडक");
    assert_eq!(top(&e, "bigriyepachhi"), "बिग्रिएपछि");
}

#[test]
fn v11_model_and_context_scoring() {
    let e = Engine::bundled();
    assert!(
        e.model_name().is_some_and(|m| m.starts_with("v11")),
        "expected v11 model, got {:?}",
        e.model_name()
    );
    assert!(e.has_context_lm(), "expected bundled v11 CompactLM");
    assert!(e.has_freq_tab(), "expected bundled v11 freq_ne.bin");
    assert_eq!(top(&e, "ali"), "अलि");
    assert_eq!(top(&e, "baje"), "बजे");
    assert_eq!(top(&e, "ki"), "कि");
    assert_eq!(e.convert_text("6:30 baje"), "६:३० बजे");

    // Previous-word context scoring returns valid bounded candidates
    let with_ctx = e.suggest_with_context("pani", Some("तातो"), 5);
    assert!(!with_ctx.is_empty() && with_ctx.len() <= 5);
    assert!(with_ctx.contains(&"पानी".to_string()));

    // Verify per-word lookup latency stays under 15ms (warm cache-miss words)
    let words = ["namaste", "kathmandu", "nepal", "ramro", "dhanyabad", "samachar", "bikas", "shiksha"];
    let t0 = std::time::Instant::now();
    for w in &words {
        let _ = e.suggest_with_context(w, Some("नेपाल"), 5);
    }
    let avg_ms = t0.elapsed().as_secs_f64() * 1000.0 / words.len() as f64;
    assert!(avg_ms < 15.0, "expected < 15ms per lookup, got {avg_ms:.2}ms");
}

#[test]
fn confidence_gated_beam_and_alt_roman_parity() {
    let e = Engine::bundled();
    // High-confidence short-pool words (previously triggered forced interactive beam)
    for (roman, want) in [
        ("namaste", "नमस्ते"),
        ("dhanyabad", "धन्यवाद"),
        ("pokharabata", "पोखराबाट"),
        ("paryavaran", "पर्यावरण"),
    ] {
        let c = e.suggest(roman, 5);
        assert!(!c.is_empty() && c.len() <= 5, "{roman}: {c:?}");
        assert_eq!(c[0], want, "{roman}");
    }

    // High-confidence `v` words where alt_roman rewrites `v` -> `bh`
    for (roman, want) in [
        ("vyavasthapan", "व्यवस्थापन"),
        ("parivartan", "परिवर्तन"),
        ("biswavidyalayaharu", "विश्वविद्यालयहरू"),
    ] {
        let c = e.suggest(roman, 5);
        assert!(!c.is_empty() && c.len() <= 5, "{roman}: {c:?}");
        assert_eq!(c[0], want, "{roman}");
    }

    // Low-confidence `v` word still triggers alt_roman neural scoring and beam fallback
    let c = e.suggest("samvidhan", 5);
    assert!(!c.is_empty() && c.len() <= 5, "samvidhan: {c:?}");
    assert_eq!(c[0], "संविधान", "samvidhan");

    // Tail fallback words preserve top-1 and bounded unique top-5 candidates under beam pruning
    for (roman, want_top1, must_contain_in_top5) in [
        ("kathmanduma", "काठमाडौँमा", &["काठमाडौँमा"][..]),
        ("shikshyaharu", "शिक्षाहरू", &["शिक्षाहरू", "शिक्ष्यहरू"][..]),
        ("biswavidyalayaharu", "विश्वविद्यालयहरू", &["विश्वविद्यालयहरू"][..]),
        ("samvidhan", "संविधान", &["संविधान"][..]),
    ] {
        let c = e.suggest(roman, 5);
        assert!(c.len() >= 2 && c.len() <= 5, "{roman}: expected 2..=5 candidates, got {c:?}");
        let unique: std::collections::HashSet<&String> = c.iter().collect();
        assert_eq!(unique.len(), c.len(), "{roman}: duplicate candidates in {c:?}");
        assert_eq!(c[0], want_top1, "{roman}: {c:?}");
        for want in must_contain_in_top5 {
            assert!(
                c.iter().any(|cand| cand == want),
                "{roman}: expected {want} in top-5 {c:?}"
            );
        }
    }
}

#[test]
fn load_dir_loads_v11_freq_tab_from_disk() {
    let data_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data");
    let e = Engine::load_dir(&data_dir).expect("staged desktop/data should load from disk");
    assert!(
        e.model_name().is_some_and(|m| m.starts_with("v11")),
        "expected v11 model from disk, got {:?}",
        e.model_name()
    );
    assert!(e.has_context_lm(), "expected disk-loaded v11 CompactLM");
    assert!(e.has_freq_tab(), "expected disk-loaded v11 freq_ne.bin");
    assert_eq!(top(&e, "ali"), "अलि");
    assert_eq!(top(&e, "baje"), "बजे");
    assert_eq!(top(&e, "ki"), "कि");
}

#[test]
fn load_dir_without_freq_tab_succeeds_with_fallback() {
    let data_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data");
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let tmp = std::env::temp_dir().join(format!("tlm_core_no_freq_{}_{nanos}", std::process::id()));
    std::fs::create_dir_all(&tmp).unwrap();
    for file in ["lex_ne.tsv", "direct_ne.tsv", "model.meta", "s2s.tlmw"] {
        std::fs::copy(data_dir.join(file), tmp.join(file)).unwrap();
    }
    let e = Engine::load_dir(&tmp).expect("legacy model directory without freq_ne.bin should still load");
    assert!(!e.has_freq_tab(), "engine without freq_ne.bin should report has_freq_tab() == false");
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn danda_devl_and_nepali_abbreviation_guards() {
    let e = Engine::bundled();
    // Devanagari numbered lists
    assert_eq!(
        e.convert_text("१. पहिलो बुँदा २. दोस्रो बुँदा"),
        "१. पहिलो बुँदा २. दोस्रो बुँदा"
    );
    // ASCII numbered lists with Devanagari digits
    assert_eq!(
        e.convert_text("1. pahilo kura 2. dosro kura"),
        "१. पहिलो कुरा २. दोस्रो कुरा"
    );
    // Single-token Nepali abbreviations
    for abbrev in ["डा.", "प्रा.", "ई.", "रू.", "रु.", "सं.", "पं.", "नं.", "पृ.", "स्व."] {
        assert_eq!(e.convert_text(abbrev), abbrev, "{abbrev}");
    }
    assert_eq!(e.convert_text("डा. शर्मा"), "डा. शर्मा");
    // Dotted Devanagari initialisms
    assert_eq!(e.convert_text("वि.सं."), "वि.सं.");
    assert_eq!(e.convert_text("वि.सं. २०८०"), "वि.सं. २०८०");
    assert_eq!(e.convert_text("ने.क.पा."), "ने.क.पा.");
    // Standard sentence-final periods (including spaced period)
    assert_eq!(e.convert_text("म घर जान्छु."), "म घर जान्छु।");
    assert_eq!(e.convert_text("ghar ."), "घर ।");
    assert_eq!(e.convert_text("ghar\n."), "घर\n.");
}

#[test]
fn curated_direct_floor_beats_freqtab_competitors() {
    let e = Engine::bundled();
    let cases = [
        ("timle", "तिमीले"),
        ("tymley", "तिमीले"),
        ("tmle", "तिमीले"),
        ("sanchai", "सन्चै"),
        ("kta", "केटा"),
        ("kti", "केटी"),
        ("aauta", "एउटा"),
        ("ghato", "घट्यो"),
        ("deko", "दिएको"),
        ("esto", "यस्तो"),
        ("garni", "गर्ने"),
    ];
    for (roman, want) in cases {
        assert_eq!(top(&e, roman), want, "single-word {roman}");
        let sent = e.convert_text(&format!("yo {roman} ho"));
        assert!(
            sent.contains(want),
            "sentence-mode {roman}: expected {want} in {sent:?}"
        );
    }
}

#[test]
fn layer3_ma_and_ki_disambiguation() {
    let e = Engine::bundled();
    let thau = e.convert_text("thau haru ma gaye");
    assert!(
        thau == "ठाउँहरूमा गए" || thau == "ठाउँहरूमा गएँ",
        "expected ठाउँहरूमा गए/गएँ, got {thau:?}"
    );
    assert_eq!(e.convert_text("kura haru ma dhyan deu"), "कुराहरूमा ध्यान देऊ");
    assert_eq!(e.convert_text("2100 samma ma PM huna saknu hunchha"), "२१०० सम्म मा PM हुन सक्नुहुन्छ");
    assert_eq!(e.convert_text("QR ma ki Cash ma?"), "QR मा कि क्यासमा?");
    assert_eq!(e.convert_text("chiya ki coffee?"), "चिया कि कफी?");
    assert_eq!(e.convert_text("aaja ki bholi?"), "आज कि भोलि?");
    assert_eq!(e.convert_text("ramro ki naramro?"), "राम्रो कि नराम्रो?");
    assert_eq!(e.convert_text("ram ki aama"), "रामकी आमा");
    assert_eq!(e.convert_text("16 barsa ki thiin"), "१६ वर्षकी थिइन्");
    assert_eq!(e.convert_text("uslai ma bhanchhu"), "उसलाई म भन्छु");
    assert_eq!(e.convert_text("xas ki"), "छस् कि");
    assert_eq!(e.convert_text("xas ki chhainas"), "छस् कि छैनस्");
    assert_eq!(e.convert_text("xas ki xainas"), "छस् कि छैनस्");
    assert_eq!(e.convert_text("xas ki didi"), "छस् कि दिदी");
}

#[test]
fn auxu_and_au_verb_forms_no_duplicate_u() {
    let e = Engine::bundled();
    for (rom, want) in [
        ("auxu", "आउँछु"),
        ("aauxu", "आउँछु"),
        ("auchhu", "आउँछु"),
        ("aunchhu", "आउँछु"),
        ("auxa", "आउँछ"),
        ("auxan", "आउँछन्"),
        ("auxau", "आउँछौ"),
        ("auxin", "आउँछिन्"),
        ("pauxu", "पाउँछु"),
        ("khauxu", "खाउँछु"),
        ("lauxu", "लाउँछु"),
        ("gauxu", "गाउँछु"),
        ("gauxau", "गाउँछौ"),
        ("hauxu", "हाउँछु"),
    ] {
        let cands = e.suggest(rom, 5);
        assert_eq!(
            cands.first().map(String::as_str),
            Some(want),
            "{rom}: expected first choice {want}, got {cands:?}"
        );
        for c in &cands {
            assert!(
                !c.contains("उउ") && !c.contains("उऊ") && !c.contains("ऊउ") && !c.contains("ऊऊ"),
                "{rom}: candidate {c} contains duplicate independent उ/ऊ"
            );
        }
    }
    assert_eq!(e.convert_text("ma bholi auxu"), "म भोलि आउँछु");
    assert_eq!(e.convert_text("timi kahile auxau"), "तिमी कहिले आउँछौ");
    assert_eq!(e.convert_text("timi geet gauxau"), "तिमी गीत गाउँछौ");
}

#[test]
fn no_duplicate_vowels_or_doubled_compound_suffixes() {
    let e = Engine::bundled();
    for rom in ["aayeko", "lyaayeko", "aaiiraheko", "khaiirahexu"] {
        let cands = e.suggest(rom, 5);
        for c in &cands {
            assert!(
                !c.contains("एए")
                    && !c.contains("इइ")
                    && !c.contains("इई")
                    && !c.contains("उउ")
                    && !c.contains("उऊ"),
                "{rom}: candidate {c} contains duplicate independent vowel"
            );
        }
    }
    for rom in ["herirako", "lagirako", "basirako", "sochirako"] {
        let cands = e.suggest(rom, 5);
        for c in &cands {
            assert!(
                !c.ends_with("कोको"),
                "{rom}: candidate {c} has doubled कोको suffix"
            );
        }
    }
    assert_eq!(top(&e, "herirako"), "हेरिरहेको");
    assert_eq!(top(&e, "taukoko"), "टाउकोको");
    assert_eq!(top(&e, "amerikaka"), "अमेरिकाका");
    assert_eq!(top(&e, "simama"), "सीमामा");
    assert_eq!(top(&e, "gaunlele"), "गाउँलेले");
}


#[test]
fn contextual_homographs_in_convert_text() {
    let e = Engine::bundled();
    let jana_airport = e.convert_text("bholi airport jana parxa");
    assert!(
        jana_airport.contains("जान") && !jana_airport.contains("जना"),
        "expected जान (not जना) in {jana_airport:?}"
    );
    let jana_office = e.convert_text("aaja office jana parxa");
    assert!(
        jana_office.contains("जान") && !jana_office.contains("जना"),
        "expected जान (not जना) in {jana_office:?}"
    );
    let jana_pokhara = e.convert_text("pokhara jana man xa");
    assert!(
        jana_pokhara.contains("जान") && !jana_pokhara.contains("जना"),
        "expected जान (not जना) in {jana_pokhara:?}"
    );
    let chiso = e.convert_text("chiso pani khana man lagyo");
    assert!(chiso.contains("चिसो पानी"), "expected चिसो पानी in {chiso:?}");
    let tato = e.convert_text("tato pani piunu parxa");
    assert!(tato.contains("तातो पानी"), "expected तातो पानी in {tato:?}");
    let khola = e.convert_text("khola ko pani safa xa");
    assert!(khola.contains("पानी"), "expected पानी in {khola:?}");
    let ma_pani = e.convert_text("ma pani bholi auxu");
    assert!(ma_pani.contains("म पनि"), "expected म पनि in {ma_pani:?}");
    let five_people = e.convert_text("5 jana manxe aaye");
    assert!(five_people.contains("जना") && five_people.ends_with("आए"), "got {five_people:?}");
    let paisa = e.convert_text("paisa kam paryo");
    assert!(paisa.contains("पैसा कम"), "expected पैसा कम in {paisa:?}");
    let kata_go = e.convert_text("timi kata jana lageko");
    assert!(kata_go.contains("कता जान"), "expected कता जान in {kata_go:?}");
    let katha = e.convert_text("ramro katha sunau");
    assert!(katha.contains("कथा"), "expected कथा in {katha:?}");
}
