//! `listen-fire upgrade`: the project's movement files rewritten into the language of
//! this release, by the Rust checker's own fixes (the
//! loop of lf-platform's packages/legacy-lang/checker/upgrade.ts). Check, take the fixes that do
//! not overlap, apply them, check again, until nothing fixable is left. Only
//! fixes marked safe are applied unless `--all`; the rest are listed with their
//! rewrite. Only the rewritten spans change, so comments and layout survive.
//! The pin moves only when nothing is left to fix and no warning says the
//! rewrite may have changed what the program does, unless `--all`. The loop
//! runs over the whole project, not file by file: an importer is checked
//! through the library it imports, so a library's rewrite changes what its
//! importers report, and one call settles them all.

use std::io::Write;
use std::path::Path;

use movement_checker::host::native::NativeZones;
use movement_checker::{CheckOptions, Diagnostic, Severity};
use movement_parser::catalog::types::CatalogSnapshot;
use movement_parser::util::form::{external_text, read_json_text};
use serde_json::Value;

use crate::check::{Opened, open_checking, parse};
use crate::json::Js;
use crate::movements_slot::{self, WriteError, Written};
use crate::project::{PROJECT_FILE, Project};
use crate::sources::{MOVEMENT_EXTENSION, MovementFile};
use movement_parser::version::LANGUAGE_VERSION;

/// One pass per level of fix nesting; a well-behaved upgrade settles in a few.
const MAX_PASSES: usize = 16;

type Loc = (u64, u64);

struct Edit {
    start: Loc,
    end: Loc,
    text: String,
}

struct Fix {
    edits: Vec<Edit>,
    safe: bool,
    /// The edits as JSON, the identity two diagnostics offering one repair share.
    key: Value,
}

impl Fix {
    fn of(diagnostic: &Diagnostic) -> Option<Fix> {
        let fix = diagnostic.fix.as_ref()?;
        let loc = |v: &Value| Some((v.get("line")?.as_u64()?, v.get("col")?.as_u64()?));
        let edits_json = fix.get("edits")?;
        let edits = edits_json
            .as_array()?
            .iter()
            .map(|e| Some(Edit { start: loc(e.get("span")?.get("start")?)?, end: loc(e.get("span")?.get("end")?)?, text: external_text(e.get("text")?.as_str()?).into_owned() }))
            .collect::<Option<Vec<_>>>()?;
        Some(Fix { edits, safe: fix.get("safe") == Some(&Value::Bool(true)), key: edits_json.clone() })
    }

    fn extent(&self) -> (Loc, Loc) {
        let start = self.edits.iter().map(|e| e.start).min().unwrap_or((0, 0));
        let end = self.edits.iter().map(|e| e.end).max().unwrap_or((0, 0));
        (start, end)
    }
}

/// Two edits touch the same text, or insert at the same place (their order would be a guess).
fn edits_overlap(a: &Edit, b: &Edit) -> bool {
    if (a.start == a.end || b.start == b.end) && a.start == b.start {
        return true;
    }
    a.start < b.end && b.start < a.end
}

/// A diagnostic that stands between a text and the target version: an
/// error, or an upgrade note with a rewrite to take. An upgrade note with no
/// rewrite says what changed meaning: it is listed, and holds the pin until
/// the author has checked it (`--all`).
fn stands(d: &Diagnostic) -> bool {
    d.is_error() || (d.upgrade == Some(true) && d.fix.is_some())
}

fn is_note(d: &Diagnostic) -> bool {
    d.upgrade == Some(true) && d.fix.is_none()
}

fn fixes_to_apply(diagnostics: &[Diagnostic], all: bool) -> Vec<Fix> {
    let mut offered: Vec<Fix> = diagnostics
        .iter()
        .filter(|d| stands(d))
        .filter_map(Fix::of)
        .filter(|fix| !fix.edits.is_empty() && (all || fix.safe))
        .collect();
    // Outermost first: earliest start, then widest.
    offered.sort_by(|a, b| {
        let (x, y) = (a.extent(), b.extent());
        x.0.cmp(&y.0).then(y.1.cmp(&x.1))
    });
    let mut taken: Vec<Fix> = Vec::new();
    for fix in offered {
        if taken.iter().any(|t| t.key == fix.key) {
            continue;
        }
        if taken.iter().any(|t| t.edits.iter().any(|a| fix.edits.iter().any(|b| edits_overlap(a, b)))) {
            continue;
        }
        taken.push(fix);
    }
    taken
}

/// The edits applied the way `applyFix` applies them: columns count UTF-16 code units.
fn apply(source: &str, fixes: &[Fix]) -> String {
    let units: Vec<u16> = source.encode_utf16().collect();
    let mut line_starts = vec![0usize];
    for (i, u) in units.iter().enumerate() {
        if *u == u16::from(b'\n') {
            line_starts.push(i + 1);
        }
    }
    let offset = |(line, col): Loc| {
        let base = line_starts.get((line as usize).wrapping_sub(1)).copied().unwrap_or(units.len());
        (base + col as usize).saturating_sub(1)
    };
    let mut edits: Vec<&Edit> = fixes.iter().flat_map(|f| f.edits.iter()).collect();
    // Back to front, so an edit never shifts the offsets of one still to apply.
    edits.sort_by_key(|e| std::cmp::Reverse(offset(e.start)));
    let mut result = units.clone();
    for edit in edits {
        let (from, to) = (offset(edit.start).min(result.len()), offset(edit.end).min(result.len()));
        result.splice(from..to.max(from), edit.text.encode_utf16());
    }
    String::from_utf16_lossy(&result)
}

/// Every diagnostic a check of `source` reports, as a move up from `from_pin`
/// when given.
fn check_text(source: &str, catalog: &CatalogSnapshot, from_pin: Option<&str>) -> Vec<Diagnostic> {
    let parse_refusal = |message: String, line: usize, col: usize| {
        let at = movement_parser::ast::Loc { line, col };
        vec![Diagnostic::error("MOV_PARSE", message, movement_parser::ast::Span { start: at, end: at })]
    };
    if let Err(refused) = parse(source) {
        return parse_refusal(refused.message, refused.line, refused.column);
    }
    let options = CheckOptions { upgrading_from: from_pin, limiting_function: None, zones: &NativeZones };
    match movement_checker::check_source(source, catalog, options) {
        Ok(diagnostics) => diagnostics,
        Err(refusal) => parse_refusal(refusal.message, refusal.loc.line, refusal.loc.col),
    }
}

struct Upgraded {
    source: String,
    /// What stands between the text and this release (`stands`).
    remaining: Vec<Diagnostic>,
    /// Upgrade notes with nothing to rewrite: each says a construct may now
    /// behave otherwise, and holds the pin until checked.
    notes: Vec<Diagnostic>,
    settled: bool,
}

impl Upgraded {
    fn of(source: String, diagnostics: Vec<Diagnostic>, settled: bool) -> Self {
        let (remaining, rest): (Vec<_>, Vec<_>) = diagnostics.into_iter().partition(stands);
        Upgraded { source, remaining, notes: rest.into_iter().filter(is_note).collect(), settled }
    }
}

fn upgrade_source(source: &str, catalog: &CatalogSnapshot, all: bool, from_pin: &str) -> Upgraded {
    let mut text = source.to_string();
    for _ in 0..MAX_PASSES {
        let diagnostics = check_text(&text, catalog, Some(from_pin));
        let fixes = fixes_to_apply(&diagnostics, all);
        let rewritten = apply(&text, &fixes);
        // A fix that rewrites to the same text would loop forever.
        if fixes.is_empty() || rewritten == text {
            return Upgraded::of(text, diagnostics, true);
        }
        text = rewritten;
    }
    let diagnostics = check_text(&text, catalog, Some(from_pin));
    Upgraded::of(text, diagnostics, false)
}

/// A unified diff of two texts, by line; empty when they are the same.
fn unified_diff(before: &str, after: &str, path: &str) -> String {
    if before == after {
        return String::new();
    }
    let lines_of = |text: &str| text.strip_suffix('\n').unwrap_or(text).split('\n').map(str::to_string).collect::<Vec<_>>();
    let (a, b) = (lines_of(before), lines_of(after));
    let context = 3usize;
    let mut lcs = vec![vec![0usize; b.len() + 1]; a.len() + 1];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            lcs[i][j] = if a[i] == b[j] { lcs[i + 1][j + 1] + 1 } else { lcs[i + 1][j].max(lcs[i][j + 1]) };
        }
    }
    // (kind, text, lines of a before it, lines of b before it)
    let mut lines: Vec<(char, &str, usize, usize)> = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < a.len() || j < b.len() {
        if i < a.len() && j < b.len() && a[i] == b[j] {
            lines.push((' ', &a[i], i, j));
            i += 1;
            j += 1;
        } else if i < a.len() && (j == b.len() || lcs[i + 1][j] >= lcs[i][j + 1]) {
            lines.push(('-', &a[i], i, j));
            i += 1;
        } else {
            lines.push(('+', &b[j], i, j));
            j += 1;
        }
    }
    let shown = path.trim_start_matches('/');
    let mut out = vec![format!("--- a/{shown}"), format!("+++ b/{shown}")];
    let mut k = 0;
    while k < lines.len() {
        if lines[k].0 == ' ' {
            k += 1;
            continue;
        }
        // A hunk: this change and every one within 2×context lines of it.
        let mut last_change = k;
        let mut n = k;
        while n < lines.len() && n - last_change <= 2 * context {
            if lines[n].0 != ' ' {
                last_change = n;
            }
            n += 1;
        }
        let hunk = &lines[k.saturating_sub(context)..(last_change + context + 1).min(lines.len())];
        let a_count = hunk.iter().filter(|l| l.0 != '+').count();
        let b_count = hunk.iter().filter(|l| l.0 != '-').count();
        let first = hunk[0];
        out.push(format!("@@ -{},{a_count} +{},{b_count} @@", first.2 + usize::from(a_count > 0), first.3 + usize::from(b_count > 0)));
        for l in hunk {
            out.push(format!("{}{}", l.0, l.1));
        }
        k = last_change + context + 1;
    }
    out.push(String::new());
    out.join("\n")
}

/// `file:line:col severity CODE message`.
fn listed(shown: &str, d: &Diagnostic) -> String {
    format!("{shown}:{}:{} {} {} {}", d.span.start.line, d.span.start.col, severity_word(d), d.code, external_text(&d.message))
}

fn severity_word(d: &Diagnostic) -> &'static str {
    match d.severity {
        None => "error",
        Some(Severity::Warning) => "warning",
        Some(Severity::Info) => "info",
    }
}

/// `lf.yaml`'s text with its top-level `engine:` line set to `to`, comments
/// and layout kept; none when the line already says it.
fn with_engine_pin(text: &str, to: &str) -> Result<Option<String>, String> {
    let mut lines: Vec<String> = text.split('\n').map(str::to_string).collect();
    let at = lines.iter().position(|l| l.strip_prefix("engine:").is_some()).ok_or("lf.yaml has no top-level `engine:` line to set")?;
    let line = format!("engine: {to}");
    if lines[at].trim_end() == line {
        return Ok(None);
    }
    lines[at] = line;
    Ok(Some(lines.join("\n")))
}

enum PinStep {
    /// The project already pins the current release.
    Current,
    /// The project validates clean under the current release: its `lf.yaml` with the new pin.
    Set(String),
    /// Fixes remain for the author, or warnings that a rewrite may have changed
    /// what the program does: the movements still read as the old release.
    Held { remaining: usize, unchecked: usize },
}

/// The pin moves only when the rewritten project validates clean under the
/// current release; otherwise a later `listen-fire run` would read movements the
/// current release still refuses. It also holds while a warning stands that
/// the program may now do something else, since moving it is what puts the
/// program live under the new meaning; `unchecked` counts those, and is 0 once
/// the author has said (`--all`) they were checked.
fn pin_step(lf_yaml: &str, remaining: usize, unchecked: usize) -> Result<PinStep, String> {
    let Some(repinned) = with_engine_pin(lf_yaml, LANGUAGE_VERSION)? else { return Ok(PinStep::Current) };
    Ok(if remaining == 0 && unchecked == 0 { PinStep::Set(repinned) } else { PinStep::Held { remaining, unchecked } })
}

pub async fn run(project: &Project, options: UpgradeOptions<'_>, out: &mut impl Write) -> Result<i32, String> {
    let io = |e: std::io::Error| e.to_string();
    let mut checking = match open_checking(project, options.store).await? {
        Opened::MissingCredentials(missing) => {
            for m in &missing {
                writeln!(out, "{}", crate::check::missing_line(m)).map_err(io)?;
            }
            writeln!(out, "{} error(s)", missing.len()).map_err(io)?;
            return Ok(1);
        }
        Opened::Ready(checking) => checking,
    };
    let load = |catalog: &Js| CatalogSnapshot::load(&read_json_text(&catalog.to_json())).map_err(|e| format!("the catalog does not load: {e}"));
    let mut held = checking.catalog.to_json();
    let mut catalog = load(&checking.catalog)?;
    let store = movements_slot::of_project(project, &std::env::vars().collect::<Vec<_>>())?;
    let originals = checking.files.clone();
    // The catalog carries every file's text, and an importer is checked
    // through the library it imports: a library's rewrite can clear (or
    // raise) what its importers report. So the whole project is upgraded
    // again, against the catalog holding each file's rewritten text, until
    // a round rewrites nothing; only then is anything written.
    let mut seen: Vec<Vec<String>> = vec![texts_of(&checking.files)];
    let results = loop {
        let mut results = Vec::with_capacity(checking.files.len());
        for file in &checking.files.clone() {
            let mut result = upgrade_source(&file.source, &catalog, options.all, &project.engine);
            // A rewrite walks hops the files did not (a listen's table, narrowed by
            // its WHERE): the catalog is narrowed by them too, and the file upgraded
            // again against it, until the narrowing settles.
            for _ in 0..MAX_PASSES {
                // A rewrite the catalog was not narrowed for is withheld, and says
                // the traversal it would walk: the catalog is narrowed by it too.
                let unchecked: String = result.remaining.iter().filter_map(|d| d.walks.as_deref()).map(|path| format!("\nlisten to {path} fire __upgrade_probe__\n")).collect();
                if result.source == file.source && unchecked.is_empty() {
                    break;
                }
                let rewritten = MovementFile { source: format!("{}{unchecked}", result.source), version: None, ..file.clone() };
                let narrowed = crate::check::catalog_with(&mut checking, &[rewritten]).await?;
                if narrowed.to_json() == held {
                    break;
                }
                held = narrowed.to_json();
                catalog = load(&narrowed)?;
                result = upgrade_source(&file.source, &catalog, options.all, &project.engine);
            }
            results.push(result);
        }
        let round: Vec<String> = results.iter().map(|r| r.source.clone()).collect();
        let moving = || checking.files.iter().zip(&round).filter(|(file, text)| file.source != **text).map(|(file, _)| relative(&project.root, &file.path)).collect::<Vec<_>>().join(", ");
        match after_round(&seen, &round) {
            Round::Settled => break results,
            Round::Again => {}
            Round::Cycle => return Err(format!("the upgrade did not settle: its rewrites of {} come back to a text they already had (a bug; please report it); nothing written", moving())),
            Round::Unbounded => return Err(format!("the upgrade did not settle: {} still changed after {MAX_PASSES} rounds over the project (a bug; please report it); nothing written", moving())),
        }
        for (file, text) in checking.files.iter_mut().zip(round.iter()) {
            file.source.clone_from(text);
        }
        seen.push(round);
        let refreshed = crate::check::catalog_with(&mut checking, &[]).await?;
        held = refreshed.to_json();
        catalog = load(&refreshed)?;
    };
    let (mut changed, mut left, mut warned) = (0usize, 0usize, 0usize);
    for (file, result) in originals.iter().zip(results) {
        let shown = relative(&project.root, &file.path);
        if result.source != file.source {
            if options.check_only {
                changed += 1;
                writeln!(out, "{}", unified_diff(&file.source, &result.source, &shown).trim_end()).map_err(io)?;
            } else {
                // Written at the version listen-fire read, so a file edited since is reported, not overwritten.
                match store.write(&format!("{}{MOVEMENT_EXTENSION}", file.name), &result.source, file.version.as_deref()) {
                    Ok(Written::Written { .. }) => changed += 1,
                    Ok(Written::Conflict { .. }) => {
                        left += 1;
                        writeln!(out, "{shown}: changed since listen-fire read it; nothing written (run `listen-fire upgrade` again)").map_err(io)?;
                    }
                    Err(refused @ WriteError::ReadOnly { .. }) => {
                        eprintln!("listen-fire: {}", refused.refusal());
                        return Ok(2);
                    }
                    Err(WriteError::Failed(message)) => return Err(message),
                }
            }
        }
        for d in &result.remaining {
            left += 1;
            writeln!(out, "{}", listed(&shown, d)).map_err(io)?;
            // A fix not proved to keep the meaning: shown, applied only with --all.
            if let Some(fix) = Fix::of(d).filter(|f| !f.edits.is_empty()) {
                let texts: Vec<String> = fix.edits.iter().map(|e| serde_json::to_string(&e.text).unwrap_or_default()).collect();
                writeln!(out, "  fix (not applied, may change meaning; --all applies it): {}", texts.join(", ")).map_err(io)?;
            }
        }
        for d in &result.notes {
            writeln!(out, "{}", listed(&shown, d)).map_err(io)?;
            if !options.all {
                warned += 1;
                writeln!(out, "  holds the pin: check it as the message says; `listen-fire upgrade --all` moves the pin once it is checked").map_err(io)?;
            }
        }
        if !result.settled {
            left += 1;
            writeln!(out, "{shown}: the rewrite did not settle — a fix keeps rewriting its own output (a bug; please report it)").map_err(io)?;
        }
    }
    let pin_file = project.root.join(PROJECT_FILE);
    let pinned = std::fs::read_to_string(&pin_file).map_err(|e| format!("{}: {e}", pin_file.display()))?;
    match pin_step(&pinned, left, warned)? {
        PinStep::Current => {}
        PinStep::Set(_) if options.check_only => {
            writeln!(out, "{PROJECT_FILE}: would set engine: {LANGUAGE_VERSION} (the pin is {})", project.engine).map_err(io)?;
        }
        PinStep::Set(repinned) => {
            std::fs::write(&pin_file, repinned).map_err(|e| format!("{}: {e}", pin_file.display()))?;
            writeln!(out, "{PROJECT_FILE}: engine: {LANGUAGE_VERSION} (was {})", project.engine).map_err(io)?;
        }
        PinStep::Held { remaining, unchecked } => {
            let fixes = format!("until the {remaining} remaining diagnostic(s) are fixed; run `listen-fire upgrade` again");
            let checks = format!("until the {unchecked} warning(s) are checked: a rewrite may have changed what the program does, and `listen-fire upgrade --all` moves the pin once they are checked");
            let held = match (remaining, unchecked) {
                (_, 0) => fixes,
                (0, _) => checks,
                _ => format!("{fixes}, then {checks}"),
            };
            writeln!(out, "{PROJECT_FILE}: engine: left at {} {held}", project.engine).map_err(io)?;
        }
    }
    let verb = if options.check_only { "would be rewritten" } else { "rewritten" };
    let to_check = if warned > 0 { format!(", {warned} warning(s) to check") } else { String::new() };
    writeln!(out, "{} file(s), {changed} {verb}, {left} left to change by hand{to_check}", checking.files.len()).map_err(io)?;
    Ok(if left > 0 || warned > 0 || (options.check_only && changed > 0) { 1 } else { 0 })
}

pub struct UpgradeOptions<'a> {
    pub check_only: bool,
    pub all: bool,
    /// The project's store: the tenant the modules are told while the project is read, and the module state
    /// they may read (`crate::check::CheckingIn`).
    pub store: &'a crate::check::StoreOf,
}

/// What a round over the whole project says, given the project's texts
/// before each round so far (`seen`, the last the texts it started from) and
/// the texts it produced.
#[derive(Debug, PartialEq)]
enum Round {
    /// Nothing changed: the fixed point.
    Settled,
    /// Something changed: another round, against the catalog holding it.
    Again,
    /// The texts are ones an earlier round started from: rounds would cycle.
    Cycle,
    /// Still changing after `MAX_PASSES` rounds.
    Unbounded,
}

fn after_round(seen: &[Vec<String>], round: &[String]) -> Round {
    if seen.last().is_some_and(|last| last == round) {
        Round::Settled
    } else if seen.iter().any(|earlier| earlier == round) {
        Round::Cycle
    } else if seen.len() > MAX_PASSES {
        Round::Unbounded
    } else {
        Round::Again
    }
}

fn texts_of(files: &[MovementFile]) -> Vec<String> {
    files.iter().map(|f| f.source.clone()).collect()
}

fn relative(root: &Path, path: &Path) -> String {
    path.strip_prefix(root).unwrap_or(path).to_string_lossy().into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pin_is_set_on_the_engine_line_and_nothing_else_moves() {
        let text = "# the project\nengine: 0.12.13\nmovements: movements\n";
        assert_eq!(with_engine_pin(text, "0.13.0").unwrap().unwrap(), "# the project\nengine: 0.13.0\nmovements: movements\n");
        assert_eq!(with_engine_pin("engine: 0.13.0\n", "0.13.0").unwrap(), None);
        assert!(with_engine_pin("movements: m\n", "0.13.0").is_err());
    }

    #[test]
    fn the_pin_moves_only_when_nothing_is_left_to_fix() {
        let old = "engine: 0.11.0\nmovements: m\n";
        let PinStep::Set(text) = pin_step(old, 0, 0).unwrap() else { panic!("a clean project is repinned") };
        assert_eq!(text, format!("engine: {LANGUAGE_VERSION}\nmovements: m\n"));
        assert!(matches!(pin_step(old, 3, 0).unwrap(), PinStep::Held { remaining: 3, unchecked: 0 }));
        assert!(matches!(pin_step(&text, 3, 0).unwrap(), PinStep::Current));
    }

    #[test]
    fn the_pin_is_held_while_a_warning_is_unchecked() {
        let old = "engine: 0.11.0\nmovements: m\n";
        assert!(matches!(pin_step(old, 0, 2).unwrap(), PinStep::Held { remaining: 0, unchecked: 2 }));
        assert!(matches!(pin_step(old, 1, 2).unwrap(), PinStep::Held { remaining: 1, unchecked: 2 }));
    }

    const CATALOG: &str = r#"{"adapters":{
      "crm":{"canFire":false,"constructionArgs":[],"schemas":{"":{"positions":{
        "Person":{"properties":{"Email":"text"},"edges":{}}},
        "collections":{"People":{"target":"Person"}},"writableRoots":{}}}},
      "mail":{"canFire":false,"constructionArgs":[],"schemas":{"":{"positions":{
        "Message":{"properties":{"To":"text","From":"text","Sent":"text"},"edges":{
          "Replies":{"target":"Message","listenable":true,"sequenced":"chronological","identity":"Sent"}}}},
        "collections":{"Messages":{"target":"Message"}},
        "writableRoots":{"Message":{"fields":{"To":"text"},"resultShape":{"externalId":"text"}}}}}}
    },"credentials":{},"plugins":{}}"#;

    #[test]
    fn a_fixless_upgrade_note_is_listed_and_holds_the_pin() {
        let source = "import { crm as crm_module, mail as mail_module } from adapters\ncrm = connect crm_module\nmail = connect mail_module\nfunction go(t: <text>) {\n  founder = only(crm-[:People]->)\n  m = write mail-[:Messages]-> { To: t }\n  r = await m-[x:Replies WHERE x.From == founder?.Email]->\n}\n";
        let catalog = CatalogSnapshot::load(CATALOG).unwrap();
        let upgraded = upgrade_source(source, &catalog, false, "0.12.13");
        assert_eq!(upgraded.source, source);
        assert!(upgraded.remaining.is_empty(), "{:?}", upgraded.remaining);
        let notes: Vec<String> = upgraded.notes.iter().map(|d| listed("go.mvt", d)).collect();
        // Two notes, neither with a rewrite: the WHERE's captured value, and
        // the wait no `sleep` races.
        assert_eq!(notes.len(), 2, "{notes:?}");
        assert!(notes.iter().any(|n| n.starts_with("go.mvt:7:13 warning MOV_AWAIT_VALUE_CAPTURED 'founder?.Email' in this wait's WHERE is read once")), "{notes:?}");
        assert!(notes.iter().any(|n| n.starts_with("go.mvt:7:7 warning MOV_AWAIT_MAY_HANG 'await m-[x:Replies WHERE x.From == founder?.Email]->' is not in a `race` with a `sleep`")), "{notes:?}");
        assert!(matches!(pin_step("engine: 0.12.13\n", upgraded.remaining.len(), upgraded.notes.len()).unwrap(), PinStep::Held { remaining: 0, unchecked: 2 }));
        assert!(matches!(pin_step("engine: 0.12.13\n", upgraded.remaining.len(), 0).unwrap(), PinStep::Set(_)));
        // Under this release's own pin there is nothing to say.
        assert!(upgrade_source(source, &catalog, false, LANGUAGE_VERSION).notes.is_empty());
    }

    const SLACK: &str = r#"{"adapters":{
      "slack":{"canFire":true,"constructionArgs":[],"listensLimitedBefore":"0.16.0",
        "schemas":{"":{"positions":{"Message":{"properties":{"Channel":"text",
          "User Email":{"kind":"maybeAbsent","of":{"kind":"branded","of":"text","brands":["claim:email/address"]}},
          "Sent By This App":"boolean"},"edges":{}}},
          "collections":{"Messages":{"target":"Message","listenable":true,"delivery":"connection"}},"writableRoots":{}}}}
    },"credentials":{},"plugins":{}}"#;

    /// A Slack listen a host may have limited to registered senders is open
    /// under 0.16: `lf` names no function that limits it, so the note has no
    /// rewrite, and it holds the pin until the author has checked it.
    #[test]
    fn an_open_listen_holds_the_pin_until_all() {
        let source = "import { slack } from adapters\ns = connect slack\nfunction f(m: <s-[:Message]->>) {\n  return m.Channel\n}\nlisten to s-[m:Messages WHERE m.Channel == \"C1\"]-> fire f\n";
        let catalog = CatalogSnapshot::load(SLACK).unwrap();
        for all in [false, true] {
            let upgraded = upgrade_source(source, &catalog, all, "0.15.3");
            assert_eq!(upgraded.source, source, "nothing is inserted (all: {all})");
            assert!(upgraded.remaining.is_empty(), "{:?}", upgraded.remaining);
            let notes: Vec<String> = upgraded.notes.iter().map(|d| listed("intake.mvt", d)).collect();
            assert_eq!(notes.len(), 1, "{notes:?}");
            assert!(notes[0].starts_with("intake.mvt:6:11 warning MOV_LISTEN_NOW_OPEN before 0.16.0 a host may have let only registered senders set this listen off"), "{notes:?}");
            assert!(notes[0].contains("`NOT m.`Sent By This App``"), "{notes:?}");
        }
        let upgraded = upgrade_source(source, &catalog, false, "0.15.3");
        assert!(matches!(pin_step("engine: 0.14.0\n", upgraded.remaining.len(), upgraded.notes.len()).unwrap(), PinStep::Held { remaining: 0, unchecked: 1 }));
        // `--all` counts no note as unchecked.
        assert!(matches!(pin_step("engine: 0.14.0\n", upgraded.remaining.len(), 0).unwrap(), PinStep::Set(_)));
        assert!(upgrade_source(source, &catalog, false, "0.16.0").notes.is_empty(), "a file written under 0.16 is told nothing");
    }

    const GH: &str = r#"{"adapters":{
      "gh":{"canFire":true,"constructionArgs":[],
        "listenSettingsBecome":{"path":["Notifications"],"aliases":["n"],"paramFrom":"Notification",
          "keys":{"events":{"hop":0,"field":"Reason","op":"in"}}},
        "schemas":{"":{"positions":{"Notification":{"properties":{"Reason":"text"},"edges":{}}},
          "collections":{"Notifications":{"target":"Notification","listenable":true,"identity":"Id","delivery":"polled","pollEverySeconds":60}},
          "writableRoots":{}}}}
    },"credentials":{},"plugins":{}}"#;

    const SETTINGS: &str = "import { gh as gh_module } from adapters\ngh = connect gh_module\nfunction triage(n: <gh-[:Notification]->>) {\n  return n.Reason\n}\n\n# Mentions and assignments.\nlisten to gh { events: [\"mention\", \"assign\"] } fire triage\n";

    #[test]
    fn a_settings_listen_and_its_parameter_are_rewritten_and_a_second_pass_changes_nothing() {
        let catalog = CatalogSnapshot::load(GH).unwrap();
        let upgraded = upgrade_source(SETTINGS, &catalog, false, "0.12.13");
        assert!(upgraded.remaining.is_empty(), "{:?}", upgraded.remaining);
        let traversal = "listen to gh-[n:Notifications WHERE n.Reason IN [\"mention\", \"assign\"]]-> fire triage";
        assert_eq!(
            upgraded.source,
            SETTINGS.replace("<gh-[:Notification]->>", "<gh-[:Notifications]->>").replace("listen to gh { events: [\"mention\", \"assign\"] } fire triage", traversal)
        );
        assert_eq!(upgrade_source(&upgraded.source, &catalog, false, "0.12.13").source, upgraded.source);
    }

    /// A file pinned to this release that still holds a settings listen
    /// (written by hand, or pinned by an edit): its refusal is an error, and
    /// the error's rewrite is applied as it is from an older pin.
    #[test]
    fn a_settings_listen_under_this_releases_pin_is_rewritten() {
        let catalog = CatalogSnapshot::load(GH).unwrap();
        let held = check_text(SETTINGS, &catalog, Some(LANGUAGE_VERSION));
        assert!(held.iter().any(|d| d.code == "MOV_LISTEN_SETTINGS_RETIRED" && d.is_error()), "{held:?}");
        let upgraded = upgrade_source(SETTINGS, &catalog, false, LANGUAGE_VERSION);
        assert!(upgraded.remaining.is_empty(), "{:?}", upgraded.remaining);
        assert!(upgraded.source.contains("listen to gh-[n:Notifications WHERE n.Reason IN [\"mention\", \"assign\"]]-> fire triage\n"), "{}", upgraded.source);
    }

    #[test]
    fn two_settings_listens_firing_one_function_settle_and_its_parameter_is_edited_once() {
        let catalog = CatalogSnapshot::load(GH).unwrap();
        let source = format!("{SETTINGS}listen to gh {{ events: [\"review_requested\"] }} fire triage\n");
        let upgraded = upgrade_source(&source, &catalog, false, "0.12.13");
        assert!(upgraded.settled);
        assert!(upgraded.remaining.is_empty(), "{:?}", upgraded.remaining);
        assert_eq!(upgraded.source.matches("<gh-[:Notifications]->>").count(), 1, "{}", upgraded.source);
        assert!(upgraded.source.contains("listen to gh-[n:Notifications WHERE n.Reason IN [\"mention\", \"assign\"]]-> fire triage\n"), "{}", upgraded.source);
        assert!(upgraded.source.contains("listen to gh-[n:Notifications WHERE n.Reason IN [\"review_requested\"]]-> fire triage\n"), "{}", upgraded.source);
        assert_eq!(upgrade_source(&upgraded.source, &catalog, false, "0.12.13").source, upgraded.source);
    }

    #[test]
    fn a_settings_rewrite_that_changes_meaning_holds_the_pin_until_all() {
        let catalog = CatalogSnapshot::load(GH).unwrap();
        let source = SETTINGS.replace("] }", "], suppress_self: true }");
        let held = upgrade_source(&source, &catalog, false, "0.12.13");
        assert_eq!(held.source, source);
        assert_eq!(held.remaining.iter().map(|d| d.code.as_str()).collect::<Vec<_>>(), ["MOV_LISTEN_SETTINGS_RETIRED"]);
        let all = upgrade_source(&source, &catalog, true, "0.12.13");
        assert!(all.remaining.is_empty(), "{:?}", all.remaining);
        assert!(all.source.contains("listen to gh-[n:Notifications WHERE n.Reason IN [\"mention\", \"assign\"]]-> fire triage\n"), "{}", all.source);
        // A key the module does not map has no rewrite at all: listed, holding the pin.
        let unmapped = upgrade_source(&SETTINGS.replace("] }", "], participating: true }"), &catalog, true, "0.12.13");
        assert_eq!(unmapped.remaining.len(), 1, "{:?}", unmapped.remaining);
        assert!(unmapped.remaining[0].fix.is_none());
    }

    #[test]
    fn an_upgrade_note_with_a_rewrite_stands_and_one_without_is_only_listed() {
        let at = movement_parser::ast::Loc { line: 1, col: 1 };
        let span = movement_parser::ast::Span { start: at, end: at };
        let note = Diagnostic { severity: Some(Severity::Warning), upgrade: Some(true), ..Diagnostic::error("MOV_X", "x", span) };
        assert!(!stands(&note) && is_note(&note));
        let fixable = Diagnostic { fix: Some(serde_json::json!({ "edits": [] })), ..note.clone() };
        assert!(stands(&fixable) && !is_note(&fixable));
        assert!(stands(&Diagnostic::error("MOV_X", "x", span)));
    }

    #[test]
    fn rounds_over_the_project_stop_at_a_fixed_point_and_refuse_a_cycle_or_no_end() {
        let texts = |t: &[&str]| t.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let start = texts(&["lib v1", "caller"]);
        let next = texts(&["lib v2", "caller"]);
        assert_eq!(after_round(&[start.clone()], &next), Round::Again);
        assert_eq!(after_round(&[start.clone(), next.clone()], &next), Round::Settled);
        assert_eq!(after_round(&[start.clone(), next.clone()], &start), Round::Cycle);
        let many: Vec<Vec<String>> = (0..=MAX_PASSES).map(|n| texts(&[&format!("lib v{n}")])).collect();
        assert_eq!(after_round(&many, &texts(&["lib, once more"])), Round::Unbounded);
    }

    #[test]
    fn a_diff_marks_the_changed_line_with_context() {
        let diff = unified_diff("a\nb\nc\n", "a\nB\nc\n", "x.mvt");
        assert_eq!(diff, "--- a/x.mvt\n+++ b/x.mvt\n@@ -1,3 +1,3 @@\n a\n-b\n+B\n c\n");
    }

    #[test]
    fn edits_apply_by_utf16_columns_back_to_front() {
        let fix = |l, c0, c1, t: &str| Fix { edits: vec![Edit { start: (l, c0), end: (l, c1), text: t.into() }], safe: true, key: Value::Null };
        // "é😀" is 3 UTF-16 units; the edit after it starts at column 4.
        assert_eq!(apply("é😀xy\nz", &[fix(1, 4, 5, "X"), fix(2, 1, 1, ">")]), "é😀Xy\n>z");
    }

    const STORE: &str = r#"{"adapters":{
      "store":{"canFire":false,"constructionArgs":[],"schemas":{"":{"positions":{
        "Table":{"properties":{"Name":"text"},"edges":{}}},
        "collections":{"Tables":{"target":"Table"}},"writableRoots":{}}}}
    },"credentials":{},"plugins":{}}"#;

    /// A field written bare on the left of `IN` in a hop with no alias draws
    /// one finding, the walk field's: its fix names the hop and reads the
    /// field through it, which is the shape `IN` keeps, clean in one pass.
    #[test]
    fn a_bare_field_in_an_unaliased_hop_is_read_through_an_alias_and_keeps_in() {
        let catalog = CatalogSnapshot::load(STORE).unwrap();
        let source = "import { store } from adapters\ns = connect store\n\nfunction f() {\n  return count(s-[:Tables WHERE Name IN [\"Won\", \"Lost\"]]->)\n}\n";
        let found: Vec<Diagnostic> = check_text(source, &catalog, Some("0.16.5")).into_iter().filter(stands).collect();
        assert_eq!(found.len(), 1, "{found:#?}");
        let upgraded = upgrade_source(source, &catalog, false, "0.16.5");
        assert_eq!(upgraded.source, source.replace("[:Tables WHERE Name", "[t:Tables WHERE t.Name"));
        assert!(upgraded.remaining.is_empty(), "{:?}", upgraded.remaining);
        assert_eq!(rounds(source, &catalog, false), 1);
    }

    /// `lazy` is replaced by hand: even `--all` rewrites none of it, and each
    /// stands, holding the pin (`pin_step`).
    #[test]
    fn lazy_is_left_for_the_author_and_holds_the_pin() {
        let catalog = CatalogSnapshot::load(STORE).unwrap();
        let source = "import { store } from adapters\ns = connect store\n\nfunction kept() {\n  return lazy s-[t:Tables]->\n}\n\nfunction lz() {\n  tables = lazy s-[t:Tables]->\n  g = node { tabs: lazy s-[t:Tables]-> }\n  return { n: count(tables), m: count(g-[:tabs]->) }\n}\n";
        let upgraded = upgrade_source(source, &catalog, true, "0.13.0");
        assert_eq!(upgraded.source, source);
        assert_eq!(upgraded.remaining.iter().map(|d| d.code.as_str()).collect::<Vec<_>>(), ["MOV_LAZY_RETIRED"; 3]);
    }

    /// A walk word retired in 0.15 (`LOWER`) is rewritten to the everyday
    /// spelling unasked: the rewrite reads into the same predicate.
    #[test]
    fn a_walk_word_is_respelled_as_outside_the_brackets() {
        let catalog = CatalogSnapshot::load(STORE).unwrap();
        let source = "import { store } from adapters\ns = connect store\n\nfunction f() {\n  return count(s-[t:Tables WHERE LOWER(t.Name) == \"a\" AND EXISTS(t.Name)]->)\n}\n";
        let upgraded = upgrade_source(source, &catalog, false, "0.14.0");
        assert_eq!(upgraded.source, source.replace("LOWER(", "Text.lower(").replace("EXISTS(", "exists("));
        assert!(upgraded.remaining.iter().all(|d| d.code != "MOV_V5_SPELLING"), "{:?}", upgraded.remaining);
    }

    /// The walk word `LENGTH` is rewritten inside a walk's brackets as
    /// outside them: of text to `Text.length` unasked, of a list to `count`
    /// with `--all`, the argument as written (`count` answers 1 for a list
    /// field that holds an empty text, where the length was 0).
    #[test]
    fn a_walk_s_length_of_a_list_is_counted_with_all() {
        const LISTS: &str = r#"{"adapters":{
          "store":{"canFire":false,"constructionArgs":[],"schemas":{"":{"positions":{
            "Table":{"properties":{"Name":"text","Tags":{"kind":"list","of":"text"}},"edges":{}}},
            "collections":{"Tables":{"target":"Table"}},"writableRoots":{}}}}
        },"credentials":{},"plugins":{}}"#;
        let catalog = CatalogSnapshot::load(LISTS).unwrap();
        let source = "import { store } from adapters\ns = connect store\n\nfunction f() {\n  return count(s-[t:Tables WHERE LENGTH(t.Name) > 1 AND LENGTH(t.Tags) > 0]->)\n}\n";
        let unasked = upgrade_source(source, &catalog, false, "0.14.0");
        assert_eq!(
            unasked.source,
            "import { store } from adapters\ns = connect store\n\nfunction f() {\n  return count(s-[t:Tables WHERE Text.length(t.Name) > 1 AND LENGTH(t.Tags) > 0]->)\n}\n"
        );
        assert_eq!(unasked.remaining.len(), 1, "{:?}", unasked.remaining);
        let upgraded = upgrade_source(source, &catalog, true, "0.14.0");
        assert_eq!(
            upgraded.source,
            "import { store } from adapters\ns = connect store\n\nfunction f() {\n  return count(s-[t:Tables WHERE Text.length(t.Name) > 1 AND count(t.Tags) > 0]->)\n}\n"
        );
        assert!(upgraded.remaining.iter().all(|d| d.code != "MOV_V5_SPELLING"), "{:?}", upgraded.remaining);
    }

    /// A list's length written as text's is counted with `--all` (a list
    /// field that holds an empty text was no characters long and is one
    /// member to a count), the callee renamed and the argument as written,
    /// in as many rounds as the
    /// spelling needs: `Text.length` and `LENGTH` one, a namespace in the
    /// wrong letter case two (the letter case is read first, then the
    /// length of a list). The pin moves when nothing is left.
    #[test]
    fn a_length_of_a_list_is_counted_with_all() {
        let catalog = CatalogSnapshot::load(NO_SYSTEMS).unwrap();
        let lengths = |body: &str| format!("function go(t: <text>, ys: <text[]>, rs: <{{ tags: text[] }}[]>) {{\n{body}\n}}\n");
        let cases: [(&str, &str, usize); 7] = [
            ("Text.length(ys)", "count(ys)", 1),
            ("LENGTH(ys)", "count(ys)", 1),
            ("length(ys)", "count(ys)", 1),
            ("Text.length(map(rs, (r) => r.tags))", "count(map(rs, (r) => r.tags))", 1),
            ("Text.length(Text.sort(ys))", "count(Text.sort(ys))", 1),
            ("text.length(ys)", "count(ys)", 2),
            ("TEXT.LENGTH(ys)", "count(ys)", 2),
        ];
        for (written, counted, passes) in cases {
            let source = lengths(&format!("  n = {written}\n  m = Text.length(t)\n  return n + m"));
            let unasked = upgrade_source(&source, &catalog, false, "0.16.5");
            assert!(unasked.remaining.iter().any(|d| d.message.ends_with("so `listen-fire upgrade --all` applies it")), "{written}: {:?}", unasked.remaining);
            assert!(matches!(pin_step("engine: 0.15.0\n", unasked.remaining.len(), unasked.notes.len()).unwrap(), PinStep::Held { .. }), "{written}");
            let upgraded = upgrade_source(&source, &catalog, true, "0.16.5");
            assert_eq!(upgraded.source, lengths(&format!("  n = {counted}\n  m = Text.length(t)\n  return n + m")), "{written}");
            assert!(upgraded.remaining.is_empty(), "{written}: {:?}", upgraded.remaining);
            assert!(matches!(pin_step("engine: 0.15.0\n", upgraded.remaining.len(), upgraded.notes.len()).unwrap(), PinStep::Set(_)), "{written}");
            assert_eq!(rounds(&source, &catalog, true), passes, "{written}");
        }
    }

    /// A list's length inside a walk's brackets is counted with `--all`, as
    /// it is outside them: the callee renamed and the argument as written.
    #[test]
    fn a_length_of_a_list_inside_brackets_is_counted_with_all() {
        const LISTS: &str = r#"{"adapters":{
          "store":{"canFire":false,"constructionArgs":[],"schemas":{"":{"positions":{
            "Table":{"properties":{"Name":"text","Tags":{"kind":"list","of":"text"}},"edges":{}}},
            "collections":{"Tables":{"target":"Table"}},"writableRoots":{}}}}
        },"credentials":{},"plugins":{}}"#;
        let catalog = CatalogSnapshot::load(LISTS).unwrap();
        let counted = "import { store } from adapters\ns = connect store\n\nfunction f() {\n  return count(s-[t:Tables WHERE count(t.Tags) > 1]->)\n}\n";
        for written in ["Text.length", "LENGTH", "length"] {
            let source = format!("import {{ store }} from adapters\ns = connect store\n\nfunction f() {{\n  return count(s-[t:Tables WHERE {written}(t.Tags) > 1]->)\n}}\n");
            let unasked = upgrade_source(&source, &catalog, false, "0.16.5");
            assert_eq!(unasked.remaining.len(), 1, "{written}: {:?}", unasked.remaining);
            assert!(matches!(pin_step("engine: 0.15.0\n", unasked.remaining.len(), unasked.notes.len()).unwrap(), PinStep::Held { .. }), "{written}");
            let upgraded = upgrade_source(&source, &catalog, true, "0.16.5");
            assert_eq!(upgraded.source, counted, "{written}");
            assert!(upgraded.remaining.is_empty(), "{written}: {:?}", upgraded.remaining);
            assert!(matches!(pin_step("engine: 0.15.0\n", upgraded.remaining.len(), upgraded.notes.len()).unwrap(), PinStep::Set(_)), "{written}");
        }
    }

    /// `EXISTS` of a list is `count(xs) > 0`, unasked: it answers alike for a
    /// list, an empty one, an absent one and a list a module hands back as
    /// the empty text (the engine's
    /// `a_lists_existence_is_its_rewrite_and_its_length_is_not_for_an_empty_text`).
    #[test]
    fn exists_of_a_list_is_counted_unasked() {
        let catalog = CatalogSnapshot::load(NO_SYSTEMS).unwrap();
        let source = as_text("  s = EXISTS(ys)\n  return s");
        for all in [false, true] {
            let upgraded = upgrade_source(&source, &catalog, all, "0.16.5");
            assert_eq!(upgraded.source, as_text("  s = count(ys) > 0\n  return s"), "all: {all}");
            assert!(upgraded.remaining.is_empty(), "all: {all}: {:?}", upgraded.remaining);
            assert!(matches!(pin_step("engine: 0.15.0\n", upgraded.remaining.len(), upgraded.notes.len()).unwrap(), PinStep::Set(_)));
        }
    }

    /// The rename lands on the callee in a file of CRLF line endings, and
    /// after characters of more than one byte (and more than one UTF-16
    /// unit) on the same line.
    #[test]
    fn a_length_of_a_list_is_counted_across_crlf_and_wide_characters() {
        let catalog = CatalogSnapshot::load(NO_SYSTEMS).unwrap();
        let all = true;
        let source = "function go(ys: <text[]>) {\r\n  label = \"é😀\"\r\n  n = Text.length(ys) + Text.length(\"é😀\") + Text.length(ys)\r\n  return n\r\n}\r\n";
        let upgraded = upgrade_source(source, &catalog, all, "0.16.5");
        assert_eq!(upgraded.source, "function go(ys: <text[]>) {\r\n  label = \"é😀\"\r\n  n = count(ys) + Text.length(\"é😀\") + count(ys)\r\n  return n\r\n}\r\n");
        assert!(upgraded.remaining.is_empty(), "{:?}", upgraded.remaining);
        let wide = "function go(ys: <text[]>) {\r\n  n = \"é😀\" == \"x\" ? 0 : Text.length(ys)\r\n  return n\r\n}\r\n";
        assert_eq!(upgrade_source(wide, &catalog, all, "0.16.5").source, "function go(ys: <text[]>) {\r\n  n = \"é😀\" == \"x\" ? 0 : count(ys)\r\n  return n\r\n}\r\n");
    }

    /// `fire` is reserved from 0.17, and a name called `fire` is renamed by
    /// hand: even `--all` rewrites nothing, and the refusal holds the pin.
    #[test]
    fn a_binding_called_fire_is_left_for_the_author_and_holds_the_pin() {
        let catalog = CatalogSnapshot::load(r#"{"adapters":{},"credentials":{},"plugins":{}}"#).unwrap();
        let source = "function go(t: <text>) {\n  fire = t\n  fire Log(fire)\n  return fire\n}\n\nfunction Log(t: <text>) {\n  return 1\n}\n";
        for all in [false, true] {
            let upgraded = upgrade_source(source, &catalog, all, "0.16.5");
            assert_eq!(upgraded.source, source, "all: {all}");
            let left: Vec<&str> = upgraded.remaining.iter().map(|d| d.code.as_str()).collect();
            assert_eq!(left, ["MOV_V5_HIDES_BUILTIN"], "all: {all}: {:?}", upgraded.remaining);
            assert!(upgraded.remaining[0].fix.is_none());
            assert!(matches!(pin_step("engine: 0.15.0\n", upgraded.remaining.len(), upgraded.notes.len()).unwrap(), PinStep::Held { remaining: 1, .. }));
        }
    }

    const NO_SYSTEMS: &str = r#"{"adapters":{},"credentials":{},"plugins":{}}"#;

    fn as_text(body: &str) -> String {
        format!("function go(t: <text>, n: <number>, b: <boolean>, d: <date>, dt: <datetime>, ys: <text[]>, j: <json>) {{\n{body}\n}}\n")
    }

    /// The retired `Text.from` of text is the value itself, rewritten unasked
    /// in every spelling of the old name; the pin moves.
    #[test]
    fn text_from_of_text_is_rewritten_unasked() {
        let catalog = CatalogSnapshot::load(NO_SYSTEMS).unwrap();
        for written in ["Text.from(t)", "TOSTRING(t)", "tostring(t)", "ToString(t)", "text.from(t)", "TEXT.FROM(t)"] {
            let source = as_text(&format!("  s = {written}\n  return s"));
            for all in [false, true] {
                let upgraded = upgrade_source(&source, &catalog, all, "0.16.5");
                assert_eq!(upgraded.source, as_text("  s = t\n  return s"), "{written}, all: {all}");
                assert!(upgraded.remaining.is_empty(), "{written}, all: {all}: {:?}", upgraded.remaining);
                assert!(matches!(pin_step("engine: 0.15.0\n", upgraded.remaining.len(), upgraded.notes.len()).unwrap(), PinStep::Set(_)), "{written}");
                assert_eq!(rounds(&source, &catalog, all), 1, "{written}");
            }
        }
    }

    /// The retired `Text.from` of a number or a boolean is rewritten only
    /// with `--all`: a number or boolean field a module hands back as empty
    /// text was written as that text, and `Number.toText` writes "0",
    /// `Boolean.toText` "false" (`embed::stdlib` `text_from_and_each_rewrite_answer_alike`).
    #[test]
    fn text_from_of_a_number_or_a_boolean_waits_for_all() {
        let catalog = CatalogSnapshot::load(NO_SYSTEMS).unwrap();
        let number = "the old call wrote a number field that holds an empty text as that empty text, where `Number.toText` writes \"0\", so `listen-fire upgrade --all` applies it";
        let boolean = "the old call wrote a boolean field that holds an empty text as that empty text, where `Boolean.toText` writes \"false\", so `listen-fire upgrade --all` applies it";
        let cases: [(&str, &str, &str, &str); 7] = [
            ("Text.from(n)", "Number.toText(n)", "number", number),
            ("TOSTRING(n)", "Number.toText(n)", "number", number),
            ("tostring(n)", "Number.toText(n)", "number", number),
            ("ToString(n)", "Number.toText(n)", "number", number),
            ("text.from(n)", "Number.toText(n)", "number", number),
            ("TEXT.FROM(n)", "Number.toText(n)", "number", number),
            ("Text.from(b)", "Boolean.toText(b)", "boolean", boolean),
        ];
        for (written, rewritten, what, reason) in cases {
            let source = as_text(&format!("  s = {written}\n  return s"));
            let unasked = upgrade_source(&source, &catalog, false, "0.16.5");
            assert_eq!(unasked.source, source, "{written}");
            let left: Vec<&str> = unasked.remaining.iter().map(|d| d.message.as_str()).collect();
            assert_eq!(left, [format!("the retired spelling `{}` of a {what} is written `{rewritten}`; {reason}", written.split('(').next().unwrap())], "{written}");
            assert!(matches!(pin_step("engine: 0.15.0\n", unasked.remaining.len(), unasked.notes.len()).unwrap(), PinStep::Held { remaining: 1, .. }), "{written}");
            let asked = upgrade_source(&source, &catalog, true, "0.16.5");
            assert_eq!(asked.source, as_text(&format!("  s = {rewritten}\n  return s")), "{written}");
            assert!(asked.remaining.is_empty(), "{written}: {:?}", asked.remaining);
            assert!(matches!(pin_step("engine: 0.15.0\n", asked.remaining.len(), asked.notes.len()).unwrap(), PinStep::Set(_)), "{written}");
            assert_eq!(rounds(&source, &catalog, true), 1, "{written}");
        }
    }

    /// A date handed to `fail` or `File.from`, and written by the old
    /// `TOSTRING`, is written as text only with `--all`, for the reason
    /// `Text.from` of a date is: plain `upgrade` leaves the call and holds the
    /// pin; `--all` applies it and the result checks clean.
    #[test]
    fn fail_file_from_and_tostring_of_a_date_wait_for_all() {
        let catalog = CatalogSnapshot::load(NO_SYSTEMS).unwrap();
        let reason = "the old call wrote a date field that holds an empty text as that empty text, where `Date.format` answers absent for it, so `listen-fire upgrade --all` applies it";
        let cases: [(&str, &str, &str); 3] = [
            ("  if (n > 1) {\n    fail(d)\n  }\n  return 1", "  if (n > 1) {\n    fail(Date.format(d, \"YYYY-MM-DD\"))\n  }\n  return 1", "fail takes text, and this is a date: write it as text first — `fail(Date.format(d, \"YYYY-MM-DD\"))`"),
            ("  f = File.from(d, \"text\")\n  return f", "  f = File.from(Date.format(d, \"YYYY-MM-DD\"), \"text\")\n  return f", "File.from takes text, and this is a date: write it as text first — `File.from(Date.format(d, \"YYYY-MM-DD\"), \"text\")`"),
            ("  s = TOSTRING(d)\n  return s", "  s = Date.format(d, \"YYYY-MM-DD\")\n  return s", "the retired spelling `TOSTRING` of a date is written `Date.format(d, \"YYYY-MM-DD\")`"),
        ];
        for (body, rewritten, message) in cases {
            let source = as_text(body);
            let unasked = upgrade_source(&source, &catalog, false, "0.16.5");
            assert_eq!(unasked.source, source, "{body}");
            let left: Vec<&str> = unasked.remaining.iter().map(|d| d.message.as_str()).collect();
            assert_eq!(left, [format!("{message}; {reason}")], "{body}");
            assert!(matches!(pin_step("engine: 0.15.0\n", unasked.remaining.len(), unasked.notes.len()).unwrap(), PinStep::Held { remaining: 1, .. }), "{body}");
            let asked = upgrade_source(&source, &catalog, true, "0.16.5");
            assert_eq!(asked.source, as_text(rewritten), "{body}");
            assert!(asked.remaining.is_empty(), "{body}: {:?}", asked.remaining);
            assert!(matches!(pin_step("engine: 0.15.0\n", asked.remaining.len(), asked.notes.len()).unwrap(), PinStep::Set(_)), "{body}");
            assert!(check_text(&asked.source, &catalog, Some("0.16.5")).is_empty(), "{body}: {:?}", check_text(&asked.source, &catalog, Some("0.16.5")));
        }
    }

    /// The retired `Text.from` of a date is rewritten only with `--all`: a date
    /// field a module hands back as empty text was written as that text, and
    /// `Date.format` answers absent for it.
    #[test]
    fn text_from_of_a_date_waits_for_all() {
        let catalog = CatalogSnapshot::load(NO_SYSTEMS).unwrap();
        let source = as_text("  s = Text.from(d)\n  return s");
        let unasked = upgrade_source(&source, &catalog, false, "0.16.5");
        assert_eq!(unasked.source, source);
        let left: Vec<&str> = unasked.remaining.iter().map(|d| d.message.as_str()).collect();
        assert_eq!(
            left,
            ["the retired spelling `Text.from` of a date is written `Date.format(d, \"YYYY-MM-DD\")`; the old call wrote a date field that holds an empty text as that empty text, where `Date.format` answers absent for it, so `listen-fire upgrade --all` applies it"]
        );
        assert!(matches!(pin_step("engine: 0.15.0\n", unasked.remaining.len(), unasked.notes.len()).unwrap(), PinStep::Held { remaining: 1, .. }));
        let asked = upgrade_source(&source, &catalog, true, "0.16.5");
        assert_eq!(asked.source, as_text("  s = Date.format(d, \"YYYY-MM-DD\")\n  return s"));
        assert!(asked.remaining.is_empty(), "{:?}", asked.remaining);
    }

    /// The retired `Date.from` and `DateTime.from`, and `Number.parse`, of a
    /// value the rewrite reads as before, are rewritten unasked in every
    /// spelling of the old name, in as many rounds as the spelling needs;
    /// the pin moves.
    #[test]
    fn a_date_from_of_text_is_rewritten_unasked() {
        let catalog = CatalogSnapshot::load(NO_SYSTEMS).unwrap();
        let cases: [(&str, &str, usize); 9] = [
            ("Date.from(t)", "DateTime.toDate(DateTime.parse(t))", 1),
            ("DATE(t)", "DateTime.toDate(DateTime.parse(t))", 1),
            ("date.from(t)", "DateTime.toDate(DateTime.parse(t))", 1),
            ("Date.from(dt)", "DateTime.toDate(dt)", 1),
            ("DateTime.from(t)", "DateTime.parse(t)", 1),
            ("DATETIME(t)", "DateTime.parse(t)", 1),
            ("datetime.from(t)", "DateTime.parse(t)", 1),
            ("Number.parse(t)", "Number.parse(t)", 0),
            ("NUMBER(t)", "Number.parse(t)", 1),
        ];
        for (written, rewritten, passes) in cases {
            let source = as_text(&format!("  s = {written}\n  return s"));
            for all in [false, true] {
                let upgraded = upgrade_source(&source, &catalog, all, "0.16.5");
                assert_eq!(upgraded.source, as_text(&format!("  s = {rewritten}\n  return s")), "{written}, all: {all}");
                assert!(upgraded.remaining.is_empty(), "{written}, all: {all}: {:?}", upgraded.remaining);
                assert!(matches!(pin_step("engine: 0.15.0\n", upgraded.remaining.len(), upgraded.notes.len()).unwrap(), PinStep::Set(_)), "{written}");
                assert_eq!(rounds(&source, &catalog, all), passes, "{written}");
            }
        }
    }

    /// A rewrite that answers otherwise for some value its type allows waits
    /// for `--all`: unasked, the source and the pin are held; `--all`
    /// rewrites, and the pin moves. `DateTime.from` of a date and time wrote
    /// it again in UTC; `Number.parse` of a number answered absent for an
    /// infinite one, or for text a module handed back for a number; a value
    /// the checker cannot type may be a number, read as milliseconds before;
    /// a date field a module hands back empty reached the run as the empty
    /// text, which every old call of a date answered absent for
    /// (`embed::empty_date`, `embed::parsed_answers`).
    #[test]
    fn a_retired_call_that_answers_otherwise_waits_for_all() {
        let catalog = CatalogSnapshot::load(NO_SYSTEMS).unwrap();
        let cases: [(&str, &str, usize); 11] = [
            ("Date.from(d)", "d", 1),
            ("Date.parse(d)", "d", 1),
            ("DateTime.toDate(d)", "d", 1),
            ("DateTime.from(d)", "DateTime.at(d, \"00:00\", \"UTC\")", 1),
            ("DateTime.from(dt)", "dt", 1),
            ("DATETIME(dt)", "dt", 1),
            ("Number.parse(n)", "n", 1),
            ("NUMBER(n)", "n", 1),
            ("number(n)", "n", 1),
            ("Date.from(j.a)", "DateTime.toDate(DateTime.parse(j.a))", 1),
            ("DateTime.from(j.a)", "DateTime.parse(j.a)", 1),
        ];
        for (written, rewritten, passes) in cases {
            let source = as_text(&format!("  s = {written}\n  return s"));
            let upgraded = upgrade_source(&source, &catalog, false, "0.16.5");
            assert_eq!(upgraded.source, source, "{written}");
            assert!(matches!(pin_step("engine: 0.15.0\n", upgraded.remaining.len(), upgraded.notes.len()).unwrap(), PinStep::Held { .. }), "{written}");
            let upgraded = upgrade_source(&source, &catalog, true, "0.16.5");
            assert_eq!(upgraded.source, as_text(&format!("  s = {rewritten}\n  return s")), "{written}");
            assert!(upgraded.remaining.is_empty(), "{written}: {:?}", upgraded.remaining);
            assert!(matches!(pin_step("engine: 0.15.0\n", upgraded.remaining.len(), upgraded.notes.len()).unwrap(), PinStep::Set(_)), "{written}");
            assert_eq!(rounds(&source, &catalog, true), passes, "{written}");
        }
    }

    /// A date function given text, or `Date.format` given a date and time,
    /// is rewritten unasked (the old call answered what the rewrite does for
    /// every value of that type: the engine's embed::date_params holds each),
    /// in as many rounds as it needs;
    /// the pin moves.
    #[test]
    fn a_date_shift_of_text_is_rewritten_unasked() {
        let catalog = CatalogSnapshot::load(NO_SYSTEMS).unwrap();
        let cases: [(&str, &str, usize); 11] = [
            ("Date.addDays(t, 7)", "Date.addDays(Date.parse(t), 7)", 1),
            // A text literal is text: read too (engine embed::date_params holds the answers).
            ("Date.daysBetween(t, \"2026-04-01\")", "Date.daysBetween(Date.parse(t), Date.parse(\"2026-04-01\"))", 1),
            ("Date.daysBetween(t, d)", "Date.daysBetween(Date.parse(t), d)", 1),
            ("Date.daysBetween(d, t)", "Date.daysBetween(d, Date.parse(t))", 1),
            ("Date.daysBetween(t, t)", "Date.daysBetween(Date.parse(t), Date.parse(t))", 1),
            ("Date.format(t, \"YYYY\")", "DateTime.format(DateTime.parse(t), \"YYYY\")", 1),
            ("Date.format(dt, \"YYYY\")", "DateTime.format(dt, \"YYYY\")", 1),
            ("DateTime.toIso(t)", "DateTime.toIso(DateTime.parse(t))", 1),
            ("[Date.addDays(t, 1), Date.addDays(t, 2)]", "[Date.addDays(Date.parse(t), 1), Date.addDays(Date.parse(t), 2)]", 1),
            ("Date.addDays(Text.slug(t), 7)", "Date.addDays(Date.parse(Text.slug(t)), 7)", 1),
            // One call inside another: where the edits meet at one place the inner goes first.
            ("Date.addDays(Date.format(t, \"YYYY-MM-DD\"), 7)", "Date.addDays(Date.parse(DateTime.format(DateTime.parse(t), \"YYYY-MM-DD\")), 7)", 2),
        ];
        for (written, rewritten, passes) in cases {
            let source = as_text(&format!("  s = {written}\n  return s"));
            for all in [false, true] {
                let upgraded = upgrade_source(&source, &catalog, all, "0.16.5");
                assert_eq!(upgraded.source, as_text(&format!("  s = {rewritten}\n  return s")), "{written}, all: {all}");
                assert!(upgraded.remaining.is_empty(), "{written}, all: {all}: {:?}", upgraded.remaining);
                assert!(matches!(pin_step("engine: 0.15.0\n", upgraded.remaining.len(), upgraded.notes.len()).unwrap(), PinStep::Set(_)), "{written}");
                assert_eq!(rounds(&source, &catalog, all), passes, "{written}, all: {all}");
            }
        }
    }

    /// Over CRLF line endings, characters of two UTF-16 units before the
    /// call, two calls on one line and a call over lines: the edits are
    /// around each argument and the callee, never its text.
    #[test]
    fn a_date_function_is_rewritten_across_crlf_and_wide_characters() {
        let catalog = CatalogSnapshot::load(NO_SYSTEMS).unwrap();
        let source = as_text("  label = \"é😀\"\n  s = [\"é😀\", Date.addDays(t, 1), Date.format(t, \"D\"), DateTime.toIso(t)]\n  u = Date.addDays(\n    t, # the day\n    7\n  )\n  v = Date.daysBetween(\n    t,\n    t\n  )\n  return [s, u, v]").replace('\n', "\r\n").replace("\r\r\n", "\r\n");
        let upgraded = upgrade_source(&source, &catalog, false, "0.16.5");
        let want = as_text("  label = \"é😀\"\n  s = [\"é😀\", Date.addDays(Date.parse(t), 1), DateTime.format(DateTime.parse(t), \"D\"), DateTime.toIso(DateTime.parse(t))]\n  u = Date.addDays(\n    Date.parse(t), # the day\n    7\n  )\n  v = Date.daysBetween(\n    Date.parse(t),\n    Date.parse(t)\n  )\n  return [s, u, v]").replace('\n', "\r\n").replace("\r\r\n", "\r\n");
        assert_eq!(upgraded.source, want);
        assert!(upgraded.remaining.is_empty(), "{:?}", upgraded.remaining);
    }

    /// A date function given a date and time reads the date written at its
    /// start, where `DateTime.toDate` takes the date in UTC: the rewrite
    /// waits for `--all`, and holds the pin until then. `DateTime.toIso` of a
    /// date waits too (an empty date field answered absent, and fails the run
    /// once it is a date and time). Of two arguments, the one that is text is
    /// rewritten unasked and the other waits.
    #[test]
    fn a_date_shift_of_a_date_and_time_waits_for_all() {
        let catalog = CatalogSnapshot::load(NO_SYSTEMS).unwrap();
        let cases: [(&str, &str, &str); 9] = [
            ("DateTime.toIso(Date.addDays(t, 7))", "DateTime.toIso(Date.addDays(Date.parse(t), 7))", "DateTime.toIso(DateTime.at(Date.addDays(Date.parse(t), 7), \"00:00\", \"UTC\"))"),
            ("DateTime.toIso(d)", "DateTime.toIso(d)", "DateTime.toIso(DateTime.at(d, \"00:00\", \"UTC\"))"),
            ("DateTime.toIso(DateTime.toIso(d))", "DateTime.toIso(DateTime.parse(DateTime.toIso(d)))", "DateTime.toIso(DateTime.parse(DateTime.toIso(DateTime.at(d, \"00:00\", \"UTC\"))))"),
            ("Date.addDays(dt, 7)", "Date.addDays(dt, 7)", "Date.addDays(DateTime.toDate(dt), 7)"),
            ("Date.daysBetween(dt, d)", "Date.daysBetween(dt, d)", "Date.daysBetween(DateTime.toDate(dt), d)"),
            ("Date.daysBetween(d, dt)", "Date.daysBetween(d, dt)", "Date.daysBetween(d, DateTime.toDate(dt))"),
            ("Date.daysBetween(dt, dt)", "Date.daysBetween(dt, dt)", "Date.daysBetween(DateTime.toDate(dt), DateTime.toDate(dt))"),
            ("Date.daysBetween(t, dt)", "Date.daysBetween(Date.parse(t), dt)", "Date.daysBetween(Date.parse(t), DateTime.toDate(dt))"),
            ("DateTime.at(dt, \"07:00\", \"UTC\")", "DateTime.at(dt, \"07:00\", \"UTC\")", "DateTime.at(DateTime.toDate(dt), \"07:00\", \"UTC\")"),
        ];
        for (written, unasked, all) in cases {
            let source = as_text(&format!("  s = {written}\n  return s"));
            let upgraded = upgrade_source(&source, &catalog, false, "0.16.5");
            assert_eq!(upgraded.source, as_text(&format!("  s = {unasked}\n  return s")), "{written}");
            assert!(matches!(pin_step("engine: 0.15.0\n", upgraded.remaining.len(), upgraded.notes.len()).unwrap(), PinStep::Held { .. }), "{written}");
            let upgraded = upgrade_source(&source, &catalog, true, "0.16.5");
            assert_eq!(upgraded.source, as_text(&format!("  s = {all}\n  return s")), "{written}");
            assert!(upgraded.remaining.is_empty(), "{written}: {:?}", upgraded.remaining);
            assert!(matches!(pin_step("engine: 0.15.0\n", upgraded.remaining.len(), upgraded.notes.len()).unwrap(), PinStep::Set(_)), "{written}");
        }
    }

    /// `DateTime.at` of text failed the run for text that reads as no date,
    /// and now answers absent (`Date.parse` first, so the answer may be
    /// absent): the rewrite waits for `--all`.
    #[test]
    fn a_wall_clock_on_text_waits_for_all() {
        let catalog = CatalogSnapshot::load(NO_SYSTEMS).unwrap();
        let source = as_text("  s = DateTime.at(t, \"07:00\", \"Europe/Berlin\")\n  return s");
        let upgraded = upgrade_source(&source, &catalog, false, "0.16.5");
        assert_eq!(upgraded.source, source);
        assert!(matches!(pin_step("engine: 0.15.0\n", upgraded.remaining.len(), upgraded.notes.len()).unwrap(), PinStep::Held { remaining: 1, .. }));
        let upgraded = upgrade_source(&source, &catalog, true, "0.16.5");
        assert_eq!(upgraded.source, as_text("  s = DateTime.at(Date.parse(t), \"07:00\", \"Europe/Berlin\")\n  return s"));
        assert!(upgraded.remaining.is_empty(), "{:?}", upgraded.remaining);
        assert!(matches!(pin_step("engine: 0.15.0\n", upgraded.remaining.len(), upgraded.notes.len()).unwrap(), PinStep::Set(_)));
    }

    /// One retired call inside another is rewritten in one round: each
    /// call's edits are around its own argument, and the outer wraps the
    /// inner's rewrite.
    #[test]
    fn a_retired_call_inside_a_retired_call_is_rewritten_in_one_round() {
        let catalog = CatalogSnapshot::load(NO_SYSTEMS).unwrap();
        // The outer `Text.from` of a date waits for `--all`; the inner call
        // is rewritten either way.
        for (written, unasked, asked) in [
            ("Text.from(Date.from(t))", "Text.from(DateTime.toDate(DateTime.parse(t)))", "Date.format(DateTime.toDate(DateTime.parse(t)), \"YYYY-MM-DD\")"),
            ("Date.from(Text.from(t))", "DateTime.toDate(DateTime.parse(t))", "DateTime.toDate(DateTime.parse(t))"),
        ] {
            let source = as_text(&format!("  s = {written}\n  return s"));
            for (all, rewritten) in [(false, unasked), (true, asked)] {
                let upgraded = upgrade_source(&source, &catalog, all, "0.16.5");
                assert_eq!(upgraded.source, as_text(&format!("  s = {rewritten}\n  return s")), "{written}, all: {all}");
                assert_eq!(upgraded.remaining.is_empty(), unasked == asked || all, "{written}, all: {all}: {:?}", upgraded.remaining);
                assert_eq!(rounds(&source, &catalog, all), 1, "{written}, all: {all}");
            }
        }
    }

    /// The rewrite that wraps its argument (`Date.from(t)` is
    /// `DateTime.toDate(DateTime.parse(t))`) over CRLF line endings, after a
    /// character of two UTF-16 units, over lines (the inner call closes right after the argument, before a
    /// comment that follows it) and twice on one line.
    #[test]
    fn a_wrapped_rewrite_is_made_across_crlf_and_wide_characters() {
        let catalog = CatalogSnapshot::load(NO_SYSTEMS).unwrap();
        let crlf = |text: &str| as_text(text).replace('\n', "\r\n").replace("\r\r\n", "\r\n");
        let source = crlf("  label = \"é😀\"\n  s = [\"é😀\", Date.from(t), Date.from(t)]\n  u = Date.from(\n    t # the text\n  )\n  return [s, u]");
        let want = crlf("  label = \"é😀\"\n  s = [\"é😀\", DateTime.toDate(DateTime.parse(t)), DateTime.toDate(DateTime.parse(t))]\n  u = DateTime.toDate(DateTime.parse(\n    t) # the text\n  )\n  return [s, u]");
        let upgraded = upgrade_source(&source, &catalog, false, "0.16.5");
        assert_eq!(upgraded.source, want);
        assert!(upgraded.remaining.is_empty(), "{:?}", upgraded.remaining);
    }

    /// `TONUMBER` is not a respelling of `Number.parse`: it read an absent
    /// value as 0 and the text "Infinity" as an infinity
    /// (`embed::parsed_answers`), so plain `upgrade` leaves it and holds the
    /// pin, and `--all` writes `Number.parse`.
    #[test]
    fn tonumber_waits_for_all() {
        let catalog = CatalogSnapshot::load(NO_SYSTEMS).unwrap();
        let source = as_text("  s = TONUMBER(t)\n  return s");
        let unasked = upgrade_source(&source, &catalog, false, "0.16.5");
        assert_eq!(unasked.source, source);
        let left: Vec<&str> = unasked.remaining.iter().map(|d| d.message.as_str()).collect();
        assert_eq!(
            left,
            ["the retired spelling `TONUMBER` is written `Number.parse`; the old call read an absent value as 0, and the text \"Infinity\" as an infinity, where `Number.parse` answers absent for both, so `listen-fire upgrade --all` applies it"]
        );
        assert!(matches!(pin_step("engine: 0.15.0\n", unasked.remaining.len(), unasked.notes.len()).unwrap(), PinStep::Held { remaining: 1, .. }));
        let asked = upgrade_source(&source, &catalog, true, "0.16.5");
        assert_eq!(asked.source, as_text("  s = Number.parse(t)\n  return s"));
        assert!(asked.remaining.is_empty(), "{:?}", asked.remaining);
        assert!(matches!(pin_step("engine: 0.15.0\n", asked.remaining.len(), asked.notes.len()).unwrap(), PinStep::Set(_)));
    }

    /// `TONUMBER` is `Number.parse` of text: a number is the value itself
    /// (asked), and a boolean or a date never was a number.
    #[test]
    fn tonumber_of_another_type_is_the_number_parse_refusal() {
        let catalog = CatalogSnapshot::load(NO_SYSTEMS).unwrap();
        let source = as_text("  s = TONUMBER(n)\n  return s");
        let upgraded = upgrade_source(&source, &catalog, false, "0.16.5");
        assert_eq!(upgraded.source, source);
        assert!(matches!(pin_step("engine: 0.15.0\n", upgraded.remaining.len(), upgraded.notes.len()).unwrap(), PinStep::Held { .. }), "{:?}", upgraded.remaining);
        let upgraded = upgrade_source(&source, &catalog, true, "0.16.5");
        assert_eq!(upgraded.source, as_text("  s = n\n  return s"));
        assert!(upgraded.remaining.is_empty(), "{:?}", upgraded.remaining);
        assert_eq!(rounds(&source, &catalog, true), 1);
        for written in ["TONUMBER(b)", "TONUMBER(d)"] {
            let source = as_text(&format!("  s = {written}\n  return s"));
            for all in [false, true] {
                let upgraded = upgrade_source(&source, &catalog, all, "0.16.5");
                let want = if all { written.replace("TONUMBER", "Number.parse") } else { written.to_string() };
                assert_eq!(upgraded.source, as_text(&format!("  s = {want}\n  return s")), "{written}, all: {all}");
                // Unasked, the spelling waits beside the refusal of the type.
                assert_eq!(upgraded.remaining.len(), if all { 1 } else { 2 }, "{written}, all: {all}");
                assert!(matches!(pin_step("engine: 0.15.0\n", upgraded.remaining.len(), upgraded.notes.len()).unwrap(), PinStep::Held { .. }), "{written}");
            }
        }
    }

    /// A number, a boolean, a list and a value the checker cannot type are
    /// the author's: nothing is rewritten, even with `--all`, and the
    /// refusal holds the pin.
    #[test]
    fn a_date_function_given_another_type_is_left_for_the_author() {
        let catalog = CatalogSnapshot::load(NO_SYSTEMS).unwrap();
        for written in ["Date.addDays(n, 1)", "Date.addDays(b, 1)", "Date.format(ys, \"D\")", "DateTime.at(n, \"07:00\", \"UTC\")", "DateTime.toIso(n)", "DateTime.toIso(ys)"] {
            let source = as_text(&format!("  s = {written}\n  return s"));
            for all in [false, true] {
                let upgraded = upgrade_source(&source, &catalog, all, "0.16.5");
                assert_eq!(upgraded.source, source, "{written}, all: {all}");
                assert!(!upgraded.remaining.is_empty(), "{written}, all: {all}");
                assert!(matches!(pin_step("engine: 0.15.0\n", upgraded.remaining.len(), upgraded.notes.len()).unwrap(), PinStep::Held { .. }), "{written}");
            }
        }
        let source = as_text("  w = j.a\n  s = [Date.addDays(w, 1), Date.format(w, \"D\"), DateTime.toIso(w)]\n  return s");
        for all in [false, true] {
            let upgraded = upgrade_source(&source, &catalog, all, "0.16.5");
            assert_eq!(upgraded.source, source, "all: {all}");
            assert_eq!(upgraded.remaining.len(), 3, "all: {all}: {:?}", upgraded.remaining);
            assert!(matches!(pin_step("engine: 0.15.0\n", upgraded.remaining.len(), upgraded.notes.len()).unwrap(), PinStep::Held { remaining: 3, .. }));
        }
    }

    /// A value the checker cannot type handed to a function this release
    /// narrowed: the text and the pin are held under `upgrade` and
    /// `upgrade --all`, and the message says to read it first. That holds
    /// where an earlier rewrite left the call alone (`Text.concat("Total: ",
    /// w)`), so no rewrite produces it either.
    #[test]
    fn a_value_the_checker_cannot_type_holds_the_pin() {
        let catalog = CatalogSnapshot::load(NO_SYSTEMS).unwrap();
        for (written, message) in [
            ("Date.addDays(w, 1)", "Date.addDays takes a date, and the checker cannot tell what this is: read it first — `Date.addDays(Date.parse(w), 1)`"),
            ("Text.concat(\"Total: \", w)", "Text.concat takes text in every argument, and the checker cannot tell what argument 2 is: write it as text first — `Text.concat(\"Total: \", \"${w}\")`, which writes an absent value as empty text"),
            ("Number.toText(w)", "Number.toText takes a number, and the checker cannot tell what this is: read it first — `Number.toText(Number.parse(w))`"),
        ] {
            let source = as_text(&format!("  w = j.a\n  s = {written}\n  return s"));
            for all in [false, true] {
                let upgraded = upgrade_source(&source, &catalog, all, "0.16.5");
                assert_eq!(upgraded.source, source, "{written}, all: {all}");
                assert_eq!(upgraded.remaining.iter().map(|d| d.message.as_str()).collect::<Vec<_>>(), [message], "{written}, all: {all}");
                assert!(upgraded.remaining[0].fix.is_none(), "{written}");
                assert!(matches!(pin_step("engine: 0.15.0\n", upgraded.remaining.len(), upgraded.notes.len()).unwrap(), PinStep::Held { remaining: 1, .. }), "{written}");
            }
        }
    }

    const STAGES: &str = r#"{"adapters":{
      "crm":{"canFire":false,"constructionArgs":[],"schemas":{"":{"positions":{
        "Company":{"properties":{"Name":"text","Stage":{"kind":"enum","options":["Lead","Won"]},"Size":"number"},"edges":{}}},
        "collections":{"Companies":{"target":"Company"}},
        "writableRoots":{"Company":{"fields":{"Name":"text","Stage":{"kind":"enum","options":["Lead","Won"]},"Size":"number"},"requiredFields":[],"resultShape":{"externalId":"text"}}}}}}
    },"credentials":{},"plugins":{}}"#;

    /// 0.17 removes `ai(…)`: a 0.16 file that calls it, wherever, keeps its
    /// text and its pin under `upgrade` and `--all` (the author writes the
    /// extraction or the text), and is told why, once per call.
    #[test]
    fn a_removed_ai_call_holds_the_pin() {
        let catalog = CatalogSnapshot::load(STAGES).unwrap();
        let removed = movement_checker::families::values::AI_REMOVED;
        for field in ["Name: ai(\"which one\")", "Name: \"a\", Stage: ai(\"which one: ${t}\")", "Name: \"a\", Size: ai(\"how many\", { tier: \"careful\" })"] {
            let source = format!("import {{ crm }} from adapters\nc = connect crm\nfunction go(t: <text>) {{\n  write c-[:Companies]-> {{ {field} }}\n  return 1\n}}\n");
            for all in [false, true] {
                let upgraded = upgrade_source(&source, &catalog, all, "0.16.5");
                assert_eq!(upgraded.source, source, "{field}, all: {all}");
                assert_eq!(upgraded.remaining.iter().map(|d| (d.code.as_str(), d.message.as_str())).collect::<Vec<_>>(), [("MOV_V5_SPELLING", removed)], "{field}, all: {all}");
                assert!(upgraded.remaining[0].fix.is_none(), "{field}");
                assert!(matches!(pin_step("engine: 0.15.0\n", upgraded.remaining.len(), upgraded.notes.len()).unwrap(), PinStep::Held { remaining: 1, .. }), "{field}");
            }
        }
    }

    /// A call with two wrong arguments: each argument's own fix is applied
    /// in one pass, and what is left is the argument the checker cannot
    /// type, whose message then prints the call that reads it (no other
    /// argument is wrong any more). Where both are typed, nothing is left.
    #[test]
    fn a_call_with_two_wrong_arguments_is_fixed_argument_by_argument() {
        let catalog = CatalogSnapshot::load(NO_SYSTEMS).unwrap();
        for (written, fixed, left) in [
            ("Date.daysBetween(t, t)", "Date.daysBetween(Date.parse(t), Date.parse(t))", None),
            (
                "Date.daysBetween(w, t)",
                "Date.daysBetween(w, Date.parse(t))",
                Some("Date.daysBetween takes a date in every argument, and the checker cannot tell what argument 1 is: read it first — `Date.daysBetween(Date.parse(w), Date.parse(t))`"),
            ),
            (
                "Date.daysBetween(t, w)",
                "Date.daysBetween(Date.parse(t), w)",
                Some("Date.daysBetween takes a date in every argument, and the checker cannot tell what argument 2 is: read it first — `Date.daysBetween(Date.parse(t), Date.parse(w))`"),
            ),
        ] {
            let source = as_text(&format!("  w = j.a\n  s = {written}\n  return s"));
            let upgraded = upgrade_source(&source, &catalog, false, "0.16.5");
            assert_eq!(upgraded.source, as_text(&format!("  w = j.a\n  s = {fixed}\n  return s")), "{written}");
            assert_eq!(upgraded.remaining.iter().map(|d| d.message.as_str()).collect::<Vec<_>>(), left.into_iter().collect::<Vec<_>>(), "{written}");
        }
    }

    /// Numbers handed to `Text.concat` wait for `--all`, each its own
    /// message; asked for, each is fixed and what is left is the argument
    /// the checker cannot type.
    #[test]
    fn a_call_with_two_numbers_waits_for_all() {
        let catalog = CatalogSnapshot::load(NO_SYSTEMS).unwrap();
        let number = "the old call wrote a number field that holds an empty text as that empty text, where `Number.toText` writes \"0\", so `listen-fire upgrade --all` applies it";
        let source = as_text("  w = j.a\n  s = Text.concat(n, n)\n  return s");
        let unasked = upgrade_source(&source, &catalog, false, "0.16.5");
        assert_eq!(unasked.source, source);
        assert_eq!(
            unasked.remaining.iter().map(|d| d.message.clone()).collect::<Vec<_>>(),
            (1..=2).map(|n| format!("Text.concat takes text in every argument, and argument {n} is a number: write it as text first, with `Number.toText`; {number}")).collect::<Vec<_>>()
        );
        assert!(matches!(pin_step("engine: 0.15.0\n", unasked.remaining.len(), unasked.notes.len()).unwrap(), PinStep::Held { remaining: 2, .. }));
        let asked = upgrade_source(&source, &catalog, true, "0.16.5");
        assert_eq!(asked.source, as_text("  w = j.a\n  s = Text.concat(Number.toText(n), Number.toText(n))\n  return s"));
        assert!(asked.remaining.is_empty(), "{:?}", asked.remaining);
        let source = as_text("  w = j.a\n  s = Text.concat(w, n)\n  return s");
        let asked = upgrade_source(&source, &catalog, true, "0.16.5");
        assert_eq!(asked.source, as_text("  w = j.a\n  s = Text.concat(w, Number.toText(n))\n  return s"));
        assert_eq!(
            asked.remaining.iter().map(|d| d.message.as_str()).collect::<Vec<_>>(),
            ["Text.concat takes text in every argument, and the checker cannot tell what argument 1 is: write it as text first — `Text.concat(\"${w}\", Number.toText(n))`, which writes an absent value as empty text"]
        );
    }

    /// The retired calls of a value the checker cannot type meet the
    /// refusal correctly: `--all` writes the parse function, which takes
    /// the value, so the upgraded program checks clean and the pin moves.
    #[test]
    fn a_retired_date_call_of_an_untyped_value_upgrades_clean_under_all() {
        let catalog = CatalogSnapshot::load(NO_SYSTEMS).unwrap();
        for (written, rewritten) in [
            ("DateTime.from(w)", "DateTime.parse(w)"),
            ("Date.from(w)", "DateTime.toDate(DateTime.parse(w))"),
            ("Date.addDays(Date.from(w), 1)", "Date.addDays(DateTime.toDate(DateTime.parse(w)), 1)"),
        ] {
            let source = as_text(&format!("  w = j.a\n  s = {written}\n  return s"));
            let upgraded = upgrade_source(&source, &catalog, true, "0.16.5");
            assert_eq!(upgraded.source, as_text(&format!("  w = j.a\n  s = {rewritten}\n  return s")), "{written}");
            assert!(upgraded.remaining.is_empty(), "{written}: {:?}", upgraded.remaining);
            assert!(matches!(pin_step("engine: 0.15.0\n", upgraded.remaining.len(), upgraded.notes.len()).unwrap(), PinStep::Set(_)), "{written}");
        }
    }

    /// A conversion the new release reads no value of is the author's: even
    /// `--all` rewrites nothing, and the refusal holds the pin.
    #[test]
    fn a_number_parse_of_a_boolean_is_left_for_the_author() {
        let catalog = CatalogSnapshot::load(NO_SYSTEMS).unwrap();
        for written in ["Number.parse(b)", "NUMBER(b)", "Date.from(n)", "Date.from(b)", "DateTime.from(n)", "Date.from(ys)"] {
            let source = as_text(&format!("  s = {written}\n  return s"));
            for all in [false, true] {
                let upgraded = upgrade_source(&source, &catalog, all, "0.16.5");
                assert_eq!(upgraded.source, source, "{written}, all: {all}");
                assert!(!upgraded.remaining.is_empty(), "{written}, all: {all}");
                assert!(matches!(pin_step("engine: 0.15.0\n", upgraded.remaining.len(), upgraded.notes.len()).unwrap(), PinStep::Held { .. }), "{written}");
            }
        }
    }

    /// Across CRLF line endings, characters of two UTF-16 units before the
    /// call, two on one line, one inside another and a call over lines.
    #[test]
    fn text_from_is_rewritten_across_crlf_and_wide_characters() {
        let catalog = CatalogSnapshot::load(NO_SYSTEMS).unwrap();
        let source = as_text("  label = \"é😀\"\r\n  s = [\"é😀\", Text.from(n), Text.from(Text.from(b))]\r\n  f = File.from(\"é😀\", \"text\")\r\n  u = Text.from(\r\n    d\r\n  )\r\n  v = Text.from(\r\n    t # kept\r\n  ) == \"a\"\r\n  return [s, f, u, v]").replace('\n', "\r\n").replace("\r\r\n", "\r\n");
        let upgraded = upgrade_source(&source, &catalog, false, "0.16.5");
        let crlf = |text: &str| as_text(text).replace('\n', "\r\n").replace("\r\r\n", "\r\n");
        // The date, the number and the boolean wait for `--all`; the text is
        // the value itself.
        let want = crlf("  label = \"é😀\"\r\n  s = [\"é😀\", Text.from(n), Text.from(b)]\r\n  f = File.from(\"é😀\", \"text\")\r\n  u = Text.from(\r\n    d\r\n  )\r\n  v = (\r\n    t # kept\r\n  ) == \"a\"\r\n  return [s, f, u, v]");
        assert_eq!(upgraded.source, want);
        assert_eq!(upgraded.remaining.len(), 3, "{:?}", upgraded.remaining);
        let asked = upgrade_source(&source, &catalog, true, "0.16.5");
        let want = crlf("  label = \"é😀\"\r\n  s = [\"é😀\", Number.toText(n), Boolean.toText(b)]\r\n  f = File.from(\"é😀\", \"text\")\r\n  u = Date.format(\r\n    d, \"YYYY-MM-DD\"\r\n  )\r\n  v = (\r\n    t # kept\r\n  ) == \"a\"\r\n  return [s, f, u, v]");
        assert_eq!(asked.source, want);
        assert!(asked.remaining.is_empty(), "{:?}", asked.remaining);
        let fail = as_text("  if (n > 1) {\r\n    fail(\"é😀\" == t ? n : 2)\r\n  }\r\n  return 1").replace('\n', "\r\n").replace("\r\r\n", "\r\n");
        let fixed = upgrade_source(&fail, &catalog, true, "0.16.5");
        assert_eq!(fixed.source, fail.replace("fail(\"é😀\" == t ? n : 2)", "fail(Number.toText(\"é😀\" == t ? n : 2))"));
        assert!(fixed.remaining.is_empty(), "{:?}", fixed.remaining);
    }

    /// A date and time's text in UTC is not the text it was held as: the
    /// rewrite waits for `--all`, and holds the pin until then.
    #[test]
    fn text_from_of_a_date_and_time_waits_for_all() {
        let catalog = CatalogSnapshot::load(NO_SYSTEMS).unwrap();
        let source = as_text("  s = Text.from(dt)\n  return s");
        let upgraded = upgrade_source(&source, &catalog, false, "0.16.5");
        assert_eq!(upgraded.source, source);
        assert!(matches!(pin_step("engine: 0.15.0\n", upgraded.remaining.len(), upgraded.notes.len()).unwrap(), PinStep::Held { remaining: 1, .. }));
        let upgraded = upgrade_source(&source, &catalog, true, "0.16.5");
        assert_eq!(upgraded.source, as_text("  s = DateTime.toIso(dt)\n  return s"));
        assert!(upgraded.remaining.is_empty(), "{:?}", upgraded.remaining);
        assert!(matches!(pin_step("engine: 0.15.0\n", upgraded.remaining.len(), upgraded.notes.len()).unwrap(), PinStep::Set(_)));
    }

    /// `DateTime.toIso(x)` answers text: compared with a date and time, or
    /// handed to a parameter that takes one, the value itself is written,
    /// asked (the call wrote it in UTC); `--all` rewrites, and the pin moves.
    #[test]
    fn a_to_iso_answer_where_a_date_and_time_is_wanted_waits_for_all() {
        let catalog = CatalogSnapshot::load(NO_SYSTEMS).unwrap();
        let program = |body: &str| format!("function g(at: <datetime>) {{\n  return at\n}}\n{}", as_text(body));
        let source = program("  if (DateTime.toIso(dt) > dt) {\n    return 1\n  }\n  x = g(DateTime.toIso(\n    dt\n  ))\n  return x");
        let upgraded = upgrade_source(&source, &catalog, false, "0.16.5");
        assert_eq!(upgraded.source, source);
        assert!(matches!(pin_step("engine: 0.15.0\n", upgraded.remaining.len(), upgraded.notes.len()).unwrap(), PinStep::Held { remaining: 2, .. }));
        let upgraded = upgrade_source(&source, &catalog, true, "0.16.5");
        assert_eq!(upgraded.source, program("  if (dt > dt) {\n    return 1\n  }\n  x = g((\n    dt\n  ))\n  return x"));
        assert!(upgraded.remaining.is_empty(), "{:?}", upgraded.remaining);
        assert!(matches!(pin_step("engine: 0.15.0\n", upgraded.remaining.len(), upgraded.notes.len()).unwrap(), PinStep::Set(_)));
    }

    /// A call written twice in one slot is fixed at each, and so is one in a
    /// walk's WHERE in a head: unasked the source and the pin are held; `--all`
    /// rewrites and the pin moves.
    #[test]
    fn a_to_iso_answer_written_twice_or_in_a_head_waits_for_all() {
        let stamped = r#"{"adapters":{
          "shop":{"canFire":false,"constructionArgs":[],"schemas":{"":{"positions":{
            "Order":{"properties":{"At":"datetime"},"edges":{}}},
            "collections":{"Orders":{"target":"Order"}},"writableRoots":{}}}}
        },"credentials":{},"plugins":{}}"#;
        let catalog = CatalogSnapshot::load(stamped).unwrap();
        let program = |body: &str| format!("import {{ shop }} from adapters\nco = connect shop\nfunction go(a: <datetime>, s1: <datetime>, s2: <datetime>) {{\n{body}\n  return 1\n}}\n");
        for (before, after) in [
            ("  if (DateTime.toIso(a) > s1 || DateTime.toIso(a) > s2) {\n    return 2\n  }", "  if (a > s1 || a > s2) {\n    return 2\n  }"),
            ("  x = await co-[r:Orders WHERE DateTime.toIso(a) > r.At]->", "  x = await co-[r:Orders WHERE a > r.At]->"),
            ("  x = co-[r:Orders WHERE DateTime.toIso(a) > r.At]->", "  x = co-[r:Orders WHERE a > r.At]->"),
        ] {
            let source = program(before);
            let upgraded = upgrade_source(&source, &catalog, false, "0.16.5");
            assert_eq!(upgraded.source, source, "{before}");
            assert!(matches!(pin_step("engine: 0.15.0\n", upgraded.remaining.len(), upgraded.notes.len()).unwrap(), PinStep::Held { .. }), "{before}");
            let upgraded = upgrade_source(&source, &catalog, true, "0.16.5");
            assert_eq!(upgraded.source, program(after), "{before}");
            assert!(upgraded.remaining.is_empty(), "{before}: {:?}", upgraded.remaining);
            assert!(matches!(pin_step("engine: 0.15.0\n", upgraded.remaining.len(), upgraded.notes.len()).unwrap(), PinStep::Set(_)), "{before}");
        }
    }

    const ORDERS: &str = r#"{"adapters":{
      "shop":{"canFire":false,"constructionArgs":[],"schemas":{"":{"positions":{
        "Order":{"properties":{"Amount":"number","Scores":{"kind":"maybeAbsent","of":{"kind":"list","of":"number"}}},"edges":{}}},
        "collections":{"Orders":{"target":"Order"}},"writableRoots":{}}}}
    },"credentials":{},"plugins":{}}"#;

    fn orders(body: &str) -> String {
        format!("import {{ shop }} from adapters\nco = connect shop\nfunction go(o: <co-[:Orders]->>) {{\n{body}\n  return 1\n}}\n")
    }

    /// Inside walk brackets a concat handed to the module waits for `--all`
    /// (its fix is a call, which stops the pushdown): unasked, the source
    /// and the pin are held; `--all` rewrites, and the pin moves.
    #[test]
    fn a_concat_handed_to_the_module_waits_for_all() {
        let catalog = CatalogSnapshot::load(ORDERS).unwrap();
        let source = orders("  x = co-[r:Orders WHERE Text.concat(\"a\", r.Amount) == \"a5\"]->");
        let upgraded = upgrade_source(&source, &catalog, false, "0.16.5");
        assert_eq!(upgraded.source, source);
        assert!(matches!(pin_step("engine: 0.15.0\n", upgraded.remaining.len(), upgraded.notes.len()).unwrap(), PinStep::Held { remaining: 1, .. }));
        let upgraded = upgrade_source(&source, &catalog, true, "0.16.5");
        assert_eq!(upgraded.source, orders("  x = co-[r:Orders WHERE Text.concat(\"a\", Number.toText(r.Amount)) == \"a5\"]->"));
        assert!(upgraded.remaining.is_empty(), "{:?}", upgraded.remaining);
        assert!(matches!(pin_step("engine: 0.15.0\n", upgraded.remaining.len(), upgraded.notes.len()).unwrap(), PinStep::Set(_)));
    }

    /// A list that may be absent is mapped as `xs ?? []`, with `--all`, and
    /// the pin moves.
    #[test]
    fn a_join_of_a_list_that_may_be_absent_is_mapped_as_empty() {
        let catalog = CatalogSnapshot::load(ORDERS).unwrap();
        let source = orders("  s = Text.join(o.Scores, \", \")");
        assert_eq!(upgrade_source(&source, &catalog, false, "0.16.5").source, source);
        let upgraded = upgrade_source(&source, &catalog, true, "0.16.5");
        assert_eq!(upgraded.source, orders("  s = Text.join(map(o.Scores ?? [], (x) => Number.toText(x)), \", \")"));
        assert!(upgraded.remaining.is_empty(), "{:?}", upgraded.remaining);
        assert!(check_text(&upgraded.source, &catalog, Some("0.16.5")).iter().all(|d| d.code == "MOV_LISTEN_MISSING"), "{}", upgraded.source);
        assert!(matches!(pin_step("engine: 0.15.0\n", upgraded.remaining.len(), upgraded.notes.len()).unwrap(), PinStep::Set(_)));
    }

    // `Monsters` declares nothing it filters by, so a WHERE on it off the
    // connection is warned as run here (MOV_HOP_FILTER_ENGINE).
    const LAIRS: &str = r#"{"adapters":{
      "world":{"canFire":false,"constructionArgs":[],"schemas":{"":{"positions":{
        "Monster":{"properties":{"Name":"text","Tags":{"kind":"list","of":"text"}},"edges":{"Lair":{"target":"Note"}}},
        "Note":{"properties":{"Title":"text"},"edges":{}}},
        "collections":{"Monsters":{"target":"Monster"}},"writableRoots":{}}}}
    },"credentials":{},"plugins":{}}"#;

    fn lairs(body: &str) -> String {
        format!("import {{ world }} from adapters\ngame = connect world\nfunction go(monster: <game-[:Monsters]->>) {{\n{body}\n  return 1\n}}\n")
    }

    /// A walk read in no particular order written into text, in place and
    /// through a name bound to the walk or to the read: unasked, the source
    /// and the pin are held; `--all` reads the field off the one record
    /// (which fails the run where the walk lands on more), and the pin moves.
    #[test]
    fn a_walk_read_in_no_order_written_into_text_waits_for_all() {
        let catalog = CatalogSnapshot::load(LAIRS).unwrap();
        let source = lairs("  lair = monster-[:Lair]->\n  names = monster-[:Lair]->.Title\n  s = \"${monster-[:Lair]->.Title} ${lair.Title} ${names}\"");
        let upgraded = upgrade_source(&source, &catalog, false, "0.16.5");
        assert_eq!(upgraded.source, source);
        assert_eq!(upgraded.remaining.iter().map(|d| d.code.as_str()).collect::<Vec<_>>(), ["MOV_TEXT_PART_LIST"; 3]);
        assert!(matches!(pin_step("engine: 0.15.0\n", upgraded.remaining.len(), upgraded.notes.len()).unwrap(), PinStep::Held { remaining: 3, .. }));
        let upgraded = upgrade_source(&source, &catalog, true, "0.16.5");
        assert_eq!(upgraded.source, lairs("  lair = monster-[:Lair]->\n  names = monster-[:Lair]->.Title\n  s = \"${only(monster-[:Lair]->)?.Title} ${only(lair)?.Title} ${only(names)}\""));
        assert!(upgraded.remaining.is_empty(), "{:?}", upgraded.remaining);
        assert!(matches!(pin_step("engine: 0.15.0\n", upgraded.remaining.len(), upgraded.notes.len()).unwrap(), PinStep::Set(_)));
    }

    /// A list compared with one value (a walk read over many, a field that
    /// holds many options, in a statement and in a walk's WHERE), under a
    /// plain `upgrade`: the source and the pin are held (where no module took
    /// the filter the comparison was never true, so the membership test
    /// answers differently). `--all` writes the membership test over the
    /// operands' own text, nothing is left, and the pin moves.
    #[test]
    fn a_list_compared_with_one_of_its_members_waits_for_all() {
        let catalog = CatalogSnapshot::load(LAIRS).unwrap();
        for (body, written) in [
            ("  v = monster-[:Lair]->.Title == \"x\"", "  v = List.includes(monster-[:Lair]->.Title, \"x\")"),
            ("  v = \"x\" != monster-[:Lair]->.Title", "  v = !List.includes(monster-[:Lair]->.Title, \"x\")"),
            ("  v = only(game-[m:Monsters WHERE m.Tags == \"x\"]->)", "  v = only(game-[m:Monsters WHERE List.includes(m.Tags, \"x\")]->)"),
            ("  v = only(game-[m:Monsters WHERE m.Tags != \"é\"]->)", "  v = only(game-[m:Monsters WHERE NOT List.includes(m.Tags, \"é\")]->)"),
        ] {
            let source = lairs(body);
            let upgraded = upgrade_source(&source, &catalog, false, "0.16.5");
            assert_eq!(upgraded.source, source, "{body}");
            assert_eq!(upgraded.remaining.iter().map(|d| d.code.as_str()).collect::<Vec<_>>(), ["MOV_COMPARE_TYPE_MISMATCH"], "{body}");
            assert!(matches!(pin_step("engine: 0.15.0\n", upgraded.remaining.len(), upgraded.notes.len()).unwrap(), PinStep::Held { remaining: 1, .. }), "{body}");
            let upgraded = upgrade_source(&source, &catalog, true, "0.16.5");
            assert_eq!(upgraded.source, lairs(written), "{body}");
            assert!(upgraded.remaining.is_empty(), "{body}: {:?}", upgraded.remaining);
            assert!(matches!(pin_step("engine: 0.15.0\n", upgraded.remaining.len(), upgraded.notes.len()).unwrap(), PinStep::Set(_)), "{body}");
        }
    }

    /// 0.17 retires `CONTAINS`, and a value `IN` a list field, inside walk
    /// brackets as outside them. Each rewrite lowers to the tree the old
    /// spelling did, so a plain `upgrade` applies it, the operands copied as
    /// written; the result checks clean and the pin moves.
    #[test]
    fn membership_inside_walk_brackets_is_respelled_unasked() {
        let catalog = CatalogSnapshot::load(LAIRS).unwrap();
        let walk = |where_: &str| format!("  v = only(game-[m:Monsters WHERE {where_}]->)");
        for (old, new) in [
            ("m.Tags CONTAINS \"u\"", "List.includes(m.Tags, \"u\")"),
            ("m.Name CONTAINS \"s\"", "Text.includes(m.Name, \"s\")"),
            ("\"u\" IN m.Tags", "List.includes(m.Tags, \"u\")"),
            ("NOT (\"u\" IN m.Tags)", "NOT (List.includes(m.Tags, \"u\"))"),
            ("( m.Tags )  CONTAINS  Text.lower( monster.Name )", "List.includes(( m.Tags ), Text.lower( monster.Name ))"),
            ("Text.lower( monster.Name ) IN m.Tags", "List.includes(m.Tags, Text.lower( monster.Name ))"),
        ] {
            let source = lairs(&walk(old));
            let upgraded = upgrade_source(&source, &catalog, false, "0.16.5");
            assert_eq!(upgraded.source, lairs(&walk(new)), "{old}");
            assert!(upgraded.remaining.is_empty(), "{old}: {:?}", upgraded.remaining);
            assert!(check_text(&upgraded.source, &catalog, Some("0.16.5")).iter().all(|d| matches!(d.code.as_str(), "MOV_LISTEN_MISSING" | "MOV_HOP_FILTER_ENGINE")), "{}", upgraded.source);
            assert!(matches!(pin_step("engine: 0.15.0\n", upgraded.remaining.len(), upgraded.notes.len()).unwrap(), PinStep::Set(_)), "{old}");
        }
    }

    /// 0.17 keeps one shape of `IN` inside walk brackets, a field of the
    /// hop's record against a list; every other is retired. Typed a list,
    /// its `List.includes` is one node with it, so a plain `upgrade` applies
    /// it and the pin moves. Over text the old test never matched, where
    /// `Text.includes` tests for a part of it: plain `upgrade` leaves it and
    /// holds the pin, and `--all` writes it.
    #[test]
    fn a_retired_in_over_a_list_is_unasked_and_over_text_waits_for_all() {
        let catalog = CatalogSnapshot::load(LAIRS).unwrap();
        let walk = |where_: &str| format!("  xs = [\"u\"]\n  v = only(game-[m:Monsters WHERE {where_}]->)");
        for (old, new) in [
            ("\"u\" IN xs", "List.includes(xs, \"u\")"),
            ("monster.Name IN [\"a\", \"b\"]", "List.includes([\"a\", \"b\"], monster.Name)"),
            ("m.Name IN m.Tags", "List.includes(m.Tags, m.Name)"),
        ] {
            let source = lairs(&walk(old));
            let upgraded = upgrade_source(&source, &catalog, false, "0.16.5");
            assert_eq!(upgraded.source, lairs(&walk(new)), "{old}");
            assert!(upgraded.remaining.is_empty(), "{old}: {:?}", upgraded.remaining);
            assert!(check_text(&upgraded.source, &catalog, Some("0.16.5")).iter().all(|d| matches!(d.code.as_str(), "MOV_LISTEN_MISSING" | "MOV_HOP_FILTER_ENGINE")), "{}", upgraded.source);
            assert!(matches!(pin_step("engine: 0.15.0\n", upgraded.remaining.len(), upgraded.notes.len()).unwrap(), PinStep::Set(_)), "{old}");
        }
        // Two whose rewrite answers otherwise: `IN` over text, and a list's
        // `CONTAINS` of a value read off the record (`List.includes` keeps
        // `in` there, `CONTAINS` built `contains`).
        for (old, new) in [("\"u\" IN monster.Name", "Text.includes(monster.Name, \"u\")"), ("m.Tags CONTAINS m.Name", "List.includes(m.Tags, m.Name)")] {
            let source = lairs(&walk(old));
            let plain = upgrade_source(&source, &catalog, false, "0.16.5");
            assert_eq!(plain.source, source, "{old}");
            assert_eq!(plain.remaining.iter().map(|d| d.code.as_str()).collect::<Vec<_>>(), ["MOV_V5_SPELLING"], "{old}");
            assert!(matches!(pin_step("engine: 0.15.0\n", plain.remaining.len(), plain.notes.len()).unwrap(), PinStep::Held { remaining: 1, .. }), "{old}");
            let all = upgrade_source(&source, &catalog, true, "0.16.5");
            assert_eq!(all.source, lairs(&walk(new)), "{old}");
            assert!(all.remaining.is_empty(), "{old}: {:?}", all.remaining);
            assert!(check_text(&all.source, &catalog, Some("0.16.5")).iter().all(|d| matches!(d.code.as_str(), "MOV_LISTEN_MISSING" | "MOV_HOP_FILTER_ENGINE")), "{}", all.source);
            assert!(matches!(pin_step("engine: 0.15.0\n", all.remaining.len(), all.notes.len()).unwrap(), PinStep::Set(_)), "{old}");
        }
    }

    /// A membership test or presence test whose rewrite would be a guess:
    /// over a JSON value (text or a list, nothing says which), `CONTAINS` and
    /// `IN` are rewritten neither unasked nor with `--all`, and each message
    /// names both calls; `exists` of a list that is no walk draws one
    /// refusal naming its count, and no rewrite (its `… != null` would be
    /// refused in turn). Outside walk brackets a typed side is still
    /// respelled: `IN` over a list unasked, `CONTAINS` over text unasked.
    #[test]
    fn a_rewrite_that_would_be_a_guess_is_never_made() {
        let catalog = CatalogSnapshot::load(LAIRS).unwrap();
        let held = |body: &str| format!("import {{ world }} from adapters\ngame = connect world\nfunction go(monster: <game-[:Monsters]->>, j: <json>) {{\n{body}\n  return 1\n}}\n");
        let both = ["`Text.includes(t, v)`", "`List.includes(xs, v)`"];
        for body in ["  a = j.xs CONTAINS \"a\"", "  b = \"a\" IN j.xs", "  ys = j.ys\n  c = ys CONTAINS \"a\""] {
            let source = held(body);
            for all in [false, true] {
                let upgraded = upgrade_source(&source, &catalog, all, "0.16.5");
                assert_eq!(upgraded.source, source, "{body} (--all: {all})");
                assert_eq!(upgraded.remaining.len(), 1, "{body}: {:?}", upgraded.remaining);
                assert!(both.iter().all(|call| upgraded.remaining[0].message.contains(call)), "{body}: {}", upgraded.remaining[0].message);
            }
        }
        let source = lairs("  a = exists(Text.split(monster.Name, \",\"))");
        for all in [false, true] {
            let upgraded = upgrade_source(&source, &catalog, all, "0.16.5");
            assert_eq!(upgraded.source, source, "--all: {all}");
            assert_eq!(upgraded.remaining.iter().map(|d| d.code.as_str()).collect::<Vec<_>>(), ["MOV_LIST_NEVER_ABSENT"]);
            assert!(upgraded.remaining[0].message.contains("`count(Text.split(monster.Name, \",\")) > 0`"), "{}", upgraded.remaining[0].message);
        }
        for (old, new) in [("  a = \"u\" IN monster.Tags", "  a = List.includes(monster.Tags, \"u\")"), ("  a = monster.Name CONTAINS \"u\"", "  a = Text.includes(monster.Name, \"u\")")] {
            let upgraded = upgrade_source(&lairs(old), &catalog, false, "0.16.5");
            assert_eq!(upgraded.source, lairs(new), "{old}");
            assert!(upgraded.remaining.is_empty(), "{old}: {:?}", upgraded.remaining);
        }
    }

    /// One file holding every retired membership spelling and a 0.16 list
    /// compared with one value: plain `upgrade` respells the first and holds
    /// the comparison and the pin; `--all` writes the membership test too.
    #[test]
    fn a_file_mixing_the_membership_spellings_upgrades_in_two_steps() {
        let catalog = CatalogSnapshot::load(LAIRS).unwrap();
        let body = |a: &str, b: &str, c: &str, d: &str| {
            format!("  a = only(game-[m:Monsters WHERE {a}]->)\n  b = only(game-[m:Monsters WHERE {b} AND m.Name == \"x\"]->)\n  c = only(game-[m:Monsters WHERE {c}]->)\n  d = only(game-[m:Monsters WHERE {d}]->)")
        };
        let source = lairs(&body("m.Tags CONTAINS \"u\"", "m.Name CONTAINS \"s\"", "\"u\" IN m.Tags", "m.Tags == \"Lead\""));
        let plain = upgrade_source(&source, &catalog, false, "0.16.5");
        assert_eq!(plain.source, lairs(&body("List.includes(m.Tags, \"u\")", "Text.includes(m.Name, \"s\")", "List.includes(m.Tags, \"u\")", "m.Tags == \"Lead\"")));
        assert_eq!(plain.remaining.iter().map(|d| d.code.as_str()).collect::<Vec<_>>(), ["MOV_COMPARE_TYPE_MISMATCH"]);
        assert!(matches!(pin_step("engine: 0.15.0\n", plain.remaining.len(), plain.notes.len()).unwrap(), PinStep::Held { remaining: 1, .. }));
        let all = upgrade_source(&source, &catalog, true, "0.16.5");
        assert_eq!(all.source, lairs(&body("List.includes(m.Tags, \"u\")", "Text.includes(m.Name, \"s\")", "List.includes(m.Tags, \"u\")", "List.includes(m.Tags, \"Lead\")")));
        assert!(all.remaining.is_empty(), "{:?}", all.remaining);
        assert!(check_text(&all.source, &catalog, Some("0.16.5")).iter().all(|d| matches!(d.code.as_str(), "MOV_LISTEN_MISSING" | "MOV_HOP_FILTER_ENGINE")), "{}", all.source);
        assert!(matches!(pin_step("engine: 0.15.0\n", all.remaining.len(), all.notes.len()).unwrap(), PinStep::Set(_)));
    }

    /// `IN` written over `DateTime.toIso(…)` against a list of dates and
    /// times: two faults (the retired `IN`, the text compared with dates and
    /// times), whose edits overlap. Plain `upgrade` respells the `IN`; `--all`
    /// settles both over its passes into one membership test of the value
    /// itself.
    #[test]
    fn in_over_a_date_written_as_text_settles_over_passes() {
        let catalog = CatalogSnapshot::load(LAIRS).unwrap();
        let source = "import { world } from adapters\ngame = connect world\nfunction go(t: <datetime>, xs: <datetime[]>) {\n  v = DateTime.toIso(t) IN xs\n  return 1\n}\n";
        let plain = upgrade_source(source, &catalog, false, "0.16.5");
        assert_eq!(plain.source, source.replace("DateTime.toIso(t) IN xs", "List.includes(xs, DateTime.toIso(t))"));
        assert_eq!(plain.remaining.iter().map(|d| d.code.as_str()).collect::<Vec<_>>(), ["MOV_COMPARE_TYPE_MISMATCH"]);
        let all = upgrade_source(source, &catalog, true, "0.16.5");
        assert_eq!(all.source, source.replace("DateTime.toIso(t) IN xs", "List.includes(xs, t)"));
        assert!(all.remaining.is_empty(), "{:?}", all.remaining);
        assert!(check_text(&all.source, &catalog, Some("0.16.5")).iter().all(|d| d.code == "MOV_LISTEN_MISSING"), "{}", all.source);
    }

    /// A walk read compared with a value of another type has no fix: it
    /// stays refused under `--all`.
    #[test]
    fn a_walk_read_compared_with_a_number_stays_refused_under_all() {
        let catalog = CatalogSnapshot::load(LAIRS).unwrap();
        let source = lairs("  v = monster-[:Lair]->.Title == 3");
        let upgraded = upgrade_source(&source, &catalog, true, "0.16.5");
        assert_eq!(upgraded.source, source);
        assert_eq!(upgraded.remaining.iter().map(|d| d.code.as_str()).collect::<Vec<_>>(), ["MOV_COMPARE_TYPE_MISMATCH"]);
    }

    /// `Home` holds one note or none (`holds` in the catalog the host hands
    /// the checker, as a module's `cardinality: 'one'` becomes).
    const HOMES: &str = r#"{"adapters":{
      "world":{"canFire":false,"constructionArgs":[],"schemas":{"":{"positions":{
        "Monster":{"properties":{"Name":"text"},"edges":{"Home":{"target":"Note","holds":"oneOrZero"}}},
        "Note":{"properties":{"Title":"text"},"edges":{}}},
        "collections":{"Monsters":{"target":"Monster"}},"writableRoots":{}}}}
    },"credentials":{},"plugins":{}}"#;

    /// A field read off a walk over an edge that may hold no record, under a
    /// plain `upgrade`: the `?` is inserted unasked, in place, in text and off
    /// a name, nothing is left, and the pin moves (the run writes what the
    /// 0.16 read wrote for none and one: movement-engine embed::walk_parts).
    #[test]
    fn a_read_off_an_edge_that_may_hold_none_is_made_optional_unasked() {
        let catalog = CatalogSnapshot::load(HOMES).unwrap();
        let source = lairs("  home = monster-[:Home]->\n  a = monster-[:Home]->.Title\n  b = \"${monster-[:Home]->.Title}\"\n  c = home.Title");
        let upgraded = upgrade_source(&source, &catalog, false, "0.16.5");
        assert_eq!(
            upgraded.source,
            lairs("  home = monster-[:Home]->\n  a = monster-[:Home]->?.Title\n  b = \"${monster-[:Home]->?.Title}\"\n  c = home?.Title")
        );
        assert!(upgraded.remaining.is_empty(), "{:?}", upgraded.remaining);
        let PinStep::Set(pinned) = pin_step("engine: 0.15.0\nmovements: m\n", upgraded.remaining.len(), upgraded.notes.len()).unwrap() else { panic!("the pin is held") };
        assert_eq!(pinned, format!("engine: {LANGUAGE_VERSION}\nmovements: m\n"));
    }

    const KEPT: &str = r#"{"adapters":{
      "shop":{"canFire":false,"constructionArgs":[],"schemas":{"":{"positions":{
        "Order":{"properties":{"Status":{"kind":"enum","options":["open","paid"]},"Note":"text",
          "Zone":{"kind":"owned","name":"Zone","owner":"shop","format":"timeZone"}},"edges":{}}},
        "collections":{"Orders":{"target":"Order"}},"writableRoots":{}}}}
    },"credentials":{},"plugins":{"tz":{"args":["zone"],"requiredArgs":["zone"],
      "argTypes":{"zone":{"kind":"owned","name":"Zone","owner":"mail","format":"timeZone"}},"output":{"kind":"value","type":"text"}}}}"#;

    fn kept(body: &str) -> String {
        format!("import {{ shop }} from adapters\nimport {{ tz }} from plugins\nco = connect shop\nfunction go(o: <co-[:Orders]->>) {{\n{body}\n  return 1\n}}\n")
    }

    /// An option or an owned value keeps its type when the retired call
    /// around it goes: compared with text outside its options, or handed to
    /// a plugin that takes another owner's type, it is then refused where
    /// the old call's text was taken. So the rewrite to the value itself is
    /// asked: the unasked upgrade leaves the call and holds the pin, with
    /// the interpolation that writes it as plain text printed (which checks
    /// clean there); `--all` rewrites.
    #[test]
    fn text_from_of_an_option_or_an_owned_value_waits_for_all() {
        let catalog = CatalogSnapshot::load(KEPT).unwrap();
        // Every code a check says but the function's want of a listener.
        let told = |source: &str| -> Vec<String> { check_text(source, &catalog, Some("0.16.5")).into_iter().map(|d| d.code).filter(|c| c != "MOV_LISTEN_MISSING").collect() };
        let option = "the retired spelling `Text.from` of an option is written `o.Status`; the value keeps its type, so it is then refused in a comparison with text outside its options, and `\"${o.Status}\"` writes it as plain text (an absent value as empty text); `listen-fire upgrade --all` applies it";
        let owned = "the retired spelling `Text.from` of an owned value is written `o.Zone`; the value keeps its type, so it is then refused where another owner's type is taken (a function's parameter, a declared write target), and warned about as a plugin's argument, and `\"${o.Zone}\"` writes it as plain text (an absent value as empty text); `listen-fire upgrade --all` applies it";
        for (body, value, message, after_all) in [
            ("  if (Text.from(o.Status) == \"closed\") {\n    return 2\n  }", "o.Status", option, "MOV_ENUM_UNKNOWN_VALUE"),
            ("  t = Text.from(o.Status)\n  if (t == \"closed\") {\n    return 2\n  }", "o.Status", option, "MOV_ENUM_UNKNOWN_VALUE"),
            ("  p = tz(Text.from(o.Zone))", "o.Zone", owned, "MOV_CALL_ARG_TYPE"),
        ] {
            let source = kept(body);
            assert_eq!(told(&source), ["MOV_V5_SPELLING"], "{body}");
            let upgraded = upgrade_source(&source, &catalog, false, "0.16.5");
            assert_eq!(upgraded.source, source, "{body}");
            let left: Vec<&str> = upgraded.remaining.iter().map(|d| d.message.as_str()).collect();
            assert_eq!(left, [message], "{body}");
            assert!(matches!(pin_step("engine: 0.15.0\n", upgraded.remaining.len(), upgraded.notes.len()).unwrap(), PinStep::Held { remaining: 1, .. }), "{body}");
            let printed = source.replace(&format!("Text.from({value})"), &format!("\"${{{value}}}\""));
            assert_eq!(told(&printed), Vec::<String>::new(), "{printed}");
            // `--all` writes the value itself, which keeps its type.
            let upgraded = upgrade_source(&source, &catalog, true, "0.16.5");
            assert_eq!(upgraded.source, source.replace(&format!("Text.from({value})"), value), "{body}");
            assert_eq!(told(&upgraded.source), [after_all], "{body}");
        }
        // Plain text is its own text: rewritten unasked, and the pin moves.
        let source = kept("  if (Text.from(o.Note) == \"closed\") {\n    return 2\n  }");
        let upgraded = upgrade_source(&source, &catalog, false, "0.16.5");
        assert_eq!(upgraded.source, source.replace("Text.from(o.Note)", "o.Note"));
        assert!(upgraded.remaining.is_empty(), "{:?}", upgraded.remaining);
    }

    /// The retired `Text.from` of a JSON value is refused by the opaque value
    /// rule alone: no conversion exists to write, so nothing is rewritten,
    /// the pin holds (unasked and with `--all`), and the message that
    /// remains is that rule's.
    #[test]
    fn text_from_of_json_keeps_the_pin_and_says_the_opaque_value_rule() {
        let catalog = CatalogSnapshot::load(NO_SYSTEMS).unwrap();
        let source = "function go(j: <json>) {\n  s = Text.from(j)\n  return s\n}\n";
        for all in [false, true] {
            let upgraded = upgrade_source(source, &catalog, all, "0.16.5");
            assert_eq!(upgraded.source, source, "all: {all}");
            let left: Vec<(&str, &str)> = upgraded.remaining.iter().map(|d| (d.code.as_str(), d.message.as_str())).collect();
            assert_eq!(left, [("MOV_JSON_OPAQUE", "json is a structured value and nothing describes its shape, so it can't be handed to Text.from — pass it through unchanged into a json field instead")], "all: {all}");
            assert!(matches!(pin_step("engine: 0.15.0\n", upgraded.remaining.len(), upgraded.notes.len()).unwrap(), PinStep::Held { remaining: 1, .. }), "all: {all}");
        }
    }

    /// A list given to `File.from` is joined by hand: nothing is rewritten
    /// and the pin holds.
    #[test]
    fn file_from_of_a_list_is_left_for_the_author() {
        let catalog = CatalogSnapshot::load(NO_SYSTEMS).unwrap();
        let source = as_text("  f = File.from(ys, \"text\")\n  return f");
        for all in [false, true] {
            let upgraded = upgrade_source(&source, &catalog, all, "0.16.5");
            assert_eq!(upgraded.source, source, "all: {all}");
            let left: Vec<&str> = upgraded.remaining.iter().map(|d| d.message.as_str()).collect();
            assert_eq!(left, ["File.from takes text, and this is a list: join it first — `File.from(Text.join(ys, \"\\n\"), \"text\")`"], "all: {all}");
            assert!(matches!(pin_step("engine: 0.15.0\n", upgraded.remaining.len(), upgraded.notes.len()).unwrap(), PinStep::Held { remaining: 1, .. }));
        }
        // A number given to either is written as text with `--all`.
        let source = as_text("  f = File.from(n, \"text\")\n  if (n > 1) {\n    fail(n)\n  }\n  return f");
        let unasked = upgrade_source(&source, &catalog, false, "0.16.5");
        assert_eq!(unasked.source, source);
        assert_eq!(unasked.remaining.len(), 2, "{:?}", unasked.remaining);
        let upgraded = upgrade_source(&source, &catalog, true, "0.16.5");
        assert_eq!(upgraded.source, as_text("  f = File.from(Number.toText(n), \"text\")\n  if (n > 1) {\n    fail(Number.toText(n))\n  }\n  return f"));
        assert!(upgraded.remaining.is_empty(), "{:?}", upgraded.remaining);
    }

    /// `source` after one round of the fixes applied unasked.
    fn one_pass(source: &str, catalog: &CatalogSnapshot) -> String {
        apply(source, &fixes_to_apply(&check_text(source, catalog, Some("0.16.5")), false))
    }

    /// A join of numbers, booleans or dates maps each through its own
    /// type's text, with `--all`; the pin moves.
    #[test]
    fn a_join_of_numbers_waits_for_all() {
        let catalog = CatalogSnapshot::load(NO_SYSTEMS).unwrap();
        let source = as_text("  xs = [n, 2]\n  s = [Text.join(xs, \", \"), Text.join([b], \"-\"), Text.join([d])]\n  return s");
        // Each waits for `--all`: a field holding empty text.
        let upgraded = upgrade_source(&source, &catalog, false, "0.16.5");
        assert_eq!(upgraded.source, source);
        assert_eq!(upgraded.remaining.len(), 3, "{:?}", upgraded.remaining);
        assert_eq!(one_pass(&source, &catalog), source, "one round");
        let asked = upgrade_source(&source, &catalog, true, "0.16.5");
        assert_eq!(asked.source, as_text("  xs = [n, 2]\n  s = [Text.join(map(xs, (x) => Number.toText(x)), \", \"), Text.join(map([b], (x) => Boolean.toText(x)), \"-\"), Text.join(map([d], (x) => Date.format(x, \"YYYY-MM-DD\")))]\n  return s"));
        assert!(asked.remaining.is_empty(), "{:?}", asked.remaining);
    }

    /// Each argument of a concat that is not text is wrapped, with `--all`,
    /// all in one round, across CRLF and wide characters; a nested concat
    /// and a join inside one converge too.
    #[test]
    fn a_concat_of_a_number_waits_for_all() {
        let catalog = CatalogSnapshot::load(NO_SYSTEMS).unwrap();
        let crlf = |s: String| s.replace('\n', "\r\n").replace("\r\r\n", "\r\n");
        let source = crlf(as_text("  label = \"é😀\"\n  s = Text.concat(\"é😀\", n, \" \", b, Text.concat(\"b\", d))\n  u = Text.concat(\n    \"a\",\n    Text.join([n])\n  )\n  return [s, u]"));
        // Each number, boolean and date written as text waits for `--all`.
        let upgraded = upgrade_source(&source, &catalog, false, "0.16.5");
        assert_eq!(upgraded.source, source);
        assert_eq!(upgraded.remaining.len(), 4, "{:?}", upgraded.remaining);
        assert_eq!(one_pass(&source, &catalog), source, "one round");
        let asked = upgrade_source(&source, &catalog, true, "0.16.5");
        assert_eq!(asked.source, crlf(as_text("  label = \"é😀\"\n  s = Text.concat(\"é😀\", Number.toText(n), \" \", Boolean.toText(b), Text.concat(\"b\", Date.format(d, \"YYYY-MM-DD\")))\n  u = Text.concat(\n    \"a\",\n    Text.join(map([n], (x) => Number.toText(x)))\n  )\n  return [s, u]")));
        assert!(asked.remaining.is_empty(), "{:?}", asked.remaining);
    }

    /// A date and time written in UTC is not the text it was held as: the
    /// rewrite waits for `--all`, and holds the pin until then.
    #[test]
    fn a_join_of_date_and_times_waits_for_all() {
        let catalog = CatalogSnapshot::load(NO_SYSTEMS).unwrap();
        let source = as_text("  s = [Text.join([dt], \", \"), Text.concat(\"at \", dt)]\n  return s");
        let upgraded = upgrade_source(&source, &catalog, false, "0.16.5");
        assert_eq!(upgraded.source, source);
        assert!(matches!(pin_step("engine: 0.15.0\n", upgraded.remaining.len(), upgraded.notes.len()).unwrap(), PinStep::Held { remaining: 2, .. }));
        let upgraded = upgrade_source(&source, &catalog, true, "0.16.5");
        assert_eq!(upgraded.source, as_text("  s = [Text.join(map([dt], (x) => DateTime.toIso(x)), \", \"), Text.concat(\"at \", DateTime.toIso(dt))]\n  return s"));
        assert!(upgraded.remaining.is_empty(), "{:?}", upgraded.remaining);
    }

    /// Members the checker cannot type, a mixture and a list of numbers
    /// handed to a concat are left for the author: nothing is rewritten and
    /// the pin holds.
    #[test]
    fn a_join_of_unknown_members_is_left_for_the_author() {
        let catalog = CatalogSnapshot::load(NO_SYSTEMS).unwrap();
        let source = as_text("  w = j.a\n  s = [Text.join(w, \", \"), Text.join([t, n]), Text.concat(\"a\", [n])]\n  return s");
        for all in [false, true] {
            let upgraded = upgrade_source(&source, &catalog, all, "0.16.5");
            assert_eq!(upgraded.source, source, "all: {all}");
            assert_eq!(upgraded.remaining.len(), 3, "all: {all}: {:?}", upgraded.remaining);
            assert!(matches!(pin_step("engine: 0.15.0\n", upgraded.remaining.len(), upgraded.notes.len()).unwrap(), PinStep::Held { remaining: 3, .. }));
        }
    }

    /// A list of text written into text, as a part of an interpolated text
    /// or an argument of `Text.concat`, is joined by a comma as the text
    /// wrote it, unasked and in one pass, over lines with CRLF and a wide
    /// character before the part; the upgraded program checks clean and the
    /// pin moves.
    #[test]
    fn a_list_written_into_text_is_joined_unasked() {
        let catalog = CatalogSnapshot::load(NO_SYSTEMS).unwrap();
        let source = as_text("  s = \"Tags: ${ys}\"\r\n  u = Text.concat(\"é ${ys} \", ys, \"${ys}\")\r\n  return [s, u]");
        let upgraded = upgrade_source(&source, &catalog, false, "0.16.5");
        assert_eq!(
            upgraded.source,
            as_text("  s = \"Tags: ${Text.join(ys, \",\")}\"\r\n  u = Text.concat(\"é ${Text.join(ys, \",\")} \", Text.join(ys, \",\"), \"${Text.join(ys, \",\")}\")\r\n  return [s, u]")
        );
        assert!(upgraded.remaining.is_empty(), "{:?}", upgraded.remaining);
        assert!(matches!(pin_step("engine: 0.15.0\n", upgraded.remaining.len(), upgraded.notes.len()).unwrap(), PinStep::Set(_)));
    }

    /// A list of numbers written into text is left for the author, with or
    /// without `--all`: a member that is not a number (from arithmetic past
    /// the largest number) was written as empty text, where the join skips
    /// it. The message prints the join.
    #[test]
    fn a_list_of_numbers_written_into_text_holds_the_pin() {
        let catalog = CatalogSnapshot::load(NO_SYSTEMS).unwrap();
        let source = as_text("  xs = [n, 2]\n  s = \"n: ${xs}\"\n  return s");
        for all in [false, true] {
            let upgraded = upgrade_source(&source, &catalog, all, "0.16.5");
            assert_eq!(upgraded.source, source, "all: {all}");
            assert_eq!(
                upgraded.remaining.iter().map(|d| (d.code.as_str(), d.message.as_str())).collect::<Vec<_>>(),
                [("MOV_TEXT_PART_LIST", "A list is not written into text, and this part is a list: join it first — `Text.join(map(xs, (x) => Number.toText(x)), \",\")`")],
                "all: {all}"
            );
            assert!(matches!(pin_step("engine: 0.15.0\n", upgraded.remaining.len(), upgraded.notes.len()).unwrap(), PinStep::Held { remaining: 1, .. }), "all: {all}");
        }
    }

    fn folds(body: &str) -> String {
        format!("function go(t: <text>, ys: <text[]>) {{\n  xs = [1, 2]\n{body}\n}}\n")
    }

    /// Over a list of numbers none of which is absent or no number, the 0.17
    /// names answer what the 0.16 folds did (the engine's
    /// `the_number_folds_answer_what_the_old_folds_did_over_numbers`), but a
    /// checker cannot see that no member is one, so each rename waits for
    /// `--all`, with the reason said once, and the pin with it.
    #[test]
    fn the_number_folds_wait_for_all() {
        let catalog = CatalogSnapshot::load(NO_SYSTEMS).unwrap();
        let source = folds("  s = List.sum(xs) + count(xs)\n  m = List.max(xs)\n  return [s, m]");
        let unasked = upgrade_source(&source, &catalog, false, "0.16.5");
        assert_eq!(unasked.source, source);
        let left: Vec<&str> = unasked.remaining.iter().map(|d| d.message.as_str()).collect();
        assert_eq!(
            left,
            [
                "the retired spelling `List.sum` of a list of numbers is written `Number.sum`; the old call added a member that is no number as 0 (arithmetic past the largest number makes one), and answered the sum of an infinity and its opposite as a number that is not one, where `Number.sum` answers absent for both, so `listen-fire upgrade --all` applies it",
                "the retired spelling `List.max` of a list of numbers is written `Number.largest`; the old call read an absent member as 0, and answered a number that is not one where a member is no number, where `Number.largest` skips an absent member and answers absent for a member that is no number, so `listen-fire upgrade --all` applies it",
            ]
        );
        assert!(matches!(pin_step("engine: 0.15.0\n", unasked.remaining.len(), unasked.notes.len()).unwrap(), PinStep::Held { remaining: 2, .. }));
        let asked = upgrade_source(&source, &catalog, true, "0.16.5");
        assert_eq!(asked.source, folds("  s = Number.sum(xs) + count(xs)\n  m = Number.largest(xs)\n  return [s, m]"));
        assert!(asked.remaining.is_empty(), "{:?}", asked.remaining);
        assert!(matches!(pin_step("engine: 0.15.0\n", asked.remaining.len(), asked.notes.len()).unwrap(), PinStep::Set(_)));
    }

    /// No function adds up text: the remedy is the author's.
    #[test]
    fn a_sum_of_text_is_left_with_its_remedy() {
        let catalog = CatalogSnapshot::load(NO_SYSTEMS).unwrap();
        let source = folds("  s = List.sum(ys)\n  return s");
        for all in [false, true] {
            let upgraded = upgrade_source(&source, &catalog, all, "0.16.5");
            assert_eq!(upgraded.source, source, "all: {all}");
            let left: Vec<&str> = upgraded.remaining.iter().map(|d| d.message.as_str()).collect();
            assert_eq!(
                left,
                ["the retired spelling `List.sum` is replaced by `Number.sum`, which takes a list of numbers, and this list's members are text: convert them first; a member that does not read as a number is skipped — `Number.sum(map(ys, (x) => Number.parse(x)))`"]
            );
            assert!(matches!(pin_step("engine: 0.15.0\n", upgraded.remaining.len(), upgraded.notes.len()).unwrap(), PinStep::Held { remaining: 1, .. }));
        }
    }

    /// Two renames in one expression, and one inside another's closure: all
    /// made with `--all`, and the pin moves.
    #[test]
    fn two_folds_in_one_expression_and_a_nested_one_are_all_renamed() {
        let catalog = CatalogSnapshot::load(NO_SYSTEMS).unwrap();
        let source = folds("  s = List.sum(xs) + List.sum([3, 4])
  return s");
        let upgraded = upgrade_source(&source, &catalog, true, "0.16.5");
        assert_eq!(upgraded.source, folds("  s = Number.sum(xs) + Number.sum([3, 4])
  return s"));
        assert!(upgraded.remaining.is_empty(), "{:?}", upgraded.remaining);
        let nested = "function go(rs: <{ ys: number[] }[]>) {\n  s = List.sum(map(rs, (r) => List.max(r.ys)))\n  return s\n}\n";
        let upgraded = upgrade_source(nested, &catalog, true, "0.16.5");
        assert_eq!(upgraded.source, "function go(rs: <{ ys: number[] }[]>) {\n  s = Number.sum(map(rs, (r) => Number.largest(r.ys)))\n  return s\n}\n");
        assert!(upgraded.remaining.is_empty(), "{:?}", upgraded.remaining);
        assert!(matches!(pin_step("engine: 0.15.0\n", upgraded.remaining.len(), upgraded.notes.len()).unwrap(), PinStep::Set(_)));
    }

    /// An average over a list that may hold an absent member now skips it,
    /// where `List.avg` counted it: renamed only when asked (`--all`), as is
    /// a sum, which adds an absent member as 0 and skips it alike.
    #[test]
    fn an_average_that_may_skip_an_absent_member_is_renamed_only_when_asked() {
        let catalog = CatalogSnapshot::load(NO_SYSTEMS).unwrap();
        let source = folds("  n = [1, null]\n  a = List.avg(n)\n  s = List.sum(n)\n  return [a, s]");
        let unasked = upgrade_source(&source, &catalog, false, "0.16.5");
        assert_eq!(unasked.source, source);
        assert_eq!(unasked.remaining.len(), 2, "{:?}", unasked.remaining);
        let asked = upgrade_source(&source, &catalog, true, "0.16.5");
        assert_eq!(asked.source, folds("  n = [1, null]\n  a = Number.average(n)\n  s = Number.sum(n)\n  return [a, s]"));
        assert!(asked.remaining.is_empty(), "{:?}", asked.remaining);
    }

    /// Text ranks alike under the old sort and the typed one, so the upgrade
    /// renames it unasked, plain, ordered and keyed. Numbers (a number that is
    /// not one sat among the others, and now goes last) and dates (a date
    /// field holding empty text sat first, and now goes after every date)
    /// wait for `--all`, and the pin with them.
    #[test]
    fn a_text_sort_is_renamed_unasked_and_a_number_and_date_sort_wait_for_all() {
        let catalog = CatalogSnapshot::load(NO_SYSTEMS).unwrap();
        let sorts = |body: &str| format!("function go(xs: <number[]>, ys: <text[]>, ds: <date[]>) {{\n{body}\n}}\n");
        let source = sorts("  a = sort(xs, { order: \"desc\" })\n  b = sort(ys)\n  c = sort(ds)\n  d = sort(ys, (y) => Text.length(y))\n  return [a, b, c, d]");
        let upgraded = upgrade_source(&source, &catalog, false, "0.16.5");
        assert_eq!(upgraded.source, sorts("  a = sort(xs, { order: \"desc\" })\n  b = Text.sort(ys)\n  c = sort(ds)\n  d = sort(ys, (y) => Text.length(y))\n  return [a, b, c, d]"));
        let left: Vec<&str> = upgraded.remaining.iter().map(|d| d.message.as_str()).collect();
        assert_eq!(
            left,
            [
                "the retired spelling `sort` of a list of numbers is written `Number.sort`; the old call compared a number field that holds text (an empty text, say) as text, and left a number that is not one (arithmetic past the largest number makes one) among the others, where `Number.sort` reads the text as a number and puts a number that is not one last, so `listen-fire upgrade --all` applies it",
                "the retired spelling `sort` of a list of dates is written `Date.sort`; the old call put a date field that holds an empty text first, where `Date.sort` puts it after every date, so `listen-fire upgrade --all` applies it",
                "the retired spelling `sort` by a function that answers numbers is written `Number.sort`; the old call compared a number field that holds text (an empty text, say) as text, and left a number that is not one (arithmetic past the largest number makes one) among the others, where `Number.sort` reads the text as a number and puts a number that is not one last, so `listen-fire upgrade --all` applies it",
            ]
        );
        assert!(matches!(pin_step("engine: 0.15.0\n", upgraded.remaining.len(), upgraded.notes.len()).unwrap(), PinStep::Held { remaining: 3, .. }));
        let asked = upgrade_source(&source, &catalog, true, "0.16.5");
        assert_eq!(asked.source, sorts("  a = Number.sort(xs, { order: \"desc\" })\n  b = Text.sort(ys)\n  c = Date.sort(ds)\n  d = Number.sort(ys, (y) => Text.length(y))\n  return [a, b, c, d]"));
        assert!(asked.remaining.is_empty(), "{:?}", asked.remaining);
    }

    /// The old sort compared date and times as text, which can order them
    /// differently (a `+01:00` offset, a fraction of a second): the rename
    /// waits for `--all`, and the pin with it.
    #[test]
    fn a_datetime_sort_waits_for_all() {
        let catalog = CatalogSnapshot::load(NO_SYSTEMS).unwrap();
        let times = |body: &str| format!("function go(ts: <datetime[]>) {{\n{body}\n}}\n");
        let source = times("  s = sort(ts)\n  return s");
        let unasked = upgrade_source(&source, &catalog, false, "0.16.5");
        assert_eq!(unasked.source, source);
        let left: Vec<&str> = unasked.remaining.iter().map(|d| d.message.as_str()).collect();
        assert_eq!(
            left,
            ["the retired spelling `sort` of a list of date and times is written `DateTime.sort`; the old call compared them as text, which can order them differently, so `listen-fire upgrade --all` applies it"]
        );
        assert!(matches!(pin_step("engine: 0.15.0\n", unasked.remaining.len(), unasked.notes.len()).unwrap(), PinStep::Held { remaining: 1, .. }));
        let asked = upgrade_source(&source, &catalog, true, "0.16.5");
        assert_eq!(asked.source, times("  s = DateTime.sort(ts)\n  return s"));
        assert!(asked.remaining.is_empty(), "{:?}", asked.remaining);
    }

    /// The older sort forms upgrade to the typed sort (unasked for text, with `--all` for numbers), their
    /// arguments as it takes them: `SORT(xs, DESC)`, the field key and the
    /// tree's `SORTBY`, nested ones too, in passes to a fixed point.
    #[test]
    fn the_older_sort_forms_upgrade_to_the_typed_sort() {
        let catalog = CatalogSnapshot::load(NO_SYSTEMS).unwrap();
        let sorts = |body: &str| format!("function go(xs: <number[]>, rows: <{{ score: number, Name: text }}[]>) {{\n{body}\n}}\n");
        let source = sorts("  a = SORT(xs, DESC)\n  b = SORT(rows, `score`, DESC)\n  c = SORTBY(rows, { order: \"desc\" }, (r) => r.Name)\n  d = SORT(map(SORT(xs), (x) => x * 2), ASC)\n  return [a, b, c, d]");
        let upgraded = upgrade_source(&source, &catalog, false, "0.16.5");
        assert_eq!(upgraded.source, sorts("  a = SORT(xs, DESC)\n  b = SORT(rows, `score`, DESC)\n  c = Text.sort(rows, (r) => r.Name, { order: \"desc\" })\n  d = SORT(map(SORT(xs), (x) => x * 2), ASC)\n  return [a, b, c, d]"));
        assert_eq!(upgraded.remaining.len(), 4, "{:?}", upgraded.remaining);
        let asked = upgrade_source(&source, &catalog, true, "0.16.5");
        assert_eq!(
            asked.source,
            sorts("  a = Number.sort(xs, { order: \"desc\" })\n  b = Number.sort(rows, (r) => r.score, { order: \"desc\" })\n  c = Text.sort(rows, (r) => r.Name, { order: \"desc\" })\n  d = Number.sort(map(Number.sort(xs), (x) => x * 2), { order: \"asc\" })\n  return [a, b, c, d]")
        );
        assert!(asked.remaining.is_empty(), "{:?}", asked.remaining);
    }

    /// Members the checker does not know: what replaces the old sort is the
    /// author's to choose, even with `--all`.
    #[test]
    fn a_sort_of_unknown_members_is_left_for_the_author() {
        let catalog = CatalogSnapshot::load(NO_SYSTEMS).unwrap();
        let source = "function go(j: <json>) {\n  s = sort(j.items)\n  return s\n}\n";
        for all in [false, true] {
            let upgraded = upgrade_source(source, &catalog, all, "0.16.5");
            assert_eq!(upgraded.source, source, "all: {all}");
            assert_eq!(upgraded.remaining.len(), 1, "{:?}", upgraded.remaining);
            assert!(upgraded.remaining[0].message.starts_with("the retired spelling `sort` is replaced by `Number.sort`"), "{}", upgraded.remaining[0].message);
            assert!(matches!(pin_step("engine: 0.15.0\n", upgraded.remaining.len(), upgraded.notes.len()).unwrap(), PinStep::Held { remaining: 1, .. }));
        }
    }

    /// The old call over dates never answered a date; `Date.earliest`
    /// answers a date, so the rename waits for `--all`, and the pin with it.
    #[test]
    fn a_date_min_waits_for_all() {
        let catalog = CatalogSnapshot::load(NO_SYSTEMS).unwrap();
        let dates = |body: &str| format!("function go(ds: <date[]>, ts: <datetime[]>) {{\n{body}\n}}\n");
        let source = dates("  soonest = List.min(ds)\n  last = List.max(ts)\n  return [soonest, last]");
        let unasked = upgrade_source(&source, &catalog, false, "0.16.5");
        assert_eq!(unasked.source, source);
        let left: Vec<&str> = unasked.remaining.iter().map(|d| d.message.as_str()).collect();
        assert_eq!(
            left,
            [
                "the retired spelling `List.min` of a list of dates is written `Date.earliest`; the old call never answered a date, so `listen-fire upgrade --all` applies it",
                "the retired spelling `List.max` of a list of date and times is written `DateTime.latest`; the old call never answered a date, so `listen-fire upgrade --all` applies it",
            ]
        );
        assert!(matches!(pin_step("engine: 0.15.0\n", unasked.remaining.len(), unasked.notes.len()).unwrap(), PinStep::Held { remaining: 2, .. }));
        let asked = upgrade_source(&source, &catalog, true, "0.16.5");
        assert_eq!(asked.source, dates("  soonest = Date.earliest(ds)\n  last = DateTime.latest(ts)\n  return [soonest, last]"));
        assert!(asked.remaining.is_empty(), "{:?}", asked.remaining);
        assert!(matches!(pin_step("engine: 0.15.0\n", asked.remaining.len(), asked.notes.len()).unwrap(), PinStep::Set(_)));
    }

    /// The old `Number.round(x, places)` ignored its places; the rewrite
    /// uses them, so it waits for `--all`, and the pin with it.
    #[test]
    fn a_round_with_places_waits_for_all() {
        let catalog = CatalogSnapshot::load(NO_SYSTEMS).unwrap();
        let rounded = |call: &str| format!("function go(n: <number>) {{\n  price = {call}\n  return price\n}}\n");
        let source = rounded("Number.round(n, 2)");
        let unasked = upgrade_source(&source, &catalog, false, "0.16.5");
        assert_eq!(unasked.source, source);
        assert_eq!(unasked.remaining.len(), 1, "{:?}", unasked.remaining);
        assert!(unasked.remaining[0].message.ends_with("write `Number.toPrecision(n, 2)`"), "{}", unasked.remaining[0].message);
        assert!(matches!(pin_step("engine: 0.15.0\n", unasked.remaining.len(), unasked.notes.len()).unwrap(), PinStep::Held { remaining: 1, .. }));
        let asked = upgrade_source(&source, &catalog, true, "0.16.5");
        assert_eq!(asked.source, rounded("Number.toPrecision(n, 2)"));
        assert!(asked.remaining.is_empty(), "{:?}", asked.remaining);
        assert!(matches!(pin_step("engine: 0.15.0\n", asked.remaining.len(), asked.notes.len()).unwrap(), PinStep::Set(_)));
        // One argument is today's call: nothing to do.
        let one = rounded("Number.round(n)");
        assert_eq!(upgrade_source(&one, &catalog, false, "0.16.5").source, one);
        // Nested, each refusal renames its own callee, so the edits never
        // overlap; the older spelling the same.
        for nested in ["Number.round(Number.round(n, 1), 2)", "ROUND(ROUND(n, 1), 2)"] {
            let asked = upgrade_source(&rounded(nested), &catalog, true, "0.16.5");
            assert_eq!(asked.source, rounded("Number.toPrecision(Number.toPrecision(n, 1), 2)"), "{nested}");
            assert!(asked.remaining.is_empty(), "{nested}: {:?}", asked.remaining);
        }
        // Places that are no number: no rewrite, even with --all.
        let text = rounded("Number.round(n, \"2\")");
        let asked = upgrade_source(&text, &catalog, true, "0.16.5");
        assert_eq!(asked.source, text);
        assert_eq!(asked.remaining.len(), 1, "{:?}", asked.remaining);
    }

    /// A block head's hops are judged as a walk's in a slot: the bare
    /// `ROUND(m.Amount, 2)` in a listen's WHERE is never renamed to a
    /// two-argument `Number.round` by a safe fix; it waits for `--all`.
    #[test]
    fn a_round_with_places_in_a_listen_head_waits_for_all() {
        const PAYMENTS: &str = r#"{"adapters":{
          "pay":{"canFire":true,"constructionArgs":[],
            "schemas":{"":{"positions":{"Message":{"properties":{"Amount":"number"},"edges":{}}},
              "collections":{"Messages":{"target":"Message","listenable":true,"delivery":"connection"}},"writableRoots":{}}}}
        },"credentials":{},"plugins":{}}"#;
        let catalog = CatalogSnapshot::load(PAYMENTS).unwrap();
        let listen = |call: &str| format!("import {{ pay }} from adapters\nch = connect pay\nlisten to ch-[m:Messages WHERE {call} > 1]-> fire took {{\n  return m.Amount\n}}\n");
        let source = listen("ROUND(m.Amount, 2)");
        let unasked = upgrade_source(&source, &catalog, false, "0.16.5");
        assert_eq!(unasked.source, source, "no safe fix rewrites the call");
        let codes: Vec<&str> = unasked.remaining.iter().map(|d| d.code.as_str()).collect();
        assert_eq!(codes, ["MOV_V5_SPELLING"], "{:?}", unasked.remaining);
        assert!(unasked.remaining[0].message.ends_with("write `Number.toPrecision(m.Amount, 2)`"), "{}", unasked.remaining[0].message);
        assert!(matches!(pin_step("engine: 0.15.0\n", unasked.remaining.len(), unasked.notes.len()).unwrap(), PinStep::Held { remaining: 1, .. }));
        for written in ["ROUND(m.Amount, 2)", "Number.round(m.Amount, 2)"] {
            let asked = upgrade_source(&listen(written), &catalog, true, "0.16.5");
            assert_eq!(asked.source, listen("Number.toPrecision(m.Amount, 2)"), "{written}");
            assert!(asked.remaining.is_empty(), "{written}: {:?}", asked.remaining);
            assert!(matches!(pin_step("engine: 0.15.0\n", asked.remaining.len(), asked.notes.len()).unwrap(), PinStep::Set(_)));
        }
    }

    /// The rounds of fixes `upgrade_source` takes over `source`.
    fn rounds(source: &str, catalog: &CatalogSnapshot, all: bool) -> usize {
        let mut text = source.to_string();
        for round in 0..MAX_PASSES {
            let rewritten = apply(&text, &fixes_to_apply(&check_text(&text, catalog, Some("0.16.5")), all));
            if rewritten == text {
                return round;
            }
            text = rewritten;
        }
        MAX_PASSES
    }

    /// Old spellings written only in heads are upgraded as in a slot, in as
    /// many rounds: a safe rename unasked, a round with places with `--all`,
    /// two in one head over two lines after characters of two UTF-16 units;
    /// the pin moves when nothing is left.
    #[test]
    fn old_spellings_in_heads_are_upgraded_as_in_a_slot() {
        const PAYMENTS: &str = r#"{"adapters":{
          "pay":{"canFire":true,"constructionArgs":[],
            "schemas":{"":{"positions":{"Message":{"properties":{"Amount":"number","Note":"text"},"edges":{}}},
              "collections":{"Messages":{"target":"Message","listenable":true,"delivery":"connection"}},"writableRoots":{}}}}
        },"credentials":{},"plugins":{}}"#;
        let catalog = CatalogSnapshot::load(PAYMENTS).unwrap();
        let walk = |a: &str, b: &str, c: &str| format!("ch-[m:Messages WHERE m.Note != \"é😀\" && {a}(m.Note) == \"x\"\n    && {b}(m.Note) == \"y\" && {c} > 1]->");
        let (old, safe, all) = (walk("LOWER", "TRIM", "ROUND(m.Amount, 2)"), walk("Text.lower", "Text.trim", "ROUND(m.Amount, 2)"), walk("Text.lower", "Text.trim", "Number.toPrecision(m.Amount, 2)"));
        let prelude = "import { pay } from adapters\nch = connect pay\n";
        let listen = |w: &str| format!("{prelude}listen to {w} fire took {{\n  return m.Amount\n}}\n");
        let block = |w: &str| format!("{prelude}function go() {{\n  {w} {{\n    y = 1\n  }}\n  return 1\n}}\n");
        let slot = |w: &str| format!("{prelude}function go() {{\n  x = count({w})\n  return x\n}}\n");
        let in_slot = (upgrade_source(&slot(&old), &catalog, false, "0.16.5"), upgrade_source(&slot(&old), &catalog, true, "0.16.5"));
        assert_eq!(in_slot.0.source, slot(&safe));
        assert_eq!(in_slot.1.source, slot(&all));
        let places: [&dyn Fn(&str) -> String; 2] = [&listen, &block];
        for place in places {
            let unasked = upgrade_source(&place(&old), &catalog, false, "0.16.5");
            assert_eq!(unasked.source, place(&safe));
            assert_eq!(rounds(&place(&old), &catalog, false), rounds(&slot(&old), &catalog, false));
            let left: Vec<&str> = unasked.remaining.iter().map(|d| d.code.as_str()).collect();
            assert_eq!(left, ["MOV_V5_SPELLING"], "{:?}", unasked.remaining);
            assert!(matches!(pin_step("engine: 0.15.0\n", unasked.remaining.len(), unasked.notes.len()).unwrap(), PinStep::Held { remaining: 1, .. }));
            let asked = upgrade_source(&place(&old), &catalog, true, "0.16.5");
            assert_eq!(asked.source, place(&all));
            assert_eq!(rounds(&place(&old), &catalog, true), rounds(&slot(&old), &catalog, true));
            assert!(asked.remaining.is_empty(), "{:?}", asked.remaining);
            assert!(matches!(pin_step("engine: 0.15.0\n", asked.remaining.len(), asked.notes.len()).unwrap(), PinStep::Set(_)));
        }
    }

    /// `List.avg` was typed always present though an empty list answered
    /// absent; `Number.average` says so, so the upgraded call can no longer
    /// feed arithmetic unguarded, and the pin waits for the author.
    #[test]
    fn an_average_that_feeds_arithmetic_is_upgraded_and_the_pin_is_held() {
        let catalog = CatalogSnapshot::load(NO_SYSTEMS).unwrap();
        let source = folds("  m = List.avg(xs) + 1\n  return m");
        let upgraded = upgrade_source(&source, &catalog, true, "0.16.5");
        assert_eq!(upgraded.source, folds("  m = Number.average(xs) + 1\n  return m"));
        let codes: Vec<&str> = upgraded.remaining.iter().map(|d| d.code.as_str()).collect();
        assert_eq!(codes, ["MOV_ABSENT_REQUIRED"], "{:?}", upgraded.remaining);
        assert!(matches!(pin_step("engine: 0.15.0\n", upgraded.remaining.len(), upgraded.notes.len()).unwrap(), PinStep::Held { remaining: 1, .. }));
    }
}
