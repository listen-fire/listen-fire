//! Names and scopes: what a name resolves to, and the rules on declaring one.
//!
//! Codes: MOV_NAME_UNRESOLVED, MOV_USE_BEFORE_BIND, MOV_SHADOWED_NAME,
//! MOV_DUPLICATE_DECL, MOV_REBOUND_NAME, MOV_RESERVED_NAME,
//! MOV_CREDENTIAL_NOT_A_VALUE, MOV_FUNCTION_NAME_COLLISION,
//! MOV_IMPORT_UNKNOWN, MOV_IMPORT_DUPLICATE (and MOV_IMPORT_FILE_UNSUPPORTED,
//! raised by the import statement this module checks).
//!
//! TypeScript: check.ts `resolveName`, `resolveReference`,
//! `reportResolutionFailure`, `declareAuthored`, `checkFunctionName`,
//! `checkImport`, `checkAssign`; scopes.ts.

use movement_parser::ast::{CallArg, CallStatement, ImportSource, ImportStatement, ImportedName, Loc, Span};
use movement_parser::surface::SpellingFinding;
use movement_parser::catalog::packages::package_called;
use movement_parser::catalog::helpers::credential_arg_of;
use movement_parser::surface::phrase::{Connection, connection};
use serde_json::json;

use crate::checker::Checker;
use crate::codes;
use crate::diagnostic::Diagnostic;
use crate::scope::{Resolution, ScopeId, Shadowing, Symbol, SymbolId, SymbolKind};
use crate::slots::is_bare_ident;
use crate::version::see_handbook;

/// `RESERVED_NAME_PREFIX`: the engine's own names start with it.
const RESERVED_NAME_PREFIX: &str = "#";

/// The flat built-ins (no namespace) a function may not be named after, in
/// any letter case (standard_library.ts).
const FLAT_BUILTINS: &[&str] = &[
    "ISNULL", "COALESCE", "TRIM", "LOWER", "UPPER", "LENGTH", "ABS", "ROUND", "FLOOR", "CEIL", "TOSTRING", "TONUMBER", "MULTI",
    "SPLIT", "DATE", "DATETIME", "NUMBER", "FIRST", "LAST", "ONLY", "COUNT", "SUM", "AVG", "MIN", "MAX", "JOIN", "COLLECT",
    "LLM_AGG", "AI", "CONCAT", "KG_EXISTS", "KG_VALUE", "EXTRACT_VALUE", "AT", "SORT", "FILE", "READ", "CHUNKS", "EXISTS", "MAP",
    "FILTER", "REDUCE", "GROUPBY", "KEYBY", "MEMBERS", "EXTRACT", "EXTRACTONE",
];

/// Whether `name` calls a built-in: a flat one in any letter case, or a
/// namespaced one (`TEXT.SLUG`).
pub fn is_builtin_name(name: &str) -> bool {
    name.contains('.') || FLAT_BUILTINS.contains(&name.to_uppercase().as_str())
}

/// `spellName`: a name as source text, backticked when it is not bare.
pub fn spell_name(name: &str) -> String {
    if is_bare_ident(name) { name.to_string() } else { format!("`{name}`") }
}

/// A name read above the statement that binds it.
pub(crate) fn read_before_binding(name: &str) -> String {
    format!("'{name}' is read before its binding statement — statements run in source order, so move this after the statement that binds '{name}'")
}

/// A name nothing binds.
pub(crate) fn unknown_name(name: &str) -> String {
    format!("Unknown name '{name}' — every name must be imported, bound by '=', a movement parameter, or a traversal alias in scope")
}

/// `importLine`.
pub fn import_line(name: &str, namespace: &str) -> String {
    format!("import {{ {} }} from {namespace}", spell_name(name))
}

/// `insertLineAtTop`.
fn insert_line_at_top(line: &str) -> serde_json::Value {
    json!({ "span": { "start": { "line": 1, "col": 1 }, "end": { "line": 1, "col": 1 } }, "text": format!("{line}\n") })
}

/// A name that hides a core word or a namespace (§4.2).
/// The design allows it with a warning, a call going to the name; refused for
/// now, because the spelling rewrite reads a core word's or a namespace's call
/// before any name is bound (movement_parser::surface::canonical), so a call
/// written with the name would still run the built-in. Said as the parser
/// says a word that starts a statement, with the one list of words no name
/// takes.
fn hides_builtin_message(name: &str, hidden: &str) -> String {
    movement_parser::stmt::not_a_name(name, &format!("is {hidden}"))
}

impl Checker<'_> {
    /// `declareAuthored`: binds a name the author wrote, refusing one that
    /// hides a binding of an enclosing scope. The same-scope binding it
    /// replaced comes back, for the caller's own duplicate rule.
    pub fn declare_authored(&mut self, scope: ScopeId, symbol: Symbol, span: Span) -> Option<SymbolId> {
        // A hop's alias that starts a statement is refused where the grammar
        // reads it, with every other alias (movement_parser::expr).
        let refused = match movement_parser::surface::table::hidden_by(&symbol.name) {
            Some(hidden) => Some(hides_builtin_message(&symbol.name, &hidden)),
            None if symbol.kind == SymbolKind::Alias => None,
            None => movement_parser::stmt::statement_word_refusal(&symbol.name),
        };
        if let Some(message) = refused {
            self.report(codes::V5_HIDES_BUILTIN, message, span);
        }
        if let Some(shadowing) = self.scopes.shadowing(scope, &symbol.name) {
            let place = match shadowing {
                Shadowing::Bound(id) => {
                    let other = self.scopes.symbol(id);
                    format!("{} at line {}", other.kind.describe(), other.span.start.line)
                }
                Shadowing::Pending => "bound further down this file".to_string(),
            };
            self.report(
                codes::SHADOWED_NAME,
                format!(
                    "'{}' is already {place} — a name means one thing everywhere it is visible, so this one would hide it. Rename it.",
                    symbol.name
                ),
                span,
            );
        }
        let id = self.scopes.add_symbol(symbol);
        self.note_declared(id);
        self.scopes.declare(scope, id).filter(|replaced| !self.scopes.symbol(*replaced).unit)
    }

    /// `resolveName`: every name a program reads comes through here, so this
    /// is where a credential used as a value is refused.
    pub fn resolve_name(&mut self, name: &str, span: Span, scope: ScopeId) -> Option<SymbolId> {
        let symbol = self.resolve_reference(name, span, scope)?;
        if self.scopes.symbol(symbol).kind != SymbolKind::Credential {
            return Some(symbol);
        }
        let connect = connection(&Connection { adapter: "…", own: false, args: &[("credentials", name)], credential: Some("credentials") });
        self.report(
            codes::CREDENTIAL_NOT_A_VALUE,
            format!(
                "'{name}' is a credential, which is never a value in a program — it is only named after 'using' where an adapter is connected ('{connect}'), and the host resolves it there"
            ),
            span,
        );
        None
    }

    /// `resolveReference`: a name resolved without the credential rule.
    pub fn resolve_reference(&mut self, name: &str, span: Span, scope: ScopeId) -> Option<SymbolId> {
        match self.scopes.resolve(scope, name) {
            Resolution::Found(symbol) => Some(symbol),
            failure => {
                self.report_resolution_failure(name, span, failure);
                None
            }
        }
    }

    pub fn report_resolution_failure(&mut self, name: &str, span: Span, resolution: Resolution) {
        match resolution {
            Resolution::Found(_) => {}
            Resolution::Pending => self.report(codes::USE_BEFORE_BIND, read_before_binding(name), span),
            Resolution::Escaped { block_name } => {
                let hint = match block_name {
                    Some(block) => format!(" — return it from the block instead ('{block} = … {{ … return {name} }}')"),
                    None => format!(" — return it from the block and bind the block ('names = … {{ … return {name} }}')"),
                };
                self.report(
                    codes::NAME_UNRESOLVED,
                    format!("'{name}' is not in scope — it was bound inside a traversal block, and a block's bindings do not escape it{hint}"),
                    span,
                );
            }
            Resolution::Unknown => {
                if let Some(message) = self.unknown_package_member(name) {
                    self.report(codes::V5_UNKNOWN_MEMBER, message, span);
                } else if self.catalog.adapter(name).is_some() {
                    let message = format!(
                        "'{name}' is an adapter, not a connection — connect it and name the connection first: {}{}",
                        self.connect_lines(name),
                        see_handbook("front#systems")
                    );
                    self.report(codes::NAME_UNRESOLVED, message, span);
                } else if self.catalog.credential(name).is_some() {
                    let connect = connection(&Connection { adapter: "…", own: false, args: &[("credentials", name)], credential: Some("credentials") });
                    self.report(
                        codes::NAME_UNRESOLVED,
                        format!("'{name}' is a credential, which is never a value in a program — it is only named after 'using' where an adapter is connected ('{connect}')"),
                        span,
                    );
                } else if self.catalog.plugin(name).is_some() {
                    self.report(codes::NAME_UNRESOLVED, format!("'{name}' is a plugin — import it: import {{ {name} }} from plugins"), span);
                } else if let Some(tag) = package_called(&self.catalog.plugins, name) {
                    // A plugin package (`pdf.render(…)`) used with no import: the line is the whole fix.
                    let line = format!("import {{ `{tag}` as {name} }} from plugins");
                    let mut diagnostic = Diagnostic::error(
                        codes::NAME_UNRESOLVED,
                        format!("'{name}' is the plugin package {tag} — import it: add '{line}' at the top of the file"),
                        span,
                    );
                    diagnostic.fix = Some(json!({ "edits": [insert_line_at_top(&line)] }));
                    self.push(diagnostic);
                } else if let Some(landed) = self.listens.block_binders.as_ref().filter(|b| b.earlier.iter().any(|e| e == name)).map(|b| b.landed.clone()) {
                    self.report(
                        codes::NAME_UNRESOLVED,
                        format!("{} — '{name}' is an earlier hop's binder on this listen's path, and a listen's block sees only the record that landed, named '{landed}' by the last hop's binder", unknown_name(name)),
                        span,
                    );
                } else {
                    self.report(codes::NAME_UNRESOLVED, unknown_name(name), span);
                }
            }
        }
    }

    /// `constructionCall`: `attio(credentials: …)` with the required
    /// arguments, as the program's version writes it (``connect `@lf/attio` using …``
    /// from 5).
    pub fn construction_call(&self, adapter: &str) -> String {
        let spec = self.catalog.adapter(adapter);
        let required: Vec<(&str, &str)> = spec
            .map(|spec| spec.construction_args.iter().filter(|a| a.required).map(|a| (a.name.as_str(), "…")).collect())
            .unwrap_or_default();
        let credential = spec.and_then(credential_arg_of).map(|a| a.name.as_str());
        let (name, own) = self.adapter_spelling(adapter);
        connection(&Connection { adapter: &name, own, args: &required, credential })
    }

    /// The `connect` that names a connection to `adapter`, its credential
    /// filled in when the project has exactly one.
    fn connect_lines(&self, adapter: &str) -> String {
        let general = format!("'<name> = {}'", self.construction_call(adapter));
        let Some(spec) = self.catalog.adapter(adapter) else { return general };
        let Some(credential_arg) = credential_arg_of(spec) else { return general };
        if !credential_arg.required {
            return general;
        }
        let serving: Vec<&str> = self
            .catalog
            .credential_names()
            .into_iter()
            .filter(|name| self.catalog.credential(name).is_some_and(|c| c.adapters.iter().any(|a| a == adapter)))
            .collect();
        let [credential] = serving.as_slice() else { return general };
        let credential_name = spell_name(credential);
        let call: Vec<(&str, &str)> = spec
            .construction_args
            .iter()
            .filter(|a| a.required)
            .map(|a| (a.name.as_str(), if a.name == credential_arg.name { credential_name.as_str() } else { "…" }))
            .collect();
        format!(
            "{general} — with the one {adapter} connection here: '<name> = {}'",
            {
                let (name, own) = self.adapter_spelling(adapter);
                connection(&Connection { adapter: &name, own, args: &call, credential: Some(&credential_arg.name) })
            }
        )
    }

    /// `checkFunctionName`: a function's name against the built-ins.
    pub fn check_function_name(&mut self, name: &str, span: Span, scope: ScopeId) {
        let folded = name.to_uppercase();
        // Letter case counts: a built-in the spelling table respells is no
        // longer named `upper` in any case, and a name that hides a core word
        // or a namespace is `declare_authored`'s to report.
        let respelled = |builtin: &str| movement_parser::surface::table::by_canonical(builtin).is_some() || movement_parser::surface::table::hidden_by(name).is_some();
        if let Some(builtin) = FLAT_BUILTINS.iter().find(|b| **b == folded)
            && !respelled(builtin)
        {
            self.report(
                codes::FUNCTION_NAME_COLLISION,
                format!(
                    "'{name}' is the built-in {builtin} — function names are case-insensitive, so a function cannot share a built-in's name in any letter case. Name it something else (an import can rename one: `import {{ x as y }}`)"
                ),
                span,
            );
            return;
        }
        if let Some(other) = self.scopes.resolve_function(scope, name) {
            let other = self.scopes.symbol(other).name.clone();
            if other != name {
                self.report(
                    codes::FUNCTION_NAME_COLLISION,
                    format!(
                        "'{name}' and '{other}' differ only by letter case — function names are case-insensitive, so they would be one name. Rename one of them"
                    ),
                    span,
                );
            }
        }
    }

    /// Notes a call written `written(…)` at `at` where the program binds
    /// `written` itself (§4.2: a call goes to what is in scope), so the
    /// spelling finding about that name does not stand there.
    pub fn note_callee(&self, written: &str, at: Loc, scope: ScopeId) {
        if !matches!(self.scopes.resolve(scope, written), Resolution::Unknown) {
            self.bound_callees.borrow_mut().insert((self.imports.current_path().map(str::to_string), at.line, at.col));
        }
    }

    /// `note_callee` for a call statement and every call among its arguments,
    /// which are read in the same scope.
    pub fn note_call_statement(&self, call: &CallStatement, scope: ScopeId) {
        self.note_callee(&call.callee, call.span.start, scope);
        for arg in &call.args {
            if let CallArg::Call { call: nested, .. } = arg {
                self.note_call_statement(nested, scope);
            }
        }
    }

    /// Notes an old `SORT(xs, name)` at `at` where a
    /// name its rewrite would read differently is in scope
    /// (`SpellingFinding::unsafe_if_bound`, the key and the parameter `r`).
    pub fn note_sort_key(&self, key: &str, at: Loc, scope: ScopeId) {
        if [key, "r"].iter().any(|name| !matches!(self.scopes.resolve(scope, name), Resolution::Unknown)) {
            self.bound_sort_keys.borrow_mut().insert((self.imports.current_path().map(str::to_string), at.line, at.col));
        }
    }

    /// A spelling finding of the file at `path` as it stands: its fix not
    /// marked safe where a name it must not meet is in scope (`note_sort_key`).
    pub fn settled_spelling(&self, finding: &SpellingFinding, path: Option<&str>) -> SpellingFinding {
        let mut finding = finding.clone();
        if self.binds_what_a_fix_must_not_meet(&finding, path)
            && let Some(fix) = &mut finding.fix
        {
            fix.safe = false;
        }
        finding
    }

    /// Whether a name the finding's fix must not meet is in scope at it
    /// (`note_sort_key`): its fix, the parser's or the checker's, is then not
    /// applied unasked.
    pub fn binds_what_a_fix_must_not_meet(&self, finding: &SpellingFinding, path: Option<&str>) -> bool {
        !finding.unsafe_if_bound.is_empty() && self.bound_sort_keys.borrow().contains(&(path.map(str::to_string), finding.span.start.line, finding.span.start.col))
    }

    /// Whether a spelling finding of the file at `path` (none for the root)
    /// stands: one about a call's bare name does not where the program binds
    /// that name, nor one another rule refuses the call for
    /// (`typed_spelling::Respelled::Withdrawn`), once it has reported
    /// (`reported`, the file's diagnostics).
    pub fn spelling_stands(&self, finding: &SpellingFinding, path: Option<&str>, reported: &[crate::diagnostic::Diagnostic]) -> bool {
        let withdrawn = self.respelled.get(&crate::families::typed_spelling::span_key(&finding.span)).is_some_and(|r| r.withdrawn(reported));
        !withdrawn && (finding.unless_bound.is_none() || !self.bound_callees.borrow().contains(&(path.map(str::to_string), finding.span.start.line, finding.span.start.col)))
    }

    /// `checkImport`.
    pub fn check_import(&mut self, statement: &ImportStatement, scope: ScopeId) {
        if let ImportSource::File { path } = &statement.source
            && !self.resolves_files
        {
            self.report(
                codes::IMPORT_FILE_UNSUPPORTED,
                format!("File imports are not resolved here — \"{path}\" needs a file resolver; its names are treated as opaque"),
                statement.span,
            );
        }
        for imported in &statement.names {
            let local = imported.alias.clone().unwrap_or_else(|| imported.name.clone());
            if self.declare_package(statement, imported, &local, scope) {
                continue;
            }
            let mut library = None;
            let kind = match &statement.source {
                ImportSource::File { .. } => {
                    let (symbol, from) = self.file_import_symbol(&local, &imported.name, statement.span);
                    library = from;
                    symbol.kind
                }
                ImportSource::Builtin { namespace } => {
                    let (kind, known, what) = match namespace.as_str() {
                        "adapters" => (SymbolKind::Adapter, self.catalog.adapter(&imported.name).is_some(), "adapter"),
                        "credentials" => (SymbolKind::Credential, self.catalog.credential(&imported.name).is_some(), "credential"),
                        _ => (SymbolKind::Plugin, self.catalog.plugin(&imported.name).is_some(), "plugin"),
                    };
                    if !known {
                        // A plugin is imported by its camelCase name, read
                        // into the catalog's key: the message names it as
                        // written.
                        let named = if what == "plugin" {
                            movement_parser::surface::table::plugin_name(&imported.name)
                        } else {
                            imported.name.clone()
                        };
                        let served_by = if what == "plugin" {
                            movement_parser::catalog::packages::ambiguous_packages(&self.catalog.plugins, &imported.name)
                        } else {
                            Vec::new()
                        };
                        let retired = if what == "adapter" { self.retired_adapter_text(&imported.name) } else { None };
                        if let Some(text) = retired {
                            self.report(codes::ADAPTER_RETIRED, text, statement.span);
                        } else if let Some(first) = served_by.first() {
                            let line = format!("import {{ `{first}` as {} }} from plugins", movement_parser::stmt::local_name_for_tag(first));
                            self.report(
                                codes::IMPORT_UNKNOWN,
                                format!("Plugin '{named}' is served by more than one package ({}) — import the package you mean: {line}", served_by.join(", ")),
                                statement.span,
                            );
                        } else {
                            self.report(codes::IMPORT_UNKNOWN, format!("Unknown {what} '{named}' in '{namespace}'"), statement.span);
                        }
                    }
                    kind
                }
            };
            let mut symbol = Symbol::new(local.clone(), kind, statement.span);
            symbol.imported_name = Some(imported.name.clone());
            if symbol.is_function() {
                self.check_function_name(&local, statement.span, scope);
            }
            let existing = self.declare_authored(scope, symbol, statement.span);
            if let Some(library) = library
                && let Some(id) = self.scopes.scope(scope).symbols.get(&local).copied()
            {
                self.adopt_library_symbol(id, library);
            }
            if let Some(existing) = existing {
                let what = self.scopes.symbol(existing).kind.describe();
                self.report(codes::IMPORT_DUPLICATE, format!("Duplicate import '{local}' — already declared as {what}"), statement.span);
            }
        }
    }

    /// A package imported from plugins (design §2.10): each
    /// member declared as the plugin it is, under `web.fetchUrl`. False when
    /// the import names no package, which is then an import of one plugin.
    fn declare_package(&mut self, statement: &ImportStatement, imported: &ImportedName, local: &str, scope: ScopeId) -> bool {
        use movement_parser::catalog::packages::{member_local, package_members};
        if !matches!(&statement.source, ImportSource::Builtin { namespace } if namespace == "plugins") {
            return false;
        }
        let members = package_members(&self.catalog.plugins, &imported.name);
        if members.is_empty() {
            return false;
        }
        for member in &members {
            let name = member_local(local, &member.name);
            let mut symbol = Symbol::new(name.clone(), SymbolKind::Plugin, statement.span);
            symbol.imported_name = Some(member.key.clone());
            if let Some(existing) = self.declare_authored(scope, symbol, statement.span) {
                let what = self.scopes.symbol(existing).kind.describe();
                self.report(codes::IMPORT_DUPLICATE, format!("Duplicate import '{name}' — already declared as {what}"), statement.span);
            }
        }
        // The package's own name binds no value: only its members are names.
        self.scopes.scope_mut(scope).pending.remove(local);
        self.packages.insert(local.to_string(), members);
        true
    }

    /// `web.nope(…)`: a package imported here has no member of that name
    /// (MOV_V5_UNKNOWN_MEMBER), its members listed. None when the head names
    /// no package.
    pub fn unknown_package_member(&self, written: &str) -> Option<String> {
        let (head, member) = written.split_once('.')?;
        let members = self.packages.get(head)?;
        let names: Vec<String> = members.iter().map(|m| m.name.clone()).collect();
        if names.iter().any(|name| name == member) {
            return None;
        }
        let hint = crate::families::calls::closest_by_edit_distance(member, &names).map(|n| format!(" — did you mean `{n}`?")).unwrap_or_default();
        let listed = names.iter().map(|n| format!("`{n}`")).collect::<Vec<_>>().join(", ");
        Some(format!("`{head}` has no member `{member}` (its members: {listed}){hint}"))
    }

    /// The name rules of `checkAssign` that come before its value is checked.
    pub fn check_reserved_name(&mut self, name: &str, span: Span) {
        if name.starts_with(RESERVED_NAME_PREFIX) {
            self.report(
                codes::RESERVED_NAME,
                format!("'{name}' starts with '{RESERVED_NAME_PREFIX}', which marks the engine's own names — pick a name of your own"),
                span,
            );
        }
    }

    /// The binding `checkAssign` declares once its value is checked.
    pub fn declare_binding(&mut self, name: &str, span: Span, bound: &crate::checker::Bound, scope: ScopeId) {
        let kind = if bound.is_instance { SymbolKind::Instance } else { SymbolKind::Binding };
        let mut symbol = Symbol::new(name, kind, span);
        symbol.is_closure = bound.is_closure;
        symbol.adapter = bound.adapter.clone();
        symbol.instance = bound.instance.clone();
        if symbol.is_function() {
            self.check_function_name(name, span, scope);
        }
        if let Some(existing) = self.declare_authored(scope, symbol, span) {
            let existing = self.scopes.symbol(existing);
            let message = format!(
                "'{name}' is already {} at line {} — a binding never changes, so this second one would make the name mean two things. Give it a different name.",
                existing.kind.describe(),
                existing.span.start.line
            );
            self.report(codes::REBOUND_NAME, message, span);
        }
    }

    /// `DUPLICATE_DECL` for a declaration hoisted into a list that already binds the name.
    pub fn report_duplicate_declaration(&mut self, name: &str, existing: SymbolId, span: Span) {
        let what = self.scopes.symbol(existing).kind.describe();
        self.report(codes::DUPLICATE_DECL, format!("'{name}' is already declared as {what}"), span);
    }

    pub fn declare_param(&mut self, scope: ScopeId, name: &str, span: Span, is_closure: bool) {
        let mut symbol = Symbol::new(name, SymbolKind::Param, span);
        symbol.is_closure = is_closure;
        if self.declare_authored(scope, symbol, span).is_some() {
            self.report(codes::DUPLICATE_DECL, format!("Duplicate parameter '{name}'"), span);
        }
    }

    /// `credentialArgRepair`: a credential written as a string
    /// (`using "acme"`) that names one, rewritten as its name.
    pub(crate) fn credential_arg_repair(&self, slot: &movement_parser::ast::ExprSlot) -> Option<(String, Vec<serde_json::Value>)> {
        let name = slot
            .raw
            .trim()
            .strip_prefix('"')
            .and_then(|r| r.strip_suffix('"'))
            .filter(|inner| !inner.contains('"') && !inner.contains('\\'))?;
        self.catalog.credential(name)?;
        let written = spell_name(name);
        Some((format!("write the credential as a name, not a string: 'using {written}'"), vec![json!({ "span": slot.span, "text": written })]))
    }
}
