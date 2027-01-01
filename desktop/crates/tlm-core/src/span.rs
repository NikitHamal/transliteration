//! Contiguous non-whitespace span tracking and URL/domain/email/mention/path guards.
//!
//! Shared across `tlm-desktop` and `tlm-ibus` so both engines skip transliteration
//! and danda conversion on URLs, domains, emails, handles, hashtags, and filesystem paths.

const MAX_SPAN_LEN: usize = 256;

fn strip_leading_wrappers(span: &str) -> &str {
    span.trim_start_matches(['(', '[', '{', '<', '"', '\''])
}

fn starts_with_ignore_ascii_case(s: &str, prefix: &str) -> bool {
    s.len() >= prefix.len()
        && s.is_char_boundary(prefix.len())
        && s[..prefix.len()].eq_ignore_ascii_case(prefix)
}

/// Returns true when `span` is a URI scheme prefix (`http`, `https`, `ftp`, `mailto`, `file`),
/// ignoring leading opening quotes/brackets.
pub fn is_scheme_prefix(span: &str) -> bool {
    let s = strip_leading_wrappers(span);
    s.eq_ignore_ascii_case("http")
        || s.eq_ignore_ascii_case("https")
        || s.eq_ignore_ascii_case("ftp")
        || s.eq_ignore_ascii_case("mailto")
        || s.eq_ignore_ascii_case("file")
}

/// Returns true when `span` is `www` (case-insensitive), ignoring leading wrappers.
pub fn is_www_prefix(span: &str) -> bool {
    strip_leading_wrappers(span).eq_ignore_ascii_case("www")
}

/// Returns true when `span` looks like a URL, domain, email address, `@handle`, `#hashtag`,
/// or filesystem path that must never be transliterated or converted to danda.
pub fn is_guarded_span(span: &str) -> bool {
    let s = strip_leading_wrappers(span);
    if s.is_empty() {
        return false;
    }
    if s.starts_with('#')
        || s.starts_with('@')
        || starts_with_ignore_ascii_case(s, "https://")
        || starts_with_ignore_ascii_case(s, "http://")
        || starts_with_ignore_ascii_case(s, "www.")
    {
        return true;
    }
    if let Some((prefix, _)) = s.split_once(':') {
        if is_scheme_prefix(prefix) {
            return true;
        }
    }
    if s.contains("://") || s.contains('@') || s.contains('/') || s.contains('\\') {
        return true;
    }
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

fn is_digit_char(c: char) -> bool {
    c.is_ascii_digit() || ('०'..='९').contains(&c)
}

/// Returns true for numeric slash spans such as Nepali dates (`2082/01/15`) as opposed to
/// filesystem paths (`/2082/01`, `foo/01`, `./01`, `2082//01`).
fn is_numeric_slash_span(s: &str) -> bool {
    s.contains('/')
        && !s.contains("//")
        && s.chars().next().is_some_and(is_digit_char)
        && s.chars().all(|c| is_digit_char(c) || c == '/')
}

/// Returns true if typing a digit after `span` must skip Devanagari numeral conversion
/// and keep ASCII `0`-`9` (e.g. URLs, domains, emails, handles, hashtags, filesystem paths,
/// or Latin alphanumeric identifiers like `v2` / `abc123`).
pub fn should_skip_numeral_conversion(span: &str) -> bool {
    let s = strip_leading_wrappers(span);
    if s.is_empty() || is_numeric_slash_span(s) {
        return false;
    }
    if is_guarded_span(span) {
        return true;
    }
    s.chars().any(|c| c.is_ascii_alphabetic())
}

/// Returns true if pressing `delim` after `span` must skip transliteration and keep ASCII.
pub fn should_skip_delimiter(span: &str, delim: char) -> bool {
    is_guarded_span(span)
        || (delim == ':' && is_scheme_prefix(span))
        || (delim == '.' && is_www_prefix(span))
}

/// Tracks the contiguous non-whitespace span currently being typed.
#[derive(Debug, Default, Clone)]
pub struct SpanBuffer {
    text: String,
}

impl SpanBuffer {
    pub fn as_str(&self) -> &str {
        &self.text
    }

    pub fn char_len(&self) -> usize {
        self.text.chars().count()
    }

    pub fn push(&mut self, c: char) {
        if c.is_whitespace() {
            self.text.clear();
        } else if self.text.len() < MAX_SPAN_LEN {
            self.text.push(c);
        }
    }

    pub fn insert_char_at(&mut self, char_idx: usize, c: char) {
        if c.is_whitespace() {
            self.text.clear();
        } else if self.text.len() < MAX_SPAN_LEN {
            let byte_idx = self
                .text
                .char_indices()
                .nth(char_idx)
                .map(|(i, _)| i)
                .unwrap_or(self.text.len());
            self.text.insert(byte_idx, c);
        }
    }

    pub fn remove_char_at(&mut self, char_idx: usize) -> Option<char> {
        let (byte_idx, _) = self.text.char_indices().nth(char_idx)?;
        Some(self.text.remove(byte_idx))
    }

    pub fn pop(&mut self) {
        self.text.pop();
    }

    pub fn clear(&mut self) {
        self.text.clear();
    }

    pub fn is_guarded(&self) -> bool {
        is_guarded_span(&self.text)
    }

    pub fn should_skip_delimiter(&self, delim: char) -> bool {
        should_skip_delimiter(&self.text, delim)
    }

    pub fn should_skip_numeral_conversion(&self) -> bool {
        should_skip_numeral_conversion(&self.text)
    }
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

    #[test]
    fn numeral_conversion_guard_allows_standalone_numbers_and_nepali_dates() {
        for allowed in [
            "",
            "(",
            "\"(",
            "2082",
            "2082/",
            "2082/0",
            "2082/01/",
            "2082/01/15",
            "(2082/01/",
            "100.",
            "100.5",
            "1,",
            "1,000",
            "+977-",
            "9841-",
        ] {
            assert!(
                !should_skip_numeral_conversion(allowed),
                "expected numeral conversion to be allowed for span: {allowed:?}"
            );
        }
    }

    #[test]
    fn numeral_conversion_guard_skips_urls_emails_paths_hashtags_and_alphanumeric_tokens() {
        for skipped in [
            "https://example.com:",
            "https://example.com:808",
            "http://localhost:",
            "www.nepal.gov.np/",
            "user",
            "user202",
            "user2026@example.com",
            "name@example.",
            "@",
            "@user",
            "#",
            "#208",
            "#nepal",
            "/",
            "/2082/",
            "/usr/local/bin/",
            "./2082",
            "../2082",
            "foo/",
            "foo/2082",
            "2082//",
            "C:\\Users\\",
            "v",
            "v2",
            "abc",
            "abc1",
            "abc12",
            "item_",
        ] {
            assert!(
                should_skip_numeral_conversion(skipped),
                "expected numeral conversion to be skipped for span: {skipped:?}"
            );
        }

        let mut span = SpanBuffer::default();
        for c in "2082/01/".chars() {
            span.push(c);
        }
        assert!(!span.should_skip_numeral_conversion());

        span.clear();
        for c in "abc".chars() {
            span.push(c);
        }
        assert!(span.should_skip_numeral_conversion());
        span.push('1');
        assert!(span.should_skip_numeral_conversion());
        span.push(' ');
        assert!(!span.should_skip_numeral_conversion());
    }

    #[test]
    fn span_buffer_supports_mid_span_insert_and_remove() {
        let mut span = SpanBuffer::default();
        for c in "(nmaste".chars() {
            span.push(c);
        }
        assert_eq!(span.char_len(), 7);
        span.insert_char_at(2, 'a');
        assert_eq!(span.as_str(), "(namaste");
        assert!(!span.is_guarded());

        assert_eq!(span.remove_char_at(4), Some('a'));
        assert_eq!(span.as_str(), "(namste");
        assert_eq!(span.remove_char_at(99), None);
    }
}
