//! Whether a source applies the whole of a hop's WHERE (what decides if the
//! engine sends the hop's LIMIT to the module), beside what the gate says of
//! the same WHERE. The gate asks "is there anything the source can narrow
//! by", so it is generous; the limit asks "does the source apply all of it",
//! so it is strict. One catalog: `A` declares `eq`, `gte` and `in`, `B`
//! declares `eq` and `gte`, the text `T` declares `eq` and `neq`, the list
//! `L` declares `contains`, `C` declares nothing. The program holds `v` a
//! number, `vs` a list of numbers, `flag` a boolean: the engine puts in `v`
//! and `vs` as values before it decides.

use movement_checker::families::walks::{Sent, source_applies_where};
use movement_checker::{CheckOptions, Diagnostic};
use movement_parser::catalog::types::CatalogSnapshot;
use movement_parser::lowering::expression::{Expression, TraversalStep};

const CATALOG: &str = r#"{"adapters":{
  "store":{"canFire":false,"constructionArgs":[],"schemas":{"":{"positions":{
    "Item":{"properties":{"A":"number","B":"number","C":"number","T":"text","L":{"kind":"list","of":"text"}},
      "edges":{},
      "propertyCapabilities":{"A":{"filterOperators":["eq","gte","in"]},"B":{"filterOperators":["eq","gte"]},"T":{"filterOperators":["eq","neq"]},"L":{"filterOperators":["contains"]},"C":{}}}},
    "collections":{"Items":{"target":"Item","capability":{"filter":"native","supportsLimit":true}}},
    "writableRoots":{}}}}
},"credentials":{},"plugins":{}}"#;

/// What the gate draws for `store-[x:Items WHERE <filter> LIMIT 5]->`.
fn gate(filter: &str) -> Vec<String> {
    let source = format!(
        "import {{ store as store_module }} from adapters; store = connect store_module; function reads(v: <number>, vs: <number[]>, flag: <boolean>) {{\n  xs = store-[x:Items WHERE {filter} LIMIT 5]->\n}}\n"
    );
    let catalog = CatalogSnapshot::load(CATALOG).unwrap();
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    let found: Vec<Diagnostic> = movement_checker::check_source(&source, &catalog, options).unwrap_or_else(|e| panic!("{source}: {e:?}"));
    found.into_iter().filter(|d| d.code.starts_with("MOV_HOP_FILTER_")).map(|d| d.code.to_string()).collect()
}

/// Whether the source applies the whole of `filter`.
fn applied_whole(filter: &str) -> bool {
    let walk = movement_checker::slots::expression_of_text(&format!("store-[x:Items WHERE {filter} LIMIT 5]->")).unwrap();
    let Expression::Traverse { steps, .. } = walk else { panic!("a walk") };
    let TraversalStep::Edge(step) = &steps[0] else { panic!("an edge step") };
    let catalog = CatalogSnapshot::load(CATALOG).unwrap();
    let schema = &catalog.adapters["store"].schemas[""];
    let held = |leaf: &Expression| match leaf {
        Expression::Property { property_type_id: name, field_only: false } | Expression::EdgeProperty { property_type_id: name, field_only: false } => match name.as_str() {
            "v" => Some(Sent::Value),
            "vs" => Some(Sent::List),
            _ => None,
        },
        _ => None,
    };
    source_applies_where(schema.collections["Items"].capability.as_ref(), step.expression_filter.as_deref().unwrap(), Some(&schema.positions["Item"]), &held)
}

/// (the WHERE, what the gate draws, whether the source applies all of it)
#[test]
fn the_limit_waits_for_a_where_the_source_applies_whole_and_the_gate_is_unchanged() {
    let residual = vec!["MOV_HOP_FILTER_RESIDUAL".to_string()];
    let table: Vec<(&str, Vec<String>, bool)> = vec![
        ("x.A == 1", vec![], true),
        ("x.A == 1 AND x.B >= 2", vec![], true),
        // Any OR: one of several values is `IN`.
        ("x.A == 1 OR x.A == 2", vec![], false),
        (r#"List.includes(x.L, "a") OR List.includes(x.L, "b")"#, vec![], false),
        ("x.A IN [1, 2]", vec![], true),
        ("x.A == 1 OR x.B == 2", vec![], false),
        ("NOT (x.A == 1)", vec![], false),
        ("x.A == 1 AND NOT (x.B == 2)", vec![], false),
        ("x.A == 1 AND x.C == 3", residual.clone(), false),
        ("x.A + 1 > 3", vec![], false),
        ("x.A == x.B", vec![], false),
        ("x.A >= 2 OR x.A == 1", vec![], false),
        ("(flag ? x.A == 1 : x.A == 2)", vec![], false),
        ("x.A == v", vec![], true),
        // What the module is sent once the engine has put in the scope's
        // values: a written value or a list of them, never null.
        ("x.A IN vs", vec![], true),
        ("x.A IN [v, 2]", vec![], true),
        (r#"x.T == "${v}""#, vec![], false),
        (r#"x.T == (flag ? "a" : "none")"#, vec![], false),
        (r#"x.T != "one" AND x.T != "${v}""#, vec![], false),
        ("x.A == v + 1", vec![], false),
        ("x.A == NULL", vec![], false),
        ("x.A IN [1, NULL]", vec![], false),
    ];
    for (filter, drawn, whole) in table {
        assert_eq!((gate(filter), applied_whole(filter)), (drawn, whole), "{filter}");
    }
}

/// An edge that declares no capability, or filters natively over a landing
/// that declares no field it filters by, is not known to apply the whole
/// WHERE: the engine applies it, and the limit with it.
#[test]
fn a_source_that_declares_no_filter_ability_applies_no_where_whole() {
    let walk = movement_checker::slots::expression_of_text("store-[x:Items WHERE x.A == 1 LIMIT 5]->").unwrap();
    let Expression::Traverse { steps, .. } = walk else { panic!("a walk") };
    let TraversalStep::Edge(step) = &steps[0] else { panic!("an edge step") };
    let filter = step.expression_filter.as_deref().unwrap();
    let catalog = CatalogSnapshot::load(CATALOG).unwrap();
    let schema = &catalog.adapters["store"].schemas[""];
    let native = schema.collections["Items"].capability.as_ref();
    let mut undeclared = schema.positions["Item"].clone();
    undeclared.property_capabilities = None;
    let held = |_: &Expression| None;
    assert!(!source_applies_where(None, filter, Some(&schema.positions["Item"]), &held), "no capability");
    assert!(!source_applies_where(native, filter, Some(&undeclared), &held), "native over a landing that declares nothing");
    assert!(!source_applies_where(native, filter, None, &held), "native over an unknown landing");
}
