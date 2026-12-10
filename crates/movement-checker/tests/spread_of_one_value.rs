//! A spread (`[...x]`) takes a list. One value is refused with
//! MOV_LIST_SPREAD_NOT_A_LIST: a text, a record, a read over an edge that
//! holds exactly one record, and a value that may be absent as well (which
//! draws the absence rule for it too, as a second fault). A list is clean;
//! a list that may be absent is refused as absent.

#[path = "support/places.rs"]
mod places;
use movement_parser::catalog::types::CatalogSnapshot;
use places::{check_source, options};

const WORLD: &str = include_str!("fixtures/list_world.json");

const BEFORE: &str = "import { world } from adapters\ngame = connect world\nfunction m(monster: <game-[:Monster]->>, flag: <boolean>) {\n  ys = Text.split(\"a,b\", \",\")\n  d = only(monster-[:Den]->)\n  tx = \"a\"\n";

fn codes(body: &str) -> Vec<String> {
    let source = format!("{BEFORE}{body}\n  return 1\n}}\n");
    check_source(&source, &CatalogSnapshot::load(WORLD).unwrap(), options()).unwrap_or_else(|e| panic!("{source}: {e:?}")).into_iter().map(|d| d.code).collect()
}

const NOT_A_LIST: &str = "MOV_LIST_SPREAD_NOT_A_LIST";
const ABSENT: &str = "MOV_ABSENT_REQUIRED";

#[test]
fn a_spread_of_one_value_is_refused() {
    for (body, drawn) in [
        // One text, in a name, a field read and an edge that holds exactly one record.
        ("  v = [...tx]", vec![NOT_A_LIST]),
        ("  v = [...d.Title]", vec![NOT_A_LIST]),
        ("  v = [...monster-[:Den]->.Title]", vec![NOT_A_LIST]),
        ("  v = [\"a\", ...monster-[:Den]->.Title]", vec![NOT_A_LIST]),
        ("  write game-[:notes]-> { Title: \"t\", Tags: [...monster-[:Den]->.Title] }", vec![NOT_A_LIST]),
        // One record.
        ("  v = [...d]", vec![NOT_A_LIST]),
        // One value that may be absent: not a list, and absent.
        ("  v = [...d.Body]", vec![ABSENT, NOT_A_LIST]),
        // A list that may be absent: refused as absent.
        ("  v = [...d.MaybeTags]", vec![ABSENT]),
    ] {
        assert_eq!(codes(body), drawn, "{body}");
    }
}

#[test]
fn a_spread_of_a_list_is_clean() {
    for body in [
        "  v = [...ys]",
        "  v = [\"a\", ...ys, \"b\"]",
        "  v = [...monster-[:Lair]->.Title]",
        "  v = [...monster-[:Lair]->]",
        "  v = [...[\"a\", \"b\"]]",
        "  v = [...[]]",
        "  v = [...(d.MaybeTags ?? [])]",
        "  v = [...(d.MaybeTags ?? ys)]",
    ] {
        assert_eq!(codes(body), Vec::<String>::new(), "{body}");
    }
}
