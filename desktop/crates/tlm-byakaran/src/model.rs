//! Byakaran v0.1 Transformer runtime supporting both:
//! - `.byk4` v1 (`format_version: 1`): Copy-Gated Seq2Seq with Dual-Head Error Detector and optional 2-pass refinement.
//! - `.byk4` v2 (`format_version: 2`): Span-Only Encoder Tagger + Local Span Infill Micro-Decoder (1-pass).

use crate::diff_verify::{verify_word_diffs, DiffVerifyOptions, SpanSignals, WordDiffReport};
use crate::format::{
    ByakaranConfig, Byk4Error, Byk4File, GateMode, GatePolicy, BYK4_FORMAT_VERSION_V2,
    DEFAULT_MAX_SPAN_TOKENS, DEFAULT_SPAN_MARGIN,
};
use crate::guard::{byakaran_guard, normalize_ne};
use crate::ops::{
    apply_rope_interleaved, dot_f32, rmsnorm, rope_inv_freq, sigmoid, silu, softmax_inplace,
};
use crate::quant::{dequant_fp16, embed_row, matvec, DType};
use crate::span::{default_v0_1_span_gate_presets, SpanV2Weights};
use crate::tokenizer::{BpeTokenizer, DEFAULT_MAX_INPUT_TOKENS};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Default maximum number of generated tokens per decode pass.
pub const DEFAULT_MAX_NEW_TOKENS: usize = 110;

/// Built-in fallback calibrated gate presets for Byakaran v0.1.
///
/// `.byk4` header-embedded presets remain authoritative when loaded; these values are used as
/// fallbacks when a preset name is not present in the `.byk4` header.
pub fn default_v0_1_gate_presets() -> BTreeMap<String, GatePolicy> {
    let mut presets = BTreeMap::new();
    presets.insert(
        "balanced".to_string(),
        GatePolicy {
            mode: GateMode::SentOnly,
            sent_threshold: 0.35,
            max_tok_threshold: None,
            weight: None,
            span_margin: None,
            max_span_tokens: None,
            passes: None,
            default_preset: None,
        },
    );
    presets.insert(
        "high_prec_90".to_string(),
        GatePolicy {
            mode: GateMode::SentOnly,
            sent_threshold: 0.8,
            max_tok_threshold: None,
            weight: None,
            span_margin: None,
            max_span_tokens: None,
            passes: None,
            default_preset: None,
        },
    );
    presets.insert(
        "strict_95".to_string(),
        GatePolicy {
            mode: GateMode::Weighted,
            sent_threshold: 0.96,
            max_tok_threshold: Some(0.96),
            weight: Some(0.5),
            span_margin: None,
            max_span_tokens: None,
            passes: None,
            default_preset: None,
        },
    );
    presets.insert(
        "ultra_safe_97".to_string(),
        GatePolicy {
            mode: GateMode::SentOnly,
            sent_threshold: 0.98,
            max_tok_threshold: None,
            weight: None,
            span_margin: None,
            max_span_tokens: None,
            passes: None,
            default_preset: None,
        },
    );
    presets.insert(
        "max_safe_98".to_string(),
        GatePolicy {
            mode: GateMode::Weighted,
            sent_threshold: 0.99,
            max_tok_threshold: Some(0.99),
            weight: Some(0.5),
            span_margin: None,
            max_span_tokens: None,
            passes: None,
            default_preset: None,
        },
    );
    presets
}

/// Options controlling Byakaran v0.1 inference.
#[derive(Debug, Clone)]
pub struct CorrectionOptions {
    /// Named gate preset (v2: `balanced`, `max_recall`, `high_prec_95`, `ultra_safe_97`;
    /// v1: `balanced`, `high_prec_90`, `strict_95`, `ultra_safe_97`, `max_safe_98`).
    /// When `None`, uses the model header's default `gate_policy`.
    pub preset: Option<String>,
    /// Explicit gate policy override (takes precedence over `preset` when set).
    pub gate_override: Option<GatePolicy>,
    /// Optional sentence error probability threshold override (applies to both v1 and v2).
    pub sent_threshold: Option<f32>,
    /// Optional per-token log-probability margin override for `.byk4` v2 Span-Only tagger.
    pub span_margin: Option<f32>,
    /// Maximum number of refinement passes (`1` or `2`; v2 always runs 1 pass). Defaults to `1`.
    pub max_passes: usize,
    /// Maximum generated tokens per pass (v1 Seq2Seq). Defaults to `110`.
    pub max_new_tokens: usize,
    /// Whether to apply `byakaran_guard()` in `correct_text`. Defaults to `true`.
    pub apply_guard: bool,
    /// Whether to apply word-level diff verification & protected-span gating in `correct_text`.
    /// Defaults to `true` (set to `false` for raw neural golden-vector parity comparisons).
    pub verify_word_diffs: bool,
    /// Optional allowlist of custom proper nouns / words that must never be altered.
    pub protected_words: Vec<String>,
    /// Optional per-span encoder error probability floor; reverts edited spans whose aligned
    /// source tokens' max `tok_err_prob` is below this threshold.
    pub min_span_err_prob: Option<f32>,
    /// Optional per-span decoder margin floor; reverts edited spans whose aligned decoded
    /// tokens' mean `(p_top1 - p_top2)` margin is below this threshold.
    pub min_edit_margin: Option<f32>,
    /// Optional per-span copy-gate ceiling; reverts edited spans whose aligned decoded
    /// tokens' mean `p_copy` exceeds this threshold.
    pub max_span_copy_prob: Option<f32>,
}

impl Default for CorrectionOptions {
    fn default() -> Self {
        Self {
            preset: None,
            gate_override: None,
            sent_threshold: None,
            span_margin: None,
            max_passes: 1,
            max_new_tokens: DEFAULT_MAX_NEW_TOKENS,
            apply_guard: true,
            verify_word_diffs: true,
            protected_words: Vec::new(),
            min_span_err_prob: None,
            min_edit_margin: None,
            max_span_copy_prob: None,
        }
    }
}

/// Output of `ByakaranModel::correct_ids`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IdCorrectionResult {
    /// Output content token IDs (stripped of `{pad, bos, eos}`).
    pub out_ids: Vec<u32>,
    /// Sentence-level error probability from pass 1.
    pub sent_prob: f32,
    /// Max token-level error probability over content tokens from pass 1.
    pub max_tok_prob: f32,
    /// Per-content-token encoder error probabilities from pass 1.
    pub tok_err_probs: Vec<f32>,
    /// Per-decode-step Pointer-Generator copy-gate probability (aligned with `out_ids`).
    pub step_p_copy: Vec<f32>,
    /// Per-decode-step `p_final[top1] - p_final[top2]` probability margin (aligned with `out_ids`).
    pub step_top1_margin: Vec<f32>,
    /// `true` if pass 1 early-exited without running the decoder.
    pub early_exit: bool,
    /// Number of passes executed (`1` or `2`).
    pub passes: usize,
}

/// Output of `ByakaranModel::correct_text`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TextCorrectionResult {
    pub text: String,
    pub src_ids: Vec<u32>,
    pub out_ids: Vec<u32>,
    pub sent_prob: f32,
    pub max_tok_prob: f32,
    pub tok_err_probs: Vec<f32>,
    pub step_p_copy: Vec<f32>,
    pub step_top1_margin: Vec<f32>,
    pub early_exit: bool,
    pub passes: usize,
    pub diff_report: Option<WordDiffReport>,
}

/// Alias for `TextCorrectionResult`.
pub type CorrectionResult = TextCorrectionResult;

/// Reference to a quantized 2D weight matrix inside the `.byk4` payload buffer.
#[derive(Debug, Clone, Copy)]
pub(crate) struct QuantWeight {
    pub(crate) offset: usize,
    pub(crate) nbytes: usize,
    pub(crate) rows: usize,
    pub(crate) cols: usize,
    pub(crate) dtype: DType,
}

impl QuantWeight {
    pub(crate) fn slice<'a>(&self, file: &'a Byk4File) -> &'a [u8] {
        let start = file.payload_base_offset + self.offset;
        &file.as_bytes()[start..start + self.nbytes]
    }
}

pub(crate) struct EncLayer {
    pub(crate) n1: Vec<f32>,
    pub(crate) q_proj: QuantWeight,
    pub(crate) k_proj: QuantWeight,
    pub(crate) v_proj: QuantWeight,
    pub(crate) o_proj: QuantWeight,
    pub(crate) n2: Vec<f32>,
    pub(crate) w12: QuantWeight,
    pub(crate) w3: QuantWeight,
}

pub(crate) struct DecLayer {
    pub(crate) n1: Vec<f32>,
    pub(crate) self_q: QuantWeight,
    pub(crate) self_k: QuantWeight,
    pub(crate) self_v: QuantWeight,
    pub(crate) self_o: QuantWeight,
    pub(crate) n2: Vec<f32>,
    pub(crate) cross_q: QuantWeight,
    pub(crate) cross_k: QuantWeight,
    pub(crate) cross_v: QuantWeight,
    pub(crate) cross_o: QuantWeight,
    pub(crate) n3: Vec<f32>,
    pub(crate) w12: QuantWeight,
    pub(crate) w3: QuantWeight,
}

struct Fp16Linear {
    weight: Vec<f32>, // [rows, cols]
    bias: Option<Vec<f32>>,
    rows: usize,
    cols: usize,
}

impl Fp16Linear {
    fn matvec(&self, x: &[f32], out: &mut [f32]) {
        debug_assert_eq!(x.len(), self.cols);
        debug_assert_eq!(out.len(), self.rows);
        for (r, slot) in out.iter_mut().enumerate() {
            let row = &self.weight[r * self.cols..(r + 1) * self.cols];
            let mut acc = dot_f32(row, x);
            if let Some(ref b) = self.bias {
                acc += b[r];
            }
            *slot = acc;
        }
    }
}

struct Seq2SeqV1Weights {
    tok_emb: QuantWeight,
    enc_layers: Vec<EncLayer>,
    enc_norm: Vec<f32>,
    tok_err_head: Fp16Linear,
    sent_err_0: Fp16Linear,
    sent_err_2: Fp16Linear,
    dec_layers: Vec<DecLayer>,
    dec_norm: Vec<f32>,
    copy_q: Fp16Linear,
    copy_k: Fp16Linear,
    copy_gate: Fp16Linear,
}

enum ModelBackend {
    Seq2SeqV1(Box<Seq2SeqV1Weights>),
    SpanV2(Box<SpanV2Weights>),
}

/// Pure-Rust Byakaran v0.1 runtime loaded from a `.byk4` v1 or v2 binary file.
pub struct ByakaranModel {
    file: Byk4File,
    backend: ModelBackend,
    inv_freq: Vec<f32>,
}

pub(crate) fn load_quant_weight(
    file: &Byk4File,
    name: &str,
    expected_shape: [usize; 2],
    expected_dtype: Option<DType>,
) -> Result<QuantWeight, Byk4Error> {
    let (meta, _) = file.tensor_bytes(name)?;
    if meta.shape != expected_shape {
        return Err(Byk4Error::ShapeMismatch {
            name: name.to_string(),
            expected: expected_shape.to_vec(),
            actual: meta.shape.clone(),
        });
    }
    if let Some(dt) = expected_dtype {
        if meta.dtype != dt {
            return Err(Byk4Error::DTypeMismatch {
                name: name.to_string(),
                expected: dt,
                actual: meta.dtype,
            });
        }
    }
    let n_elems = expected_shape[0] * expected_shape[1];
    let min_bytes = meta.dtype.expected_nbytes(n_elems);
    if meta.nbytes < min_bytes {
        return Err(Byk4Error::InvalidConfig(format!(
            "tensor '{name}' nbytes ({}) < expected ({min_bytes})",
            meta.nbytes
        )));
    }
    Ok(QuantWeight {
        offset: meta.offset,
        nbytes: meta.nbytes,
        rows: expected_shape[0],
        cols: expected_shape[1],
        dtype: meta.dtype,
    })
}

pub(crate) fn load_fp16_vec(
    file: &Byk4File,
    name: &str,
    expected_len: usize,
) -> Result<Vec<f32>, Byk4Error> {
    let (meta, bytes) = file.tensor_bytes(name)?;
    if meta.dtype != DType::Fp16 {
        return Err(Byk4Error::DTypeMismatch {
            name: name.to_string(),
            expected: DType::Fp16,
            actual: meta.dtype,
        });
    }
    let total: usize = meta.shape.iter().product();
    if total != expected_len {
        return Err(Byk4Error::ShapeMismatch {
            name: name.to_string(),
            expected: vec![expected_len],
            actual: meta.shape.clone(),
        });
    }
    if bytes.len() < expected_len * 2 {
        return Err(Byk4Error::InvalidConfig(format!(
            "fp16 tensor '{name}' too short: {} < {}",
            bytes.len(),
            expected_len * 2
        )));
    }
    Ok(dequant_fp16(bytes, expected_len))
}

fn load_fp16_linear(
    file: &Byk4File,
    w_name: &str,
    b_name: Option<&str>,
    expected_rows: Option<usize>,
    expected_cols: usize,
) -> Result<Fp16Linear, Byk4Error> {
    let (meta, bytes) = file.tensor_bytes(w_name)?;
    if meta.dtype != DType::Fp16 {
        return Err(Byk4Error::DTypeMismatch {
            name: w_name.to_string(),
            expected: DType::Fp16,
            actual: meta.dtype,
        });
    }
    if meta.shape.len() != 2 || meta.shape[1] != expected_cols {
        return Err(Byk4Error::ShapeMismatch {
            name: w_name.to_string(),
            expected: vec![expected_rows.unwrap_or(0), expected_cols],
            actual: meta.shape.clone(),
        });
    }
    let rows = meta.shape[0];
    if let Some(er) = expected_rows {
        if rows != er {
            return Err(Byk4Error::ShapeMismatch {
                name: w_name.to_string(),
                expected: vec![er, expected_cols],
                actual: meta.shape.clone(),
            });
        }
    }
    let n_elems = rows * expected_cols;
    if bytes.len() < n_elems * 2 {
        return Err(Byk4Error::InvalidConfig(format!(
            "fp16 linear '{w_name}' too short: {} < {}",
            bytes.len(),
            n_elems * 2
        )));
    }
    let weight = dequant_fp16(bytes, n_elems);
    let bias = match b_name {
        Some(bn) => Some(load_fp16_vec(file, bn, rows)?),
        None => None,
    };
    Ok(Fp16Linear {
        weight,
        bias,
        rows,
        cols: expected_cols,
    })
}

impl ByakaranModel {
    /// Load a Byakaran v0.1 model from raw `.byk4` (v1 or v2) bytes (native & WASM).
    pub fn from_bytes(bytes: Vec<u8>) -> Result<Self, Byk4Error> {
        let file = Byk4File::from_bytes(bytes)?;
        let inv_freq = rope_inv_freq(file.header.config.head_dim());

        let backend = match file.header.format_version {
            BYK4_FORMAT_VERSION_V2 => ModelBackend::SpanV2(Box::new(SpanV2Weights::load(&file)?)),
            _ => ModelBackend::Seq2SeqV1(Box::new(Self::load_v1(&file)?)),
        };

        Ok(Self {
            file,
            backend,
            inv_freq,
        })
    }

    fn load_v1(file: &Byk4File) -> Result<Seq2SeqV1Weights, Byk4Error> {
        let cfg = &file.header.config;
        let d = cfg.d;
        let kv_dim = cfg.kv_dim();
        let ff = cfg.ff;

        let tok_emb = load_quant_weight(
            file,
            "tok_emb.weight",
            [cfg.vocab_size, d],
            Some(file.header.emb_quant.as_dtype()),
        )?;

        let mut enc_layers = Vec::with_capacity(cfg.n_enc);
        for i in 0..cfg.n_enc {
            let p = format!("enc_layers.{i}");
            enc_layers.push(EncLayer {
                n1: load_fp16_vec(file, &format!("{p}.n1.weight"), d)?,
                q_proj: load_quant_weight(file, &format!("{p}.attn.q_proj.weight"), [d, d], Some(DType::Q4B128))?,
                k_proj: load_quant_weight(file, &format!("{p}.attn.k_proj.weight"), [kv_dim, d], Some(DType::Q4B128))?,
                v_proj: load_quant_weight(file, &format!("{p}.attn.v_proj.weight"), [kv_dim, d], Some(DType::Q4B128))?,
                o_proj: load_quant_weight(file, &format!("{p}.attn.o_proj.weight"), [d, d], Some(DType::Q4B128))?,
                n2: load_fp16_vec(file, &format!("{p}.n2.weight"), d)?,
                w12: load_quant_weight(file, &format!("{p}.ffn.w12.weight"), [2 * ff, d], Some(DType::Q4B128))?,
                w3: load_quant_weight(file, &format!("{p}.ffn.w3.weight"), [d, ff], Some(DType::Q4B128))?,
            });
        }

        let enc_norm = load_fp16_vec(file, "enc_norm.weight", d)?;
        let tok_err_head = load_fp16_linear(file, "tok_err_head.weight", Some("tok_err_head.bias"), Some(1), d)?;
        let sent_err_0 = load_fp16_linear(file, "sent_err_head.0.weight", Some("sent_err_head.0.bias"), None, 3 * d)?;
        let sent_hidden = sent_err_0.rows;
        let sent_err_2 = load_fp16_linear(
            file,
            "sent_err_head.2.weight",
            Some("sent_err_head.2.bias"),
            Some(1),
            sent_hidden,
        )?;

        let mut dec_layers = Vec::with_capacity(cfg.n_dec);
        for i in 0..cfg.n_dec {
            let p = format!("dec_layers.{i}");
            dec_layers.push(DecLayer {
                n1: load_fp16_vec(file, &format!("{p}.n1.weight"), d)?,
                self_q: load_quant_weight(file, &format!("{p}.self_attn.q_proj.weight"), [d, d], Some(DType::Q4B128))?,
                self_k: load_quant_weight(file, &format!("{p}.self_attn.k_proj.weight"), [kv_dim, d], Some(DType::Q4B128))?,
                self_v: load_quant_weight(file, &format!("{p}.self_attn.v_proj.weight"), [kv_dim, d], Some(DType::Q4B128))?,
                self_o: load_quant_weight(file, &format!("{p}.self_attn.o_proj.weight"), [d, d], Some(DType::Q4B128))?,
                n2: load_fp16_vec(file, &format!("{p}.n2.weight"), d)?,
                cross_q: load_quant_weight(file, &format!("{p}.cross_attn.q_proj.weight"), [d, d], Some(DType::Q4B128))?,
                cross_k: load_quant_weight(file, &format!("{p}.cross_attn.k_proj.weight"), [kv_dim, d], Some(DType::Q4B128))?,
                cross_v: load_quant_weight(file, &format!("{p}.cross_attn.v_proj.weight"), [kv_dim, d], Some(DType::Q4B128))?,
                cross_o: load_quant_weight(file, &format!("{p}.cross_attn.o_proj.weight"), [d, d], Some(DType::Q4B128))?,
                n3: load_fp16_vec(file, &format!("{p}.n3.weight"), d)?,
                w12: load_quant_weight(file, &format!("{p}.ffn.w12.weight"), [2 * ff, d], Some(DType::Q4B128))?,
                w3: load_quant_weight(file, &format!("{p}.ffn.w3.weight"), [d, ff], Some(DType::Q4B128))?,
            });
        }

        let dec_norm = load_fp16_vec(file, "dec_norm.weight", d)?;
        let copy_q = load_fp16_linear(file, "copy_q.weight", None, Some(d), d)?;
        let copy_k = load_fp16_linear(file, "copy_k.weight", None, Some(d), d)?;
        let copy_gate = load_fp16_linear(file, "copy_gate.weight", Some("copy_gate.bias"), Some(1), 2 * d)?;

        Ok(Seq2SeqV1Weights {
            tok_emb,
            enc_layers,
            enc_norm,
            tok_err_head,
            sent_err_0,
            sent_err_2,
            dec_layers,
            dec_norm,
            copy_q,
            copy_k,
            copy_gate,
        })
    }

    /// Binary container format version (`1` = Seq2Seq, `2` = Span-Only Tagger + Infill).
    pub fn format_version(&self) -> u32 {
        self.file.header.format_version
    }

    /// Model architecture config.
    pub fn config(&self) -> &ByakaranConfig {
        &self.file.header.config
    }

    /// Model version tag recorded in the `.byk4` header.
    pub fn model_version(&self) -> &str {
        &self.file.header.model_version
    }

    /// Default gate policy from the `.byk4` header.
    pub fn default_gate_policy(&self) -> &GatePolicy {
        &self.file.header.gate_policy
    }

    /// Named gate presets available in the `.byk4` header.
    pub fn gate_presets(&self) -> &BTreeMap<String, GatePolicy> {
        &self.file.header.gate_presets
    }

    /// Resolve a gate policy from `CorrectionOptions`.
    ///
    /// Precedence:
    /// 1. `opts.gate_override` (if set)
    /// 2. `.byk4` header-embedded `gate_presets[name]` (authoritative when present)
    /// 3. Built-in Byakaran v0.1 fallback preset for the loaded format version
    /// 4. `.byk4` header default `gate_policy` (when `opts.preset` is `None`)
    ///
    /// Finally applies `opts.sent_threshold` and `opts.span_margin` overrides if set.
    pub fn resolve_gate_policy(&self, opts: &CorrectionOptions) -> Result<GatePolicy, String> {
        let mut policy = if let Some(ref ov) = opts.gate_override {
            ov.clone()
        } else if let Some(ref name) = opts.preset {
            if let Some(p) = self.file.header.gate_presets.get(name) {
                p.clone()
            } else {
                let fallbacks = if self.format_version() == BYK4_FORMAT_VERSION_V2 {
                    default_v0_1_span_gate_presets()
                } else {
                    default_v0_1_gate_presets()
                };
                if let Some(p) = fallbacks.get(name) {
                    p.clone()
                } else {
                    let mut avail: Vec<&str> = self
                        .file
                        .header
                        .gate_presets
                        .keys()
                        .map(String::as_str)
                        .collect();
                    for k in fallbacks.keys() {
                        if !avail.contains(&k.as_str()) {
                            avail.push(k.as_str());
                        }
                    }
                    avail.sort_unstable();
                    return Err(format!(
                        "unknown gate preset '{name}' (available: {})",
                        avail.join(", ")
                    ));
                }
            }
        } else {
            self.file.header.gate_policy.clone()
        };

        if let Some(st) = opts.sent_threshold {
            policy.sent_threshold = st;
        }
        if let Some(sm) = opts.span_margin {
            policy.span_margin = Some(sm);
        }
        if self.format_version() == BYK4_FORMAT_VERSION_V2 {
            if policy.span_margin.is_none() {
                policy.span_margin = Some(
                    self.file
                        .header
                        .gate_policy
                        .span_margin
                        .unwrap_or(DEFAULT_SPAN_MARGIN),
                );
            }
            if policy.max_span_tokens.is_none() {
                policy.max_span_tokens = Some(
                    self.file
                        .header
                        .gate_policy
                        .max_span_tokens
                        .unwrap_or(DEFAULT_MAX_SPAN_TOKENS),
                );
            }
        }
        Ok(policy)
    }

    /// Wrap content token IDs as `[bos_id] + ids[:110] + [eos_id]`.
    pub fn wrap_ids(&self, content_ids: &[u32]) -> Vec<u32> {
        let cfg = self.config();
        let take = content_ids.len().min(DEFAULT_MAX_INPUT_TOKENS);
        let mut out = Vec::with_capacity(take + 2);
        out.push(cfg.bos_id);
        out.extend_from_slice(&content_ids[..take]);
        out.push(cfg.eos_id);
        out
    }

    /// Strip `{pad_id, bos_id, eos_id}` from a token ID sequence.
    pub fn strip_special_ids(&self, ids: &[u32]) -> Vec<u32> {
        let cfg = self.config();
        ids.iter()
            .copied()
            .filter(|&id| id != cfg.pad_id && id != cfg.bos_id && id != cfg.eos_id)
            .collect()
    }

    /// Run Byakaran v0.1 correction on token IDs.
    ///
    /// Accepts either already-wrapped `[bos_id, ..., eos_id]` IDs or raw content IDs
    /// (which are automatically wrapped with `[bos_id] + ids[:110] + [eos_id]`).
    pub fn correct_ids(&self, src_ids: &[u32], opts: &CorrectionOptions) -> Result<IdCorrectionResult, String> {
        let cfg = self.config();
        let wrapped = if src_ids.len() >= 2
            && src_ids.first() == Some(&cfg.bos_id)
            && src_ids.last() == Some(&cfg.eos_id)
        {
            src_ids.to_vec()
        } else {
            self.wrap_ids(src_ids)
        };
        self.correct_wrapped_ids(&wrapped, opts)
    }

    /// Run Byakaran v0.1 correction on an explicitly wrapped `[bos_id, ..., eos_id]` sequence.
    pub fn correct_wrapped_ids(
        &self,
        wrapped_src_ids: &[u32],
        opts: &CorrectionOptions,
    ) -> Result<IdCorrectionResult, String> {
        let policy = self.resolve_gate_policy(opts)?;
        if wrapped_src_ids.is_empty() {
            return Ok(IdCorrectionResult {
                out_ids: Vec::new(),
                sent_prob: 0.0,
                max_tok_prob: 0.0,
                tok_err_probs: Vec::new(),
                step_p_copy: Vec::new(),
                step_top1_margin: Vec::new(),
                early_exit: true,
                passes: 1,
            });
        }

        match &self.backend {
            ModelBackend::SpanV2(span_weights) => {
                // `.byk4` v2 Span-Only always runs 1 pass.
                Ok(span_weights.run_single_pass(&self.file, &self.inv_freq, wrapped_src_ids, &policy))
            }
            ModelBackend::Seq2SeqV1(v1) => {
                let max_passes = opts.max_passes.clamp(1, 2);
                let pass1 = self.run_single_pass_v1(v1, wrapped_src_ids, &policy, opts.max_new_tokens);

                if max_passes >= 2 && !pass1.early_exit {
                    let content_src = self.strip_special_ids(wrapped_src_ids);
                    if pass1.out_ids != content_src && !pass1.out_ids.is_empty() {
                        let pass2_wrapped = self.wrap_ids(&pass1.out_ids);
                        let pass2 =
                            self.run_single_pass_v1(v1, &pass2_wrapped, &policy, opts.max_new_tokens);
                        let (out_ids, step_p_copy, step_top1_margin) = if pass2.early_exit {
                            (pass1.out_ids, pass1.step_p_copy, pass1.step_top1_margin)
                        } else {
                            (pass2.out_ids, pass2.step_p_copy, pass2.step_top1_margin)
                        };
                        return Ok(IdCorrectionResult {
                            out_ids,
                            sent_prob: pass1.sent_prob,
                            max_tok_prob: pass1.max_tok_prob,
                            tok_err_probs: pass1.tok_err_probs,
                            step_p_copy,
                            step_top1_margin,
                            early_exit: false,
                            passes: 2,
                        });
                    }
                }

                Ok(pass1)
            }
        }
    }

    /// Run Byakaran v0.1 correction on UTF-8 Nepali text using a `BpeTokenizer`.
    pub fn correct_text(
        &self,
        tokenizer: &BpeTokenizer,
        text: &str,
        opts: &CorrectionOptions,
    ) -> Result<TextCorrectionResult, String> {
        let cfg = self.config();
        let is_v2 = self.format_version() == BYK4_FORMAT_VERSION_V2;
        let enc_input = if is_v2 {
            normalize_ne(text)
        } else {
            text.to_string()
        };
        let src_ids =
            tokenizer.encode_wrapped(&enc_input, cfg.bos_id, cfg.eos_id, DEFAULT_MAX_INPUT_TOKENS);
        let res = self.correct_wrapped_ids(&src_ids, opts)?;
        let (decoded, dst_token_spans) = if res.early_exit {
            // Preserve original text on early exit (then optionally run diff verify + guard)
            (text.to_string(), Vec::new())
        } else if is_v2 {
            let (raw_dec, spans) = tokenizer.decode_with_spans(&res.out_ids, true);
            (normalize_ne(&raw_dec), spans)
        } else {
            tokenizer.decode_with_spans(&res.out_ids, true)
        };

        let (verified, diff_report) = if opts.verify_word_diffs {
            if res.early_exit || decoded == text {
                let rep = WordDiffReport::unchanged(&decoded);
                (decoded, Some(rep))
            } else {
                let content_src_ids = self.strip_special_ids(&src_ids);
                let src_token_spans = tokenizer.token_byte_spans_in_text(text, &content_src_ids);
                let signals = SpanSignals {
                    src_token_spans,
                    tok_err_probs: res.tok_err_probs.clone(),
                    dst_token_spans,
                    step_p_copy: res.step_p_copy.clone(),
                    step_top1_margin: res.step_top1_margin.clone(),
                };
                let diff_opts = DiffVerifyOptions {
                    protected_words: opts.protected_words.clone(),
                    min_span_err_prob: opts.min_span_err_prob,
                    min_edit_margin: opts.min_edit_margin,
                    max_span_copy_prob: opts.max_span_copy_prob,
                };
                let rep = verify_word_diffs(text, &decoded, &diff_opts, Some(&signals));
                let verified_text = rep.verified_text.clone();
                (verified_text, Some(rep))
            }
        } else {
            (decoded, None)
        };

        let paani_safe = restore_unambiguous_nepali_guards(text, &restore_unambiguous_paani(text, &verified));
        let final_text = if opts.apply_guard {
            byakaran_guard(&paani_safe)
        } else {
            paani_safe
        };

        Ok(TextCorrectionResult {
            text: final_text,
            src_ids,
            out_ids: res.out_ids,
            sent_prob: res.sent_prob,
            max_tok_prob: res.max_tok_prob,
            tok_err_probs: res.tok_err_probs,
            step_p_copy: res.step_p_copy,
            step_top1_margin: res.step_top1_margin,
            early_exit: res.early_exit,
            passes: res.passes,
            diff_report,
        })
    }

    fn run_single_pass_v1(
        &self,
        v1: &Seq2SeqV1Weights,
        src_ids: &[u32],
        policy: &GatePolicy,
        max_new_tokens: usize,
    ) -> IdCorrectionResult {
        let enc_out = self.encode_v1(v1, src_ids);
        let (sent_prob, max_tok_prob, tok_err_probs) = self.detect_errors_v1(v1, src_ids, &enc_out);

        if !policy.should_decode(sent_prob, max_tok_prob) {
            return IdCorrectionResult {
                out_ids: self.strip_special_ids(src_ids),
                sent_prob,
                max_tok_prob,
                tok_err_probs,
                step_p_copy: Vec::new(),
                step_top1_margin: Vec::new(),
                early_exit: true,
                passes: 1,
            };
        }

        let (out_ids, step_p_copy, step_top1_margin) =
            self.decode_greedy_v1(v1, src_ids, &enc_out, max_new_tokens);
        IdCorrectionResult {
            out_ids,
            sent_prob,
            max_tok_prob,
            tok_err_probs,
            step_p_copy,
            step_top1_margin,
            early_exit: false,
            passes: 1,
        }
    }

    #[inline]
    fn matvec_q(&self, w: QuantWeight, x: &[f32], out: &mut [f32]) {
        matvec(w.slice(&self.file), w.dtype, w.rows, w.cols, x, out);
    }

    #[inline]
    fn lookup_emb_v1(&self, v1: &Seq2SeqV1Weights, token_id: u32, out: &mut [f32]) {
        let idx = (token_id as usize).min(v1.tok_emb.rows.saturating_sub(1));
        embed_row(
            v1.tok_emb.slice(&self.file),
            v1.tok_emb.dtype,
            idx,
            v1.tok_emb.cols,
            out,
        );
    }

    /// Run the full v1 encoder stack and return flattened `[Ts, d]` `enc_out`.
    fn encode_v1(&self, v1: &Seq2SeqV1Weights, src_ids: &[u32]) -> Vec<f32> {
        let cfg = self.config();
        let ts = src_ids.len();
        let d = cfg.d;
        let kv_dim = cfg.kv_dim();
        let n_heads = cfg.n_heads;
        let n_kv_heads = cfg.n_kv_heads;
        let head_dim = cfg.head_dim();
        let group_size = n_heads / n_kv_heads;
        let scale = 1.0f32 / (head_dim as f32).sqrt();
        let ff = cfg.ff;

        let mut x = vec![0.0f32; ts * d];
        for (t, &id) in src_ids.iter().enumerate() {
            self.lookup_emb_v1(v1, id, &mut x[t * d..(t + 1) * d]);
        }

        let mut norm_buf = vec![0.0f32; ts * d];
        let mut q = vec![0.0f32; ts * d];
        let mut k = vec![0.0f32; ts * kv_dim];
        let mut v = vec![0.0f32; ts * kv_dim];
        let mut attn_concat = vec![0.0f32; d];
        let mut proj = vec![0.0f32; d];
        let mut scores = vec![0.0f32; ts];
        let mut w12_out = vec![0.0f32; 2 * ff];
        let mut swiglu_buf = vec![0.0f32; ff];

        for layer in &v1.enc_layers {
            // 1. Pre-norm + QKV projections + RoPE
            for t in 0..ts {
                rmsnorm(&x[t * d..(t + 1) * d], &layer.n1, &mut norm_buf[t * d..(t + 1) * d]);
                let xn = &norm_buf[t * d..(t + 1) * d];
                self.matvec_q(layer.q_proj, xn, &mut q[t * d..(t + 1) * d]);
                self.matvec_q(layer.k_proj, xn, &mut k[t * kv_dim..(t + 1) * kv_dim]);
                self.matvec_q(layer.v_proj, xn, &mut v[t * kv_dim..(t + 1) * kv_dim]);

                for h in 0..n_heads {
                    apply_rope_interleaved(
                        &mut q[t * d + h * head_dim..t * d + (h + 1) * head_dim],
                        t,
                        &self.inv_freq,
                    );
                }
                for kvh in 0..n_kv_heads {
                    apply_rope_interleaved(
                        &mut k[t * kv_dim + kvh * head_dim..t * kv_dim + (kvh + 1) * head_dim],
                        t,
                        &self.inv_freq,
                    );
                }
            }

            // 2. Bidirectional GQA + o_proj + residual
            for t in 0..ts {
                for h in 0..n_heads {
                    let kvh = h / group_size;
                    let qh = &q[t * d + h * head_dim..t * d + (h + 1) * head_dim];
                    for s in 0..ts {
                        if src_ids[s] == cfg.pad_id {
                            scores[s] = f32::NEG_INFINITY;
                        } else {
                            let kh = &k[s * kv_dim + kvh * head_dim..s * kv_dim + (kvh + 1) * head_dim];
                            scores[s] = dot_f32(qh, kh) * scale;
                        }
                    }
                    softmax_inplace(&mut scores);

                    let out_h = &mut attn_concat[h * head_dim..(h + 1) * head_dim];
                    out_h.fill(0.0);
                    for (s, &w) in scores.iter().enumerate() {
                        let vh = &v[s * kv_dim + kvh * head_dim..s * kv_dim + (kvh + 1) * head_dim];
                        for j in 0..head_dim {
                            out_h[j] += w * vh[j];
                        }
                    }
                }
                self.matvec_q(layer.o_proj, &attn_concat, &mut proj);
                let xt = &mut x[t * d..(t + 1) * d];
                for j in 0..d {
                    xt[j] += proj[j];
                }
            }

            // 3. Pre-norm + SwiGLU FFN + residual
            for t in 0..ts {
                rmsnorm(&x[t * d..(t + 1) * d], &layer.n2, &mut norm_buf[t * d..(t + 1) * d]);
                self.matvec_q(layer.w12, &norm_buf[t * d..(t + 1) * d], &mut w12_out);
                for j in 0..ff {
                    swiglu_buf[j] = silu(w12_out[j]) * w12_out[ff + j];
                }
                self.matvec_q(layer.w3, &swiglu_buf, &mut proj);
                let xt = &mut x[t * d..(t + 1) * d];
                for j in 0..d {
                    xt[j] += proj[j];
                }
            }
        }

        // Final encoder RMSNorm
        for t in 0..ts {
            rmsnorm(&x[t * d..(t + 1) * d], &v1.enc_norm, &mut norm_buf[t * d..(t + 1) * d]);
        }
        norm_buf
    }

    /// Dual-head error detector returning `(sent_prob, max_tok_prob, content_tok_err_probs)`.
    fn detect_errors_v1(&self, v1: &Seq2SeqV1Weights, src_ids: &[u32], enc_out: &[f32]) -> (f32, f32, Vec<f32>) {
        let cfg = self.config();
        let ts = src_ids.len();
        let d = cfg.d;

        let mut tok_logits = Vec::with_capacity(ts);
        let mut valid_indices = Vec::with_capacity(ts);
        let mut tok_err_probs = Vec::with_capacity(ts);
        let mut max_tok_prob = 0.0f32;
        let mut single = [0.0f32; 1];

        for (t, &id) in src_ids.iter().enumerate() {
            let h = &enc_out[t * d..(t + 1) * d];
            v1.tok_err_head.matvec(h, &mut single);
            let logit = single[0];
            tok_logits.push(logit);

            if id != cfg.pad_id {
                valid_indices.push(t);
            }
            if id != cfg.pad_id && id != cfg.bos_id && id != cfg.eos_id {
                let p = sigmoid(logit);
                tok_err_probs.push(p);
                if p > max_tok_prob {
                    max_tok_prob = p;
                }
            }
        }

        if valid_indices.is_empty() {
            return (0.0, 0.0, tok_err_probs);
        }

        let mut mean_pool = vec![0.0f32; d];
        let mut max_pool = vec![f32::NEG_INFINITY; d];
        let mut valid_logits = Vec::with_capacity(valid_indices.len());

        for &t in &valid_indices {
            let h = &enc_out[t * d..(t + 1) * d];
            for j in 0..d {
                mean_pool[j] += h[j];
                if h[j] > max_pool[j] {
                    max_pool[j] = h[j];
                }
            }
            valid_logits.push(tok_logits[t]);
        }
        let inv_n = 1.0 / (valid_indices.len() as f32);
        for v in &mut mean_pool {
            *v *= inv_n;
        }

        softmax_inplace(&mut valid_logits);
        let mut err_pool = vec![0.0f32; d];
        for (&t, &w) in valid_indices.iter().zip(valid_logits.iter()) {
            let h = &enc_out[t * d..(t + 1) * d];
            for j in 0..d {
                err_pool[j] += w * h[j];
            }
        }

        let mut concat = Vec::with_capacity(3 * d);
        concat.extend_from_slice(&mean_pool);
        concat.extend_from_slice(&max_pool);
        concat.extend_from_slice(&err_pool);

        let mut hidden = vec![0.0f32; v1.sent_err_0.rows];
        v1.sent_err_0.matvec(&concat, &mut hidden);
        for v in &mut hidden {
            *v = silu(*v);
        }
        let mut sent_logit = [0.0f32; 1];
        v1.sent_err_2.matvec(&hidden, &mut sent_logit);
        let sent_prob = sigmoid(sent_logit[0]);

        (sent_prob, max_tok_prob, tok_err_probs)
    }

    /// KV-cached greedy decoder with Pointer-Generator copy gate in `f32`.
    /// Returns `(out_ids, step_p_copy, step_top1_margin)`.
    fn decode_greedy_v1(
        &self,
        v1: &Seq2SeqV1Weights,
        src_ids: &[u32],
        enc_out: &[f32],
        max_new_tokens: usize,
    ) -> (Vec<u32>, Vec<f32>, Vec<f32>) {
        let cfg = self.config();
        let ts = src_ids.len();
        let d = cfg.d;
        let kv_dim = cfg.kv_dim();
        let n_heads = cfg.n_heads;
        let n_kv_heads = cfg.n_kv_heads;
        let head_dim = cfg.head_dim();
        let group_size = n_heads / n_kv_heads;
        let attn_scale = 1.0f32 / (head_dim as f32).sqrt();
        let copy_scale = 1.0f32 / (d as f32).sqrt();
        let ff = cfg.ff;
        let vocab_size = cfg.vocab_size;

        // 1. Precompute copy_k_proj = copy_k(enc_out) [Ts, d]
        let mut copy_k_proj = vec![0.0f32; ts * d];
        for s in 0..ts {
            v1.copy_k
                .matvec(&enc_out[s * d..(s + 1) * d], &mut copy_k_proj[s * d..(s + 1) * d]);
        }

        // 2. Precompute cross-attention K/V caches for each decoder layer [Ts, kv_dim]
        let mut cross_k_cache: Vec<Vec<f32>> = Vec::with_capacity(cfg.n_dec);
        let mut cross_v_cache: Vec<Vec<f32>> = Vec::with_capacity(cfg.n_dec);
        for layer in &v1.dec_layers {
            let mut ck = vec![0.0f32; ts * kv_dim];
            let mut cv = vec![0.0f32; ts * kv_dim];
            for s in 0..ts {
                let es = &enc_out[s * d..(s + 1) * d];
                self.matvec_q(layer.cross_k, es, &mut ck[s * kv_dim..(s + 1) * kv_dim]);
                self.matvec_q(layer.cross_v, es, &mut cv[s * kv_dim..(s + 1) * kv_dim]);
            }
            cross_k_cache.push(ck);
            cross_v_cache.push(cv);
        }

        // 3. Allocate self-attention KV caches [n_dec][step * kv_dim]
        let cap_steps = max_new_tokens.min(cfg.max_len);
        let mut self_k_cache: Vec<Vec<f32>> = (0..cfg.n_dec)
            .map(|_| Vec::with_capacity(cap_steps * kv_dim))
            .collect();
        let mut self_v_cache: Vec<Vec<f32>> = (0..cfg.n_dec)
            .map(|_| Vec::with_capacity(cap_steps * kv_dim))
            .collect();

        // Reusable step buffers
        let mut x = vec![0.0f32; d];
        let mut norm_buf = vec![0.0f32; d];
        let mut q = vec![0.0f32; d];
        let mut k_step = vec![0.0f32; kv_dim];
        let mut v_step = vec![0.0f32; kv_dim];
        let mut attn_concat = vec![0.0f32; d];
        let mut proj = vec![0.0f32; d];
        let mut w12_out = vec![0.0f32; 2 * ff];
        let mut swiglu_buf = vec![0.0f32; ff];
        let mut self_scores = Vec::with_capacity(cap_steps);
        let mut cross_scores = vec![0.0f32; ts];

        let mut y_norm = vec![0.0f32; d];
        let mut p_final = vec![0.0f32; vocab_size];
        let mut cq = vec![0.0f32; d];
        let mut copy_scores = vec![0.0f32; ts];
        let mut copy_ctx = vec![0.0f32; d];
        let mut gate_in = vec![0.0f32; 2 * d];
        let mut gate_out = [0.0f32; 1];

        let mut out_ids = Vec::with_capacity(cap_steps);
        let mut step_p_copy = Vec::with_capacity(cap_steps);
        let mut step_top1_margin = Vec::with_capacity(cap_steps);
        let mut cur_tok = cfg.bos_id;

        for step in 0..cap_steps {
            self.lookup_emb_v1(v1, cur_tok, &mut x);

            for (l_idx, layer) in v1.dec_layers.iter().enumerate() {
                // (a) Causal self-attention with RoPE at pos = step
                rmsnorm(&x, &layer.n1, &mut norm_buf);
                self.matvec_q(layer.self_q, &norm_buf, &mut q);
                self.matvec_q(layer.self_k, &norm_buf, &mut k_step);
                self.matvec_q(layer.self_v, &norm_buf, &mut v_step);

                for h in 0..n_heads {
                    apply_rope_interleaved(
                        &mut q[h * head_dim..(h + 1) * head_dim],
                        step,
                        &self.inv_freq,
                    );
                }
                for kvh in 0..n_kv_heads {
                    apply_rope_interleaved(
                        &mut k_step[kvh * head_dim..(kvh + 1) * head_dim],
                        step,
                        &self.inv_freq,
                    );
                }

                self_k_cache[l_idx].extend_from_slice(&k_step);
                self_v_cache[l_idx].extend_from_slice(&v_step);

                let past_len = step + 1;
                self_scores.resize(past_len, 0.0);
                let sk = &self_k_cache[l_idx];
                let sv = &self_v_cache[l_idx];

                for h in 0..n_heads {
                    let kvh = h / group_size;
                    let qh = &q[h * head_dim..(h + 1) * head_dim];
                    for t_past in 0..past_len {
                        let kh = &sk[t_past * kv_dim + kvh * head_dim..t_past * kv_dim + (kvh + 1) * head_dim];
                        self_scores[t_past] = dot_f32(qh, kh) * attn_scale;
                    }
                    softmax_inplace(&mut self_scores);
                    let out_h = &mut attn_concat[h * head_dim..(h + 1) * head_dim];
                    out_h.fill(0.0);
                    for (t_past, &w) in self_scores.iter().enumerate() {
                        let vh = &sv[t_past * kv_dim + kvh * head_dim..t_past * kv_dim + (kvh + 1) * head_dim];
                        for j in 0..head_dim {
                            out_h[j] += w * vh[j];
                        }
                    }
                }
                self.matvec_q(layer.self_o, &attn_concat, &mut proj);
                for j in 0..d {
                    x[j] += proj[j];
                }

                // (b) Cross-attention (NO RoPE)
                rmsnorm(&x, &layer.n2, &mut norm_buf);
                self.matvec_q(layer.cross_q, &norm_buf, &mut q);
                let ck = &cross_k_cache[l_idx];
                let cv = &cross_v_cache[l_idx];

                for h in 0..n_heads {
                    let kvh = h / group_size;
                    let qh = &q[h * head_dim..(h + 1) * head_dim];
                    for s in 0..ts {
                        if src_ids[s] == cfg.pad_id {
                            cross_scores[s] = f32::NEG_INFINITY;
                        } else {
                            let kh = &ck[s * kv_dim + kvh * head_dim..s * kv_dim + (kvh + 1) * head_dim];
                            cross_scores[s] = dot_f32(qh, kh) * attn_scale;
                        }
                    }
                    softmax_inplace(&mut cross_scores);
                    let out_h = &mut attn_concat[h * head_dim..(h + 1) * head_dim];
                    out_h.fill(0.0);
                    for (s, &w) in cross_scores.iter().enumerate() {
                        let vh = &cv[s * kv_dim + kvh * head_dim..s * kv_dim + (kvh + 1) * head_dim];
                        for j in 0..head_dim {
                            out_h[j] += w * vh[j];
                        }
                    }
                }
                self.matvec_q(layer.cross_o, &attn_concat, &mut proj);
                for j in 0..d {
                    x[j] += proj[j];
                }

                // (c) SwiGLU FFN
                rmsnorm(&x, &layer.n3, &mut norm_buf);
                self.matvec_q(layer.w12, &norm_buf, &mut w12_out);
                for j in 0..ff {
                    swiglu_buf[j] = silu(w12_out[j]) * w12_out[ff + j];
                }
                self.matvec_q(layer.w3, &swiglu_buf, &mut proj);
                for j in 0..d {
                    x[j] += proj[j];
                }
            }

            // Final decoder RMSNorm
            rmsnorm(&x, &v1.dec_norm, &mut y_norm);

            // Pointer-Generator Copy Gate in f32:
            // 1. gen_logits = y_norm @ tok_emb.T (direct quantized matvec) -> p_gen = softmax(gen_logits)
            self.matvec_q(v1.tok_emb, &y_norm, &mut p_final);
            softmax_inplace(&mut p_final);

            // 2. cq = copy_q(y_norm); scores = (cq @ copy_k_proj.T) / sqrt(d); copy_attn = softmax(scores)
            v1.copy_q.matvec(&y_norm, &mut cq);
            for s in 0..ts {
                if src_ids[s] == cfg.pad_id {
                    copy_scores[s] = f32::NEG_INFINITY;
                } else {
                    copy_scores[s] = dot_f32(&cq, &copy_k_proj[s * d..(s + 1) * d]) * copy_scale;
                }
            }
            softmax_inplace(&mut copy_scores);

            // 3. copy_ctx = sum_s(copy_attn[s] * enc_out[s])
            copy_ctx.fill(0.0);
            for (s, &w) in copy_scores.iter().enumerate() {
                let es = &enc_out[s * d..(s + 1) * d];
                for j in 0..d {
                    copy_ctx[j] += w * es[j];
                }
            }

            // 4. p_copy = sigmoid(copy_gate(concat(y_norm, copy_ctx)))
            gate_in[..d].copy_from_slice(&y_norm);
            gate_in[d..].copy_from_slice(&copy_ctx);
            v1.copy_gate.matvec(&gate_in, &mut gate_out);
            let p_copy = sigmoid(gate_out[0]);

            // 5. p_final = (1 - p_copy) * p_gen; p_final[src_ids[s]] += p_copy * copy_attn[s]
            let gen_scale = 1.0 - p_copy;
            for v in &mut p_final {
                *v *= gen_scale;
            }
            for (s, &sid) in src_ids.iter().enumerate() {
                let idx = sid as usize;
                if idx < vocab_size {
                    p_final[idx] += p_copy * copy_scores[s];
                }
            }

            // 6. Greedy argmax + top1-top2 margin
            let mut best_id = 0u32;
            let mut best_p = f32::NEG_INFINITY;
            let mut second_p = f32::NEG_INFINITY;
            for (idx, &p) in p_final.iter().enumerate() {
                if p > best_p {
                    second_p = best_p;
                    best_p = p;
                    best_id = idx as u32;
                } else if p > second_p {
                    second_p = p;
                }
            }

            if best_id == cfg.eos_id {
                break;
            }
            let margin = if second_p.is_finite() {
                (best_p - second_p).max(0.0)
            } else {
                best_p.max(0.0)
            };
            out_ids.push(best_id);
            step_p_copy.push(p_copy);
            step_top1_margin.push(margin);
            cur_tok = best_id;
        }

        (out_ids, step_p_copy, step_top1_margin)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::format::{Byk4Builder, EmbQuant, GateMode};
    use crate::quant::{quantize_fp16, quantize_q4_b128, quantize_q8_0};

    /// Build a valid synthetic tiny `.byk4` model with all required tensors.
    fn build_synthetic_byk4(emb_quant: EmbQuant, sent_bias: f32, copy_bias: f32) -> Vec<u8> {
        let cfg = ByakaranConfig {
            vocab_size: 16,
            d: 8,
            n_enc: 1,
            n_dec: 1,
            n_heads: 2,
            n_kv_heads: 1,
            ff: 16,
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

        let default_policy = GatePolicy {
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
        presets.insert("balanced".into(), default_policy.clone());
        presets.insert(
            "strict_95".into(),
            GatePolicy {
                mode: GateMode::AndDecode,
                sent_threshold: 0.95,
                max_tok_threshold: Some(0.9),
                weight: None,
                span_margin: None,
                max_span_tokens: None,
                passes: None,
                default_preset: None,
            },
        );

        let mut b = Byk4Builder::new("v0.1", emb_quant, cfg.clone(), default_policy, presets);

        // Distinct embeddings per token
        let mut emb = vec![0.0f32; cfg.vocab_size * d];
        for r in 0..cfg.vocab_size {
            for c in 0..d {
                emb[r * d + c] = (((r * 7 + c * 3) as f32).sin()) * 0.5;
            }
        }
        // Make EOS (id=2) and token 5 strong and distinct
        for c in 0..d {
            emb[2 * d + c] = if c == 0 { 1.0 } else { 0.0 };
            emb[5 * d + c] = if c == 1 { 1.0 } else { 0.0 };
        }
        let emb_bytes = match emb_quant {
            EmbQuant::Q8_0 => quantize_q8_0(&emb),
            EmbQuant::Q4B128 => quantize_q4_b128(&emb),
        };
        b.add_tensor("tok_emb.weight", vec![cfg.vocab_size, d], emb_quant.as_dtype(), &emb_bytes);

        let ones_d = quantize_fp16(&vec![1.0f32; d]);
        let zero_q4 = |rows: usize, cols: usize| quantize_q4_b128(&vec![0.0f32; rows * cols]);

        // Encoder layer 0
        b.add_tensor("enc_layers.0.n1.weight", vec![d], DType::Fp16, &ones_d);
        b.add_tensor("enc_layers.0.attn.q_proj.weight", vec![d, d], DType::Q4B128, &zero_q4(d, d));
        b.add_tensor("enc_layers.0.attn.k_proj.weight", vec![kv_dim, d], DType::Q4B128, &zero_q4(kv_dim, d));
        b.add_tensor("enc_layers.0.attn.v_proj.weight", vec![kv_dim, d], DType::Q4B128, &zero_q4(kv_dim, d));
        b.add_tensor("enc_layers.0.attn.o_proj.weight", vec![d, d], DType::Q4B128, &zero_q4(d, d));
        b.add_tensor("enc_layers.0.n2.weight", vec![d], DType::Fp16, &ones_d);
        b.add_tensor("enc_layers.0.ffn.w12.weight", vec![2 * ff, d], DType::Q4B128, &zero_q4(2 * ff, d));
        b.add_tensor("enc_layers.0.ffn.w3.weight", vec![d, ff], DType::Q4B128, &zero_q4(d, ff));
        b.add_tensor("enc_norm.weight", vec![d], DType::Fp16, &ones_d);

        // Error detector heads
        b.add_tensor("tok_err_head.weight", vec![1, d], DType::Fp16, &quantize_fp16(&vec![0.0; d]));
        b.add_tensor("tok_err_head.bias", vec![1], DType::Fp16, &quantize_fp16(&[sent_bias]));
        b.add_tensor(
            "sent_err_head.0.weight",
            vec![sent_hidden, 3 * d],
            DType::Fp16,
            &quantize_fp16(&vec![0.0; sent_hidden * 3 * d]),
        );
        b.add_tensor("sent_err_head.0.bias", vec![sent_hidden], DType::Fp16, &quantize_fp16(&vec![0.0; sent_hidden]));
        b.add_tensor("sent_err_head.2.weight", vec![1, sent_hidden], DType::Fp16, &quantize_fp16(&vec![0.0; sent_hidden]));
        b.add_tensor("sent_err_head.2.bias", vec![1], DType::Fp16, &quantize_fp16(&[sent_bias]));

        // Decoder layer 0
        b.add_tensor("dec_layers.0.n1.weight", vec![d], DType::Fp16, &ones_d);
        b.add_tensor("dec_layers.0.self_attn.q_proj.weight", vec![d, d], DType::Q4B128, &zero_q4(d, d));
        b.add_tensor("dec_layers.0.self_attn.k_proj.weight", vec![kv_dim, d], DType::Q4B128, &zero_q4(kv_dim, d));
        b.add_tensor("dec_layers.0.self_attn.v_proj.weight", vec![kv_dim, d], DType::Q4B128, &zero_q4(kv_dim, d));
        b.add_tensor("dec_layers.0.self_attn.o_proj.weight", vec![d, d], DType::Q4B128, &zero_q4(d, d));
        b.add_tensor("dec_layers.0.n2.weight", vec![d], DType::Fp16, &ones_d);
        b.add_tensor("dec_layers.0.cross_attn.q_proj.weight", vec![d, d], DType::Q4B128, &zero_q4(d, d));
        b.add_tensor("dec_layers.0.cross_attn.k_proj.weight", vec![kv_dim, d], DType::Q4B128, &zero_q4(kv_dim, d));
        b.add_tensor("dec_layers.0.cross_attn.v_proj.weight", vec![kv_dim, d], DType::Q4B128, &zero_q4(kv_dim, d));
        b.add_tensor("dec_layers.0.cross_attn.o_proj.weight", vec![d, d], DType::Q4B128, &zero_q4(d, d));
        b.add_tensor("dec_layers.0.n3.weight", vec![d], DType::Fp16, &ones_d);
        b.add_tensor("dec_layers.0.ffn.w12.weight", vec![2 * ff, d], DType::Q4B128, &zero_q4(2 * ff, d));
        b.add_tensor("dec_layers.0.ffn.w3.weight", vec![d, ff], DType::Q4B128, &zero_q4(d, ff));
        b.add_tensor("dec_norm.weight", vec![d], DType::Fp16, &ones_d);

        // Copy gate
        b.add_tensor("copy_q.weight", vec![d, d], DType::Fp16, &quantize_fp16(&vec![0.0; d * d]));
        b.add_tensor("copy_k.weight", vec![d, d], DType::Fp16, &quantize_fp16(&vec![0.0; d * d]));
        b.add_tensor("copy_gate.weight", vec![1, 2 * d], DType::Fp16, &quantize_fp16(&vec![0.0; 2 * d]));
        b.add_tensor("copy_gate.bias", vec![1], DType::Fp16, &quantize_fp16(&[copy_bias]));

        b.finish()
    }

    #[test]
    fn synthetic_model_early_exit_q8_and_q4() {
        for emb_q in [EmbQuant::Q8_0, EmbQuant::Q4B128] {
            // Negative bias => sigmoid(-5.0) ~ 0.0067 < 0.5 => early exit
            let bytes = build_synthetic_byk4(emb_q, -5.0, 0.0);
            let model = ByakaranModel::from_bytes(bytes).expect("load synthetic model");
            let opts = CorrectionOptions::default();
            let res = model.correct_ids(&[1, 4, 5, 6, 2], &opts).unwrap();
            assert!(res.early_exit);
            assert_eq!(res.out_ids, vec![4, 5, 6]);
            assert!(res.sent_prob < 0.02);
            assert!(res.max_tok_prob < 0.02);
            assert_eq!(res.passes, 1);
        }
    }

    #[test]
    fn synthetic_model_decode_and_copy_gate_and_2pass() {
        // Positive bias => triggers decode; strong positive copy_bias => copy gate dominates
        // When src_ids has repeated token 5 many times, scatter-add makes token 5 win, then
        // EOS or max_new_tokens stops.
        let bytes = build_synthetic_byk4(EmbQuant::Q8_0, 5.0, 8.0);
        let model = ByakaranModel::from_bytes(bytes).expect("load synthetic model");
        let mut opts = CorrectionOptions {
            max_new_tokens: 4,
            max_passes: 2,
            ..Default::default()
        };
        let res = model.correct_ids(&[1, 5, 5, 5, 5, 2], &opts).unwrap();
        assert!(!res.early_exit);
        assert!(res.sent_prob > 0.99);
        // Copy attention is uniform across [1,5,5,5,5,2], so scatter-add gives 4/6 weight to id 5!
        assert_eq!(res.out_ids, vec![5, 5, 5, 5]);
        // Pass 1 output [5,5,5,5] equals content_src [5,5,5,5], so pass 2 is not needed
        assert_eq!(res.passes, 1);

        // If src has [1, 4, 5, 5, 5, 2], pass 1 outputs [5, 5, 5, 5] != [4, 5, 5, 5], triggering pass 2!
        let res2 = model.correct_ids(&[1, 4, 5, 5, 5, 2], &opts).unwrap();
        assert_eq!(res2.passes, 2);

        // Unknown preset returns clean error
        opts.preset = Some("does_not_exist".into());
        assert!(model.correct_ids(&[1, 4, 2], &opts).is_err());
    }

    #[test]
    fn fallback_presets_match_v0_1_and_header_takes_precedence() {
        let fallbacks = default_v0_1_gate_presets();
        assert_eq!(fallbacks.len(), 5);
        assert_eq!(
            fallbacks["balanced"],
            GatePolicy {
                mode: GateMode::SentOnly,
                sent_threshold: 0.35,
                max_tok_threshold: None,
                weight: None,
                span_margin: None,
                max_span_tokens: None,
                passes: None,
                default_preset: None,
            }
        );
        assert_eq!(
            fallbacks["high_prec_90"],
            GatePolicy {
                mode: GateMode::SentOnly,
                sent_threshold: 0.8,
                max_tok_threshold: None,
                weight: None,
                span_margin: None,
                max_span_tokens: None,
                passes: None,
                default_preset: None,
            }
        );
        assert_eq!(
            fallbacks["strict_95"],
            GatePolicy {
                mode: GateMode::Weighted,
                sent_threshold: 0.96,
                max_tok_threshold: Some(0.96),
                weight: Some(0.5),
                span_margin: None,
                max_span_tokens: None,
                passes: None,
                default_preset: None,
            }
        );
        assert_eq!(
            fallbacks["ultra_safe_97"],
            GatePolicy {
                mode: GateMode::SentOnly,
                sent_threshold: 0.98,
                max_tok_threshold: None,
                weight: None,
                span_margin: None,
                max_span_tokens: None,
                passes: None,
                default_preset: None,
            }
        );
        assert_eq!(
            fallbacks["max_safe_98"],
            GatePolicy {
                mode: GateMode::Weighted,
                sent_threshold: 0.99,
                max_tok_threshold: Some(0.99),
                weight: Some(0.5),
                span_margin: None,
                max_span_tokens: None,
                passes: None,
                default_preset: None,
            }
        );

        // Synthetic model only defines "balanced" (Weighted 0.5) and "strict_95" (AndDecode 0.95)
        // in its header. Header-embedded presets must remain authoritative, while missing presets
        // (e.g. "high_prec_90", "ultra_safe_97", "max_safe_98") fall back to built-in v0.1 values.
        let bytes = build_synthetic_byk4(EmbQuant::Q8_0, -5.0, 0.0);
        let model = ByakaranModel::from_bytes(bytes).expect("load synthetic model");

        let header_strict = model
            .resolve_gate_policy(&CorrectionOptions {
                preset: Some("strict_95".into()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(header_strict.mode, GateMode::AndDecode);
        assert!((header_strict.sent_threshold - 0.95).abs() < 1e-6);

        let fallback_ultra = model
            .resolve_gate_policy(&CorrectionOptions {
                preset: Some("ultra_safe_97".into()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(fallback_ultra, fallbacks["ultra_safe_97"]);
    }
}


fn is_paani_water_or_rain_cue(tok: &str) -> bool {
    const PREFIXES: &[&str] = &[
        "पर्", "परे", "पर्यो", "पिउ", "पिए", "पिय", "खा", "तातो", "चिसो",
        "शुद्ध", "सफा", "ग्लास", "बोतल", "धारा", "खोला", "नदी", "वर्षा",
        "झरी", "कुवा", "इनार", "ट्याङ्की", "उमाल", "बग", "हल्का", "भारी",
    ];
    PREFIXES.iter().any(|p| tok.starts_with(p))
}

/// Guard against neural collapse of `पानि`/`पानी` ("water/rain") into `पनि` ("also").
/// 1. `पानि` (aa-kar + hraswa i-kar) is never a valid Nepali word — it is always misspelled `पानी`.
/// 2. Valid `पानी` adjacent to a water/rain cue (e.g. `पानी परेको छ`, `चिसो पानी`) must not be
///    corrupted into `पनि`.
fn restore_unambiguous_paani(src: &str, candidate: &str) -> String {
    let has_misspelled = src.contains("पानि");
    let has_valid_paani = src.contains("पानी");
    if !has_misspelled && !has_valid_paani {
        return candidate.to_string();
    }
    let src_words: Vec<&str> = src.split_whitespace().collect();
    let dst_words: Vec<&str> = candidate.split_whitespace().collect();
    let punct: &[char] = &['।', ',', '?', '!', ';', ':'];
    if src_words.len() == dst_words.len() {
        let mut fixed = Vec::with_capacity(dst_words.len());
        let mut changed = false;
        for (i, (sw, dw)) in src_words.iter().zip(dst_words.iter()).enumerate() {
            let sb = sw.trim_end_matches(punct);
            let db = dw.trim_end_matches(punct);
            let dp = &dw[db.len()..];
            let restore_misspelled = sb == "पानि" && (db == "पनि" || db == "पानि");
            let restore_valid = sb == "पानी" && db == "पनि" && {
                let prev_cue = i > 0
                    && is_paani_water_or_rain_cue(src_words[i - 1].trim_end_matches(punct));
                let next_cue = i + 1 < src_words.len()
                    && is_paani_water_or_rain_cue(src_words[i + 1].trim_end_matches(punct));
                prev_cue || next_cue
            };
            if restore_misspelled || restore_valid {
                fixed.push(format!("पानी{dp}"));
                changed = true;
            } else {
                fixed.push((*dw).to_string());
            }
        }
        if changed {
            return fixed.join(" ");
        }
    } else if has_misspelled
        && src_words.iter().any(|w| w.trim_end_matches(punct) == "पानि")
        && !candidate.contains("पानी")
    {
        // Fallback when word count shifted (e.g. Padayog join like दिन पछि -> दिनपछि)
        let mut fixed = Vec::with_capacity(dst_words.len());
        let mut changed = false;
        for dw in &dst_words {
            let db = dw.trim_end_matches(punct);
            let dp = &dw[db.len()..];
            if !changed && (db == "पनि" || db == "पानि") {
                fixed.push(format!("पानी{dp}"));
                changed = true;
            } else {
                fixed.push((*dw).to_string());
            }
        }
        if changed {
            return fixed.join(" ");
        }
    }
    candidate.to_string()
}

fn has_dative_experiencer_predicate(text: &str) -> bool {
    const CUES: &[&str] = &[
        "मन पर्", "मन लाग", "चाहि", "थाहा", "खानु छ", "जानु छ", "गर्नु छ",
        "भोक लाग", "तिर्खा लाग", "निद्रा लाग", "डर लाग", "दुःख लाग", "रमाइलो लाग",
    ];
    CUES.iter().any(|c| text.contains(c))
}

/// Zero-FP Nepali structural guards on top of neural span/seq2seq output:
/// 1. Never corrupt valid dative `मलाई` -> `मेरो` in dative-experiencer clauses (e.g. `मलाई ... मन पर्छ।`).
/// 2. Normalize unambiguous misspelled `मलाइ` -> `मलाई` when the micro-decoder garbles it (e.g. `मैलेलाइ`)
///    and prevent spurious `खानु छ -> खानु छु` agreement corruption on the same clause.
fn restore_unambiguous_nepali_guards(src: &str, candidate: &str) -> String {
    let mut out = candidate.to_string();
    let punct: &[char] = &['।', ',', '?', '!', ';', ':'];

    // Guard 1: valid `मलाई` -> `मेरो` in dative-experiencer clauses
    if src.contains("मलाई") && out.contains("मेरो") && has_dative_experiencer_predicate(src) {
        let sws: Vec<&str> = src.split_whitespace().collect();
        let dws: Vec<&str> = out.split_whitespace().collect();
        if sws.len() == dws.len() {
            let mut fixed = Vec::with_capacity(dws.len());
            let mut changed = false;
            for (sw, dw) in sws.iter().zip(dws.iter()) {
                let sb = sw.trim_end_matches(punct);
                let db = dw.trim_end_matches(punct);
                let dp = &dw[db.len()..];
                if sb == "मलाई" && db == "मेरो" {
                    fixed.push(format!("मलाई{dp}"));
                    changed = true;
                } else {
                    fixed.push((*dw).to_string());
                }
            }
            if changed {
                out = fixed.join(" ");
            }
        }
    }

    // Guard 2: misspelled `मलाइ` -> garbled `मैलेलाइ` (or left unfixed `मलाइ`)
    if src.contains("मलाइ") {
        let sws: Vec<&str> = src.split_whitespace().collect();
        let dws: Vec<&str> = out.split_whitespace().collect();
        if sws.len() == dws.len() {
            let mut fixed = Vec::with_capacity(dws.len());
            let mut changed = false;
            let mut fixed_malai = false;
            for (sw, dw) in sws.iter().zip(dws.iter()) {
                let sb = sw.trim_end_matches(punct);
                let db = dw.trim_end_matches(punct);
                let dp = &dw[db.len()..];
                if sb == "मलाइ" && (db == "मलाइ" || db == "मैलेलाइ" || db == "मैलेलाई") {
                    fixed.push(format!("मलाई{dp}"));
                    changed = true;
                    fixed_malai = true;
                } else if fixed_malai && sb == "छ" && db == "छु" && (src.contains("खानु छ") || src.contains("जानु छ") || src.contains("गर्नु छ")) {
                    fixed.push(format!("छ{dp}"));
                    changed = true;
                } else {
                    fixed.push((*dw).to_string());
                }
            }
            if changed {
                out = fixed.join(" ");
            }
        }
    }

    out
}
