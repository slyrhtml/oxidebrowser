//! `<meta http-equiv="refresh">`, for the redirects it is used as.

use oxide_dom::Document;
use url::Url;

/// Where a document asks to be taken without any delay, if it does. A delayed
/// refresh is not honoured: there is no timer to do it with yet.
pub(crate) fn target(document: &Document, base: &Url) -> Option<Url> {
    document.elements_by_tag("meta").find_map(|meta| {
        // What is in a template is not part of the page.
        let inert = document
            .ancestors(meta)
            .any(|n| document.tag(n) == Some("template"));
        let element = document.element(meta)?;
        let refreshes = element
            .attr("http-equiv")
            .is_some_and(|v| v.trim().eq_ignore_ascii_case("refresh"));
        if inert || !refreshes {
            return None;
        }
        base.join(address(element.attr("content")?)?).ok()
    })
}

/// The address in a `content` value such as `0; url='next.html'`, if the delay
/// is zero.
fn address(content: &str) -> Option<&str> {
    let content = content.trim_ascii_start();
    let rest = content.trim_start_matches('0');
    // Zero, possibly with a fraction, which is ignored.
    if rest.len() == content.len() {
        return None;
    }
    let rest = match rest.strip_prefix('.') {
        Some(fraction) => fraction.trim_start_matches(|c: char| c.is_ascii_digit()),
        None => rest,
    };
    if !rest.starts_with(|c: char| c.is_ascii_whitespace() || c == ';' || c == ',') {
        return None;
    }
    let mut rest =
        rest.trim_start_matches(|c: char| c.is_ascii_whitespace() || c == ';' || c == ',');
    if rest
        .get(..3)
        .is_some_and(|word| word.eq_ignore_ascii_case("url"))
        && let Some(value) = rest[3..].trim_ascii_start().strip_prefix('=')
    {
        rest = value.trim_ascii_start();
    }
    let rest = match rest.chars().next() {
        Some(quote @ ('"' | '\'')) => rest[1..].split(quote).next().unwrap_or(""),
        _ => rest.trim_ascii_end(),
    };
    (!rest.is_empty()).then_some(rest)
}

#[cfg(test)]
mod tests {
    use super::address;

    #[test]
    fn only_an_immediate_refresh_names_an_address() {
        for content in [
            "0; url=next.html",
            "0;URL='next.html'",
            " 0 , url = \"next.html\" ",
            "0.5;next.html",
            "00 next.html",
        ] {
            assert_eq!(address(content), Some("next.html"), "{content}");
        }
        for content in [
            "",
            "0",
            "0;",
            "0;url=",
            "5; url=next.html",
            "10;url=next.html",
            "05;url=x",
            "url=next.html",
            "0url=next.html",
        ] {
            assert_eq!(address(content), None, "{content}");
        }
        assert_eq!(address("0;urls.html"), Some("urls.html"));
    }
}
