//! A waiting run's `fire` statements against the project's current text.
//! A run that waits on an old text starts, at a `fire`, a new run of the
//! function it names on the current text (the engine's `fire_fits` judges
//! it when the fire arrives). This compares ahead of time: the old text is
//! checked as the run would be resumed (its libraries as the run is pinned
//! to them, the values it holds typed as they were saved), and each fire
//! asked about notes the function it names and the type of each value it
//! hands over. Each is then held to the function as the current text
//! declares it, by the engine's own judgement of a value that arrives,
//! lifted to types (`value_refused`; `fields_against_node` for data a
//! declared node takes, by kind), and `record_arg_fit` for a record that
//! arrives as one.
//! A call written today would be held to a stricter rule (an option set
//! is matched whole, a brand must be vouched for), which a fire is not.
//!
//! The report says what a change would break. A fire whose function the
//! change left alone is counted `unchanged`, never judged: the function is
//! in both texts, with as many parameters, and each parameter reads the
//! same in both, as the engine reads it (`Reading`: what a value parameter
//! takes, a declared node's fields by kind, a system's record by the
//! system's address and the record type). What cannot be shown the same is
//! judged as above, so a doubt never hides a finding.
//!
//! A finding is a claim about a real run: it is made only where some value
//! the argument's type admits is one the engine refuses. What the
//! comparison cannot establish either way is counted `unjudged`, never
//! guessed:
//!
//! - a fire the old check did not reach, or whose function it could not
//!   resolve;
//! - an argument it could not type, or a parameter whose written type it
//!   could not;
//! - a type with no counterpart in the engine's judgement (an open option
//!   set where every listed value is still taken, a value checked only by
//!   its owner, a node's structure against data the types do not describe);
//! - a record of a system known only within one check (one constructed with
//!   an argument that is not a literal, or a node declaration's own), where
//!   the misfit would rest on that identity.

mod node_kinds;

use indexmap::IndexMap;
use movement_parser::ast::{ParamTypeRef, Span, Statement};
use movement_parser::catalog::types::{CatalogSnapshot, SnapshotFile};
use movement_parser::util::form::{form_of_text, read_json_text};
use serde::Deserialize;
use serde_json::{Value as Json, json};

use crate::families::arg_fit::{Handed, HandedFit, as_the_engine_addresses, declared_params, judge_record_handed, takes_only_systems_records};
use crate::resume_view::{ResumeView, TextPlace};
use crate::types::field::{HeldWalk, Ty, handle_within, is_maybe_absent, maybe_absent, spell_type, strip_absent};
use crate::types::position::{ClosureParam, Position, SystemAddress, describe_position};
use node_kinds::{Kind, NodeKinds, node_kinds};

/// The request: the current catalog (its `files` the project's current
/// library texts), the current text of the run's own file (`null` when the
/// project no longer has it), and what the run waits on.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    catalog: Json,
    own: Option<String>,
    waiting: Waiting,
}

/// `{ source, files, resume?, fires }`: the run's saved root text, the
/// library texts it is pinned to (keyed and shaped as a catalog's `files`),
/// what a resume of it knows (crate::resume_view), and the place of each
/// fire to compare (the statement's start).
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Waiting {
    source: String,
    #[serde(default, deserialize_with = "waiting_files")]
    files: IndexMap<String, SnapshotFile>,
    #[serde(default)]
    resume: Option<ResumeView>,
    fires: Vec<TextPlace>,
}

/// `waiting.files`, each text read as a catalog's file is, and one that
/// does not read named by its path.
fn waiting_files<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<IndexMap<String, SnapshotFile>, D::Error> {
    let files = serde_json::Map::<String, Json>::deserialize(deserializer)?;
    files
        .into_iter()
        .map(|(path, file)| match serde_json::from_value(file) {
            Ok(file) => Ok((path, file)),
            Err(e) => Err(serde::de::Error::custom(format!("waiting.files[\"{path}\"] is not a file ({{ \"source\": <text> }}): {e}"))),
        })
        .collect()
}

/// A fire's place: its file (`None`: the root text) and its start.
type Place = (Option<String>, usize, usize);

fn place_of(file: &Option<String>, span: Span) -> Place {
    (file.clone(), span.start.line, span.start.col)
}

/// The fires a check is asked to note, and what it noted of each.
pub(crate) struct FireNotes {
    asked: std::collections::HashSet<Place>,
    noted: std::collections::HashMap<Place, Option<NotedFire>>,
}

/// The function a fire names, as the old text resolved it.
pub(crate) struct FiredTarget {
    /// The file that declares it (`None`: the root text).
    pub file: Option<String>,
    /// Its name there.
    pub function: String,
    /// Named from another file, which reaches only what is exported.
    pub imported: bool,
}

pub(crate) struct NotedFire {
    pub target: FiredTarget,
    /// What the fire hands each parameter the old text declares, in order
    /// (`None` inside: nothing the check could type); `None` when the
    /// parameters are not known.
    pub handed: Option<Vec<Option<Handed>>>,
}

impl FireNotes {
    pub(crate) fn asking(places: &[TextPlace]) -> FireNotes {
        FireNotes { asked: places.iter().map(|p| (p.file.clone(), p.at[0], p.at[1])).collect(), noted: Default::default() }
    }

    pub(crate) fn asks(&self, file: &Option<String>, span: Span) -> bool {
        self.asked.contains(&place_of(file, span))
    }

    /// `fired`: `None` when the check could not resolve the function.
    pub(crate) fn note(&mut self, file: &Option<String>, span: Span, fired: Option<NotedFire>) {
        self.noted.entry(place_of(file, span)).or_insert(fired);
    }
}

/// Whether a zone is one: asked only for diagnostics, which this
/// comparison never reads, so any answer leaves it unchanged.
struct ZonesUnread;

impl crate::host::ZoneLookup for ZonesUnread {
    fn is_zone(&self, _zone: &str) -> bool {
        true
    }
}

fn options() -> crate::CheckOptions<'static> {
    crate::CheckOptions { upgrading_from: None, limiting_function: None, zones: &ZonesUnread }
}

/// `{ findings, compared, unjudged, unchanged }`, or `{error: {message}}`
/// for a request or a catalog that does not read. Every fire asked about is
/// counted once, `compared` or `unjudged`; `unchanged` counts the compared
/// fires whose function the change left alone.
pub fn fires_fit_json(request_json: &str) -> Json {
    let request: Request = match serde_json::from_str(&read_json_text(request_json)) {
        Ok(request) => request,
        Err(e) => return refusal(format!("fires_fit: the request does not read: {e}")),
    };
    match fires_fit(&request) {
        Ok(answer) => answer,
        Err(message) => refusal(message),
    }
}

fn refusal(message: String) -> Json {
    json!({ "error": { "message": message } })
}

fn load(catalog: &Json) -> Result<CatalogSnapshot, String> {
    CatalogSnapshot::load(&catalog.to_string()).map_err(|e| format!("fires_fit: the catalog does not load: {e}"))
}

fn fires_fit(request: &Request) -> Result<Json, String> {
    let current = load(&request.catalog)?;
    let mut pinned = current.clone();
    pinned.files = Some(request.waiting.files.iter().map(|(path, file)| (path.clone(), file.clone())).collect());
    let asked = &request.waiting.fires;
    let Ok(program) = movement_parser::stmt::parse_program(&form_of_text(&request.waiting.source), false) else {
        return Ok(json!({ "findings": [], "compared": 0, "unjudged": asked.len(), "unchanged": 0 }));
    };
    let noting = crate::Noting { resume: request.waiting.resume.as_ref(), fires: Some(asked), ..crate::Noting::default() };
    let (_, mut checker) = crate::run_check_with(&program, &pinned, options(), noting);
    let mut notes = checker.fires.take().map(|notes| notes.noted).unwrap_or_default();
    drop(checker);

    let mut comparing = Comparing { request, current: &current, pinned: &pinned, targets: IndexMap::new(), olds: IndexMap::new() };
    let (mut findings, mut compared, mut unjudged, mut unchanged) = (Vec::new(), 0, 0, 0);
    for fire in asked {
        let noted = notes.remove(&(fire.file.clone(), fire.at[0], fire.at[1])).flatten();
        let Some(noted) = noted else {
            unjudged += 1;
            continue;
        };
        match comparing.compare(&noted) {
            Compared::Unjudged => unjudged += 1,
            Compared::Unchanged => {
                compared += 1;
                unchanged += 1;
            }
            Compared::Judged(found) => {
                compared += 1;
                findings.extend(found.into_iter().map(|finding| finding.to_json(fire)));
            }
        }
    }
    Ok(json!({ "findings": findings, "compared": compared, "unjudged": unjudged, "unchanged": unchanged }))
}

enum Compared {
    Unjudged,
    /// The function, as the fire meets it, is as the old text declared it.
    Unchanged,
    /// Compared; what fails, if anything.
    Judged(Vec<Finding>),
}

struct Finding {
    function: String,
    fails: &'static str,
    target_file: Option<String>,
    target_at: Option<[usize; 2]>,
    /// The parameter and the argument's place among them (1 based).
    parameter: Option<(String, usize)>,
    message: String,
}

impl Finding {
    fn to_json(&self, fire: &TextPlace) -> Json {
        let mut target = json!({});
        if let Some(file) = &self.target_file {
            target["file"] = json!(file);
        }
        if let Some(at) = self.target_at {
            target["at"] = json!(at);
        }
        let mut finding = json!({ "at": fire.at, "function": self.function, "fails": self.fails, "target": target, "message": self.message });
        if let Some(file) = &fire.file {
            finding["file"] = json!(file);
        }
        if let Some((parameter, argument)) = &self.parameter {
            finding["parameter"] = json!(parameter);
            finding["argument"] = json!(argument);
        }
        finding
    }
}

/// The function a fire names, as one text declares it.
enum Current {
    /// Not there to fire, said.
    Missing { at: Option<[usize; 2]>, message: String },
    /// `written`: each parameter as written; `typed`, the parameters as the
    /// text's check types them.
    Declared { span: Span, exported: bool, written: Vec<WrittenParam>, typed: Option<Vec<ClosureParam>> },
}

/// A parameter as a text writes it, where the engine reads the written
/// text rather than the checker's type of it.
struct WrittenParam {
    name: String,
    typed: bool,
    /// A type that names one thing with no walk (`<Deal>`, `<c>`): the name
    /// the engine reads it by, as a node's (movement-engine `fire.rs`,
    /// `DeclaringFile::wanted`, `wanted_name`).
    named: Option<String>,
    /// The name is of a part of it (`<Deal.x>`), which the engine reads as
    /// the whole and the checker as the part.
    part: bool,
    /// That name as a declared node the engine holds data to.
    node: Option<NodeKinds>,
    /// A fire may leave it out (`o?: <T>`).
    optional: bool,
}

type Key = (Option<String>, String);

struct Comparing<'r, 'c> {
    request: &'r Request,
    current: &'c CatalogSnapshot,
    /// The current catalog with the libraries the run is pinned to.
    pinned: &'c CatalogSnapshot,
    /// Each function looked up, by its file and name: one check of a
    /// current text per function, however many fires name it.
    targets: IndexMap<Key, Current>,
    /// The same, as the run's own texts declare it.
    olds: IndexMap<Key, Current>,
}

/// One text a function is looked up in: its file (`None`: the run's root),
/// its source (`None`: no such file), and the catalog whose `files` are
/// the libraries it reads.
struct Text<'t> {
    file: &'t Option<String>,
    source: Option<String>,
    catalog: &'t CatalogSnapshot,
}

fn plural(n: usize, one: &str) -> String {
    if n == 1 { format!("{n} {one}") } else { format!("{n} {one}s") }
}

/// A file as the message names it: the run's own, or a library by path.
fn in_file(file: &Option<String>) -> String {
    file.as_ref().map_or_else(|| "this file".to_string(), |path| format!("\"{path}\""))
}

/// `function` as `text` declares it.
fn declared(function: &str, text: Text) -> Current {
    let Text { file, source, catalog } = text;
    let Some(source) = source else {
        return Current::Missing { at: None, message: format!("`{function}` is no longer declared: the project no longer has {}", in_file(file)) };
    };
    let program = match movement_parser::stmt::parse_program(&form_of_text(&source), false) {
        Ok(program) => program,
        Err(e) => return Current::Missing { at: None, message: format!("`{function}` cannot be found: {} does not parse ({})", in_file(file), e.message) },
    };
    let found = program.statements.iter().find_map(|s| match s {
        Statement::Movement(m) if m.name == function && !m.listen_handler => Some(m),
        _ => None,
    });
    let Some(found) = found else {
        return Current::Missing { at: None, message: format!("`{function}` is no longer declared in {}", in_file(file)) };
    };
    let span = found.span;
    let exported = found.exported == Some(true);
    let library = |path: &str| catalog.files.as_ref().and_then(|files| files.get(path)).map(|file| file.source.clone());
    let (_, checker) = crate::run_check(&program, catalog, options());
    let reading = node_kinds::Reading { program: &program, library: &library, checker: &checker };
    let written = found
        .params
        .iter()
        .map(|param| {
            let named = match &param.type_ {
                Some(ParamTypeRef::Name(type_ref)) if type_ref.hops_raw.is_none() => Some((type_ref.graph.trim().trim_matches('`').to_string(), type_ref.position.is_some())),
                _ => None,
            };
            let part = named.as_ref().is_some_and(|(_, part)| *part);
            let node = named.as_ref().filter(|_| !part).and_then(|(name, _)| node_kinds(name, &reading));
            WrittenParam { name: param.name.clone(), typed: param.type_.is_some(), named: named.map(|(name, _)| name), part, node, optional: param.optional }
        })
        .collect();
    let typed = declared_params(&checker, function);
    Current::Declared { span, exported, written, typed }
}

impl Comparing<'_, '_> {
    /// The function as the current text declares it, and as the run's own
    /// texts do.
    fn look_up(&mut self, file: &Option<String>, function: &str) -> (&Current, &Current) {
        let key = (file.clone(), function.to_string());
        if !self.targets.contains_key(&key) {
            let source = match file {
                None => self.request.own.clone(),
                Some(path) => self.current.files.as_ref().and_then(|files| files.get(path)).map(|file| file.source.clone()),
            };
            self.targets.insert(key.clone(), declared(function, Text { file, source, catalog: self.current }));
        }
        if !self.olds.contains_key(&key) {
            let source = match file {
                None => Some(self.request.waiting.source.clone()),
                Some(path) => self.request.waiting.files.get(path).map(|file| file.source.clone()),
            };
            self.olds.insert(key.clone(), declared(function, Text { file, source, catalog: self.pinned }));
        }
        (&self.targets[&key], &self.olds[&key])
    }

    fn compare(&mut self, noted: &NotedFire) -> Compared {
        let target = &noted.target;
        let (file, function) = (target.file.clone(), target.function.clone());
        let missing = |at: Option<[usize; 2]>, message: String| {
            Compared::Judged(vec![Finding { function: function.clone(), fails: "MOVENG_FIRE_MISSING", target_file: file.clone(), target_at: at, parameter: None, message }])
        };
        let misfit = |at: [usize; 2], parameter: Option<(String, usize)>, message: String| Finding {
            function: function.clone(),
            fails: "MOVENG_FIRE_MISFIT",
            target_file: file.clone(),
            target_at: Some(at),
            parameter,
            message,
        };
        let catalog = self.current;
        let (current, old) = self.look_up(&target.file, &target.function);
        let start = |span: &Span| [span.start.line, span.start.col];
        let (at, written, typed) = match current {
            Current::Missing { at, message } => return missing(*at, message.clone()),
            Current::Declared { span, exported, .. } if target.imported && !*exported => {
                return missing(Some(start(span)), format!("`{function}` is no longer exported from {}", in_file(&file)));
            }
            Current::Declared { span, written, typed, .. } => {
                let at = start(span);
                let Some(handed) = &noted.handed else { return Compared::Unjudged };
                let takes = crate::types::position::arity_of(written.iter().map(|p| p.optional));
                if !takes.contains(&handed.len()) {
                    let count = if takes.start() == takes.end() { plural(written.len(), "argument") } else { format!("{} arguments", crate::families::calls::spell_count(&takes)) };
                    return Compared::Judged(vec![misfit(at, None, format!("`{function}` takes {count}, and this fire passes {}", handed.len()))]);
                }
                if let Current::Declared { written: was_written, typed: was_typed, .. } = old
                    && same_parameters((was_written, was_typed.as_deref()), (written, typed.as_deref()), catalog)
                {
                    return Compared::Unchanged;
                }
                (at, written, typed)
            }
        };
        let handed = noted.handed.as_deref().unwrap_or_default();
        let (mut found, mut cannot_say) = (Vec::new(), false);
        for (index, (handed, written)) in handed.iter().zip(written).enumerate() {
            let name = &written.name;
            let place = Some((name.clone(), index + 1));
            // The engine refuses a parameter with no written type, whatever arrives.
            if !written.typed {
                found.push(misfit(at, place, format!("the parameter `{name}` of `{function}` has no type, and a fire hands only a parameter that has one")));
                continue;
            }
            // A written type the check could not read, or one the engine
            // reads as a whole node and the checker as its part: the
            // engine's reading of it is not this one's to guess.
            let param = typed.as_ref().and_then(|typed| typed.get(index)).filter(|_| !written.part);
            let Some(param) = param.filter(|param| param.plane.pos.is_some() || param.plane.field.is_some()) else {
                cannot_say = true;
                continue;
            };
            // A type with no walk is read as a node's name, and a connection
            // names none: the engine refuses whatever arrives (`wanted_name`,
            // `Wanted::Unjudged`).
            if let (Some(connection), Some(pos)) = (&written.named, param.plane.pos.as_deref())
                && takes_only_systems_records(pos)
            {
                found.push(misfit(at, place, format!("the parameter `{name}` of `{function}` names the connection `{connection}` without a walk to its records, and a fire can hand such a parameter nothing")));
                continue;
            }
            let Some(handed) = handed.as_ref().filter(|handed| handed.is_typed()) else {
                cannot_say = true;
                continue;
            };
            match judge(handed, param, &Arguing { argument: index + 1, parameter: format!("the parameter `{name}` of `{function}`"), node: written.node.as_ref(), catalog }) {
                Judged::Fits => {}
                Judged::Unjudged => cannot_say = true,
                Judged::Misfit(message) => found.push(misfit(at, place, message)),
            }
        }
        if found.is_empty() && cannot_say { Compared::Unjudged } else { Compared::Judged(found) }
    }
}

enum Judged {
    Fits,
    Unjudged,
    /// The sentence that says what is not taken.
    Misfit(String),
}

/// An argument's place, its parameter as a message names it, the declared
/// node the parameter takes, as the engine holds data to it, and the
/// catalog its systems are read by.
struct Arguing<'n> {
    argument: usize,
    parameter: String,
    node: Option<&'n NodeKinds>,
    catalog: &'n CatalogSnapshot,
}

/// One argument against the parameter it binds, as the engine judges what
/// arrives (movement-engine `fire.rs`, `judge_parameter`).
fn judge(handed: &Handed, param: &ClosureParam, arguing: &Arguing) -> Judged {
    let Arguing { argument, parameter, node, catalog } = arguing;
    let said = |verdict: Verdict, takes: String| match verdict {
        Verdict::Fits => Judged::Fits,
        Verdict::Unjudged => Judged::Unjudged,
        Verdict::Refuses(shown) => Judged::Misfit(format!("argument {argument} can be {shown}, which {parameter} no longer takes (it takes `{takes}`)")),
        Verdict::Null(None) => Judged::Misfit(format!("argument {argument} can be null, which {parameter} refuses")),
        Verdict::Null(Some(field)) => Judged::Misfit(format!("`{field}` of argument {argument} can be null, which the field `{field}` of `{takes}` refuses")),
    };
    let by_value = |refusal: &dyn Fn(&Ty, Option<&str>) -> Verdict, spelled: String| {
        let arg = handed.record.clone().map(|record| Ty::record(Some(record))).or_else(|| handed.value.clone());
        let Some(arg) = arg.map(|arg| addressed_within(&arg, catalog)) else { return Judged::Unjudged };
        let exact = handed.record.is_none().then_some(handed.literal.as_deref()).flatten();
        let mut verdict = refusal(&arg, exact);
        // A record or a file the value may hold where its type cannot say
        // arrives as one: no claim, only doubt.
        if let (Verdict::Fits, Some(may_hold)) = (&verdict, &handed.may_hold)
            && handle_within(Some(may_hold), &HeldWalk::taken_by(None)).is_some()
        {
            verdict = Verdict::Unjudged;
        }
        said(verdict, spelled)
    };
    if let Some(field) = &param.plane.field {
        return match Takes::of(&addressed_within(field, catalog)) {
            Takes::Nothing(why) => Judged::Misfit(format!("{parameter} {why}")),
            takes => by_value(&|arg, exact| value_refused(arg, exact, &takes), spell_type(field)),
        };
    }
    let Some(pos) = param.plane.pos.as_deref() else { return Judged::Unjudged };
    // `<crm-[:Companies]-> | null>`: null is taken, and a record is judged
    // as it is for the record type alone.
    let (pos, absent_taken) = match pos {
        Position::MaybeEmpty(of) => (&**of, true),
        pos => (pos, false),
    };
    let present = |arg: &Ty, judge: &dyn Fn(&Ty) -> Verdict| match arg {
        Ty::Absent if absent_taken => Verdict::Fits,
        Ty::MaybeAbsent(of) if absent_taken => judge(of),
        arg => judge(arg),
    };
    // Data meets a declared node by kind, field by field; a node this
    // comparison cannot read as the engine does, it cannot judge.
    let node = match (a_declared_nodes_root(pos), node) {
        (true, None) => return Judged::Unjudged,
        (true, node) => *node,
        (false, _) => None,
    };
    let Some(record) = &handed.record else {
        let takes = Takes::Record { nodes: !takes_only_systems_records(pos) };
        return match node {
            Some(node) => by_value(&|arg, exact| present(arg, &|arg| value_against_node(arg, exact, node, &takes)), describe_position(pos)),
            None => by_value(&|arg, exact| present(arg, &|arg| value_refused(arg, exact, &takes)), describe_position(pos)),
        };
    };
    if let Some(node) = node
        && let Some(verdict) = node_data_against_node(record, node)
    {
        return said(verdict, describe_position(pos));
    }
    let record = match record {
        Position::MaybeEmpty(of) if absent_taken => &**of,
        record => record,
    };
    let (record, pos) = (&as_the_engine_addresses(record, catalog), &as_the_engine_addresses(pos, catalog));
    match judge_record_handed(record, pos) {
        HandedFit::Fits => Judged::Fits,
        HandedFit::CannotSay => Judged::Unjudged,
        HandedFit::Misfit if matches!(record, Position::Local(_)) && takes_only_systems_records(pos) => {
            Judged::Misfit(format!("argument {argument} is a node the run built, which arrives as data, and {parameter} takes only a system's record (`{}`)", describe_position(pos)))
        }
        HandedFit::Misfit => Judged::Misfit(format!("argument {argument} is `{}`, and {parameter} takes `{}`", describe_position(record), describe_position(pos))),
    }
}

/// What the engine reads a parameter as, where that is known throughout:
/// two parameters that read alike take, and refuse, the same values.
#[derive(PartialEq)]
enum Reading<'w> {
    /// A value's type (`Takes`): an option set by its options, whatever the
    /// `type` that declares them is called.
    Value(Takes),
    /// A declared node whose fields are all plain built in types: its name,
    /// its fields as written and its kinds (its bases read in).
    Node(&'w NodeKinds),
    /// A record of one system: its address as the engine compares two, and
    /// the record type (and the type it narrows) the checker gives it.
    System { address: SystemAddress, position: String, narrows: Option<String> },
}

/// How a parameter reads; None where anything about it is in doubt (no
/// written type, one the check could not read, a part of a node, a union,
/// a system known only within one check), so that a doubt is judged, never
/// passed over.
fn reading<'w>(written: &'w WrittenParam, typed: Option<&ClosureParam>, catalog: &CatalogSnapshot) -> Option<Reading<'w>> {
    if !written.typed || written.part {
        return None;
    }
    let param = typed?;
    if let Some(field) = &param.plane.field {
        return Some(Reading::Value(Takes::of(field))).filter(|reading| matches!(reading, Reading::Value(takes) if takes.surely()));
    }
    let pos = param.plane.pos.as_deref()?;
    if a_declared_nodes_root(pos) {
        return written.node.as_ref().filter(|node| node.written.is_some()).map(Reading::Node);
    }
    match as_the_engine_addresses(pos, catalog) {
        Position::Position(p) if p.instance.declared.is_none() => {
            let address = p.instance.address.clone()?;
            Some(Reading::System { address, position: p.position.clone(), narrows: p.narrows.clone() })
        }
        _ => None,
    }
}

/// Whether a function's parameters read the same in the run's own text
/// (`was`) as in the current one (`is`): as many, each one alike.
fn same_parameters(was: (&[WrittenParam], Option<&[ClosureParam]>), is: (&[WrittenParam], Option<&[ClosureParam]>), catalog: &CatalogSnapshot) -> bool {
    let ((was_written, Some(was_typed)), (is_written, Some(is_typed))) = (was, is) else { return false };
    fn reads<'w>(written: &'w [WrittenParam], typed: &[ClosureParam], catalog: &CatalogSnapshot) -> Option<Vec<Reading<'w>>> {
        (written.len() == typed.len()).then(|| written.iter().zip(typed).map(|(written, typed)| reading(written, Some(typed), catalog)).collect()).flatten()
    }
    match (reads(was_written, was_typed, catalog), reads(is_written, is_typed, catalog)) {
        (Some(was), Some(is)) => was == is,
        _ => false,
    }
}

/// `ty` with each record it holds addressed as the engine compares two
/// systems (`as_the_engine_addresses`).
fn addressed_within(ty: &Ty, catalog: &CatalogSnapshot) -> Ty {
    let again = |ty: &Ty| addressed_within(ty, catalog);
    let rc = |ty: &Ty| std::rc::Rc::new(again(ty));
    match ty {
        Ty::Record(Some(position)) if !position.is_closure() => Ty::record(Some(as_the_engine_addresses(position, catalog))),
        Ty::List { of, unordered } => Ty::List { of: rc(of), unordered: *unordered },
        Ty::MaybeAbsent(of) => Ty::MaybeAbsent(rc(of)),
        Ty::Branded { of, brands } => Ty::Branded { of: rc(of), brands: brands.clone() },
        Ty::Union(members) => Ty::Union(std::rc::Rc::new(members.iter().map(again).collect())),
        Ty::Dict { of, shape } => Ty::Dict { of: rc(of), shape: shape.as_ref().map(|shape| std::rc::Rc::new(shape.0.iter().map(|(key, ty)| (key.clone(), ty.as_ref().map(again))).collect())) },
        Ty::Tuple { of, rest } => Ty::Tuple {
            of: std::rc::Rc::new(of.iter().map(|slot| slot.as_ref().map(again)).collect()),
            rest: rest.as_ref().map(|rest| crate::types::field::TupleRest { at: rest.at, of: rest.of.as_deref().map(rc) }),
        },
        Ty::Record(_) | Ty::Text | Ty::Number | Ty::Boolean | Ty::Date | Ty::Datetime | Ty::File | Ty::Json | Ty::Absent | Ty::Never | Ty::Enum { .. } | Ty::Owned(_) | Ty::HeldRecord(_) => ty.clone(),
    }
}

/// Whether a parameter takes the root of one declared node, as a type
/// naming the node with no walk is read.
fn a_declared_nodes_root(pos: &Position) -> bool {
    matches!(pos, Position::Position(p) if p.instance.declared.is_some() && !p.position.contains('.'))
}

/// A record that arrives as data, against a declared node: a node the run
/// built sends its fields (movement-engine `fire.rs` 569), an extraction
/// its emission's (570), and the engine holds them to the node by kind
/// (481-484). None for a record that arrives as a record, which
/// `record_arg_fit` judges as the engine does (487-502).
fn node_data_against_node(record: &Position, node: &NodeKinds) -> Option<Verdict> {
    Some(match record {
        // A landing of a node the run built, typed by what it lands on: its
        // fields are what a write sets, which the types do not say.
        Position::Local(local) if local.run_built.is_some() => Verdict::Unjudged,
        Position::Local(local) => {
            let fields: Vec<(String, Option<Ty>)> = local.reads.iter().map(|(name, ty)| (name.clone(), ty.clone())).collect();
            // A node's edges are not among its fields (park.rs
            // `serialize_binding`); an extraction's nested nodes may be.
            let nested = |name: &str| local.reads.contains_key(name) || (local.extracted.is_some() && local.edges.as_ref().is_some_and(|edges| edges.contains_key(name)));
            fields_against_node(&fields, &nested, node, "a node the run built")
        }
        Position::Extract { node: extracted, .. } if extracted.declared => Verdict::Unjudged,
        Position::Extract { node: extracted, present } => {
            // As an extraction's field reads (extraction.rs `extracted_record_type`).
            let fields: Vec<(String, Option<Ty>)> = extracted
                .properties
                .iter()
                .map(|(name, field)| {
                    let read = if field.reads_as_present_text { Some(Ty::Text) } else { field.explicit.clone().map(|ty| if present.contains(name) { ty } else { maybe_absent(ty) }) };
                    (name.clone(), read)
                })
                .collect();
            let nested = |name: &str| extracted.properties.contains_key(name) || extracted.children.contains_key(name);
            fields_against_node(&fields, &nested, node, "an extracted node")
        }
        _ => return None,
    })
}

/// A value against a declared node: an object by its keys; anything else
/// as `value_refused` judges it against `takes`.
fn value_against_node(arg: &Ty, exact: Option<&str>, node: &NodeKinds, takes: &Takes) -> Verdict {
    match arg {
        Ty::Never => Verdict::Fits,
        Ty::Branded { of, .. } => value_against_node(of, exact, node, takes),
        Ty::Union(members) => all(members.iter().map(|member| value_against_node(member, None, node, takes))),
        Ty::MaybeAbsent(of) => all([value_against_node(&Ty::Absent, None, node, takes), value_against_node(of, exact, node, takes)]),
        // An object holding a record or a file arrives as a held map, which
        // meets a node in no arm (movement-engine `fire.rs`, `Wanted::misfit`).
        Ty::Dict { shape: Some(keys), .. } => match holds(arg) {
            Holds::Surely(what) => Verdict::Refuses(format!("an object holding {what}")),
            Holds::Maybe => Verdict::Unjudged,
            Holds::Not => {
                let fields: Vec<(String, Option<Ty>)> = keys.0.iter().map(|(name, ty)| (name.clone(), ty.clone())).collect();
                fields_against_node(&fields, &|name| keys.0.contains_key(name), node, "an object")
            }
        },
        _ => value_refused(arg, exact, takes),
    }
}

/// Whether every value of a type holds a record or a file somewhere (and
/// which, as a message names it), only some may, or none does. A value
/// that holds one is saved as one, never as data (movement-engine
/// `park.rs`, `serialize_binding`).
enum Holds {
    Surely(&'static str),
    Maybe,
    Not,
}

fn holds(ty: &Ty) -> Holds {
    let some = |holds: Holds| match holds {
        Holds::Not => Holds::Not,
        _ => Holds::Maybe,
    };
    let each = |members: &mut dyn Iterator<Item = Holds>| {
        let mut out = Holds::Not;
        for member in members {
            out = match (out, member) {
                (Holds::Surely(what), _) | (_, Holds::Surely(what)) => Holds::Surely(what),
                (Holds::Maybe, _) | (_, Holds::Maybe) => Holds::Maybe,
                (Holds::Not, Holds::Not) => Holds::Not,
            };
        }
        out
    };
    match ty {
        Ty::File => Holds::Surely("a file"),
        // A closure is no value a fire hands over: not this rule's to say.
        Ty::Record(Some(position)) if position.is_closure() => Holds::Maybe,
        Ty::Record(_) | Ty::HeldRecord(_) => Holds::Surely("a record"),
        Ty::Branded { of, .. } => holds(of),
        Ty::MaybeAbsent(of) => some(holds(of)),
        // Every member must hold one for every value to.
        Ty::Union(members) => {
            let all: Vec<Holds> = members.iter().map(holds).collect();
            match all.iter().all(|member| matches!(member, Holds::Surely(_))) {
                true => all.into_iter().next().unwrap_or(Holds::Not),
                false => each(&mut all.into_iter().map(some)),
            }
        }
        // A list or a map may be empty.
        Ty::List { of, .. } => some(holds(of)),
        Ty::Dict { of, shape: None } => some(holds(of)),
        Ty::Dict { shape: Some(keys), .. } => each(&mut keys.0.values().map(|ty| ty.as_ref().map_or(Holds::Maybe, holds))),
        Ty::Tuple { of, rest } => {
            let rest = rest.as_ref().map(|rest| rest.of.as_deref().map_or(Holds::Maybe, |ty| some(holds(ty))));
            each(&mut of.iter().map(|slot| slot.as_ref().map_or(Holds::Maybe, holds)).chain(rest))
        }
        Ty::Text | Ty::Date | Ty::Datetime | Ty::Number | Ty::Boolean | Ty::Json | Ty::Owned(_) | Ty::Enum { .. } | Ty::Absent | Ty::Never => Holds::Not,
    }
}

/// Fields that arrive as one object, against a declared node, as the engine
/// judges them (movement-engine `listen_landing.rs`, `PayloadNode::misfits`
/// 115-137): each field the node declares, by kind (125), missing or null
/// only where it may be (123-124); fields it does not declare are not read;
/// a nested node is judged only where the object has its key (131-135),
/// which these types do not describe (`nested`: the key may be there).
/// `what`: the object as a refusal names it.
fn fields_against_node(fields: &[(String, Option<Ty>)], nested: &dyn Fn(&str) -> bool, node: &NodeKinds, what: &str) -> Verdict {
    let declared = node.fields.iter().map(|(name, kind, nullable)| match fields.iter().find(|(field, _)| field == name) {
        None if *nullable => Verdict::Fits,
        None => Verdict::Refuses(format!("{what} without `{name}`")),
        Some((_, None)) => Verdict::Unjudged,
        Some((_, Some(ty))) => match field_refused(ty, kind, *nullable) {
            Verdict::Refuses(shown) => Verdict::Refuses(format!("{what} whose `{name}` is {shown}")),
            Verdict::Null(_) => Verdict::Null(Some(name.clone())),
            verdict => verdict,
        },
    });
    let children = node.children.iter().map(|(name, _)| if nested(name) { Verdict::Unjudged } else { Verdict::Fits });
    all(declared.chain(children))
}

/// A field's value against the kind a declared node gives it
/// (`listen_landing.rs` 122-126, `ValueKind::fits` 79-86).
fn field_refused(ty: &Ty, kind: &Kind, nullable: bool) -> Verdict {
    let takes = |kind: &Kind| match kind {
        Kind::Text => Takes::Text,
        Kind::Number => Takes::Number,
        Kind::Boolean => Takes::Boolean,
        Kind::OneOf(options) => Takes::OneOf(options.clone()),
        Kind::Any(_) => Takes::Any,
    };
    match ty {
        Ty::Never => Verdict::Fits,
        Ty::Absent if nullable => Verdict::Fits,
        Ty::Absent => Verdict::Null(None),
        Ty::MaybeAbsent(of) => all([field_refused(&Ty::Absent, kind, nullable), field_refused(of, kind, nullable)]),
        Ty::Branded { of, .. } => field_refused(of, kind, nullable),
        Ty::Union(members) => all(members.iter().map(|member| field_refused(member, kind, nullable))),
        // `json` admits null, which a field that may not be missing refuses.
        Ty::Json if !nullable => Verdict::Null(None),
        _ if matches!(kind, Kind::Any(_)) => Verdict::Fits,
        // A file or a record held in a node's field: what JSON it is there,
        // the types do not say.
        Ty::File | Ty::Record(_) | Ty::HeldRecord(_) => Verdict::Unjudged,
        _ => value_refused(ty, None, &takes(kind)),
    }
}

/// What a parameter takes, as the engine reads its declared type when a
/// fire arrives (movement-engine `fire.rs`, `DeclaringFile::wanted_value`
/// and `wanted_name`; `listen_landing.rs`, `ValueKind::of`). Two are
/// equal where the engine judges alike what arrives.
#[derive(PartialEq)]
enum Takes {
    /// Any string: `text`, `date` and `datetime` alike.
    Text,
    Number,
    Boolean,
    /// `json`: any data, absent included; never a record or a file.
    Any,
    /// A `type`'s options: a string among them.
    OneOf(Vec<String>),
    File,
    List(Box<Takes>),
    /// Each key: its name, whether it may be left out, what it takes.
    Object(Vec<(String, bool, Takes)>),
    /// A record parameter, which data meets only as the structure of a
    /// declared node among what it takes (`nodes`).
    Record { nodes: bool },
    /// A record a list's member or a key holds, judged as a record
    /// parameter is (the engine's `Wanted::Record`, `Wanted::Node` with the
    /// checker's position).
    Member(MemberRecord),
    /// Nothing arrives that it takes, and why (the engine's
    /// `Wanted::Unjudged`, a refusal whatever arrives).
    Nothing(String),
    /// `<T | null>`: what `T` takes, or null (the engine's `Wanted::OrAbsent`).
    OrAbsent(Box<Takes>),
    /// A type the engine's judgement has no clear counterpart for.
    Unknown,
}

impl Takes {
    fn of(param: &Ty) -> Takes {
        match param {
            Ty::Text | Ty::Date | Ty::Datetime => Takes::Text,
            Ty::Number => Takes::Number,
            Ty::Boolean => Takes::Boolean,
            Ty::Json => Takes::Any,
            Ty::File => Takes::File,
            // Only a `type` declares a parameter's option set, and it is closed.
            Ty::Enum { options, open: None } => Takes::OneOf(options.clone()),
            Ty::List { of, .. } => Takes::List(Box::new(Takes::inner(of))),
            Ty::Dict { shape: Some(keys), .. } => Takes::Object(
                keys.0.iter().map(|(name, ty)| (name.clone(), ty.as_ref().is_some_and(|ty| is_maybe_absent(Some(ty))), ty.as_ref().map_or(Takes::Unknown, |ty| Takes::inner(strip_absent(ty))))).collect(),
            ),
            // A brand narrows the type for the checker; the value is its base's.
            Ty::Branded { of, .. } => Takes::of(of),
            Ty::Record(Some(position)) if position.is_closure() => Takes::Nothing("takes a function, which no fire can hand to a new run".into()),
            Ty::Record(Some(position)) => Takes::Member(MemberRecord((**position).clone())),
            Ty::MaybeAbsent(of) => Takes::OrAbsent(Box::new(Takes::of(of))),
            _ => Takes::Unknown,
        }
    }

    /// Whether what it takes is known throughout: no part the engine's
    /// judgement has no counterpart for, or refuses whatever arrives.
    fn surely(&self) -> bool {
        match self {
            Takes::Text | Takes::Number | Takes::Boolean | Takes::Any | Takes::OneOf(_) | Takes::File | Takes::Record { .. } => true,
            Takes::List(item) | Takes::OrAbsent(item) => item.surely(),
            Takes::Object(keys) => keys.iter().all(|(_, _, takes)| takes.surely()),
            // Two records read alike only by their systems' addresses, which
            // a member's position is not compared by here: judged instead.
            Takes::Member(_) | Takes::Nothing(_) | Takes::Unknown => false,
        }
    }

    /// What a list's item or a key takes: a refusal whatever arrives there
    /// still lets an empty list or a key left out through.
    fn inner(ty: &Ty) -> Takes {
        match Takes::of(ty) {
            Takes::Nothing(_) => Takes::Unknown,
            takes => takes,
        }
    }
}

/// The checker's position of a record a value type holds.
struct MemberRecord(Position);

/// Never alike: a parameter holding one is never read as unchanged
/// (`Takes::surely`), so its fires are judged.
impl PartialEq for MemberRecord {
    fn eq(&self, _: &MemberRecord) -> bool {
        false
    }
}

/// A record that arrives in a list or under a key, against the record the
/// parameter's type holds there, as `judge` holds a record argument to a
/// record parameter. A node the run built or an extraction arrives as its
/// data, which a declared node's fields judge by kind, and the types here
/// do not describe.
fn member_refused(record: &Position, param: &Position) -> Verdict {
    let refused = || Verdict::Refuses(format!("`{}`", describe_position(record)));
    if matches!(record, Position::Local(_) | Position::Extract { .. }) {
        return if takes_only_systems_records(param) { refused() } else { Verdict::Unjudged };
    }
    match judge_record_handed(record, param) {
        HandedFit::Fits => Verdict::Fits,
        HandedFit::CannotSay => Verdict::Unjudged,
        HandedFit::Misfit => refused(),
    }
}

#[derive(Debug, PartialEq)]
enum Verdict {
    /// Every value the type admits is taken.
    Fits,
    /// One value or kind the type admits is refused, as a message shows it.
    Refuses(String),
    /// The value, or the field of it named, can be null (absent), which is
    /// refused there.
    Null(Option<String>),
    Unjudged,
}

impl Verdict {
    /// A refusal said of what holds the value refused (`said` its
    /// sentence): a null among others is shown as absent.
    fn within(self, said: impl FnOnce(String) -> String) -> Verdict {
        match self {
            Verdict::Refuses(shown) => Verdict::Refuses(said(shown)),
            Verdict::Null(_) => Verdict::Refuses(said("absent".into())),
            verdict => verdict,
        }
    }
}

/// Every one of `verdicts` must fit: the first refusal, else any doubt.
fn all(verdicts: impl IntoIterator<Item = Verdict>) -> Verdict {
    let mut doubt = false;
    for verdict in verdicts {
        match verdict {
            Verdict::Refuses(_) | Verdict::Null(_) => return verdict,
            Verdict::Unjudged => doubt = true,
            Verdict::Fits => {}
        }
    }
    if doubt { Verdict::Unjudged } else { Verdict::Fits }
}

fn quoted(option: &str) -> String {
    format!("`{}`", Json::String(option.to_string()))
}

/// A value of `ty` as a refusal names it: its kind, or a value it can be.
fn shown(ty: &Ty) -> String {
    match ty {
        Ty::Text | Ty::Owned(_) => "text".into(),
        Ty::Date => "a date".into(),
        Ty::Datetime => "a datetime".into(),
        Ty::Number => "a number".into(),
        Ty::Boolean => "a boolean".into(),
        Ty::Json => "any data (`json`)".into(),
        Ty::Enum { options, .. } => options.first().map_or_else(|| "text".into(), |option| quoted(option)),
        Ty::List { .. } | Ty::Tuple { .. } => "a list".into(),
        Ty::Dict { .. } => "an object".into(),
        Ty::File => "a file".into(),
        Ty::Record(_) | Ty::HeldRecord(_) => "a record".into(),
        Ty::Absent => "absent".into(),
        Ty::Branded { of, .. } | Ty::MaybeAbsent(of) => shown(of),
        Ty::Union(members) => members.first().map_or_else(|| "a value".into(), shown),
        Ty::Never => "a value".into(),
    }
}

/// A record that, held as a value, is surely a system's: one that arrives
/// as a record, never as data.
fn a_systems_record(ty: &Ty) -> bool {
    match ty {
        Ty::Record(Some(position)) => !position.is_closure() && takes_only_systems_records(position),
        _ => false,
    }
}

/// Whether some value `arg` admits is one the engine refuses where `takes`
/// is asked for: the type level counterpart of the engine's judgement of a
/// value that arrives at a fire, case by case (movement-engine `fire.rs`
/// `Wanted::misfit` and `object_misfit`; `listen_landing.rs`
/// `ValueKind::fits`). The two must change together. A value that holds a
/// record or a file arrives as one, and is never data; one that holds
/// neither arrives as its JSON. `exact`: the one string the argument is,
/// where it is written in place.
fn value_refused(arg: &Ty, exact: Option<&str>, takes: &Takes) -> Verdict {
    let refuses = |ty: &Ty| Verdict::Refuses(exact.filter(|_| matches!(ty, Ty::Text)).map_or_else(|| shown(ty), quoted));
    match (arg, takes) {
        // A value that never arrives.
        (Ty::Never, _) => Verdict::Fits,
        (_, Takes::Unknown) => Verdict::Unjudged,
        // A brand is the checker's: the value is its base's.
        (Ty::Branded { of, .. }, _) => value_refused(of, exact, takes),
        (Ty::Union(members), _) => all(members.iter().map(|member| value_refused(member, None, takes))),
        (Ty::MaybeAbsent(of), _) => all([value_refused(&Ty::Absent, None, takes), value_refused(of, exact, takes)]),
        // A closure is no value a run can be started on: the fire fails
        // before it is judged.
        (Ty::Record(Some(position)), _) if position.is_closure() => Verdict::Unjudged,
        // Absent arrives as null, which only `json` takes.
        (Ty::Absent, Takes::Any | Takes::OrAbsent(_)) => Verdict::Fits,
        (_, Takes::OrAbsent(of)) => value_refused(arg, exact, of),
        (Ty::Absent, _) => Verdict::Null(None),

        (Ty::Text | Ty::Date | Ty::Datetime | Ty::Owned(_) | Ty::Enum { .. }, Takes::Text) => Verdict::Fits,
        (Ty::Number, Takes::Number) | (Ty::Boolean, Takes::Boolean) => Verdict::Fits,
        (Ty::File, Takes::File) => Verdict::Fits,

        // `json` takes any data, and no record or file.
        (Ty::Text | Ty::Date | Ty::Datetime | Ty::Owned(_) | Ty::Enum { .. } | Ty::Number | Ty::Boolean | Ty::Json, Takes::Any) => Verdict::Fits,
        (Ty::List { of, .. }, Takes::Any) => holding(value_refused(of, None, takes)),
        (Ty::Tuple { of, rest }, Takes::Any) => holding(tuple_refused(of, rest.as_ref(), takes)),
        (Ty::Dict { of, shape }, Takes::Any) => match shape {
            Some(keys) => all(keys.0.iter().map(|(name, ty)| ty.as_ref().map_or(Verdict::Unjudged, |ty| key_refused(name, ty, false, takes)))),
            None => value_refused(of, None, takes).within(|shown| format!("an object holding {shown}")),
        },
        (Ty::File, Takes::Any) => refuses(arg),
        (Ty::Record(_), Takes::Any) if a_systems_record(arg) => refuses(arg),
        (Ty::Record(_) | Ty::HeldRecord(_), Takes::Any) => Verdict::Unjudged,

        // An option set takes a string among its options.
        (Ty::Text, Takes::OneOf(options)) => match exact {
            Some(value) if options.iter().any(|option| option == value) => Verdict::Fits,
            _ => refuses(arg),
        },
        (Ty::Enum { options: admitted, open }, Takes::OneOf(options)) => match admitted.iter().find(|option| !options.contains(option)) {
            Some(refused) => Verdict::Refuses(quoted(refused)),
            // What else an open set may hold is not known.
            None if open.is_some() => Verdict::Unjudged,
            None => Verdict::Fits,
        },
        // Text only its owner reads: whether it is among the options, the
        // types do not say.
        (Ty::Owned(_), Takes::OneOf(_)) => Verdict::Unjudged,

        (Ty::List { of, .. }, Takes::List(item)) => holding(value_refused(of, None, item)),
        (Ty::Tuple { of, rest }, Takes::List(item)) => holding(tuple_refused(of, rest.as_ref(), item)),

        (Ty::Dict { of, shape }, Takes::Object(keys)) => object_refused(of, shape.as_deref(), keys),
        (Ty::Record(_), Takes::Object(_)) if a_systems_record(arg) => refuses(arg),
        // A node's data, or a record that may be either: its structure is
        // not judged here.
        (Ty::Record(_) | Ty::HeldRecord(_), Takes::Object(_)) => Verdict::Unjudged,

        // Data meets a record parameter only as a declared node's structure.
        (Ty::Dict { .. } | Ty::HeldRecord(_), Takes::Record { nodes: true }) => Verdict::Unjudged,
        (Ty::Record(_), Takes::Record { .. }) => Verdict::Unjudged,
        (Ty::Record(Some(record)), Takes::Member(MemberRecord(param))) => member_refused(record, param),
        (Ty::Record(None), Takes::Member(_)) => Verdict::Unjudged,
        (Ty::Dict { .. } | Ty::HeldRecord(_), Takes::Member(MemberRecord(param))) if !takes_only_systems_records(param) => Verdict::Unjudged,

        // Every other pairing is another kind of value than the one taken.
        _ => refuses(arg),
    }
}

/// A list's item refused, said of the list.
fn holding(item: Verdict) -> Verdict {
    item.within(|shown| format!("a list holding {shown}"))
}

fn tuple_refused(of: &[Option<Ty>], rest: Option<&crate::types::field::TupleRest>, takes: &Takes) -> Verdict {
    let slots = of.iter().map(|slot| slot.as_ref().map_or(Verdict::Unjudged, |ty| value_refused(ty, None, takes)));
    let rest = rest.map(|rest| rest.of.as_deref().map_or(Verdict::Unjudged, |ty| value_refused(ty, None, takes)));
    all(slots.chain(rest))
}

/// An object against the keys a parameter declares: a key left out, or
/// arriving absent, is taken where it may be left out (or where it takes
/// `json`); keys it does not declare are not read.
fn object_refused(of: &Ty, shape: Option<&movement_parser::catalog::types::JsMap<Option<Ty>>>, keys: &[(String, bool, Takes)]) -> Verdict {
    let Some(shape) = shape else {
        // A map's keys are data: whether a key the parameter needs is
        // there, the type does not say.
        if keys.iter().any(|(_, optional, _)| !optional) {
            return Verdict::Unjudged;
        }
        return all(keys.iter().map(|(name, _, takes)| key_refused(name, strip_absent(of), true, takes)));
    };
    all(keys.iter().map(|(name, optional, takes)| match shape.0.get(name) {
        None => key_refused(name, &Ty::Absent, *optional, takes),
        Some(None) => Verdict::Unjudged,
        Some(Some(ty)) => key_refused(name, ty, *optional, takes),
    }))
}

fn key_refused(name: &str, ty: &Ty, optional: bool, takes: &Takes) -> Verdict {
    let verdict = match (optional, ty) {
        (true, Ty::Absent) => Verdict::Fits,
        (true, Ty::MaybeAbsent(of)) => value_refused(of, None, takes),
        _ => value_refused(ty, None, takes),
    };
    verdict.within(|shown| format!("an object whose `{name}` is {shown}"))
}

#[cfg(test)]
mod tests {
    use movement_parser::catalog::types::CatalogSnapshot;
    use movement_parser::util::form::form_of_text;

    use crate::resume_view::TextPlace;

    /// Noting fires changes nothing a check says: every example program,
    /// and one whose fires are all asked about, gives the same diagnostics
    /// with fires noted as without.
    #[test]
    fn noting_fires_changes_no_diagnostic() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
        let mut programs = Vec::new();
        let mut dirs = vec![root];
        while let Some(dir) = dirs.pop() {
            for entry in std::fs::read_dir(&dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    dirs.push(path);
                } else if path.extension().is_some_and(|e| e == "mvt") {
                    programs.push((path.display().to_string(), std::fs::read_to_string(&path).unwrap()));
                }
            }
        }
        assert!(!programs.is_empty(), "no example programs found");
        let fires = "function Decide(d: <text>, n: <number>) { }\nfunction Go(a: <text>) {\n  fire Decide(a, 1)\n  fire Decide(nosuch, \"x\")\n  fire Gone()\n}\n";
        programs.push(("fires".to_string(), fires.to_string()));
        let catalog = CatalogSnapshot::load(r#"{"adapters":{},"credentials":{},"plugins":{}}"#).unwrap();
        let options = super::options();
        for (name, source) in programs {
            let program = movement_parser::stmt::parse_program(&form_of_text(&source), false).unwrap_or_else(|e| panic!("{name}: {e:?}"));
            let places: Vec<TextPlace> = (1..=source.lines().count()).flat_map(|line| (1..=3).map(move |col| TextPlace { file: None, at: [line, col] })).collect();
            let (without, _) = crate::run_check_with(&program, &catalog, options, crate::Noting::default());
            let (with, checker) = crate::run_check_with(&program, &catalog, options, crate::Noting { fires: Some(&places), ..crate::Noting::default() });
            let as_json = |d: &[crate::Diagnostic]| serde_json::to_string(d).unwrap();
            assert_eq!(as_json(&with), as_json(&without), "{name}");
            if name == "fires" {
                assert_eq!(checker.fires.as_ref().unwrap().noted.len(), 3, "every fire noted once");
            }
        }
    }
}
