//! The reference, the README and the guide given to models are written by
//! hand. These tests run what they say, in the manner of Python's doctest,
//! so that none of them can drift from the compiler unnoticed.

use std::collections::BTreeSet;
use trailql::{Options, Schema, compile_with, format};

const README: &str = include_str!("../README.md");
const LANGUAGE: &str = include_str!("../docs/language.md");
const LEXER: &str = include_str!("../src/lexer.rs");
const SOURCES: &[&str] = &[
    include_str!("../src/lexer.rs"),
    include_str!("../src/parser.rs"),
    include_str!("../src/check.rs"),
    include_str!("../src/cypher.rs"),
    include_str!("../src/lib.rs"),
    include_str!("../src/schema.rs"),
];

/// Every fenced block: its language tag and its text, in order.
fn blocks(doc: &str) -> Vec<(&str, String)> {
    let mut out = Vec::new();
    let mut open: Option<(&str, String)> = None;
    for line in doc.lines() {
        match (&mut open, line.strip_prefix("```")) {
            (None, Some(tag)) => open = Some((tag.trim(), String::new())),
            (Some(_), Some(_)) => out.extend(open.take()),
            (Some((_, text)), None) => {
                text.push_str(line);
                text.push('\n');
            }
            (None, None) => {}
        }
    }
    out
}

/// Every `E123` in a text.
fn codes(text: &str) -> BTreeSet<String> {
    let bytes = text.as_bytes();
    (0..bytes.len().saturating_sub(3))
        .filter(|&i| {
            bytes[i] == b'E'
                && bytes[i + 1..i + 4].iter().all(u8::is_ascii_digit)
                && !bytes.get(i + 4).is_some_and(u8::is_ascii_alphanumeric)
                && (i == 0 || !bytes[i - 1].is_ascii_alphanumeric())
        })
        .map(|i| text[i..i + 4].to_string())
        .collect()
}

#[test]
fn every_trail_block_in_the_docs_parses() {
    let mut seen = 0;
    for (name, doc) in [("README.md", README), ("docs/language.md", LANGUAGE)] {
        for (tag, text) in blocks(doc) {
            if tag == "trail" {
                seen += 1;
                if let Err(errs) = format(&text) {
                    panic!("{name}: this block is not Trail: {errs:?}\n{text}");
                }
            }
        }
    }
    assert!(
        seen >= 14,
        "only {seen} blocks found: has the tagging changed?"
    );
}

#[test]
fn a_trail_block_followed_by_cypher_compiles_to_it() {
    let schema = Schema::from_json(include_str!("../examples/movies.schema.json")).unwrap();
    let mut seen = 0;
    for (name, doc) in [("README.md", README), ("docs/language.md", LANGUAGE)] {
        let all = blocks(doc);
        for pair in all.windows(2) {
            if let [("trail", trail), ("cypher", cypher)] = pair {
                seen += 1;
                let got = compile_with(trail, Some(&schema), Options::ALL)
                    .unwrap_or_else(|errs| panic!("{name}: {errs:?}\n{trail}"));
                assert_eq!(got.trim(), cypher.trim(), "{name}:\n{trail}");
            }
        }
    }
    assert!(seen >= 1);
}

#[test]
fn the_error_table_lists_the_codes_the_compiler_gives() {
    let table: BTreeSet<String> = LANGUAGE
        .lines()
        .filter(|line| line.starts_with("| `E"))
        .flat_map(|line| codes(line.split('|').nth(1).unwrap_or("")))
        .collect();
    let given: BTreeSet<String> = SOURCES
        .iter()
        .flat_map(|src| src.lines())
        .filter(|line| !line.trim_start().starts_with("//"))
        .flat_map(|line| {
            line.split('"')
                .skip(1)
                .step_by(2)
                .flat_map(codes)
                .collect::<Vec<_>>()
        })
        .collect();
    let undocumented: Vec<_> = given.difference(&table).collect();
    let unused: Vec<_> = table.difference(&given).collect();
    assert!(
        undocumented.is_empty(),
        "not in docs/language.md: {undocumented:?}"
    );
    assert!(unused.is_empty(), "documented but never given: {unused:?}");
}

#[test]
fn the_reserved_words_are_the_ones_listed() {
    let table = LEXER
        .split("pub const KEYWORDS")
        .nth(1)
        .and_then(|rest| rest.split("];").next())
        .expect("the keyword table");
    let reserved: BTreeSet<&str> = table
        .lines()
        .filter_map(|line| line.trim().strip_prefix("(\""))
        .filter_map(|rest| rest.split('"').next())
        .collect();
    let section = LANGUAGE
        .split("Reserved words: `")
        .nth(1)
        .and_then(|rest| rest.split("Not reserved").next())
        .expect("the list of reserved words");
    let listed: BTreeSet<&str> = section
        .split('`')
        .step_by(2)
        .flat_map(str::split_whitespace)
        .collect();
    assert_eq!(listed, reserved);
}

/// The part of a guide line that is Trail: up to the gap before its gloss.
fn form(line: &str) -> Option<&str> {
    let body = line.strip_prefix("  ")?;
    if body.starts_with(' ') || body.starts_with('-') || body.starts_with('#') {
        return None;
    }
    let code = body.split("  ").next()?.trim_end();
    let first = code.split([' ', '(']).next()?;
    let clause = [
        "from", "join", "left", "where", "select", "having", "order", "limit", "offset", "each",
        "shortest", "all", "repeat", "sub", "create", "link", "merge", "set", "remove", "delete",
        "detach", "foreach", "call", "load", "drop", "show", "union",
    ];
    // `...` marks a place to fill in, not something to write.
    (clause.contains(&first) && !code.contains("...")).then_some(code)
}

#[test]
fn every_form_the_guide_teaches_parses_and_is_the_standard_spelling() {
    let guide = trailql::prompt::render(None, Options::ALL);
    let mut seen = 0;
    let mut wrong = Vec::new();
    let mut open = String::new();
    for line in guide.lines() {
        // Inside a bracket every line belongs to the form.
        let inner = line
            .trim_start()
            .split("  ")
            .next()
            .unwrap_or("")
            .trim_end();
        let code = match form(line) {
            Some(code) => code,
            None if !open.is_empty() && !inner.is_empty() => inner,
            None => continue,
        };
        // A form that opens a bracket runs on to the line that closes it.
        let whole = if open.is_empty() {
            code.to_string()
        } else {
            format!("{open}\n{code}")
        };
        let depth = whole.matches('(').count() as i32 - whole.matches(')').count() as i32;
        if depth > 0 {
            open = whole;
            continue;
        }
        open.clear();
        seen += 1;
        // A clause on its own, or one that needs something before it.
        let tries = [
            whole.clone(),
            format!("from a: A\n{whole}"),
            format!("merge a: A\n{whole}"),
        ];
        let Some((src, printed)) = tries.iter().find_map(|src| Some((src, format(src).ok()?)))
        else {
            wrong.push(format!("does not parse: {whole}"));
            continue;
        };
        // `fmt` leaves the taught spelling alone.
        let flat = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
        if flat(&printed) != flat(src) {
            wrong.push(format!(
                "`trail fmt` rewrites: {whole}\n    to: {}",
                flat(&printed)
            ));
        }
    }
    assert!(
        wrong.is_empty(),
        "in the guide (two spaces part a form from its gloss):\n{}",
        wrong.join("\n")
    );
    assert!(
        seen >= 40,
        "only {seen} forms found: has the guide's layout changed?"
    );
}

#[test]
fn the_guide_and_the_reference_name_the_same_clauses() {
    let guide = trailql::prompt::render(None, Options::ALL);
    for word in [
        "from",
        "join",
        "left join",
        "where",
        "select",
        "having",
        "order by",
        "limit",
        "offset",
        "each",
        "shortest join",
        "repeat",
        "sub (",
        "union",
        "create",
        "link",
        "merge",
        "set",
        "remove",
        "delete",
        "foreach",
        "call",
        "load csv",
        "yield *",
        "for x in xs",
    ] {
        assert!(guide.contains(word), "the guide does not mention `{word}`");
        assert!(
            LANGUAGE.contains(word),
            "docs/language.md does not mention `{word}`"
        );
    }
}
