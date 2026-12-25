//! A declared node as the engine reads it when data arrives for it at a
//! fire (movement-engine `listen_landing.rs`, `DeclaredPayload::of`,
//! `PayloadNode::of`, `Owner::field_kind`, `ValueKind::of_type`): each
//! field's kind and whether it may be missing, each nested node, `extends`
//! folded in, a node imported from another file read in that file. A
//! field's kind is read from the type the check resolved for it, the
//! `resolvedType` stamp the run reads (crate::answer), so the comparison
//! and the run hold a fire to one resolution. The two must change together.

use std::collections::HashMap;
use std::rc::Rc;

use movement_parser::ast::{ImportSource, Program, ShapeDeclaration, ShapeField, ShapeNode, Statement};
use movement_parser::catalog::types::{Composite, FieldType, Scalar};
use movement_parser::util::form::form_of_text;

use crate::checker::Checker;

/// What JSON a declared field takes (the engine's `ValueKind`). Two are
/// equal where the engine reads them alike: an option set by its options,
/// whatever its name.
#[derive(PartialEq)]
pub(crate) enum Kind {
    /// Any string: `text`, `date`, `datetime` and an open option set alike.
    Text,
    Number,
    Boolean,
    OneOf(Vec<String>),
    /// `json`, a file, or a type whose JSON the engine does not read. The
    /// written type is kept for comparing two: the engine reads them alike,
    /// the checker (which holds a system's record to the node) may not.
    Any(String),
}

impl Kind {
    /// `ValueKind::of_type`: what JSON a value of the type the check
    /// resolved takes; `written`, the field's type as written.
    fn of(typed: &FieldType, written: &str) -> Kind {
        match typed {
            FieldType::Scalar(Scalar::Text | Scalar::Date | Scalar::Datetime) => Kind::Text,
            FieldType::Scalar(Scalar::Number) => Kind::Number,
            FieldType::Scalar(Scalar::Boolean) => Kind::Boolean,
            FieldType::Scalar(Scalar::File | Scalar::Json | Scalar::Absent | Scalar::Never) => Kind::Any(written.to_string()),
            FieldType::Composite(Composite::Enum { options, open: None }) => Kind::OneOf(options.clone()),
            FieldType::Composite(Composite::Enum { open: Some(_), .. }) => Kind::Text,
            FieldType::Composite(Composite::Branded { of, .. } | Composite::MaybeAbsent { of }) => Kind::of(of, written),
            FieldType::Composite(Composite::List { .. } | Composite::Tuple { .. } | Composite::Dict { .. } | Composite::Union { .. } | Composite::Owned { .. } | Composite::Record { .. }) => {
                Kind::Any(written.to_string())
            }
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

/// A text as its own check read it: the program, another file's text by its
/// path, and the check of the program, whose stamps cover the files it imports.
pub(crate) struct Reading<'r, 'c> {
    pub program: &'r Program,
    pub library: &'r dyn Fn(&str) -> Option<String>,
    pub checker: &'r Checker<'c>,
}

/// One file's nodes, option sets and file imports (the engine's
/// `FileScope`), and its path (none: the program checked).
struct Scope {
    path: Option<String>,
    shapes: HashMap<String, ShapeDeclaration>,
    enums: HashMap<String, Vec<String>>,
    imports: HashMap<String, (String, String)>,
}

impl Scope {
    fn of(program: &Program, path: Option<String>) -> Scope {
        let mut scope = Scope { path, shapes: HashMap::new(), enums: HashMap::new(), imports: HashMap::new() };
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

/// The node `name` as `reading`'s program reads it. None where the node, a
/// base it extends, or a file on the way does not resolve, or the check
/// typed one of its fields as nothing: the engine refuses every fire to
/// such a parameter (`fire.rs`, `unresolved_node`; `Checked::field_type`),
/// where the checker may have typed it otherwise, so the comparison counts
/// such a fire unjudged.
pub(crate) fn node_kinds(name: &str, reading: &Reading<'_, '_>) -> Option<NodeKinds> {
    node(name.trim().trim_matches('`'), &Rc::new(Scope::of(reading.program, None)), reading, 0)
}

fn node(name: &str, scope: &Rc<Scope>, reading: &Reading<'_, '_>, depth: usize) -> Option<NodeKinds> {
    let (shape, owner) = shape(scope, name, reading, 0)?;
    let base = match &shape.extends {
        None => None,
        Some(base) if depth < 16 => Some(node(&base.name, &owner, reading, depth + 1)?),
        Some(_) => return None,
    };
    let mut kinds = of(&shape.root, base, &owner, reading.checker)?;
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
fn shape(scope: &Rc<Scope>, name: &str, reading: &Reading<'_, '_>, hops: usize) -> Option<(ShapeDeclaration, Rc<Scope>)> {
    if let Some(shape) = scope.shapes.get(name) {
        return Some((shape.clone(), scope.clone()));
    }
    let (path, exported) = scope.imports.get(name).filter(|_| hops < 16)?;
    let program = movement_parser::stmt::parse_program(&form_of_text(&(reading.library)(path)?), false).ok()?;
    shape(&Rc::new(Scope::of(&program, Some(path.clone()))), exported, reading, hops + 1)
}

/// `Checked::field_type`: the field's kind by the type the check resolved
/// for it in its own file, and whether it may be absent. None where the
/// check stamped no type there (it refused the field's type).
fn field_kind(field: &ShapeField, scope: &Scope, checker: &Checker<'_>) -> Option<(Kind, bool)> {
    let written = field.type_.trim();
    Some(match checker.resolved_type(scope.path.as_deref(), field.span)? {
        None => (Kind::Any(written.to_string()), field.nullable == Some(true)),
        Some(FieldType::Composite(Composite::MaybeAbsent { of })) => (Kind::of(of, written), true),
        Some(typed) => (Kind::of(typed, written), field.nullable == Some(true)),
    })
}

/// `PayloadNode::of`: a field or nested node the base declares is replaced
/// by one of the same name.
fn of(node: &ShapeNode, base: Option<NodeKinds>, scope: &Scope, checker: &Checker<'_>) -> Option<NodeKinds> {
    let mut out = base.unwrap_or(NodeKinds { name: node.name.clone(), written: Some(Vec::new()), fields: Vec::new(), children: Vec::new() });
    for field in &node.fields {
        out.fields.retain(|(name, ..)| *name != field.name);
        let (kind, absent) = field_kind(field, scope, checker)?;
        out.fields.push((field.name.clone(), kind, absent));
        let exact = is_built_in(&field.type_, scope).then(|| (field.name.clone(), field.type_.clone(), field.nullable == Some(true)));
        out.written = out.written.take().and_then(|mut written| {
            written.retain(|(name, ..)| *name != field.name);
            written.push(exact?);
            Some(written)
        });
    }
    for child in &node.children {
        out.children.retain(|(name, _)| *name != child.name);
        let nested = of(child, None, scope, checker)?;
        if nested.written.is_none() {
            out.written = None;
        }
        out.children.push((child.name.clone(), nested));
    }
    Some(out)
}
