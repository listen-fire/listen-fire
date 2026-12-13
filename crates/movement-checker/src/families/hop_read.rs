//! What one hop of a walk reads, worked out from the catalog: who filters
//! it, who limits it, whether the engine may stop reading early, how many
//! records the edge is expected to hold and where the run's limit on calls
//! to modules stops it. One record per hop, so a later reader (a count of
//! matches, the cost in requests, a report of every walk) is one more field
//! on it rather than one more warning. Its one reader today is the warning
//! on a walk from a system's root whose WHERE runs here
//! (`MOV_HOP_FILTER_ENGINE`, `filter_here_message`).

use std::collections::BTreeSet;

use movement_parser::catalog::types::{Direction, EdgeCapability, FieldType, PositionSchema, PushMode, Scalar};
use movement_parser::lowering::expression::{EdgeDirection, EdgeStep, Expression, OrderDirection};

use crate::diagnostic::Severity;
use crate::families::values::sub_expressions;
use crate::families::walks::{OLD_EDGE, Sent, edge_capability_for, field_tests, is_pure_predicate, membership_on_fields, source_applies_where};
use crate::types::field::collection_element_of;
use crate::types::infer::Typing;
use crate::types::position::Position;

/// Who applies a hop's WHERE.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilteredBy {
    /// The hop has no WHERE.
    Nothing,
    /// The system answers all of it.
    System,
    /// listen-fire tests every record the system hands over.
    Here,
    /// The system narrows by some tests and listen-fire applies the rest.
    Both,
}

/// Who applies a hop's LIMIT.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LimitedBy {
    Nothing,
    System,
    Here,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HopRead {
    pub filtered_by: FilteredBy,
    pub limited_by: LimitedBy,
    /// The engine's own conditions for stopping at a LIMIT hold, as far as
    /// the catalog says: whether the module hands over pages is not in it.
    pub may_stop_early: bool,
    pub expected_records: Option<u64>,
    /// Records read before the run's limit on calls to modules is spent.
    pub stop_size: Option<u64>,
}

/// The record for the hop `step` off `from`, landing on `target`.
pub fn hop_read(typing: &Typing, from: &Position, step: &EdgeStep, target: Option<&PositionSchema>) -> HopRead {
    let capability = edge_capability_for(from, &step.edge_type_id);
    let hop = Hop { typing, step };
    let filter = step.expression_filter.as_deref();
    let filtered_by = match filter {
        None => FilteredBy::Nothing,
        Some(filter) => hop.filtered_by(filter, capability.as_ref(), target),
    };
    let fields = filter.map_or(0, |filter| record_fields_read(typing, filter, step));
    HopRead {
        filtered_by,
        limited_by: limited_by(step, filtered_by),
        may_stop_early: may_stop_early(from, &HopOrder { step, capability: capability.as_ref(), target }),
        expected_records: match from {
            Position::Meta { instance } => instance.schema.collections.get(&step.edge_type_id).and_then(|c| c.expected_records),
            _ => None,
        },
        stop_size: typing.env.module_call_limit().and_then(|limit| limit.checked_div(u64::try_from(fields).ok()?)).map(two_figures),
    }
}

/// How many distinct fields of the hop's own record `filter` reads,
/// anywhere in it: the engine reads each once per record it tests
/// (movement-engine traverse.rs `decides`), and each read is a call to the
/// module. A name the hop's scope holds is the program's value, not a field;
/// a walk or a test of another walk inside the filter reads other records.
pub fn record_fields_read(typing: &Typing, filter: &Expression, step: &EdgeStep) -> usize {
    let hop = Hop { typing, step };
    let mut fields = BTreeSet::new();
    hop.collect_fields(filter, &mut fields);
    fields.len()
}

/// The warning on a hop from a system's root whose WHERE runs here: what it
/// reads, where the run stops, and what its LIMIT does. `connection` is the
/// connection as the program names it; `limit` is the hop's LIMIT.
pub fn filter_here_message(connection: &str, edge: &str, read: &HopRead, limit: Option<f64>) -> (String, Severity) {
    let size = read.expected_records.map(|n| format!(" (about {} records)", grouped(n))).unwrap_or_default();
    let mut sentences = vec![format!("The system behind `{connection}` does not answer this WHERE, so every run reads all of '{edge}'{size} and tests each record here.")];
    let severity = match (read.expected_records, read.stop_size) {
        (None, Some(stop)) => {
            sentences.push(format!("The run stops once '{edge}' holds about {} records.", grouped(stop)));
            Severity::Warning
        }
        (None, None) => Severity::Warning,
        (Some(count), Some(stop)) if count.saturating_mul(2) <= stop => Severity::Info,
        (Some(count), Some(stop)) if count <= stop => {
            sentences.push(format!("That is close to the {} records at which the run stops.", grouped(stop)));
            Severity::Warning
        }
        (Some(_), Some(stop)) => {
            sentences.push(format!("The run stops at about {} records, so this run will fail.", grouped(stop)));
            Severity::Warning
        }
        (Some(_), None) => Severity::Info,
    };
    if read.limited_by == LimitedBy::Here {
        sentences.push(match limit.filter(|_| read.may_stop_early) {
            Some(n) => format!(
                "The LIMIT shortens the read only if the module hands over its records a page at a time and {} matches turn up early.",
                movement_parser::util::js::number_to_string(n)
            ),
            None => "The LIMIT does not shorten the read.".to_string(),
        });
    }
    (sentences.join(" "), severity)
}

/// The hop a record is worked out for, and the typing that knows its scope.
struct Hop<'h, 't> {
    typing: &'h Typing<'t>,
    step: &'h EdgeStep,
}

impl Hop<'_, '_> {
    fn filtered_by(&self, filter: &Expression, capability: Option<&EdgeCapability>, target: Option<&PositionSchema>) -> FilteredBy {
        match capability.and_then(|c| c.filter) {
            // An edge that declares nothing is sent the WHERE and trusted
            // with none of it: the engine tests every record it answers.
            None | Some(PushMode::Bounded) => FilteredBy::Here,
            Some(PushMode::Native) => {
                let held = |leaf: &Expression| self.held(leaf);
                if source_applies_where(capability, filter, target, &held) {
                    return FilteredBy::System;
                }
                // A WHERE the engine does not send is the engine's alone
                // (movement-engine order_limit.rs `hop_pushdown`).
                if !is_pure_predicate(filter) || !membership_on_fields(self.typing, filter) {
                    return FilteredBy::Here;
                }
                match target.and_then(|target| field_tests(filter, target)) {
                    Some(tests) if !tests.iter().any(|test| test.applied) => FilteredBy::Here,
                    _ => FilteredBy::Both,
                }
            }
        }
    }

    /// What the engine sends in place of a leaf that names a value the
    /// hop's scope holds (movement-engine traverse.rs `closed_over`).
    fn held(&self, leaf: &Expression) -> Option<Sent> {
        let name = match leaf {
            Expression::Property { property_type_id: name, field_only: false }
            | Expression::EdgeProperty { property_type_id: name, field_only: false }
            | Expression::AliasRef { name } => name,
            _ => return None,
        };
        if !self.holds_name(name) {
            return None;
        }
        let listed = self.typing.scalar_type(name).is_some_and(|ty| collection_element_of(&ty).is_some());
        Some(if listed { Sent::List } else { Sent::Value })
    }

    /// A bare name the scope binds is a variable, not the record's field
    /// (`membership_on_fields`).
    fn holds_name(&self, name: &str) -> bool {
        self.step.alias.as_deref() != Some(name) && (self.typing.scalar_type(name).is_some() || self.typing.env.name_in_scope(name))
    }

    fn collect_fields<'e>(&self, e: &'e Expression, fields: &mut BTreeSet<&'e str>) {
        match e {
            Expression::Property { property_type_id: name, field_only } | Expression::EdgeProperty { property_type_id: name, field_only } => {
                if *field_only || !self.holds_name(name) {
                    fields.insert(name.as_str());
                }
            }
            Expression::Traverse { alias_root: Some(root), steps, expression, .. } if steps.is_empty() && self.step.alias.as_deref() == Some(root.as_str()) => {
                if let Expression::Property { property_type_id: name, .. } | Expression::EdgeProperty { property_type_id: name, .. } = expression.as_ref() {
                    fields.insert(name.as_str());
                }
            }
            Expression::Traverse { .. } | Expression::Exists { .. } | Expression::ResourceTraverse { .. } => {}
            other => sub_expressions(other).into_iter().for_each(|part| self.collect_fields(part, fields)),
        }
    }
}

/// `hop_pushdown` (movement-engine order_limit.rs): the LIMIT is sent when
/// the ORDER BY is absent or a bare field, and the WHERE is absent or one
/// the system applies whole; otherwise the engine limits what it kept.
fn limited_by(step: &EdgeStep, filtered_by: FilteredBy) -> LimitedBy {
    let Some(cardinality) = step.cardinality.as_ref().filter(|c| c.limit.is_some()) else { return LimitedBy::Nothing };
    let pushes_order = matches!(cardinality.order_by.as_deref(), None | Some(Expression::Property { .. }));
    let where_whole = matches!(filtered_by, FilteredBy::Nothing | FilteredBy::System);
    if pushes_order && where_whole { LimitedBy::System } else { LimitedBy::Here }
}

/// What `may_stop_early` reads of a hop's ordering.
struct HopOrder<'o> {
    step: &'o EdgeStep,
    capability: Option<&'o EdgeCapability>,
    target: Option<&'o PositionSchema>,
}

/// `early_stop` (movement-engine traverse.rs) without whether the module
/// pages, which the catalog does not say: a finite LIMIT of zero or more,
/// an edge that declares no count, and the module's order the one the
/// engine would answer in.
fn may_stop_early(from: &Position, order: &HopOrder) -> bool {
    let HopOrder { step, capability, target } = *order;
    let Some(cardinality) = step.cardinality.as_ref() else { return false };
    let Some(limit) = cardinality.limit else { return false };
    if !(limit.0.is_finite() && limit.0 >= 0.0) || declares_count(from, step) {
        return false;
    }
    let Some(key) = cardinality.order_by.as_deref() else { return true };
    let Expression::Property { property_type_id: field, .. } = key else { return false };
    let Some(natural) = capability.and_then(|c| c.natural_order.as_ref()) else { return false };
    let direction = match cardinality.order_direction {
        Some(OrderDirection::Desc) => Direction::Desc,
        Some(OrderDirection::Asc) | None => Direction::Asc,
    };
    let ordered_alike = target.and_then(|t| t.properties.get(field)).is_some_and(|ty| matches!(ty, FieldType::Scalar(Scalar::Number)));
    natural.field == *field && natural.direction == direction && ordered_alike
}

/// `edge_count::declared` (movement-engine): the edge says how many
/// records it holds off one record, so the engine must see every record.
fn declares_count(from: &Position, step: &EdgeStep) -> bool {
    if step.direction != EdgeDirection::Outgoing {
        return false;
    }
    if step.edge_type_id == OLD_EDGE {
        return true;
    }
    let (schema, position) = match from {
        Position::MaybeEmpty(of) => return declares_count(of, step),
        Position::Position(p) => (&p.instance.schema, p.position.as_str()),
        Position::Handle(h) => match h.position.as_deref() {
            Some(position) => (&h.instance.schema, position),
            None => return false,
        },
        _ => return false,
    };
    let Some(edge) = schema.positions.get(position).and_then(|p| p.edges.get(&step.edge_type_id)) else { return false };
    let one_landing = edge.polymorphic != Some(true) && !schema.unions.as_ref().is_some_and(|unions| unions.contains_key(&edge.target));
    edge.holds.is_some() && one_landing
}

/// Rounded down to two significant figures: a stop size is an estimate,
/// and 660 reads as one where 666 reads as a measurement.
fn two_figures(n: u64) -> u64 {
    let mut scale = 1;
    while n / scale >= 100 {
        scale *= 10;
    }
    n / scale * scale
}

/// `8400` as `8,400`.
fn grouped(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{grouped, two_figures};

    #[test]
    fn a_stop_size_keeps_two_figures_and_prints_with_separators() {
        assert_eq!([2000, 666, 95, 0, 1].map(two_figures), [2000, 660, 95, 0, 1]);
        assert_eq!([0, 40, 999, 1000, 8400, 1234567].map(grouped), ["0", "40", "999", "1,000", "8,400", "1,234,567"]);
    }
}
