//! Reading, writing and listing the properties of objects.

use crate::value::Member;
use crate::{builtins::symbol_in, realm::Thrown};
use crate::{
    eval::{Abort, Eval},
    realm::Interp,
    value::{Kind, Object, ObjectId, Property, Slot, Value, index_of, lossy, text},
};

/// The most elements an array may have. Holes count.
pub(crate) const MAX_ELEMENTS: usize = 4_000_000;

fn is(key: &[u16], name: &str) -> bool {
    key.len() == name.len()
        && key
            .iter()
            .zip(name.bytes())
            .all(|(&a, b)| a == u16::from(b))
}

/// A number that names an array element.
fn element_at(key: &Value) -> Option<usize> {
    match key {
        Value::Number(n) if *n >= 0.0 && n.fract() == 0.0 && *n < MAX_ELEMENTS as f64 => {
            Some(*n as usize)
        }
        _ => None,
    }
}

impl Interp {
    pub fn plain(&mut self) -> ObjectId {
        let proto = Some(self.protos.object);
        self.alloc(Object::new(proto, Kind::Plain))
    }

    pub fn array(&mut self, elements: Vec<Option<Value>>) -> ObjectId {
        self.charge(elements.len() * 24);
        let proto = Some(self.protos.array);
        self.alloc(Object::new(proto, Kind::Array(elements)))
    }

    pub fn check_elements(&mut self, length: usize) -> Eval<()> {
        if length > MAX_ELEMENTS {
            return Err(self.range_error("the array is too long"));
        }
        Ok(())
    }

    /// A property the object has itself.
    pub fn get_own(&mut self, id: ObjectId, key: &[u16]) -> Option<Property> {
        let object = self.object(id);
        match &object.kind {
            Kind::Namespace(members) => {
                let at = members.binary_search_by(|(name, _)| name[..].cmp(key));
                let value = self.member_value(members[at.ok()?].1);
                return Some(Property {
                    configurable: false,
                    ..Property::plain(value.unwrap_or(Value::Undefined))
                });
            }
            Kind::Array(elements) => {
                if is(key, "length") {
                    let length = Value::Number(elements.len() as f64);
                    return Some(Property {
                        writable: !object.frozen,
                        ..Property::fixed(length)
                    });
                }
                if let Some(at) = index_of(key) {
                    let element = elements.get(at as usize)?.clone()?;
                    return Some(Property {
                        writable: !object.frozen,
                        configurable: !object.frozen,
                        ..Property::plain(element)
                    });
                }
            }
            Kind::Boxed(Value::String(units)) => {
                if is(key, "length") {
                    return Some(Property::fixed(Value::Number(units.len() as f64)));
                }
                if let Some(&unit) = index_of(key).and_then(|at| units.get(at as usize)) {
                    return Some(Property {
                        enumerable: true,
                        ..Property::fixed(Value::String([unit].into()))
                    });
                }
            }
            _ => {}
        }
        if let Some(property) = object.properties.get(key) {
            return Some(property.clone());
        }
        self.built_in_property(id, key)
    }

    /// What a namespace has for one of its names. `None` if the module has not
    /// yet declared it.
    pub(crate) fn member_value(&self, member: Member) -> Option<Value> {
        match member {
            Member::Binding(scope, at) => self.scope(scope).bindings[at as usize].value.clone(),
            Member::Value(id) => Some(Value::Object(id)),
        }
    }

    /// Whether `key` names an export that cannot be read yet.
    fn too_early_to_read(&self, id: ObjectId, key: &[u16]) -> bool {
        let Kind::Namespace(members) = &self.object(id).kind else {
            return false;
        };
        let at = members.binary_search_by(|(name, _)| name[..].cmp(key));
        at.is_ok_and(|at| self.member_value(members[at].1).is_none())
    }

    /// `name`, `length` and `prototype` of functions, made when asked for.
    fn built_in_property(&mut self, id: ObjectId, key: &[u16]) -> Option<Property> {
        let described = |value| {
            Some(Property {
                configurable: true,
                ..Property::fixed(value)
            })
        };
        match &self.object(id).kind {
            Kind::Closure(closure) => {
                if is(key, "name") {
                    return described(Value::String(closure.name.clone()));
                }
                if is(key, "length") {
                    let parameters = &closure.function.parameters;
                    let before_defaults = parameters.iter().take_while(|p| p.default.is_none());
                    return described(Value::Number(before_defaults.count() as f64));
                }
                if is(key, "prototype")
                    && !closure.function.arrow
                    && !closure.function.method
                    && !closure.function.is_async
                {
                    let proto = self.plain();
                    let back = Property::hidden(Value::Object(id));
                    self.define(proto, text("constructor"), back);
                    let property = Property {
                        writable: true,
                        ..Property::fixed(Value::Object(proto))
                    };
                    self.define(id, text("prototype"), property.clone());
                    return Some(property);
                }
                None
            }
            Kind::Native(native) => {
                if is(key, "name") {
                    return described(Value::str(native.name));
                }
                if is(key, "length") {
                    return described(Value::Number(f64::from(native.length)));
                }
                None
            }
            Kind::Bound(bound) => {
                let target = bound.target;
                let taken = bound.arguments.len();
                if is(key, "name") {
                    let name = match self.get_own(target, key).map(|p| p.slot) {
                        Some(Slot::Data(Value::String(name))) => name,
                        _ => text(""),
                    };
                    let name = [&text("bound ")[..], &name].concat();
                    return described(Value::String(name.into()));
                }
                if is(key, "length") {
                    let length = match self.get_own(target, key).map(|p| p.slot) {
                        Some(Slot::Data(Value::Number(length))) => length,
                        _ => 0.0,
                    };
                    return described(Value::Number((length - taken as f64).max(0.0)));
                }
                None
            }
            _ => None,
        }
    }

    pub fn has_property(&mut self, id: ObjectId, key: &[u16]) -> bool {
        let mut at = Some(id);
        while let Some(id) = at {
            self.spend(1);
            if self.get_own(id, key).is_some() {
                return true;
            }
            at = self.object(id).proto;
        }
        false
    }

    pub fn get(&mut self, id: ObjectId, key: &[u16]) -> Eval<Value> {
        self.get_from(id, key, &Value::Object(id))
    }

    /// Looks for a property from `start` up, calling a getter on `this`.
    pub(crate) fn get_from(&mut self, start: ObjectId, key: &[u16], this: &Value) -> Eval<Value> {
        let mut at = Some(start);
        while let Some(id) = at {
            self.spend(1);
            if let Some(property) = self.get_own(id, key) {
                if self.too_early_to_read(id, key) {
                    let name = crate::value::lossy(key);
                    let message = format!("`{name}` cannot be used before its declaration");
                    return Err(self.error(Thrown::Reference, message));
                }
                return match property.slot {
                    Slot::Data(value) => Ok(value),
                    Slot::Accessor { get: Some(get), .. } => {
                        self.call(&Value::Object(get), this.clone(), &[])
                    }
                    Slot::Accessor { get: None, .. } => Ok(Value::Undefined),
                };
            }
            at = self.object(id).proto;
        }
        Ok(Value::Undefined)
    }

    /// `base[key]`.
    pub fn get_member(&mut self, base: &Value, key: &Value) -> Eval<Value> {
        // A long name takes long to look up.
        self.weigh(key)?;
        let proto = match base {
            Value::Object(id) => {
                if let Some(at) = element_at(key)
                    && let Kind::Array(elements) = &self.object(*id).kind
                    && let Some(Some(element)) = elements.get(at)
                {
                    return Ok(element.clone());
                }
                let key = self.property_key(key)?;
                return self.get_from(*id, &key, base);
            }
            Value::String(units) => {
                if let Some(at) = element_at(key) {
                    return Ok(units
                        .get(at)
                        .map_or(Value::Undefined, |&u| Value::String([u].into())));
                }
                let key = self.property_key(key)?;
                if is(&key, "length") {
                    return Ok(Value::Number(units.len() as f64));
                }
                if let Some(at) = index_of(&key) {
                    return Ok(units
                        .get(at as usize)
                        .map_or(Value::Undefined, |&u| Value::String([u].into())));
                }
                return self.get_from(self.protos.string, &key, base);
            }
            Value::Number(_) => self.protos.number,
            Value::Boolean(_) => self.protos.boolean,
            Value::Symbol(_) => self.protos.symbol,
            Value::Undefined | Value::Null => return Err(self.no_property("read", base, key)),
        };
        let key = self.property_key(key)?;
        self.get_from(proto, &key, base)
    }

    fn no_property(&mut self, doing: &str, base: &Value, key: &Value) -> Abort {
        let key = match self.property_key(key) {
            Ok(key) => self.key_text(&key),
            Err(abort) => return abort,
        };
        let base = match base {
            Value::Null => "null",
            _ => "undefined",
        };
        self.type_error(format!("cannot {doing} property `{key}` of {base}"))
    }

    /// `base[key] = value`.
    pub fn set_member(
        &mut self,
        base: &Value,
        key: &Value,
        value: Value,
        strict: bool,
    ) -> Eval<()> {
        self.weigh(key)?;
        match base {
            Value::Object(id) => {
                if let Some(at) = element_at(key) {
                    let object = self.object_mut(*id);
                    if !object.frozen
                        && let Kind::Array(elements) = &mut object.kind
                        && let Some(slot @ Some(_)) = elements.get_mut(at)
                    {
                        *slot = Some(value);
                        return Ok(());
                    }
                }
                let key = self.property_key(key)?;
                self.set(*id, key, value, strict)
            }
            Value::Undefined | Value::Null => Err(self.no_property("set", base, key)),
            _ if strict => Err(self.type_error("a property cannot be set on this value")),
            _ => Ok(()),
        }
    }

    /// Assigns to a property, minding setters and what cannot be written.
    pub fn set(
        &mut self,
        id: ObjectId,
        key: crate::ast::Text,
        value: Value,
        strict: bool,
    ) -> Eval<()> {
        let mut at = Some(id);
        while let Some(holder) = at {
            self.spend(1);
            if let Some(property) = self.get_own(holder, &key) {
                match property.slot {
                    Slot::Accessor { set: Some(set), .. } => {
                        self.call(&Value::Object(set), Value::Object(id), &[value])?;
                        return Ok(());
                    }
                    Slot::Accessor { set: None, .. } => return self.refuse(&key, strict),
                    Slot::Data(_) if !property.writable => return self.refuse(&key, strict),
                    Slot::Data(_) => break,
                }
            }
            at = self.object(holder).proto;
        }
        self.write_own(id, key, value, strict)
    }

    fn refuse(&mut self, key: &[u16], strict: bool) -> Eval<()> {
        if strict {
            let message = format!("cannot assign to the property `{}`", lossy(key));
            return Err(self.type_error(message));
        }
        Ok(())
    }

    fn write_own(
        &mut self,
        id: ObjectId,
        key: crate::ast::Text,
        value: Value,
        strict: bool,
    ) -> Eval<()> {
        let object = self.object(id);
        let extensible = object.extensible;
        if matches!(object.kind, Kind::Namespace(_)) {
            return self.refuse(&key, strict);
        }
        if let Kind::Array(elements) = &object.kind {
            let length = elements.len();
            if is(&key, "length") {
                return self.set_length(id, &value);
            }
            if let Some(at) = index_of(&key) {
                let at = at as usize;
                let new = elements.get(at).is_none_or(Option::is_none);
                if new && !extensible {
                    return self.refuse(&key, strict);
                }
                self.check_elements(at + 1)?;
                self.charge((at + 1).saturating_sub(length) * 24);
                if let Kind::Array(elements) = &mut self.object_mut(id).kind {
                    if at >= elements.len() {
                        elements.resize(at + 1, None);
                    }
                    elements[at] = Some(value);
                }
                return Ok(());
            }
        }
        if let Some(property) = self.object_mut(id).properties.get_mut(&key) {
            property.slot = Slot::Data(value);
            return Ok(());
        }
        if !extensible {
            return self.refuse(&key, strict);
        }
        self.charge(80 + key.len() * 2);
        self.object_mut(id)
            .properties
            .insert(key, Property::plain(value));
        Ok(())
    }

    pub fn set_length(&mut self, id: ObjectId, value: &Value) -> Eval<()> {
        let number = self.to_number(value)?;
        if number < 0.0 || number.fract() != 0.0 {
            return Err(self.range_error("not a length an array can have"));
        }
        let length = number.min(MAX_ELEMENTS as f64 + 1.0) as usize;
        self.check_elements(length)?;
        self.charge(length * 24);
        let object = self.object_mut(id);
        if !object.frozen
            && let Kind::Array(elements) = &mut object.kind
        {
            elements.resize(length, None);
        }
        Ok(())
    }

    /// Makes or replaces a property, without asking whether it may be.
    pub fn define(&mut self, id: ObjectId, key: crate::ast::Text, property: Property) {
        let object = self.object_mut(id);
        if let Kind::Array(elements) = &mut object.kind
            && let Some(at) = index_of(&key)
            && let Slot::Data(value) = &property.slot
            && (at as usize) < MAX_ELEMENTS
        {
            let at = at as usize;
            if at >= elements.len() {
                elements.resize(at + 1, None);
            }
            elements[at] = Some(value.clone());
            return;
        }
        object.properties.insert(key, property);
    }

    /// Removes a property. `false` if it may not be.
    pub fn delete(&mut self, id: ObjectId, key: &[u16]) -> bool {
        let object = self.object_mut(id);
        if let Kind::Namespace(members) = &object.kind {
            let at = members.binary_search_by(|(name, _)| name[..].cmp(key));
            return at.is_err();
        }
        if let Kind::Array(elements) = &mut object.kind {
            if is(key, "length") {
                return false;
            }
            if let Some(at) = index_of(key) {
                if object.frozen {
                    return false;
                }
                if let Some(element) = elements.get_mut(at as usize) {
                    *element = None;
                }
                return true;
            }
        }
        match object.properties.get(key) {
            Some(property) if !property.configurable => false,
            _ => {
                object.properties.remove(key);
                true
            }
        }
    }

    /// The names of the object's own properties: array indices and other
    /// numbers first, then the rest as they were added.
    pub fn own_keys(&mut self, id: ObjectId, enumerable_only: bool) -> Eval<Vec<crate::ast::Text>> {
        let object = self.object(id);
        let mut numbers: Vec<(u32, crate::ast::Text)> = Vec::new();
        let mut names = Vec::new();
        let elements: Vec<usize> = match &object.kind {
            Kind::Array(elements) => (0..elements.len())
                .filter(|&at| elements[at].is_some())
                .collect(),
            Kind::Boxed(Value::String(units)) => (0..units.len()).collect(),
            _ => Vec::new(),
        };
        if let Kind::Namespace(members) = &object.kind {
            names.extend(members.iter().map(|(name, _)| name.clone()));
        }
        for (key, property) in object.properties.iter() {
            if enumerable_only && !property.enumerable || symbol_in(key).is_some() {
                continue;
            }
            match index_of(key) {
                Some(number) => numbers.push((number, key.clone())),
                None => names.push(key.clone()),
            }
        }
        numbers.sort_unstable_by_key(|&(number, _)| number);
        if !enumerable_only && matches!(object.kind, Kind::Array(_)) {
            names.insert(0, text("length"));
        }
        self.step((elements.len() + numbers.len() + names.len()) as u64)?;
        let mut keys: Vec<_> = elements.iter().map(|at| text(&at.to_string())).collect();
        keys.extend(numbers.into_iter().map(|(_, key)| key));
        keys.extend(names);
        self.charge(keys.len() * 24);
        Ok(keys)
    }

    /// What `for … in` goes through: its own names, then those it inherits.
    pub fn enumerable_keys(&mut self, id: ObjectId) -> Eval<Vec<crate::ast::Text>> {
        let mut seen = std::collections::HashSet::new();
        let mut keys = Vec::new();
        let mut at = Some(id);
        while let Some(holder) = at {
            for key in self.own_keys(holder, false)? {
                // A name that is not listed still hides one further up.
                let listed = self.get_own(holder, &key).is_some_and(|p| p.enumerable);
                if seen.insert(key.clone()) && listed {
                    keys.push(key);
                }
            }
            at = self.object(holder).proto;
        }
        Ok(keys)
    }

    /// Copies what `{ ...value }` copies.
    pub fn copy_properties(&mut self, from: &Value, to: ObjectId) -> Eval<()> {
        if from.is_nullish() {
            return Ok(());
        }
        let source = self.to_object(from)?;
        let mut keys = self.own_keys(source, true)?;
        keys.extend(self.own_symbols(source, true));
        for key in keys {
            let value = self.get(source, &key)?;
            self.charge(80);
            self.define(to, key, Property::plain(value));
        }
        Ok(())
    }

    /// The `length` of something like an array.
    pub fn length_of(&mut self, id: ObjectId) -> Eval<usize> {
        if let Kind::Array(elements) = &self.object(id).kind {
            return Ok(elements.len());
        }
        let length = self.get(id, &text("length"))?;
        let length = self.to_number(&length)?;
        Ok(length.clamp(0.0, 9_007_199_254_740_991.0) as usize)
    }
}
