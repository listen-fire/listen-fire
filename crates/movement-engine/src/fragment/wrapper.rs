//! The generated program a piece is checked and run inside, and the table
//! of where each caller text was written into it.

use movement_parser::ast::{Loc, Span};

use super::places::{Owner, Segment, SourceMap};
use super::{FragmentScope, Piece, PieceKind};

/// The one name the facade reserves: the function a piece becomes the body of.
pub(crate) const WRAPPER: &str = "lf_fragment";

pub(crate) const FIRST: Loc = Loc { line: 1, col: 1 };

/// The program's text, as the caller's texts are written (not yet in the
/// engine's text form), and where each of them sits in it.
pub(crate) struct Wrapped {
    pub text: String,
    pub map: SourceMap,
}

/// Writes text while counting where it has reached, in the parser's units.
struct Writer {
    text: String,
    at: Loc,
    segments: Vec<Segment>,
}

impl Writer {
    fn new() -> Writer {
        Writer { text: String::new(), at: FIRST, segments: Vec::new() }
    }

    fn push(&mut self, text: &str) {
        for c in text.chars() {
            if c == '\n' {
                self.at = Loc { line: self.at.line + 1, col: 1 };
            } else {
                self.at.col += c.len_utf16();
            }
        }
        self.text.push_str(text);
    }

    fn caller(&mut self, owner: Owner, text: &str, origin: Loc) {
        let start = self.at;
        self.push(text);
        self.segments.push(Segment { owner, start, end: self.at, origin });
    }

    /// The connections, one line each, then the companion as written.
    fn prelude(&mut self, scope: &FragmentScope) {
        for (index, connection) in scope.connections.iter().enumerate() {
            self.push(&connection.name);
            self.push(" = ");
            self.caller(Owner::Connection(index), &connection.text, connection.origin.unwrap_or(FIRST));
            self.push("\n");
        }
        if let Some(companion) = &scope.companion {
            self.caller(Owner::Companion, &companion.text, companion.origin.unwrap_or(FIRST));
            if !companion.text.ends_with('\n') {
                self.push("\n");
            }
        }
    }

    /// `function lf_fragment(<name>: <type>, …)[: <expected>] {`, and a line break.
    fn header(&mut self, piece: &Piece<'_>, scope: &FragmentScope) {
        self.push("function ");
        self.push(WRAPPER);
        self.push("(");
        for (index, named) in scope.names.iter().enumerate() {
            if index > 0 {
                self.push(", ");
            }
            self.push(&named.name);
            self.push(": ");
            self.caller(Owner::Name(index), &named.type_text, named.origin.unwrap_or(FIRST));
        }
        self.push(")");
        if let Some(expected) = piece.expected {
            self.push(": ");
            self.caller(Owner::Expected, expected.text, expected.origin.unwrap_or(FIRST));
        }
        self.push(" {\n");
    }
}

pub(crate) fn program_text(scope: &FragmentScope) -> String {
    let mut writer = Writer::new();
    writer.prelude(scope);
    writer.text
}

/// The program `piece` is checked inside. Whatever closes the wrapper sits
/// on a line of its own, so a `#` comment ending the piece cannot swallow it.
pub(crate) fn wrap(piece: &Piece<'_>, scope: &FragmentScope) -> Wrapped {
    let mut writer = Writer::new();
    writer.prelude(scope);
    let start = writer.at;
    match piece.kind {
        PieceKind::Expression => {
            writer.header(piece, scope);
            writer.push("return (");
            writer.caller(Owner::Piece, piece.text, piece.origin);
            writer.push("\n)\n}");
        }
        PieceKind::Block => {
            writer.header(piece, scope);
            writer.caller(Owner::Piece, piece.text, piece.origin);
            writer.push("\n}");
        }
        PieceKind::Script => writer.caller(Owner::Piece, piece.text, piece.origin),
        PieceKind::Connect => {
            writer.push(WRAPPER);
            writer.push(" = ");
            writer.caller(Owner::Piece, piece.text, piece.origin);
        }
        PieceKind::Type => {
            writer.push("function ");
            writer.push(WRAPPER);
            writer.push("(value: ");
            writer.caller(Owner::Piece, piece.text, piece.origin);
            writer.push("\n) {}");
        }
    }
    let wrapper = match piece.kind {
        PieceKind::Script => None,
        PieceKind::Expression | PieceKind::Block | PieceKind::Connect | PieceKind::Type => Some(Span { start, end: writer.at }),
    };
    writer.push("\n");
    Wrapped { text: writer.text, map: SourceMap { segments: writer.segments, wrapper } }
}
