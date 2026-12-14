//! Promises, and the queue of jobs they are settled by.

use super::arg;
use crate::{
    eval::{Abort, Coroutine, Eval},
    realm::{Interp, Level},
    value::{Bound, Kind, Native, NativeFn, Object, ObjectId, Property, Value, text},
};

#[derive(Debug)]
pub(crate) struct PromiseData {
    pub state: State,
    /// Whether anything has asked how it turned out.
    pub handled: bool,
}

#[derive(Debug)]
pub(crate) enum State {
    Pending(Vec<Reaction>),
    Fulfilled(Value),
    Rejected(Value),
}

/// What is to happen when a promise is settled.
#[derive(Debug)]
pub(crate) enum Reaction {
    Then {
        on_fulfilled: Option<Value>,
        on_rejected: Option<Value>,
        /// The promise that what the handler does settles.
        next: Option<ObjectId>,
    },
    /// An `async` function carries on.
    Resume(Box<Coroutine>),
}

/// Something waiting for the script that is running to finish.
#[derive(Debug)]
pub(crate) enum Job {
    React {
        reaction: Reaction,
        value: Value,
        rejected: bool,
    },
    /// A promise was resolved with something that has a `then`.
    Adopt {
        promise: ObjectId,
        thenable: Value,
        then: Value,
    },
    /// `queueMicrotask`.
    Call(Value),
}

/// Rough size of a job or a reaction, for counting what is held.
pub(crate) const JOB_BYTES: usize = 96;
/// And of a function that is waiting.
const WAITING_BYTES: usize = 2048;

impl Reaction {
    pub fn bytes(&self) -> usize {
        match self {
            Reaction::Then { .. } => JOB_BYTES,
            Reaction::Resume(_) => WAITING_BYTES,
        }
    }
}

pub(super) fn install(interp: &mut Interp) {
    let prototype = interp.plain();
    interp.protos.promise = prototype;
    let native = Native {
        call: |interp, _, _| Err(interp.type_error("a Promise is made with `new`")),
        construct: Some(construct),
        name: "Promise",
        length: 1,
    };
    let promise = interp.constructor(native, prototype);
    interp.method(prototype, "then", 2, then);
    interp.method(prototype, "catch", 1, catch);
    interp.method(prototype, "finally", 1, finally);
    interp.method(promise, "resolve", 1, |interp, _, arguments| {
        let made = interp.promise_resolve(arg(arguments, 0))?;
        Ok(Value::Object(made))
    });
    interp.method(promise, "reject", 1, |interp, _, arguments| {
        let made = interp.new_promise();
        interp.settle(made, arg(arguments, 0), true);
        Ok(Value::Object(made))
    });
    let combinators: [(&'static str, NativeFn); 4] = [
        ("all", |i, _, a| i.combine(Combinator::All, a)),
        ("allSettled", |i, _, a| i.combine(Combinator::AllSettled, a)),
        ("any", |i, _, a| i.combine(Combinator::Any, a)),
        ("race", |i, _, a| i.combine(Combinator::Race, a)),
    ];
    for (name, call) in combinators {
        interp.method(promise, name, 1, call);
    }
    let global = interp.global;
    interp.method(global, "queueMicrotask", 1, |interp, _, arguments| {
        let function = arg(arguments, 0);
        if !interp.is_callable(&function) {
            return Err(interp.type_error("queueMicrotask needs a function"));
        }
        interp.queue(Job::Call(function));
        Ok(Value::Undefined)
    });
}

fn construct(interp: &mut Interp, _: Value, arguments: &[Value]) -> Eval<Value> {
    let executor = arg(arguments, 0);
    if !interp.is_callable(&executor) {
        return Err(interp.type_error("a Promise needs a function to run"));
    }
    let promise = interp.new_promise();
    let (resolve, reject) = interp.resolvers(promise);
    match interp.call(&executor, Value::Undefined, &[resolve, reject.clone()]) {
        Ok(_) => {}
        Err(Abort::Throw(thrown, _)) => {
            interp.call(&reject, Value::Undefined, &[thrown])?;
        }
        Err(other) => return Err(other),
    }
    Ok(Value::Object(promise))
}

fn then(interp: &mut Interp, this: Value, arguments: &[Value]) -> Eval<Value> {
    let Some(promise) = this.object().filter(|&id| interp.is_promise(id)) else {
        return Err(interp.type_error("`then` needs a promise"));
    };
    let handler = |interp: &Interp, at| Some(arg(arguments, at)).filter(|v| interp.is_callable(v));
    let next = interp.new_promise();
    let reaction = Reaction::Then {
        on_fulfilled: handler(interp, 0),
        on_rejected: handler(interp, 1),
        next: Some(next),
    };
    interp.react(promise, reaction);
    Ok(Value::Object(next))
}

/// Calls the `then` that `on` has, whatever it is.
fn call_then(interp: &mut Interp, on: Value, handlers: [Value; 2]) -> Eval<Value> {
    let then = interp.get_member(&on, &Value::str("then"))?;
    if !interp.is_callable(&then) {
        return Err(interp.type_error("this value has no `then`"));
    }
    interp.call(&then, on, &handlers)
}

fn catch(interp: &mut Interp, this: Value, arguments: &[Value]) -> Eval<Value> {
    call_then(interp, this, [Value::Undefined, arg(arguments, 0)])
}

fn finally(interp: &mut Interp, this: Value, arguments: &[Value]) -> Eval<Value> {
    let function = arg(arguments, 0);
    if !interp.is_callable(&function) {
        return call_then(interp, this, [function.clone(), function]);
    }
    let kept: NativeFn = |interp, _, arguments| {
        let back: NativeFn = |_, _, arguments| Ok(arg(arguments, 0));
        after(interp, arguments, back)
    };
    let passed: NativeFn = |interp, _, arguments| {
        let back: NativeFn =
            |interp, _, arguments| Err(Abort::Throw(arg(arguments, 0), interp.line));
        after(interp, arguments, back)
    };
    let kept = interp.bound(kept, vec![function.clone()]);
    let passed = interp.bound(passed, vec![function]);
    call_then(interp, this, [kept, passed])
}

/// Runs the function of a `finally`, waits for what it gives, then carries on
/// with how things were: `arguments` are the function and the outcome.
fn after(interp: &mut Interp, arguments: &[Value], back: NativeFn) -> Eval<Value> {
    let given = interp.call(&arg(arguments, 0), Value::Undefined, &[])?;
    let waited = interp.promise_resolve(given)?;
    let back = interp.bound(back, vec![arg(arguments, 1)]);
    call_then(interp, Value::Object(waited), [back, Value::Undefined])
}

#[derive(Clone, Copy)]
enum Combinator {
    All,
    AllSettled,
    Any,
    Race,
}

/// The bound arguments of a function that gathers one outcome: how many are
/// still to come, the array they go into, the promise of the whole, and the
/// place of this one. What the reaction passes comes after.
fn gather(interp: &mut Interp, arguments: &[Value], entry: Value, failed: bool) -> Eval<Value> {
    let (Value::Object(left), Value::Object(values), Value::Object(whole), Value::Number(at)) = (
        arg(arguments, 0),
        arg(arguments, 1),
        arg(arguments, 2),
        arg(arguments, 3),
    ) else {
        return Ok(Value::Undefined);
    };
    let Kind::Array(elements) = &mut interp.object_mut(values).kind else {
        return Ok(Value::Undefined);
    };
    match elements.get_mut(at as usize) {
        // A hole is one that has not come yet.
        Some(element @ None) => *element = Some(entry),
        _ => return Ok(Value::Undefined),
    }
    let Kind::Boxed(Value::Number(count)) = &mut interp.object_mut(left).kind else {
        return Ok(Value::Undefined);
    };
    *count -= 1.0;
    if *count == 0.0 {
        interp.gathered(whole, values, failed)?;
    }
    Ok(Value::Undefined)
}

/// `{ status, value }` or `{ status, reason }`, for `allSettled`.
fn outcome(interp: &mut Interp, status: &str, name: &str, value: Value) -> Value {
    let made = interp.plain();
    interp.define(made, text("status"), Property::plain(Value::str(status)));
    interp.define(made, text(name), Property::plain(value));
    Value::Object(made)
}

impl Interp {
    pub(crate) fn queue(&mut self, job: Job) {
        self.charge(JOB_BYTES);
        self.jobs.push_back(job);
    }

    pub(crate) fn new_promise(&mut self) -> ObjectId {
        let data = PromiseData {
            state: State::Pending(Vec::new()),
            handled: false,
        };
        let proto = Some(self.protos.promise);
        self.alloc(Object::new(proto, Kind::Promise(Box::new(data))))
    }

    pub(crate) fn is_promise(&self, id: ObjectId) -> bool {
        matches!(self.object(id).kind, Kind::Promise(_))
    }

    /// A built-in function with some of its arguments already given.
    fn bound(&mut self, call: NativeFn, arguments: Vec<Value>) -> Value {
        let target = self.native(Native {
            call,
            construct: None,
            name: "",
            length: 1,
        });
        self.charge(arguments.len() * 24);
        let bound = Bound {
            target,
            this: Value::Undefined,
            arguments,
        };
        let proto = Some(self.protos.function);
        Value::Object(self.alloc(Object::new(proto, Kind::Bound(Box::new(bound)))))
    }

    /// The pair of functions that resolve or reject `promise`. Only the first
    /// call of either does anything.
    fn resolvers(&mut self, promise: ObjectId) -> (Value, Value) {
        let spent = self.alloc(Object::new(None, Kind::Boxed(Value::Boolean(false))));
        let given = vec![Value::Object(spent), Value::Object(promise)];
        let resolve: NativeFn = |interp, _, arguments| {
            if let Some(promise) = interp.first_time(arguments) {
                interp.resolve_promise(promise, arg(arguments, 2))?;
            }
            Ok(Value::Undefined)
        };
        let reject: NativeFn = |interp, _, arguments| {
            if let Some(promise) = interp.first_time(arguments) {
                interp.settle(promise, arg(arguments, 2), true);
            }
            Ok(Value::Undefined)
        };
        (
            self.bound(resolve, given.clone()),
            self.bound(reject, given),
        )
    }

    /// The promise a resolving function is for, the first time one is called.
    fn first_time(&mut self, arguments: &[Value]) -> Option<ObjectId> {
        let spent = arg(arguments, 0).object()?;
        let Kind::Boxed(Value::Boolean(used)) = &mut self.object_mut(spent).kind else {
            return None;
        };
        if std::mem::replace(used, true) {
            return None;
        }
        arg(arguments, 1).object()
    }

    /// Resolves `promise` with `value`, which may itself be still to come.
    pub(crate) fn resolve_promise(&mut self, promise: ObjectId, value: Value) -> Eval<()> {
        let Value::Object(id) = value else {
            self.settle(promise, value, false);
            return Ok(());
        };
        if id == promise {
            let Abort::Throw(error, _) = self.type_error("a promise cannot resolve to itself")
            else {
                return Ok(());
            };
            self.settle(promise, error, true);
            return Ok(());
        }
        match self.get(id, &text("then")) {
            Ok(then) if self.is_callable(&then) => self.queue(Job::Adopt {
                promise,
                thenable: value,
                then,
            }),
            Ok(_) => self.settle(promise, value, false),
            Err(Abort::Throw(thrown, _)) => self.settle(promise, thrown, true),
            Err(other) => return Err(other),
        }
        Ok(())
    }

    /// `value` if it is a promise, and otherwise one resolved with it.
    pub(crate) fn promise_resolve(&mut self, value: Value) -> Eval<ObjectId> {
        if let Some(id) = value.object()
            && self.is_promise(id)
        {
            return Ok(id);
        }
        let promise = self.new_promise();
        self.resolve_promise(promise, value)?;
        Ok(promise)
    }

    /// Fulfils or rejects a promise that is still pending.
    pub(crate) fn settle(&mut self, promise: ObjectId, value: Value, rejected: bool) {
        let Kind::Promise(data) = &mut self.object_mut(promise).kind else {
            return;
        };
        if !matches!(data.state, State::Pending(_)) {
            return;
        }
        let state = if rejected {
            State::Rejected(value.clone())
        } else {
            State::Fulfilled(value.clone())
        };
        let State::Pending(reactions) = std::mem::replace(&mut data.state, state) else {
            return;
        };
        if rejected && !data.handled {
            self.unhandled.push(promise);
        }
        for reaction in reactions {
            self.queue(Job::React {
                reaction,
                value: value.clone(),
                rejected,
            });
        }
    }

    /// Has `reaction` happen once `promise` is settled.
    pub(crate) fn react(&mut self, promise: ObjectId, reaction: Reaction) {
        self.charge(reaction.bytes());
        let Kind::Promise(data) = &mut self.object_mut(promise).kind else {
            return;
        };
        data.handled = true;
        let (value, rejected) = match &mut data.state {
            State::Pending(reactions) => return reactions.push(reaction),
            State::Fulfilled(value) => (value.clone(), false),
            State::Rejected(value) => (value.clone(), true),
        };
        self.queue(Job::React {
            reaction,
            value,
            rejected,
        });
    }

    /// Runs the jobs waiting, and those they add, then reports the rejections
    /// nothing took care of.
    pub(crate) fn run_jobs(&mut self) -> Eval<()> {
        while let Some(job) = self.jobs.pop_front() {
            self.calls = 0;
            self.step(1)?;
            self.run_job(job)?;
        }
        for promise in std::mem::take(&mut self.unhandled) {
            let Kind::Promise(data) = &self.object(promise).kind else {
                continue;
            };
            if let (false, State::Rejected(reason)) = (data.handled, &data.state) {
                let reason = reason.clone();
                self.report(&reason, " (in promise)");
            }
        }
        Ok(())
    }

    /// Says on the console what was thrown where nothing could catch it.
    fn report(&mut self, thrown: &Value, place: &str) {
        let message = self.describe_thrown(thrown);
        let message = message.replacen("uncaught", &format!("uncaught{place}"), 1);
        (self.console)(Level::Error, &message);
    }

    fn run_job(&mut self, job: Job) -> Eval<()> {
        match job {
            Job::Call(function) => match self.call(&function, Value::Undefined, &[]) {
                Err(Abort::Throw(thrown, _)) => self.report(&thrown, ""),
                other => drop(other?),
            },
            Job::Adopt {
                promise,
                thenable,
                then,
            } => {
                let (resolve, reject) = self.resolvers(promise);
                match self.call(&then, thenable, &[resolve, reject.clone()]) {
                    Err(Abort::Throw(thrown, _)) => {
                        self.call(&reject, Value::Undefined, &[thrown])?;
                    }
                    other => drop(other?),
                }
            }
            Job::React {
                reaction,
                value,
                rejected,
            } => match reaction {
                Reaction::Resume(waiting) => {
                    let outcome = if rejected { Err(value) } else { Ok(value) };
                    self.resume(waiting, outcome)?;
                }
                Reaction::Then {
                    on_fulfilled,
                    on_rejected,
                    next,
                } => {
                    let handler = if rejected { on_rejected } else { on_fulfilled };
                    let Some(handler) = handler else {
                        // Passed on as it is.
                        if let Some(next) = next {
                            self.settle(next, value, rejected);
                        }
                        return Ok(());
                    };
                    match (self.call(&handler, Value::Undefined, &[value]), next) {
                        (Ok(given), Some(next)) => self.resolve_promise(next, given)?,
                        (Ok(_), None) => {}
                        (Err(Abort::Throw(thrown, _)), Some(next)) => {
                            self.settle(next, thrown, true);
                        }
                        (Err(Abort::Throw(thrown, _)), None) => self.report(&thrown, ""),
                        (Err(other), _) => return Err(other),
                    }
                }
            },
        }
        Ok(())
    }

    /// `Promise.all` and its kin.
    fn combine(&mut self, how: Combinator, arguments: &[Value]) -> Eval<Value> {
        let whole = self.new_promise();
        let mut items = Vec::new();
        match self.spread_into(&arg(arguments, 0), &mut items) {
            Ok(()) => {}
            Err(Abort::Throw(thrown, _)) => {
                self.settle(whole, thrown, true);
                return Ok(Value::Object(whole));
            }
            Err(other) => return Err(other),
        }
        let values = self.array(vec![None; items.len()]);
        let count = Value::Number(items.len() as f64);
        let left = self.alloc(Object::new(None, Kind::Boxed(count)));
        let (resolve, reject) = self.resolvers(whole);
        if items.is_empty() && !matches!(how, Combinator::Race) {
            self.gathered(whole, values, matches!(how, Combinator::Any))?;
        }
        for (at, item) in items.into_iter().enumerate() {
            self.step(1)?;
            let promise = self.promise_resolve(item)?;
            let place = vec![
                Value::Object(left),
                Value::Object(values),
                Value::Object(whole),
                Value::Number(at as f64),
            ];
            let (on_fulfilled, on_rejected) = match how {
                Combinator::Race => (resolve.clone(), reject.clone()),
                Combinator::All => {
                    let value: NativeFn =
                        |interp, _, arguments| gather(interp, arguments, arg(arguments, 4), false);
                    (self.bound(value, place), reject.clone())
                }
                Combinator::Any => {
                    let error: NativeFn =
                        |interp, _, arguments| gather(interp, arguments, arg(arguments, 4), true);
                    (resolve.clone(), self.bound(error, place))
                }
                Combinator::AllSettled => {
                    let value: NativeFn = |interp, _, arguments| {
                        let entry = outcome(interp, "fulfilled", "value", arg(arguments, 4));
                        gather(interp, arguments, entry, false)
                    };
                    let error: NativeFn = |interp, _, arguments| {
                        let entry = outcome(interp, "rejected", "reason", arg(arguments, 4));
                        gather(interp, arguments, entry, false)
                    };
                    (self.bound(value, place.clone()), self.bound(error, place))
                }
            };
            let reaction = Reaction::Then {
                on_fulfilled: Some(on_fulfilled),
                on_rejected: Some(on_rejected),
                next: None,
            };
            self.react(promise, reaction);
        }
        Ok(Value::Object(whole))
    }

    /// Settles the whole of a combinator once every outcome is in. `failed` is
    /// for `any`, when all of them were rejections.
    fn gathered(&mut self, whole: ObjectId, values: ObjectId, failed: bool) -> Eval<()> {
        if !failed {
            return self.resolve_promise(whole, Value::Object(values));
        }
        let error = self.make_error(self.protos.error, Some(text("all promises were rejected")));
        let name = Property::hidden(Value::str("AggregateError"));
        self.define(error, text("name"), name);
        let errors = Property::hidden(Value::Object(values));
        self.define(error, text("errors"), errors);
        self.settle(whole, Value::Object(error), true);
        Ok(())
    }
}
