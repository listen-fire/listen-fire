//! A place in the generated program, as a place in the caller's texts.

use movement_parser::ast::{Loc, Span};
use movement_parser::util::form::external_text;
use serde_json::Value as Json;

use super::{FragmentEdit, FragmentFix, FragmentPlace};

/// Whose text a segment of the generated program is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Owner {
    Piece,
    Connection(usize),
    Name(usize),
    Expected,
    Companion,
}

/// One caller text as written into the program: from `start` to `end` in
/// the program, its first character at `origin` in the caller's text.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Segment {
    pub owner: Owner,
    pub start: Loc,
    pub end: Loc,
    pub origin: Loc,
}

pub(crate) struct SourceMap {
    pub segments: Vec<Segment>,
    /// The generated construct around the piece (the `lf_fragment` function
    /// or binding); a script has none.
    pub wrapper: Option<Span>,
}

fn key(at: Loc) -> (usize, usize) {
    (at.line, at.col)
}

fn within(at: Loc, start: Loc, end: Loc) -> bool {
    key(start) <= key(at) && key(at) <= key(end)
}

impl Segment {
    fn overlaps(&self, span: Span) -> bool {
        if key(span.start) == key(span.end) {
            return within(span.start, self.start, self.end);
        }
        key(span.start) < key(self.end) && key(self.start) < key(span.end)
    }

    fn holds(&self, span: Span) -> bool {
        within(span.start, self.start, self.end) && within(span.end, self.start, self.end)
    }

    /// `at`, a place within this segment, in its caller's text: its first
    /// line is shifted by where the text starts, later lines keep their column.
    fn caller_loc(&self, at: Loc) -> Loc {
        let at = if key(at) < key(self.start) {
            self.start
        } else if key(at) > key(self.end) {
            self.end
        } else {
            at
        };
        if at.line == self.start.line {
            Loc { line: self.origin.line, col: self.origin.col + (at.col - self.start.col) }
        } else {
            Loc { line: self.origin.line + (at.line - self.start.line), col: at.col }
        }
    }

    fn place(&self, span: Span) -> FragmentPlace {
        let span = Span { start: self.caller_loc(span.start), end: self.caller_loc(span.end) };
        match self.owner {
            Owner::Piece => FragmentPlace::Piece(span),
            Owner::Connection(index) => FragmentPlace::Connection { index, span },
            Owner::Name(index) => FragmentPlace::Name { index, span },
            Owner::Expected => FragmentPlace::Expected(span),
            Owner::Companion => FragmentPlace::Companion(span),
        }
    }
}

impl SourceMap {
    fn piece(&self) -> Option<&Segment> {
        self.segments.iter().find(|segment| segment.owner == Owner::Piece)
    }

    /// Where a diagnostic's span sits for the caller. One overlapping a
    /// caller text is in it, clamped to it, the piece first. One on the
    /// generated text around the piece is at the piece's nearest edge: an
    /// empty piece's parse error, raised on the wrapper's closing line, is at
    /// the piece's origin.
    pub(crate) fn place(&self, span: Span) -> FragmentPlace {
        let overlapping = self.piece().filter(|piece| piece.overlaps(span)).or_else(|| self.segments.iter().find(|segment| segment.overlaps(span)));
        if let Some(segment) = overlapping {
            return segment.place(span);
        }
        match (self.piece(), self.wrapper) {
            (Some(piece), Some(wrapper)) if within(span.start, wrapper.start, wrapper.end) => {
                let edge = if key(span.start) < key(piece.start) { piece.start } else { piece.end };
                piece.place(Span { start: edge, end: edge })
            }
            _ => FragmentPlace::Wrapper,
        }
    }

    /// Where an edit's span sits, only when it lies wholly in one caller
    /// text: an edit clamped or moved would rewrite something else.
    fn edit_place(&self, span: Span) -> Option<FragmentPlace> {
        self.segments.iter().find(|segment| segment.holds(span)).map(|segment| segment.place(span))
    }
}

/// A checker fix (`{edits: [{span, text}], safe?}`) in the caller's texts;
/// `None` unless every edit lands wholly in one.
pub(crate) fn map_fix(map: &SourceMap, fix: &Json) -> Option<FragmentFix> {
    let edits = fix["edits"]
        .as_array()?
        .iter()
        .map(|edit| {
            let span: Span = serde_json::from_value(edit["span"].clone()).ok()?;
            let text = external_text(edit["text"].as_str()?).into_owned();
            Some(FragmentEdit { place: map.edit_place(span)?, text })
        })
        .collect::<Option<Vec<_>>>()?;
    Some(FragmentFix { edits, safe: fix["safe"] == true })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// A piece written on line 3 from column 9 (after `return (`), at line 7
    /// column 13 of the outer file, inside a wrapper from line 2 to line 5.
    fn sample_map() -> SourceMap {
        let piece = Segment { owner: Owner::Piece, start: Loc { line: 3, col: 9 }, end: Loc { line: 3, col: 14 }, origin: Loc { line: 7, col: 13 } };
        SourceMap { segments: vec![piece], wrapper: Some(Span { start: Loc { line: 2, col: 1 }, end: Loc { line: 5, col: 2 } }) }
    }

    fn header_span() -> Span {
        Span { start: Loc { line: 2, col: 10 }, end: Loc { line: 2, col: 21 } }
    }

    #[test]
    fn a_fix_with_an_edit_on_the_wrapper_is_dropped() {
        assert!(map_fix(&sample_map(), &json!({ "edits": [{ "span": header_span(), "text": "x" }] })).is_none());
        let both = json!({ "edits": [{ "span": { "start": { "line": 3, "col": 10 }, "end": { "line": 3, "col": 10 } }, "text": "?" }, { "span": header_span(), "text": "x" }] });
        assert!(map_fix(&sample_map(), &both).is_none());
    }

    #[test]
    fn a_fix_inside_the_piece_is_kept_in_the_outer_file() {
        let fix = map_fix(&sample_map(), &json!({ "edits": [{ "span": { "start": { "line": 3, "col": 10 }, "end": { "line": 3, "col": 10 } }, "text": "?" }], "safe": true })).unwrap();
        assert_eq!(fix.edits[0].place, FragmentPlace::Piece(Span { start: Loc { line: 7, col: 14 }, end: Loc { line: 7, col: 14 } }));
        assert!(fix.safe);
    }

    #[test]
    fn a_diagnostic_on_the_wrapper_is_at_the_nearest_edge_of_the_piece() {
        assert_eq!(sample_map().place(header_span()), FragmentPlace::Piece(Span { start: Loc { line: 7, col: 13 }, end: Loc { line: 7, col: 13 } }));
        let closing = Loc { line: 4, col: 1 };
        assert_eq!(sample_map().place(Span { start: closing, end: closing }), FragmentPlace::Piece(Span { start: Loc { line: 7, col: 18 }, end: Loc { line: 7, col: 18 } }));
        let before = Loc { line: 1, col: 1 };
        assert_eq!(sample_map().place(Span { start: before, end: before }), FragmentPlace::Wrapper);
    }
}
