//! Golden parity (env-gated) and curated hard-case Nepali test suite for Byakaran v0.1.
//!
//! - Unconditional tests: architectural invariants (129-tensor layout, GQA/SwiGLU/CopyGate),
//!   `byakaran_guard()` zero-FP and strict-fix cases, and hard-case dataset sanity.
//! - Env-gated tests: set `BYAKARAN_MODEL_PATH` (and optionally `BYAKARAN_TOKENIZER_PATH`)
//!   to run the 6 finalized Byakaran `v0.1` (`byakaran_v0.1_q4_b128_embq8.byk4`) CPU golden
//!   vectors and the curated hard-case Nepali suite against real `.byk4` weights.

use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::PathBuf;
use std::time::Instant;
use tlm_byakaran::format::{Byk4Builder, EmbQuant, GateMode, GatePolicy};
use tlm_byakaran::ops::{rmsnorm, sigmoid, silu, softmax_inplace};
use tlm_byakaran::quant::{quantize_fp16, quantize_q4_b128, quantize_q8_0, DType};
use tlm_byakaran::{
    byakaran_guard, default_v0_1_gate_presets, default_v0_1_span_gate_presets, verify_word_diffs,
    BpeTokenizer, ByakaranConfig, ByakaranModel, CorrectionOptions, DiffVerifyOptions, EditAction,
    RevertReason, SpanSignals, BYAKARAN_VERSION, BYK4_FORMAT_NAME_V2, BYK4_FORMAT_VERSION_V2,
    DEFAULT_MAX_INPUT_TOKENS,
};

struct GoldenVector {
    input: &'static str,
    src_ids: &'static [u32],
    sent_err_prob: f32,
    max_tok_err_prob: f32,
    pred_ids_ungated: &'static [u32],
    output_ungated: &'static str,
    output_balanced: &'static str,
    early_exit_balanced: bool,
}

/// Finalized 6 Byakaran v0.1 CPU golden vectors (raw `byakaran_guard` before `diff_verify`).
const V0_1_GOLDEN_VECTORS: &[GoldenVector] = &[
    GoldenVector {
        input: "म घर जान्छु ।",
        src_ids: &[31746, 328, 492, 437, 6225, 256, 31747],
        sent_err_prob: 0.001485,
        max_tok_err_prob: 0.007772,
        pred_ids_ungated: &[328, 492, 437, 6225, 256],
        output_ungated: "म घर जान्छु ।",
        output_balanced: "म घर जान्छु ।",
        early_exit_balanced: true,
    },
    GoldenVector {
        input: "तिमी कहिले आउनुहुन्छ ?",
        src_ids: &[31746, 17192, 2845, 2564, 6023, 587, 31747],
        sent_err_prob: 0.96246,
        max_tok_err_prob: 0.610603,
        pred_ids_ungated: &[17192, 2845, 2564, 6023, 587],
        output_ungated: "तिमी कहिले आउनुहुन्छ ?",
        output_balanced: "तिमी कहिले आउनुहुन्छ ?",
        early_exit_balanced: false,
    },
    GoldenVector {
        input: "उनले किताब पढेको छ ।",
        src_ids: &[31746, 3213, 4751, 9569, 259, 25747, 31747],
        sent_err_prob: 0.140368,
        max_tok_err_prob: 0.414105,
        pred_ids_ungated: &[3213, 4751, 9569, 259, 25747],
        output_ungated: "उनले किताब पढेको छ ।",
        output_balanced: "उनले किताब पढेको छ ।",
        early_exit_balanced: true,
    },
    GoldenVector {
        input: "यो फुल धेरै राम्रो छ ।",
        src_ids: &[31746, 427, 8978, 563, 1134, 25747, 31747],
        sent_err_prob: 0.991341,
        max_tok_err_prob: 0.995292,
        pred_ids_ungated: &[427, 3345, 563, 1134, 25747],
        output_ungated: "यो फूल धेरै राम्रो छ ।",
        output_balanced: "यो फूल धेरै राम्रो छ ।",
        early_exit_balanced: false,
    },
    GoldenVector {
        input: "आज मौसम धेरै राम्रो छ ।",
        src_ids: &[31746, 2812, 4136, 563, 1134, 25747, 31747],
        sent_err_prob: 0.004596,
        max_tok_err_prob: 0.013912,
        pred_ids_ungated: &[2812, 4136, 563, 1134, 25747],
        output_ungated: "आज मौसम धेरै राम्रो छ ।",
        output_balanced: "आज मौसम धेरै राम्रो छ ।",
        early_exit_balanced: true,
    },
    GoldenVector {
        input: "नेपालको राजधानी काठमाण्डौ हो ।",
        src_ids: &[31746, 10075, 2396, 14476, 25772, 31747],
        sent_err_prob: 0.460037,
        max_tok_err_prob: 0.858908,
        pred_ids_ungated: &[10075, 2396, 3988, 25772],
        output_ungated: "नेपालको राजधानी काठमाडौँ हो ।",
        output_balanced: "नेपालको राजधानी काठमाडौँ हो ।",
        early_exit_balanced: false,
    },
];

struct SpanGoldenVector {
    id: &'static str,
    input: &'static str,
    expect_unchanged: bool,
    must_contain: Option<&'static str>,
}

/// Curated Byakaran v0.1 Span-Only (`.byk4` v2) golden vector fixtures covering
/// clean preservation, homographs (`जना`/`जान`, `पानी`/`पनि`), clean homographs,
/// and hard Nepali grammar/spelling cases.
const V0_1_SPAN_GOLDEN_VECTORS: &[SpanGoldenVector] = &[
    SpanGoldenVector { id: "clean_keep_1", input: "म घर जान्छु ।", expect_unchanged: true, must_contain: Some("जान्छु") },
    SpanGoldenVector { id: "clean_keep_2", input: "आज मौसम धेरै राम्रो छ ।", expect_unchanged: true, must_contain: Some("राम्रो") },
    SpanGoldenVector { id: "homograph_jana_1", input: "यहाँ पाँच जन मानिस छन् ।", expect_unchanged: false, must_contain: Some("जना") },
    SpanGoldenVector { id: "homograph_jana_2", input: "दुई जन विद्यार्थी आए ।", expect_unchanged: false, must_contain: Some("जना") },
    SpanGoldenVector { id: "homograph_jana_3", input: "म बजार जना चाहन्छु ।", expect_unchanged: false, must_contain: Some("जान") },
    SpanGoldenVector { id: "homograph_jana_4", input: "उहाँ घर जना तयार हुनुहुन्छ ।", expect_unchanged: false, must_contain: Some("जान") },
    SpanGoldenVector { id: "homograph_pani_1", input: "तिमीले धेरै दिन पछि पानि खायौ।", expect_unchanged: false, must_contain: Some("पानी") },
    SpanGoldenVector { id: "homograph_pani_3", input: "म पानि पिउन चाहन्छु ।", expect_unchanged: false, must_contain: Some("पानी") },
    SpanGoldenVector { id: "clean_homograph_1", input: "यहाँ तीन जना विद्यार्थी छन् ।", expect_unchanged: true, must_contain: Some("जना") },
    SpanGoldenVector { id: "clean_homograph_2", input: "म विद्यालय जान तयार छु ।", expect_unchanged: true, must_contain: Some("जान") },
    SpanGoldenVector { id: "clean_homograph_3", input: "म पनि सँगै जान्छु ।", expect_unchanged: true, must_contain: Some("पनि") },
    SpanGoldenVector { id: "clean_homograph_4", input: "चिसो पानी स्वास्थ्यका लागि राम्रो छ ।", expect_unchanged: true, must_contain: Some("पानी") },
    SpanGoldenVector { id: "hard_01", input: "यो फुल धेरै राम्रो छ ।", expect_unchanged: false, must_contain: Some("फूल") },
    SpanGoldenVector { id: "hard_02", input: "म बगैँचाबाट सुन्दर फुल टिपेर ल्याएँ।", expect_unchanged: false, must_contain: Some("फूल") },
    SpanGoldenVector { id: "hard_03", input: "हामीले यसपाली धान रोप्नुभएन।", expect_unchanged: false, must_contain: Some("रोपेनौँ") },
    SpanGoldenVector { id: "hard_04", input: "उनीहरू बिहानै विद्यालय गएको थियो।", expect_unchanged: false, must_contain: Some("गएका") },
    SpanGoldenVector { id: "hard_05", input: "तपाईं भोलि कार्यालय जान्छ।", expect_unchanged: false, must_contain: None },
    SpanGoldenVector { id: "hard_06", input: "नेपाल को राजधानी काठमाडौँ हो।", expect_unchanged: false, must_contain: None },
    SpanGoldenVector { id: "hard_12", input: "विध्यार्थी हरुले आजको परिक्षा राम्ररी दियो |", expect_unchanged: false, must_contain: Some("विद्यार्थी") },
    SpanGoldenVector { id: "hard_13", input: "अन्तराष्ट्रिय राजनितिक अध्यन आवस्यक छ|", expect_unchanged: false, must_contain: Some("अन्तर्राष्ट्रिय") },
    SpanGoldenVector { id: "hard_14", input: "राजनिती र प्रतिकृया राष्टिय विषय हुन्|", expect_unchanged: false, must_contain: Some("राजनीति") },
    SpanGoldenVector { id: "hard_15", input: "घर बाट निस्केर म बजार गएँ।", expect_unchanged: false, must_contain: None },
    SpanGoldenVector { id: "hard_16", input: "तिमी कहाँ जाँदै छौ?", expect_unchanged: true, must_contain: None },
    SpanGoldenVector { id: "hard_17", input: "खाना खायौ त?", expect_unchanged: true, must_contain: None },
    SpanGoldenVector { id: "hard_18", input: "नेपाल एक सुन्दर देश हो।", expect_unchanged: true, must_contain: Some("नेपाल एक सुन्दर देश हो।") },
    SpanGoldenVector { id: "hard_19", input: "आज मौसम निकै रमाइलो छ ।", expect_unchanged: true, must_contain: Some("छ ।") },
];

struct HardCase {
    category: &'static str,
    input: &'static str,
    expect_unchanged: bool,
    must_contain: Option<&'static str>,
}

/// Curated hard-case Nepali test suite covering homophones, honorifics, Padayog,
/// colloquial chat, multi-error sentences, clean preservation, and guard cases.
const NEPALI_HARD_CASES: &[HardCase] = &[
    // Homophones (hraswa/dirgha meaning distinctions)
    HardCase {
        category: "homophone",
        input: "म बगैँचाबाट सुन्दर फुल टिपेर ल्याएँ।",
        expect_unchanged: false,
        must_contain: Some("फूल"),
    },
    HardCase {
        category: "homophone",
        input: "तिमीले धेरै दिन पछि पानि खायौ।",
        expect_unchanged: false,
        must_contain: Some("पानी"),
    },
    // Honorific agreement
    HardCase {
        category: "honorific",
        input: "हामीले यसपाली धान रोप्नुभएन।",
        expect_unchanged: false,
        must_contain: Some("रोपेनौँ"),
    },
    HardCase {
        category: "honorific",
        input: "उनीहरू बिहानै विद्यालय गएको थियो।",
        expect_unchanged: false,
        must_contain: Some("गएका"),
    },
    HardCase {
        category: "honorific",
        input: "तपाईं भोलि कार्यालय जान्छ।",
        expect_unchanged: false,
        must_contain: None,
    },
    // Padayog (case marker / compound spacing)
    HardCase {
        category: "padayog",
        input: "नेपाल को राजधानी काठमाडौँ हो।",
        expect_unchanged: false,
        must_contain: None,
    },
    HardCase {
        category: "padayog",
        input: "घर बाट निस्केर म बजार गएँ।",
        expect_unchanged: false,
        must_contain: None,
    },
    // Colloquial chat / informal Nepali
    HardCase {
        category: "colloquial",
        input: "तिमी कहाँ जाँदै छौ?",
        expect_unchanged: true,
        must_contain: None,
    },
    HardCase {
        category: "colloquial",
        input: "खाना खायौ त?",
        expect_unchanged: true,
        must_contain: None,
    },
    // Multi-error sentences
    HardCase {
        category: "multi_error",
        input: "विध्यार्थी हरुले आजको परिक्षा राम्ररी दियो |",
        expect_unchanged: false,
        must_contain: Some("विद्यार्थी"),
    },
    HardCase {
        category: "multi_error",
        input: "अन्तराष्ट्रिय राजनितिक अध्यन आवस्यक छ|",
        expect_unchanged: false,
        must_contain: Some("अन्तर्राष्ट्रिय"),
    },
    // Clean preservation (zero-FP)
    HardCase {
        category: "clean",
        input: "नेपाल एक सुन्दर देश हो।",
        expect_unchanged: true,
        must_contain: Some("नेपाल एक सुन्दर देश हो।"),
    },
    HardCase {
        category: "clean",
        input: "तपाईं कहिले आउनु हुन्छ?",
        expect_unchanged: true,
        must_contain: None,
    },
    HardCase {
        category: "clean",
        input: "आज मौसम निकै रमाइलो छ ।",
        expect_unchanged: true,
        must_contain: Some("छ ।"),
    },
    // Guard-specific cases
    HardCase {
        category: "guard",
        input: "राजनिती र प्रतिकृया राष्टिय विषय हुन्|",
        expect_unchanged: false,
        must_contain: Some("राजनीति"),
    },
];

#[test]
fn version_constant_is_v0_1() {
    assert_eq!(BYAKARAN_VERSION, "v0.1");
}

#[test]
fn guard_handles_all_hard_guard_and_zero_fp_cases() {
    // Guard fixes
    assert_eq!(
        byakaran_guard("अन्तराष्ट्रिय राजनितिक अध्यन आवस्यक छ|"),
        "अन्तर्राष्ट्रिय राजनीतिक अध्ययन आवश्यक छ।"
    );
    assert_eq!(
        byakaran_guard("राजनिती र प्रतिकृया राष्टिय विषय हुन् |"),
        "राजनीति र प्रतिक्रिया राष्ट्रिय विषय हुन् ।"
    );
    assert_eq!(
        byakaran_guard("विध्यार्थी परिक्षा दिन गए|||"),
        "विद्यार्थी परीक्षा दिन गए।"
    );

    // Zero-FP preservation
    for &clean in &[
        "आज मौसम निकै रमाइलो छ ।",
        "साथीहरु शहर घुम्न काठमाण्डौ आए।",
        "नेपाल एक सुन्दर देश हो।",
        "तपाईं कहिले आउनु हुन्छ?",
    ] {
        assert_eq!(byakaran_guard(clean), clean);
    }
}

#[test]
fn production_129_tensor_layout_count_and_load() {
    // Verify a synthetic model with the exact production layer counts (n_enc=8, n_dec=4)
    // has exactly 129 tensors and loads cleanly.
    let cfg = ByakaranConfig {
        vocab_size: 32,
        d: 12, // divisible by n_heads=6 -> head_dim=2, kv_dim=4
        n_enc: 8,
        n_dec: 4,
        n_heads: 6,
        n_kv_heads: 2,
        ff: 24,
        d_dec_ff: None,
        max_len: 32,
        pad_id: 0,
        bos_id: 1,
        eos_id: 2,
    };
    let d = cfg.d;
    let kv_dim = cfg.kv_dim();
    let ff = cfg.ff;
    let sent_hidden = d / 2;

    let balanced = GatePolicy {
        mode: GateMode::Weighted,
        sent_threshold: 0.5,
        max_tok_threshold: None,
        weight: Some(0.5),
        span_margin: None,
        max_span_tokens: None,
        passes: None,
        default_preset: None,
    };
    let mut presets = BTreeMap::new();
    for name in ["balanced", "high_prec_90", "strict_95", "ultra_safe_97", "max_safe_98"] {
        presets.insert(name.to_string(), balanced.clone());
    }

    let mut b = Byk4Builder::new("v0.1", EmbQuant::Q8_0, cfg.clone(), balanced, presets);
    b.add_tensor(
        "tok_emb.weight",
        vec![cfg.vocab_size, d],
        DType::Q8_0,
        &quantize_q8_0(&vec![0.1; cfg.vocab_size * d]),
    );
    let ones_d = quantize_fp16(&vec![1.0; d]);
    let zq4 = |r: usize, c: usize| quantize_q4_b128(&vec![0.0; r * c]);

    for i in 0..cfg.n_enc {
        let p = format!("enc_layers.{i}");
        b.add_tensor(format!("{p}.n1.weight"), vec![d], DType::Fp16, &ones_d);
        b.add_tensor(format!("{p}.attn.q_proj.weight"), vec![d, d], DType::Q4B128, &zq4(d, d));
        b.add_tensor(format!("{p}.attn.k_proj.weight"), vec![kv_dim, d], DType::Q4B128, &zq4(kv_dim, d));
        b.add_tensor(format!("{p}.attn.v_proj.weight"), vec![kv_dim, d], DType::Q4B128, &zq4(kv_dim, d));
        b.add_tensor(format!("{p}.attn.o_proj.weight"), vec![d, d], DType::Q4B128, &zq4(d, d));
        b.add_tensor(format!("{p}.n2.weight"), vec![d], DType::Fp16, &ones_d);
        b.add_tensor(format!("{p}.ffn.w12.weight"), vec![2 * ff, d], DType::Q4B128, &zq4(2 * ff, d));
        b.add_tensor(format!("{p}.ffn.w3.weight"), vec![d, ff], DType::Q4B128, &zq4(d, ff));
    }
    b.add_tensor("enc_norm.weight", vec![d], DType::Fp16, &ones_d);
    b.add_tensor("tok_err_head.weight", vec![1, d], DType::Fp16, &quantize_fp16(&vec![0.0; d]));
    b.add_tensor("tok_err_head.bias", vec![1], DType::Fp16, &quantize_fp16(&[-3.0]));
    b.add_tensor(
        "sent_err_head.0.weight",
        vec![sent_hidden, 3 * d],
        DType::Fp16,
        &quantize_fp16(&vec![0.0; sent_hidden * 3 * d]),
    );
    b.add_tensor("sent_err_head.0.bias", vec![sent_hidden], DType::Fp16, &quantize_fp16(&vec![0.0; sent_hidden]));
    b.add_tensor("sent_err_head.2.weight", vec![1, sent_hidden], DType::Fp16, &quantize_fp16(&vec![0.0; sent_hidden]));
    b.add_tensor("sent_err_head.2.bias", vec![1], DType::Fp16, &quantize_fp16(&[-3.0]));

    for i in 0..cfg.n_dec {
        let p = format!("dec_layers.{i}");
        b.add_tensor(format!("{p}.n1.weight"), vec![d], DType::Fp16, &ones_d);
        b.add_tensor(format!("{p}.self_attn.q_proj.weight"), vec![d, d], DType::Q4B128, &zq4(d, d));
        b.add_tensor(format!("{p}.self_attn.k_proj.weight"), vec![kv_dim, d], DType::Q4B128, &zq4(kv_dim, d));
        b.add_tensor(format!("{p}.self_attn.v_proj.weight"), vec![kv_dim, d], DType::Q4B128, &zq4(kv_dim, d));
        b.add_tensor(format!("{p}.self_attn.o_proj.weight"), vec![d, d], DType::Q4B128, &zq4(d, d));
        b.add_tensor(format!("{p}.n2.weight"), vec![d], DType::Fp16, &ones_d);
        b.add_tensor(format!("{p}.cross_attn.q_proj.weight"), vec![d, d], DType::Q4B128, &zq4(d, d));
        b.add_tensor(format!("{p}.cross_attn.k_proj.weight"), vec![kv_dim, d], DType::Q4B128, &zq4(kv_dim, d));
        b.add_tensor(format!("{p}.cross_attn.v_proj.weight"), vec![kv_dim, d], DType::Q4B128, &zq4(kv_dim, d));
        b.add_tensor(format!("{p}.cross_attn.o_proj.weight"), vec![d, d], DType::Q4B128, &zq4(d, d));
        b.add_tensor(format!("{p}.n3.weight"), vec![d], DType::Fp16, &ones_d);
        b.add_tensor(format!("{p}.ffn.w12.weight"), vec![2 * ff, d], DType::Q4B128, &zq4(2 * ff, d));
        b.add_tensor(format!("{p}.ffn.w3.weight"), vec![d, ff], DType::Q4B128, &zq4(d, ff));
    }
    b.add_tensor("dec_norm.weight", vec![d], DType::Fp16, &ones_d);
    b.add_tensor("copy_q.weight", vec![d, d], DType::Fp16, &quantize_fp16(&vec![0.0; d * d]));
    b.add_tensor("copy_k.weight", vec![d, d], DType::Fp16, &quantize_fp16(&vec![0.0; d * d]));
    b.add_tensor("copy_gate.weight", vec![1, 2 * d], DType::Fp16, &quantize_fp16(&vec![0.0; 2 * d]));
    b.add_tensor("copy_gate.bias", vec![1], DType::Fp16, &quantize_fp16(&[0.0]));

    let bytes = b.finish();
    let file = tlm_byakaran::Byk4File::from_bytes(bytes.clone()).unwrap();
    assert_eq!(file.header.tensors.len(), 129);

    let model = ByakaranModel::from_bytes(bytes).unwrap();
    assert_eq!(model.gate_presets().len(), 5);
    let res = model.correct_ids(&[1, 3, 4, 5, 2], &CorrectionOptions::default()).unwrap();
    assert!(res.early_exit);
    assert_eq!(res.out_ids, vec![3, 4, 5]);
}

#[test]
fn ops_sanity_swiglu_and_rmsnorm() {
    let a = [0.5f32, -1.0, 2.0];
    let b = [1.5f32, 2.0, -0.5];
    let swiglu: Vec<f32> = a.iter().zip(b.iter()).map(|(&x, &y)| silu(x) * y).collect();
    assert!((swiglu[0] - (0.5 * sigmoid(0.5) * 1.5)).abs() < 1e-6);

    let mut out = [0.0f32; 3];
    rmsnorm(&a, &[1.0, 1.0, 1.0], &mut out);
    let mut probs = out;
    softmax_inplace(&mut probs);
    assert!((probs.iter().sum::<f32>() - 1.0).abs() < 1e-6);
}

#[test]
fn v0_1_balanced_preset_matches_golden_early_exit_decisions() {
    let presets = default_v0_1_gate_presets();
    let balanced = &presets["balanced"];
    assert_eq!(balanced.mode, GateMode::SentOnly);
    assert!((balanced.sent_threshold - 0.35).abs() < 1e-6);

    for (idx, gv) in V0_1_GOLDEN_VECTORS.iter().enumerate() {
        let early_exit = !balanced.should_decode(gv.sent_err_prob, gv.max_tok_err_prob);
        assert_eq!(
            early_exit, gv.early_exit_balanced,
            "golden #{idx} ({}) balanced early_exit mismatch",
            gv.input
        );
    }

    // Explicitly verify golden #6: raw ungated output normalizes Kathmandu, while
    // diff_verify protects "काठमाण्डौ" as intended.
    let gv6 = &V0_1_GOLDEN_VECTORS[5];
    assert_eq!(gv6.input, "नेपालको राजधानी काठमाण्डौ हो ।");
    assert_eq!(gv6.output_ungated, "नेपालको राजधानी काठमाडौँ हो ।");
    let rep = verify_word_diffs(gv6.input, gv6.output_ungated, &DiffVerifyOptions::default(), None);
    assert_eq!(rep.verified_text, "नेपालको राजधानी काठमाण्डौ हो ।");
    assert_eq!(rep.kept_count, 0);
    assert_eq!(rep.reverted_count, 1);
    assert!(rep
        .edits
        .iter()
        .any(|e| e.action == EditAction::Reverted(RevertReason::ProtectedRegionalSpelling)));
}

#[test]
fn monotonic_gate_1_mixed_sentence_per_word_protection() {
    let cases: &[(&str, &str, &str, RevertReason)] = &[
        (
            "यो फुल शहर राम्रो छ ।",
            "यो फूल सहर राम्रो छ ।",
            "यो फूल शहर राम्रो छ ।",
            RevertReason::ProtectedRegionalSpelling,
        ),
        (
            "परिक्षा काठमाण्डौ मा भयो ।",
            "परीक्षा काठमाडौँ मा भयो ।",
            "परीक्षा काठमाण्डौ मा भयो ।",
            RevertReason::ProtectedRegionalSpelling,
        ),
        (
            "मान्छेहरु फुल टिप्छन् ।",
            "मान्छेहरू फूल टिप्छन् ।",
            "मान्छेहरु फूल टिप्छन् ।",
            RevertReason::ProtectedRegionalSpelling,
        ),
        (
            "२०८२ सालमा परिक्षा भयो ।",
            "२०८३ सालमा परीक्षा भयो ।",
            "२०८२ सालमा परीक्षा भयो ।",
            RevertReason::ProtectedNumber,
        ),
        (
            "हेर्नुहोस् https://example.com र फुल छ ।",
            "हेर्नुहोस् https://exampel.com र फूल छ ।",
            "हेर्नुहोस् https://example.com र फूल छ ।",
            RevertReason::ProtectedUrl,
        ),
        (
            "सम्पर्क test@example.com मा परिक्षा छ ।",
            "सम्पर्क test@exampel.com मा परीक्षा छ ।",
            "सम्पर्क test@example.com मा परीक्षा छ ।",
            RevertReason::ProtectedUrl,
        ),
        (
            "NEB को परिक्षा सुरु भयो ।",
            "एनईबी को परीक्षा सुरु भयो ।",
            "NEB को परीक्षा सुरु भयो ।",
            RevertReason::ProtectedLatin,
        ),
    ];

    let opts = DiffVerifyOptions::default();
    for &(src, dst, expected, reason) in cases {
        let rep = verify_word_diffs(src, dst, &opts, None);
        assert_eq!(rep.verified_text, expected, "mixed-sentence mismatch for: {src}");
        assert_eq!(rep.kept_count, 1, "expected exactly 1 kept edit for: {src}");
        assert_eq!(rep.reverted_count, 1, "expected exactly 1 reverted edit for: {src}");
        assert!(
            rep.edits.iter().any(|e| e.action == EditAction::Kept),
            "expected real error edit to be Kept for: {src}"
        );
        assert!(
            rep.edits.iter().any(|e| e.action == EditAction::Reverted(reason)),
            "expected RevertReason::{reason:?} for: {src}, got {:?}",
            rep.edits
        );
    }
}

#[test]
fn monotonic_gate_2_per_span_margin_and_err_prob_reversion() {
    let src = "यो फुल र परिक्षा राम्रो छ ।";
    let dst = "यो फूल र परीक्षा राम्रो छ ।";

    let s1 = src.find("फुल").unwrap();
    let s2 = src.find("परिक्षा").unwrap();
    let d1 = dst.find("फूल").unwrap();
    let d2 = dst.find("परीक्षा").unwrap();

    let signals = SpanSignals {
        src_token_spans: vec![(s1, s1 + "फुल".len()), (s2, s2 + "परिक्षा".len())],
        tok_err_probs: vec![0.98, 0.10],
        dst_token_spans: vec![(d1, d1 + "फूल".len()), (d2, d2 + "परीक्षा".len())],
        step_p_copy: vec![0.08, 0.91],
        step_top1_margin: vec![0.85, 0.05],
    };

    let err_gate = DiffVerifyOptions {
        min_span_err_prob: Some(0.50),
        ..Default::default()
    };
    let rep_err = verify_word_diffs(src, dst, &err_gate, Some(&signals));
    assert_eq!(rep_err.verified_text, "यो फूल र परिक्षा राम्रो छ ।");
    assert_eq!(rep_err.kept_count, 1);
    assert_eq!(rep_err.reverted_count, 1);
    assert_eq!(rep_err.edits[0].action, EditAction::Kept);
    assert_eq!(
        rep_err.edits[1].action,
        EditAction::Reverted(RevertReason::LowSpanErrProb)
    );

    let margin_gate = DiffVerifyOptions {
        min_edit_margin: Some(0.40),
        ..Default::default()
    };
    let rep_margin = verify_word_diffs(src, dst, &margin_gate, Some(&signals));
    assert_eq!(rep_margin.verified_text, "यो फूल र परिक्षा राम्रो छ ।");
    assert_eq!(rep_margin.kept_count, 1);
    assert_eq!(rep_margin.reverted_count, 1);
    assert_eq!(rep_margin.edits[0].action, EditAction::Kept);
    assert_eq!(
        rep_margin.edits[1].action,
        EditAction::Reverted(RevertReason::LowEditMargin)
    );

    let copy_gate = DiffVerifyOptions {
        max_span_copy_prob: Some(0.80),
        ..Default::default()
    };
    let rep_copy = verify_word_diffs(src, dst, &copy_gate, Some(&signals));
    assert_eq!(rep_copy.verified_text, "यो फूल र परिक्षा राम्रो छ ।");
    assert_eq!(
        rep_copy.edits[1].action,
        EditAction::Reverted(RevertReason::HighCopyProb)
    );
}

#[test]
fn monotonic_gate_3_zero_fp_byakaran_guard_regression() {
    let clean_sentences = [
        "म घर जान्छु ।",
        "आज मौसम धेरै राम्रो छ ।",
        "नेपाल एक सुन्दर देश हो।",
        "तपाईं कहिले आउनु हुन्छ?",
        "तिमी कहाँ जाँदै छौ?",
        "खाना खायौ त?",
        "साथीहरु शहर घुम्न काठमाण्डौ आए।",
        "उनीहरु बिहानै विद्यालय गएका थिए ।",
        "उहाँ भोलि पोखरा जानुहुन्छ ।",
        "मान्छेहरु सहरमा बसोबास गर्छन् ।",
        "आज २०८२ सालमा NEB नतिजा 100% आयो ।",
    ];
    let mut fp_count = 0usize;
    for &sent in &clean_sentences {
        if byakaran_guard(sent) != sent {
            fp_count += 1;
        }
    }
    assert_eq!(fp_count, 0, "byakaran_guard must have 0% false positives on clean Nepali");
}

#[test]
fn monotonic_gate_4_manifest_and_golden_vector_integrity() {
    let manifest_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../scripts/byakaran-v0.1-manifest.json");
    let raw = fs::read_to_string(&manifest_path)
        .unwrap_or_else(|e| panic!("failed to read {}: {e}", manifest_path.display()));
    // Branding check: strictly zero 0.2 / v0.2 / v02 / V02 strings in manifest
    for forbidden in ["v0.2", "0.2", "v02", "V02"] {
        assert!(
            !raw.contains(forbidden),
            "manifest must not contain forbidden version string '{forbidden}'"
        );
    }
    let val: serde_json::Value = serde_json::from_str(&raw).expect("valid manifest JSON");

    assert_eq!(val["model_name"].as_str(), Some("Byakaran v0.1"));
    assert_eq!(val["version"].as_str(), Some("v0.1"));
    assert_eq!(val["artifact"].as_str(), Some("byakaran_v0.1_q4_b128_embq8.byk4"));
    assert_eq!(val["format"].as_str(), Some(BYK4_FORMAT_NAME_V2));
    assert_eq!(val["format_version"].as_u64(), Some(BYK4_FORMAT_VERSION_V2 as u64));
    assert_eq!(val["size_bytes"].as_u64(), Some(44_315_456));
    assert_eq!(
        val["sha256"].as_str(),
        Some("491c73e0c003b132d031dd778210bef9ced7ddbca03c30638ecd825eeef6ab3c"),
        "manifest must pin Byakaran v0.1 Span-Only SHA256"
    );
    assert_eq!(val["total_params"].as_u64(), Some(62_019_078));
    assert_eq!(val["n_tensors"].as_u64(), Some(137));
    assert_eq!(val["default_preset"].as_str(), Some("balanced"));
    assert_eq!(val["default_target"].as_str(), Some("v0.1"));
    assert_eq!(val["targets"]["v0.1"]["size_bytes"].as_u64(), Some(44_315_456));
    assert_eq!(
        val["targets"]["v0.1"]["sha256"].as_str(),
        Some("491c73e0c003b132d031dd778210bef9ced7ddbca03c30638ecd825eeef6ab3c"),
    );

    let presets = val["gate_presets"]
        .as_object()
        .expect("gate_presets object");
    assert_eq!(presets.len(), 4, "manifest must contain all 4 calibrated span presets");

    let expected_presets = [
        ("balanced", 0.7f64, 2.0f64),
        ("max_recall", 0.6, 1.5),
        ("high_prec_95", 0.85, 3.0),
        ("ultra_safe_97", 0.92, 4.0),
    ];
    let fallbacks = default_v0_1_span_gate_presets();
    for &(name, sent_th, span_margin) in &expected_presets {
        let p = presets
            .get(name)
            .unwrap_or_else(|| panic!("missing preset '{name}' in manifest"));
        assert!(
            (p["sent_threshold"].as_f64().unwrap() - sent_th).abs() < 1e-6,
            "preset {name} sent_threshold mismatch"
        );
        assert!(
            (p["span_margin"].as_f64().unwrap() - span_margin).abs() < 1e-6,
            "preset {name} span_margin mismatch"
        );
        let fb = fallbacks
            .get(name)
            .unwrap_or_else(|| panic!("missing fallback span preset '{name}'"));
        assert!((fb.sent_threshold as f64 - sent_th).abs() < 1e-6);
        assert!((fb.span_margin.unwrap() as f64 - span_margin).abs() < 1e-6);
    }

    assert_eq!(V0_1_GOLDEN_VECTORS.len(), 6);
    assert_eq!(V0_1_SPAN_GOLDEN_VECTORS.len(), 26);
}

#[test]
fn golden_v0_1_parity_when_model_present() {
    let Ok(model_path) = env::var("BYAKARAN_MODEL_PATH") else {
        eprintln!("skipping golden_v0_1_parity_when_model_present (BYAKARAN_MODEL_PATH unset)");
        return;
    };
    let bytes = fs::read(&model_path).expect("read BYAKARAN_MODEL_PATH");
    let model = ByakaranModel::from_bytes(bytes).expect("parse .byk4 model");
    let cfg = model.config();

    let tokenizer = env::var("BYAKARAN_TOKENIZER_PATH").ok().map(|p| {
        let json = fs::read_to_string(&p).expect("read BYAKARAN_TOKENIZER_PATH");
        BpeTokenizer::from_json_str(&json).expect("parse tokenizer.json")
    });

    if model.format_version() == BYK4_FORMAT_VERSION_V2 {
        let Some(ref tok) = tokenizer else {
            eprintln!("skipping v2 span golden parity (BYAKARAN_TOKENIZER_PATH unset)");
            return;
        };
        let opts = CorrectionOptions {
            preset: Some("balanced".to_string()),
            apply_guard: true,
            verify_word_diffs: true,
            ..Default::default()
        };
        let t_start = Instant::now();
        for gv in V0_1_SPAN_GOLDEN_VECTORS {
            let res = model
                .correct_text(tok, gv.input, &opts)
                .unwrap_or_else(|e| panic!("span golden '{}' failed: {e}", gv.id));
            assert_eq!(res.passes, 1, "span golden '{}' must run 1 pass", gv.id);
            if gv.expect_unchanged {
                assert_eq!(
                    res.text,
                    byakaran_guard(gv.input),
                    "span golden '{}' expected unchanged for: {}",
                    gv.id,
                    gv.input
                );
            }
            if let Some(sub) = gv.must_contain {
                assert!(
                    res.text.contains(sub),
                    "span golden '{}' expected '{}' in '{}' for input '{}'",
                    gv.id,
                    sub,
                    res.text,
                    gv.input
                );
            }
        }
        let elapsed_ms = t_start.elapsed().as_secs_f64() * 1000.0;
        eprintln!(
            "golden_v0_1_parity (span v2): {} vectors verified in {:.1}ms ({:.1}ms/vec)",
            V0_1_SPAN_GOLDEN_VECTORS.len(),
            elapsed_ms,
            elapsed_ms / V0_1_SPAN_GOLDEN_VECTORS.len() as f64
        );
        return;
    }

    // Raw neural parity mode (v1): verify_word_diffs = false, apply_guard = false
    let ungated_opts = CorrectionOptions {
        preset: None,
        gate_override: Some(GatePolicy {
            mode: GateMode::SentOnly,
            sent_threshold: 0.0,
            max_tok_threshold: None,
            weight: None,
            span_margin: None,
            max_span_tokens: None,
            passes: None,
            default_preset: None,
        }),
        max_passes: 1,
        apply_guard: false,
        verify_word_diffs: false,
        ..Default::default()
    };

    let balanced_raw_opts = CorrectionOptions {
        preset: Some("balanced".to_string()),
        max_passes: 1,
        apply_guard: false,
        verify_word_diffs: false,
        ..Default::default()
    };

    let t_start = Instant::now();
    for (idx, gv) in V0_1_GOLDEN_VECTORS.iter().enumerate() {
        if let Some(ref tok) = tokenizer {
            let encoded = tok.encode_wrapped(
                gv.input,
                cfg.bos_id,
                cfg.eos_id,
                DEFAULT_MAX_INPUT_TOKENS,
            );
            assert_eq!(
                encoded.as_slice(),
                gv.src_ids,
                "golden #{idx} ({}) src_ids mismatch",
                gv.input
            );
        }

        let ungated_res = model
            .correct_wrapped_ids(gv.src_ids, &ungated_opts)
            .unwrap_or_else(|e| panic!("golden #{idx} ungated failed: {e}"));

        assert!(
            !ungated_res.early_exit,
            "golden #{idx} ({}) ungated should never early-exit",
            gv.input
        );
        assert!(
            (ungated_res.sent_prob - gv.sent_err_prob).abs() < 2e-2,
            "golden #{idx} ({}) sent_err_prob mismatch: got={} expected={}",
            gv.input,
            ungated_res.sent_prob,
            gv.sent_err_prob
        );
        assert!(
            (ungated_res.max_tok_prob - gv.max_tok_err_prob).abs() < 2e-2,
            "golden #{idx} ({}) max_tok_err_prob mismatch: got={} expected={}",
            gv.input,
            ungated_res.max_tok_prob,
            gv.max_tok_err_prob
        );
        assert_eq!(
            ungated_res.out_ids.as_slice(),
            gv.pred_ids_ungated,
            "golden #{idx} ({}) pred_ids_ungated mismatch",
            gv.input
        );
        assert_eq!(ungated_res.step_p_copy.len(), ungated_res.out_ids.len());
        assert_eq!(ungated_res.step_top1_margin.len(), ungated_res.out_ids.len());

        let balanced_res = model
            .correct_wrapped_ids(gv.src_ids, &balanced_raw_opts)
            .unwrap_or_else(|e| panic!("golden #{idx} balanced failed: {e}"));
        assert_eq!(
            balanced_res.early_exit, gv.early_exit_balanced,
            "golden #{idx} ({}) early_exit_balanced mismatch",
            gv.input
        );

        if let Some(ref tok) = tokenizer {
            let text_ungated = model.correct_text(tok, gv.input, &ungated_opts).unwrap();
            assert_eq!(
                text_ungated.text, gv.output_ungated,
                "golden #{idx} ({}) output_ungated mismatch",
                gv.input
            );
            assert!(text_ungated.diff_report.is_none());

            let text_balanced = model.correct_text(tok, gv.input, &balanced_raw_opts).unwrap();
            assert_eq!(
                text_balanced.early_exit, gv.early_exit_balanced,
                "golden #{idx} ({}) text early_exit_balanced mismatch",
                gv.input
            );
            assert_eq!(
                text_balanced.text, gv.output_balanced,
                "golden #{idx} ({}) output_balanced mismatch",
                gv.input
            );

            // Also verify safe production mode (verify_word_diffs: true) protects Kathmandu variant
            // while raw ungated output produces "नेपालको राजधानी काठमाडौँ हो ।".
            if gv.input.contains("काठमाण्डौ") {
                assert_eq!(text_ungated.text, "नेपालको राजधानी काठमाडौँ हो ।");
                let safe_opts = CorrectionOptions {
                    preset: Some("balanced".to_string()),
                    verify_word_diffs: true,
                    apply_guard: true,
                    ..Default::default()
                };
                let safe_res = model.correct_text(tok, gv.input, &safe_opts).unwrap();
                assert_eq!(safe_res.text, "नेपालको राजधानी काठमाण्डौ हो ।");
                let rep = safe_res.diff_report.as_ref().expect("diff_report present");
                assert!(rep
                    .edits
                    .iter()
                    .any(|e| e.action == EditAction::Reverted(RevertReason::ProtectedRegionalSpelling)));
            }
        }
    }
    let elapsed_ms = t_start.elapsed().as_secs_f64() * 1000.0;
    eprintln!(
        "golden_v0_1_parity: {} vectors verified in {:.1}ms ({:.1}ms/vec)",
        V0_1_GOLDEN_VECTORS.len(),
        elapsed_ms,
        elapsed_ms / V0_1_GOLDEN_VECTORS.len() as f64
    );
}

#[test]
fn hard_case_nepali_suite_when_model_present() {
    let Ok(model_path) = env::var("BYAKARAN_MODEL_PATH") else {
        eprintln!("skipping hard_case_nepali_suite_when_model_present (BYAKARAN_MODEL_PATH unset)");
        return;
    };
    let Ok(tok_path) = env::var("BYAKARAN_TOKENIZER_PATH") else {
        eprintln!("skipping hard_case_nepali_suite_when_model_present (BYAKARAN_TOKENIZER_PATH unset)");
        return;
    };
    let model = ByakaranModel::from_bytes(fs::read(&model_path).expect("read model")).expect("load model");
    let tok = BpeTokenizer::from_json_str(&fs::read_to_string(&tok_path).expect("read tokenizer"))
        .expect("parse tokenizer");

    // Safe production mode: verify_word_diffs = true, apply_guard = true
    let opts = CorrectionOptions {
        preset: Some("balanced".to_string()),
        max_passes: 2,
        apply_guard: true,
        verify_word_diffs: true,
        ..Default::default()
    };

    let t_start = Instant::now();
    let mut early_exits = 0usize;
    let mut total_reverted = 0usize;
    for hc in NEPALI_HARD_CASES {
        let res = model.correct_text(&tok, hc.input, &opts).unwrap();
        assert!(!res.text.is_empty(), "[{}] empty output for: {}", hc.category, hc.input);
        assert!(res.diff_report.is_some(), "diff_report should be present in safe mode");
        if res.early_exit {
            early_exits += 1;
        }
        if let Some(ref rep) = res.diff_report {
            total_reverted += rep.reverted_count;
        }
        if hc.expect_unchanged {
            assert_eq!(
                res.text,
                byakaran_guard(hc.input),
                "[{}] expected unchanged for: {}",
                hc.category,
                hc.input
            );
        }
        if let Some(sub) = hc.must_contain {
            assert!(
                res.text.contains(sub),
                "[{}] expected '{}' in output '{}' for input '{}'",
                hc.category,
                sub,
                res.text,
                hc.input
            );
        }
    }
    let elapsed_ms = t_start.elapsed().as_secs_f64() * 1000.0;
    eprintln!(
        "hard_case_nepali_suite (safe mode): {} cases in {:.1}ms ({:.1}ms/sent, early_exits={}, reverted_edits={})",
        NEPALI_HARD_CASES.len(),
        elapsed_ms,
        elapsed_ms / NEPALI_HARD_CASES.len() as f64,
        early_exits,
        total_reverted
    );
}
