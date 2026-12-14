//! `Number`, `Boolean`, `Math` and the global number functions.

use super::arg;
use crate::{
    eval::Eval,
    ops::{is_space, number_to_string, power, truth},
    realm::Interp,
    value::{Kind, Native, NativeFn, Object, ObjectId, Value, lossy},
};

/// The number that the start of a string spells.
fn parse_float(written: &str) -> f64 {
    let written = written.trim_start_matches(is_space);
    let unsigned = written.trim_start_matches(['+', '-']);
    if unsigned.len() + 1 >= written.len() && unsigned.starts_with("Infinity") {
        return if written.starts_with('-') {
            f64::NEG_INFINITY
        } else {
            f64::INFINITY
        };
    }
    let bytes = written.as_bytes();
    let digits = |mut at: usize| {
        while bytes.get(at).is_some_and(u8::is_ascii_digit) {
            at += 1;
        }
        at
    };
    let sign = usize::from(matches!(bytes.first(), Some(b'+' | b'-')));
    let mut end = digits(sign);
    if bytes.get(end) == Some(&b'.') {
        end = digits(end + 1);
    }
    if matches!(bytes.get(end), Some(b'e' | b'E')) {
        let sign = usize::from(matches!(bytes.get(end + 1), Some(b'+' | b'-')));
        let after = digits(end + 1 + sign);
        if after > end + 1 + sign {
            end = after;
        }
    }
    written[..end].parse().unwrap_or(f64::NAN)
}

fn parse_int(written: &str, radix: f64) -> f64 {
    let written = written.trim_start_matches(is_space);
    let (negative, mut digits) = match written.as_bytes().first() {
        Some(b'-') => (true, &written[1..]),
        Some(b'+') => (false, &written[1..]),
        _ => (false, written),
    };
    let mut radix = crate::ops::to_int32(radix);
    if (radix == 0 || radix == 16)
        && let Some(rest) = digits
            .strip_prefix("0x")
            .or_else(|| digits.strip_prefix("0X"))
    {
        digits = rest;
        radix = 16;
    }
    if radix == 0 {
        radix = 10;
    }
    if !(2..=36).contains(&radix) {
        return f64::NAN;
    }
    let radix = radix as u32;
    let mut read = digits.chars().map_while(|c| c.to_digit(radix)).peekable();
    if read.peek().is_none() {
        return f64::NAN;
    }
    let total = read.fold(0.0, |total, digit| {
        total * f64::from(radix) + f64::from(digit)
    });
    if negative { -total } else { total }
}

/// A number written in a base other than ten.
fn in_radix(number: f64, radix: u32) -> String {
    if radix == 10 || !number.is_finite() {
        return number_to_string(number);
    }
    let digit = |value: f64| char::from_digit(value as u32, radix).unwrap_or('0');
    let size = number.abs();
    let mut whole = size.trunc();
    let mut part = size - whole;
    let mut digits = Vec::new();
    loop {
        digits.push(digit(whole % f64::from(radix)));
        whole = (whole / f64::from(radix)).trunc();
        if whole == 0.0 {
            break;
        }
    }
    let mut written: String = digits.into_iter().rev().collect();
    if part > 0.0 {
        written.push('.');
        // A double has no more than this many places that mean anything.
        for _ in 0..52 {
            part *= f64::from(radix);
            written.push(digit(part.trunc()));
            part -= part.trunc();
            if part == 0.0 {
                break;
            }
        }
    }
    if number < 0.0 {
        written.insert(0, '-');
    }
    written
}

/// `toFixed`, rounding halves away from zero.
fn fixed(number: f64, places: usize) -> String {
    if !number.is_finite() || number.abs() >= 1e21 {
        return number_to_string(number);
    }
    // Rust rounds halves to even, so look at enough further places to round
    // here instead.
    let long = format!("{:.*}", places + 40, number.abs());
    let (whole, part) = long.split_once('.').unwrap_or((&long, ""));
    let mut digits: Vec<u8> = whole.bytes().chain(part.bytes().take(places)).collect();
    if part.as_bytes().get(places).is_some_and(|&d| d >= b'5') {
        let mut at = digits.len();
        loop {
            if at == 0 {
                digits.insert(0, b'1');
                break;
            }
            at -= 1;
            if digits[at] == b'9' {
                digits[at] = b'0';
            } else {
                digits[at] += 1;
                break;
            }
        }
    }
    let point = digits.len() - places;
    let mut written = String::new();
    if number < 0.0 {
        written.push('-');
    }
    for (at, &digit) in digits.iter().enumerate() {
        if at == point {
            written.push('.');
        }
        written.push(char::from(digit));
    }
    written
}

impl Interp {
    /// The number or boolean a method of one was called on.
    fn this_primitive(&mut self, this: &Value, kind: &str) -> Eval<Value> {
        let value = match this {
            Value::Object(id) => match &self.object(*id).kind {
                Kind::Boxed(value) => value.clone(),
                _ => Value::Undefined,
            },
            other => other.clone(),
        };
        if self.type_of(&value) != kind {
            return Err(self.type_error(format!("this is not a {kind}")));
        }
        Ok(value)
    }

    fn boxed(&mut self, proto: ObjectId, value: Value) -> Value {
        Value::Object(self.alloc(Object::new(Some(proto), Kind::Boxed(value))))
    }

    fn argument_number(&mut self, arguments: &[Value], at: usize) -> Eval<f64> {
        self.to_number(&arg(arguments, at))
    }
}

pub(super) fn install(interp: &mut Interp) {
    number(interp);
    boolean(interp);
    math(interp);
}

fn number(interp: &mut Interp) {
    let prototype = interp.protos.number;
    let native = Native {
        call: |interp, _, arguments| {
            Ok(Value::Number(match arguments.first() {
                None => 0.0,
                Some(value) => interp.to_number(value)?,
            }))
        },
        construct: Some(|interp, _, arguments| {
            let value = match arguments.first() {
                None => 0.0,
                Some(value) => interp.to_number(value)?,
            };
            Ok(interp.boxed(interp.protos.number, Value::Number(value)))
        }),
        name: "Number",
        length: 1,
    };
    let number = interp.constructor(native, prototype);
    for (name, value) in [
        ("MAX_SAFE_INTEGER", 9_007_199_254_740_991.0),
        ("MIN_SAFE_INTEGER", -9_007_199_254_740_991.0),
        ("MAX_VALUE", f64::MAX),
        ("MIN_VALUE", f64::from_bits(1)),
        ("EPSILON", f64::EPSILON),
        ("POSITIVE_INFINITY", f64::INFINITY),
        ("NEGATIVE_INFINITY", f64::NEG_INFINITY),
        ("NaN", f64::NAN),
    ] {
        interp.constant(number, name, Value::Number(value));
    }
    // These, unlike the globals, convert nothing.
    let checks: [(&'static str, NativeFn); 4] = [
        ("isNaN", |_, _, a| {
            Ok(Value::Boolean(
                matches!(arg(a, 0), Value::Number(n) if n.is_nan()),
            ))
        }),
        ("isFinite", |_, _, a| {
            Ok(Value::Boolean(
                matches!(arg(a, 0), Value::Number(n) if n.is_finite()),
            ))
        }),
        ("isInteger", |_, _, a| {
            Ok(Value::Boolean(
                matches!(arg(a, 0), Value::Number(n) if n.is_finite() && n.fract() == 0.0),
            ))
        }),
        ("isSafeInteger", |_, _, a| {
            Ok(Value::Boolean(matches!(
                arg(a, 0),
                Value::Number(n) if n.fract() == 0.0 && n.abs() <= 9_007_199_254_740_991.0
            )))
        }),
    ];
    for (name, call) in checks {
        interp.method(number, name, 1, call);
    }

    let global = interp.global;
    for on in [global, number] {
        interp.method(on, "parseFloat", 1, |interp, _, arguments| {
            let written = interp.to_string(&arg(arguments, 0))?;
            Ok(Value::Number(parse_float(&lossy(&written))))
        });
        interp.method(on, "parseInt", 2, |interp, _, arguments| {
            let written = interp.to_string(&arg(arguments, 0))?;
            let radix = interp.argument_number(arguments, 1)?;
            Ok(Value::Number(parse_int(&lossy(&written), radix)))
        });
    }
    interp.method(global, "isNaN", 1, |interp, _, arguments| {
        let number = interp.argument_number(arguments, 0)?;
        Ok(Value::Boolean(number.is_nan()))
    });
    interp.method(global, "isFinite", 1, |interp, _, arguments| {
        let number = interp.argument_number(arguments, 0)?;
        Ok(Value::Boolean(number.is_finite()))
    });

    interp.method(prototype, "valueOf", 0, |interp, this, _| {
        interp.this_primitive(&this, "number")
    });
    interp.method(prototype, "toString", 1, |interp, this, arguments| {
        let value = interp.this_primitive(&this, "number")?;
        let value = interp.to_number(&value)?;
        let radix = match arg(arguments, 0) {
            Value::Undefined => 10.0,
            radix => interp.to_number(&radix)?.trunc(),
        };
        if !(2.0..=36.0).contains(&radix) {
            return Err(interp.range_error("a base is from 2 to 36"));
        }
        Ok(Value::str(&in_radix(value, radix as u32)))
    });
    interp.method(prototype, "toLocaleString", 0, |interp, this, _| {
        let value = interp.this_primitive(&this, "number")?;
        Ok(Value::String(interp.to_string(&value)?))
    });
    interp.method(prototype, "toFixed", 1, |interp, this, arguments| {
        let value = interp.this_primitive(&this, "number")?;
        let value = interp.to_number(&value)?;
        let places = interp.argument_number(arguments, 0)?;
        let places = if places.is_nan() { 0.0 } else { places.trunc() };
        if !(0.0..=100.0).contains(&places) {
            return Err(interp.range_error("places are from 0 to 100"));
        }
        Ok(Value::str(&fixed(value, places as usize)))
    });
}

fn boolean(interp: &mut Interp) {
    let prototype = interp.protos.boolean;
    let native = Native {
        call: |_, _, arguments| Ok(Value::Boolean(truth(&arg(arguments, 0)))),
        construct: Some(|interp, _, arguments| {
            let value = Value::Boolean(truth(&arg(arguments, 0)));
            Ok(interp.boxed(interp.protos.boolean, value))
        }),
        name: "Boolean",
        length: 1,
    };
    interp.constructor(native, prototype);
    interp.method(prototype, "valueOf", 0, |interp, this, _| {
        interp.this_primitive(&this, "boolean")
    });
    interp.method(prototype, "toString", 0, |interp, this, _| {
        let value = interp.this_primitive(&this, "boolean")?;
        Ok(Value::String(interp.to_string(&value)?))
    });
}

/// The function of one number each of these `Math` methods is.
macro_rules! of_one {
    ($interp:ident, $math:ident, $($name:literal => $function:expr,)*) => {
        $(
            $interp.method($math, $name, 1, |interp, _, arguments| {
                let number = interp.argument_number(arguments, 0)?;
                let function: fn(f64) -> f64 = $function;
                Ok(Value::Number(function(number)))
            });
        )*
    };
}

fn math(interp: &mut Interp) {
    let math = interp.plain();
    let global = interp.global;
    interp.hidden(global, "Math", Value::Object(math));
    for (name, value) in [
        ("PI", std::f64::consts::PI),
        ("E", std::f64::consts::E),
        ("LN2", std::f64::consts::LN_2),
        ("LN10", std::f64::consts::LN_10),
        ("LOG2E", std::f64::consts::LOG2_E),
        ("LOG10E", std::f64::consts::LOG10_E),
        ("SQRT2", std::f64::consts::SQRT_2),
        ("SQRT1_2", std::f64::consts::FRAC_1_SQRT_2),
    ] {
        interp.constant(math, name, Value::Number(value));
    }
    of_one!(interp, math,
        "abs" => f64::abs,
        "floor" => f64::floor,
        "ceil" => f64::ceil,
        "trunc" => f64::trunc,
        // Halves go up, unlike `f64::round`, and the sign of zero is kept.
        "round" => |x| {
            let below = x.floor();
            let rounded = if x - below >= 0.5 { below + 1.0 } else { below };
            if rounded == 0.0 { rounded.copysign(x) } else { rounded }
        },
        "sign" => |x| if x == 0.0 || x.is_nan() { x } else { x.signum() },
        "sqrt" => f64::sqrt,
        "cbrt" => f64::cbrt,
        "exp" => f64::exp,
        "log" => f64::ln,
        "log2" => f64::log2,
        "log10" => f64::log10,
        "sin" => f64::sin,
        "cos" => f64::cos,
        "tan" => f64::tan,
        "asin" => f64::asin,
        "acos" => f64::acos,
        "atan" => f64::atan,
    );
    interp.method(math, "atan2", 2, |interp, _, arguments| {
        let y = interp.argument_number(arguments, 0)?;
        let x = interp.argument_number(arguments, 1)?;
        Ok(Value::Number(y.atan2(x)))
    });
    interp.method(math, "pow", 2, |interp, _, arguments| {
        let base = interp.argument_number(arguments, 0)?;
        let exponent = interp.argument_number(arguments, 1)?;
        Ok(Value::Number(power(base, exponent)))
    });
    interp.method(math, "max", 2, |interp, _, arguments| {
        extreme(interp, arguments, f64::NEG_INFINITY, |a, b| {
            a > b || a == b && b.is_sign_negative()
        })
    });
    interp.method(math, "min", 2, |interp, _, arguments| {
        extreme(interp, arguments, f64::INFINITY, |a, b| {
            a < b || a == b && a.is_sign_negative()
        })
    });
    interp.method(math, "hypot", 2, |interp, _, arguments| {
        let mut total = 0.0f64;
        for value in arguments {
            total = total.hypot(interp.to_number(value)?);
        }
        Ok(Value::Number(total))
    });
    interp.method(math, "random", 0, |interp, _, _| {
        // xorshift: not for secrets.
        let mut state = interp.random;
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        interp.random = state;
        Ok(Value::Number((state >> 11) as f64 / (1u64 << 53) as f64))
    });
}

fn extreme(
    interp: &mut Interp,
    arguments: &[Value],
    start: f64,
    wins: fn(f64, f64) -> bool,
) -> Eval<Value> {
    let mut best = start;
    for value in arguments {
        let number = interp.to_number(value)?;
        if number.is_nan() || !best.is_nan() && wins(number, best) {
            best = number;
        }
    }
    Ok(Value::Number(best))
}
