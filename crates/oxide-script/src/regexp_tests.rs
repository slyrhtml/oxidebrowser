//! What regular expressions match, and what is done with them.

use crate::{Limit, Limits, Realm, ScriptError};

/// Runs each script in a realm of its own and compares what it came to, as
/// JSON so that holes and strings are plain to see.
fn check(cases: &[(&str, &str)]) {
    for (source, expected) in cases {
        let mut realm = Realm::new();
        let whole = format!("JSON.stringify({source})");
        match realm.run(&whole) {
            Ok(value) => assert_eq!(value.trim_matches('\''), *expected, "{source}"),
            Err(error) => panic!("{source}\n{error}"),
        }
    }
}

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
fn characters_classes_and_assertions() {
    check(&[
        (r"'xabcx'.match(/abc/).index", "1"),
        (r"/a.c/.test('a\nc')", "false"),
        (r"/a.c/s.test('a\nc')", "true"),
        (r"'a1 _-'.match(/\d/g)", r#"["1"]"#),
        (r"'a1 _-'.match(/\D/g)", r#"["a"," ","_","-"]"#),
        (r"'a1 _-'.match(/\w/g)", r#"["a","1","_"]"#),
        (r"'a1 _-'.match(/\W/g)", r#"[" ","-"]"#),
        (r"'a b'.match(/\s\S/)[0]", r#"" b""#),
        (r"'bead'.match(/[a-c]/g)", r#"["b","a"]"#),
        (r"'bead'.match(/[^a-c]/g)", r#"["e","d"]"#),
        (r"'a-]^'.match(/[\-\]^]/g)", r#"["-","]","^"]"#),
        (r"'a-z'.match(/[a-]/g)", r#"["a","-"]"#),
        (r"/[]/.test('a')", "false"),
        (r"/[^]/.test('\n')", "true"),
        (r"'one two'.match(/\bt\w+/)[0]", r#""two""#),
        (r"'one two'.match(/\Bo/g)", r#"["o"]"#),
        (r"/^b/.test('a\nb')", "false"),
        (r"/^b$/m.test('a\nb\nc')", "true"),
        (r"/A\x42\t\//.test('AB\t/')", "true"),
        (r"/\cJ/.test('\n')", "true"),
        (r"/\101\0/.test('A\0')", "true"),
    ]);
}

#[test]
fn repeats_alternatives_and_groups() {
    check(&[
        (r"'aaaa'.match(/a{2,3}/)[0]", r#""aaa""#),
        (r"'aaaa'.match(/a{2,3}?/)[0]", r#""aa""#),
        (r"'aaaa'.match(/a+?/)[0]", r#""a""#),
        (r"'aaab'.match(/a*?b/)[0]", r#""aaab""#),
        (r"'xxx'.match(/x{2}/g)", r#"["xx"]"#),
        (r"/a{,2}/.test('a{,2}')", "true"),
        (r"/x{/.test('x{')", "true"),
        (r"'ab'.match(/a|ab/)[0]", r#""a""#),
        (
            r"'abc'.match(/(a|ab)(c|bcd)(d*)/)",
            r#"["abc","ab","c",""]"#,
        ),
        (r"'aaaaab'.match(/(a*)*b/)", r#"["aaaaab","aaaaa"]"#),
        (r"'b'.match(/(a*)*/)", r#"["",null]"#),
        (r"'ab'.match(/(?:(a)|b)*/)", r#"["ab",null]"#),
        (r"'ababab'.match(/(?:ab){2}/)[0]", r#""abab""#),
        (r"'aaa'.match(/(a){0}a/)", r#"["a",null]"#),
        (r"'aaaa'.match(/(?:a|a)+?$/)[0]", r#""aaaa""#),
        (
            r"'zaacbbbcac'.match(/z((a+)?(b+)?(c))*/)",
            r#"["zaacbbbcac","ac","a",null,"c"]"#,
        ),
        (r"'foofoo bar'.match(/(\w+)\1/)[1]", r#""foo""#),
        (r"/(a)?\1b/.test('b')", "true"),
        (r"/(?<c>.)\k<c>/.exec('xyzz').groups.c", r#""z""#),
        (r"/\k/.test('k')", "true"),
        (r"/\2(a)(b)/.test('ab')", "true"),
    ]);
}

#[test]
fn lookarounds() {
    check(&[
        (r"'price: 42 USD'.match(/\d+(?= USD)/)[0]", r#""42""#),
        (r"'a1 a2'.match(/a(?!1)\d/)[0]", r#""a2""#),
        (r"'$12 34'.match(/(?<=\$)\d+/)[0]", r#""12""#),
        (r"'$12 34'.match(/(?<![$\d])\d+/)[0]", r#""34""#),
        (r"'1053'.match(/(?<=(\d+)(\d+))$/)", r#"["","1","053"]"#),
        (
            r"'baaabac'.match(/(?=(a+?))(\1ab)/)",
            r#"["aab","a","aab"]"#,
        ),
        (r"'baaabac'.match(/(?=(a+))a*b\1/)", r#"["aba","a"]"#),
        (r"'abc'.match(/(?!(x))abc/)", r#"["abc",null]"#),
        (r"'abab'.replace(/(?<=a)b/g, 'B')", r#""aBaB""#),
        (r"/(?<=(?<!x)a)b/.test('xab')", "false"),
    ]);
}

#[test]
fn flags_and_unicode() {
    check(&[
        (r"/abc/i.test('xABCx')", "true"),
        (r"/[a-z]+/i.exec('HeLLo')[0]", r#""HeLLo""#),
        (r"/[^a]/i.test('A')", "false"),
        (r"/é/i.test('É')", "true"),
        (r"/(a)\1/i.test('aA')", "true"),
        // Without `u` a pair is two characters, with it one.
        (r"'😀'.match(/./g).length", "2"),
        (r"'😀'.match(/./gu).length", "1"),
        (r"/^.$/u.test('😀')", "true"),
        (r"/\u{1F600}/u.test('😀')", "true"),
        (r"/[😀-😂]/u.test('😁')", "true"),
        (r"'😀a'.match(/.*?a/u)[0].length", "3"),
        (r"'x😀'.search(/\u{1F600}/u)", "1"),
        (
            r"[/a/dgimsuy.flags, /a/g.global, /a/.global]",
            r#"["dgimsuy",true,false]"#,
        ),
        (r"/a(b)?/d.exec('xab').indices", "[[1,3],[2,3]]"),
    ]);
}

#[test]
fn exec_test_and_last_index() {
    check(&[
        (r"/b(c)/.exec('abcd')", r#"["bc","c"]"#),
        (r"/z/.exec('abc')", "null"),
        (
            r"(() => { let r = /a/g, seen = []; let m;
              while ((m = r.exec('aaa'))) seen.push(m.index, r.lastIndex);
              return [...seen, r.lastIndex]; })()",
            "[0,1,1,2,2,3,0]",
        ),
        (
            r"(() => { let r = /a/y; r.lastIndex = 1;
              return [r.test('ba'), r.lastIndex, r.test('ba'), r.lastIndex]; })()",
            "[true,2,false,0]",
        ),
        (
            r"(() => { let r = /a/; r.lastIndex = 5; return [r.test('a'), r.lastIndex]; })()",
            "[true,5]",
        ),
        (
            r"(() => { let r = /x*/g; return 'ab'.match(r); })()",
            r#"["","",""]"#,
        ),
    ]);
}

#[test]
fn string_methods() {
    check(&[
        (r"'a1b2'.match(/\d/g)", r#"["1","2"]"#),
        (r"'abc'.match(/\d/g)", "null"),
        (r"'abc'.match('b').index", "1"),
        (
            r"[...'a1b2'.matchAll(/([a-z])(\d)/g)].map(m => m[2] + m[1])",
            r#"["1a","2b"]"#,
        ),
        (r"'abc'.search(/c/)", "2"),
        (r"'abc'.search('z')", "-1"),
        (r"'a, b,c'.split(/\s*,\s*/)", r#"["a","b","c"]"#),
        (r"'a1b2c'.split(/(\d)/)", r#"["a","1","b","2","c"]"#),
        (r"'abc'.split(/x*/)", r#"["a","b","c"]"#),
        (r"'abc'.split(/(?:)/)", r#"["a","b","c"]"#),
        (r"''.split(/x/)", r#"[""]"#),
        (r"''.split(/x*/)", "[]"),
        (r"'a1b1c'.split(/1/, 2)", r#"["a","b"]"#),
        (r"'aaa'.replace(/a/, 'b')", r#""baa""#),
        (r"'aaa'.replace(/a/g, 'b')", r#""bbb""#),
        (r"'aaa'.replaceAll(/a/g, 'b')", r#""bbb""#),
        (
            r"'john smith'.replace(/(\w+) (\w+)/, '$2, $1')",
            r#""smith, john""#,
        ),
        (
            r"'ab'.replace(/(a)/, '[$&|$1|$2|$$|$01]')",
            r#""[a|a|$2|$|a]b""#,
        ),
        (r"'abc'.replace(/b/, '$`$\'')", r#""aacc""#),
        (
            r"'2024-01'.replace(/(?<y>\d+)-(?<m>\d+)/, '$<m>/$<y>')",
            r#""01/2024""#,
        ),
        (r"'ab'.replace('b', '$1$<x>')", r#""a$1$<x>""#),
        (
            r"'ab-cd'.replace(/-(\w)/g, (m, c, at) => c.toUpperCase() + at)",
            r#""abC2d""#,
        ),
        (r"'abc'.replace(/x*/g, '-')", r#""-a-b-c-""#),
        (r"'a.b'.replace(/\./g, '\\.')", r#""a\\\\.b""#),
    ]);
}

#[test]
fn the_constructor_and_the_object() {
    check(&[
        (r"new RegExp('a+', 'g').source", r#""a+""#),
        (r"RegExp('a/b').test('a/b')", "true"),
        (r"String(new RegExp('a/b\n'))", r#""/a\\\\/b\\\\n/""#),
        (r"String(new RegExp(''))", r#""/(?:)/""#),
        (r"new RegExp(/a/g).flags", r#""g""#),
        (r"new RegExp(/a/g, 'i').flags", r#""i""#),
        (
            r"(() => { let r = /a/; return [RegExp(r) === r, new RegExp(r) === r]; })()",
            "[true,false]",
        ),
        (
            r"Object.prototype.toString.call(/a/)",
            r#""[object RegExp]""#,
        ),
        (r"RegExp.prototype.source", r#""(?:)""#),
        (r"/a/ instanceof RegExp", "true"),
        (r"typeof /a/", r#""object""#),
        (
            r"(() => { let n = 0; for (let i = 0; i < 2000; i++) n += /a/.test('a'); return n; })()",
            "2000",
        ),
    ]);
}

#[test]
fn bad_patterns_and_misuse_throw() {
    throws(&[
        (
            "/(/.test('')",
            "SyntaxError: invalid regular expression: unterminated group",
        ),
        (
            "new RegExp(')')",
            "SyntaxError: invalid regular expression: unmatched `)`",
        ),
        (
            "new RegExp('*')",
            "SyntaxError: invalid regular expression: nothing to repeat",
        ),
        (
            "new RegExp('[b-a]')",
            "SyntaxError: invalid regular expression: a range out of order in a class",
        ),
        (
            "new RegExp('a', 'gg')",
            "SyntaxError: invalid regular expression: a flag is given twice",
        ),
        (
            "/\\p{L}/u.test('a')",
            "SyntaxError: invalid regular expression: `\\p` is not supported yet",
        ),
        (
            "'a'.replaceAll(/a/, '')",
            "TypeError: replaceAll needs the `g` flag",
        ),
        (
            "'a'.matchAll(/a/)",
            "TypeError: matchAll needs the `g` flag",
        ),
        (
            "'a'.includes(/a/)",
            "TypeError: a regular expression cannot be looked for here",
        ),
        (
            "RegExp.prototype.exec.call({}, 'a')",
            "TypeError: this is not a regular expression",
        ),
    ]);
}

#[test]
fn patterns_cannot_run_away() {
    // Deep nesting is refused rather than recursed into.
    let deep = format!("new RegExp('{}{}')", "(?:".repeat(5000), ")".repeat(5000));
    throws(&[(
        &deep,
        "SyntaxError: invalid regular expression: groups are nested too deeply",
    )]);
    // Exponential backtracking is stopped by the script's own limit.
    let limits = Limits {
        steps: 100_000,
        ..Limits::default()
    };
    let ran = Realm::with_limits(limits).run("/(a+)+b/.test('a'.repeat(40))");
    assert!(
        matches!(
            ran,
            Err(ScriptError::Stopped {
                limit: Limit::Steps,
                ..
            })
        ),
        "{ran:?}"
    );
    // A long run of one character is followed without remembering each.
    check(&[(r"/^.*x/.test('a'.repeat(3000000) + 'x')", "true")]);
    // Where each round must be remembered, there is an end to it.
    throws(&[(
        "/(?:a|b)*x/.test('a'.repeat(3000000))",
        "RangeError: a regular expression backtracked too far",
    )]);
}
