//! A piece of listen-fire inside another language's file: an expression, a
//! block, a script, a `connect` line or a type, checked where it sits.
//!
//! The piece is written into a small generated program (the caller's
//! connections, its companion source, then a function `lf_fragment` taking
//! the caller's names), and that program goes through the ordinary check.
//! Nothing in the checker learns about pieces, so a piece cannot mean
//! anything a function body would not. Every position the check reports is
//! mapped back through the table of where each caller text was written.

mod effects;
mod places;
mod run;
mod values;
mod wrapper;

pub use movement_parser::fragment::{ParsedExpression, loc_at_byte, parse_block_at, parse_connect_at, parse_expression_at, parse_script_at, parse_type_at};

use movement_checker::families::names::spell_name;
use movement_checker::host::native::NativeZones;
use movement_checker::types::field::{Ty, written_position, written_type};
use movement_checker::types::position::{Position, ReturnShape};
use movement_checker::{CheckOptions, codes, language_version_diagnostic, query};
use movement_parser::ast::{Loc, Span, Statement};
use movement_parser::catalog::written_type::WrittenType;
use movement_parser::util::form::{external_text, form_of_text};

use crate::embed::{Catalog, Data, Hosts, RunFailure, Severity};

use places::SourceMap;
use wrapper::WRAPPER;

/// What a piece is checked against: the caller's pin, catalog,
/// connections and names, each written as listen-fire text.
#[derive(Debug, Clone)]
pub struct FragmentScope {
    pub language_version: String,
    pub catalog: Catalog,
    /// `("billing", "connect `@acme/billing` using acme_billing")`.
    pub connections: Vec<(String, String)>,
    /// `("invoice", "<billing-[:Invoice]->>")`.
    pub names: Vec<(String, String)>,
    /// Listen-fire source of top level functions and types a piece may use.
    pub companion: Option<String>,
}

impl FragmentScope {
    /// The connections and the companion as one program: the text a fired function runs on.
    pub fn program_text(&self) -> String {
        wrapper::program_text(self)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PieceKind {
    Expression,
    Block,
    Script,
    Connect,
    Type,
}

#[derive(Clone, Copy, Debug)]
pub struct Piece<'a> {
    pub kind: PieceKind,
    pub text: &'a str,
    /// Where the piece's first character sits in the outer file.
    pub origin: Loc,
    /// The type an expression or a block must produce (`"<boolean>"`).
    pub expected: Option<&'a str>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FragmentCheck {
    pub diagnostics: Vec<FragmentDiagnostic>,
    /// An expression's or a block's type, as a parameter's type is written;
    /// `None` when it returns nothing.
    pub result_type: Option<String>,
    /// An expression's or a block's that checks; `None` when the check
    /// cannot say, which is never "no effects".
    pub effects: Option<FragmentEffects>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FragmentDiagnostic {
    pub code: String,
    pub message: String,
    pub severity: Severity,
    pub place: FragmentPlace,
    pub fix: Option<FragmentFix>,
}

/// Where in the caller's texts something sits. Lines and columns are 1
/// based, columns in UTF-16 units.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FragmentPlace {
    /// In the outer file.
    Piece(Span),
    /// Within that connection's text.
    Connection { index: usize, span: Span },
    /// Within that name's type text.
    Name { index: usize, span: Span },
    /// Within the expected type's text.
    Expected(Span),
    /// Within the companion's text.
    Companion(Span),
    /// Generated text the caller never wrote.
    Wrapper,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FragmentFix {
    pub edits: Vec<FragmentEdit>,
    pub safe: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FragmentEdit {
    pub place: FragmentPlace,
    pub text: String,
}

/// What the piece may do when it runs, as the checker closes it over the
/// companion functions it calls.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct FragmentEffects {
    /// The connections it reads, by name.
    pub reads: Vec<String>,
    pub writes: Vec<String>,
    pub ai: bool,
    pub now: bool,
    pub suspends: bool,
    pub fires: bool,
    /// Some call could not be seen into: the rest is a lower bound.
    pub partial: bool,
}

/// A limit a run of a piece reached.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FragmentLimit {
    ModuleCalls(u64),
    Deadline,
}

/// Why the facade would not go on with a piece.
#[derive(Debug, Clone, PartialEq)]
pub enum FragmentRefusal {
    /// A pin this release does not read: the checker's own message.
    LanguageVersion(String),
    /// A connection, a name or a companion declaration is called `lf_fragment`.
    WrapperNameTaken { place: FragmentPlace },
    DoesNotCheck(Vec<FragmentDiagnostic>),
    NotRunnable(PieceKind),
    MissingValue(String),
    UnknownValue(String),
    UnsupportedValue { name: String, why: String },
    ValueMisfit(String),
    /// The check could not say what the piece does, so it is not run blind.
    EffectsUnknown,
    Suspends,
    FiresWithoutHook,
    LimitReached { limit: FragmentLimit, writes: Vec<Data> },
}

/// What a run of a piece may consume. The deadline is checked before each
/// request: a host call already in flight is the host's to bound.
#[derive(Clone, Copy, Debug, Default)]
pub struct FragmentLimits {
    /// The most module calls (adapter calls and transforms) the run may make.
    pub module_calls: Option<u64>,
    pub deadline: Option<std::time::Instant>,
}

/// A value supplied for one of the scope's names.
#[derive(Debug, Clone, PartialEq)]
pub enum FragmentValue {
    Data(Data),
    Record(FragmentRecord),
    /// A list that holds records; a plain list is `Data(Data::List(…))`.
    List(Vec<FragmentValue>),
}

/// A record of one of the scope's connections, as its module knows it.
#[derive(Debug, Clone, PartialEq)]
pub struct FragmentRecord {
    /// A name in `FragmentScope::connections`.
    pub connection: String,
    /// The catalog's name for its type (`"Invoice"`).
    pub record_type: String,
    pub id: String,
    /// Travel with the record as its position's data: a field read asks the
    /// module, which answers from them as the adapter protocol says.
    pub fields: Vec<(String, Data)>,
}

pub struct FragmentRunInput<'a> {
    pub piece: Piece<'a>,
    pub scope: &'a FragmentScope,
    /// One per name of the scope, by name.
    pub values: Vec<(String, FragmentValue)>,
    /// The run's pinned instant (ISO 8601): what `NOW()` reads.
    pub now: String,
    pub limits: FragmentLimits,
}

#[derive(Debug, Clone, PartialEq)]
pub enum FragmentRun {
    Finished(FragmentResult),
    /// The run failed; `writes` are the ones it made before.
    Failed { failure: RunFailure, writes: Vec<Data> },
    Refused(FragmentRefusal),
}

#[derive(Debug, Clone, PartialEq)]
pub struct FragmentResult {
    pub value: FragmentReturn,
    pub writes: Vec<Data>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum FragmentReturn {
    /// A block that returned nothing.
    Nothing,
    Value(Data),
    /// It returned a value with no plain form; why.
    Unwritable(String),
}

/// Runs `piece` with a value for each name of its scope against `hosts`.
/// Every refusal is made before any host is asked; a piece that only uses
/// its values finishes on the first poll.
pub async fn run_fragment(hosts: &mut Hosts<'_>, input: &FragmentRunInput<'_>) -> FragmentRun {
    run::run(hosts, input).await
}

/// Checks `piece` in `scope`: the checker's diagnostics with their existing
/// codes, each placed in the caller's text, and for an expression or a
/// block its type and its effects.
pub fn check_fragment(piece: &Piece<'_>, scope: &FragmentScope) -> Result<FragmentCheck, FragmentRefusal> {
    if let Some(refusal) = language_version_diagnostic(&scope.language_version) {
        return Err(FragmentRefusal::LanguageVersion(external(&refusal.message)));
    }
    if let Some(place) = wrapper_name_taken(scope) {
        return Err(FragmentRefusal::WrapperNameTaken { place });
    }
    let wrapped = wrapper::wrap(piece, scope);
    let program = match movement_parser::stmt::parse_program(&form_of_text(&wrapped.text), false) {
        Ok(program) => program,
        Err(refusal) => {
            let at = Span { start: refusal.loc, end: refusal.loc };
            let diagnostic = FragmentDiagnostic { code: "MOV_PARSE".into(), message: external(&refusal.message), severity: Severity::Error, place: wrapped.map.place(at), fix: None };
            return Ok(FragmentCheck { diagnostics: vec![diagnostic], result_type: None, effects: None });
        }
    };
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &NativeZones };
    let (analysis, story) = query::analyze_with_story(&program, scope.catalog.snapshot(), options);
    // No listen is ever written beside a piece, so the note would sit on every function.
    let diagnostics: Vec<FragmentDiagnostic> = analysis.diagnostics.iter().filter(|d| d.code != codes::LISTEN_MISSING).map(|d| placed(d, &wrapped.map)).collect();
    let checks = !diagnostics.iter().any(|d| d.severity == Severity::Error);
    let (result_type, effects) = match piece.kind {
        PieceKind::Expression | PieceKind::Block => (result_type(&analysis), if checks { effects::of(&story.to_json(), &program) } else { None }),
        PieceKind::Script | PieceKind::Connect | PieceKind::Type => (None, None),
    };
    Ok(FragmentCheck { diagnostics, result_type, effects })
}

fn external(text: &str) -> String {
    external_text(text).into_owned()
}

fn placed(diagnostic: &movement_checker::Diagnostic, map: &SourceMap) -> FragmentDiagnostic {
    FragmentDiagnostic {
        code: diagnostic.code.clone(),
        message: external(&diagnostic.message),
        severity: match diagnostic.severity {
            None => Severity::Error,
            Some(movement_checker::Severity::Warning) => Severity::Warning,
            Some(movement_checker::Severity::Info) => Severity::Info,
        },
        place: map.place(diagnostic.span),
        fix: diagnostic.fix.as_ref().and_then(|fix| places::map_fix(map, fix)),
    }
}

/// The wrapper's return type, spelled so it reads back as a parameter's
/// type; `None` where it returns nothing or the grammar has no form for it.
fn result_type(analysis: &query::Analysis) -> Option<String> {
    let id = analysis.scopes.scope(analysis.file_scope).symbols.get(WRAPPER)?;
    let ReturnShape { returns, plane, may_hold } = &analysis.function_values.get(id)?.returns;
    if !returns {
        return None;
    }
    let written = match (may_hold, &plane.pos, &plane.field) {
        (Some(held), _, _) => written(held)?,
        (None, Some(position), _) => written_record(position),
        (None, None, Some(field)) => written(field)?,
        (None, None, None) => return None,
    };
    Some(format!("<{}>", external(&written.spell())))
}

/// `ty` as a parameter's type is written. A list's, a key's or a tuple's
/// members are bare names, and so are a union's beside a value, and a
/// catalog record has no name that reads back: a record there has no form.
fn written(ty: &Ty) -> Option<WrittenType> {
    if !holds_record(ty) {
        return Some(written_type(ty));
    }
    match ty {
        Ty::Record(Some(position)) => Some(written_record(position)),
        Ty::HeldRecord(held) => Some(written_record(&held.position)),
        Ty::MaybeAbsent(of) => written(of).map(WrittenType::or_null),
        Ty::Union(members) if members.iter().all(|member| matches!(member, Ty::Absent | Ty::Record(Some(_)) | Ty::HeldRecord(_))) => {
            members.iter().map(written).collect::<Option<Vec<_>>>().map(WrittenType::union)
        }
        _ => None,
    }
}

fn holds_record(ty: &Ty) -> bool {
    match ty {
        Ty::Record(_) | Ty::HeldRecord(_) => true,
        Ty::List { of, .. } | Ty::MaybeAbsent(of) | Ty::Branded { of, .. } | Ty::Dict { of, shape: None } => holds_record(of),
        Ty::Dict { of, shape: Some(shape) } => holds_record(of) || shape.iter().any(|(_, slot)| slot.as_ref().is_some_and(holds_record)),
        Ty::Tuple { of, rest } => of.iter().flatten().any(holds_record) || rest.as_ref().and_then(|rest| rest.of.as_deref()).is_some_and(holds_record),
        Ty::Union(members) => members.iter().any(holds_record),
        Ty::Text | Ty::Number | Ty::Boolean | Ty::Date | Ty::Datetime | Ty::File | Ty::Json | Ty::Absent | Ty::Never | Ty::Enum { .. } | Ty::Owned(_) => false,
    }
}

/// A record of a connection's as a parameter's type is written
/// (`billing-[:Invoice]->`): the name a message shows (`Invoice`) does not
/// read back as one. A record of a node the companion declares is named.
fn written_record(position: &Position) -> WrittenType {
    match position {
        Position::Position(record) if record.instance.declared.is_none() => WrittenType::Words(format!("{}-[:{}]->", spell_name(&record.instance.name), spell_name(&record.position))),
        Position::MaybeEmpty(of) => WrittenType::or_null(written_record(of)),
        Position::OneOf(members) => WrittenType::union(members.iter().map(written_record)),
        _ => written_position(position),
    }
}

/// The first caller text that spells the one name the facade reserves.
fn wrapper_name_taken(scope: &FragmentScope) -> Option<FragmentPlace> {
    let whole = |text: &str| Span { start: Loc { line: 1, col: 1 }, end: loc_at_byte(text, text.len()).unwrap_or(Loc { line: 1, col: 1 }) };
    if let Some(index) = scope.connections.iter().position(|(name, _)| name == WRAPPER) {
        return Some(FragmentPlace::Connection { index, span: whole(&scope.connections[index].1) });
    }
    if let Some(index) = scope.names.iter().position(|(name, _)| name == WRAPPER) {
        return Some(FragmentPlace::Name { index, span: whole(&scope.names[index].1) });
    }
    // A companion that does not parse is checked as written, where its parse error is placed.
    let companion = parse_script_at(scope.companion.as_deref()?, Loc { line: 1, col: 1 }).ok()?;
    companion.statements.iter().find(|statement| declares_wrapper(statement)).map(|statement| FragmentPlace::Companion(statement.span()))
}

fn declares_wrapper(statement: &Statement) -> bool {
    match statement {
        Statement::Movement(declared) => declared.name == WRAPPER,
        Statement::Shape(declared) => declared.name == WRAPPER,
        Statement::Type(declared) => declared.name == WRAPPER,
        Statement::Assign(declared) => declared.name == WRAPPER,
        Statement::Import(import) => import.names.iter().any(|named| named.alias.as_deref().unwrap_or(&named.name) == WRAPPER),
        _ => false,
    }
}

#[cfg(test)]
mod check_tests;
#[cfg(test)]
mod fire_tests;
#[cfg(test)]
mod fixture;
#[cfg(test)]
mod record_tests;
#[cfg(test)]
mod run_tests;
