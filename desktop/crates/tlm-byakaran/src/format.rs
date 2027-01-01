//! `.byk4` v1 binary format parser and builder for Byakaran v0.1.
//!
//! Layout:
//! - `bytes[0..4]`:   ASCII magic `b"BYK4"`
//! - `bytes[4..8]`:   `u32` LE `format_version = 1`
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
pub const BYK4_FORMAT_NAME: &str = "byakaran_q4_b128_v1";
pub const BYK4_ALIGNMENT: usize = 32;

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
                write!(f, "unsupported byk4 format_version: {v} (expected {BYK4_FORMAT_VERSION})")
            }
            Byk4Error::InvalidHeaderUtf8(e) => write!(f, "invalid byk4 header UTF-8: {e}"),
            Byk4Error::InvalidHeaderJson(e) => write!(f, "invalid byk4 header JSON: {e}"),
            Byk4Error::UnsupportedFormat(s) => {
                write!(f, "unsupported byk4 format '{s}' (expected '{BYK4_FORMAT_NAME}')")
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
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ByakaranConfig {
    pub vocab_size: usize,
    pub d: usize,
    pub n_enc: usize,
    pub n_dec: usize,
    pub n_heads: usize,
    pub n_kv_heads: usize,
    pub ff: usize,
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
}

/// Dual-head error detector gating mode.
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
}

/// Dual-head gate policy (thresholds + mode).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GatePolicy {
    pub mode: GateMode,
    pub sent_threshold: f32,
    #[serde(default)]
    pub max_tok_threshold: Option<f32>,
    #[serde(default)]
    pub weight: Option<f32>,
}

impl GatePolicy {
    /// Returns `true` if the decoder should run, `false` for early exit.
    pub fn should_decode(&self, sent_prob: f32, max_tok_prob: f32) -> bool {
        match self.mode {
            GateMode::SentOnly => sent_prob >= self.sent_threshold,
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
    pub block_size: usize,
    pub offset: usize,
    pub nbytes: usize,
}

/// Parsed JSON header of a `.byk4` v1 file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Byk4Header {
    pub format: String,
    pub model_version: String,
    #[serde(default)]
    pub step: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub soup_alpha: Option<f32>,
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
    /// Parse and validate a `.byk4` v1 binary buffer.
    pub fn from_bytes(bytes: Vec<u8>) -> Result<Self, Byk4Error> {
        if bytes.len() < 12 {
            return Err(Byk4Error::TooShort { len: bytes.len(), needed: 12 });
        }
        let magic: [u8; 4] = [bytes[0], bytes[1], bytes[2], bytes[3]];
        if &magic != BYK4_MAGIC {
            return Err(Byk4Error::BadMagic(magic));
        }
        let version = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);
        if version != BYK4_FORMAT_VERSION {
            return Err(Byk4Error::UnsupportedVersion(version));
        }
        let header_len = u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]) as usize;
        let header_end = 12usize.saturating_add(header_len);
        if bytes.len() < header_end {
            return Err(Byk4Error::TooShort { len: bytes.len(), needed: header_end });
        }
        let header_str = std::str::from_utf8(&bytes[12..header_end])
            .map_err(|e| Byk4Error::InvalidHeaderUtf8(e.to_string()))?;
        let header: Byk4Header = serde_json::from_str(header_str)
            .map_err(|e| Byk4Error::InvalidHeaderJson(e.to_string()))?;

        if header.format != BYK4_FORMAT_NAME {
            return Err(Byk4Error::UnsupportedFormat(header.format.clone()));
        }
        header.config.validate()?;

        let payload_base_offset = align_up(header_end, BYK4_ALIGNMENT);
        if bytes.len() < payload_base_offset {
            return Err(Byk4Error::TooShort { len: bytes.len(), needed: payload_base_offset });
        }

        let mut index = HashMap::with_capacity(header.tensors.len());
        for (i, t) in header.tensors.iter().enumerate() {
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

/// Builder for creating valid `.byk4` v1 binary buffers (useful for synthetic tests and tooling).
pub struct Byk4Builder {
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
    pub fn new(
        model_version: impl Into<String>,
        emb_quant: EmbQuant,
        config: ByakaranConfig,
        gate_policy: GatePolicy,
        gate_presets: BTreeMap<String, GatePolicy>,
    ) -> Self {
        Self {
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

        let header = Byk4Header {
            format: BYK4_FORMAT_NAME.to_string(),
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
        out.extend_from_slice(&BYK4_FORMAT_VERSION.to_le_bytes());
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
            Byk4File::from_bytes(b"BYK4\x02\x00\x00\x00\x00\x00\x00\x00".to_vec()),
            Err(Byk4Error::UnsupportedVersion(2))
        ));
    }

    #[test]
    fn gate_policy_modes() {
        let sent_only = GatePolicy {
            mode: GateMode::SentOnly,
            sent_threshold: 0.7,
            max_tok_threshold: None,
            weight: None,
        };
        assert!(!sent_only.should_decode(0.69, 0.99));
        assert!(sent_only.should_decode(0.70, 0.01));

        let and_dec = GatePolicy {
            mode: GateMode::AndDecode,
            sent_threshold: 0.6,
            max_tok_threshold: Some(0.5),
            weight: None,
        };
        assert!(!and_dec.should_decode(0.8, 0.4));
        assert!(and_dec.should_decode(0.8, 0.6));

        let or_dec = GatePolicy {
            mode: GateMode::OrDecode,
            sent_threshold: 0.8,
            max_tok_threshold: Some(0.7),
            weight: None,
        };
        assert!(!or_dec.should_decode(0.5, 0.5));
        assert!(or_dec.should_decode(0.5, 0.75));

        let weighted = GatePolicy {
            mode: GateMode::Weighted,
            sent_threshold: 0.6,
            max_tok_threshold: None,
            weight: Some(0.7),
        };
        // 0.7*0.5 + 0.3*0.9 = 0.35 + 0.27 = 0.62 >= 0.6
        assert!(weighted.should_decode(0.5, 0.9));
        // 0.7*0.5 + 0.3*0.5 = 0.50 < 0.6
        assert!(!weighted.should_decode(0.5, 0.5));
    }
}
