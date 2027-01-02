//! `.byk4` v2 Span-Only Encoder Tagger + Local Span Infill Micro-Decoder for Byakaran v0.1.
//!
//! Architecture (`byakaran_span_q4_b128_v2`, `format_version: 2`, 137 tensors):
//! - Stage A: 12-layer bidirectional GQA encoder with interleaved RoPE & SwiGLU,
//!   attention+mean-pooled sentence error gate (`sent_pool_q` + `sent_err_head`),
//!   and 5-op per-token tagger (`KEEP`, `REPLACE_B`, `REPLACE_I`, `DELETE`, `INSERT_AFTER`)
//!   with per-token log-probability margin gating.
//! - Stage B: 2-layer KV-cached local span infill micro-decoder with precomputed cross-attention
//!   K/V reused across all spans in a sentence, conditioned on `[h[s], h[e-1], mean(h[s:e]), h[s-1], h[e]]`
//!   plus `span_op_emb[op]`.
//! - Dynamic per-tensor `dtype` dispatch (`q4_b128`, `q8_0`, `fp16`), supporting `fp16` `k_proj`/`v_proj`.

use crate::format::{
    Byk4Error, Byk4File, GatePolicy, DEFAULT_MAX_SPAN_TOKENS, DEFAULT_SPAN_MARGIN,
};
use crate::model::{
    load_fp16_vec, load_quant_weight, DecLayer, EncLayer, IdCorrectionResult, QuantWeight,
};
use crate::ops::{
    apply_rope_interleaved, dot_f32, log_softmax, rmsnorm, sigmoid, silu, softmax_inplace,
};
use crate::quant::{embed_row, matvec};
use std::collections::{BTreeMap, HashMap};

/// Tag constants for the 5-op span tagger.
pub const TAG_KEEP: u8 = 0;
pub const TAG_REPLACE_B: u8 = 1;
pub const TAG_REPLACE_I: u8 = 2;
pub const TAG_DELETE: u8 = 3;
pub const TAG_INSERT_AFTER: u8 = 4;

/// A single span edit extracted from per-token predicted tags.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpanEdit {
    /// Operation tag (`TAG_REPLACE_B` = 1 or `TAG_INSERT_AFTER` = 4).
    pub op: u8,
    /// Inclusive start token index in `src_seq`.
    pub start: usize,
    /// Exclusive end token index in `src_seq`.
    pub end: usize,
}

/// Built-in fallback calibrated gate presets for Byakaran v0.1 Span-Only (`.byk4` v2).
///
/// `.byk4` header-embedded presets remain authoritative when loaded; these values are used as
/// fallbacks when a preset name is not present in the `.byk4` header.
pub fn default_v0_1_span_gate_presets() -> BTreeMap<String, GatePolicy> {
    let mut presets = BTreeMap::new();
    presets.insert("balanced".to_string(), GatePolicy::span_tagger(0.7, 2.0));
    presets.insert("max_recall".to_string(), GatePolicy::span_tagger(0.6, 1.5));
    presets.insert("high_prec_95".to_string(), GatePolicy::span_tagger(0.85, 3.0));
    presets.insert("ultra_safe_97".to_string(), GatePolicy::span_tagger(0.92, 4.0));
    presets
}

/// Extract infill spans `(op, start, end)` from per-token predicted tags (`length L`).
///
/// Rules:
/// - `TAG_REPLACE_B (1)` (if `0 < i < L-1`): consume consecutive `TAG_REPLACE_I (2)` while `< L-1`,
///   emit `(1, i, j)`, advance `i = j`.
/// - `TAG_INSERT_AFTER (4)` (if `i < L-1`): emit `(4, i, i + 1)`, advance `i += 1`.
/// - Orphan `TAG_REPLACE_I (2)` (if `0 < i < L-1`): treat as `TAG_REPLACE_B`, consume consecutive `2`
///   while `< L-1`, emit `(1, i, j)`, advance `i = j`.
/// - `TAG_DELETE (3)` and `TAG_KEEP (0)`: no infill span emitted, advance `i += 1`.
pub fn extract_spans_from_tags(pred_tags: &[u8]) -> Vec<SpanEdit> {
    let len = pred_tags.len();
    if len < 2 {
        return Vec::new();
    }
    let mut spans = Vec::new();
    let mut i = 0usize;
    while i < len {
        match pred_tags[i] {
            TAG_REPLACE_B if i > 0 && i + 1 < len => {
                let mut j = i + 1;
                while j + 1 < len && pred_tags[j] == TAG_REPLACE_I {
                    j += 1;
                }
                spans.push(SpanEdit {
                    op: TAG_REPLACE_B,
                    start: i,
                    end: j,
                });
                i = j;
            }
            TAG_INSERT_AFTER if i + 1 < len => {
                spans.push(SpanEdit {
                    op: TAG_INSERT_AFTER,
                    start: i,
                    end: i + 1,
                });
                i += 1;
            }
            TAG_REPLACE_I if i > 0 && i + 1 < len => {
                let mut j = i + 1;
                while j + 1 < len && pred_tags[j] == TAG_REPLACE_I {
                    j += 1;
                }
                spans.push(SpanEdit {
                    op: TAG_REPLACE_B,
                    start: i,
                    end: j,
                });
                i = j;
            }
            _ => {
                i += 1;
            }
        }
    }
    spans
}

/// Reconstruct content token IDs from `src_seq` (`[BOS, ..., EOS]`), `pred_tags`, and
/// `span_replacements` keyed by `(op, start_index)`.
///
/// Never emits `BOS` (`index 0`) or `EOS` (`index L-1`).
pub fn apply_span_edits(
    src_seq: &[u32],
    pred_tags: &[u8],
    span_replacements: &HashMap<(u8, usize), Vec<u32>>,
) -> Vec<u32> {
    let len = src_seq.len();
    debug_assert_eq!(len, pred_tags.len());
    if len == 0 {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(len);
    let mut i = 0usize;
    while i < len {
        match pred_tags[i] {
            TAG_KEEP => {
                if i > 0 && i + 1 < len {
                    out.push(src_seq[i]);
                }
                i += 1;
            }
            TAG_DELETE => {
                i += 1;
            }
            TAG_INSERT_AFTER => {
                if i > 0 && i + 1 < len {
                    out.push(src_seq[i]);
                }
                if i + 1 < len {
                    if let Some(rep) = span_replacements.get(&(TAG_INSERT_AFTER, i)) {
                        out.extend_from_slice(rep);
                    }
                }
                i += 1;
            }
            TAG_REPLACE_B | TAG_REPLACE_I => {
                if i > 0 && i + 1 < len {
                    let mut j = i + 1;
                    while j + 1 < len && pred_tags[j] == TAG_REPLACE_I {
                        j += 1;
                    }
                    if let Some(rep) = span_replacements.get(&(TAG_REPLACE_B, i)) {
                        if !rep.is_empty() {
                            out.extend_from_slice(rep);
                        } else {
                            out.extend_from_slice(&src_seq[i..j]);
                        }
                    } else {
                        out.extend_from_slice(&src_seq[i..j]);
                    }
                    i = j;
                } else {
                    i += 1;
                }
            }
            _ => {
                if i > 0 && i + 1 < len {
                    out.push(src_seq[i]);
                }
                i += 1;
            }
        }
    }
    out
}

/// Linear layer with dynamically-dispatched quantized weight (`q4_b128`, `q8_0`, or `fp16`)
/// and optional `fp16` bias (dequantized to `f32` on load).
struct QuantLinear {
    weight: QuantWeight,
    bias: Option<Vec<f32>>,
}

impl QuantLinear {
    fn load(
        file: &Byk4File,
        w_name: &str,
        b_name: Option<&str>,
        expected_rows: Option<usize>,
        expected_cols: usize,
    ) -> Result<Self, Byk4Error> {
        let (meta, _) = file.tensor_bytes(w_name)?;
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
        let weight = load_quant_weight(file, w_name, [rows, expected_cols], None)?;
        let bias = match b_name {
            Some(bn) => Some(load_fp16_vec(file, bn, rows)?),
            None => None,
        };
        Ok(Self { weight, bias })
    }

    #[inline]
    fn rows(&self) -> usize {
        self.weight.rows
    }

    #[inline]
    fn matvec(&self, file: &Byk4File, x: &[f32], out: &mut [f32]) {
        matvec(
            self.weight.slice(file),
            self.weight.dtype,
            self.weight.rows,
            self.weight.cols,
            x,
            out,
        );
        if let Some(ref b) = self.bias {
            for (o, &bv) in out.iter_mut().zip(b.iter()) {
                *o += bv;
            }
        }
    }
}

/// Loaded tensor views for a `.byk4` v2 Span-Only model.
pub(crate) struct SpanV2Weights {
    tok_emb: QuantWeight,
    enc_layers: Vec<EncLayer>,
    enc_norm: Vec<f32>,
    tag_head_0: QuantLinear,
    tag_head_2: QuantLinear,
    sent_pool_q: Vec<f32>,
    sent_err_0: QuantLinear,
    sent_err_2: QuantLinear,
    span_proj: QuantWeight,
    span_op_emb: Vec<f32>, // [5 * d]
    span_norm: Vec<f32>,   // [d]
    dec_layers: Vec<DecLayer>,
    dec_norm: Vec<f32>,
}

impl SpanV2Weights {
    pub(crate) fn load(file: &Byk4File) -> Result<Self, Byk4Error> {
        let cfg = &file.header.config;
        let d = cfg.d;
        let kv_dim = cfg.kv_dim();
        let ff = cfg.ff;
        let dec_ff = cfg.dec_ff();

        let tok_emb = load_quant_weight(file, "tok_emb.weight", [cfg.vocab_size, d], None)?;

        let mut enc_layers = Vec::with_capacity(cfg.n_enc);
        for i in 0..cfg.n_enc {
            let p = format!("enc_layers.{i}");
            enc_layers.push(EncLayer {
                n1: load_fp16_vec(file, &format!("{p}.n1.weight"), d)?,
                q_proj: load_quant_weight(file, &format!("{p}.attn.q_proj.weight"), [d, d], None)?,
                k_proj: load_quant_weight(file, &format!("{p}.attn.k_proj.weight"), [kv_dim, d], None)?,
                v_proj: load_quant_weight(file, &format!("{p}.attn.v_proj.weight"), [kv_dim, d], None)?,
                o_proj: load_quant_weight(file, &format!("{p}.attn.o_proj.weight"), [d, d], None)?,
                n2: load_fp16_vec(file, &format!("{p}.n2.weight"), d)?,
                w12: load_quant_weight(file, &format!("{p}.ffn.w12.weight"), [2 * ff, d], None)?,
                w3: load_quant_weight(file, &format!("{p}.ffn.w3.weight"), [d, ff], None)?,
            });
        }

        let enc_norm = load_fp16_vec(file, "enc_norm.weight", d)?;

        let tag_head_0 =
            QuantLinear::load(file, "tag_head.0.weight", Some("tag_head.0.bias"), None, d)?;
        let tag_hidden = tag_head_0.rows();
        let tag_head_2 = QuantLinear::load(
            file,
            "tag_head.2.weight",
            Some("tag_head.2.bias"),
            Some(5),
            tag_hidden,
        )?;

        let sent_pool_q = load_fp16_vec(file, "sent_pool_q.weight", d)?;
        let sent_err_0 = QuantLinear::load(
            file,
            "sent_err_head.0.weight",
            Some("sent_err_head.0.bias"),
            None,
            2 * d,
        )?;
        let sent_hidden = sent_err_0.rows();
        let sent_err_2 = QuantLinear::load(
            file,
            "sent_err_head.2.weight",
            Some("sent_err_head.2.bias"),
            Some(1),
            sent_hidden,
        )?;

        let span_proj = load_quant_weight(file, "span_proj.weight", [d, 5 * d], None)?;
        let span_op_emb = load_fp16_vec(file, "span_op_emb.weight", 5 * d)?;
        let span_norm = load_fp16_vec(file, "span_norm.weight", d)?;

        let mut dec_layers = Vec::with_capacity(cfg.n_dec);
        for i in 0..cfg.n_dec {
            let p = format!("dec_layers.{i}");
            dec_layers.push(DecLayer {
                n1: load_fp16_vec(file, &format!("{p}.n1.weight"), d)?,
                self_q: load_quant_weight(file, &format!("{p}.self_attn.q_proj.weight"), [d, d], None)?,
                self_k: load_quant_weight(file, &format!("{p}.self_attn.k_proj.weight"), [kv_dim, d], None)?,
                self_v: load_quant_weight(file, &format!("{p}.self_attn.v_proj.weight"), [kv_dim, d], None)?,
                self_o: load_quant_weight(file, &format!("{p}.self_attn.o_proj.weight"), [d, d], None)?,
                n2: load_fp16_vec(file, &format!("{p}.n2.weight"), d)?,
                cross_q: load_quant_weight(file, &format!("{p}.cross_attn.q_proj.weight"), [d, d], None)?,
                cross_k: load_quant_weight(file, &format!("{p}.cross_attn.k_proj.weight"), [kv_dim, d], None)?,
                cross_v: load_quant_weight(file, &format!("{p}.cross_attn.v_proj.weight"), [kv_dim, d], None)?,
                cross_o: load_quant_weight(file, &format!("{p}.cross_attn.o_proj.weight"), [d, d], None)?,
                n3: load_fp16_vec(file, &format!("{p}.n3.weight"), d)?,
                w12: load_quant_weight(file, &format!("{p}.ffn.w12.weight"), [2 * dec_ff, d], None)?,
                w3: load_quant_weight(file, &format!("{p}.ffn.w3.weight"), [d, dec_ff], None)?,
            });
        }

        let dec_norm = load_fp16_vec(file, "dec_norm.weight", d)?;

        Ok(Self {
            tok_emb,
            enc_layers,
            enc_norm,
            tag_head_0,
            tag_head_2,
            sent_pool_q,
            sent_err_0,
            sent_err_2,
            span_proj,
            span_op_emb,
            span_norm,
            dec_layers,
            dec_norm,
        })
    }

    #[inline]
    fn matvec_q(&self, file: &Byk4File, w: QuantWeight, x: &[f32], out: &mut [f32]) {
        matvec(w.slice(file), w.dtype, w.rows, w.cols, x, out);
    }

    #[inline]
    fn lookup_emb(&self, file: &Byk4File, token_id: u32, out: &mut [f32]) {
        let idx = (token_id as usize).min(self.tok_emb.rows.saturating_sub(1));
        embed_row(
            self.tok_emb.slice(file),
            self.tok_emb.dtype,
            idx,
            self.tok_emb.cols,
            out,
        );
    }

    /// Run Stage A + Stage B (1 pass only).
    pub(crate) fn run_single_pass(
        &self,
        file: &Byk4File,
        inv_freq: &[f32],
        src_seq: &[u32],
        policy: &GatePolicy,
    ) -> IdCorrectionResult {
        let cfg = &file.header.config;
        let len = src_seq.len();
        let d = cfg.d;

        // Stage A.1: 12-layer bidirectional GQA encoder + final enc_norm
        let h = self.encode(file, inv_freq, src_seq);

        // Stage A.2: Sentence error probability via attention pooling + mean pooling
        let sent_prob = self.compute_sent_prob(file, src_seq, &h);

        // Stage A.3: Early exit if sent_prob < sent_threshold
        if sent_prob < policy.sent_threshold {
            let out_ids: Vec<u32> = src_seq
                .iter()
                .copied()
                .filter(|&id| id != cfg.pad_id && id != cfg.bos_id && id != cfg.eos_id)
                .collect();
            return IdCorrectionResult {
                out_ids,
                sent_prob,
                max_tok_prob: 0.0,
                tok_err_probs: Vec::new(),
                step_p_copy: Vec::new(),
                step_top1_margin: Vec::new(),
                early_exit: true,
                passes: 1,
            };
        }

        // Stage A.4: 5-op per-token tagger + per-token margin gate
        let span_margin = policy.span_margin.unwrap_or(DEFAULT_SPAN_MARGIN);
        let max_span_tokens = policy
            .max_span_tokens
            .unwrap_or(DEFAULT_MAX_SPAN_TOKENS)
            .max(1);

        let mut tag_hidden = vec![0.0f32; self.tag_head_0.rows()];
        let mut tag_logits = [0.0f32; 5];
        let mut log_p = [0.0f32; 5];
        let mut pred_tags = vec![TAG_KEEP; len];
        let mut tok_err_probs = Vec::with_capacity(len);
        let mut max_tok_prob = 0.0f32;

        for (t, &id) in src_seq.iter().enumerate() {
            let ht = &h[t * d..(t + 1) * d];
            self.tag_head_0.matvec(file, ht, &mut tag_hidden);
            for v in &mut tag_hidden {
                *v = silu(*v);
            }
            self.tag_head_2.matvec(file, &tag_hidden, &mut tag_logits);
            log_softmax(&tag_logits, &mut log_p);

            if id != cfg.pad_id && id != cfg.bos_id && id != cfg.eos_id {
                let p_non_keep = (1.0 - log_p[0].exp()).clamp(0.0, 1.0);
                tok_err_probs.push(p_non_keep);
                if p_non_keep > max_tok_prob {
                    max_tok_prob = p_non_keep;
                }
            }

            let mut best_non_keep_lp = f32::NEG_INFINITY;
            let mut best_idx = 1usize;
            for (c, &lp) in log_p.iter().enumerate().skip(1) {
                if lp > best_non_keep_lp {
                    best_non_keep_lp = lp;
                    best_idx = c;
                }
            }
            let margin = best_non_keep_lp - log_p[0];
            pred_tags[t] = if margin > span_margin {
                best_idx as u8
            } else {
                TAG_KEEP
            };
        }

        // Boundary clamp:
        // pred_tag[0] can only be TAG_KEEP (0) or TAG_INSERT_AFTER (4) (else force 0);
        // pred_tag[L-1] = 0.
        if len > 0 {
            if pred_tags[0] != TAG_INSERT_AFTER {
                pred_tags[0] = TAG_KEEP;
            }
            pred_tags[len - 1] = TAG_KEEP;
        }

        // Stage A.5: Span extraction
        let spans = extract_spans_from_tags(&pred_tags);

        // Stage B: 2-layer KV-cached local span infill micro-decoder (only if spans exist)
        let mut span_replacements: HashMap<(u8, usize), Vec<u32>> = HashMap::new();
        if !spans.is_empty() {
            let (cross_k_cache, cross_v_cache) = self.precompute_cross_kv(file, &h, len);
            let mut cond = vec![0.0f32; d];
            for span in &spans {
                self.build_span_cond(file, &h, len, *span, &mut cond);
                let generated = self.decode_span_kv_cached(
                    file,
                    inv_freq,
                    src_seq,
                    &cond,
                    &cross_k_cache,
                    &cross_v_cache,
                    max_span_tokens,
                );
                span_replacements.insert((span.op, span.start), generated);
            }
        }

        // Span reconstruction
        let out_ids = apply_span_edits(src_seq, &pred_tags, &span_replacements);

        IdCorrectionResult {
            out_ids,
            sent_prob,
            max_tok_prob,
            tok_err_probs,
            step_p_copy: Vec::new(),
            step_top1_margin: Vec::new(),
            early_exit: false,
            passes: 1,
        }
    }

    fn encode(&self, file: &Byk4File, inv_freq: &[f32], src_seq: &[u32]) -> Vec<f32> {
        let cfg = &file.header.config;
        let ts = src_seq.len();
        let d = cfg.d;
        let kv_dim = cfg.kv_dim();
        let n_heads = cfg.n_heads;
        let n_kv_heads = cfg.n_kv_heads;
        let head_dim = cfg.head_dim();
        let group_size = n_heads / n_kv_heads;
        let scale = 1.0f32 / (head_dim as f32).sqrt();
        let ff = cfg.ff;

        let mut x = vec![0.0f32; ts * d];
        for (t, &id) in src_seq.iter().enumerate() {
            self.lookup_emb(file, id, &mut x[t * d..(t + 1) * d]);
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

        for layer in &self.enc_layers {
            for t in 0..ts {
                rmsnorm(
                    &x[t * d..(t + 1) * d],
                    &layer.n1,
                    &mut norm_buf[t * d..(t + 1) * d],
                );
                let xn = &norm_buf[t * d..(t + 1) * d];
                self.matvec_q(file, layer.q_proj, xn, &mut q[t * d..(t + 1) * d]);
                self.matvec_q(file, layer.k_proj, xn, &mut k[t * kv_dim..(t + 1) * kv_dim]);
                self.matvec_q(file, layer.v_proj, xn, &mut v[t * kv_dim..(t + 1) * kv_dim]);

                for h in 0..n_heads {
                    apply_rope_interleaved(
                        &mut q[t * d + h * head_dim..t * d + (h + 1) * head_dim],
                        t,
                        inv_freq,
                    );
                }
                for kvh in 0..n_kv_heads {
                    apply_rope_interleaved(
                        &mut k[t * kv_dim + kvh * head_dim..t * kv_dim + (kvh + 1) * head_dim],
                        t,
                        inv_freq,
                    );
                }
            }

            for t in 0..ts {
                for h in 0..n_heads {
                    let kvh = h / group_size;
                    let qh = &q[t * d + h * head_dim..t * d + (h + 1) * head_dim];
                    for s in 0..ts {
                        if src_seq[s] == cfg.pad_id {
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
                self.matvec_q(file, layer.o_proj, &attn_concat, &mut proj);
                let xt = &mut x[t * d..(t + 1) * d];
                for j in 0..d {
                    xt[j] += proj[j];
                }
            }

            for t in 0..ts {
                rmsnorm(
                    &x[t * d..(t + 1) * d],
                    &layer.n2,
                    &mut norm_buf[t * d..(t + 1) * d],
                );
                self.matvec_q(file, layer.w12, &norm_buf[t * d..(t + 1) * d], &mut w12_out);
                for j in 0..ff {
                    swiglu_buf[j] = silu(w12_out[j]) * w12_out[ff + j];
                }
                self.matvec_q(file, layer.w3, &swiglu_buf, &mut proj);
                let xt = &mut x[t * d..(t + 1) * d];
                for j in 0..d {
                    xt[j] += proj[j];
                }
            }
        }

        for t in 0..ts {
            rmsnorm(
                &x[t * d..(t + 1) * d],
                &self.enc_norm,
                &mut norm_buf[t * d..(t + 1) * d],
            );
        }
        norm_buf
    }

    fn compute_sent_prob(&self, file: &Byk4File, src_seq: &[u32], h: &[f32]) -> f32 {
        let cfg = &file.header.config;
        let len = src_seq.len();
        let d = cfg.d;
        if len == 0 {
            return 0.0;
        }

        let mut attn_w = vec![0.0f32; len];
        let mut pooled_mean = vec![0.0f32; d];
        let mut valid_count = 0usize;

        for (t, &id) in src_seq.iter().enumerate() {
            let ht = &h[t * d..(t + 1) * d];
            if id == cfg.pad_id {
                attn_w[t] = f32::NEG_INFINITY;
            } else {
                attn_w[t] = dot_f32(ht, &self.sent_pool_q);
                for j in 0..d {
                    pooled_mean[j] += ht[j];
                }
                valid_count += 1;
            }
        }

        if valid_count == 0 {
            return 0.0;
        }

        softmax_inplace(&mut attn_w);
        let mut pooled_attn = vec![0.0f32; d];
        for (t, &w) in attn_w.iter().enumerate() {
            if src_seq[t] == cfg.pad_id {
                continue;
            }
            let ht = &h[t * d..(t + 1) * d];
            for j in 0..d {
                pooled_attn[j] += w * ht[j];
            }
        }

        let inv_n = 1.0 / (valid_count as f32);
        for v in &mut pooled_mean {
            *v *= inv_n;
        }

        let mut concat = Vec::with_capacity(2 * d);
        concat.extend_from_slice(&pooled_attn);
        concat.extend_from_slice(&pooled_mean);

        let mut hidden = vec![0.0f32; self.sent_err_0.rows()];
        self.sent_err_0.matvec(file, &concat, &mut hidden);
        for v in &mut hidden {
            *v = silu(*v);
        }
        let mut sent_logit = [0.0f32; 1];
        self.sent_err_2.matvec(file, &hidden, &mut sent_logit);
        sigmoid(sent_logit[0])
    }

    fn precompute_cross_kv(
        &self,
        file: &Byk4File,
        h: &[f32],
        len: usize,
    ) -> (Vec<Vec<f32>>, Vec<Vec<f32>>) {
        let cfg = &file.header.config;
        let d = cfg.d;
        let kv_dim = cfg.kv_dim();
        let mut cross_k_cache = Vec::with_capacity(self.dec_layers.len());
        let mut cross_v_cache = Vec::with_capacity(self.dec_layers.len());
        for layer in &self.dec_layers {
            let mut ck = vec![0.0f32; len * kv_dim];
            let mut cv = vec![0.0f32; len * kv_dim];
            for s in 0..len {
                let hs = &h[s * d..(s + 1) * d];
                self.matvec_q(file, layer.cross_k, hs, &mut ck[s * kv_dim..(s + 1) * kv_dim]);
                self.matvec_q(file, layer.cross_v, hs, &mut cv[s * kv_dim..(s + 1) * kv_dim]);
            }
            cross_k_cache.push(ck);
            cross_v_cache.push(cv);
        }
        (cross_k_cache, cross_v_cache)
    }

    fn build_span_cond(
        &self,
        file: &Byk4File,
        h: &[f32],
        len: usize,
        span: SpanEdit,
        cond_out: &mut [f32],
    ) {
        let d = file.header.config.d;
        let last = len.saturating_sub(1);
        let s_idx = span.start.min(last);
        let e_last = span.end.saturating_sub(1).min(last);
        let l_idx = span.start.saturating_sub(1).min(last);
        let r_idx = span.end.min(last);

        let mut h_mean = vec![0.0f32; d];
        let span_start = span.start.min(len);
        let span_end = span.end.min(len);
        let span_len = span_end.saturating_sub(span_start);
        if span_len > 0 {
            for k in span_start..span_end {
                let hk = &h[k * d..(k + 1) * d];
                for j in 0..d {
                    h_mean[j] += hk[j];
                }
            }
            let inv = 1.0 / (span_len as f32);
            for v in &mut h_mean {
                *v *= inv;
            }
        } else {
            h_mean.copy_from_slice(&h[s_idx * d..(s_idx + 1) * d]);
        }

        let mut feat = Vec::with_capacity(5 * d);
        feat.extend_from_slice(&h[s_idx * d..(s_idx + 1) * d]);
        feat.extend_from_slice(&h[e_last * d..(e_last + 1) * d]);
        feat.extend_from_slice(&h_mean);
        feat.extend_from_slice(&h[l_idx * d..(l_idx + 1) * d]);
        feat.extend_from_slice(&h[r_idx * d..(r_idx + 1) * d]);

        let mut proj = vec![0.0f32; d];
        self.matvec_q(file, self.span_proj, &feat, &mut proj);
        let op_idx = (span.op as usize).min(4);
        let op_emb = &self.span_op_emb[op_idx * d..(op_idx + 1) * d];
        for j in 0..d {
            proj[j] += op_emb[j];
        }
        rmsnorm(&proj, &self.span_norm, cond_out);
    }

    #[allow(clippy::too_many_arguments)]
    fn decode_span_kv_cached(
        &self,
        file: &Byk4File,
        inv_freq: &[f32],
        src_seq: &[u32],
        cond: &[f32],
        cross_k_cache: &[Vec<f32>],
        cross_v_cache: &[Vec<f32>],
        max_span_tokens: usize,
    ) -> Vec<u32> {
        let cfg = &file.header.config;
        let ts = src_seq.len();
        let d = cfg.d;
        let kv_dim = cfg.kv_dim();
        let n_heads = cfg.n_heads;
        let n_kv_heads = cfg.n_kv_heads;
        let head_dim = cfg.head_dim();
        let group_size = n_heads / n_kv_heads;
        let attn_scale = 1.0f32 / (head_dim as f32).sqrt();
        let dec_ff = cfg.dec_ff();
        let vocab_size = cfg.vocab_size;

        let mut self_k_cache: Vec<Vec<f32>> = (0..self.dec_layers.len())
            .map(|_| Vec::with_capacity(max_span_tokens * kv_dim))
            .collect();
        let mut self_v_cache: Vec<Vec<f32>> = (0..self.dec_layers.len())
            .map(|_| Vec::with_capacity(max_span_tokens * kv_dim))
            .collect();

        let mut x = vec![0.0f32; d];
        let mut norm_buf = vec![0.0f32; d];
        let mut q = vec![0.0f32; d];
        let mut k_step = vec![0.0f32; kv_dim];
        let mut v_step = vec![0.0f32; kv_dim];
        let mut attn_concat = vec![0.0f32; d];
        let mut proj = vec![0.0f32; d];
        let mut w12_out = vec![0.0f32; 2 * dec_ff];
        let mut swiglu_buf = vec![0.0f32; dec_ff];
        let mut self_scores = Vec::with_capacity(max_span_tokens);
        let mut cross_scores = vec![0.0f32; ts];
        let mut y_norm = vec![0.0f32; d];
        let mut logits = vec![0.0f32; vocab_size];

        let mut out_tokens = Vec::with_capacity(max_span_tokens);
        let mut prev_tok = cfg.bos_id;

        for step in 0..max_span_tokens {
            if step == 0 {
                x.copy_from_slice(cond);
            } else {
                self.lookup_emb(file, prev_tok, &mut x);
            }

            for (l_idx, layer) in self.dec_layers.iter().enumerate() {
                // 1. Causal self-attention with RoPE at pos = step
                rmsnorm(&x, &layer.n1, &mut norm_buf);
                self.matvec_q(file, layer.self_q, &norm_buf, &mut q);
                self.matvec_q(file, layer.self_k, &norm_buf, &mut k_step);
                self.matvec_q(file, layer.self_v, &norm_buf, &mut v_step);

                for h in 0..n_heads {
                    apply_rope_interleaved(
                        &mut q[h * head_dim..(h + 1) * head_dim],
                        step,
                        inv_freq,
                    );
                }
                for kvh in 0..n_kv_heads {
                    apply_rope_interleaved(
                        &mut k_step[kvh * head_dim..(kvh + 1) * head_dim],
                        step,
                        inv_freq,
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
                        let kh =
                            &sk[t_past * kv_dim + kvh * head_dim..t_past * kv_dim + (kvh + 1) * head_dim];
                        self_scores[t_past] = dot_f32(qh, kh) * attn_scale;
                    }
                    softmax_inplace(&mut self_scores);
                    let out_h = &mut attn_concat[h * head_dim..(h + 1) * head_dim];
                    out_h.fill(0.0);
                    for (t_past, &w) in self_scores.iter().enumerate() {
                        let vh =
                            &sv[t_past * kv_dim + kvh * head_dim..t_past * kv_dim + (kvh + 1) * head_dim];
                        for j in 0..head_dim {
                            out_h[j] += w * vh[j];
                        }
                    }
                }
                self.matvec_q(file, layer.self_o, &attn_concat, &mut proj);
                for j in 0..d {
                    x[j] += proj[j];
                }

                // 2. Cross-attention (cached K/V, NO RoPE)
                rmsnorm(&x, &layer.n2, &mut norm_buf);
                self.matvec_q(file, layer.cross_q, &norm_buf, &mut q);
                let ck = &cross_k_cache[l_idx];
                let cv = &cross_v_cache[l_idx];

                for h in 0..n_heads {
                    let kvh = h / group_size;
                    let qh = &q[h * head_dim..(h + 1) * head_dim];
                    for s in 0..ts {
                        if src_seq[s] == cfg.pad_id {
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
                self.matvec_q(file, layer.cross_o, &attn_concat, &mut proj);
                for j in 0..d {
                    x[j] += proj[j];
                }

                // 3. SwiGLU FFN
                rmsnorm(&x, &layer.n3, &mut norm_buf);
                self.matvec_q(file, layer.w12, &norm_buf, &mut w12_out);
                for j in 0..dec_ff {
                    swiglu_buf[j] = silu(w12_out[j]) * w12_out[dec_ff + j];
                }
                self.matvec_q(file, layer.w3, &swiglu_buf, &mut proj);
                for j in 0..d {
                    x[j] += proj[j];
                }
            }

            // Final decoder RMSNorm + tied tok_emb LM head
            rmsnorm(&x, &self.dec_norm, &mut y_norm);
            self.matvec_q(file, self.tok_emb, &y_norm, &mut logits);

            // Mask PAD, BOS, and EOS on step 0
            if (cfg.pad_id as usize) < vocab_size {
                logits[cfg.pad_id as usize] = -1e4;
            }
            if (cfg.bos_id as usize) < vocab_size {
                logits[cfg.bos_id as usize] = -1e4;
            }
            if step == 0 && (cfg.eos_id as usize) < vocab_size {
                logits[cfg.eos_id as usize] = -1e4;
            }

            // Greedy argmax
            let mut best_id = 0u32;
            let mut best_val = f32::NEG_INFINITY;
            for (idx, &val) in logits.iter().enumerate() {
                if val > best_val {
                    best_val = val;
                    best_id = idx as u32;
                }
            }

            if best_id == cfg.eos_id {
                break;
            }
            out_tokens.push(best_id);
            prev_tok = best_id;
        }

        out_tokens
    }

    /// Reference uncached full-sequence decoder (test-only) to verify KV-cache numerical parity.
    #[cfg(test)]
    fn decode_span_uncached_ref(
        &self,
        file: &Byk4File,
        inv_freq: &[f32],
        src_seq: &[u32],
        h_enc: &[f32],
        cond: &[f32],
        max_span_tokens: usize,
    ) -> Vec<u32> {
        let cfg = &file.header.config;
        let ts = src_seq.len();
        let d = cfg.d;
        let kv_dim = cfg.kv_dim();
        let n_heads = cfg.n_heads;
        let n_kv_heads = cfg.n_kv_heads;
        let head_dim = cfg.head_dim();
        let group_size = n_heads / n_kv_heads;
        let attn_scale = 1.0f32 / (head_dim as f32).sqrt();
        let dec_ff = cfg.dec_ff();
        let vocab_size = cfg.vocab_size;

        let mut out_tokens = Vec::new();
        for step in 0..max_span_tokens {
            let cur_len = step + 1;
            let mut seq_x = vec![0.0f32; cur_len * d];
            seq_x[..d].copy_from_slice(cond);
            for (idx, &tok) in out_tokens.iter().enumerate() {
                self.lookup_emb(file, tok, &mut seq_x[(idx + 1) * d..(idx + 2) * d]);
            }

            for layer in &self.dec_layers {
                // 1. Causal self-attention over all cur_len positions
                let mut q = vec![0.0f32; cur_len * d];
                let mut k = vec![0.0f32; cur_len * kv_dim];
                let mut v = vec![0.0f32; cur_len * kv_dim];
                let mut norm = vec![0.0f32; d];
                for t in 0..cur_len {
                    rmsnorm(&seq_x[t * d..(t + 1) * d], &layer.n1, &mut norm);
                    self.matvec_q(file, layer.self_q, &norm, &mut q[t * d..(t + 1) * d]);
                    self.matvec_q(file, layer.self_k, &norm, &mut k[t * kv_dim..(t + 1) * kv_dim]);
                    self.matvec_q(file, layer.self_v, &norm, &mut v[t * kv_dim..(t + 1) * kv_dim]);
                    for h in 0..n_heads {
                        apply_rope_interleaved(
                            &mut q[t * d + h * head_dim..t * d + (h + 1) * head_dim],
                            t,
                            inv_freq,
                        );
                    }
                    for kvh in 0..n_kv_heads {
                        apply_rope_interleaved(
                            &mut k[t * kv_dim + kvh * head_dim..t * kv_dim + (kvh + 1) * head_dim],
                            t,
                            inv_freq,
                        );
                    }
                }
                let mut next_x = seq_x.clone();
                for t in 0..cur_len {
                    let mut attn_concat = vec![0.0f32; d];
                    for h in 0..n_heads {
                        let kvh = h / group_size;
                        let qh = &q[t * d + h * head_dim..t * d + (h + 1) * head_dim];
                        let mut scores = vec![0.0f32; t + 1];
                        for s in 0..=t {
                            let kh = &k[s * kv_dim + kvh * head_dim..s * kv_dim + (kvh + 1) * head_dim];
                            scores[s] = dot_f32(qh, kh) * attn_scale;
                        }
                        softmax_inplace(&mut scores);
                        let out_h = &mut attn_concat[h * head_dim..(h + 1) * head_dim];
                        for (s, &w) in scores.iter().enumerate() {
                            let vh = &v[s * kv_dim + kvh * head_dim..s * kv_dim + (kvh + 1) * head_dim];
                            for j in 0..head_dim {
                                out_h[j] += w * vh[j];
                            }
                        }
                    }
                    let mut proj = vec![0.0f32; d];
                    self.matvec_q(file, layer.self_o, &attn_concat, &mut proj);
                    for j in 0..d {
                        next_x[t * d + j] += proj[j];
                    }
                }
                seq_x = next_x;

                // 2. Cross-attention
                let mut ck = vec![0.0f32; ts * kv_dim];
                let mut cv = vec![0.0f32; ts * kv_dim];
                for s in 0..ts {
                    let hs = &h_enc[s * d..(s + 1) * d];
                    self.matvec_q(file, layer.cross_k, hs, &mut ck[s * kv_dim..(s + 1) * kv_dim]);
                    self.matvec_q(file, layer.cross_v, hs, &mut cv[s * kv_dim..(s + 1) * kv_dim]);
                }
                for t in 0..cur_len {
                    rmsnorm(&seq_x[t * d..(t + 1) * d], &layer.n2, &mut norm);
                    let mut qt = vec![0.0f32; d];
                    self.matvec_q(file, layer.cross_q, &norm, &mut qt);
                    let mut attn_concat = vec![0.0f32; d];
                    for h in 0..n_heads {
                        let kvh = h / group_size;
                        let qh = &qt[h * head_dim..(h + 1) * head_dim];
                        let mut scores = vec![0.0f32; ts];
                        for s in 0..ts {
                            if src_seq[s] == cfg.pad_id {
                                scores[s] = f32::NEG_INFINITY;
                            } else {
                                let kh = &ck[s * kv_dim + kvh * head_dim..s * kv_dim + (kvh + 1) * head_dim];
                                scores[s] = dot_f32(qh, kh) * attn_scale;
                            }
                        }
                        softmax_inplace(&mut scores);
                        let out_h = &mut attn_concat[h * head_dim..(h + 1) * head_dim];
                        for (s, &w) in scores.iter().enumerate() {
                            let vh = &cv[s * kv_dim + kvh * head_dim..s * kv_dim + (kvh + 1) * head_dim];
                            for j in 0..head_dim {
                                out_h[j] += w * vh[j];
                            }
                        }
                    }
                    let mut proj = vec![0.0f32; d];
                    self.matvec_q(file, layer.cross_o, &attn_concat, &mut proj);
                    for j in 0..d {
                        seq_x[t * d + j] += proj[j];
                    }
                }

                // 3. FFN
                for t in 0..cur_len {
                    rmsnorm(&seq_x[t * d..(t + 1) * d], &layer.n3, &mut norm);
                    let mut w12_out = vec![0.0f32; 2 * dec_ff];
                    self.matvec_q(file, layer.w12, &norm, &mut w12_out);
                    let mut sw = vec![0.0f32; dec_ff];
                    for j in 0..dec_ff {
                        sw[j] = silu(w12_out[j]) * w12_out[dec_ff + j];
                    }
                    let mut proj = vec![0.0f32; d];
                    self.matvec_q(file, layer.w3, &sw, &mut proj);
                    for j in 0..d {
                        seq_x[t * d + j] += proj[j];
                    }
                }
            }

            let mut y_norm = vec![0.0f32; d];
            rmsnorm(&seq_x[step * d..(step + 1) * d], &self.dec_norm, &mut y_norm);
            let mut logits = vec![0.0f32; vocab_size];
            self.matvec_q(file, self.tok_emb, &y_norm, &mut logits);
            if (cfg.pad_id as usize) < vocab_size {
                logits[cfg.pad_id as usize] = -1e4;
            }
            if (cfg.bos_id as usize) < vocab_size {
                logits[cfg.bos_id as usize] = -1e4;
            }
            if step == 0 && (cfg.eos_id as usize) < vocab_size {
                logits[cfg.eos_id as usize] = -1e4;
            }
            let mut best_id = 0u32;
            let mut best_val = f32::NEG_INFINITY;
            for (idx, &val) in logits.iter().enumerate() {
                if val > best_val {
                    best_val = val;
                    best_id = idx as u32;
                }
            }
            if best_id == cfg.eos_id {
                break;
            }
            out_tokens.push(best_id);
        }
        out_tokens
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::format::{ByakaranConfig, Byk4Builder};
    use crate::guard::byakaran_guard;
    use crate::model::{ByakaranModel, CorrectionOptions};
    use crate::ops::rope_inv_freq;
    use crate::quant::{quantize_fp16, quantize_q4_b128, quantize_q8_0, DType};

    /// Build a synthetic `.byk4` v2 binary with mixed `q8_0`, `q4_b128`, and `fp16` (including
    /// `fp16` `k_proj`/`v_proj`) weights.
    #[allow(clippy::too_many_arguments)]
    fn build_synthetic_byk4_v2(
        n_enc: usize,
        n_dec: usize,
        sent_bias: f32,
        tag_bias: [f32; 5],
        nonzero_weights: bool,
    ) -> Vec<u8> {
        let cfg = ByakaranConfig {
            vocab_size: 64,
            d: 16,
            n_enc,
            n_dec,
            n_heads: 2,
            n_kv_heads: 1,
            ff: 32,
            d_dec_ff: Some(32),
            max_len: 64,
            pad_id: 0,
            bos_id: 1,
            eos_id: 2,
        };
        let d = cfg.d;
        let kv_dim = cfg.kv_dim();
        let ff = cfg.ff;
        let dec_ff = cfg.dec_ff();
        let tag_hidden = 8;
        let sent_hidden = 8;

        let default_policy = GatePolicy::span_tagger(0.7, 2.0);
        let presets = default_v0_1_span_gate_presets();

        let mut b = Byk4Builder::new_v2("v0.1", cfg.clone(), default_policy, presets);

        // Distinct embeddings per token
        let mut emb = vec![0.0f32; cfg.vocab_size * d];
        for r in 0..cfg.vocab_size {
            for c in 0..d {
                emb[r * d + c] = (((r * 13 + c * 5 + 1) as f32).sin()) * 0.4;
            }
        }
        // Make EOS (id=2) and token 10 strong and distinct
        for c in 0..d {
            emb[2 * d + c] = if c == 0 { 1.5 } else { 0.0 };
            emb[10 * d + c] = if c == 1 { 1.5 } else { 0.0 };
        }
        b.add_tensor(
            "tok_emb.weight",
            vec![cfg.vocab_size, d],
            DType::Q8_0,
            &quantize_q8_0(&emb),
        );

        let ones_d = quantize_fp16(&vec![1.0f32; d]);
        let make_w = |rows: usize, cols: usize, seed: usize| -> Vec<f32> {
            if !nonzero_weights {
                vec![0.0f32; rows * cols]
            } else {
                (0..rows * cols)
                    .map(|i| (((i * 17 + seed * 31) as f32).sin()) * 0.08)
                    .collect()
            }
        };

        for i in 0..n_enc {
            let p = format!("enc_layers.{i}");
            b.add_tensor(format!("{p}.n1.weight"), vec![d], DType::Fp16, &ones_d);
            b.add_tensor(
                format!("{p}.attn.q_proj.weight"),
                vec![d, d],
                DType::Q4B128,
                &quantize_q4_b128(&make_w(d, d, i * 10 + 1)),
            );
            // Explicitly use fp16 for k_proj and v_proj (matching production v2)
            b.add_tensor(
                format!("{p}.attn.k_proj.weight"),
                vec![kv_dim, d],
                DType::Fp16,
                &quantize_fp16(&make_w(kv_dim, d, i * 10 + 2)),
            );
            b.add_tensor(
                format!("{p}.attn.v_proj.weight"),
                vec![kv_dim, d],
                DType::Fp16,
                &quantize_fp16(&make_w(kv_dim, d, i * 10 + 3)),
            );
            b.add_tensor(
                format!("{p}.attn.o_proj.weight"),
                vec![d, d],
                DType::Q4B128,
                &quantize_q4_b128(&make_w(d, d, i * 10 + 4)),
            );
            b.add_tensor(format!("{p}.n2.weight"), vec![d], DType::Fp16, &ones_d);
            b.add_tensor(
                format!("{p}.ffn.w12.weight"),
                vec![2 * ff, d],
                DType::Q4B128,
                &quantize_q4_b128(&make_w(2 * ff, d, i * 10 + 5)),
            );
            b.add_tensor(
                format!("{p}.ffn.w3.weight"),
                vec![d, ff],
                DType::Q4B128,
                &quantize_q4_b128(&make_w(d, ff, i * 10 + 6)),
            );
        }

        b.add_tensor("enc_norm.weight", vec![d], DType::Fp16, &ones_d);
        b.add_tensor(
            "tag_head.0.weight",
            vec![tag_hidden, d],
            DType::Q4B128,
            &quantize_q4_b128(&vec![0.0; tag_hidden * d]),
        );
        b.add_tensor(
            "tag_head.0.bias",
            vec![tag_hidden],
            DType::Fp16,
            &quantize_fp16(&vec![0.0; tag_hidden]),
        );
        b.add_tensor(
            "tag_head.2.weight",
            vec![5, tag_hidden],
            DType::Fp16,
            &quantize_fp16(&vec![0.0; 5 * tag_hidden]),
        );
        b.add_tensor("tag_head.2.bias", vec![5], DType::Fp16, &quantize_fp16(&tag_bias));

        b.add_tensor(
            "sent_pool_q.weight",
            vec![1, d],
            DType::Fp16,
            &quantize_fp16(&make_w(1, d, 99)),
        );
        b.add_tensor(
            "sent_err_head.0.weight",
            vec![sent_hidden, 2 * d],
            DType::Q4B128,
            &quantize_q4_b128(&vec![0.0; sent_hidden * 2 * d]),
        );
        b.add_tensor(
            "sent_err_head.0.bias",
            vec![sent_hidden],
            DType::Fp16,
            &quantize_fp16(&vec![0.0; sent_hidden]),
        );
        b.add_tensor(
            "sent_err_head.2.weight",
            vec![1, sent_hidden],
            DType::Fp16,
            &quantize_fp16(&vec![0.0; sent_hidden]),
        );
        b.add_tensor(
            "sent_err_head.2.bias",
            vec![1],
            DType::Fp16,
            &quantize_fp16(&[sent_bias]),
        );

        b.add_tensor(
            "span_proj.weight",
            vec![d, 5 * d],
            DType::Q4B128,
            &quantize_q4_b128(&make_w(d, 5 * d, 101)),
        );
        // Make span_op_emb point toward token 10 (dim 1) for op=1
        let mut op_emb = vec![0.0f32; 5 * d];
        op_emb[d + 1] = 2.0;
        op_emb[4 * d + 1] = 2.0;
        b.add_tensor("span_op_emb.weight", vec![5, d], DType::Fp16, &quantize_fp16(&op_emb));
        b.add_tensor("span_norm.weight", vec![d], DType::Fp16, &ones_d);

        for i in 0..n_dec {
            let p = format!("dec_layers.{i}");
            b.add_tensor(format!("{p}.n1.weight"), vec![d], DType::Fp16, &ones_d);
            b.add_tensor(
                format!("{p}.self_attn.q_proj.weight"),
                vec![d, d],
                DType::Q4B128,
                &quantize_q4_b128(&make_w(d, d, 200 + i * 10 + 1)),
            );
            b.add_tensor(
                format!("{p}.self_attn.k_proj.weight"),
                vec![kv_dim, d],
                DType::Fp16,
                &quantize_fp16(&make_w(kv_dim, d, 200 + i * 10 + 2)),
            );
            b.add_tensor(
                format!("{p}.self_attn.v_proj.weight"),
                vec![kv_dim, d],
                DType::Fp16,
                &quantize_fp16(&make_w(kv_dim, d, 200 + i * 10 + 3)),
            );
            b.add_tensor(
                format!("{p}.self_attn.o_proj.weight"),
                vec![d, d],
                DType::Q4B128,
                &quantize_q4_b128(&make_w(d, d, 200 + i * 10 + 4)),
            );
            b.add_tensor(format!("{p}.n2.weight"), vec![d], DType::Fp16, &ones_d);
            b.add_tensor(
                format!("{p}.cross_attn.q_proj.weight"),
                vec![d, d],
                DType::Q4B128,
                &quantize_q4_b128(&make_w(d, d, 200 + i * 10 + 5)),
            );
            b.add_tensor(
                format!("{p}.cross_attn.k_proj.weight"),
                vec![kv_dim, d],
                DType::Fp16,
                &quantize_fp16(&make_w(kv_dim, d, 200 + i * 10 + 6)),
            );
            b.add_tensor(
                format!("{p}.cross_attn.v_proj.weight"),
                vec![kv_dim, d],
                DType::Fp16,
                &quantize_fp16(&make_w(kv_dim, d, 200 + i * 10 + 7)),
            );
            b.add_tensor(
                format!("{p}.cross_attn.o_proj.weight"),
                vec![d, d],
                DType::Q4B128,
                &quantize_q4_b128(&make_w(d, d, 200 + i * 10 + 8)),
            );
            b.add_tensor(format!("{p}.n3.weight"), vec![d], DType::Fp16, &ones_d);
            b.add_tensor(
                format!("{p}.ffn.w12.weight"),
                vec![2 * dec_ff, d],
                DType::Q4B128,
                &quantize_q4_b128(&make_w(2 * dec_ff, d, 200 + i * 10 + 9)),
            );
            b.add_tensor(
                format!("{p}.ffn.w3.weight"),
                vec![d, dec_ff],
                DType::Q4B128,
                &quantize_q4_b128(&make_w(d, dec_ff, 200 + i * 10 + 10)),
            );
        }

        b.add_tensor("dec_norm.weight", vec![d], DType::Fp16, &ones_d);
        b.finish()
    }

    #[test]
    fn extract_spans_and_apply_edits_all_tag_cases() {
        let src = [1u32, 10, 20, 30, 40, 50, 60, 2];
        let tags = [
            TAG_INSERT_AFTER,
            TAG_KEEP,
            TAG_REPLACE_B,
            TAG_REPLACE_I,
            TAG_DELETE,
            TAG_REPLACE_I,
            TAG_INSERT_AFTER,
            TAG_KEEP,
        ];
        let spans = extract_spans_from_tags(&tags);
        assert_eq!(
            spans,
            vec![
                SpanEdit { op: TAG_INSERT_AFTER, start: 0, end: 1 },
                SpanEdit { op: TAG_REPLACE_B, start: 2, end: 4 },
                SpanEdit { op: TAG_REPLACE_B, start: 5, end: 6 },
                SpanEdit { op: TAG_INSERT_AFTER, start: 6, end: 7 },
            ]
        );

        let mut reps = HashMap::new();
        reps.insert((TAG_INSERT_AFTER, 0), vec![99]);
        reps.insert((TAG_REPLACE_B, 2), vec![25]);
        reps.insert((TAG_REPLACE_B, 5), vec![55, 56]);
        reps.insert((TAG_INSERT_AFTER, 6), vec![61]);

        let out = apply_span_edits(&src, &tags, &reps);
        assert_eq!(out, vec![99, 10, 25, 55, 56, 60, 61]);

        // Empty replacement falls back to original span tokens
        reps.insert((TAG_REPLACE_B, 2), vec![]);
        let out_fb = apply_span_edits(&src, &tags, &reps);
        assert_eq!(out_fb, vec![99, 10, 20, 30, 55, 56, 60, 61]);
    }

    #[test]
    fn extract_spans_boundary_clamping() {
        let tags = [TAG_REPLACE_B, TAG_KEEP, TAG_INSERT_AFTER];
        let spans = extract_spans_from_tags(&tags);
        assert!(spans.is_empty());
    }

    #[test]
    fn synthetic_v2_early_exit_and_margin_gate() {
        let bytes = build_synthetic_byk4_v2(1, 1, -5.0, [0.0, 5.0, 0.0, 0.0, 0.0], false);
        let model = ByakaranModel::from_bytes(bytes).expect("load v2 model");
        assert_eq!(model.format_version(), 2);
        let res = model
            .correct_ids(&[1, 5, 6, 7, 2], &CorrectionOptions::default())
            .unwrap();
        assert!(res.early_exit);
        assert_eq!(res.out_ids, vec![5, 6, 7]);
        assert!(res.sent_prob < 0.02);
        assert_eq!(res.passes, 1);

        let bytes2 = build_synthetic_byk4_v2(1, 1, 5.0, [0.0, 1.5, 0.0, 0.0, 0.0], false);
        let model2 = ByakaranModel::from_bytes(bytes2).expect("load v2 model");
        let res_balanced = model2
            .correct_ids(&[1, 5, 6, 2], &CorrectionOptions::default())
            .unwrap();
        assert!(!res_balanced.early_exit);
        assert_eq!(res_balanced.out_ids, vec![5, 6]);

        let res_low_margin = model2
            .correct_ids(
                &[1, 5, 6, 2],
                &CorrectionOptions {
                    span_margin: Some(1.0),
                    ..Default::default()
                },
            )
            .unwrap();
        assert!(!res_low_margin.early_exit);
        assert!(!res_low_margin.out_ids.is_empty());
        assert_ne!(res_low_margin.out_ids, vec![5, 6]);
        assert_eq!(res_low_margin.passes, 1);
    }

    #[test]
    fn synthetic_v2_two_layer_kv_cache_matches_uncached_reference() {
        let bytes = build_synthetic_byk4_v2(1, 2, 5.0, [0.0, 5.0, 0.0, 0.0, 0.0], true);
        let file = Byk4File::from_bytes(bytes).expect("parse v2");
        let weights = SpanV2Weights::load(&file).expect("load v2 weights");
        let inv_freq = rope_inv_freq(file.header.config.head_dim());
        let src_seq = [1u32, 5, 6, 7, 8, 2];

        let h = weights.encode(&file, &inv_freq, &src_seq);
        let (cross_k, cross_v) = weights.precompute_cross_kv(&file, &h, src_seq.len());
        let mut cond = vec![0.0f32; file.header.config.d];
        let span = SpanEdit {
            op: TAG_REPLACE_B,
            start: 2,
            end: 4,
        };
        weights.build_span_cond(&file, &h, src_seq.len(), span, &mut cond);

        let cached =
            weights.decode_span_kv_cached(&file, &inv_freq, &src_seq, &cond, &cross_k, &cross_v, 8);
        let uncached =
            weights.decode_span_uncached_ref(&file, &inv_freq, &src_seq, &h, &cond, 8);
        assert_eq!(cached, uncached, "KV-cached 2-layer decoder must match uncached reference");
        assert!(!cached.is_empty());
    }

    #[test]
    fn synthetic_v2_production_137_tensor_layout_and_guard() {
        let bytes = build_synthetic_byk4_v2(12, 2, -5.0, [0.0; 5], false);
        let file = Byk4File::from_bytes(bytes.clone()).expect("parse 137-tensor v2");
        assert_eq!(file.header.tensors.len(), 137);
        let model = ByakaranModel::from_bytes(bytes).expect("load 137-tensor v2");
        assert_eq!(model.format_version(), 2);
        assert_eq!(model.gate_presets().len(), 4);
        let res = model
            .correct_ids(&[1, 5, 6, 2], &CorrectionOptions::default())
            .unwrap();
        assert!(res.early_exit);
        assert_eq!(res.out_ids, vec![5, 6]);
        assert_eq!(byakaran_guard("नेपाल एक सुन्दर देश हो।"), "नेपाल एक सुन्दर देश हो।");
    }
}
