//! Source text into tokens, one at a time as the parser asks.

use crate::{Name, SyntaxError, Text};

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Token {
    /// An identifier or a reserved word.
    Name(Name),
    Number(f64),
    String(Text),
    Template(Box<Piece>),
    Punct(&'static str),
    End,
}

/// The text of a template up to `${` or its end.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Piece {
    /// What the text stands for, unless it holds an escape that is not one.
    /// Only a tagged template may.
    pub cooked: Result<Text, SyntaxError>,
    /// The text as written.
    pub raw: Text,
    /// Whether the template ends here.
    pub last: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct Spanned {
    pub token: Token,
    pub line: u32,
    /// Where it starts, in bytes.
    pub at: usize,
    /// Whether a line ended between this token and the one before, which can
    /// end a statement.
    pub newline_before: bool,
}

/// Longest first, so that the first that fits is the right one.
const PUNCTUATORS: &[&str] = &[
    ">>>=", "...", "===", "!==", ">>>", "<<=", ">>=", "**=", "&&=", "||=", "??=", "=>", "==", "!=",
    "<=", ">=", "&&", "||", "??", "?.", "++", "--", "<<", ">>", "+=", "-=", "*=", "/=", "%=", "&=",
    "|=", "^=", "**", "{", "}", "(", ")", "[", "]", ";", ",", "<", ">", "+", "-", "*", "/", "%",
    "&", "|", "^", "!", "~", "?", ":", "=", ".", "#", "@",
];

fn is_line_end(c: char) -> bool {
    matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}')
}

fn starts_name(c: char) -> bool {
    c == '$' || c == '_' || c.is_alphabetic()
}

fn continues_name(c: char) -> bool {
    starts_name(c) || c.is_numeric() || matches!(c, '\u{200C}' | '\u{200D}')
}

#[derive(Clone)]
pub(crate) struct Lexer<'a> {
    source: &'a str,
    pos: usize,
    line: u32,
}

impl<'a> Lexer<'a> {
    pub fn new(source: &'a str) -> Self {
        Self {
            source,
            pos: 0,
            line: 1,
        }
    }

    fn rest(&self) -> &'a str {
        &self.source[self.pos..]
    }

    fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }

    fn bump(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.pos += c.len_utf8();
        // `\r\n` is one line end.
        if is_line_end(c) && !(c == '\r' && self.peek() == Some('\n')) {
            self.line += 1;
        }
        Some(c)
    }

    fn eat(&mut self, c: char) -> bool {
        let found = self.peek() == Some(c);
        if found {
            self.bump();
        }
        found
    }

    /// An error at byte `at` of the source.
    pub fn error(&self, at: usize, message: impl Into<String>, unsupported: bool) -> SyntaxError {
        let before = &self.source[..at.min(self.source.len())];
        let lines = before.replace("\r\n", "\n");
        let line = lines.chars().filter(|&c| is_line_end(c)).count();
        let start = lines.rsplit(is_line_end).next().unwrap_or_default();
        SyntaxError {
            message: message.into(),
            line: u32::try_from(line + 1).unwrap_or(u32::MAX),
            column: u32::try_from(start.chars().count() + 1).unwrap_or(u32::MAX),
            unsupported,
        }
    }

    fn invalid(&self, message: &str) -> SyntaxError {
        self.error(self.pos, message, false)
    }

    /// Passes over space and comments, saying whether a line ended.
    fn skip(&mut self) -> Result<bool, SyntaxError> {
        let first_line = self.line;
        // `-->` starts a comment only at the start of a line.
        let start = self.pos == 0;
        loop {
            let rest = self.rest();
            if rest.starts_with("//")
                || rest.starts_with("<!--")
                || (rest.starts_with("-->") && (start || self.line != first_line))
            {
                while self.peek().is_some_and(|c| !is_line_end(c)) {
                    self.bump();
                }
            } else if rest.starts_with("/*") {
                let at = self.pos;
                self.pos += 2;
                while !self.rest().starts_with("*/") {
                    if self.bump().is_none() {
                        return Err(self.error(at, "unterminated comment", false));
                    }
                }
                self.pos += 2;
            } else if self
                .peek()
                .is_some_and(|c| c.is_whitespace() || c == '\u{FEFF}')
            {
                self.bump();
            } else {
                return Ok(self.line != first_line);
            }
        }
    }

    pub fn next(&mut self) -> Result<Spanned, SyntaxError> {
        let newline_before = self.skip()?;
        let (at, line) = (self.pos, self.line);
        let token = self.token()?;
        Ok(Spanned {
            token,
            line,
            at,
            newline_before,
        })
    }

    fn token(&mut self) -> Result<Token, SyntaxError> {
        let Some(c) = self.peek() else {
            return Ok(Token::End);
        };
        let digit_after_dot =
            c == '.' && self.rest()[1..].starts_with(|c: char| c.is_ascii_digit());
        if c.is_ascii_digit() || digit_after_dot {
            return self.number();
        }
        if starts_name(c) {
            let start = self.pos;
            while self.peek().is_some_and(continues_name) {
                self.bump();
            }
            return Ok(Token::Name(self.source[start..self.pos].into()));
        }
        match c {
            '"' | '\'' => {
                self.bump();
                self.string(c)
            }
            '`' => {
                self.bump();
                self.template_piece()
            }
            '\\' => Err(self.error(self.pos, "escapes in names are not supported yet", true)),
            _ => {
                let rest = self.rest();
                // `?.5` is a conditional and a number, not an optional chain.
                let punct = PUNCTUATORS.iter().find(|p| {
                    rest.starts_with(**p)
                        && !(**p == "?." && rest[2..].starts_with(|c: char| c.is_ascii_digit()))
                });
                let punct = punct.ok_or_else(|| self.invalid("unexpected character"))?;
                self.pos += punct.len();
                Ok(Token::Punct(punct))
            }
        }
    }

    fn digits(&mut self, radix: u32) -> String {
        let mut digits = String::new();
        while let Some(c) = self.peek() {
            if c.is_digit(radix) {
                digits.push(c);
            } else if c != '_' || digits.is_empty() {
                break;
            }
            self.bump();
        }
        digits
    }

    fn number(&mut self) -> Result<Token, SyntaxError> {
        let radix = match self.rest().get(..2) {
            Some("0x" | "0X") => Some(16),
            Some("0o" | "0O") => Some(8),
            Some("0b" | "0B") => Some(2),
            _ => None,
        };
        let value = if let Some(radix) = radix {
            self.pos += 2;
            let digits = self.digits(radix);
            if digits.is_empty() {
                return Err(self.invalid("a number is missing its digits"));
            }
            digits.chars().fold(0.0, |value, c| {
                value * f64::from(radix) + f64::from(c.to_digit(radix).unwrap_or(0))
            })
        } else {
            if self.rest().starts_with('0')
                && self.rest()[1..].starts_with(|c: char| c.is_ascii_digit())
            {
                return Err(self.error(self.pos, "old-style octal is not supported", true));
            }
            let mut text = self.digits(10);
            if self.eat('.') {
                text.push('.');
                text += &self.digits(10);
            }
            if self.peek().is_some_and(|c| c == 'e' || c == 'E') {
                self.bump();
                text.push('e');
                if let Some(sign @ ('+' | '-')) = self.peek() {
                    self.bump();
                    text.push(sign);
                }
                let exponent = self.digits(10);
                if exponent.is_empty() {
                    return Err(self.invalid("an exponent is missing its digits"));
                }
                text += &exponent;
            }
            text.parse()
                .map_err(|_| self.invalid("a number cannot be read"))?
        };
        if self.peek() == Some('n') {
            return Err(self.error(self.pos, "BigInt is not supported yet", true));
        }
        if self.peek().is_some_and(continues_name) {
            return Err(self.invalid("a number runs into a name"));
        }
        Ok(Token::Number(value))
    }

    fn hex(&mut self, length: usize) -> Result<u32, SyntaxError> {
        let digits = self.rest().get(..length);
        let value = digits
            .filter(|d| d.chars().all(|c| c.is_ascii_hexdigit()))
            .and_then(|d| u32::from_str_radix(d, 16).ok())
            .ok_or_else(|| self.invalid("a bad escape"))?;
        self.pos += length;
        Ok(value)
    }

    /// What follows a backslash in a string or template.
    fn escape(&mut self, out: &mut Vec<u16>) -> Result<(), SyntaxError> {
        let Some(c) = self.bump() else {
            return Err(self.invalid("unterminated string"));
        };
        let unit = match c {
            'n' => 0x0A,
            't' => 0x09,
            'r' => 0x0D,
            'b' => 0x08,
            'f' => 0x0C,
            'v' => 0x0B,
            '0' if !self.peek().is_some_and(|c| c.is_ascii_digit()) => 0,
            '0'..='9' => {
                return Err(self.error(self.pos, "octal escapes are not supported", true));
            }
            'x' => self.hex(2)? as u16,
            'u' if self.eat('{') => {
                let end = self.rest().find('}').filter(|&end| (1..=6).contains(&end));
                let value = self.hex(end.ok_or_else(|| self.invalid("a bad escape"))?)?;
                self.pos += 1;
                if let Some(c) = char::from_u32(value) {
                    out.extend(c.encode_utf16(&mut [0; 2]).iter());
                } else if let Ok(half) = u16::try_from(value) {
                    out.push(half);
                } else {
                    return Err(self.invalid("an escape names no character"));
                }
                return Ok(());
            }
            'u' => self.hex(4)? as u16,
            // A backslash at the end of a line joins it to the next.
            '\r' => {
                self.eat('\n');
                return Ok(());
            }
            c if is_line_end(c) => return Ok(()),
            c => {
                out.extend(c.encode_utf16(&mut [0; 2]).iter());
                return Ok(());
            }
        };
        out.push(unit);
        Ok(())
    }

    fn string(&mut self, quote: char) -> Result<Token, SyntaxError> {
        let mut text = Vec::new();
        loop {
            match self.bump() {
                Some(c) if c == quote => return Ok(Token::String(text.into())),
                Some('\\') => self.escape(&mut text)?,
                None | Some('\n' | '\r') => return Err(self.invalid("unterminated string")),
                Some(c) => text.extend(c.encode_utf16(&mut [0; 2]).iter()),
            }
        }
    }

    /// Reads again, as a regular expression, from the `/` at byte `at`. Only
    /// the parser knows whether a `/` divides or opens one. Gives the pattern
    /// and the flags.
    pub fn regexp(&mut self, at: usize) -> Result<(&'a str, &'a str), SyntaxError> {
        self.pos = at + 1;
        let mut in_class = false;
        loop {
            match self.bump() {
                Some('/') if !in_class => break,
                Some('[') => in_class = true,
                Some(']') => in_class = false,
                Some('\\') if !self.peek().is_some_and(is_line_end) => {
                    self.bump();
                }
                Some(c) if !is_line_end(c) && c != '\\' => {}
                _ => return Err(self.error(at, "unterminated regular expression", false)),
            }
        }
        let pattern = &self.source[at + 1..self.pos - 1];
        let start = self.pos;
        while self.peek().is_some_and(continues_name) {
            self.bump();
        }
        let flags = &self.source[start..self.pos];
        let known = |(i, c): (usize, char)| "dgimsuvy".contains(c) && !flags[..i].contains(c);
        if !flags.char_indices().all(known) {
            return Err(self.error(start, "bad regular expression flags", false));
        }
        Ok((pattern, flags))
    }

    /// Reads template text, from after the backtick or the `}` of a value.
    pub fn template_piece(&mut self) -> Result<Token, SyntaxError> {
        // Found first, so that a bad escape does not hide where it ends.
        let start = self.pos;
        let (end, last) = loop {
            if self.rest().starts_with("${") {
                self.pos += 2;
                break (self.pos - 2, false);
            }
            match self.bump() {
                Some('`') => break (self.pos - 1, true),
                Some('\\') => {
                    self.bump();
                }
                Some(_) => {}
                None => return Err(self.invalid("unterminated template")),
            }
        };
        // Line ends in a template are all newlines.
        let raw = self.source[start..end]
            .replace("\r\n", "\n")
            .replace('\r', "\n");
        let after = (self.pos, self.line);
        self.pos = start;
        let cooked = self.cook(end);
        (self.pos, self.line) = after;
        Ok(Token::Template(Box::new(Piece {
            cooked,
            raw: raw.encode_utf16().collect::<Vec<_>>().into(),
            last,
        })))
    }

    /// What template text up to byte `end` stands for.
    fn cook(&mut self, end: usize) -> Result<Text, SyntaxError> {
        let mut text = Vec::new();
        while self.pos < end {
            match self.bump() {
                Some('\\') => self.escape(&mut text)?,
                Some('\r') => {
                    self.eat('\n');
                    text.push(0x0A);
                }
                Some(c) => text.extend(c.encode_utf16(&mut [0; 2]).iter()),
                None => break,
            }
        }
        Ok(text.into())
    }
}
