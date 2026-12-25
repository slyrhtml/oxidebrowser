//! `Symbol`.
//!
//! A symbol is a value of its own. As the name of a property it is kept under
//! a made-up string of four units that begins with two code points Unicode
//! sets aside for such uses, so the property tables need only strings. Ways of
//! listing a name skip these; the ones for symbols pick them out.

use std::collections::HashMap;

use super::arg;
use crate::{
    ast::Text,
    eval::Eval,
    realm::Interp,
    value::{Kind, Native, NativeFn, Object, ObjectId, Property, Slot, SymbolId, Value, text},
};

pub(crate) const ITERATOR: SymbolId = SymbolId(0);
pub(crate) const ASYNC_ITERATOR: SymbolId = SymbolId(1);
pub(crate) const TO_PRIMITIVE: SymbolId = SymbolId(2);
pub(crate) const TO_STRING_TAG: SymbolId = SymbolId(3);

/// The two units that begin the name of a property that is a symbol.
const MARK: [u16; 2] = [0xFDD0, 0xFDD1];

#[derive(Debug)]
pub(crate) struct SymbolData {
    pub description: Option<Text>,
}

/// The symbols of a realm, and those `Symbol.for` made.
#[derive(Debug, Default)]
pub(crate) struct Symbols {
    list: Vec<SymbolData>,
    registered: HashMap<Text, SymbolId>,
}

/// The name a symbol's property is kept under.
pub(crate) fn key_of(symbol: SymbolId) -> Text {
    [MARK[0], MARK[1], (symbol.0 >> 16) as u16, symbol.0 as u16]
        .as_slice()
        .into()
}

/// The symbol that a property name stands for, if it is one.
pub(crate) fn symbol_in(key: &[u16]) -> Option<SymbolId> {
    match key {
        [a, b, high, low] if [*a, *b] == MARK => {
            Some(SymbolId(u32::from(*high) << 16 | u32::from(*low)))
        }
        _ => None,
    }
}

impl Interp {
    pub(crate) fn new_symbol(&mut self, description: Option<Text>) -> SymbolId {
        self.charge(64);
        let id = SymbolId(self.symbols.list.len() as u32);
        self.symbols.list.push(SymbolData { description });
        id
    }

    /// `Symbol(description)` as it is written out.
    pub(crate) fn symbol_text(&self, symbol: SymbolId) -> String {
        let description = &self.symbols.list[symbol.0 as usize].description;
        let description = description.as_deref().map(String::from_utf16_lossy);
        format!("Symbol({})", description.unwrap_or_default())
    }

    /// What `value` names as a property: a string, or the made-up name of a
    /// symbol.
    pub(crate) fn property_key(&mut self, value: &Value) -> Eval<Text> {
        match value {
            Value::Symbol(symbol) => Ok(key_of(*symbol)),
            Value::Object(_) => {
                let primitive = self.to_primitive(value, true)?;
                self.property_key(&primitive)
            }
            other => self.to_string(other),
        }
    }

    /// The name of a property, as a script would see it: a string, or a
    /// symbol.
    pub(crate) fn key_value(&self, key: &Text) -> Value {
        match symbol_in(key) {
            Some(symbol) => Value::Symbol(symbol),
            None => Value::String(key.clone()),
        }
    }

    /// A property name for use in a message.
    pub(crate) fn key_text(&self, key: &[u16]) -> String {
        match symbol_in(key) {
            Some(symbol) => self.symbol_text(symbol),
            None => String::from_utf16_lossy(key),
        }
    }

    /// The name a function gets from the property it is made for: that of a
    /// symbol is its description in brackets.
    pub(crate) fn function_name(&self, key: Text) -> Text {
        let Some(symbol) = symbol_in(&key) else {
            return key;
        };
        match &self.symbols.list[symbol.0 as usize].description {
            Some(description) => text(&format!("[{}]", String::from_utf16_lossy(description))),
            None => text(""),
        }
    }

    /// The own properties of an object whose names are symbols.
    pub(crate) fn own_symbols(&mut self, id: ObjectId, enumerable_only: bool) -> Vec<Text> {
        let object = self.object(id);
        let keys: Vec<Text> = object
            .properties
            .iter()
            .filter(|(key, property)| {
                symbol_in(key).is_some() && (property.enumerable || !enumerable_only)
            })
            .map(|(key, _)| key.clone())
            .collect();
        self.charge(keys.len() * 24);
        keys
    }
}

/// The symbol that `this` is, whether it is one or an object made from one.
fn this_symbol(interp: &mut Interp, this: &Value) -> Eval<SymbolId> {
    match this {
        Value::Symbol(symbol) => return Ok(*symbol),
        Value::Object(id) => {
            if let Kind::Boxed(Value::Symbol(symbol)) = &interp.object(*id).kind {
                return Ok(*symbol);
            }
        }
        _ => {}
    }
    Err(interp.type_error("this is not a Symbol"))
}

pub(crate) fn install(interp: &mut Interp) {
    // The ones the engine knows by number, in the order of the constants.
    for name in [
        "Symbol.iterator",
        "Symbol.asyncIterator",
        "Symbol.toPrimitive",
        "Symbol.toStringTag",
    ] {
        interp.new_symbol(Some(text(name)));
    }
    let prototype = interp.plain();
    interp.protos.symbol = prototype;
    let native = Native {
        call: |interp, _, arguments| {
            let description = match arg(arguments, 0) {
                Value::Undefined => None,
                other => Some(interp.to_string(&other)?),
            };
            Ok(Value::Symbol(interp.new_symbol(description)))
        },
        // `new Symbol` is an error.
        construct: None,
        name: "Symbol",
        length: 0,
    };
    let symbol = interp.constructor(native, prototype);
    for (name, id) in [
        ("iterator", ITERATOR),
        ("asyncIterator", ASYNC_ITERATOR),
        ("toPrimitive", TO_PRIMITIVE),
        ("toStringTag", TO_STRING_TAG),
    ] {
        interp.constant(symbol, name, Value::Symbol(id));
    }
    interp.method(symbol, "for", 1, |interp, _, arguments| {
        let key = interp.to_string(&arg(arguments, 0))?;
        if let Some(&known) = interp.symbols.registered.get(&key) {
            return Ok(Value::Symbol(known));
        }
        let made = interp.new_symbol(Some(key.clone()));
        interp.symbols.registered.insert(key, made);
        Ok(Value::Symbol(made))
    });
    interp.method(symbol, "keyFor", 1, |interp, _, arguments| {
        let Value::Symbol(symbol) = arg(arguments, 0) else {
            return Err(interp.type_error("`keyFor` needs a symbol"));
        };
        let mut known = interp.symbols.registered.iter();
        let found = known.find(|(_, registered)| **registered == symbol);
        Ok(found.map_or(Value::Undefined, |(key, _)| Value::String(key.clone())))
    });
    interp.method(prototype, "toString", 0, |interp, this, _| {
        let symbol = this_symbol(interp, &this)?;
        Ok(Value::str(&interp.symbol_text(symbol)))
    });
    interp.method(prototype, "valueOf", 0, |interp, this, _| {
        Ok(Value::Symbol(this_symbol(interp, &this)?))
    });
    let get: NativeFn = |interp, this, _| {
        let symbol = this_symbol(interp, &this)?;
        let description = interp.symbols.list[symbol.0 as usize].description.clone();
        Ok(description.map_or(Value::Undefined, Value::String))
    };
    let get = interp.native(Native {
        call: get,
        construct: None,
        name: "description",
        length: 0,
    });
    interp.define(
        prototype,
        text("description"),
        Property {
            slot: Slot::Accessor {
                get: Some(get),
                set: None,
            },
            enumerable: false,
            writable: false,
            configurable: true,
        },
    );
    interp.define(
        prototype,
        key_of(TO_STRING_TAG),
        Property::fixed(Value::str("Symbol")),
    );
}

impl Interp {
    /// A symbol as an object, for the methods it has.
    pub(crate) fn box_symbol(&mut self, symbol: SymbolId) -> ObjectId {
        let proto = Some(self.protos.symbol);
        self.alloc(Object::new(proto, Kind::Boxed(Value::Symbol(symbol))))
    }
}
