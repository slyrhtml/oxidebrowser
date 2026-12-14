//! What modules do when run.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

use crate::{ModuleSource, Modules, Realm, ScriptError};

/// Modules kept by name, with every fetch noted.
struct Files {
    files: HashMap<&'static str, String>,
    loaded: Vec<String>,
}

impl Modules for Files {
    fn resolve(&mut self, _: &str, specifier: &str) -> Result<String, String> {
        match specifier.strip_prefix("./") {
            Some(name) => Ok(name.to_owned()),
            None => Err("not a relative address".to_owned()),
        }
    }

    fn load(&mut self, address: &str) -> Result<ModuleSource, String> {
        self.loaded.push(address.to_owned());
        // `moved` is answered from somewhere else, as by a redirection.
        let at = if address == "moved" {
            "new/place"
        } else {
            address
        };
        let text = self.files.get(at).ok_or_else(|| "not found".to_owned())?;
        Ok(ModuleSource {
            text: text.clone(),
            address: at.to_owned(),
        })
    }
}

fn files(list: &[(&'static str, &str)]) -> Files {
    Files {
        files: list.iter().map(|(n, s)| (*n, (*s).to_owned())).collect(),
        loaded: Vec::new(),
    }
}

fn realm() -> (Realm, Arc<Mutex<Vec<String>>>) {
    let mut realm = Realm::new();
    let lines = Arc::new(Mutex::new(Vec::new()));
    let written = lines.clone();
    realm.on_console(move |_, line| written.lock().unwrap().push(line.to_owned()));
    (realm, lines)
}

/// Runs `main` with the others around it and gives what was written.
fn run(main: &str, others: &[(&'static str, &str)]) -> Vec<String> {
    let (mut realm, lines) = realm();
    if let Err(error) = realm.run_module("main", main, &mut files(others)) {
        panic!("{main}\n{error}");
    }
    lines.lock().unwrap().clone()
}

fn fails(main: &str, others: &[(&'static str, &str)]) -> String {
    let (mut realm, _) = realm();
    match realm.run_module("main", main, &mut files(others)) {
        Ok(()) => panic!("{main}\nran"),
        Err(error) => error.to_string(),
    }
}

#[test]
fn names_are_taken_from_other_modules() {
    let lines = run(
        "import twice, { a, b as c, 'two words' as d, default as e } from './a';
         import * as all from './a';
         console.log(twice(a), c, d, e === twice, all.a, all['two words']);
         console.log(all);
         console.log(Object.keys(all).join(), typeof this, import.meta.url);",
        &[(
            "a",
            "export default function (n) { return n * 2 }
             export let a = 1, [b] = ['bee'];
             const w = 'words';
             export { w as 'two words' };",
        )],
    );
    assert_eq!(
        lines,
        [
            "2 bee words true 1 words",
            "[Module: null prototype] { a: 1, b: 'bee', default: [Function: default], two words: 'words' }",
            "a,b,default,two words undefined main",
        ]
    );
}

#[test]
fn an_imported_name_is_the_exporters_variable() {
    let lines = run(
        "import { count, more } from './a';
         import * as all from './a';
         const show = () => console.log(count, all.count);
         show(); more(); show();
         try { count = 9 } catch (e) { console.log(e.message) }
         try { all.count = 9 } catch (e) { console.log(e.name) }
         try { delete all.count } catch (e) { console.log(e.name) }
         console.log(count);",
        &[(
            "a",
            "export var count = 1; export function more() { count++ }",
        )],
    );
    assert_eq!(
        lines[..3],
        [
            "1 1",
            "2 2",
            "`count` is a constant and cannot be assigned to"
        ]
    );
    assert_eq!(lines.last().unwrap(), "2");
}

#[test]
fn names_are_passed_on() {
    let lines = run(
        "import * as all from './index';
         import { deep, again, inner } from './index';
         console.log(Object.keys(all).join(), all.x, all.y, deep, again, inner.x);",
        &[
            (
                "index",
                "export * from './a';
                 export * from './b';
                 export { x as deep } from './a';
                 import { y } from './b';
                 export { y as again };
                 export * as inner from './a';",
            ),
            (
                "a",
                "export const x = 'ex', same = 1; export default 'not passed on'",
            ),
            ("b", "export const y = 'why'; export * from './a';"),
        ],
    );
    assert_eq!(lines, ["again,deep,inner,same,x,y ex why ex why ex"]);
}

#[test]
fn each_module_runs_once_after_what_it_imports() {
    let lines = run(
        "import './a'; import './b'; console.log('main')",
        &[
            ("a", "import './c'; console.log('a')"),
            ("b", "import './c'; console.log('b')"),
            ("c", "console.log('c')"),
        ],
    );
    assert_eq!(lines, ["c", "a", "b", "main"]);

    let (mut realm, lines) = realm();
    let mut modules = files(&[("once", "console.log('once'); export let n = 1")]);
    realm.import("once", &mut modules).unwrap();
    realm.import("once", &mut modules).unwrap();
    realm
        .run_module(
            "m",
            "import { n } from './once'; console.log(n)",
            &mut modules,
        )
        .unwrap();
    assert_eq!(modules.loaded, ["once"]);
    assert_eq!(*lines.lock().unwrap(), ["once", "1"]);
}

#[test]
fn modules_may_import_each_other() {
    let lines = run(
        "import { even } from './even'; console.log(even(10), even(7))",
        &[
            (
                "even",
                "import { odd } from './odd';
                 export function even(n) { return n === 0 || odd(n - 1) }",
            ),
            (
                "odd",
                "import { even } from './even';
                 console.log('odd runs first', even(2));
                 export function odd(n) { return n !== 0 && even(n - 1) }",
            ),
        ],
    );
    assert_eq!(lines, ["odd runs first true", "true false"]);

    let lines = run(
        "import './a';",
        &[
            (
                "a",
                "import './b'; export const late = 1; export var soon = 2;",
            ),
            (
                "b",
                "import { late, soon } from './a';
                 import * as a from './a';
                 console.log(soon, a);
                 try { late } catch (e) { console.log(e.message) }
                 try { a.late } catch (e) { console.log(e.message) }",
            ),
        ],
    );
    assert_eq!(
        lines,
        [
            "undefined [Module: null prototype] { late: <uninitialized>, soon: undefined }",
            "`late` cannot be used before its declaration",
            "`late` cannot be used before its declaration",
        ]
    );
}

#[test]
fn kinds_of_default_export() {
    let lines = run(
        "import f from './f'; import C from './c'; import v from './v';
         import g from './g'; import N from './n';
         console.log(f.name, C.name, v.name, g.name, N.name, f(), new C().hi(), g());",
        &[
            ("f", "export default function () { return 'f' }"),
            ("c", "export default class { hi() { return 'c' } }"),
            ("v", "export default () => 1;"),
            ("g", "export default function g() { return g.name }"),
            ("n", "export default class Named {}"),
        ],
    );
    assert_eq!(lines, ["default default default g Named f c g"]);
}

#[test]
fn what_cannot_be_joined_up_does_not_run() {
    let a = ("a", "console.log('a ran'); export const x = 1");
    for (main, message) in [
        ("import { y } from './a'", "`a` does not export `y`"),
        ("import y from './a'", "`a` does not export `default`"),
        ("export { y } from './a'", "`a` does not export `y`"),
        ("import './gone'", "gone: not found"),
        ("import 'a'", "a (in main): not a relative address"),
        ("import './bad'", "(in bad)"),
    ] {
        let (mut realm, lines) = realm();
        let mut modules = files(&[a, ("bad", "let = ;")]);
        let error = realm
            .run_module("main", main, &mut modules)
            .unwrap_err()
            .to_string();
        assert!(error.contains(message), "{main}: {error}");
        assert!(lines.lock().unwrap().is_empty(), "{main}");
        // None of it stayed, so the good module runs when next asked for.
        realm.import("a", &mut modules).unwrap();
        assert_eq!(*lines.lock().unwrap(), ["a ran"], "{main}");
    }
    let two = [
        ("i", "export * from './j'; export * from './k'"),
        ("j", "export const x = 1"),
        ("k", "export const x = 2"),
    ];
    let error = fails("import { x } from './i'", &two);
    assert!(error.contains("exports more than one `x`"), "{error}");
    assert_eq!(
        run("import * as i from './i'; console.log(i)", &two),
        ["[Module: null prototype] {}"]
    );
}

#[test]
fn a_module_that_threw_keeps_throwing() {
    let (mut realm, lines) = realm();
    let mut modules = files(&[
        ("a", "console.log('a'); throw new Error('broke')"),
        ("b", "import './a'; console.log('b')"),
    ]);
    for name in ["a", "a", "b"] {
        let error = realm.import(name, &mut modules).unwrap_err().to_string();
        assert!(error.contains("uncaught Error: broke"), "{name}: {error}");
    }
    assert_eq!(*lines.lock().unwrap(), ["a"]);
}

#[test]
fn import_can_be_asked_for_while_running() {
    let (mut realm, lines) = realm();
    let mut modules = files(&[
        ("a", "export default 'ay'; export const then_ = 1"),
        ("throws", "throw 'no'"),
        ("m", "import './a'"),
    ]);
    realm
        .run(
            "let kept;
             import('./a').then(a => { kept = a; console.log(a.default) });
             import('./a').then(a => console.log(a === kept));
             import('./gone').catch(e => console.log(e.name, e.message));
             import('bare').catch(e => console.log(e.name, e.message));
             import('./throws').catch(e => console.log(e));
             console.log('first');",
        )
        .unwrap();
    assert_eq!(*lines.lock().unwrap(), ["first"]);
    realm.load_imports(&mut modules).unwrap();
    assert_eq!(
        lines.lock().unwrap()[1..],
        [
            "ay",
            "true",
            "TypeError gone: not found",
            "TypeError bare: not a relative address",
            "no",
        ]
    );
    lines.lock().unwrap().clear();
    realm
        .run_module(
            "main",
            "const name = './a';
             async function go() { const a = await import(name); console.log(a.default) }
             go();
             import(await_name()).then(() => console.log('not reached'), e => console.log(e));
             function await_name() { return { toString() { throw 'bad name' } } }",
            &mut modules,
        )
        .unwrap();
    assert_eq!(*lines.lock().unwrap(), ["bad name", "ay"]);
}

#[test]
fn imports_that_never_end_are_stopped() {
    let (mut realm, _) = realm();
    let mut modules = files(&[("a", "")]);
    let ran = realm.run_module(
        "main",
        "async function f() { await import('./a'); f() } f()",
        &mut modules,
    );
    assert!(matches!(ran, Err(ScriptError::Stopped { .. })), "{ran:?}");
    assert_eq!(realm.run("1 + 1"), Ok("2".to_owned()));
}

#[test]
fn modules_are_read_as_modules() {
    for source in [
        "import a from './a'; import a from './a'",
        "import { a } from './a'; let a",
        "export { nothing }",
        "export const a = 1; export { a }",
        "export default 1; export default 2",
        "export { 'x' }",
        "import { 'x' } from './a'",
        "if (a) { import './a' }",
        "function f() { export default 1 }",
        "return 1",
        "with (a) {}",
        "import a from './a' with { type: 'json' }",
        "let a; let a",
    ] {
        assert!(crate::parse_module(source).is_err(), "{source}");
    }
    for source in ["import a from './a'", "export default 1", "x = import.meta"] {
        assert!(crate::parse(source).is_err(), "{source}");
    }
    assert!(crate::parse("import('a')").is_ok());
}

#[test]
fn a_module_that_moved_knows_where_it_is() {
    let others = [("new/place", "export const at = import.meta.url")];
    assert_eq!(
        run("import { at } from './moved'; console.log(at)", &others),
        ["new/place"]
    );
}
