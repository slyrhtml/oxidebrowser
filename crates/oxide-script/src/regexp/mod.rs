//! Regular expressions, as the standard has them, over UTF-16.
//!
//! Not supported, and refused as a syntax error: the `v` flag, `\p{...}` and
//! groups that change the flags. Ignoring case uses the one-to-one case
//! mappings, which is close to but not exactly the standard's folding.

mod compile;
mod parse;
mod run;

pub(crate) use run::UNSET;

/// Longest pattern that is read, in code units.
const MAX_PATTERN: usize = 100_000;

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct Flags {
    pub indices: bool,
    pub global: bool,
    pub ignore_case: bool,
    pub multiline: bool,
    pub dot_all: bool,
    pub unicode: bool,
    pub sticky: bool,
}

impl Flags {
    /// Each flag with its letter and its name as a property, in the order
    /// `flags` lists them.
    pub const NAMES: [(char, &'static str); 7] = [
        ('d', "hasIndices"),
        ('g', "global"),
        ('i', "ignoreCase"),
        ('m', "multiline"),
        ('s', "dotAll"),
        ('u', "unicode"),
        ('y', "sticky"),
    ];

    pub fn get(&self, letter: char) -> bool {
        match letter {
            'd' => self.indices,
            'g' => self.global,
            'i' => self.ignore_case,
            'm' => self.multiline,
            's' => self.dot_all,
            'u' => self.unicode,
            'y' => self.sticky,
            _ => false,
        }
    }

    fn parse(text: &[u16]) -> Result<Flags, String> {
        let mut flags = Flags::default();
        for &unit in text {
            let letter = char::from_u32(unit.into()).unwrap_or('\0');
            let flag = match letter {
                'd' => &mut flags.indices,
                'g' => &mut flags.global,
                'i' => &mut flags.ignore_case,
                'm' => &mut flags.multiline,
                's' => &mut flags.dot_all,
                'u' => &mut flags.unicode,
                'y' => &mut flags.sticky,
                'v' => return Err("the `v` flag is not supported yet".to_owned()),
                _ => return Err("unknown flag".to_owned()),
            };
            if std::mem::replace(flag, true) {
                return Err("a flag is given twice".to_owned());
            }
        }
        Ok(flags)
    }
}

/// Why matching was given up.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Stopped {
    Steps,
    Backtracking,
}

pub(crate) struct Regex {
    /// The pattern as `source` gives it.
    pub source: Vec<u16>,
    pub flags: Flags,
    /// The name of each capturing group, in order.
    pub names: Vec<Option<String>>,
    program: compile::Program,
}

impl std::fmt::Debug for Regex {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "/{}/", String::from_utf16_lossy(&self.source))
    }
}

/// The pattern written so that it can stand between slashes.
fn escaped(pattern: &[u16]) -> Vec<u16> {
    if pattern.is_empty() {
        return "(?:)".encode_utf16().collect();
    }
    let mut out = Vec::with_capacity(pattern.len());
    let (mut after_backslash, mut in_class) = (false, false);
    for &unit in pattern {
        let line_end = match unit {
            0x0A => Some("n"),
            0x0D => Some("r"),
            0x2028 => Some("u2028"),
            0x2029 => Some("u2029"),
            _ => None,
        };
        if let Some(name) = line_end {
            if !after_backslash {
                out.push(u16::from(b'\\'));
            }
            out.extend(name.encode_utf16());
            after_backslash = false;
            continue;
        }
        match char::from_u32(unit.into()) {
            Some('/') if !after_backslash && !in_class => out.push(u16::from(b'\\')),
            Some('[') if !after_backslash => in_class = true,
            Some(']') if !after_backslash => in_class = false,
            _ => {}
        }
        after_backslash = !after_backslash && unit == u16::from(b'\\');
        out.push(unit);
    }
    out
}

impl Regex {
    pub fn new(pattern: &[u16], flags: &[u16]) -> Result<Regex, String> {
        let flags = Flags::parse(flags)?;
        if pattern.len() > MAX_PATTERN {
            return Err("the pattern is too long".to_owned());
        }
        let parsed = parse::parse(pattern, flags)?;
        let program = compile::compile(&parsed)?;
        Ok(Regex {
            source: escaped(pattern),
            flags,
            names: parsed.names,
            program,
        })
    }

    /// Roughly what it takes up.
    pub fn bytes(&self) -> usize {
        self.source.len() * 2 + self.program.code.len() * 32 + self.program.classes.len() * 64
    }

    /// The first match starting at `from` or later, or only at `from` if
    /// `sticky`: two places for the whole match and for each group. `budget`
    /// is the work allowed, and what is left of it on return.
    pub fn find(
        &self,
        input: &[u16],
        from: usize,
        sticky: bool,
        budget: &mut u64,
    ) -> Result<Option<Vec<usize>>, Stopped> {
        let mut matcher = run::Matcher {
            program: &self.program,
            flags: self.flags,
            input,
            budget: *budget,
            state: Default::default(),
        };
        let mut captures = vec![UNSET; 2 * (self.names.len() + 1)];
        // A pattern that begins with a plain character can only match where
        // that character is.
        let first = match self.program.code.get(1) {
            Some(&compile::Inst::One {
                single: compile::Single::Char(c),
                back: false,
            }) if !self.flags.ignore_case => u16::try_from(c).ok(),
            _ => None,
        };
        let mut found = Ok(None);
        let mut at = from;
        while at <= input.len() {
            if let Some(first) = first
                && !sticky
            {
                let skipped = input[at..].iter().position(|&u| u == first);
                matcher.budget = matcher
                    .budget
                    .saturating_sub(skipped.unwrap_or(input.len() - at) as u64 / 16);
                match skipped {
                    Some(more) => at += more,
                    None => break,
                }
            }
            match matcher.at(at, &mut captures) {
                Ok(true) => {
                    found = Ok(Some(captures));
                    break;
                }
                Ok(false) if sticky => break,
                Ok(false) => at = self.after(input, at),
                Err(stopped) => {
                    found = Err(stopped);
                    break;
                }
            }
        }
        *budget = matcher.budget;
        found
    }

    /// The next place to look from: one character on.
    pub fn after(&self, input: &[u16], at: usize) -> usize {
        let pair = self.flags.unicode
            && matches!(input.get(at), Some(0xD800..=0xDBFF))
            && matches!(input.get(at + 1), Some(0xDC00..=0xDFFF));
        at + 1 + usize::from(pair)
    }
}
