//! Whether a project asks the models role, and what `check` and the start of `run` refuse when it
//! does and the role cannot answer. An operator learns of a missing key from `check`, with the
//! command that gives it, rather than from a run that fails at its first model call.

use std::path::PathBuf;
use std::rc::Rc;

use movement_parser::ast::{Loc, Program};
use serde_json::Value as Json;

use crate::core::{CoreChoice, Fills};
use crate::secrets::Credentials;
use crate::sources::Parsed;

/// What asks the models role, the first one found.
#[derive(Debug, Clone, PartialEq)]
pub enum Asker {
    /// An extraction a program writes (`extract(…)`, `extractOne(…)`), where it is written.
    Extraction { path: PathBuf, at: Loc, spelled: &'static str },
    /// The judge module, whose manifest declares that it asks the models role.
    Judge { written: String },
}

/// The first thing in the project that asks a model: an extraction in a parsed program (a file that
/// does not parse asks nothing here: `check` reports it), else a judge that declares it asks.
pub fn first_asker(files: &[Rc<Parsed>], core: &CoreChoice) -> Option<Asker> {
    let extraction = files.iter().find_map(|file| {
        let program = file.program.as_ref().ok()?;
        let (at, spelled) = first_extraction(program)?;
        Some(Asker::Extraction { path: file.path.clone(), at, spelled })
    });
    extraction.or_else(|| judge_asks(core))
}

fn judge_asks(core: &CoreChoice) -> Option<Asker> {
    let Fills::Installed(role) = &core.judge.fills else { return None };
    let manifest = crate::installed::ModuleManifest::parse(&role.installed.locked.registry()?.manifest).ok()?;
    match manifest.runs {
        crate::installed::Runs::Component { capabilities, .. } if capabilities.contains(&crate::capabilities::Capability::Models) => {
            Some(Asker::Judge { written: role.module.written() })
        }
        crate::installed::Runs::Component { .. } | crate::installed::Runs::Remote { .. } | crate::installed::Runs::Mcp { .. } => None,
    }
}

/// The first extraction `program` writes, in source order: an extraction statement, or an extraction
/// call inside an expression, read from the expression's parse. The program is walked as its JSON,
/// as the engine walks a statement's slots (movement_engine `direct_slots`), so no kind of statement
/// that holds one is missed.
fn first_extraction(program: &Program) -> Option<(Loc, &'static str)> {
    let json = serde_json::to_value(program).ok()?;
    let mut found = Vec::new();
    extractions(&json, &mut found);
    found.into_iter().min_by_key(|(at, _)| (at.line, at.col))
}

fn extractions(json: &Json, found: &mut Vec<(Loc, &'static str)>) {
    match json {
        Json::Object(object) => {
            match (object.get("kind").and_then(Json::as_str), object.get("extract"), object.get("extractCall")) {
                (Some("extract"), Some(extract), _) => found.extend(start_of(extract).map(|at| (at, "extract"))),
                (Some("extractCall"), _, Some(call)) => {
                    let spelled = match call.get("finds").and_then(Json::as_str) {
                        Some("one") => "extractOne",
                        _ => "extract",
                    };
                    found.extend(start_of(call).map(|at| (at, spelled)));
                }
                _ => {}
            }
            if let (Some(Json::String(raw)), Some(at)) = (object.get("raw"), start_of(json)) {
                found.extend(slot_extraction(raw).map(|spelled| (at, spelled)));
                return;
            }
            object.values().for_each(|child| extractions(child, found));
        }
        Json::Array(items) => items.iter().for_each(|item| extractions(item, found)),
        Json::Null | Json::Bool(_) | Json::Number(_) | Json::String(_) => {}
    }
}

/// An extraction call an expression slot holds, by its parse; a slot that does not parse holds none
/// here (the checker reports it).
fn slot_extraction(raw: &str) -> Option<&'static str> {
    let tree = movement_parser::expr::parse_expression(raw).ok()?;
    movement_parser::tree::named_calls(&tree).into_iter().find_map(|name| match name.text.to_ascii_lowercase().as_str() {
        "extract" => Some("extract"),
        "extractone" => Some("extractOne"),
        _ => None,
    })
}

fn start_of(node: &Json) -> Option<Loc> {
    let start = node.get("span")?.get("start")?;
    Some(Loc { line: usize::try_from(start.get("line")?.as_u64()?).ok()?, col: usize::try_from(start.get("col")?.as_u64()?).ok()? })
}

/// What `refused` reads of a project.
pub struct Asking<'a> {
    pub project: &'a crate::project::Project,
    pub files: &'a [Rc<Parsed>],
    pub credentials: &'a Credentials,
    /// The externals the files need. One that may ask the models door (`may_ask_a_model`) holds an
    /// installed models module to being ready, as a program that asks does; with nothing in the role it
    /// is left to fail at its call, which names the commands (llm_calls::MODELS_ROLE_EMPTY).
    pub externals: &'a [crate::externals::External],
}

/// What `check` and the start of a run refuse, before any run starts, in a project that asks a model:
/// the secrets entry of the client listen-fire had built in before 0.18, nothing in the models role
/// (`MODELS_ROLE_EMPTY`), or an installed models module `check` would refuse as not ready
/// (crate::check::installed_part_refused).
pub fn refused(asking: Asking) -> Option<crate::installed::Refusal> {
    let Asking { project, files, credentials, externals } = asking;
    let asker = first_asker(files, &project.core);
    if asker.is_none() && !externals.iter().any(crate::externals::may_ask_a_model) {
        return None;
    }
    let module = project.core.models.as_ref();
    // Only where the old client's key would have been read: nothing in the role, or its successor.
    let successor_or_none = module.is_none_or(|module| module.written() == MODULE);
    if let Some(entry) = client_of_0_17(credentials).filter(|_| successor_or_none && (asker.is_some() || module.is_some())) {
        return Some(entry);
    }
    let Some(module) = module else { return asker.map(|asker| empty(project, &asker)) };
    let Fills::Installed(role) = &module.fills else { return None };
    crate::check::installed_part_refused(project, module, role, credentials)
}

/// The name listen-fire's built in Anthropic client had before 0.18, which is now the installed module's.
const CLIENT_OF_0_17: &str = "@lf/anthropic";
const MODULE: &str = "models=@lf/anthropic";

/// A secrets entry written for the client listen-fire had built in before 0.18 (`external: "@lf/anthropic"`),
/// while the installed module that replaces it has no entry: the key is in the old one, so the module would
/// be refused as not connected, or the role as empty, without saying where the key went.
fn client_of_0_17(credentials: &Credentials) -> Option<crate::installed::Refusal> {
    if crate::secrets::install_of(credentials, MODULE).is_some() {
        return None;
    }
    let entry = crate::secrets::install_of(credentials, CLIENT_OF_0_17)?;
    let name = &entry.name;
    let upper = name.to_uppercase();
    Some(crate::installed::Refusal {
        code: "BUILTIN_NAME_RETIRED",
        message: format!(
            "the secrets entry \"{name}\" names {CLIENT_OF_0_17}, the Anthropic client listen-fire had built in before 0.18. It is now the installed module {MODULE}, whose settings are the entry \"models_anthropic\": run listen-fire add {MODULE}, then listen-fire connect {MODULE}, write core: {{ models: \"@lf/anthropic\" }}, and remove the entry \"{name}\" (in the environment, LF_SECRET__{upper}__API_KEY is now LF_SECRET__MODELS_ANTHROPIC__API_KEY with LF_SECRET__MODELS_ANTHROPIC__MODULE={MODULE}, and LF_SECRET__{upper}__BASE_URL is now LF_SECRET__MODELS_ANTHROPIC__BASE_URL_OVERRIDE)."
        ),
    })
}

fn empty(project: &crate::project::Project, asker: &Asker) -> crate::installed::Refusal {
    let asks = match asker {
        Asker::Extraction { path, at, spelled } => format!("{}:{}:{}: this program asks a model ({spelled})", path.display(), at.line, at.col),
        Asker::Judge { written } => format!("{}: the judge module {written} asks a model", project.root.join("lf.yaml").display()),
    };
    crate::installed::Refusal {
        code: "MODELS_ROLE_EMPTY",
        message: format!("{asks}, and nothing fills the models role: listen-fire add models=@lf/anthropic, then listen-fire connect models=@lf/anthropic, and write core: {{ models: \"@lf/anthropic\" }}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asked(source: &str) -> Option<(Loc, &'static str)> {
        let Ok(program) = crate::check::parse(source) else { panic!("does not parse: {source}") };
        first_extraction(&program)
    }

    const NODE: &str = "node Welcome: \"a welcome\" {\n  Line: <text> \"one line\"\n}\n";

    #[test]
    fn an_extraction_nested_in_an_expression_asks_a_model_where_its_expression_is_written() {
        let source = format!("{NODE}function f(name: <text>) {{\n  line = extractOne([name], Welcome)?.Line ?? \"none\"\n}}\n");
        assert_eq!(asked(&source), Some((Loc { line: 5, col: 10 }, "extractOne")));
    }

    #[test]
    fn an_extraction_bound_whole_asks_a_model_by_its_own_spelling() {
        let source = format!("{NODE}function f(name: <text>) {{\n  lines = extract([name], Welcome)\n}}\n");
        assert_eq!(asked(&source).map(|(_, spelled)| spelled), Some("extract"));
    }

    #[test]
    fn a_program_with_no_extraction_asks_none() {
        assert_eq!(asked(&format!("{NODE}function f(name: <text>) {{\n  x = length(name)\n}}\n")), None);
    }
}
