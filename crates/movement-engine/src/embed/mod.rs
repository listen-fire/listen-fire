//! The engine embedded in a Rust program: a run driven with typed inputs,
//! its requests answered by host traits you implement, its outcome typed.
//!
//! ```text
//! check(source, &catalog)                         -> problems, before anything runs
//! run(&mut hosts, RunInput).await                  -> Outcome (finished, parked, failed…)
//! resume(&mut hosts, RunInput, state, wake).await  -> Outcome, when a park is due
//! ```
//!
//! This is the same engine the JSON boundary drives (crate::begin, the WASM
//! artifact and the `listen-fire` command): a run here is one segment, its requests
//! the ones crate::host builds, read into typed host calls (serve.rs). The
//! families a host leaves unfilled refuse what they are asked.
//!
//! Every host call is asynchronous, in one shape (hosts.rs): the engine may
//! have several requests out at once (the arms of an `all(...)`, the members
//! of a concurrent `map`), and the run starts each as soon as it is made and
//! hands each answer back as it lands, in whatever order that is, as `listen-fire`
//! does over the JSON route. The run is a plain future: any executor drives
//! it, and a host that answers from memory finishes it on its first poll.

#[cfg(test)]
mod conversions;
mod data;
#[cfg(test)]
mod earlier_hops;
#[cfg(test)]
mod edge_count;
#[cfg(test)]
mod end_to_end;
mod hosts;
#[cfg(test)]
mod library_records;
#[cfg(test)]
mod list_entry_members;
#[cfg(test)]
mod narrowed_hop;
#[cfg(test)]
mod hop_limit;
#[cfg(test)]
mod membership;
#[cfg(test)]
mod number_folds;
#[cfg(test)]
mod typed_sorts;
mod serve;
#[cfg(test)]
pub(crate) mod test_time;
#[cfg(test)]
mod text_joined;
#[cfg(test)]
mod text_part_list;
#[cfg(test)]
mod to_iso_value;
#[cfg(test)]
mod walk_parts;
#[cfg(test)]
mod parsed_answers;
#[cfg(test)]
mod date_params;
#[cfg(test)]
mod empty_date;
#[cfg(test)]
mod missing_list;
#[cfg(test)]
mod field_function_values;
#[cfg(test)]
mod written_list;
#[cfg(test)]
mod function_list;
#[cfg(test)]
mod plugin_values;

pub use data::{Data, FileDescriptor, FileRef, RecordRef};
pub use hosts::*;

use serde_json::{Value as Json, json};

use crate::executor::{ProtocolError, Step};

/// The language this engine reads: the toolchain release. A movement pinned
/// to a release of another compatibility key is refused by name.
pub use movement_parser::version::LANGUAGE_VERSION;
pub use crate::recording::{Level as RecordingLevel, Recording};

/// The host families a run may ask, each one optional.
#[derive(Default)]
pub struct Hosts<'h> {
    store: Option<&'h mut dyn Store>,
    models: Option<&'h mut dyn Models>,
    judge: Option<&'h mut dyn Judge>,
    files: Option<&'h mut dyn Files>,
    adapters: Option<&'h mut dyn Adapters>,
    modules: Option<&'h mut dyn Modules>,
    secrets: Option<&'h mut dyn Secrets>,
    clock: Option<&'h mut dyn Clock>,
    runs: Option<&'h mut dyn Runs>,
    trace: Option<&'h mut dyn Trace>,
}

impl<'h> Hosts<'h> {
    pub fn new() -> Hosts<'h> {
        Hosts::default()
    }
    pub fn store(mut self, store: &'h mut dyn Store) -> Self {
        self.store = Some(store);
        self
    }
    pub fn models(mut self, models: &'h mut dyn Models) -> Self {
        self.models = Some(models);
        self
    }
    pub fn judge(mut self, judge: &'h mut dyn Judge) -> Self {
        self.judge = Some(judge);
        self
    }
    pub fn files(mut self, files: &'h mut dyn Files) -> Self {
        self.files = Some(files);
        self
    }
    pub fn adapters(mut self, adapters: &'h mut dyn Adapters) -> Self {
        self.adapters = Some(adapters);
        self
    }
    pub fn modules(mut self, modules: &'h mut dyn Modules) -> Self {
        self.modules = Some(modules);
        self
    }
    pub fn secrets(mut self, secrets: &'h mut dyn Secrets) -> Self {
        self.secrets = Some(secrets);
        self
    }
    /// Without one, the clock is the run's pinned instant and ids count up.
    pub fn clock(mut self, clock: &'h mut dyn Clock) -> Self {
        self.clock = Some(clock);
        self
    }
    /// Without one, a `fire` fails its run: nothing here starts another.
    pub fn runs(mut self, runs: &'h mut dyn Runs) -> Self {
        self.runs = Some(runs);
        self
    }
    pub(crate) fn has_runs(&self) -> bool {
        self.runs.is_some()
    }
    pub fn trace(mut self, trace: &'h mut dyn Trace) -> Self {
        self.trace = Some(trace);
        self
    }

    /// The optional host methods these hosts serve, by path: the engine asks
    /// an optional one only of a host that lists it.
    fn serves(&self) -> Vec<&'static str> {
        let mut serves = vec!["adapters.resolve", "adapters.call"];
        if self.models.is_some() {
            serves.push("llm.extractCall.call");
        }
        if self.judge.is_some() {
            serves.push("llm.arbitrateEntities");
        }
        if self.modules.is_some() {
            serves.push("llm.transforms.invoke");
        }
        if self.runs.is_some() {
            serves.push("runs.fire");
        }
        if self.store.as_deref().is_some_and(Store::keeps_parks) {
            serves.extend([
                "park.sink.recordJoin",
                "park.sink.commitTimerPark",
                "park.sink.commitAwaitPark",
                "park.sink.decrementJoin",
                "park.sink.persistBranchExport",
                "park.sink.collectBranchExports",
                "park.sink.cancelSubtrees",
                "park.sink.commitSuspension",
                "park.wake",
                "park.waits.mark",
                "park.waits.open",
                "park.waits.arrivals",
                "park.waits.note",
                "park.sources.save",
                "park.sources.load",
            ]);
        }
        serves
    }
}

/// What the movements are checked and run against: the adapters, the
/// credentials and the plugins, as a catalog snapshot
/// (docs/contracts/catalog-snapshot.md). Kept as its text, since its maps
/// are ordered.
#[derive(Debug, Clone)]
pub struct Catalog {
    text: String,
    snapshot: movement_parser::catalog::types::CatalogSnapshot,
}

impl Catalog {
    /// A snapshot's JSON text, refused when it does not read as one.
    pub fn from_json(text: &str) -> Result<Catalog, String> {
        let snapshot = movement_parser::catalog::types::CatalogSnapshot::load(text)?;
        Ok(Catalog { text: text.to_string(), snapshot })
    }

    pub fn snapshot(&self) -> &movement_parser::catalog::types::CatalogSnapshot {
        &self.snapshot
    }
}

impl Default for Catalog {
    fn default() -> Catalog {
        Catalog::from_json(r#"{"adapters":{},"credentials":{},"plugins":{}}"#).expect("the empty catalog reads")
    }
}

/// One problem the checker found, at its line and column (1-based); a pin
/// this release does not read is at neither (0, 0).
#[derive(Debug, Clone, PartialEq)]
pub struct Problem {
    pub code: String,
    pub message: String,
    pub line: usize,
    pub column: usize,
    pub severity: Severity,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    Error,
    Warning,
    Info,
}

/// What the checker says of `source` against `catalog`, for a movement
/// pinned to `language_version` (a release's version: `LANGUAGE_VERSION`
/// for one written today). A run checks again before it runs anything.
pub fn check(source: &str, catalog: &Catalog, language_version: &str) -> Vec<Problem> {
    use movement_checker::host::native::NativeZones;
    if let Some(refusal) = movement_checker::language_version_diagnostic(language_version) {
        return vec![version_problem(refusal)];
    }
    let options = movement_checker::CheckOptions { upgrading_from: None, limiting_function: None, zones: &NativeZones };
    match movement_checker::check_source(source, &catalog.snapshot, options) {
        Err(refusal) => vec![parse_problem(&refusal)],
        Ok(diagnostics) => problems_of(diagnostics),
    }
}

pub use movement_checker::functions::{FunctionEffects, FunctionFacts as Function, FunctionParameter};

/// Each top level function of `source` with what it may do, in source
/// order. `Err` holds the problems `check` gives when the check has an
/// error, since the list of a program that does not run answers nothing.
/// An entry's `effects.complete` is false where some call could not be
/// followed (a plugin that declares no effects, a function imported from
/// another file): the function may then do anything.
pub fn functions(source: &str, catalog: &Catalog, language_version: &str) -> Result<Vec<Function>, Vec<Problem>> {
    use movement_checker::host::native::NativeZones;
    if let Some(refusal) = movement_checker::language_version_diagnostic(language_version) {
        return Err(vec![version_problem(refusal)]);
    }
    let options = movement_checker::CheckOptions { upgrading_from: None, limiting_function: None, zones: &NativeZones };
    match movement_checker::functions_of(source, &catalog.snapshot, options) {
        Err(refusal) => Err(vec![parse_problem(&refusal)]),
        Ok((diagnostics, list)) => {
            let problems = problems_of(diagnostics);
            if problems.iter().any(|p| p.severity == Severity::Error) { Err(problems) } else { Ok(list) }
        }
    }
}

fn external(text: &str) -> String {
    movement_parser::util::form::external_text(text).into_owned()
}

fn version_problem(refusal: movement_checker::Diagnostic) -> Problem {
    Problem { code: refusal.code, message: external(&refusal.message), line: 0, column: 0, severity: Severity::Error }
}

fn parse_problem(refusal: &movement_checker::ParseRefusal) -> Problem {
    Problem { code: "MOV_PARSE".into(), message: external(&refusal.message), line: refusal.loc.line, column: refusal.loc.col, severity: Severity::Error }
}

fn problems_of(diagnostics: Vec<movement_checker::Diagnostic>) -> Vec<Problem> {
    diagnostics
        .into_iter()
        .map(|d| Problem {
            code: d.code,
            message: external(&d.message),
            line: d.span.start.line,
            column: d.span.start.col,
            severity: match d.severity {
                None => Severity::Error,
                Some(movement_checker::Severity::Warning) => Severity::Warning,
                Some(movement_checker::Severity::Info) => Severity::Info,
            },
        })
        .collect()
}

/// Every `listen to <traversal> fire <function>` in `source`, as the checker
/// plans it against `catalog`: which function an arrival on which edge
/// fires, and the filters it is judged by. Routing is the host's: hand each
/// arrival to [`Listen::judge`] of every listen on its edge, and run the
/// function of each it fires. A listen the checker plans none for (one that
/// does not check, or in the settings form, `listen to x { … }`, retired in
/// 0.13) routes nothing and is left out; [`check`] says why.
#[derive(Debug, Clone, PartialEq)]
pub struct Listen {
    /// The adapter the listened instance connects (its import alias resolved).
    pub adapter: String,
    pub function: String,
    /// The traversal as written, from its instance (`world-[m:Monsters WHERE m.Level > 3]->`).
    pub path: String,
    /// The edge the traversal ends on: what an arrival lands on to reach this listen.
    pub edge: String,
    /// How the checker plans it: each hop and the filter it is judged by.
    pub plan: ListenPlan,
    /// Each record type its connection's module keys some fields of by ids
    /// other than their names (the catalog's `fieldIds`).
    field_ids: std::collections::HashMap<String, serde_json::Map<String, Json>>,
    /// Its connection's schema, as the checker instantiates it: a record is
    /// judged with each field filled as its declared type promises, as a run
    /// reads it (a list left out, at any depth, the empty list).
    schema: Option<movement_parser::catalog::types::InstanceSchema>,
}

/// Whether an arrival fires a listen ([`Listen::judge`]).
pub use crate::listen_judge::{ArrivedRecord, Explanation, Judging, PlanArrival, PluginAnswer, PluginAnswers, PluginQuestion, UndecidedReason, Verdict as ListenVerdict};
pub use movement_parser::listen_plan::ListenPlan;

impl Listen {
    /// Whether `arrival` (on this listen's edge) fires it as of `judging`
    /// (the instant `WITHIN` measures from, the answers the host holds to
    /// the questions it was asked), as listen-fire's judge decides: each
    /// record it carries is read by the names the program writes, then
    /// judged against the plan's filters. A record of another record type
    /// skips; an `Undecided` verdict runs nothing, and says why, which a host
    /// reports rather than drops; an `Asks` verdict names the host functions
    /// to ask before judging again. A hop the plan marks `resolved` whose
    /// record the arrival does not carry is the host's to judge: it lists
    /// that hop's members, keeps those that match, and hands over only an
    /// arrival under one of them, saying so (`arrival.scoped`). Unscoped,
    /// such an arrival is `Undecided`, never fired under every member.
    pub fn judge(&self, arrival: &PlanArrival, judging: Judging<'_>) -> ListenVerdict {
        // A stamp two types show is judged as neither: the arrival is
        // undecided, saying so.
        match crate::listen_judge::arrival_as_read(arrival, crate::listen_judge::Reading { plan: &self.plan, schema: self.schema.as_ref(), field_ids: &self.field_ids }) {
            Ok(arrival) => crate::listen_judge::judge_arrival(&self.plan, &arrival, judging),
            Err(reason) => ListenVerdict::Undecided { reason: crate::listen_judge::UndecidedReason::Unjudgeable(reason) },
        }
    }
}

pub fn listens(source: &str, catalog: &Catalog, language_version: &str) -> Result<Vec<Listen>, String> {
    use movement_parser::ast::{RValue, Statement};
    if let Some(refusal) = movement_parser::version::refusal(language_version, LANGUAGE_VERSION) {
        return Err(refusal);
    }
    let form = movement_parser::util::form::form_of_text(source);
    let program = movement_parser::stmt::parse_program(&form, true)
        .map_err(|e| format!("{} (line {}, col {})", movement_parser::util::form::external_text(&e.message), e.loc.line, e.loc.col))?;
    let options = movement_checker::CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
    let mut plans = movement_checker::answer::check_answer(&program, &catalog.snapshot, options).listens.into_iter();
    let mut aliases = std::collections::HashMap::new();
    let mut instances = std::collections::HashMap::new();
    let mut out = Vec::new();
    for statement in &program.statements {
        match statement {
            Statement::Import(import) => {
                for name in &import.names {
                    aliases.insert(name.alias.clone().unwrap_or_else(|| name.name.clone()), name.name.clone());
                }
            }
            Statement::Assign(assign) => {
                if let RValue::Construct { construct } = &assign.value {
                    let written = aliases.get(&construct.callee).cloned().unwrap_or_else(|| construct.callee.clone());
                    let adapter = catalog.snapshot.adapter_connected(&written, construct.own).map_or_else(|| written.clone(), str::to_string);
                    // The instance's schema, as the checker instantiates it: the credential by the name it is imported as.
                    let credential_arg = catalog.snapshot.adapter(&adapter).and_then(movement_parser::catalog::helpers::credential_arg_of).map_or_else(|| "credentials".to_string(), |arg| arg.name.clone());
                    let args: movement_parser::catalog::snapshot::Args = construct
                        .args
                        .iter()
                        .map(|arg| {
                            let raw = arg.value.raw.trim();
                            let credential = (arg.name == credential_arg).then(|| movement_parser::catalog::helpers::unwrap_credential_arg(raw)).flatten();
                            (arg.name.clone(), credential.map_or_else(|| raw.to_string(), |local| aliases.get(&local).cloned().unwrap_or(local)))
                        })
                        .collect();
                    instances.insert(assign.name.clone(), (adapter, args));
                }
            }
            Statement::Listen(listen) => {
                let (Some((adapter, args)), Some(head)) = (instances.get(&listen.instance), &listen.path) else { continue };
                // The checker plans each listen it accepts, in source order.
                let Some(plan) = plans.as_slice().first().filter(|plan| plan.connection == listen.instance && plan.movement == listen.movement).cloned() else { continue };
                plans.next();
                let spelled = crate::traverse::spell_path_head(head);
                let edge = last_edge(&spelled)?;
                let path = movement_parser::util::form::external_text(&spelled).into_owned();
                let schema = catalog.snapshot.instantiate(adapter, args);
                let field_ids = schema
                    .map(|schema| {
                        schema.positions.iter().filter_map(|(name, position)| Some((name.clone(), position.field_ids.as_ref()?.iter().map(|(field, id)| (field.clone(), Json::String(id.clone()))).collect()))).collect()
                    })
                    .unwrap_or_default();
                out.push(Listen { adapter: adapter.clone(), function: listen.movement.clone(), path, edge, plan, field_ids, schema: schema.cloned() });
            }
            _ => {}
        }
    }
    Ok(out)
}

/// The edge a listen's traversal ends on.
fn last_edge(path: &str) -> Result<String, String> {
    use movement_parser::lowering::expression::{Expression, TraversalStep};
    // A traversal is an expression once something is read off its end.
    let probe = format!("{path}.`__embed_probe__`");
    let tree = movement_parser::expr::parse_expression(&probe).map_err(|e| format!("{path}: {e:?}"))?;
    let lowered = movement_parser::lowering::lower_expression(&tree, &probe).map_err(|e| format!("{path}: {e:?}"))?;
    let Expression::Traverse { steps, .. } = lowered else { return Err(format!("{path}: not a traversal")) };
    steps
        .iter()
        .rev()
        .find_map(|step| match step {
            TraversalStep::Edge(step) => Some(step.edge_type_id.clone()),
            _ => None,
        })
        .ok_or_else(|| format!("{path}: no edge"))
}

/// The event a run is fired by: what an adapter would deliver for it.
#[derive(Debug, Clone, PartialEq)]
pub struct Event {
    /// The adapter the event comes from (the listened instance's).
    pub adapter_type: String,
    /// Which of the adapter's events it is (`player.joined`).
    pub event_type: Option<String>,
    /// The record the event is about, by its type and id.
    pub record_type: Option<String>,
    pub external_id: Option<String>,
    pub change_type: Option<String>,
    /// The event's own data: the record's fields.
    pub payload: Data,
    /// When it happened, ISO 8601.
    pub occurred_at: Option<String>,
}

impl Event {
    pub fn new(adapter_type: impl Into<String>, payload: Data) -> Event {
        Event { adapter_type: adapter_type.into(), event_type: None, record_type: None, external_id: None, change_type: None, payload, occurred_at: None }
    }
    pub fn of_type(mut self, event_type: impl Into<String>) -> Event {
        self.event_type = Some(event_type.into());
        self
    }
    /// The record the event is about.
    pub fn about(mut self, record_type: impl Into<String>, external_id: impl Into<String>) -> Event {
        self.record_type = Some(record_type.into());
        self.external_id = Some(external_id.into());
        self
    }

    /// The trigger event as the run reads it (listen-fire's `trigger_event_of`).
    fn to_wire(&self, pipeline_input_id: &str) -> Json {
        let mut out = vec![
            ("pipelineInputId".to_string(), Data::text(pipeline_input_id)),
            ("adapterType".into(), Data::text(self.adapter_type.clone())),
            ("triggerType".into(), Data::text("webhook")),
            ("payload".into(), self.payload.clone()),
        ];
        if let Some(change) = &self.change_type {
            out.push(("changeType".into(), Data::text(change.clone())));
        }
        if let Some(record_type) = &self.record_type {
            out.push(("rootRecordType".into(), Data::text(record_type.clone())));
        }
        if let Some(id) = &self.external_id {
            let mut reference = vec![("adapterType".to_string(), Data::text(self.adapter_type.clone())), ("externalId".into(), Data::text(id.clone()))];
            if let Some(record_type) = &self.record_type {
                reference.push(("recordType".into(), Data::text(record_type.clone())));
            }
            out.push(("externalRecordRef".into(), Data::Map(reference)));
        }
        if let Some(event_type) = &self.event_type {
            out.push(("eventType".into(), Data::text(event_type.clone())));
        }
        if let Some(record_type) = &self.record_type {
            out.push(("recordType".into(), Data::text(record_type.clone())));
        }
        if let Some(at) = &self.occurred_at {
            out.push(("occurredAt".into(), Data::text(at.clone())));
        }
        Data::Map(out).to_wire()
    }
}

/// What fires a run: an arrival on a listen's last edge, or an event in the
/// shape a 0.12 host delivered.
#[derive(Debug, Clone, PartialEq)]
pub enum Trigger {
    Arrival(Arrival),
    Event(Event),
}

impl From<Arrival> for Trigger {
    fn from(arrival: Arrival) -> Trigger {
        Trigger::Arrival(arrival)
    }
}

impl From<Event> for Trigger {
    fn from(event: Event) -> Trigger {
        Trigger::Event(event)
    }
}

impl Trigger {
    fn to_wire(&self, pipeline_input_id: &str, now: &str) -> Json {
        match self {
            Trigger::Arrival(arrival) => arrival.to_wire(pipeline_input_id, now),
            Trigger::Event(event) => event.to_wire(pipeline_input_id),
        }
    }
}

/// A record as an arrival carries it: what landed, or a record it carries
/// from an earlier hop.
#[derive(Debug, Clone, PartialEq)]
pub struct Landing {
    pub record_id: Option<String>,
    pub record_type: Option<String>,
    /// Its fields, by the names a program reads them by (and its raw ones).
    pub fields: Data,
    /// The fields its module could not read (adapter protocol 2.6
    /// `unknown`): a filter reading one is undecided, and a run reads one as
    /// its module answers it, never as what its type promises.
    pub unknown: Vec<String>,
}

impl Landing {
    pub fn new(record_type: impl Into<String>, fields: Data) -> Landing {
        Landing { record_id: None, record_type: Some(record_type.into()), fields, unknown: Vec::new() }
    }
    pub fn id(mut self, record_id: impl Into<String>) -> Landing {
        self.record_id = Some(record_id.into());
        self
    }
    pub fn unknown(mut self, fields: impl IntoIterator<Item = impl Into<String>>) -> Landing {
        self.unknown = fields.into_iter().map(Into::into).collect();
        self
    }

    fn to_data(&self) -> Data {
        let mut out = Vec::new();
        if let Some(id) = &self.record_id {
            out.push(("recordId".to_string(), Data::text(id.clone())));
        }
        if let Some(record_type) = &self.record_type {
            out.push(("recordType".into(), Data::text(record_type.clone())));
        }
        out.push(("fields".into(), self.fields.clone()));
        if !self.unknown.is_empty() {
            out.push(("unknown".into(), Data::List(self.unknown.iter().map(|name| Data::text(name.clone())).collect())));
        }
        Data::Map(out)
    }
}

/// What landed on a listen's last edge, as its module reports it (adapter
/// protocol 2.6): the run it fires binds the function's parameter to the
/// landing and stamps its writes with when it happened.
#[derive(Debug, Clone, PartialEq)]
pub struct Arrival {
    /// The adapter it arrived from (the listened instance's).
    pub adapter_type: String,
    /// The edge it landed on.
    pub edge: String,
    pub landing: Landing,
    /// The records it carries from the earlier hops its edge declares, in
    /// that order; None for one its module could not carry.
    pub parents: Vec<Option<Landing>>,
    /// The record it is about, when that is not its landing: its type and id.
    pub about: Option<(String, String)>,
    /// When it happened at its provider, ISO 8601; None: the run's `now`.
    pub occurred_at: Option<String>,
}

impl Arrival {
    pub fn new(adapter_type: impl Into<String>, edge: impl Into<String>, landing: Landing) -> Arrival {
        Arrival { adapter_type: adapter_type.into(), edge: edge.into(), landing, parents: Vec::new(), about: None, occurred_at: None }
    }
    pub fn parents(mut self, parents: Vec<Option<Landing>>) -> Arrival {
        self.parents = parents;
        self
    }
    /// The record it is about.
    pub fn about(mut self, record_type: impl Into<String>, external_id: impl Into<String>) -> Arrival {
        self.about = Some((record_type.into(), external_id.into()));
        self
    }
    pub fn occurred_at(mut self, at: impl Into<String>) -> Arrival {
        self.occurred_at = Some(at.into());
        self
    }

    /// The trigger event as the run reads it (listen-fire's
    /// `arrival_trigger_of`, held to engine-contracts/conformance/arrival-triggers.json).
    fn to_wire(&self, pipeline_input_id: &str, now: &str) -> Json {
        let mut arrival = vec![
            ("adapterType".to_string(), Data::text(self.adapter_type.clone())),
            ("edge".into(), Data::text(self.edge.clone())),
            ("landing".into(), self.landing.to_data()),
        ];
        if !self.parents.is_empty() {
            arrival.push(("parents".into(), Data::List(self.parents.iter().map(|parent| parent.as_ref().map_or(Data::Null, Landing::to_data)).collect())));
        }
        if let Some((record_type, external_id)) = &self.about {
            arrival.push(("about".into(), Data::map([("recordType", Data::text(record_type.clone())), ("externalId", Data::text(external_id.clone()))])));
        }
        let occurred = self.occurred_at.as_deref().and_then(crate::js_date::parse).map(crate::js_date::to_iso_string);
        Data::Map(vec![
            ("pipelineInputId".to_string(), Data::text(pipeline_input_id)),
            ("adapterType".into(), Data::text(self.adapter_type.clone())),
            ("triggerType".into(), Data::text("arrival")),
            ("arrival".into(), Data::Map(arrival)),
            ("occurredAt".into(), Data::text(occurred.unwrap_or_else(|| now.to_string()))),
        ])
        .to_wire()
    }
}

/// One run: the movement's source, the function to fire, its event and the
/// instant the run is pinned to.
#[derive(Debug, Clone)]
pub struct RunInput {
    pub source: String,
    /// The release the movement was written against (`LANGUAGE_VERSION`
    /// for one written today); a run refuses a pin this release does not read.
    pub language_version: String,
    /// The function the event fires (a `listen … fire <function>`); `None`
    /// runs the file's one movement.
    pub function: Option<String>,
    /// What fires it: an [`Arrival`], or a 0.12 [`Event`].
    pub event: Trigger,
    /// A run a `fire` started, rather than `event`: the arguments the
    /// function's parameters bind, in order, each a saved descriptor on the
    /// eval wire (the segment's `args`). The run reads no event.
    pub args: Option<Vec<Json>>,
    /// The run's pinned instant (ISO 8601): what `NOW()` and `TODAY()` read.
    pub now: String,
    pub catalog: Catalog,
    /// A rehearsal: every write captured by the adapter, none made.
    pub dry_run: bool,
    /// The run's spending cap, in microdollars.
    pub cost_cap_microdollars: Option<f64>,
    /// The arrival log's mark where the delivery that started the run was
    /// kept ([`Store::wait_mark`]): the trigger's record entered there, so a
    /// wait on it reads what arrived since. None: it enters when the run starts.
    pub trigger_mark: Option<i64>,
    /// What the trace records ([`Recording`]); none: the trace as it was
    /// before recording existed.
    pub recording: Option<Recording>,
    /// What the run draws at random from (`Number.random`, `List.shuffle`),
    /// a whole number from 0 to 2^53 - 1: pass one to repeat a run's draws.
    /// None: each run draws from a fresh one. A resume draws from the seed
    /// its parked state kept, whatever this says.
    pub seed: Option<u64>,
    /// The check cache (docs/contracts/host-families.md, "The check
    /// cache"): `Some` asks the run to hand back the answer of any whole
    /// check it makes ([`RunResult::fresh_check`]); `Some(Some(entry))`
    /// hands in the entry an earlier run of this text handed back, which
    /// the engine uses only when its key matches this run's. None: the run
    /// checks as it always has.
    pub check_cache: Option<Option<Json>>,
}

impl RunInput {
    pub fn new(source: impl Into<String>, event: impl Into<Trigger>, now: impl Into<String>) -> RunInput {
        RunInput {
            source: source.into(),
            language_version: LANGUAGE_VERSION.to_string(),
            function: None,
            event: event.into(),
            args: None,
            now: now.into(),
            catalog: Catalog::default(),
            dry_run: false,
            cost_cap_microdollars: None,
            trigger_mark: None,
            recording: None,
            seed: None,
            check_cache: None,
        }
    }
    /// Keep the run's check as a cache: hand in `kept` (an earlier run's
    /// [`RunResult::fresh_check`] of this text), or None to ask for one.
    pub fn check_cache(mut self, kept: Option<Json>) -> RunInput {
        self.check_cache = Some(kept);
        self
    }
    pub fn seed(mut self, seed: u64) -> RunInput {
        self.seed = Some(seed);
        self
    }
    pub fn function(mut self, function: impl Into<String>) -> RunInput {
        self.function = Some(function.into());
        self
    }
    pub fn catalog(mut self, catalog: Catalog) -> RunInput {
        self.catalog = catalog;
        self
    }
    pub fn recording(mut self, recording: Recording) -> RunInput {
        self.recording = Some(recording);
        self
    }
}

/// How a run ended.
#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    /// It ran to its end.
    Finished(RunResult),
    /// A flow parked (`sleep`, `await`): the store holds its state, and the
    /// run resumes from it when the park is due.
    Parked(RunResult),
    /// Its cancel gate closed.
    Cancelled(RunResult),
    /// It failed: an engine error, or a host failure it could not get past.
    Failed(RunFailure),
    /// The engine does not run it (a language version below 5, say).
    Refused(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct RunResult {
    pub function: String,
    /// The writes it made, in program order, as write records.
    pub writes: Vec<Data>,
    pub parked_address: Option<String>,
    /// What it spent, by who charged it.
    pub cost: Vec<Cost>,
    /// With [`RunInput::check_cache`]: the entry to keep for the next run
    /// of this text, when this run checked the whole text.
    pub fresh_check: Option<Json>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RunFailure {
    /// The engine's code (`MOVENG_CHECK`, `MOVENG_RUNTIME`, …), absent for a
    /// host's own failure.
    pub code: Option<String>,
    pub message: String,
    /// The host call that failed it, when one did.
    pub host: Option<HostFailure>,
}

/// A misuse of the embedding (an input the engine cannot read), never a
/// run's own failure.
#[derive(Debug, Clone, PartialEq)]
pub struct EmbedError(pub String);

impl std::fmt::Display for EmbedError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for EmbedError {}

impl From<ProtocolError> for EmbedError {
    fn from(error: ProtocolError) -> EmbedError {
        EmbedError(error.0)
    }
}

/// Run `input` to its end against `hosts`.
pub async fn run(hosts: &mut Hosts<'_>, input: &RunInput) -> Result<Outcome, EmbedError> {
    drive(hosts, input, Entry::Run).await
}

/// Why a parked flow is run again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wake {
    /// Its timer came due (`wake_at` passed): a `sleep` is stepped past, an
    /// `until` tests its condition again.
    Timer,
    /// What it awaited arrived (an adapter's record): the
    /// awaiting statement is entered again and checks once more.
    Arrival,
}

/// Resume a parked flow of `input`'s run from its state, woken as `wake`
/// says.
pub async fn resume(hosts: &mut Hosts<'_>, input: &RunInput, state: &ParkedState, wake: Wake) -> Result<Outcome, EmbedError> {
    let reenter = wake == Wake::Arrival || state.is_until();
    drive(hosts, input, Entry::Resume { state, reenter }).await
}

enum Entry<'a> {
    Run,
    Resume { state: &'a ParkedState, reenter: bool },
}

async fn drive(hosts: &mut Hosts<'_>, input: &RunInput, entry: Entry<'_>) -> Result<Outcome, EmbedError> {
    let driven = drive_entry(hosts, input, entry, Bounds::default()).await?;
    Ok(outcome(&driven.done, &driven.failures))
}

/// What a crate caller bounds a run by, beyond what the engine bounds.
#[derive(Default)]
pub(crate) struct Bounds {
    /// The most adapter and transform calls the run may make.
    pub module_calls: Option<u64>,
    /// No request is served at or past it.
    pub deadline: Option<std::time::Instant>,
    /// The result carries what the function returned.
    pub records_returned: bool,
}

/// A run's raw end, for a crate caller that reads more of it than an
/// [`Outcome`] says.
pub(crate) struct Driven {
    pub done: Json,
    pub failures: Vec<HostFailure>,
    /// The bound the run reached, if it reached one.
    pub stopped: Option<crate::fragment::FragmentLimit>,
}

/// Run `input` to its end, refusing every request past `bounds`.
pub(crate) async fn drive_bounded(hosts: &mut Hosts<'_>, input: &RunInput, bounds: Bounds) -> Result<Driven, EmbedError> {
    drive_entry(hosts, input, Entry::Run, bounds).await
}

const MODULE_CALLS: [&str; 2] = ["adapters.call", "llm.transforms.invoke"];

async fn drive_entry(hosts: &mut Hosts<'_>, input: &RunInput, entry: Entry<'_>, bounds: Bounds) -> Result<Driven, EmbedError> {
    let credential_ids = match credential_ids(hosts, input).await {
        Ok(ids) => ids,
        // As the engine reports a host failure before the body ran.
        Err(failure) => return Ok(Driven { done: json!({ "thrown": { "message": failure.message, "hostError": 0 } }), failures: vec![failure], stopped: None }),
    };
    let mut head = input_head(&hosts.serves(), input, &entry, credential_ids, "segment");
    if bounds.records_returned {
        head["recordsReturned"] = json!(true);
    }
    let mut segment = crate::begin(&with_catalog(head, input))?;
    let mut session = serve::Session::new(input.now.clone());
    let mut in_flight = InFlight::default();
    let mut module_calls = 0u64;
    let mut stopped = None;
    let mut step = segment.start()?;
    let done = loop {
        match step {
            Step::Done(done) => break done,
            Step::Pending(pending) => {
                for request in pending {
                    let label = format!("{}.{}", request.family, request.method);
                    let counted = MODULE_CALLS.contains(&label.as_str());
                    if stopped.is_none() {
                        stopped = match (bounds.deadline, bounds.module_calls) {
                            (Some(deadline), _) if std::time::Instant::now() >= deadline => Some(crate::fragment::FragmentLimit::Deadline),
                            (_, Some(ceiling)) if counted && module_calls >= ceiling => Some(crate::fragment::FragmentLimit::ModuleCalls(ceiling)),
                            _ => None,
                        };
                    }
                    // Once a bound is reached every request is refused, so
                    // code that tolerates one failed call cannot run on past it.
                    let serving: serve::Serving = match stopped {
                        Some(limit) => Box::pin(std::future::ready(Err(HostFailure::new(limit_message(limit))))),
                        None => {
                            module_calls += u64::from(counted);
                            session.start(hosts, &request)
                        }
                    };
                    in_flight.push(request.id, label, serving);
                }
                let Some((id, label, reply)) = in_flight.next().await else { return Err(EmbedError("the engine is waiting with no request in flight".into())) };
                step = segment.answer(id, session.finish(&label, reply))?;
            }
        }
    };
    // A call still out when the run ends (a race's loser) settles first, so
    // none outlives the run; its answer is no longer wanted.
    while in_flight.next().await.is_some() {}
    Ok(Driven { done, failures: session.failures, stopped })
}

fn limit_message(limit: crate::fragment::FragmentLimit) -> String {
    match limit {
        crate::fragment::FragmentLimit::ModuleCalls(ceiling) => format!("the run reached its ceiling of {ceiling} module calls"),
        crate::fragment::FragmentLimit::Deadline => "the run reached its deadline".into(),
    }
}

/// The requests in flight, polled together and taken as each lands. Polled
/// in the order they were made, so answers already in hand reach the engine
/// in that order.
#[derive(Default)]
struct InFlight {
    serving: Vec<(u32, String, serve::Serving)>,
}

impl InFlight {
    fn push(&mut self, id: u32, label: String, serving: serve::Serving) {
        self.serving.push((id, label, serving));
    }

    /// The next to land, or `None` with nothing in flight.
    async fn next(&mut self) -> Option<(u32, String, Result<serve::Reply, HostFailure>)> {
        if self.serving.is_empty() {
            return None;
        }
        Some(
            std::future::poll_fn(|cx| {
                for i in 0..self.serving.len() {
                    if let std::task::Poll::Ready(reply) = self.serving[i].2.as_mut().poll(cx) {
                        let (id, label, _) = self.serving.remove(i);
                        return std::task::Poll::Ready((id, label, reply));
                    }
                }
                std::task::Poll::Pending
            })
            .await,
        )
    }
}

/// Each credential the catalog names, as the id the secrets host gives it
/// (the name itself without one).
async fn credential_ids(hosts: &mut Hosts<'_>, input: &RunInput) -> HostResult<serde_json::Map<String, Json>> {
    let mut ids = serde_json::Map::new();
    for name in input.catalog.snapshot.credential_names() {
        let id = match hosts.secrets.as_deref_mut() {
            Some(secrets) => secrets.credential_id(name).await?,
            None => None,
        };
        ids.insert(name.to_string(), json!(id.unwrap_or_else(|| name.to_string())));
    }
    Ok(ids)
}

// The whole input in one text, as the tests compare it with the JSON route.
#[cfg(test)]
fn input_text(serves: &[&str], input: &RunInput, entry: &Entry<'_>, credential_ids: serde_json::Map<String, Json>, segment_id: &str) -> String {
    with_catalog(input_head(serves, input, entry, credential_ids, segment_id), input)
}

/// A fresh seed for a run given none, from the system's own source of
/// randomness, as the command line tool makes one; none where there is no
/// such source, and the run then fails at its first draw, naming the seed.
#[cfg(not(target_arch = "wasm32"))]
fn fresh_seed() -> Option<u64> {
    let mut bytes = [0u8; 8];
    getrandom::fill(&mut bytes).ok()?;
    Some(u64::from_le_bytes(bytes) & ((1 << 53) - 1))
}

// A wasm host passes the seed in the segment input itself.
#[cfg(target_arch = "wasm32")]
fn fresh_seed() -> Option<u64> {
    None
}

fn input_head(serves: &[&str], input: &RunInput, entry: &Entry<'_>, credential_ids: serde_json::Map<String, Json>, segment_id: &str) -> Json {
    let mut spend = json!({ "priorMicrodollars": 0, "capBaselineMicrodollars": 0 });
    if let Some(cap) = input.cost_cap_microdollars {
        spend["capMicrodollars"] = json!(cap);
    }
    let mut head = json!({
        "entry": "segment",
        "source": input.source,
        "languageVersion": input.language_version,
        "event": input.event.to_wire(&format!("embed:{}", input.function.as_deref().unwrap_or("")), &input.now),
        "segmentId": segment_id,
        "credentialIds": credential_ids,
        "spend": spend,
        "now": input.now,
        "serves": serves,
        "nativeCheck": true,
        "snapshotModels": input.catalog.snapshot.models().map(|m| json!(m)).unwrap_or(Json::Null),
    });
    if let Some(function) = &input.function {
        head["movementName"] = json!(function);
    }
    if let Some(args) = &input.args {
        head["event"] = Json::Null;
        head["args"] = json!(args);
    }
    if let Some(seed) = input.seed.or_else(fresh_seed) {
        head["seed"] = json!(seed);
    }
    if input.dry_run {
        head["dryRun"] = json!(true);
    }
    if let Some(mark) = input.trigger_mark {
        head["triggerMark"] = json!(mark);
    }
    if let Some(recording) = &input.recording {
        head["recording"] = json!(recording);
    }
    if let Some(kept) = &input.check_cache {
        head["checkCache"] = match kept {
            Some(kept) => json!({ "kept": kept }),
            None => json!({}),
        };
    }
    match entry {
        Entry::Run => {}
        Entry::Resume { state, reenter } => {
            head["resume"] = json!({ "state": state.0 });
            if *reenter {
                head["resume"]["reenter"] = json!(true);
            }
        }
    }
    head
}

/// The catalog last, as its own text: its maps are read in their order.
fn with_catalog(head: Json, input: &RunInput) -> String {
    let head = head.to_string();
    format!("{},\"catalog\":{}}}", &head[..head.len() - 1], input.catalog.text)
}

pub(crate) fn outcome(done: &Json, failures: &[HostFailure]) -> Outcome {
    if let Some(reason) = done.get("refused").or_else(|| done.get("declined")) {
        return Outcome::Refused(reason.as_str().unwrap_or_default().to_string());
    }
    if let Some(error) = done.get("thrown").or_else(|| done.get("failed").and_then(|f| f.get("error"))) {
        let host = error.get("hostError").and_then(Json::as_u64).and_then(|r| failures.get(r as usize)).cloned();
        let message = match &host {
            Some(failure) => failure.message.clone(),
            None => error.get("message").and_then(Json::as_str).map(str::to_string).unwrap_or_else(|| error.to_string()),
        };
        return Outcome::Failed(RunFailure { code: error.get("code").and_then(Json::as_str).map(str::to_string), message, host });
    }
    let result = done.get("result").cloned().unwrap_or(Json::Null);
    let writes = match result.get("writes").map(Data::from_wire) {
        Some(Ok(Data::List(writes))) => writes,
        _ => Vec::new(),
    };
    let cost = done.get("cost").and_then(|c| serde_json::from_value(c.clone()).ok()).unwrap_or_default();
    let ran = RunResult {
        function: result.get("movementName").and_then(Json::as_str).unwrap_or_default().to_string(),
        writes,
        parked_address: result.get("parkedAddress").and_then(Json::as_str).map(str::to_string),
        cost,
        fresh_check: done.get("freshCheck").cloned(),
    };
    if result.get("cancelled") == Some(&json!(true)) {
        Outcome::Cancelled(ran)
    } else if result.get("parked") == Some(&json!(true)) {
        Outcome::Parked(ran)
    } else {
        Outcome::Finished(ran)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use test_time::block_on;

    const CATALOG: &str = r#"{"adapters":{"email":{"constructionArgs":[],"canFire":true,"schemas":{"":{"positions":{"message":{"properties":{"subject":"text"},"edges":{}}},"collections":{"message":{"target":"message","readable":false,"listenable":true,"delivery":"connection"}}}}}},"credentials":{},"plugins":{}}"#;
    const SOURCE: &str = "import { email } from adapters\ninbox = connect email\nfunction m(msg: <inbox-[:message]->>) {\n  s = msg.`subject`\n  await sleep(1h)\n}\nlisten to inbox-[:message]-> fire m\n";

    struct Inbox;

    impl Adapters for Inbox {
        fn resolve(&mut self, _request: AdapterRequest) -> HostFuture<AdapterInstance> {
            ready(Ok(AdapterInstance { id: "i1".into(), methods: Vec::new() }))
        }
        fn call(&mut self, call: AdapterCall) -> HostFuture<AdapterReply> {
            ready(Ok(match call.method.as_str() {
                "getFieldValue" => AdapterReply::ok(Data::text("Hi")),
                _ => AdapterReply::nothing(),
            }))
        }
    }

    fn input() -> RunInput {
        let event = Event::new("email", Data::map([("subject", Data::text("Hi"))]));
        RunInput::new(SOURCE, event, "2026-03-12T12:00:00.000Z").function("m").catalog(Catalog::from_json(CATALOG).unwrap())
    }

    /// An inbox whose module keys a message's `Subject` as `subject`.
    const KEYED: &str = r#"{"adapters":{"email":{"constructionArgs":[],"canFire":true,"schemas":{"":{"positions":{"Message":{"properties":{"Subject":"text"},"fieldIds":{"Subject":"subject"},"edges":{}}},"collections":{"message":{"target":"Message","readable":false,"listenable":true,"delivery":"connection"}}}}}},"credentials":{},"plugins":{}}"#;

    /// A listen names the traversal it is on, as written, and the edge it
    /// ends on, and is judged by its WHERE, reading the module's fields by
    /// the names the program writes; one in the settings form routes nothing.
    #[test]
    fn a_listen_is_routed_by_its_edge_and_judged_by_its_where() {
        let source = "import { email } from adapters\ninbox = connect email\nfunction m(msg: <inbox-[:message]->>) {\n  return 1\n}\nlisten to inbox-[e:message WHERE e.Subject == \"Hi\"]-> fire m\nlisten to inbox { events: [\"x\"] } fire m\n";
        let found = listens(source, &Catalog::from_json(KEYED).unwrap(), LANGUAGE_VERSION).unwrap();
        let named: Vec<(&str, &str, &str, &str)> = found.iter().map(|l| (l.adapter.as_str(), l.function.as_str(), l.path.as_str(), l.edge.as_str())).collect();
        assert_eq!(named, [("email", "m", "inbox-[e:message WHERE e.Subject == \"Hi\"]->", "message")]);
        let arrival = |record_type: &str, subject: &str| PlanArrival {
            edge: "message".into(),
            key: None,
            landing: ArrivedRecord { record_type: Some(record_type.into()), fields: json!({ "subject": subject }), unknown: Vec::new() },
            parents: Vec::new(),
            taken_applied: false,
            scoped: false,
        };
        let none = PluginAnswers::default();
        let at_zero = Judging { now_ms: 0.0, answers: &none };
        assert_eq!(found[0].judge(&arrival("Message", "Hi"), at_zero), ListenVerdict::Fires);
        assert_eq!(found[0].judge(&arrival("Message", "Bye"), at_zero), ListenVerdict::Skips { hop: 0, reason: None });
        assert!(matches!(found[0].judge(&arrival("Draft", "Hi"), at_zero), ListenVerdict::Skips { reason: Some(_), .. }), "another record type's edge of that name");
    }

    /// A listen whose earlier hop is filtered by a WHERE the arrival does not
    /// carry the record for is the host's to scope: a hit by the cursed
    /// sword and one by its uncursed twin look alike to the judge, so it
    /// fires neither until its host says it kept the arrival to the things
    /// it lists.
    #[test]
    fn a_listen_on_a_hop_its_arrival_does_not_carry_waits_for_its_host_to_scope_it() {
        const WORLD: &str = r#"{"adapters":{"world":{"constructionArgs":[],"canFire":false,"schemas":{"":{"positions":{
            "Thing":{"properties":{"Id":"text","Tag":"text"},"edges":{"HitsDealt":{"target":"Hit","readable":false,"listenable":true,"identity":"Id","delivery":"scope"}},"propertyCapabilities":{"Tag":{"filterOperators":["eq"]}}},
            "Hit":{"properties":{"Id":"text"},"edges":{}}},
            "collections":{"Things":{"target":"Thing","membersChange":{"relistEverySeconds":300},"capability":{"filter":"native","supportsLimit":false}}}}}}},"credentials":{},"plugins":{}}"#;
        let source = "import { world } from adapters\nw = connect world\nfunction struck(h: <w-[:Hit]->>) {\n  return h.Id\n}\nlisten to w-[t:Things WHERE t.Tag == \"cursed\"]->-[:HitsDealt]-> fire struck\n";
        let found = listens(source, &Catalog::from_json(WORLD).unwrap(), LANGUAGE_VERSION).unwrap();
        assert_eq!(found.len(), 1);
        let hit = |under: &str, scoped: bool| PlanArrival {
            edge: "HitsDealt".into(),
            key: Some(under.into()),
            landing: ArrivedRecord { record_type: Some("Hit".into()), fields: json!({ "Id": format!("hit-{under}") }), unknown: Vec::new() },
            parents: Vec::new(),
            taken_applied: false,
            scoped,
        };
        let none = PluginAnswers::default();
        let at_zero = Judging { now_ms: 0.0, answers: &none };
        for twin in ["sword-cursed", "sword-plain"] {
            assert!(matches!(found[0].judge(&hit(twin, false), at_zero), ListenVerdict::Undecided { .. }), "{twin}, unscoped");
        }
        assert_eq!(found[0].judge(&hit("sword-cursed", true), at_zero), ListenVerdict::Fires, "the host listed the cursed sword and kept the hit to it");
    }

    #[derive(Default)]
    struct Recorder {
        asked: Vec<FireRequest>,
    }
    impl Runs for Recorder {
        fn fire(&mut self, fire: FireRequest) -> HostFuture<FireAnswer> {
            self.asked.push(fire);
            ready(Ok(FireAnswer::Started("run_1".into())))
        }
    }

    #[test]
    fn hosts_with_a_runs_hook_serve_a_fire() {
        let source = "import { email } from adapters\ninbox = connect email\nfunction g(msg: <inbox-[:message]->>) {\n  return msg.`subject`\n}\nfunction m(msg: <inbox-[:message]->>) {\n  fire g(msg)\n}\nlisten to inbox-[:message]-> fire m\n";
        let input = RunInput { source: source.into(), ..input() };
        let mut hook = Recorder::default();
        let mut inbox = Inbox;
        let outcome = block_on(run(&mut Hosts::new().adapters(&mut inbox).runs(&mut hook), &input)).unwrap();
        assert!(matches!(outcome, Outcome::Finished(_)), "{outcome:?}");
        assert_eq!((hook.asked[0].function.as_str(), hook.asked[0].file.as_deref(), hook.asked[0].imported), ("g", None, false));
        assert_eq!(hook.asked[0].args.len(), 1);
        assert!(Hosts::new().serves().iter().all(|path| *path != "runs.fire"), "a host without the hook serves no fire");
        assert!(Hosts::new().runs(&mut hook).serves().contains(&"runs.fire"));
    }

    /// A host with no store cannot park: the run fails naming what it
    /// needed, never quietly skips the `sleep`.
    #[test]
    fn a_run_that_parks_on_a_host_with_no_store_fails_naming_the_park() {
        assert!(check(SOURCE, &Catalog::from_json(CATALOG).unwrap(), LANGUAGE_VERSION).iter().all(|p| p.severity != Severity::Error));
        let found = listens(SOURCE, &Catalog::from_json(CATALOG).unwrap(), LANGUAGE_VERSION).unwrap();
        assert_eq!(found.iter().map(|l| (l.function.as_str(), l.edge.as_str())).collect::<Vec<_>>(), [("m", "message")]);
        let mut inbox = Inbox;
        let outcome = block_on(run(&mut Hosts::new().adapters(&mut inbox), &input())).unwrap();
        let Outcome::Failed(failure) = outcome else { panic!("{outcome:?}") };
        assert!(failure.message.contains("sleep") || failure.message.contains("park"), "{failure:?}");
    }

    /// With a store, the same run parks, and resumes from the state it kept.
    #[test]
    fn a_parked_run_resumes_from_its_stored_state() {
        #[derive(Default)]
        struct Timers(Vec<TimerPark>, Vec<String>);
        impl Store for Timers {
            fn keeps_parks(&self) -> bool {
                true
            }
            fn commit_timer_park(&mut self, park: TimerPark) -> HostFuture<()> {
                self.0.push(park);
                ready(Ok(()))
            }
            fn save_source(&mut self, source: &str) -> HostFuture<String> {
                self.1.push(source.to_string());
                ready(Ok((self.1.len() - 1).to_string()))
            }
            fn load_source(&mut self, hash: &str) -> HostFuture<Option<String>> {
                ready(Ok(hash.parse::<usize>().ok().and_then(|i| self.1.get(i).cloned())))
            }
        }
        let (mut inbox, mut timers) = (Inbox, Timers::default());
        let outcome = block_on(run(&mut Hosts::new().adapters(&mut inbox).store(&mut timers), &input())).unwrap();
        assert!(matches!(&outcome, Outcome::Parked(ran) if ran.function == "m"), "{outcome:?}");
        assert_eq!(timers.0[0].wake_at, "2026-03-12T13:00:00.000Z");
        let state = timers.0[0].state.clone();
        let outcome = block_on(resume(&mut Hosts::new().adapters(&mut inbox).store(&mut timers), &input(), &state, Wake::Timer)).unwrap();
        assert!(matches!(outcome, Outcome::Finished(_)), "{outcome:?}");
        // Kept as a cache: the first run hands its check back, and the run
        // and the wake handed it make none.
        let Outcome::Parked(first) = block_on(run(&mut Hosts::new().adapters(&mut inbox).store(&mut timers), &input().check_cache(None))).unwrap() else { panic!() };
        let kept = first.fresh_check.clone().expect("the first run hands back its check");
        let Outcome::Parked(again) = block_on(run(&mut Hosts::new().adapters(&mut inbox).store(&mut timers), &input().check_cache(Some(kept.clone())))).unwrap() else { panic!() };
        assert_eq!(again.fresh_check, None, "no check, so nothing fresh");
        assert_eq!(RunResult { fresh_check: None, ..first }, again);
        let state = timers.0.last().unwrap().state.clone();
        let outcome = block_on(resume(&mut Hosts::new().adapters(&mut inbox).store(&mut timers), &input().check_cache(Some(kept)), &state, Wake::Timer)).unwrap();
        assert!(matches!(&outcome, Outcome::Finished(ran) if ran.fresh_check.is_none()), "{outcome:?}");
    }
}
