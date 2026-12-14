//! HTML tokenizer.

use oxide_dom::Attribute;

use crate::entities::ENTITIES;

#[derive(Debug, PartialEq)]
pub(crate) enum Token {
    Doctype(String),
    Start {
        name: String,
        attributes: Vec<Attribute>,
        /// The tag ended `/>`, which counts only inside `<svg>`.
        self_closing: bool,
    },
    End(String),
    Text(String),
    Comment(String),
}

pub(crate) struct Tokenizer<'a> {
    input: &'a str,
    pos: usize,
    /// Set after a start tag whose content is not markup.
    raw: Option<(String, bool)>,
    /// Whether scripts will run, which makes `<noscript>` hold only text.
    scripting: bool,
}

/// Elements whose content is text up to the matching end tag. The flag says
/// whether character references are still decoded there.
fn raw_text(name: &str) -> Option<bool> {
    match name {
        "title" | "textarea" => Some(true),
        "script" | "style" | "xmp" | "iframe" | "noembed" | "noframes" => Some(false),
        _ => None,
    }
}

impl<'a> Tokenizer<'a> {
    pub(crate) fn new(input: &'a str) -> Self {
        Self {
            input,
            pos: 0,
            raw: None,
            scripting: false,
        }
    }

    pub(crate) fn with_scripting(mut self) -> Self {
        self.scripting = true;
        self
    }

    fn rest(&self) -> &'a str {
        &self.input[self.pos..]
    }

    fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }

    fn bump(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.pos += c.len_utf8();
        Some(c)
    }

    fn eat_while(&mut self, keep: impl Fn(char) -> bool) -> &'a str {
        let rest = self.rest();
        let end = rest.find(|c| !keep(c)).unwrap_or(rest.len());
        self.pos += end;
        &rest[..end]
    }

    fn skip_space(&mut self) {
        self.eat_while(is_space);
    }

    pub(crate) fn next_token(&mut self) -> Option<Token> {
        if let Some((name, decode)) = self.raw.take() {
            let text = self.raw_until_end_tag(&name, decode);
            if !text.is_empty() {
                return Some(Token::Text(text));
            }
        }
        loop {
            let rest = self.rest();
            if rest.is_empty() {
                return None;
            }
            if !starts_markup(rest) {
                return Some(Token::Text(self.text()));
            }
            // `</>` produces nothing, so go round again.
            if let Some(token) = self.markup() {
                return Some(token);
            }
        }
    }

    fn text(&mut self) -> String {
        let mut text = String::new();
        loop {
            text.push_str(self.eat_while(|c| c != '<' && c != '&'));
            match self.peek() {
                Some('&') => self.reference(&mut text, false),
                Some('<') if !starts_markup(self.rest()) => {
                    self.pos += 1;
                    text.push('<');
                }
                _ => return text,
            }
        }
    }

    fn raw_until_end_tag(&mut self, name: &str, decode: bool) -> String {
        let rest = self.rest();
        let bytes = rest.as_bytes();
        let mut end = rest.len();
        for (at, _) in rest.match_indices("</") {
            let after = at + 2 + name.len();
            let matches = bytes
                .get(at + 2..after)
                .is_some_and(|n| n.eq_ignore_ascii_case(name.as_bytes()));
            let delimited = bytes
                .get(after)
                .is_some_and(|&b| b == b'>' || b == b'/' || b.is_ascii_whitespace());
            if matches && delimited {
                end = at;
                break;
            }
        }
        let body = &rest[..end];
        self.pos += end;
        if !decode {
            return body.to_owned();
        }
        let mut inner = Tokenizer::new(body);
        let mut text = String::new();
        while !inner.rest().is_empty() {
            text.push_str(inner.eat_while(|c| c != '&'));
            if inner.peek() == Some('&') {
                inner.reference(&mut text, false);
            }
        }
        text
    }

    /// Called with `rest()` starting with a `<` that opens markup.
    fn markup(&mut self) -> Option<Token> {
        let rest = self.rest();
        if let Some(body) = rest.strip_prefix("<!--") {
            // `<!-->` and `<!--->` are complete, empty comments.
            for short in [">", "->"] {
                if body.starts_with(short) {
                    self.pos += 4 + short.len();
                    return Some(Token::Comment(String::new()));
                }
            }
            let (text, used) = match body.find("-->") {
                Some(end) => (&body[..end], 4 + end + 3),
                None => (body, rest.len()),
            };
            self.pos += used;
            return Some(Token::Comment(text.to_owned()));
        }
        if rest.len() >= 9 && rest.as_bytes()[..9].eq_ignore_ascii_case(b"<!doctype") {
            self.pos += 9;
            self.skip_space();
            let name = self.eat_while(|c| !is_space(c) && c != '>');
            let name = name.to_ascii_lowercase();
            self.skip_past('>');
            return Some(Token::Doctype(name));
        }
        if rest.starts_with("<!") || rest.starts_with("<?") {
            self.pos += 2;
            return Some(Token::Comment(self.skip_past('>').to_owned()));
        }
        if let Some(body) = rest.strip_prefix("</") {
            self.pos += 2;
            if !body.starts_with(|c: char| c.is_ascii_alphabetic()) {
                let skipped = self.skip_past('>');
                return (!skipped.is_empty()).then(|| Token::Comment(skipped.to_owned()));
            }
            let (name, ..) = self.tag()?;
            return Some(Token::End(name));
        }
        self.pos += 1;
        let (name, attributes, self_closing) = self.tag()?;
        self.raw = raw_text(&name)
            .or((self.scripting && name == "noscript").then_some(false))
            .map(|decode| (name.clone(), decode));
        Some(Token::Start {
            name,
            attributes,
            self_closing,
        })
    }

    /// Consumes through the next `end`, returning what came before it.
    fn skip_past(&mut self, end: char) -> &'a str {
        let body = self.eat_while(|c| c != end);
        self.bump();
        body
    }

    /// Reads a tag name and attributes through `>`. A tag cut off by the end of
    /// input is dropped.
    fn tag(&mut self) -> Option<(String, Vec<Attribute>, bool)> {
        let name = lower(self.eat_while(|c| !is_space(c) && c != '/' && c != '>'));
        let mut attributes: Vec<Attribute> = Vec::new();
        loop {
            self.skip_space();
            match self.peek()? {
                '>' => {
                    let self_closing = self.input[..self.pos].ends_with('/');
                    self.pos += 1;
                    return Some((name, attributes, self_closing));
                }
                // Self-closing syntax has no effect on HTML elements.
                '/' => self.pos += 1,
                first => {
                    let start = self.pos;
                    self.pos += first.len_utf8();
                    self.eat_while(|c| !is_space(c) && !matches!(c, '/' | '>' | '='));
                    let key = lower(&self.input[start..self.pos]);
                    self.skip_space();
                    let mut value = String::new();
                    if self.peek() == Some('=') {
                        self.pos += 1;
                        self.skip_space();
                        value = self.attribute_value()?;
                    }
                    // The cap keeps the duplicate check from going quadratic
                    // on hostile input.
                    if attributes.len() < 512 && !attributes.iter().any(|a| a.name == key) {
                        attributes.push(Attribute { name: key, value });
                    }
                }
            }
        }
    }

    fn attribute_value(&mut self) -> Option<String> {
        let quote = match self.peek()? {
            c @ ('"' | '\'') => {
                self.pos += 1;
                Some(c)
            }
            _ => None,
        };
        let ends = |c: char| match quote {
            Some(q) => c == q,
            None => is_space(c) || c == '>',
        };
        let mut value = String::new();
        loop {
            value.push_str(self.eat_while(|c| c != '&' && !ends(c)));
            match self.peek()? {
                '&' => self.reference(&mut value, true),
                _ => {
                    if quote.is_some() {
                        self.pos += 1;
                    }
                    return Some(value);
                }
            }
        }
    }

    /// Decodes the character reference at `&`, or emits the `&` unchanged.
    fn reference(&mut self, out: &mut String, in_attribute: bool) {
        self.pos += 1;
        let rest = self.rest();
        if let Some(number) = rest.strip_prefix('#') {
            let (radix, digits, prefix) = match number.strip_prefix(['x', 'X']) {
                Some(hex) => (16, hex, 2),
                None => (10, number, 1),
            };
            let len = digits
                .find(|c: char| !c.is_digit(radix))
                .unwrap_or(digits.len());
            if len == 0 {
                out.push('&');
                return;
            }
            // Saturate so that absurdly long numbers stay out of range.
            let code = digits[..len].chars().fold(0u32, |n, c| {
                n.saturating_mul(radix)
                    .saturating_add(c.to_digit(radix).unwrap_or(0))
            });
            self.pos += prefix + len;
            if self.peek() == Some(';') {
                self.pos += 1;
            }
            out.push(numeric(code));
            return;
        }

        let run = rest
            .find(|c: char| !c.is_ascii_alphanumeric())
            .unwrap_or(rest.len());
        // Longest match: the whole name with its semicolon, else the longest
        // prefix that the standard allows without one.
        let longest = if rest[run..].starts_with(';') {
            run + 1
        } else {
            run
        };
        for len in (2..=longest.min(33)).rev() {
            let Ok(index) = ENTITIES.binary_search_by_key(&&rest[..len], |e| e.0) else {
                continue;
            };
            let (name, value) = ENTITIES[index];
            let legacy = !name.ends_with(';');
            let next = rest[len..].chars().next();
            if legacy && in_attribute && next.is_some_and(|c| c == '=' || c.is_ascii_alphanumeric())
            {
                break;
            }
            self.pos += len;
            out.push_str(value);
            return;
        }
        out.push('&');
    }
}

fn starts_markup(rest: &str) -> bool {
    let mut chars = rest.chars();
    if chars.next() != Some('<') {
        return false;
    }
    match chars.next() {
        Some('!' | '?') => true,
        Some('/') => chars.next().is_some(),
        Some(c) => c.is_ascii_alphabetic(),
        None => false,
    }
}

fn is_space(c: char) -> bool {
    matches!(c, ' ' | '\n' | '\t' | '\r' | '\x0C')
}

fn lower(name: &str) -> String {
    name.to_ascii_lowercase()
}

/// The character a numeric reference stands for, with the standard's fix-ups.
fn numeric(code: u32) -> char {
    // References in the C1 range mean their windows-1252 characters.
    const C1: [u32; 32] = [
        0x20AC, 0x81, 0x201A, 0x0192, 0x201E, 0x2026, 0x2020, 0x2021, 0x02C6, 0x2030, 0x0160,
        0x2039, 0x0152, 0x8D, 0x017D, 0x8F, 0x90, 0x2018, 0x2019, 0x201C, 0x201D, 0x2022, 0x2013,
        0x2014, 0x02DC, 0x2122, 0x0161, 0x203A, 0x0153, 0x9D, 0x017E, 0x0178,
    ];
    let code = match code {
        0 => 0xFFFD,
        0x80..=0x9F => C1[(code - 0x80) as usize],
        _ => code,
    };
    char::from_u32(code).unwrap_or('\u{FFFD}')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tokens(input: &str) -> Vec<Token> {
        let mut tokenizer = Tokenizer::new(input);
        std::iter::from_fn(|| tokenizer.next_token()).collect()
    }

    fn text(input: &str) -> String {
        match tokens(input).as_slice() {
            [Token::Text(t)] => t.clone(),
            other => panic!("expected one text token, got {other:?}"),
        }
    }

    fn start(name: &str, attributes: &[(&str, &str)]) -> Token {
        Token::Start {
            name: name.into(),
            attributes: attributes
                .iter()
                .map(|&(name, value)| Attribute {
                    name: name.into(),
                    value: value.into(),
                })
                .collect(),
            self_closing: false,
        }
    }

    #[test]
    fn entity_table_is_sorted() {
        assert!(ENTITIES.windows(2).all(|w| w[0].0 < w[1].0));
    }

    #[test]
    fn character_references() {
        assert_eq!(text("a &amp; b &lt;c&gt; &eacute;"), "a & b <c> é");
        assert_eq!(
            text("&#65;&#x42;&#x80;&#0;&#99999999999;"),
            "AB€\u{FFFD}\u{FFFD}"
        );
        assert_eq!(text("&notin; &notit; &amp"), "∉ ¬it; &");
        assert_eq!(text("AT&T &bogus; & &# &"), "AT&T &bogus; & &# &");
    }

    #[test]
    fn attributes() {
        assert_eq!(
            tokens(r#"<A HREF="?a=1&copy=2" data-x='&amp;' checked b = c class=x class=y>"#),
            [start(
                "a",
                &[
                    ("href", "?a=1&copy=2"),
                    ("data-x", "&"),
                    ("checked", ""),
                    ("b", "c"),
                    ("class", "x"),
                ]
            )]
        );
    }

    #[test]
    fn comments_doctypes_and_stray_angles() {
        assert_eq!(
            tokens("<!DOCTYPE HTML><!--a--b--><!--></>1 < 2</ x>"),
            [
                Token::Doctype("html".into()),
                Token::Comment("a--b".into()),
                Token::Comment(String::new()),
                Token::Text("1 < 2".into()),
                Token::Comment(" x".into()),
            ]
        );
    }

    #[test]
    fn raw_text_ignores_markup_until_its_end_tag() {
        assert_eq!(
            tokens("<script>if (a</b) '</scripts>'</SCRIPT ><title>a &amp; <b></title>"),
            [
                start("script", &[]),
                Token::Text("if (a</b) '</scripts>'".into()),
                Token::End("script".into()),
                start("title", &[]),
                Token::Text("a & <b>".into()),
                Token::End("title".into()),
            ]
        );
    }

    #[test]
    fn truncated_input_does_not_panic() {
        for input in [
            "<",
            "</",
            "<a",
            "<a href=",
            "<a href=\"x",
            "<!",
            "<!--x",
            "&",
            "<style>x",
        ] {
            tokens(input);
        }
    }
}
