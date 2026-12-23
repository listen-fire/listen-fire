//! Plain text written where an option with fixed choices, or a date, is taken
//! (0.17). TypeScript refuses a `string` where `"Seed" | "Series A"` is asked
//! for, and keeps a written literal's own type where the place asks for one
//! (its contextual typing), so `flag ? "Seed" : "Series A"` fits. A place is
//! a write's field, a typed variable, a typed parameter's argument and a
//! `return` against a declared return type; each meets its value here
//! (`meet_declared`), by one fit (`option_misfit`). A name holding text with
//! no declared type is text: nothing is inferred through it.

use movement_parser::ast::{ExprSlot, Span};
use movement_parser::catalog::written_type::string_literal;
use movement_parser::lowering::expression::{Expression, ListElement, ObjectMember, StaticValue};

use crate::codes;
use crate::diagnostic::Diagnostic;
use crate::scope::{Resolution, ScopeId, SymbolKind};
use crate::types::field::{OptionMisfit, PlainTextMisfit, Ty, absence_misfit, absent_member_misfit, coalesce_type, may_be_list, option_misfit, plain_text_misfit, spell_type, strip_absent, unbranded, union_members, unwrap_list, value_union};

/// The type of a written text where `target` is taken: the option it is one
/// of, a date where `dates` (a write's date field takes a written date), or
/// else text. A text that is no choice is left to the check of written
/// options (MOV_ENUM_UNKNOWN_VALUE, which reads every text `written_texts`
/// reaches), and typed as the option so the fault is said once.
fn written_text_type(text: &str, target: &Ty, dates: bool) -> Ty {
    let takers = union_members(&unbranded(&unwrap_list(target)));
    for taker in &takers {
        match taker {
            Ty::Enum { options, .. } if options.iter().any(|o| o == text) => return taker.clone(),
            Ty::Date if dates => return Ty::Date,
            _ => {}
        }
    }
    if let Some(option) = takers.iter().find(|t| matches!(t, Ty::Enum { .. })) {
        return option.clone();
    }
    Ty::Text
}

fn takes_an_option(target: &Ty) -> bool {
    union_members(&unbranded(&unwrap_list(target))).iter().any(|t| matches!(t, Ty::Enum { .. }))
}

/// A record type with declared members, or a list of them, however deep.
fn takes_a_record(target: &Ty) -> bool {
    match unbranded(strip_absent(target)) {
        Ty::Dict { shape: Some(_), .. } => true,
        Ty::List { of, .. } => takes_a_record(&of),
        _ => false,
    }
}

fn takes_a_number(target: &Ty) -> bool {
    union_members(&unbranded(&unwrap_list(target))).iter().any(|t| matches!(t, Ty::Number))
}

/// How many lists deep `target` is: `<S[][]>` is two.
fn list_depth(target: &Ty) -> usize {
    match unbranded(strip_absent(target)) {
        Ty::List { of, .. } => 1 + list_depth(&of),
        _ => 0,
    }
}

/// `e`'s type where `target` is taken: written texts as `written_text_type`
/// types them, through a conditional's branches, a fallback's values and a
/// list literal's members, and anything else as it infers.
///
/// `assumed` is the conditions the branches sit under (and whether each holds):
/// a branch is read by what its condition proves, whether or not the place
/// that takes it declares a type.
fn contextual_type(e: &Expression, target: &Ty, dates: bool, assumed: &[(&Expression, bool)], infer: &mut dyn FnMut(&Expression, &[(&Expression, bool)]) -> Option<Ty>) -> Option<Ty> {
    match e {
        Expression::Static { value: StaticValue::String(text) } => Some(written_text_type(text, target, dates)),
        // A written number is judged by its text where an option is taken
        // (`Rating: 3` where the choices are "1", "2", "3").
        Expression::Static { value: StaticValue::Number(n) } if takes_an_option(target) && !takes_a_number(target) => Some(written_text_type(&movement_parser::util::js::number_to_string(n.0), target, false)),
        Expression::Conditional { condition, then, else_ } => {
            let mut when_true = assumed.to_vec();
            when_true.push((&**condition, true));
            let mut when_false = assumed.to_vec();
            when_false.push((&**condition, false));
            value_union(&[contextual_type(then, target, dates, &when_true, infer)?, contextual_type(else_, target, dates, &when_false, infer)?])
        }
        // TypeScript's `a ?? b`: what `a` holds when present, or `b`.
        Expression::Function { fn_, args } if fn_ == "coalesce" => coalesce_type(&args.iter().map(|arg| contextual_type(arg, target, dates, assumed, infer)).collect::<Vec<_>>()),
        Expression::List { elements } if matches!(strip_absent(target), Ty::List { .. }) => {
            let Ty::List { of, .. } = strip_absent(target) else { return None };
            let members: Option<Vec<Ty>> = elements
                .iter()
                .map(|element| match element {
                    ListElement::Expression(member) => contextual_type(member, of, dates, assumed, infer),
                    ListElement::Spread(spread) => infer(&spread.expression, assumed).map(|list| unwrap_list(&list)),
                })
                .collect();
            Some(match value_union(&members?) {
                Some(of) => Ty::list(of),
                None => return infer(e, assumed),
            })
        }
        _ => infer(e, assumed),
    }
}

/// Where a declared type meets a value: as written, where it is an
/// expression, and its type as the place found it, which is what a call
/// answers (what it declares, or was found to).
pub(crate) struct Meeting<'a> {
    pub written: Option<Writing<'a>>,
    pub found: Option<&'a Ty>,
    pub span: Span,
}

/// A value as an author wrote it: a slot of the program's text, or an
/// expression already read out of one (an argument inside a listen's filter
/// or a wait's WHERE, a member of a plugin's settings record).
#[derive(Clone, Copy)]
pub(crate) enum Writing<'a> {
    Slot(&'a ExprSlot, ScopeId),
    Parsed(&'a ParsedValue),
}

/// An expression read out of the program's text: its text as written, the
/// scope it is written in, where it is, and what the typing that read it
/// knew there (the hop aliases of a WHERE, the names proved present).
pub(crate) struct ParsedValue {
    pub e: Expression,
    pub raw: String,
    pub scope: ScopeId,
    pub at: Span,
    pub seed: Option<crate::types::infer::TypingSeed>,
}

impl<'a> From<(&'a ExprSlot, ScopeId)> for Writing<'a> {
    fn from((slot, scope): (&'a ExprSlot, ScopeId)) -> Self {
        Writing::Slot(slot, scope)
    }
}

impl<'a> Writing<'a> {
    /// The value's text, as written.
    pub(crate) fn raw(&self) -> &'a str {
        match self {
            Writing::Slot(slot, _) => slot.raw.trim(),
            Writing::Parsed(parsed) => parsed.raw.trim(),
        }
    }

    /// The value's expression, where it parses.
    pub(crate) fn expression(&self) -> Option<Expression> {
        match self {
            Writing::Slot(slot, _) => crate::slots::expression_of_slot(slot).ok(),
            Writing::Parsed(parsed) => Some(parsed.e.clone()),
        }
    }

    /// The slot it is written in, where it is one (a fix edits it).
    pub(crate) fn slot(&self) -> Option<(&'a ExprSlot, ScopeId)> {
        match self {
            Writing::Slot(slot, scope) => Some((slot, *scope)),
            Writing::Parsed(_) => None,
        }
    }
}

/// A value as written: its expression (none where it did not parse), its
/// text, the scope it is written in, where it is typed, and what was known
/// there.
struct Written<'a> {
    e: Option<Expression>,
    raw: &'a str,
    scope: ScopeId,
    at: Span,
    seed: Option<&'a crate::types::infer::TypingSeed>,
}

/// The name a member's value is, where it is one (`{ stage: t }`), and not
/// one a call was hoisted to, which no message spells.
fn name_of(e: &Expression) -> &str {
    match e {
        Expression::Property { property_type_id, field_only: false } if !crate::families::calls::is_nested_call_name(property_type_id) => property_type_id,
        _ => "",
    }
}

impl crate::checker::Checker<'_> {
    /// The expression written in `slot`, read with each call it runs as the
    /// name it was hoisted to, which holds what the call answers.
    pub(crate) fn slot_expression(&self, slot: &ExprSlot, scope: ScopeId) -> Option<Expression> {
        crate::slots::expression_of_slot(&self.nested_call_rewrite(slot, scope).map_or_else(|| slot.clone(), |(_, hoisted)| hoisted)).ok()
    }

    /// The value written in `slot` typed where a write's field takes `target`.
    pub(crate) fn written_against(&self, slot: &ExprSlot, scope: ScopeId, target: &Ty) -> Option<Ty> {
        let e = crate::slots::expression_of_slot(slot).ok()?;
        self.typed_in(&e, (scope, slot.span, None), target, true)
    }

    fn typed_in(&self, e: &Expression, (scope, at, seed): (ScopeId, Span, Option<&crate::types::infer::TypingSeed>), target: &Ty, dates: bool) -> Option<Ty> {
        let env = self.typing_env(scope);
        contextual_type(e, target, dates, &[], &mut |part, assumed| crate::types::Typing::seeded(&env, at, seed).infer_under(assumed, part))
    }

    /// Where a declared type (a write's field, a typed variable, a typed
    /// parameter, a declared return) meets a value: whether it fits, typed
    /// against it, or its refusal. A type that takes only choices or dates
    /// judges the value here; a record type, a record literal's members
    /// (`Met::Typed`). `None` where the type takes text, or the value is of
    /// another kind or may be absent: the place's own fit says so under its
    /// own code.
    pub(crate) fn meet_declared(&self, value: Meeting<'_>, target: &Ty, taker: &Taker) -> Option<Met> {
        let Meeting { written, found, span } = value;
        let parsed = |slot: &ExprSlot, scope| self.slot_expression(slot, scope);
        let written = written.map(|written| match written {
            Writing::Slot(slot, scope) => Written { e: parsed(slot, scope), raw: slot.raw.trim(), scope, at: slot.span, seed: None },
            Writing::Parsed(parsed) => Written { e: Some(parsed.e.clone()), raw: parsed.raw.trim(), scope: parsed.scope, at: parsed.at, seed: parsed.seed.as_ref() },
        });
        self.meet_written(written.as_ref(), found, target, taker, span)
    }

    fn meet_written(&self, written: Option<&Written<'_>>, found: Option<&Ty>, target: &Ty, taker: &Taker, span: Span) -> Option<Met> {
        let field = matches!(taker.place, Place::Field { .. });
        let e = written.and_then(|w| w.e.as_ref());
        let Some(takes) = plain_text_misfit(&Ty::Text, target) else {
            let (e, written) = (e?, written?);
            let (refused, typed) = self.meet_members(e, target, taker, (written.scope, written.at, written.seed), span)?;
            return Some(Met::Typed { refused, typed });
        };
        if let Some(e) = e
            && let Some(refused) = unchosen_written_text(e, target, span)
        {
            // A write's field names its written literals itself.
            return Some(if field { Met::Said } else { Met::Refused(refused) });
        }
        let typed = written.and_then(|w| self.typed_in(w.e.as_ref()?, (w.scope, w.at, w.seed), target, field)).or_else(|| found.cloned())?;
        let (raw, scope) = written.map_or(("", None), |w| (w.raw, Some(w.scope)));
        // A field written set-if-empty (`?:`) takes a value that may be absent.
        let absent_taken = taker.place == (Place::Field { fill: true });
        if absence_misfit(&typed, target).is_some() && !absent_taken || may_be_list(&typed) != may_be_list(target) {
            return None;
        }
        let refusal = |misfit| self.plain_text_refusal(misfit, taker, target, (raw, span, scope));
        match takes {
            // Only text is refused here: any other value meets the place's own fit.
            PlainTextMisfit::Date => Some(Met::Refused(refusal(plain_text_misfit(&typed, target)?))),
            PlainTextMisfit::Option => match option_misfit(&typed, target) {
                // A list of choices with an absent member is no `<Stage[]>`, as it is no `<text[]>`: the place's own fit says so.
                None if absent_member_misfit(&typed, target).is_some() => Some(Met::Typed { refused: Vec::new(), typed }),
                None => Some(Met::Fits),
                Some(OptionMisfit::PlainText) => Some(Met::Refused(refusal(PlainTextMisfit::Option))),
                Some(OptionMisfit::Choices(lacked)) => Some(Met::Refused(lacked_choices_refusal(&format!("{} {}{}", taker.takes, spell_type(target), taker.after), &lacked, target, (raw, span)))),
                Some(OptionMisfit::Kind) => None,
            },
        }
    }

    /// A record literal under a declared record type, or a list literal of
    /// them: each member the type declares meets the member's type, as a
    /// value meets a declared type anywhere.
    fn meet_members(&self, e: &Expression, target: &Ty, taker: &Taker, at: (ScopeId, Span, Option<&crate::types::infer::TypingSeed>), span: Span) -> Option<(Vec<Diagnostic>, Ty)> {
        let infer = |part: &Expression| {
            let env = self.typing_env(at.0);
            crate::types::Typing::seeded(&env, at.1, at.2).infer(part)
        };
        match (e, unbranded(strip_absent(target))) {
            (Expression::Object { entries }, Ty::Dict { shape: Some(keys), .. }) => {
                let Ty::Dict { of, shape: Some(shape) } = infer(e)? else { return None };
                let mut shape = (*shape).clone();
                let mut refused = Vec::new();
                // A member of a write's record is no field of its own: nothing names its literals but this.
                let place = if matches!(taker.place, Place::Field { .. }) { Place::Variable } else { taker.place };
                for entry in entries {
                    let ObjectMember::Entry { key, value } = entry else { continue };
                    let Some(Some(declared)) = keys.get(key) else { continue };
                    let member = Taker {
                        takes: format!("{} {}{}, and its key '{key}' takes", taker.takes, spell_type(target), taker.after),
                        after: String::new(),
                        written: None,
                        place,
                        remedy: crate::binding_types::key_absence_remedy(key),
                    };
                    let written = Written { e: Some(value.clone()), raw: name_of(value), scope: at.0, at: at.1, seed: at.2 };
                    let typed = match self.meet_written(Some(&written), None, declared, &member, span) {
                        Some(Met::Refused(diagnostic)) => {
                            refused.push(diagnostic);
                            declared.clone()
                        }
                        Some(Met::Typed { refused: inner, typed }) => {
                            refused.extend(inner);
                            typed
                        }
                        Some(Met::Fits | Met::Said) => declared.clone(),
                        None => continue,
                    };
                    shape.0.insert(key.clone(), Some(typed));
                }
                let of = value_union(&shape.0.values().flatten().cloned().collect::<Vec<_>>()).map_or(of, std::rc::Rc::new);
                Some((refused, Ty::Dict { of, shape: Some(std::rc::Rc::new(shape)) }))
            }
            (Expression::List { elements }, Ty::List { of, .. }) if takes_a_record(&of) => {
                let mut refused = Vec::new();
                let members: Option<Vec<Ty>> = elements
                    .iter()
                    .map(|element| match element {
                        ListElement::Expression(member) => match self.meet_members(member, &of, taker, at, span) {
                            Some((inner, typed)) => {
                                refused.extend(inner);
                                Some(typed)
                            }
                            None => infer(member),
                        },
                        ListElement::Spread(spread) => infer(&spread.expression).map(|list| unwrap_list(&list)),
                    })
                    .collect();
                Some((refused, Ty::list(value_union(&members?)?)))
            }
            _ => None,
        }
    }

    /// A declared type whose choices are those of `option`, in any order,
    /// as the author named it.
    fn declared_type_with(&self, option: &[String], scope: ScopeId) -> Option<String> {
        self.scopes.chain(scope).flat_map(|id| self.scopes.scope(id).declared.iter()).find_map(|id| {
            let symbol = self.scopes.symbol(*id);
            if symbol.kind != SymbolKind::Type {
                return None;
            }
            match self.annotation_type(&symbol.name, scope)? {
                Ty::Enum { open: None, options } if options.len() == option.len() && options.iter().all(|o| option.contains(o)) => Some(symbol.name.clone()),
                _ => None,
            }
        })
    }

    /// The refusal of plain text written where `taker` takes `target`. A
    /// value that is a name is the variable, or the parameter, to type.
    pub(crate) fn plain_text_refusal(&self, misfit: PlainTextMisfit, taker: &Taker, target: &Ty, (raw, span, scope): (&str, Span, Option<ScopeId>)) -> Diagnostic {
        let Taker { takes, after, written, place, .. } = taker;
        match misfit {
            PlainTextMisfit::Option => {
                let options: Vec<String> = union_members(&unbranded(&unwrap_list(target)))
                    .into_iter()
                    .find_map(|t| match t {
                        Ty::Enum { options, .. } => Some(options),
                        _ => None,
                    })
                    .unwrap_or_default();
                let mut choices: Vec<String> = options.iter().take(LISTED_CHOICES).map(|o| string_literal(o)).collect();
                if options.len() > LISTED_CHOICES {
                    choices.push("…".to_string());
                }
                let list = if matches!(strip_absent(target), Ty::List { .. }) { "[]" } else { "" };
                let declared = scope.and_then(|scope| self.declared_type_with(&options, scope)).map(|name| format!("{name}{list}"));
                let named = scope.and(crate::slots::is_bare_ident(raw).then_some(raw));
                let this = named.map_or_else(|| "this".to_string(), |name| format!("'{name}'"));
                let kind = named.zip(scope).and_then(|(name, scope)| match self.scopes.resolve(scope, name) {
                    Resolution::Found(id) => Some(self.scopes.symbol(id).kind),
                    _ => None,
                });
                let remedy = match (named, kind) {
                    // A parameter is typed in its list, where no field's type is borrowed.
                    (Some(name), Some(SymbolKind::Param)) => {
                        let type_ = declared.or_else(|| written.clone().filter(|w| !w.contains("->"))).unwrap_or_else(|| spell_type(strip_absent(target)));
                        format!(", or declare the parameter as the option: `{name}: <{type_}>`")
                    }
                    (Some(name), _) => {
                        let (declare, type_) = match written.clone().or(declared) {
                            Some(type_) => (String::new(), type_),
                            None => (format!("declare `type Choice = <{}>`, then ", spell_type(strip_absent(&unwrap_list(target)))), format!("Choice{list}")),
                        };
                        format!(", or type '{name}' where it is set: {declare}`{name}: <{type_}> = …`")
                    }
                    (None, _) if *place == Place::Argument => ", or pass a value typed as the option".to_string(),
                    (None, _) => String::new(),
                };
                Diagnostic::error(
                    codes::ENUM_PLAIN_TEXT,
                    format!(
                        "{takes} {}{after}, and {this} is text, which may be any text. Write the choice inline (one of {}, or a conditional between them){remedy}",
                        spell_type(target),
                        choices.join(", ")
                    ),
                    span,
                )
            }
            PlainTextMisfit::Date => {
                let read = if !raw.is_empty() && !raw.contains('\n') && raw.chars().count() <= 60 { raw } else { "t" };
                let place_ = if matches!(strip_absent(target), Ty::List { .. }) { "a list of dates" } else { "a date" };
                // Only a write's field may be left unset.
                let unset = if matches!(place, Place::Field { .. }) { " or write the field with '?:'" } else { "" };
                Diagnostic::error(
                    codes::DATE_PLAIN_TEXT,
                    format!(
                        "{takes} {place_}{after}, and this is text. Read text that holds a date with `Date.parse({read})`, which answers absent where it holds none: fill it (`Date.parse({read}) ?? …`){unset}. A date and time becomes a date with `DateTime.toDate(…)`"
                    ),
                    span,
                )
            }
        }
    }
}

/// The texts written in `e` that `contextual_type` reaches (through `? :`,
/// `??` and, `depth` lists deep, a list literal's members and spreads): those
/// the check of written options judges. Where `numbers`, a written number by
/// its text too: a place that takes no number judges it as a choice.
pub(crate) fn written_texts(e: &Expression, depth: usize, numbers: bool, into: &mut Vec<String>) {
    match e {
        Expression::Static { value: StaticValue::String(text) } => into.push(text.clone()),
        Expression::Static { value: StaticValue::Number(n) } if numbers => into.push(movement_parser::util::js::number_to_string(n.0)),
        Expression::Conditional { then, else_, .. } => {
            written_texts(then, depth, numbers, into);
            written_texts(else_, depth, numbers, into);
        }
        Expression::Function { fn_, args } if fn_ == "coalesce" => args.iter().for_each(|arg| written_texts(arg, depth, numbers, into)),
        Expression::List { elements } if depth > 0 => {
            for element in elements {
                match element {
                    ListElement::Expression(member) => written_texts(member, depth - 1, numbers, into),
                    ListElement::Spread(spread) => written_texts(&spread.expression, depth, numbers, into),
                }
            }
        }
        _ => {}
    }
}

/// The first text written in `e` that is no choice of the option `target`
/// takes, refused as the check of written options refuses it.
fn unchosen_written_text(e: &Expression, target: &Ty, span: Span) -> Option<Diagnostic> {
    let option = union_members(&unbranded(&unwrap_list(target))).into_iter().find(|t| matches!(t, Ty::Enum { .. }))?;
    let mut texts = Vec::new();
    written_texts(e, list_depth(target), !takes_a_number(target), &mut texts);
    texts.iter().find_map(|text| crate::families::values::check_enum_literal(text, &option)).map(|refused| {
        let mut diagnostic = Diagnostic::error(refused.code, refused.message, span);
        diagnostic.severity = refused.severity;
        diagnostic
    })
}

/// What `meet_declared` found.
pub(crate) enum Met {
    Fits,
    Refused(Diagnostic),
    /// Refused by the write's own check of written options.
    Said,
    /// A record literal whose members met their declared types: their
    /// refusals, and the literal typed with each member so met as declared,
    /// for the place's own fit to judge the rest (a key missing, or one the
    /// type lacks).
    Typed { refused: Vec<Diagnostic>, typed: Ty },
}

/// Which place takes the value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Place {
    /// `fill`: written set-if-empty (`?:`), so a value that may be absent fits.
    Field { fill: bool },
    Variable,
    Argument,
    Return,
}

/// What takes a value, as a refusal names it: `takes` opens the message
/// before the type (`'Stage' on Company is`, `'s' is declared`), `after`
/// follows it (an argument's place), and `written` is the type as a variable
/// would be declared with it, between the brackets: the field's own type
/// borrowed by path, or the type the place declares.
pub(crate) struct Taker {
    pub takes: String,
    pub after: String,
    pub written: Option<String>,
    pub place: Place,
    /// How to mend a value that may be absent here (`absence_remedy`).
    pub remedy: String,
}

/// The most choices a refusal lists.
const LISTED_CHOICES: usize = 5;

/// The refusal of an option holding choices the target's options lack.
/// `said` opens the message with the place and its type.
pub(crate) fn lacked_choices_refusal(said: &str, lacked: &[String], target: &Ty, (raw, span): (&str, Span)) -> Diagnostic {
    let raw = raw.trim();
    let lacked: Vec<String> = lacked.iter().map(|choice| string_literal(choice)).collect();
    let first = union_members(&unbranded(&unwrap_list(target))).into_iter().find_map(|t| match t {
        Ty::Enum { options, .. } => options.into_iter().next(),
        _ => None,
    });
    // A fallback, a conditional or a list is no one value to compare.
    let composite = match crate::slots::expression_of_text(raw) {
        Ok(Expression::Conditional { .. } | Expression::List { .. }) => true,
        Ok(Expression::Function { fn_, .. }) => fn_ == "coalesce",
        _ => false,
    };
    let compared = match first {
        _ if composite => String::new(),
        Some(first) if !raw.is_empty() && !raw.contains('\n') && raw.chars().count() <= 60 => format!(", or compare the value and write a choice (`{raw} == \"{first}\" ? \"{first}\" : …`)"),
        _ => ", or compare the value and write a choice".to_string(),
    };
    let which = if lacked.len() == 1 { "which is no choice of it" } else { "which are no choices of it" };
    Diagnostic::error(codes::ENUM_UNKNOWN_VALUE, format!("{said}, and this may be {}, {which}. Write the choice inline{compared}", lacked.join(" or ")), span)
}
