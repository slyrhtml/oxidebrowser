//! Conversions between types, and the operators.

use crate::{
    ast::{BinaryOp, Text},
    eval::Eval,
    realm::{Interp, Thrown},
    value::{Kind, Object, ObjectId, Value, lossy, text},
};

/// The longest string, in UTF-16 code units.
pub(crate) const MAX_LENGTH: usize = 1 << 24;

pub(crate) fn truth(value: &Value) -> bool {
    match value {
        Value::Undefined | Value::Null => false,
        Value::Boolean(value) => *value,
        Value::Number(value) => *value != 0.0 && !value.is_nan(),
        Value::String(value) => !value.is_empty(),
        Value::Symbol(_) | Value::Object(_) => true,
    }
}

/// A number as the language writes it.
pub(crate) fn number_to_string(number: f64) -> String {
    if number.is_nan() {
        return "NaN".to_owned();
    }
    if number == 0.0 {
        return "0".to_owned();
    }
    if number < 0.0 {
        return format!("-{}", number_to_string(-number));
    }
    if number.is_infinite() {
        return "Infinity".to_owned();
    }
    // The shortest digits that read back as this number, and where the point
    // goes among them.
    let scientific = format!("{number:e}");
    let Some((mantissa, exponent)) = scientific.split_once('e') else {
        return scientific;
    };
    let digits: String = mantissa.chars().filter(|&c| c != '.').collect();
    let count = digits.len() as i32;
    let point = exponent.parse::<i32>().unwrap_or(0) + 1;
    if count <= point && point <= 21 {
        format!("{digits}{}", "0".repeat((point - count) as usize))
    } else if 0 < point && point <= 21 {
        let (whole, part) = digits.split_at(point as usize);
        format!("{whole}.{part}")
    } else if -6 < point && point <= 0 {
        format!("0.{}{digits}", "0".repeat((-point) as usize))
    } else {
        let exponent = point - 1;
        let sign = if exponent < 0 { '-' } else { '+' };
        let (first, rest) = digits.split_at(1);
        let dot = if rest.is_empty() { "" } else { "." };
        format!("{first}{dot}{rest}e{sign}{}", exponent.abs())
    }
}

/// What the language counts as space around a number or a string.
pub(crate) fn is_space(c: char) -> bool {
    c.is_whitespace() && c != '\u{85}' || c == '\u{feff}'
}

/// The number a whole string spells.
pub(crate) fn string_to_number(units: &[u16]) -> f64 {
    let written = lossy(units);
    let written = written.trim_matches(is_space);
    if written.is_empty() {
        return 0.0;
    }
    let radix = match written.get(..2) {
        Some("0x" | "0X") => 16,
        Some("0o" | "0O") => 8,
        Some("0b" | "0B") => 2,
        _ => 10,
    };
    if radix != 10 {
        let digits = &written[2..];
        let add = |total: f64, c: char| {
            c.to_digit(radix)
                .map(|digit| total * f64::from(radix) + f64::from(digit))
        };
        return Some(digits)
            .filter(|d| !d.is_empty())
            .and_then(|d| d.chars().try_fold(0.0, add))
            .unwrap_or(f64::NAN);
    }
    match written {
        "Infinity" | "+Infinity" => f64::INFINITY,
        "-Infinity" => f64::NEG_INFINITY,
        // Rust also reads `inf` and `nan`, which the language does not.
        _ if written
            .bytes()
            .all(|b| b.is_ascii_digit() || b".eE+-".contains(&b)) =>
        {
            written.parse().unwrap_or(f64::NAN)
        }
        _ => f64::NAN,
    }
}

pub(crate) fn to_uint32(number: f64) -> u32 {
    if !number.is_finite() {
        return 0;
    }
    number.trunc().rem_euclid(4_294_967_296.0) as u32
}

pub(crate) fn to_int32(number: f64) -> i32 {
    to_uint32(number) as i32
}

pub(crate) fn strict_equals(left: &Value, right: &Value) -> bool {
    match (left, right) {
        (Value::Undefined, Value::Undefined) | (Value::Null, Value::Null) => true,
        (Value::Boolean(a), Value::Boolean(b)) => a == b,
        (Value::Number(a), Value::Number(b)) => a == b,
        (Value::String(a), Value::String(b)) => a == b,
        (Value::Symbol(a), Value::Symbol(b)) => a == b,
        (Value::Object(a), Value::Object(b)) => a == b,
        _ => false,
    }
}

// These convert what they are given, not the interpreter.
#[allow(clippy::wrong_self_convention)]
impl Interp {
    pub fn type_of(&self, value: &Value) -> &'static str {
        match value {
            Value::Undefined => "undefined",
            Value::Null => "object",
            Value::Boolean(_) => "boolean",
            Value::Number(_) => "number",
            Value::String(_) => "string",
            Value::Symbol(_) => "symbol",
            Value::Object(id) if self.object(*id).is_callable() => "function",
            Value::Object(_) => "object",
        }
    }

    /// What an object stands for where a primitive is wanted. `as_string`
    /// tries `toString` before `valueOf`.
    pub fn to_primitive(&mut self, value: &Value, as_string: bool) -> Eval<Value> {
        self.primitive_with(value, if as_string { "string" } else { "number" })
    }

    /// As `to_primitive`, for the hint (`string`, `number` or `default`) that
    /// a `Symbol.toPrimitive` method is told. For `default`, a date is a
    /// string and the rest are numbers.
    pub fn primitive_with(&mut self, value: &Value, hint: &str) -> Eval<Value> {
        let Value::Object(id) = value else {
            return Ok(value.clone());
        };
        let exotic = self.get(*id, &crate::builtins::key_of(crate::builtins::TO_PRIMITIVE))?;
        if !exotic.is_nullish() {
            if !self.is_callable(&exotic) {
                return Err(self.type_error("`Symbol.toPrimitive` is not a function"));
            }
            let result = self.call(&exotic, value.clone(), &[Value::str(hint)])?;
            if matches!(result, Value::Object(_)) {
                return Err(self.type_error("`Symbol.toPrimitive` must give a primitive value"));
            }
            return Ok(result);
        }
        let date = matches!(self.object(*id).kind, Kind::Date(_));
        let mut methods = ["valueOf", "toString"];
        if hint == "string" || hint == "default" && date {
            methods.reverse();
        }
        for name in methods {
            let method = self.get(*id, &text(name))?;
            if !self.is_callable(&method) {
                continue;
            }
            let result = self.call(&method, value.clone(), &[])?;
            if !matches!(result, Value::Object(_)) {
                return Ok(result);
            }
        }
        Err(self.type_error("this object cannot be turned into a primitive value"))
    }

    pub fn to_number(&mut self, value: &Value) -> Eval<f64> {
        Ok(match value {
            Value::Undefined => f64::NAN,
            Value::Null => 0.0,
            Value::Boolean(value) => f64::from(u8::from(*value)),
            Value::Number(value) => *value,
            Value::String(units) => {
                self.weigh(value)?;
                string_to_number(units)
            }
            Value::Symbol(_) => {
                return Err(self.type_error("a Symbol cannot be turned into a number"));
            }
            Value::Object(_) => {
                let primitive = self.to_primitive(value, false)?;
                self.to_number(&primitive)?
            }
        })
    }

    pub fn to_string(&mut self, value: &Value) -> Eval<Text> {
        Ok(match value {
            Value::Undefined => text("undefined"),
            Value::Null => text("null"),
            Value::Boolean(value) => text(if *value { "true" } else { "false" }),
            Value::Number(value) => text(&number_to_string(*value)),
            Value::String(value) => value.clone(),
            Value::Symbol(_) => {
                return Err(self.type_error("a Symbol cannot be turned into a string"));
            }
            Value::Object(_) => {
                let primitive = self.to_primitive(value, true)?;
                self.to_string(&primitive)?
            }
        })
    }

    pub fn to_object(&mut self, value: &Value) -> Eval<ObjectId> {
        let proto = match value {
            Value::Object(id) => return Ok(*id),
            Value::String(_) => self.protos.string,
            Value::Number(_) => self.protos.number,
            Value::Boolean(_) => self.protos.boolean,
            Value::Symbol(symbol) => return Ok(self.box_symbol(*symbol)),
            Value::Undefined | Value::Null => {
                return Err(self.type_error("undefined and null are not objects"));
            }
        };
        Ok(self.alloc(Object::new(Some(proto), Kind::Boxed(value.clone()))))
    }

    pub fn check_length(&mut self, units: usize) -> Eval<()> {
        if units > MAX_LENGTH {
            return Err(self.range_error("the string is too long"));
        }
        Ok(())
    }

    /// Counts the work of reading through a value, which for a long string is
    /// more than the step that asks for it.
    pub fn weigh(&mut self, value: &Value) -> Eval<()> {
        match value {
            Value::String(units) => self.step(units.len() as u64 >> 8),
            _ => Ok(()),
        }
    }

    /// A new string value, checked and counted.
    pub fn string_value(&mut self, units: Vec<u16>) -> Eval<Value> {
        self.check_length(units.len())?;
        self.charge(units.len() * 2);
        // Copying a long string is work too.
        self.step(units.len() as u64 >> 8)?;
        Ok(Value::String(units.into()))
    }

    fn loose_equals(&mut self, left: &Value, right: &Value) -> Eval<bool> {
        use Value::{Boolean, Null, Number, Object, String, Undefined};
        Ok(match (left, right) {
            (Undefined | Null, Undefined | Null) => true,
            (Undefined | Null, _) | (_, Undefined | Null) => false,
            (Number(a), String(b)) => *a == string_to_number(b),
            (String(a), Number(b)) => string_to_number(a) == *b,
            (Boolean(_), _) => {
                let left = Number(self.to_number(left)?);
                self.loose_equals(&left, right)?
            }
            (_, Boolean(_)) => {
                let right = Number(self.to_number(right)?);
                self.loose_equals(left, &right)?
            }
            (Object(_), Number(_) | String(_)) => {
                let left = self.default_primitive(left)?;
                self.loose_equals(&left, right)?
            }
            (Number(_) | String(_), Object(_)) => {
                let right = self.default_primitive(right)?;
                self.loose_equals(left, &right)?
            }
            _ => strict_equals(left, right),
        })
    }

    /// `<` and its like. `None` when one side is not a number.
    fn compare(&mut self, left: &Value, right: &Value) -> Eval<Option<std::cmp::Ordering>> {
        let left = self.to_primitive(left, false)?;
        let right = self.to_primitive(right, false)?;
        if let (Value::String(a), Value::String(b)) = (&left, &right) {
            return Ok(Some(a.cmp(b)));
        }
        let (a, b) = (self.to_number(&left)?, self.to_number(&right)?);
        Ok(a.partial_cmp(&b))
    }

    pub fn binary(&mut self, op: BinaryOp, left: Value, right: Value) -> Eval<Value> {
        use BinaryOp::*;
        use Value::{Boolean, Number};
        use std::cmp::Ordering::{Equal as Same, Greater as More, Less as Fewer};
        self.weigh(&left)?;
        self.weigh(&right)?;
        Ok(match op {
            Add => {
                if let (Number(a), Number(b)) = (&left, &right) {
                    return Ok(Number(a + b));
                }
                let left = self.default_primitive(&left)?;
                let right = self.default_primitive(&right)?;
                if matches!(left, Value::String(_)) || matches!(right, Value::String(_)) {
                    let a = self.to_string(&left)?;
                    let b = self.to_string(&right)?;
                    self.check_length(a.len() + b.len())?;
                    self.string_value([&a[..], &b[..]].concat())?
                } else {
                    Number(self.to_number(&left)? + self.to_number(&right)?)
                }
            }
            Subtract | Multiply | Divide | Remainder | Power => {
                let a = self.to_number(&left)?;
                let b = self.to_number(&right)?;
                Number(match op {
                    Subtract => a - b,
                    Multiply => a * b,
                    Divide => a / b,
                    Remainder => a % b,
                    _ => power(a, b),
                })
            }
            Equal => Boolean(self.loose_equals(&left, &right)?),
            NotEqual => Boolean(!self.loose_equals(&left, &right)?),
            StrictEqual => Boolean(strict_equals(&left, &right)),
            StrictNotEqual => Boolean(!strict_equals(&left, &right)),
            Less => Boolean(self.compare(&left, &right)? == Some(Fewer)),
            Greater => Boolean(self.compare(&left, &right)? == Some(More)),
            LessOrEqual => Boolean(matches!(self.compare(&left, &right)?, Some(Fewer | Same))),
            GreaterOrEqual => Boolean(matches!(self.compare(&left, &right)?, Some(More | Same))),
            In => {
                let Value::Object(id) = right else {
                    return Err(self.type_error("`in` needs an object on its right"));
                };
                let key = self.property_key(&left)?;
                Boolean(self.has_property(id, &key))
            }
            InstanceOf => Boolean(self.instance_of(&left, &right)?),
            ShiftLeft | ShiftRight | ShiftRightUnsigned | BitAnd | BitOr | BitXor => {
                let a = self.to_number(&left)?;
                let b = self.to_number(&right)?;
                let (x, y) = (to_int32(a), to_int32(b));
                let by = to_uint32(b) & 31;
                Number(match op {
                    ShiftLeft => f64::from(x << by),
                    ShiftRight => f64::from(x >> by),
                    ShiftRightUnsigned => f64::from(to_uint32(a) >> by),
                    BitAnd => f64::from(x & y),
                    BitOr => f64::from(x | y),
                    _ => f64::from(x ^ y),
                })
            }
        })
    }

    fn instance_of(&mut self, value: &Value, function: &Value) -> Eval<bool> {
        let Some(id) = function.object().filter(|_| self.is_callable(function)) else {
            return Err(self.type_error("`instanceof` needs a function on its right"));
        };
        if let Kind::Bound(bound) = &self.object(id).kind {
            let target = Value::Object(bound.target);
            if self.too_deep() {
                return Err(self.error(Thrown::Range, "too much recursion"));
            }
            self.calls += 1;
            let found = self.instance_of(value, &target);
            self.calls -= 1;
            return found;
        }
        let Value::Object(value) = value else {
            return Ok(false);
        };
        let Value::Object(wanted) = self.get(id, &text("prototype"))? else {
            return Err(self.type_error("the function's `prototype` is not an object"));
        };
        let mut at = self.object(*value).proto;
        while let Some(proto) = at {
            self.spend(1);
            if proto == wanted {
                return Ok(true);
            }
            at = self.object(proto).proto;
        }
        Ok(false)
    }
}

/// `**`, which differs from `powf` where one is raised to what is not a
/// finite number.
pub(crate) fn power(base: f64, exponent: f64) -> f64 {
    if exponent.is_nan() || exponent.is_infinite() && base.abs() == 1.0 {
        return f64::NAN;
    }
    base.powf(exponent)
}
