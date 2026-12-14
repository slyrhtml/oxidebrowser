//! Damaged and nonsense scripts must be refused, not panic.

use oxide_fuzz::{Random, run};
use oxide_script::{Limits, ModuleSource, Modules, Realm};

const WORDS: &[&str] = &[
    "function",
    "return",
    "var ",
    "let ",
    "const ",
    "if",
    "else ",
    "for",
    "while",
    "do ",
    "switch",
    "case ",
    "default:",
    "break",
    "continue",
    "try",
    "catch",
    "finally",
    "throw ",
    "new ",
    "this",
    "typeof ",
    "delete ",
    "in ",
    "of ",
    "instanceof ",
    "async ",
    "await ",
    "class ",
    "get ",
    "set ",
    "static ",
    "#x",
    "tag`",
    "import ",
    "export ",
    "default ",
    "from ",
    "as ",
    "'./a'",
    "import(",
    "import.meta",
    "a",
    "b",
    "1",
    "0x",
    "1e",
    ".5",
    "'",
    "\"",
    "`",
    "${",
    "\\",
    "\\u{",
    "\\x",
    "/",
    "/*",
    "*/",
    "//",
    "<!--",
    "-->",
    "(",
    ")",
    "{",
    "}",
    "[",
    "]",
    ";",
    ",",
    ".",
    "...",
    "?.",
    "??",
    "?",
    ":",
    "=>",
    "=",
    "+=",
    "**",
    "++",
    "--",
    "+",
    "-",
    "*",
    "!",
    "&&",
    "||",
    "<",
    ">>>",
    "==",
    "\n",
    " ",
    "#",
    "@",
    "é",
    "\u{2028}",
    "\u{FEFF}",
    "😀",
];

const SCRIPT: &str = r#"
function f(a, b = 2, ...c) {
    let d = [a, , ...c], e = { b, "f": 1, [a]: 2, g() { return this } };
    for (const h of d) if (h) continue; else break;
    switch (a?.b ?? c) { case 1: return `x${a + `y${b}`}z`; default: throw new E(a) }
    try { a ||= b ** -c++ } catch { } finally { do ; while (!(x => ({ x }))) }
}
class C extends f { static n = 1; [a] = 2; get g() { return super.g } constructor() { super(...a) } }
const [p, , { q = 1, ...r }, ...s] = (({ t: [u] = [] }) => u)({});
async function g(v) { try { for (const w of v) await w; return { [await v]: `${await 1}` } } finally { await 0 } }
g([1, Promise.resolve(2)]).then(async x => (await x)?.y, z => z);
class P { #x = 1; static #n = 0; #m() { return this?.#x } get #y() { return 2 } set #y(v) {}
  go(o) { this.#y += this.#m(); [this.#x] = [P.#n++]; return #x in o && tag`\u{${o.#x}}b` } }
const tag = (s, ...v) => String.raw(s, ...v); tag`a${new P().go(new P())}\1`;
"#;

#[test]
fn nonsense_scripts_are_refused_or_read() {
    run("nonsense scripts", 500, |random: &mut Random| {
        let source: String = (0..random.below(60)).map(|_| *random.pick(WORDS)).collect();
        let _ = oxide_script::parse(&source);
    });
}

#[test]
fn damaged_scripts_are_refused_or_read() {
    assert!(oxide_script::parse(SCRIPT).is_ok());
    run("damaged scripts", 500, |random: &mut Random| {
        let mut source = SCRIPT.as_bytes().to_vec();
        random.mutate(&mut source, WORDS);
        let _ = oxide_script::parse(&String::from_utf8_lossy(&source));
    });
}

/// Values that tend to find the edges.
const VALUES: &[&str] = &[
    "0",
    "1",
    "-1",
    "2.5",
    "1e9",
    "1e300",
    "4294967295",
    "NaN",
    "-Infinity",
    "''",
    "'a'",
    "'abcabc'",
    "'10'",
    "'😀'",
    "'\\ud800'",
    "'$&$`'",
    "null",
    "undefined",
    "true",
    "[]",
    "[1, , 3]",
    "[[2], 'b']",
    "{}",
    "{ length: 3, 1: 'x' }",
    "{ length: 1e9 }",
    "{ a: 1, b: [2] }",
    "/a/g",
    "Math",
    "Object",
    "Array.prototype",
    "o",
    "a",
    "f",
    "this",
];

const METHODS: &[&str] = &[
    "at",
    "bind",
    "call",
    "apply",
    "charAt",
    "charCodeAt",
    "codePointAt",
    "concat",
    "endsWith",
    "every",
    "fill",
    "filter",
    "find",
    "findIndex",
    "findLast",
    "flat",
    "flatMap",
    "forEach",
    "includes",
    "indexOf",
    "join",
    "lastIndexOf",
    "localeCompare",
    "map",
    "padEnd",
    "padStart",
    "pop",
    "push",
    "reduce",
    "reduceRight",
    "repeat",
    "replace",
    "replaceAll",
    "reverse",
    "shift",
    "slice",
    "some",
    "sort",
    "splice",
    "split",
    "startsWith",
    "substr",
    "substring",
    "toFixed",
    "toString",
    "toUpperCase",
    "trim",
    "unshift",
    "valueOf",
    "hasOwnProperty",
    "test",
    "exec",
];

const STATICS: &[&str] = &[
    "Object.keys",
    "Object.values",
    "Object.entries",
    "Object.assign",
    "Object.create",
    "Object.getPrototypeOf",
    "Object.setPrototypeOf",
    "Object.defineProperty",
    "Object.defineProperties",
    "Object.getOwnPropertyDescriptor",
    "Object.getOwnPropertyNames",
    "Object.freeze",
    "Object.fromEntries",
    "Array",
    "Array.from",
    "Array.of",
    "new Array",
    "String",
    "String.fromCharCode",
    "String.fromCodePoint",
    "Number",
    "parseInt",
    "parseFloat",
    "Math.max",
    "Math.round",
    "console.log",
    "new Error",
    "new String",
];

const BODIES: &[&str] = &[
    "return x",
    "return x > y",
    "throw x",
    "a.push(x)",
    "a.length = 0",
    "a.length = 50",
    "Object.freeze(a)",
    "o[x] = y",
    "return f(x)",
    "return this",
    "return { valueOf: f, toString: f }",
    "delete a[0]",
    "a.sort(f)",
];

const OPERATORS: &[&str] = &[
    "+",
    "-",
    "*",
    "/",
    "%",
    "**",
    "==",
    "===",
    "<",
    ">=",
    "in",
    "instanceof",
    "<<",
    ">>>",
    "&",
    "??",
    "&&",
    "=",
    "+=",
];

fn value(random: &mut Random, depth: usize) -> String {
    if depth > 2 || random.chance(2) {
        return (*random.pick(VALUES)).to_owned();
    }
    let depth = depth + 1;
    let list = |random: &mut Random| {
        let items: Vec<_> = (0..random.below(4)).map(|_| value(random, depth)).collect();
        items.join(", ")
    };
    match random.below(8) {
        0 => format!(
            "({}).{}({})",
            value(random, depth),
            random.pick(METHODS),
            list(random)
        ),
        1 => format!("{}({})", random.pick(STATICS), list(random)),
        2 => format!(
            "Array.prototype.{}.call({}, {})",
            random.pick(METHODS),
            value(random, depth),
            list(random)
        ),
        3 => format!("(x, y) => {{ {} }}", random.pick(BODIES)),
        4 => format!("({})[{}]", value(random, depth), value(random, depth)),
        5 => format!("(o.p {} {})", random.pick(OPERATORS), value(random, depth)),
        6 => format!("`${{{}}}`", value(random, depth)),
        _ => format!("[...{}]", value(random, depth)),
    }
}

/// Small limits, so that what runs away is over quickly.
fn realm() -> Realm {
    Realm::with_limits(Limits {
        steps: 20_000,
        memory: 4 * 1024 * 1024,
        calls: 200,
    })
}

#[test]
fn random_programs_end_without_panicking() {
    run("random programs", 200, |random: &mut Random| {
        let mut realm = realm();
        let _ = realm.run("var o = {}, a = [3, 1, 2]; function f(x, y) { return x }");
        // One realm for several runs, so that what one breaks the next meets.
        for _ in 0..8 {
            let source = match random.below(13) {
                0 => format!("o[{}] = {}", value(random, 0), value(random, 0)),
                1 => format!("a[{}] = {}; a", value(random, 0), value(random, 0)),
                2 => format!(
                    "try {{ for (const k in o) {} }} finally {{ {} }}",
                    value(random, 0),
                    value(random, 0)
                ),
                3 => format!(
                    "JSON.stringify({}, {}, {})",
                    value(random, 0),
                    value(random, 0),
                    value(random, 0)
                ),
                4 => format!(
                    "JSON.stringify(JSON.parse(String({}), (k, v) => [v, k]))",
                    value(random, 0)
                ),
                5 => format!(
                    "{{ const [p, , q = 1, ...r] = {}; [p, q, r] }}",
                    value(random, 0)
                ),
                6 => format!(
                    "{{ const {{ length, [{}]: p = {}, ...r }} = {}; r }}",
                    value(random, 0),
                    value(random, 0),
                    value(random, 0)
                ),
                7 => format!(
                    "{{ class B extends ({}) {{ x = {}; static [{}]; m() {{ return super.m }}\
                     constructor() {{ super({}); }} }}; new B().m() }}",
                    random.pick(&["Object", "Array", "Error", "f", "o", "null", "String"]),
                    value(random, 0),
                    value(random, 0),
                    value(random, 0)
                ),
                8 => format!(
                    "(async x => {{ for (const y of [x, await x]) o[await y] = await {}; \
                     return {} }})({}).then(f, {})",
                    value(random, 0),
                    value(random, 0),
                    value(random, 0),
                    value(random, 0)
                ),
                9 => format!(
                    "Promise.{}([{}, {}, Promise.reject({})]).then({}).finally(f)",
                    random.pick(&["all", "allSettled", "any", "race", "resolve"]),
                    value(random, 0),
                    value(random, 0),
                    value(random, 0),
                    value(random, 0)
                ),
                10 => format!(
                    "new Promise({}).then({}); queueMicrotask(async () => {{ await {{ then: {} }} }})",
                    value(random, 0),
                    value(random, 0),
                    value(random, 0)
                ),
                11 => format!(
                    "{{ class P {{ #x = {}; static #y = {}; get #z() {{ return this.#x }} \
                     m(v) {{ this.#x = v; return [this.#z, #x in v, v.#x, P.#y] }} }} \
                     new P().m({}); String.raw`a${{{}}}b` }}",
                    value(random, 0),
                    value(random, 0),
                    value(random, 0),
                    value(random, 0)
                ),
                _ => value(random, 0),
            };
            let _ = realm.run(&source);
        }
    });
}

#[test]
fn damaged_programs_end_without_panicking() {
    run("damaged programs", 200, |random: &mut Random| {
        let mut source = SCRIPT.as_bytes().to_vec();
        source.extend_from_slice(b"function E() {} f(1, 2, 3, 4); f.call({}, f)");
        random.mutate(&mut source, WORDS);
        let _ = realm().run(&String::from_utf8_lossy(&source));
    });
}

const MODULES: [&str; 3] = [
    "import d, { x, y as z } from './b'; import * as all from './c'; export * from './c';
     export default class { m() { return [d, x, z, all, import.meta.url] } }
     export let own = 1; own += z; import('./c').then(n => n.x++); d(all)",
    "export default function f(o) { return o && Object.keys(o) } export let x = 1, y = 2;
     import a from './a'; export * as back from './a'; export { own, default as again } from './a'",
    "export * from './b'; export var x = 3; export { y as default } from './b';
     import * as me from './c'; try { me.x = 1 } catch { } Object.keys(me).join()",
];

/// Three modules, of which `./a`, `./b` and `./c` are the names.
struct Graph([String; 3]);

impl Modules for Graph {
    fn resolve(&mut self, _: &str, specifier: &str) -> Result<String, String> {
        Ok(specifier.to_owned())
    }

    fn load(&mut self, address: &str) -> Result<ModuleSource, String> {
        let at = ["./a", "./b", "./c"].iter().position(|&n| n == address);
        at.map(|at| ModuleSource {
            text: self.0[at].clone(),
            address: address.to_owned(),
        })
        .ok_or_else(|| "not found".to_owned())
    }
}

#[test]
fn damaged_modules_end_without_panicking() {
    let mut whole = Graph(MODULES.map(str::to_owned));
    assert_eq!(realm().import("./a", &mut whole), Ok(()));
    run("damaged modules", 200, |random: &mut Random| {
        let mut graph = Graph(MODULES.map(str::to_owned));
        for _ in 0..=random.below(2) {
            let at = random.below(3);
            let mut source = graph.0[at].clone().into_bytes();
            random.mutate(&mut source, WORDS);
            graph.0[at] = String::from_utf8_lossy(&source).into_owned();
        }
        let mut realm = realm();
        for name in ["./a", "./c", "./b"] {
            let _ = realm.import(name, &mut graph);
        }
    });
}
