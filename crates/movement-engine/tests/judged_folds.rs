//! A fold over a value the arriving record already holds (`count(o.Tags)`)
//! fetches nothing, so a listen's judge folds it as a run does
//! (`movement_engine::eval::fold`, the one fold both call), and the checker
//! accepts it in a listen's filter and a wait's WHERE. The checker's rule
//! (`is_judgeable_predicate`) and the judge are held together here by one
//! table of predicates. Pushdown to a module is a different question, and
//! keeps refusing a fold.

use movement_checker::CheckOptions;
use movement_checker::answer::check_answer;
use movement_checker::families::walks::{is_judgeable_predicate, is_pure_predicate};
use movement_engine::listen_judge::{ArrivedRecord, Judging, PlanArrival, PluginAnswers, Verdict, judge_arrival};
use movement_parser::catalog::types::CatalogSnapshot;
use movement_parser::listen_plan::ListenPlan;
use movement_parser::lowering::expression::{EdgeStep, Expression, TraversalStep};
use serde_json::{Value as Json, json};

const CATALOG: &str = r#"{"adapters":{"shop":{"canFire":true,"constructionArgs":[],"schemas":{"":{"positions":{
  "Order":{"properties":{"Name":"text","Scores":{"kind":"list","of":"number"},"Tags":{"kind":"list","of":"text"}},
    "edges":{"Replies":{"target":"Order","readable":false,"listenable":true,"delivery":"connection"},"Items":{"target":"Order"}}}},
  "collections":{"Orders":{"target":"Order","listenable":true,"delivery":"connection"}},"writableRoots":{}}}}
},"credentials":{},"plugins":{
  "@guild/roll/isSlayerOf":{"args":["q","guild"],"requiredArgs":["q"],"argTypes":{"q":"text","guild":"text"},"priced":false,"output":{"kind":"value","type":"boolean"},"package":"@guild/roll","name":"isSlayerOf","pure":true}
}}"#;

const PRELUDE: &str = "import { shop } from adapters\nco = connect shop\nfunction took(o: <co-[:Order]->>) { return 1 }\nlisten to co-[:Orders]-> fire took\n";

/// An arrival the predicates under test hold for, and one they fail.
const MATCHING: &str = r#"{"Name":"a","Tags":["x","y"],"Scores":[5,7]}"#;
const FAILING: &str = r#"{"Name":"b","Tags":[],"Scores":[]}"#;

fn catalog() -> CatalogSnapshot {
    CatalogSnapshot::load(CATALOG).unwrap()
}

fn options() -> CheckOptions<'static> {
    CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_engine::env_services::EnvZones }
}

/// The error codes `source` draws, and the listens it plans.
fn checked(source: &str) -> (Vec<String>, Vec<ListenPlan>) {
    let source = format!("{PRELUDE}{source}");
    let program = movement_parser::stmt::parse_program(&source, false).unwrap_or_else(|e| panic!("{source}: {}", e.message));
    let answer = check_answer(&program, &catalog(), options());
    let codes = answer.diagnostics.iter().filter(|d| d.severity.is_none()).map(|d| d.code.clone()).collect();
    (codes, answer.listens)
}

fn arrival(fields: &str) -> PlanArrival {
    let fields: Json = serde_json::from_str(fields).unwrap();
    PlanArrival { edge: "Orders".into(), key: None, landing: ArrivedRecord { record_type: Some("Order".into()), fields, unknown: Vec::new() }, parents: Vec::new(), taken_applied: false, scoped: false }
}

fn verdict(plan: &ListenPlan, fields: &str) -> Json {
    serde_json::to_value(judge_arrival(plan, &arrival(fields), Judging { now_ms: 0.0, answers: &PluginAnswers::default() })).unwrap()
}

/// A listen on `Orders` whose hop's checked part is `filter`, as the
/// checker plans a filter no module takes.
fn plan_checking(filter: &Expression) -> ListenPlan {
    let hop = json!({ "edge": "Orders", "from": "", "to": "Order", "alias": "o", "checked": filter, "judged": "arrival" });
    serde_json::from_value(json!({ "movement": "took", "connection": "co", "adapter": "shop", "hops": [hop] })).unwrap()
}

/// `text` as the program lowers it.
fn lowered(text: &str) -> Expression {
    let tree = movement_parser::expr::parse_expression(text).unwrap_or_else(|e| panic!("{text}: {e:?}"));
    movement_parser::lowering::lower_expression(&tree, text).unwrap_or_else(|e| panic!("{text}: {e:?}"))
}

fn listen(filter: &str) -> String {
    format!("listen to co-[o:Orders WHERE {filter}]-> fire took\n")
}

/// A wait off a record, on an edge its module announces arrivals on.
fn wait(filter: &str) -> String {
    format!("function go(p: <co-[:Order]->>) {{\n  r = await new p-[o:Replies WHERE {filter}]->\n  return 1\n}}\nlisten to co-[:Orders]-> fire go\n")
}

/// Each predicate in a listen's head and in a wait's: what the checker says
/// of each, and what the judge answers for an arrival that should match and
/// one that should not.
#[test]
fn a_fold_over_the_arrival_s_own_value_checks_and_is_judged_in_a_listen_and_a_wait() {
    let cases: [(&str, &[&str], (Json, Json), &[&str]); 7] = [
        ("count(o.Tags) > 1", &[], (json!({"fires": true}), json!({"skips": 0})), &[]),
        ("count(Number.sort(o.Scores)) > 1", &[], (json!({"fires": true}), json!({"skips": 0})), &[]),
        ("(first(Number.sort(o.Scores)) ?? 0) > 1", &[], (json!({"fires": true}), json!({"skips": 0})), &[]),
        ("Number.sum(o.Scores) > 10", &[], (json!({"fires": true}), json!({"skips": 0})), &[]),
        ("(Number.largest(o.Scores) ?? 0) > 3", &[], (json!({"fires": true}), json!({"skips": 0})), &[]),
        ("Text.upper(o.Name) == \"A\"", &[], (json!({"fires": true}), json!({"skips": 0})), &[]),
        // Refused by the typed rewrite wherever it is written; no plan.
        ("Text.length(o.Tags) > 1", &["MOV_BUILTIN_ARG_TYPE"], (Json::Null, Json::Null), &["MOV_BUILTIN_ARG_TYPE"]),
    ];
    for (filter, listen_codes, (matching, failing), wait_codes) in cases {
        let (codes, plans) = checked(&listen(filter));
        assert_eq!(codes, *listen_codes, "listen `{filter}`");
        if listen_codes.is_empty() {
            assert_eq!(plans.len(), 2, "listen `{filter}`: its plan and the prelude's");
            let plan = plans.iter().find(|p| p.hops[0].alias.as_deref() == Some("o")).unwrap();
            assert_eq!((verdict(plan, MATCHING), verdict(plan, FAILING)), (matching, failing), "listen `{filter}`");
        }
        let (codes, _) = checked(&wait(filter));
        assert_eq!(codes, *wait_codes, "wait `{filter}`");
    }
}

/// Before 0.17 `Text.length(o.Tags)` was a flat call the judge evaluated,
/// counting a list's items; `count(o.Tags)` now answers the same arrivals
/// the same way.
#[test]
fn count_judges_an_arrival_as_text_length_of_a_list_did() {
    let length = plan_checking(&lowered("LENGTH(o.Tags) > 1"));
    let count = plan_checking(&lowered("count(o.Tags) > 1"));
    for fields in [MATCHING, FAILING, r#"{"Name":"c","Tags":["x"]}"#, r#"{"Name":"d"}"#, r#"{"Name":"e","Tags":null}"#] {
        assert_eq!(verdict(&count, fields), verdict(&length, fields), "{fields}");
    }
}

/// The checker's rule and the judge, held together: a predicate the
/// checker calls judgeable the judge decides, and one it does not the judge
/// leaves undecided.
#[test]
fn the_checker_accepts_exactly_what_the_judge_decides() {
    let cases: [(&str, bool); 17] = [
        ("count(o.Tags) > 1", true),
        ("count(o.Tags) > 1 AND o.Name == \"a\"", true),
        ("first(o.Tags) == \"x\"", true),
        ("last(o.Tags) == \"y\"", true),
        ("only(o.Name) == \"a\"", true),
        ("Text.join(o.Tags, \"-\") == \"x-y\"", true),
        ("count(Number.sort(o.Scores)) > 1", true),
        ("count(Text.split(o.Name, \",\")) > 0", true),
        ("NOT (count(o.Tags) == 0)", true),
        ("Number.sum(o.Scores) > 10", true),
        ("Text.upper(o.Name) == \"A\"", true),
        ("o.Name == \"a\"", true),
        // A fold over a walk reads what the arrival does not carry.
        ("count(o-[:Items]->) > 0", false),
        ("count(o-[:Items]->.Name) > 0", false),
        // Retired in 0.17: the run refuses them, so the judge cannot answer.
        ("SUM(o.Scores) > 10", false),
        ("MAX(o.Scores) > 3", false),
        ("Date.today(\"UTC\") == \"x\"", false),
    ];
    for (filter, judgeable) in cases {
        let expr = lowered(filter);
        assert_eq!(is_judgeable_predicate(&expr, &|_| None), judgeable, "the checker on `{filter}`");
        let plan = plan_checking(&expr);
        let decided = [MATCHING, FAILING].map(|fields| !matches!(judge_arrival(&plan, &arrival(fields), Judging { now_ms: 0.0, answers: &PluginAnswers::default() }), Verdict::Undecided { .. }));
        assert_eq!(decided, [judgeable; 2], "the judge on `{filter}`");
    }
}

/// A fold is judged where it arrives, never pushed to a module: a walk's
/// WHERE holding one is not pushed down, so the run evaluates it whole, as
/// it always did.
#[test]
fn a_fold_is_never_pushed_to_a_module() {
    for filter in ["count(o.Tags) > 1", "count(o.Tags) > 1 AND o.Name == \"a\"", "first(o.Tags) == \"x\""] {
        let expr = lowered(filter);
        assert!(!is_pure_predicate(&expr), "{filter}");
        assert!(movement_engine::filter::pure_leaf_reads(&expr).is_none(), "{filter}");
        assert!(movement_engine::filter::judged_leaf_reads(&expr).is_some(), "{filter}");
        let walk = lowered(&format!("co-[o:Orders WHERE {filter}]->"));
        let Expression::Traverse { steps, .. } = walk else { panic!("{filter}: not a walk") };
        let [TraversalStep::Edge(step)] = steps.as_slice() else { panic!("{filter}: not one hop") };
        let step: &EdgeStep = step;
        assert!(step.expression_filter.is_some(), "{filter}");
        assert_eq!(movement_engine::order_limit::hop_pushdown(step).where_, None, "{filter}: nothing is pushed");
    }
}

/// A record written in place (a pure plugin's options) is judged on each
/// arrival, in a listen's filter as in a wait's WHERE: the host is asked
/// the plugin with the record as written, and the answer decides.
#[test]
fn a_listen_s_filter_asks_a_pure_plugin_with_its_options_written_in_place() {
    let head = "import { `@guild/roll` as roll } from plugins\n";
    let (codes, plans) = checked(&format!("{head}{}", listen("roll.isSlayerOf(o.Name, { guild: \"north\" })")));
    assert_eq!(codes, Vec::<String>::new());
    let plan = plans.iter().find(|p| p.hops[0].alias.as_deref() == Some("o")).unwrap();
    let question = movement_engine::listen_judge::PluginQuestion { plugin: "@guild/roll/isSlayerOf".into(), args: vec![json!("a"), json!({ "guild": "north" })] };
    assert_eq!(judge_arrival(plan, &arrival(MATCHING), Judging { now_ms: 0.0, answers: &PluginAnswers::default() }), Verdict::Asks(vec![question.clone()]));
    let mut answers = PluginAnswers::default();
    answers.insert(&question, movement_engine::listen_judge::PluginAnswer::Value(json!(true)));
    assert_eq!(serde_json::to_value(judge_arrival(plan, &arrival(MATCHING), Judging { now_ms: 0.0, answers: &answers })).unwrap(), json!({"fires": true}));
    let (codes, _) = checked(&format!("{head}{}", wait("roll.isSlayerOf(o.Name, { guild: \"north\" })")));
    assert_eq!(codes, Vec::<String>::new());
}

/// A record written in place is never pushed to a module: the engine's
/// pushdown reads no record, so the checker does not call such a WHERE one
/// it sends. Judged on arrival, the record is read as its members.
#[test]
fn a_record_written_in_place_is_never_pushed_to_a_module() {
    let filter = "o.Name == \"a\" AND o.Meta == { a: 1 }";
    let expr = lowered(filter);
    assert!(!is_pure_predicate(&expr), "the checker says it is sent: {filter}");
    assert!(movement_engine::filter::pure_leaf_reads(&expr).is_none(), "{filter}");
    let walk = lowered(&format!("co-[o:Orders WHERE {filter}]->"));
    let Expression::Traverse { steps, .. } = walk else { panic!("{filter}: not a walk") };
    let [TraversalStep::Edge(step)] = steps.as_slice() else { panic!("{filter}: not one hop") };
    assert_eq!(movement_engine::order_limit::hop_pushdown(step).where_, None, "{filter}: nothing is pushed");
    let options = lowered("roll.isSlayerOf(o.Name, { guild: \"north\" })");
    assert!(is_judgeable_predicate(&options, &|_| Some(true)));
    assert!(movement_engine::filter::judged_leaf_reads(&options).is_some());
}
