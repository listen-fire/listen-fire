//! The current language's semantics the spelling rewrite alone cannot carry
//! (the spine report's item (e)), through the Rust checker: the old text is
//! refused with a fix, and the fixed program checks clean. The TypeScript twin is
//! lf-platform's packages/legacy-lang/checker/__test__/v5_semantics.unit.test.ts.

use movement_checker::{CheckOptions, Diagnostic, check_source};
use movement_parser::catalog::types::CatalogSnapshot;

const CATALOG: &str = r#"{"adapters":{"slack":{"constructionArgs":[],"schemas":{"":{"positions":{
  "channel":{"properties":{"Name":"text"},"edges":{"Messages":{"target":"message","readable":true,"sequenced":"chronological"}}},
  "message":{"properties":{"Text":"text","Tags":{"kind":"list","of":"text"}},"edges":{}}},
  "collections":{"Channels":{"target":"channel"}},"writableRoots":{}}}}},"credentials":{},"plugins":{}}"#;

fn check(source: &str) -> Vec<Diagnostic> {
    let catalog = CatalogSnapshot::load(CATALOG).unwrap();
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    check_source(source, &catalog, options).unwrap().into_iter().filter(|d| d.is_error()).collect()
}

fn codes(source: &str) -> Vec<String> {
    check(source).into_iter().map(|d| d.code).collect()
}

fn offset(source: &str, line: usize, col: usize) -> usize {
    let start: usize = source.split('\n').take(line - 1).map(|l| l.encode_utf16().count() + 1).sum();
    start + col - 1
}

/// Applies every MOV_V5_SPELLING fix, outermost first, until none is left.
/// Every finding has a fix.
fn upgraded(source: &str) -> String {
    upgraded_waiting(source, &[])
}

/// `upgraded`, where a finding whose message `waits` names may have no fix
/// until a pass whose fixes make one (a retired `CONTAINS` on a field read
/// bare is typed once the read is the alias's).
fn upgraded_waiting(source: &str, waits: &[&str]) -> String {
    let mut text = source.to_string();
    for _ in 0..8 {
        let refused: Vec<Diagnostic> = check(&text).into_iter().filter(|d| d.code == "MOV_V5_SPELLING").collect();
        if refused.is_empty() {
            return text;
        }
        if let Some(d) = refused.iter().find(|d| d.fix.is_none() && !waits.contains(&d.message.as_str())) {
            panic!("no fix: {}", d.message);
        }
        if let Some(d) = refused.iter().find(|d| d.fix.is_none()).filter(|_| refused.iter().all(|d| d.fix.is_none())) {
            panic!("no fix, and none to wait for: {}", d.message);
        }
        let mut taken: Vec<(usize, usize, String)> = Vec::new();
        for d in &refused {
            let Some(fix) = d.fix.as_ref() else { continue };
            let edits: Vec<(usize, usize, String)> = fix["edits"]
                .as_array()
                .unwrap()
                .iter()
                .map(|e| {
                    let at = |k: &str| offset(&text, e["span"][k]["line"].as_u64().unwrap() as usize, e["span"][k]["col"].as_u64().unwrap() as usize);
                    (at("start"), at("end"), e["text"].as_str().unwrap().to_string())
                })
                .collect();
            if edits.iter().all(|(s, e, _)| taken.iter().all(|(ts, te, _)| *e <= *ts || *s >= *te)) {
                taken.extend(edits);
            }
        }
        taken.sort_by_key(|(s, _, _)| std::cmp::Reverse(*s));
        let mut units: Vec<u16> = text.encode_utf16().collect();
        for (s, e, t) in taken {
            units.splice(s..e, t.encode_utf16());
        }
        text = String::from_utf16(&units).unwrap();
    }
    panic!("fixes did not settle:\n{text}")
}

const HEAD5: &str = "import { `@lf/slack` as slack } from adapters\nchat = connect slack\n\n";

#[test]
fn bang_binds_as_typescript_s_unary_operator() {
    let current_form = format!("{HEAD5}function go(a: <boolean>, b: <boolean>) {{\n  if (!a == b) {{\n    x = 1\n  }}\n}}");
    let refused: Vec<_> = check(&current_form).into_iter().filter(|d| d.code == "MOV_V5_SPELLING").collect();
    assert_eq!(refused.len(), 1, "{refused:#?}");
    assert_eq!(refused[0].fix.as_ref().unwrap()["edits"][0]["text"], "!(a == b)");
    let fixed = upgraded(&current_form);
    assert!(fixed.contains("if (!(a == b)) {"), "{fixed}");
    assert_eq!(codes(&fixed), Vec::<String>::new());
}

const CHAT: &str = r#"{"adapters":{"chat":{"constructionArgs":[],"schemas":{"":{"positions":{
  "Channel":{"properties":{"Name":"text","Topic":"text"},"edges":{"Messages":{"target":"Message","writable":true}}},
  "Message":{"properties":{"Message":"text"},"edges":{}}},
  "collections":{"Channels":{"target":"Channel"}},
  "writableRoots":{"Channel":{"fields":{"Name":"text"},"resultShape":{"externalId":"text"}},"Message":{"fields":{"Message":"text"},"resultShape":{"externalId":"text"}}}}}}},"credentials":{},"plugins":{}}"#;

fn chat_codes(body: &str) -> Vec<String> {
    let source = format!("import {{ `@lf/chat` as chat }} from adapters\nc = connect chat\n\nfunction go() {{\n{body}\n}}");
    let catalog = CatalogSnapshot::load(CHAT).unwrap();
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    check_source(&source, &catalog, options).unwrap().into_iter().filter(|d| d.is_error()).map(|d| d.code).collect()
}

#[test]
fn narrowing_on_null_tests_is_what_exists_and_isnull_gave() {
    let select = "  channel = only(c-[h:Channels WHERE h.Name == \"alerts\"]->)";
    let name = "  n = only(c-[h:Channels]->.Name)";
    let write = "  write channel-[:Messages]-> { Message: \"hi\" }";
    let write_n = "  write c-[:Channels]-> { Name: n }";
    let write_topic = "  write c-[:Channels]-> { Name: channel.Topic }";
    let absent = vec!["MOV_ABSENT_REQUIRED"];
    let none = Vec::<&str>::new();
    let cases = [
        (format!("{select}\n{write}"), &absent),
        (format!("{select}\n  if (channel != null) {{\n{write}\n  }}"), &none),
        (format!("{name}\n  if (n != null) {{\n{write_n}\n  }}"), &none),
        (format!("{select}\n  if (channel?.Topic != null) {{\n{write_topic}\n  }}"), &none),
        (format!("{select}\n  if (channel != null) {{\n  }}\n{write}"), &absent),
        (format!("{name}\n  if (n == null) {{\n    fail(\"no\")\n  }}\n{write_n}"), &none),
        (format!("{select}\n  if (channel == null) {{\n    fail(\"no\")\n  }}\n{write}"), &none),
        (format!("{select}\n  if (channel?.Topic == null) {{\n    fail(\"no\")\n  }}\n{write_topic}"), &none),
        (format!("{name}\n  if (n == null) {{\n  }}\n{write_n}"), &absent),
        (format!("{name}\n  if (n != null || 1 == 1) {{\n{write_n}\n  }}"), &absent),
    ];
    for (source, want) in &cases {
        assert_eq!(&chat_codes(source), *want, "{source}");
    }
}

fn fixes_of(source: &str) -> Vec<String> {
    check(source)
        .into_iter()
        .filter(|d| d.code == "MOV_V5_SPELLING" || d.code == "MOV_BUILTIN_ARG_TYPE")
        .map(|d| d.fix.map(|f| f["edits"][0]["text"].as_str().unwrap().to_string()).unwrap_or_default())
        .collect()
}

#[test]
fn a_list_s_length_membership_and_presence_follow_the_operand_s_type() {
    let fn5 = |body: &str| format!("{HEAD5}function go(xs: <text[]>, t: <text>, s: <text>) {{\n{body}\n}}");
    assert_eq!(fixes_of(&fn5("  a = LENGTH(xs)")), ["count"]);
    assert_eq!(fixes_of(&fn5("  a = LENGTH(t)")), ["Text.length"]);
    assert_eq!(codes(&upgraded(&fn5("  a = LENGTH(xs)\n  b = LENGTH(t)"))), Vec::<String>::new());
    assert_eq!(fixes_of(&fn5("  c = xs CONTAINS s")), ["List.includes(xs, s)"]);
    assert_eq!(fixes_of(&fn5("  d = t CONTAINS s")), ["Text.includes(t, s)"]);
    assert_eq!(fixes_of(&fn5("  d = t CONTAINS \"x\"")), ["Text.includes(t, \"x\")"]);
    assert!(upgraded(&fn5("  c = xs CONTAINS s\n  d = t CONTAINS s")).contains("c = List.includes(xs, s)\n  d = Text.includes(t, s)"));
    assert_eq!(fixes_of(&fn5("  if (EXISTS(xs)) {\n    e = 1\n  }")), ["count(xs) > 0"]);
    assert_eq!(fixes_of(&fn5("  e = EXISTS(xs) && true")), ["(count(xs) > 0)"]);
    assert_eq!(fixes_of(&fn5("  if (EXISTS(t)) {\n    e = 1\n  }")), ["t != null"]);
    assert_eq!(fixes_of(&fn5("  a = Text.length(xs)")), ["count"]);
    assert_eq!(fixes_of(&fn5("  c = Text.includes(xs, s)")), ["List.includes(xs, s)"]);
    assert_eq!(fixes_of(&fn5("  c = List.includes(t, s)")), ["Text.includes(t, s)"]);
    assert_eq!(codes(&fn5("  a = count(xs)\n  b = Text.length(t)\n  c = List.includes(xs, s)\n  d = Text.includes(t, s)")), Vec::<String>::new());
    // Inside walk brackets a built-in is spelled as outside them (0.15).
    let walk = |predicate: &str| format!("{HEAD5}function go(c: <chat-[:channel]->>) {{\n  ms = c-[m:Messages WHERE {predicate}]->\n}}");
    assert_eq!(fixes_of(&walk("List.includes(m.Tags, \"x\") AND Text.length(m.Text) > 2")), Vec::<String>::new());
    assert_eq!(fixes_of(&walk("List.includes(m.Tags, \"x\") AND LENGTH(m.Text) > 2")), ["Text.length"]);
}

/// Inside walk brackets the walk word `LENGTH` of a list is written
/// `count(xs)`, as it is outside them, and of text `Text.length(t)`. The
/// list's fix is safe, as outside: `count` of a list answers what the walk
/// word's length of it did, and a walk pushes neither to a host.
#[test]
fn inside_a_walk_a_list_s_length_is_count() {
    let walk = |predicate: &str| format!("{HEAD5}function go(c: <chat-[:channel]->>, xs: <text[]>) {{\n  ms = c-[m:Messages WHERE {predicate}]->\n}}");
    let found = check(&walk("LENGTH(m.Tags) > 2"));
    assert_eq!(found.iter().map(|d| d.code.as_str()).collect::<Vec<_>>(), ["MOV_V5_SPELLING"], "{found:?}");
    assert_eq!(found[0].message, "inside walk brackets `LENGTH` of a list is written `count(m.Tags)`, as it is outside them; the old call answered 0 for a list field that holds an empty text, where `count` answers 1, so `listen-fire upgrade --all` applies it");
    let fix = found[0].fix.as_ref().unwrap();
    assert_eq!(fix["edits"][0]["text"], "count");
    assert!(fix.get("safe").is_none_or(|s| s == false), "{fix}");
    // The diagnostic names the walk word, as the parser's does; the fix
    // renames it, and leaves the argument as it is written.
    assert_eq!(found[0].span.end.col - found[0].span.start.col, "LENGTH".len());
    assert_eq!(fix["edits"][0]["span"]["end"]["col"].as_u64().unwrap() - fix["edits"][0]["span"]["start"]["col"].as_u64().unwrap(), "LENGTH".len() as u64);
    assert_eq!(fixes_of(&walk("length(m.Tags) > 2")), ["count"]);
    assert_eq!(fixes_of(&walk("LENGTH(xs) > 2")), ["count"]);
    assert_eq!(fixes_of(&walk("LENGTH(m.Text) > 2")), ["Text.length"]);
    assert_eq!(fixes_of(&walk("Text.length(m.Tags) > 2")), ["count"]);
    assert_eq!(codes(&walk("count(m.Tags) > 2 AND Text.length(m.Text) > 2")), Vec::<String>::new());
    // A field read through an earlier hop's alias is typed at that hop.
    let hops = |predicate: &str| format!("{HEAD5}function go() {{\n  ms = chat-[ch:Channels]->-[m:Messages WHERE {predicate}]->\n}}");
    assert_eq!(fixes_of(&hops("LENGTH(ch.Name) > 2 AND LENGTH(m.Tags) > 0")), ["Text.length", "count"]);
}

#[test]
fn a_walk_s_fields_are_read_through_the_hop_s_alias() {
    let current_form = |body: &str| format!("{HEAD5}function go(c: <chat-[:channel]->>, cutoff: <text>) {{\n{body}\n}}");
    assert_eq!(codes(&current_form("  ms = c-[m:Messages WHERE m.Text == cutoff ORDER BY m.Text DESC LIMIT 3]->")), Vec::<String>::new());
    assert_eq!(codes(&current_form("  ms = c-[m:Messages WHERE m.Nope == cutoff]->")), ["MOV_UNKNOWN_PROPERTY"]);
    let found: Vec<_> = check(&current_form("  ms = c-[m:Messages WHERE Text == cutoff]->")).into_iter().filter(|d| d.code == "MOV_V5_SPELLING").collect();
    assert_eq!(found.len(), 1, "{found:#?}");
    assert_eq!(found[0].fix.as_ref().unwrap()["edits"][0]["text"], "m.Text");
    assert!(upgraded(&current_form("  ms = c-[m:Messages WHERE Text == cutoff ORDER BY Text DESC]->")).contains("c-[m:Messages WHERE m.Text == cutoff ORDER BY m.Text DESC]->"));
    let fixed = upgraded(&current_form("  ms = c-[:Messages WHERE Text == cutoff AND `Text` != \"x\"]->"));
    assert!(fixed.contains("c-[m:Messages WHERE m.Text == cutoff AND m.`Text` != \"x\"]->"), "{fixed}");
    assert_eq!(codes(&fixed), Vec::<String>::new());
    let untyped = "the retired spelling `CONTAINS` is written `Text.includes(t, v)` for text and `List.includes(xs, v)` for a list";
    let fixed = upgraded_waiting(&current_form("  if (EXISTS(c-[:Messages]-> WHERE Text CONTAINS \"pdf\")) {\n    x = 1\n  }"), &[untyped]);
    assert!(fixed.contains("if (exists(c-[m:Messages WHERE Text.includes(m.Text, \"pdf\")]->)) {"), "{fixed}");
    assert_eq!(codes(&fixed), Vec::<String>::new());
    let fixed = upgraded(&current_form("  c-[m:Messages WHERE Text == cutoff]-> {\n    x = 1\n  }"));
    assert!(fixed.contains("c-[m:Messages WHERE m.Text == cutoff]-> {"), "{fixed}");
}

#[test]
fn named_arguments_become_positional_in_the_callee_s_order() {
    let lib5 = "function label(name: <text>, tags: <text[]>) {\n  return name\n}\n\n";
    let current_form = format!("{HEAD5}{lib5}function go(n: <text>, ts: <text[]>) {{\n  x = label(tags: ts, name: n)\n}}");
    let found: Vec<_> = check(&current_form).into_iter().filter(|d| d.code == "MOV_V5_SPELLING").collect();
    assert_eq!(found.len(), 1, "{found:#?}");
    assert_eq!(found[0].fix.as_ref().unwrap()["edits"][0]["text"], "n, ts");
    let fixed = upgraded(&current_form);
    assert!(fixed.contains("x = label(n, ts)"), "{fixed}");
    assert_eq!(codes(&fixed), Vec::<String>::new());
    // A name that is no parameter: refused as before, the spelling without a fix.
    let wrong = format!("{HEAD5}{lib5}function go(n: <text>, ts: <text[]>) {{\n  x = label(nope: ts, name: n)\n}}");
    let spelled: Vec<_> = check(&wrong).into_iter().filter(|d| d.code == "MOV_V5_SPELLING").collect();
    assert_eq!(spelled.len(), 1);
    assert!(spelled[0].fix.is_none());
}
