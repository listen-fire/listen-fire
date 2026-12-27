//! The edge-only statements: `link`, `unlink` and `delete` (check.ts
//! `checkLink`, `checkBareLinkEdge`, `checkDeleteDeclared`).

use movement_parser::ast::{LinkExpression, LinkTarget, Span};

use movement_parser::catalog::types::EdgeSchema;

use super::{EdgeNamed, EdgeUse, RecordOf, edges_declared_by, record_of};
use crate::checker::Checker;
use crate::codes;
use crate::families::names::spell_name;
use crate::scope::{Resolution, ScopeId};
use crate::types::field::{Ty, collection_element_of, spell_type, strip_absent, union_members};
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
    /// `checkLink` and `checkUnlink`, the ends: each is one record, however
    /// the run came to hold it, read by the rule `write x { … }` reads its
    /// record by. A list or a value is refused; then the edge.
    pub fn check_link_ends(&mut self, ends: LinkEnds<'_>, scope: ScopeId) {
        let names = std::iter::once(ends.from).chain(ends.to);
        let records = names.map(|name| self.check_link_end(ends, name, scope)).fold(true, |all, one| all && one);
        if records {
            self.check_link_edge(ends, scope);
        }
    }

    /// Whether `name`, an end of `ends`, may hold one record: a list or a
    /// value is reported.
    fn check_link_end(&mut self, ends: LinkEnds<'_>, name: &str, scope: ScopeId) -> bool {
        let Resolution::Found(id) = self.scopes.resolve(scope, name) else { return true };
        let symbol = self.scopes.symbol(id);
        let (types, kind) = (symbol.types.clone(), symbol.kind);
        let message = match record_of(&types, kind) {
            RecordOf::Record(_) => return true,
            RecordOf::Value(what) => format!("'{name}' is {what}; a link joins two records"),
            RecordOf::Unknown => match types.field.as_ref().and_then(collection_element_of) {
                Some(element) => self.list_end_message(ends, name, &element),
                None => return true,
            },
        };
        self.report(codes::LINK_END_NOT_RECORD, message, ends.span);
        false
    }

    /// `name` holds a list of `element`: the block that links each, over
    /// the collection that lands on the records' type where one does.
    fn list_end_message(&self, ends: LinkEnds<'_>, name: &str, element: &Ty) -> String {
        let LinkEnds { verb, from, edge, to, .. } = ends;
        let record = match strip_absent(element) {
            Ty::Record(Some(position)) => Some(&**position),
            _ => None,
        };
        let listed = record.map_or_else(|| spell_type(element), describe_position);
        let head = format!("'{name}' is a list of {listed}; a link joins one record to one record.");
        let walk = record.and_then(|position| {
            let instance = instance_of_ref(Some(position))?;
            let key = match position {
                Position::Position(p) => p.position.as_str(),
                _ => return None,
            };
            let (collection, _) = instance.schema.collections.iter().find(|(_, c)| c.target == key)?;
            Some(format!("{}-[p:{collection}]->", instance.name))
        });
        let Some(walk) = walk else { return format!("{head} Link inside the block of the walk that finds them, one record at a time.") };
        let (from, to) = if name == from { ("p", to.unwrap_or("…")) } else { (from, "p") };
        format!("{head} Link inside a walk's block: {}", self.code(&format!("{walk} {{ {} {from} -[:{edge}]-> {to} }}", verb.word())))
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
    /// ends' types are known: a type belongs to its connection, so a record
    /// of another connection than `instance` is never it.
    fn check_link_lands(&mut self, ends: LinkEnds<'_>, instance: &InstanceRef, declared: &EdgeSchema, scope: ScopeId) {
        let LinkEnds { from, edge, to, span, .. } = ends;
        let Some(to) = to else { return };
        let Some(to_type) = self.symbol_position(to, scope) else { return };
        let (to_instance, key) = match &to_type {
            Position::Position(p) => (&p.instance, p.position.as_str()),
            Position::Handle(h) => (&h.instance, h.position.as_deref().unwrap_or(&h.written_type)),
            _ => return,
        };
        // By the connection's name as well as its system: the engine joins
        // two records of one connection, and two connections of one system
        // (one module, one credential) are two connections to it.
        let elsewhere = !same_instance(to_instance, instance) || to_instance.name != instance.name;
        if !elsewhere && (declared.polymorphic == Some(true) || is_of(&instance.schema, &declared.target, key)) {
            return;
        }
        let lands_on = spell_name(&display_name_of(instance, &declared.target));
        let message = if elsewhere {
            format!("'-[:{edge}]->' off '{from}' lands on {lands_on} of {}, but '{to}' is {} of {}", instance.name, describe_position(&to_type), to_instance.name)
        } else {
            format!("'-[:{edge}]->' off '{from}' lands on {lands_on}, but '{to}' is {}", describe_position(&to_type))
        };
        self.report(codes::LINKED_TYPE_MISMATCH, message, span);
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
                "'{}' declares '-[:{edge}]->' on {} neither linkable nor writable, so it cannot be changed from a program: no {verb} joins two records along it, and no write creates one along it.{}",
                instance.name,
                describe_position(from_type),
                alternatives_to(from_type, (verb, from, edge))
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

/// What a program can use in place of an edge that cannot be linked: the
/// other edges of the same record that land on the same kind of record, split
/// into those a `link` takes and those only a write goes along. Only what
/// the catalog declares writable is named (a write along an edge needs it,
/// as `edge_it_names` holds it), and the edge itself never is.
fn alternatives_to(from_type: &Position, (verb, from, edge): (&str, &str, &str)) -> String {
    let Some(schema) = edges_declared_by(from_type) else { return String::new() };
    let Some(declared) = schema.edges.get(edge) else { return String::new() };
    let (mut linkable, mut write_only) = (Vec::new(), Vec::new());
    for (name, other) in schema.edges.iter() {
        if name == edge || other.target != declared.target || other.writable != Some(true) {
            continue;
        }
        if other.linkable == Some(false) { write_only.push(name.as_str()) } else { linkable.push(name.as_str()) }
    }
    if linkable.is_empty() && write_only.is_empty() {
        return " The catalog has no other edge to the same kind of record that a program can link or write along.".to_string();
    }
    let mut said = String::new();
    if !linkable.is_empty() {
        let names = linkable.iter().map(|name| format!("'-[:{name}]->'")).collect::<Vec<_>>().join(" or ");
        let (pronoun, lands, takes) = if linkable.len() == 1 { ("it", "lands", "takes") } else { ("they", "land", "take") };
        said.push_str(&format!(" Use {names} instead: {pronoun} {lands} on the same kind of record and {takes} '{verb}'."));
    }
    for name in write_only {
        said.push_str(&format!(" To create a record along '-[:{name}]->', write {from}-[:{name}]-> {{ … }}."));
    }
    said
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
