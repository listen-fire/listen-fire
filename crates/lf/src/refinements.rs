//! Narrowing a hop by its WHERE under listen-fire: lf-platform's
//! `translation_graph/movement/refinements.ts` (`refineInstanceSchema`) and
//! the scan that feeds it (legacy-lang `service/selectors.ts`,
//! `scanInstanceChains`), ported rule for rule. The why of each rule is
//! there; the comments here say only what listen-fire does differently.
//!
//! `pipeline-[b:Base WHERE b.Name == "Pipeline Tracker"]->` lands on one
//! base, not on every base: the WHERE is evaluated over the members the
//! connection's walk handed over, the chosen member is walked to and
//! projected, and the checker finds it under the hop's refinement key, so
//! the base's tables are its edges.
//!
//! Where listen-fire differs:
//!
//! - A WHERE that the members decide and that selects none of them is
//!   recorded under its key with the members there are (`unselected`), and
//!   the checker refuses the hop where it is written. The platform leaves the
//!   hop on the unnarrowed type, so the refusal lands on a later read.
//! - A walk the module fails fails the check, naming the external, as a
//!   failed describe does; the platform notes it and narrows nothing.
//! - Each node the chosen member's edges land on that the schema lacks is
//!   walked to and projected too (one hop each, along the path the member's
//!   own hop handed over), so a write to one of a narrowed base's tables is
//!   checked against its fields. The platform describes those only when the
//!   program names them where its demand scan looks.

use std::collections::{BTreeMap, HashSet};

use indexmap::IndexMap;
use movement_checker::slots::{condition_of_slot, expression_of_slot, expression_of_text};
use movement_engine::stamp::{Stamped, stamped};
use movement_checker::types::event_address::{conjuncts, is_longer_walk};
use movement_checker::types::position::{TypeName, type_name_among};
use movement_parser::ast::{
    ArmExpression, AwaitExpression, AwaitSource, CallArg, CallbackSubject, ClosureExpression, CollectionOpExpression, CombinatorArms, CombinatorExpression,
    ExprSlot, FireStatement, LinkTarget, MovementParam, NodeEntry, NodeLiteral, ParamTypeRef, PathHead, PathRoot, RValue, RecordTypeRef, Statement, TypeRef, UnionTypeRef,
    UniqueClause, UntilCondition, ValueType, WriteTarget,
};
use movement_parser::catalog::types::{InstanceSchema, read_catalog};
use movement_parser::lowering::condition::{IsType, MovementCondition};
use movement_parser::lowering::expression::{Expression, ListElement, ObjectMember, TraversalStep};

use crate::json::{Js, Obj};
use crate::member_walk::{Walk, Walker};
use crate::obj;
use crate::schema::one_type_per_id;
use crate::secrets::{Construction, construction_of};

/// One hop chain the program walks from a constructed instance
/// (`InstanceChain`), its WHEREs as written.
#[derive(Clone, Debug, PartialEq)]
pub struct InstanceChain {
    pub construction: Construction,
    pub steps: Vec<TraversalStep>,
    /// The type the chain starts at, when it starts at a typed parameter
    /// rather than the connection's root: its name as the program writes it,
    /// which stands for a position's key only through `type_name_among`.
    pub start_position: Option<String>,
}

/// `scanInstanceChains`: every hop chain the program walks from a
/// constructed instance, through block aliases, write handles, awaited and
/// lazy landings, parameters typed with a position, and every expression
/// slot. A chain whose root is no name the scan can follow is skipped.
pub fn instance_chains(statements: &[Statement], originals: &BTreeMap<String, String>) -> Vec<InstanceChain> {
    let mut scan = Scan { originals, bindings: BTreeMap::new(), chains: Vec::new() };
    scan.walk(statements, &Scope::new());
    scan.chains
}

/// `AliasGrounding`: the instance a name roots at, and the steps to it.
#[derive(Clone)]
struct Grounding {
    construction: Construction,
    prefix: Vec<TraversalStep>,
    start_position: Option<String>,
}

type Scope = BTreeMap<String, Grounding>;

struct Scan<'a> {
    originals: &'a BTreeMap<String, String>,
    bindings: BTreeMap<String, Construction>,
    chains: Vec<InstanceChain>,
}

/// A path head's hops, read by the expression grammar as the checker reads them.
fn steps_of(head: &PathHead) -> Option<Vec<TraversalStep>> {
    if head.root.is_none() || head.hops_raw.is_empty() {
        return None;
    }
    steps_of_hops(&head.hops_raw)
}

fn steps_of_hops(hops_raw: &str) -> Option<Vec<TraversalStep>> {
    let probe = format!("__movement_path_root__{}.`__movement_selector_probe__`", hops_raw.trim());
    match expression_of_text(&probe).ok()? {
        Expression::Traverse { steps, .. } => Some(steps),
        _ => None,
    }
}

/// A record type written as an address, in whichever place it is written:
/// what a `TypeRef` and an `IS` test's type hold in common.
#[derive(Clone, Copy)]
struct Address<'t> {
    graph: &'t str,
    position: Option<&'t str>,
    hops: Option<&'t str>,
}

impl<'t> From<&'t TypeRef> for Address<'t> {
    fn from(type_ref: &'t TypeRef) -> Self {
        Address { graph: &type_ref.graph, position: type_ref.position.as_deref(), hops: type_ref.hops_raw.as_deref() }
    }
}

impl<'t> From<&'t IsType> for Address<'t> {
    fn from(tested: &'t IsType) -> Self {
        Address { graph: &tested.graph, position: tested.position.as_deref(), hops: tested.hops_raw.as_deref() }
    }
}

/// Where a type is written, for the one rule that differs by place: a one
/// hop name that only a member holds is searched among the members where a
/// function's or a closure's signature writes it, and nowhere else, as
/// 0.18.1 searched it, so a program with no written walk asks the module
/// what it asked before. A walk is sent wherever it is written.
#[derive(Clone, Copy)]
enum WrittenAt {
    Signature,
    Elsewhere,
}

impl Scan<'_> {
    fn ground_root(&self, root: &str, steps: Vec<TraversalStep>, scope: &Scope) -> Option<Grounding> {
        if let Some(construction) = self.bindings.get(root) {
            return Some(Grounding { construction: construction.clone(), prefix: steps, start_position: None });
        }
        let via = scope.get(root)?;
        Some(Grounding { construction: via.construction.clone(), prefix: [via.prefix.clone(), steps].concat(), start_position: via.start_position.clone() })
    }

    fn ground_head(&self, head: &PathHead, scope: &Scope) -> Option<Grounding> {
        let Some(PathRoot::Name { name }) = &head.root else { return None };
        let steps = steps_of(head).filter(|s| !s.is_empty())?;
        self.ground_root(name, steps, scope)
    }

    fn emit(&mut self, grounding: &Grounding) {
        self.chains.push(InstanceChain { construction: grounding.construction.clone(), steps: grounding.prefix.clone(), start_position: grounding.start_position.clone() });
    }

    fn visit_head(&mut self, head: &PathHead, scope: &Scope) {
        if let Some(grounded) = self.ground_head(head, scope) {
            self.emit(&grounded);
        }
    }

    /// `visitLanding`: a traversal that binds its landing.
    fn visit_landing(&mut self, head: &PathHead, scope: &Scope) -> Option<Grounding> {
        let grounded = self.ground_head(head, scope)?;
        self.emit(&grounded);
        Some(grounded)
    }

    fn visit_expression(&mut self, expr: &Expression, scope: &Scope) {
        let filters = |steps: &[TraversalStep]| -> Vec<Expression> {
            steps
                .iter()
                .filter_map(|s| match s {
                    TraversalStep::Edge(edge) => edge.expression_filter.as_deref().cloned(),
                    _ => None,
                })
                .collect()
        };
        match expr {
            Expression::Traverse { alias_root, steps, expression, .. } => {
                let walked: Vec<TraversalStep> = match expression.as_ref() {
                    Expression::Exists { steps: inner, .. } => [steps.clone(), inner.clone()].concat(),
                    _ => steps.clone(),
                };
                if let Some(root) = alias_root
                    && !walked.is_empty()
                    && let Some(grounded) = self.ground_root(root, walked, scope)
                {
                    self.emit(&grounded);
                }
                for filter in filters(steps) {
                    self.visit_expression(&filter, scope);
                }
                self.visit_expression(expression, scope);
            }
            Expression::Exists { steps, where_ } => {
                for filter in filters(steps) {
                    self.visit_expression(&filter, scope);
                }
                if let Some(where_) = where_ {
                    self.visit_expression(where_, scope);
                }
            }
            Expression::ResourceTraverse { expression, .. }
            | Expression::Not { expression }
            | Expression::Negate { expression }
            | Expression::Aggregate { expression, .. } => self.visit_expression(expression, scope),
            Expression::List { elements } => {
                for element in elements {
                    match element {
                        ListElement::Expression(e) => self.visit_expression(e, scope),
                        ListElement::Spread(spread) => self.visit_expression(&spread.expression, scope),
                    }
                }
            }
            Expression::Object { entries } => {
                for entry in entries {
                    match entry {
                        ObjectMember::Entry { value, .. } => self.visit_expression(value, scope),
                        ObjectMember::Spread(spread) => self.visit_expression(&spread.expression, scope),
                    }
                }
            }
            Expression::Arithmetic { left, right, .. } | Expression::Compare { left, right, .. } => {
                self.visit_expression(left, scope);
                self.visit_expression(right, scope);
            }
            Expression::Logical { operands: parts, .. } | Expression::Concat { parts } | Expression::Function { args: parts, .. } | Expression::KgExists { params: parts, .. } => {
                for part in parts {
                    self.visit_expression(part, scope);
                }
            }
            Expression::Conditional { condition, then, else_ } => {
                self.visit_expression(condition, scope);
                self.visit_expression(then, scope);
                self.visit_expression(else_, scope);
            }
            Expression::At { expression, index } => {
                self.visit_expression(expression, scope);
                self.visit_expression(index, scope);
            }
            Expression::Field { expression, .. } => self.visit_expression(expression, scope),
            Expression::Llm { prompt_expression: Some(prompt), .. } => self.visit_expression(prompt, scope),
            _ => {}
        }
    }

    /// An unparseable slot scans nothing: the checker reports it.
    fn visit_slot(&mut self, slot: &ExprSlot, scope: &Scope) {
        if let Ok(parsed) = expression_of_slot(slot) {
            self.visit_expression(&parsed, scope);
        }
    }

    /// `visitWrite`, for a write or a match: its target, its fields, its identity.
    fn visit_write(&mut self, target: &WriteTarget, fields: &[movement_parser::ast::FieldEntry], unique_by: &[UniqueClause], scope: &Scope) {
        match target {
            WriteTarget::Linked { path, .. } => self.visit_head(path, scope),
            WriteTarget::Tuple { paths, .. } => {
                for path in paths {
                    self.visit_head(path, scope);
                }
            }
            WriteTarget::Position { .. } => {}
        }
        for field in fields {
            self.visit_slot(&field.value, scope);
        }
        for clause in unique_by {
            self.visit_slot(&clause.predicate, scope);
        }
    }

    /// `writeHandleGrounding`: a linked write's handle names the record it wrote.
    fn write_handle(&self, target: &WriteTarget, scope: &Scope) -> Option<Grounding> {
        let WriteTarget::Linked { path, .. } = target else { return None };
        self.ground_head(path, scope)
    }

    fn visit_node(&mut self, node: &NodeLiteral, scope: &Scope) {
        for entry in &node.entries {
            match entry {
                NodeEntry::Value { value, .. } => self.visit_slot(value, scope),
                NodeEntry::Traversal { head, mapping, .. } => {
                    self.visit_landing(head, scope);
                    if let Some(mapping) = mapping {
                        let inner = self.block_scope(head, scope);
                        self.visit_node(mapping, &inner);
                    }
                }
                NodeEntry::Nodes { nodes, .. } => {
                    for nested in nodes {
                        self.visit_node(nested, scope);
                    }
                }
                NodeEntry::Declared { type_, .. } => self.visit_address(type_.into(), WrittenAt::Elsewhere),
            }
        }
    }

    fn visit_call_arg(&mut self, arg: &CallArg, scope: &Scope) {
        match arg {
            CallArg::Expr { expr, .. } => self.visit_slot(expr, scope),
            CallArg::Write { write, .. } => self.visit_write(&write.target, &write.fields, &write.unique_by, scope),
            CallArg::Call { call, .. } => {
                for nested in &call.args {
                    self.visit_call_arg(nested, scope);
                }
            }
            CallArg::Node { node, .. } => self.visit_node(node, scope),
            CallArg::Closure { closure, .. } => self.walk_closure(closure, scope),
            CallArg::Type { .. } => {}
        }
    }

    /// `walkClosure`: the captured scope, less the names its parameters rebind.
    fn walk_closure(&mut self, closure: &ClosureExpression, scope: &Scope) {
        let mut inner = scope.clone();
        for param in &closure.params {
            self.visit_written_type(param.type_.as_ref(), WrittenAt::Signature);
            match self.param_grounding(param) {
                Some(grounding) => inner.insert(param.name.clone(), grounding),
                None => inner.remove(&param.name),
            };
        }
        self.visit_written_type(closure.return_type.as_ref(), WrittenAt::Signature);
        self.walk(&closure.body, &inner);
    }

    /// `paramGrounding`: a parameter typed with a position roots chains there.
    fn param_grounding(&self, param: &MovementParam) -> Option<Grounding> {
        let Some(ParamTypeRef::Name(type_ref)) = &param.type_ else { return None };
        self.address_grounding(type_ref.into(), WrittenAt::Signature)
    }

    /// The record type a written address names on a constructed connection.
    /// A walk of more than one hop (the checker's own `is_longer_walk`) is
    /// the chain of its steps from the connection's root, as the same walk
    /// in a body is sent, so its WHEREs are selected and filed under the
    /// keys the checker looks up.
    fn address_grounding(&self, address: Address<'_>, at: WrittenAt) -> Option<Grounding> {
        let construction = self.bindings.get(address.graph)?;
        if let Some(hops) = address.hops.filter(|hops| is_longer_walk(hops)) {
            return Some(Grounding { construction: construction.clone(), prefix: steps_of_hops(hops)?, start_position: None });
        }
        match at {
            WrittenAt::Signature => Some(Grounding { construction: construction.clone(), prefix: Vec::new(), start_position: Some(address.position?.to_string()) }),
            WrittenAt::Elsewhere => None,
        }
    }

    fn visit_address(&mut self, address: Address<'_>, at: WrittenAt) {
        if let Some(grounding) = self.address_grounding(address, at) {
            self.emit(&grounding);
        }
    }

    /// The one visitor of written types, wherever a type is written: each
    /// record type it holds is a chain, a type a narrowing makes
    /// (`<at-[:\`Candidates Change\`]->>`) grafted as when a walk narrows to
    /// it, and a walk sent as a body's walk is.
    fn visit_written_type(&mut self, written: Option<&ParamTypeRef>, at: WrittenAt) {
        match written {
            Some(ParamTypeRef::Name(type_ref)) => self.visit_address(type_ref.into(), at),
            Some(ParamTypeRef::Union(union)) => self.visit_union(union, at),
            Some(ParamTypeRef::Value(value)) => self.visit_value_type(value),
            None => {}
        }
    }

    fn visit_union(&mut self, union: &UnionTypeRef, at: WrittenAt) {
        for member in &union.members {
            self.visit_address(member.into(), at);
        }
    }

    /// A value type holds record types in its lists, its records' keys and
    /// its function types' parameters and return.
    fn visit_value_type(&mut self, value: &ValueType) {
        match value {
            ValueType::Name { .. } | ValueType::Choices { .. } => {}
            ValueType::List { of, .. } | ValueType::Nullable { of, .. } | ValueType::Branded { of, .. } => self.visit_value_type(of),
            ValueType::Record { keys, .. } => {
                for key in keys {
                    self.visit_value_type(&key.type_);
                }
            }
            ValueType::Closure { params, returns, .. } => {
                for param in params {
                    self.visit_written_type(param.type_.as_ref(), WrittenAt::Elsewhere);
                }
                self.visit_written_type(Some(returns), WrittenAt::Elsewhere);
            }
            ValueType::RecordOf { of: RecordTypeRef::One(type_ref), .. } => self.visit_address(type_ref.into(), WrittenAt::Elsewhere),
            ValueType::RecordOf { of: RecordTypeRef::Union(union), .. } => self.visit_union(union, WrittenAt::Elsewhere),
        }
    }

    /// The types an `if`'s `IS` tests are written with.
    fn visit_tested_types(&mut self, condition: &ExprSlot) {
        fn tests<'c>(condition: &'c MovementCondition, out: &mut Vec<&'c IsType>) {
            match condition {
                MovementCondition::And { conjuncts } => conjuncts.iter().for_each(|conjunct| tests(conjunct, out)),
                MovementCondition::IsTest { type_, .. } => out.push(type_),
                MovementCondition::Expr { .. } => {}
            }
        }
        let Ok(condition) = condition_of_slot(condition) else { return };
        let mut tested = Vec::new();
        tests(&condition, &mut tested);
        for type_ in tested {
            self.visit_address(type_.into(), WrittenAt::Elsewhere);
        }
    }

    /// `blockScope`: a block head grounds each of its hop aliases for the body.
    fn block_scope(&self, head: &PathHead, scope: &Scope) -> Scope {
        let Some(grounded) = self.ground_head(head, scope) else { return scope.clone() };
        let mut inner = scope.clone();
        for (i, step) in grounded.prefix.iter().enumerate() {
            if let TraversalStep::Edge(edge) = step
                && let Some(alias) = &edge.alias
            {
                let prefix = grounded.prefix[..=i].to_vec();
                inner.insert(alias.clone(), Grounding { construction: grounded.construction.clone(), prefix, start_position: grounded.start_position.clone() });
            }
        }
        inner
    }

    fn visit_await(&mut self, awaiting: &AwaitExpression, scope: &Scope) -> Option<Grounding> {
        match &awaiting.source {
            AwaitSource::Sleep { .. } => None,
            AwaitSource::Until { condition, .. } => {
                match condition {
                    UntilCondition::Expr { expr } => self.visit_slot(expr, scope),
                    UntilCondition::Closure { closure } => self.walk_closure(closure, scope),
                }
                None
            }
            AwaitSource::Combinator { combinator, .. } => {
                self.visit_combinator(combinator, scope);
                None
            }
            AwaitSource::Traversal { head, .. } => self.visit_landing(head, scope),
        }
    }

    fn visit_combinator(&mut self, combinator: &CombinatorExpression, scope: &Scope) {
        if let CombinatorArms::Dynamic { expr, .. } = &combinator.arms {
            self.visit_slot(expr, scope);
            return;
        }
        for arm in combinator.arms.written() {
            if let ArmExpression::Closure { closure, .. } = arm {
                self.walk_closure(closure, scope);
            }
        }
    }

    fn visit_collection_op(&mut self, op: &CollectionOpExpression, scope: &Scope) {
        self.visit_slot(&op.source, scope);
        for slot in [&op.init, &op.config].into_iter().flatten() {
            self.visit_slot(slot, scope);
        }
    }

    /// What a binding's or a `return`'s right-hand side walks; the grounding
    /// of the name it binds, when it names one record a hop reached.
    fn visit_value(&mut self, value: &RValue, scope: &Scope) -> Option<Grounding> {
        match value {
            RValue::Construct { .. } | RValue::Members { .. } => None,
            RValue::Block { block } => {
                self.visit_head(&block.head, scope);
                let inner = self.block_scope(&block.head, scope);
                self.walk(&block.body, &inner);
                None
            }
            RValue::Write { write } => {
                self.visit_write(&write.target, &write.fields, &write.unique_by, scope);
                self.visit_refusal_handler(write, scope);
                self.write_handle(&write.target, scope)
            }
            RValue::Match { r#match } => {
                self.visit_write(&r#match.target, &r#match.fields, &r#match.unique_by, scope);
                self.write_handle(&r#match.target, scope)
            }
            RValue::Link { link } => match &link.to {
                LinkTarget::Match { r#match, .. } => {
                    self.visit_write(&r#match.target, &r#match.fields, &r#match.unique_by, scope);
                    self.write_handle(&r#match.target, scope)
                }
                LinkTarget::Handle { .. } => None,
            },
            RValue::Expr { expr } => {
                self.visit_slot(expr, scope);
                None
            }
            RValue::Extract { extract } => {
                for slot in &extract.from {
                    self.visit_slot(slot, scope);
                }
                None
            }
            RValue::ExtractCall { extract_call } => {
                self.visit_slot(&extract_call.content, scope);
                None
            }
            RValue::Await { r#await } => self.visit_await(r#await, scope),
            RValue::Combinator { combinator } => {
                self.visit_combinator(combinator, scope);
                None
            }
            RValue::Call { call } => {
                for arg in &call.args {
                    self.visit_call_arg(arg, scope);
                }
                None
            }
            RValue::Node { node } => {
                self.visit_node(node, scope);
                None
            }
            RValue::Collection { collection } => {
                self.visit_collection_op(collection, scope);
                None
            }
            RValue::Lazy { lazy } => {
                let landing = self.visit_landing(&lazy.head, scope);
                match &lazy.mapping {
                    // A mapped walk binds synthesised landings, not the nodes it walked.
                    Some(mapping) => {
                        let inner = self.block_scope(&lazy.head, scope);
                        self.visit_node(mapping, &inner);
                        None
                    }
                    None => landing,
                }
            }
            RValue::InlineBlock { inline_block } => {
                self.walk(&inline_block.body, scope);
                None
            }
            RValue::Closure { closure } => {
                self.walk_closure(closure, scope);
                None
            }
            RValue::Callback { callback } => {
                match &callback.subject {
                    CallbackSubject::Inline { closure, .. } => self.walk_closure(closure, scope),
                    CallbackSubject::Named { args, .. } => {
                        for arg in args {
                            self.visit_call_arg(arg, scope);
                        }
                    }
                }
                None
            }
        }
    }

    /// A write's `else (why) { … }` walks as an `if`'s `else` does.
    fn visit_refusal_handler(&mut self, write: &movement_parser::ast::WriteExpression, scope: &Scope) {
        if let Some(handler) = &write.refused {
            self.walk(&handler.body, scope);
        }
    }

    fn walk(&mut self, statements: &[Statement], outer: &Scope) {
        let mut scope = outer.clone();
        for statement in statements {
            match statement {
                Statement::Assign(assign) => {
                    self.visit_written_type(assign.type_.as_ref(), WrittenAt::Elsewhere);
                    if let RValue::Construct { construct } = &assign.value {
                        self.bindings.insert(assign.name.clone(), construction_of(construct, self.originals));
                        continue;
                    }
                    if let Some(grounding) = self.visit_value(&assign.value, &scope) {
                        scope.insert(assign.name.clone(), grounding);
                    }
                }
                Statement::Return(returned) => {
                    self.visit_value(&returned.value, &scope);
                }
                Statement::Block(block) => {
                    self.visit_head(&block.block.head, &scope);
                    let inner = self.block_scope(&block.block.head, &scope);
                    self.walk(&block.block.body, &inner);
                }
                Statement::Write(write) => {
                    self.visit_write(&write.write.target, &write.write.fields, &write.write.unique_by, &scope);
                    self.visit_refusal_handler(&write.write, &scope);
                }
                Statement::Match(matching) => self.visit_write(&matching.r#match.target, &matching.r#match.fields, &matching.r#match.unique_by, &scope),
                Statement::Link(link) => {
                    if let LinkTarget::Match { r#match, .. } = &link.link.to {
                        self.visit_write(&r#match.target, &r#match.fields, &r#match.unique_by, &scope);
                    }
                }
                Statement::Call(call) | Statement::Fire(FireStatement { call, .. }) => {
                    for arg in &call.args {
                        self.visit_call_arg(arg, &scope);
                    }
                }
                Statement::Collection(collection) => self.visit_collection_op(&collection.collection, &scope),
                Statement::Movement(movement) => {
                    let mut inner = scope.clone();
                    self.visit_written_type(movement.return_type.as_ref(), WrittenAt::Signature);
                    for param in &movement.params {
                        self.visit_written_type(param.type_.as_ref(), WrittenAt::Signature);
                        if let Some(grounding) = self.param_grounding(param) {
                            inner.insert(param.name.clone(), grounding);
                        }
                    }
                    self.walk(&movement.body, &inner);
                }
                Statement::Await(awaiting) => {
                    self.visit_await(&awaiting.r#await, &scope);
                }
                Statement::Combinator(combinator) => self.visit_combinator(&combinator.combinator, &scope),
                Statement::If(branch) => {
                    for arm in &branch.arms {
                        self.visit_slot(&arm.condition, &scope);
                        self.visit_tested_types(&arm.condition);
                        self.walk(&arm.body, &scope);
                    }
                    if let Some(otherwise) = &branch.else_arm {
                        self.walk(&otherwise.body, &scope);
                    }
                }
                Statement::Error(error) => self.visit_slot(&error.message, &scope),
                // A listen on a traversal walks its hops as an await does:
                // a WHERE that picks one member of an earlier hop narrows
                // what the later hops land on. A listen in the settings
                // form walks nothing.
                Statement::Listen(listen) => {
                    if let Some(path) = &listen.path {
                        self.visit_landing(path, &scope);
                    }
                }
                Statement::Type(declaration) => self.visit_written_type(declaration.type_.as_ref(), WrittenAt::Elsewhere),
                Statement::Import(_)
                | Statement::Shape(_)
                | Statement::Unlink(_)
                | Statement::Delete(_)
                | Statement::Refresh(_) => {}
            }
        }
    }
}

/// What a connection's hops are narrowed with.
pub struct Refining<'a, 'w, W> {
    /// The adapter the catalog files the connection under.
    pub adapter: &'a str,
    /// Its `listEntryPoints` answer, for projecting a walked node.
    pub entries: &'a [Js],
    pub walker: &'a Walker<'w, W>,
}

/// `refineInstanceSchema`: `schema` with a refined position grafted for each
/// selection the chains make that its members decide, registered under the
/// selection's refinement key (`refinements`, `selectedMembers`), and the
/// fields each type the hops land on narrows by (`narrowBy`). A selection
/// that its members decide and that selects none of them is recorded under
/// its key with the members there are (`unselected`). No chains, and it
/// comes back as it was. A walk the module fails is this call's error.
pub async fn refine_instance_schema<W: Walk>(schema: Js, chains: &[&InstanceChain], input: &Refining<'_, '_, W>) -> Result<Js, String> {
    let Js::Obj(schema) = schema else { return Ok(schema) };
    if chains.is_empty() {
        return Ok(Js::Obj(schema));
    }
    let mut refining = Grafting { input, schema, attempted: HashSet::new(), grafted: IndexMap::new(), landed: IndexMap::new(), handed: IndexMap::new() };
    // What the connection holds before any walk: a name only members hold is
    // searched among them all, so a walk grafted earlier cannot decide it.
    let unwalked = refining.clone_positions();
    for chain in chains {
        let mut current = chain.start_position.clone();
        if let Some(named) = &chain.start_position {
            if type_name_among(named, &unwalked.iter().map(|(key, shown)| (key.as_str(), shown.as_str())).collect::<Vec<_>>()) == TypeName::Unknown {
                refining.ground_named(named).await?;
            }
            match refining.type_named(named) {
                TypeName::Stands(key) => current = Some(key),
                // The checker refuses the name where it is written.
                TypeName::Ambiguous(_) => continue,
                TypeName::Unknown => {}
            }
        }
        for step in &chain.steps {
            let TraversalStep::Edge(edge) = step else { break };
            let target = match &current {
                None => refining.schema.get("collections").and_then(|c| c.get(&edge.edge_type_id)),
                Some(at) => refining.position(at).and_then(|p| p.get("edges")).and_then(|e| e.get(&edge.edge_type_id)),
            };
            let Some(target) = target.and_then(|t| t.get("target")).and_then(Js::as_str).map(str::to_string) else { break };
            let refined = match edge.expression_filter.as_deref() {
                Some(filter) => refining.graft(&target, filter).await?,
                None => None,
            };
            current = Some(refined.unwrap_or(target));
        }
    }
    Ok(Js::Obj(refining.schema))
}

struct Grafting<'a, 'i, 'w, W> {
    input: &'a Refining<'i, 'w, W>,
    schema: Obj,
    attempted: HashSet<String>,
    /// The refined positions this pass grafted, each with the member type it lands.
    grafted: IndexMap<String, String>,
    /// Each node a grafted member's edges landed on, by its key: the member
    /// it landed from and what the module described there.
    landed: IndexMap<String, (String, Js)>,
    /// Each type of a grafted member's own that one of its polymorphic
    /// edges lands on, by its key: the member, and the kind its hop stamps
    /// the edge's members with.
    handed: IndexMap<String, (String, String)>,
}

impl<W: Walk> Grafting<'_, '_, '_, W> {
    fn position(&self, name: &str) -> Option<&Js> {
        self.schema.get("positions").and_then(|p| p.get(name))
    }

    /// The schema as built so far, in the catalog's own type, for the
    /// questions the checker and the engine already answer.
    fn typed(&self) -> Result<InstanceSchema, String> {
        read_catalog(&Js::Obj(self.schema.clone()).to_json())
    }

    /// What a type name the program writes stands for among the positions
    /// the schema holds so far: the checker's own rule, which no type held
    /// only by a record field answers (the catalog's `heldOnly`, the
    /// checker's `named_by_programs`).
    fn type_named(&self, name: &str) -> TypeName {
        type_name_among(name, &self.named_types().collect::<Vec<_>>())
    }

    /// Each type a program may name, by its key beside the name it shows.
    fn named_types(&self) -> impl Iterator<Item = (&str, &str)> {
        let positions = match self.schema.get("positions") {
            Some(Js::Obj(positions)) => Some(positions.iter().filter(|(_, p)| !Js::is_true(p.get("heldOnly"))).map(|(key, p)| (key.as_str(), shown(key, p)))),
            _ => None,
        };
        positions.into_iter().flatten()
    }

    fn clone_positions(&self) -> Vec<(String, String)> {
        self.named_types().map(|(key, shown)| (key.to_string(), shown.to_string())).collect()
    }

    fn entry(&mut self, map: &str) -> &mut Obj {
        match self.schema.entry(map.to_string()).or_insert_with(|| Js::Obj(Obj::new())) {
            Js::Obj(entries) => entries,
            other => {
                *other = Js::Obj(Obj::new());
                let Js::Obj(entries) = other else { unreachable!() };
                entries
            }
        }
    }

    async fn record_narrow_by(&mut self, type_name: &str) -> Result<(), String> {
        if self.schema.get("narrowBy").and_then(|n| n.get(type_name)).is_some() {
            return Ok(());
        }
        let members = self.members_of(type_name).await?;
        let fields = narrow_by_of(&members);
        if !fields.is_empty() {
            self.entry("narrowBy").insert(type_name.to_string(), Js::strings(&fields));
        }
        Ok(())
    }

    /// The members a WHERE on a hop landing on `type_name` chooses among:
    /// on a type of a grafted member's own, those that member's hop handed
    /// over; on any other, every member the walk was handed of the type.
    async fn members_of(&self, type_name: &str) -> Result<Vec<(String, Js)>, String> {
        match self.handed.get(type_name) {
            Some((member, kind)) => self.input.walker.members_handed_by(member, kind).await,
            None => self.input.walker.members_of(&self.typed()?, type_name).await,
        }
    }

    /// The refined position `filter` selects on `type_name`, grafted once per key.
    async fn graft(&mut self, type_name: &str, filter: &Expression) -> Result<Option<String>, String> {
        let filter_json = serde_json::to_value(filter).map_err(|e| e.to_string())?;
        let key = movement_parser::catalog::helpers::refinement_key(type_name, &filter_json);
        if let Some(refined) = self.schema.get("refinements").and_then(|r| r.get(&key)).and_then(Js::as_str) {
            return Ok(Some(refined.to_string()));
        }
        if !self.attempted.insert(key.clone()) {
            return Ok(None);
        }
        let failed = |why: String| format!("narrowing {type_name} by its WHERE failed: {why}");
        self.record_narrow_by(type_name).await.map_err(failed)?;

        let members = self.members_of(type_name).await.map_err(failed)?;
        let (selected, decided_by) = match select_member_for(&members, filter) {
            Selection::Selected { member, by } => (member, by),
            Selection::NotPolymorphic | Selection::Undecidable | Selection::Several => return Ok(None),
            Selection::NoMatch => {
                let labels: Vec<String> = members.iter().map(|(member, _)| self.input.walker.label_of(member)).collect();
                self.entry("unselected").insert(key, Js::strings(labels.iter().map(String::as_str)));
                return Ok(None);
            }
        };

        let Some(refined_name) = self.graft_member(type_name, &selected, &key).await.map_err(failed)? else { return Ok(None) };
        let member_type = self.grafted.get(&refined_name).cloned().unwrap_or_default();
        self.entry("refinements").insert(key.clone(), Js::str(&refined_name));
        self.entry("selectedMembers").insert(key.clone(), Js::str(member_type));
        self.entry("selectedBy").insert(key, Js::Arr(decided_by.into_iter().map(|at| Js::Num(serde_json::Number::from(at))).collect()));
        Ok(Some(refined_name))
    }

    /// `selected`, a member of `type_name`, grafted as its refined position
    /// with the nodes its edges land on, once however many selections or
    /// names reach it. `synthetic` names it to the projection. It is keyed
    /// by the member's own key, so two members of one label are two
    /// positions, and shows the member's label.
    async fn graft_member(&mut self, type_name: &str, selected: &str, synthetic: &str) -> Result<Option<String>, String> {
        let refined_name = format!("{type_name} \"{selected}\"");
        if self.grafted.contains_key(&refined_name) {
            return Ok(Some(refined_name));
        }
        // A member of a type of another member's own shows its kind, as
        // the module's hop stamped it.
        let type_shown = match self.handed.get(type_name) {
            Some((_, kind)) => kind.clone(),
            None => movement_checker::types::position::shown_name(&self.typed()?, type_name).to_string(),
        };
        let refined_shown = format!("{type_shown} \"{}\"", self.input.walker.label_of(selected));
        if self.position(&refined_name).is_some() {
            return Ok(None);
        }
        let Some(descriptor) = self.input.walker.describe_member(selected).await? else { return Ok(None) };
        // The engine tells a type's members apart by the stamp their records
        // carry, which is the member type's id.
        let member_type = descriptor.get("typeId").and_then(Js::as_str).unwrap_or_default().to_string();
        let landings = self.landings_of(selected, &descriptor).await?;
        let projected = project_refined(self.input, &Refined { shown: &refined_shown, synthetic: &format!("{type_name}::{synthetic}"), descriptor: &descriptor, landings: &landings })?;
        let Some(Js::Obj(mut position)) = projected.position else { return Ok(None) };
        // A refusal of a name two members' types show prints the walk to
        // each by this label; the checker never reads one out of a key.
        if let Some((field, value)) = self.input.walker.labelled_by(selected) {
            position.insert("member".to_string(), Js::Obj(obj! { "of" => Js::str(type_name), "field" => Js::str(field), "value" => Js::str(value) }));
        }
        // The member is still one of the type, and the WHERE that picked it
        // ranges over the type: the type's own fields are read as the type
        // types them (`listName != "Portfolio"` against every list's names),
        // beside the member's own surface.
        if let Some(Js::Obj(unnarrowed)) = self.position(type_name).and_then(|p| p.get("properties")).cloned()
            && let Js::Obj(properties) = position.entry("properties".to_string()).or_insert_with(|| Js::Obj(Obj::new()))
        {
            for (name, field) in unnarrowed {
                properties.insert(name, field);
            }
        }
        for (target, landing) in projected.landings {
            positions_mut(&mut self.schema).insert(target, landing);
        }
        self.land_own_kinds(selected, (&refined_name, &refined_shown), &mut position).await?;
        for (target, landing) in landings {
            self.landed.entry(target).or_insert_with(|| (selected.to_string(), landing));
        }
        for (target, shape) in projected.create_shapes {
            self.entry("createShapes").entry(target).or_insert(shape);
        }

        positions_mut(&mut self.schema).insert(refined_name.clone(), Js::Obj(position));
        self.grafted.insert(refined_name.clone(), member_type);
        Ok(Some(refined_name))
    }

    /// Each polymorphic edge of `member`, grafted as `refined_name`, whose
    /// kind no position describes, landed on a type of the member's own:
    /// each sheet's `Tables` hands over its own Board, so a WHERE on the hop
    /// on chooses among what this member's hop handed over and is filed
    /// apart from the same WHERE off another member. Until a WHERE narrows
    /// it, the type reads any field, as the edge to a type nothing
    /// describes did, beside the fields its members are labelled with,
    /// which the WHERE reads. It shows where it is, never the kind alone:
    /// a record stamped with the kind would otherwise be read as this type,
    /// or, with two members narrowed, as two.
    async fn land_own_kinds(&mut self, member: &str, refined: (&str, &str), position: &mut Obj) -> Result<(), String> {
        let (refined_name, refined_shown) = refined;
        let Some(Js::Obj(edges)) = position.get_mut("edges") else { return Ok(()) };
        for (edge, schema) in edges.iter_mut() {
            let Some(kind) = schema.get("target").and_then(Js::as_str).map(str::to_string) else { continue };
            if self.position(&kind).is_some() {
                continue;
            }
            let handed = self.input.walker.members_handed_by(member, &kind).await?;
            if handed.is_empty() {
                continue;
            }
            let own = format!("{refined_name}-[:{edge}]->");
            let Js::Obj(schema) = schema else { continue };
            schema.insert("target".to_string(), Js::str(&own));
            let labelled = handed.iter().filter_map(|(_, data)| match data {
                Js::Obj(data) => Some(data),
                _ => None,
            });
            let mut properties = Obj::new();
            for (field, value) in labelled.flatten() {
                let kind = match value {
                    Js::Str(_) => "text",
                    Js::Num(_) => "number",
                    Js::Bool(_) => "boolean",
                    Js::Null | Js::Arr(_) | Js::Obj(_) => continue,
                };
                properties.entry(field.clone()).or_insert_with(|| Js::str(kind));
            }
            let landing = obj! { "displayName" => Js::str(format!("{refined_shown}-[:{edge}]->")), "properties" => Js::Obj(properties), "edges" => Js::Obj(Obj::new()), "openProperties" => Js::Bool(true) };
            positions_mut(&mut self.schema).insert(own.clone(), Js::Obj(landing));
            self.handed.insert(own, (member.to_string(), kind));
        }
        Ok(())
    }

    /// A record type the program names that the schema lacks: one a member
    /// of a type lands on (a table's changes, and the row each change
    /// holds), the member then grafted as a walk narrowed to it would be.
    /// The members searched are those the connection's root hands over,
    /// every one of them, whatever a walk grafted before: the name's verdict
    /// depends on what the connection holds, never on what else the project
    /// walks. A name none lands on is left unknown, and where it is written
    /// the checker says so.
    async fn ground_named(&mut self, named: &str) -> Result<(), String> {
        if !self.attempted.insert(format!("named:{named}")) {
            return Ok(());
        }
        let failed = |why: String| format!("finding the record type {named} failed: {why}");
        let mut landing_on = Vec::new();
        let schema = self.typed().map_err(failed)?;
        for (member, stamp) in self.input.walker.root_members().await.map_err(failed)? {
            let type_name = match stamped(&schema, &stamp) {
                Stamped::Key(key) => key.to_string(),
                Stamped::NoType => continue,
                Stamped::Ambiguous(ambiguous) => return Err(failed(ambiguous.message())),
            };
            let Some(descriptor) = self.input.walker.describe_member(&member).await.map_err(failed)? else { continue };
            let landings = self.landings_of(&member, &descriptor).await.map_err(failed)?;
            let shown: Vec<(&str, &str)> = landings.iter().map(|(target, landing)| (target.as_str(), shown(target, landing))).collect();
            if type_name_among(named, &shown) != TypeName::Unknown {
                landing_on.push((member, type_name));
            }
        }
        // Each member is grafted, so two that hold the name are two types
        // showing it, which the checker refuses by naming both.
        for (member, type_name) in landing_on {
            self.graft_member(&type_name, &member, &format!("named:{named}")).await.map_err(failed)?;
        }
        Ok(())
    }

    /// The nodes the member's edges land on that the schema has no position
    /// for, each walked to along the path the hop before it handed over, by
    /// the name its edge targets; and on from each landing the same way, so
    /// a landing's own edges land too (a table's changes, and the row each
    /// change holds). A node another member already landed on under the
    /// same key is that one type only where the module describes it alike:
    /// two descriptions under one key are refused, as the catalog refuses two
    /// entries under one id, since keeping either would check a program
    /// against the other's fields.
    async fn landings_of(&self, member: &str, descriptor: &Js) -> Result<Vec<(String, Js)>, String> {
        let mut landings: Vec<(String, Js)> = Vec::new();
        let mut to_walk: Vec<(String, Js)> = vec![(member.to_string(), descriptor.clone())];
        while let Some((from, descriptor)) = to_walk.pop() {
            for reference in descriptor.get("references").and_then(Js::as_array).unwrap_or_default() {
                let Some(target) = reference.get("targetTypeId").and_then(Js::as_str) else { continue };
                let earlier = self.landed.get(target);
                if (self.position(target).is_some() && earlier.is_none()) || landings.iter().any(|(t, _)| t == target) {
                    continue;
                }
                let Some(landing) = self.input.walker.describe_member_landing(&from, target).await? else { continue };
                if let Some((holder, earlier)) = earlier {
                    if let Some(why) = one_type_per_id(&[earlier.clone(), landing.clone()]) {
                        let walker = self.input.walker;
                        return Err(format!("{} and {} each hold a type '{}', and the module {why}", walker.label_of(holder), walker.label_of(member), shown(target, &landing)));
                    }
                    continue;
                }
                landings.push((target.to_string(), landing.clone()));
                to_walk.push((target.to_string(), landing));
            }
        }
        Ok(landings)
    }
}

/// The name a position or a described type shows, else its key.
fn shown<'a>(key: &'a str, described: &'a Js) -> &'a str {
    described.get("displayName").and_then(Js::as_str).unwrap_or(key)
}

fn positions_mut(schema: &mut Obj) -> &mut Obj {
    match schema.entry("positions".to_string()).or_insert_with(|| Js::Obj(Obj::new())) {
        Js::Obj(positions) => positions,
        other => {
            *other = Js::Obj(Obj::new());
            let Js::Obj(positions) = other else { unreachable!() };
            positions
        }
    }
}

/// A walked member to project, and the nodes its edges land on.
struct Refined<'a> {
    /// What the refined position shows: its type and its member's label.
    shown: &'a str,
    synthetic: &'a str,
    descriptor: &'a Js,
    landings: &'a [(String, Js)],
}

struct Projected {
    position: Option<Js>,
    landings: Vec<(String, Js)>,
    /// What a write along the member's edges creates, by landing.
    create_shapes: Vec<(String, Js)>,
}

/// `projectRefinedPosition`: the walked member as a position under its
/// refined name, projected with the nodes its edges land on, each under its
/// own name.
fn project_refined<W>(input: &Refining<'_, '_, W>, refined: &Refined) -> Result<Projected, String> {
    let entry = |type_id: &str, name: &str| Js::Obj(obj! { "typeId" => Js::str(type_id), "displayName" => Js::str(name), "readable" => Js::Bool(true), "writable" => Js::Bool(false) });
    let mut entries = input.entries.to_vec();
    entries.push(entry(refined.synthetic, refined.shown));
    let mut descriptors: IndexMap<String, Js> = [(refined.synthetic.to_string(), refined.descriptor.clone())].into_iter().collect();
    for (target, descriptor) in refined.landings {
        entries.push(entry(target, shown(target, descriptor)));
        descriptors.insert(target.clone(), descriptor.clone());
    }
    let projected = crate::schema::instance_schema_from_descriptors(&crate::schema::ProjectionInput {
        adapter_type: input.adapter,
        entries: &entries,
        reached: &[],
        descriptors: &descriptors,
        meta_descriptor: None,
        supports_in_place_update: false,
        edges_carry_properties: false,
        all_entries: None,
        lazily_walked: false,
    });
    let of = |map: &str, name: &str| projected.schema.get(map).and_then(|m| m.get(name)).cloned();
    // The projection keys the member by its synthetic id, showing its type
    // and label; it is grafted under the member's key, and a message about a
    // type it holds can say which member holds it.
    Ok(Projected {
        position: of("positions", refined.synthetic),
        landings: refined.landings.iter().filter_map(|(target, _)| Some((target.clone(), of("positions", target)?))).collect(),
        create_shapes: refined.landings.iter().filter_map(|(target, _)| Some((target.clone(), of("createShapes", target)?))).collect(),
    })
}

/// Which member a WHERE selects, or why it selects none.
#[derive(Debug, PartialEq)]
enum Selection {
    /// The member, and the positions in the WHERE's top level AND of the
    /// parts that decided it: the engine tests them first on a record not
    /// stamped as the member.
    Selected { member: String, by: Vec<usize> },
    /// The walk handed over no members of the type.
    NotPolymorphic,
    /// No member can answer any part of the WHERE while typing.
    Undecidable,
    /// The members answer it, and none of them is it.
    NoMatch,
    /// More than one member passes every part the members answer: a record
    /// of another would reach a later part typed as the one, so none is named.
    Several,
}

/// `selectMemberFor`, over the members the walk handed over.
fn select_member_for(members: &[(String, Js)], filter: &Expression) -> Selection {
    if members.is_empty() {
        return Selection::NotPolymorphic;
    }
    if !members.iter().any(|(_, data)| matches!(data, Js::Obj(data) if !decidable_conjuncts(filter, data).is_empty())) {
        return Selection::Undecidable;
    }
    let mut holding = selecting_members(members, filter);
    match (holding.pop(), holding.is_empty()) {
        (Some((member, by)), true) => Selection::Selected { member, by },
        (Some(_), false) => Selection::Several,
        (None, _) => Selection::NoMatch,
    }
}

/// `decidableConjuncts`: the parts of `filter` a member's own data answers.
fn decidable_conjuncts<'f>(filter: &'f Expression, data: &Obj) -> Vec<&'f Expression> {
    conjuncts(filter)
        .into_iter()
        .filter(|conjunct| movement_engine::filter::pure_leaf_keys(conjunct).is_some_and(|keys| keys.iter().all(|key| data.contains_key(key))))
        .collect()
}

/// `selectMember`: every member that every decidable part of `filter` holds
/// of, each with the positions of those parts among `filter`'s conjuncts.
fn selecting_members(members: &[(String, Js)], filter: &Expression) -> Vec<(String, Vec<usize>)> {
    members.iter().filter_map(|(name, data)| {
        let Js::Obj(data) = data else { return None };
        let decidable = decidable_conjuncts(filter, data);
        if decidable.is_empty() {
            return None;
        }
        let read = |key: &str| movement_engine::env::js_of_json(&crate::wire::json_of_js(data.get(key).unwrap_or(&Js::Null)));
        let holds = decidable.iter().all(|c| matches!(movement_engine::filter::evaluate_predicate(c, &read), Ok(movement_engine::js::Js::Bool(true))));
        let by = conjuncts(filter).into_iter().enumerate().filter(|(_, part)| decidable.iter().any(|d| std::ptr::eq(*d, *part))).map(|(at, _)| at).collect();
        holds.then(|| (name.clone(), by))
    }).collect()
}

/// `narrowByOf`: every key the members were labelled with.
fn narrow_by_of(members: &[(String, Js)]) -> Vec<String> {
    let mut fields: Vec<String> = Vec::new();
    for (_, data) in members {
        if let Js::Obj(data) = data {
            for key in data.keys() {
                if !fields.contains(key) {
                    fields.push(key.clone());
                }
            }
        }
    }
    fields
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;

    /// A workspace of two spreadsheets as a walk sees it: the root's
    /// `Spreadsheet` members, labelled with their data; each sheet's hop its
    /// own tables; each table its fields. A record of every hop asked.
    struct Sheets {
        asked: RefCell<Vec<String>>,
        failing: bool,
        /// The pipeline sheet holds a `Deals` table too, with fields of its
        /// own; each `Deals` its own `Deal Note`, the pipeline's a `Log`
        /// besides; each sheet a polymorphic `Tables` member labelled `Board`.
        clashing: bool,
        /// Both sheets are titled `Pipeline Sheet`.
        same_titles: bool,
    }

    fn member(kind: &str, id: &str, data: Js) -> Js {
        Js::Obj(obj! { "adapterType" => Js::str("sheets"), "recordType" => Js::str(kind), "identity" => Js::Obj(obj! { "kind" => Js::str("stable"), "recordId" => Js::str(id), "data" => data }) })
    }

    fn descriptor(name: &str, fields: Vec<Js>, references: Vec<Js>) -> Js {
        Js::Obj(obj! { "typeId" => Js::str(name), "displayName" => Js::str(name), "fields" => Js::Arr(fields), "references" => Js::Arr(references) })
    }

    fn text_field(name: &str) -> Js {
        Js::Obj(obj! { "fieldId" => Js::str(name), "displayName" => Js::str(name), "kind" => Js::str("string"), "writable" => Js::Bool(true) })
    }

    fn table_edge(id: &str, name: &str) -> Js {
        Js::Obj(obj! { "fieldId" => Js::str(id), "name" => Js::str(name), "targetTypeId" => Js::str(name), "cardinality" => Js::str("many"), "writable" => Js::Bool(true) })
    }

    /// A table the module keys by its own id, which differs from the name
    /// it shows: each sheet's `Deals` is its own type.
    fn keyed_edge(id: &str, name: &str) -> Js {
        Js::Obj(obj! { "fieldId" => Js::str(id), "name" => Js::str(name), "targetTypeId" => Js::str(id), "cardinality" => Js::str("many"), "writable" => Js::Bool(true) })
    }

    fn keyed(id: &str, name: &str, fields: Vec<Js>) -> Js {
        keyed_with(id, name, fields, Vec::new())
    }

    fn keyed_with(id: &str, name: &str, fields: Vec<Js>, references: Vec<Js>) -> Js {
        Js::Obj(obj! { "typeId" => Js::str(id), "displayName" => Js::str(name), "fields" => Js::Arr(fields), "references" => Js::Arr(references) })
    }

    /// A sheet's polymorphic edge, to members of kind `Table`.
    fn tables_edge() -> Js {
        Js::Obj(obj! { "fieldId" => Js::str("Tables"), "name" => Js::str("Tables"), "targetTypeId" => Js::str("Table"), "cardinality" => Js::str("many"), "writable" => Js::Bool(true) })
    }

    /// A sheet's polymorphic `Tables` member labelled `Board`, its fields its own.
    fn board(id: &str) -> Js {
        member("Table", id, Js::Obj(obj! { "Name" => Js::str("Board") }))
    }

    impl Walk for Sheets {
        async fn edges_from(&self, position: &Js, _: Option<&Js>) -> Result<Js, String> {
            let kind = position.get("recordType").and_then(Js::as_str).unwrap_or_default().to_string();
            let id = position.get("identity").and_then(|i| i.get("recordId")).and_then(Js::as_str).unwrap_or_default().to_string();
            self.asked.borrow_mut().push(format!("{kind}:{id}"));
            if self.failing && kind == "Spreadsheet" {
                return Err("the sheet is gone".into());
            }
            let data = |title: &str, owner: &str| Js::Obj(obj! { "Title" => Js::str(title), "Owner" => Js::str(owner) });
            Ok(match (kind.as_str(), id.as_str()) {
                ("meta", _) => Js::Obj(obj! {
                    "descriptor" => descriptor("meta", vec![], vec![Js::Obj(obj! { "fieldId" => Js::str("Spreadsheet"), "name" => Js::str("Spreadsheet"), "targetTypeId" => Js::str("Spreadsheet") })]),
                    "targetPositions" => Js::Obj(obj! {
                        "sh1" => member("Spreadsheet", "sh1", data("Pipeline Sheet", "ops")),
                        "sh2" => member("Spreadsheet", "sh2", data(if self.same_titles { "Pipeline Sheet" } else { "Other Sheet" }, "sales")),
                    }),
                }),
                ("Spreadsheet", "sh1") if self.clashing => Js::Obj(obj! {
                    "descriptor" => descriptor("Sheet — Pipeline Sheet", vec![], vec![keyed_edge("tblE", "Deals"), tables_edge()]),
                    "targetPositions" => Js::Obj(obj! { "tblE" => member("Table", "tblE", Js::Obj(obj! { "Name" => Js::str("Deals") })), "bE" => board("bE") }),
                }),
                ("Table", "tblE") if self.clashing => Js::Obj(obj! {
                    "descriptor" => keyed_with("tblE", "Deals", vec![text_field("Stage")], vec![keyed_edge("nE", "Deal Note"), keyed_edge("tblL", "Log")]),
                    "targetPositions" => Js::Obj(obj! { "nE" => member("Note", "nE", Js::Obj(Obj::new())), "tblL" => member("Table", "tblL", Js::Obj(Obj::new())) }),
                }),
                ("Table", "tblD") if self.clashing => Js::Obj(obj! {
                    "descriptor" => keyed_with("tblD", "Deals", vec![text_field("Amount")], vec![keyed_edge("nD", "Deal Note")]),
                    "targetPositions" => Js::Obj(obj! { "nD" => member("Note", "nD", Js::Obj(Obj::new())) }),
                }),
                ("Note", "nE") => Js::Obj(obj! { "descriptor" => keyed("nE", "Deal Note", vec![text_field("Text")]) }),
                ("Note", "nD") => Js::Obj(obj! { "descriptor" => keyed("nD", "Deal Note", vec![text_field("Body")]) }),
                ("Table", "tblL") => Js::Obj(obj! { "descriptor" => keyed("tblL", "Log", vec![text_field("Text")]) }),
                ("Table", "bE") => Js::Obj(obj! { "descriptor" => keyed("Board — bE", "Board", vec![text_field("Owner")]) }),
                ("Table", "bD") => Js::Obj(obj! { "descriptor" => keyed("Board — bD", "Board", vec![text_field("Size")]) }),
                ("Spreadsheet", "sh2") if self.clashing => Js::Obj(obj! {
                    "descriptor" => descriptor("Sheet — Other Sheet", vec![], vec![keyed_edge("tblD", "Deals"), tables_edge()]),
                    "targetPositions" => Js::Obj(obj! { "tblD" => member("Table", "tblD", Js::Obj(obj! { "Name" => Js::str("Deals") })), "bD" => board("bD") }),
                }),
                ("Spreadsheet", "sh1") => Js::Obj(obj! {
                    "descriptor" => descriptor("Sheet — Pipeline Sheet", vec![], vec![table_edge("tblC", "Companies")]),
                    "targetPositions" => Js::Obj(obj! { "tblC" => member("Table", "tblC", Js::Obj(obj! { "Name" => Js::str("Companies") })) }),
                }),
                ("Table", "tblE") => Js::Obj(obj! { "descriptor" => keyed("tblE", "Deals", vec![text_field("Stage")]) }),
                ("Spreadsheet", "sh2") => Js::Obj(obj! {
                    "descriptor" => descriptor("Sheet — Other Sheet", vec![], vec![keyed_edge("tblD", "Deals")]),
                    "targetPositions" => Js::Obj(obj! { "tblD" => member("Table", "tblD", Js::Obj(obj! { "Name" => Js::str("Deals") })) }),
                }),
                // A company's notes, each by its author: two levels on from the table.
                ("Table", "tblC") => Js::Obj(obj! {
                    "descriptor" => descriptor("Companies", vec![text_field("Name"), text_field("Stage")], vec![table_edge("Notes", "Company Note")]),
                    "targetPositions" => Js::Obj(obj! { "Notes" => member("Note", "tblC", Js::Obj(Obj::new())) }),
                }),
                ("Note", "tblC") => Js::Obj(obj! {
                    "descriptor" => descriptor("Company Note", vec![text_field("Text")], vec![table_edge("Author", "Person")]),
                    "targetPositions" => Js::Obj(obj! { "Author" => member("Person", "p1", Js::Obj(Obj::new())) }),
                }),
                ("Person", "p1") => Js::Obj(obj! { "descriptor" => descriptor("Person", vec![text_field("Email")], vec![]) }),
                ("Table", "tblD") => Js::Obj(obj! { "descriptor" => keyed("tblD", "Deals", vec![text_field("Amount")]) }),
                _ => Js::Null,
            })
        }
    }

    /// The unnarrowed connection: one `Spreadsheet` collection whose type
    /// carries only its title.
    fn schema() -> Js {
        Js::parse(br#"{"positions":{"Spreadsheet":{"properties":{"Title":"text"},"edges":{}}},"collections":{"Spreadsheet":{"target":"Spreadsheet"}},"writableRoots":{}}"#).unwrap()
    }

    fn program(body: &str) -> String {
        format!("import {{ sheets }} from adapters\ns = connect sheets\n\nfunction m() {{\n{body}\n}}\n")
    }

    fn chains(source: &str) -> Vec<InstanceChain> {
        let program = crate::check::parse(source).map_err(|e| e.message).unwrap();
        instance_chains(&program.statements, &BTreeMap::new())
    }

    fn block_on<F: std::future::Future>(future: F) -> F::Output {
        tokio::runtime::Builder::new_current_thread().build().unwrap().block_on(future)
    }

    fn refined_with(walk: &Sheets, source: &str) -> Result<Js, String> {
        let walker = Walker::new(walk, "sheets");
        let found = chains(source);
        block_on(refine_instance_schema(schema(), &found.iter().collect::<Vec<_>>(), &Refining { adapter: "sheets", entries: &[], walker: &walker }))
    }

    fn refined(source: &str) -> (Js, Vec<String>) {
        let walk = Sheets { asked: RefCell::new(Vec::new()), failing: false, clashing: false, same_titles: false };
        let schema = refined_with(&walk, source).expect("the walk answers");
        (schema, walk.asked.into_inner())
    }

    /// The unnarrowed connection of a module that keys its sheets `tblSheet`
    /// and shows `Spreadsheet`, its members still stamped by the name: a
    /// module released before ids were the identity.
    fn keyed_schema() -> Js {
        Js::parse(br#"{"positions":{"tblSheet":{"displayName":"Spreadsheet","properties":{"Title":"text"},"edges":{}}},"collections":{"Spreadsheet":{"target":"tblSheet"}},"writableRoots":{}}"#).unwrap()
    }

    fn refined_keyed(source: &str) -> Js {
        let walk = Sheets { asked: RefCell::new(Vec::new()), failing: false, clashing: false, same_titles: false };
        let walker = Walker::new(&walk, "sheets");
        let found = chains(source);
        block_on(refine_instance_schema(keyed_schema(), &found.iter().collect::<Vec<_>>(), &Refining { adapter: "sheets", entries: &[], walker: &walker })).expect("the walk answers")
    }

    /// Members read as the type their stamp names, by the engine's one
    /// stamp function: a stamp that is a type's name is that type's key.
    #[test]
    fn a_member_stamped_with_a_types_name_is_a_member_of_the_type_keyed_by_its_id() {
        let source = program(&format!("{SELECT}\n  write sheet-[:Companies]-> {{ Name: \"Acme\" }}"));
        let schema = refined_keyed(&source);
        assert_eq!(map(&schema, "refinements").iter().map(|(_, v)| v.as_str()).collect::<Vec<_>>(), [r#"tblSheet "sh1""#], "{}", schema.to_json());
    }

    /// An author reads a narrowed member by the name its type shows and the
    /// member's label, never by the type's key.
    #[test]
    fn a_narrowed_member_shows_its_types_name_and_its_label() {
        let source = program(&format!("{SELECT}\n  return sheet.Nope"));
        let schema = refined_keyed(&source);
        let shown = schema.get("positions").and_then(|p| p.get(r#"tblSheet "sh1""#)).and_then(|p| p.get("displayName")).and_then(Js::as_str).map(str::to_string);
        assert_eq!(shown.as_deref(), Some(r#"Spreadsheet "Pipeline Sheet""#), "{}", schema.to_json());
    }

    /// The members the root hands over are read as the types their stamps
    /// name when a name only they hold is searched.
    #[test]
    fn a_name_only_members_hold_is_searched_among_members_stamped_with_a_types_name() {
        let source = "import { sheets } from adapters\ns = connect sheets\n\nfunction g(n: <s-[:`Company Note`]->>) {\n  return n.Text\n}\n";
        let schema = refined_keyed(source);
        assert!(schema.get("positions").and_then(|p| p.get(r#"tblSheet "sh1""#)).is_some(), "{}", schema.to_json());
    }

    /// The workspace with the pipeline sheet's type keyed `shtPipeline`,
    /// which differs from the name it shows.
    struct KeyedMembers(Sheets);

    impl Walk for KeyedMembers {
        async fn edges_from(&self, position: &Js, cursor: Option<&Js>) -> Result<Js, String> {
            let mut answer = self.0.edges_from(position, cursor).await?;
            if let Js::Obj(answer) = &mut answer
                && let Some(Js::Obj(descriptor)) = answer.get_mut("descriptor")
                && descriptor.get("typeId").and_then(Js::as_str) == Some("Sheet — Pipeline Sheet")
            {
                descriptor.insert("typeId".into(), Js::str("shtPipeline"));
            }
            Ok(answer)
        }
    }

    /// The clashing workspace with each sheet's `Deals` keyed `Deals`, the
    /// id its name is, as a module gives a table its name for its id.
    struct OneId(Sheets);

    impl Walk for OneId {
        async fn edges_from(&self, position: &Js, cursor: Option<&Js>) -> Result<Js, String> {
            let one_id = |at: &mut Obj, key: &str| {
                if matches!(at.get(key).and_then(Js::as_str), Some("tblE" | "tblD")) {
                    at.insert(key.into(), Js::str("Deals"));
                }
            };
            let mut answer = self.0.edges_from(position, cursor).await?;
            if let Js::Obj(answer) = &mut answer
                && let Some(Js::Obj(descriptor)) = answer.get_mut("descriptor")
            {
                one_id(descriptor, "typeId");
                if let Some(Js::Arr(references)) = descriptor.get_mut("references") {
                    for reference in references {
                        if let Js::Obj(reference) = reference {
                            one_id(reference, "targetTypeId");
                        }
                    }
                }
            }
            Ok(answer)
        }
    }

    /// The review's C1 beside the review's I1: the name both sheets hold,
    /// with keys equal to names, is refused naming both sheets, whether it
    /// is named alone or two walks each reach one sheet's `Deals`.
    #[test]
    fn two_sheets_whose_deals_the_module_gives_one_id_are_refused_naming_both() {
        let header = "import { sheets } from adapters\ns = connect sheets\n\n";
        let named = format!("{header}function score(d: <s-[:Deals]->>) {{\n  return d.Stage\n}}\n");
        let walked = program(&format!("  p = {PIPELINE_DEALS} {{ return d.Stage }}\n  o = {OTHER_DEALS} {{ return e.Amount }}"));
        for source in [named, walked] {
            let walk = OneId(Sheets { asked: RefCell::new(Vec::new()), failing: false, clashing: true, same_titles: false });
            let walker = Walker::new(&walk, "sheets");
            let found = chains(&source);
            let refused = block_on(refine_instance_schema(schema(), &found.iter().collect::<Vec<_>>(), &Refining { adapter: "sheets", entries: &[], walker: &walker })).unwrap_err();
            assert!(refused.contains("Pipeline Sheet and Other Sheet each hold a type 'Deals', and the module lists two different types under the id 'Deals'"), "{source}: {refused}");
        }
    }

    /// The member a WHERE selects is told apart from the type's other
    /// members by the stamp its records carry, the member type's id, so the
    /// schema files that id, not the name it shows.
    #[test]
    fn a_selected_member_is_filed_by_the_id_its_records_are_stamped_with() {
        let keyed = KeyedMembers(Sheets { asked: RefCell::new(Vec::new()), failing: false, clashing: false, same_titles: false });
        let walker = Walker::new(&keyed, "sheets");
        let source = program(&format!("{SELECT}\n  write sheet-[:Companies]-> {{ Name: \"Acme\" }}"));
        let found = chains(&source);
        let schema = block_on(refine_instance_schema(schema(), &found.iter().collect::<Vec<_>>(), &Refining { adapter: "sheets", entries: &[], walker: &walker })).unwrap();
        assert_eq!(map(&schema, "selectedMembers").iter().map(|(_, v)| v.as_str()).collect::<Vec<_>>(), ["shtPipeline"], "{}", schema.to_json());
    }

    /// The clashing workspace refined by the chains of several files at
    /// once, as a project's check gathers them, and what the walk asked.
    fn refined_clashing(files: &[&str]) -> (Js, Vec<String>) {
        refined_over(Sheets { asked: RefCell::new(Vec::new()), failing: false, clashing: true, same_titles: false }, files)
    }

    fn refined_over(walk: Sheets, files: &[&str]) -> (Js, Vec<String>) {
        let walker = Walker::new(&walk, "sheets");
        let found: Vec<InstanceChain> = files.iter().flat_map(|file| chains(file)).collect();
        let schema = block_on(refine_instance_schema(schema(), &found.iter().collect::<Vec<_>>(), &Refining { adapter: "sheets", entries: &[], walker: &walker }))
            .expect("the walk answers");
        (schema, walk.asked.into_inner())
    }

    fn map(schema: &Js, name: &str) -> Vec<(String, String)> {
        match schema.get(name) {
            Some(Js::Obj(entries)) => entries.iter().map(|(k, v)| (k.clone(), v.as_str().map(str::to_string).unwrap_or_else(|| v.to_json()))).collect(),
            _ => Vec::new(),
        }
    }

    /// What `listen-fire check` says of `source` against the refined schema:
    /// each diagnostic's code and message.
    fn checked(schema: &Js, source: &str) -> Vec<(String, String)> {
        let catalog = format!(
            r#"{{"adapters":{{"sheets":{{"canFire":false,"constructionArgs":[],"schemas":{{"":{}}}}}}},"credentials":{{}},"plugins":{{}}}}"#,
            schema.to_json()
        );
        let catalog = movement_parser::catalog::types::CatalogSnapshot::load(&catalog).unwrap();
        let options = movement_checker::CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
        movement_checker::check_source(source, &catalog, options)
            .unwrap()
            .into_iter()
            .filter(|d| d.severity.is_none())
            .map(|d| (d.code, d.message))
            .collect()
    }

    const SELECT: &str = "  sheet = only(s-[x:Spreadsheet WHERE x.Title == \"Pipeline Sheet\"]->)\n  if (sheet == null) { fail(\"none\") }";

    #[test]
    fn a_selection_grafts_the_member_it_selects_under_the_key_the_checker_looks_up() {
        let source = program(&format!("{SELECT}\n  write sheet-[:Companies]-> {{ Name: \"Acme\" }}"));
        let (schema, asked) = refined(&source);
        let refinements = map(&schema, "refinements");
        assert_eq!(refinements.iter().map(|(_, v)| v.as_str()).collect::<Vec<_>>(), [r#"Spreadsheet "sh1""#], "keyed by the member's own key");
        let shown = schema.get("positions").and_then(|p| p.get(r#"Spreadsheet "sh1""#)).and_then(|p| p.get("displayName")).map(Js::to_json);
        assert_eq!(shown.as_deref(), Some(r#""Spreadsheet \"Pipeline Sheet\"""#), "shown by its label");
        assert_eq!(map(&schema, "selectedMembers").iter().map(|(_, v)| v.as_str()).collect::<Vec<_>>(), ["Sheet — Pipeline Sheet"], "the TYPE the member lands, not its addressing name");
        assert_eq!(schema.get("narrowBy").map(Js::to_json).as_deref(), Some(r#"{"Spreadsheet":["Title","Owner"]}"#));
        // The root, the selected sheet, its one table: never the sheet it did not select.
        assert_eq!(asked, ["meta:", "Spreadsheet:sh1", "Table:tblC", "Note:tblC", "Person:p1"]);
        assert_eq!(checked(&schema, &source), Vec::<(String, String)>::new());

        let misspelled = program(&format!("{SELECT}\n  write sheet-[:Companies]-> {{ Nmae: \"Acme\" }}"));
        let found = checked(&refined(&misspelled).0, &misspelled);
        assert_eq!(found.iter().map(|(c, _)| c.as_str()).collect::<Vec<_>>(), ["MOV_WRITE_UNKNOWN_FIELD"], "{found:?}");
        let elsewhere = program(&format!("{SELECT}\n  write sheet-[:Deals]-> {{ Amount: \"1\" }}"));
        let found = checked(&refined(&elsewhere).0, &elsewhere);
        assert_eq!(found.iter().map(|(c, _)| c.as_str()).collect::<Vec<_>>(), ["MOV_LINKED_UNKNOWN_EDGE"], "the other sheet's table: {found:?}");
    }

    /// The narrowing names, by their places in the WHERE's top level AND
    /// (nested ANDs flattened), the parts the members' labels decided, in
    /// each shape a label decides by; a part no label answers is not named.
    #[test]
    fn a_selection_names_the_parts_that_decided_it() {
        let decided_by = |hop_where: &str| {
            let (schema, _) = refined(&program(&format!("  y = s-[x:Spreadsheet WHERE {hop_where}]->")));
            assert_eq!(map(&schema, "selectedMembers").iter().map(|(_, v)| v.as_str()).collect::<Vec<_>>(), ["Sheet — Pipeline Sheet"], "{hop_where}");
            map(&schema, "selectedBy").into_iter().map(|(_, v)| v).collect::<Vec<_>>()
        };
        assert_eq!(decided_by("x.Stage == \"Live\" AND x.Title == \"Pipeline Sheet\""), ["[1]"]);
        assert_eq!(decided_by("x.Stage == \"Live\" AND x.Title IN [\"Pipeline Sheet\"]"), ["[1]"]);
        assert_eq!(decided_by("x.Stage == \"Live\" AND x.Title != \"Other Sheet\""), ["[1]"]);
        assert_eq!(decided_by("x.Stage == \"Live\" AND x.Owner == \"ops\""), ["[1]"]);
        assert_eq!(decided_by("x.Owner == \"ops\" AND x.Stage == \"Live\" AND x.Title == \"Pipeline Sheet\""), ["[0,2]"]);
        assert_eq!(decided_by("(x.Stage == \"Live\" AND x.Owner == \"ops\") AND x.Title == \"Pipeline Sheet\""), ["[1,2]"]);
    }

    /// A member is selected only when it is the one member the WHERE's
    /// decidable parts leave: where two pass (`!=` a name no sheet has, `IN`
    /// both names), a record of the other would reach a later part typed as
    /// the one, so nothing is narrowed and nothing is recorded as unselected.
    #[test]
    fn a_where_that_leaves_more_than_one_member_selects_none() {
        for hop_where in ["x.Title != \"No Such Sheet\"", "x.Title IN [\"Pipeline Sheet\", \"Other Sheet\"]"] {
            let (schema, _) = refined(&program(&format!("  y = s-[x:Spreadsheet WHERE {hop_where}]->")));
            assert_eq!(map(&schema, "selectedMembers"), Vec::<(String, String)>::new(), "{hop_where}");
            assert_eq!(map(&schema, "refinements"), Vec::<(String, String)>::new(), "{hop_where}");
            assert_eq!(map(&schema, "unselected"), Vec::<(String, String)>::new(), "{hop_where}");
        }
    }

    #[test]
    fn a_selection_in_a_write_s_refusal_handler_narrows_as_one_in_an_else_does() {
        let handler = "  y = s-[x:Spreadsheet WHERE x.Owner == \"sales\"]->";
        for write in ["write", "w = write"] {
            let source = program(&format!("{SELECT}\n  {write} sheet-[:Companies]-> {{ Name: \"Acme\" }} else (why) {{\n  {handler}\n  }}"));
            let (schema, _) = refined(&source);
            let mut found: Vec<String> = map(&schema, "refinements").into_iter().map(|(_, v)| v).collect();
            found.sort();
            assert_eq!(found, [r#"Spreadsheet "sh1""#, r#"Spreadsheet "sh2""#], "{write}");
        }
    }

    #[test]
    fn a_landing_s_own_edges_land_too() {
        let source = program(&format!("{SELECT}\n  write sheet-[:Companies]-> {{ Name: \"Acme\" }}"));
        let (schema, _) = refined(&source);
        let target = |position: &str, edge: &str| schema.get("positions").and_then(|p| p.get(position)).and_then(|p| p.get("edges")).and_then(|e| e.get(edge)).and_then(|e| e.get("target")).map(Js::to_json);
        assert_eq!(target("Companies", "Company Note").as_deref(), Some(r#""Company Note""#), "{}", schema.to_json());
        assert_eq!(target("Company Note", "Person").as_deref(), Some(r#""Person""#));
        let email = schema.get("positions").and_then(|p| p.get("Person")).and_then(|p| p.get("properties")).and_then(|p| p.get("Email"));
        assert!(email.is_some(), "the second level's fields: {}", schema.to_json());
    }

    /// The stamps the check hands the run for `source` against the schema.
    fn stamps(schema: &Js, source: &str) -> Vec<serde_json::Value> {
        let catalog = format!(
            r#"{{"adapters":{{"sheets":{{"canFire":false,"constructionArgs":[],"schemas":{{"":{}}}}}}},"credentials":{{}},"plugins":{{}}}}"#,
            schema.to_json()
        );
        let catalog = movement_parser::catalog::types::CatalogSnapshot::load(&catalog).unwrap();
        let options = movement_checker::CheckOptions { upgrading_from: None, limiting_function: None, zones: &movement_checker::host::native::NativeZones };
        let program = crate::check::parse(source).map_err(|e| e.message).unwrap();
        movement_checker::answer::check_answer(&program, &catalog, options).stamps
    }

    #[test]
    fn a_write_off_the_member_hands_the_run_the_type_the_check_resolved() {
        // The record the WHERE chose carries only its type (`Spreadsheet`),
        // which has no `Companies` edge: the run creates what the check
        // resolved off the member.
        let source = program(&format!("{SELECT}\n  write sheet-[:Companies]-> {{ Name: \"Acme\" }}"));
        let (schema, _) = refined(&source);
        assert_eq!(stamps(&schema, &source), [serde_json::json!({ "path": "/statements/2/body/2/write/target", "writtenType": "Companies" })]);
        let named = program(&format!("{SELECT}\n  write sheet-[:Companies]-><Companies> {{ Name: \"Acme\" }}"));
        assert_eq!(stamps(&refined(&named).0, &named), Vec::<serde_json::Value>::new(), "a type the write names is the run's already");
    }

    #[test]
    fn a_conjunction_a_field_that_names_no_type_and_a_second_spelling_each_narrow() {
        for (where_, sheet) in [
            ("x.Title == \"Pipeline Sheet\" AND x.Owner == \"ops\"", "sh1"),
            ("x.Owner == \"sales\"", "sh2"),
            ("x.Title == \"Pipeline Sheet\" AND x.Rows >= 5", "sh1"),
        ] {
            let (schema, _) = refined(&program(&format!("  y = s-[x:Spreadsheet WHERE {where_}]->")));
            assert_eq!(map(&schema, "refinements").iter().map(|(_, v)| v.clone()).collect::<Vec<_>>(), [format!("Spreadsheet \"{sheet}\"")], "{where_}");
        }
        let (schema, asked) = refined(&program("  a = s-[x:Spreadsheet WHERE x.Title == \"Pipeline Sheet\"]->\n  b = s-[x:Spreadsheet WHERE \"Pipeline Sheet\" == x.Title]->"));
        assert_eq!(map(&schema, "refinements").len(), 2, "two keys");
        assert!(map(&schema, "refinements").iter().all(|(_, v)| v == r#"Spreadsheet "sh1""#), "one position");
        assert_eq!(asked.iter().filter(|a| a.starts_with("Spreadsheet:")).count(), 1, "one walk");
    }

    #[test]
    fn a_where_the_members_cannot_decide_leaves_the_type_as_it_was() {
        for where_ in ["x.Missing == \"x\"", "x.Title == \"Pipeline Sheet\" OR x.Missing == \"x\"", "x.Title == AI(\"which sheet?\")"] {
            let (schema, _) = refined(&program(&format!("  y = s-[x:Spreadsheet WHERE {where_}]->")));
            assert!(schema.get("refinements").is_none() && schema.get("unselected").is_none(), "{where_}: {}", schema.to_json());
            assert!(schema.get("narrowBy").is_some(), "{where_}: how the type narrows is recorded all the same");
        }
    }

    #[test]
    fn a_where_the_members_decide_and_none_satisfies_is_refused_where_it_is_written() {
        let source = program("  sheet = only(s-[x:Spreadsheet WHERE x.Title == \"Pipeline Shet\"]->)\n  if (sheet == null) { fail(\"none\") }\n  write sheet-[:Companies]-> { Name: \"Acme\" }");
        let (schema, _) = refined(&source);
        assert!(schema.get("refinements").is_none());
        assert_eq!(map(&schema, "unselected").iter().map(|(_, v)| v.as_str()).collect::<Vec<_>>(), [r#"["Pipeline Sheet","Other Sheet"]"#]);
        let found = checked(&schema, &source);
        assert_eq!(
            found,
            [("MOV_UNKNOWN_POSITION".to_string(), "'s' has no Spreadsheet whose Title is \"Pipeline Shet\" — it has: \"Pipeline Sheet\", \"Other Sheet\" — did you mean 'Pipeline Sheet'?".to_string())]
        );
    }

    #[test]
    fn a_walk_the_module_fails_fails_the_refinement() {
        let walk = Sheets { asked: RefCell::new(Vec::new()), failing: true, clashing: false, same_titles: false };
        let failed = refined_with(&walk, &program(SELECT)).unwrap_err();
        assert!(failed.contains("the sheet is gone"), "{failed}");
    }

    #[test]
    fn chains_are_found_through_bindings_blocks_handles_and_typed_parameters() {
        let source = "import { sheets } from adapters\ns = connect sheets\n\nfunction m() {\n  a = only(s-[x:Spreadsheet WHERE x.Title == \"A\"]->)\n  s-[y:Spreadsheet WHERE y.Title == \"B\"]-> {\n    write y-[:Companies]-> { Name: \"n\" }\n  }\n  h = write s-[:Spreadsheet]-> { Title: \"C\" }\n  z = h-[:Companies]->\n}\n\nfunction n(t: <s-[:Spreadsheet]->>) {\n  w = t-[:Companies]->\n}\n";
        let found: Vec<(Vec<String>, Option<String>)> = chains(source)
            .into_iter()
            .map(|c| {
                let steps = c.steps.iter().map(|s| match s {
                    TraversalStep::Edge(edge) => format!("{}{}", edge.edge_type_id, if edge.expression_filter.is_some() { "?" } else { "" }),
                    _ => "·".into(),
                });
                (steps.collect(), c.start_position)
            })
            .collect();
        let chain = |steps: &[&str], start: Option<&str>| (steps.iter().map(|s| s.to_string()).collect::<Vec<_>>(), start.map(str::to_string));
        assert_eq!(
            found,
            [
                chain(&["Spreadsheet?"], None),
                chain(&["Spreadsheet?"], None),
                chain(&["Spreadsheet?", "Companies"], None),
                chain(&["Spreadsheet"], None),
                chain(&["Spreadsheet", "Companies"], None),
                // The parameter's type names its record type, walked or not.
                chain(&[], Some("Spreadsheet")),
                chain(&["Companies"], Some("Spreadsheet")),
            ]
        );
    }

    /// A type the program names that only a member's edges land on (a
    /// sheet's table's notes) is grafted as a walk narrowed to that member
    /// would graft it, with nothing in the program walking there.
    #[test]
    fn a_type_named_only_by_a_parameter_grounds_the_member_it_lands_under() {
        let source = "import { sheets } from adapters\ns = connect sheets\n\nfunction g(n: <s-[:`Company Note`]->>) {\n  return n.Text\n}\n";
        let (schema, asked) = refined(source);
        assert_eq!(checked(&schema, source), Vec::<(String, String)>::new(), "{}", schema.to_json());
        assert!(schema.get("positions").and_then(|p| p.get("Spreadsheet \"sh1\"")).is_some(), "{}", schema.to_json());
        assert_eq!(map(&schema, "refinements"), Vec::<(String, String)>::new(), "no WHERE selected it");
        assert_eq!(asked, ["meta:", "Spreadsheet:sh1", "Table:tblC", "Note:tblC", "Person:p1", "Spreadsheet:sh2", "Table:tblD"]);
        let misspelled = source.replace("n.Text", "n.Txt");
        let found = checked(&refined(&misspelled).0, &misspelled);
        assert_eq!(found.iter().map(|(c, _)| c.as_str()).collect::<Vec<_>>(), ["MOV_UNKNOWN_PROPERTY"], "{found:?}");
        let nowhere = source.replace("Company Note", "Company Nte");
        let found = checked(&refined(&nowhere).0, &nowhere);
        assert_eq!(found.iter().map(|(c, _)| c.as_str()).collect::<Vec<_>>(), ["MOV_UNKNOWN_POSITION"], "{found:?}");
    }

    /// `<… | null>` grounds as the type alone: the record may be absent,
    /// and its type is still one the refinement grafts.
    #[test]
    fn a_type_that_may_be_absent_grounds_as_the_type_alone() {
        let source = "import { sheets } from adapters\ns = connect sheets\n\nfunction g(n: <s-[:`Company Note`]-> | null>): <s-[:`Company Note`]-> | null> {\n  w: <s-[:`Company Note`]-> | null> = n\n  return w\n}\n";
        let plain = source.replace(" | null", "");
        let (schema, asked) = refined(source);
        let (plain_schema, plain_asked) = refined(&plain);
        assert_eq!(asked, plain_asked);
        assert_eq!(schema.to_json(), plain_schema.to_json());
        assert_eq!(chains(source).len(), chains(&plain).len());
        assert!(!chains(source).is_empty());
    }

    #[test]
    fn a_listen_on_a_traversal_walks_its_hops_and_one_in_the_settings_form_walks_none() {
        let source = "import { sheets } from adapters\ns = connect sheets\n\nfunction f(c: <s-[:Company]->>) {\n  return c\n}\n\nlisten to s-[x:Spreadsheet WHERE x.Title == \"A\"]->-[:Companies]-> fire f\nlisten to s { events: [\"row.created\"] } fire f\n";
        let found: Vec<Vec<String>> = chains(source)
            .into_iter()
            .map(|c| {
                c.steps
                    .iter()
                    .map(|s| match s {
                        TraversalStep::Edge(edge) => format!("{}{}", edge.edge_type_id, if edge.expression_filter.is_some() { "?" } else { "" }),
                        _ => "·".into(),
                    })
                    .collect()
            })
            .collect();
        assert_eq!(found, [vec![], vec!["Spreadsheet?".to_string(), "Companies".to_string()]], "the parameter's type, then the listen's hops");
    }

    /// The review's I1: a type named by its name alone has one verdict,
    /// whatever else the project walks. Both sheets hold a `Deals`. `a.mvt`
    /// names `Deals` alone beside a walk to the pipeline sheet's; `b.mvt`
    /// walks the other sheet's. The check of `a.mvt` alone (the chains of
    /// its file only, as the check of one program by its path gathers them)
    /// and the project's check (both files' chains) say the same of `a.mvt`,
    /// in either order of its statements.
    ///
    /// The tool files each table under its own id, so the verdict both
    /// agree on is `MOV_TYPE_NAME_AMBIGUOUS`, and the walk to the pipeline
    /// sheet's `Deals` reads that table's own `Stage`.
    #[test]
    fn a_type_named_alone_has_one_verdict_whatever_else_the_project_walks() {
        let header = "import { sheets } from adapters\ns = connect sheets\n\n";
        let named = "function score(d: <s-[:Deals]->>) {\n  return d.Stage\n}\n";
        let walked = "function m() {\n  sheet = only(s-[x:Spreadsheet WHERE x.Title == \"Pipeline Sheet\"]->)\n  if (sheet == null) { fail(\"none\") }\n  p = sheet-[d:Deals]-> { return d.Stage }\n}\n";
        let b = format!("{header}function o() {{\n  sheet = only(s-[y:Spreadsheet WHERE y.Title == \"Other Sheet\"]->)\n  if (sheet == null) {{ fail(\"none\") }}\n  q = sheet-[e:Deals]-> {{ return e.Amount }}\n}}\n");
        for a in [format!("{header}{named}\n{walked}"), format!("{header}{walked}\n{named}")] {
            let alone = checked(&refined_clashing(&[&a]).0, &a);
            let project = checked(&refined_clashing(&[&a, &b]).0, &a);
            let project_b_first = checked(&refined_clashing(&[&b, &a]).0, &a);
            // The verdict, and each member it names; the order it lists them
            // in is the order they were described.
            for verdict in [&alone, &project, &project_b_first] {
                assert_eq!(verdict.iter().map(|(code, _)| code.as_str()).collect::<Vec<_>>(), ["MOV_TYPE_NAME_AMBIGUOUS"], "{a}: {verdict:?}");
                let message = &verdict[0].1;
                let walks = [r#"`<s-[m:Spreadsheet WHERE m.Title == "Pipeline Sheet"]->-[:Deals]->>`"#, r#"`<s-[m:Spreadsheet WHERE m.Title == "Other Sheet"]->-[:Deals]->>`"#];
                assert!(walks.iter().all(|walk| message.contains(walk)), "{message}");
                assert!(!message.contains("tbl"), "the refusal speaks in names: {message}");
            }
        }
        // Each walk the refusal prints checks in the name's place; its alias
        // is not the connection's own name `s`, which it would hide.
        for walk in ["<s-[m:Spreadsheet WHERE m.Title == \"Pipeline Sheet\"]->-[:Deals]->>", "<s-[m:Spreadsheet WHERE m.Title == \"Other Sheet\"]->-[:Deals]->>"] {
            let pasted = format!("{header}function score(d: {walk}) {{\n  return 1\n}}\n");
            assert_eq!(checked(&refined_clashing(&[&pasted]).0, &pasted), Vec::<(String, String)>::new(), "{walk}");
        }
        let walked_only = format!("{header}{walked}");
        assert_eq!(checked(&refined_clashing(&[&walked_only, &b]).0, &walked_only), Vec::<(String, String)>::new(), "a walk to one sheet's Deals reads its own fields");
    }

    const PIPELINE_DEALS: &str = "s-[x:Spreadsheet WHERE x.Title == \"Pipeline Sheet\"]->-[d:Deals]->";
    const OTHER_DEALS: &str = "s-[y:Spreadsheet WHERE y.Title == \"Other Sheet\"]->-[e:Deals]->";

    fn checked_lines(lines: &[&str]) -> Vec<(String, String)> {
        let source = program(&lines.join("\n"));
        checked(&refined_clashing(&[&source]).0, &source)
    }

    fn codes(found: &[(String, String)]) -> Vec<&str> {
        found.iter().map(|(code, _)| code.as_str()).collect()
    }

    /// Two members that each hold a type of one name hold two types: the
    /// one walked first is not the other's, whichever comes first, and the
    /// message names the type as the module shows it.
    #[test]
    fn two_members_that_each_hold_a_type_of_one_name_keep_two_types() {
        let pipeline = format!("  p = {PIPELINE_DEALS} {{ return d.Stage }}");
        let other_stage = format!("  o = {OTHER_DEALS} {{ return e.Stage }}");
        let other_amount = format!("  o = {OTHER_DEALS} {{ return e.Amount }}");
        let (pipeline, other_stage) = (pipeline.as_str(), other_stage.as_str());
        for (lines, why) in [([pipeline, other_stage], "the other sheet's Deals walked second"), ([other_stage, pipeline], "the other sheet's Deals walked first")] {
            let found = checked_lines(&lines);
            assert_eq!(codes(&found), ["MOV_UNKNOWN_PROPERTY"], "{why}: {found:?}");
            assert!(found[0].1.starts_with("Deals has no field 'Stage'") && found[0].1.contains("Amount") && !found[0].1.contains("tbl"), "{why}: {found:?}");
        }
        assert_eq!(checked_lines(&[&other_amount, pipeline]), Vec::<(String, String)>::new(), "the pipeline sheet's own Stage, walked second");
    }

    /// The types a member's type lands on are the member's too: each
    /// sheet's `Deals` has its own `Deal Note`.
    #[test]
    fn a_landing_s_own_landings_are_the_member_s_own() {
        let pipeline = format!("  p = {PIPELINE_DEALS}-[n:`Deal Note`]-> {{ return n.Text }}");
        let other = format!("  o = {OTHER_DEALS}-[k:`Deal Note`]-> {{ return k.Text }}");
        let (pipeline, other) = (pipeline.as_str(), other.as_str());
        for lines in [[pipeline, other], [other, pipeline]] {
            let found = checked_lines(&lines);
            assert_eq!(codes(&found), ["MOV_UNKNOWN_PROPERTY"], "{found:?}");
            assert!(found[0].1.starts_with("`Deal Note` has no field 'Text'") && found[0].1.contains("Body") && !found[0].1.contains("nD"), "{found:?}");
        }
    }

    /// The review's I3: a write off a row of one sheet's `Deals`, along an
    /// edge only that table has, checks clean once both tables are walked,
    /// and the row's own type has the edge, so the run finds what it creates
    /// from the row's stamp alone.
    #[test]
    fn a_write_off_a_row_along_an_edge_only_its_member_has_checks_and_types() {
        let other = format!("  o = {OTHER_DEALS} {{ return e.Amount }}");
        let write = format!("  {PIPELINE_DEALS} {{\n    write d-[:Log]-> {{ Text: \"n\" }}\n  }}");
        let (other, write) = (other.as_str(), write.as_str());
        for lines in [[other, write], [write, other]] {
            let source = program(&lines.join("\n"));
            let schema = refined_clashing(&[&source]).0;
            assert_eq!(checked(&schema, &source), Vec::<(String, String)>::new(), "{source}");
            let target = schema.get("positions").and_then(|p| p.get("tblE")).and_then(|p| p.get("edges")).and_then(|e| e.get("Log")).and_then(|e| e.get("target")).map(Js::to_json);
            assert_eq!(target.as_deref(), Some(r#""tblL""#), "{}", schema.to_json());
        }
    }

    /// A type only a record field holds (the catalog's `heldOnly`) is not
    /// one a program may name, so the search does not take it for one: a
    /// name it shows is searched among the members as any unknown name is.
    #[test]
    fn a_type_only_a_record_field_holds_is_not_offered_by_the_search() {
        let schema = Js::parse(br#"{"positions":{"Spreadsheet":{"properties":{"Title":"text"},"edges":{}},"tblM":{"displayName":"Money","heldOnly":true,"properties":{"Amount":"text"},"edges":{}}},"collections":{"Spreadsheet":{"target":"Spreadsheet"}},"writableRoots":{}}"#).unwrap();
        let walk = Sheets { asked: RefCell::new(Vec::new()), failing: false, clashing: false, same_titles: false };
        let walker = Walker::new(&walk, "sheets");
        let source = "import { sheets } from adapters\ns = connect sheets\n\nfunction f(m: <s-[:Money]->>) {\n  return m\n}\n";
        let found = chains(source);
        let refined = block_on(refine_instance_schema(schema, &found.iter().collect::<Vec<_>>(), &Refining { adapter: "sheets", entries: &[], walker: &walker })).unwrap();
        assert_eq!(walk.asked.borrow().first().map(String::as_str), Some("meta:"), "searched among the members: {}", refined.to_json());
    }

    /// The review's M2: two sheets of one title are two members, so a WHERE
    /// on the title selects neither alone.
    #[test]
    fn two_members_of_one_label_are_two_members() {
        let source = program(&format!("{SELECT}\n  write sheet-[:Companies]-> {{ Name: \"Acme\" }}"));
        let (schema, _) = refined_over(Sheets { asked: RefCell::new(Vec::new()), failing: false, clashing: false, same_titles: true }, &[&source]);
        assert_eq!(map(&schema, "refinements"), Vec::<(String, String)>::new(), "{}", schema.to_json());
    }

    /// The review's I2: a polymorphic member of one label through each
    /// sheet, narrowed by a WHERE through each, in both orders, is two
    /// refined positions with their own fields.
    #[test]
    fn a_member_of_one_label_through_each_of_two_members_is_two_refined_types() {
        let pipeline = "  p = s-[x:Spreadsheet WHERE x.Title == \"Pipeline Sheet\"]->-[t:Tables WHERE t.Name == \"Board\"]-> { return t.Owner }";
        let other = "  o = s-[y:Spreadsheet WHERE y.Title == \"Other Sheet\"]->-[u:Tables WHERE u.Name == \"Board\"]-> { return u.Size }";
        let pipeline_size = pipeline.replace("t.Owner", "t.Size");
        for lines in [[pipeline, other], [other, pipeline]] {
            assert_eq!(checked_lines(&lines), Vec::<(String, String)>::new(), "{lines:?}");
        }
        for lines in [[pipeline_size.as_str(), other], [other, pipeline_size.as_str()]] {
            assert_eq!(codes(&checked_lines(&lines)), ["MOV_UNKNOWN_PROPERTY"], "the pipeline sheet's Board has no Size: {lines:?}");
        }
    }

    /// What a narrowing of the second hop must leave as it was: one sheet's
    /// Board read by a field it has; a hop to a sheet's tables that no WHERE
    /// narrows, which reads any field as before; and a WHERE on the tables
    /// with none on the sheets, whose landing has no `Tables` edge.
    #[test]
    fn a_second_hop_no_where_narrows_and_a_single_sheet_check_as_before() {
        let pipeline = "  p = s-[x:Spreadsheet WHERE x.Title == \"Pipeline Sheet\"]->-[t:Tables WHERE t.Name == \"Board\"]-> { return t.Owner }";
        assert_eq!(checked_lines(&[pipeline]), Vec::<(String, String)>::new(), "one sheet's Board, by its own field");
        let unnarrowed = "  p = s-[x:Spreadsheet WHERE x.Title == \"Pipeline Sheet\"]->-[t:Tables]-> { return t.Size }";
        let other = "  o = s-[y:Spreadsheet WHERE y.Title == \"Other Sheet\"]->-[u:Tables]-> { return u.Owner }";
        for lines in [[unnarrowed, other], [other, unnarrowed]] {
            assert_eq!(checked_lines(&lines), Vec::<(String, String)>::new(), "a hop no WHERE narrows lands as before: {lines:?}");
        }
        let unnarrowed_sheets = "  p = s-[x:Spreadsheet]->-[t:Tables WHERE t.Name == \"Board\"]-> { return t.Size }";
        assert_eq!(codes(&checked_lines(&[unnarrowed_sheets])), ["MOV_TRAVERSE_UNKNOWN_EDGE"], "the unnarrowed sheet has no Tables edge");
    }

    const HEADER: &str = "import { sheets } from adapters\ns = connect sheets\n\n";

    /// A program with no type written by a walk asks the module what it
    /// asked before types could be: a one hop type in each place one is
    /// written, a one hop type with a WHERE, and a name only a member holds
    /// where 0.18.1 did not search for it. The list was read at the head
    /// before the change.
    #[test]
    fn a_program_with_no_written_walk_asks_what_it_asked_before() {
        let source = format!(
            "{HEADER}type L = <s-[:`Deal Note`]->>\n\
             function f(c: <s-[:Spreadsheet]->>, t: <s-[z:Spreadsheet WHERE z.Title == \"Other Sheet\"]->>): <s-[:Spreadsheet]->> {{\n  \
               w: <s-[:Spreadsheet]->> = c\n  \
               v: <s-[:Log]->[]> = []\n  \
               n = node {{ sheets: <s-[:Spreadsheet]->> }}\n  \
               g = (k: <s-[:Spreadsheet]->[]>, h: <(x: <s-[:Spreadsheet]->>) => <text>>) => 1\n  \
               p = {PIPELINE_DEALS} {{ return d.Stage }}\n  \
               if (c is <s-[:Spreadsheet]->>) {{\n    return c\n  }}\n  \
               return w\n\
             }}\n\
             function log(l: <s-[:Log]->>) {{\n  return l.Text\n}}\n"
        );
        let (_, asked) = refined_clashing(&[&source]);
        assert_eq!(asked, ["meta:", "Spreadsheet:sh1", "Table:tblE", "Note:nE", "Table:tblL", "Spreadsheet:sh2", "Table:tblD", "Note:nD"], "{source}");
    }

    /// The same pin with nothing to hide an extra ask: no name only a member
    /// holds is searched in a signature, so a chain the visitor sent that the
    /// body's walk did not would describe a member this list lacks. The body's
    /// walk selects one sheet; the types are written by one hop names only,
    /// among them a name only a member holds in a place that never searched
    /// for it.
    #[test]
    fn a_program_whose_only_walk_selects_one_sheet_asks_for_that_sheet_alone() {
        let source = format!(
            "{HEADER}function f(c: <s-[:Spreadsheet]->>) {{\n  \
               v: <s-[:Log]->[]> = []\n  \
               o = {OTHER_DEALS} {{ return e.Amount }}\n  \
               return o\n\
             }}\n"
        );
        let (_, asked) = refined_clashing(&[&source]);
        assert_eq!(asked, ["meta:", "Spreadsheet:sh2", "Table:tblD", "Note:nD"], "{source}");
    }

    const OTHER_TYPE: &str = "s-[y:Spreadsheet WHERE y.Title == \"Other Sheet\"]->-[:Deals]->";
    const PIPELINE_TYPE: &str = "s-[x:Spreadsheet WHERE x.Title == \"Pipeline Sheet\"]->-[:Deals]->";

    /// The member each selection filed, by the key it is filed under.
    fn selections(schema: &Js) -> Vec<(String, String)> {
        map(schema, "refinements")
    }

    /// What `files[0]` gets from the checker, refined by every file's chains.
    fn checked_among(files: &[&str]) -> Vec<(String, String)> {
        checked(&refined_clashing(files).0, files[0])
    }

    #[test]
    fn a_type_written_by_its_walk_files_the_sheet_its_where_selects() {
        let reads = |field: &str| format!("{HEADER}function read(d: <{OTHER_TYPE}>) {{\n  return d.{field}\n}}\n");
        let body = program(&format!("  o = {OTHER_DEALS} {{ return e.Amount }}"));
        let (by_body, _) = refined_clashing(&[&body]);
        let (by_type, _) = refined_clashing(&[&reads("Amount")]);
        assert_eq!(selections(&by_type), selections(&by_body), "the key the checker looks up, and the other sheet: {}", by_type.to_json());
        assert_eq!(selections(&by_type).iter().map(|(_, v)| v.as_str()).collect::<Vec<_>>(), [r#"Spreadsheet "sh2""#]);
        assert_eq!(checked(&by_type, &reads("Amount")), Vec::<(String, String)>::new(), "the other sheet's Deals has Amount");
        let refused = checked_among(&[&reads("Stage")]);
        assert_eq!(codes(&refused), ["MOV_UNKNOWN_PROPERTY"], "{refused:?}");
        assert!(refused[0].1.starts_with("Deals has no field 'Stage'"), "{refused:?}");
    }

    /// The type's walk asks what the same walk in a body asks: the root, the
    /// sheet it selects and what that sheet holds, never the other sheet.
    #[test]
    fn a_type_s_walk_asks_only_for_the_sheet_it_selects() {
        let typed = format!("{HEADER}function read(d: <{OTHER_TYPE}>) {{\n  return d.Amount\n}}\n");
        let body = program(&format!("  o = {OTHER_DEALS} {{ return e.Amount }}"));
        let (_, by_type) = refined_clashing(&[&typed]);
        let (_, by_body) = refined_clashing(&[&body]);
        assert_eq!(by_type, by_body);
        assert!(by_type.iter().any(|hop| hop == "Spreadsheet:sh2"), "{by_type:?}");
        assert!(!by_type.iter().any(|hop| ["sh1", "tblE", "nE", "bE", "tblL"].iter().any(|other| hop.ends_with(other))), "{by_type:?}");
    }

    /// Each place a type is written, with the walk written there alone: the
    /// sheet it selects is filed, nothing of the other sheet is asked, and
    /// the program checks clean.
    #[test]
    fn a_walk_written_in_each_place_a_type_is_written_files_its_sheet() {
        let w = OTHER_TYPE;
        // A text feeds the places that take a value, so no other written
        // type holds the walk. The checker refuses the text as no record,
        // which says nothing of where the walk lands, so only the walk's own
        // refusals are held against each place.
        let lookup = "function lookup(x: <text>) {\n  return x\n}\n";
        let places = [
            ("a parameter", format!("function read(d: <{w}>) {{\n  return d.Amount\n}}\n")),
            ("a return", format!("{lookup}function pick(x: <text>): <{w}> {{\n  return lookup(x)\n}}\nfunction read(x: <text>) {{\n  return pick(x).Amount\n}}\n")),
            ("a closure's parameter", format!("function read() {{\n  pick = (d: <{w}>) => d.Amount\n  return pick\n}}\n")),
            ("a closure's return", format!("{lookup}function read() {{\n  pick = (x: <text>): <{w}> => lookup(x)\n  return pick\n}}\n")),
            ("a typed variable", format!("{lookup}function read(x: <text>) {{\n  d: <{w}> = lookup(x)\n  return d.Amount\n}}\n")),
            ("a type alias", format!("type OtherDeal = <{w}>\nfunction read(d: <OtherDeal>) {{\n  return d.Amount\n}}\n")),
            ("a declared node's edge", format!("function read() {{\n  n = node {{ deals: <{w}> }}\n  return n\n}}\n")),
            ("a union member", format!("function read(d: <{w} | s-[:Spreadsheet]->>) {{\n  return d\n}}\n")),
            ("a list of records", format!("function read(ds: <{w}[]>) {{\n  return map(ds, (d) => d.Amount)\n}}\n")),
            ("a function type's parameter", format!("function read(f: <(d: <{w}>) => <text>>) {{\n  return f\n}}\n")),
            ("a function type's return", format!("function read(f: <(x: <text>) => <{w}>>) {{\n  return f\n}}\n")),
            ("an IS test", format!("{lookup}function read(x: <text>) {{\n  d = lookup(x)\n  if (d is <{w}>) {{\n    return 1\n  }}\n  return 0\n}}\n")),
        ];
        let walk_refusals = ["MOV_TRAVERSE_UNKNOWN_EDGE", "MOV_UNKNOWN_POSITION", "MOV_UNKNOWN_PROPERTY"];
        for (place, body) in &places {
            let source = format!("{HEADER}{body}");
            let (schema, asked) = refined_clashing(&[&source]);
            assert_eq!(selections(&schema).iter().map(|(_, v)| v.as_str()).collect::<Vec<_>>(), [r#"Spreadsheet "sh2""#], "{place}: {}", schema.to_json());
            assert!(!asked.iter().any(|hop| hop == "Spreadsheet:sh1"), "{place}: {asked:?}");
            let found = checked(&schema, &source);
            assert!(!codes(&found).iter().any(|code| walk_refusals.contains(code)), "{place}: {found:?}");
        }
    }

    /// The walk written as a field of a record of values reaches the sheet it
    /// selects, as one written as a parameter does.
    #[test]
    fn a_walk_written_as_a_field_of_a_record_of_values_files_its_sheet() {
        let source = format!("{HEADER}function read(r: <{{ d: {OTHER_TYPE} }}>) {{\n  return r.d.Amount\n}}\n");
        let (schema, asked) = refined_clashing(&[&source]);
        assert_eq!(selections(&schema).iter().map(|(_, v)| v.as_str()).collect::<Vec<_>>(), [r#"Spreadsheet "sh2""#], "{}", schema.to_json());
        assert_eq!(asked, ["meta:", "Spreadsheet:sh2", "Table:tblD", "Note:nD"]);
        assert_eq!(checked(&schema, &source), Vec::<(String, String)>::new());
    }

    /// The walk written as a member of a union of values (`(walk | sheet)[]`)
    /// reaches the sheet it selects.
    #[test]
    fn a_walk_written_as_a_member_of_a_union_of_values_files_its_sheet() {
        let source = format!("{HEADER}function read(ds: <({OTHER_TYPE} | s-[:Spreadsheet]->)[]>) {{\n  return ds\n}}\n");
        let (schema, asked) = refined_clashing(&[&source]);
        assert_eq!(selections(&schema).iter().map(|(_, v)| v.as_str()).collect::<Vec<_>>(), [r#"Spreadsheet "sh2""#], "{}", schema.to_json());
        assert_eq!(asked, ["meta:", "Spreadsheet:sh2", "Table:tblD", "Note:nD"]);
        assert_eq!(checked(&schema, &source), Vec::<(String, String)>::new());
    }

    /// A walk that may be absent (`| null`, or a record's key written `d?:`)
    /// reaches the sheet it selects, whether it is the type of a value, a
    /// member of a list or a key of a record.
    #[test]
    fn a_walk_written_with_null_files_its_sheet() {
        let w = OTHER_TYPE;
        let places = [
            ("a parameter", format!("function read(d: <{w} | null>) {{\n  return d\n}}\n")),
            ("a list whose members may be absent", format!("function read(ds: <({w} | null)[]>) {{\n  return ds\n}}\n")),
            ("a key that may be left out", format!("function read(r: <{{ d?: {w} }}>) {{\n  return r\n}}\n")),
        ];
        for (place, body) in &places {
            let source = format!("{HEADER}{body}");
            let (schema, asked) = refined_clashing(&[&source]);
            assert_eq!(selections(&schema).iter().map(|(_, v)| v.as_str()).collect::<Vec<_>>(), [r#"Spreadsheet "sh2""#], "{place}: {}", schema.to_json());
            assert_eq!(asked, ["meta:", "Spreadsheet:sh2", "Table:tblD", "Note:nD"], "{place}");
            assert_eq!(checked(&schema, &source), Vec::<(String, String)>::new(), "{place}");
        }
    }

    /// A body walk off a parameter typed by a walk starts from that type's
    /// whole chain, so the edge it takes is looked up on the sheet the WHERE
    /// selects. The parameter's type is sent too, as every written walk is.
    #[test]
    fn a_body_walk_off_a_parameter_typed_by_a_walk_starts_at_the_type_s_chain() {
        let source = format!("{HEADER}function read(d: <{OTHER_TYPE}>) {{\n  return d-[n:`Deal Note`]-> {{ return n.Body }}\n}}\n");
        let steps: Vec<(Vec<String>, Option<String>)> = chains(&source)
            .into_iter()
            .map(|chain| {
                let steps = chain.steps.iter().map(|step| match step {
                    TraversalStep::Edge(edge) => format!("{}{}", edge.edge_type_id, if edge.expression_filter.is_some() { "?" } else { "" }),
                    _ => "·".into(),
                });
                (steps.collect(), chain.start_position)
            })
            .collect();
        let chain = |steps: &[&str]| (steps.iter().map(|step| step.to_string()).collect::<Vec<_>>(), None);
        assert_eq!(steps, [chain(&["Spreadsheet?", "Deals"]), chain(&["Spreadsheet?", "Deals", "Deal Note"])]);
        let (schema, asked) = refined_clashing(&[&source]);
        assert_eq!(asked, ["meta:", "Spreadsheet:sh2", "Table:tblD", "Note:nD"]);
        assert_eq!(checked(&schema, &source), Vec::<(String, String)>::new());
    }

    /// A declared edge of two hops with no WHERE: 0.18.1 sent no chain for a
    /// declared edge, so the module was never contacted and the checker read
    /// the catalog as the tool had left it. Now the walk is sent as a body's
    /// is, and a walk with no WHERE selects nothing to describe, so the
    /// module is still not asked and the checker says what it said of the
    /// unrefined catalog.
    #[test]
    fn a_two_hop_declared_edge_with_no_where_asks_nothing_and_checks_as_it_did() {
        let source = format!("{HEADER}function read() {{\n  n = node {{ deals: <s-[:Spreadsheet]->-[:Deals]->> }}\n  return n\n}}\n");
        let (schema, asked) = refined_clashing(&[&source]);
        assert_eq!(asked, Vec::<String>::new());
        let before = checked(&self::schema(), &source);
        assert_eq!(codes(&before), ["MOV_TRAVERSE_UNKNOWN_EDGE"], "{before:?}");
        assert_eq!(checked(&schema, &source), before, "{}", schema.to_json());

        // A catalog that holds both hops accepts it, and the tool still
        // asks nothing.
        let holding = Js::parse(br#"{"positions":{"Spreadsheet":{"properties":{"Title":"text"},"edges":{"Deals":{"target":"Deals"}}},"Deals":{"properties":{"Amount":"text"},"edges":{}}},"collections":{"Spreadsheet":{"target":"Spreadsheet"}},"writableRoots":{}}"#).unwrap();
        let walk = Sheets { asked: RefCell::new(Vec::new()), failing: false, clashing: true, same_titles: false };
        let walker = Walker::new(&walk, "sheets");
        let found = chains(&source);
        let refined = block_on(refine_instance_schema(holding.clone(), &found.iter().collect::<Vec<_>>(), &Refining { adapter: "sheets", entries: &[], walker: &walker })).expect("the walk answers");
        assert_eq!(walk.asked.into_inner(), Vec::<String>::new());
        assert_eq!(checked(&holding, &source), Vec::<(String, String)>::new(), "accepted before");
        assert_eq!(checked(&refined, &source), Vec::<(String, String)>::new(), "{}", refined.to_json());
    }

    /// A type's walk, a body's walk and the search for a name only the
    /// pipeline sheet holds (`Log`) reach one sheet: whichever file comes
    /// first, the selection is filed under one key, the sheet is one
    /// position, and the type's file gets one verdict.
    #[test]
    fn a_type_s_walk_and_a_body_s_walk_land_on_one_key_in_either_order() {
        let typed = format!("{HEADER}function read(d: <{PIPELINE_TYPE}>) {{\n  return d.Stage\n}}\n");
        let body = program(&format!("  p = {PIPELINE_DEALS} {{ return d.Stage }}"));
        let named = format!("{HEADER}function log(l: <s-[:Log]->>) {{\n  return l.Text\n}}\n");
        let sheets = |schema: &Js| match schema.get("positions") {
            Some(Js::Obj(positions)) => positions.keys().filter(|key| key.starts_with("Spreadsheet \"") && key.ends_with('"')).cloned().collect::<Vec<_>>(),
            _ => Vec::new(),
        };
        let (alone, _) = refined_clashing(&[&typed]);
        for other in [&body, &named] {
            for files in [[typed.as_str(), other.as_str()], [other.as_str(), typed.as_str()]] {
                let (schema, _) = refined_clashing(&files);
                assert_eq!(selections(&schema), selections(&alone), "{files:?}: {}", schema.to_json());
                assert_eq!(sheets(&schema), [r#"Spreadsheet "sh1""#], "{files:?}");
                assert_eq!(checked(&schema, &typed), Vec::<(String, String)>::new(), "{files:?}");
                assert_eq!(checked(&schema, other), Vec::<(String, String)>::new(), "{files:?}");
            }
        }
    }

    /// The design's refusals, each as the same walk in a body gets it, with
    /// nothing described that the WHERE does not select.
    #[test]
    fn a_type_s_walk_is_refused_as_the_body_s_walk_is() {
        let as_type = |walk: &str| format!("{HEADER}function read(d: <{walk}>) {{\n  return d.Amount\n}}\n");
        let as_body = |walk: &str| program(&format!("  o = {walk} {{ return 1 }}"));
        let cases = [
            ("a WHERE that selects none", "s-[y:Spreadsheet WHERE y.Title == \"Nope\"]->-[:Deals]->", "MOV_UNKNOWN_POSITION"),
            ("a WHERE that selects both", "s-[y:Spreadsheet WHERE y.Title != \"Nope\"]->-[:Deals]->", "MOV_TRAVERSE_UNKNOWN_EDGE"),
            ("no WHERE", "s-[:Spreadsheet]->-[:Deals]->", "MOV_TRAVERSE_UNKNOWN_EDGE"),
        ];
        for (why, walk, code) in cases {
            let (typed, typed_asked) = refined_clashing(&[&as_type(walk)]);
            let found = checked(&typed, &as_type(walk));
            assert_eq!(codes(&found), [code], "{why}: {found:?}");
            let body_walk = walk.replace("-[:Deals]->", "-[e:Deals]->");
            let (body, body_asked) = refined_clashing(&[&as_body(&body_walk)]);
            assert_eq!(found[0].1, checked(&body, &as_body(&body_walk))[0].1, "{why}: the body's words");
            assert_eq!(typed_asked, body_asked, "{why}");
            assert!(typed_asked.iter().all(|hop| hop == "meta:"), "{why}: no sheet described: {typed_asked:?}");
        }
    }

    /// Two sheets of one title: the WHERE selects neither alone, so the type
    /// stays on the sheet type, as the body's walk does, and neither sheet
    /// is described.
    #[test]
    fn a_type_s_walk_through_two_sheets_of_one_label_is_refused_as_the_body_s_walk_is() {
        let typed = format!("{HEADER}function read(d: <{PIPELINE_TYPE}>) {{\n  return d.Stage\n}}\n");
        let body = program(&format!("  p = {PIPELINE_DEALS} {{ return d.Stage }}"));
        let same = || Sheets { asked: RefCell::new(Vec::new()), failing: false, clashing: true, same_titles: true };
        let (typed_schema, typed_asked) = refined_over(same(), &[&typed]);
        let (body_schema, body_asked) = refined_over(same(), &[&body]);
        let found = checked(&typed_schema, &typed);
        assert_eq!(codes(&found), ["MOV_TRAVERSE_UNKNOWN_EDGE"], "{found:?}");
        assert_eq!(found[0].1, checked(&body_schema, &body)[0].1);
        assert_eq!(typed_asked, body_asked);
        assert_eq!(typed_asked, ["meta:"]);
    }

    /// A type's WHERE that reads a top level name or a parameter is refused,
    /// and no sheet is described for it.
    #[test]
    fn a_type_s_where_that_reads_a_name_is_refused_and_describes_no_sheet() {
        let top = format!("{HEADER}title = \"Other Sheet\"\nfunction read(d: <s-[y:Spreadsheet WHERE y.Title == title]->-[:Deals]->>) {{\n  return d.Amount\n}}\n");
        let parameter = format!("{HEADER}function read(title: <text>, d: <s-[y:Spreadsheet WHERE y.Title == title]->-[:Deals]->>) {{\n  return d.Amount\n}}\n");
        let (schema, asked) = refined_clashing(&[&top]);
        assert_eq!(codes(&checked(&schema, &top)), ["MOV_TYPE_WHERE_NOT_LITERAL"]);
        assert!(asked.iter().all(|hop| hop == "meta:"), "{asked:?}");
        let (schema, asked) = refined_clashing(&[&parameter]);
        assert!(!checked(&schema, &parameter).is_empty(), "refused");
        assert!(asked.iter().all(|hop| hop == "meta:"), "{asked:?}");
    }

    /// A type's walk through an edge the catalog lacks gets the walk's own
    /// unknown edge error, never the old advice to write one hop; off the
    /// root it asks the module nothing, off a selected sheet what the body's
    /// walk asks.
    #[test]
    fn a_type_s_walk_through_an_edge_the_catalog_lacks_gets_the_walk_s_error() {
        let as_type = |walk: &str| format!("{HEADER}function read(d: <{walk}>) {{\n  return d\n}}\n");
        let off_root = as_type("s-[:Nope]->-[:Deals]->");
        let (schema, asked) = refined_clashing(&[&off_root]);
        let found = checked(&schema, &off_root);
        assert_eq!(codes(&found), ["MOV_TRAVERSE_UNKNOWN_EDGE"], "{found:?}");
        assert!(!found[0].1.contains("one hop"), "{found:?}");
        assert_eq!(asked, Vec::<String>::new());
        let off_sheet = as_type("s-[y:Spreadsheet WHERE y.Title == \"Other Sheet\"]->-[:Nope]->");
        let (schema, asked) = refined_clashing(&[&off_sheet]);
        let found = checked(&schema, &off_sheet);
        assert_eq!(codes(&found), ["MOV_TRAVERSE_UNKNOWN_EDGE"], "{found:?}");
        assert!(!found[0].1.contains("one hop"), "{found:?}");
        let (_, body_asked) = refined_clashing(&[&program("  o = s-[y:Spreadsheet WHERE y.Title == \"Other Sheet\"]->-[e:Nope]-> { return 1 }")]);
        assert_eq!(asked, body_asked);
    }
}
