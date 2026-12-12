//! CSS tokenizer, following CSS Syntax Level 3 closely enough for real sheets.

#[derive(Debug, Clone, PartialEq)]
pub enum Token {
    Ident(String),
    /// A function name; the `(` is part of this token.
    Function(String),
    AtKeyword(String),
    Hash(String),
    String(String),
    Url(String),
    Number(f32),
    Percentage(f32),
    Dimension(f32, String),
    Whitespace,
    Colon,
    Semicolon,
    Comma,
    LeftBrace,
    RightBrace,
    LeftParen,
    RightParen,
    LeftBracket,
    RightBracket,
    Delim(char),
    BadString,
}

pub fn tokenize(input: &str) -> Vec<Token> {
    let mut scanner = Scanner { input, pos: 0 };
    let mut tokens = Vec::new();
    while let Some(c) = scanner.peek(0) {
        if scanner.rest().starts_with("/*") {
            scanner.pos += 2;
            scanner.pos += scanner
                .rest()
                .find("*/")
                .map_or(scanner.rest().len(), |end| end + 2);
            continue;
        }
        tokens.push(scanner.token(c));
    }
    tokens
}

struct Scanner<'a> {
    input: &'a str,
    pos: usize,
}

fn is_name_start(c: char) -> bool {
    c.is_alphabetic() || c == '_' || !c.is_ascii()
}

fn is_name(c: char) -> bool {
    is_name_start(c) || c.is_ascii_digit() || c == '-'
}

fn is_space(c: char) -> bool {
    matches!(c, ' ' | '\n' | '\t' | '\r' | '\x0C')
}

impl<'a> Scanner<'a> {
    fn rest(&self) -> &'a str {
        &self.input[self.pos..]
    }

    fn peek(&self, ahead: usize) -> Option<char> {
        self.rest().chars().nth(ahead)
    }

    fn bump(&mut self) -> Option<char> {
        let c = self.peek(0)?;
        self.pos += c.len_utf8();
        Some(c)
    }

    fn eat_while(&mut self, keep: impl Fn(char) -> bool) -> &'a str {
        let rest = self.rest();
        let end = rest.find(|c| !keep(c)).unwrap_or(rest.len());
        self.pos += end;
        &rest[..end]
    }

    fn starts_escape(&self, at: usize) -> bool {
        self.peek(at) == Some('\\') && self.peek(at + 1).is_some_and(|c| c != '\n')
    }

    fn starts_ident(&self) -> bool {
        match self.peek(0) {
            Some('-') => {
                self.peek(1).is_some_and(|c| is_name_start(c) || c == '-') || self.starts_escape(1)
            }
            Some('\\') => self.starts_escape(0),
            Some(c) => is_name_start(c),
            None => false,
        }
    }

    fn starts_number(&self) -> bool {
        let digit = |at| self.peek(at).is_some_and(|c| c.is_ascii_digit());
        match self.peek(0) {
            Some('+' | '-') => digit(1) || (self.peek(1) == Some('.') && digit(2)),
            Some('.') => digit(1),
            Some(c) => c.is_ascii_digit(),
            None => false,
        }
    }

    /// Reads the character named by the escape after a backslash.
    fn escape(&mut self) -> char {
        let hex: String = self
            .rest()
            .chars()
            .take(6)
            .take_while(char::is_ascii_hexdigit)
            .collect();
        if hex.is_empty() {
            return self.bump().unwrap_or('\u{FFFD}');
        }
        self.pos += hex.len();
        if self.peek(0).is_some_and(is_space) {
            self.bump();
        }
        u32::from_str_radix(&hex, 16)
            .ok()
            .filter(|&n| n != 0)
            .and_then(char::from_u32)
            .unwrap_or('\u{FFFD}')
    }

    fn name(&mut self) -> String {
        let mut name = String::new();
        loop {
            name.push_str(self.eat_while(is_name));
            if !self.starts_escape(0) {
                return name;
            }
            self.bump();
            name.push(self.escape());
        }
    }

    fn string(&mut self, quote: char) -> Token {
        let mut text = String::new();
        loop {
            match self.peek(0) {
                None => return Token::String(text),
                Some('\n') => return Token::BadString,
                Some(c) if c == quote => {
                    self.bump();
                    return Token::String(text);
                }
                Some('\\') => {
                    self.bump();
                    match self.peek(0) {
                        Some('\n') => {
                            self.bump();
                        }
                        Some(_) => text.push(self.escape()),
                        None => {}
                    }
                }
                Some(c) => {
                    self.bump();
                    text.push(c);
                }
            }
        }
    }

    fn numeric(&mut self) -> Token {
        let start = self.pos;
        if matches!(self.peek(0), Some('+' | '-')) {
            self.bump();
        }
        self.eat_while(|c| c.is_ascii_digit());
        if self.peek(0) == Some('.') && self.peek(1).is_some_and(|c| c.is_ascii_digit()) {
            self.bump();
            self.eat_while(|c| c.is_ascii_digit());
        }
        if matches!(self.peek(0), Some('e' | 'E')) {
            let signed = matches!(self.peek(1), Some('+' | '-'));
            if self
                .peek(1 + usize::from(signed))
                .is_some_and(|c| c.is_ascii_digit())
            {
                self.pos += 1 + usize::from(signed);
                self.eat_while(|c| c.is_ascii_digit());
            }
        }
        // Keep absurd values finite so arithmetic stays well behaved.
        let value = self.input[start..self.pos]
            .parse::<f32>()
            .unwrap_or(0.0)
            .clamp(-1e9, 1e9);
        if self.peek(0) == Some('%') {
            self.bump();
            Token::Percentage(value)
        } else if self.starts_ident() {
            Token::Dimension(value, self.name().to_ascii_lowercase())
        } else {
            Token::Number(value)
        }
    }

    fn ident_like(&mut self) -> Token {
        let name = self.name();
        if self.peek(0) != Some('(') {
            return Token::Ident(name);
        }
        self.bump();
        if !name.eq_ignore_ascii_case("url") {
            return Token::Function(name.to_ascii_lowercase());
        }
        // An unquoted URL is one token; a quoted one is an ordinary function.
        let after_space = self.rest().trim_start_matches(is_space);
        if after_space.starts_with(['"', '\'']) {
            return Token::Function("url".to_owned());
        }
        self.eat_while(is_space);
        let mut url = String::new();
        loop {
            match self.bump() {
                None | Some(')') => break,
                Some('\\') => url.push(self.escape()),
                Some(c) => url.push(c),
            }
        }
        Token::Url(url.trim_end_matches(is_space).to_owned())
    }

    fn token(&mut self, c: char) -> Token {
        if is_space(c) {
            self.eat_while(is_space);
            return Token::Whitespace;
        }
        if self.starts_number() {
            return self.numeric();
        }
        if self.rest().starts_with("-->") {
            self.pos += 3;
            return Token::Whitespace;
        }
        if self.rest().starts_with("<!--") {
            self.pos += 4;
            return Token::Whitespace;
        }
        if self.starts_ident() {
            return self.ident_like();
        }
        self.bump();
        match c {
            '"' | '\'' => self.string(c),
            '#' if self.peek(0).is_some_and(is_name) || self.starts_escape(0) => {
                Token::Hash(self.name())
            }
            '@' if self.starts_ident() => Token::AtKeyword(self.name().to_ascii_lowercase()),
            ':' => Token::Colon,
            ';' => Token::Semicolon,
            ',' => Token::Comma,
            '{' => Token::LeftBrace,
            '}' => Token::RightBrace,
            '(' => Token::LeftParen,
            ')' => Token::RightParen,
            '[' => Token::LeftBracket,
            ']' => Token::RightBracket,
            _ => Token::Delim(c),
        }
    }
}
