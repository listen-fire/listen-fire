//! A sweep for a type's key printed where an author reads: a catalog's
//! every key is rewritten to differ from the name it shows (`K·` and the
//! key, the shown name kept), and the same program is checked against both.
//! The program never wrote the key, so the rewrite must change no
//! diagnostic's code, and no message or offered edit may hold the marker.
//!
//! The marker: a middle dot is no character of a name program text can
//! write bare, and no message's prose uses it, so a search finds only a
//! printed key. Spelled with backticks it still shows.
//!
//! A second mode gives one name to two types: for each name the rewritten
//! catalog shows, a twin of each type showing it (its own key, the same
//! name) is added, and the program checked again. A suggestion is program
//! text, so under a shared name it must still be text the checker accepts:
//! each offered edit is applied where it says and checked, and each type a
//! message's text suggests (`<crm-[:Deals]->>` in backticks, alone or in a
//! longer line) is written as a parameter's type and checked.
//!
//! With the `key-sweep` feature every check of a source (`check_form`,
//! `check_answer_json`) is swept: the crate's own tests are the material.

use movement_parser::catalog::types::{CatalogSnapshot, InstanceSchema};
use serde_json::{Map, Value};
use std::collections::BTreeMap;

use crate::{CheckOptions, Diagnostic};

pub const MARKER: &str = "K·";

/// What the sweep found on one check.
#[derive(Debug, Default)]
pub struct Sweep {
    /// The catalog held a key to rewrite: the check was compared at all.
    pub reached: bool,
    /// Each fault: a code changed, a marker shown, an edit that checks
    /// otherwise once applied, a suggestion refused where a name is shared.
    pub failures: Vec<String>,
    /// Keys the catalog cannot show a name for (a type only written to),
    /// left equal to their name: `adapter/schema/key`.
    pub kept: Vec<String>,
    /// Offered edits applied under both catalogs.
    pub edits_applied: usize,
    /// Checks against a catalog where two types show one name.
    pub shared_checks: usize,
    /// Suggestions checked under a shared name: edits applied, types written.
    pub shared_suggestions: usize,
}

/// `source` (in the engine's text form) checked against `catalog` and
/// against its rewrite.
pub fn sweep(source: &str, catalog: &CatalogSnapshot, options: CheckOptions) -> Sweep {
    let mut found = Sweep::default();
    let rewrite = match rewrite(catalog) {
        Ok(rewrite) => rewrite,
        Err(refused) => {
            found.failures.push(format!("REWRITE-REFUSED: {refused}"));
            return found;
        }
    };
    found.kept = rewrite.kept;
    if rewrite.renamed == 0 {
        return found;
    }
    found.reached = true;
    let (catalog, rewritten) = (&rewrite.baseline, rewrite.rewritten);
    let (Ok(before), Ok(after)) = (crate::check_form_unswept(source, catalog, options), crate::check_form_unswept(source, &rewritten, options)) else {
        return found;
    };
    if codes(&before) != codes(&after) {
        found.failures.push(format!("CODE-CHANGED: {:?} became {:?}", codes(&before), codes(&after)));
    }
    if !after.is_empty() {
        sweep_shared_names(source, &rewritten, options, &mut found);
    }
    for diagnostic in &after {
        let wire = serde_json::to_string(diagnostic).unwrap_or_default();
        if wire.contains(MARKER) {
            let fix = diagnostic.fix.as_ref().map(|fix| format!(" | fix: {fix}")).unwrap_or_default();
            found.failures.push(format!("MARKER {}: {}{fix}", diagnostic.code, diagnostic.message));
        }
    }
    let in_order = before.iter().map(|d| &d.code).eq(after.iter().map(|d| &d.code));
    if !in_order {
        return found;
    }
    for (was, now) in before.iter().zip(&after) {
        let (Some(was_fix), Some(now_fix)) = (&was.fix, &now.fix) else { continue };
        let (Some(was_applied), Some(now_applied)) = (apply(source, was_fix), apply(source, now_fix)) else { continue };
        found.edits_applied += 1;
        let was_codes = crate::check_form_unswept(&was_applied, catalog, options).map(|d| codes(&d));
        let now_codes = crate::check_form_unswept(&now_applied, &rewritten, options).map(|d| codes(&d));
        let same = match (&was_codes, &now_codes) {
            (Ok(a), Ok(b)) => a == b,
            (Err(_), Err(_)) => true,
            _ => false,
        };
        if !same {
            found.failures.push(format!("EDIT-CHECKS-OTHERWISE {}: today {was_codes:?}, rewritten {now_codes:?}", now.code));
        }
    }
    found
}

fn codes(diagnostics: &[Diagnostic]) -> BTreeMap<String, usize> {
    let mut counted = BTreeMap::new();
    for diagnostic in diagnostics {
        *counted.entry(diagnostic.code.clone()).or_default() += 1;
    }
    counted
}

/// An offered edit applied to `source`, as the tool applies one (spans by
/// line and column from 1); `None` for a span the source does not hold.
fn apply(source: &str, fix: &Value) -> Option<String> {
    let mut lines: Vec<String> = source.split('\n').map(String::from).collect();
    let mut edits: Vec<&Value> = fix.get("edits")?.as_array()?.iter().collect();
    let at = |edit: &Value, side: &str| -> Option<(usize, usize)> {
        let loc = edit.get("span")?.get(side)?;
        Some((usize::try_from(loc.get("line")?.as_u64()?).ok()?.checked_sub(1)?, usize::try_from(loc.get("col")?.as_u64()?).ok()?.checked_sub(1)?))
    };
    edits.sort_by_key(|edit| std::cmp::Reverse(at(edit, "start")));
    for edit in edits {
        let ((sl, sc), (el, ec)) = (at(edit, "start")?, at(edit, "end")?);
        let head = lines.get(sl)?.get(..sc)?.to_string();
        let tail = lines.get(el)?.get(ec..)?.to_string();
        let joined = format!("{head}{}{tail}", edit.get("text")?.as_str()?);
        lines.splice(sl..=el, joined.split('\n').map(String::from));
    }
    Some(lines.join("\n"))
}

/// The second mode, over `rewritten`: for each name it shows, the program
/// checked where two types show it, and each suggestion checked there.
fn sweep_shared_names(source: &str, rewritten: &CatalogSnapshot, options: CheckOptions, found: &mut Sweep) {
    for (adapter, schema, name) in shown_names(rewritten) {
        let shared = match twin(rewritten, &adapter, &schema, &name) {
            Ok(shared) => shared,
            Err(refused) => {
                found.failures.push(format!("REWRITE-REFUSED: {refused}"));
                continue;
            }
        };
        let Ok(checked) = crate::check_form_unswept(source, &shared, options) else { continue };
        found.shared_checks += 1;
        let counted = codes(&checked);
        let count = |codes: &BTreeMap<String, usize>, code: &str| codes.get(code).copied().unwrap_or(0);
        // A second parameter keeps the probe from reading as a function a
        // listen fires; the control is what the probe draws with a type
        // every program may write.
        let probe_of = |type_: &str| format!("{source}\nfunction key_sweep_probe(v: {type_}, n: <number>): <number> {{\n  return n\n}}\n");
        let control = std::cell::OnceCell::new();
        let control = || control.get_or_init(|| crate::check_form_unswept(&probe_of("<number>"), &shared, options).map(|d| codes(&d)).unwrap_or_default());
        for diagnostic in &checked {
            let wire = serde_json::to_string(diagnostic).unwrap_or_default();
            if wire.contains(MARKER) {
                found.failures.push(format!("SHARED '{name}' MARKER {}: {}", diagnostic.code, diagnostic.message));
            }
            // The refusal of a shared name is the one place that may teach
            // how to say which of the two is meant.
            let teaches_which = diagnostic.code == crate::codes::TYPE_NAME_AMBIGUOUS;
            if let Some(fix) = &diagnostic.fix
                && let Some(applied) = apply(source, fix)
            {
                found.shared_suggestions += 1;
                if let Ok(applied) = crate::check_form_unswept(&applied, &shared, options) {
                    // The same refusal stays: as many findings saying the same,
                    // and one of them still where it started (an edit moves
                    // nothing before it). An edit may bring a finding of that
                    // code the first one hid, leave another that reads alike
                    // elsewhere, or let one nested in it take its place.
                    let alike = |d: &&Diagnostic| d.code == diagnostic.code && d.message == diagnostic.message;
                    let stays = applied.iter().filter(alike).count() >= checked.iter().filter(alike).count();
                    if stays && applied.iter().filter(alike).any(|d| d.span.start == diagnostic.span.start) {
                        found.failures.push(format!("SHARED '{name}' EDIT-SAME-REFUSAL {}: {} | fix: {fix}", diagnostic.code, diagnostic.message));
                    }
                    if !teaches_which && count(&codes(&applied), crate::codes::TYPE_NAME_AMBIGUOUS) > count(&counted, crate::codes::TYPE_NAME_AMBIGUOUS) {
                        found.failures.push(format!("SHARED '{name}' EDIT-AMBIGUOUS {}: {} | fix: {fix}", diagnostic.code, diagnostic.message));
                    }
                }
            }
            for written in type_literals(&diagnostic.message) {
                // A type the program wrote, quoted back, is no suggestion;
                // a placeholder is none an author could write.
                if source.contains(&written) || written.contains('…') {
                    continue;
                }
                found.shared_suggestions += 1;
                let refused: Vec<String> = match crate::check_form_unswept(&probe_of(&written), &shared, options).map(|d| codes(&d)) {
                    Ok(now) => now.into_iter().filter(|(code, n)| *n > count(control(), code)).map(|(code, _)| code).collect(),
                    Err(refusal) => vec![format!("PARSE: {}", refusal.message)],
                };
                let only_which = teaches_which && refused.iter().all(|code| code == crate::codes::TYPE_NAME_AMBIGUOUS);
                if !refused.is_empty() && !only_which {
                    found.failures.push(format!(
                        "SHARED '{name}' SUGGESTION-REFUSED {}: `{written}` gains {refused:?} | {}",
                        diagnostic.code, diagnostic.message
                    ));
                }
            }
        }
    }
}

/// Each name a type of a connection shows that a program may write, by the
/// connection's adapter and schema.
fn shown_names(catalog: &CatalogSnapshot) -> Vec<(String, String, String)> {
    let mut names = Vec::new();
    for (adapter, snapshot) in catalog.adapters.iter() {
        for (schema_name, schema) in snapshot.schemas.iter() {
            for (key, _) in schema.positions.iter().filter(|(_, p)| p.named_by_programs()) {
                let entry = (adapter.to_string(), schema_name.to_string(), crate::types::position::shown_name(schema, key).to_string());
                if !names.contains(&entry) {
                    names.push(entry);
                }
            }
        }
    }
    names
}

/// `catalog` with a twin of each type of `adapter`'s `schema_name` that
/// shows `name`: the same entry under its own key, reached by no edge.
fn twin(catalog: &CatalogSnapshot, adapter: &str, schema_name: &str, name: &str) -> Result<CatalogSnapshot, String> {
    let mut shared = catalog.clone();
    let schema = &catalog.adapters[adapter].schemas[schema_name];
    let mut value = serde_json::to_value(schema).map_err(|e| e.to_string())?;
    let twins: Vec<(String, Value)> = schema
        .positions
        .iter()
        .filter(|(key, p)| p.named_by_programs() && crate::types::position::shown_name(schema, key) == name)
        .filter_map(|(key, _)| Some((format!("{MARKER}twin·{key}"), value.get("positions")?.get(key.as_str())?.clone())))
        .collect();
    if let Some(positions) = value.get_mut("positions").and_then(Value::as_object_mut) {
        positions.extend(twins);
    }
    shared.adapters[adapter].schemas[schema_name] = serde_json::from_value::<InstanceSchema>(value).map_err(|e| format!("{adapter}/{schema_name}: {e}"))?;
    Ok(shared)
}

/// Each record type `text` suggests in a connection's spelling: `<`, the
/// connection, then hops to the `]->>` that closes them, a name in
/// backticks read whole. A message quotes in single quotes what it names
/// (the program's own text, what a walk lands on, the form an IS test
/// takes) and in backticks what it suggests writing, so a type in single
/// quotes is no suggestion.
fn type_literals(text: &str) -> Vec<String> {
    let mut found = Vec::new();
    for (start, _) in text.match_indices('<') {
        if text[..start].ends_with('\'') {
            continue;
        }
        let rest = &text[start + 1..];
        let graph = match rest.strip_prefix('`') {
            Some(quoted) => quoted.find('`').map(|end| end + 2),
            None => Some(rest.find(|c: char| !(c.is_alphanumeric() || c == '_')).unwrap_or(rest.len())),
        };
        let Some(graph) = graph.filter(|length| *length > 0) else { continue };
        let hops = &rest[graph..];
        if !hops.starts_with("-[") {
            continue;
        }
        let mut quoted = false;
        let end = hops.char_indices().find_map(|(at, c)| {
            if c == '`' {
                quoted = !quoted;
            }
            (!quoted && c == ']' && hops[at..].starts_with("]->>")).then_some(at + "]->>".len())
        });
        if let Some(end) = end {
            found.push(text[start..start + 1 + graph + end].to_string());
        }
    }
    found
}

/// A catalog and its rewrite.
pub struct Rewrite {
    /// The catalog, each schema read back from JSON as the rewrite is: a
    /// JSON object orders its members by name, so each registry is in the
    /// same order on both sides and only the keys differ.
    pub baseline: CatalogSnapshot,
    /// Every key a type shows a name for rewritten to `K·<key>`, the name
    /// it shows kept.
    pub rewritten: CatalogSnapshot,
    pub renamed: usize,
    /// The keys left as they are: `adapter/schema/registry:key`.
    pub kept: Vec<String>,
}

pub fn rewrite(catalog: &CatalogSnapshot) -> Result<Rewrite, String> {
    let (mut baseline, mut rewritten) = (catalog.clone(), catalog.clone());
    let (mut renamed, mut kept) = (0, Vec::new());
    for (adapter, snapshot) in catalog.adapters.iter() {
        for (name, schema) in snapshot.schemas.iter() {
            let mut value = serde_json::to_value(schema).map_err(|e| e.to_string())?;
            let read_back = |value: Value| serde_json::from_value::<InstanceSchema>(value).map_err(|e| format!("{adapter}/{name}: {e}"));
            baseline.adapters[adapter].schemas[name] = read_back(value.clone())?;
            let (count, left) = rewrite_schema(&mut value);
            rewritten.adapters[adapter].schemas[name] = read_back(value)?;
            renamed += count;
            kept.extend(left.into_iter().map(|key| format!("{adapter}/{name}/{key}")));
        }
    }
    Ok(Rewrite { baseline, rewritten, renamed, kept })
}

fn rewrite_schema(schema: &mut Value) -> (usize, Vec<String>) {
    let Some(schema) = schema.as_object_mut() else { return (0, Vec::new()) };
    let keys: Vec<String> = schema.get("positions").and_then(Value::as_object).map(|map| map.keys().filter(|k| !k.starts_with(MARKER)).cloned().collect()).unwrap_or_default();
    if keys.is_empty() {
        return (0, Vec::new());
    }
    let renames: BTreeMap<String, String> = keys.iter().map(|k| (k.clone(), format!("{MARKER}{k}"))).collect();
    let to = |key: &str| renames.get(key).cloned().unwrap_or_else(|| key.to_string());
    // A union is written by its key (the tool's grouping of an edge's
    // targets, `type_name_in`): its key is its name, so it stays.
    let mut kept: Vec<String> = schema.get("unions").and_then(Value::as_object).map(|map| map.keys().map(|k| format!("unions:{k}")).collect()).unwrap_or_default();

    // A position shows its key's old spelling, unless it already showed
    // another.
    if let Some(positions) = schema.get_mut("positions").and_then(Value::as_object_mut) {
        for (key, position) in positions.iter_mut() {
            if let Some(position) = position.as_object_mut()
                && !position.contains_key("displayName")
            {
                position.insert("displayName".into(), Value::String(key.clone()));
            }
        }
    }
    for registry in ["positions", "narrowBy"] {
        rename_keys(schema.get_mut(registry), &to);
    }
    for registry in ["writableRoots", "createShapes", "updateShapes", "refusals"] {
        if let Some(map) = schema.get(registry).and_then(Value::as_object)
            && registry != "refusals"
        {
            kept.extend(map.keys().filter(|k| !renames.contains_key(*k) && !k.starts_with(MARKER)).map(|k| format!("{registry}:{k}")));
        }
        rename_keys(schema.get_mut(registry), &to);
    }
    if let Some(unions) = schema.get_mut("unions").and_then(Value::as_object_mut) {
        for members in unions.values_mut() {
            rename_strings(members, &to);
        }
    }
    for registry in ["refinements", "selectedMembers", "selectedBy", "unselected"] {
        rename_keys(schema.get_mut(registry), &|key| refinement_key_renamed(key, &to));
    }
    for registry in ["refinements", "selectedMembers"] {
        if let Some(map) = schema.get_mut(registry).and_then(Value::as_object_mut) {
            for value in map.values_mut() {
                rename_strings(value, &to);
            }
        }
    }
    if let Some(map) = schema.get_mut("unselected").and_then(Value::as_object_mut) {
        for value in map.values_mut() {
            rename_strings(value, &to);
        }
    }
    rename_keys(schema.get_mut("genericLandings"), &|key| generic_landing_key_renamed(key, &to));
    if let Some(map) = schema.get_mut("genericLandings").and_then(Value::as_object_mut) {
        for value in map.values_mut() {
            rename_strings(value, &to);
        }
    }
    for registry in ["collections", "positions", "writableRoots", "createShapes", "updateShapes", "refusals"] {
        if let Some(value) = schema.get_mut(registry) {
            rename_references(value, &to);
        }
    }
    (renames.len(), kept)
}

fn rename_keys(map: Option<&mut Value>, to: &dyn Fn(&str) -> String) {
    let Some(Value::Object(map)) = map else { return };
    let renamed: Map<String, Value> = std::mem::take(map).into_iter().map(|(k, v)| (to(&k), v)).collect();
    *map = renamed;
}

/// A string, or each string of a list, renamed.
fn rename_strings(value: &mut Value, to: &dyn Fn(&str) -> String) {
    match value {
        Value::String(s) => *s = to(s),
        Value::Array(items) => items.iter_mut().for_each(|item| rename_strings(item, to)),
        _ => {}
    }
}

/// Every place inside a schema's entries that names a type by its key: an
/// edge's or a collection's target, a written root's position, a required
/// edge's origin, a field's record type.
fn rename_references(value: &mut Value, to: &dyn Fn(&str) -> String) {
    match value {
        Value::Object(members) => {
            let kind = members.get("kind").and_then(Value::as_str).map(str::to_string);
            for (name, member) in members.iter_mut() {
                let names_a_type = matches!(name.as_str(), "target" | "from")
                    || (name == "position" && kind.as_deref() != Some("union"))
                    || (name == "union" && kind.as_deref() == Some("union"));
                match member {
                    Value::String(s) if names_a_type => *s = to(s),
                    _ => rename_references(member, to),
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(|item| rename_references(item, to)),
        _ => {}
    }
}

fn refinement_key_renamed(key: &str, to: &dyn Fn(&str) -> String) -> String {
    match serde_json::from_str::<(String, Value)>(key) {
        Ok((type_, filter)) => serde_json::to_string(&(to(&type_), filter)).unwrap_or_else(|_| key.to_string()),
        Err(_) => key.to_string(),
    }
}

fn generic_landing_key_renamed(key: &str, to: &dyn Fn(&str) -> String) -> String {
    match serde_json::from_str::<(String, String, Vec<String>)>(key) {
        Ok((tag, target, values)) => serde_json::to_string(&(tag, to(&target), values)).unwrap_or_else(|_| key.to_string()),
        Err(_) => key.to_string(),
    }
}

/// The feature's hook: a check's sweep, reported. With `LF_KEY_SWEEP_OUT`
/// set, each line is appended to that file and the check goes on (the
/// work list); otherwise a fault fails the check's test.
#[cfg(feature = "key-sweep")]
pub(crate) fn report(source: &str, catalog: &CatalogSnapshot, options: CheckOptions) {
    use std::io::Write;
    let found = sweep(source, catalog, options);
    let test = std::thread::current().name().unwrap_or("?").to_string();
    let binary = std::env::current_exe().ok().and_then(|p| p.file_stem().map(|s| s.to_string_lossy().into_owned())).unwrap_or_default();
    let binary = binary.rsplit_once('-').map_or(binary.as_str(), |(name, _)| name).to_string();
    let mut lines = vec![format!(
        "{} {binary}::{test} edits={} shared={} suggestions={}",
        if found.reached { "SWEPT" } else { "UNREACHED" },
        found.edits_applied,
        found.shared_checks,
        found.shared_suggestions
    )];
    lines.extend(found.kept.iter().map(|key| format!("KEPT {binary}::{test} {key}")));
    lines.extend(found.failures.iter().map(|failure| format!("FAIL {binary}::{test} {failure}")));
    match std::env::var_os("LF_KEY_SWEEP_OUT") {
        Some(path) => {
            if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
                let _ = file.write_all((lines.join("\n") + "\n").as_bytes());
            }
        }
        None => assert!(found.failures.is_empty(), "key sweep: {}", found.failures.join("\n")),
    }
}
