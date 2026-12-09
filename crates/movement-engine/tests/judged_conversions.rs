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
