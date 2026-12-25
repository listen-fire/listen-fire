//! A condition's `IS <type>` test (run.ts `evaluateIsTest`): is this
//! subject's runtime kind the one named? Decided from what the run holds —
//! the event's seeded position, a handle's graph and type, a landed
//! record's stamp, a declared node's structure — and, for a test whose hop
//! has a WHERE, the record's own fields, read as a walk reads them.
//!
//! Where the kind is not knowable (an undiscriminated event, a record its
//! system returned unstamped, a field the WHERE reads that its module could
//! not read) the run fails rather than pick a branch. A declared
//! node is compared structurally (checker/conformance.ts `surfaceMisfit`)
//! for a subject whose structure is its own entries — a node the run built,
//! an extracted entity; a record whose structure is a schema's types (the
//! subject itself, or one a node's edge holds) is compared by the checker's
//! assignability, asked of the host (`check.compatible`), which this engine
//! does not carry.

use std::cell::RefCell;
use std::rc::Rc;

use movement_checker::types::position::{TypeName, type_landed_by, type_name_in};
use movement_parser::ast::follow_aliases;
use movement_parser::catalog::types::InstanceSchema;
use movement_parser::lowering::condition::IsType;
use movement_parser::lowering::expression::{EdgeStep, Expression, TraversalStep};

use crate::bindings::{Binding, Landed, Node, Scope, ShapeBinding};
use crate::extract::emission::Emission;
use crate::js::Js;
use crate::run::{Failure, Run};

impl Run<'_> {
    /// `x IS <g-[a:T WHERE …]->>` asks whether `x` is a record the same walk
    /// would land on: the type its one hop lands on is `x`'s, and the hop's
    /// WHERE holds on `x`'s own fields, decided as a walk decides it.
    pub(crate) async fn is_test(&self, subject_raw: &str, type_: &IsType, scope: &Rc<Scope>, span: &Js) -> Result<bool, Failure> {
        let type_ = &self.is_type_in_place(type_, scope);
        let name = crate::js::trim(subject_raw);
        if !bare_ident(name) {
            return Ok(false);
        }
        let (Some(subject), Some(graph)) = (scope.resolve(name), scope.resolve(&type_.graph)) else { return Ok(false) };
        if let Binding::Shape(shape) = &graph
            && type_.hops_raw.is_none()
        {
            return self.declared_node_test(name, &subject, shape, scope).await;
        }
        let graph_named = |instance: &str| matches!(&graph, Binding::Instance(i) if i.name == instance);
        let schema = match &graph {
            Binding::Instance(instance) => instance.schema.as_ref(),
            _ => None,
        };
        let hop = match &type_.hops_raw {
            Some(hops) => Some(one_hop(hops).ok_or_else(|| Failure::unsupported(&format!("the type test '<{}{}>'", type_.graph, hops.trim()), "a type test walks one hop off its system"))?),
            None => None,
        };
        // The two sides are read by different rules: the written type is
        // program text, read as the checker reads it (a hop by the type it
        // lands on); the stamp is the module's, a key first.
        let is_written = |stamp: &str| -> Result<bool, Failure> {
            let written = match &hop {
                Some(hop) => written_key(schema, &hop.edge_type_id, &type_.graph, type_landed_by)?,
                None => match type_.position.as_deref() {
                    Some(position) => written_key(schema, position, &type_.graph, type_name_in)?,
                    None => return Ok(true),
                },
            };
            Ok(is_of(schema, &written, &crate::stamp::stamp_key(schema, stamp)?))
        };
        let stamp = match &subject {
            Binding::Event => {
                let Some(source) = self.source.borrow().clone() else { return Ok(false) };
                if !graph_named(&source.instance_name) {
                    return Ok(false);
                }
                if type_.position.is_none() && hop.is_none() {
                    return Ok(true);
                }
                let Some(record_type) = &source.position.record_type else { return Err(undiscriminated(name, UNDISCRIMINATED_EVENT)) };
                record_type.clone()
            }
            Binding::Handle(handle) => {
                if !graph_named(&handle.graph.name) {
                    return Ok(false);
                }
                handle.target_type.clone()
            }
            Binding::Landed(landed) => {
                if !graph_named(&landed.read.graph.name) {
                    return Ok(false);
                }
                let Some(record_type) = crate::traverse::record_type(&landed.position()) else { return Err(undiscriminated(name, UNSTAMPED_LANDING)) };
                record_type
            }
            _ => return Ok(false),
        };
        if !is_written(&stamp)? {
            return Ok(false);
        }
        let Some((hop, filter)) = hop.as_ref().and_then(|hop| hop.expression_filter.as_deref().map(|filter| (hop, filter))) else { return Ok(true) };
        let (record, _) = self.walk_start(name, &subject).await?;
        // A conjunct at a time, as a walk decides a WHERE: a false one ends
        // it before a field only a later one reads is asked for.
        for conjunct in crate::unique::and_conjuncts(filter) {
            if let Some(field) = unread_field(conjunct, hop, &record) {
                let reason = format!("{} could not read '{field}' of it, which this test's WHERE reads", record.read.adapter_type);
                return Err(undiscriminated(name, &reason));
            }
            if !self.hop_keeps(conjunct, hop, record.clone(), scope, span).await? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// `evaluateDeclaredNodeTest`: does the subject carry everything the
    /// declaration declares? A subject that is no record is an ordinary
    /// false.
    async fn declared_node_test(&self, name: &str, subject: &Binding, declared: &ShapeBinding, scope: &Scope) -> Result<bool, Failure> {
        let supplied = match subject {
            Binding::Node(node) => Surface::Node(node.clone()),
            Binding::Extracted { emission, .. } => Surface::Emission(emission.clone()),
            // A record a system describes is compared by its record type's
            // schema, with the checker's own assignability (`check.compatible`).
            Binding::Event => {
                let source = self.source.borrow().clone();
                let instance = self.source_instance.borrow().clone();
                let Some(record_type) = source.as_ref().and_then(|s| s.position.record_type.clone()) else { return Err(undiscriminated(name, UNDISCRIMINATED_EVENT)) };
                return self.typed_record_fits(name, instance.as_ref().and_then(|i| i.schema.as_ref()), &record_type, declared).await;
            }
            Binding::Handle(handle) => return self.typed_record_fits(name, handle.graph.schema.as_ref(), &handle.target_type, declared).await,
            Binding::Landed(landed) => {
                let Some(record_type) = crate::traverse::record_type(&landed.position()) else { return Err(undiscriminated(name, UNSTAMPED_LANDING)) };
                // The graph the landing was yielded from (`graphSchemaOf`).
                let schema = landed.read.graph.schema.clone();
                return self.typed_record_fits(name, schema.as_ref(), &record_type, declared).await;
            }
            _ => return Ok(false),
        };
        let required = self.required_shape(declared)?;
        Ok(!self.misfits(&supplied, &required, declared, &[], scope).await?)
    }

    /// `surfaceMisfit` over a synthesised subject: a field the declaration
    /// requires and the subject lacks is a misfit; an edge the subject lacks
    /// is the empty set, and an edge it has is compared at its first
    /// landing. `path` is the declared edges walked from the declaration's
    /// root to `required`. A landing that is a system's record is compared by
    /// its record type's schema at that place in the declaration, by the
    /// checker (`check.compatible`); one whose kind or structure the run
    /// cannot see is the comparator's ordinary unknown, and fits
    /// (`subjectSurface` gives no surface below the root).
    async fn misfits(&self, supplied: &Surface, required: &Required, declaration: &ShapeBinding, path: &[String], scope: &Scope) -> Result<bool, Failure> {
        if required.fields.iter().any(|field| !supplied.has_property(field)) {
            return Ok(true);
        }
        for (name, child) in &required.children {
            let Some(landing) = supplied.edge(name) else { continue };
            let mut below = path.to_vec();
            below.push(name.clone());
            let inner = match landing {
                Some(Binding::Node(node)) => Surface::Node(node),
                Some(Binding::Extracted { emission, .. }) => Surface::Emission(emission),
                Some(record @ (Binding::Event | Binding::Landed(_) | Binding::Handle(_))) => {
                    if !self.nested_record_fits(&record, declaration, &below).await? {
                        return Ok(true);
                    }
                    continue;
                }
                // Nothing landed, or no record: nothing to compare, which fits.
                _ => continue,
            };
            if Box::pin(self.misfits(&inner, child, declaration, &below, scope)).await? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// A system's record a synthesised node's edge holds, against the
    /// declaration's node at `path` (`subjectSurface` then `surfaceMisfit`
    /// across the edge): a record of no known type, or one no schema
    /// enumerates, fits.
    async fn nested_record_fits(&self, record: &Binding, declaration: &ShapeBinding, path: &[String]) -> Result<bool, Failure> {
        let (schema, record_type) = match record {
            Binding::Event => {
                let source = self.source.borrow().clone();
                let instance = self.source_instance.borrow().clone();
                (instance.and_then(|i| i.schema.clone()), source.and_then(|s| s.position.record_type.clone()))
            }
            Binding::Handle(handle) => (handle.graph.schema.clone(), Some(handle.target_type.clone())),
            Binding::Landed(landed) => {
                let schema = landed.read.graph.schema.clone();
                (schema, crate::traverse::record_type(&landed.position()))
            }
            _ => return Ok(true),
        };
        let (Some(schema), Some(record_type)) = (schema, record_type) else { return Ok(true) };
        let answer = self.ask_compatible(&schema, &record_type, declaration, path).await?;
        if answer.get("undescribed").is_some() {
            return Ok(true);
        }
        compatible_fits(&answer)
    }

    /// `check.compatible` of the declaration, in the file that declares it,
    /// for the type the record's stamp `record_type` names (crate::stamp):
    /// the checker reads the type it is sent as a key.
    async fn ask_compatible(&self, schema: &movement_parser::catalog::types::InstanceSchema, record_type: &str, declaration: &ShapeBinding, path: &[String]) -> Result<serde_json::Value, Failure> {
        let record_type = &crate::stamp::stamp_key(Some(schema), record_type)?;
        let schema = serde_json::to_value(schema).map_err(|e| Failure::engine("MOVENG_RUNTIME", e.to_string()))?;
        let file = match &declaration.declared.file {
            crate::program::DeclaringFile::Library(path) => Some(path.as_str()),
            crate::program::DeclaringFile::Root => None,
        };
        let name = declaration.declared.declaration.name.as_str();
        let request = crate::host::check::compatible(&self.input.source, file, name, schema, record_type, path);
        Ok(self.ask(request).await?.unwrap_or(serde_json::Value::Null))
    }

    /// `positionSurface` then `surfaceMisfit`, asked of the checker: a
    /// schema that enumerates nothing at the record's type is "can't tell".
    async fn typed_record_fits(&self, name: &str, schema: Option<&movement_parser::catalog::types::InstanceSchema>, record_type: &str, shape: &ShapeBinding) -> Result<bool, Failure> {
        let undescribed = || undiscriminated(name, &format!("nothing describes the structure of a '{record_type}'"));
        let Some(schema) = schema else { return Err(undescribed()) };
        let answer = self.ask_compatible(schema, record_type, shape, &[]).await?;
        if answer.get("undescribed").is_some() {
            return Err(undescribed());
        }
        compatible_fits(&answer)
    }

    /// The declaration as the whole tree it stands for (`resolvedShape`):
    /// each `extends` folded in, the base's fields and nodes first, a node
    /// of its own replacing the base's of that name.
    fn required_shape(&self, shape: &ShapeBinding) -> Result<Required, Failure> {
        let chain = self.shape_chain(shape)?;
        let mut folded: Option<Required> = None;
        for link in chain.iter().rev() {
            let own = Required::of(&link.root);
            folded = Some(match folded {
                None => own,
                Some(base) => base.extended_by(own),
            });
        }
        Ok(folded.expect("a chain holds its declaration"))
    }
}

/// What a declared node requires: its fields by name and its nodes.
struct Required {
    fields: Vec<String>,
    children: Vec<(String, Required)>,
}

impl Required {
    fn of(node: &movement_parser::ast::ShapeNode) -> Required {
        Required {
            fields: node.fields.iter().map(|f| f.name.clone()).collect(),
            children: node.children.iter().map(|c| (c.name.clone(), Required::of(c))).collect(),
        }
    }

    fn extended_by(mut self, own: Required) -> Required {
        for field in own.fields {
            if !self.fields.contains(&field) {
                self.fields.push(field);
            }
        }
        for (name, child) in own.children {
            match self.children.iter_mut().find(|(n, _)| *n == name) {
                Some(slot) => slot.1 = child,
                None => self.children.push((name, child)),
            }
        }
        self
    }
}

/// A subject whose structure is its own entries (`synthesisedSurface`):
/// every entry name declared and untyped, one landing per edge.
enum Surface {
    Node(Rc<RefCell<Node>>),
    Emission(Rc<Emission>),
}

impl Surface {
    fn has_property(&self, name: &str) -> bool {
        match self {
            Surface::Node(node) => node.borrow().fields.get(name).is_some(),
            Surface::Emission(emission) => emission.fields.get(name).is_some(),
        }
    }

    /// The edge's first landing, when the subject has the edge at all.
    fn edge(&self, name: &str) -> Option<Option<Binding>> {
        match self {
            Surface::Node(node) => node.borrow().edges.iter().find(|(n, _)| n == name).map(|(_, edge)| edge.landings.first().cloned()),
            Surface::Emission(emission) => emission
                .children
                .iter()
                .find(|(n, _)| n == name)
                .map(|(_, children)| children.first().map(|child| Binding::Extracted { emission: child.clone(), root: false, id: crate::bindings::Identity::new() })),
        }
    }
}

/// A `check.compatible` answer's verdict.
fn compatible_fits(answer: &serde_json::Value) -> Result<bool, Failure> {
    answer.get("fits").and_then(serde_json::Value::as_bool).ok_or_else(|| Failure::engine("MOVENG_RUNTIME", format!("check.compatible answered {answer}")))
}

/// `/^[A-Za-z_][A-Za-z0-9_]*$/`.
fn bare_ident(text: &str) -> bool {
    let mut chars = text.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_') && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

const UNDISCRIMINATED_EVENT: &str = "the event arrived without a discriminated kind, so the trigger never said which one it was";
const UNSTAMPED_LANDING: &str = "the connected system returned it without a record type";

impl Run<'_> {
    /// `x IS <Co>`: an alias tested as its type written in place there, as
    /// the checker reads it (`is_type_in_place`), which refuses any other.
    fn is_type_in_place(&self, type_: &IsType, scope: &Scope) -> IsType {
        let aliases = self.checked.declarations.of_file(&scope.file_env()).map(|declared| &declared.aliases);
        // A chain past the bound is refused by the checker; its end is as far as this reads.
        follow_aliases(type_.clone(), |tested| {
            let named = aliases.and_then(|aliases| aliases.get(&tested.graph)).filter(|_| tested.position.is_none() && tested.hops_raw.is_none());
            named.and_then(IsType::of_alias)
        })
        .unwrap_or_else(|_| type_.clone())
    }
}

/// The key of the type an `IS` test names by `written`, by the checker's
/// own rule for it (`read`: a type's name, or a hop's). A name no type
/// stands for is compared as written, as it was before keys were ids.
fn written_key(schema: Option<&InstanceSchema>, written: &str, graph: &str, read: fn(&InstanceSchema, &str) -> TypeName) -> Result<String, Failure> {
    let Some(schema) = schema else { return Ok(written.to_string()) };
    match read(schema, written) {
        TypeName::Stands(key) => Ok(key),
        TypeName::Unknown => Ok(written.to_string()),
        // The check refuses the program first; a run handed it anyway stops.
        TypeName::Ambiguous(ambiguity) => Err(Failure::engine("MOVENG_RUNTIME", ambiguity.message(schema, graph))),
    }
}

/// Is a record of the type keyed `record` one of what `written` names? A
/// union is every type it lists, a union's union through the closure, since
/// no record's stamp is a union's key. A type test and a link both ask it:
/// the engine holds one answer to "is this record of this type".
pub(crate) fn is_of(schema: Option<&InstanceSchema>, written: &str, record: &str) -> bool {
    let unions = schema.and_then(|schema| schema.unions.as_ref());
    let mut pending = vec![written];
    let mut seen = std::collections::HashSet::new();
    while let Some(key) = pending.pop() {
        if key == record {
            return true;
        }
        if seen.insert(key) {
            pending.extend(unions.and_then(|unions| unions.get(key)).into_iter().flatten().map(String::as_str));
        }
    }
    false
}

/// `undiscriminatedIsTest`.
fn undiscriminated(name: &str, reason: &str) -> Failure {
    Failure::engine(
        "MOVENG_RUNTIME",
        format!(
            "can't tell what kind of record '{name}' is — {reason}. An 'IS' test needs a record whose kind is known, so this run stopped rather than pick a branch that might be wrong"
        ),
    )
}

/// The one hop a type test walks off its system, as a walk lowers it; none
/// for a test of more hops, which the language does not yet read.
fn one_hop(hops_raw: &str) -> Option<EdgeStep> {
    let probe = format!("__movement_path_root__{}.`__movement_path_probe__`", crate::js::trim(hops_raw));
    let tree = movement_parser::expr::parse_expression(&probe).ok()?;
    let Expression::Traverse { steps, .. } = movement_parser::lowering::lower_expression(&tree, &probe).ok()? else { return None };
    match steps.as_slice() {
        [TraversalStep::Edge(step)] => Some(step.clone()),
        _ => None,
    }
}

/// A field of `record` that `conjunct` reads through the hop's name and
/// that its module could not read: the record arrived without it, so the
/// test cannot tell, as a listen's judge cannot.
fn unread_field<'e>(conjunct: &'e Expression, hop: &EdgeStep, record: &Landed) -> Option<&'e str> {
    let read_through_hop = |root: &str| hop.alias.as_deref() == Some(root);
    crate::filter::judged_leaf_reads(conjunct)?.into_iter().find_map(|leaf| {
        let field = match leaf {
            Expression::Property { property_type_id, field_only: true } | Expression::EdgeProperty { property_type_id, field_only: true } => property_type_id.as_str(),
            Expression::Traverse { alias_root: Some(root), expression, .. } if read_through_hop(root) => match crate::filter::held_read(leaf) {
                Some((_, held, _)) => held,
                None => match expression.as_ref() {
                    Expression::Property { property_type_id, .. } | Expression::EdgeProperty { property_type_id, .. } => property_type_id.as_str(),
                    _ => return None,
                },
            },
            _ => return None,
        };
        record.could_not_read(field).then_some(field)
    })
}
