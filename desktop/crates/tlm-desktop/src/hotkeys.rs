//! Configurable global hotkey bindings, OS-safe presets, parsing, formatting, and validation.

use rdev::Key;
use std::fmt;

/// The six global actions supported by `tlm-desktop`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HotkeyAction {
    Toggle,
    Cycle,
    Revert,
    Fix,
    Preeti2Uni,
    Uni2Preeti,
}

impl HotkeyAction {
    pub const ALL: [HotkeyAction; 6] = [
        Self::Toggle,
        Self::Cycle,
        Self::Revert,
        Self::Fix,
        Self::Preeti2Uni,
        Self::Uni2Preeti,
    ];

    /// Plain `key=value` config file key for this action.
    pub const fn config_key(self) -> &'static str {
        match self {
            Self::Toggle => "hotkey_toggle",
            Self::Cycle => "hotkey_cycle",
            Self::Revert => "hotkey_revert",
            Self::Fix => "hotkey_fix",
            Self::Preeti2Uni => "hotkey_preeti2uni",
            Self::Uni2Preeti => "hotkey_uni2preeti",
        }
    }

    /// Human-readable label shown in the tray menu and shortcut editor.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Toggle => "Toggle Nepali typing",
            Self::Cycle => "Next candidate",
            Self::Revert => "Undo last word",
            Self::Fix => "Fix spelling & spacing",
            Self::Preeti2Uni => "Preeti → Unicode (selection)",
            Self::Uni2Preeti => "Unicode → Preeti (selection)",
        }
    }

    /// Default trigger key used by all built-in modifier presets.
    pub const fn default_key(self) -> Key {
        match self {
            Self::Toggle => Key::Space,
            Self::Cycle => Key::KeyJ,
            Self::Revert => Key::KeyZ,
            Self::Fix => Key::KeyF,
            Self::Preeti2Uni => Key::KeyU,
            Self::Uni2Preeti => Key::KeyP,
        }
    }

    /// Tool identifier for clipboard text tools, if applicable.
    pub const fn tool_name(self) -> Option<&'static str> {
        match self {
            Self::Fix => Some("fix"),
            Self::Preeti2Uni => Some("preeti2uni"),
            Self::Uni2Preeti => Some("uni2preeti"),
            Self::Toggle | Self::Cycle | Self::Revert => None,
        }
    }
}

/// Modifier key state for a global shortcut chord.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash)]
pub struct HotkeyModifiers {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub meta: bool,
}

impl HotkeyModifiers {
    pub const CTRL_ALT: Self = Self { ctrl: true, alt: true, shift: false, meta: false };
    pub const CTRL_SHIFT: Self = Self { ctrl: true, alt: false, shift: true, meta: false };
    pub const ALT_SHIFT: Self = Self { ctrl: false, alt: true, shift: true, meta: false };

    pub const fn any(self) -> bool {
        self.ctrl || self.alt || self.shift || self.meta
    }

    /// Global shortcuts require at least one non-Shift modifier (Ctrl, Alt, or Meta)
    /// so normal typing (including uppercase letters with Shift) never triggers commands.
    pub const fn has_non_shift(self) -> bool {
        self.ctrl || self.alt || self.meta
    }
}

/// Tracks left and right physical modifier keys independently so releasing one side
/// does not clear the modifier while the other side is still held.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct ModifierTracker {
    shift_left: bool,
    shift_right: bool,
    ctrl_left: bool,
    ctrl_right: bool,
    alt_left: bool,
    alt_right: bool,
    meta_left: bool,
    meta_right: bool,
}

impl ModifierTracker {
    /// Updates modifier state on key press. Returns `true` if `key` was a modifier key.
    pub fn on_press(&mut self, key: Key) -> bool {
        match key {
            Key::ShiftLeft => { self.shift_left = true; true }
            Key::ShiftRight => { self.shift_right = true; true }
            Key::ControlLeft => { self.ctrl_left = true; true }
            Key::ControlRight => { self.ctrl_right = true; true }
            Key::Alt => { self.alt_left = true; true }
            Key::AltGr => { self.alt_right = true; true }
            Key::MetaLeft => { self.meta_left = true; true }
            Key::MetaRight => { self.meta_right = true; true }
            _ => false,
        }
    }

    /// Updates modifier state on key release. Returns `true` if `key` was a modifier key.
    pub fn on_release(&mut self, key: Key) -> bool {
        match key {
            Key::ShiftLeft => { self.shift_left = false; true }
            Key::ShiftRight => { self.shift_right = false; true }
            Key::ControlLeft => { self.ctrl_left = false; true }
            Key::ControlRight => { self.ctrl_right = false; true }
            Key::Alt => { self.alt_left = false; true }
            Key::AltGr => { self.alt_right = false; true }
            Key::MetaLeft => { self.meta_left = false; true }
            Key::MetaRight => { self.meta_right = false; true }
            _ => false,
        }
    }

    pub const fn shift(&self) -> bool {
        self.shift_left || self.shift_right
    }

    pub const fn ctrl(&self) -> bool {
        self.ctrl_left || self.ctrl_right
    }

    pub const fn alt(&self) -> bool {
        self.alt_left || self.alt_right
    }

    pub const fn meta(&self) -> bool {
        self.meta_left || self.meta_right
    }

    pub const fn any(&self) -> bool {
        self.shift() || self.ctrl() || self.alt() || self.meta()
    }

    pub const fn modifiers(&self) -> HotkeyModifiers {
        HotkeyModifiers {
            ctrl: self.ctrl(),
            alt: self.alt(),
            shift: self.shift(),
            meta: self.meta(),
        }
    }
}

/// Returns true if `key` is a standalone modifier key.
pub const fn is_modifier_key(key: Key) -> bool {
    matches!(
        key,
        Key::ShiftLeft
            | Key::ShiftRight
            | Key::ControlLeft
            | Key::ControlRight
            | Key::Alt
            | Key::AltGr
            | Key::MetaLeft
            | Key::MetaRight
    )
}

/// A modifier + trigger key chord for a global shortcut.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct HotkeyChord {
    pub modifiers: HotkeyModifiers,
    pub key: Key,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HotkeyValidationError {
    ModifierOnlyKey,
    MissingNonShiftModifier,
    UnsupportedKey,
    Duplicate { existing_action: HotkeyAction },
}

impl fmt::Display for HotkeyValidationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ModifierOnlyKey => write!(f, "Press a non-modifier key along with modifiers."),
            Self::MissingNonShiftModifier => {
                write!(f, "Shortcut must include Ctrl, Alt, or Super/Cmd (not Shift alone).")
            }
            Self::UnsupportedKey => write!(f, "That key cannot be used as a global shortcut."),
            Self::Duplicate { existing_action } => {
                write!(f, "Already assigned to \"{}\".", existing_action.label())
            }
        }
    }
}

impl HotkeyChord {
    pub const fn new(modifiers: HotkeyModifiers, key: Key) -> Self {
        Self { modifiers, key }
    }

    /// Validates that this chord is safe for a global shortcut.
    pub fn validate(self) -> Result<(), HotkeyValidationError> {
        if is_modifier_key(self.key) {
            return Err(HotkeyValidationError::ModifierOnlyKey);
        }
        if key_to_name(self.key).is_none() {
            return Err(HotkeyValidationError::UnsupportedKey);
        }
        if !self.modifiers.has_non_shift() {
            return Err(HotkeyValidationError::MissingNonShiftModifier);
        }
        Ok(())
    }

    /// Formats the chord for display in menus, tooltips, and help text.
    pub fn format_for(self, is_macos: bool) -> String {
        let key_name = key_to_name(self.key).unwrap_or("?");
        if is_macos {
            let mut out = String::new();
            if self.modifiers.ctrl {
                out.push('⌃');
            }
            if self.modifiers.alt {
                out.push('⌥');
            }
            if self.modifiers.shift {
                out.push('⇧');
            }
            if self.modifiers.meta {
                out.push('⌘');
            }
            out.push_str(key_name);
            out
        } else {
            let mut parts: Vec<&str> = Vec::with_capacity(5);
            if self.modifiers.ctrl {
                parts.push("Ctrl");
            }
            if self.modifiers.alt {
                parts.push("Alt");
            }
            if self.modifiers.shift {
                parts.push("Shift");
            }
            if self.modifiers.meta {
                parts.push("Super");
            }
            parts.push(key_name);
            parts.join("+")
        }
    }

    /// Canonical ASCII config representation (e.g. `Ctrl+Shift+Space`).
    pub fn to_config_value(self) -> String {
        self.format_for(false)
    }

    /// Parses a chord string like `Ctrl+Shift+Space`, `⌃⌥J`, or `Super+Alt+K`.
    pub fn parse(input: &str) -> Result<Self, String> {
        let trimmed = input.trim();
        if trimmed.is_empty() {
            return Err("empty shortcut".into());
        }

        let mut mods = HotkeyModifiers::default();
        let key_str: &str;

        if trimmed.contains('+') {
            let mut key_token: Option<&str> = None;
            for raw in trimmed.split('+') {
                let tok = raw.trim();
                if tok.is_empty() {
                    return Err(format!("empty token in shortcut {input:?}"));
                }
                match tok.to_ascii_lowercase().as_str() {
                    "ctrl" | "control" => mods.ctrl = true,
                    "alt" | "option" | "opt" => mods.alt = true,
                    "shift" => mods.shift = true,
                    "meta" | "super" | "cmd" | "command" | "win" => mods.meta = true,
                    _ => {
                        if key_token.is_some() {
                            return Err(format!("multiple trigger keys in shortcut {input:?}"));
                        }
                        key_token = Some(tok);
                    }
                }
            }
            key_str = key_token.ok_or_else(|| format!("missing trigger key in {input:?}"))?;
        } else {
            // Support macOS symbol prefix form like `⌃⌥Space` or `⌃⇧J`.
            let mut rest = trimmed;
            loop {
                if let Some(next) = rest.strip_prefix('⌃') {
                    mods.ctrl = true;
                    rest = next;
                } else if let Some(next) = rest.strip_prefix('⌥') {
                    mods.alt = true;
                    rest = next;
                } else if let Some(next) = rest.strip_prefix('⇧') {
                    mods.shift = true;
                    rest = next;
                } else if let Some(next) = rest.strip_prefix('⌘') {
                    mods.meta = true;
                    rest = next;
                } else {
                    break;
                }
            }
            key_str = rest.trim();
            if key_str.is_empty() {
                return Err(format!("missing trigger key in {input:?}"));
            }
        }

        let key = name_to_key(key_str)
            .ok_or_else(|| format!("unknown key {key_str:?} in shortcut {input:?}"))?;
        let chord = Self { modifiers: mods, key };
        chord.validate().map_err(|e| e.to_string())?;
        Ok(chord)
    }
}

/// Parses an optional chord from config text. Empty string or `"none"`/`"off"`/`"disabled"`
/// disables the binding (`Ok(None)`).
pub fn parse_optional_chord(input: &str) -> Result<Option<HotkeyChord>, String> {
    let trimmed = input.trim();
    if trimmed.is_empty()
        || trimmed.eq_ignore_ascii_case("none")
        || trimmed.eq_ignore_ascii_case("off")
        || trimmed.eq_ignore_ascii_case("disabled")
    {
        return Ok(None);
    }
    HotkeyChord::parse(trimmed).map(Some)
}

/// Formats an optional chord for display (`Unassigned` when disabled).
pub fn format_optional_chord(chord: Option<HotkeyChord>, is_macos: bool) -> String {
    match chord {
        Some(c) => c.format_for(is_macos),
        None => "Unassigned".to_string(),
    }
}

/// Serializes an optional chord for config persistence (`none` when disabled).
pub fn optional_chord_to_config(chord: Option<HotkeyChord>) -> String {
    match chord {
        Some(c) => c.to_config_value(),
        None => "none".to_string(),
    }
}

/// Built-in conflict-safe shortcut presets plus `Custom`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HotkeyPreset {
    /// Classic `Ctrl+Alt` (formats as `⌃⌥` Control+Option on macOS).
    CtrlAlt,
    /// Windows AltGr-safe `Ctrl+Shift` (formats as `⌃⇧` Control+Shift on macOS).
    CtrlShift,
    /// Alternate `Alt+Shift` (formats as `⌥⇧` Option+Shift on macOS).
    AltShift,
    /// User-customized per-action bindings.
    Custom,
}

impl HotkeyPreset {
    /// Named presets selectable from the tray menu and editor.
    pub const BUILTIN: [HotkeyPreset; 3] = [Self::CtrlAlt, Self::CtrlShift, Self::AltShift];

    /// Platform default preset: AltGr-safe `Ctrl+Shift` on Windows, `Ctrl+Alt` (`⌃⌥`) on Linux/macOS.
    pub const fn default_for_platform(is_windows: bool, _is_macos: bool) -> Self {
        if is_windows {
            Self::CtrlShift
        } else {
            Self::CtrlAlt
        }
    }

    pub const fn platform_default() -> Self {
        Self::default_for_platform(cfg!(target_os = "windows"), cfg!(target_os = "macos"))
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::CtrlAlt => "ctrl_alt",
            Self::CtrlShift => "ctrl_shift",
            Self::AltShift => "alt_shift",
            Self::Custom => "custom",
        }
    }

    pub fn from_str(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "ctrl_alt" | "classic" | "ctrl+alt" | "macos" | "ctrl_option" => Some(Self::CtrlAlt),
            "ctrl_shift" | "altgr_safe" | "windows" | "ctrl+shift" => Some(Self::CtrlShift),
            "alt_shift" | "alt+shift" | "option_shift" => Some(Self::AltShift),
            "custom" => Some(Self::Custom),
            _ => None,
        }
    }

    pub const fn display_name(self, is_macos: bool) -> &'static str {
        match (self, is_macos) {
            (Self::CtrlAlt, true) => "Control+Option (⌃⌥)",
            (Self::CtrlAlt, false) => "Classic (Ctrl+Alt)",
            (Self::CtrlShift, true) => "Control+Shift (⌃⇧)",
            (Self::CtrlShift, false) => "AltGr-Safe (Ctrl+Shift)",
            (Self::AltShift, true) => "Option+Shift (⌥⇧)",
            (Self::AltShift, false) => "Alt+Shift",
            (Self::Custom, _) => "Custom",
        }
    }

    pub const fn modifiers(self) -> Option<HotkeyModifiers> {
        match self {
            Self::CtrlAlt => Some(HotkeyModifiers::CTRL_ALT),
            Self::CtrlShift => Some(HotkeyModifiers::CTRL_SHIFT),
            Self::AltShift => Some(HotkeyModifiers::ALT_SHIFT),
            Self::Custom => None,
        }
    }
}

/// Complete table of the six configurable global shortcuts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hotkeys {
    pub toggle: Option<HotkeyChord>,
    pub cycle: Option<HotkeyChord>,
    pub revert: Option<HotkeyChord>,
    pub fix: Option<HotkeyChord>,
    pub preeti2uni: Option<HotkeyChord>,
    pub uni2preeti: Option<HotkeyChord>,
}

impl Default for Hotkeys {
    fn default() -> Self {
        Self::from_preset(HotkeyPreset::platform_default())
    }
}

impl Hotkeys {
    pub fn from_preset(preset: HotkeyPreset) -> Self {
        let mods = preset
            .modifiers()
            .unwrap_or_else(|| HotkeyPreset::platform_default().modifiers().unwrap());
        Self {
            toggle: Some(HotkeyChord::new(mods, HotkeyAction::Toggle.default_key())),
            cycle: Some(HotkeyChord::new(mods, HotkeyAction::Cycle.default_key())),
            revert: Some(HotkeyChord::new(mods, HotkeyAction::Revert.default_key())),
            fix: Some(HotkeyChord::new(mods, HotkeyAction::Fix.default_key())),
            preeti2uni: Some(HotkeyChord::new(mods, HotkeyAction::Preeti2Uni.default_key())),
            uni2preeti: Some(HotkeyChord::new(mods, HotkeyAction::Uni2Preeti.default_key())),
        }
    }

    pub fn get(&self, action: HotkeyAction) -> Option<HotkeyChord> {
        match action {
            HotkeyAction::Toggle => self.toggle,
            HotkeyAction::Cycle => self.cycle,
            HotkeyAction::Revert => self.revert,
            HotkeyAction::Fix => self.fix,
            HotkeyAction::Preeti2Uni => self.preeti2uni,
            HotkeyAction::Uni2Preeti => self.uni2preeti,
        }
    }

    fn slot_mut(&mut self, action: HotkeyAction) -> &mut Option<HotkeyChord> {
        match action {
            HotkeyAction::Toggle => &mut self.toggle,
            HotkeyAction::Cycle => &mut self.cycle,
            HotkeyAction::Revert => &mut self.revert,
            HotkeyAction::Fix => &mut self.fix,
            HotkeyAction::Preeti2Uni => &mut self.preeti2uni,
            HotkeyAction::Uni2Preeti => &mut self.uni2preeti,
        }
    }

    /// Validates and updates the binding for `action`, rejecting invalid chords and duplicates.
    pub fn set(
        &mut self,
        action: HotkeyAction,
        chord: Option<HotkeyChord>,
    ) -> Result<(), HotkeyValidationError> {
        if let Some(c) = chord {
            c.validate()?;
            for other in HotkeyAction::ALL {
                if other != action && self.get(other) == Some(c) {
                    return Err(HotkeyValidationError::Duplicate { existing_action: other });
                }
            }
        }
        *self.slot_mut(action) = chord;
        Ok(())
    }

    /// Matches a pressed key and active modifiers against the six configured bindings.
    pub fn match_action(&self, mods: HotkeyModifiers, key: Key) -> Option<HotkeyAction> {
        if !mods.has_non_shift() {
            return None;
        }
        let pressed = HotkeyChord::new(mods, key);
        HotkeyAction::ALL
            .into_iter()
            .find(|&action| self.get(action) == Some(pressed))
    }

    /// Returns the built-in preset that matches all six bindings, or `HotkeyPreset::Custom`.
    pub fn detect_preset(&self) -> HotkeyPreset {
        for preset in HotkeyPreset::BUILTIN {
            if *self == Self::from_preset(preset) {
                return preset;
            }
        }
        HotkeyPreset::Custom
    }
}

/// Maps supported `rdev::Key` variants to their canonical display/config name.
pub fn key_to_name(key: Key) -> Option<&'static str> {
    Some(match key {
        Key::KeyA => "A", Key::KeyB => "B", Key::KeyC => "C", Key::KeyD => "D",
        Key::KeyE => "E", Key::KeyF => "F", Key::KeyG => "G", Key::KeyH => "H",
        Key::KeyI => "I", Key::KeyJ => "J", Key::KeyK => "K", Key::KeyL => "L",
        Key::KeyM => "M", Key::KeyN => "N", Key::KeyO => "O", Key::KeyP => "P",
        Key::KeyQ => "Q", Key::KeyR => "R", Key::KeyS => "S", Key::KeyT => "T",
        Key::KeyU => "U", Key::KeyV => "V", Key::KeyW => "W", Key::KeyX => "X",
        Key::KeyY => "Y", Key::KeyZ => "Z",
        Key::Num0 => "0", Key::Num1 => "1", Key::Num2 => "2", Key::Num3 => "3",
        Key::Num4 => "4", Key::Num5 => "5", Key::Num6 => "6", Key::Num7 => "7",
        Key::Num8 => "8", Key::Num9 => "9",
        Key::F1 => "F1", Key::F2 => "F2", Key::F3 => "F3", Key::F4 => "F4",
        Key::F5 => "F5", Key::F6 => "F6", Key::F7 => "F7", Key::F8 => "F8",
        Key::F9 => "F9", Key::F10 => "F10", Key::F11 => "F11", Key::F12 => "F12",
        Key::Space => "Space",
        Key::Tab => "Tab",
        Key::Return => "Enter",
        Key::Backspace => "Backspace",
        Key::Escape => "Esc",
        Key::Delete => "Delete",
        Key::Insert => "Insert",
        Key::Home => "Home",
        Key::End => "End",
        Key::PageUp => "PageUp",
        Key::PageDown => "PageDown",
        Key::UpArrow => "Up",
        Key::DownArrow => "Down",
        Key::LeftArrow => "Left",
        Key::RightArrow => "Right",
        Key::Minus => "Minus",
        Key::Equal => "Equal",
        Key::LeftBracket => "LeftBracket",
        Key::RightBracket => "RightBracket",
        Key::BackSlash => "BackSlash",
        Key::SemiColon => "SemiColon",
        Key::Quote => "Quote",
        Key::Comma => "Comma",
        Key::Dot => "Dot",
        Key::Slash => "Slash",
        Key::BackQuote => "BackQuote",
        _ => return None,
    })
}

/// Parses a key name (case-insensitive) into an `rdev::Key`.
pub fn name_to_key(name: &str) -> Option<Key> {
    Some(match name.trim().to_ascii_lowercase().as_str() {
        "a" | "keya" => Key::KeyA, "b" | "keyb" => Key::KeyB,
        "c" | "keyc" => Key::KeyC, "d" | "keyd" => Key::KeyD,
        "e" | "keye" => Key::KeyE, "f" | "keyf" => Key::KeyF,
        "g" | "keyg" => Key::KeyG, "h" | "keyh" => Key::KeyH,
        "i" | "keyi" => Key::KeyI, "j" | "keyj" => Key::KeyJ,
        "k" | "keyk" => Key::KeyK, "l" | "keyl" => Key::KeyL,
        "m" | "keym" => Key::KeyM, "n" | "keyn" => Key::KeyN,
        "o" | "keyo" => Key::KeyO, "p" | "keyp" => Key::KeyP,
        "q" | "keyq" => Key::KeyQ, "r" | "keyr" => Key::KeyR,
        "s" | "keys" => Key::KeyS, "t" | "keyt" => Key::KeyT,
        "u" | "keyu" => Key::KeyU, "v" | "keyv" => Key::KeyV,
        "w" | "keyw" => Key::KeyW, "x" | "keyx" => Key::KeyX,
        "y" | "keyy" => Key::KeyY, "z" | "keyz" => Key::KeyZ,
        "0" | "num0" => Key::Num0, "1" | "num1" => Key::Num1,
        "2" | "num2" => Key::Num2, "3" | "num3" => Key::Num3,
        "4" | "num4" => Key::Num4, "5" | "num5" => Key::Num5,
        "6" | "num6" => Key::Num6, "7" | "num7" => Key::Num7,
        "8" | "num8" => Key::Num8, "9" | "num9" => Key::Num9,
        "f1" => Key::F1, "f2" => Key::F2, "f3" => Key::F3, "f4" => Key::F4,
        "f5" => Key::F5, "f6" => Key::F6, "f7" => Key::F7, "f8" => Key::F8,
        "f9" => Key::F9, "f10" => Key::F10, "f11" => Key::F11, "f12" => Key::F12,
        "space" => Key::Space,
        "tab" => Key::Tab,
        "enter" | "return" => Key::Return,
        "backspace" => Key::Backspace,
        "esc" | "escape" => Key::Escape,
        "delete" | "del" => Key::Delete,
        "insert" | "ins" => Key::Insert,
        "home" => Key::Home,
        "end" => Key::End,
        "pageup" | "pgup" => Key::PageUp,
        "pagedown" | "pgdn" => Key::PageDown,
        "up" | "uparrow" => Key::UpArrow,
        "down" | "downarrow" => Key::DownArrow,
        "left" | "leftarrow" => Key::LeftArrow,
        "right" | "rightarrow" => Key::RightArrow,
        "minus" | "-" => Key::Minus,
        "equal" | "=" => Key::Equal,
        "leftbracket" | "[" => Key::LeftBracket,
        "rightbracket" | "]" => Key::RightBracket,
        "backslash" | "\\" => Key::BackSlash,
        "semicolon" | ";" => Key::SemiColon,
        "quote" | "'" => Key::Quote,
        "comma" | "," => Key::Comma,
        "dot" | "period" | "." => Key::Dot,
        "slash" | "/" => Key::Slash,
        "backquote" | "`" => Key::BackQuote,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_and_format_chords_for_macos_and_non_macos() {
        let c1 = HotkeyChord::parse("Ctrl+Alt+Space").unwrap();
        assert_eq!(c1.format_for(false), "Ctrl+Alt+Space");
        assert_eq!(c1.format_for(true), "⌃⌥Space");
        assert_eq!(HotkeyChord::parse("⌃⌥Space").unwrap(), c1);

        let c2 = HotkeyChord::parse("ctrl+shift+j").unwrap();
        assert_eq!(c2.format_for(false), "Ctrl+Shift+J");
        assert_eq!(c2.format_for(true), "⌃⇧J");
        assert_eq!(HotkeyChord::parse("⌃⇧J").unwrap(), c2);

        let c3 = HotkeyChord::parse("Cmd+Shift+F9").unwrap();
        assert_eq!(c3.format_for(false), "Shift+Super+F9");
        assert_eq!(c3.format_for(true), "⇧⌘F9");
        assert_eq!(HotkeyChord::parse("⇧⌘F9").unwrap(), c3);

        assert_eq!(parse_optional_chord("").unwrap(), None);
        assert_eq!(parse_optional_chord("none").unwrap(), None);
        assert_eq!(parse_optional_chord("NONE").unwrap(), None);
        assert_eq!(optional_chord_to_config(None), "none");
        assert_eq!(format_optional_chord(None, false), "Unassigned");
    }

    #[test]
    fn rejects_unmodified_shift_only_and_modifier_only_chords() {
        assert!(HotkeyChord::parse("A").is_err());
        assert!(HotkeyChord::parse("Shift+A").is_err());
        assert!(HotkeyChord::parse("Ctrl").is_err());
        assert!(HotkeyChord::parse("Ctrl+Alt").is_err());

        let bare = HotkeyChord::new(HotkeyModifiers::default(), Key::KeyA);
        assert_eq!(bare.validate(), Err(HotkeyValidationError::MissingNonShiftModifier));

        let shift_only = HotkeyChord::new(
            HotkeyModifiers { shift: true, ..Default::default() },
            Key::KeyA,
        );
        assert_eq!(shift_only.validate(), Err(HotkeyValidationError::MissingNonShiftModifier));

        let mod_only = HotkeyChord::new(HotkeyModifiers::CTRL_SHIFT, Key::ControlLeft);
        assert_eq!(mod_only.validate(), Err(HotkeyValidationError::ModifierOnlyKey));
    }

    #[test]
    fn detects_duplicates_and_preserves_previous_binding() {
        let mut hk = Hotkeys::from_preset(HotkeyPreset::CtrlAlt);
        let original_toggle = hk.toggle;
        let fix_chord = hk.fix.unwrap();

        let err = hk.set(HotkeyAction::Toggle, Some(fix_chord)).unwrap_err();
        assert_eq!(err, HotkeyValidationError::Duplicate { existing_action: HotkeyAction::Fix });
        assert_eq!(hk.toggle, original_toggle);

        // Reassigning the same chord to the same action is allowed.
        assert!(hk.set(HotkeyAction::Fix, Some(fix_chord)).is_ok());

        // Disabling an action succeeds and marks preset as Custom.
        assert!(hk.set(HotkeyAction::Revert, None).is_ok());
        assert_eq!(hk.revert, None);
        assert_eq!(hk.detect_preset(), HotkeyPreset::Custom);
    }

    #[test]
    fn platform_defaults_and_preset_detection() {
        assert_eq!(HotkeyPreset::default_for_platform(true, false), HotkeyPreset::CtrlShift);
        assert_eq!(HotkeyPreset::default_for_platform(false, true), HotkeyPreset::CtrlAlt);
        assert_eq!(HotkeyPreset::default_for_platform(false, false), HotkeyPreset::CtrlAlt);

        for preset in HotkeyPreset::BUILTIN {
            let hk = Hotkeys::from_preset(preset);
            assert_eq!(hk.detect_preset(), preset);
        }
    }

    #[test]
    fn modifier_tracker_handles_all_four_modifiers_and_left_right_sides() {
        let mut tr = ModifierTracker::default();
        assert!(!tr.any());

        assert!(tr.on_press(Key::ShiftLeft));
        assert!(tr.on_press(Key::ShiftRight));
        assert!(tr.shift() && tr.any());

        assert!(tr.on_release(Key::ShiftLeft));
        assert!(tr.shift() && tr.any(), "right shift still held");

        assert!(tr.on_release(Key::ShiftRight));
        assert!(!tr.shift() && !tr.any());

        assert!(tr.on_press(Key::MetaLeft));
        assert!(tr.meta() && tr.any());
        assert!(tr.on_press(Key::ControlRight));
        assert!(tr.ctrl() && tr.meta() && tr.any());
        assert!(tr.on_release(Key::MetaLeft));
        assert!(!tr.meta() && tr.ctrl() && tr.any());
        assert!(tr.on_release(Key::ControlRight));
        assert!(!tr.any());
    }
}
