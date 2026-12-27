//! Declared nodes (checker/conformance.ts): a `node X { … }` declaration as
//! the schema an adapter would publish for it, `extends` folded in, and the
//! one structural comparator — does a supplied record carry everything a
//! declared structure says? A parameter typed by a declaration, a node
//! literal handed to one, a `link` onto a declared edge and an `IS <X>` test
//! all ask it.

use std::rc::Rc;

use movement_parser::ast::{ShapeDeclaration, ShapeNode};
use movement_parser::catalog::helpers::parse_field_type_name;
use movement_parser::catalog::types::{Composite, EdgeSchema, FieldType, InstanceSchema, JsMap, PositionSchema, Scalar, SchemaFieldType};

use super::field::{Ty, spell_type, field_assignable, strip_absent};
use super::position::{ExtractNode, FieldOf, HeldFrom, Instance, InstanceRef, LocalNode, Position, field_in};

/// `T | absent` as a schema spells it.
pub fn schema_maybe_absent(of: SchemaFieldType) -> SchemaFieldType {
    match of {
        FieldType::Composite(Composite::MaybeAbsent { .. }) => of,
        _ => FieldType::Composite(Composite::MaybeAbsent { of: Box::new(of) }),
    }
}

fn position_schema(properties: JsMap<SchemaFieldType>, edges: JsMap<EdgeSchema>) -> PositionSchema {
    let mut schema: PositionSchema =
        serde_json::from_value(serde_json::json!({ "properties": {}, "edges": {} })).unwrap_or_else(|_| unreachable!("a position schema needs only properties and edges"));
    schema.properties = properties;
    schema.edges = edges;
    schema
}

fn empty_schema() -> InstanceSchema {
    serde_json::from_value(serde_json::json!({ "positions": {}, "collections": {}, "writableRoots": {} }))
        .unwrap_or_else(|_| unreachable!("an instance schema needs only its three maps"))
}

/// Puts one position in, with the writable root and collection a declared node has.
fn put(schema: &mut InstanceSchema, key: &str, position: PositionSchema) {
    let root = serde_json::json!({ "fields": &position.properties, "resultShape": &position.properties });
    let root = serde_json::from_value(root).unwrap_or_else(|_| unreachable!("a write shape needs only its fields"));
    let collection = serde_json::from_value(serde_json::json!({ "target": key })).unwrap_or_else(|_| unreachable!("a collection needs only its target"));
    schema.positions.insert(key.to_string(), position);
    schema.writable_roots.insert(key.to_string(), root);
    schema.collections.insert(key.to_string(), collection);
}

fn sequenced(of: Option<movement_parser::ast::EdgeSequencing>) -> Option<movement_parser::catalog::types::EdgeSequencing> {
    use movement_parser::ast::EdgeSequencing as Written;
    use movement_parser::catalog::types::EdgeSequencing as Schema;
    of.map(|s| match s {
        Written::Arrival => Schema::Arrival,
        Written::Document => Schema::Document,
        Written::Chronological => Schema::Chronological,
    })
}

/// `shapeToSchema`: the declaration as the schema an adapter would publish.
/// A position's key is its path from the root (`Doc`, `Doc.file`); an unknown
/// annotation degrades to text rather than dropping the field.
pub fn shape_to_schema(decl: &ShapeDeclaration, resolve_declared: &dyn Fn(&str) -> Option<SchemaFieldType>) -> InstanceSchema {
    let mut schema = empty_schema();
    fn add(node: &ShapeNode, key: &str, schema: &mut InstanceSchema, resolve_declared: &dyn Fn(&str) -> Option<SchemaFieldType>) {
        let properties: JsMap<SchemaFieldType> = node
            .fields
            .iter()
            .map(|field| {
                let named = parse_field_type_name(Some(&field.type_)).or_else(|| resolve_declared(&field.type_)).unwrap_or(FieldType::Scalar(Scalar::Text));
                (field.name.clone(), if field.nullable == Some(true) { schema_maybe_absent(named) } else { named })
            })
            .collect();
        let edges: JsMap<EdgeSchema> = node
            .children
            .iter()
            .map(|child| {
                let mut edge = super::position::edge_schema_to(&format!("{key}.{}", child.name));
                edge.writable = Some(true);
                edge.sequenced = sequenced(child.sequenced);
                (child.name.clone(), edge)
            })
            .collect();
        put(schema, key, position_schema(properties, edges));
        for child in &node.children {
            add(child, &format!("{key}.{}", child.name), schema, resolve_declared);
        }
    }
    add(&decl.root, &decl.name, &mut schema, resolve_declared);
    schema
}

/// `inheritDeclaration`: `node X extends Y { … }` as the tree it stands for.
pub fn inherit_declaration(decl: &ShapeDeclaration, base: &ShapeDeclaration) -> ShapeDeclaration {
    let mut root = decl.root.clone();
    root.description = decl.root.description.clone().or_else(|| base.root.description.clone());
    root.fields = base.root.fields.iter().chain(&decl.root.fields).cloned().collect();
    root.children = base.root.children.iter().chain(&decl.root.children).cloned().collect();
    root.sequenced = None;
    ShapeDeclaration { name: decl.name.clone(), root, extends: None, exported: decl.exported.filter(|e| *e), span: decl.span }
}

/// `inheritSchema`: X's own schema with Y's folded under X's name.
pub fn inherit_schema(own: &InstanceSchema, name: &str, base_name: &str, base: &InstanceSchema) -> InstanceSchema {
    let rekey = |key: &str| inherited_key(key, name, base_name);
    let mut schema = empty_schema();
    for (key, position) in base.positions.iter() {
        let edges: JsMap<EdgeSchema> = position.edges.iter().map(|(edge, e)| (edge.clone(), EdgeSchema { target: rekey(&e.target), ..e.clone() })).collect();
        let mine = (key == base_name).then(|| own.positions.get(name)).flatten();
        let mut position = position.clone();
        position.properties = position.properties.iter().map(|(k, v)| (k.clone(), v.clone())).chain(mine.into_iter().flat_map(|m| m.properties.iter().map(|(k, v)| (k.clone(), v.clone())))).collect();
        position.edges = edges.iter().map(|(k, v)| (k.clone(), v.clone())).chain(mine.into_iter().flat_map(|m| m.edges.iter().map(|(k, v)| (k.clone(), v.clone())))).collect();
        put(&mut schema, &rekey(key), position);
    }
    for (key, position) in own.positions.iter() {
        if key != name {
            put(&mut schema, key, position.clone());
        }
    }
    schema
}

/// A base's type key as the declaration that extends it holds it.
fn inherited_key(key: &str, name: &str, base_name: &str) -> String {
    if key == base_name {
        name.to_string()
    } else if let Some(rest) = key.strip_prefix(&format!("{base_name}.")) {
        format!("{name}.{rest}")
    } else {
        key.to_string()
    }
}

/// `inherit_schema`'s fold of where each borrowed record field reads its
/// record: the base's under the keys it is folded in at, then X's own.
pub fn inherit_held_from(own: &HeldFrom, name: &str, base_name: &str, base: &HeldFrom) -> HeldFrom {
    let inherited = base.iter().map(|((key, field), origin)| ((inherited_key(key, name, base_name), field.clone()), origin.clone()));
    inherited.chain(own.iter().map(|(at, origin)| (at.clone(), origin.clone()))).collect()
}

/// A node declaration as its statement settles it: its schema, and where
/// each field that borrows a record field's type reads its record.
pub struct DeclaredSchema {
    pub schema: InstanceSchema,
    pub held_from: HeldFrom,
}

impl From<InstanceSchema> for DeclaredSchema {
    fn from(schema: InstanceSchema) -> Self {
        DeclaredSchema { schema, held_from: HeldFrom::new() }
    }
}

/// A declared node's own instance: its root is the position keyed by its name.
pub fn declared_instance(name: &str, declared: DeclaredSchema, symbol: crate::scope::SymbolId) -> InstanceRef {
    let DeclaredSchema { schema, held_from } = declared;
    Rc::new(Instance { name: name.to_string(), schema: Rc::new(schema), declared: Some(symbol), adapter: None, address: None, held_from })
}

/// A node declared where it is used (`extract(t, node D { … })`), as the
/// instance its fields are typed in: of no system, and no name to declare.
pub fn inline_instance(name: &str, declared: DeclaredSchema) -> InstanceRef {
    let DeclaredSchema { schema, held_from } = declared;
    Rc::new(Instance { name: name.to_string(), schema: Rc::new(schema), declared: None, adapter: None, address: None, held_from })
}

/// A schema handed over on its own, as the instance its record fields are
/// typed in: of no system and no declaration.
pub fn schema_instance(name: &str, schema: InstanceSchema) -> InstanceRef {
    Rc::new(Instance { name: name.to_string(), schema: Rc::new(schema), declared: None, adapter: None, address: None, held_from: HeldFrom::new() })
}

/// A record type a catalog describes by its fields alone, with no position
/// of its own (a refusal kind), as a declared node's instance is: one root
/// keyed by `name`, holding `properties`.
pub fn record_instance(name: &str, properties: JsMap<SchemaFieldType>, symbol: crate::scope::SymbolId) -> InstanceRef {
    let mut schema = empty_schema();
    put(&mut schema, name, position_schema(properties, JsMap::default()));
    declared_instance(name, schema.into(), symbol)
}

/// `declaredRootPosition`: the record `<X>` denotes — X's root.
pub fn declared_root_position(instance: &InstanceRef) -> Option<Position> {
    super::position::position_ref_in(instance, &instance.name)
}

/// `runBuiltLanding`: a declared node's records as they land on an
/// appendable edge of a node the run built.
pub fn run_built_landing(target: Position) -> Position {
    match target {
        Position::Position(mut p) => {
            p.run_built = true;
            Position::Position(p)
        }
        other => other,
    }
}

/// `describeShapeNode`: `<Message>`, or a nested node by its path (`<Message> → attachment`).
pub fn describe_shape_node(position: &str) -> String {
    let mut segments = position.split('.');
    let root = segments.next().unwrap_or("");
    std::iter::once(format!("<{root}>")).chain(segments.map(str::to_string)).collect::<Vec<_>>().join(" → ")
}

/// `surfaceNotEnumerated`: a position whose fields nobody listed.
pub fn surface_not_enumerated(position: Option<&PositionSchema>) -> bool {
    position.is_none_or(|p| p.open_properties == Some(true) || p.undescribed == Some(true) || p.pending == Some(true))
}

/// `SuppliedSurface`: what a supplied record offers, on both planes. A name
/// present with `None` is declared and untyped; an edge's landing is a
/// thunk, forced only when the required side asks.
pub struct Surface<'a> {
    pub properties: Vec<(String, Option<Ty>)>,
    pub edges: Vec<(String, Option<SurfaceThunk<'a>>)>,
}

/// An edge's landing surface, forced only when the required side asks.
pub type SurfaceThunk<'a> = Box<dyn Fn() -> Option<Surface<'a>> + 'a>;

/// `schemaSurface`: what a published schema offers at `position`, a record
/// field typed in `instance` as a walked record's is (`field_in`).
pub fn schema_surface<'a>(instance: &'a InstanceRef, position: &str) -> Option<Surface<'a>> {
    let schema = &instance.schema;
    let declared = schema.positions.get(position);
    if surface_not_enumerated(declared) {
        return None;
    }
    let declared = declared?;
    Some(Surface {
        properties: declared
            .properties
            .iter()
            .map(|(name, v)| (name.clone(), Some(field_in(instance, FieldOf { key: Some(position), holder: Some(declared), name, declared: v }))))
            .collect(),
        edges: declared
            .edges
            .iter()
            .map(|(name, edge)| {
                let target = edge.target.clone();
                let thunk: Option<SurfaceThunk<'a>> =
                    schema.positions.contains_key(&target).then(|| Box::new(move || schema_surface(instance, &target)) as SurfaceThunk<'a>);
                (name.clone(), thunk)
            })
            .collect(),
    })
}

/// `suppliedSurface`: a position's surface — a node a construct minted, or a
/// record of an enumerated schema.
pub fn supplied_surface(position: &Position) -> Option<Surface<'_>> {
    match position {
        Position::Local(local) => Some(local_surface(local)),
        Position::MaybeEmpty(of) => supplied_surface(of),
        Position::Position(p) => schema_surface(&p.instance, &p.position),
        _ => None,
    }
}

/// `extractSurface`: what an extracted node offers — each field as its
/// annotation types it (text where none is written), each child node an edge.
pub fn extract_surface(node: &ExtractNode) -> Option<Surface<'_>> {
    if node.declared {
        return None;
    }
    Some(Surface {
        properties: node.properties.iter().map(|(name, field)| (name.clone(), Some(field.explicit.clone().unwrap_or(Ty::Text)))).collect(),
        edges: node.children.iter().map(|(name, child)| (name.clone(), Some(Box::new(move || extract_surface(child)) as SurfaceThunk<'_>))).collect(),
    })
}

fn local_surface<'a>(local: &'a LocalNode) -> Surface<'a> {
    Surface {
        properties: local.reads.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
        edges: local
            .edges
            .iter()
            .flatten()
            .map(|(name, edge)| {
                let thunk = edge.target.as_ref().map(|target| Box::new(move || supplied_surface(target)) as SurfaceThunk<'a>);
                (name.clone(), thunk)
            })
            .collect(),
    }
}

/// `surfaceMisfit`: the first thing `supplied` lacks that the required
/// position declares, phrased for the author; `None` when it fits or when
/// either side has nothing to compare.
pub fn surface_misfit(supplied: Option<&Surface>, instance: &InstanceRef, position: &str, options: MisfitOptions) -> Option<String> {
    misfit_at(supplied, instance, position, options, "", &mut vec![])
}

/// `surface_misfit` at a position reached across declared edges, `seen` the
/// positions passed on the way there (each edge's target), so a cycle back
/// to one of them is not compared again.
pub fn surface_misfit_from(supplied: Option<&Surface>, instance: &InstanceRef, position: &str, options: MisfitOptions, mut seen: Vec<String>) -> Option<String> {
    misfit_at(supplied, instance, position, options, "", &mut seen)
}

/// How `surface_misfit` reads and phrases a misfit.
#[derive(Clone, Copy)]
pub struct MisfitOptions {
    /// A `T | absent` member may be missing outright (a graph literal's copy).
    pub absent_may_be_missing: bool,
}

/// A record field of the required side is typed in `instance`, as a walked
/// record's is (`field_in`).
fn misfit_at(supplied: Option<&Surface>, instance: &InstanceRef, position: &str, options: MisfitOptions, path: &str, seen: &mut Vec<String>) -> Option<String> {
    let required = instance.schema.positions.get(position);
    if surface_not_enumerated(required) {
        return None;
    }
    let required = required?;
    let supplied = supplied?;
    for (name, want) in required.properties.iter() {
        let Some((_, have)) = supplied.properties.iter().find(|(k, _)| k == name) else {
            if options.absent_may_be_missing && matches!(want, FieldType::Composite(Composite::MaybeAbsent { .. })) {
                continue;
            }
            return Some(format!("it has no {path}`{name}`"));
        };
        let Some(have) = have else { continue };
        let want = field_in(instance, FieldOf { key: Some(position), holder: Some(required), name, declared: want });
        if !field_assignable(have, &want) {
            return Some(format!("its {path}`{name}` is {}, not {}{}", spell_type(have), spell_type(&want), text_repair(have, &want)));
        }
    }
    for (name, edge) in required.edges.iter() {
        let Some((_, landing)) = supplied.edges.iter().find(|(k, _)| k == name) else { continue };
        if seen.contains(&edge.target) {
            continue;
        }
        let landed = landing.as_ref().and_then(|thunk| thunk());
        seen.push(edge.target.clone());
        let misfit = misfit_at(landed.as_ref(), instance, &edge.target, options, &format!("{name} → "), seen);
        seen.pop();
        if misfit.is_some() {
            return misfit;
        }
    }
    None
}

/// `textRepair`: how to write the text a number, a yes/no or a date should be.
pub fn text_repair(have: &Ty, want: &Ty) -> String {
    if !matches!(strip_absent(want), Ty::Text) {
        return String::new();
    }
    match strip_absent(have) {
        Ty::Number => " — write the text it should be: `NUMBER.TO_TEXT(…)`".to_string(),
        Ty::Boolean => format!(
            " — write the text it should be: `{}`",
            movement_parser::surface::phrase::spell_code("IF … THEN \"Yes\" ELSE \"No\" END")
        ),
        Ty::Date => " — write the text it should be: `Date.format(…, \"YYYY-MM-DD\")`".to_string(),
        Ty::Datetime => " — write the text it should be: `DateTime.toIso(…)`".to_string(),
        _ => String::new(),
    }
}

/// A `type` declaration's option set as a schema spells it.
pub fn schema_type_of(ty: &Ty) -> Option<SchemaFieldType> {
    let primitive = match ty {
        Ty::Enum { options, .. } => return Some(FieldType::Composite(Composite::Enum { options: options.clone(), open: None })),
        Ty::MaybeAbsent(of) => return schema_type_of(of).map(schema_maybe_absent),
        Ty::Text => "text",
        Ty::Number => "number",
        Ty::Boolean => "boolean",
        Ty::Date => "date",
        Ty::Datetime => "datetime",
        Ty::File => "file",
        Ty::Json => "json",
        _ => return None,
    };
    movement_parser::catalog::helpers::parse_field_type_name(Some(primitive))
}
