//! An edge can say how many records it holds off one record (`holds` in
//! the catalog: `"one"`, `"oneOrZero"`, absent for any number). A walk is
//! typed by the count its edges declare: over many, a list; over one or
//! zero, the record that may be absent (the type `only(walk)` has); over
//! exactly one, the record. A field read off the walk has the walk's type:
//! a list of the field's values, the field's type that may be absent (read
//! with `?.`), or the field's type.

#[path = "support/places.rs"]
mod places;
use movement_parser::ast::Loc;
use movement_parser::catalog::types::CatalogSnapshot;
use movement_parser::stmt::parse_program;
use places::{Diagnostic, check_source, options};

/// `Lair` holds many notes, `Home` one or none, `Den` exactly one; a note's
/// `Team` many, `Owner` one or none, `Site` exactly one. `Kin` lands on one
/// of two types and says it holds one.
const WORLD: &str = r#"{"adapters":{"world":{"canFire":true,"constructionArgs":[],"schemas":{"":{"positions":{
  "Monster":{"properties":{"Name":"text","Flag":"boolean"},"edges":{
    "Lair":{"target":"Note"},"Home":{"target":"Note","holds":"oneOrZero"},"Den":{"target":"Note","holds":"one"},
    "Kin":{"target":"Kind","polymorphic":true,"holds":"one"}}},
  "Info":{"properties":{"Owner":"text"},"edges":{}},
  "Note":{"properties":{"Title":"text","Body":{"kind":"maybeAbsent","of":"text"},"Extra":{"kind":"record","position":{"kind":"position","position":"Info"}},"Scores":{"kind":"list","of":"text"},"Counts":{"kind":"list","of":"number"},"Rank":"number"},"edges":{
    "Team":{"target":"Note"},"Owner":{"target":"Note","holds":"oneOrZero"},"Site":{"target":"Note","holds":"one"},
    "Keeper":{"target":"Monster","holds":"one"}}}},
  "unions":{"Kind":["Note","Monster"]},
  "collections":{"notes":{"target":"Note"},"loose":{"target":"Loose"},"Monster":{"target":"Monster","readable":false,"listenable":true,"delivery":"connection"}},
  "writableRoots":{"Note":{"fields":{"Title":"text","Body":{"kind":"maybeAbsent","of":"text"}},"requiredFields":["Title"],"resultShape":{"externalId":"text"}},"Loose":{"fields":{"Title":"text"},"requiredFields":["Title"],"resultShape":{"externalId":"text"}}}}}}
},"credentials":{},"plugins":{}}"#;

fn src(body: &str) -> String {
    format!("import {{ world }} from adapters\ngame = connect world\nfunction m(monster: <game-[:Monster]->>, flag: <boolean>) {{\n{body}\n  return 1\n}}\n")
}

fn told_of(source: &str) -> Vec<Diagnostic> {
    check_source(source, &CatalogSnapshot::load(WORLD).unwrap(), options()).unwrap_or_else(|e| panic!("{source}: {e:?}"))
}

/// The errors `body` draws, each as its code and message.
fn said(body: &str) -> Vec<String> {
    told_of(&src(body)).into_iter().filter(|d| d.severity.is_none()).map(|d| format!("{} {}", d.code, d.message)).collect()
}

fn codes(body: &str) -> Vec<String> {
    said(body).into_iter().map(|e| e.split(' ').next().unwrap().to_string()).collect()
}

/// The type the checker binds `name` to at the end of `body`.
fn type_of(body: &str, name: &str) -> Option<String> {
    let source = src(body);
    let program = parse_program(&source, false).unwrap_or_else(|e| panic!("{source}: {e:?}"));
    let analysis = movement_checker::query::analyze(&program, &CatalogSnapshot::load(WORLD).unwrap(), options());
    let last = body.lines().count() + 4;
    let id = analysis.resolve(Loc { line: last, col: 3 }, name).unwrap_or_else(|| panic!("{name} is not bound in {body}"));
    analysis.type_text(id)
}

/// What `only(walk)` is typed as, and what each form written on it draws:
/// the type a walk over an edge that holds one or no record must have, and
/// the same answers it must give, but for `only`, `first` and `last` around
/// it. `count` of it is a number; `map` and `exists` refuse it as one value.
#[test]
fn what_only_of_a_walk_is_and_draws_in_each_form() {
    let w = "only(monster-[:Lair]->)";
    for (body, ty, drawn) in [
        (format!("  v = {w}"), Some("Note | null"), vec![]),
        (format!("  v = {w}.Title"), Some("text"), vec!["MOV_ABSENT_REQUIRED"]),
        (format!("  v = {w}?.Title"), Some("text | null"), vec![]),
        (format!("  s = {w}\n  v = s.Title"), Some("text"), vec!["MOV_ABSENT_REQUIRED"]),
        (format!("  s = {w}\n  v = s?.Title"), Some("text | null"), vec![]),
        (format!("  v = \"${{{w}?.Title}}\""), Some("text"), vec![]),
        (format!("  v = coalesce({w}?.Title, \"x\")"), Some("text"), vec![]),
        (format!("  v = only({w})"), Some("Note | null"), vec![]),
        (format!("  v = first({w})"), Some("Note | null"), vec![]),
        (format!("  v = count({w})"), Some("number"), vec![]),
        (format!("  v = map({w}, (n) => n.Title)"), None, vec!["MOV_COLLECTION_OP_NOT_A_COLLECTION"]),
        (format!("  v = EXISTS({w})"), None, vec!["MOV_V5_SPELLING", "MOV_EXPR_PARSE"]),
    ] {
        assert_eq!((type_of(&body, "v").as_deref(), codes(&body)), (ty, drawn.iter().map(|c| c.to_string()).collect()), "{body}");
    }
    for (body, drawn) in [
        (format!("  write game-[:notes]-> {{ Title: {w}?.Title }}"), vec!["MOV_ABSENT_REQUIRED"]),
        (format!("  s = {w}\n  s-[:Team]-> {{\n    x = 1\n  }}"), vec!["MOV_ABSENT_REQUIRED"]),
    ] {
        assert_eq!(codes(&body), drawn, "{body}");
    }
    // `only(…)` takes no block of its own: a block is written on a walk.
    assert!(parse_program(&src(&format!("  {w} {{\n    x = 1\n  }}")), false).is_err());
}

/// What a field read off a walk over an edge that holds many draws in each
/// place one value is taken, now that it is typed as the list it is. Before,
/// it was typed as one text and drew nothing but in text
/// (MOV_TEXT_PART_LIST). A text function refuses it as a list, and so do a
/// comparison, a field write and a WHERE of another walk, as they refuse any
/// list (the last three rows; tests/list_one_value.rs). `coalesce` and `??`
/// with the list first are refused (its fallback is never taken,
/// tests/list_never_absent.rs); a condition's arm is not, it is typed as the list.
#[test]
fn a_walk_read_over_many_in_each_place_one_value_is_taken() {
    let r = "monster-[:Lair]->.Title";
    let ys = "  ys = Text.split(\"a,b\", \",\")\n";
    for (body, drawn) in [
        (format!("  v = {r} == \"x\""), vec!["MOV_COMPARE_TYPE_MISMATCH"]),
        (format!("  write game-[:notes]-> {{ Title: {r} }}"), vec!["MOV_WRITE_FIELD_TYPE"]),
        (format!("  write game-[:notes]-> {{ Title: \"t\", Body: {r} }}"), vec!["MOV_WRITE_FIELD_TYPE"]),
        (format!("  v = coalesce({r}, \"x\")"), vec!["MOV_LIST_NEVER_ABSENT"]),
        (format!("  v = {r} ?? \"x\""), vec!["MOV_LIST_NEVER_ABSENT"]),
        (format!("  v = flag ? {r} : \"x\""), vec![]),
        (format!("  v = Text.lower({r})"), vec!["MOV_BUILTIN_ARG_TYPE"]),
        (format!("  v = only(game-[n:notes WHERE n.Title == {r}]->)"), vec!["MOV_COMPARE_TYPE_MISMATCH"]),
        (format!("  v = \"${{{r}}}\""), vec!["MOV_TEXT_PART_LIST"]),
        (format!("{ys}  v = ys == \"x\""), vec!["MOV_COMPARE_TYPE_MISMATCH"]),
        (format!("{ys}  write game-[:notes]-> {{ Title: ys }}"), vec!["MOV_WRITE_FIELD_TYPE"]),
        (format!("{ys}  v = coalesce(ys, \"x\")"), vec!["MOV_LIST_NEVER_ABSENT"]),
    ] {
        assert_eq!(codes(&body), drawn.iter().map(|c| c.to_string()).collect::<Vec<_>>(), "{body}");
    }
    assert_eq!(said(&format!("  v = Text.lower({r})")), ["MOV_BUILTIN_ARG_TYPE Text.lower's 'text' takes text, and this is text[] — Text.lower(text)"]);
}

/// `?.` after a walk in place reads the field of the record a walk that
/// may hold none lands on (before, the lowering refused it: MOV_EXPR_PARSE).
/// Over many it is harmless, as `?.` is on any value that is never absent.
#[test]
fn an_optional_read_after_a_walk_in_place() {
    assert_eq!((type_of("  v = monster-[:Home]->?.Title", "v").as_deref(), codes("  v = monster-[:Home]->?.Title")), (Some("text | null"), vec![]));
    assert_eq!((type_of("  v = monster-[:Lair]->?.Title", "v").as_deref(), codes("  v = monster-[:Lair]->?.Title")), (Some("text[]"), vec![]));
    assert_eq!(codes("  v = monster-[:Home]->?.Title.x"), ["MOV_EXPR_PARSE"]);
}

/// The type of `v` and the codes of the errors `body` draws.
fn typed(body: &str) -> (Option<String>, Vec<String>) {
    (type_of(body, "v"), codes(body))
}

type Row = (Option<&'static str>, &'static [&'static str]);

/// The design's table over the three counts: `Lair` holds many, `Home` one
/// or none, `Den` exactly one. Each row: the program, then what it is typed
/// as and draws over each edge.
fn count_table() -> [(&'static str, Row, Row, Row); 18] {
    [
        ("  v = @W", (Some("Note[]"), &[]), (Some("Note | null"), &[]), (Some("Note"), &[])),
        ("  v = @W.Title", (Some("text[]"), &[]), (Some("text"), &["MOV_ABSENT_REQUIRED"]), (Some("text"), &[])),
        ("  v = \"${@W.Title}\"", (Some("text"), &["MOV_TEXT_PART_LIST"]), (Some("text"), &["MOV_ABSENT_REQUIRED"]), (Some("text"), &[])),
        ("  v = \"${@W?.Title}\"", (Some("text"), &["MOV_TEXT_PART_LIST"]), (Some("text"), &[]), (Some("text"), &[])),
        ("  s = @W\n  v = s.Title", (Some("text[]"), &[]), (Some("text"), &["MOV_ABSENT_REQUIRED"]), (Some("text"), &[])),
        ("  s = @W\n  v = s?.Title", (Some("text[]"), &[]), (Some("text | null"), &[]), (Some("text"), &[])),
        ("  v = coalesce(@W?.Title, \"unknown\")", (None, &["MOV_LIST_NEVER_ABSENT"]), (Some("text"), &[]), (Some("text"), &[])),
        ("  @W {\n    x = 1\n  }\n  v = 1", (Some("number"), &[]), (Some("number"), &[]), (Some("number"), &[])),
        ("  v = only(@W)", (Some("Note | null"), &[]), (Some("Note | null"), &[]), (Some("Note"), &[])),
        ("  v = first(@W)", (Some("Note | null"), &["MOV_FOLD_NEEDS_ORDER"]), (Some("Note | null"), &[]), (Some("Note"), &[])),
        ("  v = count(@W)", (Some("number"), &[]), (Some("number"), &[]), (Some("number"), &[])),
        ("  v = map(@W, (n) => n.Title)", (Some("text[]"), &[]), (None, &["MOV_COLLECTION_OP_NOT_A_COLLECTION"]), (None, &["MOV_COLLECTION_OP_NOT_A_COLLECTION"])),
        // Two hops: many if either holds many, else one or none if either may.
        ("  v = @W-[:Site]->.Title", (Some("text[]"), &[]), (Some("text"), &["MOV_ABSENT_REQUIRED"]), (Some("text"), &[])),
        ("  v = @W-[:Owner]->?.Title", (Some("text[]"), &[]), (Some("text | null"), &[]), (Some("text | null"), &[])),
        ("  v = @W-[:Team]->.Title", (Some("text[]"), &[]), (Some("text[]"), &[]), (Some("text[]"), &[])),
        // A WHERE makes exactly one one or none; ORDER BY changes nothing.
        ("  v = monster-[n:E WHERE n.Title == \"a\"]->", (Some("Note[]"), &[]), (Some("Note | null"), &[]), (Some("Note | null"), &[])),
        ("  v = monster-[n:E ORDER BY n.Title]->", (Some("Note[]"), &[]), (Some("Note | null"), &[]), (Some("Note"), &[])),
        // A backwards hop holds many, whatever the edge says.
        ("  v = monster<-[:E]-.Title", (Some("text[]"), &[]), (Some("text[]"), &[]), (Some("text[]"), &[])),
    ]
}

#[test]
fn a_walk_is_typed_by_the_count_its_edges_hold() {
    for (form, many, maybe, one) in count_table() {
        for (edge, (ty, drawn)) in [("Lair", many), ("Home", maybe), ("Den", one)] {
            let body = form.replace("@W", &format!("monster-[:{edge}]->")).replace(":E", &format!(":{edge}"));
            assert_eq!(typed(&body), (ty.map(str::to_string), drawn.iter().map(|c| c.to_string()).collect()), "{body}");
        }
    }
    // Into a required field: a list where one value is wanted is refused
    // (as any list is: a_walk_read_over_many_in_each_place_one_value_is_taken).
    for (edge, drawn) in [("Lair", vec!["MOV_WRITE_FIELD_TYPE"]), ("Home", vec!["MOV_ABSENT_REQUIRED"]), ("Den", vec![])] {
        assert_eq!(codes(&format!("  write game-[:notes]-> {{ Title: monster-[:{edge}]->.Title }}")), drawn, "{edge}");
    }
    // Three hops of exactly one; one that may hold none at the end.
    assert_eq!(typed("  v = monster-[:Den]->-[:Keeper]->-[:Den]->.Title"), (Some("text".into()), vec![]));
    assert_eq!(typed("  v = monster-[:Den]->-[:Keeper]->-[:Home]->?.Title"), (Some("text | null".into()), vec![]));
    // A first hop of one and a second of many, bound and read later: the
    // second hop's list.
    assert_eq!(typed("  s = monster-[:Den]->-[:Team]->\n  v = s.Title"), (Some("text[]".into()), vec![]));
    // A walk off a name that may hold none is refused; written in place it
    // is no way round that: over many it is a list.
    assert_eq!(codes("  s = monster-[:Home]->\n  v = s-[:Team]->"), ["MOV_ABSENT_REQUIRED"]);
    assert_eq!(typed("  v = monster-[:Home]->-[:Team]->"), (Some("Note[]".into()), vec![]));
    // An edge that lands on one of several types holds many, whatever it says.
    assert_eq!(typed("  v = monster-[:Kin]->"), (Some("Kind[]".into()), vec![]));
}

/// The record before a write (`h-[:@old]->`) is typed, and refused, as a
/// walk over an edge declared to hold one record or none: the table's
/// `Home` column, row by row.
#[test]
fn the_record_before_a_write_is_typed_as_an_edge_that_holds_one_or_none() {
    let written = "  h = write game-[:notes]-> { Title: \"t\" }\n";
    for (form, _, maybe, _) in count_table().into_iter().filter(|(form, ..)| !form.contains("<-")) {
        let body = format!("{written}{}", form.replace("monster", "h").replace("@W", "h-[:@old]->").replace(":E", ":@old"));
        let (ty, drawn) = maybe;
        // The record itself is the write's handle, and is named so.
        let ty = ty.map(|ty| if ty == "Note | null" { "a Note handle (which may be empty)".to_string() } else { ty.to_string() });
        assert_eq!(typed(&body), (ty, drawn.iter().map(|c| c.to_string()).collect()), "{body}");
    }
    assert_eq!(codes(&format!("{written}  write game-[:notes]-> {{ Title: h-[:@old]->.Title }}")), ["MOV_ABSENT_REQUIRED"]);
    assert_eq!(codes(&format!("{written}  write game-[:notes]-> {{ Title: h-[:@old]->?.Title ?? \"none\" }}")), Vec::<String>::new());
    // The message prints the forms to write, each clean.
    assert_eq!(
        said(&format!("{written}  v = h-[:@old]->.Title")),
        ["MOV_ABSENT_REQUIRED 'h-[:@old]->' may hold no record, and 'h-[:@old]->.Title' reads through it. Read it with `h-[:@old]->?.Title` (absent when it holds none), or name the record and test the name first: `x = h-[:@old]->`, then `exists(x)`. (see handbook: front#maybe-absent)"]
    );
    for body in ["  v = h-[:@old]->?.Title", "  x = h-[:@old]->\n  v = exists(x)"] {
        assert_eq!(codes(&format!("{written}{body}")), Vec::<String>::new(), "{body}");
    }
    // `upgrade` rewrites no read of it: the read is mended by hand.
    for body in ["  v = h-[:@old]->.Title", "  v = \"${h-[:@old]->.Title}\"", "  v = h-[:@old]->-[:Site]->.Title"] {
        let found = told_of(&src(&format!("{written}{body}")));
        assert_eq!(found.iter().map(|d| (d.code.as_str(), d.fix.is_some())).collect::<Vec<_>>(), [("MOV_ABSENT_REQUIRED", false)], "{body}");
    }
}

/// The forms the retired `created` field's message teaches check clean: the
/// plain read of the record before a write, tested and compared.
#[test]
fn the_forms_the_retired_created_message_teaches_check_clean() {
    let written = "  h = write game-[:notes]-> { Title: \"t\" }\n";
    let told = said(&format!("{written}  v = h.created"));
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(told[0].contains("`exists(h-[:@old]->)` is false when this write created the record; `h-[:@old]-> == h` when it was only rehearsed; compare fields against `h-[:@old]->` for what changed"), "{}", told[0]);
    for body in ["  v = exists(h-[:@old]->)", "  v = h-[:@old]-> == h", "  v = h-[:@old]->"] {
        assert_eq!(codes(&format!("{written}{body}")), Vec::<String>::new(), "{body}");
    }
}

/// A pick by position (`s[0]`) off one record, or one that may be absent,
/// is refused: the read holds one record or none, not a list, so there is no
/// position to pick. A list's member is still picked.
#[test]
fn a_pick_by_position_off_one_record_is_refused() {
    let written = "  h = write game-[:notes]-> { Title: \"t\" }\n";
    for body in ["  s = monster-[:Home]->\n  v = s[0]", "  s = monster-[:Den]->\n  v = s[0]", &format!("{written}  s = h-[:@old]->\n  v = s[0]"), "  s = only(monster-[:Lair]->)\n  v = s[0]"] {
        assert_eq!(codes(body), ["MOV_AT_RECORD_KEY"], "{body}");
    }
    assert_eq!(
        said(&format!("{written}  s = h-[:@old]->\n  v = s[0]")),
        ["MOV_AT_RECORD_KEY a pick by position ([0]) takes a member of a list, and this holds one record or none — not a list, so there is no position to pick. Use the record as it is, and read a field off it with ?. where it may be absent (?.`Name`)"]
    );
    // Off the walk as written, with no name: the message needs none.
    assert_eq!(codes("  v = monster-[:Home]->[0]"), ["MOV_AT_RECORD_KEY"]);
    assert_eq!(codes(&format!("{written}  v = h-[:@old]->[0]")), ["MOV_AT_RECORD_KEY"]);
    assert_eq!(said("  v = monster-[:Den]->[0]"), ["MOV_AT_RECORD_KEY a pick by position ([0]) takes a member of a list, and this is one record — not a list, so there is no position to pick. Use the record as it is, and read a field off it with ?. where it may be absent (?.`Name`)"]);
    assert_eq!(typed("  s = monster-[n:Lair ORDER BY n.Title]->\n  v = s[0]"), (Some("Note | null".into()), vec![]));
    assert_eq!(typed("  v = Text.split(\"a,b\", \",\")[0]"), (Some("text | null".into()), vec![]));
}

/// A handle whose type the catalog does not describe (`Loose` has a
/// collection and a writable root, but no position) has no edge to count: a
/// walk off it still holds many, a list, as it did before.
#[test]
fn a_walk_off_a_handle_the_catalog_does_not_describe_holds_many() {
    let written = "  h = write game-[:loose]-> { Title: \"t\" }\n";
    assert_eq!(typed(&format!("{written}  v = h-[:Anything]->")), (Some("record[]".into()), vec![]));
}

/// A walk off a write's handle, or a match's, is counted by its edges, as a
/// walk off any one record is.
#[test]
fn a_walk_off_a_handle_is_counted_by_its_edges() {
    for start in ["  h = write game-[:notes]-> { Title: \"t\" }\n", "  h = match game-[:notes]-> { unique by (Title)\n Title: \"t\" }\n  if (h == null) { fail(\"none\") }\n"] {
        for (read, ty, drawn) in [
            ("  v = h-[:Site]->.Title", "text", vec![]),
            ("  v = h-[:Owner]->?.Title", "text | null", vec![]),
            ("  v = h-[:Owner]->.Title", "text", vec!["MOV_ABSENT_REQUIRED"]),
            ("  v = h-[:Team]->.Title", "text[]", vec![]),
            ("  v = first(h-[:Site]->)", "Note", vec![]),
        ] {
            let body = format!("{start}{read}");
            assert_eq!(typed(&body), (Some(ty.to_string()), drawn.iter().map(|c| c.to_string()).collect()), "{body}");
        }
    }
}

/// The absence diagnostic over a walk that may hold none prints the read
/// with `?.` and a name to test; each checks clean substituted.
#[test]
fn the_absent_read_s_message_prints_forms_that_check_clean() {
    assert_eq!(
        said("  v = monster-[:Home]->.Title"),
        ["MOV_ABSENT_REQUIRED 'monster-[:Home]->' may hold no record, and 'monster-[:Home]->.Title' reads through it. Read it with `monster-[:Home]->?.Title` (absent when it holds none), or name the record and test the name first: `x = monster-[:Home]->`, then `exists(x)`. (see handbook: front#maybe-absent)"]
    );
    for body in ["  v = monster-[:Home]->?.Title", "  x = monster-[:Home]->\n  v = exists(x)"] {
        assert_eq!(said(body), Vec::<String>::new(), "{body}");
    }
}

/// The fold order rule reads the order a name carries: a field read off a
/// name bound to an unordered walk is refused by `first` and `Text.join` as
/// the walk read in place is; ordered, it is clean.
#[test]
fn a_fold_reads_the_order_a_name_bound_to_a_walk_carries() {
    for fold in ["first(lair.Title)", "Text.join(lair.Title, \",\")"] {
        assert_eq!(codes(&format!("  lair = monster-[:Lair]->\n  v = {fold}")), ["MOV_FOLD_NEEDS_ORDER"], "{fold}");
        assert_eq!(codes(&format!("  lair = monster-[n:Lair ORDER BY n.Title]->\n  v = {fold}")), Vec::<String>::new(), "{fold}");
        // The same read in place: the same verdicts.
        let in_place = |walk: &str| fold.replace("lair.Title", &format!("{walk}.Title"));
        assert_eq!(codes(&format!("  v = {}", in_place("monster-[:Lair]->"))), ["MOV_FOLD_NEEDS_ORDER"], "{fold}");
        assert_eq!(codes(&format!("  v = {}", in_place("monster-[n:Lair ORDER BY n.Title]->"))), Vec::<String>::new(), "{fold}");
    }
}

/// `listen-fire upgrade` inserts the `?` unasked (`safe`) for a read off a
/// walk that may hold none, in place, in text and off a name: the run writes
/// what the 0.16 read wrote for none and one (movement-engine
/// embed::walk_parts `an_optional_read_after_a_walk_runs`), and the fixed
/// program checks clean.
#[test]
fn the_absent_read_off_a_walk_is_fixed_unasked_with_a_question_mark() {
    for (body, fixed) in [
        ("  v = monster-[:Home]->.Title", "  v = monster-[:Home]->?.Title"),
        ("  v = \"${monster-[:Home]->.Title}\"", "  v = \"${monster-[:Home]->?.Title}\""),
        ("  s = monster-[:Home]->\n  v = s.Title", "  s = monster-[:Home]->\n  v = s?.Title"),
    ] {
        let found = told_of(&src(body));
        assert_eq!(found.len(), 1, "{body}: {found:#?}");
        let fix = found[0].fix.as_ref().unwrap_or_else(|| panic!("{body}: no fix"));
        assert_eq!((fix["safe"].as_bool(), fix["edits"].as_array().map(Vec::len), fix["edits"][0]["text"].as_str()), (Some(true), Some(1), Some("?")), "{body}");
        let at = &fix["edits"][0]["span"]["start"];
        let line = src(body).lines().nth(at["line"].as_u64().unwrap() as usize - 1).unwrap().to_string();
        let col = at["col"].as_u64().unwrap() as usize - 1;
        let after = src(body).replace(&line, &format!("{}?{}", &line[..col], &line[col..]));
        assert_eq!(after, src(fixed), "{body}");
        assert_eq!(said(fixed), Vec::<String>::new(), "{fixed}");
    }
}

/// A walk's count applies to a read of any depth, past a record the landing
/// holds in a field (`Extra`): over many a list, over one or none the field
/// that may be absent, over exactly one the field. Before, such a read drew
/// MOV_NAME_UNRESOLVED ('Extra' read as a name), and once that was cleared
/// it was typed as one text over every count. `?.` reads one field deep, so
/// over an edge that may be empty the remedy is a name tested first.
#[test]
fn a_read_past_a_held_record_carries_the_walk_s_count() {
    let rows = [
        ("  v = monster-[:@E]->.Extra.Owner", ("text[]", vec![]), ("text", vec!["MOV_ABSENT_REQUIRED"]), ("text", vec![])),
        ("  s = monster-[:@E]->\n  v = s.Extra.Owner", ("text[]", vec![]), ("text", vec!["MOV_ABSENT_REQUIRED"]), ("text", vec![])),
        ("  v = monster-[:@E]->-[:Site]->.Extra.Owner", ("text[]", vec![]), ("text", vec!["MOV_ABSENT_REQUIRED"]), ("text", vec![])),
    ];
    for (form, many, maybe, one) in rows {
        for (edge, (ty, drawn)) in [("Lair", many), ("Home", maybe), ("Den", one)] {
            let body = form.replace("@E", edge);
            assert_eq!(typed(&body), (Some(ty.to_string()), drawn.iter().map(|c| c.to_string()).collect()), "{body}");
        }
    }
    // Into a required field: a list is refused as any list is; one that may
    // be absent, as an absent value is.
    assert_eq!(codes("  write game-[:notes]-> { Title: monster-[:Lair]->.Extra.Owner }"), ["MOV_WRITE_FIELD_TYPE"]);
    assert_eq!(codes("  write game-[:notes]-> { Title: monster-[:Den]->.Extra.Owner }"), Vec::<String>::new());
    // Over an edge that may be empty: refused with the remedy in words and
    // the one form that works (no `?.`, which reads one field deep); the
    // form it prints checks clean.
    let drawn = said("  v = monster-[:Home]->.Extra.Owner");
    assert_eq!(
        drawn,
        ["MOV_ABSENT_REQUIRED 'monster-[:Home]->' may hold no record, and 'monster-[:Home]->.Extra.Owner' reads through it. Name the record and test the name first: `x = monster-[:Home]->`, then `exists(x)`, and read `x.Extra.Owner` where it holds one. (see handbook: front#maybe-absent)"]
    );
    assert_eq!(said("  x = monster-[:Home]->\n  if (exists(x)) {\n    write game-[:notes]-> { Title: x.Extra.Owner }\n  }"), Vec::<String>::new());
    // `?.` after the first field of a walk is read one field deep: not a way round.
    assert_eq!(codes("  v = monster-[:Home]->?.Extra.Owner"), ["MOV_EXPR_PARSE"]);
}

/// A name holds what it was bound to, and where "starts at one record"
/// cannot be shown the walk holds many. A second name for a block's records
/// (`ys = xs`) is as plural as the first (before, it was typed as one record
/// and `ys-[:Site]->.Title` as one text); so is a name bound to a walk held
/// in a name, a function's answer, a branch's pick and a field read off a
/// block's records.
#[test]
fn a_second_name_for_many_records_holds_many() {
    let blk = "  xs = monster-[n:Lair]-> {\n    return n\n  }\n";
    for (body, ty) in [
        (format!("{blk}  v = xs-[:Site]->.Title"), "text[]"),
        (format!("{blk}  ys = xs\n  v = ys-[:Site]->.Title"), "text[]"),
        (format!("{blk}  ys = xs\n  zs = ys\n  v = zs-[:Site]->.Title"), "text[]"),
        (format!("{blk}  ys = xs\n  v = ys-[:Site]->"), "Note[]"),
        (format!("{blk}  v = xs.Title"), "text[]"),
        (format!("{blk}  ys = xs\n  v = ys.Title"), "text[]"),
        (format!("{blk}  ys = flag ? xs : xs\n  v = ys-[:Site]->.Title"), "text[]"),
        ("  a = monster-[:Lair]->\n  b = a\n  v = b.Title".into(), "text[]"),
        ("  a = monster-[:Lair]->\n  b = a\n  v = b-[:Site]->.Title".into(), "text[]"),
        ("  a = monster-[:Lair]->\n  v = a-[:Site]->.Title".into(), "text[]"),
        ("  a = monster-[:Home]->\n  b = a\n  v = b?.Title".into(), "text | null"),
        // One record, perhaps none: `only` and `first` of the records.
        (format!("{blk}  v = only(xs)"), "Note | null"),
        (format!("{blk}  v = only(xs)?.Title"), "text | null"),
        (format!("{blk}  v = first(xs)"), "Note | null"),
    ] {
        assert_eq!(type_of(&body, "v").as_deref(), Some(ty), "{body}");
    }
    // The same through a block of its own and a branch: a list into one value.
    for body in [
        format!("{blk}  ys = xs\n  write game-[:notes]-> {{ Title: ys-[:Site]->.Title }}"),
        format!("{blk}  if (flag) {{\n    ys = xs\n    write game-[:notes]-> {{ Title: ys-[:Site]->.Title }}\n  }}"),
        "  monster-[n:Lair]-> {\n    ys = monster-[:Lair]->\n    write game-[:notes]-> { Title: ys-[:Site]->.Title }\n  }".to_string(),
    ] {
        assert_eq!(codes(&body), ["MOV_WRITE_FIELD_TYPE"], "{body}");
    }
    // And one record is one: a block's variable, a parameter, a name bound
    // to a walk that holds one.
    for (body, ty) in [
        ("  a = monster-[:Den]->\n  b = a\n  v = b-[:Site]->.Title", "text"),
        ("  a = monster-[:Den]->\n  b = a\n  v = b.Title", "text"),
        ("  v = monster-[:Den]->-[:Site]->.Title", "text"),
    ] {
        assert_eq!(type_of(body, "v").as_deref(), Some(ty), "{body}");
    }
    assert_eq!(codes("  monster-[n:Lair]-> {\n    write game-[:notes]-> { Title: n-[:Site]->.Title }\n  }"), Vec::<String>::new());
    assert_eq!(codes("  monster-[n:Home]-> {\n    write game-[:notes]-> { Title: n-[:Site]->.Title }\n  }"), Vec::<String>::new());
}

/// Where the walk cannot be spelled back (a WHERE, a LIMIT or a backwards
/// hop in it) the absence message names its remedy in words and prints no
/// code; where it can, every form it prints checks clean substituted.
#[test]
fn the_absent_read_message_prints_only_forms_that_check_clean() {
    let walk = "monster-[n:Home WHERE n.Title == \"a\"]->";
    let drawn = said(&format!("  v = {walk}.Title"));
    assert_eq!(
        drawn,
        ["MOV_ABSENT_REQUIRED this walk may hold no record, and '.Title' reads through it. Write ?. in place of the . (the read is absent when it holds none), or name the record and test the name first, then read 'Title' off the name. (The walk has a WHERE, a LIMIT or a backwards hop, so it cannot be spelled back here.) (see handbook: front#maybe-absent)"]
    );
    assert!(!drawn[0].contains('`'), "{drawn:?}");
    // The two remedies in words, written out, check clean.
    for body in [format!("  v = {walk}?.Title"), format!("  x = {walk}\n  if (exists(x)) {{\n    write game-[:notes]-> {{ Title: x.Title }}\n  }}")] {
        assert_eq!(said(&body), Vec::<String>::new(), "{body}");
    }
    // A read on past a held record: the same words, and no code.
    let deep = said(&format!("  v = {walk}.Extra.Owner"));
    assert_eq!(
        deep,
        ["MOV_ABSENT_REQUIRED this walk may hold no record, and '.Extra.Owner' reads through it. Name the record and test the name first, then read .Extra.Owner off the name where it holds one. (The walk has a WHERE, a LIMIT or a backwards hop, so it cannot be spelled back here.) (see handbook: front#maybe-absent)"]
    );
    assert!(!deep[0].contains('`'), "{deep:?}");
    assert_eq!(said(&format!("  x = {walk}\n  if (exists(x)) {{\n    write game-[:notes]-> {{ Title: x.Extra.Owner }}\n  }}")), Vec::<String>::new());
    // A walk that can be spelled prints it, and each form checks clean.
    let spelled = said("  v = monster-[:Home]->.Title");
    assert!(spelled[0].contains("`monster-[:Home]->?.Title`") && spelled[0].contains("`x = monster-[:Home]->`"), "{spelled:?}");
}

/// A LIMIT in the brackets of an edge that holds exactly one may leave none,
/// like a WHERE: typed as one or none. Without an order it is also refused
/// as any LIMIT is (MOV_LIMIT_NEEDS_ORDER).
#[test]
fn a_limit_on_an_edge_that_holds_exactly_one_may_leave_none() {
    assert_eq!(typed("  v = monster-[n:Den ORDER BY n.Title LIMIT 1]->"), (Some("Note | null".into()), vec![]));
    assert_eq!(typed("  v = monster-[n:Den ORDER BY n.Title LIMIT 1]->?.Title"), (Some("text | null".into()), vec![]));
    assert_eq!(codes("  v = monster-[n:Den ORDER BY n.Title LIMIT 1]->.Title"), ["MOV_ABSENT_REQUIRED"]);
    // A refusal says it once: into a required field the read draws one.
    assert_eq!(codes("  write game-[:notes]-> { Title: monster-[:Home]->.Title }"), ["MOV_ABSENT_REQUIRED"]);
    assert_eq!(codes("  write game-[:notes]-> { Title: monster-[n:Home WHERE n.Title == \"a\"]->.Title }"), ["MOV_ABSENT_REQUIRED"]);
    assert_eq!(codes("  write game-[:notes]-> { Title: monster-[:Home]->?.Title }"), ["MOV_ABSENT_REQUIRED"]);
    assert_eq!(codes("  v = monster-[n:Den LIMIT 1]->.Title"), ["MOV_LIMIT_NEEDS_ORDER", "MOV_ABSENT_REQUIRED"]);
    assert_eq!(typed("  v = monster-[n:Lair LIMIT 1]->"), (Some("Note[]".into()), vec!["MOV_LIMIT_NEEDS_ORDER".into()]));
}


/// `Text.join` of a field read off a walk: the remedy is chosen by the
/// walk's count. Over many each member is one record's field, written as
/// text over the walk's records; over one or none the field is the list, and
/// `map` goes over it. A list of text needs nothing. Each printed form
/// checks clean substituted.
#[test]
fn a_join_over_a_walk_read_names_the_remedy_its_count_needs() {
    for edge in ["Den", "Home"] {
        let opt = if edge == "Home" { "?" } else { "" };
        assert_eq!(said(&format!("  v = Text.join(monster-[h:{edge}]->{opt}.Scores, \",\")")), Vec::<String>::new());
    }
    for (edge, printed) in [
        ("Den", "Text.join(map(monster-[h:Den]->.Counts, (x) => Number.toText(x)), \",\")"),
        ("Home", "Text.join(map(monster-[h:Home]->?.Counts ?? [], (x) => Number.toText(x)), \",\")"),
    ] {
        let opt = if edge == "Home" { "?" } else { "" };
        let drawn = said(&format!("  v = Text.join(monster-[h:{edge}]->{opt}.Counts, \",\")"));
        assert_eq!(drawn.len(), 1, "{drawn:?}");
        assert!(drawn[0].contains(&format!("`{printed}`")), "{drawn:?}");
        assert_eq!(said(&format!("  v = {printed}")), Vec::<String>::new(), "{printed}");
    }
    // Over many: written as text over the walk's records.
    let drawn = said("  v = Text.join(monster-[h:Lair ORDER BY h.Title]->.Rank, \",\")");
    let printed = "Text.join(map(monster-[h:Lair ORDER BY h.Title]->, (h) => Number.toText(h.Rank)), \",\")";
    assert_eq!(drawn.len(), 1, "{drawn:?}");
    assert!(drawn[0].contains(&format!("`{printed}`")), "{drawn:?}");
    assert_eq!(said(&format!("  v = {printed}")), Vec::<String>::new(), "{printed}");
}

/// `"${m-[:Lair]->?.Title}"` over an edge that holds many is refused as the
/// plain read is, and `--all` offers the same fix: `only(` before the walk
/// and `)` after it, the `?.` already there. Applied, it checks clean.
#[test]
fn an_optional_read_over_many_in_text_has_the_same_fix() {
    for (written, fixed) in [
        ("  v = \"${monster-[:Lair]->?.Title}\"", "  v = \"${only(monster-[:Lair]->)?.Title}\""),
        ("  v = \"${monster-[:Lair]->.Title}\"", "  v = \"${only(monster-[:Lair]->)?.Title}\""),
    ] {
        let found = told_of(&src(written));
        assert_eq!(found.len(), 1, "{written}: {found:#?}");
        assert!(found[0].message.contains("`only(monster-[:Lair]->)?.Title`"), "{}", found[0].message);
        let fix = found[0].fix.as_ref().unwrap_or_else(|| panic!("{written}: no fix"));
        assert_eq!(fix["safe"].as_bool(), None, "never unasked: {written}");
        let source = src(written);
        let mut edits: Vec<(usize, String)> = fix["edits"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| {
                let at = &e["span"]["start"];
                let line: usize = source.lines().take(at["line"].as_u64().unwrap() as usize - 1).map(|l| l.len() + 1).sum();
                (line + at["col"].as_u64().unwrap() as usize - 1, e["text"].as_str().unwrap().to_string())
            })
            .collect();
        edits.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
        let mut after = source.clone();
        for (at, text) in edits {
            after.insert_str(at, &text);
        }
        assert_eq!(after, src(fixed), "{written}");
        assert_eq!(said(fixed), Vec::<String>::new(), "{fixed}");
    }
}

/// Where a walk starts decides its count: off a parameter typed as one
/// record or a block's variable it is the edge's; off a name that holds a
/// list of records (a function's answer, a walk's records) it is many.
#[test]
fn where_a_walk_starts_decides_its_count() {
    let with = |body: &str| {
        let source = format!("import {{ world }} from adapters\ngame = connect world\nfunction lairs(x: <game-[:Monster]->>) {{\n  return x-[:Lair]->\n}}\nfunction m(monster: <game-[:Monster]->>, flag: <boolean>, one: <game-[:notes]->>) {{\n{body}\n  return 1\n}}\n");
        let found = told_of(&source);
        let errors: Vec<String> = found.iter().filter(|d| d.severity.is_none()).map(|d| d.code.clone()).collect();
        let parsed = parse_program(&source, false).unwrap();
        let analysis = movement_checker::query::analyze(&parsed, &CatalogSnapshot::load(WORLD).unwrap(), options());
        let ty = analysis.resolve(Loc { line: body.lines().count() + 6, col: 3 }, "v").and_then(|id| analysis.type_text(id));
        (ty, errors)
    };
    // A parameter typed as one record.
    assert_eq!(with("  v = one-[:Site]->.Title"), (Some("text".into()), vec![]));
    assert_eq!(with("  v = one-[:Owner]->?.Title"), (Some("text | null".into()), vec![]));
    assert_eq!(with("  v = one-[:Team]->.Title"), (Some("text[]".into()), vec![]));
    // A function's answer that is a list of records, walked.
    assert_eq!(with("  ms = lairs(monster)\n  v = ms-[:Site]->.Title"), (Some("text[]".into()), vec![]));
    assert_eq!(with("  ms = lairs(monster)\n  v = ms.Title"), (Some("text[]".into()), vec![]));
    assert_eq!(with("  v = lairs(monster)-[:Site]->.Title").1, Vec::<String>::new());
    // A name bound to a name that holds one record, one that may hold none.
    assert_eq!(with("  a = monster-[:Den]->\n  b = a\n  v = b-[:Site]->.Title"), (Some("text".into()), vec![]));
    assert_eq!(with("  a = monster-[:Home]->\n  b = a\n  v = b.Title"), (Some("text".into()), vec!["MOV_ABSENT_REQUIRED".into()]));
}

/// A name that may be absent and is walked or read, and a field missing two
/// deep: each fault is drawn once, whatever the edge holds. A missing field
/// is the unknown property alone, over any count (the absence of the walk
/// is not drawn on top of it).
#[test]
fn a_missing_field_two_deep_is_the_unknown_property_alone() {
    for edge in ["Home", "Lair", "Den"] {
        for (read, said_of) in [("typo.Owner", "Note has no field 'typo'"), ("Extra.typo", "Info has no field 'typo'")] {
            let found = said(&format!("  v = monster-[:{edge}]->.{read}"));
            assert_eq!(found.len(), 1, "{edge} {read}: {found:#?}");
            assert!(found[0].starts_with(&format!("MOV_UNKNOWN_PROPERTY {said_of}")), "{edge} {read}: {found:#?}");
        }
    }
}

/// A deep read past a walk that may hold none, in a hop's WHERE as in a
/// block: the message says the whole read (it printed `'c-[:Owner]->.'`
/// for the WHERE: the chain's last name is lowered there as the edge's own
/// property).
#[test]
fn a_deep_read_off_a_walk_that_may_hold_none_names_its_read_in_a_where_too() {
    let in_where = said("  v = only(game-[c:notes WHERE c-[:Owner]->.Extra.Owner == \"a\"]->)");
    let in_block = said("  game-[c:notes]-> {\n    v = c-[:Owner]->.Extra.Owner\n  }");
    for found in [in_where, in_block] {
        assert_eq!(found, ["MOV_ABSENT_REQUIRED 'c-[:Owner]->' may hold no record, and 'c-[:Owner]->.Extra.Owner' reads through it. Name the record and test the name first: `x = c-[:Owner]->`, then `exists(x)`, and read `x.Extra.Owner` where it holds one. (see handbook: front#maybe-absent)"]);
    }
}

/// A walk with no name before it is refused for that (MOV_WALK_ROOTLESS)
/// before anything is read off it, so the absence message, which says a
/// walk "cannot be spelled back" for a WHERE, a LIMIT or a backwards hop,
/// is never drawn for one.
#[test]
fn a_walk_with_no_root_is_refused_as_that_and_no_absence_is_drawn() {
    for body in [
        "  v = only(game-[c:notes WHERE -[:Owner]->.Extra.Owner == \"a\"]->)",
        "  v = only(game-[c:notes WHERE -[:Owner]->.Title == \"a\"]->)",
        "  v = only(game-[c:notes WHERE -[:Owner]->?.Title == \"a\"]->)",
        "  monster-[:Home]-> {\n    v = -[:Owner]->.Title\n  }",
    ] {
        let found = codes(body);
        assert_eq!(found.first().map(String::as_str), Some("MOV_WALK_ROOTLESS"), "{body}");
        assert!(!found.contains(&"MOV_ABSENT_REQUIRED".to_string()), "{body}: {found:?}");
    }
    // The walk is read as a list, so a comparison with one value would add a second refusal: a
    // follow on of the first, whose membership form is rootless too. One fault, one diagnostic.
    assert_eq!(codes("  v = only(game-[c:notes WHERE -[:Owner]->.Title == \"a\"]->)"), ["MOV_WALK_ROOTLESS"]);
    assert_eq!(codes("  v = only(game-[c:notes WHERE -[:Owner]->.Title != \"a\"]->)"), ["MOV_WALK_ROOTLESS"]);
    // Keyed on that refusal being drawn, wherever the comparison stands.
    for body in ["  v = -[:Lair]->.Title == \"a\"", "  if (-[:Lair]->.Title == \"a\") {\n    v = 1\n  }", "  v = only(game-[c:notes WHERE -[:Team]->.Title == \"a\"]->)"] {
        assert_eq!(codes(body), ["MOV_WALK_ROOTLESS"], "{body}");
    }
}

/// A read off an edge that holds one or none is refused once wherever it
/// stands: an argument, a comparison, an `if` condition, a condition's arm.
#[test]
fn a_read_off_an_edge_that_may_hold_none_is_refused_once_wherever_it_stands() {
    for body in [
        "  v = Text.lower(monster-[:Home]->.Title)",
        "  v = monster-[:Home]->.Title == \"a\"",
        "  v = monster-[:Home]->.Title == \"a\" ? 1 : 2",
        "  v = Text.lower(monster-[:Home]->.Title) == \"a\"",
        "  v = flag ? monster-[:Home]->.Title : \"x\"",
        "  if (monster-[:Home]->.Title == \"a\") {\n    v = 1\n  }",
        "  if (monster-[:Home]->.Rank > 1) {\n    v = 1\n  }",
    ] {
        assert_eq!(codes(body), ["MOV_ABSENT_REQUIRED"], "{body}");
    }
}

/// A walk off a name that holds one record that may be absent
/// (`only(xs)`, `first(xs)`), off a closure's parameter, and off a name
/// bound in one branch only.
#[test]
fn a_walk_off_a_name_bound_to_one_record_that_may_be_absent() {
    let guard = "'x' may be absent, and a walk inside an expression off a record that is not there fails the run. Guard the walk: 'if (x != null) { … }'. (see handbook: front#maybe-absent)";
    for pick in ["only(monster-[:Lair]->)", "only(monster-[:Home]->)"] {
        assert_eq!(said(&format!("  x = {pick}\n  v = x-[:Site]->.Title")), [format!("MOV_ABSENT_REQUIRED {guard}")], "{pick}");
        // Walked off the name once it is tested, the walk is the edge's: one.
        assert_eq!(said(&format!("  x = {pick}\n  if (x != null) {{\n    v = x-[:Site]->.Title\n    write game-[:notes]-> {{ Title: v }}\n  }}")), Vec::<String>::new(), "{pick}");
    }
    // `first` of records in no order is refused for that, and the walk off it for its absence.
    assert_eq!(codes("  x = first(monster-[:Lair]->)\n  v = x-[:Site]->.Title"), ["MOV_FOLD_NEEDS_ORDER", "MOV_ABSENT_REQUIRED"]);
    // A second name for the same record may be absent as the first is.
    assert_eq!(codes("  x = only(monster-[:Lair]->)\n  y = x\n  v = y-[:Site]->.Title"), ["MOV_ABSENT_REQUIRED"]);
    // A closure's parameter is one record: its edge's count decides.
    assert_eq!(codes("  v = map(monster-[:Lair]->, (x) => x-[:Site]->.Title)"), Vec::<String>::new());
    assert_eq!(type_of("  v = map(monster-[:Lair]->, (x) => x-[:Site]->.Title)", "v").as_deref(), Some("text[]"));
    assert_eq!(codes("  v = map(monster-[:Lair]->, (x) => x-[:Owner]->.Title)"), ["MOV_ABSENT_REQUIRED"]);
    // A name bound inside one branch is no name outside it.
    assert_eq!(codes("  if (flag) {\n    x = monster-[:Den]->\n  }\n  v = x-[:Site]->.Title"), ["MOV_NAME_UNRESOLVED"]);
    assert_eq!(codes("  if (flag) {\n    x = monster-[:Den]->\n  }\n  v = x.Title"), ["MOV_NAME_UNRESOLVED"]);
}

/// A name bound by anything but `only(…)` (a condition, a function's
/// answer) that is typed as a record that may be absent is refused where it
/// is read or walked from, as `only(walk)` is: the absence rule reads the
/// name's type, not how it was bound.
#[test]
fn a_name_typed_as_a_record_that_may_be_absent_is_refused_whatever_bound_it() {
    let refused = "MOV_ABSENT_REQUIRED";
    for bound in [
        "  x = only(monster-[:Lair]->)\n",
        "  x = flag ? only(monster-[:Lair]->) : null\n",
        "  x = flag ? null : only(monster-[:Lair]->)\n",
        "  x = flag ? only(monster-[:Lair]->) : only(monster-[:Home]->)\n",
        "  x = coalesce(only(monster-[:Lair]->), only(monster-[:Home]->))\n",
        "  x = monster-[:Home]->\n  xs = monster-[:Lair]->\n  y = flag ? x : only(xs)\n",
    ] {
        let name = if bound.contains("y =") { "y" } else { "x" };
        assert_eq!(type_of(&format!("{bound}  v = {name}"), "v").as_deref().map(|t| t.contains("null")), Some(true), "{bound}");
        for read in ["Title", "Extra.Owner", "-[:Site]->.Title", "-[:Site]->"] {
            let join = if read.starts_with('-') { "" } else { "." };
            let found = codes(&format!("{bound}  v = {name}{join}{read}"));
            assert_eq!(found, [refused], "{bound}{read}");
        }
    }
    // A name bound by a function that answers a record or nothing.
    let answer = "function find(m: <game-[:Monster]->>, flag: <boolean>) {\n  return flag ? only(m-[:Lair]->) : null\n}\n";
    let source = |body: &str| format!("import {{ world }} from adapters\ngame = connect world\n{answer}function use(monster: <game-[:Monster]->>, flag: <boolean>) {{\n  x = find(monster, flag)\n{body}\n  return 1\n}}\n");
    let of = |body: &str| told_of(&source(body)).into_iter().filter(|d| d.severity.is_none()).map(|d| d.code).collect::<Vec<_>>();
    assert_eq!(of("  v = x.Title"), [refused]);
    assert_eq!(of("  v = x?.Title"), Vec::<String>::new());
    assert_eq!(of("  if (exists(x)) {\n    v = x.Title\n  }"), Vec::<String>::new());
}

/// The forms that clear it: a test of the name in an `if` or on the left of
/// `&&`, an early exit on `x == null`, and `?.`. `coalesce` with a record
/// that is never absent is no record that may be absent.
#[test]
fn a_name_typed_as_a_record_that_may_be_absent_is_read_once_it_is_proved_present() {
    let bound = "  x = flag ? only(monster-[:Lair]->) : null\n";
    for body in [
        "  v = x?.Title",
        "  if (exists(x)) {\n    v = x.Title\n    w = x.Extra.Owner\n    z = x-[:Site]->.Title\n  }",
        "  if (x != null) {\n    v = x.Title\n    w = x.Extra.Owner\n    z = x-[:Site]->.Title\n  }",
        "  if (x == null) {\n    return 0\n  }\n  v = x.Title\n  z = x-[:Site]->.Title",
        "  v = exists(x) && x.Title == \"a\"",
        "  v = x != null ? x.Title : \"none\"",
    ] {
        assert_eq!(codes(&format!("{bound}{body}")), Vec::<String>::new(), "{body}");
    }
    assert_eq!(type_of("  x = coalesce(only(monster-[:Lair]->), only(monster-[:Den]->))\n  v = x", "v").as_deref(), Some("Note"));
    assert_eq!(codes("  x = coalesce(only(monster-[:Lair]->), only(monster-[:Den]->))\n  v = x.Title"), Vec::<String>::new());
    // A test of the name does not clear another name for another record.
    assert_eq!(codes(&format!("{bound}  y = flag ? only(monster-[:Lair]->) : null\n  if (exists(x)) {{\n    v = y.Title\n  }}")), ["MOV_ABSENT_REQUIRED"]);
}

/// More forms that narrow, or do not: a negated test with an early exit, a
/// `fail`, the else arm of a test of absence; an `||` after `exists(x)`
/// does not narrow its right side (it runs where `x` is absent), and a
/// test in the `if` does not reach its else arm. A name cannot be bound
/// again inside the guard.
#[test]
fn a_name_that_may_be_absent_is_narrowed_by_these_forms_and_not_by_those() {
    let bound = "  x = flag ? only(monster-[:Lair]->) : null\n";
    for (body, expected) in [
        ("  if (!exists(x)) {\n    return 0\n  }\n  v = x.Title", vec![]),
        ("  if (x == null) {\n    fail(\"none\")\n  }\n  v = x.Title", vec![]),
        ("  if (x == null) {\n    v = 1\n  } else {\n    v = x.Title\n  }", vec![]),
        ("  if (exists(x)) {\n    v = 1\n  } else {\n    v = x.Title\n  }", vec!["MOV_ABSENT_REQUIRED"]),
        ("  v = exists(x) || x.Title == \"a\"", vec!["MOV_ABSENT_REQUIRED"]),
        ("  v = x == null || x.Title == \"a\"", vec![]),
        ("  if (exists(x)) {\n    x = flag ? only(monster-[:Lair]->) : null\n    v = x.Title\n  }", vec!["MOV_SHADOWED_NAME", "MOV_REBOUND_NAME", "MOV_ABSENT_REQUIRED"]),
    ] {
        assert_eq!(codes(&format!("{bound}{body}")), expected, "{body}");
    }
}

/// A name that may hold a record of one of two positions, or nothing,
/// however its conditions nest, is refused where it is read unguarded, as
/// the same choice written flat is.
#[test]
fn a_name_that_may_hold_records_of_two_positions_or_nothing_is_refused_unguarded() {
    for x in [
        "flag ? only(monster-[:Lair]->) : only(monster-[:Lair]->-[:Keeper]->)",
        "flag ? only(monster-[:Lair]->) : (flag ? only(monster-[:Lair]->-[:Keeper]->) : null)",
        "flag ? (flag ? only(monster-[:Lair]->) : null) : only(monster-[:Lair]->-[:Keeper]->)",
        "flag ? monster-[:Den]-> : (flag ? monster-[:Den]->-[:Keeper]-> : null)",
    ] {
        assert_eq!(type_of(&format!("  x = {x}\n  v = x"), "v").as_deref(), Some("Note | Monster | null"), "{x}");
        assert_eq!(codes(&format!("  x = {x}\n  v = x.Name")), ["MOV_ABSENT_REQUIRED", "MOV_UNKNOWN_PROPERTY"], "{x}");
        assert_eq!(codes(&format!("  x = {x}\n  if (exists(x)) {{\n    v = x.Name\n  }}")), ["MOV_UNKNOWN_PROPERTY"], "{x}");
    }
    // One position nested the same way.
    let x = "flag ? only(monster-[:Lair]->) : (flag ? only(monster-[:Lair]->) : null)";
    assert_eq!(codes(&format!("  x = {x}\n  v = x.Title")), ["MOV_ABSENT_REQUIRED"]);
    assert_eq!(codes(&format!("  x = {x}\n  v = x?.Title")), Vec::<String>::new());
}

/// An update in place refuses the absent value written into a required
/// field, as a create does; a field that is not required takes it.
#[test]
fn an_update_refuses_null_in_a_required_field_as_a_create_does() {
    let world = WORLD.replace("\"resultShape\":{\"externalId\":\"text\"}}}}}}", "\"resultShape\":{\"externalId\":\"text\"}}},\"supportsInPlaceUpdate\":true}}}");
    assert_ne!(world, WORLD);
    let codes = |body: &str| -> Vec<String> {
        check_source(&src(body), &CatalogSnapshot::load(&world).unwrap(), options()).unwrap().into_iter().filter(|d| d.severity.is_none()).map(|d| d.code).collect()
    };
    let update = |fields: &str| format!("  monster-[n:Den]-> {{\n    write n {{ {fields} }}\n  }}");
    for fields in ["Title: null", "Title: first([])"] {
        assert_eq!(codes(&update(fields)), ["MOV_ABSENT_REQUIRED"], "{fields}");
    }
    assert_eq!(codes("  write game-[:notes]-> { Title: null }"), ["MOV_ABSENT_REQUIRED"]);
    for fields in ["Body: null", "Title: \"a\""] {
        assert_eq!(codes(&update(fields)), Vec::<String>::new(), "{fields}");
    }
}


/// A walk's order across its hops: a hop that lands on at most one record
/// off each keeps the order the hops before it gave; a hop that holds many
/// after hops in no order leaves the walk in no order, ordered itself or
/// not; otherwise the walk has the hop's own order.
#[test]
fn a_walk_s_order_is_kept_by_a_hop_that_lands_on_one_and_lost_after_one_in_no_order() {
    for (walk, clean) in [
        ("monster-[n:Lair ORDER BY n.Title]->-[:Site]->.Title", true),
        ("monster-[n:Lair ORDER BY n.Title]->-[:Owner]->?.Title", true),
        ("monster-[n:Lair ORDER BY n.Title]->-[t:Team ORDER BY t.Title]->.Title", true),
        ("monster-[:Den]->-[t:Team ORDER BY t.Title]->.Title", true),
        ("monster-[n:Lair ORDER BY n.Title]->-[:Team]->.Title", false),
        ("monster-[:Lair]->-[t:Team ORDER BY t.Title]->.Title", false),
        ("monster-[:Den]->-[:Team]->.Title", false),
    ] {
        let found = codes(&format!("  v = first({walk})"));
        assert_eq!(found.is_empty(), clean, "{walk}: {found:?}");
        if !clean {
            assert_eq!(found, ["MOV_FOLD_NEEDS_ORDER"], "{walk}");
        }
    }
    // The hop named is the one that lost the order.
    assert!(said("  v = first(monster-[:Lair]->-[t:Team ORDER BY t.Title]->.Title)")[0].contains("'Lair' comes back in no particular order"));
}

/// What follows from a walk with no root is dropped by where that walk is,
/// not by what else is written near it: a comparison of a rooted list with a
/// value, on the same line as a rootless walk, is a fault of its own and stays.
#[test]
fn a_refused_rootless_walk_drops_only_the_comparison_it_is_part_of() {
    assert_eq!(codes("  v = -[:Lair]->.Title == \"a\""), ["MOV_WALK_ROOTLESS"]);
    assert_eq!(codes("  v = (-[:Lair]->.Title == \"a\") && monster-[:Lair]->.Title == \"b\""), ["MOV_WALK_ROOTLESS", "MOV_COMPARE_TYPE_MISMATCH"]);
    assert_eq!(codes("  v = monster-[:Lair]->.Title == \"b\" && (-[:Lair]->.Title == \"a\")"), ["MOV_WALK_ROOTLESS", "MOV_COMPARE_TYPE_MISMATCH"]);
    assert_eq!(codes("  v = only(game-[c:notes WHERE -[:Owner]->.Title == \"a\" && c.Counts == 1]->)"), ["MOV_WALK_ROOTLESS", "MOV_COMPARE_TYPE_MISMATCH"]);
    // The same comparison written twice: each walk is refused, each follow-on dropped.
    assert_eq!(codes("  v = (-[:Lair]->.Title == \"a\") && (-[:Lair]->.Title == \"a\")"), ["MOV_WALK_ROOTLESS", "MOV_WALK_ROOTLESS"]);
}

/// `?.` off a record that may be absent, a walk over one or none or a name
/// bound to one, is the field or absent; `.` off it is refused.
#[test]
fn a_question_dot_read_off_a_record_that_may_be_absent_may_be_absent() {
    for (bound, record) in [("", "monster-[:Home]->"), ("  x = flag ? only(monster-[:Lair]->) : null\n", "x")] {
        let told = said(&format!("{bound}  y: <text> = {record}?.Title"));
        assert!(told.len() == 1 && told[0].starts_with("MOV_BINDING_TYPE") && told[0].contains("may be absent"), "{record}: {told:?}");
        assert_eq!(said(&format!("{bound}  y: <text> = {record}?.Title ?? \"none\"")), Vec::<String>::new(), "{record}");
        assert_eq!(codes(&format!("{bound}  y = {record}.Title")), ["MOV_ABSENT_REQUIRED"], "{record}");
    }
}
