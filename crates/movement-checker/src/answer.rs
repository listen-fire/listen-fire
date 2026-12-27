//! The check as data for the engine: the TypeScript's `checkAnswer`
//! (packages/movement-engine/services/movement_engine/program_check.ts).
//! Besides its diagnostics, the check settles facts on nodes that the engine
//! reads when it runs them, and the TypeScript records them by mutating its
//! AST:
//!
//! - on a write's spread, the fields it writes (`spreadFields`);
//! - on a graph's spread of a record, what it copies (`copy`, a copy plan);
//! - on a graph entry whose value is a record, that the entry is an edge
//!   holding it (`reference`);
//! - on a linked write's target off a record a hop's WHERE chose, the type
//!   the write creates (`writtenType`): the record carries only its own
//!   type, so the run cannot learn which member the check typed it as;
//! - where a record enters the run, the edges the program awaits off
//!   records of its type (`opensWaits`, crate::families::wait_entries);
//! - on the parameter of a function a listen fires, the edges the program
//!   awaits off each record type the listen's arrivals carry
//!   (`carriedAwaits`): the host's to read, as it keeps a delivery, and
//!   never the engine's;
//! - on a plain `await` of an edge that can also be listed, that it reads
//!   the listing first (`listsFirst`);
//! - on a write field naming a node as the shape of what lands on an edge
//!   off the written record, the node's fields (`nodeSchema`);
//! - on an `if` condition, the keys each `IS` test's type resolved to
//!   (`isKeys`): a type written as a walk is typed through selections only
//!   the check has;
//! - on a node's field and a type argument (`members(<T>)`), the type the
//!   written type resolved to (`resolvedType`), for the same reason.
//!
//! The engine re-parses the source, so these cross as STAMPS keyed by the
//! node's place in the program's JSON (a JSON Pointer; through a nested
//! call's read, `<slot>/nested/<start>-<end>/value`). This checker never
//! mutates its AST: it records each fact by the node's span, with the
//! nested calls it was checked inside, and places it in the tree after the
//! walk. With the stamps goes the import link: each imported name's
//! declaration as a path into its library, and each library's source.

use serde_json::{Value as Json, json};

use movement_parser::ast::{Program, Span, Statement};
use movement_parser::catalog::types::CatalogSnapshot;
use movement_parser::tree::At;

use crate::checker::Checker;
use crate::families::imports::{LinkedExport, ProgramLink};
use crate::{CheckOptions, Diagnostic};

/// A fact the check settles on one node.
#[derive(Debug, Clone, PartialEq)]
pub enum StampKind {
    SpreadFields(Vec<String>),
    /// A copy plan: `{fields, edges: {name: plan}}`.
    Copy(Json),
    Reference,
    /// The type a linked write creates, as the check resolved it.
    WrittenType(String),
    /// The edges awaited off the record that enters the run here.
    OpensWaits(Vec<String>),
    /// On a fired function's parameter: the edges awaited off each record
    /// type its trigger's arrival carries, by that type.
    CarriedAwaits(std::collections::BTreeMap<String, Vec<String>>),
    /// A plain `await` whose edge can be listed: the first match already
    /// there is taken before any arrival.
    ListsFirst,
    /// A write field naming a node as the shape of what lands on an edge
    /// (`answerShapeFrom`): the node's fields, `{fields: {name: type}}`,
    /// sent as the field's value.
    NodeSchema(Json),
    /// On an `if` condition: each `IS` test's type, as written in place,
    /// with the keys it resolved to. The run has no selections, so it
    /// cannot walk a type itself.
    IsKeys(Vec<(movement_parser::lowering::condition::IsType, Vec<String>)>),
    /// On a node's field or a type argument: the type the check resolved
    /// the type written there to (none: it typed it as nothing), with the
    /// members of each record it holds. The run reads it rather than
    /// resolving the text again: it has no selections, and no rule of its
    /// own for an alias.
    ResolvedType(Option<movement_parser::catalog::types::SchemaFieldType>, HeldRecords),
}

/// Each record a resolved type holds, and each record those hold in turn,
/// by the name the holding system's schema knows it by: a type's members,
/// and the types a union may be. A record's type names its record by that
/// name alone, so the run, which has no catalog of the system, reads the
/// members here to hold an extracted value to them.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct HeldRecords {
    pub positions: std::collections::BTreeMap<String, std::collections::BTreeMap<String, movement_parser::catalog::types::SchemaFieldType>>,
    pub unions: std::collections::BTreeMap<String, Vec<String>>,
}

impl HeldRecords {
    /// The records `type_` holds, as `schema` describes them, and each
    /// those hold in turn.
    pub fn of(type_: &movement_parser::catalog::types::SchemaFieldType, schema: &movement_parser::catalog::types::InstanceSchema) -> HeldRecords {
        let mut held = HeldRecords::default();
        held.hold(type_, schema);
        held
    }

    pub fn is_empty(&self) -> bool {
        self.positions.is_empty() && self.unions.is_empty()
    }

    /// The first record `type_`, or a member of a record held here, names
    /// that is not held here: a stamp that cannot say what the record is.
    pub fn first_unheld(&self, type_: &movement_parser::catalog::types::SchemaFieldType) -> Option<String> {
        use movement_parser::catalog::types::PositionRef;
        let members = self.positions.values().flat_map(|members| members.values());
        std::iter::once(type_).chain(members).flat_map(records_named).find_map(|named| match named {
            PositionRef::Position { position } if !self.positions.contains_key(position) => Some(position.clone()),
            PositionRef::Union { union } if !self.unions.get(union).is_some_and(|of| of.iter().all(|member| self.positions.contains_key(member))) => Some(union.clone()),
            PositionRef::Position { .. } | PositionRef::Union { .. } | PositionRef::Meta {} => None,
        })
    }

    fn hold(&mut self, type_: &movement_parser::catalog::types::SchemaFieldType, schema: &movement_parser::catalog::types::InstanceSchema) {
        use movement_parser::catalog::types::PositionRef;
        for named in records_named(type_) {
            match named {
                PositionRef::Position { position } => self.hold_position(position, schema),
                PositionRef::Union { union } if !self.unions.contains_key(union) => {
                    let members = schema.unions.as_ref().and_then(|unions| unions.get(union)).cloned().unwrap_or_default();
                    self.unions.insert(union.clone(), members.clone());
                    members.iter().for_each(|member| self.hold_position(member, schema));
                }
                PositionRef::Union { .. } | PositionRef::Meta {} => {}
            }
        }
    }

    fn hold_position(&mut self, name: &str, schema: &movement_parser::catalog::types::InstanceSchema) {
        if self.positions.contains_key(name) {
            return;
        }
        let Some(position) = schema.positions.get(name) else { return };
        self.positions.insert(name.to_string(), position.properties.iter().map(|(member, type_)| (member.clone(), type_.clone())).collect());
        position.properties.values().for_each(|member| self.hold(member, schema));
    }
}

/// Each record `type_` names where it holds one, not looking inside them.
fn records_named(type_: &movement_parser::catalog::types::SchemaFieldType) -> Vec<&movement_parser::catalog::types::PositionRef> {
    use movement_parser::catalog::types::{Composite, FieldType};
    fn each<'t>(type_: &'t movement_parser::catalog::types::SchemaFieldType, into: &mut Vec<&'t movement_parser::catalog::types::PositionRef>) {
        let FieldType::Composite(composite) = type_ else { return };
        match composite {
            Composite::List { of, .. } | Composite::MaybeAbsent { of } | Composite::Branded { of, .. } => each(of, into),
            Composite::Dict { of, shape } => {
                each(of, into);
                shape.iter().flat_map(|shape| shape.values()).flatten().for_each(|member| each(member, into));
            }
            Composite::Tuple { of, rest } => {
                of.iter().flatten().for_each(|slot| each(slot, into));
                rest.iter().filter_map(|rest| rest.of.as_deref()).for_each(|rest| each(rest, into));
            }
            Composite::Union { of } => of.iter().for_each(|member| each(member, into)),
            Composite::Record { position: Some(named) } => into.push(named),
            Composite::Record { position: None } | Composite::Enum { .. } | Composite::Owned { .. } => {}
        }
    }
    let mut into = Vec::new();
    each(type_, &mut into);
    into
}

impl StampKind {
    fn same_kind(&self, other: &StampKind) -> bool {
        std::mem::discriminant(self) == std::mem::discriminant(other)
    }
}

/// Where a stamp is recorded: the file (none for the program checked), the
/// nested calls it was checked inside (each the slot's span and the call's
/// extent in its text, outermost first), and the node's span.
#[derive(Debug, Clone, PartialEq)]
pub struct StampSite {
    file: Option<String>,
    nested: Vec<(Span, At)>,
    span: Span,
}

impl StampSite {
    /// The node at `span` in the program checked, outside any nested call.
    pub(crate) fn in_program(span: Span) -> StampSite {
        StampSite { file: None, nested: Vec::new(), span }
    }

    /// The node at `span` in the library at `path`, outside any nested call.
    pub(crate) fn in_library(path: &str, span: Span) -> StampSite {
        StampSite { file: Some(path.to_string()), nested: Vec::new(), span }
    }
}

/// One stamp as recorded.
#[derive(Debug, Clone)]
struct Recorded {
    site: StampSite,
    kind: StampKind,
}

/// What a walk of a movement's body replaced: the file a stamp was in
/// (none: no such walk) and the nested calls.
type Outer = (Option<Option<String>>, Vec<(Span, At)>);

/// The stamps the walk records, and the nested calls it is inside now.
#[derive(Default)]
pub struct Stamps {
    nested: Vec<(Span, At)>,
    recorded: Vec<Recorded>,
    /// The file each movement is declared in (none: the program checked).
    declared_in: std::collections::HashMap<crate::scope::SymbolId, Option<String>>,
    /// A movement's body walked from elsewhere (to learn what a call to it
    /// returns) is still its declaration's: the state each such walk
    /// replaced, innermost last.
    walking: Vec<Outer>,
    /// Inside such a walk, the file it is in (none: the program checked).
    file: Option<Option<String>>,
}

impl Checker<'_> {
    /// Records `kind` on the node at `span`. A node stamped again keeps the
    /// later fact, as the TypeScript's mutation does.
    pub fn stamp(&mut self, span: Span, kind: StampKind) {
        let site = self.stamp_site(span);
        self.stamp_at(site, kind);
    }

    /// Where a stamp on the node at `span` would be recorded now, for a fact
    /// settled only after the walk.
    pub fn stamp_site(&self, span: Span) -> StampSite {
        StampSite { file: self.current_file(), nested: self.stamps.nested.clone(), span }
    }

    /// The file the text checked now is in (none: the program checked): a
    /// movement's body walked from elsewhere is its declaration's.
    pub(crate) fn current_file(&self) -> Option<String> {
        match &self.stamps.file {
            Some(file) => file.clone(),
            None => self.imports.current_path().map(str::to_string),
        }
    }

    /// The type the check resolved the type written at `span` in `file`
    /// (none: the program checked) to: the `resolvedType` stamp a run
    /// reads. None where the check stamped none there.
    pub(crate) fn resolved_type(&self, file: Option<&str>, span: Span) -> Option<Option<&movement_parser::catalog::types::SchemaFieldType>> {
        self.stamps.recorded.iter().find_map(|recorded| match &recorded.kind {
            StampKind::ResolvedType(resolved, _) if recorded.site == StampSite { file: file.map(str::to_string), nested: Vec::new(), span } => Some(resolved.as_ref()),
            _ => None,
        })
    }

    /// `stamp`, at a site recorded earlier.
    pub fn stamp_at(&mut self, site: StampSite, kind: StampKind) {
        let recorded = &mut self.stamps.recorded;
        if let Some(earlier) = recorded.iter_mut().find(|r| r.site == site && r.kind.same_kind(&kind)) {
            earlier.kind = kind;
            return;
        }
        recorded.push(Recorded { site, kind });
    }

    /// Records that the `IS` test of `tested` in the condition at `span`
    /// resolved to `keys`, beside the condition's other tests.
    pub(crate) fn stamp_is_keys(&mut self, span: Span, tested: &movement_parser::lowering::condition::IsType, keys: Vec<String>) {
        let site = self.stamp_site(span);
        let earlier = self.stamps.recorded.iter_mut().find_map(|r| match &mut r.kind {
            StampKind::IsKeys(entries) if r.site == site => Some(entries),
            _ => None,
        });
        let Some(entries) = earlier else { return self.stamp_at(site, StampKind::IsKeys(vec![(tested.clone(), keys)])) };
        match entries.iter_mut().find(|(written, _)| written == tested) {
            Some(entry) => entry.1 = keys,
            None => entries.push((tested.clone(), keys)),
        }
    }

    /// Checking the call at `at` in the slot at `slot`: a stamp recorded
    /// until `leave_nested_call` is in its read.
    pub fn enter_nested_call(&mut self, slot: Span, at: At) {
        self.stamps.nested.push((slot, at));
    }

    pub fn leave_nested_call(&mut self) {
        self.stamps.nested.pop();
    }

    /// Movement `id` is declared in the file being checked now.
    pub fn note_declared_file(&mut self, id: crate::scope::SymbolId) {
        let file = self.imports.current_path().map(str::to_string);
        self.stamps.declared_in.entry(id).or_insert(file);
    }

    /// The file movement `id` is declared in (`Some(None)`: the program
    /// checked); `None` for a movement never registered.
    pub(crate) fn declared_file(&self, id: crate::scope::SymbolId) -> Option<Option<String>> {
        self.stamps.declared_in.get(&id).cloned()
    }

    /// Walking movement `id`'s body: a stamp is in the file it is declared
    /// in, outside any nested call of the walk that reached it.
    pub fn enter_declared_file(&mut self, id: crate::scope::SymbolId) {
        let file = self.stamps.declared_in.get(&id).cloned().unwrap_or(None);
        let outer_nested = std::mem::take(&mut self.stamps.nested);
        let outer_file = self.stamps.file.replace(file);
        self.stamps.walking.push((outer_file, outer_nested));
    }

    pub fn leave_declared_file(&mut self) {
        if let Some((file, nested)) = self.stamps.walking.pop() {
            self.stamps.file = file;
            self.stamps.nested = nested;
        }
    }
}

/// What a check answer carries besides what it always does, each off
/// unless asked for.
#[derive(Clone, Copy, Default)]
pub struct Asked<'r> {
    /// Each name declared, with its written type (crate::written_type).
    pub bindings: bool,
    /// The check of a resumed run: what it knows (crate::resume_view).
    /// Each diagnostic raised in past code says `past`.
    pub resume: Option<&'r crate::resume_view::ResumeView>,
    /// Each top level function, with what it may do (crate::functions).
    /// Turns the story's recorder on for the check.
    pub functions: bool,
}

/// `checkAnswer`: `{diagnostics, stamps, link?, listens?, walks?, bindings?, functions?}` for `program`, as the
/// TypeScript's check answers the engine. A stamp whose node is not where
/// the walk recorded it is left out, and named in `unplaced` for a test to
/// find (never sent).
pub fn check_answer(program: &Program, catalog: &CatalogSnapshot, options: CheckOptions) -> Answer {
    check_answer_with(program, catalog, options, Asked::default())
}

/// `check_answer`, with what `asked` asks for (`bindings?`, `resume?`, `functions?`).
pub fn check_answer_with(program: &Program, catalog: &CatalogSnapshot, options: CheckOptions, asked: Asked<'_>) -> Answer {
    Ran::of(program, catalog, options, asked).answer(program, catalog, asked)
}

/// A check run for its answer, before the answer is made: what else a
/// caller reads of the same check is read from `checker` first.
pub(crate) struct Ran<'c> {
    diagnostics: Vec<Diagnostic>,
    pub(crate) checker: Checker<'c>,
}

impl<'c> Ran<'c> {
    pub(crate) fn of(program: &Program, catalog: &'c CatalogSnapshot, options: CheckOptions<'c>, asked: Asked<'_>) -> Ran<'c> {
        let noting = crate::Noting { story: asked.functions, walks: true, bindings: asked.bindings, resume: asked.resume, fires: None };
        let (diagnostics, checker) = crate::run_check_with(program, catalog, options, noting);
        Ran { diagnostics, checker }
    }

    pub(crate) fn answer(self, program: &Program, catalog: &CatalogSnapshot, asked: Asked<'_>) -> Answer {
        let Ran { diagnostics, mut checker } = self;
        checker.stamp_wait_entries();
        let listens = checker.listens.take_plans();
        checker.stamp_carried_awaits(program, &listens);
        let link = checker.imports.link();
        let root = serde_json::to_value(program).expect("an AST is always JSON");
        let mut library_trees: std::collections::HashMap<&str, Json> = std::collections::HashMap::new();
        if let Some(link) = link {
            for (path, file) in &link.files {
                library_trees.insert(path.as_str(), serde_json::to_value(&file.program).expect("an AST is always JSON"));
            }
        }
        let tree_of = |file: &Option<String>| match file {
            None => Some(&root),
            Some(path) => library_trees.get(path.as_str()),
        };
        let places = place_all(&checker.stamps.recorded, tree_of);
        let mut stamps = Vec::new();
        let mut unplaced = Vec::new();
        for (recorded, place) in checker.stamps.recorded.iter().zip(places) {
            let site = &recorded.site;
            match place {
                Some(path) => stamps.push(stamp_json(recorded, path)),
                None => unplaced.push(format!("{:?} at {:?} in {:?} (nested {:?})", recorded.kind, site.span, site.file, site.nested)),
            }
        }
        let link = link.map(|link| link_json(link, catalog));
        let unwatched = checker.listens.take_unwatched();
        let walks = crate::walk_list::function_walks(program, checker.walks.as_deref().unwrap_or_default());
        let bindings = checker.bindings_json();
        let functions = asked.functions.then(|| {
            let rows = checker.story.as_deref().map(|recording| crate::story::movement_rows(&checker, recording, crate::story::Rows::FunctionList)).unwrap_or_default();
            let has_errors = diagnostics.iter().any(crate::Diagnostic::is_error);
            crate::functions::function_list(&checker, program, &rows, has_errors)
        });
        Answer { diagnostics, stamps, link, listens, walks, bindings, functions, unwatched, unplaced }
    }
}

/// What `check_answer` answers.
pub struct Answer {
    pub diagnostics: Vec<Diagnostic>,
    pub stamps: Vec<Json>,
    pub link: Option<Json>,
    /// How the host watches each `listen to <traversal>`, in source order.
    pub listens: Vec<movement_parser::listen_plan::ListenPlan>,
    /// Each walk a function of the program makes from a connection
    /// (crate::walk_list).
    pub walks: Vec<crate::walk_list::FunctionWalk>,
    /// Each place a name is declared, with its written type, when asked
    /// for (crate::written_type).
    pub bindings: Option<Vec<Json>>,
    /// Each top level function, with what it may do, when asked for
    /// (crate::functions).
    pub functions: Option<Vec<crate::functions::FunctionFacts>>,
    /// Where each `listen to <traversal>` the check refuses is written: it
    /// has no plan, so no host watches it (never sent).
    pub unwatched: Vec<movement_parser::ast::Span>,
    pub unplaced: Vec<String>,
}

impl Answer {
    /// As the TypeScript's `CheckAnswer` is written.
    pub fn to_json(&self) -> Json {
        let mut answer = json!({ "diagnostics": self.diagnostics, "stamps": self.stamps });
        if let Some(link) = &self.link {
            answer["link"] = link.clone();
        }
        if !self.listens.is_empty() {
            answer["listens"] = serde_json::to_value(&self.listens).expect("a plan is always JSON");
        }
        if !self.walks.is_empty() {
            answer["walks"] = serde_json::to_value(&self.walks).expect("a walk is always JSON");
        }
        if let Some(bindings) = &self.bindings {
            answer["bindings"] = json!(bindings);
        }
        if let Some(functions) = &self.functions {
            answer["functions"] = serde_json::to_value(functions).expect("a function list is always JSON");
        }
        answer
    }
}

fn stamp_json(recorded: &Recorded, path: String) -> Json {
    let mut stamp = json!({ "path": path });
    if let Some(file) = &recorded.site.file {
        stamp["file"] = json!(file);
    }
    match &recorded.kind {
        StampKind::SpreadFields(fields) => stamp["spreadFields"] = json!(fields),
        StampKind::Copy(plan) => stamp["copy"] = plan.clone(),
        StampKind::Reference => stamp["reference"] = json!(true),
        StampKind::WrittenType(written) => stamp["writtenType"] = json!(written),
        StampKind::OpensWaits(edges) => stamp["opensWaits"] = json!(edges),
        StampKind::CarriedAwaits(by_type) => stamp["carriedAwaits"] = json!(by_type),
        StampKind::ListsFirst => stamp["listsFirst"] = json!(true),
        StampKind::NodeSchema(schema) => stamp["nodeSchema"] = schema.clone(),
        StampKind::IsKeys(entries) => stamp["isKeys"] = entries.iter().map(|(tested, keys)| json!({ "type": tested, "keys": keys })).collect(),
        StampKind::ResolvedType(resolved, held) => {
            stamp["resolvedType"] = json!(resolved);
            if !held.is_empty() {
                stamp["heldRecords"] = json!(held);
            }
        }
    }
    stamp
}

/// Where each of `recorded` lands: the path of the first node, depth first,
/// in its file's tree (`tree_of`) that its kind accepts at its span. All
/// those written in a file's own text are placed in one walk of its tree;
/// one inside a nested call's text, in that call's tree (`place`).
fn place_all<'t>(recorded: &[Recorded], tree_of: impl Fn(&Option<String>) -> Option<&'t Json>) -> Vec<Option<String>> {
    let mut places = vec![None; recorded.len()];
    let mut by_file: std::collections::BTreeMap<&Option<String>, Vec<Wanted<'_>>> = std::collections::BTreeMap::new();
    for (index, stamp) in recorded.iter().enumerate() {
        let site = &stamp.site;
        let Some(tree) = tree_of(&site.file) else { continue };
        if site.nested.is_empty() {
            let span = serde_json::to_value(site.span).expect("a span is JSON");
            by_file.entry(&site.file).or_default().push(Wanted { index, span, kind: &stamp.kind });
        } else {
            places[index] = place(tree, &site.nested, &site.span, &stamp.kind);
        }
    }
    for (file, wanted) in by_file {
        let tree = tree_of(file).expect("a file with a stamp to place has a tree");
        OneWalk::new(wanted, &mut places).visit(tree);
    }
    places
}

/// A stamp to place in one walk: its index among those recorded.
struct Wanted<'r> {
    index: usize,
    span: Json,
    kind: &'r StampKind,
}

/// A span's numbers, which find the stamps a node may be the place of
/// before its span is compared whole.
type SpanKey = [u64; 4];

fn span_key(span: &Json) -> Option<SpanKey> {
    let at = |end: &str, part: &str| span.get(end)?.get(part)?.as_u64();
    Some([at("start", "line")?, at("start", "col")?, at("end", "line")?, at("end", "col")?])
}

/// One depth first walk of a tree, building the path of the node it is at
/// in place, that gives each stamp the first node it fits.
struct OneWalk<'r, 'p> {
    wanted: Vec<Wanted<'r>>,
    /// The stamps a node's `span` may place, and those its written type's
    /// (`written_type_span`), by span.
    by_span: std::collections::HashMap<SpanKey, Vec<usize>>,
    by_type_span: std::collections::HashMap<SpanKey, Vec<usize>>,
    left: usize,
    path: String,
    places: &'p mut [Option<String>],
}

impl<'r, 'p> OneWalk<'r, 'p> {
    fn new(wanted: Vec<Wanted<'r>>, places: &'p mut [Option<String>]) -> OneWalk<'r, 'p> {
        let (mut by_span, mut by_type_span) = (std::collections::HashMap::new(), std::collections::HashMap::new());
        let mut left = 0;
        for (at, stamp) in wanted.iter().enumerate() {
            // A span with no numbers fits no node, as the search it replaces found none.
            let Some(key) = span_key(&stamp.span) else { continue };
            let table: &mut std::collections::HashMap<SpanKey, Vec<usize>> = match stamp.kind {
                StampKind::ResolvedType(..) => &mut by_type_span,
                _ => &mut by_span,
            };
            table.entry(key).or_default().push(at);
            left += 1;
        }
        OneWalk { wanted, by_span, by_type_span, left, path: String::new(), places }
    }

    fn visit(&mut self, node: &Json) {
        self.place_at(node);
        match node {
            Json::Object(object) => {
                for (key, child) in object {
                    if self.left == 0 {
                        return;
                    }
                    let end = self.path.len();
                    self.path.push('/');
                    for c in key.chars() {
                        match c {
                            '~' => self.path.push_str("~0"),
                            '/' => self.path.push_str("~1"),
                            c => self.path.push(c),
                        }
                    }
                    self.visit(child);
                    self.path.truncate(end);
                }
            }
            Json::Array(items) => {
                for (index, child) in items.iter().enumerate() {
                    if self.left == 0 {
                        return;
                    }
                    let end = self.path.len();
                    {
                        use std::fmt::Write;
                        write!(self.path, "/{index}").expect("a String takes any write");
                    }
                    self.visit(child);
                    self.path.truncate(end);
                }
            }
            _ => {}
        }
    }

    /// Every stamp not placed yet that `node`, at the walk's path, fits.
    fn place_at(&mut self, node: &Json) {
        for (table, at) in [(&self.by_span, node.get("span")), (&self.by_type_span, written_type_span(node))] {
            let Some(candidates) = at.and_then(span_key).and_then(|key| table.get(&key)) else { continue };
            for &candidate in candidates {
                let stamp = &self.wanted[candidate];
                if self.places[stamp.index].is_none() && at == Some(&stamp.span) && fits_kind(stamp.kind, node, &self.path) {
                    self.places[stamp.index] = Some(self.path.clone());
                    self.left -= 1;
                }
            }
        }
    }
}

/// Whether `node`, at `path`, is a node a stamp of `kind` may sit on.
fn fits_kind(kind: &StampKind, node: &Json, path: &str) -> bool {
    match kind {
        StampKind::SpreadFields(_) => is_write_spread(node, path),
        StampKind::Copy(_) => is_map_spread(node),
        StampKind::Reference => is_value_entry(node),
        StampKind::WrittenType(_) => is_linked_target(node),
        StampKind::OpensWaits(_) => is_record_entry(node, path),
        StampKind::CarriedAwaits(_) => is_parameter(node, path),
        StampKind::ListsFirst => is_awaited_traversal(node, path),
        StampKind::NodeSchema(_) => is_write_field_value(node, path),
        StampKind::IsKeys(_) => is_condition(node, path),
        StampKind::ResolvedType(..) => is_written_type(node, path),
    }
}

/// The path of the node `kind` stamps at `span`, inside the nested calls
/// `nested` reads, in `tree`.
fn place(tree: &Json, nested: &[(Span, At)], span: &Span, kind: &StampKind) -> Option<String> {
    let mut prefix = String::new();
    let mut read: std::borrow::Cow<'_, Json> = std::borrow::Cow::Borrowed(tree);
    for (slot_span, at) in nested {
        let slot_span = serde_json::to_value(slot_span).expect("a span is JSON");
        let (slot_path, slot) = find(&read, "", &|node, _| is_slot(node) && node.get("span") == Some(&slot_span))?;
        let value = nested_call(slot, *at)?;
        prefix = format!("{prefix}{slot_path}/nested/{}-{}/value", at.start, at.end);
        read = std::borrow::Cow::Owned(value);
    }
    let span = serde_json::to_value(span).expect("a span is JSON");
    let fits = |node: &Json, path: &str| {
        let at = match kind {
            StampKind::ResolvedType(..) => written_type_span(node),
            _ => node.get("span"),
        };
        at == Some(&span) && fits_kind(kind, node, path)
    };
    let (path, _) = find(&read, "", &fits)?;
    Some(format!("{prefix}{path}"))
}

/// The first node in `node` (at `path`), depth first, that `fits`.
fn find<'j>(node: &'j Json, path: &str, fits: &dyn Fn(&Json, &str) -> bool) -> Option<(String, &'j Json)> {
    if fits(node, path) {
        return Some((path.to_string(), node));
    }
    match node {
        Json::Object(object) => object.iter().find_map(|(key, child)| find(child, &format!("{path}/{}", key.replace('~', "~0").replace('/', "~1")), fits)),
        Json::Array(items) => items.iter().enumerate().find_map(|(index, child)| find(child, &format!("{path}/{index}"), fits)),
        _ => None,
    }
}

// ── Where each stamp lands ──
//
// The check places a stamp on a node these accept, and the engine refuses a
// stamp whose path names any other (movement-engine program.rs reads them
// from here): one definition of each kind of node a fact may sit on.

/// A write target that walks one path from a record (`WriteTarget::Linked`).
pub fn is_linked_target(node: &Json) -> bool {
    node.get("kind").and_then(Json::as_str) == Some("linked") && node.get("path").is_some_and(Json::is_object)
}

/// Where a record enters the run: a write's expression (`…/write`), an
/// assignment, a traversal block's head, or a function's parameter.
pub fn is_record_entry(node: &Json, path: &str) -> bool {
    let mut tokens = path.rsplit('/');
    let (last, parent) = (tokens.next(), tokens.next());
    let write = last == Some("write") && node.get("target").is_some_and(Json::is_object) && node.get("uniqueBy").is_some();
    let assign = node.get("kind").and_then(Json::as_str) == Some("assign") && node.get("value").is_some();
    let block_head = last == Some("head") && parent == Some("block") && node.get("hopsRaw").is_some_and(Json::is_string);
    write || assign || block_head || is_parameter(node, path)
}

/// A function's or a closure's parameter.
pub fn is_parameter(node: &Json, path: &str) -> bool {
    path.rsplit('/').nth(1) == Some("params") && node.get("kind").is_none() && node.get("name").is_some_and(Json::is_string)
}

/// What an `await` waits on, when it is a walk to one edge.
pub fn is_awaited_traversal(node: &Json, path: &str) -> bool {
    path.ends_with("/source") && node.get("kind").and_then(Json::as_str) == Some("traversal") && node.get("head").is_some_and(Json::is_object)
}

/// A write field line's value (`…/fields/<n>/value`).
pub fn is_write_field_value(node: &Json, path: &str) -> bool {
    let mut tokens = path.rsplit('/');
    tokens.next() == Some("value") && tokens.next().is_some_and(|i| i.parse::<usize>().is_ok()) && tokens.next() == Some("fields") && is_slot(node)
}

/// An `if` arm's condition (`…/arms/<n>/condition`).
pub fn is_condition(node: &Json, path: &str) -> bool {
    let mut tokens = path.rsplit('/');
    tokens.next() == Some("condition") && tokens.next().is_some_and(|i| i.parse::<usize>().is_ok()) && tokens.next() == Some("arms") && is_slot(node)
}

/// A written type the run reads as the check resolved it: a node's field
/// (`…/fields/<n>`: a name and a type, no value), a type argument
/// (`members(<T>)` as an expression, or as a call's argument), or a
/// parameter's type (`…/params/<n>`).
pub fn is_written_type(node: &Json, path: &str) -> bool {
    if is_parameter(node, path) {
        return node.get("type").is_some_and(Json::is_object);
    }
    let mut tokens = path.rsplit('/');
    let field = tokens.next().is_some_and(|i| i.parse::<usize>().is_ok())
        && tokens.next() == Some("fields")
        && node.get("name").is_some_and(Json::is_string)
        && node.get("value").is_none();
    let argument = node.get("typeSpan").is_some_and(Json::is_object) || node.get("kind").and_then(Json::as_str) == Some("type");
    node.get("type").is_some_and(Json::is_string) && (field || argument)
}

/// Where a written type `is_written_type` accepts is written: an
/// expression's type has a span of its own; a field's, an argument's or a
/// parameter's is the node's.
pub fn written_type_span(node: &Json) -> Option<&Json> {
    node.get("typeSpan").or_else(|| node.get("span"))
}

/// An expression slot as the parser writes one.
fn is_slot(node: &Json) -> bool {
    node.get("raw").is_some_and(Json::is_string) && node.get("span").is_some_and(Json::is_object)
}

/// An element of a `spreads` list naming its source: a write's spread.
pub fn is_write_spread(node: &Json, path: &str) -> bool {
    let mut tokens = path.rsplit('/');
    tokens.next().is_some_and(|i| i.parse::<usize>().is_ok())
        && tokens.next() == Some("spreads")
        && node.get("source").is_some_and(Json::is_string)
        && node.get("after").is_none()
}

/// A graph's spread: it says where among the entries it stands.
pub fn is_map_spread(node: &Json) -> bool {
    node.get("source").is_some_and(Json::is_string) && node.get("after").is_some_and(Json::is_u64)
}

/// A graph literal's `name: value` entry.
pub fn is_value_entry(node: &Json) -> bool {
    node.get("kind").and_then(Json::as_str) == Some("value") && node.get("name").is_some_and(Json::is_string)
}

/// The nested call at `at` in the slot `slot` (its JSON), read as the
/// check read it (`hoist_nested_calls`), as JSON.
fn nested_call(slot: &Json, at: At) -> Option<Json> {
    let raw = slot.get("raw")?.as_str()?;
    let start: movement_parser::ast::Loc = loc(slot.get("span")?.get("start")?)?;
    let units: Vec<u16> = raw.encode_utf16().collect();
    let head = String::from_utf16_lossy(units.get(..at.end)?);
    let value = movement_parser::stmt::Parser::new(&head, start, true).parse_nested_call_value(at.start).ok()?;
    Some(serde_json::to_value(&value).expect("an AST is always JSON"))
}

fn loc(at: &Json) -> Option<movement_parser::ast::Loc> {
    Some(movement_parser::ast::Loc { line: usize::try_from(at.get("line")?.as_u64()?).ok()?, col: usize::try_from(at.get("col")?.as_u64()?).ok()? })
}

/// `LinkData`: the program's imports, and each library with its source,
/// imports and exports, every declaration a path into its file.
fn link_json(link: &ProgramLink, catalog: &CatalogSnapshot) -> Json {
    let mut paths: Vec<&String> = link.files.keys().collect();
    paths.sort();
    let files: Vec<Json> = paths
        .into_iter()
        .filter_map(|path| {
            let file = &link.files[path];
            let source = catalog.files.as_ref()?.get(path)?.source.clone();
            let exports: Vec<Json> = file
                .program
                .statements
                .iter()
                .enumerate()
                .filter_map(|(index, statement)| {
                    let (name, kind) = exported(statement)?;
                    Some(json!({ "name": name, "kind": kind, "declaration": format!("/statements/{index}") }))
                })
                .collect();
            Some(json!({ "path": path, "source": movement_parser::util::form::form_of_text(&source), "imports": imports_json(&file.imports, link), "exports": exports }))
        })
        .collect();
    json!({ "imports": imports_json(&link.imports, link), "files": files })
}

fn imports_json(imports: &indexmap::IndexMap<String, LinkedExport>, link: &ProgramLink) -> Vec<Json> {
    imports
        .iter()
        .filter_map(|(local, exported_as)| {
            let file = link.files.get(&exported_as.file)?;
            let kind = if exported_as.is_movement { "movement" } else { "shape" };
            let index = file.program.statements.iter().position(|s| exported(s) == Some((exported_as.name.as_str(), kind)))?;
            Some(json!({ "local": local, "kind": kind, "name": exported_as.name, "file": exported_as.file, "declaration": format!("/statements/{index}") }))
        })
        .collect()
}

/// A movement or node declaration marked `export`: its name and kind.
fn exported(statement: &Statement) -> Option<(&str, &'static str)> {
    match statement {
        Statement::Movement(m) if m.exported == Some(true) => Some((m.name.as_str(), "movement")),
        Statement::Shape(s) if s.exported == Some(true) => Some((s.name.as_str(), "shape")),
        _ => None,
    }
}
