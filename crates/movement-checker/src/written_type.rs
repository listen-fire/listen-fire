//! The type of each binding, written so a run that parks can save it beside
//! the value and the check of its resume can read it back (`bindings` in
//! crate::answer). A binding is named by where its name is declared: the
//! file (none: the program checked), the start of the declaring symbol's
//! span, and the name. The engine reads the same place off the parsed text.
//!
//! A type is written only where reading it back gives exactly the type the
//! check held: a lossy written type would let a resume check less than the
//! program says. A value keeps its live type (`live`: the resume works the
//! type out again from the run's own saved copy of the program, and trusts
//! it) in exactly two situations:
//!
//! - (a) its data is not saved but read from the system when used: a record
//!   of a system whose position is known, a file, a connected system, a
//!   closure;
//! - (b) its type comes only from the program's text, never from the
//!   catalog, because the run resumes on the text it parked on: a record of
//!   a node the program declares and an extraction's result, unless one of
//!   their annotations borrows a field type from a system (`is_borrowed_type`),
//!   which the catalog defines and may change while the run waits.
//!
//! A node the run built (its field types may come from the catalog and its
//! data is saved), a record found by an extraction call or a plugin, and a
//! plain type that does not survive the round trip are written as nothing:
//! the run keeps the stricter check when it names the value later.

use serde_json::{Value as Json, json};

use movement_parser::ast::ShapeNode;
use movement_parser::catalog::types::FieldType as SchemaFieldType;

use crate::checker::Checker;
use crate::families::nodes::is_borrowed_type;
use crate::scope::{Symbol, SymbolId, SymbolKind};
use crate::types::field::{Ty, strip_absent, value_union};
use crate::types::position::{ExtractNode, Instance, Position};
use crate::types::scope_env::SymbolTypes;

/// A binding's type as a parked run saves it.
#[derive(Debug, Clone, PartialEq)]
pub enum Written {
    /// A plain value's type, as a catalog writes a field's (`null`: untyped).
    Field(Json),
    /// Typed by the program as it is when the run resumes.
    Live,
}

impl Written {
    /// `{"field": <catalog field type>}` or `{"live": true}`.
    pub fn to_json(&self) -> Json {
        match self {
            Written::Field(field) => json!({ "field": field }),
            Written::Live => json!({ "live": true }),
        }
    }
}

/// Whether a node the program declares, by its symbol, is typed by the
/// program's text alone: none of its fields borrows a type from a system.
pub type TextOnly<'a> = &'a dyn Fn(SymbolId) -> bool;

/// What `types`, a declaration's, writes as.
pub fn write_types(types: &SymbolTypes, text_only: TextOnly) -> Option<Written> {
    // Facts beside the type that a written type cannot carry: a value
    // holding records its type does not show, functions in a list.
    if types.may_hold.is_some() || types.arm_returns.is_some() || types.arms_each_return.is_some() {
        return None;
    }
    // A walk's records park as the records they are (`positions`), so they
    // are typed again as the record type is.
    if let Some(position) = &types.pos {
        return live_position(position, text_only).then_some(Written::Live);
    }
    // A record nobody could type: an untyped await's (a system's) or an
    // `until`'s whose condition nobody could type, which may be plain data
    // the run saved. The two are not told apart, so neither is written.
    if types.is_record {
        return None;
    }
    let Some(ty) = &types.field else { return Some(Written::Field(Json::Null)) };
    if matches!(strip_absent(ty), Ty::File) {
        return Some(Written::Live);
    }
    if !fits_budget(ty, &mut 0) {
        return None;
    }
    let schema = ty.to_schema();
    let back = Ty::from_schema(&schema);
    if exactly(ty, &back) {
        return Some(Written::Field(serde_json::to_value(&schema).expect("a field type is always JSON")));
    }
    only_records_and_files(ty, text_only).then_some(Written::Live)
}

/// The most parts a plain type may have to be written. A map's type holds the
/// inner map's type twice (`of`, any value's, and `shape`, each key's), shared
/// in memory but copied in the written form, so a map nested n levels writes
/// 2^n parts: past this budget the writing would not finish. A map nested 12
/// levels with one key per level (8,191 parts) is the deepest that fits.
const WRITTEN_PARTS_BUDGET: usize = 10_000;

/// Whether `ty` written has at most `WRITTEN_PARTS_BUDGET` parts, counting a
/// shared part once per place it is written. Stops one part past the budget,
/// so its cost is bounded however deep `ty` is; `visited` is the count so far.
fn fits_budget(ty: &Ty, visited: &mut usize) -> bool {
    *visited += 1;
    if *visited > WRITTEN_PARTS_BUDGET {
        return false;
    }
    let slot = |slot: &Option<Ty>, visited: &mut usize| slot.as_ref().is_none_or(|ty| fits_budget(ty, visited));
    match ty {
        Ty::List { of, .. } | Ty::MaybeAbsent(of) | Ty::Branded { of, .. } => fits_budget(of, visited),
        Ty::Tuple { of, rest } => {
            of.iter().all(|part| slot(part, visited)) && rest.as_ref().is_none_or(|rest| rest.of.as_deref().is_none_or(|of| fits_budget(of, visited)))
        }
        Ty::Dict { of, shape } => fits_budget(of, visited) && shape.as_ref().is_none_or(|shape| shape.0.values().all(|part| slot(part, visited))),
        Ty::Union(members) => members.iter().all(|member| fits_budget(member, visited)),
        Ty::Text | Ty::Number | Ty::Boolean | Ty::Date | Ty::Datetime | Ty::File | Ty::Json | Ty::Absent | Ty::Never | Ty::Enum { .. } | Ty::Owned(_) | Ty::Record(_) | Ty::HeldRecord(_) => true,
    }
}

/// The type a written `field` reads back as (`None` inside: untyped);
/// `None` for anything that is not a written field.
pub fn read_field(written: &Json) -> Option<Option<Ty>> {
    let field = written.as_object().filter(|o| o.len() == 1)?.get("field")?;
    if field.is_null() {
        return Some(None);
    }
    let schema: SchemaFieldType = serde_json::from_value(field.clone()).ok()?;
    Some(Some(Ty::from_schema(&schema)))
}

/// A record of a system, a system, a closure, an extraction's result, or one
/// of several of them; or a record of a node the program declares, which
/// the run holds as data but types from the program's text alone (`text_only`
/// says so of a declaration). A node the run built is none of these.
fn live_position(position: &Position, text_only: TextOnly) -> bool {
    let of_text = |instance: &Instance| instance.declared.is_none_or(text_only);
    match position {
        Position::Meta { .. } | Position::Closure(_) => true,
        Position::Position(record) => !record.run_built && of_text(&record.instance),
        Position::Union(union) => of_text(&union.instance),
        Position::Handle(handle) => of_text(&handle.instance),
        Position::MaybeEmpty(of) => live_position(of, text_only),
        Position::OneOf(members) => members.iter().all(|member| live_position(member, text_only)),
        Position::Extract { node, .. } => extraction_from_text(node),
        // Its fields' types may come from the catalog (a plugin's output, a
        // field read off a system's record), and its data is saved. An
        // extraction's record (`extracted`) is not told apart from those.
        Position::Local(_) => false,
    }
}

/// An extraction's result is typed by what the extraction writes: no
/// annotation, here or nested, borrows a type from a system.
/// A node taking a declaration not known here (`declared`) reads untyped,
/// which typed again would give less than was saved.
fn extraction_from_text(node: &ExtractNode) -> bool {
    !node.declared && node.properties.values().all(|field| !field.borrowed) && node.children.values().all(|child| extraction_from_text(child))
}

/// A value made of nothing but records of a system and files, however
/// nested: a park writes each as a reference (`sourcePosition`, `handle`,
/// a `recordValue` whose parts are `record`, `file`, `list` and `map`), so
/// no data of its own needs a written type. Absence is allowed beside them;
/// an untyped part is not.
fn only_records_and_files(ty: &Ty, text_only: TextOnly) -> bool {
    let typed = |slot: &Option<Ty>| slot.as_ref().is_some_and(|ty| only_records_and_files(ty, text_only));
    let nested = |ty: &Ty| only_records_and_files(ty, text_only);
    match ty {
        Ty::Record(Some(position)) => live_position(position, text_only),
        Ty::File => true,
        Ty::List { of, .. } | Ty::MaybeAbsent(of) => nested(of),
        Ty::Tuple { of, rest } => of.iter().all(typed) && rest.as_ref().is_none_or(|rest| rest.of.as_deref().is_some_and(nested)),
        Ty::Dict { of, shape } => nested(of) && shape.as_ref().is_none_or(|shape| shape.0.values().all(typed)),
        Ty::Union(members) => members.iter().all(|member| matches!(member, Ty::Absent) || nested(member)),
        _ => false,
    }
}

/// The same type, member for member: unlike `field_type_equals`, absence,
/// order, a list's order and an enum's open pattern all count.
fn exactly(a: &Ty, b: &Ty) -> bool {
    let slots = |a: &[Option<Ty>], b: &[Option<Ty>]| a.len() == b.len() && a.iter().zip(b).all(|(a, b)| optionally(a.as_ref(), b.as_ref()));
    match (a, b) {
        (Ty::Text, Ty::Text)
        | (Ty::Number, Ty::Number)
        | (Ty::Boolean, Ty::Boolean)
        | (Ty::Date, Ty::Date)
        | (Ty::Datetime, Ty::Datetime)
        | (Ty::File, Ty::File)
        | (Ty::Json, Ty::Json)
        | (Ty::Absent, Ty::Absent)
        | (Ty::Never, Ty::Never)
        | (Ty::Record(None), Ty::Record(None)) => true,
        (Ty::List { of: a, unordered: au }, Ty::List { of: b, unordered: bu }) => au == bu && exactly(a, b),
        (Ty::Tuple { of: a, rest: ar }, Ty::Tuple { of: b, rest: br }) => {
            slots(a, b)
                && match (ar, br) {
                    (None, None) => true,
                    (Some(ar), Some(br)) => ar.at == br.at && optionally(ar.of.as_deref(), br.of.as_deref()),
                    _ => false,
                }
        }
        (Ty::Dict { of: a, shape: ash }, Ty::Dict { of: b, shape: bsh }) => {
            exactly(a, b)
                && match (ash, bsh) {
                    (None, None) => true,
                    (Some(ash), Some(bsh)) => {
                        ash.0.len() == bsh.0.len() && ash.0.iter().zip(bsh.0.iter()).all(|((ak, av), (bk, bv))| ak == bk && optionally(av.as_ref(), bv.as_ref()))
                    }
                    _ => false,
                }
        }
        (Ty::Enum { options: a, open: ao }, Ty::Enum { options: b, open: bo }) => {
            a == b && ao.as_ref().map(|o| &o.allow_pattern) == bo.as_ref().map(|o| &o.allow_pattern)
        }
        (Ty::Owned(a), Ty::Owned(b)) => a == b,
        (Ty::MaybeAbsent(a), Ty::MaybeAbsent(b)) => exactly(a, b),
        (Ty::Branded { of: a, brands: ab }, Ty::Branded { of: b, brands: bb }) => ab == bb && exactly(a, b),
        (Ty::Union(a), Ty::Union(b)) => a.len() == b.len() && a.iter().zip(b.iter()).all(|(a, b)| exactly(a, b)),
        _ => false,
    }
}

fn optionally(a: Option<&Ty>, b: Option<&Ty>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => exactly(a, b),
        (None, None) => true,
        _ => false,
    }
}

/// What one declaration writes as, from every typing it was given (a body
/// walked more than once declares its names once per walk): their union, or
/// nothing where they do not all write alike.
fn written_union(writings: &[Option<Written>]) -> Option<Written> {
    let mut fields = Vec::new();
    let mut live = false;
    for writing in writings {
        match writing.as_ref()? {
            Written::Live => live = true,
            Written::Field(field) => fields.push(field),
        }
    }
    match (live, fields.as_slice()) {
        (true, []) => Some(Written::Live),
        (false, [first, rest @ ..]) if rest.iter().all(|f| f == first) => Some(Written::Field((*first).clone())),
        // An untyped typing beside a typed one would read back as untyped,
        // which checks less than the typed one does.
        (false, fields) if fields.iter().all(|f| !f.is_null()) => {
            let types = fields.iter().map(|f| read_field(&json!({ "field": f })).flatten()).collect::<Option<Vec<_>>>()?;
            write_types(&SymbolTypes { field: Some(value_union(&types)?), ..SymbolTypes::default() }, &|_| false)
        }
        _ => None,
    }
}

/// Each name the check declared, as the answer's `bindings` lists it.
#[derive(Default)]
pub struct Declared {
    /// In declaration order, each with the file it is declared in.
    symbols: Vec<(SymbolId, Option<String>)>,
}

/// Where a binding is declared: the file, the line and column, the name.
pub(crate) type Place = (Option<String>, [usize; 2], String);

/// `symbol`'s place, declared in `file`: what the answer's `bindings` and a
/// resume's held declarations (crate::resume_view) are both keyed by.
pub(crate) fn declared_place(symbol: &Symbol, file: Option<String>) -> Place {
    (file, [symbol.span.start.line, symbol.span.start.col], symbol.name.clone())
}

impl Checker<'_> {
    /// `id`, just declared by the program's text: typed as a resume says
    /// the run holds it, and noted for the answer's `bindings` when they
    /// were asked for.
    pub(crate) fn note_declared(&mut self, id: SymbolId) {
        self.hold_declared(id);
        if self.declared.is_none() {
            return;
        }
        let file = self.current_file();
        if let Some(declared) = self.declared.as_mut() {
            declared.symbols.push((id, file));
        }
    }

    /// `[{file?, at, name, type?}]`: one entry per place a name is declared,
    /// typed by every declaration made there; `None` unless asked for.
    pub(crate) fn bindings_json(&self) -> Option<Vec<Json>> {
        let declared = self.declared.as_ref()?;
        // A base is folded into the declaration once known (`extends` is then
        // gone); one never folded in is a doubt, so not text alone.
        let text_only = |id: SymbolId| self.nodes.declared(id).is_some_and(|d| d.declaration.extends.is_none() && shape_from_text(&d.declaration.root));
        let mut places: indexmap::IndexMap<Place, Vec<Option<Written>>> = indexmap::IndexMap::new();
        for (id, file) in &declared.symbols {
            let symbol = self.scopes.symbol(*id);
            places.entry(declared_place(symbol, file.clone())).or_default().push(written_of(symbol, &text_only));
        }
        let entries = places
            .into_iter()
            .map(|((file, at, name), writings)| {
                let mut entry = json!({ "at": at, "name": name });
                if let Some(file) = file {
                    entry["file"] = json!(file);
                }
                if let Some(written) = written_union(&writings) {
                    entry["type"] = written.to_json();
                }
                entry
            })
            .collect();
        Some(entries)
    }
}

/// A node declaration, nested nodes included, none of whose fields borrows
/// a type from a system.
fn shape_from_text(node: &ShapeNode) -> bool {
    node.fields.iter().all(|field| !is_borrowed_type(&field.type_)) && node.children.iter().all(shape_from_text)
}

/// What a declared symbol's value writes as: a name that holds no value (a
/// function, a node, a type, an import) writes nothing.
fn written_of(symbol: &Symbol, text_only: TextOnly) -> Option<Written> {
    match symbol.kind {
        // A closure's own name inside its body, or a parameter typed as a
        // function, carries no type of its own: it is the closure.
        SymbolKind::Binding | SymbolKind::Param if symbol.is_closure && symbol.types.pos.is_none() => Some(Written::Live),
        SymbolKind::Binding | SymbolKind::Param | SymbolKind::Alias => write_types(&symbol.types, text_only),
        // A connected system: the program's connection, made again.
        SymbolKind::Instance => Some(Written::Live),
        SymbolKind::Adapter | SymbolKind::Credential | SymbolKind::Plugin | SymbolKind::FileImport | SymbolKind::Movement | SymbolKind::Shape | SymbolKind::Type => None,
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use movement_parser::catalog::types::CatalogSnapshot;
    use movement_parser::util::form::form_of_text;

    use serde_json::json;

    use super::{Written, written_union};
    use crate::{CheckOptions, Noting};

    #[test]
    fn a_declaration_typed_more_than_once_writes_the_union() {
        let field = |f: serde_json::Value| Some(Written::Field(f));
        assert_eq!(written_union(&[field(json!("text")), field(json!("text"))]), field(json!("text")));
        let union = written_union(&[field(json!("text")), field(json!("number"))]).expect("text or number is written");
        let back = super::read_field(&union.to_json()).flatten().expect("a field");
        assert!(matches!(back, crate::types::Ty::Union(_)), "{back:?}");
        assert_eq!(written_union(&[Some(Written::Live), Some(Written::Live)]), Some(Written::Live));
        assert_eq!(written_union(&[field(json!(null)), field(json!("text"))]), None, "untyped beside typed would check less");
        assert_eq!(written_union(&[Some(Written::Live), field(json!("text"))]), None);
        assert_eq!(written_union(&[field(json!("text")), None]), None);
    }

    fn map_nested(levels: usize) -> crate::types::Ty {
        use std::rc::Rc;

        use crate::types::Ty;
        use movement_parser::catalog::types::JsMap;

        let mut ty = Ty::Number;
        for _ in 0..levels {
            let shape = JsMap([("a".to_string(), Some(ty.clone()))].into_iter().collect());
            ty = Ty::Dict { of: Rc::new(ty), shape: Some(Rc::new(shape)) };
        }
        ty
    }

    fn written_map(levels: usize) -> Option<Written> {
        super::write_types(&crate::types::scope_env::SymbolTypes { field: Some(map_nested(levels)), ..Default::default() }, &|_| false)
    }

    #[test]
    fn a_small_map_is_written_in_full() {
        let Some(Written::Field(field)) = written_map(2) else { panic!("written") };
        let inner = json!({ "kind": "dict", "of": "number", "shape": { "a": "number" } });
        assert_eq!(field, json!({ "kind": "dict", "of": inner, "shape": { "a": inner } }));
    }

    #[test]
    fn a_map_is_written_up_to_the_budget_and_not_past_it() {
        assert!(matches!(written_map(12), Some(Written::Field(_))));
        assert_eq!(written_map(13), None);
    }

    #[test]
    fn counting_a_deep_map_stops_at_the_budget() {
        let ty = map_nested(30);
        let mut visited = 0;
        assert!(!super::fits_budget(&ty, &mut visited));
        assert!(visited <= super::WRITTEN_PARTS_BUDGET + 1, "{visited}");
        assert_eq!(written_map(30), None);
    }

    /// A union of records or a write's record is live where it is of a
    /// system, or of a node the program declares whose fields borrow no
    /// system's type; one member the run built (or declared with a
    /// borrowed type) keeps the whole from being live.
    #[test]
    fn a_union_or_a_handle_is_live_of_a_system_or_a_declaration_typed_by_text() {
        use std::rc::Rc;

        use crate::scope::SymbolId;
        use crate::types::position::{HandlePosition, Instance, Position, UnionPosition, WriteLanding};

        let schema = || Rc::new(serde_json::from_value(json!({ "positions": {}, "collections": {}, "writableRoots": {} })).unwrap());
        let instance = |declared: Option<SymbolId>| Rc::new(Instance { name: "x".into(), schema: schema(), declared, adapter: None, address: None, held_from: Default::default() });
        let union = |declared| {
            Position::Union(UnionPosition {
                instance: instance(declared),
                union: "U".into(),
                variants: vec!["A".into(), "B".into()],
                narrows: None,
                display: None,
                address: None,
                parameter: None,
            })
        };
        let handle = |declared| Position::Handle(HandlePosition::of_shape(&instance(declared), WriteLanding { written_type: "A", root: None, written: true }));
        // Symbol 0 is a declaration typed by its text; symbol 1 borrows a system's field type.
        let text_only = |id: SymbolId| id == SymbolId(0);
        let written = |position: Position| super::write_types(&crate::types::scope_env::SymbolTypes { pos: Some(position), ..Default::default() }, &text_only);
        assert_eq!(written(union(None)), Some(Written::Live));
        assert_eq!(written(handle(None)), Some(Written::Live));
        assert_eq!(written(union(Some(SymbolId(0)))), Some(Written::Live), "a union of a declared node's records");
        assert_eq!(written(handle(Some(SymbolId(0)))), Some(Written::Live), "a write to a declared node");
        assert_eq!(written(union(Some(SymbolId(1)))), None, "a declaration with a type the catalog defines");
        assert_eq!(written(handle(Some(SymbolId(1)))), None, "a write to such a declaration");
        assert_eq!(written(Position::OneOf(vec![union(None), handle(Some(SymbolId(0)))])), Some(Written::Live));
        assert_eq!(written(Position::OneOf(vec![union(None), handle(Some(SymbolId(1)))])), None, "one member typed by the catalog");
    }

    /// A node taking a declaration whose schema is not known here reads
    /// untyped: typed again from the text it would give less than was saved.
    #[test]
    fn an_extraction_of_a_declaration_not_known_here_writes_nothing() {
        use std::rc::Rc;

        use crate::types::position::{ExtractNode, Position};

        let node = |declared: bool| Rc::new(ExtractNode { name: "entry".into(), properties: Default::default(), children: Default::default(), declared });
        let written = |node: Rc<ExtractNode>| super::write_types(&crate::types::scope_env::SymbolTypes { pos: Some(Position::Extract { node, present: Default::default() }), ..Default::default() }, &|_| true);
        assert_eq!(written(node(false)), Some(Written::Live));
        assert_eq!(written(node(true)), None);
        let mut outer = (*node(false)).clone();
        outer.children.insert("inner".into(), node(true));
        assert_eq!(written(Rc::new(outer)), None, "a nested one");
    }

    /// Every symbol in the checker's scopes, but the host's units, has an
    /// entry at its place: a narrowing re-declares a name at its own place,
    /// so a declaration site that never noted itself shows up here.
    #[test]
    fn every_example_program_lists_every_symbol() {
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
        for path in programs {
            let source = std::fs::read_to_string(&path).unwrap();
            let program = movement_parser::stmt::parse_program(&form_of_text(&source), false).unwrap_or_else(|e| panic!("{}: {e:?}", path.display()));
            let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &crate::host::native::NativeZones };
            let (_, checker) = crate::run_check_with(&program, &catalog, options, Noting { bindings: true, ..Noting::default() });
            let listed: BTreeSet<(Vec<usize>, String)> = checker
                .bindings_json()
                .unwrap()
                .iter()
                .map(|b| (serde_json::from_value(b["at"].clone()).unwrap(), b["name"].as_str().unwrap().to_string()))
                .collect();
            let symbols: Vec<_> = checker.scopes.all_symbols().filter(|s| !s.unit).collect();
            assert!(!symbols.is_empty(), "{}", path.display());
            for symbol in symbols {
                let place = (vec![symbol.span.start.line, symbol.span.start.col], symbol.name.clone());
                assert!(listed.contains(&place), "{}: {} at {:?} is not listed", path.display(), symbol.name, symbol.span.start);
            }
        }
    }
}
