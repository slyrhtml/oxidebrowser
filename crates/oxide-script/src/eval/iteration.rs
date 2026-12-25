//! Going through what can be looped over: `for…of`, spread, destructuring and
//! what the built-ins take lists from.
//!
//! Arrays, strings, `arguments`, maps and sets are walked by place, which
//! costs nothing but a number. The iterators the engine makes are stepped
//! where they are. Anything else is asked for an iterator through
//! `[Symbol.iterator]`, and asked for each next value through `next`.

use super::{Abort, Eval};
use crate::{
    builtins::{ITERATOR, key_of},
    ops::truth,
    realm::Interp,
    value::{Kind, ObjectId, Value, text},
};

/// What a walk over a list gives of each place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Part {
    /// What a loop over it gives: the entries of a map, the values of the rest.
    Auto,
    Keys,
    Values,
    Entries,
}

/// A loop under way.
pub(crate) struct Iteration {
    source: Source,
    /// Once it has ended or failed, it is not asked to close.
    finished: bool,
}

enum Source {
    /// Walked by place; for a collection the place is the number of the next
    /// entry.
    Place { value: Value, at: usize },
    /// An iterator the engine made.
    Walker(ObjectId),
    /// An iterator a script wrote, with its `next`.
    Protocol { iterator: Value, next: Value },
}

const NOT_ITERABLE: &str = "this value cannot be looped over with `of` or spread";

impl Interp {
    /// Starts going through `value`, or throws if it cannot be.
    pub(crate) fn iterate(&mut self, value: &Value) -> Eval<Iteration> {
        let source = match value {
            Value::String(_) => Source::Place {
                value: value.clone(),
                at: 0,
            },
            Value::Object(id) => match &self.object(*id).kind {
                Kind::Array(_) | Kind::Arguments | Kind::Boxed(Value::String(_)) => Source::Place {
                    value: value.clone(),
                    at: 0,
                },
                Kind::Collection(held) if !held.flavor.is_weak() => Source::Place {
                    value: value.clone(),
                    at: 0,
                },
                Kind::Iterator(_) => Source::Walker(*id),
                _ => self.protocol(value)?,
            },
            _ => self.protocol(value)?,
        };
        Ok(Iteration {
            source,
            finished: false,
        })
    }

    fn protocol(&mut self, value: &Value) -> Eval<Source> {
        if value.is_nullish() {
            return Err(self.type_error(NOT_ITERABLE));
        }
        let method = self.get_member(value, &Value::Symbol(ITERATOR))?;
        if !self.is_callable(&method) {
            return Err(self.type_error(NOT_ITERABLE));
        }
        let iterator = self.call(&method, value.clone(), &[])?;
        if !matches!(iterator, Value::Object(_)) {
            return Err(self.type_error("an iterator must be an object"));
        }
        let next = self.get_member(&iterator, &Value::str("next"))?;
        Ok(Source::Protocol { iterator, next })
    }

    /// The next value, or `None` when there are no more.
    pub(crate) fn advance(&mut self, it: &mut Iteration) -> Eval<Option<Value>> {
        if it.finished {
            return Ok(None);
        }
        let next = match &mut it.source {
            Source::Place { value, at } => {
                let value = value.clone();
                self.next_part(&value, at, Part::Auto)
            }
            Source::Walker(id) => {
                let id = *id;
                self.walker_step(id)
            }
            Source::Protocol { iterator, next } => {
                let (iterator, next) = (iterator.clone(), next.clone());
                self.protocol_step(&iterator, &next)
            }
        };
        match next {
            Ok(Some(value)) => Ok(Some(value)),
            Ok(None) => {
                it.finished = true;
                Ok(None)
            }
            Err(error) => {
                it.finished = true;
                Err(error)
            }
        }
    }

    fn protocol_step(&mut self, iterator: &Value, next: &Value) -> Eval<Option<Value>> {
        let result = self.call(next, iterator.clone(), &[])?;
        let Value::Object(result) = result else {
            return Err(self.type_error("the result of `next` must be an object"));
        };
        let done = self.get(result, &text("done"))?;
        if truth(&done) {
            return Ok(None);
        }
        Ok(Some(self.get(result, &text("value"))?))
    }

    /// Leaves a loop early: the iterator is told, if it wants to know.
    pub(crate) fn close_iteration(&mut self, it: &mut Iteration) -> Eval<()> {
        if it.finished {
            return Ok(());
        }
        it.finished = true;
        let Source::Protocol { iterator, .. } = &it.source else {
            return Ok(());
        };
        let iterator = iterator.clone();
        let method = self.get_member(&iterator, &Value::str("return"))?;
        if method.is_nullish() {
            return Ok(());
        }
        let result = self.call(&method, iterator, &[])?;
        if !matches!(result, Value::Object(_)) {
            return Err(self.type_error("the result of `return` must be an object"));
        }
        Ok(())
    }

    /// Closes after something went wrong. What the iterator says to that is
    /// not heard, and a script that was stopped is not asked anything.
    pub(crate) fn close_after(&mut self, it: &mut Iteration, error: &Abort) {
        if matches!(error, Abort::Throw(..)) {
            let _ = self.close_iteration(it);
        }
    }

    /// Everything an iterable gives.
    pub(crate) fn spread_into(&mut self, value: &Value, into: &mut Vec<Value>) -> Eval<()> {
        let mut it = self.iterate(value)?;
        while let Some(element) = self.advance(&mut it)? {
            self.step(1)?;
            self.charge(24);
            into.push(element);
        }
        Ok(())
    }

    /// The element of a list at `at`, which is moved on; `None` at the end.
    /// For a collection, `at` is the number of its next entry.
    pub(crate) fn next_part(
        &mut self,
        value: &Value,
        at: &mut usize,
        part: Part,
    ) -> Eval<Option<Value>> {
        match value {
            Value::String(units) => {
                let Some(&first) = units.get(*at) else {
                    return Ok(None);
                };
                let paired = (0xd800..0xdc00).contains(&first)
                    && units
                        .get(*at + 1)
                        .is_some_and(|u| (0xdc00..0xe000).contains(u));
                let end = *at + if paired { 2 } else { 1 };
                let piece = Value::String(units[*at..end].into());
                *at = end;
                return Ok(Some(piece));
            }
            Value::Object(id) => match &self.object(*id).kind {
                Kind::Array(elements) => {
                    let Some(element) = elements.get(*at) else {
                        return Ok(None);
                    };
                    let element = element.clone().unwrap_or(Value::Undefined);
                    return Ok(Some(self.list_part(at, element, part)));
                }
                Kind::Boxed(Value::String(units)) => {
                    let string = Value::String(units.clone());
                    return self.next_part(&string, at, part);
                }
                Kind::Collection(held) if !held.flavor.is_weak() => {
                    let has_values = held.flavor.has_values();
                    let Some((number, key, value)) = held.next_from(*at) else {
                        return Ok(None);
                    };
                    let (key, value) = (key.clone(), value.clone());
                    *at = number + 1;
                    let value = if has_values { value } else { key.clone() };
                    let part = match part {
                        Part::Auto if has_values => Part::Entries,
                        Part::Auto => Part::Values,
                        other => other,
                    };
                    return Ok(Some(match part {
                        Part::Keys => key,
                        Part::Values | Part::Auto => value,
                        Part::Entries => Value::Object(self.array(vec![Some(key), Some(value)])),
                    }));
                }
                // Walkers go through anything with a length.
                _ if part != Part::Auto || matches!(self.object(*id).kind, Kind::Arguments) => {
                    let length = self.length_of(*id)?;
                    if *at >= length {
                        return Ok(None);
                    }
                    let element = self.get(*id, &text(&at.to_string()))?;
                    return Ok(Some(self.list_part(at, element, part)));
                }
                _ => {}
            },
            _ => {}
        }
        Err(self.type_error(NOT_ITERABLE))
    }

    /// What a place of a list gives, and the place after it.
    fn list_part(&mut self, at: &mut usize, element: Value, part: Part) -> Value {
        let place = *at;
        *at += 1;
        match part {
            Part::Keys => Value::Number(place as f64),
            Part::Entries => {
                Value::Object(self.array(vec![Some(Value::Number(place as f64)), Some(element)]))
            }
            Part::Values | Part::Auto => element,
        }
    }

    /// `{ value, done }`, as `next` gives.
    pub(crate) fn iteration_result(&mut self, value: Value, done: bool) -> Value {
        let made = self.plain();
        self.charge(160);
        self.define(made, text("value"), crate::value::Property::plain(value));
        self.define(
            made,
            text("done"),
            crate::value::Property::plain(Value::Boolean(done)),
        );
        Value::Object(made)
    }

    /// Whether `value` has a `[Symbol.iterator]`.
    pub(crate) fn is_iterable(&mut self, value: &Value) -> Eval<bool> {
        match value {
            Value::String(_) => Ok(true),
            Value::Object(id) => {
                let method = self.get(*id, &key_of(ITERATOR))?;
                Ok(self.is_callable(&method))
            }
            _ => Ok(false),
        }
    }
}
