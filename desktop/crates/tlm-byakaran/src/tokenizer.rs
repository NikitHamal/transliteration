//! Pure-Rust HuggingFace `tokenizer.json` Unigram + BPE loader for Byakaran v0.1 (Consica-v11 32k).
//!
//! Supports both **Unigram** (Viterbi DP over a compact prefix trie, used by Consica-v11 32k with
//! `ByteLevel { use_regex: false, add_prefix_space: false }`) and **BPE** models.
//! Works natively and on `wasm32-unknown-unknown` with zero C dependencies.

use serde::Deserialize;
use std::collections::HashMap;
use std::fmt;
use unicode_normalization::UnicodeNormalization;

pub const CONSICA_ENDOFTEXT_ID: u32 = 31744;
pub const CONSICA_PAD_ID: u32 = 31745;
pub const CONSICA_BOS_ID: u32 = 31746;
pub const CONSICA_EOS_ID: u32 = 31747;
pub const DEFAULT_MAX_INPUT_TOKENS: usize = 110;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TokenizerError {
    Json(String),
    UnsupportedModel(String),
    InvalidVocab(String),
    InvalidMerge(String),
}

impl fmt::Display for TokenizerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TokenizerError::Json(e) => write!(f, "tokenizer.json parse error: {e}"),
            TokenizerError::UnsupportedModel(m) => {
                write!(
                    f,
                    "unsupported tokenizer model type '{m}' (expected 'Unigram' or 'BPE')"
                )
            }
            TokenizerError::InvalidVocab(e) => write!(f, "invalid tokenizer vocab: {e}"),
            TokenizerError::InvalidMerge(m) => write!(f, "invalid BPE merge entry: '{m}'"),
        }
    }
}

impl std::error::Error for TokenizerError {}

#[derive(Debug, Clone)]
struct TrieNode<V> {
    children: Vec<(u8, u32)>,
    value: Option<V>,
}

impl<V> Default for TrieNode<V> {
    fn default() -> Self {
        Self {
            children: Vec::new(),
            value: None,
        }
    }
}

#[derive(Debug, Clone)]
struct ByteTrie<V> {
    nodes: Vec<TrieNode<V>>,
}

impl<V> ByteTrie<V> {
    fn new() -> Self {
        Self {
            nodes: vec![TrieNode::default()],
        }
    }

    fn insert(&mut self, key: &[u8], value: V) {
        let mut node = 0usize;
        for &b in key {
            let children = &self.nodes[node].children;
            match children.binary_search_by_key(&b, |&(k, _)| k) {
                Ok(idx) => {
                    node = self.nodes[node].children[idx].1 as usize;
                }
                Err(pos) => {
                    let next_id = self.nodes.len() as u32;
                    self.nodes.push(TrieNode::default());
                    self.nodes[node].children.insert(pos, (b, next_id));
                    node = next_id as usize;
                }
            }
        }
        self.nodes[node].value = Some(value);
    }

    fn insert_if_better(&mut self, key: &[u8], value: V, is_better: impl FnOnce(&V, &V) -> bool) {
        let mut node = 0usize;
        for &b in key {
            let children = &self.nodes[node].children;
            match children.binary_search_by_key(&b, |&(k, _)| k) {
                Ok(idx) => {
                    node = self.nodes[node].children[idx].1 as usize;
                }
                Err(pos) => {
                    let next_id = self.nodes.len() as u32;
                    self.nodes.push(TrieNode::default());
                    self.nodes[node].children.insert(pos, (b, next_id));
                    node = next_id as usize;
                }
            }
        }
        let slot = &mut self.nodes[node].value;
        if slot.as_ref().is_none_or(|cur| is_better(&value, cur)) {
            *slot = Some(value);
        }
    }

    #[inline]
    fn step(&self, node: usize, b: u8) -> Option<usize> {
        let children = &self.nodes[node].children;
        if children.len() <= 8 {
            for &(k, next) in children {
                if k == b {
                    return Some(next as usize);
                }
                if k > b {
                    break;
                }
            }
            None
        } else {
            children
                .binary_search_by_key(&b, |&(k, _)| k)
                .ok()
                .map(|idx| children[idx].1 as usize)
        }
    }
}

#[derive(Debug, Clone)]
enum TokenizerModel {
    Bpe {
        merges: HashMap<(String, String), usize>,
    },
    Unigram {
        trie: ByteTrie<(u32, f64)>,
        min_score: f64,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PreTokMode {
    ByteLevel {
        add_prefix_space: bool,
        use_regex: bool,
    },
    Metaspace {
        replacement: char,
        add_prefix_space: bool,
    },
    Whitespace,
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DecoderMode {
    ByteLevel,
    Metaspace {
        replacement: char,
        add_prefix_space: bool,
    },
    Plain,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NormMode {
    None,
    Nfc,
    Nfkc,
}

/// Pure-Rust tokenizer loaded from a HuggingFace `tokenizer.json` (supports Unigram and BPE).
#[derive(Debug, Clone)]
pub struct BpeTokenizer {
    vocab: HashMap<String, u32>,
    id_to_token: Vec<String>,
    model: TokenizerModel,
    added_trie: ByteTrie<u32>,
    added_first_bytes: [bool; 256],
    has_added_tokens: bool,
    special_ids: HashMap<u32, ()>,
    unk_id: Option<u32>,
    byte_fallback: bool,
    norm_mode: NormMode,
    pre_tok: PreTokMode,
    decoder: DecoderMode,
    byte_encoder: [char; 256],
    byte_decoder: HashMap<char, u8>,
}

#[derive(Deserialize)]
struct HfTokenizerJson {
    #[serde(default)]
    added_tokens: Vec<HfAddedToken>,
    #[serde(default)]
    normalizer: Option<serde_json::Value>,
    #[serde(default)]
    pre_tokenizer: Option<serde_json::Value>,
    #[serde(default)]
    decoder: Option<serde_json::Value>,
    model: HfModel,
}

#[derive(Deserialize)]
struct HfAddedToken {
    id: u32,
    content: String,
    #[serde(default)]
    special: bool,
}

#[derive(Deserialize)]
struct HfModel {
    #[serde(rename = "type", default)]
    model_type: Option<String>,
    vocab: serde_json::Value,
    #[serde(default)]
    merges: Vec<serde_json::Value>,
    #[serde(default)]
    unk_token: Option<String>,
    #[serde(default)]
    unk_id: Option<u32>,
    #[serde(default)]
    byte_fallback: Option<bool>,
}

fn build_gpt2_byte_tables() -> ([char; 256], HashMap<char, u8>) {
    let mut bs: Vec<u8> = Vec::with_capacity(256);
    bs.extend(b'!'..=b'~');
    bs.extend(0xA1u8..=0xACu8);
    bs.extend(0xAEu8..=0xFFu8);

    let mut cs: Vec<u32> = bs.iter().map(|&b| b as u32).collect();
    let mut n = 0u32;
    for b in 0u8..=255u8 {
        if !bs.contains(&b) {
            bs.push(b);
            cs.push(256 + n);
            n += 1;
        }
    }

    let mut enc = ['\0'; 256];
    let mut dec = HashMap::with_capacity(256);
    for (b, c) in bs.into_iter().zip(cs) {
        let ch = char::from_u32(c).unwrap();
        enc[b as usize] = ch;
        dec.insert(ch, b);
    }
    (enc, dec)
}

fn detect_norm_mode(val: &Option<serde_json::Value>) -> NormMode {
    let Some(v) = val else { return NormMode::None };
    match v.get("type").and_then(|t| t.as_str()) {
        Some("NFC") => NormMode::Nfc,
        Some("NFKC") => NormMode::Nfkc,
        Some("Sequence") => {
            if let Some(arr) = v.get("normalizers").and_then(|a| a.as_array()) {
                for item in arr {
                    let m = detect_norm_mode(&Some(item.clone()));
                    if m != NormMode::None {
                        return m;
                    }
                }
            }
            NormMode::None
        }
        _ => NormMode::None,
    }
}

fn detect_pre_tok(val: &Option<serde_json::Value>) -> PreTokMode {
    let Some(v) = val else { return PreTokMode::None };
    match v.get("type").and_then(|t| t.as_str()) {
        Some("ByteLevel") => {
            let add_prefix_space = v
                .get("add_prefix_space")
                .and_then(|b| b.as_bool())
                .unwrap_or(false);
            let use_regex = v
                .get("use_regex")
                .and_then(|b| b.as_bool())
                .unwrap_or(true);
            PreTokMode::ByteLevel {
                add_prefix_space,
                use_regex,
            }
        }
        Some("Metaspace") => {
            let replacement = v
                .get("replacement")
                .and_then(|s| s.as_str())
                .and_then(|s| s.chars().next())
                .unwrap_or('▁');
            let add_prefix_space = v
                .get("add_prefix_space")
                .and_then(|b| b.as_bool())
                .unwrap_or(true);
            PreTokMode::Metaspace { replacement, add_prefix_space }
        }
        Some("Whitespace") | Some("WhitespaceSplit") => PreTokMode::Whitespace,
        Some("Sequence") => {
            if let Some(arr) = v.get("pretokenizers").and_then(|a| a.as_array()) {
                for item in arr {
                    let m = detect_pre_tok(&Some(item.clone()));
                    if m != PreTokMode::None {
                        return m;
                    }
                }
            }
            PreTokMode::None
        }
        _ => PreTokMode::None,
    }
}

fn detect_decoder(val: &Option<serde_json::Value>) -> DecoderMode {
    let Some(v) = val else { return DecoderMode::Plain };
    match v.get("type").and_then(|t| t.as_str()) {
        Some("ByteLevel") => DecoderMode::ByteLevel,
        Some("Metaspace") => {
            let replacement = v
                .get("replacement")
                .and_then(|s| s.as_str())
                .and_then(|s| s.chars().next())
                .unwrap_or('▁');
            let add_prefix_space = v
                .get("add_prefix_space")
                .and_then(|b| b.as_bool())
                .unwrap_or(true);
            DecoderMode::Metaspace { replacement, add_prefix_space }
        }
        Some("Sequence") => {
            if let Some(arr) = v.get("decoders").and_then(|a| a.as_array()) {
                for item in arr {
                    let m = detect_decoder(&Some(item.clone()));
                    if m != DecoderMode::Plain {
                        return m;
                    }
                }
            }
            DecoderMode::Plain
        }
        _ => DecoderMode::Plain,
    }
}

impl BpeTokenizer {
    /// Parse a HuggingFace `tokenizer.json` string (Unigram or BPE).
    pub fn from_json_str(json: &str) -> Result<Self, TokenizerError> {
        let parsed: HfTokenizerJson =
            serde_json::from_str(json).map_err(|e| TokenizerError::Json(e.to_string()))?;

        let is_unigram = match parsed.model.model_type.as_deref() {
            Some("Unigram") => true,
            Some("BPE") => false,
            None => parsed.model.vocab.is_array(),
            Some(other) => return Err(TokenizerError::UnsupportedModel(other.to_string())),
        };

        let (mut vocab, mut id_to_token, model) = if is_unigram {
            let Some(arr) = parsed.model.vocab.as_array() else {
                return Err(TokenizerError::InvalidVocab(
                    "Unigram model.vocab must be an array of [piece, score] pairs".to_string(),
                ));
            };
            let mut vocab = HashMap::with_capacity(arr.len() + parsed.added_tokens.len());
            let mut id_to_token = Vec::with_capacity(arr.len() + parsed.added_tokens.len());
            let mut trie = ByteTrie::new();
            let mut min_score = 0.0_f64;

            for (idx, item) in arr.iter().enumerate() {
                let Some(pair) = item.as_array() else {
                    return Err(TokenizerError::InvalidVocab(format!(
                        "Unigram vocab entry {idx} is not an array"
                    )));
                };
                if pair.len() != 2 {
                    return Err(TokenizerError::InvalidVocab(format!(
                        "Unigram vocab entry {idx} must have length 2"
                    )));
                }
                let Some(piece) = pair[0].as_str() else {
                    return Err(TokenizerError::InvalidVocab(format!(
                        "Unigram vocab entry {idx} piece is not a string"
                    )));
                };
                let Some(score) = pair[1].as_f64() else {
                    return Err(TokenizerError::InvalidVocab(format!(
                        "Unigram vocab entry {idx} score is not a number"
                    )));
                };
                let id = idx as u32;
                id_to_token.push(piece.to_string());
                vocab.entry(piece.to_string()).or_insert(id);
                if !piece.is_empty() {
                    trie.insert_if_better(piece.as_bytes(), (id, score), |new, cur| new.1 > cur.1);
                }
                if score < min_score {
                    min_score = score;
                }
            }
            (vocab, id_to_token, TokenizerModel::Unigram { trie, min_score })
        } else {
            let vocab: HashMap<String, u32> = serde_json::from_value(parsed.model.vocab)
                .map_err(|e| TokenizerError::InvalidVocab(e.to_string()))?;
            let max_id = vocab.values().copied().max().unwrap_or(0) as usize;
            let mut id_to_token = vec![String::new(); if vocab.is_empty() { 0 } else { max_id + 1 }];
            for (tok, &id) in &vocab {
                if (id as usize) < id_to_token.len() {
                    id_to_token[id as usize] = tok.clone();
                }
            }

            let mut merges = HashMap::with_capacity(parsed.model.merges.len());
            for (rank, entry) in parsed.model.merges.into_iter().enumerate() {
                let (a, b) = match entry {
                    serde_json::Value::String(s) => {
                        let Some((left, right)) = s.split_once(' ') else {
                            return Err(TokenizerError::InvalidMerge(s));
                        };
                        (left.to_string(), right.to_string())
                    }
                    serde_json::Value::Array(arr) if arr.len() == 2 => {
                        let Some(left) = arr[0].as_str() else {
                            return Err(TokenizerError::InvalidMerge(format!("{arr:?}")));
                        };
                        let Some(right) = arr[1].as_str() else {
                            return Err(TokenizerError::InvalidMerge(format!("{arr:?}")));
                        };
                        (left.to_string(), right.to_string())
                    }
                    other => return Err(TokenizerError::InvalidMerge(other.to_string())),
                };
                merges.insert((a, b), rank);
            }
            (vocab, id_to_token, TokenizerModel::Bpe { merges })
        };

        let mut added_trie = ByteTrie::new();
        let mut added_first_bytes = [false; 256];
        let mut has_added_tokens = false;
        let mut special_ids = HashMap::new();
        for at in parsed.added_tokens {
            let id_usize = at.id as usize;
            if id_usize >= id_to_token.len() {
                id_to_token.resize(id_usize + 1, String::new());
            }
            id_to_token[id_usize] = at.content.clone();
            vocab.entry(at.content.clone()).or_insert(at.id);
            if at.special || at.id >= CONSICA_ENDOFTEXT_ID {
                special_ids.insert(at.id, ());
            }
            if !at.content.is_empty() {
                added_first_bytes[at.content.as_bytes()[0] as usize] = true;
                added_trie.insert(at.content.as_bytes(), at.id);
                has_added_tokens = true;
            }
        }
        // Always treat Consica special IDs as special during decode stripping if present
        for &sid in &[
            CONSICA_ENDOFTEXT_ID,
            CONSICA_PAD_ID,
            CONSICA_BOS_ID,
            CONSICA_EOS_ID,
        ] {
            special_ids.insert(sid, ());
        }

        let unk_id = parsed.model.unk_id.or_else(|| {
            parsed
                .model
                .unk_token
                .as_deref()
                .and_then(|u| vocab.get(u).copied())
        });
        let byte_fallback = parsed.model.byte_fallback.unwrap_or(false);
        let norm_mode = detect_norm_mode(&parsed.normalizer);
        let pre_tok = detect_pre_tok(&parsed.pre_tokenizer);
        let decoder = detect_decoder(&parsed.decoder);
        let (byte_encoder, byte_decoder) = build_gpt2_byte_tables();

        Ok(Self {
            vocab,
            id_to_token,
            model,
            added_trie,
            added_first_bytes,
            has_added_tokens,
            special_ids,
            unk_id,
            byte_fallback,
            norm_mode,
            pre_tok,
            decoder,
            byte_encoder,
            byte_decoder,
        })
    }

    pub fn vocab_size(&self) -> usize {
        self.id_to_token.len()
    }

    pub fn token_to_id(&self, token: &str) -> Option<u32> {
        self.vocab.get(token).copied()
    }

    pub fn id_to_token(&self, id: u32) -> Option<&str> {
        self.id_to_token.get(id as usize).map(String::as_str)
    }

    /// Encode text into raw content token IDs (without BOS/EOS).
    pub fn encode(&self, text: &str) -> Vec<u32> {
        if text.is_empty() {
            return Vec::new();
        }
        let mut out = Vec::new();
        if !self.has_added_tokens {
            self.encode_plain_chunk(text, &mut out);
            return out;
        }
        let bytes = text.as_bytes();
        let mut chunk_start = 0usize;
        let mut i = 0usize;
        while i < bytes.len() {
            if self.added_first_bytes[bytes[i] as usize] {
                if let Some((end, id)) = self.match_added_at(bytes, i) {
                    if i > chunk_start {
                        self.encode_plain_chunk(&text[chunk_start..i], &mut out);
                    }
                    out.push(id);
                    chunk_start = end;
                    i = end;
                    continue;
                }
            }
            i += 1;
        }
        if chunk_start < bytes.len() {
            self.encode_plain_chunk(&text[chunk_start..], &mut out);
        }
        out
    }

    fn match_added_at(&self, bytes: &[u8], start: usize) -> Option<(usize, u32)> {
        let mut node = 0usize;
        let mut best: Option<(usize, u32)> = None;
        for (offset, &b) in bytes[start..].iter().enumerate() {
            let Some(next) = self.added_trie.step(node, b) else {
                break;
            };
            node = next;
            if let Some(id) = self.added_trie.nodes[node].value {
                best = Some((start + offset + 1, id));
            }
        }
        best
    }

    /// Wrap text as `[bos_id] + encode(text)[:max_input_tokens] + [eos_id]`.
    pub fn encode_wrapped(&self, text: &str, bos_id: u32, eos_id: u32, max_input_tokens: usize) -> Vec<u32> {
        let mut ids = self.encode(text);
        if ids.len() > max_input_tokens {
            ids.truncate(max_input_tokens);
        }
        let mut wrapped = Vec::with_capacity(ids.len() + 2);
        wrapped.push(bos_id);
        wrapped.extend_from_slice(&ids);
        wrapped.push(eos_id);
        wrapped
    }

    /// Decode token IDs back to UTF-8 text (skipping special tokens when `skip_special` is true).
    pub fn decode(&self, ids: &[u32], skip_special: bool) -> String {
        self.decode_with_spans(ids, skip_special).0
    }

    /// Decode token IDs back to UTF-8 text and return the `(byte_start, byte_end)` span in the
    /// decoded string for each non-skipped token.
    pub fn decode_with_spans(&self, ids: &[u32], skip_special: bool) -> (String, Vec<(usize, usize)>) {
        let mut pieces = String::new();
        let mut raw_bytes: Vec<u8> = Vec::new();
        let mut raw_spans: Vec<(usize, usize)> = Vec::with_capacity(ids.len());

        let flush_bytes = |raw: &mut Vec<u8>, dst: &mut String| {
            if !raw.is_empty() {
                dst.push_str(&String::from_utf8_lossy(raw));
                raw.clear();
            }
        };

        for &id in ids {
            if skip_special && self.special_ids.contains_key(&id) {
                continue;
            }
            let Some(tok) = self.id_to_token.get(id as usize) else {
                raw_spans.push((pieces.len() + raw_bytes.len(), pieces.len() + raw_bytes.len()));
                continue;
            };
            let start = pieces.len() + raw_bytes.len();
            match self.decoder {
                DecoderMode::ByteLevel => {
                    for ch in tok.chars() {
                        if let Some(&b) = self.byte_decoder.get(&ch) {
                            raw_bytes.push(b);
                        } else {
                            flush_bytes(&mut raw_bytes, &mut pieces);
                            pieces.push(ch);
                        }
                    }
                }
                DecoderMode::Metaspace { .. } | DecoderMode::Plain => {
                    if let Some(b) = parse_byte_fallback_token(tok) {
                        raw_bytes.push(b);
                    } else {
                        flush_bytes(&mut raw_bytes, &mut pieces);
                        pieces.push_str(tok);
                    }
                }
            }
            let end = pieces.len() + raw_bytes.len();
            raw_spans.push((start, end));
        }
        flush_bytes(&mut raw_bytes, &mut pieces);

        match self.decoder {
            DecoderMode::Metaspace {
                replacement,
                add_prefix_space,
            } => {
                // Recompute byte offsets after replacing `replacement` with ASCII space `' '`
                let mut map_offset = vec![0usize; pieces.len() + 1];
                let mut out_pos = 0usize;
                for (byte_idx, ch) in pieces.char_indices() {
                    let ch_len = ch.len_utf8();
                    let new_len = if ch == replacement { 1 } else { ch_len };
                    for slot in &mut map_offset[byte_idx..byte_idx + ch_len] {
                        *slot = out_pos;
                    }
                    out_pos += new_len;
                }
                map_offset[pieces.len()] = out_pos;

                let s = pieces.replace(replacement, " ");
                let stripped = add_prefix_space && s.starts_with(' ');
                let final_text = if stripped {
                    s[1..].to_string()
                } else {
                    s
                };
                let max_len = final_text.len();
                let spans = raw_spans
                    .into_iter()
                    .map(|(a, b)| {
                        let mut sa = map_offset[a.min(pieces.len())];
                        let mut sb = map_offset[b.min(pieces.len())];
                        if stripped {
                            sa = sa.saturating_sub(1);
                            sb = sb.saturating_sub(1);
                        }
                        (sa.min(max_len), sb.min(max_len))
                    })
                    .collect();
                (final_text, spans)
            }
            DecoderMode::ByteLevel | DecoderMode::Plain => {
                let max_len = pieces.len();
                let spans = raw_spans
                    .into_iter()
                    .map(|(a, b)| (a.min(max_len), b.min(max_len)))
                    .collect();
                (pieces, spans)
            }
        }
    }

    /// Compute UTF-8 byte ranges `(start, end)` inside `text` for a sequence of content token IDs.
    ///
    /// For lossless tokenizers (such as Consica-v11 ByteLevel + Unigram), `decode_with_spans`
    /// recovers exact byte ranges in `text`. For lossy/whitespace tokenizers, falls back to
    /// sequential substring alignment in `text`.
    pub fn token_byte_spans_in_text(&self, text: &str, content_ids: &[u32]) -> Vec<(usize, usize)> {
        let (decoded, spans) = self.decode_with_spans(content_ids, false);
        if text == decoded || text.starts_with(&decoded) {
            return spans;
        }
        let mut out = Vec::with_capacity(content_ids.len());
        let mut cursor = 0usize;
        for &id in content_ids {
            let piece = self.decode(&[id], false);
            let piece_trimmed = piece.trim();
            if !piece.is_empty() {
                if let Some(pos) = text[cursor..].find(&piece) {
                    let s = cursor + pos;
                    let e = s + piece.len();
                    out.push((s, e));
                    cursor = e;
                    continue;
                }
            }
            if !piece_trimmed.is_empty() {
                if let Some(pos) = text[cursor..].find(piece_trimmed) {
                    let s = cursor + pos;
                    let e = s + piece_trimmed.len();
                    out.push((s, e));
                    cursor = e;
                    continue;
                }
            }
            out.push((cursor, cursor));
        }
        out
    }

    fn normalize(&self, s: &str) -> String {
        match self.norm_mode {
            NormMode::None => s.to_string(),
            NormMode::Nfc => s.nfc().collect(),
            NormMode::Nfkc => s.nfkc().collect(),
        }
    }

    fn encode_plain_chunk(&self, chunk: &str, out: &mut Vec<u32>) {
        if chunk.is_empty() {
            return;
        }
        let norm = self.normalize(chunk);
        match self.pre_tok {
            PreTokMode::ByteLevel {
                add_prefix_space,
                use_regex,
            } => {
                let text = if add_prefix_space && !norm.starts_with(' ') {
                    format!(" {norm}")
                } else {
                    norm
                };
                if use_regex {
                    for piece in split_byte_level_pieces(&text) {
                        let mapped: String = piece
                            .as_bytes()
                            .iter()
                            .map(|&b| self.byte_encoder[b as usize])
                            .collect();
                        self.encode_piece(&mapped, out);
                    }
                } else {
                    let mapped: String = text
                        .as_bytes()
                        .iter()
                        .map(|&b| self.byte_encoder[b as usize])
                        .collect();
                    self.encode_piece(&mapped, out);
                }
            }
            PreTokMode::Metaspace {
                replacement,
                add_prefix_space,
            } => {
                let mut s = norm.replace(' ', &replacement.to_string());
                if add_prefix_space && !s.starts_with(replacement) {
                    s.insert(0, replacement);
                }
                // Split keeping replacement at start of each word
                let mut start = 0;
                for (i, ch) in s.char_indices() {
                    if ch == replacement && i > start {
                        self.encode_piece(&s[start..i], out);
                        start = i;
                    }
                }
                if start < s.len() {
                    self.encode_piece(&s[start..], out);
                }
            }
            PreTokMode::Whitespace => {
                for word in norm.split_whitespace() {
                    self.encode_piece(word, out);
                }
            }
            PreTokMode::None => {
                self.encode_piece(&norm, out);
            }
        }
    }

    fn encode_piece(&self, piece: &str, out: &mut Vec<u32>) {
        match &self.model {
            TokenizerModel::Bpe { merges } => self.bpe_encode_piece(piece, merges, out),
            TokenizerModel::Unigram { trie, min_score } => {
                self.unigram_encode_piece(piece, trie, *min_score, out);
            }
        }
    }

    fn unigram_encode_piece(
        &self,
        piece: &str,
        trie: &ByteTrie<(u32, f64)>,
        min_score: f64,
        out: &mut Vec<u32>,
    ) {
        let bytes = piece.as_bytes();
        let n = bytes.len();
        if n == 0 {
            return;
        }

        const NO_TOK: u32 = u32::MAX;
        let mut best_score = vec![f64::NEG_INFINITY; n + 1];
        let mut best_prev = vec![0usize; n + 1];
        let mut best_tok = vec![NO_TOK; n + 1];
        best_score[0] = 0.0;

        let unk_score = min_score - 10.0;

        for start in 0..n {
            let base = best_score[start];
            if !base.is_finite() {
                continue;
            }

            let ch_len = piece[start..].chars().next().map_or(1, char::len_utf8);
            let mut node = 0usize;
            let mut matched_single = false;

            for (offset, &b) in bytes[start..].iter().enumerate() {
                let Some(next) = trie.step(node, b) else {
                    break;
                };
                node = next;
                if let Some((id, score)) = trie.nodes[node].value {
                    let end = start + offset + 1;
                    if end == start + ch_len {
                        matched_single = true;
                    }
                    let cand = base + score;
                    if cand > best_score[end] {
                        best_score[end] = cand;
                        best_prev[end] = start;
                        best_tok[end] = id;
                    }
                }
            }

            if !matched_single {
                let end = start + ch_len;
                let cand = base + unk_score;
                if cand > best_score[end] {
                    best_score[end] = cand;
                    best_prev[end] = start;
                    best_tok[end] = self.unk_id.unwrap_or(NO_TOK);
                }
            }
        }

        let mut rev_ids = Vec::new();
        let mut cur = n;
        while cur > 0 {
            let tok = best_tok[cur];
            if tok != NO_TOK {
                rev_ids.push(tok);
            }
            let prev = best_prev[cur];
            if prev >= cur {
                break;
            }
            cur = prev;
        }
        rev_ids.reverse();
        out.extend_from_slice(&rev_ids);
    }

    fn bpe_encode_piece(
        &self,
        piece: &str,
        merges: &HashMap<(String, String), usize>,
        out: &mut Vec<u32>,
    ) {
        if piece.is_empty() {
            return;
        }
        if let Some(&id) = self.vocab.get(piece) {
            out.push(id);
            return;
        }
        let mut symbols: Vec<String> = piece.chars().map(|c| c.to_string()).collect();
        while symbols.len() >= 2 {
            let mut best_rank = usize::MAX;
            let mut best_idx = None;
            for i in 0..symbols.len() - 1 {
                if let Some(&rank) = merges.get(&(symbols[i].clone(), symbols[i + 1].clone())) {
                    if rank < best_rank {
                        best_rank = rank;
                        best_idx = Some(i);
                    }
                }
            }
            let Some(i) = best_idx else { break };
            let merged = format!("{}{}", symbols[i], symbols[i + 1]);
            symbols[i] = merged;
            symbols.remove(i + 1);
        }

        for sym in symbols {
            if let Some(&id) = self.vocab.get(&sym) {
                out.push(id);
            } else if self.byte_fallback {
                for b in sym.as_bytes() {
                    let btok = format!("<0x{b:02X}>");
                    if let Some(&id) = self.vocab.get(&btok) {
                        out.push(id);
                    } else if let Some(unk) = self.unk_id {
                        out.push(unk);
                    }
                }
            } else if let Some(unk) = self.unk_id {
                out.push(unk);
            }
        }
    }
}

fn parse_byte_fallback_token(tok: &str) -> Option<u8> {
    if tok.len() == 6 && tok.starts_with("<0x") && tok.ends_with('>') {
        u8::from_str_radix(&tok[3..5], 16).ok()
    } else {
        None
    }
}

/// Pure-Rust GPT-2-style pre-tokenization splitter (no regex crate dependency).
/// Keeps leading single space attached to the following word/punctuation run, matching
/// standard ByteLevel BPE behavior for both Latin and Devanagari scripts.
fn split_byte_level_pieces(s: &str) -> Vec<&str> {
    let mut pieces = Vec::new();
    let mut chars = s.char_indices().peekable();

    while let Some(&(start, ch)) = chars.peek() {
        if ch == ' ' {
            chars.next();
            if let Some(&(_, next_ch)) = chars.peek() {
                if !next_ch.is_whitespace() {
                    // Consume leading space + following class run
                    let cls = char_class(next_ch);
                    chars.next();
                    while let Some(&(_, c)) = chars.peek() {
                        if char_class(c) == cls {
                            chars.next();
                        } else {
                            break;
                        }
                    }
                    let end = chars.peek().map_or(s.len(), |&(idx, _)| idx);
                    pieces.push(&s[start..end]);
                    continue;
                }
            }
            // Trailing or consecutive spaces
            while let Some(&(_, c)) = chars.peek() {
                if c.is_whitespace() {
                    chars.next();
                } else {
                    break;
                }
            }
            let end = chars.peek().map_or(s.len(), |&(idx, _)| idx);
            pieces.push(&s[start..end]);
        } else if ch.is_whitespace() {
            chars.next();
            while let Some(&(_, c)) = chars.peek() {
                if c.is_whitespace() {
                    chars.next();
                } else {
                    break;
                }
            }
            let end = chars.peek().map_or(s.len(), |&(idx, _)| idx);
            pieces.push(&s[start..end]);
        } else {
            let cls = char_class(ch);
            chars.next();
            while let Some(&(_, c)) = chars.peek() {
                if char_class(c) == cls {
                    chars.next();
                } else {
                    break;
                }
            }
            let end = chars.peek().map_or(s.len(), |&(idx, _)| idx);
            pieces.push(&s[start..end]);
        }
    }
    pieces
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CharClass {
    Letter,
    Digit,
    Punct,
}

fn char_class(c: char) -> CharClass {
    if c.is_alphabetic() || ('\u{0900}'..='\u{0963}').contains(&c) || ('\u{0971}'..='\u{097F}').contains(&c) {
        CharClass::Letter
    } else if c.is_numeric() {
        CharClass::Digit
    } else {
        CharClass::Punct
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn byte_level_bpe_roundtrip_and_wrap() {
        let tok_json = r#"{
            "added_tokens": [
                {"id": 31744, "content": "<|endoftext|>", "special": true},
                {"id": 31745, "content": "<|pad|>", "special": true},
                {"id": 31746, "content": "<|bos|>", "special": true},
                {"id": 31747, "content": "<|eos|>", "special": true}
            ],
            "normalizer": {"type": "NFC"},
            "pre_tokenizer": {"type": "ByteLevel", "add_prefix_space": false},
            "decoder": {"type": "ByteLevel"},
            "model": {
                "type": "BPE",
                "vocab": {
                    "a": 0,
                    "b": 1,
                    "ab": 2,
                    "Ġ": 3,
                    "Ġa": 4,
                    "Ġab": 5
                },
                "merges": [
                    "a b",
                    ["Ġ", "a"],
                    ["Ġa", "b"]
                ]
            }
        }"#;
        let tok = BpeTokenizer::from_json_str(tok_json).unwrap();
        let ids = tok.encode("ab ab");
        assert_eq!(ids, vec![2, 5]);
        assert_eq!(tok.decode(&ids, true), "ab ab");

        let wrapped = tok.encode_wrapped("ab ab", CONSICA_BOS_ID, CONSICA_EOS_ID, 110);
        assert_eq!(wrapped, vec![31746, 2, 5, 31747]);
        assert_eq!(tok.decode(&wrapped, true), "ab ab");
    }

    #[test]
    fn metaspace_bpe_roundtrip_nepali() {
        let tok_json = r#"{
            "added_tokens": [
                {"id": 31745, "content": "<|pad|>", "special": true},
                {"id": 31746, "content": "<|bos|>", "special": true},
                {"id": 31747, "content": "<|eos|>", "special": true}
            ],
            "normalizer": {"type": "NFC"},
            "pre_tokenizer": {"type": "Metaspace", "replacement": "▁", "add_prefix_space": true},
            "decoder": {"type": "Metaspace", "replacement": "▁", "add_prefix_space": true},
            "model": {
                "type": "BPE",
                "vocab": {
                    "▁": 0,
                    "ने": 1,
                    "पा": 2,
                    "ल": 3,
                    "▁ने": 4,
                    "▁नेपा": 5,
                    "▁नेपाल": 6
                },
                "merges": [
                    "▁ ने",
                    "▁ने पा",
                    "▁नेपा ल"
                ]
            }
        }"#;
        let tok = BpeTokenizer::from_json_str(tok_json).unwrap();
        // Direct vocab match for "▁नेपाल"
        let ids = tok.encode("नेपाल");
        assert_eq!(ids, vec![6]);
        assert_eq!(tok.decode(&ids, true), "नेपाल");
    }

    #[test]
    fn consica_v11_byte_level_unigram_viterbi_roundtrip() {
        let (byte_enc, _) = build_gpt2_byte_tables();
        let mut vocab_entries: Vec<serde_json::Value> = Vec::with_capacity(264);
        // All 256 single-byte GPT-2 chars with lower (more negative) scores
        for b in 0u8..=255u8 {
            let s = byte_enc[b as usize].to_string();
            vocab_entries.push(serde_json::json!([s, -12.0]));
        }
        // Competing partial pieces to verify Viterbi chooses globally optimal segmentation
        vocab_entries.push(serde_json::json!(["Ġà¤ľà¤¾à¤¨à¥įà¤Ľ", -6.5])); // " जान्छ" (id 256)
        vocab_entries.push(serde_json::json!(["Ġà¥¤", -6.5])); // " ।" (id 257)
        // Exact Consica-v11 multi-byte / cross-space pieces
        let id0 = vocab_entries.len() as u32;
        vocab_entries.push(serde_json::json!(["à¤ī", -5.2])); // "उ"
        let id1 = vocab_entries.len() as u32;
        vocab_entries.push(serde_json::json!(["Ġà¤¸à¥įà¤ķà¥Ĥà¤²", -6.1])); // " स्कूल"
        let id2 = vocab_entries.len() as u32;
        vocab_entries.push(serde_json::json!(["Ġà¤ľà¤¾à¤¨à¥įà¤ĽĠà¥¤", -7.0])); // " जान्छ ।"

        let tok_json = serde_json::json!({
            "added_tokens": [
                {"id": 31744, "content": "<|endoftext|>", "special": true},
                {"id": 31745, "content": "<|pad|>", "special": true},
                {"id": 31746, "content": "<|bos|>", "special": true},
                {"id": 31747, "content": "<|eos|>", "special": true},
                {"id": 31748, "content": "<|reserved_0|>", "special": true}
            ],
            "normalizer": null,
            "pre_tokenizer": {
                "type": "ByteLevel",
                "add_prefix_space": false,
                "trim_offsets": true,
                "use_regex": false
            },
            "decoder": {
                "type": "ByteLevel",
                "add_prefix_space": true,
                "trim_offsets": true,
                "use_regex": true
            },
            "model": {
                "type": "Unigram",
                "unk_id": null,
                "byte_fallback": false,
                "vocab": vocab_entries
            }
        });

        let tok = BpeTokenizer::from_json_str(&tok_json.to_string()).unwrap();
        let input = "उ स्कूल जान्छ ।";

        let ids = tok.encode(input);
        assert_eq!(ids, vec![id0, id1, id2]);
        let pieces: Vec<&str> = ids.iter().map(|&id| tok.id_to_token(id).unwrap()).collect();
        assert_eq!(
            pieces,
            vec!["à¤ī", "Ġà¤¸à¥įà¤ķà¥Ĥà¤²", "Ġà¤ľà¤¾à¤¨à¥įà¤ĽĠà¥¤"]
        );

        let wrapped = tok.encode_wrapped(input, CONSICA_BOS_ID, CONSICA_EOS_ID, 110);
        assert_eq!(wrapped, vec![31746, id0, id1, id2, 31747]);
        assert_eq!(tok.decode(&wrapped, true), input);
        assert_eq!(tok.decode(&ids, true), input);

        // Literal special tokens in input are matched directly and skipped on decode(skip_special=true)
        let with_special = tok.encode("<|bos|>उ स्कूल जान्छ ।<|reserved_0|><|eos|>");
        assert_eq!(with_special, vec![31746, id0, id1, id2, 31748, 31747]);
        assert_eq!(tok.decode(&with_special, true), input);
    }

    #[test]
    fn unigram_respects_null_normalizer_and_add_prefix_space() {
        let (byte_enc, _) = build_gpt2_byte_tables();
        let mut vocab_entries: Vec<serde_json::Value> = (0u8..=255u8)
            .map(|b| serde_json::json!([byte_enc[b as usize].to_string(), -10.0]))
            .collect();
        let id_space_a = vocab_entries.len() as u32;
        vocab_entries.push(serde_json::json!(["Ġa", -1.0]));

        // With normalizer: null, NFD "e\u{0301}" (3 UTF-8 bytes) stays NFD (not NFC "é" 2 bytes)
        let tok_json = serde_json::json!({
            "normalizer": null,
            "pre_tokenizer": {
                "type": "ByteLevel",
                "add_prefix_space": true,
                "trim_offsets": true,
                "use_regex": false
            },
            "decoder": {
                "type": "ByteLevel",
                "add_prefix_space": true,
                "trim_offsets": true,
                "use_regex": true
            },
            "model": {
                "type": "Unigram",
                "unk_id": null,
                "byte_fallback": false,
                "vocab": vocab_entries
            }
        });
        let tok = BpeTokenizer::from_json_str(&tok_json.to_string()).unwrap();

        // add_prefix_space: true prepends space -> matches "Ġa"
        assert_eq!(tok.encode("a"), vec![id_space_a]);

        // NFD sequence preserved raw when normalizer is null (1 + 3 = 4 bytes with prefix space)
        let nfd = "e\u{0301}";
        let nfd_ids = tok.encode(nfd);
        assert_eq!(nfd_ids.len(), 4);
        assert_eq!(tok.decode(&nfd_ids, true), format!(" {nfd}"));
    }
}
