//! The globals every realm starts with.

mod array;
mod collection;
mod console;
mod date;
mod function;
mod iterator;
mod json;
mod number;
mod object;
mod promise;
mod regexp;
mod string;
mod symbol;

pub(crate) use collection::Collection;
pub(crate) use iterator::{Walker, Which};
pub(crate) use promise::{JOB_BYTES, Job, PromiseData, Reaction, State};
pub(crate) use symbol::{ITERATOR, Symbols, TO_PRIMITIVE, TO_STRING_TAG, key_of, symbol_in};

use crate::{
    ast::Text,
    eval::Eval,
    realm::{Interp, Protos},
    value::{Kind, Native, NativeFn, Object, ObjectId, Property, Value, text},
};

/// The argument at `at`, or `undefined`.
pub(crate) fn arg(arguments: &[Value], at: usize) -> Value {
    arguments.get(at).cloned().unwrap_or(Value::Undefined)
}

pub(crate) fn install(interp: &mut Interp) {
    let object = interp.alloc(Object::new(None, Kind::Plain));
    let nothing = Native {
        call: |_, _, _| Ok(Value::Undefined),
        construct: None,
        name: "",
        length: 0,
    };
    let function = interp.alloc(Object::new(Some(object), Kind::Native(nothing)));
    let mut plain = |kind| interp.alloc(Object::new(Some(object), kind));
    let array = plain(Kind::Array(Vec::new()));
    let string = plain(Kind::Boxed(Value::str("")));
    let number = plain(Kind::Boxed(Value::Number(0.0)));
    let boolean = plain(Kind::Boxed(Value::Boolean(false)));
    let regexp = plain(Kind::Plain);
    let error = plain(Kind::Plain);
    let type_error = interp.alloc(Object::new(Some(error), Kind::Plain));
    let range_error = interp.alloc(Object::new(Some(error), Kind::Plain));
    let reference_error = interp.alloc(Object::new(Some(error), Kind::Plain));
    let syntax_error = interp.alloc(Object::new(Some(error), Kind::Plain));
    interp.protos = Protos {
        object,
        function,
        array,
        string,
        number,
        boolean,
        regexp,
        error,
        type_error,
        range_error,
        reference_error,
        syntax_error,
        promise: object,
        map: object,
        set: object,
        weak_map: object,
        weak_set: object,
        date: object,
        symbol: object,
        iterator: object,
        walkers: [object; 5],
    };
    interp.global = interp.plain();

    let global = interp.global;
    interp.constant(global, "undefined", Value::Undefined);
    interp.constant(global, "NaN", Value::Number(f64::NAN));
    interp.constant(global, "Infinity", Value::Number(f64::INFINITY));
    interp.hidden(global, "globalThis", Value::Object(global));

    symbol::install(interp);
    iterator::install(interp);
    object::install(interp);
    function::install(interp);
    array::install(interp);
    string::install(interp);
    number::install(interp);
    console::install(interp);
    json::install(interp);
    promise::install(interp);
    collection::install(interp);
    date::install(interp);
    regexp::install(interp);
    errors(interp);
}

impl Interp {
    pub(crate) fn hidden(&mut self, on: ObjectId, name: &str, value: Value) {
        self.define(on, text(name), Property::hidden(value));
    }

    pub(crate) fn constant(&mut self, on: ObjectId, name: &str, value: Value) {
        self.define(on, text(name), Property::fixed(value));
    }

    pub(crate) fn native(&mut self, native: Native) -> ObjectId {
        let proto = Some(self.protos.function);
        self.alloc(Object::new(proto, Kind::Native(native)))
    }

    /// Adds a built-in function to an object.
    pub(crate) fn method(&mut self, on: ObjectId, name: &'static str, length: u8, call: NativeFn) {
        let made = self.native(Native {
            call,
            construct: None,
            name,
            length,
        });
        self.hidden(on, name, Value::Object(made));
    }

    /// Adds a global that makes things inheriting from `prototype`.
    pub(crate) fn constructor(&mut self, native: Native, prototype: ObjectId) -> ObjectId {
        let made = self.native(native);
        let global = self.global;
        self.hidden(global, native.name, Value::Object(made));
        self.constant(made, "prototype", Value::Object(prototype));
        self.hidden(prototype, "constructor", Value::Object(made));
        made
    }

    /// A new error object.
    pub(crate) fn make_error(&mut self, proto: ObjectId, message: Option<Text>) -> ObjectId {
        let error = self.alloc(Object::new(Some(proto), Kind::Error));
        if let Some(message) = message {
            self.define(
                error,
                text("message"),
                Property::hidden(Value::String(message)),
            );
        }
        error
    }
}

/// `new Error(message)` and its kinds.
fn new_error(interp: &mut Interp, proto: ObjectId, arguments: &[Value]) -> Eval<Value> {
    let message = match arg(arguments, 0) {
        Value::Undefined => None,
        message => Some(interp.to_string(&message)?),
    };
    Ok(Value::Object(interp.make_error(proto, message)))
}

macro_rules! error_kind {
    ($interp:ident, $name:literal, $proto:ident) => {{
        let make: NativeFn =
            |interp, _, arguments| new_error(interp, interp.protos.$proto, arguments);
        let proto = $interp.protos.$proto;
        let native = Native {
            call: make,
            construct: Some(make),
            name: $name,
            length: 1,
        };
        $interp.constructor(native, proto);
        $interp.hidden(proto, "name", Value::str($name));
        $interp.hidden(proto, "message", Value::str(""));
    }};
}

fn errors(interp: &mut Interp) {
    error_kind!(interp, "Error", error);
    error_kind!(interp, "TypeError", type_error);
    error_kind!(interp, "RangeError", range_error);
    error_kind!(interp, "ReferenceError", reference_error);
    error_kind!(interp, "SyntaxError", syntax_error);
    let proto = interp.protos.error;
    interp.method(proto, "toString", 0, |interp, this, _| {
        let Value::Object(id) = this else {
            return Err(interp.type_error("Error.prototype.toString needs an object"));
        };
        let mut part = |name: &str, missing: &str| match interp.get(id, &text(name))? {
            Value::Undefined => Ok(text(missing)),
            value => interp.to_string(&value),
        };
        let name = part("name", "Error")?;
        let message = part("message", "")?;
        let whole = if message.is_empty() {
            name.to_vec()
        } else if name.is_empty() {
            message.to_vec()
        } else {
            [&name[..], &text(": "), &message].concat()
        };
        interp.string_value(whole)
    });
}
