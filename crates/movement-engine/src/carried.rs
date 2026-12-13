//! Records that come with the fields the program reads: a hop's fetch names
//! (`fields`) each field the program text reads off the records the hop
//! lands on, and a module may answer each record with those values beside
//! its position. A field read takes such a value in place of the
//! `getFieldValue` call (crate::traverse `landed_field`); a field that did
//! not come is asked for, as before.
//!
//! The names are found by syntax, with no typing: every `alias.field` the
//! walk's own WHERE and ORDER BY clauses, its later hops and the block its
//! head opens read, and the bare names a hop's own WHERE reads off its
//! record. A name that is not a field costs nothing (the module ignores it);
//! a field missed costs the one call it always did.
//!
//! A carried value belongs to the record handle it came with and lives as
//! long as the position data it came with: a refresh replaces that data and
//! drops it, and a write through the handle (an update or a delete of the
//! record) drops it from every copy of the handle ([`Carried::void`]). A
//! write to another record, a create or a write to another system drops
//! nothing. That is sound because a module is told to send with a record only
//! what it would answer from the data that travelled with the record: for
//! such a module a field read is answered from that record's position data
//! whatever else the run writes, so the carried value and the call agree
//! until the position data is replaced. The engine trusts what a module
//! sends.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use movement_parser::ast::{Span, Statement};
use movement_parser::lowering::expression::{EdgeStep, Expression, TraversalStep};
use serde_json::Value as Json;

use crate::js::Js;

/// Every `alias.field` some program text reads, in the order first read.
#[derive(Debug, Default, Clone)]
pub(crate) struct FieldReads(Vec<(String, String)>);

impl FieldReads {
    /// What a block's body reads, its nested blocks and closures included.
    pub(crate) fn of_body(body: &[Statement]) -> FieldReads {
        let mut reads = FieldReads::default();
        if let Ok(json) = serde_json::to_value(body) {
            reads.add_program_text(&json);
        }
        reads
    }

    /// These reads and those of `steps`' own WHERE and ORDER BY clauses.
    pub(crate) fn with_steps(&self, steps: &[TraversalStep]) -> FieldReads {
        let mut reads = self.clone();
        for step in steps {
            reads.add_step(step);
        }
        reads
    }

    /// These reads and those of `expression`.
    pub(crate) fn with_expression(&self, expression: Option<&Expression>) -> FieldReads {
        let mut reads = self.clone();
        if let Some(expression) = expression {
            reads.add_expression(expression);
        }
        reads
    }

    /// The fields a hop's fetch names: the bare names its own WHERE and
    /// ORDER BY read off its record (`is_field` says whether a name the
    /// author did not root at the alias is the record's, not a variable), then
    /// every read of its alias. Empty for a hop whose record nothing reads.
    pub(crate) fn named(&self, step: &EdgeStep, is_field: &dyn Fn(&str) -> bool) -> Vec<String> {
        let reads = self.with_steps(std::slice::from_ref(&TraversalStep::Edge(step.clone())));
        let mut names: Vec<String> = Vec::new();
        let mut name = |field: &str| {
            if !names.iter().any(|named| named == field) {
                names.push(field.to_string());
            }
        };
        for own in own_clauses(step) {
            own_reads(own, &mut |field, field_only| {
                if field_only || is_field(field) {
                    name(field);
                }
            });
        }
        if let Some(alias) = &step.alias {
            for (root, field) in &reads.0 {
                if root == alias {
                    name(field);
                }
            }
        }
        names
    }

    fn add(&mut self, root: &str, field: &str) {
        if !self.0.iter().any(|(r, f)| r == root && f == field) {
            self.0.push((root.to_string(), field.to_string()));
        }
    }

    fn add_step(&mut self, step: &TraversalStep) {
        if let TraversalStep::Edge(step) = step {
            for clause in own_clauses(step) {
                self.add_expression(clause);
            }
        }
    }

    /// Every `root.field` inside `expression`, through the hops of a walk it
    /// holds.
    fn add_expression(&mut self, expression: &Expression) {
        if let Expression::Traverse { alias_root: Some(root), steps, expression: read, .. } = expression
            && steps.is_empty()
            && let Some(field) = first_member(read)
        {
            self.add(root, field);
        }
        let hops = match expression {
            Expression::Traverse { steps, .. } | Expression::Exists { steps, .. } => steps.as_slice(),
            _ => &[],
        };
        for hop in hops {
            self.add_step(hop);
        }
        for inner in movement_checker::families::values::sub_expressions(expression) {
            self.add_expression(inner);
        }
    }

    /// Each expression slot and each block head in a statement tree written
    /// out as JSON (the tree's own walk: crate::nested `direct_slots`).
    fn add_program_text(&mut self, json: &Json) {
        match json {
            Json::Object(object) => {
                if let (Some(Json::String(raw)), Some(_)) = (object.get("raw"), object.get("span")) {
                    self.add_slot(raw);
                    return;
                }
                if let Some(Json::String(hops)) = object.get("hopsRaw") {
                    self.add_head(hops);
                }
                object.values().for_each(|child| self.add_program_text(child));
            }
            Json::Array(items) => items.iter().for_each(|item| self.add_program_text(item)),
            _ => {}
        }
    }

    /// A slot that does not read as an expression (the checker's miss, which
    /// the run reports where it reads it) names nothing.
    fn add_slot(&mut self, raw: &str) {
        let Ok(tree) = movement_parser::expr::parse_expression(raw) else { return };
        if let Ok(lowered) = movement_parser::lowering::lower_expression(&tree, raw) {
            self.add_expression(&lowered);
        }
    }

    /// A nested block's head: the reads in its hops' clauses.
    fn add_head(&mut self, hops: &str) {
        if let Ok(crate::traverse::Probe::Walk(steps)) = crate::traverse::head_probe(crate::traverse::EXPRESSION_ROOT_PROBE, hops, &[]) {
            for step in &steps {
                self.add_step(step);
            }
        }
    }
}

/// A hop's own WHERE and ORDER BY.
fn own_clauses(step: &EdgeStep) -> impl Iterator<Item = &Expression> {
    [step.expression_filter.as_deref(), step.cardinality.as_ref().and_then(|c| c.order_by.as_deref())].into_iter().flatten()
}

/// The names `clause` reads off the hop's own record, each with whether the
/// author rooted it at the hop's alias; never inside a walk it holds, whose
/// names are its own hops' records'.
fn own_reads(clause: &Expression, found: &mut dyn FnMut(&str, bool)) {
    match clause {
        Expression::Property { property_type_id, field_only } | Expression::EdgeProperty { property_type_id, field_only } => found(property_type_id, *field_only),
        Expression::Traverse { .. } | Expression::Exists { .. } | Expression::ResourceTraverse { .. } => {}
        other => movement_checker::families::values::sub_expressions(other).into_iter().for_each(|inner| own_reads(inner, found)),
    }
}

/// The field a dotted read takes first off its root: `Name` of `ch.Name`,
/// `Profile` of `ch.Profile.email`.
fn first_member(read: &Expression) -> Option<&str> {
    match read {
        Expression::Property { property_type_id, .. } | Expression::EdgeProperty { property_type_id, .. } => Some(property_type_id),
        Expression::Traverse { alias_root: Some(member), steps, .. } if steps.is_empty() => Some(member),
        _ => None,
    }
}

/// What each block's body reads, found once per block.
#[derive(Default)]
pub(crate) struct BodyReads(RefCell<HashMap<(usize, usize, usize, usize), Rc<FieldReads>>>);

impl BodyReads {
    /// What the body of the block written at `span` reads.
    pub(crate) fn of(&self, span: &Span, body: &[Statement]) -> Rc<FieldReads> {
        let key = (span.start.line, span.start.col, span.end.line, span.end.col);
        self.0.borrow_mut().entry(key).or_insert_with(|| Rc::new(FieldReads::of_body(body))).clone()
    }
}

/// The values a record came with, shared by every copy of its handle.
#[derive(Debug)]
pub(crate) struct Carried {
    values: Js,
    voided: Cell<bool>,
}

impl Carried {
    /// What an answered item carries: its `fields`, when they are an object.
    pub(crate) fn of_item(item: &Js) -> Option<Rc<Carried>> {
        match crate::unique::get(item, "fields") {
            values @ Js::Object(_) => Some(Rc::new(Carried { values, voided: Cell::new(false) })),
            _ => None,
        }
    }

    /// The value carried for `field`, until the program writes through the
    /// record's handle. A key present with null is an empty field.
    pub(crate) fn value(&self, field: &str) -> Option<Js> {
        let Js::Object(values) = &self.values else { return None };
        if self.voided.get() {
            return None;
        }
        values.get(field).cloned()
    }

    /// A write through the record's handle, made or attempted: no copy of
    /// the handle answers a read with these values again.
    pub(crate) fn void(&self) {
        self.voided.set(true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step_of(head: &str) -> (Vec<TraversalStep>, EdgeStep) {
        let Ok(crate::traverse::Probe::Walk(steps)) = crate::traverse::head_probe("w", head, &[]) else { panic!("{head}") };
        let TraversalStep::Edge(first) = steps[0].clone() else { panic!("{head}") };
        (steps, first)
    }

    fn body(text: &str) -> FieldReads {
        let program = movement_parser::stmt::parse_program(text, false).unwrap_or_else(|e| panic!("{text}: {e:?}"));
        FieldReads::of_body(&program.statements)
    }

    #[test]
    fn a_hop_names_what_its_where_and_order_by_read_off_its_record() {
        let (steps, step) = step_of("-[ch:Channels WHERE ch.Name == \"alerts\" && Topic != null ORDER BY ch.`Created At` DESC]->");
        let reads = FieldReads::default().with_steps(&steps);
        assert_eq!(reads.named(&step, &|_| true), ["Name", "Topic", "Created At"]);
        // A bare name the scope binds is a variable.
        assert_eq!(reads.named(&step, &|name| name != "Topic"), ["Name", "Created At"]);
    }

    #[test]
    fn a_hop_names_what_later_hops_and_the_body_read_of_its_alias() {
        let (steps, step) = step_of("-[ch:Channels]->-[m:Messages WHERE m.Ts > ch.Created]->");
        let reads = body("x = ch.Purpose\nif ch.`Is Archived` { y = m.Text }\nch-[p:Pins WHERE p.By == ch.Owner.email]-> { z = 1 }\n").with_steps(&steps);
        assert_eq!(reads.named(&step, &|_| true), ["Purpose", "Is Archived", "Owner", "Created"]);
        let TraversalStep::Edge(messages) = &steps[1] else { panic!() };
        assert_eq!(reads.named(messages, &|_| true), ["Ts", "Text"]);
    }

    #[test]
    fn a_hop_whose_record_nothing_reads_names_nothing() {
        let (steps, step) = step_of("-[ch:Channels]->");
        assert!(body("x = 1\n").with_steps(&steps).named(&step, &|_| true).is_empty());
        let (steps, step) = step_of("-[:Channels]->");
        assert!(body("x = ch.Name\n").with_steps(&steps).named(&step, &|_| true).is_empty());
    }

    #[test]
    fn a_carried_value_answers_until_the_program_writes_through_its_handle() {
        let mut values = crate::js::JsObject::new();
        values.set("Name".into(), Js::str("alerts"));
        values.set("Topic".into(), Js::Null);
        let mut item = crate::js::JsObject::new();
        item.set("fields".into(), Js::object(values));
        let carried = Carried::of_item(&Js::object(item)).expect("an item with fields carries them");
        let copy = carried.clone();
        assert!(matches!(carried.value("Name"), Some(Js::String(_))));
        assert!(matches!(carried.value("Topic"), Some(Js::Null)), "a present null is an empty field");
        assert!(carried.value("Purpose").is_none(), "an absent key is asked for");
        copy.void();
        assert!(carried.value("Name").is_none(), "a write through any copy of the handle drops it");
        assert!(carried.value("Topic").is_none());
    }
}
