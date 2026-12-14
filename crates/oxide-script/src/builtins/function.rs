//! `Function.prototype`
//! match anything.

use super::arg;
use crate::{
    eval::Eval,
    realm::Interp,
    value::{Bound, Kind, Native, NativeFn, Object, Value, lossy, text},
};

pub(super) fn install(interp: &mut Interp) {
    let prototype = interp.protos.function;
    let refuse: NativeFn =
        |interp, _, _| Err(interp.type_error("the Function constructor is not supported"));
    let native = Native {
        call: refuse,
        construct: Some(refuse),
        name: "Function",
        length: 1,
    };
    interp.constructor(native, prototype);
    interp.method(prototype, "call", 1, |interp, this, arguments| {
        let rest = arguments.get(1..).unwrap_or_default();
        interp.call(&this, arg(arguments, 0), rest)
    });
    interp.method(prototype, "apply", 2, |interp, this, arguments| {
        let list = match arg(arguments, 1) {
            Value::Undefined | Value::Null => Vec::new(),
            list => interp.list_from(&list)?,
        };
        interp.call(&this, arg(arguments, 0), &list)
    });
    interp.method(prototype, "bind", 1, bind);
    interp.method(prototype, "toString", 0, |interp, this, _| {
        let Some(id) = this.object().filter(|_| interp.is_callable(&this)) else {
            return Err(interp.type_error("Function.prototype.toString needs a function"));
        };
        let name = match interp.get(id, &text("name"))? {
            Value::String(name) => lossy(&name),
            _ => String::new(),
        };
        // The source is not kept.
        interp.string_value(text(&format!("function {name}() {{ [native code] }}")).to_vec())
    });
}

fn bind(interp: &mut Interp, this: Value, arguments: &[Value]) -> Eval<Value> {
    let Some(target) = this.object().filter(|_| interp.is_callable(&this)) else {
        return Err(interp.type_error("only a function can be bound"));
    };
    let bound = Bound {
        target,
        this: arg(arguments, 0),
        arguments: arguments.get(1..).unwrap_or_default().to_vec(),
    };
    interp.charge(bound.arguments.len() * 24);
    let proto = Some(interp.protos.function);
    let made = interp.alloc(Object::new(proto, Kind::Bound(Box::new(bound))));
    Ok(Value::Object(made))
}
