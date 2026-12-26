//! The edge-only statements: `link`, `unlink` and `delete` (check.ts
//! `checkLink`, `checkBareLinkEdge`, `checkDeleteDeclared`).

use movement_parser::ast::{LinkExpression, LinkTarget, Span};

use movement_parser::catalog::types::EdgeSchema;

use super::{EdgeNamed, EdgeUse, RecordOf, edges_declared_by, record_of};
use crate::checker::Checker;
use crate::codes;
use crate::families::names::spell_name;
use crate::scope::{Resolution, ScopeId, SymbolKind};
use crate::types::field::{Ty, spell_type, strip_absent, union_members};
use crate::types::position::{InstanceRef, Position, describe_position, display_name_of, instance_of_ref, is_of, same_instance};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum LinkVerb {
    Link,
    Unlink,
}

impl LinkVerb {
    pub(crate) fn word(self) -> &'static str {
        match self {
            LinkVerb::Link => "link",
            LinkVerb::Unlink => "unlink",
        }
    }

    /// The statement as a message names one: "a link", "an unlink".
    pub(crate) fn one(self) -> &'static str {
        match self {
            LinkVerb::Link => "a link",
            LinkVerb::Unlink => "an unlink",
        }
    }
}

/// `verb from -[:edge]-> to`, as written at `span`; `to` is absent where a
/// retired body finds it.
#[derive(Clone, Copy)]
pub struct LinkEnds<'a> {
    pub verb: LinkVerb,
    pub from: &'a str,
    pub edge: &'a str,
    pub to: Option<&'a str>,
    pub span: Span,
}

impl Checker<'_> {
    /// `checkLink` and `checkUnlink`, the ends: each is a record the run
    /// wrote or matched, as the engine joins only those. A name that holds
    /// a record the run read is refused, with what does the job instead.
    pub fn check_link_ends(&mut self, ends: LinkEnds<'_>, scope: ScopeId) {
        if !self.report_read_end(ends, scope) {
            self.check_link_edge(ends, scope);
        }
    }

    /// Whether an end of `ends` holds a record the run read: reported.
    fn report_read_end(&mut self, ends: LinkEnds<'_>, scope: ScopeId) -> bool {
        let LinkEnds { verb, from, edge, to, span } = ends;
        let Some((name, read)) = std::iter::once(from).chain(to).find_map(|name| Some((name, self.read_record(name, scope)?))) else {
            return false;
        };
        let remedy = if name == from && verb == LinkVerb::Link {
            format!(" To make a new record joined to '{from}', write it through the edge: `{}` creates the record and the relationship together.", self.code(&format!("write {from}-[:{edge}]-> {{ … }}")))
        } else {
            String::new()
        };
        self.report(
            codes::LINK_READ_RECORD,
            format!(
                "'{name}' is {read}, a record this run read, and {} joins only records the run itself wrote or matched, so every run would stop here.{remedy}",
                verb.one()
            ),
            span,
        );
        true
    }

    /// What `name` holds when it is a record the run read rather than
    /// wrote: a walk's alias, or what arrived for a listen's function. A
    /// parameter of another function holds what its caller hands it.
    fn read_record(&self, name: &str, scope: ScopeId) -> Option<&'static str> {
        let Resolution::Found(id) = self.scopes.resolve(scope, name) else { return None };
        let symbol = self.scopes.symbol(id);
        if matches!(symbol.types.pos, Some(Position::Local(_))) {
            return None;
        }
        match symbol.kind {
            SymbolKind::Alias => Some("a walk's alias"),
            SymbolKind::Param if symbol.holds_arrival => Some("the record a listen hands this function"),
            _ => None,
        }
    }

    /// `checkLink`, the rules half: a body form is retired.
    pub fn check_link_rules(&mut self, link: &LinkExpression, scope: ScopeId) {
        let from_type = self.symbol_position(&link.from, scope);
        if let Some(Position::Local(local)) = &from_type {
            match &link.to {
                LinkTarget::Match { r#match, .. } => self.report_link_body_retired(link, r#match.span),
                LinkTarget::Handle { name } => self.check_local_link(link, name, local, scope),
            }
            return;
        }
        if let LinkTarget::Match { r#match, implied_identity } = &link.to {
            self.check_match_rules(r#match, scope, *implied_identity);
        }
        let to = match &link.to {
            LinkTarget::Handle { name } => Some(name.as_str()),
            LinkTarget::Match { .. } => None,
        };
        self.check_link_ends(LinkEnds { verb: LinkVerb::Link, from: &link.from, edge: &link.edge, to, span: link.span }, scope);
        if let LinkTarget::Match { r#match, .. } = &link.to {
            self.report_link_body_retired(link, r#match.span);
        }
    }

    fn report_link_body_retired(&mut self, link: &LinkExpression, span: Span) {
        self.report(
            codes::LINK_MATCH_BODY_RETIRED,
            format!(
                "a 'link' no longer finds its record in its own body: find it first and test it — `to = match … {{ … }}` then `{}`",
                self.code(&format!("if to != null {{ link {} -[:{}]-> to }}", link.from, link.edge))
            ),
            span,
        );
    }

    /// `checkBareLinkEdge`: the edge a link or unlink joins along. An edge
    /// its system only creates along cannot join two records that already
    /// exist; otherwise the edge is held to the rule a write through it is
    /// (`edge_it_names`), and the to side to the type it lands on, by the
    /// test the engine stops the run by (`is_of`).
    fn check_link_edge(&mut self, ends: LinkEnds<'_>, scope: ScopeId) {
        let LinkEnds { verb, from, edge, span, .. } = ends;
        let Some(from_type) = self.symbol_position(from, scope) else { return };
        let Some(instance) = instance_of_ref(Some(&from_type)).cloned() else { return };
        if matches!(from_type, Position::MaybeEmpty(_)) {
            return;
        }
        let Some(schema) = edges_declared_by(&from_type) else { return };
        if let Some(declared) = schema.edges.get(edge).filter(|e| e.linkable == Some(false)) {
            return self.report_link_unsupported(ends, declared, &instance, &from_type);
        }
        let named = EdgeNamed { parent: &from_type, schema: &schema, instance: &instance, edge, named: EdgeUse::Along(verb), span };
        let Some(declared) = self.edge_it_names(named) else { return };
        self.check_link_lands(ends, &instance, &declared, scope);
    }

    /// The to side of `ends` is of the type `declared` lands on, when both
    /// ends are records of `instance` whose types are known.
    fn check_link_lands(&mut self, ends: LinkEnds<'_>, instance: &InstanceRef, declared: &EdgeSchema, scope: ScopeId) {
        let LinkEnds { from, edge, to, span, .. } = ends;
        let Some(to) = to else { return };
        if declared.polymorphic == Some(true) {
            return;
        }
        let Some(to_type) = self.symbol_position(to, scope) else { return };
        let key = match &to_type {
            Position::Position(p) if same_instance(&p.instance, instance) => p.position.as_str(),
            Position::Handle(h) if same_instance(&h.instance, instance) => h.position.as_deref().unwrap_or(&h.written_type),
            _ => return,
        };
        if is_of(&instance.schema, &declared.target, key) {
            return;
        }
        self.report(
            codes::LINKED_TYPE_MISMATCH,
            format!(
                "'-[:{edge}]->' off '{from}' lands on {}, but '{to}' is {}",
                spell_name(&display_name_of(instance, &declared.target)),
                describe_position(&to_type)
            ),
            span,
        );
    }

    /// An edge `declared` not linkable: the write that makes it is advised
    /// only where the edge is declared writable.
    fn report_link_unsupported(&mut self, ends: LinkEnds<'_>, declared: &EdgeSchema, instance: &InstanceRef, from_type: &Position) {
        let LinkEnds { verb, from, edge, span, .. } = ends;
        let verb = verb.word();
        let message = if declared.writable == Some(true) {
            format!(
                "'{}' makes '-[:{edge}]->' on {} by WRITING along it — 'write {from}-[:{edge}]-> {{ … }}' creates the record and the relationship together — so there is nothing to {verb} two records that already exist with",
                instance.name,
                describe_position(from_type)
            )
        } else {
            format!(
                "'{}' declares '-[:{edge}]->' on {} neither linkable nor writable, so it cannot be changed from a program: no {verb} joins two records along it, and no write creates one along it",
                instance.name,
                describe_position(from_type)
            )
        };
        self.report(codes::LINK_UNSUPPORTED_EDGE, message, span);
    }

    /// `symbolPositionType` of the name `name` resolves to.
    fn symbol_position(&self, name: &str, scope: ScopeId) -> Option<Position> {
        let Resolution::Found(id) = self.scopes.resolve(scope, name) else { return None };
        let types = &self.scopes.symbol(id).types;
        types.pos.clone().or_else(|| match types.field.as_ref() {
            Some(Ty::Record(Some(position))) => Some((**position).clone()),
            _ => None,
        })
    }

    /// `checkDeleteDeclared`: `delete x` needs one stored record whose type
    /// declares that its system deletes one.
    pub fn check_delete_rules(&mut self, name: &str, span: Span, scope: ScopeId) {
        let Resolution::Found(id) = self.scopes.resolve(scope, name) else { return };
        let symbol = self.scopes.symbol(id);
        let (types, kind) = (symbol.types.clone(), symbol.kind);
        let not_record = |what: String| {
            format!(
                "'{name}' is {what} — 'delete' removes one record a system stores. Delete a record you walked to or wrote ('delete r' inside 'crm-[r:Companies]-> {{ … }}', or 'rec = write …' then 'delete rec')."
            )
        };
        let mut held: Vec<Position> = Vec::new();
        if types.pos.is_none() && types.field.is_none() {
            let Some(may_hold) = &types.may_hold else { return };
            for member in union_members(may_hold) {
                match strip_absent(&member) {
                    Ty::Record(Some(position)) => held.push((**position).clone()),
                    Ty::Record(None) => {}
                    _ => {
                        self.report(codes::DELETE_NOT_RECORD, not_record("a value that may hold something other than one record".to_string()), span);
                        return;
                    }
                }
            }
        } else {
            match record_of(&types, kind) {
                RecordOf::Value(what) => {
                    self.report(codes::DELETE_NOT_RECORD, not_record(what), span);
                    return;
                }
                RecordOf::Unknown => {
                    if let Some(field) = &types.field
                        && !matches!(strip_absent(field), Ty::Record(_))
                    {
                        self.report(
                            codes::DELETE_NOT_RECORD,
                            not_record(format!("{}, which may hold something other than one record", spell_type(field))),
                            span,
                        );
                    }
                    return;
                }
                RecordOf::Record(position) => held.push(position),
            }
        }
        let mut undeclared: Vec<String> = Vec::new();
        for position in &held {
            if !self.visit_deletable(position, &mut undeclared, &not_record, span) {
                return;
            }
        }
        if undeclared.is_empty() {
            return;
        }
        let one = undeclared.len() == 1;
        self.report(
            codes::DELETE_NOT_DECLARED,
            format!(
                "'{name}' is {}, and its system does not declare that it can delete {} — 'delete' is checked against the system's own promise ('deletable' on the type it describes). Change the record instead ('write {name} {{ … }}'), or delete it in a system that can.",
                if one { undeclared[0].clone() } else { format!("one of {}", undeclared.join(", ")) },
                if one { "one" } else { "every one of them" }
            ),
            span,
        );
    }

    fn visit_deletable(&mut self, position: &Position, undeclared: &mut Vec<String>, not_record: &dyn Fn(String) -> String, span: Span) -> bool {
        match position {
            Position::MaybeEmpty(of) => self.visit_deletable(of, undeclared, not_record, span),
            // Every record it may be is deleted as that record, each reported
            // (so every member is visited before the answer is read).
            Position::OneOf(members) => {
                let each: Vec<bool> = members.iter().map(|member| self.visit_deletable(member, undeclared, not_record, span)).collect();
                each.into_iter().all(|deletable| deletable)
            }
            Position::Position(p) => {
                if p.run_built {
                    self.report(
                        codes::DELETE_NOT_RECORD,
                        not_record(format!("{}, a record on a node this run built — the run's own graph, which nothing stores", describe_position(position))),
                        span,
                    );
                    return false;
                }
                collect_undeclared_delete(&p.instance, &p.position, describe_position(position), undeclared);
                true
            }
            Position::Handle(h) => {
                match &h.position {
                    None => undeclared.push(describe_position(position)),
                    Some(name) => collect_undeclared_delete(&h.instance, name, describe_position(position), undeclared),
                }
                true
            }
            Position::Union(u) => {
                for variant in &u.variants {
                    collect_undeclared_delete(&u.instance, variant, spell_name(&display_name_of(&u.instance, variant)), undeclared);
                }
                true
            }
            Position::Extract { .. } => {
                self.report(
                    codes::DELETE_NOT_RECORD,
                    not_record(format!("{}, an extracted node — a transient graph the extraction built, which nothing stores", describe_position(position))),
                    span,
                );
                false
            }
            Position::Meta { .. } | Position::Closure(_) | Position::Local(_) => {
                self.report(codes::DELETE_NOT_RECORD, not_record(describe_position(position)), span);
                false
            }
        }
    }
}

/// `collectUndeclaredDelete`.
fn collect_undeclared_delete(instance: &InstanceRef, position: &str, shown: String, into: &mut Vec<String>) {
    let Some(schema) = instance.schema.positions.get(position) else { return };
    if schema.undescribed == Some(true) || schema.pending == Some(true) {
        return;
    }
    if schema.deletable != Some(true) {
        into.push(shown);
    }
}
