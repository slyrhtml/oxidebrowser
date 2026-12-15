//! The iterators the engine makes: those of arrays, maps, sets, strings and
//! `matchAll`.
//!
//! One of these remembers what it goes through and where it has got to, and
//! steps the way a loop over the same list does. All of them have one `next`
//! and one parent, whose `[Symbol.iterator]` gives back the iterator itself,
//! so they can be looped over too.

use super::{ITERATOR, TO_STRING_TAG, key_of};
use crate::{
    eval::{Eval, Part},
    realm::Interp,
    value::{Kind, Native, NativeFn, Object, ObjectId, Property, SymbolId, Value},
};

/// Which kind of list an iterator is for. It decides what the iterator calls
/// itself.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Which {
    Array,
    Map,
    Set,
    String,
    RegExp,
}

const TAGS: [&str; 5] = [
    "Array Iterator",
    "Map Iterator",
    "Set Iterator",
    "String Iterator",
    "RegExp String Iterator",
];

#[derive(Debug)]
pub(crate) struct Walker {
    /// What it goes through, until it has gone through it.
    source: Value,
    /// Its place, or for a collection the number of the next entry.
    at: usize,
    part: Part,
    done: bool,
}

pub(crate) fn install(interp: &mut Interp) {
    let base = interp.plain();
    interp.protos.iterator = base;
    interp.symbol_method(base, ITERATOR, "[Symbol.iterator]", 0, |_, this, _| {
        Ok(this)
    });
    for (at, tag) in TAGS.iter().enumerate() {
        let proto = interp.alloc(Object::new(Some(base), Kind::Plain));
        interp.method(proto, "next", 0, next);
        interp.define(
            proto,
            key_of(TO_STRING_TAG),
            Property::fixed(Value::str(tag)),
        );
        interp.protos.walkers[at] = proto;
    }
}

fn next(interp: &mut Interp, this: Value, _: &[Value]) -> Eval<Value> {
    let walker = this
        .object()
        .filter(|&id| matches!(interp.object(id).kind, Kind::Iterator(_)));
    let Some(id) = walker else {
        return Err(interp.type_error("`next` needs an iterator that the engine made"));
    };
    Ok(match interp.walker_step(id)? {
        Some(value) => interp.iteration_result(value, false),
        None => interp.iteration_result(Value::Undefined, true),
    })
}

impl Interp {
    /// An iterator over `source`, giving `part` of each place.
    pub(crate) fn new_walker(&mut self, source: Value, part: Part, which: Which) -> Value {
        self.charge(160);
        let proto = Some(self.protos.walkers[which as usize]);
        let walker = Walker {
            source,
            at: 0,
            part,
            done: false,
        };
        Value::Object(self.alloc(Object::new(proto, Kind::Iterator(Box::new(walker)))))
    }

    /// What an iterator that the engine made calls itself.
    pub(crate) fn iterator_tag(&self, id: ObjectId) -> &'static str {
        let proto = self.object(id).proto;
        let at = self.protos.walkers.iter().position(|&p| Some(p) == proto);
        TAGS[at.unwrap_or(0)]
    }

    /// The next of what an iterator that the engine made goes through.
    pub(crate) fn walker_step(&mut self, id: ObjectId) -> Eval<Option<Value>> {
        let Kind::Iterator(walker) = &self.object(id).kind else {
            return Err(self.type_error("this is not an iterator that the engine made"));
        };
        if walker.done {
            return Ok(None);
        }
        let (source, mut at, part) = (walker.source.clone(), walker.at, walker.part);
        let next = self.next_part(&source, &mut at, part);
        if let Kind::Iterator(walker) = &mut self.object_mut(id).kind {
            walker.at = at;
            if !matches!(next, Ok(Some(_))) {
                walker.done = true;
                walker.source = Value::Undefined;
            }
        }
        next
    }

    /// Adds a function to an object, named by a symbol.
    pub(crate) fn symbol_method(
        &mut self,
        on: ObjectId,
        symbol: SymbolId,
        name: &'static str,
        length: u8,
        call: NativeFn,
    ) -> ObjectId {
        let made = self.native(Native {
            call,
            construct: None,
            name,
            length,
        });
        self.define(on, key_of(symbol), Property::hidden(Value::Object(made)));
        made
    }

    /// Adds a function to an object under its name and also as
    /// `[Symbol.iterator]`, as `values` is of an array.
    pub(crate) fn iterator_method(
        &mut self,
        on: ObjectId,
        name: &'static str,
        length: u8,
        call: NativeFn,
    ) {
        self.method(on, name, length, call);
        if let Some(made) = self.peek_method(on, name) {
            self.define(on, key_of(ITERATOR), Property::hidden(made));
        }
    }

    pub(crate) fn peek_method(&mut self, on: ObjectId, name: &str) -> Option<Value> {
        match self.get_own(on, &crate::value::text(name))?.slot {
            crate::value::Slot::Data(value) => Some(value),
            crate::value::Slot::Accessor { .. } => None,
        }
    }
}
