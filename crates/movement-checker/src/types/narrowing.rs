//! Presence proofs (checker/typing.ts): what a condition proves present when
//! it holds (`presenceProofs`) or when it fails (`negativePresenceProofs`).
//! The typing applies them to the arm they guard (`Typing::with_presence`).

use movement_parser::lowering::expression::{Expression, FilterOperator, LogicalOp, StaticValue};

use super::field::{Ty, is_maybe_absent};

/// `POSITION_SENTINEL`: the property a walk ending on its landing reads.
pub const POSITION_SENTINEL: &str = "__movement_position__";

#[derive(Debug, Clone, PartialEq)]
pub enum PresenceProof {
    /// `r.field` is present; `r.a.b` and so `r.a` too, as TypeScript
    /// narrows a reference path: the fields read off `root`, in order.
    Field { root: String, path: Vec<String> },
    /// The name itself is present.
    Binding { root: String },
    /// The text (or list) is not blank; proves no presence of its own.
    NonBlank { root: String, property: Option<String> },
    /// `l[1]` is present: the entry, never the name it is read off.
    Entry { root: String, index: StaticValue },
    /// `root.field` is the written text (`equal`), or is other than it: a
    /// value that is one of several records keeps the members that admit it
    /// (`pinned_member::admitting`).
    Choice { root: String, field: String, text: String, equal: bool },
}

impl PresenceProof {
    /// The name the proof is about; for an entry, the name it is read off.
    pub fn root(&self) -> &str {
        match self {
            PresenceProof::Field { root, .. }
            | PresenceProof::Binding { root }
            | PresenceProof::NonBlank { root, .. }
            | PresenceProof::Entry { root, .. }
            | PresenceProof::Choice { root, .. } => root,
        }
    }

    /// The same proof about `name`, a hoisted read of the same entry.
    pub fn about(&self, name: &str) -> PresenceProof {
        let root = name.to_string();
        match self {
            PresenceProof::Field { path, .. } => PresenceProof::Field { root, path: path.clone() },
            PresenceProof::Binding { .. } | PresenceProof::Entry { .. } => PresenceProof::Binding { root },
            PresenceProof::NonBlank { property, .. } => PresenceProof::NonBlank { root, property: property.clone() },
            PresenceProof::Choice { field, text, equal, .. } => PresenceProof::Choice { root, field: field.clone(), text: text.clone(), equal: *equal },
        }
    }
}

/// An index read by its structure: the declaration its object names and the
/// literal it reads at. Each `l[1]` read on with `.` is hoisted to a name of
/// its own, so a proof about one reaches the others through this, as
/// TypeScript narrows `l[1]` by a literal index. Rebinding the name is
/// another declaration, so the narrowing does not survive it, as
/// TypeScript's does not survive an assignment. A call's result has no
/// structure: each call may answer differently.
#[derive(Debug, Clone, PartialEq)]
pub struct EntryRead {
    pub name: String,
    pub declared: movement_parser::ast::Span,
    pub index: StaticValue,
}

/// `l[1]`, `d["a"]`: a name read at a literal index.
pub fn entry_read(expr: &Expression) -> Option<(&str, &StaticValue)> {
    let Expression::At { expression, index } = expr else { return None };
    let Expression::Static { value } = &**index else { return None };
    if matches!(value, StaticValue::Null) {
        return None;
    }
    Some((bare_name(expression)?, value))
}

/// `isPositionTerminal`.
pub fn is_position_terminal(expr: &Expression) -> bool {
    matches!(expr, Expression::Property { property_type_id, .. } if property_type_id == POSITION_SENTINEL)
}

pub fn is_null_literal(expr: &Expression) -> bool {
    matches!(expr, Expression::Static { value: StaticValue::Null })
}

/// `directFieldRead`: `r.field`.
pub fn direct_field_read(expr: &Expression) -> Option<(String, String)> {
    let Expression::Traverse { alias_root: Some(root), steps, expression, .. } = expr else { return None };
    if !steps.is_empty() {
        return None;
    }
    match &**expression {
        Expression::Property { property_type_id, .. } => Some((root.clone(), property_type_id.clone())),
        _ => None,
    }
}

/// `r.a.b`: a name and the fields read off it, by dots alone.
pub fn field_path(expr: &Expression) -> Option<(String, Vec<String>)> {
    let Expression::Traverse { alias_root: Some(root), steps, expression, .. } = expr else { return None };
    if !steps.is_empty() {
        return None;
    }
    let mut path = Vec::new();
    let mut read = &**expression;
    loop {
        match read {
            Expression::Property { property_type_id, .. } => {
                path.push(property_type_id.clone());
                return Some((root.clone(), path));
            }
            Expression::Traverse { alias_root: Some(field), steps, expression, .. } if steps.is_empty() => {
                path.push(field.clone());
                read = expression;
            }
            _ => return None,
        }
    }
}

/// `bareName`.
pub fn bare_name(expr: &Expression) -> Option<&str> {
    match expr {
        Expression::Property { property_type_id, .. } => Some(property_type_id),
        Expression::AliasRef { name } => Some(name),
        _ => None,
    }
}

fn where_field_read(expr: &Expression) -> Option<(String, String)> {
    let Expression::Traverse { alias_root: Some(root), steps, expression, .. } = expr else { return None };
    if !steps.is_empty() {
        return None;
    }
    match &**expression {
        Expression::EdgeProperty { property_type_id, .. } => Some((root.clone(), property_type_id.clone())),
        _ => None,
    }
}

fn presence_subject(expr: &Expression) -> Option<PresenceProof> {
    if let Some((root, path)) = field_path(expr) {
        return Some(PresenceProof::Field { root, path });
    }
    if let Some((root, property)) = where_field_read(expr) {
        return Some(PresenceProof::Field { root, path: vec![property] });
    }
    if let Some((root, index)) = entry_read(expr) {
        let root = root.to_string();
        // `d["a"]` is the member `d.a`, one entry however it is spelled, as
        // TypeScript narrows `d["a"]` and `d.a` alike.
        return Some(match index {
            StaticValue::String(property) => PresenceProof::Field { root, path: vec![property.clone()] },
            index => PresenceProof::Entry { root, index: index.clone() },
        });
    }
    let name = match expr {
        Expression::EdgeProperty { property_type_id, .. } => Some(property_type_id.as_str()),
        other => bare_name(other),
    };
    name.map(|root| PresenceProof::Binding { root: root.to_string() })
}

/// `r.field == "text"` (`equal`) or `!=`, either way round: what the
/// comparison says of the field's value, when it holds.
fn choice_proof(op: FilterOperator, left: &Expression, right: &Expression, equal: bool) -> Option<PresenceProof> {
    let equal = match op {
        FilterOperator::Eq => equal,
        FilterOperator::Neq => !equal,
        FilterOperator::Contains | FilterOperator::Gt | FilterOperator::Gte | FilterOperator::Lt | FilterOperator::Lte | FilterOperator::Exists | FilterOperator::In | FilterOperator::Within => return None,
    };
    [(left, right), (right, left)].into_iter().find_map(|(read, other)| {
        let Expression::Static { value: StaticValue::String(text) } = other else { return None };
        let (root, field) = direct_field_read(read)?;
        Some(PresenceProof::Choice { root, field, text: text.clone(), equal })
    })
}

/// `existsSubject`: `EXISTS(x)` on a bare name.
pub fn exists_subject(expr: &Expression) -> Option<&str> {
    let Expression::Traverse { alias_root: Some(root), steps, expression, .. } = expr else { return None };
    if !steps.is_empty() {
        return None;
    }
    match &**expression {
        Expression::Exists { steps, where_: None } if steps.is_empty() => Some(root),
        _ => None,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Blank {
    Blank,
    NonBlank,
}

fn flipped(op: FilterOperator) -> Option<FilterOperator> {
    use FilterOperator as F;
    Some(match op {
        F::Lt => F::Gt,
        F::Lte => F::Gte,
        F::Gt => F::Lt,
        F::Gte => F::Lte,
        F::Eq => F::Eq,
        F::Neq => F::Neq,
        _ => return None,
    })
}

fn blank_test<'e>(op: FilterOperator, left: &'e Expression, right: &'e Expression) -> Option<(&'e Expression, Blank)> {
    for (subject, other) in [(left, right), (right, left)] {
        let Expression::Static { value: StaticValue::String(text) } = other else { continue };
        if presence_subject(subject).is_none() {
            continue;
        }
        if text.is_empty() {
            match op {
                FilterOperator::Eq => return Some((subject, Blank::Blank)),
                FilterOperator::Neq => return Some((subject, Blank::NonBlank)),
                _ => continue,
            }
        }
        if op == FilterOperator::Eq && !text.trim().is_empty() {
            return Some((subject, Blank::NonBlank));
        }
    }
    for (length, bound, op) in [(left, right, Some(op)), (right, left, flipped(op))] {
        let Expression::Function { fn_, args } = length else { continue };
        if fn_ != "length" || args.len() != 1 {
            continue;
        }
        let Expression::Static { value: StaticValue::Number(n) } = bound else { continue };
        let subject = &args[0];
        if presence_subject(subject).is_none() {
            continue;
        }
        let n = n.0;
        use FilterOperator as F;
        match op {
            Some(F::Gt) if n >= 0.0 => return Some((subject, Blank::NonBlank)),
            Some(F::Gte) if n >= 1.0 => return Some((subject, Blank::NonBlank)),
            Some(F::Neq) if n == 0.0 => return Some((subject, Blank::NonBlank)),
            Some(F::Eq) if n >= 1.0 => return Some((subject, Blank::NonBlank)),
            Some(F::Eq) if n == 0.0 => return Some((subject, Blank::Blank)),
            Some(F::Lt) if n == 1.0 => return Some((subject, Blank::Blank)),
            Some(F::Lte) if n == 0.0 => return Some((subject, Blank::Blank)),
            _ => {}
        }
    }
    None
}

fn non_blank_proof(subject: &Expression) -> Vec<PresenceProof> {
    match presence_subject(subject) {
        Some(PresenceProof::Field { root, mut path }) if path.len() == 1 => vec![PresenceProof::NonBlank { root, property: path.pop() }],
        Some(PresenceProof::Field { .. } | PresenceProof::Entry { .. }) | None => Vec::new(),
        Some(proof) => vec![PresenceProof::NonBlank { root: proof.root().to_string(), property: None }],
    }
}

/// `presenceProofs`: what `expr` proves present when it holds. `type_of`
/// types the other side of an `==`.
pub fn presence_proofs(expr: &Expression, type_of: &mut dyn FnMut(&Expression) -> Option<Ty>) -> Vec<PresenceProof> {
    proofs_when_true(expr, type_of, Choices::Skipped)
}

/// `negativePresenceProofs`: what `expr` proves present when it fails.
pub fn negative_presence_proofs(expr: &Expression, type_of: &mut dyn FnMut(&Expression) -> Option<Ty>) -> Vec<PresenceProof> {
    proofs_when_false(expr, type_of, Choices::Skipped)
}

/// What an `if`'s condition proves of the names in it when it holds: what
/// is present, and what a field compared with a written text is
/// (`PresenceProof::Choice`), composed as presence is.
pub fn condition_proofs(expr: &Expression, type_of: &mut dyn FnMut(&Expression) -> Option<Ty>) -> Vec<PresenceProof> {
    proofs_when_true(expr, type_of, Choices::Read)
}

/// `condition_proofs` where the condition fails.
pub fn negative_condition_proofs(expr: &Expression, type_of: &mut dyn FnMut(&Expression) -> Option<Ty>) -> Vec<PresenceProof> {
    proofs_when_false(expr, type_of, Choices::Read)
}

/// Whether a comparison of a field with a written text is read as a proof
/// (`Choice`): every narrowing reads it (`condition_proofs`); the proofs of
/// presence alone (`presence_proofs`) do not.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Choices {
    Read,
    Skipped,
}

fn proofs_when_true(expr: &Expression, type_of: &mut dyn FnMut(&Expression) -> Option<Ty>, choices: Choices) -> Vec<PresenceProof> {
    match expr {
        Expression::Logical { op: LogicalOp::And, operands } => operands.iter().flat_map(|o| proofs_when_true(o, type_of, choices)).collect(),
        Expression::Not { expression } => proofs_when_false(expression, type_of, choices),
        _ => {
            if let Some(root) = exists_subject(expr) {
                return vec![PresenceProof::Binding { root: root.to_string() }];
            }
            let Expression::Compare { op, left, right } = expr else { return Vec::new() };
            let mut proofs = match blank_test(*op, left, right) {
                Some((subject, Blank::NonBlank)) => non_blank_proof(subject),
                _ => Vec::new(),
            };
            if *op != FilterOperator::Eq && *op != FilterOperator::Neq {
                return proofs;
            }
            for (subject, other) in [(&**left, &**right), (&**right, &**left)] {
                if is_null_literal(other) {
                    if *op == FilterOperator::Neq
                        && let Some(proof) = presence_subject(subject)
                    {
                        proofs.push(proof);
                    }
                    continue;
                }
                if *op != FilterOperator::Eq {
                    continue;
                }
                let Some(proof) = presence_subject(subject) else { continue };
                match type_of(other) {
                    Some(other_ty) if !is_maybe_absent(Some(&other_ty)) => proofs.push(proof),
                    _ => {}
                }
            }
            if choices == Choices::Read {
                proofs.extend(choice_proof(*op, left, right, true));
            }
            proofs
        }
    }
}

fn proofs_when_false(expr: &Expression, type_of: &mut dyn FnMut(&Expression) -> Option<Ty>, choices: Choices) -> Vec<PresenceProof> {
    match expr {
        Expression::Logical { op: LogicalOp::Or, operands } => operands.iter().flat_map(|o| proofs_when_false(o, type_of, choices)).collect(),
        Expression::Not { expression } => proofs_when_true(expression, type_of, choices),
        Expression::Function { fn_, args } if fn_ == "isnull" && args.len() == 1 => presence_subject(&args[0]).into_iter().collect(),
        Expression::Compare { op, left, right } => {
            let mut proofs = match blank_test(*op, left, right) {
                Some((subject, Blank::Blank)) => non_blank_proof(subject),
                _ => Vec::new(),
            };
            if choices == Choices::Read {
                proofs.extend(choice_proof(*op, left, right, false));
            }
            if *op != FilterOperator::Eq {
                return proofs;
            }
            for (subject, other) in [(&**left, &**right), (&**right, &**left)] {
                if is_null_literal(other)
                    && let Some(proof) = presence_subject(subject)
                {
                    proofs.push(proof);
                }
            }
            proofs
        }
        _ => Vec::new(),
    }
}

/// `fail("…")` written as a value: its canonical call.
pub fn is_fail(expr: &Expression) -> bool {
    matches!(expr, Expression::Function { fn_, .. } if fn_ == "error")
}

/// `proofsAfter`: what an expression proves present once its value has
/// arrived — an arm that only fails never arrives, so
/// the code after `x != null ? x : fail("…")` knows `x` present, as the code
/// after `if (x == null) { fail("…") }` does; and `coalesce(x, fail("…"))`
/// arrives only with `x` present.
pub fn proofs_after(expr: &Expression, type_of: &mut dyn FnMut(&Expression) -> Option<Ty>) -> Vec<PresenceProof> {
    match expr {
        Expression::Conditional { condition, then, else_ } if is_fail(then) => {
            let mut proofs = negative_condition_proofs(condition, type_of);
            proofs.extend(proofs_after(else_, type_of));
            proofs
        }
        Expression::Conditional { condition, then, else_ } if is_fail(else_) => {
            let mut proofs = condition_proofs(condition, type_of);
            proofs.extend(proofs_after(then, type_of));
            proofs
        }
        Expression::Function { fn_, args } if fn_ == "coalesce" => match args.as_slice() {
            [subject, last] if is_fail(last) => presence_subject(subject).into_iter().collect(),
            _ => Vec::new(),
        },
        _ => Vec::new(),
    }
}
