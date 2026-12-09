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
