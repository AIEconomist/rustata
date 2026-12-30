//! Exact byte strings inside Rust `String` storage.
//!
//! Stata strings are byte strings: a `str1` cut of `"é"` is the lone byte `0xC3`, and string
//! scalars, macros, and characteristics carry such bytes unchanged. The kernel stores those
//! values, and the command text that macros expand into, as `String`, so bytes that are not
//! UTF-8 are escaped into the last 256 code points of Supplementary Private Use Area-B
//! (`U+10FF00 + byte`). Text that already uses one of those code points is escaped byte by byte
//! as well, which keeps the mapping exactly reversible:
//! [`text_to_bytes`]`(`[`bytes_to_text`]`(b)) == b` for every byte string `b`.
//!
//! The escape is only unambiguous because every string enters the kernel through
//! [`bytes_to_text`]: caller source ([`crate::runtime::execute_source`]), `do`/`run`/`include`
//! files, `.ado` files, `file read` lines, Mata's `stata()` commands, and Mata's `st_local()`,
//! `st_global()`, and `st_strscalar()` writes. A genuine `U+10FF41` in a do-file is therefore
//! stored as the four escapes of its UTF-8 bytes and never decodes to `"A"`. The escapes stay
//! strictly inside kernel command/macro/scalar text: dataset metadata (`StataDataset` labels,
//! value labels, characteristics) and dataset cells hold decoded UTF-8 / raw bytes directly, the
//! Mata compiler receives [`text_to_bytes`] of its source, and kernel-text output commands
//! (`display`, `scalar list`, `return list`) decode once with [`display_text`] before writing to
//! the plain UTF-8 session output buffer.

use std::borrow::Cow;

/// First code point of the escape block (`U+10FF00` stands for byte `0x00`).
const ESCAPE_BASE: u32 = 0x10_FF00;

pub(crate) fn is_escape(ch: char) -> bool {
    u32::from(ch) >= ESCAPE_BASE
}

/// Whether `text` holds an escaped byte.
fn has_escape(text: &str) -> bool {
    /// The first byte of every character from U+100000 on.
    const FIRST: u8 = 0xF4;
    text.as_bytes().contains(&FIRST) && text.chars().any(is_escape)
}

/// `text` up to its first zero byte, where macros, labels and most text files end.
#[must_use]
pub(crate) fn text_before_nul(text: &str) -> &str {
    text.split('\0').next().unwrap_or_default()
}

fn escape_byte(out: &mut String, byte: u8) {
    out.push(char::from_u32(ESCAPE_BASE + u32::from(byte)).expect("U+10FF00..=U+10FFFF"));
}

/// `bytes` as kernel text: valid UTF-8 outside the escape block is kept as is; every other
/// byte is escaped.
#[must_use]
pub fn bytes_to_text(bytes: &[u8]) -> Cow<'_, str> {
    if let Ok(text) = std::str::from_utf8(bytes)
        && !has_escape(text)
    {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(bytes.len());
    for chunk in bytes.utf8_chunks() {
        for ch in chunk.valid().chars() {
            if is_escape(ch) {
                let mut buf = [0u8; 4];
                for &b in ch.encode_utf8(&mut buf).as_bytes() {
                    escape_byte(&mut out, b);
                }
            } else {
                out.push(ch);
            }
        }
        for &b in chunk.invalid() {
            escape_byte(&mut out, b);
        }
    }
    Cow::Owned(out)
}

/// The exact bytes behind kernel text produced by [`bytes_to_text`] (plain text is its own
/// UTF-8 encoding).
#[must_use]
pub fn text_to_bytes(text: &str) -> Cow<'_, [u8]> {
    if !has_escape(text) {
        return Cow::Borrowed(text.as_bytes());
    }
    let mut out = Vec::with_capacity(text.len());
    for ch in text.chars() {
        if is_escape(ch) {
            // `is_escape` bounds the offset to `0..=255`.
            out.push((u32::from(ch) - ESCAPE_BASE) as u8);
        } else {
            let mut buf = [0u8; 4];
            out.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
        }
    }
    Cow::Owned(out)
}

/// Kernel text as display text: escaped bytes are decoded, and bytes that are not UTF-8 are
/// shown as U+FFFD.
#[must_use]
pub fn display_text(text: &str) -> Cow<'_, str> {
    match text_to_bytes(text) {
        Cow::Borrowed(_) => Cow::Borrowed(text),
        Cow::Owned(bytes) => Cow::Owned(String::from_utf8_lossy(&bytes).into_owned()),
    }
}

/// Kernel text that may carry escaped bytes as a string value: plain text stays
/// [`StataValue::Str`](crate::dataset::StataValue::Str), escaped bytes become
/// [`StataValue::StrBytes`](crate::dataset::StataValue::StrBytes) (or `Str` when they decode
/// to UTF-8).
#[must_use]
pub fn text_to_value(text: String) -> crate::dataset::StataValue {
    use crate::dataset::StataValue;
    match text_to_bytes(&text) {
        Cow::Borrowed(_) => StataValue::Str(text),
        Cow::Owned(bytes) => match String::from_utf8(bytes) {
            Ok(text) => StataValue::Str(text),
            Err(err) => StataValue::StrBytes(err.into_bytes()),
        },
    }
}

/// Truncate raw label bytes to at most `max_chars` Stata Unicode characters (each valid UTF-8
/// scalar value counts as 1, and each invalid UTF-8 byte counts as 1). Never splits a valid
/// multi-byte UTF-8 sequence.
#[must_use]
pub(crate) fn truncate_label_bytes(bytes: &[u8], max_chars: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len().min(max_chars.saturating_mul(4)));
    let mut count = 0usize;
    for chunk in bytes.utf8_chunks() {
        for ch in chunk.valid().chars() {
            if count >= max_chars {
                return out;
            }
            let mut buf = [0u8; 4];
            out.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
            count += 1;
        }
        for &b in chunk.invalid() {
            if count >= max_chars {
                return out;
            }
            out.push(b);
            count += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_every_byte_string() {
        let cases: [&[u8]; 6] = [
            b"plain",
            &[0xC3],
            &[0xC3, 0xA9, 0xFF],
            &[65, 200, 0, 66],
            "\u{10FF41}x".as_bytes(),
            &[0xF4, 0x8F, 0xBC],
        ];
        for bytes in cases {
            assert_eq!(&*text_to_bytes(&bytes_to_text(bytes)), bytes, "{bytes:?}");
        }
        for b in 0..=255u8 {
            assert_eq!(&*text_to_bytes(&bytes_to_text(&[b, b'a', b])), [b, b'a', b]);
        }
    }

    #[test]
    fn plain_text_is_borrowed_unchanged() {
        assert!(matches!(
            bytes_to_text("w\u{f6}rld".as_bytes()),
            Cow::Borrowed("w\u{f6}rld")
        ));
        assert!(matches!(text_to_bytes("abc"), Cow::Borrowed(b"abc")));
        assert_eq!(bytes_to_text(&[0xC3]).chars().count(), 1);
        // The last character before the escapes starts with the same byte.
        let last = "\u{10FEFF}";
        assert!(matches!(bytes_to_text(last.as_bytes()), Cow::Borrowed(text) if text == last));
        assert!(matches!(text_to_bytes(last), Cow::Borrowed(bytes) if bytes == last.as_bytes()));
    }

    #[test]
    fn genuine_escape_block_characters_survive_ingress() {
        use crate::dataset::StataValue;
        // A literal U+10FF41 entering through `bytes_to_text` is its own 4 UTF-8 bytes, never
        // the escape for "A" (0x41).
        let text = bytes_to_text("\u{10FF41}".as_bytes()).into_owned();
        assert_eq!(&*text_to_bytes(&text), "\u{10FF41}".as_bytes());
        assert_eq!(
            text_to_value(text.clone()),
            StataValue::Str("\u{10FF41}".to_string())
        );
        assert_eq!(display_text(&text), "\u{10FF41}");
        assert_eq!(display_text(&bytes_to_text(&[b'a', 0xC3])), "a\u{FFFD}");
        assert!(matches!(display_text("plain"), Cow::Borrowed("plain")));
    }

    #[test]
    fn text_values_decode_escaped_bytes() {
        use crate::dataset::StataValue;
        assert_eq!(
            text_to_value(bytes_to_text(&[0xC3]).into_owned()),
            StataValue::StrBytes(vec![0xC3])
        );
        assert_eq!(
            text_to_value("abc".to_string()),
            StataValue::Str("abc".to_string())
        );
    }
}
