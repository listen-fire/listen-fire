//! A piece of listen-fire (an expression, a block, a script, a `connect`
//! line, a type) read where it sits inside another language's file: every
//! position it reports is a position in that outer file.

use crate::ast::{ConstructionCall, ExprSlot, Loc, ParamTypeRef, Program, Span, Statement};
use crate::expr;
use crate::stmt::{ParseError, Parser, SResult};
use crate::tree::MExpr;
use crate::util::form::form_of_text;
use crate::util::utf16::Utf16;

/// `origin` is where the piece's first character sits in the outer file.
fn parser_at(text: &str, origin: Loc) -> Parser {
    Parser::new(&form_of_text(text), origin, false)
}

/// One expression, its tree's offsets (UTF-16 units into `slot.raw`) mapped
/// into the outer file by `loc_of`.
#[derive(Debug, Clone, PartialEq)]
pub struct ParsedExpression {
    pub slot: ExprSlot,
    pub tree: MExpr,
    origin: Loc,
    line_starts: Vec<usize>,
}

impl ParsedExpression {
    pub fn loc_of(&self, utf16_offset: usize) -> Loc {
        locate(self.origin, &self.line_starts, utf16_offset)
    }
}

fn locate(origin: Loc, line_starts: &[usize], utf16_offset: usize) -> Loc {
    let line = line_starts.partition_point(|&start| start <= utf16_offset) - 1;
    let col = utf16_offset - line_starts[line] + 1;
    if line == 0 {
        Loc { line: origin.line, col: origin.col + col - 1 }
    } else {
        Loc { line: origin.line + line, col }
    }
}

fn line_starts_of(text: &str) -> Vec<usize> {
    let mut starts = vec![0];
    for (i, &unit) in Utf16::new(text).units().iter().enumerate() {
        if unit == u16::from(b'\n') {
            starts.push(i + 1);
        }
    }
    starts
}

pub fn parse_expression_at(text: &str, origin: Loc) -> SResult<ParsedExpression> {
    let form = form_of_text(text);
    let line_starts = line_starts_of(&form);
    let end = locate(origin, &line_starts, Utf16::new(&form).len());
    match expr::parse_expression(&form) {
        Ok(tree) => Ok(ParsedExpression {
            slot: ExprSlot::plain(form.to_string(), Span { start: origin, end }),
            tree,
            origin,
            line_starts,
        }),
        Err(error) => Err(ParseError { message: error.message, loc: locate(origin, &line_starts, error.pos) }),
    }
}

pub fn parse_block_at(text: &str, origin: Loc) -> SResult<Vec<Statement>> {
    let mut parser = parser_at(text, origin);
    parser.reading_without_imports();
    Ok(crate::surface::collecting(|| parser.parse_program()).0?.statements)
}

pub fn parse_script_at(text: &str, origin: Loc) -> SResult<Program> {
    crate::surface::collecting(|| parser_at(text, origin).parse_program()).0
}

pub fn parse_connect_at(text: &str, origin: Loc) -> SResult<ConstructionCall> {
    let mut parser = parser_at(text, origin);
    parser.skip_all_ws();
    let call = crate::surface::collecting(|| parser.parse_connect()).0?;
    parser.expect_end("the connect line")?;
    Ok(call)
}

pub fn parse_type_at(text: &str, origin: Loc) -> SResult<ParamTypeRef> {
    let mut parser = parser_at(text, origin);
    parser.skip_all_ws();
    let written = crate::surface::collecting(|| parser.read_param_type("", Some("here (e.g. <inbox-[:message]->>)"))).0?;
    parser.expect_end("the type")?;
    Ok(written)
}

/// The position of a byte offset into `outer`, `\r\n` counting as one line
/// break and columns in UTF-16 units. `None` past the end or off a character
/// boundary.
pub fn loc_at_byte(outer: &str, byte_offset: usize) -> Option<Loc> {
    if byte_offset > outer.len() || !outer.is_char_boundary(byte_offset) {
        return None;
    }
    let before = &outer[..byte_offset];
    let line = before.matches('\n').count() + 1;
    let line_text = &before[before.rfind('\n').map_or(0, |i| i + 1)..];
    let col = line_text.encode_utf16().count() + 1;
    Some(Loc { line, col })
}

#[cfg(test)]
mod tests {
    use super::*;

    const AT: Loc = Loc { line: 7, col: 13 };

    #[test]
    fn an_error_on_the_first_line_is_shifted_by_the_origin_column() {
        let err = parse_expression_at("a + )", AT).unwrap_err();
        assert_eq!(err.loc, Loc { line: 7, col: 13 + 4 });
    }

    #[test]
    fn an_error_on_a_later_line_keeps_its_own_column() {
        let err = parse_block_at("x = 1\ny = )", AT).unwrap_err();
        assert_eq!(err.loc, Loc { line: 8, col: 5 });
    }

    #[test]
    fn columns_count_utf16_units() {
        let err = parse_expression_at("\"😀\" + )", Loc { line: 1, col: 1 }).unwrap_err();
        assert_eq!(err.loc, Loc { line: 1, col: 8 });
    }

    #[test]
    fn an_expression_tree_maps_its_offsets_into_the_outer_file() {
        let parsed = parse_expression_at("n >\n  0", AT).unwrap();
        assert_eq!(parsed.slot.span.start, AT);
        assert_eq!(parsed.loc_of(6), Loc { line: 8, col: 3 });
    }

    #[test]
    fn trailing_text_after_an_expression_is_refused_where_it_starts() {
        assert_eq!(parse_expression_at("n > 0 extra", AT).unwrap_err().loc, Loc { line: 7, col: 13 + 6 });
    }

    #[test]
    fn a_connect_line_parses_with_its_span_in_the_outer_file() {
        let call = parse_connect_at("connect `@acme/billing` using acme_billing", AT).unwrap();
        assert_eq!(call.callee, "@acme/billing");
        assert_eq!(call.span.start, AT);
    }

    #[test]
    fn a_type_parses_and_text_after_it_is_refused() {
        assert!(parse_type_at("<billing-[:Invoice]->>", AT).is_ok());
        assert!(parse_type_at("<number> x", AT).is_err());
    }

    #[test]
    fn a_script_parses_with_statement_spans_in_the_outer_file() {
        let program = parse_script_at("function f() {\n  return 1\n}\n", AT).unwrap();
        let Statement::Movement(f) = &program.statements[0] else { panic!() };
        assert_eq!(f.span.start, AT);
    }

    /// The form doubles a U+FDD0, but the parser counts it once: a column
    /// after one is the column the caller wrote.
    #[test]
    fn a_column_after_u_fdd0_is_the_written_column() {
        assert_eq!(parse_expression_at("\"\u{FDD0}\" + )", AT).unwrap_err().loc, Loc { line: 7, col: 13 + 6 });
        assert_eq!(parse_block_at("x = 1\ny = \"\u{FDD0}\" )", AT).unwrap_err().loc, Loc { line: 8, col: 9 });
        let parsed = parse_expression_at("\"\u{FDD0}\"\n == n", AT).unwrap();
        assert_eq!(parsed.loc_of(8), Loc { line: 8, col: 5 }); // the `n`, on the line after one U+FDD0
    }

    #[test]
    fn a_parse_error_carries_the_code_a_check_reports() {
        assert_eq!(parse_block_at("x = )", AT).unwrap_err().code(), "MOV_PARSE");
    }

    #[test]
    fn loc_at_byte_counts_utf16_columns() {
        assert_eq!(loc_at_byte("ab\n😀x", 7), Some(Loc { line: 2, col: 3 }));
        assert_eq!(loc_at_byte("😀", 1), None);
    }

    #[test]
    fn crlf_counts_as_one_line_break() {
        assert_eq!(loc_at_byte("a\r\nbc", 4), Some(Loc { line: 2, col: 2 }));
    }
}
