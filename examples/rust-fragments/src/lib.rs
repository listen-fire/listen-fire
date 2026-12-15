//! A toy state machine file whose conditions and effects are pieces of
//! listen-fire, read, checked and run where they sit.
//!
//! The file is the outer language. This crate parses it with its own code
//! and hands each piece of listen-fire to `listen_fire::fragment`, which
//! reports every position as a line and column of this file. It uses nothing
//! but the public items of the `listen-fire` crate: a program that
//! depends on the published crates can do the same.
//!
//! ```text
//! subject invoice: <billing-[:Invoice]->>
//! connect billing = connect `@acme/billing` using acme_billing
//! when draft: count(invoice-[:Documents]->) > 0 -> ready
//! effect ready: write invoice { Status: "sent" }
//! ```
//!
//! A line that starts with a space continues the effect above it, and a line
//! `functions:` starts the listen-fire source that conditions and effects may call.

pub mod billing;

use std::future::Future;
use std::task::{Context, Poll, Waker};

use listen_fire::engine::embed::{Catalog, Data, Hosts, LANGUAGE_VERSION, Severity};
use listen_fire::fragment::{
    self, FragmentLimits, FragmentPlace, FragmentRecord, FragmentRefusal, FragmentRun, FragmentRunInput, FragmentScope, FragmentValue, Piece, PieceKind, ScopeCompanion, ScopeConnection,
    ScopeName, check_fragment, loc_at_byte, run_fragment,
};
use listen_fire::parser::ast::Loc;

/// A problem in the outer file, at the line and column the author wrote.
/// `line` and `column` are 1 based; a run failure carries no position, so it
/// points at the start of the piece that ran.
#[derive(Debug, Clone, PartialEq)]
pub struct OuterError {
    pub line: usize,
    pub column: usize,
    pub code: String,
    pub message: String,
}

impl OuterError {
    fn at(at: Loc, code: &str, message: impl Into<String>) -> Self {
        OuterError { line: at.line, column: at.col, code: code.into(), message: message.into() }
    }
}

/// A piece of listen-fire and where its first character sits in the file.
#[derive(Debug, Clone)]
pub struct Text {
    pub text: String,
    pub origin: Loc,
}

impl Text {
    fn piece(&self, kind: PieceKind, expected: Option<&'static str>) -> Piece<'_> {
        Piece { kind, text: &self.text, origin: self.origin, expected: expected.map(Into::into) }
    }
}

#[derive(Debug, Clone)]
pub struct Transition {
    pub from: String,
    pub condition: Text,
    pub to: String,
}

#[derive(Debug, Clone)]
pub struct Effect {
    pub state: String,
    pub block: Text,
}

#[derive(Debug, Clone)]
pub struct Machine {
    pub subject: String,
    pub subject_type: Text,
    pub connections: Vec<(String, Text)>,
    pub transitions: Vec<Transition>,
    pub effects: Vec<Effect>,
    pub companion: Option<Text>,
}

impl Machine {
    fn scope(&self, catalog: &Catalog) -> FragmentScope {
        FragmentScope {
            language_version: LANGUAGE_VERSION.to_string(),
            catalog: catalog.clone(),
            connections: self.connections.iter().map(|(name, text)| ScopeConnection::new(name.clone(), text.text.clone())).collect(),
            names: vec![ScopeName::new(self.subject.clone(), self.subject_type.text.clone())],
            companion: self.companion.as_ref().map(|c| ScopeCompanion::new(c.text.clone())),
        }
    }

    /// Where a place in the generated program sits in the outer file.
    fn outer_place(&self, place: FragmentPlace, piece_origin: Loc) -> Loc {
        match place {
            FragmentPlace::Piece(span) => span.start,
            FragmentPlace::Connection { index, .. } => self.connections[index].1.origin,
            FragmentPlace::Name { .. } => self.subject_type.origin,
            FragmentPlace::Companion(span) => match &self.companion {
                Some(companion) => Loc { line: companion.origin.line + span.start.line - 1, col: span.start.col },
                None => piece_origin,
            },
            FragmentPlace::Expected(_) | FragmentPlace::Wrapper => piece_origin,
        }
    }
}

/// Parses the file. Every syntax error comes back at its line and column of `text`.
pub fn read_machine(text: &str) -> Result<Machine, Vec<OuterError>> {
    let mut reader = Reader { outer: text, errors: Vec::new() };
    let machine = reader.read();
    if reader.errors.is_empty() { Ok(machine) } else { Err(reader.errors) }
}

struct Reader<'a> {
    outer: &'a str,
    errors: Vec<OuterError>,
}

fn parse_error(at: Loc, message: String) -> OuterError {
    OuterError::at(at, "MOV_PARSE", message)
}

impl Reader<'_> {
    fn loc(&self, byte: usize) -> Loc {
        loc_at_byte(self.outer, byte).expect("an offset between two characters of the file")
    }

    fn text(&self, start: usize, end: usize) -> Text {
        Text { text: self.outer[start..end].to_string(), origin: self.loc(start) }
    }

    fn syntax(&mut self, at: usize, message: &str) {
        self.errors.push(OuterError::at(self.loc(at), "EXAMPLE_SYNTAX", message));
    }

    fn read(&mut self) -> Machine {
        let mut machine = Machine {
            subject: String::new(),
            subject_type: Text { text: String::new(), origin: Loc { line: 1, col: 1 } },
            connections: Vec::new(),
            transitions: Vec::new(),
            effects: Vec::new(),
            companion: None,
        };
        let mut offset = 0;
        while offset < self.outer.len() {
            let next = self.outer[offset..].find('\n').map_or(self.outer.len(), |i| offset + i + 1);
            let line = self.outer[offset..next].trim_end_matches(['\r', '\n']);
            let line_end = offset + line.len();
            // Where a suffix of `line` starts in the file.
            let start_of = |suffix: &str| line_end - suffix.len();
            let line_start = offset;
            offset = next;
            if line.trim().is_empty() || line.starts_with('#') {
                continue;
            }
            if line == "functions:" {
                machine.companion = Some(self.text(next, self.outer.len()));
                break;
            }
            if let Some(rest) = line.strip_prefix("subject ") {
                let Some((name, ty)) = rest.split_once(": ") else { self.syntax(line_start, "expected `subject name: <type>`"); continue };
                machine.subject = name.to_string();
                machine.subject_type = self.text(start_of(ty), line_end);
                let parsed = fragment::parse_type_at(ty, machine.subject_type.origin);
                self.errors.extend(parsed.err().map(|e| parse_error(e.loc, e.message)));
            } else if let Some(rest) = line.strip_prefix("connect ") {
                let Some((name, call)) = rest.split_once(" = ") else { self.syntax(line_start, "expected `connect name = connect …`"); continue };
                let call = self.text(start_of(call), line_end);
                let parsed = fragment::parse_connect_at(&call.text, call.origin);
                self.errors.extend(parsed.err().map(|e| parse_error(e.loc, e.message)));
                machine.connections.push((name.to_string(), call));
            } else if let Some(rest) = line.strip_prefix("when ") {
                let Some((from, rest)) = rest.split_once(": ") else { self.syntax(line_start, "expected `when state: condition -> state`"); continue };
                let Some((condition, to)) = rest.rsplit_once(" -> ") else { self.syntax(line_start, "expected `-> state` after the condition"); continue };
                let start = start_of(rest);
                let condition = self.text(start, start + condition.len());
                let parsed = fragment::parse_expression_at(&condition.text, condition.origin);
                self.errors.extend(parsed.err().map(|e| parse_error(e.loc, e.message)));
                machine.transitions.push(Transition { from: from.to_string(), condition, to: to.to_string() });
            } else if let Some(rest) = line.strip_prefix("effect ") {
                let Some((state, first)) = rest.split_once(": ") else { self.syntax(line_start, "expected `effect state: statements`"); continue };
                let start = start_of(first);
                let mut end = line_end;
                // A line that starts with a space goes on with the block.
                while offset < self.outer.len() && self.outer[offset..].starts_with([' ', '\t']) {
                    let more = self.outer[offset..].find('\n').map_or(self.outer.len(), |i| offset + i + 1);
                    end = offset + self.outer[offset..more].trim_end_matches(['\r', '\n']).len();
                    offset = more;
                }
                let block = self.text(start, end);
                let parsed = fragment::parse_block_at(&block.text, block.origin);
                self.errors.extend(parsed.err().map(|e| parse_error(e.loc, e.message)));
                machine.effects.push(Effect { state: state.to_string(), block });
            } else {
                self.syntax(line_start, &format!("unknown line `{line}`"));
            }
        }
        machine
    }
}

/// Checks every condition and effect. A condition must be `<boolean>` and may
/// read but not write, wait or fire; an effect may not wait, because this
/// machine keeps no saved runs.
pub fn check_machine(machine: &Machine, catalog: &Catalog) -> Vec<OuterError> {
    let scope = machine.scope(catalog);
    let mut errors = Vec::new();
    let conditions = machine.transitions.iter().map(|t| (&t.condition, PieceKind::Expression, Some("<boolean>"), "CONDITION"));
    let effects = machine.effects.iter().map(|e| (&e.block, PieceKind::Block, None, "EFFECT"));
    for (text, kind, expected, role) in conditions.chain(effects) {
        let piece = text.piece(kind, expected);
        let checked = match check_fragment(&piece, &scope) {
            Ok(checked) => checked,
            Err(refusal) => {
                errors.push(OuterError::at(text.origin, "EXAMPLE_REFUSED", format!("{refusal:?}")));
                continue;
            }
        };
        let diagnostics = checked.diagnostics.iter().filter(|d| d.severity == Severity::Error);
        errors.extend(diagnostics.map(|d| OuterError::at(machine.outer_place(d.place, text.origin), &d.code, d.message.clone())));
        let Some(effects) = checked.effects else { continue };
        let mut forbid = |banned: bool, what: &str| {
            if banned {
                errors.push(OuterError::at(text.origin, &format!("EXAMPLE_{role}_{what}"), format!("a {} may not {}", role.to_lowercase(), what.to_lowercase())));
            }
        };
        forbid(effects.suspends, "WAITS");
        if role == "CONDITION" {
            forbid(!effects.writes.is_empty(), "WRITES");
            forbid(effects.fires, "FIRES");
        }
    }
    errors
}

/// Runs the machine's conditions and effects against `hosts` for one subject.
pub struct Session<'a, 'h> {
    machine: &'a Machine,
    scope: FragmentScope,
    hosts: Hosts<'h>,
    pub limits: FragmentLimits,
}

const NOW: &str = "2026-12-15T12:00:00.000Z";

impl<'a, 'h> Session<'a, 'h> {
    pub fn new(machine: &'a Machine, catalog: &Catalog, hosts: Hosts<'h>) -> Self {
        Session { machine, scope: machine.scope(catalog), hosts, limits: FragmentLimits::default() }
    }

    /// The state the first condition that holds leads to, or `None` if none holds.
    pub async fn step(&mut self, state: &str, subject: &FragmentRecord) -> Result<Option<String>, OuterError> {
        for transition in self.machine.transitions.iter().filter(|t| t.from == state) {
            let piece = transition.condition.piece(PieceKind::Expression, Some("<boolean>"));
            match self.run(piece, subject).await? {
                (Some(Data::Bool(true)), _) => return Ok(Some(transition.to.clone())),
                (Some(Data::Bool(false)), _) => {}
                (other, _) => return Err(OuterError::at(piece.origin, "EXAMPLE_NOT_BOOLEAN", format!("a condition returned {other:?}"))),
            }
        }
        Ok(None)
    }

    /// Runs the effects of `state`; the writes they made come back in order.
    pub async fn enter(&mut self, state: &str, subject: &FragmentRecord) -> Result<Vec<Data>, OuterError> {
        let mut writes = Vec::new();
        for effect in self.machine.effects.iter().filter(|e| e.state == state) {
            writes.extend(self.run(effect.block.piece(PieceKind::Block, None), subject).await?.1);
        }
        Ok(writes)
    }

    async fn run(&mut self, piece: Piece<'_>, subject: &FragmentRecord) -> Result<(Option<Data>, Vec<Data>), OuterError> {
        let values = vec![(self.machine.subject.clone(), FragmentValue::Record(subject.clone()))];
        let input = FragmentRunInput { piece, scope: &self.scope, values, now: NOW.into(), limits: self.limits };
        match run_fragment(&mut self.hosts, &input).await {
            FragmentRun::Finished(done) => Ok((Some(done.value).and_then(returned), done.writes)),
            FragmentRun::Failed { failure, .. } => Err(OuterError::at(piece.origin, failure.code.as_deref().unwrap_or("EXAMPLE_FAILED"), failure.message)),
            FragmentRun::Refused(FragmentRefusal::LimitReached { limit, .. }) => Err(OuterError::at(piece.origin, "EXAMPLE_LIMIT", format!("{limit:?}"))),
            FragmentRun::Refused(FragmentRefusal::Suspends) => Err(OuterError::at(piece.origin, "EXAMPLE_WAITS", "the piece waits, and this machine keeps no saved runs")),
            FragmentRun::Refused(other) => Err(OuterError::at(piece.origin, "EXAMPLE_REFUSED", format!("{other:?}"))),
        }
    }
}

fn returned(value: fragment::FragmentReturn) -> Option<Data> {
    match value {
        fragment::FragmentReturn::Value(data) => Some(data),
        fragment::FragmentReturn::Nothing | fragment::FragmentReturn::Unwritable(_) => None,
    }
}

/// Every host here answers from memory, so one poll finishes a run; a host
/// that answered over the network would hand the run to its own executor.
pub fn block_on<F: Future>(future: F) -> F::Output {
    let future = std::pin::pin!(future);
    match future.poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(output) => output,
        Poll::Pending => panic!("a host answered later than now"),
    }
}
