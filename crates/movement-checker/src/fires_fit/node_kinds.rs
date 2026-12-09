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
                Statement::Type(declaration) => {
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
    Some(of(&shape.root, base, &owner.enums))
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
fn of(node: &ShapeNode, base: Option<NodeKinds>, enums: &HashMap<String, Vec<String>>) -> NodeKinds {
    let mut out = base.unwrap_or(NodeKinds { fields: Vec::new(), children: Vec::new() });
    for field in &node.fields {
        out.fields.retain(|(name, ..)| *name != field.name);
        out.fields.push((field.name.clone(), Kind::of(&field.type_, enums), field.nullable == Some(true)));
    }
    for child in &node.children {
        out.children.retain(|(name, _)| *name != child.name);
        out.children.push((child.name.clone(), of(child, None, enums)));
    }
    out
}
