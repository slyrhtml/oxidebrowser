//! Regular expressions against nonsense patterns, and against a plain matcher
//! written here that tries every way.

use std::collections::BTreeSet;

use oxide_fuzz::{Random, run};
use oxide_script::{Limits, Realm};

const PARTS: &[&str] = &[
    "a",
    "b",
    ".",
    "|",
    "(",
    ")",
    "(?:",
    "(?=",
    "(?!",
    "(?<=",
    "(?<!",
    "(?<n>",
    "\\k<n>",
    "[",
    "]",
    "[^",
    "-",
    "^",
    "$",
    "\\b",
    "\\B",
    "\\1",
    "\\2",
    "\\d",
    "\\w",
    "\\s",
    "\\",
    "\\u",
    "\\u{",
    "\\x4",
    "\\c",
    "\\0",
    "*",
    "+",
    "?",
    "{",
    "}",
    "{2}",
    "{1,3}",
    "{0,}",
    "{9999999}",
    ",",
    ":",
    "<",
    "=",
    "/",
    "é",
    "😀",
    "\n",
];

/// The text as a string literal, whatever it holds.
fn quoted(text: &str) -> String {
    let units: String = text
        .encode_utf16()
        .map(|unit| format!("\\u{unit:04x}"))
        .collect();
    format!("'{units}'")
}

fn realm() -> Realm {
    Realm::with_limits(Limits {
        steps: 200_000,
        ..Limits::default()
    })
}

#[test]
fn nonsense_patterns_are_refused_or_run() {
    run("nonsense patterns", 500, |random: &mut Random| {
        let mut build = |most: usize| -> String {
            (0..random.below(most))
                .map(|_| *random.pick(PARTS))
                .collect()
        };
        let (pattern, input) = (build(24), build(24));
        let flags: String = "gimsuy".chars().filter(|_| random.chance(3)).collect();
        let script = format!(
            "const r = new RegExp({}, '{flags}'), s = {};
             r.exec(s); r.test(s); s.split(r); s.search(r); s.replace(r, '$1$<n>$&');
             s.match(r); String(r)",
            quoted(&pattern),
            quoted(&input),
        );
        // It may throw or be stopped; it must not panic.
        let _ = realm().run(&script);
    });
}

/// A small pattern that both matchers understand.
enum Node {
    Char(char),
    Any,
    Concat(Box<Node>, Box<Node>),
    Either(Box<Node>, Box<Node>),
    Group(Box<Node>),
    Repeat(Box<Node>, usize, Option<usize>, bool),
}

fn grow(random: &mut Random, depth: usize) -> Node {
    let kind = if depth == 0 {
        random.below(3)
    } else {
        random.below(8)
    };
    let under = |random: &mut Random| Box::new(grow(random, depth - 1));
    match kind {
        0 => Node::Char('a'),
        1 => Node::Char('b'),
        2 => Node::Any,
        3 => Node::Concat(under(random), under(random)),
        4 => Node::Either(under(random), under(random)),
        5 => Node::Group(under(random)),
        _ => {
            let min = random.below(3);
            let max = (!random.chance(2)).then(|| min + random.below(3));
            Node::Repeat(under(random), min, max, random.chance(2))
        }
    }
}

fn written(node: &Node) -> String {
    match node {
        Node::Char(c) => c.to_string(),
        Node::Any => ".".to_owned(),
        Node::Concat(a, b) => format!("{}{}", written(a), written(b)),
        Node::Either(a, b) => format!("(?:{}|{})", written(a), written(b)),
        Node::Group(a) => format!("({})", written(a)),
        Node::Repeat(a, min, max, lazy) => {
            let max = max.map_or_else(String::new, |max| max.to_string());
            let lazy = if *lazy { "?" } else { "" };
            format!("(?:{}){{{min},{max}}}{lazy}", written(a))
        }
    }
}

/// Every place a match starting at `from` can end.
fn ends(node: &Node, input: &[u8], from: usize) -> BTreeSet<usize> {
    let after = |node: &Node, starts: &BTreeSet<usize>| -> BTreeSet<usize> {
        starts
            .iter()
            .flat_map(|&at| ends(node, input, at))
            .collect()
    };
    match node {
        Node::Char(c) => (input.get(from) == Some(&(*c as u8)))
            .then_some(from + 1)
            .into_iter()
            .collect(),
        Node::Any => (from < input.len())
            .then_some(from + 1)
            .into_iter()
            .collect(),
        Node::Concat(a, b) => after(b, &ends(a, input, from)),
        Node::Either(a, b) => &ends(a, input, from) | &ends(b, input, from),
        Node::Group(a) => ends(a, input, from),
        Node::Repeat(a, min, max, _) => {
            let mut at = BTreeSet::from([from]);
            for _ in 0..*min {
                at = after(a, &at);
            }
            let mut all = at.clone();
            // Beyond what is required, rounds add nothing once no place is new.
            let more = max.map_or(input.len() + 1, |max| max - min);
            for _ in 0..more {
                at = after(a, &at);
                all.extend(&at);
            }
            all
        }
    }
}

#[test]
fn matching_agrees_with_trying_every_way() {
    run(
        "patterns against a plain matcher",
        500,
        |random: &mut Random| {
            let node = grow(random, 4);
            let pattern = written(&node);
            let input: String = (0..random.below(7))
                .map(|_| *random.pick(&['a', 'b']))
                .collect();
            let reached = ends(&node, input.as_bytes(), 0);
            // Whole matches, and whether one starts at the beginning at all.
            let script =
                format!("[/^(?:{pattern})$/.test('{input}'), /{pattern}/y.test('{input}')].join()");
            let expected = format!(
                "'{},{}'",
                reached.contains(&input.len()),
                !reached.is_empty()
            );
            let mut realm = Realm::new();
            match realm.run(&script) {
                Ok(found) => assert_eq!(found, expected, "/{pattern}/ on {input:?}"),
                // Some nest repeats in ways that take for ever.
                Err(error) => assert!(
                    matches!(error, oxide_script::ScriptError::Stopped { .. }),
                    "/{pattern}/: {error}"
                ),
            }
        },
    );
}
