//! Private names of classes.
//!
//! Each time a class is made its `#names` get numbers of their own, kept in the
//! scope of the class so that only code written inside it finds them. What an
//! object holds under one is apart from its properties: nothing lists it, and
//! it is not inherited.

use super::Eval;
use crate::{
    ast::{ClassMember, Key, Name},
    realm::{Interp, Thrown},
    value::{Access, ObjectId, Private, ScopeId, Value},
};

impl Interp {
    /// Gives the private names of a class being made their numbers.
    pub(super) fn declare_privates(&mut self, scope: ScopeId, members: &[ClassMember]) {
        for member in members {
            let Key::Private(name) = &member.key else {
                continue;
            };
            // A getter and a setter share one.
            if self.scope(scope).position(name).is_none() {
                self.private_names += 1;
                let number = Value::Number(f64::from(self.private_names));
                self.scope_mut(scope)
                    .declare(name, Some(number), Access::Constant);
            }
        }
    }

    /// The number of a private name as seen from `scope`.
    pub(super) fn private_name(&mut self, scope: ScopeId, name: &str) -> Eval<u32> {
        let found = self.find(scope, name);
        match found.map(|(scope, at)| &self.scope(scope).bindings[at].value) {
            Some(Some(Value::Number(number))) => Ok(*number as u32),
            _ => Err(self.error(Thrown::Syntax, format!("`{name}` is not declared"))),
        }
    }

    fn private_of(&mut self, object: ObjectId, number: u32) -> Option<Private> {
        let held = self.object(object).privates.as_deref()?;
        let looked = held.len() as u64;
        let found = held.iter().find(|(n, _)| *n == number);
        let found = found.map(|(_, private)| private.clone());
        self.spend(looked);
        found
    }

    /// Puts something on an object under a private name, which it must not
    /// have yet.
    pub(super) fn add_private(
        &mut self,
        object: ObjectId,
        number: u32,
        private: Private,
    ) -> Eval<()> {
        if self.private_of(object, number).is_some() {
            return Err(self.type_error("the object already has these private members"));
        }
        self.charge(80);
        let held = self.object_mut(object).privates.get_or_insert_default();
        held.push((number, private));
        Ok(())
    }

    /// What `base` holds under `number`, which it must.
    fn require_private(
        &mut self,
        base: &Value,
        number: u32,
        name: &Name,
    ) -> Eval<(ObjectId, Private)> {
        if let Value::Object(object) = base
            && let Some(private) = self.private_of(*object, number)
        {
            return Ok((*object, private));
        }
        let message = format!("this value has no `{name}`: its class did not declare it");
        Err(self.type_error(message))
    }

    /// `base.#name`
    pub(super) fn get_private(&mut self, base: &Value, number: u32, name: &Name) -> Eval<Value> {
        match self.require_private(base, number, name)?.1 {
            Private::Field(value) => Ok(value),
            Private::Method(function) => Ok(Value::Object(function)),
            Private::Accessor { get: Some(get), .. } => {
                self.call(&Value::Object(get), base.clone(), &[])
            }
            Private::Accessor { get: None, .. } => {
                Err(self.type_error(format!("`{name}` has no getter")))
            }
        }
    }

    /// `base.#name = value`
    pub(super) fn set_private(
        &mut self,
        base: &Value,
        number: u32,
        name: &Name,
        value: Value,
    ) -> Eval<()> {
        let (object, private) = self.require_private(base, number, name)?;
        match private {
            Private::Field(_) => {
                let held = self.object_mut(object).privates.iter_mut();
                for (_, private) in held.flat_map(|h| h.iter_mut()).filter(|p| p.0 == number) {
                    *private = Private::Field(value.clone());
                }
                Ok(())
            }
            Private::Method(_) => {
                let message = format!("`{name}` is a method and cannot be assigned to");
                Err(self.type_error(message))
            }
            Private::Accessor { set: Some(set), .. } => {
                self.call(&Value::Object(set), base.clone(), &[value])?;
                Ok(())
            }
            Private::Accessor { set: None, .. } => {
                Err(self.type_error(format!("`{name}` has no setter")))
            }
        }
    }

    /// `#name in value`
    pub(super) fn has_private(&mut self, scope: ScopeId, name: &Name, value: &Value) -> Eval<bool> {
        let number = self.private_name(scope, name)?;
        let Value::Object(object) = value else {
            return Err(self.type_error(format!("`{name} in` needs an object")));
        };
        Ok(self.private_of(*object, number).is_some())
    }
}
