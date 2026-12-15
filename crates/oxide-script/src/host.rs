//! How a program that embeds the engine lets scripts reach it, without the
//! engine knowing what it is embedded in.
//!
//! The embedder gives the realm a [`Host`] and a prelude: a script that
//! evaluates to a function. That function is passed two functions no other
//! script can see, `host(operation, ...)`, which calls [`Host::call`], and
//! `compile(body)`, which makes a function of one parameter, `event`, from the
//! text of its body. It returns an object whose methods the embedder may then
//! call with [`Realm::invoke`](crate::Realm::invoke). Only plain values cross
//! over.

use std::any::Any;

use crate::{
    ast::{Expr, StmtKind},
    builtins::arg,
    eval::Eval,
    realm::{Interp, ROOT, Thrown},
    value::{Kind, Native, NativeFn, Object, Value, lossy, text},
};

/// A value passed between a script and its host.
#[derive(Debug, Clone, PartialEq)]
pub enum HostValue {
    Undefined,
    Null,
    Boolean(bool),
    Number(f64),
    String(String),
    /// An array.
    List(Vec<HostValue>),
}

/// What scripts can ask of the program running them.
pub trait Host: Any + Send {
    /// Does what a script asked. An error is thrown in the script as a
    /// `TypeError` with that message.
    fn call(&mut self, operation: &str, arguments: &[HostValue]) -> Result<HostValue, String>;

    /// Work done by the calls so far that should count against the script's
    /// steps, which this forgets.
    fn take_cost(&mut self) -> u64 {
        0
    }
}

/// How deep in lists a value given to the host may be.
const NESTING: u32 = 4;

// These convert what they are given, not the interpreter.
#[allow(clippy::wrong_self_convention)]
impl Interp {
    pub(crate) fn to_host(&mut self, value: &Value, depth: u32) -> Eval<HostValue> {
        Ok(match value {
            Value::Undefined => HostValue::Undefined,
            Value::Null => HostValue::Null,
            Value::Boolean(value) => HostValue::Boolean(*value),
            Value::Number(value) => HostValue::Number(*value),
            Value::Symbol(_) => {
                return Err(self.type_error("only plain values can be passed here"));
            }
            Value::String(units) => {
                self.weigh(value)?;
                HostValue::String(lossy(units))
            }
            Value::Object(id) => {
                let Kind::Array(elements) = &self.object(*id).kind else {
                    return Err(self.type_error("only plain values can be passed here"));
                };
                if depth >= NESTING {
                    return Err(self.type_error("the list is nested too deeply"));
                }
                let elements = elements.clone();
                self.step(elements.len() as u64)?;
                let mut list = Vec::with_capacity(elements.len());
                for element in elements {
                    let element = element.unwrap_or(Value::Undefined);
                    list.push(self.to_host(&element, depth + 1)?);
                }
                HostValue::List(list)
            }
        })
    }

    pub(crate) fn from_host(&mut self, value: HostValue) -> Eval<Value> {
        Ok(match value {
            HostValue::Undefined => Value::Undefined,
            HostValue::Null => Value::Null,
            HostValue::Boolean(value) => Value::Boolean(value),
            HostValue::Number(value) => Value::Number(value),
            HostValue::String(value) => self.string_value(text(&value).to_vec())?,
            HostValue::List(list) => {
                self.check_elements(list.len())?;
                self.step(list.len() as u64)?;
                let mut elements = Vec::with_capacity(list.len());
                for value in list {
                    elements.push(Some(self.from_host(value)?));
                }
                Value::Object(self.array(elements))
            }
        })
    }

    /// Runs the prelude's function and keeps what it returns.
    pub(crate) fn attach(&mut self, function: &Value) -> Eval<()> {
        let mut native = |name, call: NativeFn| {
            let proto = Some(self.protos.function);
            let native = Native {
                call,
                construct: None,
                name,
                length: 1,
            };
            Value::Object(self.alloc(Object::new(proto, Kind::Native(native))))
        };
        let given = [native("host", call_host), native("compile", compile)];
        let entries = self.call(function, Value::Undefined, &given)?;
        match entries {
            Value::Object(id) => self.entries = Some(id),
            _ => return Err(self.type_error("the prelude returned no entry points")),
        }
        Ok(())
    }

    /// Calls one of the methods the prelude returned.
    pub(crate) fn invoke(&mut self, entry: &str, arguments: &[HostValue]) -> Eval<HostValue> {
        let Some(entries) = self.entries else {
            return Err(self.type_error("there is no prelude"));
        };
        let function = self.get(entries, &text(entry))?;
        let mut values = Vec::with_capacity(arguments.len());
        for argument in arguments {
            values.push(self.from_host(argument.clone())?);
        }
        let result = self.call(&function, Value::Object(entries), &values)?;
        self.to_host(&result, 0)
    }
}

fn call_host(interp: &mut Interp, _: Value, arguments: &[Value]) -> Eval<Value> {
    let operation = interp.to_string(&arg(arguments, 0))?;
    let mut given = Vec::new();
    for value in arguments.iter().skip(1) {
        given.push(interp.to_host(value, 0)?);
    }
    let Some(host) = &mut interp.host else {
        return Err(interp.type_error("there is no host"));
    };
    let answer = host.call(&lossy(&operation), &given);
    let cost = host.take_cost();
    interp.spend(cost);
    interp.step(1)?;
    match answer {
        Ok(value) => interp.from_host(value),
        Err(message) => Err(interp.type_error(message)),
    }
}

/// Makes `function (event) { body }`, seeing only the globals.
fn compile(interp: &mut Interp, _: Value, arguments: &[Value]) -> Eval<Value> {
    let body = interp.to_string(&arg(arguments, 0))?;
    interp.step(body.len() as u64 >> 4)?;
    let source = format!("(function (event) {{\n{}\n}})", lossy(&body));
    let program = match crate::parse(&source) {
        Ok(program) => program,
        Err(error) => return Err(interp.error(Thrown::Syntax, error.message)),
    };
    // A body that closes the function early does not get to add to it.
    let function = match &program.body[..] {
        [statement] => match &statement.kind {
            StmtKind::Expr(Expr::Function(function)) => function,
            _ => return Err(interp.error(Thrown::Syntax, "not the body of a function")),
        },
        _ => return Err(interp.error(Thrown::Syntax, "not the body of a function")),
    };
    let this = Value::Undefined;
    Ok(interp.closure(function, ROOT, &this, text("on")))
}
