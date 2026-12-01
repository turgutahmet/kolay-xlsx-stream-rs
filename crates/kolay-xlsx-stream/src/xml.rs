//! XML text helpers.

#[inline]
fn is_xml_invalid_ctrl(b: u8) -> bool {
    matches!(b, 0x00..=0x08 | 0x0B | 0x0C | 0x0E..=0x1F)
}

/// Append `s` with `& < > " '` escaped and XML-1.0-invalid control bytes
/// (0x00–0x08, 0x0B, 0x0C, 0x0E–0x1F) removed. Tab, LF and CR are kept.
pub(crate) fn push_escaped(out: &mut String, s: &str) {
    let bytes = s.as_bytes();
    let mut last = 0;
    for (i, &b) in bytes.iter().enumerate() {
        let rep = match b {
            b'&' => "&amp;",
            b'<' => "&lt;",
            b'>' => "&gt;",
            b'"' => "&quot;",
            b'\'' => "&apos;",
            _ if is_xml_invalid_ctrl(b) => "",
            _ => continue,
        };
        // Every replaced byte is ASCII, so these slice points are char boundaries.
        out.push_str(&s[last..i]);
        out.push_str(rep);
        last = i + 1;
    }
    out.push_str(&s[last..]);
}

/// Escaped form of `s` (allocates only when something needs escaping).
pub(crate) fn escape(s: &str) -> std::borrow::Cow<'_, str> {
    if s.bytes()
        .any(|b| matches!(b, b'&' | b'<' | b'>' | b'"' | b'\'') || is_xml_invalid_ctrl(b))
    {
        let mut out = String::with_capacity(s.len() + 16);
        push_escaped(&mut out, s);
        std::borrow::Cow::Owned(out)
    } else {
        std::borrow::Cow::Borrowed(s)
    }
}

/// Whether escaped text needs `xml:space="preserve"` (leading/trailing space or tab).
#[inline]
pub(crate) fn needs_preserve(escaped: &str) -> bool {
    let b = escaped.as_bytes();
    match (b.first(), b.last()) {
        (Some(f), Some(l)) => matches!(f, b' ' | b'\t') || matches!(l, b' ' | b'\t'),
        _ => false,
    }
}

/// 1-based column index → letters (1 → A, 27 → AA).
pub(crate) fn column_letters(mut n: u32) -> String {
    let mut buf = [0u8; 4];
    let mut i = buf.len();
    while n > 0 {
        n -= 1;
        i -= 1;
        buf[i] = b'A' + (n % 26) as u8;
        n /= 26;
    }
    String::from_utf8_lossy(&buf[i..]).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escaping() {
        assert_eq!(escape("a&b<c>\"'"), "a&amp;b&lt;c&gt;&quot;&apos;");
        assert_eq!(escape("x\u{1}y\tz"), "xy\tz");
        assert_eq!(escape("çğü ✓"), "çğü ✓");
    }

    #[test]
    fn letters() {
        assert_eq!(column_letters(1), "A");
        assert_eq!(column_letters(26), "Z");
        assert_eq!(column_letters(27), "AA");
        assert_eq!(column_letters(16384), "XFD");
    }
}
