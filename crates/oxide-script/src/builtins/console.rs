//! `console`, and how values are written out.

use std::fmt::Write;

use super::{State, symbol_in};
use crate::{
    eval::Eval,
    ops::number_to_string,
    realm::{Interp, Level},
    value::{Kind, NativeFn, ObjectId, Slot, Value, index_of, lossy, text},
};

/// How far into objects inside objects to look.
const DEPTH: usize = 2;
/// The most elements or properties written of one object.
const ITEMS: usize = 100;
/// Where writing stops.
const LENGTH: usize = 10_000;

pub(super) fn install(interp: &mut Interp) {
    let console = interp.plain();
    let global = interp.global;
    interp.hidden(global, "console", Value::Object(console));
    let methods: [(&'static str, NativeFn); 5] = [
        ("log", |i, _, a| i.log(Level::Log, a)),
        ("info", |i, _, a| i.log(Level::Info, a)),
        ("warn", |i, _, a| i.log(Level::Warn, a)),
        ("error", |i, _, a| i.log(Level::Error, a)),
        ("debug", |i, _, a| i.log(Level::Debug, a)),
    ];
    for (name, call) in methods {
        interp.method(console, name, 1, call);
    }
}

impl Interp {
    fn log(&mut self, level: Level, arguments: &[Value]) -> Eval<Value> {
        let mut line = String::new();
        for (at, value) in arguments.iter().enumerate() {
            self.step(1)?;
            if at > 0 {
                line.push(' ');
            }
            match value {
                Value::String(units) => line.push_str(&lossy(units)),
                other => self.show(&mut line, other, &mut Vec::new()),
            }
            if line.len() > LENGTH * 10 {
                break;
            }
        }
        self.step(line.len() as u64 >> 8)?;
        (self.console)(level, &line);
        Ok(Value::Undefined)
    }

    /// A value as a console shows it. Nothing of the script is run.
    pub(crate) fn inspect(&mut self, value: &Value) -> String {
        let mut written = String::new();
        self.show(&mut written, value, &mut Vec::new());
        written
    }

    /// A property found without calling anything.
    fn peek(&mut self, id: ObjectId, name: &str) -> Option<Value> {
        let key = text(name);
        let mut at = Some(id);
        while let Some(holder) = at {
            if let Some(property) = self.get_own(holder, &key) {
                return match property.slot {
                    Slot::Data(value) => Some(value),
                    Slot::Accessor { .. } => None,
                };
            }
            at = self.object(holder).proto;
        }
        None
    }

    fn show(&mut self, out: &mut String, value: &Value, inside: &mut Vec<ObjectId>) {
        if out.len() > LENGTH {
            return;
        }
        match value {
            Value::Undefined => out.push_str("undefined"),
            Value::Null => out.push_str("null"),
            Value::Boolean(value) => {
                let _ = write!(out, "{value}");
            }
            Value::Number(value) if *value == 0.0 && value.is_sign_negative() => {
                out.push_str("-0");
            }
            Value::Number(value) => out.push_str(&number_to_string(*value)),
            Value::Symbol(symbol) => out.push_str(&self.symbol_text(*symbol)),
            Value::String(units) => quote(out, units),
            Value::Object(id) if inside.contains(id) => out.push_str("[Circular]"),
            Value::Object(id) => {
                inside.push(*id);
                self.show_object(out, *id, inside);
                inside.pop();
            }
        }
    }

    fn show_object(&mut self, out: &mut String, id: ObjectId, inside: &mut Vec<ObjectId>) {
        let deep = inside.len() > DEPTH + 1;
        match &self.object(id).kind {
            Kind::Closure(closure) if closure.class.is_some() => {
                let parent = self.object(id).proto;
                let name = |value| match value {
                    Some(Value::String(name)) if !name.is_empty() => Some(lossy(&name)),
                    _ => None,
                };
                let own = name(self.peek(id, "name"));
                let _ = write!(out, "[class {}", own.as_deref().unwrap_or("(anonymous)"));
                if let Some(parent) = parent.filter(|&p| p != self.protos.function)
                    && let Some(parent) = name(self.peek(parent, "name"))
                {
                    let _ = write!(out, " extends {parent}");
                }
                out.push(']');
            }
            Kind::Closure(closure) if closure.function.is_async => match self.peek(id, "name") {
                Some(Value::String(name)) if !name.is_empty() => {
                    let _ = write!(out, "[AsyncFunction: {}]", lossy(&name));
                }
                _ => out.push_str("[AsyncFunction (anonymous)]"),
            },
            Kind::Closure(_) | Kind::Native(_) | Kind::Bound(_) => match self.peek(id, "name") {
                Some(Value::String(name)) if !name.is_empty() => {
                    let _ = write!(out, "[Function: {}]", lossy(&name));
                }
                _ => out.push_str("[Function (anonymous)]"),
            },
            Kind::Error => {
                let mut part = |name: &str| match self.peek(id, name) {
                    Some(Value::String(value)) => lossy(&value),
                    _ => String::new(),
                };
                let (name, message) = (part("name"), part("message"));
                let colon = if message.is_empty() { "" } else { ": " };
                let _ = write!(out, "{name}{colon}{message}");
            }
            Kind::RegExp(regex) => {
                let letters = crate::regexp::Flags::NAMES
                    .iter()
                    .filter(|(letter, _)| regex.flags.get(*letter));
                let letters: String = letters.map(|(letter, _)| *letter).collect();
                let _ = write!(out, "/{}/{letters}", lossy(&regex.source));
            }
            Kind::Promise(data) => {
                let (how, value) = match &data.state {
                    State::Pending(_) => ("<pending>", None),
                    State::Fulfilled(value) => ("", Some(value.clone())),
                    State::Rejected(value) => ("<rejected> ", Some(value.clone())),
                };
                let _ = write!(out, "Promise {{ {how}");
                if let Some(value) = value {
                    self.show(out, &value, inside);
                }
                out.push_str(" }");
            }
            Kind::Iterator(_) => {
                let _ = write!(out, "Object [{}] {{}}", self.iterator_tag(id));
            }
            Kind::Date(time) => out.push_str(&super::date::shown(*time)),
            Kind::Collection(held) => {
                let (flavor, size) = (held.flavor, held.len());
                if flavor.is_weak() {
                    let _ = write!(out, "{} {{ <items unknown> }}", flavor.class());
                    return;
                }
                let _ = write!(out, "{}({size})", flavor.class());
                if deep {
                    out.push_str(" [...]");
                    return;
                }
                let mut shown = Vec::new();
                let mut from = 0;
                while shown.len() <= ITEMS
                    && let Some((number, key, value)) = held.next_from(from)
                {
                    from = number + 1;
                    shown.push((key.clone(), value.clone()));
                }
                out.push(' ');
                let mut items = List::new(out, "{", "}");
                for (at, (key, value)) in shown.into_iter().enumerate() {
                    items.next();
                    if at == ITEMS {
                        items.out.push_str("...");
                        break;
                    }
                    self.show(items.out, &key, inside);
                    if flavor.has_values() {
                        items.out.push_str(" => ");
                        self.show(items.out, &value, inside);
                    }
                }
                items.end();
            }
            Kind::Boxed(value) => {
                let value = value.clone();
                let class = match value {
                    Value::String(_) => "String",
                    Value::Symbol(_) => "Symbol",
                    Value::Number(_) => "Number",
                    _ => "Boolean",
                };
                let _ = write!(out, "[{class}: ");
                self.show(out, &value, inside);
                out.push(']');
            }
            Kind::Array(elements) => {
                if deep {
                    out.push_str("[Array]");
                    return;
                }
                let length = elements.len();
                let shown: Vec<_> = elements.iter().take(ITEMS).cloned().collect();
                let mut items = List::new(out, "[", "]");
                let mut holes = 0;
                for element in shown {
                    let Some(element) = element else {
                        holes += 1;
                        continue;
                    };
                    items.holes(&mut holes);
                    items.next();
                    self.show(items.out, &element, inside);
                }
                items.holes(&mut holes);
                if length > ITEMS {
                    items.next();
                    let _ = write!(items.out, "... {} more items", length - ITEMS);
                }
                items.end();
            }
            Kind::Plain | Kind::Arguments => self.show_properties(out, id, inside, deep),
            Kind::Namespace(members) => {
                if deep {
                    out.push_str("[Module]");
                    return;
                }
                let shown: Vec<_> = members.iter().take(ITEMS + 1).cloned().collect();
                out.push_str("[Module: null prototype] ");
                let mut items = List::new(out, "{", "}");
                for (at, (key, member)) in shown.into_iter().enumerate() {
                    items.next();
                    if at == ITEMS {
                        items.out.push_str("...");
                        break;
                    }
                    let _ = write!(items.out, "{}: ", lossy(&key));
                    match self.member_value(member) {
                        Some(value) => self.show(items.out, &value, inside),
                        None => items.out.push_str("<uninitialized>"),
                    }
                }
                items.end();
            }
        }
    }

    fn show_properties(
        &mut self,
        out: &mut String,
        id: ObjectId,
        inside: &mut Vec<ObjectId>,
        deep: bool,
    ) {
        // What made it, if that was not `Object`.
        let proto = self.object(id).proto;
        if let Some(proto) = proto.filter(|&p| p != self.protos.object)
            && let Some(Value::Object(maker)) = self.peek(proto, "constructor")
            && let Some(Value::String(name)) = self.peek(maker, "name")
            && !name.is_empty()
            && *name != *text("Object")
        {
            let _ = write!(out, "{} ", lossy(&name));
        }
        if deep {
            out.push_str("[Object]");
            return;
        }
        self.spend(self.object(id).properties.len() as u64);
        let properties = &self.object(id).properties;
        let mut shown: Vec<_> = properties.iter().filter(|(_, p)| p.enumerable).collect();
        // Indices come first, in their order, as when a script lists them.
        shown.sort_by_key(|(key, _)| index_of(key).map_or((true, 0), |at| (false, at)));
        let shown: Vec<_> = shown
            .into_iter()
            .take(ITEMS + 1)
            .map(|(key, property)| (key.clone(), property.slot.clone()))
            .collect();
        let mut items = List::new(out, "{", "}");
        for (at, (key, slot)) in shown.into_iter().enumerate() {
            items.next();
            if at == ITEMS {
                items.out.push_str("...");
                break;
            }
            let bare = lossy(&key);
            if let Some(symbol) = symbol_in(&key) {
                let _ = write!(items.out, "[{}]: ", self.symbol_text(symbol));
                match slot {
                    Slot::Data(value) => self.show(items.out, &value, inside),
                    Slot::Accessor { .. } => items.out.push_str("[Accessor]"),
                }
                continue;
            }
            let plain = bare.starts_with(|c: char| !c.is_ascii_digit())
                && bare
                    .chars()
                    .all(|c| c.is_alphanumeric() || c == '_' || c == '$');
            if plain {
                items.out.push_str(&bare);
            } else {
                quote(items.out, &key);
            }
            items.out.push_str(": ");
            match slot {
                Slot::Data(value) => self.show(items.out, &value, inside),
                Slot::Accessor { .. } => items.out.push_str("[Accessor]"),
            }
        }
        items.end();
    }
}

fn quote(out: &mut String, units: &[u16]) {
    out.push('\'');
    for c in lossy(&units[..units.len().min(LENGTH)]).chars() {
        match c {
            '\'' => out.push_str("\\'"),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out.push('\'');
}

/// The brackets and commas around a list of things.
struct List<'a> {
    out: &'a mut String,
    close: &'static str,
    empty: bool,
}

impl<'a> List<'a> {
    fn new(out: &'a mut String, open: &str, close: &'static str) -> List<'a> {
        out.push_str(open);
        List {
            out,
            close,
            empty: true,
        }
    }

    /// Makes room for another thing.
    fn next(&mut self) {
        self.out.push_str(if self.empty { " " } else { ", " });
        self.empty = false;
    }

    fn holes(&mut self, holes: &mut usize) {
        if *holes > 0 {
            self.next();
            let s = if *holes == 1 { "" } else { "s" };
            let _ = write!(self.out, "<{holes} empty item{s}>");
            *holes = 0;
        }
    }

    fn end(self) {
        if !self.empty {
            self.out.push(' ');
        }
        self.out.push_str(self.close);
    }
}
