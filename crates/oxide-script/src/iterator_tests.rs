//! Iterators, and what loops and spreads do with them.

use crate::runs::{check, throws};

#[test]
fn a_script_can_write_an_iterable() {
    check(&[
        (
            "const range = { from: 1, to: 4, [Symbol.iterator]() {
               let n = this.from, to = this.to;
               return { next: () => n < to ? { value: n++, done: false } : { value: undefined, done: true } };
             } };
             [[...range], Array.from(range), Math.max(...range)]",
            "[ [ 1, 2, 3 ], [ 1, 2, 3 ], 3 ]",
        ),
        (
            "const out = []; for (const v of { [Symbol.iterator]() { let i = 0; return { next() { return { done: i >= 3, value: i++ } } } } }) out.push(v); out",
            "[ 0, 1, 2 ]",
        ),
        (
            "class Bag { #items = ['x', 'y']; [Symbol.iterator]() { return this.#items[Symbol.iterator]() } }
             [...new Bag()]",
            "[ 'x', 'y' ]",
        ),
        (
            "const [a, b, ...rest] = { [Symbol.iterator]() { let i = 0; return { next: () => ({ done: i > 4, value: i++ }) } } }; [a, b, rest]",
            "[ 0, 1, [ 2, 3, 4 ] ]",
        ),
        (
            "new Map({ [Symbol.iterator]() { let i = 0; return { next: () => ({ done: i > 1, value: ['k' + i, i++] }) } } }).get('k1')",
            "1",
        ),
        (
            "Array.from({ length: 2, 0: 'a', 1: 'b' })",
            "[ 'a', 'b' ]",
        ),
        (
            "Object.fromEntries({ [Symbol.iterator]() { let done = false; return { next() { const r = { done, value: ['a', 1] }; done = true; return r } } } })",
            "{ a: 1 }",
        ),
        // The iterator itself is looped over if it is an iterable too.
        (
            "const it = { n: 0, next() { return { done: this.n >= 2, value: this.n++ } }, [Symbol.iterator]() { return this } }; [...it]",
            "[ 0, 1 ]",
        ),
    ]);
    throws(&[
        (
            "[...{}]",
            "TypeError: this value cannot be looped over with `of` or spread",
        ),
        (
            "for (const x of 5) {}",
            "TypeError: this value cannot be looped over with `of` or spread",
        ),
        (
            "[...null]",
            "TypeError: this value cannot be looped over with `of` or spread",
        ),
        (
            "const [a] = undefined",
            "TypeError: this value cannot be looped over with `of` or spread",
        ),
        (
            "[...{ [Symbol.iterator]: 1 }]",
            "TypeError: this value cannot be looped over with `of` or spread",
        ),
        (
            "[...{ [Symbol.iterator]() { return 1 } }]",
            "TypeError: an iterator must be an object",
        ),
        (
            "[...{ [Symbol.iterator]() { return { next() { return 1 } } } }]",
            "TypeError: the result of `next` must be an object",
        ),
        (
            "[...{ [Symbol.iterator]() { return { next() { throw new Error('boom') } } } }]",
            "Error: boom",
        ),
    ]);
}

#[test]
fn leaving_a_loop_early_closes_the_iterator() {
    let closing = "const log = [];
        const source = { [Symbol.iterator]() { let i = 0; return {
          next() { return { done: i >= 5, value: i++ } },
          return() { log.push('closed'); return {} } } } };";
    let cases = [
        (
            "for (const v of source) { if (v === 1) break } log",
            "[ 'closed' ]",
        ),
        (
            "(() => { for (const v of source) { if (v === 1) return } })(); log",
            "[ 'closed' ]",
        ),
        (
            "outer: for (const a of [1, 2]) { for (const v of source) { if (v === 1) continue outer } } log",
            "[ 'closed', 'closed' ]",
        ),
        (
            "try { for (const v of source) { throw new Error('x') } } catch (e) {} log",
            "[ 'closed' ]",
        ),
        // Running to the end does not close it.
        ("for (const v of source) {} log", "[]"),
        ("for (const v of source) { if (v === 9) break } log", "[]"),
        // Destructuring takes what it needs and closes.
        (
            "const [a, b] = source; [a, b, log]",
            "[ 0, 1, [ 'closed' ] ]",
        ),
        ("const [] = source; log", "[ 'closed' ]"),
        ("const [a, ...r] = source; [r.length, log]", "[ 4, [] ]"),
        ("const [a, b, c, d, e, f] = source; log", "[]"),
        // Spreading takes it all.
        ("[...source]; log", "[]"),
    ];
    for (body, expected) in cases {
        check(&[(&format!("{closing} {body}"), expected)]);
    }
    // What `return` throws is heard when the loop was left on purpose, and
    // not when it was left by a throw.
    throws(&[(
        "const s = { [Symbol.iterator]() { return { next: () => ({ done: false, value: 1 }), return() { throw new Error('from return') } } } };
         for (const v of s) break",
        "Error: from return",
    ), (
        "const s = { [Symbol.iterator]() { return { next: () => ({ done: false, value: 1 }), return() { throw new Error('from return') } } } };
         for (const v of s) throw new Error('from body')",
        "Error: from body",
    ), (
        "const s = { [Symbol.iterator]() { return { next: () => ({ done: false, value: 1 }), return() { return 1 } } } };
         for (const v of s) break",
        "TypeError: the result of `return` must be an object",
    )]);
}

#[test]
fn the_iterators_of_arrays() {
    check(&[
        ("[...[1, 2, 3].keys()]", "[ 0, 1, 2 ]"),
        ("[...[1, 2, 3].values()]", "[ 1, 2, 3 ]"),
        ("[...['a', 'b'].entries()]", "[ [ 0, 'a' ], [ 1, 'b' ] ]"),
        ("[...[, 'x'].keys()]", "[ 0, 1 ]"),
        ("[...[, 'x'].values()]", "[ undefined, 'x' ]"),
        (
            "Array.prototype[Symbol.iterator] === Array.prototype.values",
            "true",
        ),
        (
            "const it = [10, 20][Symbol.iterator](); [it.next(), it.next(), it.next(), it.next()]",
            "[ { value: 10, done: false }, { value: 20, done: false }, { value: undefined, done: true }, { value: undefined, done: true } ]",
        ),
        (
            "const it = [1][Symbol.iterator](); it[Symbol.iterator]() === it",
            "true",
        ),
        ("[...[1, 2][Symbol.iterator]()]", "[ 1, 2 ]"),
        (
            "Object.prototype.toString.call([].values())",
            "'[object Array Iterator]'",
        ),
        ("[].values()", "Object [Array Iterator] {}"),
        // They see the array as it is when they get there.
        (
            "const a = [1, 2], out = []; for (const v of a) { out.push(v); if (a.length < 4) a.push(a.length + 1) } out",
            "[ 1, 2, 3, 4 ]",
        ),
        (
            "const a = [1, 2, 3], it = a.values(); it.next(); a.length = 1; [...it]",
            "[]",
        ),
        // Array-likes, through the same methods.
        (
            "[...Array.prototype.values.call({ length: 2, 0: 'a', 1: 'b' })]",
            "[ 'a', 'b' ]",
        ),
        ("(function () { return [...arguments] })(1, 2)", "[ 1, 2 ]"),
        (
            "(function () { return [...Array.prototype.keys.call(arguments)] })(7, 8)",
            "[ 0, 1 ]",
        ),
        (
            "const [x, y] = [1, 2].entries(); [x, y]",
            "[ [ 0, 1 ], [ 1, 2 ] ]",
        ),
        ("Array.from([5, 6].entries())", "[ [ 0, 5 ], [ 1, 6 ] ]"),
        ("Array.from([5, 6].keys(), k => k * 10)", "[ 0, 10 ]"),
        (
            "const out = []; for (const [i, v] of ['p', 'q'].entries()) out.push(i + v); out",
            "[ '0p', '1q' ]",
        ),
    ]);
    throws(&[(
        "Array.prototype.values.call(null)",
        "TypeError: undefined and null are not objects",
    )]);
}

#[test]
fn the_iterators_of_maps_sets_and_strings() {
    check(&[
        (
            "const m = new Map([['a', 1]]); m.keys()",
            "Object [Map Iterator] {}",
        ),
        ("new Set([1]).values()", "Object [Set Iterator] {}"),
        ("'ab'[Symbol.iterator]()", "Object [String Iterator] {}"),
        (
            "Map.prototype[Symbol.iterator] === Map.prototype.entries",
            "true",
        ),
        (
            "Set.prototype[Symbol.iterator] === Set.prototype.values",
            "true",
        ),
        ("Set.prototype.keys === Set.prototype.values", "true"),
        (
            "[...new Map([['a', 1]])[Symbol.iterator]()]",
            "[ [ 'a', 1 ] ]",
        ),
        ("[...'a😀b']", "[ 'a', '😀', 'b' ]"),
        (
            "const it = 'hi'[Symbol.iterator](); [it.next().value, it.next().value, it.next().done]",
            "[ 'h', 'i', true ]",
        ),
        ("[...new Set([1, 2]).entries()]", "[ [ 1, 1 ], [ 2, 2 ] ]"),
        (
            "Array.from(new Map([['a', 1], ['b', 2]]).keys())",
            "[ 'a', 'b' ]",
        ),
        // A map iterator sees what is added while it goes.
        (
            "const m = new Map([[1, 1]]), out = []; for (const k of m.keys()) { out.push(k); if (k < 3) m.set(k + 1, 0) } out",
            "[ 1, 2, 3 ]",
        ),
        (
            "const s = new Set([1, 2, 3]), it = s.values(); it.next(); s.delete(2); [...it]",
            "[ 3 ]",
        ),
        (
            "const m = new Map([[1, 1]]), it = m.keys(); it.next(); it.next(); m.set(2, 2); [...it]",
            "[]",
        ),
        (
            "Object.prototype.toString.call(new Map().entries())",
            "'[object Map Iterator]'",
        ),
        (
            "[...'abc'.matchAll(/./g)].map(m => m[0] + m.index)",
            "[ 'a0', 'b1', 'c2' ]",
        ),
        (
            "Object.prototype.toString.call('a'.matchAll(/a/g))",
            "'[object RegExp String Iterator]'",
        ),
        (
            "const it = 'aXbX'.matchAll(/X/g); [it.next().value.index, it.next().value.index, it.next().done]",
            "[ 1, 3, true ]",
        ),
        (
            "const [m] = 'k=v'.matchAll(/(\\w)=(\\w)/g); [m[1], m[2]]",
            "[ 'k', 'v' ]",
        ),
        ("for (const m of 'a1b2'.matchAll(/\\d/g)) {} 'ok'", "'ok'"),
    ]);
    throws(&[
        (
            "new Map().keys.call(new Set)",
            "TypeError: this is not the kind of collection the method is for",
        ),
        (
            "[...new WeakMap()]",
            "TypeError: this value cannot be looped over with `of` or spread",
        ),
        (
            "const it = [1].values(); it.next.call({})",
            "TypeError: `next` needs an iterator that the engine made",
        ),
    ]);
}

#[test]
fn iterators_inherit_one_parent() {
    check(&[
        (
            "const proto = Object.getPrototypeOf(Object.getPrototypeOf([].values()));
             [typeof proto[Symbol.iterator], Object.getPrototypeOf(Object.getPrototypeOf(new Map().keys())) === proto, Object.getPrototypeOf(Object.getPrototypeOf(''[Symbol.iterator]())) === proto]",
            "[ 'function', true, true ]",
        ),
        ("typeof [].values().next", "'function'"),
        ("[].values().hasOwnProperty('next')", "false"),
    ]);
}

#[test]
fn symbols_and_iterators_work_inside_async_functions() {
    use crate::Realm;
    let mut realm = Realm::new();
    let out = realm
        .run(
            "const log = [];
             const source = { [Symbol.iterator]() { let i = 0; return {
               next() { return { done: i >= 3, value: i++ } },
               return() { log.push('closed'); return {} } } } };
             (async () => {
               for (const v of source) { await null; log.push(v); if (v === 1) break; }
               for (const [i, c] of [...'ab'].entries()) { await null; log.push(c + i); }
               return log;
             })().then(r => { globalThis.result = r; });
             0",
        )
        .unwrap();
    assert_eq!(out, "0");
    assert_eq!(
        realm.run("result").unwrap(),
        "[ 0, 1, 'closed', 'a0', 'b1' ]"
    );
}
