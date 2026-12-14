//! What scripts do when run.

use crate::{Host, HostValue, Limit, Limits, Realm, ScriptError};

/// Runs each script in a realm of its own and compares what it came to.
fn check(cases: &[(&str, &str)]) {
    for (source, expected) in cases {
        match Realm::new().run(source) {
            Ok(value) => assert_eq!(value, *expected, "{source}"),
            Err(error) => panic!("{source}\n{error}"),
        }
    }
}

/// Runs each script and compares what it threw.
fn throws(cases: &[(&str, &str)]) {
    for (source, expected) in cases {
        match Realm::new().run(source) {
            Err(ScriptError::Thrown { message, .. }) => {
                assert_eq!(message, format!("uncaught {expected}"), "{source}");
            }
            other => panic!("{source}\nexpected a throw, not {other:?}"),
        }
    }
}

#[test]
fn numbers_and_operators() {
    check(&[
        ("1 + 2 * 3 - 4 / 8", "6.5"),
        ("2 ** 3 ** 2", "512"),
        ("0.1 + 0.2", "0.30000000000000004"),
        (
            "[1e21, 1e-7, 123456789, -0, 1/0, 0/0]",
            "[ 1e+21, 1e-7, 123456789, -0, Infinity, NaN ]",
        ),
        ("-7 % 3", "-1"),
        (
            "[5 & 3, 5 | 3, 5 ^ 3, ~5, 1 << 31, -8 >> 1, -8 >>> 28]",
            "[ 1, 7, 6, -6, -2147483648, -4, 15 ]",
        ),
        (
            "[1 < 2, 'b' > 'a', '10' < '9', 10 < 9, NaN <= NaN, null >= 0]",
            "[ true, true, true, false, false, true ]",
        ),
        (
            "[1 == '1', 1 === '1', null == undefined, null == 0, NaN != NaN]",
            "[ true, false, true, false, true ]",
        ),
        (
            "['' == 0, '0' == false, [] == false, [1] == 1]",
            "[ true, true, true, true ]",
        ),
        (
            "['3' * '4', '3' + 4, 3 + 4 + 'x', 'x' + 3 + 4, +'  12  ', +'', +'0x1f', +'1,5']",
            "[ 12, '34', '7x', 'x34', 12, 0, 31, NaN ]",
        ),
        (
            "[+'inf', +'nan', +'Infinity', +'-Infinity', +'1e3', +'.5']",
            "[ NaN, NaN, Infinity, -Infinity, 1000, 0.5 ]",
        ),
        (
            "[1 || 2, 0 || 'b', 1 && 2, 0 && x, null ?? 3, 0 ?? 3]",
            "[ 1, 'b', 2, 0, 3, 0 ]",
        ),
        (
            "let a = 5; a += 2; a **= 2; a -= 9; a ||= 1; a &&= a + 1; a",
            "41",
        ),
        ("let n = null; n ??= 'set'; n", "'set'"),
        ("let i = 1; [i++, i, ++i, i--, --i]", "[ 1, 2, 3, 3, 1 ]"),
    ]);
}

#[test]
fn types() {
    check(&[
        (
            "[typeof 1, typeof 'a', typeof true, typeof null, typeof undefined]",
            "[ 'number', 'string', 'boolean', 'object', 'undefined' ]",
        ),
        (
            "[typeof {}, typeof [], typeof Math.abs, typeof class_, typeof (() => 1)]",
            "[ 'object', 'object', 'function', 'undefined', 'function' ]",
        ),
        (
            "String([1, [2, 3]]) + String({}) + String(null)",
            "'1,2,3[object Object]null'",
        ),
        ("({ valueOf() { return 4 } }) * 2", "8"),
        ("`${{ toString() { return 'me' } }}`", "'me'"),
        (
            "[Boolean(''), Boolean('0'), !!{}, !!NaN, Number(true), Number(null), Number(undefined)]",
            "[ false, true, true, false, 1, 0, NaN ]",
        ),
        (
            "[(3.14159).toFixed(2), (0.125).toFixed(2), (-1.5).toFixed(0), (1.005).toFixed(2), (9.996).toFixed(2)]",
            "[ '3.14', '0.13', '-2', '1.00', '10.00' ]",
        ),
        (
            "[(255).toString(2), (-255).toString(16), (0.5).toString(2), parseInt('101', 2)]",
            "[ '11111111', '-ff', '0.1', 5 ]",
        ),
        (
            "[parseInt(' 42px'), parseInt('0x10'), parseInt('px'), parseFloat('3.5e2!'), parseFloat('.')]",
            "[ 42, 16, NaN, 350, NaN ]",
        ),
        (
            "[Math.max(1, 5, 3), Math.min(), Math.round(2.5), Math.round(-2.5), Math.floor(-1.5)]",
            "[ 5, Infinity, 3, -2, -2 ]",
        ),
    ]);
}

#[test]
fn scopes_and_closures() {
    check(&[
        (
            "function counter() { let n = 0; return () => ++n } const c = counter(); c(); c(); c()",
            "3",
        ),
        (
            "var a = 1; function f() { var a = 2; return a } [f(), a]",
            "[ 2, 1 ]",
        ),
        ("let x = 'outer'; { let x = 'inner'; } x", "'outer'"),
        (
            "function f() { return g(); function g() { return 'hoisted' } } f()",
            "'hoisted'",
        ),
        ("var v = typeof later; var later = 1; v", "'undefined'"),
        (
            "const fs = []; for (let i = 0; i < 3; i++) fs.push(() => i); fs.map(f => f())",
            "[ 0, 1, 2 ]",
        ),
        (
            "const fs = []; for (var i = 0; i < 3; i++) fs.push(() => i); fs.map(f => f())",
            "[ 3, 3, 3 ]",
        ),
        (
            "const fs = []; for (const k in {a:1,b:2}) fs.push(() => k); fs.map(f => f())",
            "[ 'a', 'b' ]",
        ),
        (
            "const fs = []; for (const k of 'hi') { const u = k + k; fs.push(() => u) } fs.map(f => f())",
            "[ 'hh', 'ii' ]",
        ),
        (
            "const f = function me(n) { return n ? me(n - 1) + 1 : 0 }; f(5)",
            "5",
        ),
        (
            "const f = function me() { me = 1; return typeof me }; f()",
            "'function'",
        ),
        (
            "function f() { if (true) { function g() { return 7 } } return g() } f()",
            "7",
        ),
        (
            "function f(a, b = a + 1, ...rest) { return [a, b, rest, f.length] } f(1, undefined, 3, 4)",
            "[ 1, 2, [ 3, 4 ], 1 ]",
        ),
        (
            "function f() { return arguments.length + arguments[1] } f(1, 2, 3)",
            "5",
        ),
        (
            "function f() { return () => arguments[0] } f('kept')()",
            "'kept'",
        ),
        (
            "function f() { return Array.prototype.slice.call(arguments, 1) } f(1, 2, 3)",
            "[ 2, 3 ]",
        ),
        (
            "function f(x) { let y = x * 2; return function () { return function () { return y } } } f(4)()()",
            "8",
        ),
        ("let a = 1; function f(a) { a = 2 } f(a); a", "1"),
        ("y = 3; globalThis.y", "3"),
        ("var z = 4; [this.z, delete z, z]", "[ 4, false, 4 ]"),
    ]);
    throws(&[
        ("missing", "ReferenceError: `missing` is not defined"),
        (
            "x; let x = 1",
            "ReferenceError: `x` cannot be used before its declaration",
        ),
        (
            "const c = 1; c = 2",
            "TypeError: `c` is a constant and cannot be assigned to",
        ),
        ("'use strict'; y = 1", "ReferenceError: `y` is not defined"),
        (
            "function f(a = b, b) {} f()",
            "ReferenceError: `b` cannot be used before its declaration",
        ),
        (
            "{ let inner = 1 } inner",
            "ReferenceError: `inner` is not defined",
        ),
    ]);
}

#[test]
fn this_and_objects() {
    check(&[
        (
            "const o = { n: 2, f() { return this.n } }; [o.f(), o['f']()]",
            "[ 2, 2 ]",
        ),
        (
            "const o = { n: 1, f() { return [1].map(() => this.n) } }; o.f()",
            "[ 1 ]",
        ),
        ("function f() { return this === globalThis } f()", "true"),
        (
            "function f() { 'use strict'; return this } f()",
            "undefined",
        ),
        (
            "function f() { return this.n } f.call({ n: 1 }) + f.apply({ n: 2 }) + f.bind({ n: 3 })()",
            "6",
        ),
        (
            "function add(a, b) { return a + b } const inc = add.bind(null, 1); [inc(2), inc.name, inc.length]",
            "[ 3, 'bound add', 1 ]",
        ),
        (
            "function P(n) { this.n = n } const B = P.bind(null, 5); const b = new B(); [b.n, b instanceof P]",
            "[ 5, true ]",
        ),
        (
            "function A() {} function B() {} B.prototype = Object.create(A.prototype); new B() instanceof A",
            "true",
        ),
        (
            "function F() { return { own: true } } new F()",
            "{ own: true }",
        ),
        (
            "const o = { a: 1 }; const p = { __proto__: o, b: 2 }; [p.a, p, Object.getPrototypeOf(p) === o]",
            "[ 1, { b: 2 }, true ]",
        ),
        (
            "const o = { ['a' + 1]: 1, 2: 'two', 'b c': 3 }; o",
            "{ '2': 'two', a1: 1, 'b c': 3 }",
        ),
        (
            "const a = { x: 1 }; const b = { ...a, y: 2, ...null }; b",
            "{ x: 1, y: 2 }",
        ),
        (
            "const o = { _v: 1, get v() { return this._v }, set v(x) { this._v = x * 2 } }; o.v = 4; o.v",
            "8",
        ),
        (
            "const o = { a: 1, b: 2 }; delete o.a; o.c = 3; o",
            "{ b: 2, c: 3 }",
        ),
        (
            "const o = {}; for (let i = 0; i < 20; i++) o['k' + i] = i; delete o.k3; [Object.keys(o).length, o.k19, o.k3]",
            "[ 19, 19, undefined ]",
        ),
        (
            "const o = Object.freeze({ a: 1, l: [] }); o.a = 2; delete o.a; o.b = 1; o.l.push(1); o",
            "{ a: 1, l: [ 1 ] }",
        ),
        (
            "const a = Object.freeze([1]); a[0] = 2; a[1] = 2; a",
            "[ 1 ]",
        ),
        (
            "const o = Object.defineProperty({}, 'h', { value: 1 }); o.h = 2; [o.h, Object.keys(o)]",
            "[ 1, [] ]",
        ),
        ("const o = {}; o.self = o; o", "{ self: [Circular] }"),
        (
            "Object.entries({ a: 1, b: [2] })",
            "[ [ 'a', 1 ], [ 'b', [ 2 ] ] ]",
        ),
        (
            "Object.assign({}, { a: 1 }, 'hi')",
            "{ '0': 'h', '1': 'i', a: 1 }",
        ),
        (
            "const keys = []; const p = { up: 1 }; const c = Object.create(p); c.own = 2; for (var k in c) keys.push(k); keys",
            "[ 'own', 'up' ]",
        ),
        (
            "['a' in { a: undefined }, 'toString' in {}, 0 in [1], 1 in [1]]",
            "[ true, true, true, false ]",
        ),
        (
            "[({}).toString(), Object.prototype.toString.call([]), ({}).hasOwnProperty('toString')]",
            "[ '[object Object]', '[object Array]', false ]",
        ),
    ]);
    throws(&[
        (
            "const o = {}; o.a.b",
            "TypeError: cannot read property `b` of undefined",
        ),
        ("null.f()", "TypeError: cannot read property `f` of null"),
        (
            "const o = {}; o.nope()",
            "TypeError: o.nope is not a function",
        ),
        ("let f = 3; f()", "TypeError: f is not a function"),
        (
            "new (() => 1)()",
            "TypeError: this value is not a constructor",
        ),
        ("new Math.abs()", "TypeError: Math.abs is not a constructor"),
        (
            "'use strict'; Object.freeze({ a: 1 }).a = 2",
            "TypeError: cannot assign to the property `a`",
        ),
        (
            "const o = {}; Object.setPrototypeOf(o, Object.create(o))",
            "TypeError: an object cannot inherit from itself",
        ),
    ]);
}

#[test]
fn optional_chains() {
    check(&[
        (
            "const o = null; [o?.a, o?.a.b.c, o?.[x], o?.f()]",
            "[ undefined, undefined, undefined, undefined ]",
        ),
        (
            "const o = { a: {} }; [o.a?.b, o.a.f?.(), o.a?.b?.c]",
            "[ undefined, undefined, undefined ]",
        ),
        (
            "const o = { f() { return this.v }, v: 9 }; [o?.f(), o.f?.()]",
            "[ 9, 9 ]",
        ),
        ("let n = 0; const o = null; o?.[n++]; n", "0"),
    ]);
}

#[test]
fn control_flow() {
    check(&[
        (
            "let s = 0; for (let i = 0; i < 10; i++) { if (i === 3) continue; if (i === 6) break; s += i } s",
            "12",
        ),
        (
            "let i = 0; while (i < 5) i++; do i++; while (i < 3); i",
            "6",
        ),
        (
            "const r = []; a: for (const i of [1,2,3]) { b: for (const j of [1,2,3]) { if (j === 2) continue a; if (i === 3) break a; r.push(i * 10 + j) } } r",
            "[ 11, 21 ]",
        ),
        ("let n = 0; a: b: while (n < 3) { n++; continue a } n", "3"),
        ("let n = 0; out: { n = 1; break out; } n", "1"),
        (
            "function f(x) { switch (x) { case 1: return 'one'; case '1': return 'string'; default: return 'other'; case 2: } return 'two' } [f(1), f('1'), f(3), f(2)]",
            "[ 'one', 'string', 'other', 'two' ]",
        ),
        (
            "let r = ''; switch (2) { case 1: r += 1; case 2: r += 2; case 3: r += 3; break; case 4: r += 4 } r",
            "'23'",
        ),
        (
            "let r = []; for (const x of [1,2]) { switch (x) { case 1: continue; default: r.push(x) } } r",
            "[ 2 ]",
        ),
        (
            "const r = []; try { r.push('t'); throw 'x' } catch (e) { r.push(e) } finally { r.push('f') } r",
            "[ 't', 'x', 'f' ]",
        ),
        (
            "function f() { try { return 'try' } finally { return 'finally' } } f()",
            "'finally'",
        ),
        (
            "function f() { for (;;) { try { throw 1 } finally { break } } return 'out' } f()",
            "'out'",
        ),
        (
            "function f() { try { try { throw new Error('a') } catch { throw new Error('b') } } catch (e) { return e.message } } f()",
            "'b'",
        ),
        (
            "function E(m) { this.message = m } E.prototype = new Error(); E.prototype.name = 'E'; try { throw new E('mine') } catch (e) { String(e) }",
            "'E: mine'",
        ),
    ]);
    throws(&[
        ("throw 1", "1"),
        ("throw 'text'", "'text'"),
        ("throw new RangeError('too far')", "RangeError: too far"),
        ("throw { a: 1 }", "{ a: 1 }"),
        ("try { throw new Error('kept') } finally { }", "Error: kept"),
    ]);
}

#[test]
fn arrays() {
    check(&[
        (
            "const a = [1, , 3]; a[5] = 6; [a.length, a]",
            "[ 6, [ 1, <1 empty item>, 3, <2 empty items>, 6 ] ]",
        ),
        ("const a = [1, 2, 3]; a.length = 1; a", "[ 1 ]"),
        (
            "[new Array(3), new Array(1, 2), Array.of(3), Array.from('ab'), Array.from({ length: 2 }, (_, i) => i)]",
            "[ [ <3 empty items> ], [ 1, 2 ], [ 3 ], [ 'a', 'b' ], [ 0, 1 ] ]",
        ),
        (
            "const a = [1]; [a.push(2, 3), a.pop(), a.shift(), a.unshift(0), a]",
            "[ 3, 3, 1, 2, [ 0, 2 ] ]",
        ),
        (
            "const a = [1,2,3,4,5]; [a.splice(1, 2, 'x'), a, a.splice(-1), a]",
            "[ [ 2, 3 ], [ 1, 'x', 4 ], [ 5 ], [ 1, 'x', 4 ] ]",
        ),
        (
            "[[1,2,3].slice(-2), [1].concat(2, [3, [4]]), [1,2,3].reverse()]",
            "[ [ 2, 3 ], [ 1, 2, 3, [ 4 ] ], [ 3, 2, 1 ] ]",
        ),
        (
            "const a = [1,2,3,4]; [a.map(x => x * 2), a.filter(x => x % 2), a.reduce((s, x) => s + x), a.reduceRight((s, x) => s + x, '')]",
            "[ [ 2, 4, 6, 8 ], [ 1, 3 ], 10, '4321' ]",
        ),
        (
            "const a = [5,6,7]; [a.find(x => x > 5), a.findIndex(x => x > 9), a.some(x => x === 7), a.every(x => x > 5), a.findLast(x => x < 7)]",
            "[ 6, -1, true, false, 6 ]",
        ),
        (
            "[[NaN].includes(NaN), [NaN].indexOf(NaN), [1,2,1].lastIndexOf(1), [1,2].indexOf(2), [1,2,3].at(-1)]",
            "[ true, -1, 2, 1, 3 ]",
        ),
        (
            "[[1,[2,[3,[4]]]].flat(), [1,[2,[3]]].flat(Infinity), [1,2].flatMap(x => [x, x]), [0,0,0].fill(1, 1)]",
            "[ [ 1, 2, [ 3, [Array] ] ], [ 1, 2, 3 ], [ 1, 1, 2, 2 ], [ 0, 1, 1 ] ]",
        ),
        (
            "const r = []; [1,,3].forEach((v, i, a) => r.push(v, i)); r",
            "[ 1, 0, 3, 2 ]",
        ),
        ("const a = [1]; a.forEach(v => a.push(v)); a", "[ 1, 1 ]"),
        (
            "const a = [[2,'b'], [1,'a'], [2,'a'], [1,'b']]; a.sort((x, y) => x[0] - y[0]).map(p => p.join('')).join()",
            "'1a,1b,2b,2a'",
        ),
        (
            "[3,1,2].sort(() => NaN).length + [3,1,2].sort(() => -1).length + [3,1,2].sort(() => 1).length",
            "9",
        ),
        (
            "const a = [3,1,2]; a.sort((x, y) => { a.length = 0; return x - y }); a",
            "[ 1, 2, 3 ]",
        ),
        (
            "const a = []; a.push(a, 1); [a.join(), String(a)]",
            "[ ',1', ',1' ]",
        ),
        ("[...[1,2], ...'ab', 3]", "[ 1, 2, 'a', 'b', 3 ]"),
        ("Math.max(...[1, 9, 3])", "9"),
        (
            "[Array.isArray([]), [] instanceof Array, [1,2].toString(), [null, undefined, 1].join('-')]",
            "[ true, true, '1,2', '--1' ]",
        ),
    ]);
    throws(&[
        (
            "[].reduce(x => x)",
            "TypeError: nothing to reduce, and no first value given",
        ),
        (
            "new Array(-1)",
            "RangeError: not a length an array can have",
        ),
        ("new Array(1e9)", "RangeError: the array is too long"),
        (
            "const a = []; a[1e8] = 1",
            "RangeError: the array is too long",
        ),
        ("[1].map(2)", "TypeError: this method needs a function"),
        (
            "Array.prototype.push.call({}, 1)",
            "TypeError: this method changes an array, and needs one it may change",
        ),
        (
            "Object.freeze([1]).push(2)",
            "TypeError: this method changes an array, and needs one it may change",
        ),
        (
            "for (const x of { a: 1 }) {}",
            "TypeError: this value cannot be looped over with `of` or spread",
        ),
    ]);
}

#[test]
fn strings() {
    check(&[
        (
            "const s = 'Hello'; [s.length, s[1], s.charAt(9), s.charCodeAt(0), s.at(-1)]",
            "[ 5, 'e', '', 72, 'o' ]",
        ),
        (
            "const s = 'abcabc'; [s.indexOf('c'), s.lastIndexOf('a'), s.lastIndexOf('c', 4), s.includes('ca'), s.startsWith('ab'), s.endsWith('bc')]",
            "[ 2, 3, 2, true, true, true ]",
        ),
        (
            "['abcde'.slice(1, -1), 'abcde'.substring(3, 1), 'abcde'.substr(-2, 1)]",
            "[ 'bcd', 'bc', 'd' ]",
        ),
        (
            "['  x '.trim(), 'Ab'.toUpperCase(), 'Ab'.toLowerCase(), '-'.repeat(3), '5'.padStart(3, '0'), 'a'.padEnd(4, 'bc')]",
            "[ 'x', 'AB', 'ab', '---', '005', 'abcb' ]",
        ),
        (
            "['a,b,'.split(','), 'ab'.split(''), 'abc'.split(), 'a b c'.split(' ', 2)]",
            "[ [ 'a', 'b', '' ], [ 'a', 'b' ], [ 'abc' ], [ 'a', 'b' ] ]",
        ),
        (
            "['aXbXc'.replace('X', '-'), 'aXbXc'.replaceAll('X', m => m + m), 'ab'.replaceAll('', '.'), 'abc'.replace('b', '[$`$&$\\'$$]')]",
            "[ 'a-bXc', 'aXXbXXc', '.a.b.', 'a[abc$]c' ]",
        ),
        (
            "['😀'.length, [...'😀'].length, '😀'.codePointAt(0), String.fromCharCode(104, 105), String.fromCodePoint(128512)]",
            "[ 2, 1, 128512, 'hi', '😀' ]",
        ),
        ("'a' < 'b' && 'abc'.localeCompare('abd') < 0", "true"),
        (
            "let s = ''; for (let i = 0; i < 2000; i++) s += 'x'; s.length",
            "2000",
        ),
    ]);
    throws(&[
        ("'x'.repeat(-1)", "RangeError: not a count to repeat"),
        ("'x'.repeat(1e9)", "RangeError: the string is too long"),
        ("'x'.padStart(1e10)", "RangeError: the string is too long"),
        (
            "'a'.split(/,/)",
            "TypeError: regular expressions are not supported yet",
        ),
        (
            "/a/.test('a')",
            "TypeError: regular expressions are not supported yet",
        ),
    ]);
}

#[test]
fn globals_persist_between_runs_and_console_writes() {
    let written = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let mut realm = Realm::new();
    let into = written.clone();
    realm.on_console(move |level, line| into.lock().unwrap().push(format!("{level:?} {line}")));
    realm
        .run("var a = 1; let b = 2; const c = 3; function d() { return a + b + c }")
        .unwrap();
    assert_eq!(realm.run("d()"), Ok("6".to_owned()));
    realm
        .run("console.log('n', 1, [ 'x' ], null, Math.abs); console.error(new Error('bad'))")
        .unwrap();
    assert_eq!(
        *written.lock().unwrap(),
        ["Log n 1 [ 'x' ] null [Function: abs]", "Error Error: bad"]
    );
    // A script that cannot start changes nothing.
    assert!(realm.run("a = 100; let b = 5").is_err());
    assert_eq!(realm.run("a"), Ok("1".to_owned()));
    // One that fails part way keeps what it did.
    assert!(realm.run("a = 7; nothing()").is_err());
    assert_eq!(realm.run("a"), Ok("7".to_owned()));
}

#[test]
fn errors_name_the_line() {
    let at = |source| match Realm::new().run(source) {
        Err(ScriptError::Thrown { line, .. }) => line,
        other => panic!("{other:?}"),
    };
    assert_eq!(at("var a;\n\na.b"), 3);
    assert_eq!(at("function f() {\n throw 1\n}\nf()"), 2);
    // A call that returns does not leave its line behind.
    assert_eq!(at("function f() {\n\n\n return 1\n}\nf() + missing"), 6);
}

#[test]
fn loops_give_their_scopes_back() {
    // Each turn of these has variables of its own that nothing keeps.
    let long = "function f(x) { let y = x; return y } let s = 0;
        for (let i = 0; i < 200000; i++) { const twice = f(i) * 2; s += twice } s";
    let mut realm = Realm::with_limits(Limits {
        memory: 8 * 1024 * 1024,
        ..Limits::default()
    });
    assert_eq!(realm.run(long), Ok("39999800000".to_owned()));
}

#[test]
fn runaway_scripts_are_stopped() {
    let limits = Limits {
        steps: 100_000,
        memory: 8 * 1024 * 1024,
        calls: 500,
    };
    let stopped = |source: &str, wanted| {
        let mut realm = Realm::with_limits(limits);
        match realm.run(source) {
            Err(ScriptError::Stopped { limit, .. }) => assert_eq!(limit, wanted, "{source}"),
            other => panic!("{source}: {other:?}"),
        }
        // The realm goes on working.
        assert_eq!(realm.run("1 + 1"), Ok("2".to_owned()), "{source}");
    };
    stopped("for (;;) {}", Limit::Steps);
    stopped(
        "while (true) { try { while (true) {} } catch (e) {} finally { continue } }",
        Limit::Steps,
    );
    stopped(
        "Array.prototype.indexOf.call({ length: 1e15 }, 1)",
        Limit::Steps,
    );
    stopped("Array.from({ length: 1e6 })", Limit::Steps);
    // Work that one step asks for is counted, however long it takes.
    let long = "const a = 'x'.repeat(1e6), b = 'x'.repeat(1e6); for (;;) ";
    for work in [
        "a === b",
        "a < b",
        "+a",
        "({})[a]",
        "[a].indexOf(b)",
        "`${a}`",
    ] {
        stopped(&format!("{long}{work}"), Limit::Steps);
    }
    stopped(
        "let o = {}; for (let i = 0; i < 5000; i++) o = Object.create(o); for (;;) o.missing",
        Limit::Steps,
    );
    let mut realm = Realm::with_limits(Limits {
        steps: 100_000_000,
        ..limits
    });
    for source in [
        "const all = []; for (;;) all.push({ a: 1 })",
        "const all = []; let s = 'x'.repeat(100000); for (;;) all.push(s + all.length)",
    ] {
        match realm.run(source) {
            Err(ScriptError::Stopped {
                limit: Limit::Memory,
                ..
            }) => {}
            other => panic!("{source}: {other:?}"),
        }
        realm = Realm::with_limits(Limits {
            steps: 100_000_000,
            ..limits
        });
    }
}

#[test]
fn recursion_ends_in_an_error_and_not_a_crash() {
    let deep = [
        "function f() { f() } f()",
        "function f() { return [1].map(f) } f()",
        "const o = { get x() { return this.x } }; o.x",
        "const o = { toString() { return o + '' } }; o + ''",
        "let a = []; for (let i = 0; i < 100000; i++) a = [a]; String(a)",
        "let a = []; for (let i = 0; i < 100000; i++) a = [a]; a.flat(Infinity)",
        "let f = x => x; for (let i = 0; i < 100000; i++) f = f.bind(); f(1)",
        "let F = function () {}; for (let i = 0; i < 100000; i++) F = F.bind(); new F()",
        "let F = function () {}; for (let i = 0; i < 100000; i++) F = F.bind(); ({}) instanceof F",
        "function f() { try { f() } finally { f() } } f()",
    ];
    for source in deep {
        let mut realm = Realm::with_limits(Limits {
            steps: 2_000_000,
            ..Limits::default()
        });
        match realm.run(source) {
            Err(ScriptError::Thrown { message, .. }) => {
                assert!(
                    message.contains("too much recursion"),
                    "{source}: {message}"
                );
            }
            Err(ScriptError::Stopped { .. }) => {}
            other => panic!("{source}: {other:?}"),
        }
    }
    // Deep, but not too deep.
    check(&[(
        "function f(n) { return n ? f(n - 1) + 1 : 0 } f(1000)",
        "1000",
    )]);
    // The tallest expression the parser allows, at the bottom of a recursion.
    let tall = format!(
        "function f(n) {{ return n ? f(n - 1) : 0{} }} f(2000)",
        " + 1".repeat(1900)
    );
    check(&[(&tall, "1900")]);
    let caught = "let n = 0; function f() { n++; f() } try { f() } catch (e) { [e.name, n > 100] }";
    check(&[(caught, "[ 'RangeError', true ]")]);
}

#[derive(Default)]
struct Notes {
    taken: Vec<String>,
}

impl Host for Notes {
    fn call(&mut self, operation: &str, arguments: &[HostValue]) -> Result<HostValue, String> {
        match (operation, arguments) {
            ("note", [HostValue::String(note)]) => {
                self.taken.push(note.clone());
                Ok(HostValue::Number(self.taken.len() as f64))
            }
            ("list", []) => Ok(HostValue::List(
                self.taken.iter().cloned().map(HostValue::String).collect(),
            )),
            _ => Err(format!("cannot {operation}")),
        }
    }
}

#[test]
fn a_prelude_reaches_its_host_and_scripts_do_not() {
    let prelude = "(function (host, compile) {
        globalThis.note = text => host('note', String(text));
        globalThis.notes = () => host('list');
        const handlers = [];
        globalThis.on = body => handlers.push(compile(body));
        return { fire: value => handlers.map(f => f(value) || 0), fail: () => host('nothing') };
    })";
    let mut realm = Realm::new();
    realm.attach(prelude, Box::new(Notes::default())).unwrap();
    assert_eq!(
        realm.run("[note('a'), note(2), notes()]"),
        Ok("[ 1, 2, [ 'a', '2' ] ]".to_owned())
    );
    assert_eq!(
        realm.run("typeof host + typeof compile"),
        Ok("'undefinedundefined'".to_owned())
    );
    realm.run("on('note(event); return 7')").unwrap();
    assert_eq!(
        realm.invoke("fire", &[HostValue::String("clicked".to_owned())]),
        Ok(HostValue::List(vec![HostValue::Number(7.0)]))
    );
    assert_eq!(
        realm.host_mut::<Notes>().unwrap().taken,
        ["a", "2", "clicked"]
    );
    match realm.invoke("fail", &[]) {
        Err(ScriptError::Thrown { message, .. }) => {
            assert_eq!(message, "uncaught TypeError: cannot nothing");
        }
        other => panic!("{other:?}"),
    }
    // A handler's text cannot say more than the body of a function.
    assert!(realm.run("on('}); note(1); (function () {')").is_err());
    assert!(
        realm.run("note({})").is_ok(),
        "objects are written as text first"
    );
}

#[test]
fn json_is_read_and_written() {
    check(&[
        (
            r#"JSON.parse(' {"a": [1, -2.5e1, true, null, "x\\u0041\\n"], "b": {}} ')"#,
            "{ a: [ 1, -25, true, null, 'xA\\n' ], b: {} }",
        ),
        (
            r#"let o = JSON.parse('{"__proto__": 1, "a": 1, "a": 2}'); [o.a, Object.keys(o).length]"#,
            "[ 2, 2 ]",
        ),
        (
            "JSON.parse('[1, [2]]', (k, v) => typeof v === 'number' ? v * 10 : v)",
            "[ 10, [ 20 ] ]",
        ),
        (
            r#"JSON.stringify({ a: 1, b: [undefined, () => 1, NaN], c: undefined, d: 'q"\n', e: new Number(3) })"#,
            r#"'{"a":1,"b":[null,null,null],"d":"q\\"\\n","e":3}'"#,
        ),
        (
            "JSON.stringify({ a: [1, {}], b: [] }, null, 2)",
            "'{\\n  \"a\": [\\n    1,\\n    {}\\n  ],\\n  \"b\": []\\n}'",
        ),
        (
            "JSON.stringify({ a: 1, b: 2, c: { a: 3, z: 4 } }, ['c', 'a'])",
            r#"'{"c":{"a":3},"a":1}'"#,
        ),
        (
            "JSON.stringify({ a: { toJSON(k) { return k + '!' } }, n: 2 }, (k, v) => k === 'n' ? v + 1 : v)",
            r#"'{"a":"a!","n":3}'"#,
        ),
        (
            "[JSON.stringify(undefined), JSON.stringify('\\ud800'), JSON.stringify('😀')]",
            r#"[ undefined, '"\\ud800"', '"😀"' ]"#,
        ),
    ]);
}

#[test]
fn bad_json_is_refused() {
    for source in [
        "''",
        "'{'",
        "'[1,]'",
        "'{a: 1}'",
        "'01'",
        "'1.'",
        "'-'",
        "'+1'",
        "'\"\\\\x\"'",
        "'\"\\\\u12\"'",
        "'tru'",
        "'1 2'",
        "\"'a'\"",
        "'\"\\t'",
    ] {
        let caught = format!("try {{ JSON.parse({source}); 'read' }} catch (e) {{ e.name }}");
        assert_eq!(
            Realm::new().run(&caught),
            Ok("'SyntaxError'".to_owned()),
            "{source}"
        );
    }
    throws(&[
        (
            "const a = []; a.push(a); JSON.stringify(a)",
            "TypeError: an object that contains itself has no JSON form",
        ),
        (
            "JSON.parse('['.repeat(100000))",
            "RangeError: the JSON is nested too deeply",
        ),
    ]);
}

#[test]
fn destructuring_takes_values_apart() {
    check(&[
        (
            "const [a, , b = 3, ...c] = [1, 2, undefined, 4, 5]; [a, b, c]",
            "[ 1, 3, [ 4, 5 ] ]",
        ),
        (
            "const { a, b: { c = 2 }, d = a + c, ...e } = { a: 1, b: {}, f: 4, g: 5 }; [a, c, d, e]",
            "[ 1, 2, 3, { f: 4, g: 5 } ]",
        ),
        ("let [x, y] = 'hi'; y + x", "'ih'"),
        ("let a = 1, b = 2; [a, b] = [b, a]; [a, b]", "[ 2, 1 ]"),
        (
            "let o = {}, p, q; ({ x: o.y, 'z': p, ['w']: q = 9 } = { x: 1, z: 2 }); [o, p, q]",
            "[ { y: 1 }, 2, 9 ]",
        ),
        (
            "let a, b; const r = ([a, [b] = [7]] = [1]); [a, b, r]",
            "[ 1, 7, [ 1 ] ]",
        ),
        (
            "var { length, 0: first } = 'abc'; [length, first]",
            "[ 3, 'a' ]",
        ),
        (
            "function f({ a, b = 2 }, [c] = [3], ...[d, e]) { return [a, b, c, d, e] } f({ a: 1 }, undefined, 4, 5)",
            "[ 1, 2, 3, 4, 5 ]",
        ),
        (
            "[[1, 2], [3, 4]].map(([a, b]) => a * b).concat([{ n: 5 }].map(({ n = 0 }) => n))",
            "[ 2, 12, 5 ]",
        ),
        (
            "const g = ({ a = 1 } = {}) => a; [g(), g({ a: 2 })]",
            "[ 1, 2 ]",
        ),
        (
            "let out = []; for (const [k, v] of Object.entries({ a: 1, b: 2 })) out.push(k + v); out",
            "[ 'a1', 'b2' ]",
        ),
        (
            "let fs = []; for (let [i] = [0]; i < 3; i++) fs.push(() => i); fs.map(f => f())",
            "[ 0, 1, 2 ]",
        ),
        (
            "let k, out = ''; for ([k] in { ab: 1, cd: 2 }) out += k; out",
            "'ac'",
        ),
        ("try { throw { code: 7 } } catch ({ code }) { code }", "7"),
        ("const [f = function () {}] = []; f.name", "'f'"),
    ]);
    throws(&[
        ("const { a } = null", "TypeError: cannot destructure null"),
        (
            "const [a] = 5",
            "TypeError: this value cannot be looped over with `of` or spread",
        ),
        (
            "const [a = b, b] = []",
            "ReferenceError: `b` cannot be used before its declaration",
        ),
    ]);
    for source in [
        "({ a = 1 })",
        "f({ a = 1 })",
        "let [a]",
        "[a + 1] = []",
        "let [a.b] = []",
        "[...a, b] = []",
        "let { a: 1 } = {}",
        "({ a() {} } = {})",
    ] {
        assert!(
            matches!(Realm::new().run(source), Err(ScriptError::Syntax(_))),
            "{source}"
        );
    }
}

#[test]
fn classes_make_objects() {
    check(&[
        (
            "class Point { constructor(x, y) { this.x = x; this.y = y } sum() { return this.x + this.y } }
             const p = new Point(1, 2); [p.sum(), p instanceof Point, typeof Point, p, Point]",
            "[ 3, true, 'function', Point { x: 1, y: 2 }, [class Point] ]",
        ),
        (
            "class A { n = 1; twice = this.n * 2; static count = 3; static make() { return new this() } }
             const a = A.make(); [a.n, a.twice, A.count, Object.keys(A), Object.keys(a)]",
            "[ 1, 2, 3, [ 'count' ], [ 'n', 'twice' ] ]",
        ),
    ]);
    check(&[
        (
            "class T { constructor() { this.c = 0 } get f() { return this.c * 10 } set f(v) { this.c = v }
                       static get g() { return 'g' } ['a' + 'b']() { return 1 } }
             const t = new T(); t.f = 2; [t.f, T.g, t.ab(), t]",
            "[ 20, 'g', 1, T { c: 2 } ]",
        ),
        (
            "class Animal { constructor(name) { this.name = name } speak() { return this.name + ' ' + this.sound() }
                            sound() { return '...' } static kind() { return 'animal' } }
             class Dog extends Animal { sound() { return 'woof' } speak() { return super.speak() + '!' }
                                        static kind() { return 'dog, an ' + super.kind() } }
             const d = new Dog('Rex');
             [d.speak(), d instanceof Animal, Dog.kind(), Object.getPrototypeOf(Dog) === Animal, Dog]",
            "[ 'Rex woof!', true, 'dog, an animal', true, [class Dog extends Animal] ]",
        ),
        (
            "class A { constructor(v) { this.v = v } } class B extends A { w = this.v + 1;
               constructor() { super(4); this.after = () => [this.v, this.w, super.constructor === A] } }
             new B().after()",
            "[ 4, 5, true ]",
        ),
        (
            "class E extends Error { constructor(m) { super(m); this.name = 'E' } }
             const e = new E('bad'); [e instanceof E, e instanceof Error, String(e)]",
            "[ true, true, 'E: bad' ]",
        ),
        (
            "class L extends Array { last() { return this[this.length - 1] } }
             const l = new L(); l.push(1, 2); [l.length, l.last(), l instanceof L, Array.isArray(l)]",
            "[ 2, 2, true, true ]",
        ),
        (
            "function Old() { this.a = 1 } class New extends Old {} new New().a",
            "1",
        ),
        (
            "const C = class {}; const D = class Named { who() { return Named.name } }; [C.name, new D().who()]",
            "[ 'C', 'Named' ]",
        ),
    ]);
    throws(&[
        (
            "class A {} A()",
            "TypeError: a class can only be used with `new`",
        ),
        (
            "class A { m() {} } const a = new A(); new a.m()",
            "TypeError: a.m is not a constructor",
        ),
        (
            "new A(); class A {}",
            "ReferenceError: `A` cannot be used before its declaration",
        ),
        (
            "class A {} class B extends A { constructor() { this.x = 1 } } new B()",
            "ReferenceError: `super()` has to be called before `this` is used",
        ),
        (
            "class A {} class B extends A { constructor() {} } new B()",
            "ReferenceError: `super()` was never called",
        ),
        (
            "class A {} class B extends A { constructor() { super(); super() } } new B()",
            "ReferenceError: `super()` was already called",
        ),
        (
            "class B extends 5 {}",
            "TypeError: a class can only extend a constructor",
        ),
    ]);
}

#[test]
fn classes_that_recurse_end() {
    throws(&[(
        "class A { x = new A() } new A()",
        "RangeError: too much recursion",
    )]);
    check(&[(
        "class A {} class B extends A {} class C extends B {}
         let thrown = 'none';
         try { Object.setPrototypeOf(B, C); new C() } catch (e) { thrown = e.name } thrown",
        "'TypeError'",
    )]);
}

/// Runs each script, lets what it queued happen, and compares what it had put
/// in `out` by then.
fn later(cases: &[(&str, &str)]) {
    for (source, expected) in cases {
        let mut realm = Realm::new();
        let ran = realm
            .run(&format!("var out = [];\n{source}"))
            .and_then(|_| realm.run("out"));
        assert_eq!(ran.as_deref(), Ok(*expected), "{source}");
    }
}

#[test]
fn promises_settle_after_the_script() {
    later(&[
        (
            "queueMicrotask(() => out.push(2)); Promise.resolve(3).then(v => out.push(v)); out.push(1)",
            "[ 1, 2, 3 ]",
        ),
        (
            "new Promise(r => r(1)).then(v => v + 1).then(v => out.push(v))",
            "[ 2 ]",
        ),
        (
            "Promise.reject(1).then(v => out.push('no')).catch(e => out.push(e))",
            "[ 1 ]",
        ),
        (
            "new Promise(() => { throw 'thrown' }).then(null, e => out.push(e))",
            "[ 'thrown' ]",
        ),
        (
            "Promise.resolve(1).then(() => { throw 'in then' }).catch(e => out.push(e))",
            "[ 'in then' ]",
        ),
        // Only the first call of either function counts.
        (
            "new Promise((yes, no) => { yes(1); yes(2); no(3) }).then(v => out.push(v))",
            "[ 1 ]",
        ),
        // Resolving with something that has a `then` waits for it.
        (
            "Promise.resolve({ then(r) { r(Promise.resolve('deep')) } }).then(v => out.push(v))",
            "[ 'deep' ]",
        ),
        // One chain does not run ahead of another.
        (
            "Promise.resolve().then(() => out.push(1)).then(() => out.push(3));
             Promise.resolve().then(() => out.push(2)).then(() => out.push(4))",
            "[ 1, 2, 3, 4 ]",
        ),
        (
            "Promise.resolve(1).finally(() => 2).then(v => out.push(v));
             Promise.reject(3).finally(() => 4).catch(v => out.push(v));
             Promise.resolve(5).finally(() => { throw 6 }).catch(v => out.push(v))",
            // The one that throws waits for nothing, so it is first.
            "[ 6, 1, 3 ]",
        ),
        (
            "class P extends Promise {}
             let p = new P(r => r(1));
             p.then(v => out.push(v, p instanceof P, p instanceof Promise))",
            "[ 1, true, true ]",
        ),
    ]);
}

#[test]
fn promises_are_combined() {
    later(&[
        (
            "Promise.all([1, Promise.resolve(2), { then(r) { r(3) } }]).then(v => out.push(v));
             Promise.all([]).then(v => out.push(v));
             Promise.all([1, Promise.reject('no')]).catch(e => out.push(e))",
            "[ [], 'no', [ 1, 2, 3 ] ]",
        ),
        (
            "Promise.allSettled([1, Promise.reject(2)]).then(v => out.push(JSON.stringify(v)))",
            r#"[ '[{"status":"fulfilled","value":1},{"status":"rejected","reason":2}]' ]"#,
        ),
        (
            "Promise.any([Promise.reject(1), 2]).then(v => out.push(v));
             Promise.any([Promise.reject(3)]).catch(e => out.push(e.name, e.errors))",
            "[ 2, 'AggregateError', [ 3 ] ]",
        ),
        (
            "Promise.race([new Promise(() => {}), Promise.reject('first'), 2]).catch(e => out.push(e))",
            "[ 'first' ]",
        ),
        (
            "Promise.all(5).catch(e => out.push(e.name))",
            "[ 'TypeError' ]",
        ),
    ]);
}

#[test]
fn what_nothing_catches_is_reported() {
    let lines = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let mut realm = Realm::new();
    let written = lines.clone();
    realm.on_console(move |_, line| written.lock().unwrap().push(line.to_owned()));
    let shown = realm.run(
        "Promise.reject(new TypeError('lost'));
         let caught = Promise.reject(1); caught.catch(() => {});
         queueMicrotask(() => { throw 'from a task' });
         [Promise.resolve(1), new Promise(() => {}), caught]",
    );
    assert_eq!(
        shown.as_deref(),
        Ok("[ Promise { 1 }, Promise { <pending> }, Promise { <rejected> 1 } ]")
    );
    assert_eq!(
        *lines.lock().unwrap(),
        [
            "uncaught 'from a task'",
            "uncaught (in promise) TypeError: lost"
        ]
    );
    // Jobs run even when the script that queued them threw.
    lines.lock().unwrap().clear();
    assert!(
        realm
            .run("queueMicrotask(() => console.log('ran')); throw 1")
            .is_err()
    );
    assert_eq!(*lines.lock().unwrap(), ["ran"]);
}

#[test]
fn endless_jobs_are_stopped() {
    let limits = Limits {
        steps: 100_000,
        ..Limits::default()
    };
    for source in [
        "function again() { queueMicrotask(again) } again()",
        "function again() { Promise.resolve().then(again) } again()",
        "let t = { then(r) { r(t) } }; Promise.resolve(t)",
    ] {
        let mut realm = Realm::with_limits(limits);
        let ran = realm.run(source);
        assert!(
            matches!(ran, Err(ScriptError::Stopped { .. })),
            "{source}: {ran:?}"
        );
        // The queue is left empty.
        assert_eq!(realm.run("1").as_deref(), Ok("1"));
    }
}

#[test]
fn async_functions_wait() {
    later(&[
        (
            "async function f(n) { out.push(n); const v = await (n + 1); out.push(v); return v + 1 }
             f(1).then(v => out.push(v)); out.push('after')",
            "[ 1, 'after', 2, 3 ]",
        ),
        // Two that wait take turns.
        (
            "async function f(name) { for (let i = 0; i < 3; i++) out.push(name + await i) }
             f('a'); f('b')",
            "[ 'a0', 'b0', 'a1', 'b1', 'a2', 'b2' ]",
        ),
        // Arrows, methods, class methods, `super` and parameters.
        (
            "const arrow = async x => await x * 2;
             const o = { n: 5, async m() { return this.n + await arrow(1) } };
             class C {
                 async it() { return await this.me() }
                 async me() { return 'me' }
                 static async s() { return await 's' }
             }
             class D extends C { async me() { return 'sub ' + await super.me() } }
             const add = async (a, b = 2, ...rest) => a + b + rest.length;
             o.m().then(v => out.push('o ' + v));
             C.s().then(v => out.push(v));
             new D().it().then(v => out.push(v));
             add(1).then(v => out.push('add ' + v));
             (async function () { out.push(await new Promise(r => queueMicrotask(() => r('made')))) })()",
            "[ 'add 3', 's', 'made', 'o 7', 'sub me' ]",
        ),
    ]);
}

#[test]
fn async_functions_can_follow_an_operator() {
    later(&[(
        "out.push(typeof async function () {}, !async function () {});
         (async () => await async function () { return 'in' }())().then(v => out.push(v));
         void async function () { out.push(await 'gone') }();",
        "[ 'function', false, 'gone', 'in' ]",
    )]);
}

#[test]
fn await_works_wherever_an_expression_does() {
    let run = |body: &str, expected: &str| {
        let source = format!(
            "const p = v => Promise.resolve(v);
             (async () => {{ {body} }})().then(v => out.push(v), e => out.push('threw', e))"
        );
        later(&[(&source, expected)]);
    };
    run(
        "return [await p(1), ...await p([2, 3]), -await p(4), typeof await p('')]",
        "[ [ 1, 2, 3, -4, 'string' ] ]",
    );
    run("return `a${await p(1)}b${await p(2)}`", "[ 'a1b2' ]");
    run(
        "const k = 'key'; return { [await p(k)]: await p(1), ...await p({ z: 2 }) }",
        "[ { key: 1, z: 2 } ]",
    );
    run(
        "let o = { n: 1 }; o.n += await p(2); (await p(o)).n++; o[await p('m')] = await p(o.n); o.x ??= await p(9); return o",
        "[ { n: 4, m: 4, x: 9 } ]",
    );
    run(
        "return [await p(0) || await p('or'), await p(1) && await p('and'), await p(null) ?? 3, await p(true) ? await p('yes') : 'no']",
        "[ [ 'or', 'and', 3, 'yes' ] ]",
    );
    run(
        "const f = await p((a, b) => a + b); const m = await p(Math); return [f(await p(1), await p(2)), m.max(...await p([5, 9])), (await p([1])).length]",
        "[ [ 3, 9, 1 ] ]",
    );
    run(
        "return new (await p(Array))(await p(2))",
        "[ [ <2 empty items> ] ]",
    );
    run(
        "const o = await p(null); return [o?.a.b, o?.[await p('x')], (await p({ f: null })).f?.()]",
        "[ [ undefined, undefined, undefined ] ]",
    );
    run(
        "let a, b; [a, b] = await p([1, 2]); const { c, ...d } = await p({ c: 3, e: 4 }); return [a, b, c, d]",
        "[ [ 1, 2, 3, { e: 4 } ] ]",
    );
    run("return (await p(1), await p(2))", "[ 2 ]");
    run(
        "if (await p(false)) return 'no'; else if (await p(true)) { let q = await p('if'); return q }",
        "[ 'if' ]",
    );
    run(
        "let i = 0; while (await p(i < 3)) i++; do i++; while (await p(i < 6)); return i",
        "[ 6 ]",
    );
    run(
        "const made = []; for (let i = await p(0); i < await p(3); i = await p(i + 1)) made.push(() => i); return made.map(f => f())",
        "[ [ 0, 1, 2 ] ]",
    );
    run(
        "let s = ''; for (const c of await p('ab')) s += await p(c); for (const k in await p({ x: 1, y: 2 })) s += await p(k); return s",
        "[ 'abxy' ]",
    );
    run(
        "let s = 0; outer: for (const a of [1, 2, 3]) { for (;;) { if (await p(a) === 2) continue outer; if (a === 3) break outer; break } s += a } return s",
        "[ 1 ]",
    );
    run(
        "switch (await p(2)) { case await p(1): return 'one'; case 2: const t = await p('two'); return t; default: return 'other' }",
        "[ 'two' ]",
    );
    run(
        "const seen = []; try { seen.push(await p(1)); await Promise.reject('bad') } catch (e) { seen.push(await p(e)) } finally { seen.push(await p('end')) } return seen",
        "[ [ 1, 'bad', 'end' ] ]",
    );
    run(
        "try { return await p('kept') } finally { await p() }",
        "[ 'kept' ]",
    );
    run(
        "try { await p() } finally { return 'finally wins' }",
        "[ 'finally wins' ]",
    );
    run("await p(); throw 'late'", "[ 'threw', 'late' ]");
    run(
        "await p(); null.x",
        "[ 'threw', TypeError: cannot read property `x` of null ]",
    );
    run(
        "return await { then(r) { r('thenable') } }",
        "[ 'thenable' ]",
    );
    run(
        "await { get then() { throw 'getter' } }",
        "[ 'threw', 'getter' ]",
    );
    run("return p('returned')", "[ 'returned' ]");
}

#[test]
fn async_functions_fail_and_are_limited() {
    check(&[
        (
            "async function f() {} [f, async () => {}, f()]",
            "[ [AsyncFunction: f], [AsyncFunction (anonymous)], Promise { undefined } ]",
        ),
        (
            "async function f(a = null.x) {} f().catch(() => {}); 'no throw'",
            "'no throw'",
        ),
        (
            "async function f() { await 1 } [f(), 'prototype' in f]",
            "[ Promise { <pending> }, false ]",
        ),
        ("let async = 1, await = 2; async + await", "3"),
        (
            "function async(a) { return a } [async(1), { async: 2 }.async]",
            "[ 1, 2 ]",
        ),
    ]);
    throws(&[(
        "new (async function () {})",
        "TypeError: this value is not a constructor",
    )]);
    // Recursion through `async` calls ends in an error like any other.
    later(&[(
        "async function deep(n) { await deep(n + 1) }
         deep(0).catch(e => out.push(e.name))",
        "[ 'RangeError' ]",
    )]);
    later(&[(
        "async function down(n) { return n ? 1 + await down(n - 1) : 0 }
         down(500).then(v => out.push(v))",
        "[ 500 ]",
    )]);
    let limits = Limits {
        steps: 100_000,
        ..Limits::default()
    };
    for source in [
        "(async () => { for (;;) await 1 })()",
        "(async () => { await 1; for (;;) {} })()",
        "async function f() { for (;;) {} } f()",
    ] {
        let mut realm = Realm::with_limits(limits);
        let ran = realm.run(source);
        assert!(
            matches!(ran, Err(ScriptError::Stopped { .. })),
            "{source}: {ran:?}"
        );
        assert_eq!(realm.run("1").as_deref(), Ok("1"));
    }
    // One left waiting for ever is dropped with the realm, and many of them
    // count as memory held.
    let mut realm = Realm::new();
    assert!(
        realm
            .run("async function f() { await new Promise(() => {}) } f()")
            .is_ok()
    );
    drop(realm);
    let small = Limits {
        memory: 4_000_000,
        ..Limits::default()
    };
    let ran = Realm::with_limits(small).run(
        "const never = new Promise(() => {}); async function f() { await never } for (;;) f()",
    );
    assert!(matches!(ran, Err(ScriptError::Stopped { .. })), "{ran:?}");
}

#[test]
fn tagged_templates_call_their_tag() {
    check(&[
        (
            "const tag = (s, ...v) => [s.join('|'), s.raw.join('|'), v.join()];
             tag`a${1}b\\n${2}`",
            "[ 'a|b\\n|', 'a|b\\\\n|', '1,2' ]",
        ),
        (
            "const tag = s => [s[0], s.raw[0], s.length]; tag`\\u{61}\\x62`",
            "[ 'ab', '\\\\u{61}\\\\x62', 1 ]",
        ),
        // Only a tag may be given an escape that stands for nothing.
        (
            "const tag = s => [s[0], s.raw[0], s[1]]; tag`\\01\\u{${0}ok`",
            "[ undefined, '\\\\01\\\\u{', 'ok' ]",
        ),
        // One array for each place, frozen.
        (
            "const tag = s => s; const at = () => tag`x`;
             [at() === at(), at() === tag`x`, Object.isFrozen(at()), Object.isFrozen(at().raw)]",
            "[ true, false, true, true ]",
        ),
        (
            "const o = { name: 'o', tag(s) { return this.name + s[0] } };
             [o.tag`!`, o['tag']`?`, o.tag``.length]",
            "[ 'o!', 'o?', 1 ]",
        ),
        (
            "const make = x => s => x + s[0]; [make('a')`b`, make`x``y`]",
            "[ 'ab', 'xy' ]",
        ),
        (
            "[String.raw`a\\tb${1}c`, String.raw({ raw: 'abc' }, 1, 2, 3), String.raw({ raw: [] })]",
            "[ 'a\\\\tb1c', 'a1b2c', '' ]",
        ),
        (
            "class P { s(x) { return x[0] } } class C extends P { m() { return super.s`up` } }
             new C().m()",
            "'up'",
        ),
    ]);
    later(&[(
        "const tag = (s, v) => s[0] + v;
         (async () => out.push(tag`n=${await 5}`, (await tag)`m=${1}`))();",
        "[ 'n=5', 'm=1' ]",
    )]);
    throws(&[(
        "({}).none``",
        "TypeError: this value.none is not a function",
    )]);
    for source in ["`\\01`", "`\\u{`", "a?.b`x`", "`${1}\\x`"] {
        assert!(
            matches!(Realm::new().run(source), Err(ScriptError::Syntax(_))),
            "{source}"
        );
    }
}

#[test]
fn private_names_are_for_their_class_alone() {
    check(&[
        (
            "class C { #n = 1; static #made = 0; #twice() { return this.#n * 2 }
               add(x) { this.#n += x; this.#n++; return this }
               get doubled() { return this.#twice() } }
             const c = new C().add(3);
             [c.doubled, Object.keys(c).length, c['#n'], JSON.stringify(c), c]",
            "[ 10, 0, undefined, '{}', C {} ]",
        ),
        (
            "class C { #v = 0; get #x() { return this.#v } set #x(to) { this.#v = to + 1 }
               go() { this.#x = 4; this.#x += 1; [this.#x] = [this.#x]; return this.#x } }
             new C().go()",
            "8",
        ),
        (
            "class C { static #count = 0; static #next() { return ++C.#count }
               static take() { return [this.#next(), this.#next()] } }
             C.take()",
            "[ 1, 2 ]",
        ),
        (
            "class C { #x; static has(o) { return #x in o } }
             [C.has(new C()), C.has({}), C.has(C)]",
            "[ true, false, false ]",
        ),
        // The same name in two classes, or one made twice, is two names.
        (
            "const make = () => class { #x = 1; read(o) { return o?.#x } };
             const A = make(), B = make(), a = new A();
             let other; try { new B().read(a) } catch (e) { other = e.name }
             [a.read(a), a.read(null), other]",
            "[ 1, undefined, 'TypeError' ]",
        ),
        // Inner classes see the names around them.
        (
            "class Outer { #o = 'out';
               static Inner = class { #i = 'in'; both(x) { return x.#o + this.#i } } }
             new Outer.Inner().both(new Outer())",
            "'outin'",
        ),
        // What a parent's constructor hands back gets the fields.
        (
            "class Back { constructor(o) { return o } }
             class Mark extends Back { #m = 1; static of(o) { return #m in o ? o.#m : 0 } }
             const plain = Object.freeze({}); new Mark(plain);
             let twice; try { new Mark(plain) } catch (e) { twice = e.message }
             [Mark.of(plain), twice]",
            "[ 1, 'the object already has these private members' ]",
        ),
        (
            "class C { #a = () => this.#b; #b = 'b'; go() { return this.#a() } } new C().go()",
            "'b'",
        ),
    ]);
    throws(&[
        (
            "class C { #x; static read(o) { return o.#x } } C.read({})",
            "TypeError: this value has no `#x`: its class did not declare it",
        ),
        (
            "class C { #m() {} set() { this.#m = 1 } } new C().set()",
            "TypeError: `#m` is a method and cannot be assigned to",
        ),
        (
            "class C { get #g() { return 1 } set() { this.#g = 1 } } new C().set()",
            "TypeError: `#g` has no setter",
        ),
        (
            "class C { set #s(v) {} get() { return this.#s } } new C().get()",
            "TypeError: `#s` has no getter",
        ),
        (
            "class C { #x; static t(o) { return #x in o } } C.t(1)",
            "TypeError: `#x in` needs an object",
        ),
    ]);
    later(&[(
        "class C { #n = 0; async #get() { return ++this.#n }
           async run() { this.#n = await this.#get(); this.#n += await 2;
             return [await this.#get(), #n in await this] } }
         new C().run().then(v => out.push(...v));",
        "[ 4, true ]",
    )]);
    for source in [
        "this.#x",
        "class C { m() { return this.#no } }",
        "class C { #x; #x }",
        "class C { #x; #x() {} }",
        "class C { get #x() {} static set #x(v) {} }",
        "class C { #constructor() {} }",
        "class C { #x; m() { delete this.#x } }",
        "class C { #x; m() { delete this?.#x } }",
        "class C { # x }",
        "class C { #x; m() { return super.#x } }",
        "({ #x: 1 })",
        "class C { #x; m(o) { return 1 + #x in o } }",
        "class C extends D.#x { #x }",
    ] {
        assert!(
            matches!(Realm::new().run(source), Err(ScriptError::Syntax(_))),
            "{source}"
        );
    }
}
