//! Composition buffer and floating candidate bar state machine.
//!
//! Tracks the active Roman word, ranked Devanagari candidates (up to 5),
//! highlight index (`0..cands.len()` for Devanagari chips, `cands.len()` for
//! the Roman fallback chip), and a monotonic generation counter so stale
//! worker suggestions are never applied over newer keystrokes.

pub const MAX_ROMAN_LEN: usize = 40;
pub const MAX_CANDIDATES: usize = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavDir {
    Prev,
    Next,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommitOutcome {
    /// Replace the active Roman buffer with the selected Devanagari candidate.
    Replace {
        roman: String,
        word: String,
        cands: Vec<String>,
        idx: usize,
        delimiter: Option<char>,
        /// True when the user manually picked a non-top-1 candidate.
        learn: bool,
    },
    /// Keep the typed Roman text as-is (Roman fallback chip or Esc).
    KeepRoman {
        delimiter: Option<char>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OverlaySnapshot {
    pub roman: String,
    pub candidates: Vec<String>,
    pub selected: usize,
    pub visible: bool,
}

#[derive(Debug, Default)]
pub struct CandidateState {
    roman: String,
    candidates: Vec<String>,
    /// `0..candidates.len()` selects a Devanagari candidate;
    /// `candidates.len()` selects the Roman fallback chip.
    selected: usize,
    seq: u64,
    visible: bool,
}

impl CandidateState {
    pub fn new() -> Self {
        Self::default()
    }

    #[cfg(test)]
    pub fn roman(&self) -> &str {
        &self.roman
    }

    pub fn is_empty(&self) -> bool {
        self.roman.is_empty()
    }

    pub fn is_visible(&self) -> bool {
        self.visible && !self.roman.is_empty() && !self.candidates.is_empty()
    }

    #[cfg(test)]
    pub fn visible_candidate_count(&self) -> usize {
        if self.is_visible() {
            self.candidates.len()
        } else {
            0
        }
    }

    pub fn snapshot(&self) -> OverlaySnapshot {
        OverlaySnapshot {
            roman: self.roman.clone(),
            candidates: self.candidates.clone(),
            selected: self.selected,
            visible: self.is_visible(),
        }
    }

    /// Appends a Roman letter to the active buffer and advances the generation counter.
    /// Returns `(seq, roman)` if the buffer changed, or `None` if already at `MAX_ROMAN_LEN`.
    pub fn push_char(&mut self, c: char) -> Option<(u64, String)> {
        if self.roman.len() >= MAX_ROMAN_LEN {
            return None;
        }
        self.roman.push(c);
        self.seq = self.seq.wrapping_add(1);
        Some((self.seq, self.roman.clone()))
    }

    /// Removes the last Roman letter.
    /// Returns `Some((seq, roman))` if letters remain, or `None` if the buffer became empty.
    pub fn pop_char(&mut self) -> Option<(u64, String)> {
        self.roman.pop()?;
        self.seq = self.seq.wrapping_add(1);
        if self.roman.is_empty() {
            self.candidates.clear();
            self.selected = 0;
            self.visible = false;
            None
        } else {
            Some((self.seq, self.roman.clone()))
        }
    }

    /// Applies ranked suggestions from the worker if `seq` and `roman` still match.
    /// Returns `true` if the visible overlay state changed.
    pub fn apply_suggestions(&mut self, seq: u64, roman: &str, mut cands: Vec<String>) -> bool {
        if seq != self.seq || roman != self.roman {
            return false;
        }
        cands.truncate(MAX_CANDIDATES);
        if cands.is_empty() {
            let was_visible = self.visible;
            self.candidates.clear();
            self.selected = 0;
            self.visible = false;
            return was_visible;
        }
        self.candidates = cands;
        self.selected = 0;
        self.visible = true;
        true
    }

    /// Moves the highlight across all candidate chips plus the Roman fallback chip.
    pub fn navigate(&mut self, dir: NavDir) -> bool {
        if !self.is_visible() {
            return false;
        }
        let total = self.candidates.len() + 1; // +1 for Roman fallback chip
        self.selected = match dir {
            NavDir::Next => (self.selected + 1) % total,
            NavDir::Prev => (self.selected + total - 1) % total,
        };
        true
    }

    /// Directly picks candidate `1..=5` (`digit` is 1-based).
    pub fn pick_digit(&mut self, digit: usize) -> Option<CommitOutcome> {
        if !self.is_visible() || digit == 0 || digit > self.candidates.len() {
            return None;
        }
        self.pick_chip(digit - 1)
    }

    /// Picks a chip by 0-based index (`0..cands.len()` = Devanagari, `cands.len()` = Roman fallback).
    pub fn pick_chip(&mut self, idx: usize) -> Option<CommitOutcome> {
        if !self.is_visible() {
            return None;
        }
        if idx == self.candidates.len() {
            self.clear();
            return Some(CommitOutcome::KeepRoman { delimiter: None });
        }
        let word = self.candidates.get(idx)?.clone();
        let roman = std::mem::take(&mut self.roman);
        let cands = std::mem::take(&mut self.candidates);
        self.selected = 0;
        self.visible = false;
        self.seq = self.seq.wrapping_add(1);
        Some(CommitOutcome::Replace {
            roman,
            word,
            cands,
            idx,
            delimiter: None,
            learn: idx > 0,
        })
    }

    /// Commits the currently highlighted chip with an optional trailing delimiter.
    /// Returns `None` if no candidates are currently loaded (caller should fall back
    /// to synchronous/worker `Job::Convert` if `roman` is non-empty).
    pub fn commit_selected(&mut self, delimiter: Option<char>) -> Option<CommitOutcome> {
        if !self.is_visible() {
            return None;
        }
        if self.selected >= self.candidates.len() {
            self.clear();
            return Some(CommitOutcome::KeepRoman { delimiter });
        }
        let idx = self.selected;
        let word = self.candidates[idx].clone();
        let roman = std::mem::take(&mut self.roman);
        let cands = std::mem::take(&mut self.candidates);
        self.selected = 0;
        self.visible = false;
        self.seq = self.seq.wrapping_add(1);
        Some(CommitOutcome::Replace {
            roman,
            word,
            cands,
            idx,
            delimiter,
            learn: idx > 0,
        })
    }

    /// Consumes the raw Roman buffer for silent/fast-path conversion when candidates
    /// are not yet visible (e.g. candidate bar disabled or user outpaced debounce).
    pub fn take_roman(&mut self) -> Option<String> {
        if self.roman.is_empty() {
            return None;
        }
        let roman = std::mem::take(&mut self.roman);
        self.candidates.clear();
        self.selected = 0;
        self.visible = false;
        self.seq = self.seq.wrapping_add(1);
        Some(roman)
    }

    /// Dismisses the overlay on `Esc`, leaving the typed Roman text untouched.
    /// Returns `true` if the overlay or buffer was active.
    pub fn dismiss_keep_roman(&mut self) -> bool {
        let was_active = self.visible || !self.roman.is_empty();
        self.clear();
        was_active
    }

    /// Clears buffer and hides overlay (focus change, outside click, shortcut, toggle off).
    pub fn clear(&mut self) {
        self.roman.clear();
        self.candidates.clear();
        self.selected = 0;
        self.visible = false;
        self.seq = self.seq.wrapping_add(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_cands() -> Vec<String> {
        vec![
            "नमस्ते".into(),
            "नमश्ते".into(),
            "नामस्ते".into(),
            "नमसते".into(),
            "नमास्ते".into(),
        ]
    }

    #[test]
    fn buffer_push_pop_and_stale_seq_rejection() {
        let mut st = CandidateState::new();
        assert!(st.is_empty());
        assert!(!st.is_visible());

        let (seq1, r1) = st.push_char('n').unwrap();
        assert_eq!(r1, "n");
        let (seq2, r2) = st.push_char('a').unwrap();
        assert_eq!(r2, "na");
        assert_ne!(seq1, seq2);

        // Stale suggestion for seq1 must be ignored.
        assert!(!st.apply_suggestions(seq1, "n", vec!["न".into()]));
        assert!(!st.is_visible());

        // Matching seq2 applies and becomes visible.
        assert!(st.apply_suggestions(seq2, "na", vec!["न".into(), "ना".into()]));
        assert!(st.is_visible());
        assert_eq!(st.visible_candidate_count(), 2);

        // Popping 'a' updates buffer and increments seq.
        let (seq3, r3) = st.pop_char().unwrap();
        assert_eq!(r3, "n");
        assert_ne!(seq3, seq2);

        // Popping last char clears and hides overlay.
        assert!(st.pop_char().is_none());
        assert!(st.is_empty());
        assert!(!st.is_visible());
    }

    #[test]
    fn buffer_caps_at_max_roman_len() {
        let mut st = CandidateState::new();
        for _ in 0..MAX_ROMAN_LEN {
            assert!(st.push_char('a').is_some());
        }
        assert_eq!(st.roman().len(), MAX_ROMAN_LEN);
        assert!(st.push_char('b').is_none());
        assert_eq!(st.roman().len(), MAX_ROMAN_LEN);
    }

    #[test]
    fn navigation_wraps_across_candidates_and_roman_chip() {
        let mut st = CandidateState::new();
        let (seq, _) = st.push_char('n').unwrap();
        st.apply_suggestions(seq, "n", vec!["न".into(), "ना".into()]);
        assert_eq!(st.snapshot().selected, 0);

        // Total chips = 2 Devanagari + 1 Roman = 3 (indices 0, 1, 2).
        assert!(st.navigate(NavDir::Next));
        assert_eq!(st.snapshot().selected, 1);
        assert!(st.navigate(NavDir::Next));
        assert_eq!(st.snapshot().selected, 2); // Roman fallback chip
        assert!(st.navigate(NavDir::Next));
        assert_eq!(st.snapshot().selected, 0); // Wrap around

        assert!(st.navigate(NavDir::Prev));
        assert_eq!(st.snapshot().selected, 2); // Wrap backwards to Roman chip
        assert!(st.navigate(NavDir::Prev));
        assert_eq!(st.snapshot().selected, 1);
    }

    #[test]
    fn pick_digit_commits_and_marks_non_top1_for_learning() {
        let mut st = CandidateState::new();
        let mut seq = 0;
        for c in "namaste".chars() {
            seq = st.push_char(c).unwrap().0;
        }
        st.apply_suggestions(seq, "namaste", sample_cands());

        // Out-of-range digit returns None without clearing.
        assert!(st.pick_digit(0).is_none());
        assert!(st.pick_digit(6).is_none());
        assert!(st.is_visible());

        // Picking digit 2 commits index 1 with learn = true.
        let outcome = st.pick_digit(2).expect("digit 2 should commit");
        assert_eq!(
            outcome,
            CommitOutcome::Replace {
                roman: "namaste".into(),
                word: "नमश्ते".into(),
                cands: sample_cands(),
                idx: 1,
                delimiter: None,
                learn: true,
            }
        );
        assert!(st.is_empty());
        assert!(!st.is_visible());
    }

    #[test]
    fn commit_top1_does_not_force_learn_and_preserves_delimiter() {
        let mut st = CandidateState::new();
        let (seq, _) = st.push_char('m').unwrap();
        st.apply_suggestions(seq, "m", vec!["म".into(), "मा".into()]);

        let outcome = st.commit_selected(Some(' ')).expect("should commit top-1");
        assert_eq!(
            outcome,
            CommitOutcome::Replace {
                roman: "m".into(),
                word: "म".into(),
                cands: vec!["म".into(), "मा".into()],
                idx: 0,
                delimiter: Some(' '),
                learn: false,
            }
        );
        assert!(!st.is_visible());
    }

    #[test]
    fn commit_roman_fallback_chip_keeps_roman() {
        let mut st = CandidateState::new();
        let (seq, _) = st.push_char('o').unwrap();
        st.apply_suggestions(seq, "o", vec!["ओ".into()]);

        // Navigate to Roman chip (index 1).
        st.navigate(NavDir::Next);
        assert_eq!(st.snapshot().selected, 1);

        let outcome = st.commit_selected(Some(' ')).expect("should keep roman");
        assert_eq!(outcome, CommitOutcome::KeepRoman { delimiter: Some(' ') });
        assert!(st.is_empty());
        assert!(!st.is_visible());
    }

    #[test]
    fn esc_dismissal_clears_state_and_hides_overlay() {
        let mut st = CandidateState::new();
        let (seq, _) = st.push_char('k').unwrap();
        st.apply_suggestions(seq, "k", vec!["क".into(), "के".into()]);
        assert!(st.is_visible());

        assert!(st.dismiss_keep_roman());
        assert!(st.is_empty());
        assert!(!st.is_visible());
        // Second dismissal is a no-op.
        assert!(!st.dismiss_keep_roman());
    }
}
