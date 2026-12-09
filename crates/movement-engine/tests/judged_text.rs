//! 0.17's `Text.concat` and `Text.join` take text, in a block head's WHERE
//! over a listenable edge. Held here against the old calls, over the same
//! arrivals: a concat written with `Number.toText` is judged as the old
//! concat of the number was; a join of numbers has no rewrite there (no
//! closure can be written inside walk brackets), though the old one was
//! judged. Outside a listen, the old concat could be handed to the module
//! (a pure predicate); its rewrite, a call, never is.

use movement_checker::CheckOptions;
use movement_checker::answer::check_answer;
use movement_engine::listen_judge::{ArrivedRecord, Judging, PlanArrival, PluginAnswers, judge_arrival};
use movement_parser::catalog::types::CatalogSnapshot;
use movement_parser::listen_plan::ListenPlan;
use movement_parser::lowering::expression::{Expression, TraversalStep};
use serde_json::{Value as Json, json};

const CATALOG: &str = r#"{"adapters":{"shop":{"canFire":true,"constructionArgs":[],"schemas":{"":{"positions":{
  "Order":{"properties":{"Amount":"number","Name":"text","Scores":{"kind":"list","of":"number"},"Tags":{"kind":"list","of":"text"}},
    "edges":{"Replies":{"target":"Order","readable":false,"listenable":true,"delivery":"connection"}}}},
  "collections":{"Orders":{"target":"Order","listenable":true,"delivery":"connection"}},"writableRoots":{}}}}
},"credentials":{},"plugins":{}}"#;

const PRELUDE: &str = "import { shop } from adapters\nco = connect shop\nfunction took(o: <co-[:Order]->>) { return 1 }\nlisten to co-[:Orders]-> fire took\n";

/// One arrival each predicate holds for, one it fails, one with no fields.
const ARRIVALS: [&str; 3] = [r#"{"Amount":5,"Name":"n","Scores":[5,7],"Tags":["x","y"]}"#, r#"{"Amount":6,"Scores":[1],"Tags":[]}"#, r#"{"Name":"n"}"#];

fn checked(source: &str) -> (Vec<String>, Vec<ListenPlan>) {
    let source = format!("{PRELUDE}{source}");
    let program = movement_parser::stmt::parse_program(&source, false).unwrap_or_else(|e| panic!("{source}: {}", e.message));
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_engine::env_services::EnvZones };
    let answer = check_answer(&program, &CatalogSnapshot::load(CATALOG).unwrap(), options);
    (answer.diagnostics.iter().filter(|d| d.severity.is_none()).map(|d| d.code.clone()).collect(), answer.listens)
}

fn verdicts(plan: &ListenPlan) -> Vec<Json> {
    ARRIVALS
        .iter()
        .map(|fields| {
            let fields: Json = serde_json::from_str(fields).unwrap();
            let arrival = PlanArrival { edge: "Orders".into(), key: None, landing: ArrivedRecord { record_type: Some("Order".into()), fields, unknown: Vec::new() }, parents: Vec::new(), taken_applied: false, scoped: false };
            serde_json::to_value(judge_arrival(plan, &arrival, Judging { now_ms: 0.0, answers: &PluginAnswers::default() })).unwrap()
        })
        .collect()
}

fn lowered(text: &str) -> Expression {
    let tree = movement_parser::expr::parse_expression(text).unwrap_or_else(|e| panic!("{text}: {e:?}"));
    movement_parser::lowering::lower_expression(&tree, text).unwrap_or_else(|e| panic!("{text}: {e:?}"))
}

/// A listen on `Orders` whose hop's checked part is `filter`, as the
/// checker plans a filter no module takes: the old call, which this release
/// refuses, judged as a plan pinned before it was.
fn plan_checking(filter: &str) -> ListenPlan {
    let hop = json!({ "edge": "Orders", "from": "", "to": "Order", "alias": "o", "checked": lowered(filter), "judged": "arrival" });
    serde_json::from_value(json!({ "movement": "took", "connection": "co", "adapter": "shop", "hops": [hop] })).unwrap()
}

fn listen(filter: &str) -> String {
    format!("listen to co-[o:Orders WHERE {filter}]-> fire took\n")
}

fn wait(filter: &str) -> String {
    format!("function go(p: <co-[:Order]->>) {{\n  r = await new p-[o:Replies WHERE {filter}]->\n  return 1\n}}\nlisten to co-[:Orders]-> fire go\n")
}

/// Whether a slot's walk hands its WHERE to the module.
fn pushed(filter: &str) -> bool {
    let Expression::Traverse { steps, .. } = lowered(&format!("co-[o:Orders WHERE {filter}]->")) else { panic!("{filter}: not a walk") };
    let [TraversalStep::Edge(step)] = steps.as_slice() else { panic!("{filter}: not one hop") };
    movement_engine::order_limit::hop_pushdown(step).where_.is_some()
}

#[test]
fn a_concat_written_with_number_to_text_is_judged_as_the_old_concat_was() {
    let (old, new) = ("Text.concat(\"a\", o.Amount) == \"a5\"", "Text.concat(\"a\", Number.toText(o.Amount)) == \"a5\"");
    assert_eq!(checked(&listen(old)).0, ["MOV_BUILTIN_ARG_TYPE"]);
    assert_eq!(checked(&wait(old)).0, ["MOV_BUILTIN_ARG_TYPE"]);
    let (codes, plans) = checked(&listen(new));
    assert_eq!(codes, Vec::<String>::new());
    assert_eq!(checked(&wait(new)).0, Vec::<String>::new());
    let plan = plans.iter().find(|p| p.hops[0].alias.as_deref() == Some("o")).unwrap();
    assert!(plan.hops[0].taken.is_none() && plan.hops[0].checked.is_some());
    assert_eq!(verdicts(plan), verdicts(&plan_checking(old)));
    assert_eq!(verdicts(plan), [json!({"fires": true}), json!({"skips": 0}), json!({"skips": 0})]);
    // Outside a listen the old concat is a pure predicate, which a module
    // may be handed; the rewrite is a call, which the run evaluates.
    assert!(pushed(old));
    assert!(!pushed(new));
    // Interpolation lowers to the same tree, and is unchanged.
    assert!(pushed("\"a${o.Amount}\" == \"a5\""));
    // The checker asks for the fix exactly where it stops the pushdown: a
    // nested concat is handed to the module, and its fix is not; a call
    // elsewhere in the WHERE keeps it from the module either way.
    assert!(pushed("Text.concat(\"a\", o.Amount, Text.concat(\"b\")) == \"ab5\""));
    assert!(!pushed("Text.concat(\"a\", Number.toText(o.Amount), Text.concat(\"b\")) == \"ab5\""));
    assert!(!pushed("Text.concat(\"a\", o.Amount) == \"a5\" && Text.length(o.Note) > 0"));
}

#[test]
fn a_join_of_numbers_has_no_rewrite_in_a_head() {
    let old = "Text.join(o.Scores, \",\") == \"5,7\"";
    let new = "Text.join(map(o.Scores, (x) => Number.toText(x)), \",\") == \"5,7\"";
    // The old join was judged on each arrival.
    assert_eq!(verdicts(&plan_checking(old)), [json!({"fires": true}), json!({"skips": 0}), json!({"skips": 0})]);
    assert!(!pushed(old));
    // Now refused, with no fix; the rewrite is refused there too.
    assert_eq!(checked(&listen(old)).0, ["MOV_BUILTIN_ARG_TYPE"]);
    assert_eq!(checked(&wait(old)).0, ["MOV_BUILTIN_ARG_TYPE"]);
    assert_eq!(checked(&listen(new)).0, ["MOV_EXPR_CLOSURE_POSITION"]);
    assert_eq!(checked(&wait(new)).0, ["MOV_EXPR_CLOSURE_POSITION"]);
    // A join of text is judged as before.
    let text = "Text.join(o.Tags, \",\") == \"x,y\"";
    let (codes, plans) = checked(&listen(text));
    assert_eq!(codes, Vec::<String>::new());
    let plan = plans.iter().find(|p| p.hops[0].alias.as_deref() == Some("o")).unwrap();
    assert_eq!(verdicts(plan), [json!({"fires": true}), json!({"skips": 0}), json!({"skips": 0})]);
}
