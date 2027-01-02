//! Pure-Rust `.byk4` Inference Runtime for **Byakaran v0.1** (native + WASM).
//!
//! Zero C/C++/ONNX Runtime/PyTorch dependencies. Implements:
//! - `.byk4` v1 & v2 binary loader (`q4_b128`, `q8_0`, `fp16`)
//! - Bidirectional GQA Transformer encoder with interleaved RoPE and SwiGLU
//! - `.byk4` v2 Span-Only 5-op Encoder Tagger + KV-cached Local Span Infill Micro-Decoder (1-pass)
//! - `.byk4` v1 Dual-head sentence/token error detector + Pointer-Generator Seq2Seq decoder (backward compatible)
//! - Pure-Rust HuggingFace `tokenizer.json` Unigram + BPE loader (Consica-v11 32k)
//! - Zero-false-positive `byakaran_guard()` post-processor

pub mod diff_verify;
pub mod format;
pub mod guard;
pub mod model;
pub mod ops;
pub mod quant;
pub mod span;
pub mod tokenizer;
#[cfg(feature = "wasm")]
pub mod wasm;

/// Byakaran runtime version string.
pub const BYAKARAN_VERSION: &str = "v0.1";

pub use diff_verify::{
    verify_word_diffs, DiffVerifyOptions, EditAction, RevertReason, SpanSignals, WordDiffReport,
    WordEdit,
};
pub use format::{
    ByakaranConfig, Byk4Builder, Byk4Error, Byk4File, Byk4Header, EmbQuant, GateMode, GatePolicy,
    TensorMeta, BYK4_ALIGNMENT, BYK4_FORMAT_NAME, BYK4_FORMAT_NAME_V2, BYK4_FORMAT_VERSION,
    BYK4_FORMAT_VERSION_V2, BYK4_MAGIC, DEFAULT_MAX_SPAN_TOKENS, DEFAULT_SPAN_MARGIN,
};
pub use guard::{byakaran_guard, normalize_ne, STRICT_GUARD_FIXES};
pub use model::{
    default_v0_1_gate_presets, ByakaranModel, CorrectionOptions, CorrectionResult,
    IdCorrectionResult, TextCorrectionResult, DEFAULT_MAX_NEW_TOKENS,
};
pub use quant::DType;
pub use span::{
    apply_span_edits, default_v0_1_span_gate_presets, extract_spans_from_tags, SpanEdit,
    TAG_DELETE, TAG_INSERT_AFTER, TAG_KEEP, TAG_REPLACE_B, TAG_REPLACE_I,
};
pub use tokenizer::{
    BpeTokenizer, TokenizerError, CONSICA_BOS_ID, CONSICA_ENDOFTEXT_ID, CONSICA_EOS_ID,
    CONSICA_PAD_ID, DEFAULT_MAX_INPUT_TOKENS,
};
