//! A diagnostic as the TypeScript checker reports it (`Diagnostic` in
//! checker/check.ts): an absent severity means an error.

use movement_parser::ast::Span;
use serde::Serialize;
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Warning,
    Info,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Diagnostic {
    pub code: String,
    pub message: String,
    pub span: Span,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub severity: Option<Severity>,
    /// Emitted only because this check is for a move up (`upgradingFrom`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub upgrade: Option<bool>,
    /// The exact rewrite that resolves it (`DiagnosticFix`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fix: Option<Value>,
    /// A traversal the repair would walk that the catalog was not narrowed
    /// by, so the repair could not be checked and is not offered: a host
    /// narrows its catalog by it and checks again (`listen-fire upgrade`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub walks: Option<String>,
    /// The library it came from, as the checked file's import names it
    /// (`"lib/finance"`), when it came from one: its message names the
    /// library too, but a host tells a library's fault by this, never by
    /// reading the message.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    /// The line in `file` it was raised at (its `span` is the importing
    /// statement's in the checked file): what a resume's forgiven note says.
    #[serde(skip)]
    pub file_line: Option<usize>,
    /// Raised inside code a resumed run has definitely passed
    /// (crate::resume_view): the host may forgive it. Written only when true.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub past: bool,
    /// What a refused `.` read reads through and the field it names
    /// (`MOV_ABSENT_REQUIRED`), until the slot it was read in places its fix,
    /// `?.` (`absent_read_fixes`).
    #[serde(skip)]
    pub read_through: Option<(String, String)>,
    /// A refused `.` read through a named value that may be absent: reads
    /// through one binding are folded into one report (`fold_absent_reads`).
    #[serde(skip)]
    pub absent_read: Option<AbsentRead>,
    /// The call whose value is the remedy (`families::value_itself`), as
    /// lowered, until the slot it was raised in places its fix.
    #[serde(skip)]
    pub value_itself: Option<movement_parser::lowering::expression::Expression>,
    /// A list refused where one value is taken (`families::list_for_one`),
    /// as lowered, until the slot it was raised in places its fix.
    #[serde(skip)]
    pub list_read: Option<movement_parser::lowering::expression::Expression>,
    /// A list compared with a value of its member type by `==` or `!=`
    /// (`families::list_for_one`), until the slot it was raised in places
    /// its fix, the membership test.
    #[serde(skip)]
    pub list_compared: Option<ListCompared>,
    /// A list that is never absent, refused where only an absent value
    /// makes sense (`families::values`): the list as lowered and what was
    /// asked of it, until the slot it was raised in prints it as written.
    #[serde(skip)]
    pub never_absent: Option<NeverAbsent>,
    /// A refused `.` read whose fix, `?.`, its slot placed: what the slot
    /// is with it, for the place the slot's value goes to refuse the fix
    /// where an absent value is refused (`walks::refuse_chained_fixes`).
    #[serde(skip)]
    pub chained: Option<Chained>,
}

/// A refused `.` read's `?.` fix, as its slot stands with it.
#[derive(Debug, Clone, PartialEq)]
pub struct Chained {
    /// The value it read through and the field, as written.
    pub subject: String,
    pub field: String,
    /// The slot with every such read's fix is a value that may be absent.
    pub fixed_absent: bool,
    /// The slot with each such read written `(x?.f ?? fallback)`, where it
    /// checks clean and is a value that is always there.
    pub remedy: Option<String>,
}

/// What `MOV_LIST_NEVER_ABSENT` refused: the list, as lowered, and how it
/// stood.
#[derive(Debug, Clone, PartialEq)]
pub struct NeverAbsent {
    pub subject: movement_parser::lowering::expression::Expression,
    pub asked: NeverAbsentAsk,
    /// Every member of its type is a list; else it only may be one.
    pub every_list: bool,
}

/// How a list that is never absent was used: before a fallback, tested for
/// null (`always_true` for `!= null` and `exists`), or as a condition.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NeverAbsentAsk {
    Fallback,
    NullTest { always_true: bool },
    Condition,
}

/// The comparison a membership test is the remedy of: the comparison as
/// lowered, which side holds the list, and whether it was written inside a
/// walk's brackets (where membership is `v IN xs`, not a call).
#[derive(Debug, Clone, PartialEq)]
pub struct ListCompared {
    pub whole: movement_parser::lowering::expression::Expression,
    pub list_on_right: bool,
    pub in_walk: bool,
    pub negated: bool,
}

/// What `MOV_ABSENT_REQUIRED` refused a read through: the binding its root
/// name resolves to, the value as written (`invoice`, `c.Previous`), and the
/// field it read.
#[derive(Debug, Clone, PartialEq)]
pub struct AbsentRead {
    pub binding: crate::scope::SymbolId,
    pub subject: String,
    pub field: String,
}

impl Diagnostic {
    pub fn error(code: &str, message: impl Into<String>, span: Span) -> Self {
        Diagnostic { code: code.to_string(), message: message.into(), span, severity: None, upgrade: None, fix: None, walks: None, file: None, file_line: None, past: false, read_through: None, absent_read: None, value_itself: None, list_read: None, list_compared: None, never_absent: None, chained: None }
    }

    pub fn is_error(&self) -> bool {
        self.severity.is_none()
    }
}

/// An old spelling (`Program.spelling`): refused,
/// its rewrite as the fix.
pub fn of_spelling(finding: &movement_parser::surface::SpellingFinding) -> Diagnostic {
    Diagnostic {
        fix: finding.fix.as_ref().map(|f| serde_json::to_value(f).expect("a fix is JSON")),
        ..Diagnostic::error(&finding.code, finding.message.clone(), finding.span)
    }
}

/// The diagnostic's message naming built-ins as the program's own version
/// spells them (`UPPER` under 4, `Text.upper` under 5): the one place the
/// spelling table reaches every message.
pub fn in_spelling_of(mut d: Diagnostic) -> Diagnostic {
    d.message = movement_parser::surface::table::spell_message(&d.message);
    d
}
