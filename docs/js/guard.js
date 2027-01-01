// Guarded-span helpers: suppress Devanagari conversion on URLs, emails, paths, and handles.
export const SCHEME_RE = /^(?:https?|ftp|mailto|file)$/i;

export function spanBefore(before) {
  const m = /\S+$/.exec(before || '');
  return m ? m[0] : '';
}

export function isGuardedSpan(span) {
  if (!span) return false;
  const s = span.replace(/^[\(\[\{<"']+/, '');
  if (!s) return false;
  if (/^(?:https?:\/\/|www\.|[#@])/i.test(s)) return true;
  if (/^(?:https?|ftp|mailto|file):/i.test(s)) return true;
  if (/:\/\/|[@/]/.test(s)) return true;
  if (/[A-Za-z0-9]\.[A-Za-z]/.test(s)) return true;
  return false;
}

export function isSchemePrefix(span) {
  return SCHEME_RE.test((span || '').replace(/^[\(\[\{<"']+/, ''));
}

export function isWwwPrefix(span) {
  return /^www$/i.test((span || '').replace(/^[\(\[\{<"']+/, ''));
}

function isDigitChar(ch) {
  return (ch >= '0' && ch <= '9') || (ch >= '०' && ch <= '९');
}

export function isNumericSlashSpan(span) {
  if (!span) return false;
  const s = String(span);
  if (!s.includes('/') || s.includes('//') || !isDigitChar(s[0])) return false;
  for (let i = 0; i < s.length; i++) {
    const c = s[i];
    if (c !== '/' && !isDigitChar(c)) return false;
  }
  return true;
}

export function shouldSkipNumeralConversion(span) {
  if (!span) return false;
  const s = String(span).replace(/^[\(\[\{<"']+/, '');
  if (!s || isNumericSlashSpan(s)) return false;
  if (isGuardedSpan(span)) return true;
  return /[A-Za-z]/.test(s);
}
