//! `Symbol`.

use crate::runs::{check, throws};

#[test]
fn a_symbol_is_a_value_of_its_own() {
    check(&[
        ("typeof Symbol()", "'symbol'"),
        ("typeof Symbol.iterator", "'symbol'"),
        ("Symbol('a').description", "'a'"),
        ("Symbol().description", "undefined"),
        ("Symbol('').description", "''"),
        ("Symbol('a').toString()", "'Symbol(a)'"),
        ("String(Symbol('a'))", "'Symbol(a)'"),
        ("String(Symbol())", "'Symbol()'"),
        ("Symbol.iterator.toString()", "'Symbol(Symbol.iterator)'"),
        ("Symbol('a')", "Symbol(a)"),
        ("[Symbol('a'), Symbol()]", "[ Symbol(a), Symbol() ]"),
        ("const s = Symbol('x'); s === s", "true"),
        ("Symbol('x') === Symbol('x')", "false"),
        ("const s = Symbol(); s == s", "true"),
        ("Symbol() == Symbol()", "false"),
        ("Symbol() != Symbol()", "true"),
        ("!!Symbol()", "true"),
        ("Symbol() ? 1 : 2", "1"),
        ("Symbol('a').valueOf().description", "'a'"),
        (
            "Object.prototype.toString.call(Symbol())",
            "'[object Symbol]'",
        ),
        ("typeof Object(Symbol())", "'object'"),
        ("Object(Symbol('b')).description", "'b'"),
        (
            "[typeof Symbol, Symbol.name, Symbol.length]",
            "[ 'function', 'Symbol', 0 ]",
        ),
        ("JSON.stringify([Symbol('a'), 1])", "'[null,1]'"),
        ("JSON.stringify({ a: Symbol('a'), b: 1 })", "'{\"b\":1}'"),
        (
            "[Symbol.iterator, Symbol.asyncIterator].map(s => s.description)",
            "[ 'Symbol.iterator', 'Symbol.asyncIterator' ]",
        ),
    ]);
}

#[test]
fn the_registry_gives_one_symbol_per_name() {
    check(&[
        ("Symbol.for('a') === Symbol.for('a')", "true"),
        ("Symbol.for('a') === Symbol('a')", "false"),
        ("Symbol.for('a').description", "'a'"),
        (
            "[Symbol.keyFor(Symbol.for('k')), Symbol.keyFor(Symbol('k')), Symbol.keyFor(Symbol.iterator)]",
            "[ 'k', undefined, undefined ]",
        ),
    ]);
    throws(&[("Symbol.keyFor('k')", "TypeError: `keyFor` needs a symbol")]);
}

#[test]
fn a_symbol_cannot_be_turned_into_text_or_a_number() {
    throws(&[
        (
            "Symbol() + ''",
            "TypeError: a Symbol cannot be turned into a string",
        ),
        (
            "'' + Symbol()",
            "TypeError: a Symbol cannot be turned into a string",
        ),
        (
            "`${Symbol()}`",
            "TypeError: a Symbol cannot be turned into a string",
        ),
        (
            "+Symbol()",
            "TypeError: a Symbol cannot be turned into a number",
        ),
        (
            "Symbol() * 2",
            "TypeError: a Symbol cannot be turned into a number",
        ),
        (
            "Number(Symbol())",
            "TypeError: a Symbol cannot be turned into a number",
        ),
        ("new Symbol()", "TypeError: Symbol is not a constructor"),
        (
            "Symbol.prototype.toString.call({})",
            "TypeError: this is not a Symbol",
        ),
    ]);
}

#[test]
fn symbols_name_properties_that_listings_skip() {
    check(&[
        (
            "const s = Symbol('k'), o = {}; o[s] = 1; [o[s], s in o, o.hasOwnProperty(s), Object.hasOwn(o, s)]",
            "[ 1, true, true, true ]",
        ),
        (
            "const s = Symbol(), o = { a: 1, [s]: 2 }; [Object.keys(o), Object.values(o), Object.entries(o)]",
            "[ [ 'a' ], [ 1 ], [ [ 'a', 1 ] ] ]",
        ),
        (
            "const s = Symbol(), o = { a: 1, [s]: 2 }; Object.getOwnPropertyNames(o)",
            "[ 'a' ]",
        ),
        (
            "const s = Symbol('q'), o = { a: 1, [s]: 2 }; Object.getOwnPropertySymbols(o)",
            "[ Symbol(q) ]",
        ),
        (
            "const s = Symbol(), o = { [s]: 2 }; const keys = []; for (const k in o) keys.push(k); keys",
            "[]",
        ),
        (
            "const s = Symbol(), o = { a: 1, [s]: 2 }; JSON.stringify(o)",
            "'{\"a\":1}'",
        ),
        (
            "const s = Symbol('q'), o = { a: 1, [s]: 2 }; o",
            "{ a: 1, [Symbol(q)]: 2 }",
        ),
        // Spread and `assign` copy them.
        ("const s = Symbol(), o = { [s]: 2 }; ({ ...o })[s]", "2"),
        (
            "const s = Symbol(), o = { [s]: 2 }; Object.assign({}, o)[s]",
            "2",
        ),
        (
            "const s = Symbol(), o = { [s]: 2 }; [delete o[s], s in o, Object.getOwnPropertySymbols(o).length]",
            "[ true, false, 0 ]",
        ),
        (
            "const s = Symbol(), o = {}; Object.defineProperty(o, s, { value: 5 }); [o[s], Object.keys(o).length, Object.getOwnPropertySymbols(o).length]",
            "[ 5, 0, 1 ]",
        ),
        (
            "const s = Symbol(), o = {}; Object.defineProperty(o, s, { value: 5, enumerable: true }); ({ ...o })[s]",
            "5",
        ),
        (
            "const s = Symbol(), o = { [s]: 2 }; Object.getOwnPropertyDescriptor(o, s).value",
            "2",
        ),
        (
            "const s = Symbol(), o = { [s]: 2 }; Object.freeze(o); o[s] = 3; o[s]",
            "2",
        ),
        // Inherited.
        (
            "const s = Symbol(), p = { [s]: 'up' }, o = Object.create(p); [o[s], s in o, o.hasOwnProperty(s)]",
            "[ 'up', true, false ]",
        ),
        // Classes and accessors.
        (
            "const s = Symbol(), t = Symbol(); class C { [s]() { return 1 } static [t] = 2 } [new C()[s](), C[t]]",
            "[ 1, 2 ]",
        ),
        (
            "const s = Symbol('m'); const o = { [s]() {} }; o[s].name",
            "'[m]'",
        ),
        (
            "const s = Symbol(); const o = { get [s]() { return 7 } }; o[s]",
            "7",
        ),
        // Symbols as keys of collections.
        (
            "const a = Symbol(), b = Symbol(), m = new Map([[a, 1], [b, 2]]); [m.get(a), m.get(b), m.get(Symbol())]",
            "[ 1, 2, undefined ]",
        ),
        (
            "const a = Symbol(), s = new Set([a, a, Symbol()]); s.size",
            "2",
        ),
        (
            "const s = Symbol(), o = { [s]: 1 }; Object.keys(o).length + Object.getOwnPropertyNames(o).length",
            "0",
        ),
    ]);
}

#[test]
fn objects_say_how_they_become_primitives() {
    check(&[
        (
            "const o = { [Symbol.toPrimitive](hint) { return hint } }; [`${o}`, +o, o + '']",
            "[ 'string', NaN, 'default' ]",
        ),
        (
            "const o = { [Symbol.toPrimitive](hint) { return hint === 'number' ? 42 : 'text' } }; [+o, o * 2, `${o}`, o + 1]",
            "[ 42, 84, 'text', 'text1' ]",
        ),
        (
            "const o = { [Symbol.toPrimitive]() { return 5 } }; [o > 4, o == 5, Math.max(o, 1)]",
            "[ true, true, 5 ]",
        ),
        (
            "const o = { valueOf() { return 1 }, toString() { return 'x' }, [Symbol.toPrimitive]() { return 9 } }; +o",
            "9",
        ),
        (
            "class Money { constructor(n) { this.n = n } [Symbol.toPrimitive](hint) { return hint === 'string' ? '$' + this.n : this.n } }
             const m = new Money(5); [`${m}`, m + 1, m * 2]",
            "[ '$5', 6, 10 ]",
        ),
        (
            "const o = { [Symbol.toStringTag]: 'Thing' }; Object.prototype.toString.call(o)",
            "'[object Thing]'",
        ),
        (
            "class Q { get [Symbol.toStringTag]() { return 'Q!' } } String(new Q())",
            "'[object Q!]'",
        ),
    ]);
    throws(&[
        (
            "const o = { [Symbol.toPrimitive]() { return {} } }; +o",
            "TypeError: `Symbol.toPrimitive` must give a primitive value",
        ),
        (
            "const o = { [Symbol.toPrimitive]: 1 }; +o",
            "TypeError: `Symbol.toPrimitive` is not a function",
        ),
    ]);
}
