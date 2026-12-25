//! `Map`, `Set`, `WeakMap` and `WeakSet`.

use crate::{
    Limit, Limits, Realm, ScriptError,
    runs::{check, throws},
};

#[test]
fn a_map_keeps_entries_in_the_order_they_were_added() {
    check(&[
        (
            "const m = new Map(); m.set('b', 1).set('a', 2).set('b', 3); [m.size, [...m]]",
            "[ 2, [ [ 'b', 3 ], [ 'a', 2 ] ] ]",
        ),
        (
            "const m = new Map([[1, 'one'], [2, 'two']]); [m.get(1), m.get(3), m.has(2), m.has(3)]",
            "[ 'one', undefined, true, false ]",
        ),
        (
            "const m = new Map([['a', 1], ['b', 2]]); [m.delete('a'), m.delete('a'), m.size, [...m.keys()]]",
            "[ true, false, 1, [ 'b' ] ]",
        ),
        (
            "const m = new Map([['a', 1]]); m.clear(); [m.size, m.get('a'), [...m]]",
            "[ 0, undefined, [] ]",
        ),
        (
            "const m = new Map([['a', 1], ['b', 2]]); [[...m.keys()], [...m.values()], [...m.entries()]]",
            "[ [ 'a', 'b' ], [ 1, 2 ], [ [ 'a', 1 ], [ 'b', 2 ] ] ]",
        ),
        (
            "new Map([['a', { n: 1 }], [{}, [1]]])",
            "Map(2) { 'a' => { n: 1 }, {} => [ 1 ] }",
        ),
        ("new Map()", "Map(0) {}"),
        ("Object.prototype.toString.call(new Map)", "'[object Map]'"),
    ]);
}

#[test]
fn keys_are_the_same_by_same_value_zero() {
    check(&[
        (
            "const m = new Map(); m.set(NaN, 'nan').set(0, 'zero'); [m.get(NaN), m.get(-0), m.get(+0)]",
            "[ 'nan', 'zero', 'zero' ]",
        ),
        (
            "const m = new Map([[-0, 1]]); Object.is([...m.keys()][0], 0)",
            "true",
        ),
        (
            "const a = {}, b = {}; const m = new Map([[a, 1], [b, 2], ['1', 3], [1, 4]]); [m.get(a), m.get(b), m.get({}), m.get('1'), m.get(1), m.size]",
            "[ 1, 2, undefined, 3, 4, 4 ]",
        ),
        (
            "const m = new Map([[undefined, 1], [null, 2], [true, 3]]); [m.get(undefined), m.get(null), m.get(true), m.get(false)]",
            "[ 1, 2, 3, undefined ]",
        ),
    ]);
}

#[test]
fn a_set_holds_each_value_once() {
    check(&[
        (
            "const s = new Set([3, 1, 3, 2, 1]); [s.size, [...s]]",
            "[ 3, [ 3, 1, 2 ] ]",
        ),
        (
            "const s = new Set(); s.add(1).add(2); [s.has(1), s.has(3), s.delete(1), s.delete(1), [...s]]",
            "[ true, false, true, false, [ 2 ] ]",
        ),
        ("new Set('hello')", "Set(4) { 'h', 'e', 'l', 'o' }"),
        (
            "const s = new Set(['a', 'b']); [[...s.keys()], [...s.values()], [...s.entries()]]",
            "[ [ 'a', 'b' ], [ 'a', 'b' ], [ [ 'a', 'a' ], [ 'b', 'b' ] ] ]",
        ),
        ("[...new Set([1, 1, 2])].length", "2"),
        ("Array.from(new Set([1, 2, 2, 3]))", "[ 1, 2, 3 ]"),
        ("Object.prototype.toString.call(new Set)", "'[object Set]'"),
    ]);
}

#[test]
fn collections_can_be_looped_over() {
    check(&[
        (
            "const out = []; for (const [k, v] of new Map([['a', 1], ['b', 2]])) out.push(k + v); out",
            "[ 'a1', 'b2' ]",
        ),
        (
            "const out = []; for (const v of new Set([1, 2, 3])) out.push(v * 2); out",
            "[ 2, 4, 6 ]",
        ),
        (
            "const [first, second] = new Set(['x', 'y', 'z']); [first, second]",
            "[ 'x', 'y' ]",
        ),
        ("Math.max(...new Set([4, 9, 2]))", "9"),
        (
            "Object.fromEntries(new Map([['a', 1], ['b', 2]]))",
            "{ a: 1, b: 2 }",
        ),
        (
            "Array.from(new Map([['a', 1]]), ([k, v]) => k + v)",
            "[ 'a1' ]",
        ),
        (
            "const out = []; new Map([['a', 1], ['b', 2]]).forEach(function (v, k, m) { out.push([v, k, m.size, this.t]) }, { t: 'T' }); out",
            "[ [ 1, 'a', 2, 'T' ], [ 2, 'b', 2, 'T' ] ]",
        ),
        (
            "const out = []; new Set([5]).forEach((v, k, s) => out.push([v, k, s.size])); out",
            "[ [ 5, 5, 1 ] ]",
        ),
    ]);
}

#[test]
fn changing_a_collection_while_looping_over_it() {
    check(&[
        // Added while looping: seen. Deleted before it is reached: not.
        (
            "const s = new Set([1, 2, 3]); const out = [];
             for (const v of s) { out.push(v); if (v === 1) { s.delete(2); s.add(4); } } out",
            "[ 1, 3, 4 ]",
        ),
        // Deleted and added again: reached again, at the end, until it stops.
        (
            "const s = new Set([1, 2]); let n = 0; const out = [];
             for (const v of s) { out.push(v); if (n++ < 3) { s.delete(v); s.add(v); } } out",
            "[ 1, 2, 1, 2, 1 ]",
        ),
        // Clearing ends the loop, and adding after that starts it again.
        (
            "const s = new Set([1, 2, 3]); const out = [];
             for (const v of s) { out.push(v); if (v === 1) { s.clear(); s.add(9); } } out",
            "[ 1, 9 ]",
        ),
        // Many deletions squeeze the list while a loop is part of the way down it.
        (
            "const m = new Map(); for (let i = 0; i < 200; i++) m.set(i, i);
             const out = []; for (const [k] of m) { out.push(k);
               if (k === 3) for (let i = 4; i < 190; i++) m.delete(i); }
             [out.length, out.slice(0, 5), out.slice(-3), m.size]",
            "[ 14, [ 0, 1, 2, 3, 190 ], [ 197, 198, 199 ], 14 ]",
        ),
        (
            "const m = new Map([['a', 1]]); let n = 0;
             m.forEach((v, k) => { if (n++ < 3) m.set(k + n, n) }); [n, m.size]",
            "[ 4, 4 ]",
        ),
    ]);
}

#[test]
fn many_additions_and_deletions_stay_correct() {
    check(&[(
        "const m = new Map(); let sum = 0;
         for (let i = 0; i < 5000; i++) { m.set(i, i); if (i >= 10) m.delete(i - 10); }
         for (const [k, v] of m) sum += k + v;
         [m.size, sum, m.get(4995), m.get(4989), [...m.keys()][0]]",
        "[ 10, 99890, 4995, undefined, 4990 ]",
    )]);
}

#[test]
fn weak_collections_hold_objects_only() {
    check(&[
        (
            "const k = {}, w = new WeakMap([[k, 1]]); [w.get(k), w.has(k), w.has({}), w.delete(k), w.has(k)]",
            "[ 1, true, false, true, false ]",
        ),
        (
            "const o = {}, w = new WeakSet([o]); [w.has(o), w.has({}), w.delete(o), w.has(o)]",
            "[ true, false, true, false ]",
        ),
        ("new WeakMap()", "WeakMap { <items unknown> }"),
        ("new WeakSet()", "WeakSet { <items unknown> }"),
        ("typeof new WeakMap().size", "'undefined'"),
        ("typeof new WeakMap().forEach", "'undefined'"),
    ]);
    throws(&[
        (
            "new WeakMap().set(1, 2)",
            "TypeError: a WeakMap can only hold objects",
        ),
        (
            "new WeakSet().add('a')",
            "TypeError: a WeakSet can only hold objects",
        ),
        (
            "[...new WeakSet()]",
            "TypeError: this value cannot be looped over with `of` or spread",
        ),
    ]);
}

#[test]
fn collections_refuse_misuse() {
    throws(&[
        ("Map()", "TypeError: the constructor Map needs `new`"),
        ("Set()", "TypeError: the constructor Set needs `new`"),
        (
            "new Map([1])",
            "TypeError: each entry of a Map is a key and a value",
        ),
        (
            "Map.prototype.get.call(new Set, 1)",
            "TypeError: this is not the kind of collection the method is for",
        ),
        (
            "Set.prototype.add.call(new Map, 1)",
            "TypeError: this is not the kind of collection the method is for",
        ),
        (
            "Map.prototype.has.call({}, 1)",
            "TypeError: this is not the kind of collection the method is for",
        ),
        (
            "new Map().forEach(1)",
            "TypeError: `forEach` needs a function",
        ),
    ]);
}

#[test]
fn collections_can_be_extended_and_inspected() {
    check(&[
        (
            "class Counts extends Map { add(k) { this.set(k, (this.get(k) ?? 0) + 1); return this } }
             const c = new Counts().add('a').add('b').add('a');
             [c instanceof Map, c instanceof Counts, c.get('a'), c.size]",
            "[ true, true, 2, 2 ]",
        ),
        (
            "const m = new Map(); m.set('self', m); m",
            "Map(1) { 'self' => [Circular] }",
        ),
        ("JSON.stringify([...new Map([[1, 2]])])", "'[[1,2]]'"),
        ("JSON.stringify(new Set([1]))", "'{}'"),
        ("[typeof Map, typeof Set, Map.name, Set.length]", "[ 'function', 'function', 'Map', 0 ]"),
    ]);
}

#[test]
fn a_collection_counts_toward_the_memory_limit() {
    let mut realm = Realm::with_limits(Limits {
        memory: 8 * 1024 * 1024,
        ..Limits::default()
    });
    let result = realm.run("const s = new Set(); for (let i = 0; ; i++) s.add('item ' + i);");
    assert!(
        matches!(
            result,
            Err(ScriptError::Stopped {
                limit: Limit::Memory,
                ..
            })
        ),
        "{result:?}"
    );
}
