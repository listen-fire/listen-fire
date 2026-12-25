//! What each name is typed as: the type core's half of the walk. A binding,
//! a parameter, a declared `type` and a constructed instance each carry the
//! type their declaration gives them (`Symbol::types`), so a later
//! expression in scope types against them (`Checker::typing`).
//!
//! Typing here reports nothing: a family that judges an expression runs
//! its own `Typing` where the TypeScript reports, and surfaces what it says.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use movement_parser::ast::{follow_aliases, ClosureExpression, ConstructionCall, ExprSlot, MovementParam, ParamTypeRef, PathHead, PathRoot, RValue, TypeRef, ValueType};
use movement_parser::catalog::snapshot::Args;
use movement_parser::lowering::condition::IsType;
use movement_parser::lowering::expression::{Expression, StaticValue, TraversalStep};

use crate::checker::Checker;
use crate::scope::{Resolution, ScopeId, SymbolKind};
use crate::slots::expression_of_slot;
use crate::types::field::{Ty, maybe_absent, spell_type, strip_absent, unify_value_types};
use crate::types::position::{ClosureParam, ClosureType, Instance, PlaneType, Position, ReturnShape, SystemAddress, describe_position};
use crate::types::scope_env::{ScopeEnv, SymbolTypes};
use crate::types::field::is_maybe_absent;
use crate::types::narrowing::PresenceProof;
use crate::types::position::{narrow_present_node, narrow_present_path};
use crate::types::{TypeEnv, Typing};

impl Checker<'_> {
    /// The run host's units, in the file scope before any statement: each an
    /// instance its adapter's credential-free construction would be
    /// (`declareUnits`).
    pub(crate) fn declare_units(&mut self, scope: ScopeId) {
        for unit in movement_parser::version::RUN_HOST_UNITS {
            let at = movement_parser::ast::Loc { line: 1, col: 1 };
            let construct = ConstructionCall { callee: unit.to_string(), args: Vec::new(), span: movement_parser::ast::Span { start: at, end: at }, connect: false, own: false };
            let instantiated = self.catalog.instantiate(unit, &Args::default());
            let mut symbol = crate::scope::Symbol::new(*unit, SymbolKind::Instance, construct.span);
            symbol.unit = true;
            symbol.adapter = Some(unit.to_string());
            symbol.instance = Some(Rc::new(crate::families::systems::Instance {
                adapter: Some(unit.to_string()),
                schema: instantiated.cloned(),
                ..Default::default()
            }));
            if let Some(found) = instantiated {
                let schema = self.schemas.entry(found as *const _ as usize).or_insert_with(|| Rc::new(found.clone())).clone();
                let address = self.address_of(unit, None, &construct, scope);
                let instance = Rc::new(Instance { name: unit.to_string(), schema, declared: None, adapter: Some(unit.to_string()), address, held_from: Default::default() });
                symbol.types = SymbolTypes { pos: Some(Position::Meta { instance }), ..SymbolTypes::default() };
            }
            let id = self.scopes.add_symbol(symbol);
            self.scopes.declare(scope, id);
        }
    }


    /// A typing of expressions against `scope`.
    pub fn typing_env(&self, scope: ScopeId) -> ScopeEnv<'_> {
        ScopeEnv {
            scopes: &self.scopes,
            scope,
            zones: self.zones,
            nodes: &self.nodes,
            upgrading_from: self.upgrading_from,
            function_values: &self.function_values,
            entry_reads: &self.entry_reads,
            catalog: Some(self.catalog),
        }
    }

    /// An expression slot's type in `scope`, and what it may hold where its
    /// type cannot say; nothing reported.
    #[allow(dead_code)] // the families' entry point; none reads it yet
    pub fn type_of_slot(&self, slot: &ExprSlot, scope: ScopeId) -> Option<(Expression, Option<Ty>, Option<Ty>)> {
        let expr = self.scoped_expression(slot, scope).ok()?;
        let env = self.typing_env(scope);
        let mut typing = Typing::new(&env, slot.span);
        let ty = typing.infer(&expr);
        let may_hold = typing.may_hold_type(&expr);
        Some((expr, ty, may_hold))
    }

    /// `declarePresence`: each proven name shadowed by its narrowed self; a
    /// proof about an entry holds for the reads of it hoisted later in `into`.
    pub(crate) fn declare_presence(&mut self, proofs: &[PresenceProof], scope: ScopeId, into: ScopeId) {
        let entries: Vec<_> = {
            let env = self.typing_env(scope);
            proofs.iter().filter_map(|proof| env.entry_of(proof).map(|(entry, about)| (into, entry, about))).collect()
        };
        self.proven_entries.extend(entries);
        self.narrow_declared(proofs, scope, into);
    }

    /// A hoisted read of an entry, declared in `scope`, narrowed by what
    /// `proven` (`scope` or a scope under it) proved about the entry.
    pub(crate) fn narrow_entry_read(&mut self, name: &str, entry: &crate::types::narrowing::EntryRead, proven: ScopeId, scope: ScopeId) {
        let chain: Vec<ScopeId> = self.scopes.chain(proven).collect();
        let proofs: Vec<PresenceProof> =
            self.proven_entries.iter().filter(|(at, proven, _)| chain.contains(at) && proven == entry).map(|(_, _, proof)| proof.about(name)).collect();
        self.narrow_declared(&proofs, scope, scope);
    }

    fn narrow_declared(&mut self, proofs: &[PresenceProof], scope: ScopeId, into: ScopeId) {
        for proof in proofs {
            // An entry's proof is about the entry, never the name it is read off.
            if matches!(proof, PresenceProof::Entry { .. }) {
                continue;
            }
            // Read off the name as `into` holds it, so it narrows what the
            // proofs before it narrowed.
            if let PresenceProof::Choice { root, field, text, equal } = proof {
                self.narrow_by_choice(root, field, text, *equal, into);
                continue;
            }
            let Resolution::Found(id) = self.scopes.resolve(scope, proof.root()) else { continue };
            let symbol = self.scopes.symbol(id).clone();
            let mut narrowed = symbol.clone();
            match proof {
                PresenceProof::NonBlank { property, .. } => {
                    if !matches!(symbol.kind, SymbolKind::Param | SymbolKind::Alias | SymbolKind::Binding) {
                        continue;
                    }
                    match property {
                        None => narrowed.types.non_blank = true,
                        Some(property) => {
                            narrowed.types.non_blank_fields.insert(property.clone());
                        }
                    }
                }
                PresenceProof::Field { path, .. } => {
                    let field = symbol.types.field.as_ref().filter(|_| symbol.types.pos.is_none());
                    let member = field.and_then(|f| crate::types::infer::dict_with_path_present(f, path));
                    if let Some(map) = member {
                        narrowed.types.field = Some(map);
                    } else if let Some(Ty::HeldRecord(held)) = field.map(strip_absent) {
                        let Some(present) = crate::types::infer::narrow_held(held, is_maybe_absent(field), path) else { continue };
                        narrowed.types.field = Some(present);
                    } else {
                        let Some(position) = symbol_walk_position(&symbol.types) else { continue };
                        let Some(position) = narrow_present_path(&position, path) else { continue };
                        narrowed.types.pos = Some(position);
                    }
                }
                PresenceProof::Binding { .. } => {
                    if symbol.types.pos.is_none() && symbol.types.field.is_some() {
                        let Some(field) = symbol.types.field.as_ref().filter(|f| is_maybe_absent(Some(f))) else { continue };
                        narrowed.types.field = Some(strip_absent(field).clone());
                    } else {
                        // A name bound to what a condition or a function's answer may hold
                        // (`x = flag ? only(walk) : null`) has no position of its own: its walk
                        // starts where the record it may hold does, absent until proved present.
                        let held = || symbol.types.may_hold.as_ref().and_then(crate::types::infer::absent_record_position);
                        let Some(position) = held_record_of(symbol.types.pos.as_ref(), symbol.types.field.as_ref()).and_then(|p| narrow_present_node(&p)).or_else(|| held().filter(|_| symbol.types.pos.is_none())) else { continue };
                        narrowed.types.pos = Some(position);
                    }
                }
                PresenceProof::Entry { .. } | PresenceProof::Choice { .. } => continue,
            }
            let narrowed = self.scopes.add_symbol(narrowed);
            self.scopes.declare(into, narrowed);
        }
    }

    /// `name = <slot>`: a pick off a walk binds the landing it may not find
    /// (`landedAggregatePosition`), a second name for a record binds that
    /// record (`bareNodeSymbol`), and anything else binds the value as written
    /// (`holdsValue`: a list literal stays the tuple it is).
    fn type_of_bound_slot(&self, slot: &ExprSlot, scope: ScopeId, holds_value: bool) -> Option<SymbolTypes> {
        // The slot as it was checked: each call it runs already hoisted to a name.
        if let Some((_, hoisted)) = self.nested_call_rewrite(slot, scope) {
            return self.type_of_bound_slot(&hoisted, scope, holds_value);
        }
        let expr = self.scoped_expression(slot, scope).ok()?;
        let env = self.typing_env(scope);
        let mut typing = Typing::new(&env, slot.span);
        // A walk that holds one record, or none, binds the landing as a
        // pick off a walk does: the record, or the record it may not find.
        let picked = aggregated_bare_path(&expr).map(|walk| (walk, true)).or_else(|| bare_walk(&expr).map(|walk| (walk, false)));
        if let Some(((root, steps), picked)) = picked
            && let Some(start) = root.and_then(|r| env.resolve_root(r))
        {
            let one_record = typing.starts_at_one_record(root);
            let landed = typing.walk_steps(Some(start), steps, false);
            // Reads a type only: the slot is checked where it is written (`check_expr_slot_with`).
            typing.drop_plugin_calls();
            if let Some(landed) = landed {
                let pos = match (one_record.then_some(typing.last_holds), picked) {
                    (Some(crate::types::field::WalkHolds::One), _) => Some(landed),
                    (Some(crate::types::field::WalkHolds::OneOrZero), _) | (_, true) => Some(Position::MaybeEmpty(Box::new(landed))),
                    _ => None,
                };
                if let Some(pos) = pos {
                    return Some(SymbolTypes { pos: Some(pos), ..SymbolTypes::default() });
                }
            }
        }
        if let Some(name) = crate::types::narrowing::bare_name(&expr)
            && let Some(pos) = env.resolve_root(name)
        {
            // A second name for what a name holds: all of it, the plural too.
            return Some(SymbolTypes { pos: Some(pos), plural: env.plural_order_of(name), ..SymbolTypes::default() });
        }
        // A second name for a value already refused (or for a name nothing
        // binds) is refused with it, so the one fault is said once where it
        // is. Only a bare name is carried: an expression that merely
        // contains one is typed as written.
        if let Some(name) = crate::types::narrowing::bare_name(&expr)
            && (!env.name_in_scope(name) || env.is_refused_name(name))
        {
            return Some(SymbolTypes { refused: true, ..SymbolTypes::default() });
        }
        let ty = if holds_value { typing.infer_exact(&expr) } else { typing.infer(&expr) };
        let may_hold = typing.may_hold_type(&expr);
        // Reads a type only: the slot is checked where it is written (`check_expr_slot_with`).
        typing.drop_plugin_calls();
        // The arms a value was built of travel with it where its type no
        // longer shows an engine object they hold.
        let may_hold = may_hold.filter(|held| crate::types::field::shows_more_handles(held, ty.as_ref()));
        let refused = ty.is_none() && typing.diagnostics.iter().any(|d| d.severity.is_none());
        Some(SymbolTypes { field: ty, may_hold, refused, ..SymbolTypes::default() })
    }

    /// `withinTypeLimit`: a value type over the size limit is reported, at
    /// `span` when there is one, and dropped, so it grows no further.
    pub(crate) fn within_type_limit(&mut self, name: &str, field: &mut Option<Ty>, may_hold: &mut Option<Ty>, span: Option<movement_parser::ast::Span>) {
        if !crate::types::field::types_too_large(&[field.as_ref(), may_hold.as_ref()]) {
            return;
        }
        if let Some(span) = span {
            self.report(crate::codes::TYPE_TOO_LARGE, crate::types::field::type_too_large_message(name), span);
        }
        *field = None;
        *may_hold = None;
    }

    /// Gives `name`, bound in `scope` itself, its types.
    pub fn set_types(&mut self, scope: ScopeId, name: &str, types: SymbolTypes) {
        if let Some(id) = self.scopes.scope(scope).symbols.get(name).copied() {
            let types = self.held_types(id, types);
            self.scopes.symbol_mut(id).types = types;
        }
    }

    /// The types a `name = value` binding carries.
    pub fn type_assigned(&mut self, name: &str, value: &RValue, scope: ScopeId) {
        if let Some(types) = self.assigned_types(Some(name), value, scope) {
            self.set_types(scope, name, types);
        }
    }

    /// The types a value carries onto the name bound to it, or (no name) as
    /// the value a `return` hands back: typed in the order a binding is —
    /// the value as written, then what checking it found (a call's return, a
    /// closure's inferred return, the record it is).
    pub fn bound_types(&mut self, name: Option<&str>, value: &RValue, bound: &crate::checker::Bound, scope: ScopeId) -> Option<SymbolTypes> {
        let mut types = self.assigned_types(name, value, scope);
        if let (Some(returns), Some(SymbolTypes { pos: Some(Position::Closure(typed)), .. })) = (&bound.closure_returns, types.as_mut()) {
            typed.returns = returns.clone();
        }
        if let Some(returned) = &bound.returned {
            types = Some(crate::families::arg_fit::types_of_return(returned));
        }
        if let Some(pos) = &bound.pos {
            types = Some(SymbolTypes { pos: Some(pos.clone()), ..SymbolTypes::default() });
        } else if bound.record {
            types = Some(SymbolTypes { is_record: true, ..SymbolTypes::default() });
        }
        if let Some(receipt) = &bound.receipt {
            let may_hold = receipt.may_hold.clone().filter(|held| crate::types::field::shows_more_handles(held, receipt.ty.as_ref()));
            types = Some(SymbolTypes { field: receipt.ty.clone(), may_hold, ..SymbolTypes::default() });
        }
        if let Some((returned, ordering)) = &bound.collected {
            types = Some(collected_types(returned, *ordering));
        }
        if let (Some(each), Some(types)) = (&bound.arms_each_return, types.as_mut()) {
            types.arms_each_return = Some(each.clone());
        }
        if let (Some(_), RValue::Expr { expr }, Some(types)) = (name, value, types.as_mut())
            && types.pos.is_none()
        {
            types.arm_returns = self.arm_returns_of_list(expr, scope);
        }
        types
    }

    /// `armReturnsOfList`: what each element of a list of functions written
    /// down returns — `None` unless every element is a function bound here.
    fn arm_returns_of_list(&mut self, slot: &ExprSlot, scope: ScopeId) -> Option<Vec<crate::types::position::ReturnShape>> {
        let Ok(Expression::List { elements }) = expression_of_slot(slot) else { return None };
        if elements.is_empty() {
            return None;
        }
        let mut shapes = Vec::new();
        for element in &elements {
            let movement_parser::lowering::expression::ListElement::Expression(element) = element else { return None };
            let name = crate::types::narrowing::bare_name(element)?;
            let Resolution::Found(id) = self.scopes.resolve(scope, name) else { return None };
            let symbol = self.scopes.symbol(id);
            if symbol.kind == SymbolKind::Movement {
                shapes.push(self.movement_return(id));
            } else if symbol.kind == SymbolKind::Plugin {
                shapes.push(self.function_as_value(id)?.returns);
            } else if let Some(Position::Closure(closure)) = &symbol.types.pos {
                shapes.push(closure.returns.clone());
            } else {
                return None;
            }
        }
        Some(shapes)
    }

    /// `bound_types`' first step: the value as written. A name holds it
    /// as written (a list literal stays the tuple it is); a returned value is
    /// read, a tuple widening to its list.
    fn assigned_types(&mut self, name: Option<&str>, value: &RValue, scope: ScopeId) -> Option<SymbolTypes> {
        let holds_value = name.is_some();
        let types = match value {
            RValue::Construct { construct } => self.instance_types(name?, construct, scope),
            RValue::Extract { extract } => SymbolTypes {
                pos: Some(Position::Extract {
                    node: Rc::new(self.extract_graph(crate::types::position::EXTRACT_ROOT_NAME, &extract.stages, scope)),
                    present: Default::default(),
                }),
                ..SymbolTypes::default()
            },
            RValue::ExtractCall { extract_call } => SymbolTypes { field: self.extract_call_type(extract_call, scope), ..SymbolTypes::default() },
            // A positional call is also read as one expression
            // (`n = ONLY(…)`), and `check_call` reads it so.
            RValue::Call { call } if call.expression.is_some() => call.expression.as_ref().and_then(|expr| self.type_of_bound_slot(expr, scope, holds_value))?,
            RValue::Expr { expr } => self.type_of_bound_slot(expr, scope, holds_value)?,
            RValue::Closure { closure } => {
                SymbolTypes { pos: self.closure_type(closure, scope).map(Position::Closure), ..SymbolTypes::default() }
            }
            _ => return None,
        };
        Some(types)
    }

    /// An instance: the schema its construction picks.
    fn instance_types(&mut self, name: &str, construct: &ConstructionCall, scope: ScopeId) -> SymbolTypes {
        let Some(adapter) = self.connected_adapter(construct, scope) else { return SymbolTypes::default() };
        let credential_arg = self.catalog.adapter(&adapter).and_then(movement_parser::catalog::helpers::credential_arg_of).map(|a| a.name.clone());
        let args: Args = construct
            .args
            .iter()
            .filter(|a| a.name != "dry_run")
            .map(|a| {
                let raw = a.value.raw.trim().to_string();
                let raw = if credential_arg.as_ref() == Some(&a.name) { self.imported_credential_name(&raw, scope) } else { raw };
                (a.name.clone(), raw)
            })
            .collect();
        let Some(schema) = self.catalog.instantiate(&adapter, &args) else { return SymbolTypes::default() };
        let schema = self.schemas.entry(schema as *const _ as usize).or_insert_with(|| Rc::new(schema.clone())).clone();
        let address = self.address_of(&adapter, credential_arg.as_deref(), construct, scope);
        let instance = Rc::new(Instance { name: name.to_string(), schema, declared: None, adapter: Some(adapter.clone()), address, held_from: Default::default() });
        SymbolTypes { pos: Some(Position::Meta { instance }), ..SymbolTypes::default() }
    }

    /// `addressTokenOf`: the system a construction reaches — its adapter, its
    /// credential and the values of its other arguments — when every one of
    /// those is a literal.
    fn address_of(&self, adapter: &str, credential_arg: Option<&str>, construct: &ConstructionCall, scope: ScopeId) -> Option<SystemAddress> {
        let credential_name = credential_arg.unwrap_or("credentials");
        let credential = construct.args.iter().find(|a| a.name == credential_name).map(|a| self.imported_credential_name(a.value.raw.trim(), scope));
        let mut args = Vec::new();
        let mut single_quoted = Vec::new();
        for arg in construct.args.iter().filter(|a| Some(a.name.as_str()) != credential_arg) {
            let Ok(Expression::Static { value }) = expression_of_slot(&arg.value) else { return None };
            if arg.value.raw.trim().starts_with('\'') {
                single_quoted.push(arg.name.clone());
            }
            let spelled = match value {
                StaticValue::String(text) => serde_json::to_string(&text).ok()?,
                StaticValue::Number(n) => serde_json::to_string(&n).ok()?,
                StaticValue::Bool(b) => b.to_string(),
                StaticValue::Null => "null".to_string(),
            };
            args.push((arg.name.clone(), spelled));
        }
        args.sort_by(|(a, _), (b, _)| a.encode_utf16().cmp(b.encode_utf16()));
        Some(SystemAddress { adapter: adapter.to_string(), credential, args, single_quoted })
    }

    /// `checkPathHead`, the typing half: where a head's walk starts (a record
    /// the root names or holds) and the hops it takes. `None` when the hops do
    /// not parse to a walk (a `_resources` head, a syntax error), which stays
    /// untyped; a rootless head starts nowhere.
    pub fn head_walk(&self, head: &PathHead, scope: ScopeId) -> Option<(Option<Position>, Vec<TraversalStep>)> {
        let probe_root = match &head.root {
            None => String::new(),
            Some(PathRoot::Name { name }) => crate::families::names::spell_name(name),
            Some(PathRoot::Expression { .. }) => crate::checker::EXPRESSION_ROOT_PROBE.to_string(),
        };
        let probe = format!("{probe_root}{}.`__movement_head_probe__`", head.hops_raw);
        let Ok(Expression::Traverse { steps, .. }) = crate::slots::expression_of_text(&probe) else { return None };
        let start = match &head.root {
            None => None,
            Some(PathRoot::Name { name }) => {
                let env = self.typing_env(scope);
                env.resolve_root(name).or_else(|| {
                    let held = crate::types::field::widen_tuples(env.resolve_scalar(name));
                    crate::types::field::record_head_position(held.as_ref())
                })
            }
            Some(PathRoot::Expression { expr }) => {
                let held = self.type_of_slot(expr, scope).and_then(|(_, ty, _)| ty);
                crate::types::field::record_head_position(held.as_ref())
            }
        };
        Some((start, steps))
    }

    /// A `type` declaration: the closed option set it names.
    pub fn type_declared(&mut self, scope: ScopeId, name: &str, options: &[String]) {
        let field = Ty::Enum { options: options.to_vec(), open: None };
        self.set_types(scope, name, SymbolTypes { field: Some(field), ..SymbolTypes::default() });
    }

    /// `type Score = <number | null>`: each alias, typed where it is used.
    /// One that names itself, directly or through others, has no type: each
    /// such, with the aliases it passes through back to itself.
    pub fn type_aliases<'d>(&mut self, aliases: &[&'d movement_parser::ast::TypeDeclaration], scope: ScopeId) -> (Vec<(&'d movement_parser::ast::TypeDeclaration, Vec<String>)>, Vec<&'d movement_parser::ast::TypeDeclaration>) {
        let declared: HashSet<&str> = aliases.iter().map(|alias| alias.name.as_str()).collect();
        let named: HashMap<&str, Vec<String>> = aliases
            .iter()
            .map(|alias| {
                let mut names = Vec::new();
                alias.type_.iter().for_each(|written| names_in_type(written, &mut names));
                names.retain(|name| declared.contains(name.as_str()));
                (alias.name.as_str(), names)
            })
            .collect();
        let cycles: Vec<_> = aliases.iter().filter_map(|alias| Some((*alias, alias_cycle(&alias.name, &named)?))).collect();
        let in_cycle = |alias: &&&movement_parser::ast::TypeDeclaration| cycles.iter().any(|(cyclic, _)| cyclic.name == alias.name);
        let written: HashMap<&str, &str> = aliases.iter().filter(|alias| !in_cycle(alias)).filter_map(|alias| Some((alias.name.as_str(), alias.type_.as_ref()?.plain_name()?))).collect();
        let too_long: Vec<_> = aliases.iter().filter(|alias| written.contains_key(alias.name.as_str()) && follow_aliases(alias.name.as_str(), |at| written.get(at).copied()).is_err()).copied().collect();
        // An alias in a cycle names nothing, so one that names it ends there.
        for alias in aliases.iter().filter(|alias| !in_cycle(alias) && !too_long.iter().any(|long| long.name == alias.name)) {
            if let (Some(written), Some(id)) = (&alias.type_, self.scopes.scope(scope).symbols.get(&alias.name).copied()) {
                self.aliases.insert(id, (written.clone(), scope));
            }
        }
        (cycles, too_long)
    }

    /// `type Dl = <Deal>`, where `Deal` is a declared node: the alias is the
    /// node itself, so every place that takes the node's name (`graph<Dl>`,
    /// `extract(…, Dl)`, `extends Dl`, a listen's landing) takes it too.
    pub fn bind_node_aliases(&mut self, aliases: &[&movement_parser::ast::TypeDeclaration], scope: ScopeId) {
        let named: Vec<_> = aliases
            .iter()
            .filter_map(|alias| {
                let first = self.scopes.scope(scope).symbols.get(&alias.name).copied()?;
                // An alias in a cycle has no entry, and one past the bound is refused where it is declared (`type_aliases`).
                let end = follow_aliases(first, |at| {
                    let (written, declared_in) = self.aliases.get(at)?;
                    match self.scopes.resolve(*declared_in, written.plain_name()?) {
                        Resolution::Found(next) => Some(next),
                        _ => None,
                    }
                })
                .ok()?;
                match self.scopes.symbol(end).kind {
                    SymbolKind::Shape => Some((alias.name.clone(), end)),
                    SymbolKind::Adapter | SymbolKind::Credential | SymbolKind::Plugin | SymbolKind::FileImport | SymbolKind::Binding | SymbolKind::Instance | SymbolKind::Param | SymbolKind::Movement | SymbolKind::Alias | SymbolKind::Type => None,
                }
            })
            .collect();
        for (alias, shape) in named {
            self.scopes.scope_mut(scope).symbols.insert(alias, shape);
        }
    }

    /// `| null` over a name, and a record's key typed by a name, where the
    /// name is an alias: refused as its type written in place is. An alias
    /// is used exactly where its type is, so the one that may not be absent
    /// (a list, a closure), or already may be, takes no `| null`, and the
    /// one that may be absent is no key (a key that may be left out is `a?:`).
    pub(crate) fn report_absent_over_aliases(&mut self, type_: &ParamTypeRef, scope: ScopeId) {
        match type_ {
            ParamTypeRef::Name(reference) if reference.nullable == Some(true) && reference.position.is_none() && reference.hops_raw.is_none() => {
                self.report_null_after_alias(&reference.graph, reference.span, scope);
            }
            ParamTypeRef::Name(_) | ParamTypeRef::Union(_) => {}
            ParamTypeRef::Value(value) => self.report_absent_in_value(value, scope),
        }
    }

    fn report_absent_in_value(&mut self, value: &ValueType, scope: ScopeId) {
        match value {
            // A union's member that may be absent is refused as a union parameter's is (`alias_member_refusal`).
            // A closure type's parameters and return are each a written type, reported on their own.
            ValueType::Name { .. } | ValueType::Choices { .. } | ValueType::RecordOf { .. } | ValueType::Closure { .. } => {}
            ValueType::List { of, .. } | ValueType::Branded { of, .. } => self.report_absent_in_value(of, scope),
            ValueType::Nullable { of, .. } => {
                if let ValueType::Name { name, span } = of.as_ref() {
                    self.report_null_after_alias(name, *span, scope);
                }
                self.report_absent_in_value(of, scope);
            }
            ValueType::Record { keys, .. } => {
                for key in keys {
                    if let ValueType::Name { name, .. } = &key.type_
                        && let Some(named) = self.absent_alias(name, scope)
                    {
                        let message = format!("'{name}' names {named}, which may be absent, and a key that may be left out is written '{}?: …', not '| null' — in a record type", key.name);
                        self.report(crate::codes::UNKNOWN_TYPE_NAME, message, key.span);
                    }
                    self.report_absent_in_value(&key.type_, scope);
                }
            }
        }
    }

    /// What the alias `name` names, spelled, when it may be absent.
    fn absent_alias(&self, name: &str, scope: ScopeId) -> Option<String> {
        let plane = self.declared_plane_in(name, scope)?;
        match (plane.field.as_ref(), plane.pos.as_deref()) {
            (Some(ty @ Ty::MaybeAbsent(_)), _) => Some(spell_type(ty)),
            (_, Some(Position::MaybeEmpty(of))) => Some(format!("{} | null", describe_position(of))),
            _ => None,
        }
    }

    fn report_null_after_alias(&mut self, name: &str, span: movement_parser::ast::Span, scope: ScopeId) {
        let Some(plane) = self.declared_plane_in(name, scope) else { return };
        let (code, message) = match plane.field.as_ref() {
            Some(ty @ Ty::List { of, .. }) => (
                crate::codes::LIST_NEVER_ABSENT,
                format!(
                    "'{name}' names {}, and a list is never absent: an empty list is the absent list (MOV_LIST_NEVER_ABSENT) — drop '| null' and write '{name}' alone. A list whose members may be absent is '<({} | null)[]>'",
                    spell_type(ty),
                    spell_type(strip_absent(of))
                ),
            ),
            Some(ty @ Ty::Record(Some(position))) if matches!(**position, Position::Closure(_)) => (
                crate::codes::UNKNOWN_TYPE_NAME,
                format!("'{name}' names {}, and a closure type cannot say it may be absent. A closure that may answer an absent value says so in its return: '<() => <text | null>>'", spell_type(ty)),
            ),
            _ => match self.absent_alias(name, scope) {
                Some(named) => (crate::codes::UNKNOWN_TYPE_NAME, format!("'{name}' names {named}, which may be absent already, and a type takes one '| null' and nothing more — write '{name}' alone")),
                None => return,
            },
        };
        self.report(code, message, span);
    }

    /// A parameter: the plane its declared type puts it on.
    pub fn type_param(&mut self, body: ScopeId, param: &MovementParam, declared_in: ScopeId, of: &ParamOf) {
        let Some(type_) = &param.type_ else { return };
        let plane = self.declared_param_plane(of, param, type_, declared_in);
        self.set_types(body, &param.name, SymbolTypes { pos: plane.pos.map(|p| *p), field: plane.field, ..SymbolTypes::default() });
    }

    /// `asParameter` on a parameter's plane: a record parameter, and every
    /// record a value parameter holds, carries its function's cell for it,
    /// shared by every walk of the body.
    pub fn parameter_plane(&self, of: &ParamOf, param: &str, plane: PlaneType) -> PlaneType {
        let Some(owner) = of.owner else { return plane };
        let mut needs = self.param_needs.borrow_mut();
        let cells = needs.entry(owner).or_default();
        let place = crate::types::position::ParamPlace { function: &of.function, param: param.to_string() };
        PlaneType {
            pos: plane.pos.map(|pos| Box::new(crate::types::position::as_parameter(*pos, cells, &of.function, param))),
            field: plane.field.map(|field| crate::types::position::with_parameter_cells(field, cells, &place)),
        }
    }

    /// `planeTypeOf`: a written type, on whichever plane it lives.
    pub fn plane_type_of(&self, type_: &ParamTypeRef, scope: ScopeId) -> PlaneType {
        let planes = self.present_plane_type_of(type_, scope);
        // `<number | null>`: the value may be absent. The one place a declared
        // type's flag is read; past here it is the checker's own absence.
        let nullable = match type_ {
            ParamTypeRef::Name(reference) => reference.nullable,
            ParamTypeRef::Union(union) => union.nullable,
            ParamTypeRef::Value(_) => None,
        };
        match nullable {
            Some(true) => planes.or_absent(),
            _ => planes,
        }
    }

    /// What a declared parameter's value is, within its function and to a
    /// caller: its written type, absent too when a call may leave it out.
    pub fn declared_param_plane(&self, of: &ParamOf, param: &MovementParam, type_: &ParamTypeRef, scope: ScopeId) -> PlaneType {
        let written = self.plane_type_of(type_, scope);
        self.parameter_plane(of, &param.name, if param.optional { written.or_absent() } else { written })
    }

    fn present_plane_type_of(&self, type_: &ParamTypeRef, scope: ScopeId) -> PlaneType {
        match type_ {
            ParamTypeRef::Value(value) => PlaneType { field: self.value_member_type(value, scope), pos: None },
            ParamTypeRef::Name(reference) if reference.field.is_some() => PlaneType { field: borrowed_spelling(reference).and_then(|written| self.annotation_type(&written, scope)), pos: None },
            ParamTypeRef::Name(reference) => {
                if reference.hops_raw.is_none() && reference.position.is_none() {
                    if let Some(scalar) = Ty::from_scalar_name(&reference.graph) {
                        return PlaneType { field: Some(scalar), pos: None };
                    }
                    if let Some(declared) = self.declared_plane_in(&reference.graph, scope) {
                        return declared;
                    }
                }
                PlaneType { pos: self.position_from_type_ref(reference, scope, true).map(Box::new), field: None }
            }
            // One of several records, joined by the union rule: `A | A` is
            // `A`. A member naming no record leaves the whole unknown, and
            // is refused where it is written (`check_union_type`,
            // `report_param_position`).
            ParamTypeRef::Union(union) => {
                let member_position = |member: &TypeRef| match self.declared_plane_in(&member.graph, scope).filter(|_| member.hops_raw.is_none() && member.position.is_none()) {
                    Some(plane) => plane.pos.map(|pos| *pos).filter(|pos| !matches!(pos, Position::MaybeEmpty(_))),
                    None => self.position_from_type_ref(member, scope, false),
                };
                let members: Option<Vec<Position>> = union.members.iter().map(member_position).collect();
                let joined = members.and_then(|members| crate::types::unions::join_positions(&members.iter().collect::<Vec<_>>()));
                PlaneType { pos: joined.map(|joined| Box::new(joined.position)), field: None }
            }
        }
    }

    /// `declaredTypeIn`: the value type a `type` declaration names.
    pub fn declared_type_in(&self, name: &str, scope: ScopeId) -> Option<Ty> {
        self.declared_plane_in(name, scope)?.field
    }

    /// The type a `type` declaration names, on either plane: an alias may
    /// name a record.
    pub(crate) fn declared_plane_in(&self, name: &str, scope: ScopeId) -> Option<PlaneType> {
        match self.scopes.resolve(scope, name) {
            Resolution::Found(id) if self.scopes.symbol(id).kind == SymbolKind::Type => match self.aliases.get(&id) {
                Some((written, declared_in)) => Some(self.plane_type_of(written, *declared_in)),
                None => Some(PlaneType { field: self.scopes.symbol(id).types.field.clone(), pos: None }),
            },
            _ => None,
        }
    }

    /// What `x IS <T>` tests: an alias read as its type written in place
    /// there (`IsType::of_alias`). Err with the refusal where IS takes no
    /// such type in place: a value type, a union, `| null`.
    /// `Ok(None)`: a name that stands for no one type, refused where the test is checked.
    pub(crate) fn is_type_in_place(&self, type_: &IsType, scope: ScopeId) -> Result<Option<IsType>, String> {
        self.is_type_written_in_place(type_, scope).map(|written| self.is_type_by_key(written, scope))
    }

    /// Whether `name` is an alias that comes, alias by alias, to an address
    /// refused where it is written: it names no type, as TypeScript's alias
    /// of an error names none, so nothing more is said of its use.
    pub(crate) fn names_refused_alias(&self, name: &str, scope: ScopeId) -> bool {
        let mut seen = HashSet::new();
        let (mut name, mut scope) = (name.to_string(), scope);
        loop {
            let Resolution::Found(id) = self.scopes.resolve(scope, &name) else { return false };
            if self.scopes.symbol(id).kind != SymbolKind::Type || !seen.insert(id) {
                return false;
            }
            let Some((ParamTypeRef::Name(next), declared_in)) = self.aliases.get(&id) else { return false };
            if next.hops_raw.is_some() {
                return self.kept_address(next, *declared_in, true).refused;
            }
            if next.position.is_some() {
                return false;
            }
            (name, scope) = (next.graph.clone(), *declared_in);
        }
    }

    /// `is_type_in_place` with its type name as written, for the one check
    /// that reads the name (`check_is_test`): a key read again as a name
    /// could stand for another type.
    pub(crate) fn is_type_written_in_place(&self, type_: &IsType, scope: ScopeId) -> Result<IsType, String> {
        let alias = |tested: &IsType| match self.scopes.resolve(scope, &tested.graph) {
            Resolution::Found(id) if tested.position.is_none() && tested.hops_raw.is_none() && self.scopes.symbol(id).kind == SymbolKind::Type => Some(id),
            _ => None,
        };
        // An alias in a cycle names nothing (`type_aliases`), so this ends.
        let tested = follow_aliases(type_.clone(), |tested| {
            let id = alias(tested)?;
            self.aliases.get(&id).and_then(|(written, _)| IsType::of_alias(written)).filter(|next| Ty::from_scalar_name(&next.graph).is_none())
        })
        .map_err(|_| movement_parser::ast::AliasChainTooLong::message(&type_.graph))?;
        if alias(&tested).is_none() {
            return Ok(tested);
        }
        let plane = self.declared_plane_in(&tested.graph, scope).unwrap_or_default();
        let named = plane.field.as_ref().map(spell_type).or_else(|| plane.pos.as_deref().map(describe_position)).unwrap_or_else(|| "nothing".into());
        Err(format!(
            "'{}' names {named}, and IS tests what record a value is: a connection's ('<crm>'), one of its record types ('<crm-[:Company]->>') or a declared node ('<Deal>') — compare a value instead ('x == \"Seed\"')",
            tested.graph
        ))
    }

    /// An `IS` test's one plain hop names a record type by the name it shows;
    /// every later rule compares keys. A name that stands for no one type
    /// tests nothing: the test's own check refuses it, and the text, left as
    /// written, could be read as a key.
    pub(crate) fn is_type_by_key(&self, tested: IsType, scope: ScopeId) -> Option<IsType> {
        let (Some(name), None) = (&tested.position, &tested.hops_raw) else { return Some(tested) };
        let Resolution::Found(id) = self.scopes.resolve(scope, &tested.graph) else { return Some(tested) };
        let Some(Position::Meta { instance }) = &self.scopes.symbol(id).types.pos else { return Some(tested) };
        let key = crate::types::position::type_name_in(&instance.schema, name).key()?;
        Some(IsType { position: Some(key), ..tested })
    }

    /// `positionFromTypeRef`: `<crm.Company>` is a position (or a union) of
    /// the instance `crm`, `<crm>` the instance itself, and `<crm-[:E]->>`
    /// what its address lands on, as it was typed once (`kept_address`).
    /// `bracketed` is as `report_param_position`'s.
    pub fn position_from_type_ref(&self, reference: &TypeRef, scope: ScopeId, bracketed: bool) -> Option<Position> {
        let Resolution::Found(id) = self.scopes.resolve(scope, &reference.graph) else { return None };
        // A declaration IS its root node, so `<Doc>` starts there; a hop off
        // the name is the retired meta-node form (refused where it is written).
        if self.scopes.symbol(id).kind == crate::scope::SymbolKind::Shape {
            return if reference.hops_raw.is_none() { self.declared_root(id) } else { None };
        }
        if reference.hops_raw.is_some() {
            return self.kept_address(reference, scope, bracketed).landed;
        }
        let Some(Position::Meta { instance }) = &self.scopes.symbol(id).types.pos else { return None };
        match &reference.position {
            None => Some(Position::Meta { instance: instance.clone() }),
            Some(name) => crate::types::position::position_named(instance, name),
        }
    }

    /// The record the hops of `walk` land on, from the record or the
    /// connection its name holds, typed by the same walk a function's body
    /// takes from the same name (`walk_steps`, in its address mode), so the
    /// two can never disagree; what the walk says, and the host calls it
    /// found.
    pub(crate) fn walked_type(&self, walk: &WrittenWalk<'_>, scope: ScopeId) -> Walked {
        let Some(steps) = walk.steps() else { return Walked::default() };
        self.walked_type_by(walk, &steps, scope)
    }

    /// `walked_type` of `steps`, which a caller may have changed from the
    /// walk's own.
    pub(crate) fn walked_type_by(&self, walk: &WrittenWalk<'_>, steps: &[TraversalStep], scope: ScopeId) -> Walked {
        let env = self.typing_env(scope);
        let mut typing = Typing::new(&env, walk.span);
        let Some(start) = typing.walk_start(walk.graph) else { return Walked::default() };
        typing.address = true;
        let landed = typing.walk_steps(Some(start), steps, false);
        Walked { landed, diagnostics: std::mem::take(&mut typing.diagnostics), calls: std::mem::take(&mut typing.plugin_calls) }
    }

    /// Where `walk` lands when its hop at `detour.at` lands on
    /// `detour.member` rather than where the hop leads: the hops up to it are
    /// walked as `detour.steps` writes them, binding the names a later WHERE
    /// reads, and the rest from the member. A reading of the catalog's
    /// structure: what it says is dropped, it keeps nothing, and it finds no
    /// host call, since a type's WHERE is refused one before it is walked.
    pub(crate) fn walked_by_detour(&self, walk: &WrittenWalk<'_>, detour: Detour<'_>, scope: ScopeId) -> Option<Position> {
        let env = self.typing_env(scope);
        let mut typing = Typing::new(&env, walk.span);
        let start = typing.walk_start(walk.graph)?;
        typing.address = true;
        let (before, after) = detour.steps.split_at(detour.at + 1);
        typing.walk_steps(Some(start), before, false)?;
        typing.walk_steps(Some(detour.member), after, false)
    }

    /// Whether the walk `reference` writes starts anywhere: off the
    /// connection or the records its name holds, as a body's walk off it
    /// starts.
    pub(crate) fn walks_off(&self, reference: &TypeRef, scope: ScopeId) -> bool {
        let env = self.typing_env(scope);
        Typing::new(&env, reference.span).walk_start(&reference.graph).is_some()
    }

    /// The record a name names where a value type is written: a `type` alias
    /// of a record or a union of records, or a declared node. An alias that
    /// may be absent gives a maybe-empty position.
    pub(crate) fn record_named(&self, name: &str, scope: ScopeId) -> Option<Position> {
        match self.scopes.resolve(scope, name) {
            Resolution::Found(id) if self.scopes.symbol(id).kind == SymbolKind::Shape => self.declared_root(id),
            Resolution::Found(id) if self.scopes.symbol(id).kind == SymbolKind::Type => self.declared_plane_in(name, scope)?.pos.map(|pos| *pos),
            _ => None,
        }
    }

    /// `valueMemberType`: a written value type (`<list of text>`,
    /// `<{ a: text, b?: number }>`, `<(c: <Company>) => <text>>`).
    pub fn value_member_type(&self, value: &ValueType, scope: ScopeId) -> Option<Ty> {
        match value {
            ValueType::Name { name, .. } => Ty::from_scalar_name(name)
                .or_else(|| self.declared_type_in(name, scope))
                .or_else(|| self.record_named(name, scope).map(|position| crate::types::field::value_of_record(&position))),
            ValueType::List { of, .. } => self.value_member_type(of, scope).map(Ty::list),
            ValueType::Nullable { of, .. } => self.value_member_type(of, scope).map(maybe_absent),
            ValueType::Choices { options, .. } => Some(Ty::Enum { options: options.clone(), open: None }),
            ValueType::RecordOf { of, .. } => self.plane_type_of(&ParamTypeRef::from(of), scope).pos.map(|position| crate::types::field::value_of_record(&position)),
            ValueType::Branded { of, brands, .. } => self.value_member_type(of, scope).map(|of| crate::types::field::branded(of, brands.iter().cloned())),
            ValueType::Record { keys, .. } => {
                let mut shape = Vec::new();
                for key in keys {
                    let ty = self.value_member_type(&key.type_, scope)?;
                    shape.push((key.name.clone(), if key.optional == Some(true) { maybe_absent(ty) } else { ty }));
                }
                let of = unify_value_types(&shape.iter().map(|(_, t)| Some(strip_absent(t).clone())).collect::<Vec<_>>()).unwrap_or(Ty::Json);
                Some(Ty::Dict { of: Rc::new(of), shape: Some(Rc::new(shape.into_iter().map(|(k, t)| (k, Some(t))).collect())) })
            }
            ValueType::Closure { params, returns, .. } => {
                let mut planes = Vec::new();
                for param in params {
                    let plane = self.plane_type_of(param.type_.as_ref()?, scope);
                    if plane.field.is_none() && plane.pos.is_none() {
                        return None;
                    }
                    planes.push(ClosureParam::of(param, plane));
                }
                let returned = self.plane_type_of(returns, scope);
                if returned.field.is_none() && returned.pos.is_none() {
                    return None;
                }
                let label = format!("a closure <{}>", crate::families::listens::spell_value_type(value));
                let closure = ClosureType::new(label, planes, ReturnShape { returns: true, plane: returned, may_hold: None }, crate::types::position::ClosureOrigin::Typed);
                Some(Ty::record(Some(Position::Closure(closure))))
            }
        }
    }

    /// A closure's signature as its declaration writes it. What its body
    /// returns, where no return type is written, is the closures family's to
    /// infer (`returns` stays untyped).
    pub fn closure_type(&self, closure: &ClosureExpression, scope: ScopeId) -> Option<ClosureType> {
        let of = ParamOf::closure(closure, None);
        let params = closure
            .params
            .iter()
            .map(|param| ClosureParam::of(param, param.type_.as_ref().map(|t| self.declared_param_plane(&of, param, t, scope)).unwrap_or_default()))
            .collect();
        let returns = match &closure.return_type {
            Some(written) => ReturnShape { returns: true, plane: self.plane_type_of(written, scope), may_hold: None },
            None => ReturnShape { returns: true, ..ReturnShape::default() },
        };
        let written_at = crate::types::position::WrittenAt { file: self.current_file().map(std::rc::Rc::from), span: closure.span };
        Some(ClosureType::new("a closure", params, returns, crate::types::position::ClosureOrigin::Written(written_at)))
    }
}

/// `positionTypeOf`: the record a name holds on the arrow plane, or as a value.
/// Where a walk off the name starts: its position, or, for a name bound to
/// what a condition or a function's answer may hold (`x = flag ? only(walk) : null`),
/// the record it may hold, absent until proved present.
pub(crate) fn symbol_walk_position(types: &SymbolTypes) -> Option<Position> {
    held_record_of(types.pos.as_ref(), types.field.as_ref()).or_else(|| types.may_hold.as_ref().and_then(crate::types::infer::absent_record_position).map(|p| Position::MaybeEmpty(Box::new(p))))
}

/// The record a value holds, and whether it may be absent: its record plane
/// position where it has one, else the record its type holds
/// (`held_record`). The one reading a typed variable, a return and an
/// argument hold a value to, so a name and the same expression written
/// inline meet a destination alike.
pub(crate) fn held_record_of(pos: Option<&Position>, field: Option<&Ty>) -> Option<Position> {
    pos.cloned().or_else(|| field.and_then(crate::types::field::held_record))
}

/// The value a name or a `return` hands over, on whichever plane it is:
/// its value type, else its record as a value (`value_of_record`).
pub(crate) fn value_of_plane(pos: Option<&Position>, field: Option<&Ty>) -> Option<Ty> {
    field.cloned().or_else(|| pos.map(crate::types::field::value_of_record))
}

/// `planeOfReturn` for a traversal-headed block: what each walk of the body
/// returned, collected — a list of values, or the returned record (records
/// are many already, so the plurality lives on the name, with its order).
fn collected_types(returned: &ReturnShape, ordering: crate::types::field::CollectionOrder) -> SymbolTypes {
    use crate::types::field::list_of;
    let may_hold = returned.may_hold.clone().map(|held| list_of(held, ordering));
    if let Some(field) = &returned.plane.field {
        return SymbolTypes { field: Some(list_of(field.clone(), ordering)), may_hold, ..SymbolTypes::default() };
    }
    if let Some(pos) = &returned.plane.pos {
        return SymbolTypes { pos: Some((**pos).clone()), plural: Some(ordering), ..SymbolTypes::default() };
    }
    SymbolTypes { may_hold, ..SymbolTypes::default() }
}

/// A walk read for its landings (`m-[:Home]->`).
fn bare_walk(expr: &Expression) -> Option<(Option<&str>, &[movement_parser::lowering::expression::TraversalStep])> {
    let Expression::Traverse { alias_root, steps, expression: terminal, .. } = expr else { return None };
    (!steps.is_empty() && crate::types::narrowing::is_position_terminal(terminal)).then_some((alias_root.as_deref(), steps.as_slice()))
}

/// `aggregatedBarePath`: `FIRST`/`LAST`/`ONLY` over a walk read for its landings.
fn aggregated_bare_path(expr: &Expression) -> Option<(Option<&str>, &[movement_parser::lowering::expression::TraversalStep])> {
    use movement_parser::lowering::expression::AggregationFunction as F;
    let Expression::Aggregate { fn_: F::First | F::Last | F::Only, expression, .. } = expr else { return None };
    let Expression::Traverse { alias_root, steps, expression: terminal, .. } = &**expression else { return None };
    if steps.is_empty() || !crate::types::narrowing::is_position_terminal(terminal) {
        return None;
    }
    Some((alias_root.as_deref(), steps.as_slice()))
}



/// Whose parameter a cell is (`FieldsNeed`'s owner): a declared function, or a
/// closure by where it is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NeedOwner {
    Function(crate::scope::SymbolId),
    Closure([usize; 4]),
}

/// A type written as a walk: the name it starts from, its hops as written,
/// and where it is written.
/// What a written walk lands on, what it says, and the host calls it
/// found: the caller judges them or knows why none can stand.
#[derive(Default)]
pub(crate) struct Walked {
    pub landed: Option<Position>,
    pub diagnostics: Vec<crate::Diagnostic>,
    pub calls: crate::families::plugin_calls::PendingPluginCalls,
}

/// A written walk's steps with the hop at `at` landing on `member`.
pub(crate) struct Detour<'s> {
    pub steps: &'s [TraversalStep],
    pub at: usize,
    pub member: Position,
}

pub(crate) struct WrittenWalk<'a> {
    pub graph: &'a str,
    pub hops: &'a str,
    pub span: movement_parser::ast::Span,
}

impl<'a> WrittenWalk<'a> {
    pub fn of(reference: &'a TypeRef) -> WrittenWalk<'a> {
        WrittenWalk { graph: &reference.graph, hops: reference.hops_raw.as_deref().unwrap_or(""), span: reference.span }
    }

    /// The hops as a body's walk from the same name lowers them.
    pub fn steps(&self) -> Option<Vec<TraversalStep>> {
        let probe = format!("{}{}.`__movement_head_probe__`", crate::families::names::spell_name(self.graph), self.hops);
        match crate::slots::expression_of_text(&probe) {
            Ok(Expression::Traverse { steps, .. }) => Some(steps),
            _ => None,
        }
    }
}

/// The function a parameter belongs to, for its need cell.
pub struct ParamOf {
    /// `None` where the function has no symbol to file under.
    pub owner: Option<NeedOwner>,
    /// How a diagnostic names the function.
    pub function: String,
}

impl ParamOf {
    pub fn closure(closure: &ClosureExpression, self_name: Option<&str>) -> ParamOf {
        let span = closure.span;
        ParamOf {
            owner: Some(NeedOwner::Closure([span.start.line, span.start.col, span.end.line, span.end.col])),
            function: self_name.unwrap_or("the closure").to_string(),
        }
    }
}

/// The remedies for a value that may be absent where a declared type cannot
/// be: fill it, or declare the type as one that may be absent, in the
/// author's own spelling (`<number | null>`). A form that cannot say so (a
/// list, a record written out in full, a closure type, a brand, a union of
/// records) is offered only the fill.
pub(crate) fn absence_remedy(written: Option<&ParamTypeRef>) -> String {
    match written.and_then(spell_may_be_absent) {
        Some(spelled) => format!("fill it first ('x ?? …') or declare the type as one that may be absent: {spelled}"),
        None => "fill it first ('x ?? …')".to_string(),
    }
}

/// `<number | null>`: the declared type as one that may be absent, where its
/// form can say so.
pub(crate) fn spell_may_be_absent(written: &ParamTypeRef) -> Option<String> {
    let ParamTypeRef::Name(reference) = written else { return None };
    let present = ParamTypeRef::Name(TypeRef { nullable: None, ..reference.clone() });
    Some(format!("<{} | null>", crate::families::listens::spell_param_type(&present)))
}

/// The remedies for a value that may be absent given for a record key that
/// is required: fill it, or declare the key as one that may be left out.
pub(crate) fn key_absence_remedy(key: &str) -> String {
    format!("fill it first ('x ?? …') or declare the key as one that may be left out ('{key}?: …')")
}

/// A field's type borrowed by path (`<crm-[:Company]->.Stage>`) as an
/// extraction field's annotation is written to be read: graph, root, field.
pub(crate) fn borrowed_spelling(reference: &movement_parser::ast::TypeRef) -> Option<String> {
    Some(format!("{}.{}.{}", reference.graph, reference.position.as_deref()?, reference.field.as_deref()?))
}

/// The names a written type reads, an alias's among them.
fn names_in_type(written: &ParamTypeRef, names: &mut Vec<String>) {
    match written {
        ParamTypeRef::Name(reference) if reference.hops_raw.is_none() && reference.field.is_none() => names.push(reference.graph.clone()),
        ParamTypeRef::Name(_) | ParamTypeRef::Union(_) => {}
        ParamTypeRef::Value(value) => names_in_value(value, names),
    }
}

fn names_in_value(value: &ValueType, names: &mut Vec<String>) {
    match value {
        ValueType::Name { name, .. } => names.push(name.clone()),
        ValueType::Choices { .. } => {}
        ValueType::RecordOf { of, .. } => names_in_type(&ParamTypeRef::from(of), names),
        ValueType::List { of, .. } | ValueType::Nullable { of, .. } | ValueType::Branded { of, .. } => names_in_value(of, names),
        ValueType::Record { keys, .. } => keys.iter().for_each(|key| names_in_value(&key.type_, names)),
        ValueType::Closure { params, returns, .. } => {
            params.iter().filter_map(|param| param.type_.as_ref()).for_each(|type_| names_in_type(type_, names));
            names_in_type(returns, names);
        }
    }
}

/// Why the alias `name`, of `plane`, cannot be a union's member: its type
/// written in place could not be one either. None for a record type, and
/// for an alias with no type (refused where it is declared).
pub(crate) fn alias_member_refusal(name: &str, plane: &PlaneType) -> Option<String> {
    match (plane.pos.as_deref(), &plane.field) {
        (Some(Position::MaybeEmpty(of)), _) => Some(format!(
            "'{name}' names a record that may be absent ({}), and a union type's members are records — write the record in the union, and '| null' once at its end ('<crm-[:Memo]-> | crm-[:Remark]-> | null>')",
            describe_position(of)
        )),
        (Some(_), _) | (None, None) => None,
        (None, Some(Ty::Enum { .. })) => Some(format!(
            "'{name}' is a value type, and a union type's members are records ('<crm-[:Memo]-> | crm-[:Remark]->>') — a closed set of values is declared as its own type (`type Stage = <\"A\" | \"B\">`)"
        )),
        (None, Some(value)) => Some(format!("'{name}' names {}, a value, and a union type's members are records ('<crm-[:Memo]-> | crm-[:Remark]->>')", spell_type(value))),
    }
}

/// The aliases `name` passes through back to itself (`A`, `B`, `A`), when it does.
fn alias_cycle(name: &str, named: &HashMap<&str, Vec<String>>) -> Option<Vec<String>> {
    fn walk(at: &str, to: &str, path: &mut Vec<String>, seen: &mut HashSet<String>, named: &HashMap<&str, Vec<String>>) -> bool {
        for next in named.get(at).into_iter().flatten() {
            path.push(next.clone());
            if next == to || (seen.insert(next.clone()) && walk(next, to, path, seen, named)) {
                return true;
            }
            path.pop();
        }
        false
    }
    let mut path = vec![name.to_string()];
    walk(name, name, &mut path, &mut HashSet::new(), named).then_some(path)
}
