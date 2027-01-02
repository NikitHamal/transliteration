//! Optional `wasm-bindgen` bindings for Byakaran v0.1 (`--features wasm`).

use crate::diff_verify::{verify_word_diffs, DiffVerifyOptions};
use crate::guard::byakaran_guard;
use crate::model::{ByakaranModel, CorrectionOptions};
use crate::tokenizer::BpeTokenizer;
use wasm_bindgen::prelude::*;

/// JavaScript/WASM wrapper around `ByakaranModel` (v0.1).
#[wasm_bindgen]
pub struct WasmByakaran {
    model: ByakaranModel,
    tokenizer: Option<BpeTokenizer>,
}

#[wasm_bindgen]
impl WasmByakaran {
    /// Load a Byakaran v0.1 `.byk4` binary model from a `Uint8Array`.
    #[wasm_bindgen(constructor)]
    pub fn new(model_bytes: &[u8]) -> Result<WasmByakaran, JsValue> {
        let model = ByakaranModel::from_bytes(model_bytes.to_vec())
            .map_err(|e| JsValue::from_str(&e.to_string()))?;
        Ok(Self {
            model,
            tokenizer: None,
        })
    }

    /// Attach a HuggingFace `tokenizer.json` string for `correct_text`.
    pub fn load_tokenizer_json(&mut self, tokenizer_json: &str) -> Result<(), JsValue> {
        let tok = BpeTokenizer::from_json_str(tokenizer_json)
            .map_err(|e| JsValue::from_str(&e.to_string()))?;
        self.tokenizer = Some(tok);
        Ok(())
    }

    /// Return the loaded `.byk4` binary container format version (`1` or `2`).
    pub fn format_version(&self) -> u32 {
        self.model.format_version()
    }

    /// Return available gate preset names as a JSON array string.
    pub fn presets_json(&self) -> String {
        let presets = self.model.gate_presets();
        let names: Vec<String> = if !presets.is_empty() {
            presets.keys().cloned().collect()
        } else if self.model.format_version() == crate::format::BYK4_FORMAT_VERSION_V2 {
            crate::span::default_v0_1_span_gate_presets()
                .into_keys()
                .collect()
        } else {
            crate::model::default_v0_1_gate_presets()
                .into_keys()
                .collect()
        };
        serde_json::to_string(&names).unwrap_or_else(|_| "[]".to_string())
    }

    /// Correct a token ID array and return a JSON-serialized `IdCorrectionResult`.
    pub fn correct_ids_json(
        &self,
        src_ids: &[u32],
        preset: Option<String>,
        max_passes: usize,
        sent_threshold: Option<f32>,
        span_margin: Option<f32>,
    ) -> Result<String, JsValue> {
        let opts = CorrectionOptions {
            preset,
            sent_threshold,
            span_margin,
            max_passes: max_passes.clamp(1, 2),
            ..Default::default()
        };
        let res = self
            .model
            .correct_ids(src_ids, &opts)
            .map_err(|e| JsValue::from_str(&e))?;
        serde_json::to_string(&res).map_err(|e| JsValue::from_str(&e.to_string()))
    }

    /// Correct UTF-8 Nepali text (requires `load_tokenizer_json`) and return JSON `TextCorrectionResult`.
    #[allow(clippy::too_many_arguments)]
    pub fn correct_text_json(
        &self,
        text: &str,
        preset: Option<String>,
        max_passes: usize,
        apply_guard: bool,
        verify_word_diffs: Option<bool>,
        min_span_err_prob: Option<f32>,
        min_edit_margin: Option<f32>,
        max_span_copy_prob: Option<f32>,
        sent_threshold: Option<f32>,
        span_margin: Option<f32>,
    ) -> Result<String, JsValue> {
        let tok = self
            .tokenizer
            .as_ref()
            .ok_or_else(|| JsValue::from_str("tokenizer not loaded; call load_tokenizer_json first"))?;
        let opts = CorrectionOptions {
            preset,
            sent_threshold,
            span_margin,
            max_passes: max_passes.clamp(1, 2),
            apply_guard,
            verify_word_diffs: verify_word_diffs.unwrap_or(true),
            min_span_err_prob,
            min_edit_margin,
            max_span_copy_prob,
            ..Default::default()
        };
        let res = self
            .model
            .correct_text(tok, text, &opts)
            .map_err(|e| JsValue::from_str(&e))?;
        serde_json::to_string(&res).map_err(|e| JsValue::from_str(&e.to_string()))
    }
}

/// Apply `byakaran_guard` directly from JS/WASM without loading model weights.
#[wasm_bindgen]
pub fn wasm_byakaran_guard(text: &str) -> String {
    byakaran_guard(text)
}

/// Run word-level diff verification directly from JS/WASM without loading model weights.
///
/// `protected_words_json` is an optional JSON array of custom proper nouns / protected words.
/// Returns a JSON-serialized `WordDiffReport`.
#[wasm_bindgen]
pub fn wasm_verify_word_diffs(
    src_text: &str,
    dst_text: &str,
    protected_words_json: Option<String>,
) -> Result<String, JsValue> {
    let protected_words: Vec<String> = match protected_words_json {
        Some(raw) if !raw.trim().is_empty() => {
            serde_json::from_str(&raw).map_err(|e| JsValue::from_str(&e.to_string()))?
        }
        _ => Vec::new(),
    };
    let opts = DiffVerifyOptions {
        protected_words,
        ..Default::default()
    };
    let report = verify_word_diffs(src_text, dst_text, &opts, None);
    serde_json::to_string(&report).map_err(|e| JsValue::from_str(&e.to_string()))
}
