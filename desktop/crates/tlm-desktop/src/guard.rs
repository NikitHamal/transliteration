//! Non-whitespace token span tracking and URL, email, path, and handle guards.
//!
//! Matches `isGuardedSpan()`, `isSchemePrefix()`, and `isWwwPrefix()` in `extension/content.js`.

use rdev::Key;

const LEADING_WRAPPERS: &[char] = &['(', '[', '{', '<', '"', '\''];

fn strip_leading_wrappers(span: &str) -> &str {
    span.trim_start_matches(LEADING_WRAPPERS)
}

/// Returns true if `span` is a URL scheme prefix such as `http`, `https`, `ftp`, `mailto`, or `file`.
pub fn is_scheme_prefix(span: &str) -> bool {
    let s = strip_leading_wrappers(span);
    s.eq_ignore_ascii_case("http")
        || s.eq_ignore_ascii_case("https")
        || s.eq_ignore_ascii_case("ftp")
        || s.eq_ignore_ascii_case("mailto")
        || s.eq_ignore_ascii_case("file")
}

/// Returns true if `span` is the `www` prefix before a dot.
pub fn is_www_prefix(span: &str) -> bool {
    strip_leading_wrappers(span).eq_ignore_ascii_case("www")
}

/// Returns true if `span` looks like a URL, domain, email address, path, hashtag, or handle
/// that should never be transliterated.
pub fn is_guarded_span(span: &str) -> bool {
    if span.is_empty() {
        return false;
    }
    let s = strip_leading_wrappers(span);
    if s.is_empty() {
        return false;
    }
    let lower = s.to_ascii_lowercase();
    if lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("www.")
        || lower.starts_with('#')
        || lower.starts_with('@')
    {
        return true;
    }
    if lower.starts_with("http:")
        || lower.starts_with("https:")
        || lower.starts_with("ftp:")
        || lower.starts_with("mailto:")
        || lower.starts_with("file:")
    {
        return true;
    }
    if s.contains("://") || s.contains('@') || s.contains('/') {
        return true;
    }
    // Domain-like `[A-Za-z0-9]\.[A-Za-z]`
    let bytes = s.as_bytes();
    for i in 1..bytes.len().saturating_sub(1) {
        if bytes[i] == b'.'
            && bytes[i - 1].is_ascii_alphanumeric()
            && bytes[i + 1].is_ascii_alphabetic()
        {
            return true;
        }
    }
    false
}

/// Returns true if pressing `delim` after `span` should bypass transliteration.
pub fn should_skip_delimiter(span: &str, delim: char) -> bool {
    is_guarded_span(span)
        || (delim == ':' && is_scheme_prefix(span))
        || (delim == '.' && is_www_prefix(span))
}

/// Maps a non-whitespace US-layout key press to its ASCII character for span tracking.
pub fn span_char(k: Key, shift: bool) -> Option<char> {
    let c = match (k, shift) {
        (Key::KeyA, false) => 'a', (Key::KeyA, true) => 'A',
        (Key::KeyB, false) => 'b', (Key::KeyB, true) => 'B',
        (Key::KeyC, false) => 'c', (Key::KeyC, true) => 'C',
        (Key::KeyD, false) => 'd', (Key::KeyD, true) => 'D',
        (Key::KeyE, false) => 'e', (Key::KeyE, true) => 'E',
        (Key::KeyF, false) => 'f', (Key::KeyF, true) => 'F',
        (Key::KeyG, false) => 'g', (Key::KeyG, true) => 'G',
        (Key::KeyH, false) => 'h', (Key::KeyH, true) => 'H',
        (Key::KeyI, false) => 'i', (Key::KeyI, true) => 'I',
        (Key::KeyJ, false) => 'j', (Key::KeyJ, true) => 'J',
        (Key::KeyK, false) => 'k', (Key::KeyK, true) => 'K',
        (Key::KeyL, false) => 'l', (Key::KeyL, true) => 'L',
        (Key::KeyM, false) => 'm', (Key::KeyM, true) => 'M',
        (Key::KeyN, false) => 'n', (Key::KeyN, true) => 'N',
        (Key::KeyO, false) => 'o', (Key::KeyO, true) => 'O',
        (Key::KeyP, false) => 'p', (Key::KeyP, true) => 'P',
        (Key::KeyQ, false) => 'q', (Key::KeyQ, true) => 'Q',
        (Key::KeyR, false) => 'r', (Key::KeyR, true) => 'R',
        (Key::KeyS, false) => 's', (Key::KeyS, true) => 'S',
        (Key::KeyT, false) => 't', (Key::KeyT, true) => 'T',
        (Key::KeyU, false) => 'u', (Key::KeyU, true) => 'U',
        (Key::KeyV, false) => 'v', (Key::KeyV, true) => 'V',
        (Key::KeyW, false) => 'w', (Key::KeyW, true) => 'W',
        (Key::KeyX, false) => 'x', (Key::KeyX, true) => 'X',
        (Key::KeyY, false) => 'y', (Key::KeyY, true) => 'Y',
        (Key::KeyZ, false) => 'z', (Key::KeyZ, true) => 'Z',
        (Key::Num0, false) => '0', (Key::Num0, true) => ')',
        (Key::Num1, false) => '1', (Key::Num1, true) => '!',
        (Key::Num2, false) => '2', (Key::Num2, true) => '@',
        (Key::Num3, false) => '3', (Key::Num3, true) => '#',
        (Key::Num4, false) => '4', (Key::Num4, true) => '$',
        (Key::Num5, false) => '5', (Key::Num5, true) => '%',
        (Key::Num6, false) => '6', (Key::Num6, true) => '^',
        (Key::Num7, false) => '7', (Key::Num7, true) => '&',
        (Key::Num8, false) => '8', (Key::Num8, true) => '*',
        (Key::Num9, false) => '9', (Key::Num9, true) => '(',
        (Key::Minus, false) => '-', (Key::Minus, true) => '_',
        (Key::Equal, false) => '=', (Key::Equal, true) => '+',
        (Key::LeftBracket, false) => '[', (Key::LeftBracket, true) => '{',
        (Key::RightBracket, false) => ']', (Key::RightBracket, true) => '}',
        (Key::BackSlash, false) => '\\', (Key::BackSlash, true) => '|',
        (Key::SemiColon, false) => ';', (Key::SemiColon, true) => ':',
        (Key::Quote, false) => '\'', (Key::Quote, true) => '"',
        (Key::BackQuote, false) => '`', (Key::BackQuote, true) => '~',
        (Key::Comma, false) => ',', (Key::Comma, true) => '<',
        (Key::Dot, false) => '.', (Key::Dot, true) => '>',
        (Key::Slash, false) => '/', (Key::Slash, true) => '?',
        _ => return None,
    };
    Some(c)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scheme_and_www_prefixes_match_extension() {
        for p in ["http", "https", "HTTPS", "ftp", "mailto", "file", "(https", "\"http"] {
            assert!(is_scheme_prefix(p), "expected scheme prefix: {p}");
            assert!(should_skip_delimiter(p, ':'));
        }
        assert!(!is_scheme_prefix("namaste"));
        assert!(!should_skip_delimiter("namaste", ':'));

        for w in ["www", "WWW", "(www", "'www"] {
            assert!(is_www_prefix(w), "expected www prefix: {w}");
            assert!(should_skip_delimiter(w, '.'));
        }
        assert!(!is_www_prefix("wwww"));
        assert!(!should_skip_delimiter("namaste", '.'));
    }

    #[test]
    fn guarded_spans_cover_urls_emails_handles_and_paths() {
        for s in [
            "https://example.com",
            "http://localhost:8080",
            "https:",
            "mailto:user@example.com",
            "www.nepal.gov.np",
            "user@example.com",
            "user@",
            "@handle",
            "(@handle",
            "#nepal",
            "/usr/local/bin",
            "foo/bar",
            "example.com",
            "nepal.gov.np",
            "\"https://example.com",
        ] {
            assert!(is_guarded_span(s), "expected guarded span: {s}");
        }

        for normal in ["namaste", "(namaste", "nepal", "kasto", "3.14", ""] {
            assert!(!is_guarded_span(normal), "did not expect guarded span: {normal}");
        }
    }
}
