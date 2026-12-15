//! `JSON.parse` and `JSON.stringify`.

use super::arg;
use crate::{
    eval::Eval,
    ops::number_to_string,
    realm::{Interp, Thrown},
    value::{Kind, ObjectId, Property, Value, text},
};

/// Deepest that arrays and objects may sit inside one another. Both directions
/// go by recursion.
const MAX_DEPTH: usize = 500;

pub(super) fn install(interp: &mut Interp) {
    let json = interp.plain();
    let global = interp.global;
    interp.hidden(global, "JSON", Value::Object(json));
    interp.method(json, "parse", 2, parse);
    interp.method(json, "stringify", 3, stringify);
}

// ---- Reading ----

struct Reader<'a> {
    units: &'a [u16],
    at: usize,
}

impl Interp {
    fn bad_json(&mut self, at: usize) -> crate::eval::Abort {
        self.error(Thrown::Syntax, format!("not valid JSON at position {at}"))
    }
}

impl Reader<'_> {
    fn peek(&self) -> Option<u16> {
        self.units.get(self.at).copied()
    }

    fn skip_space(&mut self) {
        while matches!(self.peek(), Some(0x20 | 0x09 | 0x0a | 0x0d)) {
            self.at += 1;
        }
    }

    fn eat(&mut self, wanted: u8) -> bool {
        self.skip_space();
        let found = self.peek() == Some(u16::from(wanted));
        self.at += usize::from(found);
        found
    }

    fn value(&mut self, interp: &mut Interp, depth: usize) -> Eval<Value> {
        interp.step(1)?;
        interp.charge(32);
        if depth > MAX_DEPTH {
            return Err(interp.range_error("the JSON is nested too deeply"));
        }
        self.skip_space();
        let Some(first) = self.peek() else {
            return Err(interp.bad_json(self.at));
        };
        match u8::try_from(first).unwrap_or(0) {
            b'{' => {
                self.at += 1;
                let object = interp.plain();
                if self.eat(b'}') {
                    return Ok(Value::Object(object));
                }
                loop {
                    self.skip_space();
                    if self.peek() != Some(u16::from(b'"')) {
                        return Err(interp.bad_json(self.at));
                    }
                    let key = self.string(interp)?;
                    if !self.eat(b':') {
                        return Err(interp.bad_json(self.at));
                    }
                    let value = self.value(interp, depth + 1)?;
                    interp.charge(80);
                    // `__proto__` here is a property like any other.
                    interp.define(object, key.into(), Property::plain(value));
                    if self.eat(b'}') {
                        return Ok(Value::Object(object));
                    }
                    if !self.eat(b',') {
                        return Err(interp.bad_json(self.at));
                    }
                }
            }
            b'[' => {
                self.at += 1;
                let mut elements = Vec::new();
                if !self.eat(b']') {
                    loop {
                        elements.push(Some(self.value(interp, depth + 1)?));
                        interp.check_elements(elements.len())?;
                        if self.eat(b']') {
                            break;
                        }
                        if !self.eat(b',') {
                            return Err(interp.bad_json(self.at));
                        }
                    }
                }
                Ok(Value::Object(interp.array(elements)))
            }
            b'"' => {
                let units = self.string(interp)?;
                interp.string_value(units)
            }
            b'-' | b'0'..=b'9' => self.number(interp),
            _ => {
                for (word, value) in [
                    ("true", Value::Boolean(true)),
                    ("false", Value::Boolean(false)),
                    ("null", Value::Null),
                ] {
                    let end = self.at + word.len();
                    let found = self.units.get(self.at..end);
                    if found.is_some_and(|f| f.iter().copied().eq(word.encode_utf16())) {
                        self.at = end;
                        return Ok(value);
                    }
                }
                Err(interp.bad_json(self.at))
            }
        }
    }

    /// A string, from its opening quote.
    fn string(&mut self, interp: &mut Interp) -> Eval<Vec<u16>> {
        let start = self.at;
        self.at += 1;
        let mut out = Vec::new();
        loop {
            let Some(unit) = self.peek() else {
                return Err(interp.bad_json(self.at));
            };
            self.at += 1;
            match unit {
                0x22 => break,
                0x5c => {
                    let escaped = self.peek().and_then(|u| u8::try_from(u).ok());
                    self.at += 1;
                    out.push(match escaped {
                        Some(c @ (b'"' | b'\\' | b'/')) => u16::from(c),
                        Some(b'b') => 8,
                        Some(b'f') => 12,
                        Some(b'n') => 10,
                        Some(b'r') => 13,
                        Some(b't') => 9,
                        Some(b'u') => {
                            let digits = self.units.get(self.at..self.at + 4);
                            let code = digits.and_then(|digits| {
                                digits.iter().try_fold(0u16, |code, &unit| {
                                    let digit = char::from_u32(u32::from(unit))?.to_digit(16)?;
                                    Some(code * 16 + u16::try_from(digit).ok()?)
                                })
                            });
                            self.at += 4;
                            match code {
                                Some(code) => code,
                                None => return Err(interp.bad_json(self.at - 4)),
                            }
                        }
                        _ => return Err(interp.bad_json(self.at - 1)),
                    });
                }
                0..0x20 => return Err(interp.bad_json(self.at - 1)),
                _ => out.push(unit),
            }
        }
        interp.step((self.at - start) as u64 >> 4)?;
        interp.check_length(out.len())?;
        Ok(out)
    }

    fn number(&mut self, interp: &mut Interp) -> Eval<Value> {
        let start = self.at;
        let is = |unit: Option<u16>, set: &[u8]| {
            unit.is_some_and(|u| set.iter().any(|&c| u == u16::from(c)))
        };
        let digits = |reader: &mut Self| {
            let from = reader.at;
            while is(reader.peek(), b"0123456789") {
                reader.at += 1;
            }
            reader.at - from
        };
        self.at += usize::from(is(self.peek(), b"-"));
        // No zero may come before other digits.
        let leading_zero = is(self.peek(), b"0");
        let whole = digits(self);
        let mut good = whole == 1 || whole > 1 && !leading_zero;
        if is(self.peek(), b".") {
            self.at += 1;
            good &= digits(self) > 0;
        }
        if is(self.peek(), b"eE") {
            self.at += 1;
            self.at += usize::from(is(self.peek(), b"+-"));
            good &= digits(self) > 0;
        }
        let written = String::from_utf16_lossy(&self.units[start..self.at]);
        match written.parse() {
            Ok(number) if good => Ok(Value::Number(number)),
            _ => Err(interp.bad_json(start)),
        }
    }
}

fn parse(interp: &mut Interp, _: Value, arguments: &[Value]) -> Eval<Value> {
    let source = interp.to_string(&arg(arguments, 0))?;
    let mut reader = Reader {
        units: &source,
        at: 0,
    };
    let value = reader.value(interp, 0)?;
    reader.skip_space();
    if reader.at != reader.units.len() {
        return Err(interp.bad_json(reader.at));
    }
    let reviver = arg(arguments, 1);
    if !interp.is_callable(&reviver) {
        return Ok(value);
    }
    let root = interp.plain();
    interp.define(root, text(""), Property::plain(value));
    revive(interp, &reviver, root, &text(""), 0)
}

/// Gives the reviver everything in `holder[key]`, inner values first.
fn revive(
    interp: &mut Interp,
    reviver: &Value,
    holder: ObjectId,
    key: &[u16],
    depth: usize,
) -> Eval<Value> {
    interp.step(1)?;
    if depth > MAX_DEPTH {
        return Err(interp.range_error("the value is nested too deeply"));
    }
    let value = interp.get(holder, key)?;
    if let Value::Object(id) = value {
        for inner in interp.own_keys(id, true)? {
            let revived = revive(interp, reviver, id, &inner, depth + 1)?;
            if matches!(revived, Value::Undefined) {
                interp.delete(id, &inner);
            } else {
                interp.set(id, inner, revived, false)?;
            }
        }
    }
    let name = Value::String(key.into());
    interp.call(reviver, Value::Object(holder), &[name, value])
}

// ---- Writing ----

struct Writer {
    out: Vec<u16>,
    /// A function each value goes through.
    replacer: Option<Value>,
    /// The only keys written, if an array was given.
    wanted: Option<Vec<Vec<u16>>>,
    indent: Vec<u16>,
    /// The objects being written, so that a loop among them is noticed.
    inside: Vec<ObjectId>,
}

impl Writer {
    fn push(&mut self, interp: &mut Interp, units: &[u16]) -> Eval<()> {
        self.out.extend_from_slice(units);
        interp.step(units.len() as u64 >> 6)?;
        interp.check_length(self.out.len())
    }

    fn raw(&mut self, interp: &mut Interp, written: &str) -> Eval<()> {
        self.push(interp, &text(written))
    }

    fn quoted(&mut self, interp: &mut Interp, units: &[u16]) -> Eval<()> {
        let mut out = vec![u16::from(b'"')];
        let mut at = 0;
        while at < units.len() {
            let unit = units[at];
            let high = (0xd800..0xdc00).contains(&unit);
            let paired = high
                && units
                    .get(at + 1)
                    .is_some_and(|u| (0xdc00..0xe000).contains(u));
            let escape = match unit {
                0x22 => Some("\\\"".to_owned()),
                0x5c => Some("\\\\".to_owned()),
                8 => Some("\\b".to_owned()),
                9 => Some("\\t".to_owned()),
                10 => Some("\\n".to_owned()),
                12 => Some("\\f".to_owned()),
                13 => Some("\\r".to_owned()),
                0..0x20 => Some(format!("\\u{unit:04x}")),
                // Half of a pair on its own is written out.
                0xd800..0xe000 if !paired => Some(format!("\\u{unit:04x}")),
                _ => None,
            };
            match escape {
                Some(escape) => out.extend(escape.encode_utf16()),
                None if paired => {
                    out.extend_from_slice(&units[at..at + 2]);
                    at += 1;
                }
                None => out.push(unit),
            }
            at += 1;
        }
        out.push(u16::from(b'"'));
        self.push(interp, &out)
    }

    /// What is written for `holder[key]`, or `None` for a value that JSON has
    /// no way to say.
    fn prepare(
        &mut self,
        interp: &mut Interp,
        holder: ObjectId,
        key: &[u16],
        mut value: Value,
    ) -> Eval<Option<Value>> {
        if let Value::Object(id) = value {
            let to_json = interp.get(id, &text("toJSON"))?;
            if interp.is_callable(&to_json) {
                let name = Value::String(key.into());
                value = interp.call(&to_json, value, &[name])?;
            }
        }
        if let Some(replacer) = self.replacer.clone() {
            let name = Value::String(key.into());
            value = interp.call(&replacer, Value::Object(holder), &[name, value])?;
        }
        if let Value::Object(id) = value
            && let Kind::Boxed(inner) = &interp.object(id).kind
        {
            value = inner.clone();
        }
        Ok(match value {
            Value::Undefined | Value::Symbol(_) => None,
            value if interp.is_callable(&value) => None,
            value => Some(value),
        })
    }

    fn write(&mut self, interp: &mut Interp, value: Value) -> Eval<()> {
        interp.step(1)?;
        match value {
            Value::Undefined | Value::Null | Value::Symbol(_) => self.raw(interp, "null"),
            Value::Boolean(value) => self.raw(interp, if value { "true" } else { "false" }),
            Value::Number(number) if number.is_finite() => {
                self.raw(interp, &number_to_string(number))
            }
            Value::Number(_) => self.raw(interp, "null"),
            Value::String(units) => self.quoted(interp, &units),
            Value::Object(id) => self.object(interp, id),
        }
    }

    /// The line break and indent before something, if any are wanted.
    fn new_line(&mut self, interp: &mut Interp, levels: usize) -> Eval<()> {
        if self.indent.is_empty() {
            return Ok(());
        }
        let mut line = vec![u16::from(b'\n')];
        for _ in 0..levels {
            line.extend_from_slice(&self.indent);
        }
        self.push(interp, &line)
    }

    fn object(&mut self, interp: &mut Interp, id: ObjectId) -> Eval<()> {
        if self.inside.contains(&id) {
            return Err(interp.type_error("an object that contains itself has no JSON form"));
        }
        if self.inside.len() >= MAX_DEPTH {
            return Err(interp.range_error("the value is nested too deeply"));
        }
        self.inside.push(id);
        let level = self.inside.len();
        let length = match &interp.object(id).kind {
            Kind::Array(elements) => Some(elements.len()),
            _ => None,
        };
        if let Some(length) = length {
            self.raw(interp, "[")?;
            for at in 0..length {
                if at > 0 {
                    self.raw(interp, ",")?;
                }
                self.new_line(interp, level)?;
                let key = text(&at.to_string());
                let value = interp.get(id, &key)?;
                let value = self.prepare(interp, id, &key, value)?;
                self.write(interp, value.unwrap_or(Value::Null))?;
            }
            if length > 0 {
                self.new_line(interp, level - 1)?;
            }
            self.raw(interp, "]")?;
        } else {
            let keys = match &self.wanted {
                Some(wanted) => wanted.iter().map(|k| k.as_slice().into()).collect(),
                None => interp.own_keys(id, true)?,
            };
            self.raw(interp, "{")?;
            let mut written = 0;
            for key in keys {
                let value = interp.get(id, &key)?;
                let Some(value) = self.prepare(interp, id, &key, value)? else {
                    continue;
                };
                if written > 0 {
                    self.raw(interp, ",")?;
                }
                written += 1;
                self.new_line(interp, level)?;
                self.quoted(interp, &key)?;
                self.raw(interp, if self.indent.is_empty() { ":" } else { ": " })?;
                self.write(interp, value)?;
            }
            if written > 0 {
                self.new_line(interp, level - 1)?;
            }
            self.raw(interp, "}")?;
        }
        self.inside.pop();
        Ok(())
    }
}

fn stringify(interp: &mut Interp, _: Value, arguments: &[Value]) -> Eval<Value> {
    let mut writer = Writer {
        out: Vec::new(),
        replacer: None,
        wanted: None,
        indent: Vec::new(),
        inside: Vec::new(),
    };
    let replacer = arg(arguments, 1);
    if interp.is_callable(&replacer) {
        writer.replacer = Some(replacer);
    } else if let Value::Object(id) = replacer
        && let Kind::Array(elements) = &interp.object(id).kind
    {
        let names = elements.clone();
        interp.step(names.len() as u64)?;
        let mut wanted: Vec<Vec<u16>> = Vec::new();
        for name in names.into_iter().flatten() {
            if matches!(name, Value::String(_) | Value::Number(_)) {
                let name = interp.to_string(&name)?.to_vec();
                if !wanted.contains(&name) {
                    interp.step(wanted.len() as u64 >> 4)?;
                    wanted.push(name);
                }
            }
        }
        writer.wanted = Some(wanted);
    }
    writer.indent = match arg(arguments, 2) {
        Value::Number(n) => vec![u16::from(b' '); n.clamp(0.0, 10.0) as usize],
        Value::String(units) => units.iter().copied().take(10).collect(),
        _ => Vec::new(),
    };
    let value = arg(arguments, 0);
    let root = interp.plain();
    interp.define(root, text(""), Property::plain(value.clone()));
    match writer.prepare(interp, root, &text(""), value)? {
        Some(value) => {
            writer.write(interp, value)?;
            interp.string_value(writer.out)
        }
        None => Ok(Value::Undefined),
    }
}
