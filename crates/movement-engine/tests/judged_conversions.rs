//! 0.17's conversions (`Number.toText`, `Boolean.toText`, `DateTime.parse`,
//! `DateTime.toDate`, `DateTime.format`) in a block head's WHERE over a
//! listenable edge: each checks clean in a listen's head and a wait's, and
//! the listen's judge evaluates it on the arriving record (a wait's WHERE is
//! the run's own evaluation: the embed end to end tests run one).

use movement_checker::CheckOptions;
use movement_checker::answer::check_answer;
use movement_engine::listen_judge::{ArrivedRecord, Judging, PlanArrival, PluginAnswers, judge_arrival};
use movement_parser::catalog::types::CatalogSnapshot;
use movement_parser::listen_plan::ListenPlan;
use serde_json::{Value as Json, json};

const CATALOG: &str = r#"{"adapters":{"shop":{"canFire":true,"constructionArgs":[],"schemas":{"":{"positions":{
  "Order":{"properties":{"Amount":"number","Done":"boolean","At":"datetime","Note":"text"},
    "edges":{"Replies":{"target":"Order","readable":false,"listenable":true,"delivery":"connection"}}}},
  "collections":{"Orders":{"target":"Order","listenable":true,"delivery":"connection"}},"writableRoots":{}}}}
},"credentials":{},"plugins":{}}"#;

const PRELUDE: &str = "import { shop } from adapters\nco = connect shop\nfunction took(o: <co-[:Order]->>) { return 1 }\nlisten to co-[:Orders]-> fire took\n";

/// An arrival every predicate holds for (`At` is the 13th in UTC, at
/// 04:30; `Note` a date and time written with a space), and one each fails.
const MATCHING: &str = r#"{"Amount":2,"Done":true,"At":"2026-03-12T23:30:00-05:00","Note":"2026-03-12 10:00"}"#;
const FAILING: &str = r#"{"Amount":3,"Done":false,"At":"2026-03-12T10:00:00Z","Note":"soon"}"#;

fn checked(source: &str) -> (Vec<String>, Vec<ListenPlan>) {
    let source = format!("{PRELUDE}{source}");
    let program = movement_parser::stmt::parse_program(&source, false).unwrap_or_else(|e| panic!("{source}: {}", e.message));
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_engine::env_services::EnvZones };
    let answer = check_answer(&program, &CatalogSnapshot::load(CATALOG).unwrap(), options);
    let codes = answer.diagnostics.iter().filter(|d| d.severity.is_none()).map(|d| d.code.clone()).collect();
    (codes, answer.listens)
}

fn verdict(plan: &ListenPlan, fields: &str) -> Json {
    let fields: Json = serde_json::from_str(fields).unwrap();
    let arrival = PlanArrival { edge: "Orders".into(), key: None, landing: ArrivedRecord { record_type: Some("Order".into()), fields, unknown: Vec::new() }, parents: Vec::new(), taken_applied: false, scoped: false };
    serde_json::to_value(judge_arrival(plan, &arrival, Judging { now_ms: 0.0, answers: &PluginAnswers::default() })).unwrap()
}

#[test]
fn each_conversion_checks_in_a_listen_and_a_wait_head_and_is_judged_in_a_listen() {
    let filters = [
        "Number.toText(o.Amount) == \"2\"",
        "Boolean.toText(o.Done) == \"true\"",
        "DateTime.format(DateTime.parse(o.Note), \"HH:mm\") == \"10:00\"",
        "DateTime.toDate(o.At) == Date.parse(\"2026-03-13\")",
        "DateTime.format(o.At, \"HH:mm\") == \"04:30\"",
    ];
    for filter in filters {
        let (codes, plans) = checked(&format!("listen to co-[o:Orders WHERE {filter}]-> fire took\n"));
        assert_eq!(codes, Vec::<String>::new(), "listen `{filter}`");
        let plan = plans.iter().find(|p| p.hops[0].alias.as_deref() == Some("o")).unwrap_or_else(|| panic!("listen `{filter}`: no plan"));
        assert_eq!((verdict(plan, MATCHING), verdict(plan, FAILING)), (json!({"fires": true}), json!({"skips": 0})), "listen `{filter}`");
        let wait = format!("function go(p: <co-[:Order]->>) {{\n  r = await new p-[o:Replies WHERE {filter}]->\n  return 1\n}}\nlisten to co-[:Orders]-> fire go\n");
        let (codes, _) = checked(&wait);
        assert_eq!(codes, Vec::<String>::new(), "wait `{filter}`");
    }
}

/// The old call's plan: a listen on `Orders` whose hop's checked part is
/// `filter`, as the checker plans a filter no module takes (the old call,
/// which this release refuses, judged as a plan pinned before it was).
fn plan_checking(filter: &str) -> ListenPlan {
    let tree = movement_parser::expr::parse_expression(filter).unwrap_or_else(|e| panic!("{filter}: {e:?}"));
    let lowered = movement_parser::lowering::lower_expression(&tree, filter).unwrap_or_else(|e| panic!("{filter}: {e:?}"));
    let hop = json!({ "edge": "Orders", "from": "", "to": "Order", "alias": "o", "checked": lowered, "judged": "arrival" });
    serde_json::from_value(json!({ "movement": "took", "connection": "co", "adapter": "shop", "hops": [hop] })).unwrap()
}

/// 0.17's rewrites of `Number.parse` and the retired `Date.from` and
/// `DateTime.from`, in a listen's head: the old call (refused now, judged
/// as a plan pinned before) and its rewrite (checked clean, in a wait's
/// head too) give each arrival the same verdict, except where the rewrite
/// is asked: `DateTime.from` of a date and time compared the instant
/// written again in UTC, the value itself is compared as it is held, and
/// `Number.parse` of an infinite number (which no arrival carries) was
/// absent.
#[test]
fn a_rewritten_conversion_in_a_listen_head_is_judged_as_the_old_call() {
    let arrivals = [
        MATCHING,
        FAILING,
        r#"{"Amount":2,"Done":true,"At":"2026-03-13T04:30:00.000Z","Note":"2026-03-12"}"#,
        r#"{"Amount":null,"Done":null,"At":null,"Note":null}"#,
        r#"{"Amount":2,"Done":true,"At":"2026-03-12T23:30:00-05:00","Note":"12 March 2026"}"#,
    ];
    for (old, new, same) in [
        ("(Number.parse(o.Amount) ?? 0) == 2", "(o.Amount ?? 0) == 2", true),
        ("Date.from(o.At) == Date.parse(\"2026-03-13\")", "DateTime.toDate(o.At) == Date.parse(\"2026-03-13\")", true),
        ("Date.from(o.Note) == Date.parse(\"2026-03-12\")", "DateTime.toDate(DateTime.parse(o.Note)) == Date.parse(\"2026-03-12\")", true),
        ("DateTime.from(o.Note) == DateTime.parse(\"2026-03-12T10:00:00Z\")", "DateTime.parse(o.Note) == DateTime.parse(\"2026-03-12T10:00:00Z\")", true),
        ("DateTime.from(o.At) == DateTime.parse(\"2026-03-13T04:30:00Z\")", "o.At == DateTime.parse(\"2026-03-13T04:30:00Z\")", false),
    ] {
        let listen = |filter: &str| checked(&format!("listen to co-[o:Orders WHERE {filter}]-> fire took\n"));
        let wait = format!("function go(p: <co-[:Order]->>) {{\n  r = await new p-[o:Replies WHERE {new}]->\n  return 1\n}}\nlisten to co-[:Orders]-> fire go\n");
        assert_ne!(listen(old).0, Vec::<String>::new(), "`{old}` is refused");
        let (codes, plans) = listen(new);
        assert_eq!(codes, Vec::<String>::new(), "`{new}`");
        assert_eq!(checked(&wait).0, Vec::<String>::new(), "wait `{new}`");
        let now = plans.into_iter().find(|p| p.hops[0].alias.as_deref() == Some("o")).unwrap_or_else(|| panic!("`{new}`: no plan"));
        let was = plan_checking(old);
        let verdicts: Vec<(Json, Json)> = arrivals.iter().map(|a| (verdict(&was, a), verdict(&now, a))).collect();
        assert_eq!(verdicts.iter().all(|(a, b)| a == b), same, "`{old}` against `{new}`: {verdicts:?}");
    }
}

/// Postgres writes a timestamp with a time zone as `2026-03-12 10:00:30+01`
/// (a space, and an offset of hours alone). A listen's head that parses
/// such texts and compares the instants judges an arrival by the time of
/// day and the offset, which the date alone does not carry.
#[test]
fn a_postgres_timestamp_is_compared_as_an_instant() {
    let filter = "DateTime.parse(o.Note) == DateTime.parse(\"2026-03-12 01:00:30-08\") && DateTime.parse(o.Note) != DateTime.parse(\"2026-03-12 10:00:30-08\")";
    let (codes, plans) = checked(&format!("listen to co-[o:Orders WHERE {filter}]-> fire took\n"));
    assert_eq!(codes, Vec::<String>::new());
    let plan = plans.iter().find(|p| p.hops[0].alias.as_deref() == Some("o")).expect("a plan");
    let arrival = |note: &str| format!(r#"{{"Amount":2,"Done":true,"At":"2026-03-12T10:00:00Z","Note":"{note}"}}"#);
    assert_eq!(verdict(plan, &arrival("2026-03-12 10:00:30+01")), json!({"fires": true}));
    assert_eq!(verdict(plan, &arrival("2026-03-12 10:00:30-08")), json!({"skips": 0}));
    assert_eq!(verdict(plan, &arrival("2026-03-12 11:00:30+01")), json!({"skips": 0}));
}
