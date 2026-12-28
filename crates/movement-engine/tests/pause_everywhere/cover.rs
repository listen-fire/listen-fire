//! What the running programs cover: for each kind of statement, of what a
//! statement binds and of expression the parser knows, how many running
//! programs execute one, and how many pause points sit inside it or directly
//! before it. Worked out from the parsed program and the trace, with no
//! counter in the engine: a trace `statement` entry carries the place the
//! statement starts at, which names the statement in the parse; a pause
//! point is an address, whose statement is the address up to its last
//! statement step.
//!
//! A statement counts for every kind in it, nested statements left to their
//! own entries. An expression in an arm that did not run counts as executed
//! when its statement did; the table says so.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value as Json;

use crate::pause::Run;

/// Every kind of statement, as `crates/movement-parser/src/ast.rs` lists them (checked by a test).
pub const STATEMENTS: &[&str] = &[
    "import", "assign", "shape", "type", "movement", "listen", "write", "match", "call", "fire", "block", "link", "unlink", "delete", "refresh", "if", "await", "combinator",
    "collection", "return", "error",
];

/// Every kind of right-hand side, as `ast.rs`'s `RValue` lists them (checked by a test).
pub const VALUES: &[&str] = &[
    "Construct", "Call", "Write", "Match", "Link", "Extract", "ExtractCall", "Block", "Await", "Combinator", "Collection", "Members", "InlineBlock", "Callback", "Closure", "Node", "Lazy", "Expr",
];

/// Every kind of expression, as `crates/movement-parser/src/tree.rs`'s `MExpr` lists them (checked by a test).
pub const EXPRESSIONS: &[&str] = &[
    "literal", "string", "name", "special", "paren", "list", "map", "member", "index", "call", "path", "unary", "binary", "exists", "within", "where", "is", "if", "type", "closure", "node", "graph",
    "declaration", "mapped", "lazy",
];

#[derive(Default)]
pub struct Coverage {
    /// Each kind (`statement if`, `value Call`, `expression binary &&`) to the programs that execute one.
    programs: BTreeMap<String, BTreeSet<usize>>,
    /// Pause points directly before a statement with the kind in it.
    before: BTreeMap<String, usize>,
    /// Pause points before a call a statement with the kind in it makes.
    inside: BTreeMap<String, usize>,
    /// Statements and pause points that name no statement of the root file's parse.
    pub unmapped_statements: usize,
    pub unmapped_points: usize,
    pub programs_counted: usize,
}

fn start_of(object: &Json) -> Option<(u64, u64)> {
    Some((object["span"]["start"]["line"].as_u64()?, object["span"]["start"]["col"].as_u64()?))
}

fn is_statement(value: &Json) -> bool {
    value["kind"].as_str().is_some_and(|kind| STATEMENTS.contains(&kind)) && start_of(value).is_some()
}

/// The kinds in a statement, its nested statements left out.
fn kinds_of(statement: &Json) -> BTreeSet<String> {
    let mut kinds = BTreeSet::new();
    kinds.insert(format!("statement {}", statement["kind"].as_str().unwrap_or_default()));
    fn walk(value: &Json, kinds: &mut BTreeSet<String>, top: bool) {
        match value {
            Json::Object(object) => {
                if !top && is_statement(value) {
                    return;
                }
                if let Some(tree) = object.get("tree") {
                    expression(tree, kinds);
                }
                if let Some(kind) = object.get("kind").and_then(Json::as_str).filter(|k| VALUES.contains(k)) {
                    kinds.insert(format!("value {kind}"));
                }
                for (key, child) in object {
                    if key != "tree" {
                        walk(child, kinds, false);
                    }
                }
            }
            Json::Array(items) => items.iter().for_each(|item| walk(item, kinds, false)),
            _ => {}
        }
    }
    fn expression(tree: &Json, kinds: &mut BTreeSet<String>) {
        match tree {
            Json::Object(object) => {
                if let Some(kind) = object.get("kind").and_then(Json::as_str).filter(|k| EXPRESSIONS.contains(k)) {
                    match (kind, object.get("op").and_then(Json::as_str)) {
                        ("binary" | "unary", Some(op)) => kinds.insert(format!("expression {kind} {op}")),
                        _ => kinds.insert(format!("expression {kind}")),
                    };
                }
                object.values().for_each(|child| expression(child, kinds));
            }
            Json::Array(items) => items.iter().for_each(|item| expression(item, kinds)),
            _ => {}
        }
    }
    walk(statement, &mut kinds, true);
    kinds
}

/// Each statement of the parse by where it starts, with the kinds in it.
fn index(program: &Json) -> BTreeMap<(u64, u64), BTreeSet<String>> {
    fn visit(value: &Json, out: &mut BTreeMap<(u64, u64), BTreeSet<String>>) {
        match value {
            Json::Object(object) => {
                if is_statement(value) {
                    if let Some(at) = start_of(value) {
                        out.entry(at).or_insert_with(|| kinds_of(value));
                    }
                }
                object.values().for_each(|child| visit(child, out));
            }
            Json::Array(items) => items.iter().for_each(|item| visit(item, out)),
            _ => {}
        }
    }
    let mut out = BTreeMap::new();
    visit(program, &mut out);
    out
}

/// The statement an address names, with a call step (`c k`) dropped from its end.
fn statement_of(address: &str) -> (&str, bool) {
    match address.rsplit_once('.') {
        Some((head, last)) if last.starts_with('c') && last[1..].chars().all(|c| c.is_ascii_digit()) => (head, true),
        _ => (address, false),
    }
}

impl Coverage {
    pub fn add(&mut self, n: usize, source: &str, straight: &Run, everywhere: &Run) {
        let Ok(program) = movement_parser::parse_program_eager(source) else { return };
        let places = &straight.points.places;
        if places.is_empty() {
            return;
        }
        self.programs_counted += 1;
        let by_place = index(&program);
        for at in places.values() {
            match by_place.get(at) {
                Some(kinds) => kinds.iter().for_each(|kind| {
                    self.programs.entry(kind.clone()).or_default().insert(n);
                }),
                None => self.unmapped_statements += 1,
            }
        }
        for address in everywhere.segments.iter().flat_map(|s| &s.spent) {
            let (statement, is_call) = statement_of(address);
            let Some(kinds) = places.get(statement).and_then(|at| by_place.get(at)) else {
                self.unmapped_points += 1;
                continue;
            };
            let into = if is_call { &mut self.inside } else { &mut self.before };
            for kind in kinds {
                *into.entry(kind.clone()).or_default() += 1;
            }
        }
    }

    /// The table: every kind the parser knows, in the parser's order, then
    /// the operators that were met.
    pub fn table(&self) -> Json {
        let mut rows = Vec::new();
        let mut row = |label: String| {
            rows.push(serde_json::json!({
                "kind": label,
                "programs": self.programs.get(&label).map_or(0, BTreeSet::len),
                "pointsBefore": self.before.get(&label).copied().unwrap_or(0),
                "pointsInside": self.inside.get(&label).copied().unwrap_or(0),
            }));
        };
        for kind in STATEMENTS {
            row(format!("statement {kind}"));
        }
        for kind in VALUES {
            row(format!("value {kind}"));
        }
        for kind in EXPRESSIONS {
            row(format!("expression {kind}"));
        }
        let known: BTreeSet<String> = STATEMENTS.iter().map(|k| format!("statement {k}")).chain(VALUES.iter().map(|k| format!("value {k}"))).chain(EXPRESSIONS.iter().map(|k| format!("expression {k}"))).collect();
        let met: BTreeSet<&String> = self.programs.keys().chain(self.before.keys()).chain(self.inside.keys()).filter(|k| !known.contains(*k)).collect();
        for label in met {
            row(label.clone());
        }
        serde_json::json!({
            "programsCounted": self.programs_counted, "unmappedStatements": self.unmapped_statements, "unmappedPoints": self.unmapped_points, "rows": rows,
        })
    }
}

/// The lists above are the parser's: its `statements!` kinds, its `RValue`
/// variants and its `MExpr` variants.
#[test]
fn the_kinds_are_the_parsers() {
    let ast = include_str!("../../../movement-parser/src/ast.rs");
    let tree = include_str!("../../../movement-parser/src/tree.rs");
    let block = |text: &str, head: &str| -> Vec<String> {
        let start = text.find(head).unwrap_or_else(|| panic!("{head} is in the parser"));
        let rest = &text[start + head.len()..];
        rest.split("\n}\n").next().unwrap_or_default().lines().map(str::to_string).collect()
    };
    let statements: Vec<String> = block(ast, "statements! {\n").iter().filter_map(|l| l.split('"').nth(1).map(str::to_string)).collect();
    assert_eq!(statements, STATEMENTS);
    let variants = |lines: Vec<String>| -> Vec<String> {
        lines.into_iter().filter(|l| l.starts_with("    ") && !l.starts_with("     ") && l.trim_start().chars().next().is_some_and(char::is_uppercase)).map(|l| l.trim().split(|c: char| !c.is_alphanumeric()).next().unwrap_or_default().to_string()).collect()
    };
    assert_eq!(variants(block(ast, "pub enum RValue {\n")), VALUES);
    let lowered: Vec<String> = variants(block(tree, "pub enum MExpr {\n")).iter().map(|v| v.to_lowercase()).collect();
    assert_eq!(lowered, EXPRESSIONS);
}
