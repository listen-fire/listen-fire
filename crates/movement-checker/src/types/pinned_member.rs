//! The member of a type a hop's WHERE pins. A type whose members a field tells
//! apart (an Affinity record's `List Entries`, one member per list, told apart
//! by `listName`) publishes which value picks which member on its write shape
//! (`discriminated`): the same member set a read narrows over. A WHERE that
//! states `` `<discriminant>` == "<literal>" `` among its conjuncts admits only
//! that member's records, so the hop lands on it — TypeScript's narrowing of a
//! discriminated union by `x.kind === "a"`.
//!
//! A host's own narrowing (`refinements` / `selectedMembers`) answers first.
//! `selected_member` is that order, once: the checker types the hop by it,
//! and the engine reads the hop's records by it and drops another member's
//! record by it, so the three cannot disagree about which member a WHERE
//! chose. The checker types the alias as the member for the whole WHERE, in
//! any order, so the engine tests the literal that pins it first on a record
//! not stamped as the member (`selected_by` names that test).
//!
//! The question "which members admit this written text in this field" is
//! `admitting`'s, here and wherever a value that is one of several records is
//! narrowed by an `if` comparing one of its fields with a text.
//!
//! A pin that picks no member leaves the hop on the whole type. A literal the
//! discriminant's values do not include is already refused where it is
//! written (MOV_ENUM_UNKNOWN_VALUE names the values); one they include whose
//! member nobody described is not "no member", and two literals at once is
//! TypeScript's `never` — refused where a field is read off it, not here.

use movement_parser::catalog::types::{DiscriminatedWriteShape, InstanceSchema};
use movement_parser::lowering::expression::Expression;

use super::event_address::{conjunct_pins_at, conjuncts};
use super::field::{Ty, is_maybe_absent, strip_absent};
use super::position::{Position, lookup_property_type};
use super::unions::{join_positions, residual_union};

/// The members of several records, each with its type of the field that
/// tells them apart, that may hold `literal` there (`equal`), or that may
/// hold something other than it. `None` where some member's field is not a
/// closed set of written texts: then the field tells nothing apart. A field
/// that may be absent may be other than any text.
pub fn admitting<M>(members: impl IntoIterator<Item = (M, Option<Ty>)>, literal: &str, equal: bool) -> Option<Vec<M>> {
    let mut kept = Vec::new();
    for (member, field) in members {
        let field = field?;
        let Ty::Enum { options, open: None } = strip_absent(&field) else { return None };
        let admits = if equal { options.iter().any(|option| option == literal) } else { is_maybe_absent(Some(&field)) || options.iter().any(|option| option != literal) };
        if admits {
            kept.push(member);
        }
    }
    Some(kept)
}

/// What `position` (one of several records, or a system's union, either of
/// which may be empty) is where its `field` is `text` (`equal`), or is other
/// than it: the members that admit it (`admitting`). `None` where that
/// narrows nothing: the field tells no member apart, or every member or none
/// is left (a text no member holds is refused where it is written).
pub fn narrowed_by_choice(position: &Position, field: &str, text: &str, equal: bool) -> Option<Position> {
    let narrowed = |kept: usize, of: usize| kept != 0 && kept != of;
    match position {
        Position::MaybeEmpty(of) => narrowed_by_choice(of, field, text, equal).map(|p| Position::MaybeEmpty(Box::new(p))),
        Position::OneOf(members) => {
            let kept = admitting(members.iter().map(|member| (member, lookup_property_type(Some(member), field))), text, equal)?;
            narrowed(kept.len(), members.len()).then(|| join_positions(&kept)).flatten().map(|joined| joined.position)
        }
        Position::Union(union) => {
            let typed = union.variants.iter().map(|variant| (variant.clone(), lookup_property_type(Some(&Position::record(union.instance.clone(), variant.clone())), field)));
            let kept = admitting(typed, text, equal)?;
            narrowed(kept.len(), union.variants.len()).then(|| residual_union(union, &kept))
        }
        Position::Position(_) | Position::Handle(_) | Position::Meta { .. } | Position::Extract { .. } | Position::Closure(_) | Position::Local(_) => None,
    }
}

/// What a hop's WHERE selects of `declared`, the type its edge lands on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Selected {
    /// The position the hop's records are read as: a member, or a union of
    /// members where a host's narrowing names one.
    pub reads_as: String,
    /// The member type the hop's records carry, where it is known: a record
    /// stamped as another member is not one of them.
    pub member: Option<String>,
}

/// What `filter`, a hop's WHERE, selects of `declared`: the host's narrowing
/// where it filed one for this WHERE that names a position or a union of the
/// schema (`refinements`, with the member its records carry, `selectedMembers`,
/// when it filed that), else the member the WHERE pins by a literal
/// (`pinned_member`). `None` where it selects nothing: the hop lands on
/// `declared`.
pub fn selected_member(schema: &InstanceSchema, declared: &str, filter: &Expression) -> Option<Selected> {
    selected_by(schema, declared, filter).map(|(selected, _)| selected)
}

/// `selected_member`, with the conjuncts of `filter` that select it, in the
/// order written: the literal tests that pin a member, and, where the host's
/// narrowing selects, the parts it names as having decided it
/// (`selectedBy`, positions in the top level AND). A top level AND keeps the
/// same records in any order, so moving these first can only drop a record
/// the WHERE drops anyway, even where the pin and the host's narrowing
/// disagree. A position past the last part names nothing.
pub fn selected_by<'f>(schema: &InstanceSchema, declared: &str, filter: &'f Expression) -> Option<(Selected, Vec<&'f Expression>)> {
    let key = movement_parser::catalog::helpers::refinement_key(declared, &serde_json::to_value(filter).ok()?);
    let filed = |table: &Option<movement_parser::catalog::types::JsMap<String>>| table.as_ref().and_then(|table| table.get(&key)).cloned();
    let described = |name: &String| schema.positions.contains_key(name) || schema.unions.as_ref().is_some_and(|unions| unions.contains_key(name));
    let pinned = pinned_by(schema, declared, filter);
    if let Some(reads_as) = filed(&schema.refinements).filter(described) {
        let pins = pinned.map(|(_, tests)| tests).unwrap_or_default();
        let named = schema.selected_by.as_ref().and_then(|table| table.get(&key)).cloned().unwrap_or_default();
        let tests = conjuncts(filter)
            .into_iter()
            .enumerate()
            .filter(|(at, conjunct)| named.contains(at) || pins.iter().any(|pin| std::ptr::eq(*pin, *conjunct)))
            .map(|(_, conjunct)| conjunct)
            .collect();
        return Some((Selected { reads_as, member: filed(&schema.selected_members) }, tests));
    }
    pinned.map(|(member, tests)| (Selected { reads_as: member.clone(), member: Some(member) }, tests))
}

/// The position of the member `filter` pins a hop landing on `declared` to.
pub fn pinned_member(schema: &InstanceSchema, declared: &str, filter: &Expression) -> Option<String> {
    pinned_by(schema, declared, filter).map(|(member, _)| member)
}

/// `pinned_member`, with the conjuncts that pin it.
fn pinned_by<'f>(schema: &InstanceSchema, declared: &str, filter: &'f Expression) -> Option<(String, Vec<&'f Expression>)> {
    let discriminated = discriminated_shape(schema, declared)?;
    let pins: Vec<_> = conjunct_pins_at(filter).into_iter().filter(|(_, key, _)| *key == discriminated.discriminant).collect();
    let (_, _, literal) = pins.first()?;
    if pins.iter().any(|(_, _, other)| other != literal) {
        return None;
    }
    let variants = discriminated.variants.iter().map(|(value, variant)| (variant, Some(Ty::Enum { options: vec![value.clone()], open: None })));
    let member = admitting(variants, literal, true)?.into_iter().next()?.position.clone()?;
    schema.positions.contains_key(&member).then(|| (member, pins.iter().map(|(conjunct, _, _)| *conjunct).collect()))
}

/// The members of `declared` a WHERE may pick, by what the catalog files: each
/// its discriminant's values name, and each a host filed a selection of
/// under `declared`. A member nobody described is not one.
pub fn members_filed(schema: &InstanceSchema, declared: &str) -> Vec<String> {
    let pinned = discriminated_shape(schema, declared).into_iter().flat_map(|shape| shape.variants.values().filter_map(|variant| variant.position.clone()));
    let selected = schema.refinements.iter().flat_map(|table| table.iter()).filter_map(|(key, member)| {
        (movement_parser::catalog::helpers::refinement_key_type(key).as_deref() == Some(declared)).then(|| member.clone())
    });
    let described = |name: &String| schema.positions.contains_key(name) || schema.unions.as_ref().is_some_and(|unions| unions.contains_key(name));
    let mut members: Vec<String> = Vec::new();
    for member in pinned.chain(selected).filter(described) {
        if !members.contains(&member) {
            members.push(member);
        }
    }
    members
}

/// The write shape that says which value picks which member of `position`.
fn discriminated_shape<'a>(schema: &'a InstanceSchema, position: &str) -> Option<&'a DiscriminatedWriteShape> {
    schema
        .writable_roots
        .get(position)
        .or_else(|| schema.create_shapes.as_ref().and_then(|c| c.get(position)))
        .or_else(|| schema.update_shapes.as_ref().and_then(|u| u.get(position)))?
        .discriminated
        .as_ref()
}
