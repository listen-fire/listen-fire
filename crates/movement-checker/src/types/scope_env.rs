//! The scope chain as the typing's environment: each symbol carries the type
//! its binding was given (`Symbol::types`), and a name resolves as the
//! names family resolves it.

use crate::scope::{Resolution, ScopeId, Scopes};

use movement_parser::lowering::expression::StaticValue;

use super::field::{CollectionOrder, Ty, collection_element_of, strip_absent};
use super::infer::TypeEnv;
use super::narrowing::{EntryRead, PresenceProof};
use super::position::Position;

/// What a binding is typed as, on whichever plane (`ScopeSymbol`'s
/// `posType`, `fieldType`, `mayHold`, `pluralOrder`).
#[derive(Debug, Clone, Default)]
pub struct SymbolTypes {
    pub pos: Option<Position>,
    pub field: Option<Ty>,
    pub may_hold: Option<Ty>,
    /// A name bound to a block over a walk: its records, in this order.
    pub plural: Option<CollectionOrder>,
    /// Holds a record nobody can name.
    pub is_record: bool,
    /// A guard in scope proved the value itself not blank (`nonBlank.value`).
    pub non_blank: bool,
    /// …or these fields read off it (`nonBlank.fields`).
    pub non_blank_fields: std::collections::BTreeSet<String>,
    /// A name bound to a list of functions written down: what each returns,
    /// in order (`ScopeSymbol.armReturns`).
    pub arm_returns: Option<Vec<super::position::ReturnShape>>,
    /// A name bound to a `MAP` whose function hands back functions: what
    /// each of those returns (`ScopeSymbol.armsEachReturn`).
    pub arms_each_return: Option<super::position::ReturnShape>,
    /// A name bound to a value with no type because its own typing reported
    /// an error (the removed `ai(…)`, a key a dict lacks): that fault is
    /// said where the value is written, never again where the name is read.
    pub refused: bool,
}

impl SymbolTypes {
    /// It holds a record the checker can name or a value of a known type:
    /// what a later use of the name is judged by. A record nobody can name,
    /// or a list of them, gives nothing to judge by.
    pub fn has_type(&self) -> bool {
        let named = |ty: &Ty| !matches!(strip_absent(ty), Ty::Record(None));
        self.pos.is_some() || self.field.as_ref().is_some_and(|ty| named(ty) && collection_element_of(ty).is_none_or(|member| named(&member)))
    }
}

pub struct ScopeEnv<'s> {
    pub scopes: &'s Scopes,
    pub scope: ScopeId,
    pub zones: &'s dyn crate::host::ZoneLookup,
    pub nodes: &'s crate::families::nodes::NodeState,
    pub upgrading_from: Option<&'s str>,
    /// Each function declared with a name read as a value
    /// (`functionAsValue`), typed before the typing that reads it.
    pub function_values: &'s std::collections::HashMap<crate::scope::SymbolId, super::position::ClosureType>,
    /// The functions the check takes a call of in a walk's WHERE or ORDER
    /// BY (crate::families::calls `PerRecordCalls`), typed among
    /// `function_values`.
    pub called_per_record: &'s [crate::scope::SymbolId],
    /// Each index read hoisted out of an expression, by the name it is bound
    /// to: its structure, and its text as written.
    pub entry_reads: &'s std::collections::HashMap<String, (EntryRead, String)>,
    /// The catalog the plugins a name may be bound to are read from; `None`
    /// for a typing outside a check, which then knows no plugin.
    pub catalog: Option<&'s movement_parser::catalog::types::CatalogSnapshot>,
}

impl ScopeEnv<'_> {
    fn types(&self, name: &str) -> Option<&SymbolTypes> {
        match self.scopes.resolve(self.scope, name) {
            Resolution::Found(id) => Some(&self.scopes.symbol(id).types),
            _ => None,
        }
    }

    /// The symbol a lowered call names. The lowering folds a call's name to
    /// lower case, so a function written `scoreOf` is called `scoreof` here:
    /// the name as written first, else the function it folds from.
    fn called(&self, name: &str) -> Option<crate::scope::SymbolId> {
        match self.scopes.resolve(self.scope, name) {
            Resolution::Found(id) => Some(id),
            _ => self.scopes.resolve_function(self.scope, name),
        }
    }

    /// `root[index]` by its structure, `root` resolved here.
    pub fn entry_read(&self, root: &str, index: &StaticValue) -> Option<EntryRead> {
        let Resolution::Found(id) = self.scopes.resolve(self.scope, root) else { return None };
        let symbol = self.scopes.symbol(id);
        Some(EntryRead { name: symbol.name.clone(), declared: symbol.span, index: index.clone() })
    }

    /// The entry a proof is about, written (`l[1] != null`, `d.a != null`,
    /// the member `d["a"]`) or hoisted, and the proof restated about it.
    pub fn entry_of(&self, proof: &PresenceProof) -> Option<(EntryRead, PresenceProof)> {
        match proof {
            PresenceProof::Entry { root, index } => Some((self.entry_read(root, index)?, proof.clone())),
            PresenceProof::Field { root, path } if path.len() == 1 && !self.entry_reads.contains_key(root) => {
                let index = StaticValue::String(path[0].clone());
                Some((self.entry_read(root, &index)?, PresenceProof::Entry { root: root.clone(), index }))
            }
            other => self.entry_reads.get(other.root()).map(|(entry, _)| (entry.clone(), other.clone())),
        }
    }
}

impl TypeEnv for ScopeEnv<'_> {
    fn is_declared_graph(&self, instance: &super::position::InstanceRef) -> bool {
        instance.declared.is_some_and(|symbol| self.nodes.is_local(symbol))
    }

    fn upgrading_from(&self) -> Option<&str> {
        self.upgrading_from
    }

    fn is_zone(&self, zone: &str) -> Option<bool> {
        Some(self.zones.is_zone(zone))
    }

    fn resolve_root(&self, name: &str) -> Option<Position> {
        let Resolution::Found(id) = self.scopes.resolve(self.scope, name) else { return None };
        self.scopes
            .symbol(id)
            .types
            .pos
            .clone()
            .or_else(|| self.function_values.get(&id).cloned().map(Position::Closure))
            .or_else(|| self.nodes.walk_root(id))
    }

    fn resolve_scalar(&self, name: &str) -> Option<Ty> {
        self.types(name)?.field.clone()
    }

    fn plugin(&self, name: &str) -> Option<movement_parser::catalog::types::PluginSpec> {
        let symbol = self.scopes.symbol(self.called(name)?);
        if symbol.kind != crate::scope::SymbolKind::Plugin {
            return None;
        }
        self.catalog?.plugin(symbol.imported_name.as_deref().unwrap_or(&symbol.name)).cloned()
    }

    fn declares_function(&self, name: &str) -> bool {
        self.called(name).is_some_and(|id| self.scopes.symbol(id).kind == crate::scope::SymbolKind::Movement)
    }

    fn declared_function(&self, name: &str) -> Option<super::position::ClosureType> {
        let id = self.called(name)?;
        self.called_per_record.contains(&id).then(|| self.function_values.get(&id).cloned()).flatten()
    }

    fn undescribed_event(&self, name: &str) -> Option<crate::families::walks::UndescribedEvent> {
        let Resolution::Found(id) = self.scopes.resolve(self.scope, name) else { return None };
        self.scopes.symbol(id).undescribed_event.clone()
    }

    fn resolve_may_hold(&self, name: &str) -> Option<Ty> {
        self.types(name)?.may_hold.clone()
    }

    /// A test narrows a name by binding it again where the narrowing holds
    /// (an arm's scope, or the rest of the block after an arm that leaves),
    /// and a name is never bound twice otherwise, so its first binding in
    /// the outermost scope that binds it is the name as declared.
    fn resolve_unnarrowed_root(&self, name: &str) -> Option<Position> {
        let first = |scope: ScopeId| self.scopes.scope(scope).declared.iter().copied().find(|id| self.scopes.symbol(*id).name == name);
        let id = self.scopes.chain(self.scope).filter_map(first).last()?;
        let types = &self.scopes.symbol(id).types;
        types.pos.clone().or_else(|| match types.field.as_ref().map(super::field::strip_absent) {
            Some(Ty::Record(Some(position))) => Some((**position).clone()),
            _ => None,
        })
    }

    fn name_in_scope(&self, name: &str) -> bool {
        matches!(self.scopes.resolve(self.scope, name), Resolution::Found(_))
    }

    fn is_refused_name(&self, name: &str) -> bool {
        self.types(name).is_some_and(|t| t.refused)
    }

    fn value_names_in_scope(&self) -> Vec<String> {
        self.scopes.value_names(self.scope)
    }

    fn is_record_name(&self, name: &str) -> bool {
        self.types(name).is_some_and(|t| t.is_record)
    }

    fn plural_order_of(&self, name: &str) -> Option<CollectionOrder> {
        self.types(name)?.plural
    }


    fn same_entry(&self, proof: &PresenceProof) -> Vec<PresenceProof> {
        let Some((entry, proof)) = self.entry_of(proof) else { return Vec::new() };
        self.entry_reads.iter().filter(|(name, (read, _))| *read == entry && name.as_str() != proof.root()).map(|(name, _)| proof.about(name)).collect()
    }

    fn entry_read_text(&self, name: &str) -> Option<String> {
        self.entry_reads.get(name).map(|(_, written)| written.clone())
    }

    fn binding_of(&self, name: &str) -> Option<crate::scope::SymbolId> {
        match self.scopes.resolve(self.scope, name) {
            Resolution::Found(id) => Some(id),
            _ => None,
        }
    }
}
