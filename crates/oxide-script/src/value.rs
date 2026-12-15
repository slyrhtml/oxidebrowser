//! Values, objects and scopes. Objects and scopes live in the realm's lists
//! and are named by their place in them, so a script can tie them into any
//! shape without Rust ownership getting in the way.

use std::{collections::HashMap, sync::Arc};

use crate::{
    ast::{Function, Name, Text},
    builtins::{Collection, PromiseData, Walker},
    eval::Eval,
    realm::Interp,
    regexp::Regex,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct ObjectId(pub u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ScopeId(pub u32);

/// A symbol, named by its place in the realm's list of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct SymbolId(pub u32);

#[derive(Debug, Clone)]
pub(crate) enum Value {
    Undefined,
    Null,
    Boolean(bool),
    Number(f64),
    String(Text),
    Symbol(SymbolId),
    Object(ObjectId),
}

impl Value {
    pub fn str(value: &str) -> Value {
        Value::String(text(value))
    }

    pub fn is_nullish(&self) -> bool {
        matches!(self, Value::Undefined | Value::Null)
    }

    pub fn object(&self) -> Option<ObjectId> {
        match self {
            Value::Object(id) => Some(*id),
            _ => None,
        }
    }
}

pub(crate) fn text(value: &str) -> Text {
    value.encode_utf16().collect::<Vec<_>>().into()
}

pub(crate) fn lossy(value: &[u16]) -> String {
    String::from_utf16_lossy(value)
}

/// A property name that is an array index, as one.
pub(crate) fn index_of(key: &[u16]) -> Option<u32> {
    if key.is_empty() || key.len() > 10 || key.len() > 1 && key[0] == u16::from(b'0') {
        return None;
    }
    let mut index = 0u64;
    for &unit in key {
        let digit = unit.wrapping_sub(u16::from(b'0'));
        if digit > 9 {
            return None;
        }
        index = index * 10 + u64::from(digit);
    }
    u32::try_from(index).ok().filter(|&i| i < u32::MAX)
}

#[derive(Debug, Clone)]
pub(crate) enum Slot {
    Data(Value),
    Accessor {
        get: Option<ObjectId>,
        set: Option<ObjectId>,
    },
}

#[derive(Debug, Clone)]
pub(crate) struct Property {
    pub slot: Slot,
    pub enumerable: bool,
    pub writable: bool,
    pub configurable: bool,
}

impl Property {
    /// As a script makes one by assigning.
    pub fn plain(value: Value) -> Property {
        Property {
            slot: Slot::Data(value),
            enumerable: true,
            writable: true,
            configurable: true,
        }
    }

    /// As the built-in methods are: there, but not listed.
    pub fn hidden(value: Value) -> Property {
        Property {
            enumerable: false,
            ..Property::plain(value)
        }
    }

    pub fn fixed(value: Value) -> Property {
        Property {
            slot: Slot::Data(value),
            enumerable: false,
            writable: false,
            configurable: false,
        }
    }
}

/// The properties of an object, in the order they were added.
#[derive(Debug, Default)]
pub(crate) struct Properties {
    /// `None` is one that was deleted.
    entries: Vec<Option<(Text, Property)>>,
    /// Built once there are too many to look through. Boxed to keep every
    /// object small.
    #[allow(clippy::box_collection)]
    index: Option<Box<HashMap<Text, usize>>>,
    deleted: usize,
}

/// How many properties are looked through one by one.
const UNINDEXED: usize = 8;

impl Properties {
    fn position(&self, key: &[u16]) -> Option<usize> {
        match &self.index {
            Some(index) => index.get(key).copied(),
            None => self
                .entries
                .iter()
                .position(|e| matches!(e, Some((known, _)) if **known == *key)),
        }
    }

    pub fn get(&self, key: &[u16]) -> Option<&Property> {
        let at = self.position(key)?;
        self.entries[at].as_ref().map(|(_, property)| property)
    }

    pub fn get_mut(&mut self, key: &[u16]) -> Option<&mut Property> {
        let at = self.position(key)?;
        self.entries[at].as_mut().map(|(_, property)| property)
    }

    pub fn insert(&mut self, key: Text, property: Property) {
        if let Some(known) = self.get_mut(&key) {
            *known = property;
            return;
        }
        let at = self.entries.len();
        if let Some(index) = &mut self.index {
            index.insert(key.clone(), at);
        }
        self.entries.push(Some((key, property)));
        if self.index.is_none() && self.entries.len() > UNINDEXED {
            self.reindex();
        }
    }

    pub fn remove(&mut self, key: &[u16]) {
        let Some(at) = self.position(key) else {
            return;
        };
        self.entries[at] = None;
        self.deleted += 1;
        if let Some(index) = &mut self.index {
            index.remove(key);
        }
        if self.deleted > UNINDEXED && self.deleted * 2 > self.entries.len() {
            self.entries.retain(Option::is_some);
            self.deleted = 0;
            self.reindex();
        }
    }

    fn reindex(&mut self) {
        let place = |(at, entry): (usize, &Option<(Text, Property)>)| {
            entry.as_ref().map(|(key, _)| (key.clone(), at))
        };
        self.index = Some(Box::new(
            self.entries.iter().enumerate().filter_map(place).collect(),
        ));
    }

    pub fn len(&self) -> usize {
        self.entries.len() - self.deleted
    }

    pub fn iter(&self) -> impl Iterator<Item = (&Text, &Property)> {
        self.entries
            .iter()
            .filter_map(|e| e.as_ref().map(|(key, property)| (key, property)))
    }

    pub fn iter_mut(&mut self) -> impl Iterator<Item = &mut Property> {
        self.entries
            .iter_mut()
            .filter_map(|e| e.as_mut().map(|(_, property)| property))
    }
}

/// A function written in the script, with what it can see.
#[derive(Debug)]
pub(crate) struct Closure {
    pub function: Arc<Function>,
    pub scope: ScopeId,
    /// `this` where it was made, which an arrow keeps.
    pub this: Value,
    pub name: Text,
    /// For a method, what it was put on: `super` looks above that.
    pub home: Option<ObjectId>,
    /// Set on the function a `class` makes.
    pub class: Option<Box<ClassData>>,
}

/// What a class does besides running its constructor.
#[derive(Debug, Clone, Default)]
pub(crate) struct ClassData {
    /// Whether it extends a class, whose constructor makes the object.
    pub derived: bool,
    /// The private methods each object gets.
    pub methods: Vec<(u32, Private)>,
    /// The fields of each object, with the functions that give their values.
    pub fields: Vec<(FieldName, ObjectId)>,
}

/// What a field is kept under.
#[derive(Debug, Clone)]
pub(crate) enum FieldName {
    Public(Text),
    Private(u32),
}

/// What `bind` makes.
#[derive(Debug)]
pub(crate) struct Bound {
    pub target: ObjectId,
    pub this: Value,
    pub arguments: Vec<Value>,
}

pub(crate) type NativeFn = fn(&mut Interp, Value, &[Value]) -> Eval<Value>;

/// A function built into the engine.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Native {
    pub call: NativeFn,
    /// What `new` does, for the ones that allow it.
    pub construct: Option<NativeFn>,
    pub name: &'static str,
    /// How many parameters it says it has.
    pub length: u8,
}

#[derive(Debug)]
pub(crate) enum Kind {
    Plain,
    /// `None` is a hole.
    Array(Vec<Option<Value>>),
    Closure(Box<Closure>),
    Native(Native),
    Bound(Box<Bound>),
    /// The `arguments` of a call.
    Arguments,
    Error,
    /// A string, number or boolean as an object.
    Boxed(Value),
    RegExp(Arc<Regex>),
    Promise(Box<PromiseData>),
    /// A `Map`, `Set`, `WeakMap` or `WeakSet`.
    Collection(Box<Collection>),
    /// A `Date`: milliseconds since 1970, or `NaN`.
    Date(f64),
    /// An iterator the engine made.
    Iterator(Box<Walker>),
    /// What `import * as` gives: a module's exports, in the order of their
    /// names.
    Namespace(Vec<(Text, Member)>),
}

/// One property of a module's namespace.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Member {
    /// A variable of the module, read when asked for.
    Binding(ScopeId, u32),
    Value(ObjectId),
}

#[derive(Debug)]
pub(crate) struct Object {
    pub proto: Option<ObjectId>,
    pub properties: Properties,
    pub kind: Kind,
    pub extensible: bool,
    pub frozen: bool,
    /// What it holds under private names, by their numbers.
    #[allow(clippy::box_collection)]
    pub privates: Option<Box<Vec<(u32, Private)>>>,
}

/// What an object holds under one private name.
#[derive(Debug, Clone)]
pub(crate) enum Private {
    Field(Value),
    Method(ObjectId),
    Accessor {
        get: Option<ObjectId>,
        set: Option<ObjectId>,
    },
}

impl Object {
    pub fn new(proto: Option<ObjectId>, kind: Kind) -> Object {
        Object {
            proto,
            properties: Properties::default(),
            kind,
            extensible: true,
            frozen: false,
            privates: None,
        }
    }

    pub fn is_callable(&self) -> bool {
        matches!(
            self.kind,
            Kind::Closure(_) | Kind::Native(_) | Kind::Bound(_)
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Access {
    /// `var`, `let`, parameters and functions.
    Changeable,
    /// `const`: assigning is an error.
    Constant,
    /// A function's own name inside it: assigning does nothing outside strict
    /// code.
    OwnName,
    /// An imported name: a variable of another module, seen from here.
    Import { scope: ScopeId, at: u32 },
}

#[derive(Debug)]
pub(crate) struct Binding {
    pub name: Name,
    /// `None` until the declaration has run.
    pub value: Option<Value>,
    pub access: Access,
}

#[derive(Debug, Default)]
pub(crate) struct Scope {
    pub parent: Option<ScopeId>,
    pub bindings: Vec<Binding>,
    /// Whether a function was made that sees this scope, so that it has to be
    /// kept.
    pub held: bool,
    #[allow(clippy::box_collection)]
    index: Option<Box<HashMap<Name, usize>>>,
}

impl Scope {
    pub fn new(parent: Option<ScopeId>) -> Scope {
        Scope {
            parent,
            ..Scope::default()
        }
    }

    pub fn position(&self, name: &str) -> Option<usize> {
        match &self.index {
            Some(index) => index.get(name).copied(),
            None => self.bindings.iter().position(|b| &*b.name == name),
        }
    }

    /// Adds the name, or replaces what it stood for here.
    pub fn declare(&mut self, name: &Name, value: Option<Value>, access: Access) {
        let binding = Binding {
            name: name.clone(),
            value,
            access,
        };
        if let Some(at) = self.position(name) {
            self.bindings[at] = binding;
            return;
        }
        if let Some(index) = &mut self.index {
            index.insert(name.clone(), self.bindings.len());
        }
        self.bindings.push(binding);
        if self.index.is_none() && self.bindings.len() > 2 * UNINDEXED {
            let names = self.bindings.iter().enumerate();
            self.index = Some(Box::new(
                names.map(|(at, b)| (b.name.clone(), at)).collect(),
            ));
        }
    }
}
