//! A name called `fire` (MOV_V5_HIDES_BUILTIN): from 0.17 the word starts a
//! new run, so nothing a program names may take it. Each refusal in the
//! checked file carries the rename to `fired` that `listen-fire upgrade`
//! applies: the declaration, and every place the word is written as a name
//! that resolves to it (movement_parser::fire_name lists those places; a
//! field, a key, a string and the word of a `fire` statement are not among
//! them).
//!
//! A function, a node, a type or a library's function imported can be named
//! from outside the file (an importer, a waiting run that will fire it), so
//! its rename is not safe: it is applied only when every fix is asked for.
//! An importer converges by its own refusal of the name it imports.

use movement_parser::ast::{Loc, Span};
use movement_parser::fire_name::{FIRE, FIRE_RENAMED, FireName, FireNameKind};
use serde_json::json;

use crate::checker::Checker;
use crate::codes;
use crate::diagnostic::Diagnostic;
use crate::query::Places;
use crate::scope::{ScopeId, Symbol, SymbolId, SymbolKind};

/// The names called `fire` the checked file declares, and whether it
/// declares one called `fired`, which a rename could collide with.
#[derive(Default)]
pub struct FireNames {
    declared: Vec<Declared>,
    fired: bool,
}

struct Declared {
    /// The refusal's span.
    span: Span,
    named: Named,
}

enum Named {
    /// A name called `fire`, declared as this symbol.
    Symbol(SymbolId),
    /// `import { fire as f } from "lib"`: the library's function, under a
    /// name of the importer's own.
    Imported,
    /// A hop's alias in an expression (`count(d-[fire:Notes]->)`), which
    /// names no symbol: read only inside the expression.
    Alias,
}

/// The refusal of a name called `fire`, a statement word, `fire` included.
pub fn refusal(name: &str) -> Option<String> {
    movement_parser::stmt::statement_word_refusal(name)
}

impl Checker<'_> {
    fn in_checked_file(&self) -> bool {
        self.type_only == 0 && self.imports.current_path().is_none()
    }

    /// Notes `id`, just declared at `span`, when the checked file's rename
    /// of a name called `fire` needs it.
    pub(crate) fn note_fire_name(&mut self, id: SymbolId, span: Span) {
        if !self.in_checked_file() {
            return;
        }
        let name = self.scopes.symbol(id).name.clone();
        if name == FIRE_RENAMED {
            self.fire_names.fired = true;
        } else if name == FIRE && !self.fire_names.declared.iter().any(|d| d.span == span) {
            self.fire_names.declared.push(Declared { span, named: Named::Symbol(id) });
        }
    }

    /// `import { fire as f } from "lib"`: refused at the import, renamed
    /// there as the library's function is renamed.
    pub(crate) fn refuse_imported_fire(&mut self, span: Span) {
        self.refuse_unnamed(FIRE, span, Named::Imported);
    }

    /// The aliases an expression's own hops declare, at the expression's
    /// `span`: none takes a word that starts a statement.
    pub(crate) fn refuse_expression_aliases(&mut self, aliases: &std::collections::HashSet<String>, span: Span) {
        let mut aliases: Vec<&String> = aliases.iter().collect();
        aliases.sort();
        for alias in aliases {
            if alias == FIRE_RENAMED && self.in_checked_file() {
                self.fire_names.fired = true;
            }
            self.refuse_unnamed(alias, span, Named::Alias);
        }
    }

    /// `name`, declared with no symbol of its own, refused at `span` when it
    /// is a statement word; noted for the rename when it is `fire`.
    fn refuse_unnamed(&mut self, name: &str, span: Span, named: Named) {
        let Some(message) = refusal(name) else { return };
        self.report(codes::V5_HIDES_BUILTIN, message, span);
        if name == FIRE && self.in_checked_file() && !self.fire_names.declared.iter().any(|d| d.span == span) {
            self.fire_names.declared.push(Declared { span, named });
        }
    }
}

fn starts_in(span: &Span, at: Loc) -> bool {
    let key = |l: Loc| (l.line, l.col);
    key(span.start) <= key(at) && key(at) < key(span.end)
}

fn edit(name: &FireName, text: &str) -> serde_json::Value {
    json!({ "span": name.span, "text": text })
}

/// Whether nothing outside the file can name what `symbol` declares.
fn renamed_safely(symbol: &Symbol) -> bool {
    match symbol.kind {
        SymbolKind::Binding | SymbolKind::Instance | SymbolKind::Param | SymbolKind::Alias => true,
        // A catalog's import keeps its name and takes the new one with `as`.
        SymbolKind::Adapter | SymbolKind::Credential | SymbolKind::Plugin => true,
        SymbolKind::Movement | SymbolKind::Shape | SymbolKind::Type | SymbolKind::FileImport => false,
    }
}

/// The text the declaration's word is rewritten to: a catalog's module is
/// still imported by the name it has there.
fn declared_as(symbol: &Symbol) -> String {
    let catalog = matches!(symbol.kind, SymbolKind::Adapter | SymbolKind::Credential | SymbolKind::Plugin);
    if catalog && symbol.imported_name.as_deref() == Some(FIRE) { format!("{FIRE} as {FIRE_RENAMED}") } else { FIRE_RENAMED.to_string() }
}

/// Gives each refusal of a name called `fire` in `found` its rename, or says
/// to rename by hand where the file already has a name called `fired`.
pub(crate) fn place_renames(found: &mut [Diagnostic], checker: &Checker<'_>, file_scope: ScopeId, names: &[FireName]) {
    let places = Places { scopes: &checker.scopes, extents: &checker.extents, file_scope };
    for declared in &checker.fire_names.declared {
        let Some(refused) = found.iter_mut().find(|d| d.code == codes::V5_HIDES_BUILTIN && d.span == declared.span && d.fix.is_none() && d.file.is_none() && d.message.starts_with(&format!("'{FIRE}'")))
        else {
            continue;
        };
        if checker.fire_names.fired {
            refused.message.push_str(&format!(" Something in this file is already called `{FIRE_RENAMED}`, so rename this one by hand."));
            continue;
        }
        let within = |n: &&FireName| starts_in(&declared.span, n.span.start);
        let fix = match declared.named {
            Named::Imported => {
                let Some(word) = names.iter().find(within) else { continue };
                json!({ "edits": [edit(word, FIRE_RENAMED)] })
            }
            // Every alias the expression declares, and each read in it that
            // no symbol answers: only an alias of its own can.
            Named::Alias => {
                let edits: Vec<serde_json::Value> = names
                    .iter()
                    .filter(within)
                    .filter(|n| n.kind == FireNameKind::Alias || (n.kind == FireNameKind::Read && places.resolve(n.span.start, FIRE).is_none()))
                    .map(|n| edit(n, FIRE_RENAMED))
                    .collect();
                json!({ "edits": edits, "safe": true })
            }
            Named::Symbol(id) => {
                let symbol = checker.scopes.symbol(id);
                let Some(word) = names.iter().find(|n| starts_in(&symbol.span, n.span.start)) else { continue };
                // A narrowing declares the name again, from the same declaration.
                let reads = names.iter().filter(|n| n.kind == FireNameKind::Read && n.span != word.span).filter(|n| {
                    places.resolve(n.span.start, FIRE).is_some_and(|id| {
                        let read = checker.scopes.symbol(id);
                        read.name == FIRE && read.span == symbol.span
                    })
                });
                let edits: Vec<serde_json::Value> = std::iter::once(edit(word, &declared_as(symbol))).chain(reads.map(|n| edit(n, FIRE_RENAMED))).collect();
                if renamed_safely(symbol) { json!({ "edits": edits, "safe": true }) } else { json!({ "edits": edits }) }
            }
        };
        refused.fix = Some(fix);
    }
}
