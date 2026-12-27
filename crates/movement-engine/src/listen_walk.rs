//! The `walk` entry: a listen's earlier hops walked from its plan
//! (crates/movement-parser/src/listen_plan.rs), not from source text. A host
//! that watches a listen's last edge once per record its earlier hops land
//! on (listen-fire's resolution, crates/lf/src/resolve.rs) lists those
//! records here, through the program's own connections, as a run's walk
//! lists them: each hop's WHERE is its plan's `taken` AND `checked`, decided
//! on each record it lands on, and an alias names its hop's record to every
//! hop after it.
//!
//! Its `done` is `{result: {landed, along}}`: `landed`, each record its last
//! hop landed on as its position (`{adapterType, recordType, identity}`), on
//! the eval wire; `along`, for each hop before the last, the records it
//! landed on, whether or not a later hop went on from them (a host watching
//! a hop once per record it hangs off reads them from the same walk); or
//! `{thrown: error}` / `{declined: reason}`, as a segment's. With a `limit`,
//! the walk stops once its last hop has landed on more than `limit`
//! distinct records: it answers `limit + 1` of them, and lists no further,
//! so a host refusing a walk over its limit never has all of it read.

use std::collections::BTreeSet;
use std::rc::Rc;

use movement_parser::ast::Statement;
use movement_parser::listen_plan::PlanHop;
use movement_parser::lowering::expression::{EdgeDirection, EdgeStep};
use serde::Deserialize;
use serde_json::{Value as Json, json};

use crate::bindings::{Binding, Landed, MovementRef, Scope};
use crate::executor::Host;
use crate::js::Js;
use crate::program::DeclaringFile;
use crate::run::{Failure, Run, SegmentInput, Stop};
use crate::unique::get;

/// What the `walk` entry reads beside a segment's own input: where the walk
/// starts and its hops.
#[derive(Deserialize)]
pub struct Walk {
    /// The connection it starts from, by its name in the program.
    pub connection: String,
    /// Outermost first.
    pub hops: Vec<PlanHop>,
    /// The most distinct records the last hop may land on: one more ends
    /// the walk. None: no limit.
    #[serde(default)]
    pub limit: Option<usize>,
}

/// The `walk` entry: `walk`'s hops off `walk.connection` in the program
/// `input` carries, and its `done`.
pub async fn segment(host: Host, mut input: SegmentInput, walk: Walk) -> Json {
    // A walk is no run: nothing can cancel it, so its requests ask no gate.
    input.cancellable = false;
    let ledger = crate::ledger::Ledger::new(&input.spend);
    let mut check_report = None;
    let walked = match crate::run::open(&host, &input, &ledger).await {
        Ok(run) => {
            let walked = run.walk_plan(&walk).await;
            let _ = run.hand_over_trace(true).await;
            check_report = run.check_report.take();
            walked.map(|(landed, along)| json!({ "landed": run.wire.encode_result(&landed), "along": along.iter().map(|level| run.wire.encode_result(level)).collect::<Vec<_>>() }))
        }
        Err(stop) => Err(stop),
    };
    let mut done = done_of(walked);
    if let Some(report) = check_report {
        report.report_on(&mut done);
    }
    done
}

fn done_of(walked: Result<Json, Stop>) -> Json {
    match walked {
        Ok(result) => json!({ "result": result }),
        Err(Stop::Declined(reason)) => json!({ "declined": reason }),
        Err(Stop::Thrown(failure) | Stop::Failed(failure, _)) => json!({ "thrown": failure.to_json() }),
        // A function its WHERE or ORDER BY calls hands each of these back as
        // a failure (crate::call), and nothing cancels a walk: one here is
        // the engine's fault, said as one.
        Err(Stop::Cancelled | Stop::Parked(_) | Stop::EndedQuietly) => {
            json!({ "thrown": Failure::engine("MOVENG_RUNTIME", "a walk stopped other than by failing".into()).to_json() })
        }
    }
}

impl Run<'_> {
    /// The positions `walk` lands on, in order: each hop fetched off every
    /// record the hop before it kept, in a scope holding the file's names
    /// and the aliases of that record's own path. With them, the positions
    /// each hop before the last landed on.
    async fn walk_plan(&self, walk: &Walk) -> Result<(Js, Vec<Js>), Stop> {
        let file = self.root_scope().await?;
        let instance = match file.resolve(&walk.connection) {
            Some(Binding::Instance(instance)) => instance,
            _ => return Err(Stop::Thrown(Failure::engine("MOVENG_RUNTIME", format!("'{}' is no connection the program makes", walk.connection)))),
        };
        let read = self.instance_read(&instance).await.map_err(Stop::Thrown)?;
        let span = Js::Undefined;
        let start = Rc::new(Landed::new(crate::traverse::meta_position(&instance.adapter_slug), None, read.clone()));
        let mut paths: Vec<(Rc<Scope>, Rc<Landed>)> = vec![(file, start)];
        let mut along = Vec::new();
        let last = walk.hops.len().saturating_sub(1);
        for (index, hop) in walk.hops.iter().enumerate() {
            if index > 0 {
                along.push(Js::array(paths.iter().map(|(_, landed)| landed.position()).collect()));
            }
            let step = step_of(hop);
            let stop_at = walk.limit.filter(|_| index == last).map(|limit| limit + 1);
            let mut distinct = BTreeSet::new();
            let mut next = Vec::new();
            'paths: for (scope, cursor) in &paths {
                let room = stop_at.map(|n| StopAt { more: n - distinct.len(), seen: &distinct, hop: Some(hop) });
                let fetched = self.walk_until(cursor, &step, scope, &span, room).await.map_err(Stop::Thrown)?;
                for landed in fetched {
                    if !of_member(hop, &landed).map_err(Stop::Thrown)? {
                        continue;
                    }
                    // Counted by the record it is: two paths may land on one.
                    if stop_at.is_some() && !distinct.insert(record_of(&landed.position())) {
                        continue;
                    }
                    let onward = match &step.alias {
                        Some(alias) => {
                            let child = scope.child();
                            child.declare(alias.clone(), Binding::Landed(landed.clone()));
                            child
                        }
                        None => scope.clone(),
                    };
                    next.push((onward, landed));
                    if stop_at.is_some_and(|n| distinct.len() >= n) {
                        break 'paths;
                    }
                }
            }
            paths = next;
        }
        Ok((Js::array(paths.into_iter().map(|(_, landed)| landed.position()).collect()), along))
    }

    /// The program's own file bound as a run binds it before its function
    /// runs: its functions, then its other statements in source order.
    async fn root_scope(&self) -> Result<Rc<Scope>, Stop> {
        let file = Scope::of_file(DeclaringFile::Root);
        for statement in &self.checked.root.program.statements {
            if let Statement::Movement(m) = statement {
                file.declare(m.name.clone(), Binding::Movement(Rc::new(MovementRef { name: m.name.clone(), file: DeclaringFile::Root })));
            }
        }
        *self.file_scope.borrow_mut() = Some(file.clone());
        self.interpret_file(&DeclaringFile::Root, &file).await?;
        Ok(file)
    }
}

/// Where a fetch for a walk past its limit may page no further: once it has
/// kept `more` records that `seen`, what the walk's earlier paths landed on,
/// does not hold, each counted once. A record an earlier path landed on
/// takes no room, so converging paths never stop a fetch short; nor does one
/// of another member of a union than `hop` watches, which the walk drops.
/// A run's own walk stops where its LIMIT is met (`StopAt::records`): no hop of
/// a plan, nothing seen before.
#[derive(Clone, Copy)]
pub(crate) struct StopAt<'a> {
    pub more: usize,
    pub seen: &'a BTreeSet<String>,
    pub hop: Option<&'a PlanHop>,
}

impl StopAt<'_> {
    /// Once a fetch has kept `n` records.
    pub(crate) fn records(n: usize) -> StopAt<'static> {
        static NONE_SEEN: BTreeSet<String> = BTreeSet::new();
        StopAt { more: n, seen: &NONE_SEEN, hop: None }
    }

    /// Whether `kept` holds the records it waits for. Counting a record
    /// once, it never stops before `kept` holds `more` rows.
    pub(crate) fn reached(&self, kept: &[Rc<Landed>]) -> Result<bool, Failure> {
        let mut fresh = BTreeSet::new();
        for landed in kept {
            if let Some(hop) = self.hop
                && !of_member(hop, landed)?
            {
                continue;
            }
            let record = record_of(&landed.position());
            if !self.seen.contains(&record) {
                fresh.insert(record);
            }
        }
        Ok(fresh.len() >= self.more)
    }
}

/// Which record a position is: its type and id, or the whole of it for one
/// with no id.
fn record_of(position: &Js) -> String {
    let id = crate::traverse::record_id(position);
    match id {
        Js::Undefined | Js::Null => crate::js::json_stringify(position, 0),
        id => format!("{}:{}", get(position, "recordType").to_js_string(), crate::js::json_stringify(&id, 0)),
    }
}

/// Whether a record `hop` lands on is one its traversal watches: on a hop
/// of one member's traversal of a union (`memberOf`), only a record of that
/// member's type is, since the union's other members each have a traversal
/// of their own. Its type is what its stamp means (crate::stamp), as an
/// arrival's is: a module not yet released for 0.18.2 stamps the name the
/// member shows, not its key. A record that states no type is no member's,
/// or every member's traversal would watch it.
fn of_member(hop: &PlanHop, landed: &Landed) -> Result<bool, Failure> {
    if hop.member_of.is_none() {
        return Ok(true);
    }
    let Some(stamp) = crate::traverse::record_type(&landed.position()) else { return Ok(false) };
    Ok(crate::stamp::stamp_key(landed.read.graph.schema.as_ref(), &stamp)? == hop.to)
}

/// The hop as a walk's step: its edge, outgoing (a listen's hops are the
/// edges its records declare), its alias, and its WHERE whole again.
fn step_of(hop: &PlanHop) -> EdgeStep {
    EdgeStep {
        edge_type_id: hop.edge.clone(),
        direction: EdgeDirection::Outgoing,
        alias: hop.alias.clone(),
        cardinality: None,
        filter: None,
        expression_filter: hop.filter().map(Box::new),
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::collections::BTreeMap;

    use movement_parser::listen_plan::{HopJudged, PlanHop};
    use movement_parser::lowering::expression::{Expression, LogicalOp, TraversalStep};
    use serde_json::{Value as Json, json};

    use crate::env;
    use crate::executor::{PendingRequest, Step};
    use crate::js::Js;
    use crate::unique::get;

    const CATALOG: &str = r#"{"adapters":{"crm":{"constructionArgs":[],"schemas":{"":{
        "positions":{
            "Board":{"properties":{"Name":"text","Open":"boolean","Lead":"text"},"edges":{"Notes":{"target":"Note"}}},
            "Panel":{"properties":{"Name":"text"},"edges":{"Notes":{"target":"Note"}}},
            "Note":{"properties":{"Owner":"text"},"edges":{}}
        },
        "unions":{"Surface":["Board","Panel"]},
        "collections":{"Boards":{"target":"Board"},"Surfaces":{"target":"Surface"}},
        "writableRoots":{}}}}},"credentials":{},"plugins":{}}"#;

    fn record(record_type: &str, id: &str, fields: Vec<(&str, Js)>) -> Js {
        let identity = env::object_of(vec![("kind", Js::str("stable")), ("recordId", Js::str(id)), ("data", env::object_of(fields))]);
        env::object_of(vec![("adapterType", Js::str("crm")), ("recordType", Js::str(record_type)), ("identity", identity)])
    }

    /// The crm's boards, and each board's notes, by board id.
    fn world() -> (Vec<Js>, BTreeMap<&'static str, Vec<Js>>) {
        let board = |id: &str, name: &str, open: bool, lead: &str| record("Board", id, vec![("Name", Js::str(name)), ("Open", Js::Bool(open)), ("Lead", Js::str(lead))]);
        let note = |id: &str, owner: &str| record("Note", id, vec![("Owner", Js::str(owner))]);
        let boards = vec![board("b1", "Ops", true, "ann"), board("b2", "Ops", false, "bob"), board("b3", "Dev", true, "ann")];
        let notes = BTreeMap::from([("b1", vec![note("n1", "ann"), note("n2", "bob")]), ("b2", vec![note("n3", "bob")]), ("b3", vec![note("n4", "ann")])]);
        (boards, notes)
    }

    /// The hops of `walk` (`boards-[…]->…`) as a plan holds them: each its
    /// WHERE, all of it checked, unless `taken` says how many of its leading
    /// conjuncts its module takes.
    fn hops(walk: &str, taken: &[usize]) -> Vec<movement_parser::listen_plan::PlanHop> {
        let probe = format!("{walk}.`__probe__`");
        let tree = movement_parser::expr::parse_expression(&probe).unwrap();
        let Expression::Traverse { steps, .. } = movement_parser::lowering::lower_expression(&tree, &probe).unwrap() else { panic!("a walk") };
        let and = |mut operands: Vec<Expression>| match operands.len() {
            0 => None,
            1 => operands.pop(),
            _ => Some(Expression::Logical { op: LogicalOp::And, operands }),
        };
        steps
            .into_iter()
            .enumerate()
            .map(|(i, step)| {
                let TraversalStep::Edge(step) = step else { panic!("an edge hop") };
                let conjuncts = match step.expression_filter.map(|f| *f) {
                    Some(Expression::Logical { op: LogicalOp::And, operands }) => operands,
                    Some(filter) => vec![filter],
                    None => Vec::new(),
                };
                let split = taken.get(i).copied().unwrap_or(0).min(conjuncts.len());
                let (taken, checked) = conjuncts.split_at(split);
                PlanHop {
                    edge: step.edge_type_id,
                    from: String::new(),
                    to: String::new(),
                    member_of: None,
                    alias: step.alias,
                    taken: and(taken.to_vec()),
                    checked: and(checked.to_vec()),
                    owned: Vec::new(),
                    judged: HopJudged::Resolved,
                    asks_host: false,
                }
            })
            .collect()
    }

    /// The walk of `hops` off `boards` in `source`, driven against the
    /// world: its `done`, and every getRelated it asked.
    fn walk(source: &str, hops: Vec<PlanHop>) -> (Json, Vec<String>) {
        walk_as(source, hops, None, false)
    }

    /// `walk`, stopping past `limit`; `paged`: the crm streams its edges, a
    /// record a page.
    fn walk_as(source: &str, hops: Vec<PlanHop>, limit: Option<usize>, paged: bool) -> (Json, Vec<String>) {
        walk_over(world(), source, hops, limit, paged)
    }

    /// `walk_as`, over the boards and notes `(boards, notes)`.
    fn walk_over(world: (Vec<Js>, BTreeMap<&'static str, Vec<Js>>), source: &str, hops: Vec<PlanHop>, limit: Option<usize>, paged: bool) -> (Json, Vec<String>) {
        walk_in(Over { catalog: CATALOG, world, source }, hops, limit, paged)
    }

    /// What a walk runs over: the crm's catalog, its records, the program.
    struct Over<'a> {
        catalog: &'a str,
        world: (Vec<Js>, BTreeMap<&'static str, Vec<Js>>),
        source: &'a str,
    }

    /// `walk_over`, in a catalog of its own.
    fn walk_in(Over { catalog, world: (boards, notes), source }: Over<'_>, hops: Vec<PlanHop>, limit: Option<usize>, paged: bool) -> (Json, Vec<String>) {
        let input = json!({
            "entry": "walk", "source": source, "languageVersion": movement_parser::version::LANGUAGE_VERSION, "segmentId": "g1", "serves": [],
            "now": "2026-10-31T12:00:00.000Z", "event": env::encode_plain(&env::object_of(vec![])),
            "catalog": serde_json::from_str::<Json>(catalog).unwrap(),
            "connection": "boards", "hops": hops, "limit": limit,
        });
        let methods = if paged { json!(["getRelated", "getFieldValue", "iterateRelated", "iterateRelatedPage"]) } else { json!(["getRelated", "getFieldValue"]) };
        let positions: RefCell<BTreeMap<u64, Js>> = RefCell::default();
        let asked = RefCell::new(Vec::new());
        let serve = |request: &PendingRequest| match (request.family, request.method.as_str()) {
            ("check", "program") => json!({ "value": { "diagnostics": [], "stamps": [] } }),
            ("adapters", "resolve") => json!({ "value": { "instance": "i1", "adapterType": "crm", "methods": methods } }),
            ("trace", "append") => json!({}),
            ("adapters", "call") => {
                let handle = request.args["positionRef"].as_u64().unwrap();
                if let Some(position) = request.args.get("position") {
                    positions.borrow_mut().insert(handle, env::decode(position).unwrap());
                }
                let position = positions.borrow()[&handle].clone();
                let args = env::decode(&request.args["args"]).unwrap();
                let field = get(&args, "fieldId").to_js_string();
                let from = crate::traverse::record_id(&position).to_js_string();
                let related = match field.as_str() {
                    "Boards" | "Surfaces" => boards.clone(),
                    _ => notes.get(from.as_str()).cloned().unwrap_or_default(),
                };
                let result = match request.args["method"].as_str().unwrap() {
                    "getRelated" => {
                        asked.borrow_mut().push(format!("{field} of {from}"));
                        Js::array(related.into_iter().map(|p| env::object_of(vec![("position", p)])).collect())
                    }
                    "iterateRelatedPage" => {
                        let at = match get(&args, "cursor") {
                            Js::Undefined => 0,
                            cursor => cursor.to_js_string().parse::<usize>().unwrap(),
                        };
                        asked.borrow_mut().push(format!("{field} of {from} page {at}"));
                        let next = if at + 1 < related.len() { Js::str((at + 1).to_string()) } else { Js::Null };
                        let items = related.get(at).cloned().into_iter().map(|p| env::object_of(vec![("position", p)])).collect();
                        env::object_of(vec![("items", Js::array(items)), ("nextCursor", next)])
                    }
                    "getFieldValue" => get(&crate::traverse::position_data(&position), &field),
                    other => panic!("unexpected {other}"),
                };
                json!({ "value": { "result": env::encode_plain(&result) } })
            }
            other => panic!("unexpected {other:?}"),
        };
        let mut segment = crate::begin(&input.to_string()).unwrap();
        let mut step = segment.start().unwrap();
        let mut outstanding = std::collections::VecDeque::new();
        let done = loop {
            crate::assert_written_as_through_value(&step);
            match step {
                Step::Done(done) => break done,
                Step::Pending(pending) => {
                    outstanding.extend(pending);
                    let request = outstanding.pop_front().expect("a request to answer");
                    let answer = crate::read_answer(&serve(&request).to_string()).unwrap();
                    step = segment.answer(request.id, answer).unwrap();
                }
            }
        };
        (done, asked.into_inner())
    }

    fn landed(done: &Json) -> Vec<String> {
        let landed = env::decode(&done["result"]["landed"]).unwrap_or_else(|e| panic!("{e}: {done}"));
        let Js::Array(landed) = landed else { panic!("a list: {done}") };
        landed.items().iter().map(|p| format!("{} {}", get(p, "recordType").to_js_string(), crate::traverse::record_id(p).to_js_string())).collect()
    }

    fn along(done: &Json) -> Vec<Vec<String>> {
        let Json::Array(levels) = &done["result"]["along"] else { panic!("a list of levels: {done}") };
        levels
            .iter()
            .map(|level| {
                let Js::Array(level) = env::decode(level).unwrap_or_else(|e| panic!("{e}: {done}")) else { panic!("a list: {done}") };
                level.items().iter().map(|p| format!("{} {}", get(p, "recordType").to_js_string(), crate::traverse::record_id(p).to_js_string())).collect()
            })
            .collect()
    }

    const SOURCE: &str = "import { crm } from adapters\nboards = crm()\n";

    /// Each hop keeps only what its WHERE holds for, the part its module
    /// takes and the part checked alike, and a later hop reads an earlier
    /// hop's record by its alias: only the open Ops board's note its lead
    /// owns.
    #[test]
    fn a_walk_keeps_what_each_hops_where_holds_for_reading_earlier_hops_by_alias() {
        let plan = hops("boards-[b:Boards WHERE b.Name == \"Ops\" AND b.Open == true]->-[n:Notes WHERE n.Owner == b.Lead]->", &[1, 1]);
        assert!(plan[0].taken.is_some() && plan[0].checked.is_some(), "the first hop's WHERE is split");
        let (done, asked) = walk(SOURCE, plan);
        assert_eq!(landed(&done), ["Note n1"], "{done}");
        assert_eq!(asked, ["Boards of undefined", "Notes of b1"], "only the kept board is walked on");
    }

    /// Beside what its last hop landed on, the walk says what each hop
    /// before it landed on, a record no later hop went on from included:
    /// the closed Ops board, which holds no note its lead owns, is there.
    #[test]
    fn a_walk_says_what_each_earlier_hop_landed_on() {
        let (done, _) = walk(SOURCE, hops("boards-[b:Boards WHERE b.Name == \"Ops\"]->-[n:Notes WHERE n.Owner == \"ann\"]->", &[]));
        assert_eq!(landed(&done), ["Note n1"], "{done}");
        assert_eq!(along(&done), [["Board b1", "Board b2"]], "{done}");
        let (done, _) = walk(SOURCE, hops("boards-[b:Boards WHERE b.Name == \"Dev\"]->", &[]));
        assert_eq!(along(&done), Vec::<Vec<String>>::new(), "one hop: nothing before it");
    }

    /// The walk ends on the hops it is given, and an empty hop list lands
    /// on nothing past the connection.
    #[test]
    fn a_walk_lands_on_its_last_hops_records() {
        let (done, _) = walk(SOURCE, hops("boards-[b:Boards WHERE b.Name == \"Ops\"]->", &[]));
        assert_eq!(landed(&done), ["Board b1", "Board b2"], "{done}");
    }

    /// The program's own names are its own: a function or node it declares
    /// under any name leaves the walk as it was.
    #[test]
    fn the_programs_own_declarations_leave_the_walk_alone() {
        let source = format!("{SOURCE}node __LfListenRead {{\n  at: <text>\n}}\nfunction __lf_listen_heads(read: <__LfListenRead>) {{\n  return 1\n}}\n");
        let (done, _) = walk(&source, hops("boards-[b:Boards WHERE b.Name == \"Dev\"]->", &[]));
        assert_eq!(landed(&done), ["Board b3"], "{done}");
    }

    /// Past its limit the walk stops at one record more, its last hop
    /// counted across every path it walks: the boards after the first are
    /// never asked for their notes.
    #[test]
    fn a_walk_past_its_limit_stops_one_record_over_it() {
        let (done, asked) = walk_as(SOURCE, hops("boards-[b:Boards]->-[n:Notes]->", &[]), Some(1), false);
        assert_eq!(landed(&done), ["Note n1", "Note n2"], "{done}");
        assert_eq!(asked, ["Boards of undefined", "Notes of b1"]);
        let (done, _) = walk_as(SOURCE, hops("boards-[b:Boards]->-[n:Notes]->", &[]), Some(4), false);
        assert_eq!(landed(&done), ["Note n1", "Note n2", "Note n3", "Note n4"], "within its limit: all of it");
    }

    /// An edge listed a page at a time is paged no further than the limit
    /// needs.
    #[test]
    fn a_paged_walk_past_its_limit_pages_no_further() {
        let (done, asked) = walk_as(SOURCE, hops("boards-[b:Boards]->", &[]), Some(1), true);
        assert_eq!(landed(&done), ["Board b1", "Board b2"], "{done}");
        assert_eq!(asked, ["Boards of undefined page 0", "Boards of undefined page 1"], "the third board's page is never asked for");
        let (done, asked) = walk_as(SOURCE, hops("boards-[b:Boards]->", &[]), None, true);
        assert_eq!(landed(&done), ["Board b1", "Board b2", "Board b3"], "{done}");
        assert_eq!(asked.len(), 3);
    }

    /// Paths that converge (a note pinned to two boards) take no room
    /// twice: a fetch along a later path pages on past the records an
    /// earlier one landed on, so a walk within its limit answers every
    /// record, and one past it answers one more than its limit.
    #[test]
    fn converging_paths_are_paged_past_the_records_an_earlier_path_landed_on() {
        let (boards, _) = world();
        let note = |id: &str| record("Note", id, vec![("Owner", Js::str("ann"))]);
        let shared = || (boards[..2].to_vec(), BTreeMap::from([("b1", vec![note("n1"), note("n2")]), ("b2", vec![note("n1"), note("n2"), note("n3")])]));
        let (done, asked) = walk_over(shared(), SOURCE, hops("boards-[b:Boards]->-[n:Notes]->", &[]), Some(3), true);
        assert_eq!(landed(&done), ["Note n1", "Note n2", "Note n3"], "within its limit: every note, the shared ones once");
        assert!(asked.contains(&"Notes of b2 page 2".to_string()), "b2's notes are paged past the two b1 landed on: {asked:?}");
        let (done, _) = walk_over(shared(), SOURCE, hops("boards-[b:Boards]->-[n:Notes]->", &[]), Some(2), true);
        assert_eq!(landed(&done), ["Note n1", "Note n2", "Note n3"], "past its limit: one more than it");
    }

    /// A hop planned for one member of a union (`memberOf`) keeps only the
    /// records of that member's type: the union's other members have plans
    /// of their own, and a record that states no type is no member's. Past
    /// a limit, only the member's records take room.
    #[test]
    fn a_hop_planned_for_one_member_of_a_union_keeps_only_that_members_records() {
        let (_, notes) = world();
        let board = |id: &str| record("Board", id, vec![("Name", Js::str("Ops"))]);
        let panel = |id: &str| record("Panel", id, vec![("Name", Js::str("Ops"))]);
        let untyped = env::object_of(vec![
            ("adapterType", Js::str("crm")),
            ("identity", env::object_of(vec![("kind", Js::str("stable")), ("recordId", Js::str("u1")), ("data", env::object_of(vec![]))])),
        ]);
        let surfaces = || (vec![panel("p1"), board("b1"), untyped.clone(), panel("p2"), board("b3")], notes.clone());
        let member = |walk: &str, to: &str| {
            let mut plan = hops(walk, &[]);
            plan[0].to = to.to_string();
            plan[0].member_of = Some("Surface".to_string());
            plan
        };
        let (done, _) = walk_over(surfaces(), SOURCE, member("boards-[b:Surfaces]->", "Board"), None, false);
        assert_eq!(landed(&done), ["Board b1", "Board b3"], "{done}");
        let (done, _) = walk_over(surfaces(), SOURCE, member("boards-[b:Surfaces]->", "Panel"), None, false);
        assert_eq!(landed(&done), ["Panel p1", "Panel p2"], "{done}");
        // An earlier hop: only the member's records are walked on. The
        // untyped record, stamped with the union itself, is no member's.
        let (done, asked) = walk_over(surfaces(), SOURCE, member("boards-[b:Surfaces]->-[n:Notes]->", "Board"), None, false);
        assert_eq!((landed(&done), along(&done)), (vec!["Note n1".to_string(), "Note n2".to_string(), "Note n4".to_string()], vec![vec!["Board b1".to_string(), "Board b3".to_string()]]), "{done}");
        assert_eq!(asked, ["Surfaces of undefined", "Notes of b1", "Notes of b3"]);
        // Paged past a limit of 1: the panels and the untyped record take no
        // room, so the walk pages on to the second board.
        let (done, asked) = walk_over(surfaces(), SOURCE, member("boards-[b:Surfaces]->", "Board"), Some(1), true);
        assert_eq!(landed(&done), ["Board b1", "Board b3"], "{done}");
        assert_eq!(asked.len(), 5, "every page up to the second board: {asked:?}");
        // A hop of no union keeps every record, as before: the untyped one
        // is stamped with the union the collection lands on.
        let (done, _) = walk_over(surfaces(), SOURCE, hops("boards-[b:Surfaces]->", &[]), None, false);
        assert_eq!(landed(&done), ["Panel p1", "Board b1", "Surface u1", "Panel p2", "Board b3"], "{done}");
    }

    /// The crm keyed by its module's ids, each type showing a name of its
    /// own unless `panel_shows` says the panel shows another.
    fn keyed_by_id(panel_shows: &str) -> String {
        format!(
            r#"{{"adapters":{{"crm":{{"constructionArgs":[],"schemas":{{"":{{
            "positions":{{
                "tblBoard":{{"displayName":"Board","properties":{{"Name":"text"}},"edges":{{}}}},
                "tblPanel":{{"displayName":"{panel_shows}","properties":{{"Name":"text"}},"edges":{{}}}}
            }},
            "unions":{{"Surface":["tblBoard","tblPanel"]}},
            "collections":{{"Surfaces":{{"target":"Surface"}}}},
            "writableRoots":{{}}}}}}}}}},"credentials":{{}},"plugins":{{}}}}"#
        )
    }

    /// A member's hop keeps a record by what its stamp means (crate::stamp),
    /// as an arrival is judged: a module not yet released for 0.18.2 stamps
    /// the name its type shows, which is the member's key no more.
    #[test]
    fn a_hop_planned_for_one_member_of_a_union_keeps_its_records_stamped_with_the_name_the_member_shows() {
        let (_, notes) = world();
        let surfaces = || (vec![record("Panel", "p1", vec![]), record("Board", "b1", vec![]), record("tblBoard", "b2", vec![])], notes.clone());
        let member = |to: &str| {
            let mut plan = hops("boards-[b:Surfaces]->", &[]);
            plan[0].to = to.to_string();
            plan[0].member_of = Some("Surface".to_string());
            plan
        };
        let catalog = keyed_by_id("Panel");
        let (done, _) = walk_in(Over { catalog: &catalog, world: surfaces(), source: SOURCE }, member("tblBoard"), None, false);
        assert_eq!(landed(&done), ["Board b1", "tblBoard b2"], "{done}");
        let (done, _) = walk_in(Over { catalog: &catalog, world: surfaces(), source: SOURCE }, member("tblPanel"), None, false);
        assert_eq!(landed(&done), ["Panel p1"], "{done}");
    }

    /// A stamp that is the name both members show is neither's: the walk
    /// stops, naming the stamp and both types, rather than drop the record.
    #[test]
    fn a_hop_planned_for_one_member_of_a_union_stops_at_a_stamp_two_members_show() {
        let (_, notes) = world();
        let catalog = keyed_by_id("Board");
        let mut plan = hops("boards-[b:Surfaces]->", &[]);
        plan[0].to = "tblBoard".to_string();
        plan[0].member_of = Some("Surface".to_string());
        let (done, _) = walk_in(Over { catalog: &catalog, world: (vec![record("Board", "b1", vec![])], notes), source: SOURCE }, plan, None, false);
        let message = done["thrown"]["message"].as_str().unwrap_or_else(|| panic!("the walk stops: {done}"));
        assert!(message.starts_with("a record's type is 'Board', the name of 2 types its connection holds ('tblBoard' and 'tblPanel')"), "{message}");
    }

    /// A connection the program does not make is said by name.
    #[test]
    fn a_walk_off_no_connection_is_refused_by_name() {
        let (done, _) = walk("import { crm } from adapters\nother = crm()\n", hops("boards-[:Boards]->", &[]));
        assert_eq!(done["thrown"]["message"], json!("'boards' is no connection the program makes"), "{done}");
    }
}
