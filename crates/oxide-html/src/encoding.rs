//! Turning response bytes into text.

use encoding_rs::{Encoding, UTF_8, UTF_16BE, UTF_16LE, WINDOWS_1252};

/// Decodes a document. In order of precedence: a byte-order mark, the charset
/// from the transport, a `<meta>` declaration, then UTF-8 if the bytes are
/// valid UTF-8 and windows-1252 otherwise.
///
/// Returns the text and the name of the encoding used.
pub fn decode(bytes: &[u8], transport_charset: Option<&str>) -> (String, &'static str) {
    let declared = transport_charset
        .and_then(|label| Encoding::for_label(label.as_bytes()))
        .or_else(|| prescan(bytes));
    let fallback = declared.unwrap_or_else(|| {
        if std::str::from_utf8(bytes).is_ok() {
            UTF_8
        } else {
            WINDOWS_1252
        }
    });
    // `decode` lets a byte-order mark override the fallback.
    let (text, used, _) = fallback.decode(bytes);
    (text.into_owned(), used.name())
}

/// Looks for `charset=` inside a `<meta>` tag near the start of the file.
fn prescan(bytes: &[u8]) -> Option<&'static Encoding> {
    let head = bytes[..bytes.len().min(1024)].to_ascii_lowercase();
    let mut from = 0;
    while let Some(at) = find(&head[from..], b"<meta") {
        let start = from + at + 5;
        let end = head[start..]
            .iter()
            .position(|&b| b == b'>')
            .map_or(head.len(), |n| start + n);
        if let Some(found) = find(&head[start..end], b"charset") {
            let rest = head[start + found + 7..end].trim_ascii_start();
            if let Some(rest) = rest.strip_prefix(b"=") {
                let rest = rest.trim_ascii_start();
                let rest = rest
                    .strip_prefix(b"\"")
                    .or_else(|| rest.strip_prefix(b"'"))
                    .unwrap_or(rest);
                let label: Vec<u8> = rest
                    .iter()
                    .copied()
                    .take_while(|&b| {
                        !matches!(b, b'"' | b'\'' | b';' | b'/') && !b.is_ascii_whitespace()
                    })
                    .collect();
                if let Some(encoding) = Encoding::for_label(&label) {
                    // A byte-oriented declaration cannot really be UTF-16.
                    let utf16 = encoding == UTF_16LE || encoding == UTF_16BE;
                    return Some(if utf16 { UTF_8 } else { encoding });
                }
            }
        }
        from = end;
    }
    None
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn precedence() {
        assert_eq!(decode(b"\xEF\xBB\xBFhi", Some("latin1")).0, "hi");
        assert_eq!(decode(b"caf\xE9", Some("iso-8859-1")).0, "caf\u{e9}");
        assert_eq!(decode("café".as_bytes(), None), ("café".into(), "UTF-8"));
        assert_eq!(decode(b"caf\xE9", None).1, "windows-1252");
        let meta = b"<meta charset=\"shift_jis\">\x82\xa0";
        assert!(decode(meta, None).0.ends_with('\u{3042}'));
        let http_equiv = b"<meta http-equiv=content-type content='text/html; charset=koi8-r'>";
        assert_eq!(decode(http_equiv, None).1, "KOI8-R");
    }
}
