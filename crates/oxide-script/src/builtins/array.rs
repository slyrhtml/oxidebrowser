//! `Array` and `Array.prototype`.
//!
//! The methods that only read work on anything with a `length`, such as
//! `arguments`. Those that change what they are called on need an array.

use std::cmp::Ordering;

use super::{Which, arg};
use crate::{
    ast::Text,
    eval::{Eval, Part},
    ops::{MAX_LENGTH, strict_equals, truth},
    realm::Interp,
    value::{Kind, Native, NativeFn, ObjectId, Value, text},
};

/// Where a start or end argument points in a list of `length`, counting from
/// the end when it is negative.
pub(super) fn relative(
    interp: &mut Interp,
    value: &Value,
    length: usize,
    missing: usize,
) -> Eval<usize> {
    if matches!(value, Value::Undefined) {
        return Ok(missing);
    }
    let number = interp.to_number(value)?.trunc();
    Ok(if number.is_nan() {
        0
    } else if number < 0.0 {
        (length as f64 + number).max(0.0) as usize
    } else {
        number.min(length as f64) as usize
    })
}

pub(super) fn install(interp: &mut Interp) {
    let prototype = interp.protos.array;
    let make: NativeFn = |interp, _, arguments| {
        let elements = match arguments {
            [Value::Number(length)] => {
                let made = interp.array(Vec::new());
                interp.set_length(made, &Value::Number(*length))?;
                return Ok(Value::Object(made));
            }
            _ => arguments.iter().cloned().map(Some).collect(),
        };
        Ok(Value::Object(interp.array(elements)))
    };
    let native = Native {
        call: make,
        construct: Some(make),
        name: "Array",
        length: 1,
    };
    let array = interp.constructor(native, prototype);
    interp.method(array, "isArray", 1, |interp, _, arguments| {
        let is = arg(arguments, 0)
            .object()
            .is_some_and(|id| matches!(interp.object(id).kind, Kind::Array(_)));
        Ok(Value::Boolean(is))
    });
    interp.method(array, "of", 0, |interp, _, arguments| {
        let elements = arguments.iter().cloned().map(Some).collect();
        Ok(Value::Object(interp.array(elements)))
    });
    interp.method(array, "from", 1, from);
    interp.method(prototype, "keys", 0, |interp, this, _| {
        walk(interp, this, Part::Keys)
    });
    interp.method(prototype, "entries", 0, |interp, this, _| {
        walk(interp, this, Part::Entries)
    });
    interp.iterator_method(prototype, "values", 0, |interp, this, _| {
        walk(interp, this, Part::Values)
    });

    changing(interp, prototype);
    reading(interp, prototype);
    calling(interp, prototype);
}

/// `keys`, `values` and `entries`, which go through anything with a length.
fn walk(interp: &mut Interp, this: Value, part: Part) -> Eval<Value> {
    let id = interp.to_object(&this)?;
    Ok(interp.new_walker(Value::Object(id), part, Which::Array))
}

fn from(interp: &mut Interp, _: Value, arguments: &[Value]) -> Eval<Value> {
    let source = arg(arguments, 0);
    let each = arg(arguments, 1);
    let mut list = interp.iterable_list(&source)?;
    if !matches!(each, Value::Undefined) {
        for (at, value) in list.iter_mut().enumerate() {
            let arguments = [value.clone(), Value::Number(at as f64)];
            *value = interp.call(&each, Value::Undefined, &arguments)?;
        }
    }
    let elements = list.into_iter().map(Some).collect();
    Ok(Value::Object(interp.array(elements)))
}

impl Interp {
    /// What something that can be looped over gives, or if it cannot be, the
    /// values of what has a `length`.
    pub(crate) fn iterable_list(&mut self, source: &Value) -> Eval<Vec<Value>> {
        if self.is_iterable(source)? {
            let mut list = Vec::new();
            self.spread_into(source, &mut list)?;
            return Ok(list);
        }
        self.list_from(source)
    }

    /// The values of an array, a string or anything with a `length`.
    pub(crate) fn list_from(&mut self, source: &Value) -> Eval<Vec<Value>> {
        if let Value::String(units) = source {
            let characters: Vec<_> = char::decode_utf16(units.iter().copied())
                .map(|c| match c {
                    Ok(c) => Value::str(c.encode_utf8(&mut [0; 4])),
                    Err(lone) => Value::String([lone.unpaired_surrogate()].into()),
                })
                .collect();
            self.check_elements(characters.len())?;
            self.step(characters.len() as u64)?;
            self.charge(characters.len() * 32);
            return Ok(characters);
        }
        let id = self.to_object(source)?;
        let length = self.length_of(id)?;
        self.check_elements(length)?;
        let mut list = Vec::new();
        for at in 0..length {
            self.step(1)?;
            self.charge(24);
            list.push(self.element(id, at)?.unwrap_or(Value::Undefined));
        }
        Ok(list)
    }

    /// The element at `at`, or `None` for a hole.
    fn element(&mut self, id: ObjectId, at: usize) -> Eval<Option<Value>> {
        if let Kind::Array(elements) = &self.object(id).kind {
            return Ok(elements.get(at).cloned().flatten());
        }
        let key = text(&at.to_string());
        if self.has_property(id, &key) {
            return self.get(id, &key).map(Some);
        }
        Ok(None)
    }

    /// The elements of the array a method that changes it was called on.
    fn elements(&mut self, this: &Value) -> Eval<&mut Vec<Option<Value>>> {
        let id = this.object().filter(|&id| {
            let object = self.object(id);
            !object.frozen && matches!(object.kind, Kind::Array(_))
        });
        let Some(id) = id else {
            return Err(
                self.type_error("this method changes an array, and needs one it may change")
            );
        };
        match &mut self.object_mut(id).kind {
            Kind::Array(elements) => Ok(elements),
            _ => unreachable!("checked above"),
        }
    }

    /// Charges for moving the elements of an array about.
    fn moved(&mut self, this: &Value) -> Eval<usize> {
        let length = self.elements(this)?.len();
        self.step(length as u64 >> 6)?;
        Ok(length)
    }
}

/// The methods that change an array.
fn changing(interp: &mut Interp, prototype: ObjectId) {
    interp.method(prototype, "push", 1, |interp, this, arguments| {
        let length = interp.elements(&this)?.len() + arguments.len();
        interp.check_elements(length)?;
        interp.charge(arguments.len() * 24);
        interp
            .elements(&this)?
            .extend(arguments.iter().cloned().map(Some));
        Ok(Value::Number(length as f64))
    });
    interp.method(prototype, "pop", 0, |interp, this, _| {
        let last = interp.elements(&this)?.pop();
        Ok(last.flatten().unwrap_or(Value::Undefined))
    });
    interp.method(prototype, "shift", 0, |interp, this, _| {
        if interp.moved(&this)? == 0 {
            return Ok(Value::Undefined);
        }
        let first = interp.elements(&this)?.remove(0);
        Ok(first.unwrap_or(Value::Undefined))
    });
    interp.method(prototype, "unshift", 1, |interp, this, arguments| {
        let length = interp.moved(&this)? + arguments.len();
        interp.check_elements(length)?;
        interp.charge(arguments.len() * 24);
        interp
            .elements(&this)?
            .splice(0..0, arguments.iter().cloned().map(Some));
        Ok(Value::Number(length as f64))
    });
    interp.method(prototype, "splice", 2, |interp, this, arguments| {
        let length = interp.moved(&this)?;
        let start = relative(interp, &arg(arguments, 0), length, 0)?;
        let count = match arguments.len() {
            0 => 0,
            1 => length - start,
            _ => {
                let count = interp.to_number(&arguments[1])?;
                (count.max(0.0) as usize).min(length - start)
            }
        };
        let added = arguments.get(2..).unwrap_or_default();
        interp.check_elements(length - count + added.len())?;
        interp.charge(added.len() * 24);
        // A conversion above may have run script that changed the array.
        let elements = interp.elements(&this)?;
        let start = start.min(elements.len());
        let end = (start + count).min(elements.len());
        let removed: Vec<_> = elements
            .splice(start..end, added.iter().cloned().map(Some))
            .collect();
        Ok(Value::Object(interp.array(removed)))
    });
    interp.method(prototype, "reverse", 0, |interp, this, _| {
        interp.moved(&this)?;
        interp.elements(&this)?.reverse();
        Ok(this)
    });
    interp.method(prototype, "fill", 1, |interp, this, arguments| {
        let length = interp.moved(&this)?;
        let start = relative(interp, &arg(arguments, 1), length, 0)?;
        let end = relative(interp, &arg(arguments, 2), length, length)?;
        let elements = interp.elements(&this)?;
        let end = end.min(elements.len());
        if start < end {
            elements[start..end].fill(Some(arg(arguments, 0)));
        }
        Ok(this)
    });
    interp.method(prototype, "sort", 1, sort);
}

fn sort(interp: &mut Interp, this: Value, arguments: &[Value]) -> Eval<Value> {
    let by = arg(arguments, 0);
    if !matches!(by, Value::Undefined) && !interp.is_callable(&by) {
        return Err(interp.type_error("`sort` compares with a function"));
    }
    let length = interp.moved(&this)?;
    let elements = interp.elements(&this)?;
    // `undefined` goes to the end, and holes after it, without being compared.
    let holes = elements.iter().filter(|e| e.is_none()).count();
    let mut values: Vec<_> = elements.iter().flatten().cloned().collect();
    values.retain(|v| !matches!(v, Value::Undefined));
    let undefined = length - holes - values.len();
    let sorted = interp.merge_sort(values, &by)?;
    let elements = interp.elements(&this)?;
    elements.clear();
    elements.extend(sorted.into_iter().map(Some));
    elements.extend((0..undefined).map(|_| Some(Value::Undefined)));
    elements.resize(length, None);
    Ok(this)
}

impl Interp {
    /// A sort that keeps equal values in their order and copes with a compare
    /// function that makes no sense, which Rust's sort may panic on.
    fn merge_sort(&mut self, values: Vec<Value>, by: &Value) -> Eval<Vec<Value>> {
        let mut from = values;
        let mut width = 1;
        while width < from.len() {
            let mut into = Vec::with_capacity(from.len());
            for pair in from.chunks(width * 2) {
                let (left, right) = pair.split_at(width.min(pair.len()));
                let (mut a, mut b) = (0, 0);
                while a < left.len() && b < right.len() {
                    self.step(1)?;
                    if self.order(&left[a], &right[b], by)? == Ordering::Greater {
                        into.push(right[b].clone());
                        b += 1;
                    } else {
                        into.push(left[a].clone());
                        a += 1;
                    }
                }
                into.extend_from_slice(&left[a..]);
                into.extend_from_slice(&right[b..]);
            }
            from = into;
            width *= 2;
        }
        Ok(from)
    }

    fn order(&mut self, a: &Value, b: &Value, by: &Value) -> Eval<Ordering> {
        if matches!(by, Value::Undefined) {
            let (a, b) = (self.to_string(a)?, self.to_string(b)?);
            self.step(a.len().min(b.len()) as u64 >> 8)?;
            return Ok(a.cmp(&b));
        }
        let result = self.call(by, Value::Undefined, &[a.clone(), b.clone()])?;
        let result = self.to_number(&result)?;
        Ok(result.partial_cmp(&0.0).unwrap_or(Ordering::Equal))
    }

    /// The elements written one after another with `between` between them.
    fn join(&mut self, id: ObjectId, between: &[u16]) -> Eval<Value> {
        // An array found inside itself is left out.
        if self.joining.contains(&id) {
            return Ok(Value::str(""));
        }
        self.joining.push(id);
        let joined = self.join_elements(id, between);
        self.joining.pop();
        joined
    }

    fn join_elements(&mut self, id: ObjectId, between: &[u16]) -> Eval<Value> {
        let length = self.length_of(id)?;
        let mut units: Vec<u16> = Vec::new();
        for at in 0..length {
            self.step(1)?;
            if at > 0 {
                units.extend_from_slice(between);
            }
            if let Some(element) = self.element(id, at)?
                && !element.is_nullish()
            {
                units.extend_from_slice(&self.to_string(&element)?);
            }
            self.check_length(units.len().min(MAX_LENGTH + 1))?;
        }
        self.string_value(units)
    }

    /// The object and length of what a reading method was called on.
    fn read_list(&mut self, this: &Value) -> Eval<(ObjectId, usize)> {
        let id = self.to_object(this)?;
        let length = self.length_of(id)?;
        Ok((id, length))
    }

    /// Where `wanted` is, searching the positions given. `includes` finds
    /// `NaN` and reads holes as `undefined`, and `indexOf` does neither.
    fn search(
        &mut self,
        id: ObjectId,
        wanted: &Value,
        positions: impl Iterator<Item = usize>,
        includes: bool,
    ) -> Eval<Option<usize>> {
        let is_nan = |v: &Value| matches!(v, Value::Number(n) if n.is_nan());
        for at in positions {
            self.step(1)?;
            let element = match self.element(id, at)? {
                Some(element) => element,
                None if includes => Value::Undefined,
                None => continue,
            };
            self.weigh(&element)?;
            if strict_equals(&element, wanted) || includes && is_nan(&element) && is_nan(wanted) {
                return Ok(Some(at));
            }
        }
        Ok(None)
    }
}

/// The methods that only read.
fn reading(interp: &mut Interp, prototype: ObjectId) {
    interp.method(prototype, "join", 1, |interp, this, arguments| {
        let between: Text = match arg(arguments, 0) {
            Value::Undefined => text(","),
            between => interp.to_string(&between)?,
        };
        let id = interp.to_object(&this)?;
        interp.join(id, &between)
    });
    interp.method(prototype, "toString", 0, |interp, this, _| {
        let id = interp.to_object(&this)?;
        interp.join(id, &text(","))
    });
    interp.method(prototype, "slice", 2, |interp, this, arguments| {
        let (id, length) = interp.read_list(&this)?;
        let start = relative(interp, &arg(arguments, 0), length, 0)?;
        let end = relative(interp, &arg(arguments, 1), length, length)?;
        interp.check_elements(end.saturating_sub(start))?;
        let mut slice = Vec::new();
        for at in start..end {
            interp.step(1)?;
            slice.push(interp.element(id, at)?);
        }
        Ok(Value::Object(interp.array(slice)))
    });
    interp.method(prototype, "concat", 1, |interp, this, arguments| {
        let mut all = Vec::new();
        for value in std::iter::once(&this).chain(arguments) {
            match value.object().map(|id| &interp.object(id).kind) {
                Some(Kind::Array(elements)) => {
                    interp.check_elements(all.len() + elements.len())?;
                    let Some(Kind::Array(elements)) =
                        value.object().map(|id| &interp.object(id).kind)
                    else {
                        continue;
                    };
                    all.extend_from_slice(elements);
                }
                _ => all.push(Some(value.clone())),
            }
            interp.step(1 + (all.len() as u64 >> 8))?;
            interp.check_elements(all.len())?;
        }
        Ok(Value::Object(interp.array(all)))
    });
    interp.method(prototype, "at", 1, |interp, this, arguments| {
        let (id, length) = interp.read_list(&this)?;
        let mut at = interp.to_number(&arg(arguments, 0))?.trunc();
        if at.is_nan() {
            at = 0.0;
        }
        if at < 0.0 {
            at += length as f64;
        }
        if at < 0.0 || at >= length as f64 {
            return Ok(Value::Undefined);
        }
        Ok(interp.element(id, at as usize)?.unwrap_or(Value::Undefined))
    });
    interp.method(prototype, "indexOf", 1, |interp, this, arguments| {
        let (id, length) = interp.read_list(&this)?;
        let start = relative(interp, &arg(arguments, 1), length, 0)?;
        let found = interp.search(id, &arg(arguments, 0), start..length, false)?;
        Ok(Value::Number(found.map_or(-1.0, |at| at as f64)))
    });
    interp.method(prototype, "lastIndexOf", 1, |interp, this, arguments| {
        let (id, length) = interp.read_list(&this)?;
        let end = match arguments.get(1) {
            None => length,
            Some(from) => {
                let from = interp.to_number(from)?.trunc();
                let from = if from < 0.0 {
                    from + length as f64
                } else {
                    from
                };
                (from + 1.0).clamp(0.0, length as f64) as usize
            }
        };
        let found = interp.search(id, &arg(arguments, 0), (0..end).rev(), false)?;
        Ok(Value::Number(found.map_or(-1.0, |at| at as f64)))
    });
    interp.method(prototype, "includes", 1, |interp, this, arguments| {
        let (id, length) = interp.read_list(&this)?;
        let start = relative(interp, &arg(arguments, 1), length, 0)?;
        let found = interp.search(id, &arg(arguments, 0), start..length, true)?;
        Ok(Value::Boolean(found.is_some()))
    });
    interp.method(prototype, "flat", 0, |interp, this, arguments| {
        let depth = match arg(arguments, 0) {
            Value::Undefined => 1.0,
            depth => interp.to_number(&depth)?,
        };
        let (id, _) = interp.read_list(&this)?;
        let mut flat = Vec::new();
        interp.flatten(id, depth, &mut flat)?;
        Ok(Value::Object(interp.array(flat)))
    });
}

impl Interp {
    fn flatten(&mut self, id: ObjectId, depth: f64, into: &mut Vec<Option<Value>>) -> Eval<()> {
        for at in 0..self.length_of(id)? {
            self.step(1)?;
            let Some(element) = self.element(id, at)? else {
                continue;
            };
            let inner = element
                .object()
                .filter(|&id| matches!(self.object(id).kind, Kind::Array(_)));
            match inner {
                Some(inner) if depth >= 1.0 => {
                    if self.too_deep() {
                        return Err(self.range_error("too much recursion"));
                    }
                    self.calls += 1;
                    let flattened = self.flatten(inner, depth - 1.0, into);
                    self.calls -= 1;
                    flattened?;
                }
                _ => {
                    self.check_elements(into.len() + 1)?;
                    self.charge(24);
                    into.push(Some(element));
                }
            }
        }
        Ok(())
    }
}

/// What a method that calls a function for each element was given.
struct Each {
    list: ObjectId,
    length: usize,
    function: Value,
    this: Value,
}

impl Each {
    fn new(interp: &mut Interp, this: &Value, arguments: &[Value]) -> Eval<Each> {
        let (list, length) = interp.read_list(this)?;
        let function = arg(arguments, 0);
        if !interp.is_callable(&function) {
            return Err(interp.type_error("this method needs a function"));
        }
        Ok(Each {
            list,
            length,
            function,
            this: arg(arguments, 1),
        })
    }

    fn call(&self, interp: &mut Interp, element: Value, at: usize) -> Eval<Value> {
        let arguments = [element, Value::Number(at as f64), Value::Object(self.list)];
        interp.call(&self.function, self.this.clone(), &arguments)
    }

    /// The first element the function accepts, going the way `positions` does.
    fn find(
        &self,
        interp: &mut Interp,
        positions: impl Iterator<Item = usize>,
    ) -> Eval<Option<(usize, Value)>> {
        for at in positions {
            interp.step(1)?;
            let element = interp.element(self.list, at)?.unwrap_or(Value::Undefined);
            if truth(&self.call(interp, element.clone(), at)?) {
                return Ok(Some((at, element)));
            }
        }
        Ok(None)
    }
}

/// The methods that call a function for each element.
fn calling(interp: &mut Interp, prototype: ObjectId) {
    interp.method(prototype, "forEach", 1, |interp, this, arguments| {
        let each = Each::new(interp, &this, arguments)?;
        for at in 0..each.length {
            interp.step(1)?;
            if let Some(element) = interp.element(each.list, at)? {
                each.call(interp, element, at)?;
            }
        }
        Ok(Value::Undefined)
    });
    interp.method(prototype, "map", 1, |interp, this, arguments| {
        let each = Each::new(interp, &this, arguments)?;
        interp.check_elements(each.length)?;
        let mut mapped = Vec::new();
        for at in 0..each.length {
            interp.step(1)?;
            mapped.push(match interp.element(each.list, at)? {
                Some(element) => Some(each.call(interp, element, at)?),
                None => None,
            });
        }
        Ok(Value::Object(interp.array(mapped)))
    });
    interp.method(prototype, "flatMap", 1, |interp, this, arguments| {
        let each = Each::new(interp, &this, arguments)?;
        let mut mapped = Vec::new();
        for at in 0..each.length {
            interp.step(1)?;
            if let Some(element) = interp.element(each.list, at)? {
                let result = each.call(interp, element, at)?;
                match result.object().map(|id| (id, &interp.object(id).kind)) {
                    Some((id, Kind::Array(_))) => interp.flatten(id, 0.0, &mut mapped)?,
                    _ => mapped.push(Some(result)),
                }
                interp.check_elements(mapped.len())?;
            }
        }
        Ok(Value::Object(interp.array(mapped)))
    });
    interp.method(prototype, "filter", 1, |interp, this, arguments| {
        let each = Each::new(interp, &this, arguments)?;
        let mut kept = Vec::new();
        for at in 0..each.length {
            interp.step(1)?;
            if let Some(element) = interp.element(each.list, at)?
                && truth(&each.call(interp, element.clone(), at)?)
            {
                interp.check_elements(kept.len() + 1)?;
                interp.charge(24);
                kept.push(Some(element));
            }
        }
        Ok(Value::Object(interp.array(kept)))
    });
    interp.method(prototype, "some", 1, |interp, this, arguments| {
        let each = Each::new(interp, &this, arguments)?;
        for at in 0..each.length {
            interp.step(1)?;
            if let Some(element) = interp.element(each.list, at)?
                && truth(&each.call(interp, element, at)?)
            {
                return Ok(Value::Boolean(true));
            }
        }
        Ok(Value::Boolean(false))
    });
    interp.method(prototype, "every", 1, |interp, this, arguments| {
        let each = Each::new(interp, &this, arguments)?;
        for at in 0..each.length {
            interp.step(1)?;
            if let Some(element) = interp.element(each.list, at)?
                && !truth(&each.call(interp, element, at)?)
            {
                return Ok(Value::Boolean(false));
            }
        }
        Ok(Value::Boolean(true))
    });
    interp.method(prototype, "find", 1, |interp, this, arguments| {
        let each = Each::new(interp, &this, arguments)?;
        let found = each.find(interp, 0..each.length)?;
        Ok(found.map_or(Value::Undefined, |(_, element)| element))
    });
    interp.method(prototype, "findIndex", 1, |interp, this, arguments| {
        let each = Each::new(interp, &this, arguments)?;
        let found = each.find(interp, 0..each.length)?;
        Ok(Value::Number(found.map_or(-1.0, |(at, _)| at as f64)))
    });
    interp.method(prototype, "findLast", 1, |interp, this, arguments| {
        let each = Each::new(interp, &this, arguments)?;
        let found = each.find(interp, (0..each.length).rev())?;
        Ok(found.map_or(Value::Undefined, |(_, element)| element))
    });
    interp.method(prototype, "findLastIndex", 1, |interp, this, arguments| {
        let each = Each::new(interp, &this, arguments)?;
        let found = each.find(interp, (0..each.length).rev())?;
        Ok(Value::Number(found.map_or(-1.0, |(at, _)| at as f64)))
    });
    interp.method(prototype, "reduce", 1, |interp, this, arguments| {
        let each = Each::new(interp, &this, arguments)?;
        reduce(interp, &each, arguments, 0..each.length)
    });
    interp.method(prototype, "reduceRight", 1, |interp, this, arguments| {
        let each = Each::new(interp, &this, arguments)?;
        reduce(interp, &each, arguments, (0..each.length).rev())
    });
}

fn reduce(
    interp: &mut Interp,
    each: &Each,
    arguments: &[Value],
    positions: impl Iterator<Item = usize>,
) -> Eval<Value> {
    let mut total = arguments.get(1).cloned();
    for at in positions {
        interp.step(1)?;
        let Some(element) = interp.element(each.list, at)? else {
            continue;
        };
        total = Some(match total {
            None => element,
            Some(total) => {
                let index = Value::Number(at as f64);
                let arguments = [total, element, index, Value::Object(each.list)];
                interp.call(&each.function, Value::Undefined, &arguments)?
            }
        });
    }
    match total {
        Some(total) => Ok(total),
        None => Err(interp.type_error("nothing to reduce, and no first value given")),
    }
}
