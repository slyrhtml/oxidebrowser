//! `RegExp`, and what the string methods do with one. The matching itself is
//! in [`crate::regexp`].

use std::sync::Arc;

use super::{Which, arg};
use crate::{
    ast::Text,
    eval::{Abort, Eval, Part},
    realm::{Interp, Limit, Thrown},
    regexp::{Regex, Stopped, UNSET},
    value::{Kind, Native, NativeFn, Object, ObjectId, Property, Slot, Value, text},
};

/// Most compiled patterns kept to be used again.
const CACHED: usize = 256;

impl Interp {
    /// A new regular expression object, as a literal or `new RegExp` makes.
    pub(crate) fn regexp(&mut self, pattern: &[u16], flags: &[u16]) -> Eval<Value> {
        let regex = self.compile_regexp(pattern, flags)?;
        Ok(Value::Object(self.regexp_object(regex)))
    }

    fn compile_regexp(&mut self, pattern: &[u16], flags: &[u16]) -> Eval<Arc<Regex>> {
        let key = (Text::from(pattern), Text::from(flags));
        if let Some(known) = self.regexps.get(&key) {
            return Ok(known.clone());
        }
        self.step(1 + pattern.len() as u64 / 16)?;
        let made = match Regex::new(pattern, flags) {
            Ok(made) => Arc::new(made),
            Err(reason) => {
                let message = format!("invalid regular expression: {reason}");
                return Err(self.error(Thrown::Syntax, message));
            }
        };
        self.charge(made.bytes());
        if self.regexps.len() >= CACHED {
            self.regexps.clear();
        }
        self.regexps.insert(key, made.clone());
        Ok(made)
    }

    fn regexp_object(&mut self, regex: Arc<Regex>) -> ObjectId {
        let proto = Some(self.protos.regexp);
        let made = self.alloc(Object::new(proto, Kind::RegExp(regex)));
        let last = Property {
            enumerable: false,
            configurable: false,
            ..Property::plain(Value::Number(0.0))
        };
        self.define(made, text("lastIndex"), last);
        made
    }

    /// The value as a regular expression, if it is one.
    pub(crate) fn regex_of(&self, value: &Value) -> Option<(ObjectId, Arc<Regex>)> {
        let id = value.object()?;
        match &self.object(id).kind {
            Kind::RegExp(regex) => Some((id, regex.clone())),
            _ => None,
        }
    }

    /// What a string method is to look for: the regular expression given, or
    /// one made from the value.
    fn regex_from(&mut self, value: &Value, flags: &str) -> Eval<(ObjectId, Arc<Regex>)> {
        if let Some(found) = self.regex_of(value) {
            return Ok(found);
        }
        let source = match value {
            Value::Undefined => text(""),
            value => self.to_string(value)?,
        };
        let regex = self.compile_regexp(&source, &text(flags))?;
        Ok((self.regexp_object(regex.clone()), regex))
    }

    /// Looks for a match from `from`, counting the work against the script.
    fn regex_search(
        &mut self,
        regex: &Regex,
        input: &[u16],
        from: usize,
        sticky: bool,
    ) -> Eval<Option<Vec<usize>>> {
        // A step of the matcher is far less work than one of a script.
        const PER_STEP: u64 = 16;
        let allowed = self.steps_left.saturating_mul(PER_STEP);
        let mut budget = allowed;
        let found = regex.find(input, from, sticky, &mut budget);
        match found {
            Ok(found) => {
                self.step(1 + (allowed - budget) / PER_STEP)?;
                Ok(found)
            }
            Err(Stopped::Steps) => {
                self.steps_left = 0;
                Err(Abort::Stop(Limit::Steps, self.line))
            }
            Err(Stopped::Backtracking) => {
                Err(self.range_error("a regular expression backtracked too far"))
            }
        }
    }

    fn set_last_index(&mut self, id: ObjectId, at: usize) -> Eval<()> {
        self.set(id, text("lastIndex"), Value::Number(at as f64), true)
    }

    /// What `exec` does, as far as where the match and its groups are.
    fn regex_exec(
        &mut self,
        id: ObjectId,
        regex: &Regex,
        input: &[u16],
    ) -> Eval<Option<Vec<usize>>> {
        let flags = regex.flags;
        let moves = flags.global || flags.sticky;
        let last = self.get(id, &text("lastIndex"))?;
        let last = self.to_number(&last)?.max(0.0);
        let from = if !moves {
            0
        } else if last > input.len() as f64 {
            self.set_last_index(id, 0)?;
            return Ok(None);
        } else {
            last as usize
        };
        let found = self.regex_search(regex, input, from, flags.sticky)?;
        if moves {
            let end = found.as_ref().map_or(0, |captures| captures[1]);
            self.set_last_index(id, end)?;
        }
        Ok(found)
    }

    /// Every match from the start on, as a global expression finds them.
    fn all_matches(&mut self, id: ObjectId, regex: &Regex, input: &[u16]) -> Eval<Vec<Vec<usize>>> {
        let mut found = Vec::new();
        while let Some(captures) = self.regex_exec(id, regex, input)? {
            // An empty match would be found again and again.
            if captures[0] == captures[1] {
                self.set_last_index(id, regex.after(input, captures[1]))?;
            }
            self.check_elements(found.len() + 1)?;
            self.charge(captures.len() * 8);
            found.push(captures);
        }
        Ok(found)
    }

    /// The text of one group, or `undefined` if it did not match.
    fn captured(&mut self, input: &[u16], captures: &[usize], group: usize) -> Eval<Value> {
        let (start, end) = (captures[2 * group], captures[2 * group + 1]);
        if start == UNSET || end == UNSET {
            return Ok(Value::Undefined);
        }
        self.string_value(input[start..end].to_vec())
    }

    /// The named groups as an object, or `undefined` if there are none.
    fn named_groups(
        &mut self,
        regex: &Regex,
        mut value: impl FnMut(&mut Self, usize) -> Eval<Value>,
    ) -> Eval<Value> {
        if regex.names.iter().all(Option::is_none) {
            return Ok(Value::Undefined);
        }
        let groups = self.alloc(Object::new(None, Kind::Plain));
        for (at, name) in regex.names.iter().enumerate() {
            if let Some(name) = name {
                let held = value(self, at + 1)?;
                self.define(groups, text(name), Property::plain(held));
            }
        }
        Ok(Value::Object(groups))
    }

    /// The array `exec` answers with.
    fn match_array(&mut self, regex: &Regex, input: &Text, captures: &[usize]) -> Eval<Value> {
        let count = captures.len() / 2;
        let mut elements = Vec::with_capacity(count);
        for group in 0..count {
            elements.push(Some(self.captured(input, captures, group)?));
        }
        let result = self.array(elements);
        let groups = self.named_groups(regex, |interp, group| {
            interp.captured(input, captures, group)
        })?;
        let define = |interp: &mut Self, on, name: &str, value| {
            interp.define(on, text(name), Property::plain(value));
        };
        define(self, result, "index", Value::Number(captures[0] as f64));
        define(self, result, "input", Value::String(input.clone()));
        define(self, result, "groups", groups);
        if regex.flags.indices {
            let mut pairs = Vec::with_capacity(count);
            for pair in captures.chunks(2) {
                pairs.push(Some(if pair[0] == UNSET || pair[1] == UNSET {
                    Value::Undefined
                } else {
                    let ends = pair.iter().map(|&at| Some(Value::Number(at as f64)));
                    Value::Object(self.array(ends.collect()))
                }));
            }
            let named = self.named_groups(regex, |interp, group| {
                let pair = &captures[2 * group..2 * group + 2];
                if pair[0] == UNSET || pair[1] == UNSET {
                    return Ok(Value::Undefined);
                }
                let ends = pair.iter().map(|&at| Some(Value::Number(at as f64)));
                Ok(Value::Object(interp.array(ends.collect())))
            })?;
            let indices = self.array(pairs);
            define(self, indices, "groups", named);
            define(self, result, "indices", Value::Object(indices));
        }
        Ok(Value::Object(result))
    }
}

/// Writes a replacement, filling in `$$`, `$&`, `` $` ``, `$'`, `$1` and
/// `$<name>`. `captures` holds the whole match and any groups.
pub(super) fn expand(
    into: &mut Vec<u16>,
    template: &[u16],
    input: &[u16],
    captures: &[usize],
    names: &[Option<String>],
) {
    let groups = captures.len() / 2 - 1;
    let (start, end) = (captures[0], captures[1]);
    let held = |group: usize| {
        let (from, to) = (captures[2 * group], captures[2 * group + 1]);
        if from == UNSET || to == UNSET {
            &input[..0]
        } else {
            &input[from..to]
        }
    };
    let digit = |at: usize| {
        let unit = template.get(at)?.wrapping_sub(u16::from(b'0'));
        (unit <= 9).then_some(usize::from(unit))
    };
    let mut at = 0;
    while at < template.len() {
        let unit = template[at];
        at += 1;
        // A runaway template is cut off; the caller reports the length.
        if into.len() > crate::ops::MAX_LENGTH {
            return;
        }
        if unit != u16::from(b'$') {
            into.push(unit);
            continue;
        }
        let next = template.get(at).and_then(|&u| u8::try_from(u).ok());
        let (part, used): (&[u16], usize) = match next {
            Some(b'$') => (&template[at..=at], 1),
            Some(b'&') => (&input[start..end], 1),
            Some(b'`') => (&input[..start], 1),
            Some(b'\'') => (&input[end..], 1),
            Some(b'0'..=b'9') => {
                let first = digit(at).unwrap_or(0);
                let both = digit(at + 1).map(|second| first * 10 + second);
                match both.filter(|n| (1..=groups).contains(n)) {
                    Some(group) => (held(group), 2),
                    None if (1..=groups).contains(&first) => (held(first), 1),
                    None => (&template[at - 1..at], 0),
                }
            }
            Some(b'<') if names.iter().any(Option::is_some) => {
                let rest = &template[at + 1..];
                match rest.iter().position(|&u| u == u16::from(b'>')) {
                    Some(length) => {
                        let wanted = String::from_utf16_lossy(&rest[..length]);
                        let group = names.iter().position(|n| n.as_deref() == Some(&wanted));
                        (group.map_or(&input[..0], |g| held(g + 1)), length + 2)
                    }
                    None => (&template[at - 1..at], 0),
                }
            }
            _ => (&template[at - 1..at], 0),
        };
        into.extend_from_slice(part);
        at += used;
    }
}

/// `string.match(pattern)`.
pub(super) fn string_match(interp: &mut Interp, input: &Text, pattern: &Value) -> Eval<Value> {
    let (id, regex) = interp.regex_from(pattern, "")?;
    if !regex.flags.global {
        return match interp.regex_exec(id, &regex, input)? {
            Some(captures) => interp.match_array(&regex, input, &captures),
            None => Ok(Value::Null),
        };
    }
    interp.set_last_index(id, 0)?;
    let found = interp.all_matches(id, &regex, input)?;
    if found.is_empty() {
        return Ok(Value::Null);
    }
    let mut elements = Vec::with_capacity(found.len());
    for captures in &found {
        elements.push(Some(interp.captured(input, captures, 0)?));
    }
    Ok(Value::Object(interp.array(elements)))
}

/// `string.matchAll(pattern)`: an iterator over the matches, all of which are
/// found at once.
pub(super) fn string_match_all(interp: &mut Interp, input: &Text, pattern: &Value) -> Eval<Value> {
    // A copy, so that the one given stays where it was.
    let (id, regex) = match interp.regex_of(pattern) {
        Some((given, regex)) => {
            if !regex.flags.global {
                return Err(interp.type_error("matchAll needs the `g` flag"));
            }
            let last = interp.get(given, &text("lastIndex"))?;
            let copy = interp.regexp_object(regex.clone());
            interp.set(copy, text("lastIndex"), last, true)?;
            (copy, regex)
        }
        None => interp.regex_from(pattern, "g")?,
    };
    let found = interp.all_matches(id, &regex, input)?;
    let mut elements = Vec::with_capacity(found.len());
    for captures in &found {
        elements.push(Some(interp.match_array(&regex, input, captures)?));
    }
    let matches = Value::Object(interp.array(elements));
    Ok(interp.new_walker(matches, Part::Values, Which::RegExp))
}

/// `string.search(pattern)`.
pub(super) fn string_search(interp: &mut Interp, input: &Text, pattern: &Value) -> Eval<Value> {
    let (_, regex) = interp.regex_from(pattern, "")?;
    let found = interp.regex_search(&regex, input, 0, regex.flags.sticky)?;
    let at = found.map_or(-1.0, |captures| captures[0] as f64);
    Ok(Value::Number(at))
}

/// `string.split(regexp, limit)`: the pieces between matches, with whatever
/// the groups held put among them.
pub(super) fn split(interp: &mut Interp, input: &Text, regex: &Regex, limit: usize) -> Eval<Value> {
    let mut pieces = Vec::new();
    if input.is_empty() {
        if limit > 0 && interp.regex_search(regex, input, 0, true)?.is_none() {
            pieces.push(Some(Value::str("")));
        }
        return Ok(Value::Object(interp.array(pieces)));
    }
    let (mut copied, mut from) = (0, 0);
    while pieces.len() < limit && from < input.len() {
        let Some(captures) = interp.regex_search(regex, input, from, false)? else {
            break;
        };
        let (start, end) = (captures[0], captures[1]);
        if start >= input.len() {
            break;
        }
        // Nothing lies between the last match and an empty one right after it.
        if end == copied {
            from = regex.after(input, start);
            continue;
        }
        interp.check_elements(pieces.len() + captures.len() / 2)?;
        pieces.push(Some(interp.string_value(input[copied..start].to_vec())?));
        for group in 1..captures.len() / 2 {
            pieces.push(Some(interp.captured(input, &captures, group)?));
        }
        (copied, from) = (end, end);
    }
    pieces.push(Some(interp.string_value(input[copied..].to_vec())?));
    pieces.truncate(limit);
    Ok(Value::Object(interp.array(pieces)))
}

/// `string.replace(regexp, with)` and `replaceAll`.
pub(super) fn replace(
    interp: &mut Interp,
    input: &Text,
    (id, regex): (ObjectId, Arc<Regex>),
    with: &Value,
    all: bool,
) -> Eval<Value> {
    let template = if interp.is_callable(with) {
        None
    } else {
        Some(interp.to_string(with)?)
    };
    let found = if regex.flags.global {
        interp.set_last_index(id, 0)?;
        interp.all_matches(id, &regex, input)?
    } else if all {
        return Err(interp.type_error("replaceAll needs the `g` flag"));
    } else {
        interp.regex_exec(id, &regex, input)?.into_iter().collect()
    };
    let mut result = Vec::new();
    let mut copied = 0;
    for captures in found {
        let (start, end) = (captures[0], captures[1]);
        // A lookbehind can put a match before the end of the last one.
        if start < copied {
            continue;
        }
        result.extend_from_slice(&input[copied..start]);
        match &template {
            Some(template) => expand(&mut result, template, input, &captures, &regex.names),
            None => {
                let mut arguments = Vec::new();
                for group in 0..captures.len() / 2 {
                    arguments.push(interp.captured(input, &captures, group)?);
                }
                arguments.push(Value::Number(start as f64));
                arguments.push(Value::String(input.clone()));
                let named = interp.named_groups(&regex, |interp, group| {
                    interp.captured(input, &captures, group)
                })?;
                if !matches!(named, Value::Undefined) {
                    arguments.push(named);
                }
                let piece = interp.call(with, Value::Undefined, &arguments)?;
                result.extend_from_slice(&interp.to_string(&piece)?);
            }
        }
        interp.check_length(result.len())?;
        copied = end;
    }
    result.extend_from_slice(&input[copied..]);
    interp.string_value(result)
}

fn getter(interp: &mut Interp, on: ObjectId, name: &'static str, call: NativeFn) {
    let get = interp.native(Native {
        call,
        construct: None,
        name,
        length: 0,
    });
    let property = Property {
        slot: Slot::Accessor {
            get: Some(get),
            set: None,
        },
        enumerable: false,
        writable: false,
        configurable: true,
    };
    interp.define(on, text(name), property);
}

fn flag(interp: &mut Interp, this: &Value, letter: char) -> Eval<Value> {
    if let Some((_, regex)) = interp.regex_of(this) {
        Ok(Value::Boolean(regex.flags.get(letter)))
    } else if this.object() == Some(interp.protos.regexp) {
        Ok(Value::Undefined)
    } else {
        Err(interp.type_error("this is not a regular expression"))
    }
}

/// `RegExp(pattern, flags)`, with or without `new`.
fn make(interp: &mut Interp, arguments: &[Value], plain_call: bool) -> Eval<Value> {
    let (pattern, flags) = (arg(arguments, 0), arg(arguments, 1));
    let given = interp.regex_of(&pattern);
    // Without `new`, an expression is handed back as it is.
    if plain_call && given.is_some() && matches!(flags, Value::Undefined) {
        return Ok(pattern);
    }
    let source = match (&given, &pattern) {
        (Some((_, regex)), _) => regex.source.as_slice().into(),
        (None, Value::Undefined) => text(""),
        (None, pattern) => interp.to_string(pattern)?,
    };
    let flags = match (flags, given) {
        (Value::Undefined, Some((_, regex))) => {
            let set = crate::regexp::Flags::NAMES
                .iter()
                .filter(|(letter, _)| regex.flags.get(*letter));
            text(&set.map(|(letter, _)| *letter).collect::<String>())
        }
        (Value::Undefined, None) => text(""),
        (flags, _) => interp.to_string(&flags)?,
    };
    interp.regexp(&source, &flags)
}

pub(super) fn install(interp: &mut Interp) {
    let prototype = interp.protos.regexp;
    let native = Native {
        call: |interp, _, arguments| make(interp, arguments, true),
        construct: Some(|interp, _, arguments| make(interp, arguments, false)),
        name: "RegExp",
        length: 2,
    };
    interp.constructor(native, prototype);
    interp.method(prototype, "exec", 1, |interp, this, arguments| {
        let Some((id, regex)) = interp.regex_of(&this) else {
            return Err(interp.type_error("this is not a regular expression"));
        };
        let input = interp.to_string(&arg(arguments, 0))?;
        match interp.regex_exec(id, &regex, &input)? {
            Some(captures) => interp.match_array(&regex, &input, &captures),
            None => Ok(Value::Null),
        }
    });
    interp.method(prototype, "test", 1, |interp, this, arguments| {
        let Some((id, regex)) = interp.regex_of(&this) else {
            return Err(interp.type_error("this is not a regular expression"));
        };
        let input = interp.to_string(&arg(arguments, 0))?;
        Ok(Value::Boolean(
            interp.regex_exec(id, &regex, &input)?.is_some(),
        ))
    });
    interp.method(prototype, "toString", 0, |interp, this, _| {
        let Value::Object(id) = this else {
            return Err(interp.type_error("RegExp.prototype.toString needs an object"));
        };
        let mut part = |name: &str| {
            let value = interp.get(id, &text(name))?;
            interp.to_string(&value)
        };
        let (source, flags) = (part("source")?, part("flags")?);
        let slash = text("/");
        interp.string_value([&slash[..], &source, &slash, &flags].concat())
    });
    getter(interp, prototype, "source", |interp, this, _| {
        if let Some((_, regex)) = interp.regex_of(&this) {
            interp.string_value(regex.source.clone())
        } else if this.object() == Some(interp.protos.regexp) {
            Ok(Value::str("(?:)"))
        } else {
            Err(interp.type_error("this is not a regular expression"))
        }
    });
    getter(interp, prototype, "flags", |interp, this, _| {
        let Value::Object(id) = this else {
            return Err(interp.type_error("this is not a regular expression"));
        };
        let mut letters = String::new();
        for (letter, name) in crate::regexp::Flags::NAMES {
            let value = interp.get(id, &text(name))?;
            if crate::ops::truth(&value) {
                letters.push(letter);
            }
        }
        Ok(Value::str(&letters))
    });
    getter(interp, prototype, "hasIndices", |i, t, _| flag(i, &t, 'd'));
    getter(interp, prototype, "global", |i, t, _| flag(i, &t, 'g'));
    getter(interp, prototype, "ignoreCase", |i, t, _| flag(i, &t, 'i'));
    getter(interp, prototype, "multiline", |i, t, _| flag(i, &t, 'm'));
    getter(interp, prototype, "dotAll", |i, t, _| flag(i, &t, 's'));
    getter(interp, prototype, "unicode", |i, t, _| flag(i, &t, 'u'));
    getter(interp, prototype, "sticky", |i, t, _| flag(i, &t, 'y'));
}
