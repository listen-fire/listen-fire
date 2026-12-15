//! Why the facade would not go on with a piece, as a code a caller can key
//! on and a sentence it can show.

use std::fmt;

use crate::embed::{Data, RunFailure};

use super::{FragmentDiagnostic, FragmentEffects, FragmentPlace, PieceKind};

/// A limit a run of a piece reached.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FragmentLimit {
    ModuleCalls(u64),
    Deadline,
}

impl FragmentLimit {
    /// Stable across releases, and never the code of a diagnostic.
    pub fn code(&self) -> &'static str {
        match self {
            FragmentLimit::ModuleCalls(_) => "FRAGMENT_LIMIT_MODULE_CALLS",
            FragmentLimit::Deadline => "FRAGMENT_LIMIT_DEADLINE",
        }
    }
}

impl fmt::Display for FragmentLimit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FragmentLimit::ModuleCalls(ceiling) => write!(f, "the run reached its ceiling of {ceiling} module calls"),
            FragmentLimit::Deadline => f.write_str("the run reached its deadline"),
        }
    }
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
    /// A run without hosts was asked of a piece that uses one, or that
    /// calls something the check could not see into (`partial`).
    NeedsHosts(FragmentEffects),
}

impl FragmentRefusal {
    /// Stable across releases, and never the code of a diagnostic.
    pub fn code(&self) -> &'static str {
        match self {
            FragmentRefusal::LanguageVersion(_) => "FRAGMENT_LANGUAGE_VERSION",
            FragmentRefusal::WrapperNameTaken { .. } => "FRAGMENT_WRAPPER_NAME_TAKEN",
            FragmentRefusal::DoesNotCheck(_) => "FRAGMENT_DOES_NOT_CHECK",
            FragmentRefusal::NotRunnable(_) => "FRAGMENT_NOT_RUNNABLE",
            FragmentRefusal::MissingValue(_) => "FRAGMENT_VALUE_MISSING",
            FragmentRefusal::UnknownValue(_) => "FRAGMENT_VALUE_UNKNOWN",
            FragmentRefusal::UnsupportedValue { .. } => "FRAGMENT_VALUE_UNSUPPORTED",
            FragmentRefusal::ValueMisfit(_) => "FRAGMENT_VALUE_MISFIT",
            FragmentRefusal::EffectsUnknown => "FRAGMENT_EFFECTS_UNKNOWN",
            FragmentRefusal::Suspends => "FRAGMENT_WAITS",
            FragmentRefusal::FiresWithoutHook => "FRAGMENT_FIRES_WITHOUT_HOOK",
            FragmentRefusal::LimitReached { .. } => "FRAGMENT_LIMIT_REACHED",
            FragmentRefusal::NeedsHosts(_) => "FRAGMENT_NEEDS_HOSTS",
        }
    }
}

impl fmt::Display for FragmentRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FragmentRefusal::LanguageVersion(message) => f.write_str(message),
            FragmentRefusal::WrapperNameTaken { place } => write!(f, "the name `lf_fragment` is kept for the piece itself, so {} may not use it", taker(place)),
            FragmentRefusal::DoesNotCheck(diagnostics) => match diagnostics.iter().find(|d| d.severity == crate::embed::Severity::Error).or(diagnostics.first()) {
                Some(first) => write!(f, "the piece does not check: {}", first.message),
                None => f.write_str("the piece does not check"),
            },
            FragmentRefusal::NotRunnable(kind) => write!(f, "{} cannot run; only an expression or a block can", kind_name(*kind)),
            FragmentRefusal::MissingValue(name) => write!(f, "no value was given for the name '{name}'"),
            FragmentRefusal::UnknownValue(name) => write!(f, "a value was given for '{name}', which is not a name of the scope"),
            FragmentRefusal::UnsupportedValue { name, why } => write!(f, "the value given for '{name}' cannot be used: {why}"),
            FragmentRefusal::ValueMisfit(message) => write!(f, "a value does not fit its name's type: {message}"),
            FragmentRefusal::EffectsUnknown => f.write_str("the check could not say what the piece does, so it was not run"),
            FragmentRefusal::Suspends => f.write_str("the piece waits, and a piece run cannot wait"),
            FragmentRefusal::FiresWithoutHook => f.write_str("the piece fires a run, and the hosts have nothing to start it with"),
            FragmentRefusal::LimitReached { limit, .. } => write!(f, "the run was stopped: {limit}"),
            FragmentRefusal::NeedsHosts(effects) => write!(f, "the piece {}, so it needs hosts: run it with run_fragment", uses(effects)),
        }
    }
}

impl std::error::Error for FragmentRefusal {}

/// A run of a piece that did not finish, as an error.
#[derive(Debug, Clone, PartialEq)]
pub enum FragmentError {
    /// The run failed; `writes` are the ones it made before.
    Failed { failure: RunFailure, writes: Vec<Data> },
    Refused(FragmentRefusal),
}

impl FragmentError {
    /// The writes the run made before it stopped: none when nothing ran.
    pub fn writes(&self) -> &[Data] {
        match self {
            FragmentError::Failed { writes, .. } | FragmentError::Refused(FragmentRefusal::LimitReached { writes, .. }) => writes,
            FragmentError::Refused(_) => &[],
        }
    }

    /// The engine's code for a failure, absent for a host's own; a refusal's `FRAGMENT_` code.
    pub fn code(&self) -> Option<&str> {
        match self {
            FragmentError::Failed { failure, .. } => failure.code.as_deref(),
            FragmentError::Refused(refusal) => Some(refusal.code()),
        }
    }
}

impl fmt::Display for FragmentError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FragmentError::Failed { failure, .. } => f.write_str(&failure.message),
            FragmentError::Refused(refusal) => refusal.fmt(f),
        }
    }
}

impl std::error::Error for FragmentError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            FragmentError::Failed { .. } => None,
            FragmentError::Refused(refusal) => Some(refusal),
        }
    }
}

/// What a piece does that a host answers, as a phrase.
fn uses(effects: &FragmentEffects) -> String {
    let FragmentEffects { reads, writes, ai, now, suspends, fires, partial } = effects;
    let mut phrases: Vec<String> = Vec::new();
    if !reads.is_empty() {
        phrases.push(format!("reads {}", reads.join(", ")));
    }
    if !writes.is_empty() {
        phrases.push(format!("writes {}", writes.join(", ")));
    }
    for (does, phrase) in [(*ai, "calls an AI model"), (*now, "reads the clock"), (*fires, "fires a run"), (*suspends, "waits"), (*partial, "calls something the check cannot see into")] {
        if does {
            phrases.push(phrase.into());
        }
    }
    match phrases.split_last() {
        None => "uses a host".into(),
        Some((last, [])) => last.clone(),
        Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
    }
}

fn taker(place: &FragmentPlace) -> &'static str {
    match place {
        FragmentPlace::Connection { .. } => "a connection",
        FragmentPlace::Name { .. } => "a name of the scope",
        FragmentPlace::Companion(_) => "a declaration in the companion source",
        FragmentPlace::Piece(_) | FragmentPlace::Expected(_) | FragmentPlace::Wrapper => "the piece",
    }
}

fn kind_name(kind: PieceKind) -> &'static str {
    match kind {
        PieceKind::Expression => "an expression",
        PieceKind::Block => "a block",
        PieceKind::Script => "a script",
        PieceKind::Connect => "a connect line",
        PieceKind::Type => "a type",
    }
}

#[cfg(test)]
mod tests {
    use movement_parser::ast::{Loc, Span};

    use super::*;

    fn every_refusal() -> Vec<FragmentRefusal> {
        let at = Span { start: Loc { line: 1, col: 1 }, end: Loc { line: 1, col: 1 } };
        vec![
            FragmentRefusal::LanguageVersion("this release reads 0.18 pins".into()),
            FragmentRefusal::WrapperNameTaken { place: FragmentPlace::Name { index: 0, span: at } },
            FragmentRefusal::DoesNotCheck(Vec::new()),
            FragmentRefusal::NotRunnable(PieceKind::Script),
            FragmentRefusal::MissingValue("invoice".into()),
            FragmentRefusal::UnknownValue("invoice".into()),
            FragmentRefusal::UnsupportedValue { name: "invoice".into(), why: "a piece run has no files".into() },
            FragmentRefusal::ValueMisfit("'invoice' is not a number".into()),
            FragmentRefusal::EffectsUnknown,
            FragmentRefusal::Suspends,
            FragmentRefusal::FiresWithoutHook,
            FragmentRefusal::LimitReached { limit: FragmentLimit::ModuleCalls(5), writes: Vec::new() },
            FragmentRefusal::NeedsHosts(FragmentEffects { ai: true, ..FragmentEffects::default() }),
        ]
    }

    #[test]
    fn every_refusal_and_limit_has_its_own_code_outside_the_diagnostic_codes() {
        let mut codes: Vec<&str> = every_refusal().iter().map(FragmentRefusal::code).collect();
        codes.extend([FragmentLimit::ModuleCalls(1).code(), FragmentLimit::Deadline.code()]);
        assert!(codes.iter().all(|code| code.starts_with("FRAGMENT_")), "{codes:?}");
        let mut distinct = codes.clone();
        distinct.sort_unstable();
        distinct.dedup();
        assert_eq!(distinct.len(), codes.len(), "{codes:?}");
    }

    #[test]
    fn a_refusal_reads_as_a_sentence_naming_what_was_refused() {
        assert_eq!(FragmentRefusal::MissingValue("invoice".into()).to_string(), "no value was given for the name 'invoice'");
        assert!(FragmentRefusal::UnsupportedValue { name: "invoice".into(), why: "a piece run has no files".into() }.to_string().contains("'invoice'"));
        assert_eq!(FragmentRefusal::LimitReached { limit: FragmentLimit::ModuleCalls(5), writes: Vec::new() }.to_string(), "the run was stopped: the run reached its ceiling of 5 module calls");
        assert!(every_refusal().iter().all(|refusal| !refusal.to_string().is_empty()));
        let as_error: &dyn std::error::Error = &FragmentRefusal::Suspends;
        assert_eq!(as_error.to_string(), "the piece waits, and a piece run cannot wait");
    }
}
