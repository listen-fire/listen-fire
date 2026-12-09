//! A waiting run's `fire` statements against the project's current text.
//! A run that waits on an old text starts, at a `fire`, a new run of the
//! function it names on the current text (the engine's `fire_fits` judges
//! it when the fire arrives). This compares ahead of time: the old text is
//! checked as the run would be resumed (its libraries as the run is pinned
//! to them, the values it holds typed as they were saved), and each fire
//! asked about notes the function it names and the type of each value it
//! hands over. Each is then held to the function as the current text
//! declares it, by the judgement a call written there would get.
//!
//! A finding is a claim about a real run, so what the comparison cannot
//! establish is counted `unjudged`, never guessed:
//!
//! - a fire the old check did not reach, or whose function it could not
//!   resolve;
//! - an argument it could not type;
//! - a record of a system known only within one check (one constructed with
//!   an argument that is not a literal, or a node declaration's own), where
//!   the misfit would rest on that identity;
//! - a record handed as a value where a record parameter asks for one.

use indexmap::IndexMap;
use movement_parser::ast::{Span, Statement};
use movement_parser::catalog::types::CatalogSnapshot;
use movement_parser::util::form::{form_of_text, read_json_text};
use serde::Deserialize;
use serde_json::{Value as Json, json};

use crate::families::arg_fit::{ArgFit, Handed, HandedFit, checked_function};
use crate::resume_view::{ResumeView, TextPlace};
use crate::types::field::spell_type;
use crate::types::position::{ClosureParam, describe_position};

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
    #[serde(default)]
    files: serde_json::Map<String, Json>,
    #[serde(default)]
    resume: Option<ResumeView>,
    fires: Vec<TextPlace>,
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

/// `{ findings, compared, unjudged }`, or `{error: {message}}` for a
/// request or a catalog that does not read. Every fire asked about is
/// counted once, `compared` or `unjudged`.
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
    let mut pinned = request.catalog.clone();
    let Some(fields) = pinned.as_object_mut() else { return Err("fires_fit: the catalog is not an object".to_string()) };
    fields.insert("files".to_string(), Json::Object(request.waiting.files.clone()));
    let pinned = load(&pinned)?;
    let asked = &request.waiting.fires;
    let Ok(program) = movement_parser::stmt::parse_program(&form_of_text(&request.waiting.source), false) else {
        return Ok(json!({ "findings": [], "compared": 0, "unjudged": asked.len() }));
    };
    let noting = crate::Noting { resume: request.waiting.resume.as_ref(), fires: Some(asked), ..crate::Noting::default() };
    let (_, mut checker) = crate::run_check_with(&program, &pinned, options(), noting);
    let mut notes = checker.fires.take().map(|notes| notes.noted).unwrap_or_default();
    drop(checker);

    let mut comparing = Comparing { request, current: &current, targets: IndexMap::new() };
    let (mut findings, mut compared, mut unjudged) = (Vec::new(), 0, 0);
    for fire in asked {
        let noted = notes.remove(&(fire.file.clone(), fire.at[0], fire.at[1])).flatten();
        let Some(noted) = noted else {
            unjudged += 1;
            continue;
        };
        match comparing.compare(&noted) {
            Compared::Unjudged => unjudged += 1,
            Compared::Judged(found) => {
                compared += 1;
                findings.extend(found.into_iter().map(|finding| finding.to_json(fire)));
            }
        }
    }
    Ok(json!({ "findings": findings, "compared": compared, "unjudged": unjudged }))
}

enum Compared {
    Unjudged,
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

/// The function a fire names, as the current text declares it.
enum Current<'c> {
    /// Not there to fire, said.
    Missing { at: Option<[usize; 2]>, message: String },
    Declared { span: Span, exported: bool, params: usize, checked: Option<Box<(crate::checker::Checker<'c>, Vec<ClosureParam>)>> },
}

struct Comparing<'r, 'c> {
    request: &'r Request,
    current: &'c CatalogSnapshot,
    /// Each function looked up, by its file and name: one check of a
    /// current text per function, however many fires name it.
    targets: IndexMap<(Option<String>, String), Current<'c>>,
}

fn plural(n: usize, one: &str) -> String {
    if n == 1 { format!("{n} {one}") } else { format!("{n} {one}s") }
}

/// A file as the message names it: the run's own, or a library by path.
fn in_file(file: &Option<String>) -> String {
    file.as_ref().map_or_else(|| "this file".to_string(), |path| format!("\"{path}\""))
}

impl<'c> Comparing<'_, 'c> {
    fn look_up(&mut self, file: &Option<String>, function: &str) -> &mut Current<'c> {
        let key = (file.clone(), function.to_string());
        if !self.targets.contains_key(&key) {
            let found = self.current_of(file, function);
            self.targets.insert(key.clone(), found);
        }
        &mut self.targets[&key]
    }

    fn current_of(&self, file: &Option<String>, function: &str) -> Current<'c> {
        let source = match file {
            None => self.request.own.clone(),
            Some(path) => self.current.files.as_ref().and_then(|files| files.get(path)).map(|file| file.source.clone()),
        };
        let Some(source) = source else {
            return Current::Missing { at: None, message: format!("`{function}` is no longer declared: the project no longer has {}", in_file(file)) };
        };
        let program = match movement_parser::stmt::parse_program(&form_of_text(&source), false) {
            Ok(program) => program,
            Err(e) => return Current::Missing { at: None, message: format!("`{function}` cannot be found: {} does not parse ({})", in_file(file), e.message) },
        };
        let declared = program.statements.iter().find_map(|s| match s {
            Statement::Movement(m) if m.name == function && !m.listen_handler => Some(m),
            _ => None,
        });
        let Some(declared) = declared else {
            return Current::Missing { at: None, message: format!("`{function}` is no longer declared in {}", in_file(file)) };
        };
        let span = declared.span;
        let (exported, params) = (declared.exported == Some(true), declared.params.len());
        let checked = checked_function(&program, self.current, options(), function).map(Box::new);
        Current::Declared { span, exported, params, checked }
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
        let current = self.look_up(&target.file, &target.function);
        let start = |span: &Span| [span.start.line, span.start.col];
        let (span, at, checked) = match current {
            Current::Missing { at, message } => return missing(*at, message.clone()),
            Current::Declared { span, exported, .. } if target.imported && !*exported => {
                return missing(Some(start(span)), format!("`{function}` is no longer exported from {}", in_file(&file)));
            }
            Current::Declared { span, params, checked, .. } => {
                let at = start(span);
                let Some(handed) = &noted.handed else { return Compared::Unjudged };
                if *params != handed.len() {
                    return Compared::Judged(vec![misfit(at, None, format!("`{function}` takes {}, and this fire passes {}", plural(*params, "argument"), handed.len()))]);
                }
                (*span, at, checked)
            }
        };
        let Some(checked) = checked.as_deref_mut() else { return Compared::Unjudged };
        let (checker, params) = (&mut checked.0, &checked.1);
        let handed = noted.handed.as_deref().unwrap_or_default();
        let (mut found, mut cannot_say) = (Vec::new(), false);
        for (index, (param, handed)) in params.iter().zip(handed).enumerate() {
            let place = Some((param.name.clone(), index + 1));
            if param.plane.pos.is_none() && param.plane.field.is_none() {
                found.push(misfit(at, place, format!("the parameter `{}` of `{function}` has no type, and a fire hands only a parameter that has one", param.name)));
                continue;
            }
            let Some(handed) = handed.as_ref().filter(|handed| handed.is_typed()) else {
                cannot_say = true;
                continue;
            };
            let fit = ArgFit { callee: &function, param: Some(param), index, positional: true, plugin: None, caller: None };
            match checker.judge_handed(&fit, handed, span) {
                HandedFit::Fits => {}
                HandedFit::CannotSay => cannot_say = true,
                HandedFit::Misfit => {
                    let given = handed.record.as_ref().map_or_else(|| handed.value.as_ref().map(spell_type).unwrap_or_default(), describe_position);
                    let takes = param.plane.pos.as_deref().map_or_else(|| param.plane.field.as_ref().map(spell_type).unwrap_or_default(), describe_position);
                    found.push(misfit(at, place, format!("argument {} is `{given}`, and the parameter `{}` of `{function}` takes `{takes}`", index + 1, param.name)));
                }
            }
        }
        if found.is_empty() && cannot_say { Compared::Unjudged } else { Compared::Judged(found) }
    }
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
