//! A declared node as the engine reads it when data arrives for it at a
//! fire (movement-engine `listen_landing.rs`, `DeclaredPayload::of`,
//! `PayloadNode::of`, `ValueKind::of`): each field's kind and whether it may
//! be missing, each nested node, `extends` folded in, a node imported from
//! another file read with that file's option sets. Read from the written
//! text, not the checker's schema: the checker reads a field type it does
//! not know as text, the engine as any value. The two must change together.

use std::collections::HashMap;
use std::rc::Rc;

use movement_parser::ast::{ImportSource, Program, ShapeDeclaration, ShapeNode, Statement};
use movement_parser::util::form::form_of_text;

/// What JSON a declared field takes (the engine's `ValueKind`). Two are
/// equal where the engine reads them alike: an option set by its options,
/// whatever its name.
#[derive(PartialEq)]
pub(crate) enum Kind {
    /// Any string: `text`, `date` and `datetime` alike.
    Text,
    Number,
    Boolean,
    OneOf(Vec<String>),
    /// `json`, a file, a brand, or any type the kinds do not name. The
    /// written type is kept for comparing two: the engine reads them alike,
    /// the checker (which holds a system's record to the node) may not.
    Any(String),
}

impl Kind {
    fn of(written: &str, enums: &HashMap<String, Vec<String>>) -> Kind {
        match written.trim() {
            "text" | "date" | "datetime" => Kind::Text,
            "number" => Kind::Number,
            "boolean" => Kind::Boolean,
            other => enums.get(other.trim_matches('`')).map_or_else(|| Kind::Any(other.to_string()), |options| Kind::OneOf(options.clone())),
        }
    }
}

#[derive(PartialEq)]
pub(crate) struct NodeKinds {
    /// The node's own name: a parameter retyped to another node is a change.
    pub name: String,
    /// Each field as written (name, type, may be missing), `extends` folded
    /// in, exactly as parsed. None where any field (or nested node's field)
    /// names a type declared elsewhere (a node, a `type`, an import, a brand,
    /// a type borrowed from a system): such a node has no exact reading, for
    /// a record of a system meets it by the declared types, not by kinds.
    pub written: Option<Vec<(String, String, bool)>>,
    /// Each field: its name, its kind, and whether it may be missing or null.
    pub fields: Vec<(String, Kind, bool)>,
    /// Each nested node: a key that holds an object, or a list of them.
    pub children: Vec<(String, NodeKinds)>,
}

/// One file's nodes, option sets and file imports (the engine's `FileScope`).
struct Scope {
    shapes: HashMap<String, ShapeDeclaration>,
    enums: HashMap<String, Vec<String>>,
    imports: HashMap<String, (String, String)>,
}

impl Scope {
    fn of(program: &Program) -> Scope {
        let mut scope = Scope { shapes: HashMap::new(), enums: HashMap::new(), imports: HashMap::new() };
        for statement in &program.statements {
            match statement {
                Statement::Shape(shape) => {
                    scope.shapes.insert(shape.name.clone(), shape.clone());
                }
                Statement::Type(declaration) if declaration.type_.is_none() => {
                    scope.enums.insert(declaration.name.clone(), declaration.options.clone());
                }
                Statement::Import(import) => {
                    if let ImportSource::File { path } = &import.source {
                        for name in &import.names {
                            scope.imports.insert(name.alias.clone().unwrap_or_else(|| name.name.clone()), (path.clone(), name.name.clone()));
                        }
                    }
                }
                _ => {}
            }
        }
        scope
    }
}

/// The node `name` as `program` reads it; `library`, another file's text by
/// its path. None where the node, a base it extends, or a file on the way
/// does not resolve: the engine refuses every fire to such a parameter
/// (`fire.rs`, `unresolved_node`), where the checker may have typed it
/// otherwise, so the comparison counts such a fire unjudged.
pub(crate) fn node_kinds(name: &str, program: &Program, library: &dyn Fn(&str) -> Option<String>) -> Option<NodeKinds> {
    node(name.trim().trim_matches('`'), &Rc::new(Scope::of(program)), library, 0)
}

fn node(name: &str, scope: &Rc<Scope>, library: &dyn Fn(&str) -> Option<String>, depth: usize) -> Option<NodeKinds> {
    let (shape, owner) = shape(scope, name, library, 0)?;
    let base = match &shape.extends {
        None => None,
        Some(base) if depth < 16 => Some(node(&base.name, &owner, library, depth + 1)?),
        Some(_) => return None,
    };
    let mut kinds = of(&shape.root, base, &owner);
    kinds.name = shape.name.clone();
    Some(kinds)
}

/// The scalar types the language itself names; a field written as one of
/// these refers to nothing declared elsewhere (unless the file redeclares
/// the name, which is then a declaration).
fn is_built_in(written: &str, scope: &Scope) -> bool {
    matches!(written, "text" | "number" | "boolean" | "date" | "datetime" | "file" | "json") && !scope.shapes.contains_key(written) && !scope.enums.contains_key(written) && !scope.imports.contains_key(written)
}

/// `FileScope::shape`: the declaration and the file that declares it.
fn shape(scope: &Rc<Scope>, name: &str, library: &dyn Fn(&str) -> Option<String>, hops: usize) -> Option<(ShapeDeclaration, Rc<Scope>)> {
    if let Some(shape) = scope.shapes.get(name) {
        return Some((shape.clone(), scope.clone()));
    }
    let (path, exported) = scope.imports.get(name).filter(|_| hops < 16)?;
    let program = movement_parser::stmt::parse_program(&form_of_text(&library(path)?), false).ok()?;
    shape(&Rc::new(Scope::of(&program)), exported, library, hops + 1)
}

/// `PayloadNode::of`: a field or nested node the base declares is replaced
/// by one of the same name.
fn of(node: &ShapeNode, base: Option<NodeKinds>, scope: &Scope) -> NodeKinds {
    let enums = &scope.enums;
    let mut out = base.unwrap_or(NodeKinds { name: node.name.clone(), written: Some(Vec::new()), fields: Vec::new(), children: Vec::new() });
    for field in &node.fields {
        out.fields.retain(|(name, ..)| *name != field.name);
        out.fields.push((field.name.clone(), Kind::of(&field.type_, enums), field.nullable == Some(true)));
        let exact = is_built_in(&field.type_, scope).then(|| (field.name.clone(), field.type_.clone(), field.nullable == Some(true)));
        out.written = out.written.take().and_then(|mut written| {
            written.retain(|(name, ..)| *name != field.name);
            written.push(exact?);
            Some(written)
        });
    }
    for child in &node.children {
        out.children.retain(|(name, _)| *name != child.name);
        let nested = of(child, None, scope);
        if nested.written.is_none() {
            out.written = None;
        }
        out.children.push((child.name.clone(), nested));
    }
    out
}
