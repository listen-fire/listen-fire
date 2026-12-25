//! Routing read from source: every `listen to <traversal> fire …` across
//! the project's files is the routing table, each as the checker plans it,
//! and the arrival a run it fires is handed.

use std::collections::{BTreeMap, HashMap};

use std::rc::Rc;

use movement_engine::listen_judge::{ArrivedRecord, Judging, PlanArrival, PluginAnswers, Reading, UndecidedReason, Verdict, arrival_as_read, host_calls, judge_arrival, named_fields};
use movement_engine::stamp::{Stamped, stamped};
use movement_engine::listen_landing::{DeclaredPayload, FileScope, PayloadScope};
use movement_parser::ast::{RValue, Statement};
use movement_parser::catalog::types::{CatalogSnapshot, InstanceSchema};
use movement_parser::listen_plan::{HopJudged, ListenPlan};
use serde_json::Value as Json;

use crate::arrivals::ArrivalIn;
use crate::json::{Js, Obj};
use crate::plugin_answers::{AnswersHost, Refused};

/// What a judgement asks with: the instant (epoch ms) `WITHIN` measures
/// from, and the host its filter's host functions are asked of.
pub struct Asking<'a, H> {
    pub now_ms: f64,
    pub host: &'a H,
}

// By hand: a derive would ask the host itself to be Copy.
impl<H> Clone for Asking<'_, H> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<H> Copy for Asking<'_, H> {}

/// One `listen` statement, with its instance's construction resolved (`FileListener`).
#[derive(Debug, Clone)]
pub struct Listen {
    /// The file it is in, by name.
    pub file: String,
    /// The adapter slug (the construction's callee, import alias resolved).
    pub adapter: String,
    pub movement_name: String,
    /// The credential its construction names (`connect … using X`), by its
    /// name in the secrets (an import alias resolved); None when the
    /// construction names none, and for a host unit.
    pub credential: Option<String>,
    /// The node it states its untyped landing is (`-[:Requests]-><Payment>`):
    /// an arrival whose landing does not fit it never reaches the listen.
    pub payload: Option<DeclaredPayload>,
    /// Its construction's other arguments (`{ base: "CRM" }`), by name, as
    /// their source text: those the module declares as position args say
    /// which position the connection is in (RunningExternal::position_settings).
    pub args: Vec<(String, String)>,
    /// How it is watched, as the checker planned its traversal
    /// (`listen to crm-[c:Company WHERE …]->`): arrivals on its last edge
    /// fire it.
    pub plan: ListenPlan,
    /// The edges its fired function waits on off the records a delivery
    /// hands its run: a delivery that fires it opens its run's waits on them
    /// as it is kept, so what lands while the run sits in the queue still
    /// counts.
    pub trigger_awaits: TriggerAwaits,
    /// Each record type its connection's module keys some fields of by ids
    /// other than their names, as the catalog says (`fieldIds`): an
    /// arrival's records are read by name before they are judged.
    pub field_ids: FieldIds,
    /// Its connection's schema, as the checker instantiates it: an arrival's
    /// records are judged with each field filled as its declared type
    /// promises, as a run reads it (a list left out, at any depth, the empty
    /// list).
    pub schema: Option<InstanceSchema>,
}

/// Each record type's `fieldIds` in a connection's schema (name → id), by
/// the record type's name; only types that have any.
pub type FieldIds = HashMap<String, serde_json::Map<String, Json>>;

/// The edges a fired function waits on off the records its run is handed at
/// delivery, as the checker stamps them on its parameter.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TriggerAwaits {
    /// Off the trigger itself (`opensWaits`).
    pub own: Vec<String>,
    /// Off each record the arrival carries, by the record type it states
    /// (`carriedAwaits`): an arrival that fires carries each record of the
    /// type its hop lands on, whichever member of a union it is under.
    pub carried: BTreeMap<String, Vec<String>>,
}

impl Listen {
    /// The listen's pipeline: what its receipts, its runs, its polls and
    /// its resolved heads name it by: `listen:<file>:<movement>:` and the
    /// first 8 hex digits of the sha256 of its plan's identity, its types
    /// written by the names they show (crate::listen_name), and of its
    /// connection's construction, so two in one file that fire one function
    /// are two listens, and so is one whose connection is constructed with
    /// another credential or other arguments: each has its own receipts, and
    /// its own heads, listed afresh.
    pub fn pipeline(&self) -> String {
        crate::listen_name::of(self)
    }

    /// The pipeline `plan` names this listen by, `plan` written as
    /// crate::listen_name writes it.
    pub(crate) fn named_by(&self, plan: &ListenPlan) -> String {
        use sha2::{Digest, Sha256};
        let mut args = self.args.clone();
        args.sort();
        let construction = serde_json::json!({ "credential": self.credential, "args": args });
        let named = format!("{}\n{construction}", plan.identity());
        let digest: String = Sha256::digest(named.as_bytes()).iter().take(4).map(|byte| format!("{byte:02x}")).collect();
        format!("listen:{}:{}:{digest}", self.file, self.movement_name)
    }

    /// Whether a delivery for `credential` reaches this listen (the
    /// platform's per-trigger credential narrowing): a listen whose
    /// construction names a credential hears only that credential's
    /// deliveries. A listen that names none hears every delivery, and a
    /// delivery that names none (addressed to the module's install, which
    /// serves every connection) reaches every listen.
    pub fn hears(&self, credential: Option<&str>) -> bool {
        match (self.credential.as_deref(), credential) {
            (Some(own), Some(delivered)) => own == delivered,
            _ => true,
        }
    }

    /// Whether it is a listen on a traversal of `adapter` whose last edge is `edge`.
    pub fn is_on(&self, adapter: &str, edge: &str) -> bool {
        self.adapter == adapter && self.plan.last_edge() == Some(edge)
    }

    /// Whether an arrival on `edge` of `adapter` is this listen's: it fires on
    /// it (`is_on`), or `edge` is one of the earlier hops the host resolves,
    /// whose arrivals (a module reporting its parents' changes) list its
    /// heads again (crate::resolve).
    pub fn hears_of(&self, adapter: &str, edge: &str) -> bool {
        self.is_on(adapter, edge)
            || (self.adapter == adapter && self.plan.member_plans().iter().any(|plan| plan.hops.iter().any(|hop| hop.judged == HopJudged::Resolved && hop.edge == edge)))
    }

    /// Whether `arrival`, delivered for `credential`, fires this listen, as
    /// the judge finds its filters: each host function it reaches asked of
    /// `asking.host`, and the arrival judged again with the answer, until
    /// the judge needs no more. None when the arrival is not this listen's
    /// to judge: the arrival came for another connection, or it is marked
    /// for this listen's own sake (`notFor` its pipeline); nothing is said
    /// of those. An arrival with no landing skips at the last hop.
    pub async fn fires(&self, arrival: &ArrivalIn, credential: Option<&str>, asking: Asking<'_, impl AnswersHost>) -> Option<Verdict> {
        let planned = match self.planned(arrival, credential)? {
            Ok(planned) => planned,
            Err(skips) => return Some(skips),
        };
        let mut answers = PluginAnswers::default();
        // The judge asks one host term per judgement.
        for _ in 0..=host_calls(&self.plan) {
            let questions = match judge_arrival(&self.plan, &planned, Judging { now_ms: asking.now_ms, answers: &answers }) {
                Verdict::Asks(questions) => questions,
                verdict => return Some(verdict),
            };
            match asking.host.answer(&questions).await {
                Ok(answered) => {
                    for question in &questions {
                        if let Some(answer) = answered.get(question) {
                            answers.insert(question, answer.clone());
                        }
                    }
                }
                Err(Refused { plugin, why }) => {
                    let reason = format!("{plugin}, which this listen's filter calls, answered an error ({why})");
                    return Some(Verdict::Undecided { reason: UndecidedReason::Unjudgeable(reason) });
                }
            }
        }
        let reason = format!("the judge asked the host more often than this listen's filter calls host functions ({})", host_calls(&self.plan));
        Some(Verdict::Undecided { reason: UndecidedReason::Unjudgeable(reason) })
    }

    /// `fires`, judged once with no host function answered: what an
    /// arrival is before anything is asked (a filter that calls one `Asks`).
    pub fn verdict(&self, arrival: &ArrivalIn, credential: Option<&str>, now_ms: f64) -> Option<Verdict> {
        Some(match self.planned(arrival, credential)? {
            Ok(planned) => judge_arrival(&self.plan, &planned, Judging { now_ms, answers: &PluginAnswers::default() }),
            Err(skips) => skips,
        })
    }

    /// Whether the listen calls a host function in its filters: only then
    /// can an arrival wait for its host.
    pub fn asks_host(&self) -> bool {
        host_calls(&self.plan) > 0
    }

    /// `arrival` as the judge reads it, or the verdict it has before any
    /// filter is read (one with no landing skips at the last hop); None when
    /// it is not this listen's to judge.
    fn planned(&self, arrival: &ArrivalIn, credential: Option<&str>) -> Option<Result<PlanArrival, Verdict>> {
        let plan = &self.plan;
        if !self.hears(credential) || arrival.not_for.as_deref().is_some_and(|not_for| not_for == self.pipeline()) {
            return None;
        }
        let arrived = |record: &Js| {
            let unknown: Vec<String> = record.get("unknown").and_then(Js::as_array).map(|names| names.iter().filter_map(Js::as_str).map(str::to_string).collect()).unwrap_or_default();
            let record_type = record.get("recordType").and_then(Js::as_str).map(str::to_string);
            Some(ArrivedRecord { record_type, fields: json_of(record.get("fields")?), unknown })
        };
        let Some(landing) = arrival.landing.as_ref().and_then(arrived) else {
            return Some(Err(Verdict::Skips { hop: plan.hop_count().saturating_sub(1), reason: None }));
        };
        let reported = PlanArrival {
            edge: arrival.edge.clone(),
            key: arrival.key.clone(),
            landing,
            parents: arrival.parents.iter().map(arrived).collect(),
            taken_applied: arrival.taken_applied,
            // listen-fire keeps an arrival to the records its listen's
            // resolved hops list before it runs it (`FileSet::watches_under`,
            // where a delivery's runs start and where one is replayed), so
            // a verdict judged before that check starts nothing it refuses.
            scoped: true,
        };
        // Read as the engine's own judge reads it: a stamp two types show is
        // judged as neither, and the arrival is undecided, saying so.
        Some(arrival_as_read(&reported, Reading { plan, schema: self.schema.as_ref(), field_ids: &self.field_ids }).map_err(|reason| Verdict::Undecided { reason: UndecidedReason::Unjudgeable(reason) }))
    }

    /// The edges a run of this listen waits on off `parent`, a record its
    /// arrival carries (`TriggerAwaits::carried`, by the key of the type its
    /// hop lands on), by the type its stamp names (movement_engine::stamp);
    /// none owed, empty. Err, the one message, when two types show its stamp:
    /// whether a wait is owed depends on which type it is.
    pub fn awaited_off(&self, parent: &Js) -> Result<&[String], String> {
        // A stamp is read only where some wait is owed off a carried record.
        if self.trigger_awaits.carried.is_empty() {
            return Ok(&[]);
        }
        let Some(stamp) = parent.get("recordType").and_then(Js::as_str) else { return Ok(&[]) };
        let key = match self.schema.as_ref().map(|schema| stamped(schema, stamp)) {
            Some(Stamped::Key(key)) => key,
            Some(Stamped::NoType) | None => stamp,
            Some(Stamped::Ambiguous(ambiguous)) => return Err(ambiguous.message()),
        };
        Ok(self.trigger_awaits.carried.get(key).map_or(&[], Vec::as_slice))
    }

    /// What of an arrival's landing does not fit the node the listen states
    /// it is (`-[:Requests]-><Payment>`), one line each; empty when it fits,
    /// or the listen states none.
    pub fn misfits(&self, arrival: &ArrivalIn) -> Vec<String> {
        let Some(declared) = &self.payload else { return Vec::new() };
        match arrival.landing.as_ref().map(|landing| self.named(landing)).transpose() {
            Ok(named) => declared.misfits(&named.flatten().unwrap_or(Json::Null)),
            Err(ambiguous) => vec![ambiguous],
        }
    }

    /// A record's fields as the listen's program reads them, by name
    /// (`named_fields`): its module may key them by its own ids, which the
    /// catalog maps for the type its stamp names (movement_engine::stamp).
    /// None when it has none; Err, the one message, when two types show
    /// its stamp, as which type it is decides its names.
    fn named(&self, record: &Js) -> Result<Option<Json>, String> {
        let Some(fields) = record.get("fields").map(json_of) else { return Ok(None) };
        let key = match (self.schema.as_ref(), record.get("recordType").and_then(Js::as_str)) {
            (Some(schema), Some(stamp)) => match stamped(schema, stamp) {
                Stamped::Key(key) => Some(key),
                Stamped::NoType => Some(stamp),
                Stamped::Ambiguous(ambiguous) => return Err(ambiguous.message()),
            },
            (None, stamp) => stamp,
            (Some(_), None) => None,
        };
        let ids = key.and_then(|key| self.field_ids.get(key));
        Ok(Some(ids.map_or_else(|| fields.clone(), |ids| named_fields(&fields, ids))))
    }

}

/// A webhook subscription's scope, as a listen in the settings form
/// registered it before 0.13: its value of each of the module's
/// `subscriptionScopeKeys`, in their order. Empty for a module that declared
/// none.
pub type Scope = Vec<(String, String)>;

/// The construction argument `connect … using X` writes the credential to.
const CREDENTIAL_ARG: &str = "credentials";

/// The listens of a set of files, and a line for each one written there
/// that would never fire.
#[derive(Debug, Default)]
pub struct Listens {
    pub listens: Vec<Listen>,
    /// Each listen that would never fire, named where it is written: a
    /// listen the checker plans nothing for (it does not check, the catalog
    /// does not load, or it is in the settings form 0.13 retired), or a
    /// listen on a connection the file does not make. A session that routes refuses the set for them;
    /// one that only runs a function reads the listens it has.
    pub unwatched: Vec<String>,
}

/// `collectListens`: the listens of every file that parses. A payload node
/// the listen's file imports from another file is read from that file, the
/// way the checker links it, so the listens of a set depend on the whole set
/// and not on one file's text. Each is read from the checker's plan of it
/// against `catalog`; a file with one the checker plans none for still has
/// its other listens read.
pub fn listens_across(parsed: &[Rc<crate::sources::Parsed>], catalog: &Js) -> Listens {
    let programs: Vec<(&crate::sources::Parsed, &movement_parser::ast::Program)> = parsed.iter().filter_map(|p| p.program.as_ref().ok().map(|program| (&**p, program))).collect();
    let scopes: HashMap<String, FileScope<'_>> = programs.iter().map(|(file, program)| (file.name.clone(), FileScope::of(program))).collect();
    let mut snapshot = None;
    let mut read = Listens::default();
    for (file, program) in &programs {
        let (planned, unplanned) = match program.statements.iter().any(|s| matches!(s, Statement::Listen(_))) {
            true => plans_of(file, program, snapshot.get_or_insert_with(|| catalog_snapshot(catalog)).as_ref()),
            false => (Planned { plans: Vec::new(), types: Err("the file has no listen".into()) }, Vec::new()),
        };
        read.unwatched.extend(unplanned);
        listens_of(file, program, &scopes, planned, &mut read);
    }
    for listen in &mut read.listens {
        listen.adapter = crate::catalog::adapter_named(catalog, &listen.adapter);
    }
    if let Some(Ok(catalog)) = &snapshot {
        for listen in &mut read.listens {
            let schema = schema_of(catalog, listen);
            listen.field_ids = schema.map(field_ids_of).unwrap_or_default();
            listen.schema = schema.cloned();
        }
    }
    read
}

/// The schema of `listen`'s connection, as the checker instantiates it from
/// its construction.
fn schema_of<'c>(catalog: &'c CatalogSnapshot, listen: &Listen) -> Option<&'c movement_parser::catalog::types::InstanceSchema> {
    let credential_arg = catalog.adapter(&listen.adapter).and_then(movement_parser::catalog::helpers::credential_arg_of).map_or_else(|| CREDENTIAL_ARG.to_string(), |arg| arg.name.clone());
    let credential = listen.credential.clone().map(|credential| (credential_arg, credential));
    let args: movement_parser::catalog::snapshot::Args = listen.args.iter().cloned().chain(credential).collect();
    catalog.instantiate(&listen.adapter, &args)
}

/// The `fieldIds` of each record type in `schema`.
fn field_ids_of(schema: &movement_parser::catalog::types::InstanceSchema) -> FieldIds {
    schema
        .positions
        .iter()
        .filter_map(|(name, position)| {
            let ids = position.field_ids.as_ref().filter(|ids| !ids.is_empty())?;
            Some((name.clone(), ids.iter().map(|(field, id)| (field.clone(), Json::String(id.clone()))).collect()))
        })
        .collect()
}

/// The catalog as the checker reads it, or why it does not load.
fn catalog_snapshot(catalog: &Js) -> Result<CatalogSnapshot, String> {
    CatalogSnapshot::load(&movement_parser::util::form::read_json_text(&catalog.to_json())).map_err(|e| e.to_string())
}

/// Where a listen is written, as a line about it begins.
fn listen_at(file: &crate::sources::Parsed, at: movement_parser::ast::Loc) -> String {
    format!("{}:{}:{}", file.path.display(), at.line, at.col)
}

/// What one file's check says of its listens: how it plans each, and the
/// check joined to the file, which a listen's stated landing is read by
/// (Err, why the check's answer is not there to read).
struct Planned {
    plans: Vec<(ListenPlan, TriggerAwaits)>,
    types: Result<movement_engine::program::Checked, String>,
}

/// How the checker plans each `listen to <traversal>` of `file`, in source
/// order, and a line for each listen it plans none for, naming where it is
/// written: one in the settings form is never planned.
fn plans_of(file: &crate::sources::Parsed, program: &movement_parser::ast::Program, catalog: Result<&CatalogSnapshot, &String>) -> (Planned, Vec<String>) {
    let traversals = || {
        program.statements.iter().filter_map(|s| match s {
            Statement::Listen(listen) if listen.path.is_some() => Some(listen),
            _ => None,
        })
    };
    let unwatched = |at: movement_parser::ast::Span, why: &str| {
        let fires = traversals().find(|listen| listen.span == at).map_or_else(|| "a listen".to_string(), |listen| format!("the listen that fires {}", listen.movement));
        format!("{} {fires} {why}, so nothing would fire it", listen_at(file, at.start))
    };
    let settings = program.statements.iter().filter_map(|s| match s {
        Statement::Listen(listen) if listen.path.is_none() => Some(format!(
            "{} the listen that fires {} is in the settings form (`listen to {} {{ … }}`), retired in 0.13, so nothing would fire it",
            listen_at(file, listen.span.start),
            listen.movement,
            listen.instance
        )),
        _ => None,
    });
    let settings: Vec<String> = settings.collect();
    let catalog = match catalog {
        Ok(catalog) => catalog,
        Err(why) => {
            let lines = traversals().map(|listen| unwatched(listen.span, &format!("is not planned, as the catalog does not load ({why})")));
            return (Planned { plans: Vec::new(), types: Err(format!("the catalog does not load ({why})")) }, lines.chain(settings).collect());
        }
    };
    // The file's own parse is checked: lf parses with every slot marked for
    // the eager export (`ExprSlot::eager`), which the checker never reads.
    let options = movement_checker::CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    let answer = movement_checker::answer::check_answer(program, catalog, options);
    let plans = answer.listens.iter().map(|plan| {
        let awaits = trigger_awaits_of(program, &answer, plan);
        (plan.clone(), awaits)
    });
    let plans = plans.collect();
    let types = movement_engine::program::join_check(movement_engine::program::File::of_parse(file.source(), program.clone()), &answer.to_json());
    (Planned { plans, types }, answer.unwatched.iter().map(|at| unwatched(*at, "does not check")).chain(settings).collect())
}

/// The edges the check stamps on the parameter of the function `plan` fires,
/// where a run of it enters its trigger (`<declaration>/params/0`): those
/// awaited off the trigger, and off each record type its arrival carries, by
/// that type. The function is declared in `program`, or in the library the
/// check's link resolves `program`'s import of its name to, whose stamps name
/// that file.
fn trigger_awaits_of(program: &movement_parser::ast::Program, answer: &movement_checker::answer::Answer, plan: &ListenPlan) -> TriggerAwaits {
    let declared = program.statements.iter().position(|s| matches!(s, Statement::Movement(declared) if declared.name == plan.movement));
    let (file, declaration) = match declared {
        Some(index) => (None, format!("/statements/{index}")),
        None => {
            let imports = answer.link.as_ref().and_then(|link| link.get("imports")).and_then(serde_json::Value::as_array);
            let imported = imports.into_iter().flatten().find(|i| i.get("local").and_then(serde_json::Value::as_str) == Some(plan.movement.as_str()) && i.get("kind").and_then(serde_json::Value::as_str) == Some("movement"));
            let place = |key: &str| imported.and_then(|i| i.get(key)).and_then(serde_json::Value::as_str).map(str::to_string);
            let (Some(file), Some(declaration)) = (place("file"), place("declaration")) else { return TriggerAwaits::default() };
            (Some(file), declaration)
        }
    };
    let path = format!("{declaration}/params/0");
    let on_param = || {
        answer.stamps.iter().filter(|stamp| stamp.get("file").and_then(serde_json::Value::as_str) == file.as_deref() && stamp.get("path").and_then(serde_json::Value::as_str) == Some(path.as_str()))
    };
    let edges = |edges: &serde_json::Value| edges.as_array().map(|edges| edges.iter().filter_map(|e| e.as_str().map(str::to_string)).collect::<Vec<_>>());
    let own = on_param().find_map(|stamp| edges(stamp.get("opensWaits")?)).unwrap_or_default();
    let by_type = on_param().find_map(|stamp| stamp.get("carriedAwaits")?.as_object());
    let carried = by_type.into_iter().flatten().filter_map(|(record_type, awaited)| Some((record_type.clone(), edges(awaited)?))).collect();
    TriggerAwaits { own, carried }
}

/// Each instance's adapter, credential and other arguments, by the
/// instance's name: the connections `program` makes itself. A file cannot
/// export a connection, so a listen's instance is one of these or a host unit.
fn constructions_of(program: &movement_parser::ast::Program) -> HashMap<String, (String, Option<String>, Vec<(String, String)>)> {
    let originals = import_originals(program);
    let mut constructions = HashMap::new();
    for statement in &program.statements {
        if let Statement::Assign(assign) = statement
            && let RValue::Construct { construct } = &assign.value
        {
            let adapter = originals.get(&construct.callee).cloned().unwrap_or_else(|| construct.callee.clone());
            let credential = construct
                .args
                .iter()
                .find(|a| a.name == CREDENTIAL_ARG)
                .and_then(|a| movement_parser::catalog::helpers::unwrap_credential_arg(&a.value.raw))
                .map(|local| originals.get(&local).cloned().unwrap_or(local));
            let mut args: Vec<(String, String)> = construct.args.iter().filter(|a| a.name != CREDENTIAL_ARG).map(|a| (a.name.clone(), a.value.raw.clone())).collect();
            args.sort();
            constructions.insert(assign.name.clone(), (adapter, credential, args));
        }
    }
    constructions
}

/// Each name `program` imports under an alias, to the name it imports.
fn import_originals(program: &movement_parser::ast::Program) -> HashMap<String, String> {
    let mut originals = HashMap::new();
    for statement in &program.statements {
        if let Statement::Import(import) = statement {
            for name in &import.names {
                if let Some(alias) = &name.alias {
                    originals.insert(alias.clone(), name.name.clone());
                }
            }
        }
    }
    originals
}

/// The listens of one file into `read`, one for each of `plans`. One whose
/// instance is neither a connection the file makes nor a host unit is named
/// in `read.unwatched` instead.
fn listens_of(file: &crate::sources::Parsed, program: &movement_parser::ast::Program, scopes: &HashMap<String, FileScope<'_>>, planned: Planned, read: &mut Listens) {
    let Planned { plans, types } = planned;
    let constructions = constructions_of(program);
    let scope = &scopes[&file.name];
    let connection = |instance: &str, at: movement_parser::ast::Loc, fires: &str| {
        // A unit the file does not bind itself is the host's own.
        let unit = movement_parser::version::RUN_HOST_UNITS.iter().find(|u| **u == instance).map(|u| (u.to_string(), None, Vec::new()));
        constructions.get(instance).cloned().or(unit).ok_or_else(|| {
            let why = match scope.imports(instance) {
                true => "is imported from another file, which cannot make a connection",
                false => "is no connection this file makes",
            };
            format!("{} the listen that fires {fires} is on `{instance}`, which {why}, so nothing would fire it", listen_at(file, at))
        })
    };
    for (plan, trigger_awaits) in plans {
        let written = program.statements.iter().find_map(|s| match s {
            Statement::Listen(listen) if listen.path.is_some() && listen.instance == plan.connection && listen.movement == plan.movement => Some(listen.span.start),
            _ => None,
        });
        let (adapter, credential, args) = match connection(&plan.connection, written.unwrap_or(movement_parser::ast::Loc { line: 1, col: 1 }), &plan.movement) {
            Ok(made) => made,
            Err(line) => {
                read.unwatched.push(line);
                continue;
            }
        };
        // The node the listen states its untyped landing is: what lands
        // reaches it only when it fits.
        let read_landing = |name: &str| {
            let types = types.as_ref().map_err(|why| format!("the check of its file does not join it: {why}"))?;
            DeclaredPayload::of(name, &PayloadScope { scope, scopes, types: Some(types) })
        };
        let payload = match plan.landing.as_deref().map(read_landing).transpose() {
            Ok(payload) => payload.flatten(),
            Err(why) => {
                read.unwatched.push(format!("{} the listen that fires {} states a landing it cannot read ({why}), so nothing would fire it", listen_at(file, written.unwrap_or(movement_parser::ast::Loc { line: 1, col: 1 })), plan.movement));
                continue;
            }
        };
        read.listens.push(Listen {
            file: file.name.clone(),
            adapter,
            movement_name: plan.movement.clone(),
            credential,
            payload,
            args,
            plan,
            trigger_awaits,
            field_ids: FieldIds::default(),
            schema: None,
        });
    }
}

/// A record's fields as the judge reads them.
fn json_of(value: &Js) -> Json {
    serde_json::from_str(&value.to_json()).unwrap_or(Json::Null)
}

/// The arrival a listen on a traversal fires on, as its run is handed it:
/// the engine binds the fired function's parameter to `arrival.landing`, as
/// a wait binds what lands on its edge. What it is about and who acted ride
/// with it, and the run is stamped with when it happened at its provider
/// (now, when its module names no time), so its writes say when the change
/// they follow happened (conformance/arrival-triggers.json).
pub fn arrival_trigger_of(pipeline_input_id: &str, adapter_type: &str, arrival: &ArrivalIn, now: &str) -> Js {
    let mut landed = Obj::new();
    landed.insert("adapterType".into(), Js::str(adapter_type));
    landed.insert("edge".into(), Js::str(&arrival.edge));
    landed.insert("landing".into(), arrival.landing.clone().unwrap_or(Js::Null));
    if !arrival.parents.is_empty() {
        landed.insert("parents".into(), Js::Arr(arrival.parents.clone()));
    }
    if let Some(about) = &arrival.about {
        landed.insert("about".into(), about.clone());
    }
    let occurred = arrival.occurred_at.as_deref().and_then(crate::units::ms_of).map(crate::units::iso_of);
    let mut out = Obj::new();
    out.insert("pipelineInputId".into(), Js::str(pipeline_input_id));
    out.insert("adapterType".into(), Js::str(adapter_type));
    out.insert("triggerType".into(), Js::str("arrival"));
    out.insert("arrival".into(), Js::Obj(landed));
    out.insert("occurredAt".into(), Js::str(occurred.as_deref().unwrap_or(now)));
    Js::Obj(out)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::sources::{MovementFile, Parsed};
    use movement_engine::listen_judge::{PluginAnswer, PluginQuestion};
    use std::path::PathBuf;

    /// A module `inbox` whose `Notes` its connection pushes, made with a
    /// credential or none: a schema for each.
    const NOTES_CATALOG: &str = r#"{"adapters":{"inbox":{"constructionArgs":[{"kind":"credential","name":"credentials","required":false}],"canFire":true,"schemas":{"":{"positions":{"Note":{"properties":{},"edges":{}}},"collections":{"Notes":{"target":"Note","readable":false,"listenable":true,"delivery":"connection"}},"writableRoots":{}},"inbox_main":{"positions":{"Note":{"properties":{},"edges":{}}},"collections":{"Notes":{"target":"Note","readable":false,"listenable":true,"delivery":"connection"}},"writableRoots":{}},"Inbox B":{"positions":{"Note":{"properties":{},"edges":{}}},"collections":{"Notes":{"target":"Note","readable":false,"listenable":true,"delivery":"connection"}},"writableRoots":{}}}}},"credentials":{"inbox_main":{"adapters":["inbox"]},"Inbox B":{"adapters":["inbox"]}},"plugins":{}}"#;

    /// Every listen across the files, against `NOTES_CATALOG`.
    fn collect_listens(files: &[MovementFile]) -> Vec<Listen> {
        let read = listens_across(&Parsed::each(files, &[]), &js(NOTES_CATALOG));
        assert!(read.unwatched.is_empty(), "{:?}", read.unwatched);
        read.listens
    }

    fn js(text: &str) -> Js {
        Js::parse(text.as_bytes()).unwrap()
    }

    /// A CRM whose companies are a listenable root, delivered to the
    /// connection; a company's comments a listenable edge.
    const CRM_CATALOG: &str = r#"{"adapters":{"acme_crm":{"canFire":true,"constructionArgs":[],"schemas":{"":{"positions":{
      "Company":{"properties":{"id":"text","Name":"text"},"edges":{"Comments":{"target":"Comment","listenable":true,"identity":"Id","delivery":"connection"}}},
      "Comment":{"properties":{"Id":"text","Text":"text"},"edges":{}}},
      "collections":{"Company":{"target":"Company","listenable":true,"identity":"id","delivery":"connection"}},
      "writableRoots":{}}}}},"credentials":{},"plugins":{}}"#;

    /// Two listens on the CRM's companies and one on its comments, in a file `crm`.
    const CRM_LISTENS: &str = "import { acme_crm as crm_kind } from adapters\nimport { acme } from credentials\n\ncrm = connect crm_kind using acme\n\nfunction welcome(c: <crm-[:Company]->>) {\n  return c.Name\n}\n\nfunction note(c: <crm-[:Company]->>) {\n  return c.Name\n}\n\nfunction answer(k: <crm-[:Comment]->>) {\n  return k.Text\n}\n\nlisten to crm-[c:Company WHERE c.Name != \"Ignored\"]-> fire welcome\nlisten to crm-[:Company]-> fire note\nlisten to crm-[:Company]->-[:Comments]-> fire answer\n";

    /// A listen in the settings form, retired in 0.13, written after `CRM_LISTENS`.
    const SETTINGS_LISTEN: &str = "listen to crm { events: [\"company.created\"] } fire welcome\n";

    fn crm_listens() -> Vec<Listen> {
        let files = vec![MovementFile { name: "crm".into(), path: PathBuf::from("crm.mvt"), source: CRM_LISTENS.into(), version: None }];
        let read = listens_across(&Parsed::each(&files, &[]), &js(CRM_CATALOG));
        assert_eq!(read.unwatched, Vec::<String>::new());
        read.listens
    }

    /// An arrival of a company on the CRM's root edge, its fields as given.
    fn company(fields: &str) -> ArrivalIn {
        landed_as("Company", fields)
    }

    /// An arrival on the CRM's root edge whose landing says it is a `record_type`.
    fn landed_as(record_type: &str, fields: &str) -> ArrivalIn {
        let text = format!(r#"{{"arrivals":[{{"edge":"Company","identity":"company-1","landing":{{"recordId":"company-1","recordType":"{record_type}","fields":{fields}}}}}]}}"#);
        crate::arrivals::arrivals_of(&js(&text)).unwrap().remove(0)
    }

    /// 0.18.2: a CRM whose types are keyed by its module's ids, `tblA` showing
    /// `Deals` and `tblB` showing `other`, with a listen on deals that have no
    /// tags, and an arrival a module not yet released again stamped `Deals`
    /// that leaves its tags out.
    fn judged_by_name(other: &str) -> Verdict {
        let text = r#"{"arrivals":[{"edge":"Deals","identity":"deal-1","landing":{"recordId":"deal-1","recordType":"Deals","fields":{"id":"deal-1","Name":"Acme"}}}]}"#;
        let arrival = crate::arrivals::arrivals_of(&js(text)).unwrap().remove(0);
        deals_listen(other).verdict(&arrival, Some("acme"), 0.0).unwrap()
    }

    /// The listen `judged_by_name` judges by.
    pub(crate) fn deals_listen(other: &str) -> Listen {
        let catalog = format!(
            r#"{{"adapters":{{"acme_crm":{{"canFire":true,"constructionArgs":[],"schemas":{{"":{{"positions":{{
      "tblA":{{"displayName":"Deals","properties":{{"id":"text","Name":"text","Tags":{{"kind":"list","of":"text"}}}},"edges":{{}}}},
      "tblB":{{"displayName":"{other}","properties":{{"id":"text","Stage":"text"}},"edges":{{}}}}}},
      "collections":{{"Deals":{{"target":"tblA","listenable":true,"identity":"id","delivery":"connection"}}}},
      "writableRoots":{{}}}}}}}}}},"credentials":{{}},"plugins":{{}}}}"#
        );
        let source = "import { acme_crm as crm_kind } from adapters\nimport { acme } from credentials\n\ncrm = connect crm_kind using acme\n\nfunction welcome(c: <crm-[:Deals]->>) {\n  return c.Name\n}\n\nlisten to crm-[c:Deals WHERE count(c.Tags) == 0]-> fire welcome\n";
        let files = vec![MovementFile { name: "crm".into(), path: PathBuf::from("crm.mvt"), source: source.into(), version: None }];
        let read = listens_across(&Parsed::each(&files, &[]), &js(&catalog));
        assert_eq!(read.unwatched, Vec::<String>::new());
        read.listens.into_iter().next().unwrap()
    }

    /// A wait a run opens off a record its arrival carries is owed by the
    /// type the record's stamp names: the check keys what is owed by the
    /// type's key, `tblA`, and a parent an older module stamped `Deals` owes
    /// it. Where two types show `Deals` it is owed under neither, and says so.
    #[test]
    fn a_wait_off_a_parent_stamped_with_a_name_is_owed_by_the_type_it_names() {
        let parent = js(r#"{"recordId":"deal-1","recordType":"Deals","fields":{"id":"deal-1"}}"#);
        let mut listen = deals_listen("Stages");
        listen.trigger_awaits.carried.insert("tblA".into(), vec!["Comments".into()]);
        assert_eq!(listen.awaited_off(&parent), Ok(["Comments".to_string()].as_slice()));
        let mut listen = deals_listen("Deals");
        listen.trigger_awaits.carried.insert("tblA".into(), vec!["Comments".into()]);
        let Err(reason) = listen.awaited_off(&parent) else { panic!("owed under one of two types") };
        assert!(reason.contains("a record's type is 'Deals'"), "{reason}");
    }

    /// A listen's name is its walk as written: a second type that shows
    /// `Deals`, gained later by the connection (a copied base), leaves the
    /// name, and so the state kept under it, as it was.
    #[test]
    fn a_listens_name_is_the_same_when_its_connection_gains_a_second_type_showing_the_name_its_hop_lands_on() {
        assert_eq!(deals_listen("Deals").pipeline(), deals_listen("Stages").pipeline());
    }

    /// Two types of one connection show `Deals`, and two plans, built by
    /// hand, differ only in which of them the hop lands on: their walks as
    /// written are one walk, so they have one name, as on 0.18.1. No program
    /// text plans such a pair: two walks to two tables of one name differ in
    /// an earlier hop or a WHERE, which the name holds.
    #[test]
    fn two_plans_that_differ_only_in_which_of_two_types_showing_one_name_they_mean_have_one_name() {
        let first = deals_listen("Deals");
        let mut second = first.clone();
        second.plan.hops[0].to = "tblB".into();
        assert_eq!(first.pipeline(), second.pipeline());
    }

    /// Where both types show `Deals`, which fields are lists depends on which
    /// one the record is: the arrival is undecided with the engine's one
    /// message, as the engine's own judge has it, never skipped as another
    /// record type.
    #[test]
    fn an_arrival_stamped_with_a_name_two_types_show_is_undecided_naming_both() {
        let verdict = judged_by_name("Deals");
        let Verdict::Undecided { reason: UndecidedReason::Unjudgeable(reason) } = &verdict else { panic!("not undecided: {verdict:?}") };
        assert!(reason.contains("a record's type is 'Deals'") && reason.contains("'tblA'") && reason.contains("'tblB'"), "{reason}");
    }

    /// Where only `tblA` shows `Deals`, the arrival is a `tblA`: its left out
    /// tags are the empty list and the listen fires.
    #[test]
    fn an_arrival_stamped_with_the_name_one_type_shows_is_judged_as_that_type() {
        assert_eq!(judged_by_name("Stages"), Verdict::Fires);
    }

    #[test]
    fn a_listen_is_read_from_its_plan_and_one_in_the_settings_form_is_named_as_never_firing() {
        let listens = crm_listens();
        let read: Vec<(&str, Option<&str>, Option<&str>)> = listens.iter().map(|l| (l.movement_name.as_str(), l.credential.as_deref(), l.plan.hops.last().map(|h| h.edge.as_str()))).collect();
        assert_eq!(read, [("welcome", Some("acme"), Some("Company")), ("note", Some("acme"), Some("Company")), ("answer", Some("acme"), Some("Comments"))]);
        assert_eq!(listens[0].adapter, "acme_crm");
        assert!(listens[0].is_on("acme_crm", "Company") && !listens[0].is_on("acme_crm", "Comments"));
        let files = vec![MovementFile { name: "crm".into(), path: PathBuf::from("crm.mvt"), source: format!("{CRM_LISTENS}{SETTINGS_LISTEN}"), version: None }];
        let read = listens_across(&Parsed::each(&files, &[]), &js(CRM_CATALOG));
        assert_eq!(read.listens.len(), 3, "the file's other listens are read");
        assert_eq!(read.unwatched, ["crm.mvt:21:1 the listen that fires welcome is in the settings form (`listen to crm { … }`), retired in 0.13, so nothing would fire it"]);
    }

    #[test]
    fn a_listen_on_a_traversal_is_named_by_its_file_its_function_its_plan_and_its_connection() {
        let listens = crm_listens();
        let identity = listens[0].plan.identity();
        use sha2::{Digest, Sha256};
        let named = format!("{identity}\n{}", r#"{"args":[],"credential":"acme"}"#);
        let digest: String = Sha256::digest(named.as_bytes()).iter().take(4).map(|b| format!("{b:02x}")).collect();
        assert_eq!(listens[0].pipeline(), format!("listen:crm:welcome:{digest}"));
        // A connection constructed otherwise is another listen.
        let elsewhere = Listen { credential: Some("acme_b".into()), ..listens[0].clone() };
        assert_ne!(elsewhere.pipeline(), listens[0].pipeline(), "another credential");
        let based = |args: &[(&str, &str)]| Listen { args: args.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(), ..listens[0].clone() };
        assert_ne!(based(&[("base", "\"one\"")]).pipeline(), listens[0].pipeline(), "other arguments");
        assert_eq!(based(&[("base", "\"one\""), ("space", "\"s\"")]).pipeline(), based(&[("space", "\"s\""), ("base", "\"one\"")]).pipeline(), "in any order");
        // Two listens in one file firing one function on two paths are two listens.
        let twice = CRM_LISTENS.replace("listen to crm-[:Company]-> fire note", "listen to crm-[c:Company WHERE c.Name != \"Other\"]-> fire welcome");
        let files = vec![MovementFile { name: "crm".into(), path: PathBuf::from("crm.mvt"), source: twice, version: None }];
        let listens = listens_across(&Parsed::each(&files, &[]), &js(CRM_CATALOG)).listens;
        let welcomes: Vec<String> = listens.iter().filter(|l| l.movement_name == "welcome").map(Listen::pipeline).collect();
        assert_eq!(welcomes.len(), 2);
        assert_ne!(welcomes[0], welcomes[1]);
    }

    #[test]
    fn a_listen_on_a_traversal_the_check_plans_nothing_for_is_named_where_it_is_written_and_the_files_other_listens_read() {
        // Without a catalog the checker plans nothing.
        let files = vec![MovementFile { name: "crm".into(), path: PathBuf::from("crm.mvt"), source: CRM_LISTENS.into(), version: None }];
        let read = listens_across(&Parsed::each(&files, &[]), &Js::Null);
        assert_eq!(read.unwatched.len(), 3, "{:?}", read.unwatched);
        assert!(read.unwatched[0].starts_with("crm.mvt:18:1 the listen that fires welcome is not planned, as the catalog does not load ("), "{:?}", read.unwatched);
        assert!(read.unwatched[0].ends_with(", so nothing would fire it"), "{:?}", read.unwatched);
        assert!(read.listens.is_empty());
        // One the check refuses: its WHERE reads a field companies do not have.
        let bogus = CRM_LISTENS.replace("listen to crm-[:Company]-> fire note", "listen to crm-[c:Company WHERE c.Bogus == \"x\"]-> fire note");
        let files = vec![MovementFile { name: "crm".into(), path: PathBuf::from("crm.mvt"), source: bogus, version: None }];
        let read = listens_across(&Parsed::each(&files, &[]), &js(CRM_CATALOG));
        assert_eq!(read.unwatched[0], "crm.mvt:19:1 the listen that fires note does not check, so nothing would fire it");
        let kept: Vec<&str> = read.listens.iter().map(|l| l.movement_name.as_str()).collect();
        assert_eq!(kept, ["welcome", "answer"], "the file's other listens are read");
    }

    #[test]
    fn a_listen_on_a_connection_imported_from_another_file_is_named_as_never_firing() {
        // The checker refuses it (a file exports no connection: MOV_IMPORT_NOT_EXPORTED, MOV_LISTEN_NOT_INSTANCE), so it plans nothing for it.
        let connections = "import { acme_crm as crm_kind } from adapters\nimport { acme } from credentials\n\ncrm = connect crm_kind using acme\n";
        let traversal = "import { crm } from \"connections\"\n\nfunction welcome(c: <crm-[:Company]->>) {\n  return c.Name\n}\n\nlisten to crm-[:Company]-> fire welcome\n";
        let file = |name: &str, source: &str| MovementFile { name: name.into(), path: PathBuf::from(format!("{name}.mvt")), source: source.into(), version: None };
        let mut catalog = js(CRM_CATALOG);
        if let Js::Obj(top) = &mut catalog {
            top.insert("files".into(), js(&format!(r#"{{"connections":{{"source":{}}}}}"#, Js::str(connections).to_json())));
        }
        let read = listens_across(&Parsed::each(&[file("connections", connections), file("welcome", traversal)], &[]), &catalog);
        assert_eq!(read.unwatched, ["welcome.mvt:7:1 the listen that fires welcome does not check, so nothing would fire it"]);
    }

    /// A function a listen fires by its import waits where the library
    /// declares it: its parameter's stamps are the library's.
    #[test]
    fn a_listen_firing_an_imported_function_opens_the_waits_its_library_stamps() {
        let library = "import { acme_crm as crm_kind } from adapters\ncrm = connect crm_kind\nexport function discuss(c: <crm-[:Company]->>) {\n  k = await new c-[:Comments]->\n  return k.Text\n}\n";
        let root = "import { acme_crm as crm_kind } from adapters\nimport { discuss as talk } from \"lib/discuss\"\ncrm = connect crm_kind\nlisten to crm-[:Company]-> fire talk\n";
        let catalog = CRM_CATALOG.replace(r#""plugins":{}}"#, &format!(r#""plugins":{{}},"files":{{"lib/discuss":{{"source":{}}}}}}}"#, serde_json::to_string(library).unwrap()));
        let files = vec![
            MovementFile { name: "main".into(), path: PathBuf::from("main.mvt"), source: root.into(), version: None },
            MovementFile { name: "lib/discuss".into(), path: PathBuf::from("lib/discuss.mvt"), source: library.into(), version: None },
        ];
        let read = listens_across(&Parsed::each(&files, &[]), &js(&catalog));
        assert_eq!(read.unwatched, Vec::<String>::new());
        let [talk] = read.listens.as_slice() else { panic!("{:?}", read.listens) };
        assert_eq!((talk.movement_name.as_str(), talk.trigger_awaits.own.as_slice()), ("talk", ["Comments".to_string()].as_slice()));
    }

    #[test]
    fn a_listen_on_a_traversal_fires_on_an_arrival_its_where_takes_and_skips_one_it_does_not() {
        let welcome = &crm_listens()[0];
        assert_eq!(welcome.verdict(&company(r#"{"id":"company-1","Name":"Osprey"}"#), Some("acme"), 0.0), Some(Verdict::Fires));
        assert_eq!(welcome.verdict(&company(r#"{"id":"company-1","Name":"Ignored"}"#), Some("acme"), 0.0), Some(Verdict::Skips { hop: 0, reason: None }));
        assert_eq!(welcome.verdict(&company(r#"{"id":"company-1","Name":"Osprey"}"#), Some("another"), 0.0), None, "another connection's");
    }

    #[test]
    fn an_arrival_on_the_listened_edge_name_fires_only_when_it_landed_on_the_record_type_the_listen_lands_on() {
        let welcome = &crm_listens()[0];
        let osprey = r#"{"id":"company-1","Name":"Osprey"}"#;
        assert_eq!(welcome.verdict(&landed_as("Comment", osprey), Some("acme"), 0.0), Some(Verdict::Skips { hop: 0, reason: Some("it has record type Comment, not Company, which this listen's Company lands on".into()) }), "another record type's edge of the same name");
        let untyped = crate::arrivals::arrivals_of(&js(&format!(r#"{{"arrivals":[{{"edge":"Company","identity":"company-1","landing":{{"fields":{osprey}}}}}]}}"#))).unwrap().remove(0);
        assert_eq!(
            welcome.verdict(&untyped, Some("acme"), 0.0),
            Some(Verdict::Undecided { reason: movement_engine::listen_judge::UndecidedReason::Unjudgeable("the arrival acme_crm reported on Company does not say its record type, so it cannot be told from another record type's Company (this listen's lands on Company)".into()) })
        );
    }

    /// The CRM, its module keying a company's `Name` as `name` (`fieldIds`).
    fn crm_keyed_by_ids() -> Vec<Listen> {
        let catalog = CRM_CATALOG.replace(r#""properties":{"id":"text","Name":"text"},"#, r#""properties":{"id":"text","Name":"text"},"fieldIds":{"Name":"name"},"#);
        let source = "import { acme_crm as crm_kind } from adapters\nimport { acme } from credentials\n\ncrm = connect crm_kind using acme\n\nfunction welcome(c: <crm-[:Company]->>) {\n  return c.Name\n}\n\nlisten to crm-[c:Company WHERE c.Name == \"Acme\"]-> fire welcome\n";
        let files = vec![MovementFile { name: "crm".into(), path: PathBuf::from("crm.mvt"), source: source.into(), version: None }];
        let read = listens_across(&Parsed::each(&files, &[]), &js(&catalog));
        assert_eq!(read.unwatched, Vec::<String>::new());
        read.listens
    }

    #[test]
    fn an_arrival_keyed_by_its_modules_field_ids_is_judged_by_the_names_the_listen_reads() {
        let welcome = &crm_keyed_by_ids()[0];
        assert_eq!(welcome.verdict(&company(r#"{"id":"company-1","name":"Acme"}"#), Some("acme"), 0.0), Some(Verdict::Fires));
        assert_eq!(welcome.verdict(&company(r#"{"id":"company-1","name":"Osprey"}"#), Some("acme"), 0.0), Some(Verdict::Skips { hop: 0, reason: None }));
    }

    /// A company's `Tags` declared a list (never absent): an arrival that
    /// leaves it out, or carries it null, is judged with the empty list, as
    /// the run it fires reads it.
    #[test]
    fn an_arrival_that_leaves_out_a_declared_list_is_judged_with_the_empty_list() {
        let catalog = CRM_CATALOG.replace(r#""properties":{"id":"text","Name":"text"},"#, r#""properties":{"id":"text","Name":"text","Tags":{"kind":"list","of":"text"}},"#);
        assert_ne!(catalog, CRM_CATALOG);
        let source = "import { acme_crm as crm_kind } from adapters\nimport { acme } from credentials\n\ncrm = connect crm_kind using acme\n\nfunction welcome(c: <crm-[:Company]->>) {\n  return c.Name\n}\n\nlisten to crm-[c:Company WHERE c.Tags == []]-> fire welcome\n";
        let files = vec![MovementFile { name: "crm".into(), path: PathBuf::from("crm.mvt"), source: source.into(), version: None }];
        let read = listens_across(&Parsed::each(&files, &[]), &js(&catalog));
        assert_eq!(read.unwatched, Vec::<String>::new());
        let welcome = &read.listens[0];
        for fields in [r#"{"id":"company-1","Name":"Acme"}"#, r#"{"id":"company-1","Name":"Acme","Tags":null}"#] {
            assert_eq!(welcome.verdict(&company(fields), Some("acme"), 0.0), Some(Verdict::Fires), "{fields}");
        }
        assert_eq!(welcome.verdict(&company(r#"{"id":"company-1","Name":"Acme","Tags":["vip"]}"#), Some("acme"), 0.0), Some(Verdict::Skips { hop: 0, reason: None }));
    }

    /// A list never absent inside a held record (`c.Mark?.Items`) and a
    /// level deeper (`c.Mark?.Inner.Marks`), left out by the arrival: judged
    /// as the empty list at each depth, as the run it fires reads it.
    #[test]
    fn an_arrival_that_leaves_out_a_declared_list_inside_a_held_record_is_judged_with_the_empty_list() {
        let held = |position: &str| format!(r#"{{"kind":"maybeAbsent","of":{{"kind":"record","position":{{"kind":"position","position":"{position}"}}}}}}"#);
        let catalog = CRM_CATALOG.replace(r#""properties":{"id":"text","Name":"text"},"#, &format!(r#""properties":{{"id":"text","Name":"text","Mark":{}}},"#, held("Mark")));
        let catalog = catalog.replacen(r#""positions":{"#, &format!(r#""positions":{{"Mark":{{"properties":{{"Items":{{"kind":"list","of":"text"}},"Inner":{}}},"edges":{{}}}},"Depth":{{"properties":{{"Marks":{{"kind":"list","of":"text"}}}},"edges":{{}}}},"#, held("Depth")), 1);
        assert_ne!(catalog, CRM_CATALOG);
        let listen = |filter: &str| {
            let source = format!("import {{ acme_crm as crm_kind }} from adapters\nimport {{ acme }} from credentials\n\ncrm = connect crm_kind using acme\n\nfunction welcome(c: <crm-[:Company]->>) {{\n  return c.Name\n}}\n\nlisten to crm-[c:Company WHERE {filter}]-> fire welcome\n");
            let files = vec![MovementFile { name: "crm".into(), path: PathBuf::from("crm.mvt"), source, version: None }];
            let read = listens_across(&Parsed::each(&files, &[]), &js(&catalog));
            assert_eq!(read.unwatched, Vec::<String>::new(), "{filter}");
            read.listens.into_iter().next().unwrap()
        };
        let held = r#"{"id":"company-1","Name":"Acme","Mark":{"Inner":{}}}"#;
        for filter in ["count(c.Mark?.Items) == 0", "count(c.Mark?.Inner?.Marks) == 0"] {
            assert_eq!(listen(filter).verdict(&company(held), Some("acme"), 0.0), Some(Verdict::Fires), "{filter}");
            assert_eq!(listen(filter).verdict(&company(r#"{"id":"company-1","Name":"Acme","Mark":{"Items":["x"],"Inner":{"Marks":["y"]}}}"#), Some("acme"), 0.0), Some(Verdict::Skips { hop: 0, reason: None }), "{filter}");
        }
    }

    #[test]
    fn a_field_its_module_could_not_read_leaves_a_listen_reading_it_undecided_and_the_rest_judged() {
        let listens = crm_listens();
        let unread = |unknown: &str| {
            crate::arrivals::arrivals_of(&js(&format!(r#"{{"arrivals":[{{"edge":"Company","identity":"company-1","landing":{{"recordType":"Company","fields":{{"id":"company-1","Name":null}},"unknown":["{unknown}"]}}}}]}}"#))).unwrap().remove(0)
        };
        assert_eq!(
            listens[0].verdict(&unread("Name"), Some("acme"), 0.0),
            Some(Verdict::Undecided { reason: movement_engine::listen_judge::UndecidedReason::Unjudgeable("acme_crm could not read Name of the arrival on Company, which this listen's filter reads".into()) }),
            "never read as absent, which would skip it"
        );
        assert_eq!(listens[1].verdict(&unread("Name"), Some("acme"), 0.0), Some(Verdict::Fires), "a listen reading no unknown field is judged as usual");
    }

    #[test]
    fn an_arrival_marked_not_for_a_listen_runs_every_other_listen_on_its_edge_and_not_that_one() {
        let listens = crm_listens();
        let mut arrival = company(r#"{"id":"company-1","Name":"Osprey"}"#);
        arrival.not_for = Some(listens[1].pipeline());
        let on_edge: Vec<(&str, Option<Verdict>)> =
            listens.iter().filter(|l| l.is_on("acme_crm", "Company")).map(|l| (l.movement_name.as_str(), l.verdict(&arrival, Some("acme"), 0.0))).collect();
        assert_eq!(on_edge, [("welcome", Some(Verdict::Fires)), ("note", None)], "the listen it is not for is not judged, so nothing is said of it");
    }

    /// The event the TypeScript host hands the same arrival's run
    /// (movement-engine `arrivalTriggerOf`): one table, read by both.
    #[test]
    fn an_arrival_is_handed_to_its_run_as_the_shared_table_of_triggers_says() {
        let table: Json = serde_json::from_str(include_str!("../../../packages/engine-contracts/conformance/arrival-triggers.json")).unwrap();
        let cases = table["cases"].as_array().unwrap();
        assert!(!cases.is_empty());
        for case in cases {
            let text = |key: &str| case[key].as_str().unwrap().to_string();
            let reported = js(&serde_json::json!({ "arrivals": [case["arrival"]] }).to_string());
            let arrival = crate::arrivals::arrivals_of(&reported).unwrap().remove(0);
            let trigger = arrival_trigger_of(&text("pipelineInputId"), &text("adapterType"), &arrival, &text("now"));
            assert_eq!(json_of(&trigger), case["trigger"], "{}", text("name"));
        }
    }

    /// The pipelines the TypeScript host names the same listens by
    /// (movement-engine `listenPipeline`): one table, read by both.
    #[test]
    fn a_listen_on_a_traversal_is_named_as_the_shared_table_of_pipelines_names_it() {
        let table: Json = serde_json::from_str(include_str!("../../../packages/engine-contracts/conformance/listen-pipelines.json")).unwrap();
        let cases = table["cases"].as_array().unwrap();
        assert!(!cases.is_empty());
        for case in cases {
            let plan: ListenPlan = serde_json::from_value(case["plan"].clone()).unwrap();
            // Pairs, in the order the construction writes them: a JSON object would reach here sorted.
            let args = case["args"].as_array().unwrap().iter().map(|pair| (pair[0].as_str().unwrap().to_string(), pair[1].as_str().unwrap().to_string())).collect();
            let listen = Listen {
                file: case["file"].as_str().unwrap().into(),
                adapter: plan.adapter.clone(),
                movement_name: plan.movement.clone(),
                credential: case["credential"].as_str().map(str::to_string),
                payload: None,
                args,
                plan,
                trigger_awaits: TriggerAwaits::default(),
                field_ids: FieldIds::default(),
                schema: None,
            };
            assert_eq!(listen.pipeline(), case["pipeline"].as_str().unwrap(), "{}", case["case"]);
        }
    }

    /// The table of cases the engine's TypeScript is held to as well
    /// (`listenHearsCredential`).
    #[test]
    fn hears_matches_the_shared_table_of_cases() {
        let table: Json = serde_json::from_str(include_str!("../../../packages/engine-contracts/conformance/listen-hears.json")).unwrap();
        let cases = table["cases"].as_array().unwrap();
        assert!(!cases.is_empty());
        for case in cases {
            let listen = Listen {
                file: "f".into(),
                adapter: "notes".into(),
                movement_name: "m".into(),
                credential: case["listen"].as_str().map(str::to_string),
                payload: None,
                args: Vec::new(),
                plan: serde_json::from_str(r#"{"movement":"m","connection":"n","adapter":"notes","hops":[]}"#).unwrap(),
                trigger_awaits: TriggerAwaits::default(),
                field_ids: FieldIds::default(),
                schema: None,
            };
            assert_eq!(listen.hears(case["delivery"].as_str()), case["hears"].as_bool().unwrap(), "{}", case["case"]);
        }
    }

    #[test]
    fn a_listen_names_its_constructions_credential_and_hears_only_its_deliveries() {
        let source = "import { inbox } from adapters\nimport { inbox_main as a_cred, `Inbox B` } from credentials\n\na = connect inbox using a_cred\nb = connect inbox using `Inbox B`\nc = connect inbox\n\nfunction noted_a(n: <a-[:Notes]->>) {\n}\n\nfunction noted_b(n: <b-[:Notes]->>) {\n}\n\nfunction noted_c(n: <c-[:Notes]->>) {\n}\n\nlisten to a-[:Notes]-> fire noted_a\nlisten to b-[:Notes]-> fire noted_b\nlisten to c-[:Notes]-> fire noted_c\n";
        let files = vec![MovementFile { name: "noted".into(), path: PathBuf::from("noted.mvt"), source: source.into(), version: None }];
        let listens = collect_listens(&files);
        let credentials: Vec<Option<&str>> = listens.iter().map(|l| l.credential.as_deref()).collect();
        assert_eq!(credentials, [Some("inbox_main"), Some("Inbox B"), None], "an alias is resolved to the secrets' name");
        let (a, c) = (&listens[0], &listens[2]);
        assert!(a.hears(Some("inbox_main")) && !a.hears(Some("Inbox B")), "a listen hears only its own connection's deliveries");
        assert!(a.hears(None), "a delivery that names no credential reaches every listen");
        assert!(c.hears(Some("inbox_main")) && c.hears(None), "a listen whose construction names none hears every delivery");
    }

    /// A `talk` module whose messages carry their sender's email as a
    /// claim, and the team's pure `isMember`.
    const TEAM_CATALOG: &str = r#"{"adapters":{"talk":{"canFire":true,"constructionArgs":[],"schemas":{"":{"positions":{
      "Message":{"properties":{"Id":"text","Name":"text","User Email":{"kind":"branded","of":"text","brands":["claim:email/address"]}},"edges":{}}},
      "collections":{"Messages":{"target":"Message","listenable":true,"delivery":"connection"}},"writableRoots":{}}}}},"credentials":{},
      "plugins":{"@lf-platform/team/isMember":{"args":["e"],"priced":false,"requiredArgs":["e"],"argTypes":{"e":{"kind":"branded","of":"text","brands":["claim:email/address"]}},
        "effects":{},"output":{"kind":"value","type":"boolean"},"package":"@lf-platform/team","name":"isMember","pure":true}}}"#;

    pub(crate) fn team_listen() -> Listen {
        let source = "import { `@lf-platform/team` as team } from plugins\nimport { talk } from adapters\nt = connect talk\n\nfunction heard(m: <t-[:Message]->>) {\n  return m.Name\n}\n\nlisten to t-[m:Messages WHERE m.Name != \"bot\" AND team.isMember(m.`User Email`)]-> fire heard\n";
        let files = vec![MovementFile { name: "team".into(), path: PathBuf::from("team.mvt"), source: source.into(), version: None }];
        let read = listens_across(&Parsed::each(&files, &[]), &js(TEAM_CATALOG));
        assert_eq!(read.unwatched, Vec::<String>::new());
        read.listens.into_iter().next().unwrap()
    }

    pub(crate) fn said_by(name: &str, email: &str) -> ArrivalIn {
        said_as(&format!("m-{name}"), name, email)
    }

    /// A message `id` from `name` at `email`.
    pub(crate) fn said_as(id: &str, name: &str, email: &str) -> ArrivalIn {
        let text = format!(r#"{{"arrivals":[{{"edge":"Messages","identity":"{id}","landing":{{"recordId":"{id}","recordType":"Message","fields":{{"Id":"{id}","Name":"{name}","User Email":"{email}"}}}}}}]}}"#);
        crate::arrivals::arrivals_of(&js(&text)).unwrap().remove(0)
    }

    /// A team host: its members, whether it can be reached, whether it
    /// answers an error, and every question it was asked.
    #[derive(Default)]
    pub(crate) struct Team {
        pub members: Vec<&'static str>,
        pub down: bool,
        pub failing: bool,
        pub asked: std::cell::RefCell<Vec<PluginQuestion>>,
    }

    impl AnswersHost for Team {
        async fn answer(&self, questions: &[PluginQuestion]) -> Result<PluginAnswers, Refused> {
            let mut answers = PluginAnswers::default();
            for question in questions {
                self.asked.borrow_mut().push(question.clone());
                if self.failing {
                    return Err(Refused { plugin: question.plugin.clone(), why: "bad_request — not an address".into() });
                }
                let answer = match self.down {
                    true => PluginAnswer::Unreachable("connection refused".into()),
                    false => PluginAnswer::Value(Json::Bool(question.args.first().and_then(Json::as_str).is_some_and(|email| self.members.contains(&email)))),
                };
                answers.insert(question, answer);
            }
            Ok(answers)
        }
    }

    fn fired(listen: &Listen, arrival: &ArrivalIn, team: &Team) -> Option<Verdict> {
        let runtime = tokio::runtime::Builder::new_current_thread().build().unwrap();
        runtime.block_on(listen.fires(arrival, None, Asking { now_ms: 0.0, host: team }))
    }

    #[test]
    fn a_listen_asks_its_host_function_and_is_judged_by_the_answer() {
        let listen = team_listen();
        assert!(listen.asks_host());
        assert!(!crm_listens()[0].asks_host());
        let team = Team { members: vec!["ann@acme.com"], ..Team::default() };
        assert_eq!(fired(&listen, &said_by("ann", "ann@acme.com"), &team), Some(Verdict::Fires), "a member");
        assert_eq!(fired(&listen, &said_by("eve", "eve@evil.com"), &team), Some(Verdict::Skips { hop: 0, reason: None }), "a stranger");
        assert_eq!(team.asked.borrow().len(), 2, "one question each");
        assert_eq!(fired(&listen, &said_by("bot", "ann@acme.com"), &team), Some(Verdict::Skips { hop: 0, reason: None }), "a local term that fails");
        assert_eq!(team.asked.borrow().len(), 2, "asks nothing");
        let question = &team.asked.borrow()[0];
        assert_eq!((question.plugin.as_str(), question.args.as_slice()), ("@lf-platform/team/isMember", [Json::String("ann@acme.com".into())].as_slice()));
    }

    #[test]
    fn a_host_that_cannot_be_reached_leaves_the_arrival_waiting_and_one_that_errs_leaves_it_unjudged() {
        let listen = team_listen();
        let down = Team { down: true, ..Team::default() };
        let Some(Verdict::Undecided { reason: UndecidedReason::HostUnreachable { plugin, .. } }) = fired(&listen, &said_by("ann", "ann@acme.com"), &down) else { panic!("waiting for the host") };
        assert_eq!(plugin, "@lf-platform/team/isMember");
        let failing = Team { failing: true, ..Team::default() };
        assert_eq!(
            fired(&listen, &said_by("ann", "ann@acme.com"), &failing),
            Some(Verdict::Undecided { reason: UndecidedReason::Unjudgeable("@lf-platform/team/isMember, which this listen's filter calls, answered an error (bad_request — not an address)".into()) })
        );
    }

    #[test]
    fn a_listen_names_its_file_not_its_place() {
        let file = |name: &str, movement: &str| MovementFile {
            name: name.into(),
            path: PathBuf::from(format!("{name}.mvt")),
            source: format!("import {{ inbox }} from adapters\nb = connect inbox\n\nfunction {movement}(n: <b-[:Notes]->>) {{\n}}\n\nlisten to b-[:Notes]-> fire {movement}\n"),
            version: None,
        };
        let pairs = |files: &[MovementFile]| {
            let mut pairs: Vec<(String, String)> = collect_listens(files).into_iter().map(|l| (l.file, l.movement_name)).collect();
            pairs.sort();
            pairs
        };
        let (orders, alerts) = (file("orders/sync", "sync"), file("alerts", "alert"));
        let forward = pairs(&[orders.clone(), alerts.clone()]);
        assert_eq!(forward, vec![("alerts".to_string(), "alert".to_string()), ("orders/sync".to_string(), "sync".to_string())]);
        assert_eq!(pairs(&[alerts, orders]), forward);
    }

}
