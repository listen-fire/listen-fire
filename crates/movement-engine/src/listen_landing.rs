//! Whether what landed fits the node a listen states it is
//! (`-[:Requests]-><Payment>`, or the settings form's `payload: <Payment>`):
//! one check, which listen-fire's host calls natively and the TypeScript
//! host through the wasm (`abi.rs` `landing_misfits`), held by both to the
//! cases in packages/engine-contracts/conformance/listen-landings.json.
//!
//! It sits beside the listen judge (crate::listen_judge) because it is the
//! same stage: a check of one arrival's record at the moment it lands, not a
//! static check of the program. The checker has typed the movement against
//! the same node, so a landing that fits is what the movement reads; one that
//! does not runs nothing. It reads the program's node, enum and import
//! statements, and each field by the type the check resolved for it where
//! the check is handed (PayloadScope); handed none, a field only a catalog
//! types stops the read.

use std::collections::HashMap;

use movement_parser::ast::{ALIAS_CHAIN_LIMIT, ImportSource, ParamTypeRef, Program, ShapeDeclaration, ShapeField, ShapeNode, Statement, ValueType, follow_aliases};
use movement_parser::catalog::types::{Composite, FieldType, Scalar};
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;

use crate::program::{Checked, DeclaringFile};

/// A listen's stated landing: the node, as a host checks what lands against
/// it before any run. As JSON (`landing_node`), a host reads it once per
/// program and checks each arrival against it without parsing the program
/// again; its shape is this module's own, read back only here.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeclaredPayload {
    pub name: String,
    node: PayloadNode,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PayloadNode {
    fields: Vec<PayloadField>,
    /// A nested node: the key holds an object, or a list of them.
    children: Vec<(String, PayloadNode)>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PayloadField {
    name: String,
    kind: ValueKind,
    nullable: bool,
}

/// What JSON a declared field's type takes.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) enum ValueKind {
    Text,
    Number,
    Boolean,
    /// One of a declared `type`'s values.
    OneOf(Vec<String>),
    /// `json`, a file, or a type the check does not read the JSON of: any value.
    Any,
}

impl ValueKind {
    pub(crate) fn of(written: &str, enums: &HashMap<String, Vec<String>>) -> ValueKind {
        match written.trim() {
            "text" | "date" | "datetime" => ValueKind::Text,
            "number" => ValueKind::Number,
            "boolean" => ValueKind::Boolean,
            other => enums.get(other.trim_matches('`')).map_or(ValueKind::Any, |options| ValueKind::OneOf(options.clone())),
        }
    }

    /// What JSON a value of the type the check resolved takes.
    pub(crate) fn of_type(typed: &FieldType) -> ValueKind {
        match typed {
            FieldType::Scalar(Scalar::Text | Scalar::Date | Scalar::Datetime) => ValueKind::Text,
            FieldType::Scalar(Scalar::Number) => ValueKind::Number,
            FieldType::Scalar(Scalar::Boolean) => ValueKind::Boolean,
            FieldType::Scalar(Scalar::File | Scalar::Json | Scalar::Absent | Scalar::Never) => ValueKind::Any,
            FieldType::Composite(Composite::Enum { options, open: None }) => ValueKind::OneOf(options.clone()),
            FieldType::Composite(Composite::Enum { open: Some(_), .. }) => ValueKind::Text,
            // A brand narrows the type for the checker; the value is its base's.
            FieldType::Composite(Composite::Branded { of, .. } | Composite::MaybeAbsent { of }) => ValueKind::of_type(of),
            FieldType::Composite(Composite::List { .. } | Composite::Tuple { .. } | Composite::Dict { .. } | Composite::Union { .. } | Composite::Owned { .. } | Composite::Record { .. }) => ValueKind::Any,
        }
    }

    pub(crate) fn describe(&self) -> String {
        match self {
            ValueKind::Text => "text".into(),
            ValueKind::Number => "a number".into(),
            ValueKind::Boolean => "a boolean".into(),
            ValueKind::OneOf(options) => format!("one of {}", options.iter().map(|o| movement_parser::catalog::written_type::string_literal(o)).collect::<Vec<_>>().join(", ")),
            ValueKind::Any => "any value".into(),
        }
    }

    pub(crate) fn fits(&self, value: &Json) -> bool {
        match (self, value) {
            (ValueKind::Any, _) => true,
            (ValueKind::Text, Json::String(_)) | (ValueKind::Number, Json::Number(_)) | (ValueKind::Boolean, Json::Bool(_)) => true,
            (ValueKind::OneOf(options), Json::String(s)) => options.contains(s),
            _ => false,
        }
    }
}

/// What a JSON value is, as a misfit names it.
pub(crate) fn json_kind(value: &Json) -> &'static str {
    match value {
        Json::String(_) => "text",
        Json::Number(_) => "a number",
        Json::Bool(_) => "a boolean",
        Json::Array(_) => "a list",
        Json::Object(_) => "an object",
        Json::Null => "null",
    }
}

/// The file a node is declared in, as a stated node's fields are read there.
struct Owner<'o, 'a> {
    scope: &'o FileScope<'a>,
    file: DeclaringFile,
    /// The declared node's own name, as a field it cannot type names it.
    node: &'o str,
    types: Option<&'o Checked>,
}

impl Owner<'_, '_> {
    /// What JSON `field` takes, and whether it may be absent.
    fn field_kind(&self, field: &ShapeField) -> Result<(ValueKind, bool), String> {
        if let Some(checked) = self.types {
            let (typed, absent) = checked.field_type(&self.file, self.node, field)?;
            return Ok((typed.as_ref().map_or(ValueKind::Any, ValueKind::of_type), absent));
        }
        let Some((kind, absent)) = source_kind(&field.type_, self.scope) else {
            return Err(format!(
                "the field '{}' of '{}' has a type only the check resolves, and the program was read without the check's types — save it again under this release so its types are kept",
                field.name, self.node
            ));
        };
        Ok((kind, absent || field.nullable == Some(true)))
    }
}

/// What JSON a node field's written type takes as the source alone decides
/// it, its `type`s followed, and whether one of them says the value may be
/// absent (`type Score = <number | null>`). None where only a catalog
/// decides it: a borrowed field, in place or by a `type`, or a system's
/// record.
fn source_kind(written: &str, scope: &FileScope<'_>) -> Option<(ValueKind, bool)> {
    fn value(written: &ValueType, absent: bool, scope: &FileScope<'_>, depth: usize) -> Option<(ValueKind, bool)> {
        match written {
            ValueType::Name { name, .. } => named(name, absent, scope, depth),
            ValueType::Nullable { of, .. } => value(of, true, scope, depth),
            ValueType::Choices { options, .. } => Some((ValueKind::OneOf(options.clone()), absent)),
            // A list, a record, a closure or a brand: no field takes one (the checker refuses it).
            ValueType::List { .. } | ValueType::Record { .. } | ValueType::Closure { .. } | ValueType::Branded { .. } => Some((ValueKind::Any, absent)),
            ValueType::RecordOf { .. } => None,
        }
    }
    fn named(name: &str, absent: bool, scope: &FileScope<'_>, depth: usize) -> Option<(ValueKind, bool)> {
        let name = name.trim().trim_matches('`');
        if movement_checker::families::nodes::is_borrowed_type(name) {
            return None;
        }
        match scope.alias(name).filter(|_| depth < ALIAS_CHAIN_LIMIT) {
            Some(ParamTypeRef::Name(reference)) if reference.hops_raw.is_none() && reference.field.is_none() && reference.position.is_none() => {
                named(&reference.graph, absent || reference.nullable == Some(true), scope, depth + 1)
            }
            Some(ParamTypeRef::Value(written)) => value(written, absent, scope, depth + 1),
            // A union of names the file declares: any value, as before.
            Some(ParamTypeRef::Union(union)) if union.members.iter().all(|member| member.hops_raw.is_none() && member.field.is_none() && member.position.is_none()) => {
                Some((ValueKind::Any, absent))
            }
            // A walk, an address, a borrowed field, a union with a system's record.
            Some(ParamTypeRef::Name(_) | ParamTypeRef::Union(_)) => None,
            None => Some((ValueKind::of(name, &scope.enums), absent)),
        }
    }
    named(written, false, scope, 0)
}

impl PayloadNode {
    fn of(node: &ShapeNode, base: Option<PayloadNode>, owner: &Owner<'_, '_>) -> Result<PayloadNode, String> {
        let mut out = base.unwrap_or(PayloadNode { fields: Vec::new(), children: Vec::new() });
        for field in &node.fields {
            out.fields.retain(|f| f.name != field.name);
            let (kind, nullable) = owner.field_kind(field)?;
            out.fields.push(PayloadField { name: field.name.clone(), kind, nullable });
        }
        for child in &node.children {
            out.children.retain(|(name, _)| *name != child.name);
            out.children.push((child.name.clone(), PayloadNode::of(child, None, owner)?));
        }
        Ok(out)
    }

    fn misfits(&self, value: &Json, path: &str, out: &mut Vec<String>) {
        let Json::Object(object) = value else {
            out.push(format!("{} is {}, not an object", if path.is_empty() { "the body" } else { path }, json_kind(value)));
            return;
        };
        let at = |name: &str| if path.is_empty() { format!("`{name}`") } else { format!("`{path}.{name}`") };
        for field in &self.fields {
            match object.get(&field.name) {
                None | Some(Json::Null) if field.nullable => {}
                None | Some(Json::Null) => out.push(format!("{} is missing ({})", at(&field.name), field.kind.describe())),
                Some(found) if !field.kind.fits(found) => out.push(format!("{} is {}, not {}", at(&field.name), json_kind(found), field.kind.describe())),
                Some(_) => {}
            }
        }
        for (name, child) in &self.children {
            let inner = if path.is_empty() { name.clone() } else { format!("{path}.{name}") };
            match object.get(name) {
                None | Some(Json::Null) => {}
                Some(Json::Array(items)) => items.iter().for_each(|item| child.misfits(item, &inner, out)),
                Some(found) => child.misfits(found, &inner, out),
            }
        }
    }
}

/// What one file declares for reading a stated node: its nodes, its enums,
/// and the names it imports from other files (local name to file and exported
/// name), as the checker's linker resolves them.
pub struct FileScope<'a> {
    shapes: HashMap<String, &'a ShapeDeclaration>,
    enums: HashMap<String, Vec<String>>,
    /// `type Score = <number | null>`: what each alias names.
    aliases: HashMap<String, &'a ParamTypeRef>,
    imports: HashMap<String, (String, String)>,
}

impl<'a> FileScope<'a> {
    pub fn of(program: &'a Program) -> FileScope<'a> {
        let mut scope = FileScope { shapes: HashMap::new(), enums: HashMap::new(), aliases: HashMap::new(), imports: HashMap::new() };
        for statement in &program.statements {
            match statement {
                Statement::Shape(shape) => {
                    scope.shapes.insert(shape.name.clone(), shape);
                }
                Statement::Type(declaration) => match &declaration.type_ {
                    Some(aliased) => _ = scope.aliases.insert(declaration.name.clone(), aliased),
                    None => _ = scope.enums.insert(declaration.name.clone(), declaration.options.clone()),
                },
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

    /// Whether the file imports `name` from another file.
    pub fn imports(&self, name: &str) -> bool {
        self.imported(name).is_some()
    }

    /// The file the file imports `name` from, and the name that file
    /// declares it by.
    pub(crate) fn imported(&self, name: &str) -> Option<(&str, &str)> {
        self.imports.get(name).map(|(path, original)| (path.as_str(), original.as_str()))
    }

    /// The type the alias `name` the file declares names.
    pub(crate) fn alias(&self, name: &str) -> Option<&'a ParamTypeRef> {
        self.aliases.get(name).copied()
    }

    /// The options of the `type` `name` the file declares.
    pub(crate) fn options(&self, name: &str) -> Option<&[String]> {
        self.enums.get(name).map(Vec::as_slice)
    }

    /// The node `name` as this file means it, and the file that declares it:
    /// its own (no path), or the one it imports it from (through any chain
    /// of imports), by its path.
    fn shape<'s>(&'s self, name: &str, scopes: &'s HashMap<String, FileScope<'a>>, hops: usize) -> Option<(&'a ShapeDeclaration, &'s FileScope<'a>, Option<&'s str>)> {
        if let Some(shape) = self.shapes.get(name) {
            return Some((shape, self, None));
        }
        // `type Dl = <Deal>`: the node itself.
        if let Some(named) = self.aliases.get(name).and_then(|aliased| aliased.plain_name()) {
            let end = follow_aliases(named, |at| self.aliases.get(*at).copied().and_then(ParamTypeRef::plain_name)).ok()?;
            return self.shape(end, scopes, hops + 1).filter(|_| hops < 16);
        }
        let (path, exported) = self.imports.get(name).filter(|_| hops < 16)?;
        let (shape, owner, at) = scopes.get(path)?.shape(exported, scopes, hops + 1)?;
        Some((shape, owner, at.or(Some(path.as_str()))))
    }
}

/// Where a stated node is read: the file that states it, the other files
/// by path (for a node it imports), and the check of the program, whose
/// types a field is read by when it is handed.
pub struct PayloadScope<'r, 'a> {
    pub scope: &'r FileScope<'a>,
    pub scopes: &'r HashMap<String, FileScope<'a>>,
    pub types: Option<&'r Checked>,
}

impl DeclaredPayload {
    /// The node `name` as `reading`'s file means it, a base it extends
    /// folded in. None when no such node is declared or imported (the
    /// checker refuses that listen); Err, why a field of it cannot be read.
    pub fn of(name: &str, reading: &PayloadScope<'_, '_>) -> Result<Option<DeclaredPayload>, String> {
        fn node(name: &str, scope: &FileScope<'_>, at: Option<&str>, reading: &PayloadScope<'_, '_>, depth: usize) -> Result<Option<PayloadNode>, String> {
            let Some((shape, scope, declared_at)) = scope.shape(name, reading.scopes, 0) else { return Ok(None) };
            let at = declared_at.or(at);
            let base = match shape.extends.as_ref().filter(|_| depth < 16) {
                Some(base) => node(&base.name, scope, at, reading, depth + 1)?,
                None => None,
            };
            let file = at.map_or(DeclaringFile::Root, |path| DeclaringFile::Library(path.to_string()));
            let owner = Owner { scope, file, node: &shape.name, types: reading.types };
            PayloadNode::of(&shape.root, base, &owner).map(Some)
        }
        let name = name.trim().trim_matches('`');
        Ok(node(name, reading.scope, None, reading, 0)?.map(|node| DeclaredPayload { name: name.to_string(), node }))
    }

    /// What of `landing` (a record's fields, or a body) does not fit the
    /// node, one line each; empty when it fits.
    pub fn misfits(&self, landing: &Json) -> Vec<String> {
        let mut out = Vec::new();
        self.node.misfits(landing, "", &mut out);
        out
    }
}

/// A node a listen states, as a host that keeps no catalog asks for it: the
/// single file that declares it (an embedded host's program imports from no
/// other file), and the check's `resolvedType` stamps of that file as its
/// answer gave them, which the host kept when it saved the program; none for
/// a program saved without them.
pub struct Stated<'s> {
    pub source: &'s str,
    pub node: &'s str,
    pub types: Option<&'s Json>,
}

/// The node `stated` names, each field typed by the types handed with it,
/// else as the source alone decides it. Err for a source that does not
/// parse, types that do not fit it, no such node, or, handed no types, a
/// field only the check types.
pub fn landing_node(stated: &Stated<'_>) -> Result<DeclaredPayload, String> {
    let program = movement_parser::stmt::parse_program(stated.source, false).map_err(|e| format!("the source does not parse: {}", e.message))?;
    let file = crate::program::File::of_parse(stated.source, program);
    let checked = match stated.types {
        Some(types) => Some(crate::program::join_check(file.clone(), &serde_json::json!({ "diagnostics": [], "stamps": types })).map_err(|e| format!("the types handed with the source do not fit it: {e}"))?),
        None => None,
    };
    let reading = PayloadScope { scope: &FileScope::of(&file.program), scopes: &HashMap::new(), types: checked.as_ref() };
    DeclaredPayload::of(stated.node, &reading)?.ok_or_else(|| format!("the source declares no node {}", stated.node))
}

/// The node `stated` names (`landing_node`), and what of `landing` does not
/// fit it.
pub fn landing_misfits(stated: &Stated<'_>, landing: &Json) -> Result<(DeclaredPayload, Vec<String>), String> {
    let declared = landing_node(stated)?;
    let misfits = declared.misfits(landing);
    Ok((declared, misfits))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// The cases both hosts' checks are held to.
    const CASES: &str = include_str!("../../../packages/engine-contracts/conformance/listen-landings.json");

    /// `node` as `source` declares it, handed no check's types.
    fn untyped<'s>(source: &'s str, node: &'s str) -> Stated<'s> {
        Stated { source, node, types: None }
    }

    #[test]
    fn landing_misfits_matches_the_shared_table_of_cases() {
        let table: Json = serde_json::from_str(CASES).unwrap();
        let cases = table["cases"].as_array().unwrap();
        assert!(!cases.is_empty());
        for case in cases {
            let name = case["case"].as_str().unwrap();
            let source = table["sources"][case["source"].as_str().unwrap()].as_str().unwrap_or_else(|| panic!("{name}: no such source"));
            let (declared, misfits) = landing_misfits(&untyped(source, case["node"].as_str().unwrap()), &case["landing"]).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!(json!({ "node": declared.name, "misfits": misfits }), json!({ "node": case["named"], "misfits": case["misfits"] }), "{name}");
        }
    }

    #[test]
    fn a_node_imported_from_another_file_is_read_with_its_own_files_base_and_enum() {
        let types = "type Currency = <\"usd\" | \"eur\">\nexport node Charge {\n  id: <text>\n}\nexport node Payment extends Charge {\n  amount: <number>\n  currency: <Currency>\n}\n";
        let hooks = "import { Payment as Paid } from \"types\"\nfunction paid(e: <Paid>) {\n}\n";
        let (types, hooks) = (movement_parser::stmt::parse_program(types, false).unwrap(), movement_parser::stmt::parse_program(hooks, false).unwrap());
        let scopes: HashMap<String, FileScope<'_>> = [("types".to_string(), FileScope::of(&types)), ("hooks".to_string(), FileScope::of(&hooks))].into_iter().collect();
        let paid = DeclaredPayload::of("Paid", &PayloadScope { scope: &scopes["hooks"], scopes: &scopes, types: None }).unwrap().unwrap();
        assert_eq!(paid.name, "Paid");
        assert!(paid.misfits(&json!({ "id": "p", "amount": 1, "currency": "usd" })).is_empty());
        assert_eq!(
            paid.misfits(&json!({ "amount": "1", "currency": "gbp" })),
            ["`id` is missing (text)", "`amount` is text, not a number", "`currency` is text, not one of \"usd\", \"eur\""],
        );
        assert!(scopes["hooks"].imports("Paid") && !scopes["types"].imports("Paid"));
        assert!(DeclaredPayload::of("Paid", &PayloadScope { scope: &scopes["hooks"], scopes: &HashMap::new(), types: None }).unwrap().is_none(), "an import whose file is not in the set names no node");
    }

    /// What a landing reads a field as from the source alone, handed no
    /// check's types (`landing_node` of a program saved before 0.18.2), for
    /// each form a node's field type takes: what the text decides is read as
    /// before; a field whose type only a catalog decides (a borrowed field,
    /// in place, by a `type`, or by a `type` of one) stops the read, naming
    /// the node and the field, rather than read as any value where the check
    /// says a choice. With the check's types handed, every row reads as the
    /// check typed it (written_types_tests).
    #[test]
    fn a_landing_reads_each_form_of_a_field_type_from_the_source_alone() {
        let prelude = "type Kind = <\"A\" | \"B\">\ntype T = <text>\ntype S = <pipeline-[:Deals]->.Stage>\n\
            type A = <pipeline-[b:Bases WHERE b.Name == \"Ops\"]->-[:Deals]->.Stage>\ntype SS = <S>\ntype K2 = <Kind>\n\
            type N = <pipeline-[:Deals]->.Stage | null>\nnode Note {\n  Text: <text>\n}\n";
        let stops = || Err("the field 'Stage' of 'Found' has a type only the check resolves, and the program was read without the check's types — save it again under this release so its types are kept".to_string());
        // (form, the landing's kind and whether it may be absent, or why the read stops)
        let rows: [(&str, Result<(&str, bool), String>); 12] = [
            ("text", Ok(("text", false))),
            ("Kind", Ok(("one of \"A\", \"B\"", false))),
            ("Note", Ok(("any value", false))),
            ("pipeline-[:Deals]->.Stage", stops()),
            ("T", Ok(("text", false))),
            ("S", stops()),
            ("A", stops()),
            ("SS", stops()),
            ("K2", Ok(("one of \"A\", \"B\"", false))),
            ("text | null", Ok(("text", true))),
            ("S | null", stops()),
            ("N", stops()),
        ];
        for (written, read) in rows {
            let declared = landing_node(&untyped(&format!("{prelude}node Found {{\n  Stage: <{written}>\n}}\n"), "Found"));
            let landed = declared.map(|declared| (declared.node.fields[0].kind.describe(), declared.node.fields[0].nullable));
            assert_eq!(landed, read.map(|(kind, absent)| (kind.to_string(), absent)), "<{written}>");
        }
    }

    /// `type Dl = <Deal>` is the node a listen's landing states, as `Deal` is.
    #[test]
    fn an_alias_of_a_node_is_the_node_a_landing_is_read_as() {
        let source = "node Deal {\n  name: <text>\n}\ntype Dl = <Deal>\ntype Dl2 = <Dl>\ntype N = <number>\n";
        let (named, aliased) = (landing_misfits(&untyped(source, "Deal"), &json!({ "name": 1 })).unwrap(), landing_misfits(&untyped(source, "Dl2"), &json!({ "name": 1 })).unwrap());
        assert_eq!(aliased.1, named.1);
        assert_eq!(aliased.1, ["`name` is a number, not text"]);
        assert!(landing_misfits(&untyped(source, "N"), &json!({})).unwrap_err().contains("no node"), "an alias of what is no node names none");
    }

    #[test]
    fn a_source_that_does_not_parse_or_declares_no_such_node_is_refused() {
        assert!(landing_misfits(&untyped("node {", "Payment"), &json!({})).unwrap_err().starts_with("the source does not parse: "));
        assert_eq!(landing_misfits(&untyped("node Charge {\n  id: <text>\n}\n", "Payment"), &json!({})).unwrap_err(), "the source declares no node Payment");
    }
}
