//! `Object` and `Object.prototype`.

use super::{TO_STRING_TAG, arg, key_of};
use crate::{
    ast::Text,
    eval::Eval,
    ops::strict_equals,
    realm::Interp,
    value::{Kind, Native, NativeFn, ObjectId, Property, Slot, Value, lossy, text},
};

pub(super) fn install(interp: &mut Interp) {
    let prototype = interp.protos.object;
    let make: NativeFn = |interp, _, arguments| {
        let value = arg(arguments, 0);
        Ok(Value::Object(if value.is_nullish() {
            interp.plain()
        } else {
            interp.to_object(&value)?
        }))
    };
    let native = Native {
        call: make,
        construct: Some(make),
        name: "Object",
        length: 1,
    };
    let object = interp.constructor(native, prototype);

    interp.method(object, "keys", 1, |interp, _, arguments| {
        list_own(interp, arguments, |_, _, key| Ok(Value::String(key)))
    });
    interp.method(object, "values", 1, |interp, _, arguments| {
        list_own(interp, arguments, |interp, id, key| interp.get(id, &key))
    });
    interp.method(object, "entries", 1, |interp, _, arguments| {
        list_own(interp, arguments, |interp, id, key| {
            let value = interp.get(id, &key)?;
            let pair = vec![Some(Value::String(key)), Some(value)];
            Ok(Value::Object(interp.array(pair)))
        })
    });
    interp.method(object, "getOwnPropertyNames", 1, |interp, _, arguments| {
        let id = interp.to_object(&arg(arguments, 0))?;
        let keys = interp.own_keys(id, false)?;
        let names = keys.into_iter().map(|key| Some(Value::String(key)));
        Ok(Value::Object(interp.array(names.collect())))
    });
    interp.method(
        object,
        "getOwnPropertySymbols",
        1,
        |interp, _, arguments| {
            let id = interp.to_object(&arg(arguments, 0))?;
            let keys = interp.own_symbols(id, false);
            let symbols = keys.iter().map(|key| Some(interp.key_value(key)));
            let symbols = symbols.collect();
            Ok(Value::Object(interp.array(symbols)))
        },
    );
    interp.method(object, "assign", 2, assign);
    interp.method(object, "create", 2, |interp, _, arguments| {
        let proto = match arg(arguments, 0) {
            Value::Object(id) => Some(id),
            Value::Null => None,
            _ => return Err(interp.type_error("a prototype is an object or null")),
        };
        let made = interp.plain();
        interp.object_mut(made).proto = proto;
        if !matches!(arg(arguments, 1), Value::Undefined) {
            define_properties(interp, made, &arg(arguments, 1))?;
        }
        Ok(Value::Object(made))
    });
    interp.method(object, "getPrototypeOf", 1, |interp, _, arguments| {
        let id = interp.to_object(&arg(arguments, 0))?;
        Ok(interp.object(id).proto.map_or(Value::Null, Value::Object))
    });
    interp.method(object, "setPrototypeOf", 2, |interp, _, arguments| {
        let value = arg(arguments, 0);
        set_prototype(interp, &value, &arg(arguments, 1))?;
        Ok(value)
    });
    interp.method(object, "defineProperty", 3, |interp, _, arguments| {
        let Value::Object(id) = arg(arguments, 0) else {
            return Err(interp.type_error("a property is defined on an object"));
        };
        let key = interp.property_key(&arg(arguments, 1))?;
        define_property(interp, id, key, &arg(arguments, 2))?;
        Ok(Value::Object(id))
    });
    interp.method(object, "defineProperties", 2, |interp, _, arguments| {
        let Value::Object(id) = arg(arguments, 0) else {
            return Err(interp.type_error("a property is defined on an object"));
        };
        define_properties(interp, id, &arg(arguments, 1))?;
        Ok(Value::Object(id))
    });
    interp.method(object, "getOwnPropertyDescriptor", 2, descriptor);
    interp.method(object, "freeze", 1, |interp, _, arguments| {
        let value = arg(arguments, 0);
        if let Value::Object(id) = value {
            let count = interp.object(id).properties.len();
            interp.step(count as u64)?;
            let object = interp.object_mut(id);
            object.extensible = false;
            object.frozen = true;
            for property in object.properties.iter_mut() {
                property.configurable = false;
                if matches!(property.slot, Slot::Data(_)) {
                    property.writable = false;
                }
            }
        }
        Ok(value)
    });
    interp.method(object, "isFrozen", 1, |interp, _, arguments| {
        let frozen = match arg(arguments, 0) {
            Value::Object(id) => interp.object(id).frozen,
            _ => true,
        };
        Ok(Value::Boolean(frozen))
    });
    interp.method(object, "hasOwn", 2, |interp, _, arguments| {
        let id = interp.to_object(&arg(arguments, 0))?;
        let key = interp.property_key(&arg(arguments, 1))?;
        Ok(Value::Boolean(interp.get_own(id, &key).is_some()))
    });
    interp.method(object, "is", 2, |_, _, arguments| {
        let same = match (arg(arguments, 0), arg(arguments, 1)) {
            (Value::Number(a), Value::Number(b)) => {
                a.to_bits() == b.to_bits() || a.is_nan() && b.is_nan()
            }
            (a, b) => strict_equals(&a, &b),
        };
        Ok(Value::Boolean(same))
    });
    interp.method(object, "fromEntries", 1, |interp, _, arguments| {
        let made = interp.plain();
        for entry in interp.iterable_list(&arg(arguments, 0))? {
            let Value::Object(pair) = entry else {
                return Err(interp.type_error("each entry is a key and a value"));
            };
            let key = interp.get(pair, &text("0"))?;
            let key = interp.to_string(&key)?;
            let value = interp.get(pair, &text("1"))?;
            interp.define(made, key, Property::plain(value));
        }
        Ok(Value::Object(made))
    });

    methods(interp, prototype);
}

fn methods(interp: &mut Interp, prototype: ObjectId) {
    interp.method(prototype, "hasOwnProperty", 1, |interp, this, arguments| {
        let key = interp.property_key(&arg(arguments, 0))?;
        let id = interp.to_object(&this)?;
        Ok(Value::Boolean(interp.get_own(id, &key).is_some()))
    });
    interp.method(
        prototype,
        "propertyIsEnumerable",
        1,
        |interp, this, arguments| {
            let key = interp.property_key(&arg(arguments, 0))?;
            let id = interp.to_object(&this)?;
            let listed = interp.get_own(id, &key).is_some_and(|p| p.enumerable);
            Ok(Value::Boolean(listed))
        },
    );
    interp.method(prototype, "isPrototypeOf", 1, |interp, this, arguments| {
        let Value::Object(value) = arg(arguments, 0) else {
            return Ok(Value::Boolean(false));
        };
        let wanted = interp.to_object(&this)?;
        let mut at = interp.object(value).proto;
        while let Some(proto) = at {
            if proto == wanted {
                return Ok(Value::Boolean(true));
            }
            at = interp.object(proto).proto;
        }
        Ok(Value::Boolean(false))
    });
    interp.method(prototype, "toString", 0, |interp, this, _| {
        let class = match &this {
            Value::Undefined => "Undefined",
            Value::Null => "Null",
            Value::Boolean(_) => "Boolean",
            Value::Number(_) => "Number",
            Value::String(_) => "String",
            Value::Symbol(_) => "Symbol",
            Value::Object(id) => match &interp.object(*id).kind {
                Kind::Array(_) => "Array",
                Kind::Closure(_) | Kind::Native(_) | Kind::Bound(_) => "Function",
                Kind::Arguments => "Arguments",
                Kind::Error => "Error",
                Kind::RegExp(_) => "RegExp",
                Kind::Date(_) => "Date",
                Kind::Collection(held) => held.flavor.class(),
                Kind::Namespace(_) => "Module",
                Kind::Boxed(Value::Boolean(_)) => "Boolean",
                Kind::Boxed(Value::Number(_)) => "Number",
                Kind::Boxed(Value::String(_)) => "String",
                Kind::Boxed(Value::Symbol(_)) => "Symbol",
                _ => "Object",
            },
        };
        let mut class = class.to_owned();
        if let Value::Object(id) = &this
            && let Value::String(tag) = interp.get(*id, &key_of(TO_STRING_TAG))?
        {
            class = lossy(&tag);
        }
        Ok(Value::str(&format!("[object {class}]")))
    });
    interp.method(prototype, "toLocaleString", 0, |interp, this, _| {
        let value = interp.to_string(&this)?;
        Ok(Value::String(value))
    });
    interp.method(prototype, "valueOf", 0, |interp, this, _| {
        Ok(Value::Object(interp.to_object(&this)?))
    });

    let accessor = |interp: &mut Interp, name, call| {
        let native = Native {
            call,
            construct: None,
            name,
            length: 0,
        };
        interp.native(native)
    };
    let get = accessor(interp, "__proto__", |interp, this, _| {
        let id = interp.to_object(&this)?;
        Ok(interp.object(id).proto.map_or(Value::Null, Value::Object))
    });
    let set = accessor(interp, "__proto__", |interp, this, arguments| {
        let proto = arg(arguments, 0);
        if matches!(this, Value::Object(_)) && matches!(proto, Value::Object(_) | Value::Null) {
            set_prototype(interp, &this, &proto)?;
        }
        Ok(Value::Undefined)
    });
    let property = Property {
        slot: Slot::Accessor {
            get: Some(get),
            set: Some(set),
        },
        ..Property::hidden(Value::Undefined)
    };
    interp.define(prototype, text("__proto__"), property);
}

/// Something for each of an object's own listed properties, as an array.
fn list_own(
    interp: &mut Interp,
    arguments: &[Value],
    each: fn(&mut Interp, ObjectId, Text) -> Eval<Value>,
) -> Eval<Value> {
    let id = interp.to_object(&arg(arguments, 0))?;
    let mut list = Vec::new();
    for key in interp.own_keys(id, true)? {
        interp.step(1)?;
        list.push(Some(each(interp, id, key)?));
    }
    Ok(Value::Object(interp.array(list)))
}

fn assign(interp: &mut Interp, _: Value, arguments: &[Value]) -> Eval<Value> {
    let target = interp.to_object(&arg(arguments, 0))?;
    for source in arguments.iter().skip(1) {
        if source.is_nullish() {
            continue;
        }
        let source = interp.to_object(source)?;
        let mut keys = interp.own_keys(source, true)?;
        keys.extend(interp.own_symbols(source, true));
        for key in keys {
            interp.step(1)?;
            let value = interp.get(source, &key)?;
            interp.set(target, key, value, true)?;
        }
    }
    Ok(Value::Object(target))
}

fn set_prototype(interp: &mut Interp, value: &Value, proto: &Value) -> Eval<()> {
    let proto = match proto {
        Value::Object(id) => Some(*id),
        Value::Null => None,
        _ => return Err(interp.type_error("a prototype is an object or null")),
    };
    let Value::Object(id) = value else {
        return Ok(());
    };
    // Looking things up must come to an end.
    let mut at = proto;
    while let Some(next) = at {
        if next == *id {
            return Err(interp.type_error("an object cannot inherit from itself"));
        }
        interp.step(1)?;
        at = interp.object(next).proto;
    }
    if !interp.object(*id).extensible && interp.object(*id).proto != proto {
        return Err(interp.type_error("the object cannot be changed"));
    }
    interp.object_mut(*id).proto = proto;
    Ok(())
}

fn define_properties(interp: &mut Interp, id: ObjectId, list: &Value) -> Eval<()> {
    let list = interp.to_object(list)?;
    for key in interp.own_keys(list, true)? {
        interp.step(1)?;
        let description = interp.get(list, &key)?;
        define_property(interp, id, key, &description)?;
    }
    Ok(())
}

fn define_property(interp: &mut Interp, id: ObjectId, key: Text, description: &Value) -> Eval<()> {
    let Value::Object(description) = description else {
        return Err(interp.type_error("a property is described by an object"));
    };
    let mut field = |name: &str| {
        let name = text(name);
        if interp.has_property(*description, &name) {
            interp.get(*description, &name).map(Some)
        } else {
            Ok(None)
        }
    };
    let (value, get, set) = (field("value")?, field("get")?, field("set")?);
    let flags = [
        field("writable")?,
        field("enumerable")?,
        field("configurable")?,
    ];
    let [writable, enumerable, configurable] = flags.map(|f| f.map(|v| crate::ops::truth(&v)));
    if matches!(interp.object(id).kind, Kind::Namespace(_)) {
        return Err(interp.type_error("a module's namespace cannot be changed"));
    }
    let known = interp.get_own(id, &key);
    if known.is_none() && !interp.object(id).extensible {
        return Err(interp.type_error("the object cannot take new properties"));
    }
    if let Some(known) = &known
        && !known.configurable
    {
        let only_value = get.is_none() && set.is_none() && configurable != Some(true);
        if !(only_value && known.writable) {
            return Err(interp.type_error("the property cannot be changed"));
        }
    }
    let slot = if get.is_some() || set.is_some() {
        if value.is_some() || writable.is_some() {
            return Err(interp.type_error("a property has a value or accessors, not both"));
        }
        let mut function = |value: Option<Value>| match value {
            None | Some(Value::Undefined) => Ok(None),
            Some(value) if interp.is_callable(&value) => Ok(value.object()),
            Some(_) => Err(interp.type_error("an accessor is a function")),
        };
        Slot::Accessor {
            get: function(get)?,
            set: function(set)?,
        }
    } else {
        match (value, known.as_ref().map(|k| &k.slot)) {
            (Some(value), _) => Slot::Data(value),
            (None, Some(slot)) => slot.clone(),
            (None, None) => Slot::Data(Value::Undefined),
        }
    };
    // What is not said stays as it was, and is off for a new property.
    let flag = |said: Option<bool>, of: fn(&Property) -> bool| {
        said.unwrap_or_else(|| known.as_ref().is_some_and(of))
    };
    let property = Property {
        slot,
        writable: flag(writable, |p| p.writable),
        enumerable: flag(enumerable, |p| p.enumerable),
        configurable: flag(configurable, |p| p.configurable),
    };
    interp.define(id, key, property);
    Ok(())
}

fn descriptor(interp: &mut Interp, _: Value, arguments: &[Value]) -> Eval<Value> {
    let id = interp.to_object(&arg(arguments, 0))?;
    let key = interp.property_key(&arg(arguments, 1))?;
    let Some(property) = interp.get_own(id, &key) else {
        return Ok(Value::Undefined);
    };
    let made = interp.plain();
    let mut put = |name: &str, value: Value| {
        interp.define(made, text(name), Property::plain(value));
    };
    let function = |id: Option<ObjectId>| id.map_or(Value::Undefined, Value::Object);
    match property.slot {
        Slot::Data(value) => {
            put("value", value);
            put("writable", Value::Boolean(property.writable));
        }
        Slot::Accessor { get, set } => {
            put("get", function(get));
            put("set", function(set));
        }
    }
    put("enumerable", Value::Boolean(property.enumerable));
    put("configurable", Value::Boolean(property.configurable));
    Ok(Value::Object(made))
}
