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
//! - a statement can be past only inside a function's body, a closure's
//!   body or a `listen`'s block; at the top of a file (a walk's block or an
//!   `if` there included) only a function declaration can be;
//! - of a `listen`, only its block's statements can be past, never its head
//!   or its parameter;
//! - what the check reports after its walk is never marked.

use movement_parser::ast::{MovementDeclaration, Span, Statement};
use serde::{Deserialize, Serialize};
use serde_json::{Value as Json, json};

use crate::checker::Checker;
use crate::diagnostic::Diagnostic;
use crate::scope::SymbolId;
use crate::types::field::{Ty, spell_type, value_union};
use crate::types::scope_env::SymbolTypes;
use crate::written_type::{Place, declared_place, read_field};

/// `resume`: `{ held?, past?, live? }`.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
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
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct TextPlace {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    pub at: [usize; 2],
}

/// `{ file?, at, name, types }`: a declaration whose value the run holds,
/// keyed as the answer's `bindings` are, with every written type it was
/// saved with (`{"field": …}` or `{"live": true}`).
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct HeldDeclaration {
    #[serde(default, skip_serializing_if = "Option::is_none")]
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
    /// Typed again from the program.
    Live,
    /// Saved types no one type covers: a plain value and one the program
    /// types (two frames holding the declaration, written differently), or
    /// plain types no union joins.
    Disagreeing,
    /// A saved type that does not read, or none at all.
    Unreadable,
}

impl Saved {
    fn of(types: &[Json]) -> Saved {
        let (mut fields, mut untyped, mut live) = (Vec::new(), false, false);
        for written in types {
            match read_field(written) {
                Some(Some(ty)) => fields.push(ty),
                Some(None) => untyped = true,
                None if written == &json!({ "live": true }) => live = true,
                None => return Saved::Unreadable,
            }
        }
        let plain = untyped || !fields.is_empty();
        match (plain, live) {
            (false, false) => Saved::Unreadable,
            (false, true) => Saved::Live,
            (true, true) => Saved::Disagreeing,
            (true, false) if untyped => Saved::Field(None),
            (true, false) => value_union(&fields).map_or(Saved::Disagreeing, |ty| Saved::Field(Some(ty))),
        }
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
    /// A plain value whose line, able to run again, now gives a type its
    /// saved one cannot be joined with.
    changed: bool,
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
            held: view.held.iter().map(|h| ((h.file.clone(), h.at, h.name.clone()), Saved::of(&h.types))).collect(),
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
fn lost_type_message(name: &str, saved: &Saved, changed: bool) -> String {
    match saved {
        Saved::Unreadable => format!("the run still holds `{name}`, and the type it was saved with does not read"),
        Saved::Disagreeing => format!("the run still holds `{name}`, saved under types that no one type covers"),
        Saved::Field(ty) if changed => {
            let ty = ty.as_ref().map_or_else(|| "an untyped value".to_string(), spell_type);
            format!("the run still holds `{name}` as {ty}, and the line that made it now makes a different kind of value")
        }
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

    /// `statement`, one of a statement list's, checked inside its frame. A
    /// statement can be past only inside a function's body, a closure's or
    /// a `listen`'s block (each walks in a return collector that is not a
    /// walk's block); at the very top of a file only a function
    /// declaration can be.
    pub(crate) fn check_statement_framed(&mut self, statement: &Statement, scope: crate::scope::ScopeId) {
        let in_body = self.return_stack.iter().any(|collector| !collector.block);
        let at_file = self.return_stack.is_empty();
        let may_be_past = in_body || (at_file && matches!(statement, Statement::Movement(m) if !m.listen_handler));
        let span = statement.span();
        self.in_frame(
            span,
            |resume, file| if may_be_past && resume.listed(&resume.past, file, span) { FrameKind::Past } else { FrameKind::Plain },
            |this| this.check_statement(statement, scope),
        );
    }

    /// The block `listen` declares, walked inside its frame: past when the
    /// listen's start is. The frame spans the block's statements alone (the
    /// parser spans the block as the whole listen), so nothing located in
    /// the head or the parameter is ever inside it.
    pub(crate) fn in_listen_block<T>(&mut self, listen: &MovementDeclaration, f: impl FnOnce(&mut Self) -> T) -> T {
        let (Some(first), Some(last)) = (listen.body.first(), listen.body.last()) else { return f(self) };
        let block = Span { start: first.span().start, end: last.span().end };
        let at = listen.span;
        self.in_frame(block, |resume, file| if resume.listed(&resume.past, file, at) { FrameKind::Past } else { FrameKind::Plain }, f)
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
            resume.holdings.push(Holding { id, saved, in_past, file, reported, changed: false });
        }
    }

    /// The types `inferred` set on `id`, as a held declaration takes them:
    /// a plain value's saved type, joined by `inferred` where its line can
    /// run again. Where the two cannot be joined (`inferred` is not a plain
    /// value's, or no union holds both), the declaration is noted changed
    /// and refused after the walk: later code checked against `inferred`
    /// alone would not hold for what the run holds.
    pub(crate) fn held_types(&mut self, id: SymbolId, inferred: SymbolTypes) -> SymbolTypes {
        let Some(holding) = self.resume.as_mut().and_then(|r| r.holdings.iter_mut().rev().find(|h| h.id == id)) else { return inferred };
        let Saved::Field(saved) = &holding.saved else { return inferred };
        if holding.in_past {
            return SymbolTypes { field: saved.clone(), ..SymbolTypes::default() };
        }
        let plain = inferred.pos.is_none()
            && !inferred.is_record
            && inferred.many_valued.is_none()
            && inferred.may_hold.is_none()
            && inferred.plural.is_none()
            && inferred.arm_returns.is_none()
            && inferred.arms_each_return.is_none();
        if !plain {
            holding.changed = true;
            return inferred;
        }
        // An untyped side takes the typed one: untyped is never refused, so
        // leaving the whole untyped would check the values the line makes
        // now less than the whole text check does.
        let (saved, fresh) = match (saved, &inferred.field) {
            (Some(saved), Some(fresh)) => (saved, fresh),
            (Some(only), None) | (None, Some(only)) => return SymbolTypes { field: Some(only.clone()), ..SymbolTypes::default() },
            (None, None) => return SymbolTypes::default(),
        };
        match value_union(&[saved.clone(), fresh.clone()]) {
            Some(ty) => SymbolTypes { field: Some(ty), ..SymbolTypes::default() },
            None => {
                holding.changed = true;
                inferred
            }
        }
    }

    /// `MOV_RESUME_LOST_TYPE` for each held declaration of `file` (`None`
    /// for every one left) that cannot be typed for what the run holds: its
    /// line no longer types a value only the text could type, it now makes
    /// a value its saved type cannot be joined with, or its saved types do
    /// not read or do not agree. Raised after the walk, so never marked
    /// past.
    pub(crate) fn report_lost_types(&mut self, file: Option<Option<&str>>) {
        let Some(resume) = self.resume.as_mut() else { return };
        let (mine, rest): (Vec<Holding>, Vec<Holding>) = std::mem::take(&mut resume.holdings).into_iter().partition(|h| file.is_none_or(|f| h.file.as_deref() == f));
        resume.holdings = rest;
        for holding in mine.into_iter().filter(|h| h.reported) {
            let symbol = self.scopes.symbol(holding.id);
            let types = &symbol.types;
            let lost = match holding.saved {
                Saved::Unreadable | Saved::Disagreeing => true,
                Saved::Live => types.pos.is_none() && types.field.is_none() && !types.is_record && !symbol.is_closure,
                Saved::Field(_) => holding.changed,
            };
            if lost {
                let diagnostic = Diagnostic::error(crate::codes::RESUME_LOST_TYPE, lost_type_message(&symbol.name, &holding.saved, holding.changed), symbol.span);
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

        // A diagnostic located in the head, raised while the block is
        // walked, is still not past: the block's frame covers its
        // statements alone, not the order its errors happen to come in.
        let catalog = CatalogSnapshot::load(&CATALOG.replace("FILES", "{}")).unwrap();
        let program = movement_parser::stmt::parse_program(&form_of_text(&format!("{HEAD}{source}")), false).unwrap();
        let listen = program
            .statements
            .iter()
            .find_map(|s| match s {
                movement_parser::ast::Statement::Movement(m) if m.listen_handler => Some(m),
                _ => None,
            })
            .expect("a listen's block");
        let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &crate::host::native::NativeZones };
        let mut checker = crate::checker::Checker::new(&catalog, &options, false);
        let view: ResumeView = serde_json::from_value(past(&[[3, 1]])).unwrap();
        checker.resume = Some(Box::new(super::Resume::of(&view)));
        let head = movement_parser::ast::Span { start: listen.span.start, end: listen.span.start };
        let block = listen.body[0].span();
        let raised = |span| crate::diagnostic::Diagnostic::error("MOV_TEST", "raised", span);
        let marks = checker.in_listen_block(listen, |this| (this.marked(raised(head)).past, this.marked(raised(block)).past));
        assert_eq!(marks, (false, true), "the head is not past, the block is");
    }

    /// A file level walk's block is at the top of the file: no statement in
    /// it is past, whatever the view lists; inside a function it is.
    #[test]
    fn a_statement_in_a_file_level_walk_block_is_never_past() {
        let file_level = answer("c-[co:Companies]-> {\n  x = nosuch\n}\n", Some(past(&[[4, 3]])));
        assert_eq!(on_line(&file_level, 4), [false], "{file_level:#}");
        let in_body = answer("function m() {\n  c-[co:Companies]-> {\n    x = nosuch\n  }\n}\n", Some(past(&[[5, 5]])));
        assert_eq!(on_line(&in_body, 5), [true], "{in_body:#}");
    }

    /// Each `MOV_RESUME_LOST_TYPE` as `(line, past, message)`.
    fn lost(answer: &Json) -> Vec<(usize, bool, String)> {
        answer["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|d| d["code"] == crate::codes::RESUME_LOST_TYPE)
            .map(|d| (d["span"]["start"]["line"].as_u64().unwrap() as usize, d.get("past") == Some(&json!(true)), d["message"].as_str().unwrap().to_string()))
            .collect()
    }

    /// The written form of a record value with no position named.
    fn record_field() -> Json {
        json!({ "field": crate::types::Ty::Record(None).to_schema() })
    }

    #[test]
    fn a_held_plain_value_whose_line_now_makes_a_record_refuses() {
        let source = "function m() {\n  r = only(c-[:Companies]->)\n  return r\n}\n";
        assert!(errors(&answer(source, None)).is_empty());
        let found = answer(source, Some(json!({ "held": [held([4, 3], "r", json!([{ "field": "text" }]))] })));
        let refused = lost(&found);
        assert_eq!(refused.iter().map(|(line, past, _)| (*line, *past)).collect::<Vec<_>>(), [(4, false)], "{found:#}");
        assert!(refused[0].2.contains("the run still holds `r` as text, and the line that made it now makes a different kind of value"), "{}", refused[0].2);
    }

    #[test]
    fn saved_types_that_cannot_be_joined_refuse() {
        let source = "function m() {\n  name = 1\n  return name\n}\n";
        assert!(errors(&answer(source, None)).is_empty());
        // The saved types cannot be joined with each other.
        let saved = answer(source, Some(json!({ "held": [held([4, 3], "name", json!([{ "field": "text" }, record_field()]))] })));
        assert_eq!(lost(&saved).iter().map(|(line, past, _)| (*line, *past)).collect::<Vec<_>>(), [(4, false)], "{saved:#}");
        // The saved type cannot be joined with the one the line now gives.
        let fresh = answer(source, Some(json!({ "held": [held([4, 3], "name", json!([record_field()]))] })));
        assert_eq!(lost(&fresh).iter().map(|(line, past, _)| (*line, *past)).collect::<Vec<_>>(), [(4, false)], "{fresh:#}");
    }

    #[test]
    fn a_declaration_saved_both_plain_and_live_refuses() {
        let source = "function m() {\n  name = \"a\"\n  return name\n}\n";
        let both = json!([held([4, 3], "name", json!([{ "field": "text" }, { "live": true }]))]);
        let live = answer(source, Some(json!({ "held": both.clone() })));
        assert_eq!(lost(&live).iter().map(|(line, past, _)| (*line, *past)).collect::<Vec<_>>(), [(4, false)], "its line runs again: {live:#}");
        let mut view = past(&[[4, 3]]);
        view["held"] = both;
        let in_past = answer(source, Some(view));
        assert_eq!(lost(&in_past).iter().map(|(line, past, _)| (*line, *past)).collect::<Vec<_>>(), [(4, false)], "its line is past: {in_past:#}");
    }

    #[test]
    fn a_held_declaration_saved_with_no_types_refuses() {
        let source = "function m() {\n  name = \"a\"\n  return name\n}\n";
        let found = answer(source, Some(json!({ "held": [held([4, 3], "name", json!([]))] })));
        assert_eq!(lost(&found).iter().map(|(line, past, _)| (*line, *past)).collect::<Vec<_>>(), [(4, false)], "{found:#}");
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

    /// Its line runs again and now types a number: the values it makes then
    /// are checked as the whole text check would check them.
    #[test]
    fn a_held_binding_saved_untyped_whose_line_runs_again_takes_the_line_s_type() {
        let found = answer(PASS_NAME, Some(json!({ "held": [held([7, 3], "name", json!([{ "field": null }]))] })));
        assert_eq!(on_line(&found, 8), [false], "{found:#}");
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

    /// `Decide`, as the run's own text declares it, takes `a` or `b`; the
    /// record's `Stage` is now `b` or `c`. A fire runs the project's current
    /// `Decide`, which the engine judges the values against, so at a resume
    /// the old declaration judges neither the argument types nor their
    /// number; that the function is there still checks.
    const FIRE_STAGE: &str = "type S = <\"a\" | \"b\">\nfunction Decide(x: <S>) {\n  return x\n}\nfunction m() {\n  r = c-[:Companies]->\n  fire Decide(r.Stage)\n  fire Decide(r.Stage, 1)\n  fire Nosuch(1)\n}\n";

    #[test]
    fn a_fire_s_arguments_are_not_held_to_the_old_declaration_at_a_resume() {
        let codes_on = |found: &Json, line: usize| errors(found).into_iter().filter(|(_, l, _)| *l == line).map(|(code, _, _)| code).collect::<Vec<_>>();
        let ordinary = answer(FIRE_STAGE, None);
        assert_eq!(codes_on(&ordinary, 9), [crate::codes::CALL_ARG_TYPE], "{ordinary:#}");
        assert!(codes_on(&ordinary, 10).contains(&crate::codes::CALL_ARITY.to_string()), "{ordinary:#}");
        let resumed = answer(FIRE_STAGE, Some(past(&[[8, 3]])));
        assert_eq!(codes_on(&resumed, 9), Vec::<String>::new(), "{resumed:#}");
        assert_eq!(codes_on(&resumed, 10), Vec::<String>::new(), "{resumed:#}");
        assert_eq!(codes_on(&resumed, 11), codes_on(&ordinary, 11), "a fire of nothing is refused all the same: {resumed:#}");
        assert!(!codes_on(&resumed, 11).is_empty(), "{resumed:#}");
    }

    /// The arguments' types and count are skipped at a resume, but each
    /// argument is still an expression the text writes: a name nothing
    /// declares is an error either way.
    #[test]
    fn a_fire_s_argument_naming_nothing_is_refused_at_a_resume_too() {
        let source = "type S = <\"a\" | \"b\">\nfunction Decide(x: <S>) {\n  return x\n}\nfunction m() {\n  fire Decide(nosuch)\n}\n";
        let ordinary = answer(source, None);
        let resumed = answer(source, Some(past(&[])));
        let unknown = |found: &Json| errors(found).into_iter().filter(|(_, line, _)| *line == 8).collect::<Vec<_>>();
        assert!(!unknown(&ordinary).is_empty(), "{ordinary:#}");
        assert_eq!(unknown(&resumed), unknown(&ordinary), "{resumed:#}");
    }

    /// Every example program, and a few that check clean against this
    /// module's catalog (so the walk reaches past `connect`), answers
    /// through the JSON entry with no `resume` exactly as `check_answer`
    /// (the entry from before resumes) does, and no diagnostic says `past`.
    /// An empty view gives the same answer too, except that a fire's
    /// argument types and count are not checked wherever a view is present
    /// (`an_empty_view_still_skips_a_misfitting_fire`).
    /// The skip of a fire's argument types and count follows the view being
    /// there, not the view naming any past statement.
    #[test]
    fn an_empty_view_still_skips_a_misfitting_fire() {
        let ordinary = answer(FIRE_STAGE, None);
        let empty = answer(FIRE_STAGE, Some(json!({})));
        let on_line = |found: &Json, line: usize| errors(found).into_iter().filter(|(_, l, _)| *l == line).count();
        assert!(on_line(&ordinary, 9) > 0 && on_line(&ordinary, 10) > 0, "{ordinary:#}");
        assert_eq!((on_line(&empty, 9), on_line(&empty, 10)), (0, 0), "{empty:#}");
    }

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
        let no_catalog = r#"{"adapters":{},"credentials":{},"plugins":{}}"#.to_string();
        let mut cases: Vec<(String, String, String)> =
            programs.iter().map(|path| (path.display().to_string(), std::fs::read_to_string(path).unwrap(), no_catalog.clone())).collect();
        let clean = [
            "function m() {\n  r = c-[:Companies]->\n  return r.Name\n}\n",
            "function g(x: <text>) {\n  return x\n}\nfunction m() {\n  name = \"a\"\n  return g(name)\n}\n",
            "function m() {\n  f = (n: <number>) => {\n    return n\n  }\n  return f(1)\n}\n",
        ];
        for source in clean {
            let found = answer(source, None);
            assert!(errors(&found).is_empty(), "{source} checks clean: {found:#}");
            cases.push((source.to_string(), format!("{HEAD}{source}"), CATALOG.replace("FILES", "{}")));
        }
        let empty = ResumeView::default();
        for (name, source, catalog_json) in cases {
            let catalog = CatalogSnapshot::load(&catalog_json).unwrap();
            let program = movement_parser::stmt::parse_program(&form_of_text(&source), false).unwrap_or_else(|e| panic!("{name}: {e:?}"));
            let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &crate::host::native::NativeZones };
            let before = crate::answer::check_answer(&program, &catalog, options).to_json();
            let without = crate::check_answer_json(&source, &catalog_json, options, Asked::default());
            assert_eq!(without, before, "{name}: no `resume` answers as before");
            let with_empty = check_answer_with(&program, &catalog, options, Asked { resume: Some(&empty), ..Asked::default() }).to_json();
            assert_eq!(with_empty["diagnostics"], before["diagnostics"], "{name}: an empty view gives the same diagnostics");
            assert_eq!(with_empty, before, "{name}: an empty view answers as before");
            assert!(!before.to_string().contains("\"past\""), "{name}");
        }
    }
}
