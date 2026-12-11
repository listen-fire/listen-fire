//! `fire` is reserved from 0.17 (plans/0.17-2026-11-24/DECISIONS.md, "`fire`
//! becomes a reserved word"): no name a program introduces is called `fire`,
//! nor by another word that starts a statement. `run` starts none: it is
//! the name a manual listen's function takes its invocation by. Each refusal
//! says to rename by hand and carries no fix. The word stays legal wherever
//! it is no name: a field, a key, a named argument, an edge, a string, a
//! statement.
//!
//! Two places refuse, between them every name: the expression grammar, where
//! every hop's alias is read (movement_parser::expr), and the checker's
//! declaration of every other name (`declare_authored`). An assignment of a
//! statement word other than `fire` is refused by the statement parser.

use movement_checker::{CheckOptions, Diagnostic, check_source};
use movement_parser::catalog::types::CatalogSnapshot;

const CODE: &str = "MOV_V5_HIDES_BUILTIN";

const CATALOG: &str = r#"{"adapters":{
  "chat":{"canFire":false,"constructionArgs":[],"schemas":{"":{"positions":{
    "Channel":{"properties":{"Name":"text"},
      "edges":{"Messages":{"target":"Message","listenable":true,"identity":"Id","delivery":"connection","carries":["Channels"],
        "capability":{"filter":"native","supportsLimit":false}}},
      "propertyCapabilities":{"Name":{"filterOperators":["eq"]}}},
    "Message":{"properties":{"Id":"text","Topic":"text","Text":"text"},"edges":{}}},
    "collections":{"Channels":{"target":"Channel","capability":{"filter":"native","supportsLimit":false}}},
    "writableRoots":{}}}},
  "crm":{"canFire":false,"constructionArgs":[],"schemas":{"":{"positions":{
    "Person":{"properties":{"Email":"text","fire":"text"},"edges":{"fire":{"target":"Person"}}}},
    "collections":{"People":{"target":"Person"}},"writableRoots":{}}}},
  "mail":{"canFire":false,"constructionArgs":[],"schemas":{"":{"positions":{
    "Message":{"properties":{"To":"text","From":"text","Sent":"text"},"edges":{
      "Replies":{"target":"Message","listenable":true,"sequenced":"chronological","identity":"Sent"}}}},
    "collections":{"Messages":{"target":"Message"}},
    "writableRoots":{"Message":{"fields":{"To":"text"},"resultShape":{"externalId":"text"}}}}}}
},"credentials":{},"plugins":{
  "fire":{"args":["text"],"priced":false,"requiredArgs":["text"],"argTypes":{"text":"text"},"effects":{},"output":{"kind":"value","type":"text"}}},
"files":{"lib/a":{"source":"export function helper(t: <text>) {\n  return 1\n}"}}}"#;

/// Two lines, so the source after it starts on line 3.
const PRELUDE: &str = "import { chat as chat_module, crm as crm_module, mail as mail_module } from adapters
chat = connect chat_module; crm = connect crm_module; mail = connect mail_module
";

fn options() -> CheckOptions<'static> {
    CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones }
}

/// The check of `source` after the prelude; a source the parser refuses is
/// one diagnostic, `MOV_PARSE`.
fn check(source: &str) -> Vec<Diagnostic> {
    let source = format!("{PRELUDE}{source}");
    let catalog = CatalogSnapshot::load(CATALOG).unwrap();
    match check_source(&source, &catalog, options()) {
        Ok(found) => found,
        Err(refused) => vec![Diagnostic::error("MOV_PARSE", refused.message, movement_parser::ast::Span { start: refused.loc, end: refused.loc })],
    }
}

fn errors(found: &[Diagnostic]) -> Vec<String> {
    found.iter().filter(|d| d.is_error()).map(|d| format!("{} {}", d.code, d.message)).collect()
}

/// Every form that introduces a name, with `@` where the name goes. Each
/// checks clean when the name is `fired`.
const FORMS: [(&str, &str); 22] = [
    ("a binding", "function go(t: <text>) {\n  @ = t\n  return @\n}"),
    ("a backticked binding", "function go(t: <text>) {\n  `@` = t\n  return `@`\n}"),
    ("an extraction's binding", "node Summary {\n  summary: <text> \"what it says\"\n}\nfunction go(t: <text>) {\n  @ = extractOne([t], Summary)\n  return @\n}"),
    ("a closure bound to the name", "function go(t: <text>) {\n  @ = (x: <text>) => x\n  return @(t)\n}"),
    ("a function", "function @(t: <text>) {\n  return 1\n}"),
    ("a function's parameter", "function go(@: <text>) {\n  return @\n}"),
    ("a closure's typed parameter", "function go(t: <text>) {\n  f = (@: <text>) => @\n  return f(t)\n}"),
    ("a closure's parameter", "function go(ts: <text[]>) {\n  return map(ts, (@) => @)\n}"),
    ("a node", "node @ {\n  amount: <number>\n}"),
    ("a type", "type @ = <\"a\" | \"b\">"),
    ("a file import's local name", "import { helper as @ } from \"lib/a\"\nfunction go(t: <text>) {\n  return @(t)\n}"),
    ("a catalog import's local name", "import { crm as @ } from adapters\nfunction go(t: <text>) {\n  return 1\n}"),
    ("a hop's alias in an expression", "function go(t: <text>) {\n  return count(crm-[@:People WHERE @.Email == t]->)\n}"),
    ("a hop's alias in a condition", "function go(t: <text>) {\n  if (exists(crm-[@:People WHERE @.Email == t]->)) {\n    return 1\n  }\n  return 0\n}"),
    ("a walk block's alias", "function go(t: <text>) {\n  crm-[@:People WHERE @.Email == t]-> {\n    x = @.Email\n  }\n}"),
    ("a walk mapping's alias", "function go(t: <text>) {\n  g = node { ps: crm-[@:People]-> node { label: @.Email } }\n  return g\n}"),
    ("a node literal's walk entry's alias", "function go(t: <text>) {\n  g = node { ps: crm-[@:People WHERE @.Email == t]-> }\n  return g\n}"),
    ("an await head's alias", "function go(t: <text>) {\n  m = write mail-[:Messages]-> { To: t }\n  r = await m-[@:Replies WHERE @.From == t]->\n  return r.From\n}"),
    ("a write target's alias", "function go(t: <text>) {\n  write mail-[@:Messages]-> { To: t }\n}"),
    ("a listen path's alias", "listen to chat-[@:Channels WHERE @.Name == \"deals\"]->-[m:Messages]-> fire Lunch {\n  return m.Text\n}"),
    ("an inline listen's binder", "listen to chat-[:Channels]->-[@:Messages]-> fire Lunch {\n  return @.Text\n}"),
    ("a listen's alias, firing a function", "listen to chat-[@:Channels WHERE @.Name == \"deals\"]->-[m:Messages]-> fire Lunch\nfunction Lunch(m: <chat-[:Message]->>) {\n  return m.Text\n}"),
];

#[test]
fn every_form_reads_clean_with_a_name_that_is_no_word() {
    for (form, source) in FORMS {
        let found = check(&source.replace('@', "fired"));
        assert_eq!(errors(&found), Vec::<String>::new(), "{form}");
    }
}

/// `fire`, and `edge` for every other statement word, is refused in each
/// form, once, by the same message, which says to rename by hand; none
/// carries a fix.
#[test]
fn no_form_introduces_a_name_that_starts_a_statement() {
    for word in ["fire", "edge"] {
        let opening = if word == "fire" {
            "'fire' starts a new run, so it can't be a name: call the value something else, such as `fired`, here and where it is read."
        } else {
            "'edge' starts a statement, so it can't be a name: call the value something else, such as `theEdge`, here and where it is read."
        };
        let not_refused_once: Vec<&str> = FORMS
            .iter()
            .filter(|(form, source)| {
                let found = check(&source.replace('@', word));
                let refused: Vec<&Diagnostic> = found.iter().filter(|d| d.code == CODE || d.code == "MOV_PARSE").collect();
                for d in &refused {
                    assert!(d.message.starts_with(opening), "{word} as {form}: {}", d.message);
                    assert!(d.fix.is_none(), "{word} as {form}: {d:#?}");
                }
                refused.len() != 1
            })
            .map(|(form, _)| *form)
            .collect();
        assert_eq!(not_refused_once, Vec::<&str>::new(), "{word}");
    }
}

/// `run` starts no statement, so it is a name like any other: the name a
/// manual listen's function takes its invocation by.
#[test]
fn every_form_reads_clean_with_a_name_called_run() {
    for (form, source) in FORMS {
        assert_eq!(errors(&check(&source.replace('@', "run"))), Vec::<String>::new(), "{form}");
    }
    assert_eq!(errors(&check("function go() {\n  run = 5\n  return run + 1\n}")), Vec::<String>::new());
}

/// A line that begins with `run` is refused as any line that begins with a
/// name and is no statement is.
#[test]
fn a_line_that_begins_with_run_is_an_unknown_statement() {
    let as_run = errors(&check("function go() {\n  run Foo\n}"));
    let as_name = errors(&check("function go() {\n  add Foo\n}"));
    assert_eq!(as_run.len(), 1, "{as_run:?}");
    assert_eq!(as_run, as_name.iter().map(|e| e.replace("add", "run")).collect::<Vec<_>>());
}

/// The word is legal wherever it is no name, beside a real `fire` statement
/// and a listen's `fire`.
#[test]
fn the_word_fire_where_it_is_no_name_is_accepted() {
    let source = "function go(t: <text>) {
  x = { fire: t, s: \"fire\" }
  n = count(crm-[p:People WHERE p.fire == x.fire]->-[:fire]->)
  fire Log(x.fire)
  fire `Log Lead`(t)
  return { fire: n }
}
function Log(t: <text>) {
  return \"fire\"
}
function `Log Lead`(t: <text>) {
  return 1
}
node Alarm {
  fire: <text>
}
listen to chat-[:Channels]->-[m:Messages]-> fire Lunch {
  fire go(m.Text)
}
";
    let found = check(source);
    assert!(found.iter().all(|d| d.code != CODE), "{found:#?}");
    assert_eq!(errors(&found), Vec::<String>::new());
}

/// A module's plugin called `fire` is imported under a name of the
/// program's own, and called by it.
#[test]
fn a_plugin_called_fire_is_imported_under_another_name() {
    let found = check("import { fire as sendIt } from plugins\nfunction go(t: <text>) {\n  return sendIt(t)\n}");
    assert_eq!(errors(&found), Vec::<String>::new());
}

/// A named argument is a retired spelling, refused as one: `fire:` there is
/// never refused as a name.
#[test]
fn a_named_argument_called_fire_is_no_name() {
    let found = check("function go(t: <text>) {\n  return Log(fire: t)\n}\nfunction Log(fire: <text>) {\n  return 1\n}");
    let codes: Vec<&str> = found.iter().filter(|d| d.is_error()).map(|d| d.code.as_str()).collect();
    assert!(codes.contains(&"MOV_V5_SPELLING"), "{found:#?}");
    let named: Vec<&Diagnostic> = found.iter().filter(|d| d.code == CODE).collect();
    assert_eq!(named.len(), 1, "only the parameter is a name: {found:#?}");
    assert_eq!(named[0].span.start.line, 6);
}
