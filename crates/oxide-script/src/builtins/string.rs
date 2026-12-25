//! `String` and `String.prototype`. Where a pattern is a regular expression,
//! the work is done in `regexp.rs`.

use super::{ITERATOR, Which, arg, array::relative, regexp};
use crate::{
    ast::Text,
    eval::{Eval, Part},
    ops::is_space,
    realm::Interp,
    value::{Kind, Native, Object, ObjectId, Value, lossy, text},
};

/// Where `needle` first is at or after `from`, in time that grows with the two
/// lengths added rather than multiplied.
fn find(haystack: &[u16], needle: &[u16], from: usize) -> Option<usize> {
    if needle.is_empty() {
        return (from <= haystack.len()).then_some(from);
    }
    // How much of the needle still matches after a mismatch at each place.
    let mut fallback = vec![0; needle.len()];
    let mut matched = 0;
    for at in 1..needle.len() {
        while matched > 0 && needle[at] != needle[matched] {
            matched = fallback[matched - 1];
        }
        if needle[at] == needle[matched] {
            matched += 1;
        }
        fallback[at] = matched;
    }
    matched = 0;
    for (at, &unit) in haystack.iter().enumerate().skip(from) {
        while matched > 0 && unit != needle[matched] {
            matched = fallback[matched - 1];
        }
        if unit == needle[matched] {
            matched += 1;
        }
        if matched == needle.len() {
            return Some(at + 1 - matched);
        }
    }
    None
}

impl Interp {
    /// The string a string method was called on.
    fn this_string(&mut self, this: &Value) -> Eval<Text> {
        if this.is_nullish() {
            return Err(self.type_error("a string method was called on nothing"));
        }
        let value = self.to_string(this)?;
        // Most methods read the whole of it.
        self.step(1 + (value.len() as u64 >> 8))?;
        Ok(value)
    }

    /// Text to look for, where a regular expression is not allowed.
    fn plain_text(&mut self, value: &Value) -> Eval<Text> {
        if self.regex_of(value).is_some() {
            return Err(self.type_error("a regular expression cannot be looked for here"));
        }
        self.to_string(value)
    }

    /// A whole number given as an argument.
    fn integer(&mut self, value: &Value) -> Eval<f64> {
        let number = self.to_number(value)?;
        Ok(if number.is_nan() { 0.0 } else { number.trunc() })
    }

    fn strings(&mut self, pieces: Vec<Vec<u16>>) -> Eval<Value> {
        self.check_elements(pieces.len())?;
        self.step(pieces.len() as u64)?;
        let mut list = Vec::with_capacity(pieces.len());
        for piece in pieces {
            list.push(Some(self.string_value(piece)?));
        }
        Ok(Value::Object(self.array(list)))
    }
}

pub(super) fn install(interp: &mut Interp) {
    let prototype = interp.protos.string;
    let native = Native {
        call: |interp, _, arguments| {
            Ok(match arguments.first() {
                None => Value::str(""),
                Some(Value::Symbol(symbol)) => Value::str(&interp.symbol_text(*symbol)),
                Some(value) => Value::String(interp.to_string(value)?),
            })
        },
        construct: Some(|interp, _, arguments| {
            let value = match arguments.first() {
                None => text(""),
                Some(value) => interp.to_string(value)?,
            };
            let proto = Some(interp.protos.string);
            let made = Object::new(proto, Kind::Boxed(Value::String(value)));
            Ok(Value::Object(interp.alloc(made)))
        }),
        name: "String",
        length: 1,
    };
    let string = interp.constructor(native, prototype);
    interp.symbol_method(
        prototype,
        ITERATOR,
        "[Symbol.iterator]",
        0,
        |interp, this, _| {
            if this.is_nullish() {
                return Err(interp.type_error("a string iterator needs a string"));
            }
            let string = interp.to_string(&this)?;
            Ok(interp.new_walker(Value::String(string), Part::Values, Which::String))
        },
    );
    interp.method(string, "fromCharCode", 1, |interp, _, arguments| {
        let mut units = Vec::with_capacity(arguments.len());
        for value in arguments {
            let number = interp.to_number(value)?;
            units.push(crate::ops::to_uint32(number) as u16);
        }
        interp.string_value(units)
    });
    interp.method(string, "raw", 1, |interp, _, arguments| {
        let cooked = interp.to_object(&arg(arguments, 0))?;
        let raw = interp.get(cooked, &text("raw"))?;
        let raw = interp.to_object(&raw)?;
        let length = interp.get(raw, &text("length"))?;
        let length = interp.to_number(&length)?.max(0.0).min(u32::MAX.into()) as u32;
        let mut units = Vec::new();
        for at in 0..length {
            interp.step(1)?;
            let piece = interp.get(raw, &text(&at.to_string()))?;
            units.extend_from_slice(&interp.to_string(&piece)?);
            if at + 1 < length
                && let Some(value) = arguments.get(at as usize + 1)
            {
                units.extend_from_slice(&interp.to_string(value)?);
            }
            interp.check_length(units.len())?;
        }
        interp.string_value(units)
    });
    interp.method(string, "fromCodePoint", 1, |interp, _, arguments| {
        let mut units = Vec::new();
        for value in arguments {
            let number = interp.to_number(value)?;
            let point = (number.fract() == 0.0 && (0.0..=1_114_111.0).contains(&number))
                .then_some(number as u32);
            match point {
                Some(point) if point > 0xffff => {
                    let point = point - 0x10000;
                    units.push(0xd800 + (point >> 10) as u16);
                    units.push(0xdc00 + (point & 0x3ff) as u16);
                }
                Some(point) => units.push(point as u16),
                None => return Err(interp.range_error("not a code point")),
            }
        }
        interp.string_value(units)
    });
    reading(interp, prototype);
    making(interp, prototype);
}

fn reading(interp: &mut Interp, prototype: ObjectId) {
    for name in ["toString", "valueOf"] {
        interp.method(prototype, name, 0, |interp, this, _| {
            let value = match &this {
                Value::Object(id) => match &interp.object(*id).kind {
                    Kind::Boxed(value) => value.clone(),
                    _ => Value::Undefined,
                },
                other => other.clone(),
            };
            match value {
                Value::String(_) => Ok(value),
                _ => Err(interp.type_error("this is not a string")),
            }
        });
    }
    interp.method(prototype, "charAt", 1, |interp, this, arguments| {
        let value = interp.this_string(&this)?;
        let at = interp.integer(&arg(arguments, 0))?;
        let unit = (at >= 0.0).then(|| value.get(at as usize)).flatten();
        Ok(unit.map_or_else(|| Value::str(""), |&u| Value::String([u].into())))
    });
    interp.method(prototype, "at", 1, |interp, this, arguments| {
        let value = interp.this_string(&this)?;
        let mut at = interp.integer(&arg(arguments, 0))?;
        if at < 0.0 {
            at += value.len() as f64;
        }
        let unit = (at >= 0.0).then(|| value.get(at as usize)).flatten();
        Ok(unit.map_or(Value::Undefined, |&u| Value::String([u].into())))
    });
    interp.method(prototype, "charCodeAt", 1, |interp, this, arguments| {
        let value = interp.this_string(&this)?;
        let at = interp.integer(&arg(arguments, 0))?;
        let unit = (at >= 0.0).then(|| value.get(at as usize)).flatten();
        Ok(Value::Number(unit.map_or(f64::NAN, |&u| f64::from(u))))
    });
    interp.method(prototype, "codePointAt", 1, |interp, this, arguments| {
        let value = interp.this_string(&this)?;
        let at = interp.integer(&arg(arguments, 0))?;
        if at < 0.0 || at >= value.len() as f64 {
            return Ok(Value::Undefined);
        }
        let first = char::decode_utf16(value[at as usize..].iter().copied()).next();
        let point = match first {
            Some(Ok(c)) => u32::from(c),
            Some(Err(lone)) => u32::from(lone.unpaired_surrogate()),
            None => return Ok(Value::Undefined),
        };
        Ok(Value::Number(f64::from(point)))
    });
    interp.method(prototype, "indexOf", 1, |interp, this, arguments| {
        let value = interp.this_string(&this)?;
        let wanted = interp.to_string(&arg(arguments, 0))?;
        let from = interp.integer(&arg(arguments, 1))?;
        let from = from.clamp(0.0, value.len() as f64) as usize;
        let found = find(&value, &wanted, from);
        Ok(Value::Number(found.map_or(-1.0, |at| at as f64)))
    });
    interp.method(prototype, "lastIndexOf", 1, |interp, this, arguments| {
        let value = interp.this_string(&this)?;
        let wanted = interp.to_string(&arg(arguments, 0))?;
        let from = interp.to_number(&arg(arguments, 1))?;
        let from = if from.is_nan() {
            value.len()
        } else {
            from.clamp(0.0, value.len() as f64) as usize
        };
        // Searching backwards is searching both reversed.
        let reversed = |units: &[u16]| units.iter().rev().copied().collect::<Vec<_>>();
        let found = value.len().checked_sub(wanted.len()).and_then(|last| {
            let skip = last - from.min(last);
            find(&reversed(&value), &reversed(&wanted), skip).map(|at| last - at)
        });
        Ok(Value::Number(found.map_or(-1.0, |at| at as f64)))
    });
    interp.method(prototype, "includes", 1, |interp, this, arguments| {
        let value = interp.this_string(&this)?;
        let wanted = interp.plain_text(&arg(arguments, 0))?;
        let from = interp.integer(&arg(arguments, 1))?;
        let from = from.clamp(0.0, value.len() as f64) as usize;
        Ok(Value::Boolean(find(&value, &wanted, from).is_some()))
    });
    interp.method(prototype, "startsWith", 1, |interp, this, arguments| {
        let value = interp.this_string(&this)?;
        let wanted = interp.plain_text(&arg(arguments, 0))?;
        let from = relative(interp, &arg(arguments, 1), value.len(), 0)?;
        Ok(Value::Boolean(value[from..].starts_with(&wanted)))
    });
    interp.method(prototype, "endsWith", 1, |interp, this, arguments| {
        let value = interp.this_string(&this)?;
        let wanted = interp.plain_text(&arg(arguments, 0))?;
        let end = relative(interp, &arg(arguments, 1), value.len(), value.len())?;
        Ok(Value::Boolean(value[..end].ends_with(&wanted)))
    });
    interp.method(prototype, "localeCompare", 1, |interp, this, arguments| {
        let value = interp.this_string(&this)?;
        let other = interp.to_string(&arg(arguments, 0))?;
        // By code unit: there are no locales here yet.
        Ok(Value::Number(f64::from(value.cmp(&other) as i8)))
    });
}

fn making(interp: &mut Interp, prototype: ObjectId) {
    interp.method(prototype, "slice", 2, |interp, this, arguments| {
        let value = interp.this_string(&this)?;
        let length = value.len();
        let start = relative(interp, &arg(arguments, 0), length, 0)?;
        let end = relative(interp, &arg(arguments, 1), length, length)?;
        interp.string_value(value[start..end.max(start)].to_vec())
    });
    interp.method(prototype, "substring", 2, |interp, this, arguments| {
        let value = interp.this_string(&this)?;
        let length = value.len();
        let mut place = |argument: Value, missing: usize| {
            Ok(match argument {
                Value::Undefined => missing,
                argument => interp.integer(&argument)?.clamp(0.0, length as f64) as usize,
            })
        };
        let a = place(arg(arguments, 0), 0)?;
        let b = place(arg(arguments, 1), length)?;
        interp.string_value(value[a.min(b)..a.max(b)].to_vec())
    });
    interp.method(prototype, "substr", 2, |interp, this, arguments| {
        let value = interp.this_string(&this)?;
        let length = value.len();
        let start = relative(interp, &arg(arguments, 0), length, 0)?;
        let count = match arg(arguments, 1) {
            Value::Undefined => length,
            count => interp.integer(&count)?.clamp(0.0, length as f64) as usize,
        };
        interp.string_value(value[start..length.min(start + count)].to_vec())
    });
    interp.method(prototype, "toUpperCase", 0, |interp, this, _| {
        let value = interp.this_string(&this)?;
        interp.string_value(text(&lossy(&value).to_uppercase()).to_vec())
    });
    interp.method(prototype, "toLowerCase", 0, |interp, this, _| {
        let value = interp.this_string(&this)?;
        interp.string_value(text(&lossy(&value).to_lowercase()).to_vec())
    });
    interp.method(prototype, "trim", 0, |interp, this, _| {
        let value = interp.this_string(&this)?;
        interp.string_value(text(lossy(&value).trim_matches(is_space)).to_vec())
    });
    interp.method(prototype, "trimStart", 0, |interp, this, _| {
        let value = interp.this_string(&this)?;
        interp.string_value(text(lossy(&value).trim_start_matches(is_space)).to_vec())
    });
    interp.method(prototype, "trimEnd", 0, |interp, this, _| {
        let value = interp.this_string(&this)?;
        interp.string_value(text(lossy(&value).trim_end_matches(is_space)).to_vec())
    });
    interp.method(prototype, "concat", 1, |interp, this, arguments| {
        let mut units = interp.this_string(&this)?.to_vec();
        for value in arguments {
            units.extend_from_slice(&interp.to_string(value)?);
            interp.check_length(units.len())?;
        }
        interp.string_value(units)
    });
    interp.method(prototype, "repeat", 1, |interp, this, arguments| {
        let value = interp.this_string(&this)?;
        let count = interp.integer(&arg(arguments, 0))?;
        if count < 0.0 || count.is_infinite() {
            return Err(interp.range_error("not a count to repeat"));
        }
        if value.is_empty() {
            return Ok(Value::str(""));
        }
        let length = (count * value.len() as f64).min(1e12) as usize;
        interp.check_length(length)?;
        interp.string_value(value.repeat(count as usize))
    });
    for (name, at_start) in [("padStart", true), ("padEnd", false)] {
        let call = if at_start {
            |interp: &mut Interp, this, arguments: &[Value]| pad(interp, &this, arguments, true)
        } else {
            |interp: &mut Interp, this, arguments: &[Value]| pad(interp, &this, arguments, false)
        };
        interp.method(prototype, name, 2, call);
    }
    interp.method(prototype, "split", 2, split);
    interp.method(prototype, "replace", 2, |interp, this, arguments| {
        replace(interp, &this, arguments, false)
    });
    interp.method(prototype, "replaceAll", 2, |interp, this, arguments| {
        replace(interp, &this, arguments, true)
    });
    interp.method(prototype, "match", 1, |interp, this, arguments| {
        let value = interp.this_string(&this)?;
        regexp::string_match(interp, &value, &arg(arguments, 0))
    });
    interp.method(prototype, "matchAll", 1, |interp, this, arguments| {
        let value = interp.this_string(&this)?;
        regexp::string_match_all(interp, &value, &arg(arguments, 0))
    });
    interp.method(prototype, "search", 1, |interp, this, arguments| {
        let value = interp.this_string(&this)?;
        regexp::string_search(interp, &value, &arg(arguments, 0))
    });
}

fn pad(interp: &mut Interp, this: &Value, arguments: &[Value], at_start: bool) -> Eval<Value> {
    let value = interp.this_string(this)?;
    let wanted = interp.integer(&arg(arguments, 0))?.clamp(0.0, 1e12) as usize;
    let filler = match arg(arguments, 1) {
        Value::Undefined => text(" "),
        filler => interp.to_string(&filler)?,
    };
    if wanted <= value.len() || filler.is_empty() {
        return Ok(Value::String(value));
    }
    interp.check_length(wanted)?;
    let padding = filler.iter().copied().cycle().take(wanted - value.len());
    let units = if at_start {
        padding.chain(value.iter().copied()).collect()
    } else {
        value.iter().copied().chain(padding).collect()
    };
    interp.string_value(units)
}

fn split(interp: &mut Interp, this: Value, arguments: &[Value]) -> Eval<Value> {
    let value = interp.this_string(&this)?;
    let limit = match arg(arguments, 1) {
        Value::Undefined => usize::MAX,
        limit => crate::ops::to_uint32(interp.to_number(&limit)?) as usize,
    };
    let between = arg(arguments, 0);
    if let Some((_, regex)) = interp.regex_of(&between) {
        return regexp::split(interp, &value, &regex, limit);
    }
    let mut pieces = Vec::new();
    if matches!(between, Value::Undefined) {
        pieces.push(value.to_vec());
    } else {
        let between = interp.to_string(&between)?;
        if between.is_empty() {
            interp.check_elements(value.len().min(limit))?;
            pieces.extend(value.iter().take(limit).map(|&unit| vec![unit]));
        } else {
            let mut from = 0;
            while let Some(at) = find(&value, &between, from)
                && pieces.len() < limit
            {
                interp.step(1 + (value.len() as u64 >> 12))?;
                pieces.push(value[from..at].to_vec());
                from = at + between.len();
            }
            pieces.push(value[from..].to_vec());
        }
    }
    pieces.truncate(limit);
    interp.strings(pieces)
}

fn replace(interp: &mut Interp, this: &Value, arguments: &[Value], all: bool) -> Eval<Value> {
    let value = interp.this_string(this)?;
    let with = arg(arguments, 1);
    if let Some(found) = interp.regex_of(&arg(arguments, 0)) {
        return regexp::replace(interp, &value, found, &with, all);
    }
    let wanted = interp.to_string(&arg(arguments, 0))?;
    let template = if interp.is_callable(&with) {
        None
    } else {
        Some(interp.to_string(&with)?)
    };
    let mut result = Vec::new();
    let (mut copied, mut from) = (0, 0);
    while let Some(at) = find(&value, &wanted, from) {
        interp.step(1 + (value.len() as u64 >> 12))?;
        result.extend_from_slice(&value[copied..at]);
        match &template {
            Some(template) => {
                let whole = [at, at + wanted.len()];
                regexp::expand(&mut result, template, &value, &whole, &[]);
            }
            None => {
                let found = Value::String(wanted.clone());
                let arguments = [
                    found,
                    Value::Number(at as f64),
                    Value::String(value.clone()),
                ];
                let piece = interp.call(&with, Value::Undefined, &arguments)?;
                result.extend_from_slice(&interp.to_string(&piece)?);
            }
        }
        interp.check_length(result.len())?;
        copied = at + wanted.len();
        // An empty pattern is found between every two units.
        from = copied + usize::from(wanted.is_empty());
        if !all {
            break;
        }
    }
    result.extend_from_slice(&value[copied..]);
    interp.string_value(result)
}
