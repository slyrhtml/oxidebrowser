//! `Map`, `Set`, `WeakMap` and `WeakSet`.
//!
//! Entries are kept in the order they were added. Each gets a number that is
//! never used again, and a loop remembers the number it will look for next,
//! not a place in the list. So entries can be added, deleted and the list
//! squeezed up while a loop is under way, and the loop still sees what the
//! standard says it should.
//!
//! There are no iterators: `keys`, `values` and `entries` give arrays, as
//! `matchAll` does. A collection can be looped over with `of`, spread, and
//! given to `Array.from` and the constructors.
//!
//! Nothing is collected, so a weak collection holds its keys for as long as
//! the realm lives.

use std::collections::HashMap;

use super::arg;
use crate::{
    ast::Text,
    eval::Eval,
    realm::Interp,
    value::{Kind, Native, NativeFn, Object, ObjectId, Property, Slot, Value, text},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Flavor {
    Map,
    Set,
    WeakMap,
    WeakSet,
}

impl Flavor {
    pub fn class(self) -> &'static str {
        self.name()
    }

    fn name(self) -> &'static str {
        match self {
            Flavor::Map => "Map",
            Flavor::Set => "Set",
            Flavor::WeakMap => "WeakMap",
            Flavor::WeakSet => "WeakSet",
        }
    }

    pub fn is_weak(self) -> bool {
        matches!(self, Flavor::WeakMap | Flavor::WeakSet)
    }

    /// Whether entries are a key and a value.
    pub fn has_values(self) -> bool {
        matches!(self, Flavor::Map | Flavor::WeakMap)
    }
}

/// What a key is looked up by: two keys are the same when the standard's
/// "same value zero" says so.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Key {
    Undefined,
    Null,
    Boolean(bool),
    /// The bits of the number, with `-0` as `0` and every `NaN` as one.
    Number(u64),
    String(Text),
    Symbol(crate::value::SymbolId),
    Object(ObjectId),
}

impl Key {
    fn of(value: &Value) -> Key {
        match value {
            Value::Undefined => Key::Undefined,
            Value::Null => Key::Null,
            Value::Boolean(b) => Key::Boolean(*b),
            Value::Number(n) if n.is_nan() => Key::Number(f64::NAN.to_bits()),
            Value::Number(n) if *n == 0.0 => Key::Number(0),
            Value::Number(n) => Key::Number(n.to_bits()),
            Value::String(units) => Key::String(units.clone()),
            Value::Symbol(id) => Key::Symbol(*id),
            Value::Object(id) => Key::Object(*id),
        }
    }
}

#[derive(Debug)]
struct Entry {
    /// Counts up from the first entry ever added, and is never reused.
    number: usize,
    /// `false` once deleted; the list is squeezed up later.
    live: bool,
    key: Value,
    value: Value,
}

/// How many entries a collection of one kind may hold.
const MAX_ENTRIES: usize = 4_000_000;
/// Rough size of an entry, for counting what is held.
pub(crate) const ENTRY_BYTES: usize = 96;
/// A list this short is not worth squeezing.
const SQUEEZE_FROM: usize = 32;

#[derive(Debug)]
pub(crate) struct Collection {
    pub flavor: Flavor,
    /// In the order of their numbers.
    entries: Vec<Entry>,
    /// Where each live key is in `entries`.
    index: HashMap<Key, usize>,
    next_number: usize,
}

impl Collection {
    pub fn new(flavor: Flavor) -> Collection {
        Collection {
            flavor,
            entries: Vec::new(),
            index: HashMap::new(),
            next_number: 0,
        }
    }

    pub fn len(&self) -> usize {
        self.index.len()
    }

    pub fn get(&self, key: &Value) -> Option<&Value> {
        let at = *self.index.get(&Key::of(key))?;
        Some(&self.entries[at].value)
    }

    pub fn has(&self, key: &Value) -> bool {
        self.index.contains_key(&Key::of(key))
    }

    pub fn set(&mut self, key: Value, value: Value) {
        let found = Key::of(&key);
        if let Some(&at) = self.index.get(&found) {
            self.entries[at].value = value;
            return;
        }
        // `-0` is kept as `0`.
        let key = match key {
            Value::Number(n) => Value::Number(if n == 0.0 { 0.0 } else { n }),
            other => other,
        };
        self.index.insert(found, self.entries.len());
        self.entries.push(Entry {
            number: self.next_number,
            live: true,
            key,
            value,
        });
        self.next_number += 1;
    }

    pub fn delete(&mut self, key: &Value) -> bool {
        let Some(at) = self.index.remove(&Key::of(key)) else {
            return false;
        };
        let entry = &mut self.entries[at];
        entry.live = false;
        entry.key = Value::Undefined;
        entry.value = Value::Undefined;
        self.squeeze();
        true
    }

    pub fn clear(&mut self) {
        self.index.clear();
        self.entries.clear();
    }

    /// Drops deleted entries once they are most of the list.
    fn squeeze(&mut self) {
        if self.entries.len() < SQUEEZE_FROM || self.index.len() * 2 > self.entries.len() {
            return;
        }
        self.entries.retain(|entry| entry.live);
        for (at, entry) in self.entries.iter().enumerate() {
            if let Some(place) = self.index.get_mut(&Key::of(&entry.key)) {
                *place = at;
            }
        }
    }

    /// The first live entry numbered `from` or later.
    pub fn next_from(&self, from: usize) -> Option<(usize, &Value, &Value)> {
        let start = self.entries.partition_point(|entry| entry.number < from);
        let entry = self.entries[start..].iter().find(|entry| entry.live)?;
        Some((entry.number, &entry.key, &entry.value))
    }

    /// Roughly what it holds, with the strings that `string` finds new.
    pub fn bytes(&self, string: &mut impl FnMut(&Value) -> usize) -> usize {
        let held = self.entries.len() * ENTRY_BYTES;
        held + self
            .entries
            .iter()
            .map(|entry| string(&entry.key) + string(&entry.value))
            .sum::<usize>()
    }
}

pub(crate) fn install(interp: &mut Interp) {
    let map = prototype(interp, Flavor::Map);
    interp.protos.map = map;
    let set = prototype(interp, Flavor::Set);
    interp.protos.set = set;
    let weak_map = prototype(interp, Flavor::WeakMap);
    interp.protos.weak_map = weak_map;
    let weak_set = prototype(interp, Flavor::WeakSet);
    interp.protos.weak_set = weak_set;

    for on in [map, weak_map] {
        interp.method(on, "get", 1, get);
        interp.method(on, "set", 2, set_entry);
    }
    interp.method(set, "add", 1, add);
    interp.method(weak_set, "add", 1, add);
    for on in [map, set, weak_map, weak_set] {
        interp.method(on, "has", 1, has);
        interp.method(on, "delete", 1, delete);
    }
    for on in [map, set] {
        interp.method(on, "clear", 0, clear);
        interp.method(on, "forEach", 1, for_each);
        interp.method(on, "values", 0, |interp, this, _| {
            list(interp, this, Part::Values)
        });
        interp.method(on, "entries", 0, |interp, this, _| {
            list(interp, this, Part::Entries)
        });
        getter(interp, on, "size", |interp, this, _| {
            let id = this_collection(interp, &this, None)?;
            Ok(Value::Number(collection(interp, id).len() as f64))
        });
    }
    interp.method(map, "keys", 0, |interp, this, _| {
        list(interp, this, Part::Keys)
    });
    // A set's keys are its values.
    interp.method(set, "keys", 0, |interp, this, _| {
        list(interp, this, Part::Values)
    });
}

/// Makes one of the four constructors and the object its collections inherit
/// from.
fn prototype(interp: &mut Interp, flavor: Flavor) -> ObjectId {
    let proto = interp.plain();
    let construct: NativeFn = match flavor {
        Flavor::Map => |interp, _, arguments| make(interp, Flavor::Map, arguments),
        Flavor::Set => |interp, _, arguments| make(interp, Flavor::Set, arguments),
        Flavor::WeakMap => |interp, _, arguments| make(interp, Flavor::WeakMap, arguments),
        Flavor::WeakSet => |interp, _, arguments| make(interp, Flavor::WeakSet, arguments),
    };
    let name = flavor.name();
    let call: NativeFn = match flavor {
        Flavor::Map => |interp, _, _| Err(needs_new(interp, "Map")),
        Flavor::Set => |interp, _, _| Err(needs_new(interp, "Set")),
        Flavor::WeakMap => |interp, _, _| Err(needs_new(interp, "WeakMap")),
        Flavor::WeakSet => |interp, _, _| Err(needs_new(interp, "WeakSet")),
    };
    let native = Native {
        call,
        construct: Some(construct),
        name,
        length: 0,
    };
    interp.constructor(native, proto);
    proto
}

fn needs_new(interp: &mut Interp, name: &str) -> crate::eval::Abort {
    interp.type_error(format!("the constructor {name} needs `new`"))
}

fn proto_of(interp: &Interp, flavor: Flavor) -> ObjectId {
    match flavor {
        Flavor::Map => interp.protos.map,
        Flavor::Set => interp.protos.set,
        Flavor::WeakMap => interp.protos.weak_map,
        Flavor::WeakSet => interp.protos.weak_set,
    }
}

/// `new Map(entries)`, `new Set(values)` and the weak two.
fn make(interp: &mut Interp, flavor: Flavor, arguments: &[Value]) -> Eval<Value> {
    let proto = Some(proto_of(interp, flavor));
    interp.charge(ENTRY_BYTES);
    let id = interp.alloc(Object::new(
        proto,
        Kind::Collection(Box::new(Collection::new(flavor))),
    ));
    let source = arg(arguments, 0);
    if source.is_nullish() {
        return Ok(Value::Object(id));
    }
    let mut items = Vec::new();
    interp.spread_into(&source, &mut items)?;
    for item in items {
        if flavor.has_values() {
            let Value::Object(pair) = item else {
                return Err(interp.type_error("each entry of a Map is a key and a value"));
            };
            let key = interp.get(pair, &text("0"))?;
            let value = interp.get(pair, &text("1"))?;
            insert(interp, id, key, value)?;
        } else {
            insert(interp, id, item, Value::Undefined)?;
        }
    }
    Ok(Value::Object(id))
}

fn insert(interp: &mut Interp, id: ObjectId, key: Value, value: Value) -> Eval<()> {
    let flavor = collection(interp, id).flavor;
    if flavor.is_weak() && !matches!(key, Value::Object(_)) {
        return Err(interp.type_error(format!("a {} can only hold objects", flavor.name())));
    }
    if collection(interp, id).len() >= MAX_ENTRIES && !collection(interp, id).has(&key) {
        return Err(interp.range_error("the collection is too big"));
    }
    interp.charge(ENTRY_BYTES);
    collection_mut(interp, id).set(key, value);
    Ok(())
}

fn collection(interp: &Interp, id: ObjectId) -> &Collection {
    match &interp.object(id).kind {
        Kind::Collection(collection) => collection,
        _ => unreachable!("checked by this_collection"),
    }
}

fn collection_mut(interp: &mut Interp, id: ObjectId) -> &mut Collection {
    match &mut interp.object_mut(id).kind {
        Kind::Collection(collection) => collection,
        _ => unreachable!("checked by this_collection"),
    }
}

/// `this`, if it is a collection, and one of the kinds that has the method
/// when `wanted` says so.
fn this_collection(
    interp: &mut Interp,
    this: &Value,
    wanted: Option<fn(Flavor) -> bool>,
) -> Eval<ObjectId> {
    if let Value::Object(id) = this
        && let Kind::Collection(held) = &interp.object(*id).kind
        && wanted.is_none_or(|ok| ok(held.flavor))
    {
        return Ok(*id);
    }
    Err(interp.type_error("this is not the kind of collection the method is for"))
}

fn get(interp: &mut Interp, this: Value, arguments: &[Value]) -> Eval<Value> {
    let id = this_collection(interp, &this, Some(Flavor::has_values))?;
    let found = collection(interp, id).get(&arg(arguments, 0));
    Ok(found.cloned().unwrap_or(Value::Undefined))
}

fn set_entry(interp: &mut Interp, this: Value, arguments: &[Value]) -> Eval<Value> {
    let id = this_collection(interp, &this, Some(Flavor::has_values))?;
    insert(interp, id, arg(arguments, 0), arg(arguments, 1))?;
    Ok(this)
}

fn add(interp: &mut Interp, this: Value, arguments: &[Value]) -> Eval<Value> {
    let id = this_collection(interp, &this, Some(|f| !f.has_values()))?;
    insert(interp, id, arg(arguments, 0), Value::Undefined)?;
    Ok(this)
}

fn has(interp: &mut Interp, this: Value, arguments: &[Value]) -> Eval<Value> {
    let id = this_collection(interp, &this, None)?;
    Ok(Value::Boolean(
        collection(interp, id).has(&arg(arguments, 0)),
    ))
}

fn delete(interp: &mut Interp, this: Value, arguments: &[Value]) -> Eval<Value> {
    let id = this_collection(interp, &this, None)?;
    Ok(Value::Boolean(
        collection_mut(interp, id).delete(&arg(arguments, 0)),
    ))
}

fn clear(interp: &mut Interp, this: Value, _: &[Value]) -> Eval<Value> {
    let id = this_collection(interp, &this, Some(|f| !f.is_weak()))?;
    collection_mut(interp, id).clear();
    Ok(Value::Undefined)
}

/// `forEach(callback, thisArg)`: sees entries added while it runs, and not
/// those deleted before it gets to them.
fn for_each(interp: &mut Interp, this: Value, arguments: &[Value]) -> Eval<Value> {
    let id = this_collection(interp, &this, Some(|f| !f.is_weak()))?;
    let each = arg(arguments, 0);
    if !interp.is_callable(&each) {
        return Err(interp.type_error("`forEach` needs a function"));
    }
    let this_arg = arg(arguments, 1);
    let is_map = collection(interp, id).flavor.has_values();
    let mut from = 0;
    loop {
        interp.step(1)?;
        let Some((number, key, value)) = collection(interp, id).next_from(from) else {
            return Ok(Value::Undefined);
        };
        let (key, value) = (key.clone(), value.clone());
        from = number + 1;
        let first = if is_map { value } else { key.clone() };
        interp.call(&each, this_arg.clone(), &[first, key, this.clone()])?;
    }
}

#[derive(Clone, Copy)]
enum Part {
    Keys,
    Values,
    Entries,
}

/// What `keys`, `values` and `entries` give: arrays, there being no iterators.
fn list(interp: &mut Interp, this: Value, part: Part) -> Eval<Value> {
    let id = this_collection(interp, &this, Some(|f| !f.is_weak()))?;
    let is_map = collection(interp, id).flavor.has_values();
    let length = collection(interp, id).len();
    interp.step(length as u64)?;
    let mut shown = Vec::with_capacity(length);
    let mut from = 0;
    while let Some((number, key, value)) = collection(interp, id).next_from(from) {
        from = number + 1;
        let (key, value) = (key.clone(), value.clone());
        let value = if is_map { value } else { key.clone() };
        shown.push(match part {
            Part::Keys => key,
            Part::Values => value,
            Part::Entries => Value::Object(interp.array(vec![Some(key), Some(value)])),
        });
    }
    let elements = shown.into_iter().map(Some).collect();
    Ok(Value::Object(interp.array(elements)))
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

impl Interp {
    /// What a `for...of` over a collection gives next, and the number to ask
    /// for after it. `None` at the end, or for a collection that cannot be
    /// looped over.
    pub(crate) fn next_entry(
        &mut self,
        id: ObjectId,
        from: usize,
    ) -> Option<Option<(usize, Value)>> {
        let Kind::Collection(held) = &self.object(id).kind else {
            return None;
        };
        if held.flavor.is_weak() {
            return None;
        }
        let Some((number, key, value)) = held.next_from(from) else {
            return Some(None);
        };
        let (key, value) = (key.clone(), value.clone());
        let item = if held.flavor.has_values() {
            Value::Object(self.array(vec![Some(key), Some(value)]))
        } else {
            key
        };
        Some(Some((number + 1, item)))
    }
}
