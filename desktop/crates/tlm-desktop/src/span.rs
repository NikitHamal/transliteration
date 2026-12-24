//! Contiguous non-whitespace span tracking and URL/domain/email/mention/path guards.
//!
//! Ported from `extension/content.js` (`isGuardedSpan`, `isSchemePrefix`, `isWwwPrefix`)
//! so `tlm-desktop` skips transliteration and danda conversion on URLs, domains, emails,
//! handles, hashtags, and filesystem paths in any active application.

use rdev::Key;
#[allow(unused_imports)]
pub use tlm_core::span::{
    is_guarded_span, is_scheme_prefix, is_www_prefix, should_skip_delimiter, SpanBuffer,
};

/// Maps non-whitespace printable keys (US layout) to their character for span tracking.
pub fn key_to_span_char(k: Key, shift: bool) -> Option<char> {
    let c = match k {
        Key::KeyA => if shift { 'A' } else { 'a' },
        Key::KeyB => if shift { 'B' } else { 'b' },
        Key::KeyC => if shift { 'C' } else { 'c' },
        Key::KeyD => if shift { 'D' } else { 'd' },
        Key::KeyE => if shift { 'E' } else { 'e' },
        Key::KeyF => if shift { 'F' } else { 'f' },
        Key::KeyG => if shift { 'G' } else { 'g' },
        Key::KeyH => if shift { 'H' } else { 'h' },
        Key::KeyI => if shift { 'I' } else { 'i' },
        Key::KeyJ => if shift { 'J' } else { 'j' },
        Key::KeyK => if shift { 'K' } else { 'k' },
        Key::KeyL => if shift { 'L' } else { 'l' },
        Key::KeyM => if shift { 'M' } else { 'm' },
        Key::KeyN => if shift { 'N' } else { 'n' },
        Key::KeyO => if shift { 'O' } else { 'o' },
        Key::KeyP => if shift { 'P' } else { 'p' },
        Key::KeyQ => if shift { 'Q' } else { 'q' },
        Key::KeyR => if shift { 'R' } else { 'r' },
        Key::KeyS => if shift { 'S' } else { 's' },
        Key::KeyT => if shift { 'T' } else { 't' },
        Key::KeyU => if shift { 'U' } else { 'u' },
        Key::KeyV => if shift { 'V' } else { 'v' },
        Key::KeyW => if shift { 'W' } else { 'w' },
        Key::KeyX => if shift { 'X' } else { 'x' },
        Key::KeyY => if shift { 'Y' } else { 'y' },
        Key::KeyZ => if shift { 'Z' } else { 'z' },
        Key::Num0 => if shift { ')' } else { '0' },
        Key::Num1 => if shift { '!' } else { '1' },
        Key::Num2 => if shift { '@' } else { '2' },
        Key::Num3 => if shift { '#' } else { '3' },
        Key::Num4 => if shift { '$' } else { '4' },
        Key::Num5 => if shift { '%' } else { '5' },
        Key::Num6 => if shift { '^' } else { '6' },
        Key::Num7 => if shift { '&' } else { '7' },
        Key::Num8 => if shift { '*' } else { '8' },
        Key::Num9 => if shift { '(' } else { '9' },
        Key::Dot => if shift { '>' } else { '.' },
        Key::Comma => if shift { '<' } else { ',' },
        Key::Slash => if shift { '?' } else { '/' },
        Key::BackSlash => if shift { '|' } else { '\\' },
        Key::SemiColon => if shift { ':' } else { ';' },
        Key::Minus => if shift { '_' } else { '-' },
        Key::Equal => if shift { '+' } else { '=' },
        Key::LeftBracket => if shift { '{' } else { '[' },
        Key::RightBracket => if shift { '}' } else { ']' },
        Key::Quote => if shift { '"' } else { '\'' },
        Key::BackQuote => if shift { '~' } else { '`' },
        Key::Kp0 => '0',
        Key::Kp1 => '1',
        Key::Kp2 => '2',
        Key::Kp3 => '3',
        Key::Kp4 => '4',
        Key::Kp5 => '5',
        Key::Kp6 => '6',
        Key::Kp7 => '7',
        Key::Kp8 => '8',
        Key::Kp9 => '9',
        Key::KpDivide => '/',
        Key::KpMultiply => '*',
        Key::KpMinus => '-',
        Key::KpPlus => '+',
        _ => return None,
    };
    Some(c)
}

/// Returns true for keys that move the caret or break the current non-whitespace token.
pub fn is_navigation_or_boundary_key(k: Key) -> bool {
    matches!(
        k,
        Key::Space
            | Key::Return
            | Key::KpReturn
            | Key::Tab
            | Key::Escape
            | Key::Delete
            | Key::Insert
            | Key::LeftArrow
            | Key::RightArrow
            | Key::UpArrow
            | Key::DownArrow
            | Key::Home
            | Key::End
            | Key::PageUp
            | Key::PageDown
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scheme_and_www_prefixes_match_extension_behavior() {
        for s in ["http", "https", "HTTPS", "ftp", "mailto", "file", "(https", "\"http", "[ftp"] {
            assert!(is_scheme_prefix(s), "expected scheme prefix: {s}");
        }
        for s in ["", "htt", "https:", "namaste", "files"] {
            assert!(!is_scheme_prefix(s), "unexpected scheme prefix: {s}");
        }

        for s in ["www", "WWW", "(www", "'www"] {
            assert!(is_www_prefix(s), "expected www prefix: {s}");
        }
        for s in ["", "ww", "wwww", "www.", "namaste"] {
            assert!(!is_www_prefix(s), "unexpected www prefix: {s}");
        }
    }

    #[test]
    fn guarded_span_detects_urls_domains_emails_mentions_and_paths() {
        let guarded = [
            "https://example.com",
            "http://localhost:8080/path",
            "https://example.com/a/b",
            "mailto:user@example.com",
            "ftp:server",
            "file:///tmp/test",
            "www.nepal.gov.np",
            "example.com",
            "sub.domain.np",
            "name@example.com",
            "user@",
            "@handle",
            "#nepal",
            "/usr/local/bin",
            "foo/bar",
            "C:\\Users\\name",
            "(https://example.com)",
            "\"www.site.np\"",
            "file.txt",
        ];
        for s in guarded {
            assert!(is_guarded_span(s), "expected guarded span: {s}");
        }

        let unguarded = [
            "",
            "(",
            "namaste",
            "nepal",
            "kasto",
            "namaste.",
            "100.5",
            "hello,",
            "k!",
            "(namaste",
        ];
        for s in unguarded {
            assert!(!is_guarded_span(s), "unexpected guarded span: {s}");
        }
    }

    #[test]
    fn delimiter_skip_protects_scheme_colon_and_www_dot() {
        assert!(should_skip_delimiter("https", ':'));
        assert!(should_skip_delimiter("http", ':'));
        assert!(should_skip_delimiter("(https", ':'));
        assert!(!should_skip_delimiter("namaste", ':'));

        assert!(should_skip_delimiter("www", '.'));
        assert!(should_skip_delimiter("WWW", '.'));
        assert!(should_skip_delimiter("(www", '.'));
        assert!(!should_skip_delimiter("namaste", '.'));

        assert!(should_skip_delimiter("https://example", '.'));
        assert!(should_skip_delimiter("www.nepal", '.'));
        assert!(should_skip_delimiter("name@example", '.'));
        assert!(should_skip_delimiter("@handle", ' '));
        assert!(should_skip_delimiter("/usr/local/bin", ' '));
    }

    #[test]
    fn span_buffer_tracks_punctuation_and_clears_on_whitespace() {
        let mut span = SpanBuffer::default();
        for c in "https://example.com".chars() {
            span.push(c);
        }
        assert_eq!(span.as_str(), "https://example.com");
        assert!(span.is_guarded());

        span.push(' ');
        assert_eq!(span.as_str(), "");
        assert!(!span.is_guarded());

        for c in "www".chars() {
            span.push(c);
        }
        assert!(span.should_skip_delimiter('.'));
        span.pop();
        assert!(!span.should_skip_delimiter('.'));
    }
}
