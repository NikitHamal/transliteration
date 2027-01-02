//! `.byk4` v1 and v2 binary format parser and builder for Byakaran v0.1.
//!
//! Layout:
//! - `bytes[0..4]`:   ASCII magic `b"BYK4"`
//! - `bytes[4..8]`:   `u32` LE `format_version` (`1` = Seq2Seq, `2` = Span-Only Tagger + Infill)
//! - `bytes[8..12]`:  `u32` LE `header_len`
//! - `bytes[12..12+header_len]`: UTF-8 JSON header
//! - Zero-padding to next 32-byte boundary:
//!   `payload_base_offset = ((12 + header_len + 31) / 32) * 32`
//! - Tensor payload bytes (each tensor offset is relative to `payload_base_offset` and 32-byte aligned).

use crate::quant::DType;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::fmt;

pub const BYK4_MAGIC: &[u8; 4] = b"BYK4";
pub const BYK4_FORMAT_VERSION: u32 = 1;
pub const BYK4_FORMAT_VERSION_V2: u32 = 2;
pub const BYK4_FORMAT_NAME: &str = "byakaran_q4_b128_v1";
pub const BYK4_FORMAT_NAME_V2: &str = "byakaran_span_q4_b128_v2";
pub const BYK4_ALIGNMENT: usize = 32;
pub const DEFAULT_SPAN_MARGIN: f32 = 2.0;
pub const DEFAULT_MAX_SPAN_TOKENS: usize = 8;

/// Errors returned when parsing or validating a `.byk4` binary file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Byk4Error {
    TooShort { len: usize, needed: usize },
    BadMagic([u8; 4]),
    UnsupportedVersion(u32),
    InvalidHeaderUtf8(String),
    InvalidHeaderJson(String),
    UnsupportedFormat(String),
    TensorOutOfBounds { name: String, end: usize, file_len: usize },
    MissingTensor(String),
    ShapeMismatch { name: String, expected: Vec<usize>, actual: Vec<usize> },
    DTypeMismatch { name: String, expected: DType, actual: DType },
    InvalidConfig(String),
}

impl fmt::Display for Byk4Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Byk4Error::TooShort { len, needed } => {
                write!(f, "byk4 buffer too short: {len} bytes (need at least {needed})")
            }
            Byk4Error::BadMagic(m) => write!(f, "invalid byk4 magic: {m:?} (expected b\"BYK4\")"),
            Byk4Error::UnsupportedVersion(v) => {
                write!(
                    f,
                    "unsupported byk4 format_version: {v} (expected {BYK4_FORMAT_VERSION} or {BYK4_FORMAT_VERSION_V2})"
                )
            }
            Byk4Error::InvalidHeaderUtf8(e) => write!(f, "invalid byk4 header UTF-8: {e}"),
            Byk4Error::InvalidHeaderJson(e) => write!(f, "invalid byk4 header JSON: {e}"),
            Byk4Error::UnsupportedFormat(s) => {
                write!(
                    f,
                    "unsupported byk4 format '{s}' (expected '{BYK4_FORMAT_NAME}' or '{BYK4_FORMAT_NAME_V2}')"
                )
            }
            Byk4Error::TensorOutOfBounds { name, end, file_len } => {
                write!(f, "tensor '{name}' exceeds file bounds ({end} > {file_len})")
            }
            Byk4Error::MissingTensor(name) => write!(f, "missing required tensor '{name}'"),
            Byk4Error::ShapeMismatch { name, expected, actual } => {
                write!(f, "tensor '{name}' shape mismatch: expected {expected:?}, got {actual:?}")
            }
            Byk4Error::DTypeMismatch { name, expected, actual } => {
                write!(f, "tensor '{name}' dtype mismatch: expected {expected:?}, got {actual:?}")
            }
            Byk4Error::InvalidConfig(msg) => write!(f, "invalid byk4 config: {msg}"),
        }
    }
}

impl std::error::Error for Byk4Error {}

/// Model architecture hyperparameters stored in the `.byk4` header.
///
/// Supports both v1 keys (`d`, `ff`) and v2 keys (`d_model`, `d_ff`, `d_dec_ff`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ByakaranConfig {
    pub vocab_size: usize,
    #[serde(alias = "d_model")]
    pub d: usize,
    pub n_enc: usize,
    pub n_dec: usize,
    pub n_heads: usize,
    pub n_kv_heads: usize,
    #[serde(alias = "d_ff")]
    pub ff: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub d_dec_ff: Option<usize>,
    pub max_len: usize,
    pub pad_id: u32,
    pub bos_id: u32,
    pub eos_id: u32,
}

impl ByakaranConfig {
    pub fn validate(&self) -> Result<(), Byk4Error> {
        if self.vocab_size == 0 || self.d == 0 || self.n_heads == 0 || self.n_kv_heads == 0 {
            return Err(Byk4Error::InvalidConfig("dimensions must be non-zero".into()));
        }
        if !self.d.is_multiple_of(self.n_heads) {
            return Err(Byk4Error::InvalidConfig(format!(
                "d ({}) must be divisible by n_heads ({})",
                self.d, self.n_heads
            )));
        }
        if !self.n_heads.is_multiple_of(self.n_kv_heads) {
            return Err(Byk4Error::InvalidConfig(format!(
                "n_heads ({}) must be divisible by n_kv_heads ({})",
                self.n_heads, self.n_kv_heads
            )));
        }
        let head_dim = self.d / self.n_heads;
        if !head_dim.is_multiple_of(2) {
            return Err(Byk4Error::InvalidConfig(format!(
                "head_dim ({head_dim}) must be even for RoPE"
            )));
        }
        Ok(())
    }

    pub const fn head_dim(&self) -> usize {
        self.d / self.n_heads
    }

    pub const fn kv_dim(&self) -> usize {
        self.n_kv_heads * self.head_dim()
    }

    pub const fn dec_ff(&self) -> usize {
        match self.d_dec_ff {
            Some(v) => v,
            None => self.ff,
        }
    }
}

fn default_gate_mode() -> GateMode {
    GateMode::SentOnly
}

fn default_emb_quant() -> EmbQuant {
    EmbQuant::Q8_0
}

fn default_format_version() -> u32 {
    BYK4_FORMAT_VERSION
}

/// Error detector gating mode (v1 Dual-Head and v2 Span-Only Tagger).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum GateMode {
    #[serde(rename = "weighted")]
    Weighted,
    #[serde(rename = "sent_only")]
    SentOnly,
    #[serde(rename = "and_decode")]
    AndDecode,
    #[serde(rename = "or_decode")]
    OrDecode,
    #[serde(rename = "span_tagger_1pass")]
    SpanTagger1Pass,
}

/// Gate policy (thresholds + mode) for v1 and v2 `.byk4` headers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GatePolicy {
    #[serde(default = "default_gate_mode")]
    pub mode: GateMode,
    pub sent_threshold: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_tok_threshold: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weight: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub span_margin: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_span_tokens: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub passes: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_preset: Option<String>,
}

impl GatePolicy {
    /// Construct a `.byk4` v2 Span-Only gate policy.
    pub fn span_tagger(sent_threshold: f32, span_margin: f32) -> Self {
        Self {
            mode: GateMode::SpanTagger1Pass,
            sent_threshold,
            max_tok_threshold: None,
            weight: None,
            span_margin: Some(span_margin),
            max_span_tokens: Some(DEFAULT_MAX_SPAN_TOKENS),
            passes: Some(1),
            default_preset: None,
        }
    }

    /// Returns `true` if the decoder / tagger should run, `false` for early exit.
    pub fn should_decode(&self, sent_prob: f32, max_tok_prob: f32) -> bool {
        match self.mode {
            GateMode::SentOnly | GateMode::SpanTagger1Pass => sent_prob >= self.sent_threshold,
            GateMode::AndDecode => {
                let tok_th = self.max_tok_threshold.unwrap_or(0.0);
                sent_prob >= self.sent_threshold && max_tok_prob >= tok_th
            }
            GateMode::OrDecode => {
                let tok_th = self.max_tok_threshold.unwrap_or(1.0);
                sent_prob >= self.sent_threshold || max_tok_prob >= tok_th
            }
            GateMode::Weighted => {
                let w = self.weight.unwrap_or(0.5);
                w * sent_prob + (1.0 - w) * max_tok_prob >= self.sent_threshold
            }
        }
    }
}

/// Quantization format used for `tok_emb.weight`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EmbQuant {
    #[serde(rename = "q8_0")]
    Q8_0,
    #[serde(rename = "q4_b128")]
    Q4B128,
}

impl EmbQuant {
    pub const fn as_dtype(self) -> DType {
        match self {
            EmbQuant::Q8_0 => DType::Q8_0,
            EmbQuant::Q4B128 => DType::Q4B128,
        }
    }
}

/// Metadata entry for a single tensor in the `.byk4` header.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TensorMeta {
    pub name: String,
    pub shape: Vec<usize>,
    pub dtype: DType,
    #[serde(default)]
    pub block_size: usize,
    pub offset: usize,
    pub nbytes: usize,
}

/// Parsed JSON header of a `.byk4` v1 or v2 file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Byk4Header {
    pub format: String,
    #[serde(default = "default_format_version")]
    pub format_version: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arch: Option<String>,
    pub model_version: String,
    #[serde(default)]
    pub step: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub soup_alpha: Option<f32>,
    #[serde(default = "default_emb_quant")]
    pub emb_quant: EmbQuant,
    #[serde(default)]
    pub weight_tying: HashMap<String, String>,
    pub config: ByakaranConfig,
    pub gate_policy: GatePolicy,
    #[serde(default)]
    pub gate_presets: BTreeMap<String, GatePolicy>,
    pub tensors: Vec<TensorMeta>,
}

/// Zero-copy view of a parsed `.byk4` file backed by an owned byte buffer.
#[derive(Debug, Clone)]
pub struct Byk4File {
    pub header: Byk4Header,
    pub payload_base_offset: usize,
    data: Vec<u8>,
    index: HashMap<String, usize>,
}

impl Byk4File {
    /// Parse and validate a `.byk4` v1 or v2 binary buffer.
    pub fn from_bytes(bytes: Vec<u8>) -> Result<Self, Byk4Error> {
        if bytes.len() < 12 {
            return Err(Byk4Error::TooShort { len: bytes.len(), needed: 12 });
        }
        let magic: [u8; 4] = [bytes[0], bytes[1], bytes[2], bytes[3]];
        if &magic != BYK4_MAGIC {
            return Err(Byk4Error::BadMagic(magic));
        }
        let version = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);
        if version != BYK4_FORMAT_VERSION && version != BYK4_FORMAT_VERSION_V2 {
            return Err(Byk4Error::UnsupportedVersion(version));
        }
        let header_len = u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]) as usize;
        let header_end = 12usize.saturating_add(header_len);
        if bytes.len() < header_end {
            return Err(Byk4Error::TooShort { len: bytes.len(), needed: header_end });
        }
        let header_str = std::str::from_utf8(&bytes[12..header_end])
            .map_err(|e| Byk4Error::InvalidHeaderUtf8(e.to_string()))?;
        let mut header: Byk4Header = serde_json::from_str(header_str)
            .map_err(|e| Byk4Error::InvalidHeaderJson(e.to_string()))?;

        let expected_format = match version {
            BYK4_FORMAT_VERSION => BYK4_FORMAT_NAME,
            BYK4_FORMAT_VERSION_V2 => BYK4_FORMAT_NAME_V2,
            _ => unreachable!(),
        };
        if header.format != expected_format {
            return Err(Byk4Error::UnsupportedFormat(header.format.clone()));
        }
        header.format_version = version;
        if version == BYK4_FORMAT_VERSION_V2 {
            header.gate_policy.mode = GateMode::SpanTagger1Pass;
            for preset in header.gate_presets.values_mut() {
                preset.mode = GateMode::SpanTagger1Pass;
                if preset.max_span_tokens.is_none() {
                    preset.max_span_tokens = header.gate_policy.max_span_tokens;
                }
                if preset.passes.is_none() {
                    preset.passes = Some(1);
                }
            }
        }
        header.config.validate()?;

        let payload_base_offset = align_up(header_end, BYK4_ALIGNMENT);
        if bytes.len() < payload_base_offset {
            return Err(Byk4Error::TooShort { len: bytes.len(), needed: payload_base_offset });
        }

        let mut index = HashMap::with_capacity(header.tensors.len());
        for (i, t) in header.tensors.iter_mut().enumerate() {
            if t.block_size == 0 {
                t.block_size = t.dtype.block_size();
            }
            let end = payload_base_offset
                .saturating_add(t.offset)
                .saturating_add(t.nbytes);
            if end > bytes.len() {
                return Err(Byk4Error::TensorOutOfBounds {
                    name: t.name.clone(),
                    end,
                    file_len: bytes.len(),
                });
            }
            index.insert(t.name.clone(), i);
        }

        Ok(Self {
            header,
            payload_base_offset,
            data: bytes,
            index,
        })
    }

    /// Look up tensor metadata by name.
    pub fn tensor_meta(&self, name: &str) -> Option<&TensorMeta> {
        self.index.get(name).map(|&i| &self.header.tensors[i])
    }

    /// Borrow the raw payload bytes for a named tensor.
    pub fn tensor_bytes(&self, name: &str) -> Result<(&TensorMeta, &[u8]), Byk4Error> {
        let meta = self
            .tensor_meta(name)
            .ok_or_else(|| Byk4Error::MissingTensor(name.to_string()))?;
        let start = self.payload_base_offset + meta.offset;
        let end = start + meta.nbytes;
        Ok((meta, &self.data[start..end]))
    }

    /// Raw backing buffer.
    pub fn as_bytes(&self) -> &[u8] {
        &self.data
    }
}

#[inline]
pub const fn align_up(val: usize, align: usize) -> usize {
    val.div_ceil(align) * align
}

/// Builder for creating valid `.byk4` v1 or v2 binary buffers (useful for synthetic tests and tooling).
pub struct Byk4Builder {
    format_version: u32,
    arch: Option<String>,
    model_version: String,
    step: u64,
    emb_quant: EmbQuant,
    config: ByakaranConfig,
    gate_policy: GatePolicy,
    gate_presets: BTreeMap<String, GatePolicy>,
    tensors: Vec<TensorMeta>,
    payload: Vec<u8>,
}

impl Byk4Builder {
    /// Create a `.byk4` v1 (Seq2Seq) builder.
    pub fn new(
        model_version: impl Into<String>,
        emb_quant: EmbQuant,
        config: ByakaranConfig,
        gate_policy: GatePolicy,
        gate_presets: BTreeMap<String, GatePolicy>,
    ) -> Self {
        Self {
            format_version: BYK4_FORMAT_VERSION,
            arch: None,
            model_version: model_version.into(),
            step: 0,
            emb_quant,
            config,
            gate_policy,
            gate_presets,
            tensors: Vec::new(),
            payload: Vec::new(),
        }
    }

    /// Create a `.byk4` v2 (Span-Only Tagger + Local Span Infill) builder.
    pub fn new_v2(
        model_version: impl Into<String>,
        config: ByakaranConfig,
        gate_policy: GatePolicy,
        gate_presets: BTreeMap<String, GatePolicy>,
    ) -> Self {
        Self {
            format_version: BYK4_FORMAT_VERSION_V2,
            arch: Some("ByakaranSpan".to_string()),
            model_version: model_version.into(),
            step: 0,
            emb_quant: EmbQuant::Q8_0,
            config,
            gate_policy,
            gate_presets,
            tensors: Vec::new(),
            payload: Vec::new(),
        }
    }

    pub fn add_tensor(&mut self, name: impl Into<String>, shape: Vec<usize>, dtype: DType, data: &[u8]) {
        let aligned = align_up(self.payload.len(), BYK4_ALIGNMENT);
        self.payload.resize(aligned, 0);
        let offset = self.payload.len();
        self.payload.extend_from_slice(data);
        self.tensors.push(TensorMeta {
            name: name.into(),
            shape,
            dtype,
            block_size: dtype.block_size(),
            offset,
            nbytes: data.len(),
        });
    }

    pub fn finish(self) -> Vec<u8> {
        let mut weight_tying = HashMap::new();
        weight_tying.insert("lm_head.weight".to_string(), "tok_emb.weight".to_string());

        let format = if self.format_version == BYK4_FORMAT_VERSION_V2 {
            BYK4_FORMAT_NAME_V2.to_string()
        } else {
            BYK4_FORMAT_NAME.to_string()
        };

        let header = Byk4Header {
            format,
            format_version: self.format_version,
            arch: self.arch,
            model_version: self.model_version,
            step: self.step,
            soup_alpha: None,
            emb_quant: self.emb_quant,
            weight_tying,
            config: self.config,
            gate_policy: self.gate_policy,
            gate_presets: self.gate_presets,
            tensors: self.tensors,
        };
        let header_json = serde_json::to_vec(&header).expect("serialize byk4 header");
        let header_len = header_json.len() as u32;
        let payload_base = align_up(12 + header_json.len(), BYK4_ALIGNMENT);

        let mut out = Vec::with_capacity(payload_base + self.payload.len());
        out.extend_from_slice(BYK4_MAGIC);
        out.extend_from_slice(&self.format_version.to_le_bytes());
        out.extend_from_slice(&header_len.to_le_bytes());
        out.extend_from_slice(&header_json);
        out.resize(payload_base, 0);
        out.extend_from_slice(&self.payload);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::quant::quantize_fp16;

    #[test]
    fn byk4_roundtrip_and_alignment() {
        let cfg = ByakaranConfig {
            vocab_size: 32,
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
        let policy = GatePolicy {
            mode: GateMode::Weighted,
            sent_threshold: 0.5,
            max_tok_threshold: None,
            weight: Some(0.6),
            span_margin: None,
            max_span_tokens: None,
            passes: None,
            default_preset: None,
        };
        let mut presets = BTreeMap::new();
        presets.insert("balanced".into(), policy.clone());

        let mut builder = Byk4Builder::new("v0.1", EmbQuant::Q8_0, cfg, policy, presets);
        let t1 = quantize_fp16(&[1.0, 2.0, 3.0]);
        let t2 = quantize_fp16(&[-4.0, 5.0]);
        builder.add_tensor("a", vec![3], DType::Fp16, &t1);
        builder.add_tensor("b", vec![2], DType::Fp16, &t2);
        let bytes = builder.finish();

        let parsed = Byk4File::from_bytes(bytes).expect("parse valid byk4");
        assert_eq!(parsed.payload_base_offset % 32, 0);
        assert_eq!(parsed.header.model_version, "v0.1");
        let (ma, ba) = parsed.tensor_bytes("a").unwrap();
        assert_eq!(ma.offset, 0);
        assert_eq!(ba, t1.as_slice());
        let (mb, bb) = parsed.tensor_bytes("b").unwrap();
        assert_eq!(mb.offset % 32, 0);
        assert_eq!(bb, t2.as_slice());
    }

    #[test]
    fn byk4_rejects_bad_magic_and_version() {
        assert!(matches!(
            Byk4File::from_bytes(b"NOPE\x01\x00\x00\x00\x00\x00\x00\x00".to_vec()),
            Err(Byk4Error::BadMagic(_))
        ));
        assert!(matches!(
            Byk4File::from_bytes(b"BYK4\x03\x00\x00\x00\x00\x00\x00\x00".to_vec()),
            Err(Byk4Error::UnsupportedVersion(3))
        ));
    }

    #[test]
    fn byk4_v2_json_schema_with_aliases_and_omitted_optional_fields() {
        let header_json = serde_json::json!({
            "format": "byakaran_span_q4_b128_v2",
            "format_version": 2,
            "arch": "ByakaranSpan",
            "model_version": "v0.1",
            "config": {
                "vocab_size": 32768,
                "d_model": 512,
                "n_enc": 12,
                "n_dec": 2,
                "n_heads": 8,
                "n_kv_heads": 2,
                "d_ff": 1536,
                "d_dec_ff": 1536,
                "max_len": 256,
                "pad_id": 31745,
                "bos_id": 31746,
                "eos_id": 31747,
                "dropout": 0.05,
                "arch": "ByakaranSpan",
                "version": "v0.1"
            },
            "tokenizer": {
                "name": "consica-v11-nepali-32k",
                "vocab_size": 32768,
                "pad_id": 31745,
                "bos_id": 31746,
                "eos_id": 31747
            },
            "weight_tying": {"lm_head.weight": "tok_emb.weight"},
            "gate_policy": {
                "mode": "span_tagger_1pass",
                "default_preset": "balanced",
                "sent_threshold": 0.7,
                "span_margin": 2.0,
                "max_span_tokens": 8,
                "passes": 1
            },
            "gate_presets": {
                "balanced": {"sent_threshold": 0.7, "span_margin": 2.0},
                "max_recall": {"sent_threshold": 0.6, "span_margin": 1.5},
                "high_prec_95": {"sent_threshold": 0.85, "span_margin": 3.0},
                "ultra_safe_97": {"sent_threshold": 0.92, "span_margin": 4.0}
            },
            "tensors": [
                {"name": "enc_norm.weight", "dtype": "fp16", "shape": [2], "offset": 0, "nbytes": 4}
            ]
        });
        let hbytes = serde_json::to_vec(&header_json).unwrap();
        let payload_base = align_up(12 + hbytes.len(), BYK4_ALIGNMENT);
        let mut buf = Vec::with_capacity(payload_base + 4);
        buf.extend_from_slice(BYK4_MAGIC);
        buf.extend_from_slice(&2u32.to_le_bytes());
        buf.extend_from_slice(&(hbytes.len() as u32).to_le_bytes());
        buf.extend_from_slice(&hbytes);
        buf.resize(payload_base, 0);
        buf.extend_from_slice(&quantize_fp16(&[1.0, 2.0]));

        let parsed = Byk4File::from_bytes(buf).expect("parse v2 byk4");
        assert_eq!(parsed.header.format_version, 2);
        assert_eq!(parsed.header.format, BYK4_FORMAT_NAME_V2);
        assert_eq!(parsed.header.model_version, "v0.1");
        assert_eq!(parsed.header.config.d, 512);
        assert_eq!(parsed.header.config.ff, 1536);
        assert_eq!(parsed.header.config.dec_ff(), 1536);
        assert_eq!(parsed.header.gate_policy.mode, GateMode::SpanTagger1Pass);
        assert_eq!(parsed.header.gate_presets["high_prec_95"].mode, GateMode::SpanTagger1Pass);
        assert_eq!(parsed.header.gate_presets["high_prec_95"].span_margin, Some(3.0));
        assert_eq!(parsed.tensor_meta("enc_norm.weight").unwrap().block_size, 1);
    }

    #[test]
    fn gate_policy_modes() {
        let sent_only = GatePolicy {
            mode: GateMode::SentOnly,
            sent_threshold: 0.7,
            max_tok_threshold: None,
            weight: None,
            span_margin: None,
            max_span_tokens: None,
            passes: None,
            default_preset: None,
        };
        assert!(!sent_only.should_decode(0.69, 0.99));
        assert!(sent_only.should_decode(0.70, 0.01));

        let and_dec = GatePolicy {
            mode: GateMode::AndDecode,
            sent_threshold: 0.6,
            max_tok_threshold: Some(0.5),
            weight: None,
            span_margin: None,
            max_span_tokens: None,
            passes: None,
            default_preset: None,
        };
        assert!(!and_dec.should_decode(0.8, 0.4));
        assert!(and_dec.should_decode(0.8, 0.6));

        let or_dec = GatePolicy {
            mode: GateMode::OrDecode,
            sent_threshold: 0.8,
            max_tok_threshold: Some(0.7),
            weight: None,
            span_margin: None,
            max_span_tokens: None,
            passes: None,
            default_preset: None,
        };
        assert!(!or_dec.should_decode(0.5, 0.5));
        assert!(or_dec.should_decode(0.5, 0.75));

        let weighted = GatePolicy {
            mode: GateMode::Weighted,
            sent_threshold: 0.6,
            max_tok_threshold: None,
            weight: Some(0.7),
            span_margin: None,
            max_span_tokens: None,
            passes: None,
            default_preset: None,
        };
        // 0.7*0.5 + 0.3*0.9 = 0.35 + 0.27 = 0.62 >= 0.6
        assert!(weighted.should_decode(0.5, 0.9));
        // 0.7*0.5 + 0.3*0.5 = 0.50 < 0.6
        assert!(!weighted.should_decode(0.5, 0.5));

        let span = GatePolicy::span_tagger(0.7, 2.0);
        assert!(!span.should_decode(0.69, 0.0));
        assert!(span.should_decode(0.70, 0.0));
    }
}
