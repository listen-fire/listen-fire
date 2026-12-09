//! What a resumed run knows, handed to its check (`resume` in the check's
//! options). A run that waits is checked again, whole, when it resumes. The
//! engine works out from the run's saved position which code is definitely
//! past and which values the run still holds; it hands the check plain
//! places in the text, never a position.
//!
//! - `past`: the start of each statement, or each function declaration, the
//!   run has definitely passed. A diagnostic raised while the walk is inside
//!   one is marked `past`, and the host may forgive it.
//! - `live`: the start of each closure literal the run still holds. Nothing
//!   raised inside one is marked, even inside a past statement.
//! - `held`: each declaration whose value the run holds, with the types it
//!   was saved with (crate::written_type). A plain value takes its saved
//!   type; where its line can run again, the type that line gives now joins
//!   it, so later code must hold for both.
//!
//! Marking a diagnostic that concerns code outside the past places would
//! let a broken run through; failing to mark one only refuses it. So every
//! doubt here falls toward not marking:
//!
//! - a place counts only as the walk nests inside it in the text: a body
//!   walked from somewhere else (a call's inference) is not past for being
//!   reached from a past statement;
//! - a diagnostic is marked only when its own span lies inside the past
//!   place it was raised in;
//! - at the top of a file only a function declaration can be past, and of a
//!   `listen`, only the block it declares (the parser gives that block the
//!   listen statement's own span);
//! - what the check reports after its walk is never marked.

use movement_parser::ast::{Span, Statement};
use serde::Deserialize;
use serde_json::Value as Json;

use crate::checker::Checker;
use crate::diagnostic::Diagnostic;
use crate::scope::SymbolId;
use crate::types::field::{Ty, value_union};
use crate::types::scope_env::SymbolTypes;
use crate::written_type::{Place, Written, declared_place, read_field};

/// `resume`: `{ held?, past?, live? }`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResumeView {
    #[serde(default)]
    pub held: Vec<HeldDeclaration>,
    #[serde(default)]
    pub past: Vec<TextPlace>,
    #[serde(default)]
    pub live: Vec<TextPlace>,
}

/// `{ file?, at: [line, col] }`: where a statement, a function declaration
/// or a closure literal starts, in the program checked (no `file`) or in a
/// library (`file` as the import names it).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TextPlace {
    #[serde(default)]
    pub file: Option<String>,
    pub at: [usize; 2],
}

/// `{ file?, at, name, types }`: a declaration whose value the run holds,
/// keyed as the answer's `bindings` are, with every written type it was
/// saved with (`{"field": …}` or `{"live": true}`).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HeldDeclaration {
    #[serde(default)]
    pub file: Option<String>,
    pub at: [usize; 2],
    pub name: String,
    pub types: Vec<Json>,
}

/// What a held declaration was saved as, read once.
#[derive(Debug, Clone)]
enum Saved {
    /// A plain value of this type (`None`: untyped), the union of every
    /// saved type.
    Field(Option<Ty>),
    /// Typed again from the program. A mix of `live` and `field` is read
    /// as this too: the type the program gives, as a check without a
    /// resume would.
    Live,
    /// A saved type that does not read.
    Unreadable,
}

impl Saved {
    fn of(types: &[Json]) -> Option<Saved> {
        if types.is_empty() {
            return None;
        }
        let Some(written) = types.iter().map(Written::from_json).collect::<Option<Vec<_>>>() else { return Some(Saved::Unreadable) };
        if written.iter().any(|w| matches!(w, Written::Live)) {
            return Some(Saved::Live);
        }
        let mut fields = Vec::new();
        for written in &written {
            match read_field(&written.to_json()) {
                Some(Some(ty)) => fields.push(ty),
                Some(None) => return Some(Saved::Field(None)),
                None => return Some(Saved::Unreadable),
            }
        }
        Some(value_union(&fields).map_or(Saved::Unreadable, |ty| Saved::Field(Some(ty))))
    }
}

/// A place by its file and start.
type Start = (Option<String>, usize, usize);

/// What the walk is inside, for marking what it raises.
struct Frame {
    file: Option<String>,
    span: Span,
    kind: FrameKind,
}

#[derive(Clone, Copy, PartialEq)]
enum FrameKind {
    Past,
    Live,
    Plain,
}

/// A held declaration the walk declared.
struct Holding {
    id: SymbolId,
    saved: Saved,
    in_past: bool,
    file: Option<String>,
    /// Declared by a walk that reports (not one made only to learn types).
    reported: bool,
}

/// The check's reading of a `ResumeView`, and where its walk is.
#[derive(Default)]
pub(crate) struct Resume {
    past: std::collections::HashSet<Start>,
    live: std::collections::HashSet<Start>,
    held: std::collections::HashMap<Place, Saved>,
    frames: Vec<Frame>,
    holdings: Vec<Holding>,
}

impl Resume {
    pub(crate) fn of(view: &ResumeView) -> Resume {
        let start = |place: &TextPlace| (place.file.clone(), place.at[0], place.at[1]);
        Resume {
            past: view.past.iter().map(start).collect(),
            live: view.live.iter().map(start).collect(),
            held: view.held.iter().filter_map(|h| Some(((h.file.clone(), h.at, h.name.clone()), Saved::of(&h.types)?))).collect(),
            frames: Vec::new(),
            holdings: Vec::new(),
        }
    }

    fn listed(&self, set: &std::collections::HashSet<Start>, file: &Option<String>, span: Span) -> bool {
        set.contains(&(file.clone(), span.start.line, span.start.col))
    }

    /// Whether what is at `span`, in `file`, is inside a past place the walk
    /// is in: the frames are read inward-out while each holds the one
    /// inside it in the text; a live closure among them, or none past,
    /// says no.
    fn is_past(&self, file: &Option<String>, span: Span) -> bool {
        let mut inner = span;
        let mut past = false;
        for frame in self.frames.iter().rev() {
            if &frame.file != file || !contains(frame.span, inner) {
                break;
            }
            match frame.kind {
                FrameKind::Live => return false,
                FrameKind::Past => past = true,
                FrameKind::Plain => {}
            }
            inner = frame.span;
        }
        past
    }
}

fn contains(outer: Span, inner: Span) -> bool {
    let at = |loc: movement_parser::ast::Loc| (loc.line, loc.col);
    at(outer.start) <= at(inner.start) && at(inner.end) <= at(outer.end)
}

/// The message of `MOV_RESUME_LOST_TYPE`.
fn lost_type_message(name: &str, saved: &Saved) -> String {
    match saved {
        Saved::Unreadable => format!("the run still holds `{name}`, and the type it was saved with does not read"),
        Saved::Field(_) | Saved::Live => format!("the run still holds `{name}`, and the line that made it no longer checks"),
    }
}

impl Checker<'_> {
    /// `f`, walked inside a frame of `kind` at `span` when a resume is being
    /// checked.
    fn in_frame<T>(&mut self, span: Span, kind: impl FnOnce(&Resume, &Option<String>) -> FrameKind, f: impl FnOnce(&mut Self) -> T) -> T {
        let Some(resume) = self.resume.as_ref() else { return f(self) };
        let file = self.current_file();
        let kind = kind(resume, &file);
        if let Some(resume) = self.resume.as_mut() {
            resume.frames.push(Frame { file, span, kind });
        }
        let answer = f(self);
        if let Some(resume) = self.resume.as_mut() {
            resume.frames.pop();
        }
        answer
    }

    /// `statement`, one of a statement list's, checked inside its frame. At
    /// the top of a file only a function declaration can be past.
    pub(crate) fn check_statement_framed(&mut self, statement: &Statement, scope: crate::scope::ScopeId) {
        let at_file = self.return_stack.is_empty();
        let may_be_past = !at_file || matches!(statement, Statement::Movement(m) if !m.listen_handler);
        let span = statement.span();
        self.in_frame(
            span,
            |resume, file| if may_be_past && resume.listed(&resume.past, file, span) { FrameKind::Past } else { FrameKind::Plain },
            |this| this.check_statement(statement, scope),
        );
    }

    /// The block a `listen` declares (`handler`, spanned as the listen is),
    /// walked inside its frame: past when its listen's start is.
    pub(crate) fn in_listen_block<T>(&mut self, span: Span, f: impl FnOnce(&mut Self) -> T) -> T {
        self.in_frame(span, |resume, file| if resume.listed(&resume.past, file, span) { FrameKind::Past } else { FrameKind::Plain }, f)
    }

    /// A closure literal at `span`, walked inside its frame: live when the
    /// run holds it.
    pub(crate) fn in_closure<T>(&mut self, span: Span, f: impl FnOnce(&mut Self) -> T) -> T {
        self.in_frame(span, |resume, file| if resume.listed(&resume.live, file, span) { FrameKind::Live } else { FrameKind::Plain }, f)
    }

    /// `diagnostic`, marked past when the walk raised it inside past code.
    /// A mark already made (a library's, surfaced at its import) stands.
    pub(crate) fn marked(&self, mut diagnostic: Diagnostic) -> Diagnostic {
        if let Some(resume) = &self.resume
            && !diagnostic.past
        {
            diagnostic.past = resume.is_past(&self.current_file(), diagnostic.span);
        }
        diagnostic
    }

    /// `id`, just declared: when the run holds it, typed as it was saved
    /// (a past line's plain value takes its saved type at once, whether or
    /// not its line still types it).
    pub(crate) fn hold_declared(&mut self, id: SymbolId) {
        let Some(resume) = self.resume.as_ref() else { return };
        let file = self.current_file();
        let symbol = self.scopes.symbol(id);
        let Some(saved) = resume.held.get(&declared_place(symbol, file.clone())).cloned() else { return };
        let in_past = resume.is_past(&file, symbol.span);
        if in_past && let Saved::Field(ty) = &saved {
            self.scopes.symbol_mut(id).types = SymbolTypes { field: ty.clone(), ..SymbolTypes::default() };
        }
        let reported = self.type_only == 0;
        if let Some(resume) = self.resume.as_mut() {
            resume.holdings.push(Holding { id, saved, in_past, file, reported });
        }
    }

    /// The types `inferred` set on `id`, as a held declaration takes them:
    /// a plain value's saved type, joined by `inferred` where its line can
    /// run again. Where `inferred` is not a plain value's, it stands: that
    /// is what a check without a resume holds the line to.
    pub(crate) fn held_types(&self, id: SymbolId, inferred: SymbolTypes) -> SymbolTypes {
        let Some(holding) = self.resume.as_ref().and_then(|r| r.holdings.iter().rev().find(|h| h.id == id)) else { return inferred };
        let Saved::Field(saved) = &holding.saved else { return inferred };
        if holding.in_past {
            return SymbolTypes { field: saved.clone(), ..SymbolTypes::default() };
        }
        let plain = inferred.pos.is_none()
            && !inferred.is_record
            && !inferred.many_valued
            && inferred.may_hold.is_none()
            && inferred.plural.is_none()
            && inferred.arm_returns.is_none()
            && inferred.arms_each_return.is_none();
        if !plain {
            return inferred;
        }
        // An untyped side, saved or fresh, leaves the whole untyped.
        let (Some(saved), Some(fresh)) = (saved, &inferred.field) else { return SymbolTypes::default() };
        match value_union(&[saved.clone(), fresh.clone()]) {
            Some(ty) => SymbolTypes { field: Some(ty), ..SymbolTypes::default() },
            None => inferred,
        }
    }

    /// `MOV_RESUME_LOST_TYPE` for each held declaration of `file` (`None`
    /// for every one left) that the program no longer types: the run holds
    /// a value only the program's text could type. Raised after the walk,
    /// so never marked past.
    pub(crate) fn report_lost_types(&mut self, file: Option<Option<&str>>) {
        let Some(resume) = self.resume.as_mut() else { return };
        let (mine, rest): (Vec<Holding>, Vec<Holding>) = std::mem::take(&mut resume.holdings).into_iter().partition(|h| file.is_none_or(|f| h.file.as_deref() == f));
        resume.holdings = rest;
        for holding in mine.into_iter().filter(|h| h.reported) {
            let symbol = self.scopes.symbol(holding.id);
            let types = &symbol.types;
            let lost = match holding.saved {
                Saved::Unreadable => true,
                Saved::Live => types.pos.is_none() && types.field.is_none() && !types.is_record && !symbol.is_closure,
                Saved::Field(_) => false,
            };
            if lost {
                let diagnostic = Diagnostic::error(crate::codes::RESUME_LOST_TYPE, lost_type_message(&symbol.name, &holding.saved), symbol.span);
                if self.type_only == 0 {
                    self.diagnostics.push(diagnostic);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use movement_parser::catalog::types::CatalogSnapshot;
    use movement_parser::util::form::form_of_text;
    use serde_json::{Value as Json, json};

    use super::ResumeView;
    use crate::CheckOptions;
    use crate::answer::{Asked, check_answer_with};

    /// `crm`: `Company` records, writable, whose `Stage` is one of `b` and `c`.
    /// `chat`: Channels → Messages, announced.
    const CATALOG: &str = r#"{"adapters":{
      "crm":{"canFire":false,"constructionArgs":[],"schemas":{"":{"positions":{
        "Company":{"properties":{"Name":"text","Stage":{"kind":"enum","options":["b","c"]}},"edges":{}}},
        "collections":{"Companies":{"target":"Company"}},
        "writableRoots":{"Company":{"fields":{"Name":"text","Stage":{"kind":"enum","options":["b","c"]}},"requiredFields":[],"resultShape":{"externalId":"text"}}}}}},
      "chat":{"canFire":false,"constructionArgs":[],"schemas":{"":{"positions":{
        "Channel":{"properties":{"Name":"text"},
          "edges":{"Messages":{"target":"Message","listenable":true,"identity":"Id","delivery":"connection","carries":["Channels"],
            "capability":{"filter":"native","supportsLimit":false}}}},
        "Message":{"properties":{"Id":"text","Text":"text"},"edges":{}}},
        "collections":{"Channels":{"target":"Channel","capability":{"filter":"native","supportsLimit":false}}},
        "writableRoots":{}}}}
    },"credentials":{},"plugins":{},"files":FILES}"#;

    /// Two lines, so a test's own source starts on line 3.
    const HEAD: &str = "import { crm as crm_module, chat as chat_module } from adapters\nc = connect crm_module; chat = connect chat_module\n";

    fn answer_with(source: &str, files: &str, resume: Option<Json>) -> Json {
        let source = format!("{HEAD}{source}");
        let catalog = CatalogSnapshot::load(&CATALOG.replace("FILES", files)).unwrap();
        let program = movement_parser::stmt::parse_program(&form_of_text(&source), false).unwrap_or_else(|e| panic!("{source}: {e:?}"));
        let view: Option<ResumeView> = resume.map(|r| serde_json::from_value(r).expect("a resume view reads"));
        let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &crate::host::native::NativeZones };
        check_answer_with(&program, &catalog, options, Asked { bindings: true, resume: view.as_ref() }).to_json()
    }

    fn answer(source: &str, resume: Option<Json>) -> Json {
        answer_with(source, "{}", resume)
    }

    /// Each error as `(code, line, past)`.
    fn errors(answer: &Json) -> Vec<(String, usize, bool)> {
        answer["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|d| d.get("severity").is_none())
            .map(|d| {
                let past = match d.get("past") {
                    None => false,
                    Some(Json::Bool(true)) => true,
                    Some(other) => panic!("`past` is written only when true, not {other}"),
                };
                (d["code"].as_str().unwrap().to_string(), d["span"]["start"]["line"].as_u64().unwrap() as usize, past)
            })
            .collect()
    }

    fn on_line(answer: &Json, line: usize) -> Vec<bool> {
        errors(answer).into_iter().filter(|(_, l, _)| *l == line).map(|(_, _, past)| past).collect()
    }

    fn past(at: &[[usize; 2]]) -> Json {
        json!({ "past": at.iter().map(|at| json!({ "at": at })).collect::<Vec<_>>() })
    }

    #[test]
    fn an_error_in_a_past_statement_is_marked_past() {
        let found = answer("function m() {\n  x = nosuch\n  y = 1\n}\n", Some(past(&[[4, 3]])));
        assert_eq!(on_line(&found, 4), [true], "{found:#}");
    }

    #[test]
    fn an_error_after_the_past_statements_is_not_marked() {
        let found = answer("function m() {\n  x = nosuch\n  y = other\n}\n", Some(past(&[[4, 3]])));
        assert_eq!(on_line(&found, 4), [true], "{found:#}");
        assert_eq!(on_line(&found, 5), [false], "{found:#}");
    }

    #[test]
    fn an_error_in_a_live_closure_inside_a_past_statement_is_not_marked() {
        let source = "function m() {\n  f = (n: <number>) => {\n    return nosuch\n  }\n  return f(1)\n}\n";
        let unheld = answer(source, Some(past(&[[4, 3]])));
        assert_eq!(on_line(&unheld, 5), [true], "a closure nothing holds is past with its statement: {unheld:#}");
        let mut view = past(&[[4, 3]]);
        view["live"] = json!([{ "at": [4, 7] }]);
        let held = answer(source, Some(view));
        assert_eq!(on_line(&held, 5), [false], "{held:#}");
    }

    #[test]
    fn an_error_in_a_past_function_is_marked_past() {
        let source = "function helper(p: <nosuchtype>) {\n  x = nosuch\n}\nfunction m() {\n  y = other\n}\n";
        let found = answer(source, Some(past(&[[3, 1]])));
        assert!(!on_line(&found, 3).is_empty() && on_line(&found, 3).iter().all(|p| *p), "a past function's parameters are past: {found:#}");
        assert_eq!(on_line(&found, 4), [true], "{found:#}");
        assert_eq!(on_line(&found, 7), [false], "{found:#}");
    }

    #[test]
    fn a_past_listen_marks_only_its_block() {
        let source = "listen to chat-[:Channels]->-[i:Nosuch]-> fire Seen {\n  x = nosuch\n}\n";
        let found = answer(source, Some(past(&[[3, 1]])));
        assert!(!on_line(&found, 3).is_empty() && on_line(&found, 3).iter().all(|p| !*p), "the listen's head is never past: {found:#}");
        assert_eq!(on_line(&found, 4), [true], "{found:#}");
        let file_level = answer("x = nosuch\n", Some(past(&[[3, 1]])));
        assert_eq!(on_line(&file_level, 3), [false], "no other file level statement is past: {file_level:#}");
    }

    fn held(at: [usize; 2], name: &str, types: Json) -> Json {
        json!({ "at": at, "name": name, "types": types })
    }

    /// `stage`, on line 8, typed `b` or `c` by the program, handed to a
    /// parameter that takes those (a write's field value is not held to
    /// its field's type, so a parameter stands for the field).
    const PASS_STAGE: &str = "type S = <\"b\" | \"c\">\nfunction g(x: <S>) {\n  return x\n}\nfunction m(s: <S>) {\n  stage = s\n  g(stage)\n}\n";

    #[test]
    fn a_held_plain_binding_takes_its_saved_type() {
        assert_eq!(on_line(&answer(PASS_STAGE, None), 9), Vec::<bool>::new(), "stage is b or c, as the parameter takes");
        let mut view = past(&[[8, 3]]);
        view["held"] = json!([held([8, 3], "stage", json!([{ "field": { "kind": "enum", "options": ["a", "b"] } }]))]);
        let found = answer(PASS_STAGE, Some(view));
        let refused: Vec<_> = errors(&found).into_iter().filter(|(_, line, _)| *line == 9).collect();
        assert_eq!(refused, [(crate::codes::CALL_ARG_TYPE.to_string(), 9, false)], "the run holds one of a or b, and a is not one of the parameter's: {found:#}");
    }

    /// `name`, on line 7, handed to a parameter that takes text.
    const PASS_NAME: &str = "function g(x: <text>) {\n  return x\n}\nfunction m() {\n  name = 1\n  g(name)\n}\n";

    #[test]
    fn a_held_binding_declared_in_live_code_takes_both_types() {
        assert_eq!(on_line(&answer(PASS_NAME, None), 8).len(), 1, "a number is not text");
        let text = json!([held([7, 3], "name", json!([{ "field": "text" }]))]);
        let mut in_past = past(&[[7, 3]]);
        in_past["held"] = text.clone();
        let past_line = answer(PASS_NAME, Some(in_past));
        assert_eq!(on_line(&past_line, 8), Vec::<bool>::new(), "a past line: the saved text alone: {past_line:#}");
        let live = answer(PASS_NAME, Some(json!({ "held": text })));
        assert_eq!(on_line(&live, 8), [false], "the line runs again: text or a number: {live:#}");
        let binding = live["bindings"].as_array().unwrap().iter().find(|b| b["name"] == "name").unwrap().clone();
        let ty = crate::written_type::read_field(&binding["type"]).flatten().expect("a typed field");
        assert!(matches!(&ty, crate::types::Ty::Union(members) if members.len() == 2), "{ty:?}");
    }

    #[test]
    fn a_held_binding_saved_untyped_stays_untyped() {
        let mut view = past(&[[7, 3]]);
        view["held"] = json!([held([7, 3], "name", json!([{ "field": null }]))]);
        let found = answer(PASS_NAME, Some(view));
        assert_eq!(on_line(&found, 8), Vec::<bool>::new(), "{found:#}");
    }

    #[test]
    fn a_held_record_that_lost_its_type_refuses() {
        let source = "function m() {\n  r = nosuch\n  return r.Name\n}\n";
        let mut view = past(&[[4, 3]]);
        view["held"] = json!([held([4, 3], "r", json!([{ "live": true }]))]);
        let found = answer(source, Some(view.clone()));
        let lost: Vec<_> = errors(&found).into_iter().filter(|(code, _, _)| code == crate::codes::RESUME_LOST_TYPE).collect();
        assert_eq!(lost, [(crate::codes::RESUME_LOST_TYPE.to_string(), 4, false)], "{found:#}");
        let message = found["diagnostics"].as_array().unwrap().iter().find(|d| d["code"] == crate::codes::RESUME_LOST_TYPE).unwrap()["message"].clone();
        assert!(message.as_str().unwrap().contains("the run still holds `r`, and the line that made it no longer checks"), "{message}");
        let typed = answer("function m() {\n  r = c-[:Companies]->\n  return r.Name\n}\n", Some(view));
        assert!(errors(&typed).is_empty(), "a record still typed: {typed:#}");
    }

    #[test]
    fn a_library_error_in_past_code_is_marked_past() {
        let files = r#"{"lib/a":{"source":"export function helper() {\n  x = nosuch\n}\nexport function other() {\n  y = elsewhere\n}"}}"#;
        let source = "import { helper, other } from \"lib/a\"\nfunction m() {\n  helper()\n  other()\n}\n";
        let found = answer_with(source, files, Some(json!({ "past": [{ "file": "lib/a", "at": [1, 1] }, { "at": [1, 1] }] })));
        let library: Vec<(String, bool)> = found["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|d| d["file"] == "lib/a")
            .map(|d| (d["message"].as_str().unwrap().to_string(), d.get("past") == Some(&json!(true))))
            .collect();
        assert_eq!(library.len(), 2, "{found:#}");
        assert!(library.iter().any(|(m, past)| m.starts_with("\"lib/a\" line 2:") && *past), "{library:#?}");
        assert!(library.iter().any(|(m, past)| m.starts_with("\"lib/a\" line 5:") && !*past), "{library:#?}");
    }

    /// Every example program answers the same with no resume view and with
    /// an empty one, and no diagnostic says `past`.
    #[test]
    fn no_resume_view_changes_nothing() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
        let mut programs = Vec::new();
        let mut dirs = vec![root];
        while let Some(dir) = dirs.pop() {
            for entry in std::fs::read_dir(&dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    dirs.push(path);
                } else if path.extension().is_some_and(|e| e == "mvt") {
                    programs.push(path);
                }
            }
        }
        assert!(!programs.is_empty(), "no example programs found");
        let catalog = CatalogSnapshot::load(r#"{"adapters":{},"credentials":{},"plugins":{}}"#).unwrap();
        let empty = ResumeView::default();
        for path in programs {
            let source = std::fs::read_to_string(&path).unwrap();
            let program = movement_parser::stmt::parse_program(&form_of_text(&source), false).unwrap_or_else(|e| panic!("{}: {e:?}", path.display()));
            let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &crate::host::native::NativeZones };
            let without = check_answer_with(&program, &catalog, options, Asked::default()).to_json().to_string();
            let with = check_answer_with(&program, &catalog, options, Asked { resume: Some(&empty), ..Asked::default() }).to_json().to_string();
            assert_eq!(without, with, "{}", path.display());
            assert!(!without.contains("\"past\""), "{}", path.display());
        }
    }
}
