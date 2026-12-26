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

/// One `IS` test as its condition holds it: the subject as written, the
/// type, and the condition's AST path and span. The check stamps on that
/// path the keys each of the condition's tests resolved to.
pub(crate) struct TypeTest<'t> {
    pub(crate) subject_raw: &'t str,
    pub(crate) type_: &'t IsType,
    pub(crate) condition: &'t str,
    pub(crate) span: &'t Js,
}

impl Run<'_> {
    /// `x IS <g-[a:T WHERE …]->>` asks whether `x` is a record the same walk
    /// would land on: the type the walk lands on is `x`'s, and the WHERE of
    /// its last hop holds on `x`'s own fields, decided as a walk decides it.
    /// A WHERE on an earlier hop chose which type the walk lands on, which
    /// the key carries.
    pub(crate) async fn is_test(&self, test: &TypeTest<'_>, scope: &Rc<Scope>) -> Result<bool, Failure> {
        let span = test.span;
        let type_ = &self.is_type_in_place(test.type_, scope);
        let name = crate::js::trim(test.subject_raw);
        if !bare_ident(name) {
            return Ok(false);
        }
        let (Some(subject), Some(graph)) = (scope.resolve(name), scope.resolve(&type_.graph)) else { return Ok(false) };
        if let Binding::Shape(shape) = &graph {
            // `<N-[:M]->>` names the node nested in `N` that its walk
            // reaches; a lone plain hop is held as its name alone.
            let walk = match &type_.hops_raw {
                Some(hops) => walk_of(hops).ok_or_else(|| Failure::unsupported(&format!("the type test '<{}{}>'", type_.graph, hops.trim()), "its walk is not one a type is written as"))?,
                None => Vec::new(),
            };
            let path: Vec<String> = match &type_.position {
                Some(nested) if walk.is_empty() => vec![nested.clone()],
                _ => walk.iter().map(|hop| hop.edge_type_id.clone()).collect(),
            };
            let tested = DeclaredTest { name, subject: &subject, declared: shape, path: &path, walk: &walk };
            return self.declared_node_test(&tested, scope, span).await;
        }
        let graph_named = |instance: &str| matches!(&graph, Binding::Instance(i) if i.name == instance);
        let schema = match &graph {
            Binding::Instance(instance) => instance.schema.as_ref(),
            _ => None,
        };
        let walk = match &type_.hops_raw {
            Some(hops) => Some(walk_of(hops).ok_or_else(|| Failure::unsupported(&format!("the type test '<{}{}>'", type_.graph, hops.trim()), "its walk is not one a type is written as"))?),
            None => None,
        };
        // The two sides are read by different rules: the written type is
        // program text, resolved by the check; the stamp is the module's,
        // read by the one stamp rule.
        let checked = self.checked_keys(test.condition, type_);
        if checked.is_none() && walk.as_deref().is_some_and(|hops| hops.len() > 1) {
            return Err(unkeyed_walk(type_));
        }
        // A check before 0.18.2 hands no keys: a hop, or a name, is read by
        // the checker's own rule for it, as it was then, and only when a
        // subject that passes asks for it. A name two types show stops a run
        // that needs it, not one whose subject answers false without it.
        let written = || -> Result<Option<Vec<String>>, Failure> {
            Ok(match (&checked, walk.as_deref(), type_.position.as_deref()) {
                (Some(keys), _, _) => Some(keys.clone()),
                (None, Some([hop]), _) => Some(vec![written_key(schema, &hop.edge_type_id, &type_.graph, type_landed_by)?]),
                (None, Some(_), _) => return Err(unkeyed_walk(type_)),
                (None, None, Some(position)) => Some(vec![written_key(schema, position, &type_.graph, type_name_in)?]),
                (None, None, None) => None,
            })
        };
        let untyped = checked.is_none() && walk.is_none() && type_.position.is_none();
        let is_written = |stamp: &str| -> Result<bool, Failure> {
            let Some(written) = written()? else { return Ok(true) };
            let record = crate::stamp::stamp_key(schema, stamp)?;
            Ok(written.iter().any(|written| is_of(schema, written, &record)))
        };
        let stamp = match &subject {
            Binding::Event => {
                let Some(source) = self.source.borrow().clone() else { return Ok(false) };
                if !graph_named(&source.instance_name) {
                    return Ok(false);
                }
                if untyped {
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
        let Some((hop, earlier)) = walk.as_deref().and_then(<[EdgeStep]>::split_last) else { return Ok(true) };
        let Some(filter) = hop.expression_filter.as_deref() else { return Ok(true) };
        let earlier: Vec<&str> = earlier.iter().filter_map(|step| step.alias.as_deref()).collect();
        let (record, _) = self.walk_start(name, &subject).await?;
        // A conjunct at a time, as a walk decides a WHERE: a false one ends
        // it before a field only a later one reads is asked for.
        for conjunct in crate::unique::and_conjuncts(filter) {
            if let Some(alias) = earlier_hop_read(conjunct, &earlier) {
                let reason = format!("this test's WHERE reads '{alias}', an earlier hop of its walk, which the record alone cannot say");
                return Err(undiscriminated(name, &reason));
            }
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
    /// declared node declares, and does the WHERE of the walk's last hop
    /// hold on it, as a test of a system's walk decides it? A subject that
    /// is no record is an ordinary false.
    async fn declared_node_test(&self, tested: &DeclaredTest<'_>, scope: &Rc<Scope>, span: &Js) -> Result<bool, Failure> {
        let DeclaredTest { name, subject, walk, .. } = *tested;
        if !self.carries_declared(tested, scope).await? {
            return Ok(false);
        }
        let Some((hop, earlier)) = walk.split_last() else { return Ok(true) };
        let Some(filter) = hop.expression_filter.as_deref() else { return Ok(true) };
        let earlier: Vec<&str> = earlier.iter().filter_map(|step| step.alias.as_deref()).collect();
        for conjunct in crate::unique::and_conjuncts(filter) {
            if let Some(alias) = earlier_hop_read(conjunct, &earlier) {
                let reason = format!("this test's WHERE reads '{alias}', an earlier hop of its walk, which the record alone cannot say");
                return Err(undiscriminated(name, &reason));
            }
        }
        self.hop_keeps_binding(hop, subject, scope, span).await
    }

    /// Whether the subject carries everything the declared node the test
    /// names declares.
    async fn carries_declared(&self, tested: &DeclaredTest<'_>, scope: &Scope) -> Result<bool, Failure> {
        let DeclaredTest { name, subject, declared, path, .. } = *tested;
        let supplied = match subject {
            Binding::Node(node) => Surface::Node(node.clone()),
            Binding::Extracted { emission, .. } => Surface::Emission(emission.clone()),
            // A record a system describes is compared by its record type's
            // schema, with the checker's own assignability (`check.compatible`).
            Binding::Event => {
                let source = self.source.borrow().clone();
                let instance = self.source_instance.borrow().clone();
                let Some(record_type) = source.as_ref().and_then(|s| s.position.record_type.clone()) else { return Err(undiscriminated(name, UNDISCRIMINATED_EVENT)) };
                return self.typed_record_fits(name, instance.as_ref().and_then(|i| i.schema.as_ref()), &record_type, (declared, path)).await;
            }
            Binding::Handle(handle) => return self.typed_record_fits(name, handle.graph.schema.as_ref(), &handle.target_type, (declared, path)).await,
            Binding::Landed(landed) => {
                let Some(record_type) = crate::traverse::record_type(&landed.position()) else { return Err(undiscriminated(name, UNSTAMPED_LANDING)) };
                // The graph the landing was yielded from (`graphSchemaOf`).
                let schema = landed.read.graph.schema.clone();
                return self.typed_record_fits(name, schema.as_ref(), &record_type, (declared, path)).await;
            }
            _ => return Ok(false),
        };
        let required = self.required_shape(declared)?;
        // The check refuses a walk to a node the declaration does not nest.
        let Some(required) = required.at(path) else {
            return Err(Failure::engine("MOVENG_RUNTIME", format!("'{}' nests no node at '{}'", declared.declared.declaration.name, path.join("-> "))));
        };
        Ok(!self.misfits(&supplied, &required, declared, path, scope).await?)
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

    /// `positionSurface` then `surfaceMisfit`, asked of the checker, against
    /// the declared node at `path` in `shape`: a schema that enumerates
    /// nothing at the record's type is "can't tell".
    async fn typed_record_fits(&self, name: &str, schema: Option<&movement_parser::catalog::types::InstanceSchema>, record_type: &str, (shape, path): (&ShapeBinding, &[String])) -> Result<bool, Failure> {
        let undescribed = || undiscriminated(name, &format!("nothing describes the structure of a '{record_type}'"));
        let Some(schema) = schema else { return Err(undescribed()) };
        let answer = self.ask_compatible(schema, record_type, shape, path).await?;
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
        for (link, _) in chain.iter().rev() {
            let own = Required::of(&link.root);
            folded = Some(match folded {
                None => own,
                Some(base) => base.extended_by(own),
            });
        }
        Ok(folded.expect("a chain holds its declaration"))
    }
}

/// A test of a declared node: the subject as named and as bound, the
/// declaration, the nested nodes walked from its root to the node tested
/// (none for the root), and that walk's hops where it was written with a
/// WHERE or more than one hop.
#[derive(Clone, Copy)]
struct DeclaredTest<'t> {
    name: &'t str,
    subject: &'t Binding,
    declared: &'t ShapeBinding,
    path: &'t [String],
    walk: &'t [EdgeStep],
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

    /// The node nested at `path` below this one; none where one of its
    /// steps is no nested node.
    fn at(self, path: &[String]) -> Option<Required> {
        let Some((first, rest)) = path.split_first() else { return Some(self) };
        let (_, child) = self.children.into_iter().find(|(name, _)| name == first)?;
        child.at(rest)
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

/// Is a record of the type keyed `record` one of what `written` names? The
/// checker's rule (`types::position::is_of`), so the two cannot differ; a
/// type test and a link both ask it.
pub(crate) fn is_of(schema: Option<&InstanceSchema>, written: &str, record: &str) -> bool {
    match schema {
        Some(schema) => movement_checker::types::position::is_of(schema, written, record),
        None => written == record,
    }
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

/// The hops a type test walks off its system, as a walk lowers them; none
/// where a step is no hop.
fn walk_of(hops_raw: &str) -> Option<Vec<EdgeStep>> {
    let probe = format!("__movement_path_root__{}.`__movement_path_probe__`", crate::js::trim(hops_raw));
    let tree = movement_parser::expr::parse_expression(&probe).ok()?;
    let Expression::Traverse { steps, .. } = movement_parser::lowering::lower_expression(&tree, &probe).ok()? else { return None };
    steps
        .into_iter()
        .map(|step| match step {
            TraversalStep::Edge(step) => Some(step),
            _ => None,
        })
        .collect()
}

impl Run<'_> {
    /// The keys the check resolved the test of `type_` (as written in place)
    /// to, in the condition at `condition`; none from a check that hands none.
    fn checked_keys(&self, condition: &str, type_: &IsType) -> Option<Vec<String>> {
        let Some(crate::program::Stamp::IsKeys(entries)) = self.checked.stamp(condition) else { return None };
        let written = serde_json::to_value(type_).ok()?;
        entries.into_iter().find(|(tested, _)| *tested == written).map(|(_, keys)| keys)
    }
}

/// A test of more than one hop run with no key from its check: only the
/// check has the selections its walk is typed through.
fn unkeyed_walk(type_: &IsType) -> Failure {
    let written = format!("<{}{}>", type_.graph, type_.hops_raw.as_deref().map(str::trim).unwrap_or_default());
    Failure::engine(
        "MOVENG_RUNTIME",
        format!(
            "the type test '{written}' walks more than one hop, and the check this run was handed did not say which type the walk lands on, so this run stopped rather than pick a branch. A check by listen-fire 0.18.2 or later says so: check the program again, then run it"
        ),
    )
}

/// An earlier hop's name, among `earlier`, that `conjunct` reads.
fn earlier_hop_read<'w>(conjunct: &Expression, earlier: &[&'w str]) -> Option<&'w str> {
    crate::filter::judged_leaf_reads(conjunct)?.into_iter().find_map(|leaf| match leaf {
        Expression::Traverse { alias_root: Some(root), .. } => earlier.iter().find(|alias| **alias == root.as_str()).copied(),
        _ => None,
    })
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
