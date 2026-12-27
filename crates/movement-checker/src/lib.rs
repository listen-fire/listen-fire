//! The movement-language checker in Rust, ported from
//! packages/movement-lang/checker family by family (PORT.md). It reads the
//! Rust parser's AST and a catalog snapshot, and reports diagnostics in the
//! TypeScript checker's shape. The TypeScript checker stays the reference
//! until the parity harness (PARITY.md) finds no difference.

pub mod abi;
pub mod address;
pub mod answer;
mod binding_types;
mod checker;
pub mod codes;
pub mod compatible;
mod cron;
pub mod description;
mod diagnostic;
pub mod families;
pub mod fires_fit;
pub mod functions;
pub mod host;
#[doc(hidden)]
pub mod key_sweep;
mod meta;
pub mod query;
pub mod resume_view;
pub mod scope;
pub mod slots;
pub mod story;
pub mod types;
mod version;
pub mod walk_list;
pub mod written_type;

pub use diagnostic::{Diagnostic, Severity};

/// This crate's own version: a kept check names it, since a checker of
/// another version may answer the same text differently.
pub const CHECKER_VERSION: &str = env!("CARGO_PKG_VERSION");

use movement_parser::ast::Program;
use movement_parser::catalog::types::CatalogSnapshot;
use movement_parser::util::form::form_of_text;

#[derive(Clone, Copy)]
pub struct CheckOptions<'a> {
    /// Checking for a move up from this release (`upgradingFrom`).
    pub upgrading_from: Option<&'a str>,
    /// The catalog key of the pure plugin a host limits a listen's senders
    /// with (`@lf-platform/team/isMember`), when it has one: an open listen
    /// told so on an upgrade (MOV_LISTEN_NOW_OPEN) is offered the check that
    /// calls it, as an unsafe fix. The language knows no such function.
    pub limiting_function: Option<&'a str>,
    /// The host's zone database (`host`): a cron listen's `timezone`, a
    /// standard-library zone argument.
    pub zones: &'a dyn host::ZoneLookup,
}

/// `checkProgram`: the diagnostics for `program` under `options`.
pub fn check_program(program: &Program, catalog: &CatalogSnapshot, options: CheckOptions) -> Vec<Diagnostic> {
    run_check(program, catalog, options).0
}

/// `check_program`, and the walk it made: what it settled on nodes and the
/// link it resolved imports through (crate::answer). The checker reads its
/// own release's language: a pin is the host's to hold to the rule before
/// asking (`language_version_diagnostic`).
pub(crate) fn run_check<'c>(program: &Program, catalog: &'c CatalogSnapshot, options: CheckOptions<'c>) -> (Vec<Diagnostic>, checker::Checker<'c>) {
    run_check_with(program, catalog, options, Noting::default())
}

/// What a check notes besides its diagnostics, each off unless asked for,
/// and what a resumed run knows, when it is one.
#[derive(Clone, Copy, Default)]
pub(crate) struct Noting<'r> {
    /// Each function's walks from a connection (crate::walk_list).
    pub walks: bool,
    /// Each name declared, with its written type (crate::written_type).
    pub bindings: bool,
    /// What a resumed run knows (crate::resume_view): marks diagnostics
    /// raised in past code, and types the values the run holds.
    pub resume: Option<&'r resume_view::ResumeView>,
    /// For each fire at these places, its function and the type of each
    /// value it hands over (crate::fires_fit).
    pub fires: Option<&'r [resume_view::TextPlace]>,
}

/// `run_check`, noting what `noting` asks for.
pub(crate) fn run_check_with<'c>(program: &Program, catalog: &'c CatalogSnapshot, options: CheckOptions<'c>, noting: Noting<'_>) -> (Vec<Diagnostic>, checker::Checker<'c>) {
    let resolves_files = catalog.files.is_some();
    let mut link = resolves_files.then(|| families::imports::link_imports(program, catalog));
    let problems = link.as_mut().map(|l| std::mem::take(&mut l.problems)).unwrap_or_default();
    let mut checker = checker::Checker::new(catalog, &options, resolves_files);
    checker.imports = families::imports::ImportState::new(link);
    // The story's recording is kept on every check: a call a walk's WHERE or
    // ORDER BY makes is judged by it once the walk is over, and which program
    // makes one is known only once the walk has passed it.
    checker.story = Some(Box::default());
    checker.walks = noting.walks.then(Vec::new);
    checker.declared = noting.bindings.then(Default::default);
    checker.resume = noting.resume.map(|view| Box::new(resume_view::Resume::of(view)));
    checker.fires = noting.fires.map(|places| Box::new(fires_fit::FireNotes::asking(places)));
    checker.last_import = program.statements.iter().rev().find_map(|s| match s {
        movement_parser::ast::Statement::Import(import) => Some(import.span),
        _ => None,
    });
    checker.run(&program.statements);
    // A call a walk's WHERE or ORDER BY makes is judged by what its function
    // does, the functions it calls included, as the function list reads it.
    if !checker.per_record.is_empty() {
        let recording = checker.story.as_deref().expect("every check keeps its story");
        let rows = story::movement_rows(&checker, recording, story::Rows::FunctionList);
        checker.judge_per_record_calls(&rows);
    }
    let found = std::mem::take(&mut checker.diagnostics);
    let spelling: Vec<Diagnostic> = program
        .spelling
        .iter()
        .filter(|f| checker.spelling_stands(f, None, &found))
        .filter_map(|f| {
            if let Some(named) = &f.named {
                return families::typed_spelling::positional(f, named, &checker.named_orders);
            }
            Some(checker.spelling_diagnostic(f, None))
        })
        .collect();
    let found = families::unknown_member::without_what_spelling_said(found, &spelling);
    let diagnostics = spelling
        .into_iter()
        .chain(std::mem::take(&mut checker.imports.spelling))
        .chain(problems)
        .chain(families::walks::fold_absent_reads(found).into_iter().map(version::with_handbook_pointer).map(diagnostic::in_spelling_of))
        .collect();
    (diagnostics, checker)
}

/// `languageVersionDiagnostic`: what a pin says on its own — an error for
/// one this release does not read, nothing for one it does.
pub fn language_version_diagnostic(pin: &str) -> Option<Diagnostic> {
    version::standing_diagnostic(pin)
}

/// A source the parser refuses: its message, which says where in words, and
/// where (1-based, the column in UTF-16 units, as every `Loc`).
#[derive(Debug, Clone)]
pub struct ParseRefusal {
    pub message: String,
    pub loc: movement_parser::ast::Loc,
}

impl ParseRefusal {
    pub(crate) fn of(error: movement_parser::stmt::ParseError) -> ParseRefusal {
        ParseRefusal { message: format!("{} at line {}, column {}", error.message, error.loc.line, error.loc.col), loc: error.loc }
    }

    /// The refusal as an artifact answers it: `{error: {message, loc}}`.
    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!({ "error": { "message": self.message, "loc": self.loc } })
    }
}

/// Parses `source`, text from outside (UTF-8), and checks it. The
/// diagnostics are in the engine's text form, as `check_form`'s are.
pub fn check_source(source: &str, catalog: &CatalogSnapshot, options: CheckOptions) -> Result<Vec<Diagnostic>, ParseRefusal> {
    check_form(&form_of_text(source), catalog, options)
}

/// `check_source` over a source already in the engine's text form (as its
/// JSON reader writes every host text: a lone surrogate held in-band, a
/// U+FDD0 written twice). Forming it again would double what is doubled.
/// Its diagnostics quote the source in that form; a writer for a reader
/// outside undoes it (`external_text`).
pub fn check_form(source: &str, catalog: &CatalogSnapshot, options: CheckOptions) -> Result<Vec<Diagnostic>, ParseRefusal> {
    #[cfg(feature = "key-sweep")]
    key_sweep::report(source, catalog, options);
    check_form_unswept(source, catalog, options)
}

/// `check_form`, which the key sweep checks by.
pub(crate) fn check_form_unswept(source: &str, catalog: &CatalogSnapshot, options: CheckOptions) -> Result<Vec<Diagnostic>, ParseRefusal> {
    let program = movement_parser::stmt::parse_program(source, false).map_err(ParseRefusal::of)?;
    Ok(check_program(&program, catalog, options))
}

/// Parses `source`, text from outside (UTF-8), and checks it: its
/// diagnostics, and each top level function with what it may do
/// (crate::functions).
pub fn functions_of(source: &str, catalog: &CatalogSnapshot, options: CheckOptions) -> Result<(Vec<Diagnostic>, Vec<functions::FunctionFacts>), ParseRefusal> {
    let program = movement_parser::stmt::parse_program(&form_of_text(source), false).map_err(ParseRefusal::of)?;
    let answer = answer::check_answer_with(&program, catalog, options, answer::Asked { functions: true, ..answer::Asked::default() });
    Ok((answer.diagnostics, answer.functions.unwrap_or_default()))
}

/// The check as JSON: `{diagnostics}`, or `{error}` for a source that does
/// not parse (`{message, loc}`) or a catalog that does not load (`{message}`).
pub fn check_json(source: &str, catalog_json: &str, options: CheckOptions) -> serde_json::Value {
    // Read as `JSON.parse` reads it: a lone surrogate's escape included.
    let catalog = match CatalogSnapshot::load(&movement_parser::util::form::read_json_text(catalog_json)) {
        Ok(catalog) => catalog,
        Err(message) => return serde_json::json!({ "error": { "message": message } }),
    };
    match check_source(source, &catalog, options) {
        Ok(diagnostics) => serde_json::json!({ "diagnostics": diagnostics }),
        Err(refusal) => refusal.to_json(),
    }
}

/// `checkAnswer` as JSON: `{diagnostics, stamps, link?}` (crate::answer), or
/// `{error}` for a source that does not parse or a catalog that does not
/// load. What a host answers the engine's `check.program` with.
pub fn check_answer_json(source: &str, catalog_json: &str, options: CheckOptions, asked: answer::Asked<'_>) -> serde_json::Value {
    let catalog = match CatalogSnapshot::load(&movement_parser::util::form::read_json_text(catalog_json)) {
        Ok(catalog) => catalog,
        Err(message) => return serde_json::json!({ "error": { "message": message } }),
    };
    #[cfg(feature = "key-sweep")]
    key_sweep::report(&form_of_text(source), &catalog, options);
    match movement_parser::stmt::parse_program(&form_of_text(source), false) {
        Ok(program) => answer::check_answer_with(&program, &catalog, options, asked).to_json(),
        Err(e) => ParseRefusal::of(e).to_json(),
    }
}
