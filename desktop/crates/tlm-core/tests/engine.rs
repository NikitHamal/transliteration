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
    assert_eq!(e.convert_text("garnuparchha"), "गर्नुपर्छ");
    assert_eq!(e.convert_text("ek prati"), "एक प्रति");
    assert_eq!(e.convert_text("tyasaile ma ghar gaye."), "त्यसैले म घर गएँ।");
    assert_eq!(e.convert_text("usle bhanyo ki ma aauchhu."), "उसले भन्यो कि म आउँछु।");
    assert_eq!(top(&e, "aile"), "अहिले");
    assert_eq!(top(&e, "joro"), "ज्वरो");
    assert_eq!(top(&e, "aagan"), "आँगन");
    assert_eq!(top(&e, "aauxu"), "आउँछु");
    assert_eq!(top(&e, "najane"), "नजाने");
    assert_eq!(top(&e, "nagareka"), "नगरेका");
    assert_eq!(top(&e, "nabhani"), "नभनी");
    assert_eq!(top(&e, "banda"), "बन्द");
    assert_eq!(top(&e, "sarak"), "सडक");
    assert_eq!(top(&e, "bigriyepachhi"), "बिग्रिएपछि");
    assert_eq!(top(&e, "aaganma"), "आँगनमा");
    assert_eq!(top(&e, "farkada"), "फर्कँदा");
    assert_eq!(top(&e, "aafai"), "आफैँ");
    assert_eq!(e.convert_text("maile \"ke bhayo?\" sodhe."), "मैले \"के भयो?\" सोधेँ।");
    assert_eq!(e.convert_text("bahini ra ma bazar gayau."), "बहिनी र म बजार गयौँ।");
    assert_eq!(e.convert_text("hamro parivarle milera khana pakayau."), "हाम्रो परिवारले मिलेर खाना पकायौँ।");
    assert_eq!(e.convert_text("ma hijo ghar farke."), "म हिजो घर फर्केँ।");
    assert_eq!(e.convert_text("maile purano kura samjhe."), "मैले पुरानो कुरा सम्झेँ।");
    assert_eq!(e.convert_text("yadi ma tyaha bhaye matra kam garchhu."), "यदि म त्यहाँ भए मात्र काम गर्छु।");
    assert_eq!(e.convert_text("ma khusi bhaye."), "म खुसी भएँ।");
    assert_eq!(e.convert_text("uniharu tyaha thiye."), "उनीहरू त्यहाँ थिए।");
    assert_eq!(
        e.convert_text("hamro biralo dekhiyena bhanera bachchaharu chintit thiye."),
        "हाम्रो बिरालो देखिएन भनेर बच्चाहरू चिन्तित थिए।"
    );
    assert_eq!(
        e.convert_text("ma arko rupma pathaune chhu ra aawashyak bhae phonebata pani bujhaune chhu."),
        "म अर्को रूपमा पठाउने छु र आवश्यक भए फोनबाट पनि बुझाउने छु।"
    );
    assert_eq!(
        e.convert_text("ma kinna chahanchhu tara bahira ramro dekhiye pani bhitra thik chhaina."),
        "म किन्न चाहन्छु तर बाहिर राम्रो देखिए पनि भित्र ठीक छैन।"
    );
    assert_eq!(e.convert_text("usle napathayeko thaha paayen."), "उसले नपठाएको थाहा पाएँ।");
    assert_eq!(e.convert_text("hamiharu bazar gayau."), "हामीहरू बजार गयौँ।");
    assert_eq!(e.convert_text("timiharu ghar gayau."), "तिमीहरू घर गयौ।");
    assert_eq!(e.convert_text("aaja bihanai utheko chhu. pachhi bazar gaye."), "आज बिहानै उठेको छु। पछि बजार गएँ।");
    assert_eq!(e.convert_text("ma bazar gaye. tyahabata chhittai farke."), "म बजार गएँ। त्यहाँबाट छिट्टै फर्केँ।");
}

fn parse_json_pairs(json: &str, key: &str) -> Vec<(String, String)> {
    let needle = format!("\"{key}\"");
    let start = json.find(&needle).expect("key present");
    let rest = &json[start + needle.len()..];
    let arr_start = rest.find('[').expect("array start");
    let bytes = rest[arr_start..].as_bytes();
    let mut depth = 0usize;
    let mut end = bytes.len();
    let mut in_str = false;
    let mut esc = false;
    for (idx, &b) in bytes.iter().enumerate() {
        if in_str {
            if esc {
                esc = false;
            } else if b == b'\\' {
                esc = true;
            } else if b == b'"' {
                in_str = false;
            }
            continue;
        }
        match b {
            b'"' => in_str = true,
            b'[' => depth += 1,
            b']' => {
                depth -= 1;
                if depth == 0 {
                    end = idx + 1;
                    break;
                }
            }
            _ => {}
        }
    }
    let slice = &rest[arr_start..arr_start + end];
    let mut strings = Vec::new();
    let mut cur = String::new();
    let mut reading = false;
    let mut escaped = false;
    for ch in slice.chars() {
        if !reading {
            if ch == '"' {
                reading = true;
                cur.clear();
            }
            continue;
        }
        if escaped {
            cur.push(ch);
            escaped = false;
        } else if ch == '\\' {
            escaped = true;
        } else if ch == '"' {
            strings.push(cur.clone());
            reading = false;
        } else {
            cur.push(ch);
        }
    }
    assert_eq!(strings.len() % 2, 0);
    strings.chunks_exact(2).map(|p| (p[0].clone(), p[1].clone())).collect()
}

#[test]
fn parity_cases_json_100_percent() {
    let e = Engine::bundled();
    assert!(e.has_ctx(), "bundled engine must include CtxNet");
    assert!(e.has_lm(), "bundled engine must include CompactLM");
    let json = include_str!("../../../../tests/parity_cases.json");
    let words = parse_json_pairs(json, "words");
    let sentences = parse_json_pairs(json, "sentences");
    assert!(!words.is_empty() && !sentences.is_empty());
    for (roman, want) in words {
        assert_eq!(top(&e, &roman), want, "word parity mismatch for {roman}");
    }
    for (roman, want) in sentences {
        assert_eq!(e.convert_text(&roman), want, "sentence parity mismatch for {roman}");
    }
}

#[test]
fn context_disambiguation_batch_and_live() {
    let e = Engine::bundled();
    // Batch sentence disambiguation via CtxNet
    assert_eq!(e.convert_text("malai pani chahiyo."), "मलाई पानी चाहियो।");
    assert_eq!(e.convert_text("ma pani janchhu."), "म पनि जान्छु।");
    assert_eq!(e.convert_text("kam pura bhayo."), "काम पूरा भयो।");

    // Live left-context disambiguation helper used by tlm-desktop
    let water = e.suggest_with_context("pani", &["मलाई".to_string(), "चिसो".to_string()], 5);
    assert_eq!(water.first().map(String::as_str), Some("पानी"), "got {water:?}");
    let also = e.suggest_with_context("pani", &["म".to_string()], 5);
    assert_eq!(also.first().map(String::as_str), Some("पनि"), "got {also:?}");
}

#[test]
fn load_dir_falls_back_when_ctx_missing() {
    let data_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data");
    let full = Engine::load_dir(&data_dir).expect("load_dir with ctx succeeds");
    assert!(full.has_ctx());
    assert!(full.has_lm());

    let tmp = std::env::temp_dir().join(format!("tlm_core_no_ctx_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();
    for f in ["lex_ne.tsv", "direct_ne.tsv", "model.meta", "s2s.tlmw"] {
        std::fs::copy(data_dir.join(f), tmp.join(f)).unwrap();
    }
    let fallback = Engine::load_dir(&tmp).expect("load_dir without ctx.tlmw or subword_lm.tsv must succeed");
    assert!(!fallback.has_ctx());
    assert!(!fallback.has_lm());
    assert_eq!(fallback.best("namaste"), "नमस्ते");
    assert_eq!(fallback.convert_text("mero ghar kathmandu ma chha."), "मेरो घर काठमाडौँमा छ।");

    // Malformed subword_lm.tsv must also fall back cleanly to lm: None
    std::fs::write(tmp.join("subword_lm.tsv"), "malformed\tdata\n").unwrap();
    let bad_lm = Engine::load_dir(&tmp).expect("load_dir with malformed subword_lm.tsv must succeed");
    assert!(!bad_lm.has_lm());
    assert_eq!(bad_lm.best("namaste"), "नमस्ते");
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn calibration_and_compact_lm_regressions() {
    let e = Engine::bundled();
    assert!(e.has_ctx());
    assert!(e.has_lm());

    // Context calibration & CompactLM parity sentences covering पनि, तर्ने, मोजा, and बाँकीले
    assert_eq!(
        e.convert_text("hami pani bholi khola tarne kura gardai chhau."),
        "हामी पनि भोलि खोला तर्ने कुरा गर्दै छौँ।"
    );
    assert_eq!(
        e.convert_text("usle pani bhaneko thiyo ki khola tarne bela bhayo."),
        "उसले पनि भनेको थियो कि खोला तर्ने बेला भयो।"
    );
    assert_eq!(
        e.convert_text("baankile yo kam pura gare."),
        "बाँकीले यो काम पूरा गरे।"
    );
    assert_eq!(
        e.convert_text("sabai bankile afno bhag paye."),
        "सबै बाँकीले आफ्नो भाग पाए।"
    );
    assert_eq!(
        e.convert_text("jado ma tato mojaa lagaunu parchha."),
        "जाडोमा तातो मोजा लगाउनुपर्छ।"
    );
    assert_eq!(
        e.convert_text("mero naya mojaa harayo."),
        "मेरो नयाँ मोजा हरायो।"
    );
}

#[test]
fn honorific_join_defaults_on_and_vibhakti_guards_block_overjoins() {
    let mut e = Engine::bundled();
    // Default join_hon=true preserves standard Padayog honorific joining
    assert_eq!(e.convert_text("uthna parchha"), "उठ्नुपर्छ");
    assert_eq!(e.convert_text("tapai kahaan basnu hunchha"), "तपाईं कहाँ बस्नुहुन्छ");
    // Vibhakti over-join guards
    assert_eq!(e.convert_text("kahile samma"), "कहिले सम्म");
    assert_eq!(e.convert_text("garda samma"), "गर्दा सम्म");
    assert_eq!(e.convert_text("tyatijel samma"), "त्यतिजेल सम्म");
    assert_eq!(e.convert_text("pahile bhanda"), "पहिले भन्दा");
    assert_eq!(e.convert_text("garnu bhanda"), "गर्नु भन्दा");
    assert_eq!(e.convert_text("sathiharu sangai"), "साथीहरू सँगै");
    // Core vibhakti joins remain intact
    assert_eq!(e.convert_text("kathmandu samma"), "काठमाडौँसम्म");
    assert_eq!(e.convert_text("timi bhanda"), "तिमीभन्दा");
    // Explicit opt-out join_hon=false keeps -नु + HON auxiliaries separated
    e.set_join_hon(false);
    assert_eq!(e.convert_text("uthna parchha"), "उठ्न पर्छ");
    assert_eq!(e.convert_text("tapai kahaan basnu hunchha"), "तपाईं कहाँ बस्नु हुन्छ");
}
