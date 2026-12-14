use super::*;

/// The tree written back with every group bracketed.
fn show(e: &Expr) -> String {
    let all = |list: &[Expr]| list.iter().map(show).collect::<Vec<_>>().join(" ");
    let items = |list: &[Item]| {
        let one = |i: &Item| format!("{}{}", if i.spread { "..." } else { "" }, show(&i.value));
        list.iter().map(one).collect::<Vec<_>>().join(" ")
    };
    let string = |t: &Text| String::from_utf16_lossy(t);
    match e {
        Expr::Number(n) => n.to_string(),
        Expr::String(t) => format!("'{}'", string(t)),
        Expr::Template { pieces, values } => {
            let pieces: Vec<String> = pieces.iter().map(string).collect();
            format!("(template [{}] {})", pieces.join("|"), all(values))
        }
        Expr::Boolean(b) => b.to_string(),
        Expr::Null => "null".into(),
        Expr::This => "this".into(),
        Expr::Name(n) => n.to_string(),
        Expr::RegExp { pattern, flags } => format!("(regexp {pattern} {flags})"),
        Expr::Array(elements) => {
            let one = |e: &Option<Item>| match e {
                Some(item) => items(std::slice::from_ref(item)),
                None => "_".into(),
            };
            format!(
                "[{}]",
                elements.iter().map(one).collect::<Vec<_>>().join(" ")
            )
        }
        Expr::Object(properties) => {
            let written = |key: &Key| match key {
                Key::Fixed(t) => string(t),
                Key::Computed(e) => format!("[{}]", show(e)),
                Key::Private(name) => name.to_string(),
            };
            let one = |p: &Property| match p {
                Property::Spread(value) => format!("...{}", show(value)),
                Property::Default { name, value } => format!("{name}={}", show(value)),
                Property::Pair { key, value } => format!("{}:{}", written(key), show(value)),
                Property::Accessor { key, set, function } => {
                    let kind = if *set { "set" } else { "get" };
                    let function = show(&Expr::Function(function.clone()));
                    format!("{kind} {}:{function}", written(key))
                }
            };
            format!(
                "{{{}}}",
                properties.iter().map(one).collect::<Vec<_>>().join(" ")
            )
        }
        Expr::Function(f) => {
            let mut list: Vec<String> = f.parameters.iter().map(element).collect();
            list.extend(f.rest.iter().map(|r| format!("...{}", pattern(r))));
            let kind = match (f.is_async, f.arrow) {
                (false, false) => "function",
                (false, true) => "=>",
                (true, false) => "async function",
                (true, true) => "async=>",
            };
            let name = f.name.as_deref().unwrap_or("");
            format!("({kind}{name} ({}) {})", list.join(" "), block(&f.body))
        }
        Expr::Unary { op, value } => format!("({op:?} {})", show(value)),
        Expr::Await(value) => format!("(await {})", show(value)),
        Expr::Import(address) => format!("(import {})", show(address)),
        Expr::ImportMeta => "import.meta".to_owned(),
        Expr::PrivateIn { name, object } => format!("({name} in {})", show(object)),
        Expr::TaggedTemplate { tag, values, .. } => {
            let values: Vec<String> = values.iter().map(show).collect();
            format!("(tag {} {})", show(tag), values.join(" "))
        }
        Expr::Update {
            increment,
            prefix,
            target,
        } => {
            let sign = if *increment { "++" } else { "--" };
            let target = show(target);
            if *prefix {
                format!("({sign} {target})")
            } else {
                format!("({target} {sign})")
            }
        }
        Expr::Binary { op, left, right } => format!("({op:?} {} {})", show(left), show(right)),
        Expr::Logical { op, left, right } => format!("({op:?} {} {})", show(left), show(right)),
        Expr::Assign { op, target, value } => {
            let op = match op {
                AssignOp::Set => "=".into(),
                AssignOp::Apply(op) => format!("{op:?}="),
                AssignOp::Logical(op) => format!("{op:?}="),
            };
            format!("({op} {} {})", show(target), show(value))
        }
        Expr::Conditional { test, then, other } => {
            format!("(? {} {} {})", show(test), show(then), show(other))
        }
        Expr::Call {
            callee,
            arguments,
            optional,
        } => {
            let mark = if *optional { "call?" } else { "call" };
            format!("({mark} {} {})", show(callee), items(arguments))
        }
        Expr::New { callee, arguments } => {
            format!("(new {} {})", show(callee), items(arguments))
        }
        Expr::Member {
            object,
            key,
            optional,
        } => {
            let dot = if *optional { "?." } else { "." };
            match key {
                MemberKey::Name(n) => {
                    format!("{}{dot}{}", show(object), String::from_utf16_lossy(n))
                }
                MemberKey::Computed(e) => format!("{}{dot}[{}]", show(object), show(e)),
                MemberKey::Private(n) => format!("{}{dot}.{n}", show(object)),
            }
        }
        Expr::OptionalChain(inner) => format!("(chain {})", show(inner)),
        Expr::Class(c) => class(c),
        Expr::SuperCall(arguments) => format!("(super {})", items(arguments)),
        Expr::SuperMember(key) => match key {
            MemberKey::Name(n) => format!("super.{}", String::from_utf16_lossy(n)),
            MemberKey::Computed(e) => format!("super.[{}]", show(e)),
            MemberKey::Private(n) => format!("super.{n}"),
        },
        Expr::Destructure {
            pattern: into,
            value,
        } => format!("(= {} {})", pattern(into), show(value)),
        Expr::Sequence(list) => format!("(, {})", all(list)),
    }
}

fn class(c: &Class) -> String {
    let name = c.name.as_deref().unwrap_or("");
    let parent = c
        .parent
        .as_ref()
        .map_or_else(String::new, |p| format!(" < {}", show(p)));
    let member = |m: &ClassMember| {
        let key = match &m.key {
            Key::Fixed(key) => String::from_utf16_lossy(key),
            Key::Computed(key) => format!("[{}]", show(key)),
            Key::Private(name) => name.to_string(),
        };
        let fixed = if m.is_static { "static " } else { "" };
        let (kind, function) = match &m.kind {
            MemberKind::Method(f) => ("", f),
            MemberKind::Get(f) => ("get ", f),
            MemberKind::Set(f) => ("set ", f),
            MemberKind::Field(f) => ("field ", f),
        };
        format!("{fixed}{kind}{key} {}", block(&function.body))
    };
    let members: Vec<String> = c.members.iter().map(member).collect();
    format!("(class{name}{parent} [{}])", members.join(", "))
}

fn pattern(p: &Pattern) -> String {
    let rest = |r: &Option<Box<Pattern>>| {
        r.as_deref()
            .map_or_else(String::new, |r| format!(" ...{}", pattern(r)))
    };
    match p {
        Pattern::Name(name) => name.to_string(),
        Pattern::Member(member) => show(member),
        Pattern::Array { elements, rest: r } => {
            let one = |e: &Option<Element>| e.as_ref().map_or_else(|| "_".into(), element);
            let elements: Vec<String> = elements.iter().map(one).collect();
            format!("[{}{}]", elements.join(" "), rest(r))
        }
        Pattern::Object {
            properties,
            rest: r,
        } => {
            let one = |(key, value): &(Key, Element)| match key {
                Key::Fixed(key) => format!("{}:{}", String::from_utf16_lossy(key), element(value)),
                Key::Computed(key) => format!("[{}]:{}", show(key), element(value)),
                Key::Private(name) => format!("{name}:{}", element(value)),
            };
            let properties: Vec<String> = properties.iter().map(one).collect();
            format!("{{{}{}}}", properties.join(" "), rest(r))
        }
    }
}

fn element(e: &Element) -> String {
    match &e.default {
        Some(default) => format!("{}={}", pattern(&e.pattern), show(default)),
        None => pattern(&e.pattern),
    }
}

fn statement(s: &Stmt) -> String {
    let maybe = |e: &Option<Expr>| e.as_ref().map_or_else(|| "_".into(), show);
    match &s.kind {
        StmtKind::Expr(e) => show(e),
        StmtKind::Declare(kind, list) => {
            let one = |d: &Declarator| format!("{}={}", pattern(&d.pattern), maybe(&d.value));
            let list: Vec<String> = list.iter().map(one).collect();
            format!("{kind:?} {}", list.join(" "))
        }
        StmtKind::Function(f) => show(&Expr::Function(f.clone())),
        StmtKind::Class(c) => class(c),
        StmtKind::Return(value) => format!("return {}", maybe(value)),
        StmtKind::ExportDefault(value) => format!("export default {}", show(value)),
        StmtKind::If { test, then, other } => {
            let other = other.as_deref().map_or_else(|| "_".into(), statement);
            format!("if {} {} else {other}", show(test), statement(then))
        }
        StmtKind::For {
            init,
            test,
            update,
            body,
        } => {
            let init = init.as_deref().map_or_else(|| "_".into(), statement);
            let (test, update) = (maybe(test), maybe(update));
            format!("for {init}; {test}; {update} {}", statement(body))
        }
        StmtKind::ForEach {
            of,
            declared,
            target,
            object,
            body,
        } => {
            let word = if *of { "of" } else { "in" };
            let declared = declared.map_or_else(String::new, |k| format!("{k:?} "));
            let (target, object) = (pattern(target), show(object));
            format!("for {declared}{target} {word} {object} {}", statement(body))
        }
        StmtKind::While { test, body } => format!("while {} {}", show(test), statement(body)),
        StmtKind::DoWhile { body, test } => format!("do {} while {}", statement(body), show(test)),
        StmtKind::Break(None) => "break".into(),
        StmtKind::Continue(None) => "continue".into(),
        StmtKind::Break(Some(label)) => format!("break {label}"),
        StmtKind::Continue(Some(label)) => format!("continue {label}"),
        StmtKind::Labelled { label, body } => format!("{label}: {}", statement(body)),
        StmtKind::Throw(e) => format!("throw {}", show(e)),
        StmtKind::Try {
            block: tried,
            handler,
            finalizer,
        } => {
            let mut out = format!("try {}", block(tried));
            if let Some(Catch { parameter, body }) = handler {
                let name = parameter.as_ref().map_or_else(|| "_".into(), pattern);
                out += &format!(" catch {name} {}", block(body));
            }
            if let Some(body) = finalizer {
                out += &format!(" finally {}", block(body));
            }
            out
        }
        StmtKind::Switch { value, cases } => {
            let one = |c: &Case| format!("{}: {}", maybe(&c.test), block(&c.body));
            let cases: Vec<String> = cases.iter().map(one).collect();
            format!("switch {} {}", show(value), cases.join(" "))
        }
        StmtKind::Block(body) => block(body),
        StmtKind::Empty => ";".into(),
    }
}

fn block(body: &[Stmt]) -> String {
    let body: Vec<String> = body.iter().map(statement).collect();
    format!("{{{}}}", body.join("; "))
}

fn read(source: &str) -> String {
    match parse(source) {
        Ok(program) => {
            let body: Vec<String> = program.body.iter().map(statement).collect();
            body.join("; ")
        }
        Err(error) => panic!("{source:?}: {error}"),
    }
}

#[track_caller]
fn check(cases: &[(&str, &str)]) {
    for (source, expected) in cases {
        assert_eq!(read(source), *expected, "{source:?}");
    }
}

#[test]
fn operators_bind_in_order() {
    check(&[
        ("a + b * c - d", "(Subtract (Add a (Multiply b c)) d)"),
        ("a ** b ** c", "(Power a (Power b c))"),
        ("(-a) ** 2", "(Power (Minus a) 2)"),
        (
            "a || b && c | d ^ e & f",
            "(Or a (And b (BitOr c (BitXor d (BitAnd e f)))))",
        ),
        ("a == b < c << d", "(Equal a (Less b (ShiftLeft c d)))"),
        ("a ?? b", "(Coalesce a b)"),
        ("!a.b instanceof C", "(InstanceOf (Not a.b) C)"),
        ("typeof a === 'x'", "(StrictEqual (TypeOf a) 'x')"),
        ("a = b += c", "(= a (Add= b c))"),
        (
            "a ||= b; c ??= d; e >>>= 1",
            "(Or= a b); (Coalesce= c d); (ShiftRightUnsigned= e 1)",
        ),
        ("a ? b : c ? d : e", "(? a b (? c d e))"),
        ("a, b = 1, c", "(, a (= b 1) c)"),
        ("++a; b--; -c++", "(++ a); (b --); (Minus (c ++))"),
    ]);
}

#[test]
fn members_calls_and_new() {
    check(&[
        ("a.b[c](d, ...e).f", "(call a.b.[c] d ...e).f"),
        ("new A", "(new A )"),
        ("new a.B(1).c", "(new a.B 1).c"),
        ("new new A()()", "(new (new A ) )"),
        ("a.default.class", "a.default.class"),
        ("a?.b.c?.(d)?.[e]", "(chain (call? a?.b.c d)?.[e])"),
        ("a ?.5 : 0", "(? a 0.5 0)"),
        ("(function f() {})()", "(call (functionf () {}) )"),
    ]);
}

#[test]
fn literals() {
    check(&[
        (
            "0x1F + 0b11 + 0o17 + 1_000 + .5 + 2e3",
            "(Add (Add (Add (Add (Add 31 3) 15) 1000) 0.5) 2000)",
        ),
        (r"'a\tb\x41B\u{1F600}\q'", "'a\tbAB\u{1F600}q'"),
        (
            "`a${b}c${`d${e}`}`",
            "(template [a|c|] b (template [d|] e))",
        ),
        ("`${ {a: 1}.a }!`", "(template [|!] {a:1}.a)"),
        ("[1, , 2, ...a,]", "[1 _ 2 ...a]"),
        (
            "({a, 'b': 2, 3: 4, [c]: 5, d() {}, if: 6, ...e})",
            "{a:a b:2 [3]:4 [c]:5 d:(function () {}) if:6 ...e}",
        ),
        (
            "x = {get: 1, set, async: 2}",
            "(= x {get:1 set:set async:2})",
        ),
        (
            "x = {get a() {}, set [b](v) {}, get() {}}",
            "(= x {get a:(function () {}) set [b]:(function (v) {}) get:(function () {})})",
        ),
    ]);
    // Half a surrogate pair is a string like any other.
    let program = parse(r"'\uD800'").unwrap();
    let StmtKind::Expr(Expr::String(text)) = &program.body[0].kind else {
        panic!("a string");
    };
    assert_eq!(&text[..], [0xD800]);
}

#[test]
fn a_slash_divides_or_opens_a_regular_expression() {
    check(&[
        ("/a+/g.test(s)", "(call (regexp a+ g).test s)"),
        ("x = /=/", "(= x (regexp = ))"),
        (r"s.split(/[/\]]+\//)", r"(call s.split (regexp [/\]]+\/ ))"),
        ("a / b / c", "(Divide (Divide a b) c)"),
        ("a\n/b/g", "(Divide (Divide a b) g)"),
        ("(a) /2/ 1", "(Divide (Divide a 2) 1)"),
        ("{} /a/.source", "{}; (regexp a ).source"),
        ("f(/a/, x /= 2)", "(call f (regexp a ) (Divide= x 2))"),
        ("`${/}/.source}`", "(template [|] (regexp } ).source)"),
    ]);
}

#[test]
fn functions_and_arrows() {
    check(&[
        ("x => x + 1", "(=> (x) {return (Add x 1)})"),
        ("() => {}", "(=> () {})"),
        (
            "(a, b = 2, ...c) => ({a})",
            "(=> (a b=2 ...c) {return {a:a}})",
        ),
        (
            "f(a => b => c, d)",
            "(call f (=> (a) {return (=> (b) {return c})}) d)",
        ),
        ("(a)", "a"),
        ("(a, b).c", "(, a b).c"),
        ("(a) + 1", "(Add a 1)"),
        (
            "function f(a, b = a) { return }",
            "(functionf (a b=a) {return _})",
        ),
    ]);
}

#[test]
fn statements() {
    check(&[
        (
            "var a, b = 1; let c; const d = 2",
            "Var a=_ b=1; Let c=_; Const d=2",
        ),
        ("if (a) b; else if (c) d", "if a b else if c d else _"),
        (
            "for (var i = 0; i < n; i++) ;",
            "for Var i=0; (Less i n); (i ++) ;",
        ),
        ("for (;;) break", "for _; _; _ break"),
        ("for (const x of a) continue", "for Const x of a continue"),
        ("for (k in o) {}", "for k in o {}"),
        (
            "for (var x = ('a' in o); x;) ;",
            "for Var x=(In 'a' o); x; _ ;",
        ),
        (
            "while (a) do b(); while (c)",
            "while a do (call b ) while c",
        ),
        (
            "try { a } catch { b } finally { c }",
            "try {a} catch _ {b} finally {c}",
        ),
        ("try {} catch (e) { throw e }", "try {} catch e {throw e}"),
        (
            "switch (a) { case 1: case 2: b(); break; default: c }",
            "switch a 1: {} 2: {(call b ); break} _: {c}",
        ),
        ("debugger; ;", ";; ;"),
        (
            "a: b: for (;;) { continue a; break b }",
            "a: b: for _; _; _ {continue a; break b}",
        ),
        ("x: { if (y) break x; z }", "x: {if y break x else _; z}"),
        ("for (;;) break\nx", "for _; _; _ break; x"),
        ("<!-- old page\na()\n--> end", "(call a )"),
        ("a /* b */ // c\n", "a"),
    ]);
}

#[test]
fn semicolons_can_be_left_out() {
    check(&[
        ("a\nb", "a; b"),
        ("a = 1\n++b", "(= a 1); (++ b)"),
        ("a\n(b)", "(call a b)"),
        ("a\n[0]", "a.[0]"),
        ("function f() { return\n1 }", "(functionf () {return _; 1})"),
        ("{ a } b", "{a}; b"),
        ("do ; while (a) b", "do ; while a; b"),
        ("let x = 1\nlet y = 2", "Let x=1; Let y=2"),
        ("a\n/* over\ntwo lines */ b", "a; b"),
        ("a /*\n*/ b", "a; b"),
    ]);
}

#[test]
fn what_is_not_read_yet_says_so() {
    for source in [
        "class A { static {} }",
        "({ f() { return super.f() } })",
        "await fetch()",
        "async function f() { for await (x of y) {} }",
        "async function* f() {}",
        "async () => { const {a = await 1} = {} }",
        "async () => { class A extends (await B) {} }",
        "async () => { class A { [await k]() {} } }",
        "function* g() {}",
        "import(a, { with: {} })",
        "with (a) b",
        "1n",
        "new.target",
    ] {
        match parse(source) {
            Err(error) => assert!(error.unsupported, "{source:?}: {error}"),
            Ok(_) => panic!("{source:?} was read"),
        }
    }
}

#[test]
fn patterns_are_read() {
    for (source, tree) in [
        ("const {a} = b", "Const {a:a}=b"),
        ("let [a, , ...c] = b", "Let [a _ ...c]=b"),
        ("({a, b: c.d = 1} = e)", "(= {a:a b:c.d=1} e)"),
        ("({a = 1}) => a", "(=> ({a:a=1}) {return a})"),
        ("[[a] = [1]] = b", "(= [[a]=[1]] b)"),
        ("for (const [k, v] of m) ;", "for Const [k v] of m ;"),
    ] {
        assert_eq!(read(source), tree, "{source}");
    }
}

#[test]
fn classes_are_read() {
    for (source, tree) in [
        ("class A {}", "(classA [])"),
        (
            "class B extends a.b { x = 1; static y; get z() { return super.z } }",
            "(classB < a.b [field x {return 1}, static field y {return _}, get z {return super.z}])",
        ),
        (
            "x = class { static() {} get() {} static = 1; 'a b'() {} [k]() {} }",
            "(= x (class [static {}, get {}, field static {return 1}, a b {}, [k] {}]))",
        ),
    ] {
        assert_eq!(read(source), tree, "{source}");
    }
}

#[test]
fn mistakes_are_refused() {
    for source in [
        "a b",
        "1 = 2",
        "a + b = c",
        "++1",
        "a?.b = 1",
        "const a",
        "var if = 1",
        "return 1",
        "break",
        "switch (a) { case 1: continue }",
        "a: { continue a }",
        "a: for (;;) { break b }",
        "a: a: b",
        "a: function f() { for (;;) break a }",
        "throw\na",
        "-a ** 2",
        "(a, b,)",
        "()",
        "1 + (a) => a",
        "(a + 1) => 1",
        "x\n=> 1",
        "if (a)",
        "{",
        "'open",
        "'a\nb'",
        "`open",
        "/* open",
        "3in x",
        "/open",
        "/a\n/",
        "/[/",
        "/a/gg",
        "/a/q",
        "try {}",
        "for (var a, b of c) ;",
        "o = {if}",
        "o = {get a(b) {}}",
        "o = {set a() {}}",
        "o = {'a'}",
    ] {
        match parse(source) {
            Err(error) => assert!(!error.unsupported, "{source:?}: {error}"),
            Ok(_) => panic!("{source:?} was read"),
        }
    }
    let error = parse("a();\nlet b = ;").unwrap_err();
    assert_eq!((error.line, error.column), (2, 9));
    assert_eq!(error.to_string(), "2:9: unexpected `;`");
}

#[test]
fn hostile_scripts_are_refused_and_do_not_overflow() {
    let deep = [
        "(", "[", "{", "a=", "!", "- ", "new ", "a?", "a**", "a=>", "if(a)", "`${", "x={a:",
    ];
    for opener in deep {
        assert!(parse(&opener.repeat(100_000)).is_err(), "{opener}");
    }
    for link in ["+a", ".a", "()", "[0]", "||a"] {
        let long = format!("a{}", link.repeat(100_000));
        assert!(parse(&long).is_err(), "{link}");
    }
    // Chains inside chains add up, as their trees do.
    let mut stacked = "a".to_owned();
    for _ in 0..50 {
        stacked = format!("({stacked}{})", "+a".repeat(100));
    }
    assert!(parse(&stacked).is_err());
    // A caller with little stack to spare is as safe.
    std::thread::Builder::new()
        .stack_size(128 * 1024)
        .spawn(|| assert!(parse(&"[".repeat(100_000)).is_err()))
        .unwrap()
        .join()
        .unwrap();
    // What real scripts do stays within bounds.
    assert!(parse(&format!("a{}", "+a".repeat(1500))).is_ok());
    read(&"a.b(c).d(e);".repeat(5000));
    read(&format!("x = [{}]", "a.b.c.d,".repeat(5000)));
}
