//! What an edge walked off a union lands on where the members' edges land on
//! different record types (a Person's `Notes` on a Memo, a Company's on a
//! Remark): one of those landings, TypeScript's `Memo | Remark`, joined by
//! the union rule (`unions`). A read, a walk or a write off it is held to
//! every one of them, as off any value that may be one of several records.
//!
//! 0.13 typed nothing there, so such a read checked clean whatever it named.
//! Since 0.14 one that only some of them offer is refused by
//! `MOV_UNION_MEMBER_ONLY`, which says so and names the narrowing that
//! reaches it: test the value with `is` (`if (n is <crm-[:Memo]->>) { … }`),
//! as TypeScript narrows `Memo | Remark` before reading what only a Memo
//! has. A value with no name of its own is narrowed through the record the
//! walk goes through instead.

use std::rc::Rc;

use movement_parser::catalog::types::InstanceSchema;
use movement_parser::surface::phrase::spell_if;

use super::position::{Position, TypeName, UnionPosition, describe_position, position_ref_in};
use super::unions::join_positions;
use crate::families::names::spell_name;

/// Where a landing of an edge off a union came from: the union walked off,
/// the edge, and the union's members whose edge lands on this record type.
#[derive(Debug)]
pub struct PastUnion {
    pub union: String,
    pub instance: String,
    pub edge: String,
    pub from: Vec<String>,
}

/// `edge` off `union`, whose members (`targets`: each member and where its
/// edge lands) land on different record types: one of those landings.
pub fn joined_landing(union: &UnionPosition, edge: &str, targets: &[(&str, &str)]) -> Option<Position> {
    let described = describe_position(&Position::Union(union.clone()));
    let mut by_target: Vec<(&str, Vec<String>)> = Vec::new();
    for (member, target) in targets {
        match by_target.iter_mut().find(|(t, _)| t == target) {
            Some((_, from)) => from.push(member.to_string()),
            None => by_target.push((target, vec![member.to_string()])),
        }
    }
    let landings: Vec<Position> = by_target
        .into_iter()
        .map(|(target, from)| {
            Some(match position_ref_in(&union.instance, target)? {
                Position::Position(mut record) => {
                    record.past_union =
                        Some(Rc::new(PastUnion { union: described.clone(), instance: union.instance.name.clone(), edge: edge.to_string(), from }));
                    Position::Position(record)
                }
                other => other,
            })
        })
        .collect::<Option<_>>()?;
    join_positions(&landings.iter().collect::<Vec<_>>()).map(|joined| joined.position)
}

/// What a refusal of a step only some members offer says, where a member
/// offering it is a landing of an edge off a union.
pub struct MemberOnly {
    /// `since 0.14, what '-[:Notes]->' off crm.Subject lands is crm.Memo or crm.Remark (0.13 checked nothing there)`.
    pub since: String,
    /// The narrowing that reaches the member, a sentence ending in its code:
    /// `Narrow it first (`if (n is <crm-[:Memo]->>) { … n.Mood … }`)`.
    pub narrowing: String,
}

/// The value a refused step is taken off, when it has a name: the name, and
/// the step as written off it (`n.Mood`, `n-[:Pinned]->`).
pub struct Subject {
    pub name: String,
    pub step: String,
}

/// Why a step only some of `members` offer is refused, where one that
/// offers it (`offers`) is a landing of an edge off a union. None where no
/// member offering it came off a union.
pub fn member_only(members: &[Position], offers: impl Fn(&Position) -> bool, subject: Option<&Subject>) -> Option<MemberOnly> {
    let (offering, past) = members.iter().filter(|member| offers(member)).find_map(|member| match member {
        Position::Position(record) => Some((record, record.past_union.clone()?)),
        _ => None,
    })?;
    let landed = describe_position(&Position::OneOf(members.to_vec()));
    let edge = spell_name(&past.edge);
    let narrowing = match subject {
        Some(Subject { name, step }) => match written_type(&offering.instance.schema, &offering.position, &past) {
            Some(address) => {
                let test = spell_if(&format!("{name} IS <{address}>"));
                format!("Narrow it first (`{test} {{ … {step} … }}`)")
            }
            None => {
                let shown = crate::types::position::shown_name(&offering.instance.schema, &offering.position);
                format!(
                    "Narrow it first (no test names it: more than one type of '{}' shows '{shown}', and no root collection of '{}' lands on it alone, nor on a record whose '-[:{edge}]->' does)",
                    past.instance, past.instance
                )
            }
        },
        None => match crate::types::position::name_written_for(&offering.instance.schema, &past.from[0]) {
            Some(shown) => {
                let test = spell_if(&format!("x IS <{}-[:{}]->>", past.instance, spell_name(shown)));
                format!("Narrow the record you walk from first (`{test} {{ x-[:{edge}]-> … }}`)")
            }
            None => {
                let shown = crate::types::position::shown_name(&offering.instance.schema, &past.from[0]);
                format!("Narrow the record you walk from first (no test names it: more than one type of '{}' shows '{shown}')", past.instance)
            }
        },
    };
    Some(MemberOnly { since: format!("since 0.14, what '-[:{edge}]->' off {} lands is {landed} (0.13 checked nothing there)", past.union), narrowing })
}

/// The type keyed `key`, written as program text the checker reads as that
/// type alone, without its brackets: by the name it shows where that name
/// is its alone, else by a walk the catalog says reaches it from the
/// connection. A suggestion is put back in a program, so it must check.
///
/// The walks looked for are the ones the catalog and the walk off the union
/// say: a root collection that lands on the type, or one that lands on a
/// member of the union whose edge lands on it. A type reached only through
/// a member a WHERE selects is not found: the checker does not know the
/// member's label to write the WHERE with.
fn written_type(schema: &InstanceSchema, key: &str, past: &PastUnion) -> Option<String> {
    let graph = spell_name(&past.instance);
    if let Some(shown) = crate::types::position::name_written_for(schema, key) {
        return Some(format!("{graph}-[:{}]->", spell_name(shown)));
    }
    let collection_onto = |target: &str| schema.collections.iter().find(|(_, collection)| collection.target == target).map(|(name, _)| name.clone());
    // A one hop type reads the name a type shows before a root collection's.
    if let Some(collection) = collection_onto(key).filter(|name| crate::types::position::type_name_in(schema, name) == TypeName::Unknown) {
        return Some(format!("{graph}-[:{}]->", spell_name(&collection)));
    }
    past.from.iter().find_map(|member| collection_onto(member)).map(|collection| format!("{graph}-[:{}]->-[:{}]->", spell_name(&collection), spell_name(&past.edge)))
}
