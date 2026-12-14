//! Reads a pattern into a tree, with the leniencies web pages rely on in
//! patterns without the `u` flag.

use super::Flags;

/// Deepest nesting of groups, so that reading and compiling cannot exhaust the
/// stack.
const MAX_DEPTH: usize = 200;

/// Most capturing groups in one pattern.
const MAX_GROUPS: usize = 1000;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Set {
    Digit,
    Space,
    Word,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum ClassItem {
    Range(u32, u32),
    /// `\d` and the like, or with `true` their opposites.
    Set(Set, bool),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Class {
    pub negated: bool,
    pub items: Vec<ClassItem>,
}

#[derive(Debug)]
pub(super) enum Node {
    Char(u32),
    /// `.`
    Any,
    Class(Class),
    Concat(Vec<Node>),
    Alternatives(Vec<Node>),
    /// A capturing group, by its number from 1.
    Capture(usize, Box<Node>),
    Start,
    End,
    /// `\b`, or with `true` `\B`.
    Boundary(bool),
    Look {
        behind: bool,
        negated: bool,
        node: Box<Node>,
    },
    Repeat {
        node: Box<Node>,
        min: u32,
        /// `u32::MAX` for no limit.
        max: u32,
        greedy: bool,
        /// The capturing groups inside, which each round starts without.
        groups: (usize, usize),
    },
    BackRef(usize),
    /// `\k<name>`, until every name is known.
    NamedRef(String),
}

pub(super) struct Pattern {
    pub node: Node,
    /// The name of each capturing group, in order.
    pub names: Vec<Option<String>>,
}

struct Parser<'a> {
    /// Code points with the `u` flag, code units without.
    chars: &'a [u32],
    at: usize,
    unicode: bool,
    /// How many capturing groups the whole pattern has.
    total: usize,
    /// Whether any is named, which makes `\k` mean something.
    named: bool,
    names: Vec<Option<String>>,
    depth: usize,
}

type Parsed<T> = Result<T, String>;

fn is(c: Option<u32>, wanted: char) -> bool {
    c == Some(u32::from(wanted))
}

fn ascii(c: u32) -> char {
    char::from_u32(c).filter(char::is_ascii).unwrap_or('\0')
}

/// Counts the capturing groups, so that `\2` can be told from an octal escape
/// before the second group has been read.
fn survey(chars: &[u32]) -> (usize, bool) {
    let (mut total, mut named) = (0, false);
    let (mut at, mut in_class) = (0, false);
    while at < chars.len() {
        match ascii(chars[at]) {
            '\\' => at += 1,
            '[' => in_class = true,
            ']' => in_class = false,
            '(' if !in_class => {
                let next = |k: usize| chars.get(at + k).map_or('\0', |&c| ascii(c));
                if next(1) != '?' {
                    total += 1;
                } else if next(2) == '<' && !matches!(next(3), '=' | '!') {
                    total += 1;
                    named = true;
                }
            }
            _ => {}
        }
        at += 1;
    }
    (total, named)
}

pub(super) fn parse(source: &[u16], flags: Flags) -> Parsed<Pattern> {
    let chars: Vec<u32> = if flags.unicode {
        char::decode_utf16(source.iter().copied())
            .map(|c| c.map_or_else(|lone| u32::from(lone.unpaired_surrogate()), u32::from))
            .collect()
    } else {
        source.iter().map(|&u| u32::from(u)).collect()
    };
    let (total, named) = survey(&chars);
    if total > MAX_GROUPS {
        return Err("too many groups".to_owned());
    }
    let mut parser = Parser {
        chars: &chars,
        at: 0,
        unicode: flags.unicode,
        total,
        named,
        names: Vec::new(),
        depth: 0,
    };
    let node = parser.alternatives()?;
    if parser.at < chars.len() {
        return Err("unmatched `)`".to_owned());
    }
    Ok(Pattern {
        node,
        names: parser.names,
    })
}

impl Parser<'_> {
    fn peek(&self) -> Option<u32> {
        self.chars.get(self.at).copied()
    }

    fn peek_at(&self, ahead: usize) -> Option<u32> {
        self.chars.get(self.at + ahead).copied()
    }

    fn bump(&mut self) -> Option<u32> {
        let c = self.peek()?;
        self.at += 1;
        Some(c)
    }

    fn eat(&mut self, wanted: char) -> bool {
        let found = is(self.peek(), wanted);
        self.at += usize::from(found);
        found
    }

    fn alternatives(&mut self) -> Parsed<Node> {
        let mut alternatives = vec![self.concat()?];
        while self.eat('|') {
            alternatives.push(self.concat()?);
        }
        Ok(match alternatives.len() {
            1 => alternatives.remove(0),
            _ => Node::Alternatives(alternatives),
        })
    }

    fn concat(&mut self) -> Parsed<Node> {
        let mut terms = Vec::new();
        while let Some(c) = self.peek()
            && !matches!(ascii(c), '|' | ')')
        {
            let before = self.names.len();
            let (node, repeats) = self.atom()?;
            terms.push(self.quantified(node, repeats, before)?);
        }
        // Left unwrapped, a repeated single character is recognised as one.
        Ok(match terms.len() {
            1 => terms.remove(0),
            _ => Node::Concat(terms),
        })
    }

    /// One thing to match, and whether a quantifier may follow it.
    fn atom(&mut self) -> Parsed<(Node, bool)> {
        let c = self.bump().ok_or("unexpected end")?;
        Ok(match ascii(c) {
            '^' => (Node::Start, false),
            '$' => (Node::End, false),
            '.' => (Node::Any, true),
            '[' => (Node::Class(self.class()?), true),
            '(' => self.group()?,
            '\\' => return self.escape(),
            '*' | '+' | '?' => return Err("nothing to repeat".to_owned()),
            '{' => {
                self.at -= 1;
                if self.unicode || self.bounds().is_some() {
                    return Err("nothing to repeat".to_owned());
                }
                self.at += 1;
                (Node::Char(c), true)
            }
            '}' | ']' if self.unicode => return Err("a bracket stands alone".to_owned()),
            _ => (Node::Char(c), true),
        })
    }

    fn group(&mut self) -> Parsed<(Node, bool)> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err("groups are nested too deeply".to_owned());
        }
        let mut look = None;
        let mut capture = None;
        if self.eat('?') {
            if self.eat(':') {
            } else if self.eat('=') {
                look = Some((false, false));
            } else if self.eat('!') {
                look = Some((false, true));
            } else if self.eat('<') {
                if self.eat('=') {
                    look = Some((true, false));
                } else if self.eat('!') {
                    look = Some((true, true));
                } else {
                    let name = self.group_name()?;
                    if self.names.iter().any(|n| n.as_ref() == Some(&name)) {
                        return Err("two groups have one name".to_owned());
                    }
                    self.names.push(Some(name));
                    capture = Some(self.names.len());
                }
            } else {
                return Err("this kind of group is not supported".to_owned());
            }
        } else {
            self.names.push(None);
            capture = Some(self.names.len());
        }
        let node = self.alternatives()?;
        if !self.eat(')') {
            return Err("unterminated group".to_owned());
        }
        self.depth -= 1;
        Ok(match (look, capture) {
            (Some((behind, negated)), _) => {
                // Only lookahead, and only without `u`, may be repeated.
                let repeats = !behind && !self.unicode;
                let node = Box::new(node);
                (
                    Node::Look {
                        behind,
                        negated,
                        node,
                    },
                    repeats,
                )
            }
            (None, Some(number)) => (Node::Capture(number, Box::new(node)), true),
            (None, None) => (node, true),
        })
    }

    /// A name, from after its `<` through the `>`.
    fn group_name(&mut self) -> Parsed<String> {
        let mut name = String::new();
        loop {
            let c = self.bump().ok_or("unterminated group name")?;
            if c == u32::from('>') {
                break;
            }
            // Without `u` the halves of a surrogate pair arrive one by one.
            let c = match (c, self.peek()) {
                (0xD800..=0xDBFF, Some(low @ 0xDC00..=0xDFFF)) => {
                    self.at += 1;
                    0x10000 + ((c - 0xD800) << 10) + (low - 0xDC00)
                }
                _ => c,
            };
            let c = char::from_u32(c).ok_or("bad group name")?;
            let fits = c.is_alphabetic()
                || matches!(c, '$' | '_')
                || !name.is_empty()
                    && (c.is_alphanumeric() || matches!(c, '\u{200c}' | '\u{200d}'));
            if !fits {
                return Err("bad group name".to_owned());
            }
            name.push(c);
        }
        if name.is_empty() {
            return Err("empty group name".to_owned());
        }
        Ok(name)
    }

    /// `{n}`, `{n,}` or `{n,m}` here, leaving the position past it if so.
    fn bounds(&mut self) -> Option<(u32, u32)> {
        let start = self.at;
        let found = (|| {
            if !self.eat('{') {
                return None;
            }
            let min = self.number()?;
            let max = if !self.eat(',') {
                min
            } else if is(self.peek(), '}') {
                u32::MAX
            } else {
                self.number()?
            };
            self.eat('}').then_some((min, max))
        })();
        if found.is_none() {
            self.at = start;
        }
        found
    }

    fn number(&mut self) -> Option<u32> {
        let mut value = None::<u32>;
        while let Some(digit) = self.peek().and_then(|c| ascii(c).to_digit(10)) {
            self.at += 1;
            let so_far = value.unwrap_or(0);
            value = Some(so_far.saturating_mul(10).saturating_add(digit));
        }
        value
    }

    fn quantified(&mut self, node: Node, repeats: bool, before: usize) -> Parsed<Node> {
        let bounds = match self.peek().map(ascii) {
            Some('*') => Some((0, u32::MAX)),
            Some('+') => Some((1, u32::MAX)),
            Some('?') => Some((0, 1)),
            Some('{') => {
                let found = self.bounds();
                if found.is_none() && self.unicode {
                    return Err("incomplete quantifier".to_owned());
                }
                let Some(found) = found else { return Ok(node) };
                self.at -= 1;
                Some(found)
            }
            _ => None,
        };
        let Some((min, max)) = bounds else {
            return Ok(node);
        };
        self.at += 1;
        if !repeats {
            return Err("nothing to repeat".to_owned());
        }
        if min > max {
            return Err("numbers out of order in a quantifier".to_owned());
        }
        Ok(Node::Repeat {
            node: Box::new(node),
            min,
            max,
            greedy: !self.eat('?'),
            groups: (before + 1, self.names.len() + 1),
        })
    }

    /// An escape outside a class, from after the backslash.
    fn escape(&mut self) -> Parsed<(Node, bool)> {
        let c = self.peek().ok_or("a `\\` at the end")?;
        Ok(match ascii(c) {
            'b' | 'B' => {
                self.at += 1;
                (Node::Boundary(ascii(c) == 'B'), false)
            }
            '1'..='9' => {
                let start = self.at;
                let number = self.number().unwrap_or(0) as usize;
                if number <= self.total {
                    (Node::BackRef(number), true)
                } else if self.unicode {
                    return Err("no such group".to_owned());
                } else {
                    // An octal escape, or for 8 and 9 the digit itself.
                    self.at = start;
                    (Node::Char(self.character_escape(false)?), true)
                }
            }
            'k' if self.unicode || self.named => {
                self.at += 1;
                if !self.eat('<') {
                    return Err("`\\k` needs a group name".to_owned());
                }
                (Node::NamedRef(self.group_name()?), true)
            }
            _ => match self.set_escape()? {
                Some((set, negated)) => {
                    let items = vec![ClassItem::Set(set, negated)];
                    let class = Class {
                        negated: false,
                        items,
                    };
                    (Node::Class(class), true)
                }
                None => (Node::Char(self.character_escape(false)?), true),
            },
        })
    }

    /// `d`, `s`, `w` or their capitals, after a backslash.
    fn set_escape(&mut self) -> Parsed<Option<(Set, bool)>> {
        let c = self.peek().map_or('\0', ascii);
        if matches!(c, 'p' | 'P') && self.unicode {
            return Err("`\\p` is not supported yet".to_owned());
        }
        let set = match c.to_ascii_lowercase() {
            'd' => Set::Digit,
            's' => Set::Space,
            'w' => Set::Word,
            _ => return Ok(None),
        };
        self.at += 1;
        Ok(Some((set, c.is_ascii_uppercase())))
    }

    fn hex(&mut self, digits: usize) -> Option<u32> {
        let mut value = 0;
        for k in 0..digits {
            value = value * 16 + self.peek_at(k).and_then(|c| ascii(c).to_digit(16))?;
        }
        self.at += digits;
        Some(value)
    }

    /// An escape that stands for one character, from after the backslash.
    fn character_escape(&mut self, in_class: bool) -> Parsed<u32> {
        let c = self.bump().ok_or("a `\\` at the end")?;
        let strict = || Err("an escape that means nothing".to_owned());
        Ok(match ascii(c) {
            't' => 9,
            'n' => 10,
            'v' => 11,
            'f' => 12,
            'r' => 13,
            'c' => {
                let letter = self.peek().map_or('\0', ascii);
                let allowed = letter.is_ascii_alphabetic()
                    || !self.unicode && in_class && (letter.is_ascii_digit() || letter == '_');
                if allowed {
                    self.at += 1;
                    u32::from(letter) % 32
                } else if self.unicode {
                    return strict();
                } else {
                    // The backslash stands for itself and `c` follows.
                    self.at -= 1;
                    u32::from('\\')
                }
            }
            '0' if !self.peek().is_some_and(|c| ascii(c).is_ascii_digit()) => 0,
            '0'..='7' if !self.unicode => {
                // Up to three octal digits, as long as they fit in a byte.
                let mut value = c - u32::from('0');
                for _ in 0..2 {
                    match self.peek().and_then(|c| ascii(c).to_digit(8)) {
                        Some(digit) if value * 8 + digit <= 255 => {
                            value = value * 8 + digit;
                            self.at += 1;
                        }
                        _ => break,
                    }
                }
                value
            }
            'x' => match self.hex(2) {
                Some(value) => value,
                None if self.unicode => return strict(),
                None => c,
            },
            'u' => match self.unicode_escape() {
                Some(value) => value,
                None if self.unicode => return strict(),
                None => c,
            },
            '^' | '$' | '\\' | '.' | '*' | '+' | '?' | '(' | ')' | '[' | ']' | '{' | '}' | '|'
            | '/' => c,
            '-' if in_class => c,
            _ if self.unicode => return strict(),
            _ => c,
        })
    }

    /// `\uHHHH`, and with the `u` flag `\u{...}` and surrogate pairs.
    fn unicode_escape(&mut self) -> Option<u32> {
        if self.unicode && self.eat('{') {
            let mut value = 0u32;
            let mut any = false;
            while let Some(digit) = self.peek().and_then(|c| ascii(c).to_digit(16)) {
                self.at += 1;
                any = true;
                value = value.saturating_mul(16).saturating_add(digit);
            }
            return (self.eat('}') && any && value <= 0x10FFFF).then_some(value);
        }
        let high = self.hex(4)?;
        if self.unicode
            && (0xD800..=0xDBFF).contains(&high)
            && is(self.peek(), '\\')
            && is(self.peek_at(1), 'u')
        {
            let back = self.at;
            self.at += 2;
            match self.hex(4) {
                Some(low @ 0xDC00..=0xDFFF) => {
                    return Some(0x10000 + ((high - 0xD800) << 10) + (low - 0xDC00));
                }
                _ => self.at = back,
            }
        }
        Some(high)
    }

    /// One end of a class range, or a whole set.
    fn class_atom(&mut self) -> Parsed<ClassItem> {
        let c = self.bump().ok_or("unterminated class")?;
        if c != u32::from('\\') {
            return Ok(ClassItem::Range(c, c));
        }
        if let Some((set, negated)) = self.set_escape()? {
            return Ok(ClassItem::Set(set, negated));
        }
        let c = match self.peek().map(ascii) {
            // In a class `\b` is a backspace.
            Some('b') => {
                self.at += 1;
                8
            }
            Some('k') if !self.unicode => {
                self.at += 1;
                u32::from('k')
            }
            _ => self.character_escape(true)?,
        };
        Ok(ClassItem::Range(c, c))
    }

    fn class(&mut self) -> Parsed<Class> {
        let negated = self.eat('^');
        let mut items = Vec::new();
        loop {
            if self.eat(']') {
                return Ok(Class { negated, items });
            }
            let first = self.class_atom()?;
            if !is(self.peek(), '-') || is(self.peek_at(1), ']') || self.peek_at(1).is_none() {
                items.push(first);
                continue;
            }
            self.at += 1;
            let second = self.class_atom()?;
            match (first, second) {
                (ClassItem::Range(a, _), ClassItem::Range(b, _)) => {
                    if a > b {
                        return Err("a range out of order in a class".to_owned());
                    }
                    items.push(ClassItem::Range(a, b));
                }
                _ if self.unicode => return Err("a set cannot end a range".to_owned()),
                // Then the `-` is just a `-`.
                _ => {
                    let dash = u32::from('-');
                    items.extend([first, ClassItem::Range(dash, dash), second]);
                }
            }
        }
    }
}
