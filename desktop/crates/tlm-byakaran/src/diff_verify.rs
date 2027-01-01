//! Word-level diff verification, per-word protection rules, and per-span confidence/margin gating
//! for Byakaran v0.1.
//!
//! Aligns input text against decoded output text word-by-word while preserving source spacing
//! (including never stripping spaces before `।`, such as `छ ।`), protects sensitive or valid
//! regional spans from unintended edits, and optionally reverts low-confidence edit spans using
//! per-token encoder error probabilities and per-decode-step copy-gate / top-1 margin signals.

use serde::{Deserialize, Serialize};
use unicode_normalization::UnicodeNormalization;

const TRAILING_PUNCT: &[char] = &['।', ',', '?', '!', ';', ':'];
const SURROUNDING_PUNCT: &[char] = &[
    '।', ',', '?', '!', ';', ':', '(', ')', '[', ']', '{', '}', '<', '>', '"', '\'', '“', '”',
    '‘', '’',
];

/// Valid Kathmandu spelling variants (NFC-normalized).
const KATHMANDU_VARIANTS: &[&str] = &[
    "काठमाण्डौ",
    "काठमाण्डौं",
    "काठमाण्डू",
    "काठमाडौँ",
    "काठमाडौ",
];

/// Reason why a candidate word-level edit was reverted back to the source span.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RevertReason {
    /// URL (`http://`, `https://`, `www.`, `://`), email (`a@b.c`), `@handle`, or `#hashtag`.
    ProtectedUrl,
    /// Token containing ASCII (`0-9`) or Devanagari (`०-९`) digits (dates, percentages, currency).
    ProtectedNumber,
    /// Pure ASCII/Latin word or acronym (e.g. `NEB`, `WASM`, `CPU`, `Nikit`).
    ProtectedLatin,
    /// Valid regional Nepali spelling variant (`शहर`<->`सहर`, Kathmandu variants, `हरु`<->`हरू`).
    ProtectedRegionalSpelling,
    /// Caller-supplied proper noun / protected word allowlist match.
    ProtectedProperNoun,
    /// Aligned source tokens' max encoder error probability was below `min_span_err_prob`.
    LowSpanErrProb,
    /// Aligned decoded tokens' mean `(p_top1 - p_top2)` margin was below `min_edit_margin`.
    LowEditMargin,
    /// Aligned decoded tokens' mean copy-gate probability exceeded `max_span_copy_prob`.
    HighCopyProb,
    /// Candidate edit only stripped whitespace before Devanagari danda `।` (e.g. `छ ।` -> `छ।`).
    PreservedPunctuationSpacing,
}

/// Decision taken for a word-level edit span.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EditAction {
    Kept,
    Reverted(RevertReason),
}

/// A single aligned word-level edit between source and decoded output text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WordEdit {
    pub src_span: String,
    pub dst_span: String,
    pub src_word_range: (usize, usize),
    pub dst_word_range: (usize, usize),
    pub action: EditAction,
}

/// Structured result of `verify_word_diffs`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WordDiffReport {
    /// Final verified output string after keeping valid edits and reverting protected/low-confidence ones.
    pub verified_text: String,
    /// All candidate word-level edits inspected during verification.
    pub edits: Vec<WordEdit>,
    /// Number of edits kept.
    pub kept_count: usize,
    /// Number of edits reverted.
    pub reverted_count: usize,
}

impl WordDiffReport {
    /// Construct a no-op report for unchanged text (e.g. early exit).
    pub fn unchanged(text: &str) -> Self {
        Self {
            verified_text: text.to_string(),
            edits: Vec::new(),
            kept_count: 0,
            reverted_count: 0,
        }
    }
}

/// Configuration for word-level diff verification and per-span confidence gating.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DiffVerifyOptions {
    /// Optional allowlist of proper nouns / custom words that must never be altered.
    #[serde(default)]
    pub protected_words: Vec<String>,
    /// Revert any edited span whose aligned source tokens' max `tok_err_prob` is below this threshold.
    #[serde(default)]
    pub min_span_err_prob: Option<f32>,
    /// Revert any edited span whose aligned decoded tokens' mean `top1_margin` is below this threshold.
    #[serde(default)]
    pub min_edit_margin: Option<f32>,
    /// Revert any edited span whose aligned decoded tokens' mean `p_copy` exceeds this threshold.
    #[serde(default)]
    pub max_span_copy_prob: Option<f32>,
}

/// Per-token model confidence signals aligned by UTF-8 byte spans into `src_text` and `dst_text`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SpanSignals {
    /// Byte ranges `(start, end)` in `src_text` for each content source token.
    pub src_token_spans: Vec<(usize, usize)>,
    /// Per-content-token encoder error probability (`tok_err_probs`).
    pub tok_err_probs: Vec<f32>,
    /// Byte ranges `(start, end)` in `dst_text` for each decoded output token.
    pub dst_token_spans: Vec<(usize, usize)>,
    /// Per-decode-step copy-gate probability (`step_p_copy`).
    pub step_p_copy: Vec<f32>,
    /// Per-decode-step top-1 minus top-2 probability margin (`step_top1_margin`).
    pub step_top1_margin: Vec<f32>,
}

#[derive(Debug, Clone)]
struct WordToken<'a> {
    text: &'a str,
    byte_start: usize,
    byte_end: usize,
    leading_ws: &'a str,
}

fn split_words_preserving_ws(text: &str) -> (Vec<WordToken<'_>>, &str) {
    let mut words = Vec::new();
    let mut ws_start = 0usize;
    let mut word_start: Option<usize> = None;

    for (idx, ch) in text.char_indices() {
        if ch.is_whitespace() {
            if let Some(ws) = word_start.take() {
                words.push(WordToken {
                    text: &text[ws..idx],
                    byte_start: ws,
                    byte_end: idx,
                    leading_ws: &text[ws_start..ws],
                });
                ws_start = idx;
            }
        } else if word_start.is_none() {
            word_start = Some(idx);
        }
    }

    if let Some(ws) = word_start {
        words.push(WordToken {
            text: &text[ws..],
            byte_start: ws,
            byte_end: text.len(),
            leading_ws: &text[ws_start..ws],
        });
        (words, "")
    } else {
        (words, &text[ws_start..])
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AlignOp {
    Match(usize, usize),
    Sub(usize, usize),
    Del(usize),
    Ins(usize),
}

/// Word-level edit-distance DP alignment (Levenshtein with substitution preferred over ins+del).
fn align_words(src: &[WordToken<'_>], dst: &[WordToken<'_>]) -> Vec<AlignOp> {
    let m = src.len();
    let n = dst.len();
    let cols = n + 1;
    let mut dp = vec![0u32; (m + 1) * cols];

    for i in 0..=m {
        dp[i * cols] = i as u32;
    }
    for (j, slot) in dp.iter_mut().enumerate().take(n + 1) {
        *slot = j as u32;
    }

    for i in 1..=m {
        for j in 1..=n {
            let sub_cost = if src[i - 1].text == dst[j - 1].text { 0 } else { 1 };
            let diag = dp[(i - 1) * cols + (j - 1)] + sub_cost;
            let del = dp[(i - 1) * cols + j] + 1;
            let ins = dp[i * cols + (j - 1)] + 1;
            dp[i * cols + j] = diag.min(del).min(ins);
        }
    }

    let mut ops = Vec::with_capacity(m.max(n));
    let mut i = m;
    let mut j = n;
    while i > 0 || j > 0 {
        if i > 0 && j > 0 {
            let is_eq = src[i - 1].text == dst[j - 1].text;
            let sub_cost = if is_eq { 0 } else { 1 };
            if dp[i * cols + j] == dp[(i - 1) * cols + (j - 1)] + sub_cost {
                if is_eq {
                    ops.push(AlignOp::Match(i - 1, j - 1));
                } else {
                    ops.push(AlignOp::Sub(i - 1, j - 1));
                }
                i -= 1;
                j -= 1;
                continue;
            }
        }
        if i > 0 && dp[i * cols + j] == dp[(i - 1) * cols + j] + 1 {
            ops.push(AlignOp::Del(i - 1));
            i -= 1;
        } else {
            ops.push(AlignOp::Ins(j - 1));
            j -= 1;
        }
    }
    ops.reverse();
    ops
}

#[derive(Debug, Clone)]
enum Segment {
    Match(usize, usize),
    Edit {
        src_start: usize,
        src_end: usize,
        dst_start: usize,
        dst_end: usize,
    },
}

/// Group alignment operations into segments:
/// - `Match` stays a match anchor.
/// - Independent 1-to-1 `Sub` operations stay separate so adjacent edits (e.g. a real error next
///   to a protected word) are evaluated independently.
/// - Any `Del`/`Ins` is coalesced with adjacent non-match operations (e.g. Padayog merges like
///   `["नेपाल", "को"] -> ["नेपालको"]` or spacing merges like `["छ", "।"] -> ["छ।"]`).
fn build_segments(ops: &[AlignOp]) -> Vec<Segment> {
    let mut segments: Vec<Segment> = Vec::new();
    let mut idx = 0;
    let mut src_cursor = 0usize;
    let mut dst_cursor = 0usize;

    while idx < ops.len() {
        match ops[idx] {
            AlignOp::Match(si, dj) => {
                segments.push(Segment::Match(si, dj));
                src_cursor = si + 1;
                dst_cursor = dj + 1;
                idx += 1;
            }
            _ => {
                // Collect contiguous non-match run
                let run_start = idx;
                while idx < ops.len() && !matches!(ops[idx], AlignOp::Match(_, _)) {
                    idx += 1;
                }
                let run = &ops[run_start..idx];
                let all_subs = run.iter().all(|op| matches!(op, AlignOp::Sub(_, _)));
                if all_subs {
                    // Keep each 1-to-1 word substitution independent
                    for op in run {
                        if let AlignOp::Sub(si, dj) = *op {
                            segments.push(Segment::Edit {
                                src_start: si,
                                src_end: si + 1,
                                dst_start: dj,
                                dst_end: dj + 1,
                            });
                            src_cursor = si + 1;
                            dst_cursor = dj + 1;
                        }
                    }
                } else {
                    // Coalesce multi-word merge/split/insert/delete run
                    let seg_src_start = src_cursor;
                    let seg_dst_start = dst_cursor;
                    for op in run {
                        match *op {
                            AlignOp::Sub(si, dj) => {
                                src_cursor = si + 1;
                                dst_cursor = dj + 1;
                            }
                            AlignOp::Del(si) => {
                                src_cursor = si + 1;
                            }
                            AlignOp::Ins(dj) => {
                                dst_cursor = dj + 1;
                            }
                            AlignOp::Match(_, _) => unreachable!(),
                        }
                    }
                    segments.push(Segment::Edit {
                        src_start: seg_src_start,
                        src_end: src_cursor,
                        dst_start: seg_dst_start,
                        dst_end: dst_cursor,
                    });
                }
            }
        }
    }

    segments
}

/// Strip leading/trailing punctuation while keeping internal characters intact.
fn strip_surrounding_punct(tok: &str) -> &str {
    tok.trim_matches(SURROUNDING_PUNCT)
}

/// Strip only trailing Nepali/ASCII sentence punctuation `।,?!;:`.
fn strip_trailing_punct(tok: &str) -> (&str, &str) {
    let bare = tok.trim_end_matches(TRAILING_PUNCT);
    (bare, &tok[bare.len()..])
}

/// Check if a token is a URL, email, `@handle`, or `#hashtag`.
pub fn is_protected_url(tok: &str) -> bool {
    let trimmed = strip_surrounding_punct(tok);
    if trimmed.is_empty() {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.contains("://")
        || lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("www.")
    {
        return true;
    }
    // @handle
    if let Some(rest) = trimmed.strip_prefix('@') {
        if !rest.is_empty() && rest.chars().any(|c| c.is_alphanumeric() || c == '_') {
            return true;
        }
    }
    // #hashtag
    if let Some(rest) = trimmed.strip_prefix('#') {
        if !rest.is_empty() && rest.chars().any(|c| c.is_alphanumeric() || c == '_') {
            return true;
        }
    }
    // email: non-empty local + '@' + non-empty domain containing '.'
    if let Some((local, domain)) = trimmed.split_once('@') {
        if !local.is_empty()
            && !domain.is_empty()
            && domain.contains('.')
            && !domain.starts_with('.')
            && !domain.ends_with('.')
            && !domain.contains('@')
        {
            return true;
        }
    }
    false
}

/// Check if a token contains any ASCII (`0-9`) or Devanagari (`०-९`) digit.
pub fn is_protected_number(tok: &str) -> bool {
    tok.chars()
        .any(|c| c.is_ascii_digit() || ('\u{0966}'..='\u{096F}').contains(&c))
}

/// Check if a token is a pure ASCII/Latin word or acronym (e.g. `NEB`, `WASM`, `CPU`, `Nikit`).
pub fn is_protected_latin(tok: &str) -> bool {
    let trimmed = strip_surrounding_punct(tok);
    if trimmed.is_empty() {
        return false;
    }
    trimmed.is_ascii() && trimmed.chars().any(|c| c.is_ascii_alphabetic())
}

/// Check if `src_word` -> `dst_word` is a rewrite solely between valid regional Nepali spellings
/// (comparing after NFC normalization and stripping trailing `।,?!;:`).
pub fn is_protected_regional_spelling(src_word: &str, dst_word: &str) -> bool {
    let (src_bare_raw, src_punct) = strip_trailing_punct(src_word);
    let (dst_bare_raw, dst_punct) = strip_trailing_punct(dst_word);
    if src_punct != dst_punct {
        return false;
    }
    let src_bare: String = src_bare_raw.nfc().collect();
    let dst_bare: String = dst_bare_raw.nfc().collect();
    if src_bare == dst_bare {
        return false;
    }

    // 1. शहर <-> सहर
    if matches!(
        (src_bare.as_str(), dst_bare.as_str()),
        ("शहर", "सहर") | ("सहर", "शहर")
    ) {
        return true;
    }

    // 2. Kathmandu variants (exact match or identical case suffix after Kathmandu stem)
    if KATHMANDU_VARIANTS.contains(&src_bare.as_str())
        && KATHMANDU_VARIANTS.contains(&dst_bare.as_str())
    {
        return true;
    }
    for &sv in KATHMANDU_VARIANTS {
        if let Some(s_suf) = src_bare.strip_prefix(sv) {
            if !s_suf.is_empty() {
                for &dv in KATHMANDU_VARIANTS {
                    if let Some(d_suf) = dst_bare.strip_prefix(dv) {
                        if s_suf == d_suf {
                            return true;
                        }
                    }
                }
            }
        }
    }

    // 3. Plural suffix `हरु` <-> `हरू` (bare or with identical trailing case marker)
    let haru_variants = |a: &str, b: &str| -> bool {
        if let (Some(sa), Some(sb)) = (a.strip_suffix("हरु"), b.strip_suffix("हरू")) {
            return !sa.is_empty() && sa == sb;
        }
        false
    };
    if haru_variants(&src_bare, &dst_bare) || haru_variants(&dst_bare, &src_bare) {
        return true;
    }
    // Also handle `...हरु<case>` <-> `...हरू<case>` where the only difference is `हरु` vs `हरू`
    if (src_bare.contains("हरु") && dst_bare.contains("हरू"))
        || (src_bare.contains("हरू") && dst_bare.contains("हरु"))
    {
        let norm_src = src_bare.replace("हरु", "हरू");
        let norm_dst = dst_bare.replace("हरु", "हरू");
        if norm_src == norm_dst {
            return true;
        }
    }

    false
}

/// Check if a source word matches any entry in the caller-provided `protected_words` allowlist.
fn is_protected_proper_noun(tok: &str, protected_words: &[String]) -> bool {
    if protected_words.is_empty() {
        return false;
    }
    let (bare, _) = strip_trailing_punct(tok);
    let bare_nfc: String = bare.nfc().collect();
    let trimmed_nfc: String = strip_surrounding_punct(tok).nfc().collect();
    protected_words.iter().any(|w| {
        let (wb, _) = strip_trailing_punct(w);
        let wb_nfc: String = wb.nfc().collect();
        !wb_nfc.is_empty() && (bare_nfc == wb_nfc || trimmed_nfc == wb_nfc)
    })
}

/// Check if an edit only strips space before Devanagari danda `।` (e.g. `छ ।` -> `छ।`).
fn is_danda_spacing_only(src_span: &str, dst_span: &str) -> bool {
    if !src_span.contains(" ।") && !src_span.contains("\t।") {
        return false;
    }
    let collapse_danda = |s: &str| -> String {
        let mut out = String::with_capacity(s.len());
        let chars: Vec<char> = s.chars().collect();
        let mut i = 0;
        while i < chars.len() {
            if chars[i].is_whitespace() && i + 1 < chars.len() && chars[i + 1] == '।' {
                i += 1;
                continue;
            }
            out.push(chars[i]);
            i += 1;
        }
        out
    };
    collapse_danda(src_span) == collapse_danda(dst_span)
}

/// Check per-word protection rules on a candidate edit span.
fn check_span_protection(
    src_words: &[WordToken<'_>],
    dst_words: &[WordToken<'_>],
    src_span: &str,
    dst_span: &str,
    protected_words: &[String],
) -> Option<RevertReason> {
    // 0. Never strip whitespace before `।` (e.g. `छ ।` -> `छ।`)
    if is_danda_spacing_only(src_span, dst_span) {
        return Some(RevertReason::PreservedPunctuationSpacing);
    }

    // 1. Check per-word protection on every source word in the span
    for sw in src_words {
        if is_protected_url(sw.text) {
            return Some(RevertReason::ProtectedUrl);
        }
    }
    for sw in src_words {
        if is_protected_number(sw.text) {
            return Some(RevertReason::ProtectedNumber);
        }
    }
    for sw in src_words {
        if is_protected_latin(sw.text) {
            return Some(RevertReason::ProtectedLatin);
        }
    }
    for sw in src_words {
        if is_protected_proper_noun(sw.text, protected_words) {
            return Some(RevertReason::ProtectedProperNoun);
        }
    }

    // 2. Regional Nepali spelling variants (for 1-to-1 word substitutions)
    if src_words.len() == 1
        && dst_words.len() == 1
        && is_protected_regional_spelling(src_words[0].text, dst_words[0].text)
    {
        return Some(RevertReason::ProtectedRegionalSpelling);
    }

    None
}

/// Check optional per-span confidence / margin gates using aligned token byte ranges.
fn check_span_confidence(
    src_byte_range: Option<(usize, usize)>,
    dst_byte_range: Option<(usize, usize)>,
    opts: &DiffVerifyOptions,
    signals: &SpanSignals,
) -> Option<RevertReason> {
    // 1. min_span_err_prob: max tok_err_prob over overlapping source tokens
    if let (Some(min_err), Some((s_start, s_end))) = (opts.min_span_err_prob, src_byte_range) {
        let len = signals.src_token_spans.len().min(signals.tok_err_probs.len());
        let mut found = false;
        let mut max_p = 0.0f32;
        for idx in 0..len {
            let (ts, te) = signals.src_token_spans[idx];
            if ts < s_end && te > s_start {
                found = true;
                if signals.tok_err_probs[idx] > max_p {
                    max_p = signals.tok_err_probs[idx];
                }
            }
        }
        if found && max_p < min_err {
            return Some(RevertReason::LowSpanErrProb);
        }
    }

    // 2. min_edit_margin: mean top1_margin over overlapping decoded tokens
    if let (Some(min_margin), Some((d_start, d_end))) = (opts.min_edit_margin, dst_byte_range) {
        let len = signals.dst_token_spans.len().min(signals.step_top1_margin.len());
        let mut sum = 0.0f32;
        let mut count = 0usize;
        for idx in 0..len {
            let (ts, te) = signals.dst_token_spans[idx];
            if ts < d_end && te > d_start {
                sum += signals.step_top1_margin[idx];
                count += 1;
            }
        }
        if count > 0 && (sum / count as f32) < min_margin {
            return Some(RevertReason::LowEditMargin);
        }
    }

    // 3. max_span_copy_prob: mean p_copy over overlapping decoded tokens
    if let (Some(max_copy), Some((d_start, d_end))) = (opts.max_span_copy_prob, dst_byte_range) {
        let len = signals.dst_token_spans.len().min(signals.step_p_copy.len());
        let mut sum = 0.0f32;
        let mut count = 0usize;
        for idx in 0..len {
            let (ts, te) = signals.dst_token_spans[idx];
            if ts < d_end && te > d_start {
                sum += signals.step_p_copy[idx];
                count += 1;
            }
        }
        if count > 0 && (sum / count as f32) > max_copy {
            return Some(RevertReason::HighCopyProb);
        }
    }

    None
}

/// Align `src_text` vs. `dst_text` word-by-word, protect sensitive/regional spans, optionally
/// enforce per-span confidence/margin gates, and reconstruct the verified output string.
pub fn verify_word_diffs(
    src_text: &str,
    dst_text: &str,
    opts: &DiffVerifyOptions,
    signals: Option<&SpanSignals>,
) -> WordDiffReport {
    if src_text == dst_text {
        return WordDiffReport::unchanged(src_text);
    }

    let (src_words, src_trailing_ws) = split_words_preserving_ws(src_text);
    let (dst_words, _dst_trailing_ws) = split_words_preserving_ws(dst_text);

    if src_words.is_empty() && dst_words.is_empty() {
        return WordDiffReport::unchanged(src_text);
    }

    let ops = align_words(&src_words, &dst_words);
    let segments = build_segments(&ops);

    let mut out = String::with_capacity(src_text.len().max(dst_text.len()));
    let mut edits = Vec::new();
    let mut kept_count = 0usize;
    let mut reverted_count = 0usize;

    let push_with_ws = |buf: &mut String, ws: &str, text: &str| {
        if !buf.is_empty() {
            if ws.is_empty() {
                buf.push(' ');
            } else {
                buf.push_str(ws);
            }
        } else {
            buf.push_str(ws);
        }
        buf.push_str(text);
    };

    for seg in segments {
        match seg {
            Segment::Match(si, _dj) => {
                let sw = &src_words[si];
                push_with_ws(&mut out, sw.leading_ws, sw.text);
            }
            Segment::Edit {
                src_start,
                src_end,
                dst_start,
                dst_end,
            } => {
                let src_slice = &src_words[src_start..src_end];
                let dst_slice = &dst_words[dst_start..dst_end];

                let src_byte_range = if src_start < src_end {
                    Some((src_words[src_start].byte_start, src_words[src_end - 1].byte_end))
                } else {
                    None
                };
                let dst_byte_range = if dst_start < dst_end {
                    Some((dst_words[dst_start].byte_start, dst_words[dst_end - 1].byte_end))
                } else {
                    None
                };

                let src_span = src_byte_range
                    .map(|(s, e)| &src_text[s..e])
                    .unwrap_or("")
                    .to_string();
                let dst_span = dst_byte_range
                    .map(|(s, e)| &dst_text[s..e])
                    .unwrap_or("")
                    .to_string();

                let revert_reason = check_span_protection(
                    src_slice,
                    dst_slice,
                    &src_span,
                    &dst_span,
                    &opts.protected_words,
                )
                .or_else(|| {
                    signals.and_then(|sig| {
                        check_span_confidence(src_byte_range, dst_byte_range, opts, sig)
                    })
                });

                let action = match revert_reason {
                    Some(reason) => {
                        reverted_count += 1;
                        if src_start < src_end {
                            push_with_ws(&mut out, src_words[src_start].leading_ws, &src_span);
                        }
                        EditAction::Reverted(reason)
                    }
                    None => {
                        kept_count += 1;
                        if dst_start < dst_end {
                            let ws = if src_start < src_end {
                                src_words[src_start].leading_ws
                            } else {
                                dst_words[dst_start].leading_ws
                            };
                            push_with_ws(&mut out, ws, &dst_span);
                        }
                        EditAction::Kept
                    }
                };

                edits.push(WordEdit {
                    src_span,
                    dst_span,
                    src_word_range: (src_start, src_end),
                    dst_word_range: (dst_start, dst_end),
                    action,
                });
            }
        }
    }

    if !out.is_empty() {
        out.push_str(src_trailing_ws);
    }

    WordDiffReport {
        verified_text: out,
        edits,
        kept_count,
        reverted_count,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mixed_sentence_keeps_real_error_and_reverts_protected_spans() {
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
                "२०८२ मा परिक्षा भयो ।",
                "२०८३ मा परीक्षा भयो ।",
                "२०८२ मा परीक्षा भयो ।",
                RevertReason::ProtectedNumber,
            ),
            (
                "लिंक https://example.com र फुल छ ।",
                "लिंक https://exampel.com र फूल छ ।",
                "लिंक https://example.com र फूल छ ।",
                RevertReason::ProtectedUrl,
            ),
            (
                "इमेल test@example.com र परिक्षा छ ।",
                "इमेल test@exampel.com र परीक्षा छ ।",
                "इमेल test@example.com र परीक्षा छ ।",
                RevertReason::ProtectedUrl,
            ),
            (
                "NEB को परिक्षा राम्रो छ ।",
                "एनईबी को परीक्षा राम्रो छ ।",
                "NEB को परीक्षा राम्रो छ ।",
                RevertReason::ProtectedLatin,
            ),
        ];

        let opts = DiffVerifyOptions::default();
        for &(src, dst, expected, expected_reason) in cases {
            let rep = verify_word_diffs(src, dst, &opts, None);
            assert_eq!(rep.verified_text, expected, "src={src} dst={dst}");
            assert_eq!(rep.kept_count, 1, "expected 1 kept edit for src={src}");
            assert_eq!(rep.reverted_count, 1, "expected 1 reverted edit for src={src}");
            assert!(
                rep.edits
                    .iter()
                    .any(|e| e.action == EditAction::Reverted(expected_reason)),
                "expected {expected_reason:?} in {:?}",
                rep.edits
            );
            assert!(
                rep.edits.iter().any(|e| e.action == EditAction::Kept),
                "expected Kept edit in {:?}",
                rep.edits
            );
        }
    }

    #[test]
    fn protected_proper_noun_allowlist_and_handles_and_currency() {
        let opts = DiffVerifyOptions {
            protected_words: vec!["रामबहादुर".to_string(), "पोखरा".to_string()],
            ..Default::default()
        };
        let src = "रामबहादुर @nikit #नेपाल रु.५०० 100% फुल छ ।";
        let dst = "श्यामबहादुर @nikita #नेपाल् रु.६०० 99% फूल छ ।";
        let rep = verify_word_diffs(src, dst, &opts, None);
        assert_eq!(
            rep.verified_text,
            "रामबहादुर @nikit #नेपाल रु.५०० 100% फूल छ ।"
        );
        assert_eq!(rep.kept_count, 1);
        assert_eq!(rep.reverted_count, 5);
        assert_eq!(
            rep.edits[0].action,
            EditAction::Reverted(RevertReason::ProtectedProperNoun)
        );
        assert_eq!(
            rep.edits[1].action,
            EditAction::Reverted(RevertReason::ProtectedUrl)
        );
        assert_eq!(
            rep.edits[2].action,
            EditAction::Reverted(RevertReason::ProtectedUrl)
        );
        assert_eq!(
            rep.edits[3].action,
            EditAction::Reverted(RevertReason::ProtectedNumber)
        );
        assert_eq!(
            rep.edits[4].action,
            EditAction::Reverted(RevertReason::ProtectedNumber)
        );
        assert_eq!(rep.edits[5].action, EditAction::Kept);
    }

    #[test]
    fn preserves_space_before_danda() {
        let opts = DiffVerifyOptions::default();
        let src = "यो फुल धेरै राम्रो छ ।";
        let dst = "यो फूल धेरै राम्रो छ।";
        let rep = verify_word_diffs(src, dst, &opts, None);
        assert_eq!(rep.verified_text, "यो फूल धेरै राम्रो छ ।");
        assert_eq!(rep.kept_count, 1);
        assert_eq!(rep.reverted_count, 1);
        assert!(rep
            .edits
            .iter()
            .any(|e| e.action == EditAction::Reverted(RevertReason::PreservedPunctuationSpacing)));
    }

    #[test]
    fn per_span_confidence_and_margin_gates_selectively_revert() {
        let src = "यो फुल र परिक्षा राम्रो छ ।";
        let dst = "यो फूल र परीक्षा राम्रो छ ।";

        let s1_start = src.find("फुल").unwrap();
        let s1_end = s1_start + "फुल".len();
        let s2_start = src.find("परिक्षा").unwrap();
        let s2_end = s2_start + "परिक्षा".len();

        let d1_start = dst.find("फूल").unwrap();
        let d1_end = d1_start + "फूल".len();
        let d2_start = dst.find("परीक्षा").unwrap();
        let d2_end = d2_start + "परीक्षा".len();

        let signals = SpanSignals {
            src_token_spans: vec![(s1_start, s1_end), (s2_start, s2_end)],
            tok_err_probs: vec![0.98, 0.10],
            dst_token_spans: vec![(d1_start, d1_end), (d2_start, d2_end)],
            step_p_copy: vec![0.12, 0.92],
            step_top1_margin: vec![0.85, 0.05],
        };

        // 1. min_span_err_prob gate
        let opts_err = DiffVerifyOptions {
            min_span_err_prob: Some(0.50),
            ..Default::default()
        };
        let rep_err = verify_word_diffs(src, dst, &opts_err, Some(&signals));
        assert_eq!(rep_err.verified_text, "यो फूल र परिक्षा राम्रो छ ।");
        assert_eq!(rep_err.kept_count, 1);
        assert_eq!(rep_err.reverted_count, 1);
        assert_eq!(rep_err.edits[0].action, EditAction::Kept);
        assert_eq!(
            rep_err.edits[1].action,
            EditAction::Reverted(RevertReason::LowSpanErrProb)
        );

        // 2. min_edit_margin gate
        let opts_margin = DiffVerifyOptions {
            min_edit_margin: Some(0.40),
            ..Default::default()
        };
        let rep_margin = verify_word_diffs(src, dst, &opts_margin, Some(&signals));
        assert_eq!(rep_margin.verified_text, "यो फूल र परिक्षा राम्रो छ ।");
        assert_eq!(
            rep_margin.edits[1].action,
            EditAction::Reverted(RevertReason::LowEditMargin)
        );

        // 3. max_span_copy_prob gate
        let opts_copy = DiffVerifyOptions {
            max_span_copy_prob: Some(0.80),
            ..Default::default()
        };
        let rep_copy = verify_word_diffs(src, dst, &opts_copy, Some(&signals));
        assert_eq!(rep_copy.verified_text, "यो फूल र परिक्षा राम्रो छ ।");
        assert_eq!(
            rep_copy.edits[1].action,
            EditAction::Reverted(RevertReason::HighCopyProb)
        );
    }

    #[test]
    fn kathmandu_all_variants_protected() {
        let opts = DiffVerifyOptions::default();
        for &a in KATHMANDU_VARIANTS {
            for &b in KATHMANDU_VARIANTS {
                if a == b {
                    continue;
                }
                let src = format!("नेपालको राजधानी {a} हो ।");
                let dst = format!("नेपालको राजधानी {b} हो ।");
                let rep = verify_word_diffs(&src, &dst, &opts, None);
                assert_eq!(rep.verified_text, src, "failed for {a} -> {b}");
                assert_eq!(
                    rep.edits[0].action,
                    EditAction::Reverted(RevertReason::ProtectedRegionalSpelling)
                );
            }
        }
    }
}
