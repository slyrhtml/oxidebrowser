//! Damaged and nonsense scripts must be refused, not panic.

use oxide_fuzz::{Random, run};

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
