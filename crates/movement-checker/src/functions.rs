//! The function list a check answers when asked: each top level function of
//! the program checked, its parameters and return type, and what it may do,
//! read off the story's rows (crate::story). A host reads it before running
//! a function directly, for instance as a check that must neither wait nor
//! change anything. What a function does is inferred from its body; nothing
//! here is declared by the author.

use std::collections::HashMap;

use movement_parser::ast::{Program, Statement};
use serde::Serialize;

use crate::checker::Checker;
use crate::families::listens::spell_param_type;
use crate::scope::{ScopeId, SymbolId, SymbolKind};
use crate::story::{Row, returned_of};

/// One function of the program, as a host sees it.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FunctionFacts {
    pub name: String,
    pub parameters: Vec<FunctionParameter>,
    /// As declared, else the value type its body hands back; absent when it
    /// hands back nothing, or a record of a system.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub returns: Option<String>,
    pub exported: bool,
    pub effects: FunctionEffects,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FunctionParameter {
    pub name: String,
    /// As written, without the brackets; absent where none is written.
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    pub type_: Option<String>,
    /// The last parameter may be left out by a caller (`o?: <T>`); written
    /// only when it may.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub optional: bool,
}

/// What a function may do, the functions it calls included. Inferred, so a
/// lower bound wherever `complete` is false: a host then treats the
/// function as able to do anything.
#[derive(Debug, Clone, PartialEq, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FunctionEffects {
    /// It may wait (an `await`, a combinator, a plugin that says it waits),
    /// so a call may give no answer now.
    pub suspends: bool,
    /// The connections it creates, updates or deletes records on.
    pub writes: Vec<String>,
    /// The connections it links or unlinks records on.
    pub links: Vec<String>,
    pub reads: Vec<String>,
    pub ai: bool,
    pub now: bool,
    /// The functions it starts as runs of their own.
    pub fires: Vec<String>,
    /// False when some call's target is not known (a plugin that declares
    /// no effects, a closure handed in or written outside the function),
    /// some site could not be placed in a system, or the program (a file it
    /// imports included) has an error. A call into a function imported
    /// from another file is followed into that file.
    pub complete: bool,
}

impl FunctionEffects {
    /// Each list sorted: the rows are closed in no fixed order.
    fn of(row: &Row) -> FunctionEffects {
        let sorted = |names: &Vec<String>| {
            let mut names = names.clone();
            names.sort();
            names
        };
        FunctionEffects {
            suspends: row.suspend,
            writes: sorted(&row.changes),
            links: sorted(&row.links),
            reads: sorted(&row.reads),
            ai: row.ai,
            now: row.now,
            fires: sorted(&row.fires),
            complete: !row.partial,
        }
    }
}

/// Each top level function of `program`, in source order; a listen's block
/// is the listen's, never called by name, so it is left out. A function
/// with no row (its body was not walked) says nothing it does and is not
/// complete; so is every function of a program with an error, which the
/// check may have stopped short of following.
pub(crate) fn function_list(checker: &Checker<'_>, program: &Program, rows: &HashMap<SymbolId, Row>, has_errors: bool) -> Vec<FunctionFacts> {
    let recording = checker.story.as_deref();
    let file = checker.scopes.scope(ScopeId(0));
    program
        .statements
        .iter()
        .filter_map(|statement| match statement {
            Statement::Movement(function) if !function.listen_handler => Some(function),
            _ => None,
        })
        .map(|function| {
            let id = file
                .symbols
                .get(&function.name)
                .copied()
                .filter(|id| checker.scopes.symbol(*id).kind == SymbolKind::Movement && checker.scopes.symbol(*id).span == function.span);
            let mut effects = id.and_then(|id| rows.get(&id)).map_or_else(FunctionEffects::default, FunctionEffects::of);
            effects.complete &= !has_errors;
            let returns = match &function.return_type {
                Some(written) => Some(spell_param_type(written)),
                None => id.zip(recording).and_then(|(id, recording)| returned_of(recording, id)),
            };
            FunctionFacts {
                name: function.name.clone(),
                parameters: function.params.iter().map(|p| FunctionParameter { name: p.name.clone(), type_: p.type_.as_ref().map(spell_param_type), optional: p.optional }).collect(),
                returns,
                exported: function.exported == Some(true),
                effects,
            }
        })
        .collect()
}
