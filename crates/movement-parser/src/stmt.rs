//! The statement grammar. Ported read for read from the TypeScript grammar it
//! replaced; every message, offset and backtrack that grammar had is pinned by
//! the programs corpus (tests/programs.rs), and the comments below that say
//! "as the TypeScript …" name a behaviour kept for that reason.
//!
//! Hand-rolled, line-oriented recursive descent. Statements and `field: expr`
//! entries are newline-terminated; termination is suspended inside
//! unbalanced ( ) [ ] { }, inside double-quoted strings (which may span
//! newlines and carry ${…} interpolation), and inside backtick-quoted names.
//! `#` starts a comment to end of line, outside strings and backticks, at any
//! bracket depth except directly inside a hop's brackets (`-[#linked]->`).
//! Expression positions are NOT parsed here: they are captured verbatim as
//! `ExprSlot`s for the expression grammar.
//!
//! The source is read as UTF-16 code units, so every offset, slice and
//! column is the one the TypeScript computes on a JavaScript string.

use std::collections::HashSet;

use crate::ast::*;
use crate::lexer::{KEYWORDS, MAX_DEPTH, TOO_DEEP};
use crate::surface::table::{CORE_WORDS, NAMESPACES};
use crate::scan::{
    Opaque, OpaqueKind, TooDeep, call_style_if_message, ident_end, is_closer, is_opener, opens_hop, scan_backtick_name,
    scan_ident, scan_member_path, scan_name, skip_opaque, skip_string,
};
use crate::util::utf16::{Utf16, is_ident_char, is_ident_start, is_js_space, to_string, trim, trim_end, trim_start};

/// `MovementParseError`: the BASE message (the TypeScript class appends
/// ` (line N, col M)`) and the point it refers to.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct ParseError {
    pub message: String,
    pub loc: Loc,
}

impl ParseError {
    /// The code a check reports for this error, as every listen-fire tool reports it.
    pub fn code(&self) -> &'static str {
        "MOV_PARSE"
    }
}

pub type SResult<T> = Result<T, ParseError>;

/// The statement forms that ACT. None of them is an expression, so none can
/// appear as a node-literal entry — this list exists to say that by name
/// (a node literal is effect-free) rather than by syntax error.
const NODE_ENTRY_EFFECTS: [&str; 10] =
    ["write", "match", "link", "unlink", "delete", "extract", "await", "race", "parallel", "callback"];

/// The words that always begin their own statement, so none of them can be a
/// name: a statement binding one is refused here, a hop's alias where the
/// expression grammar reads it, and any other name (a parameter, a function)
/// by the checker; the last two by `statement_word_refusal`.
/// (`match`, `node` and `type` begin one only when what follows fits, so
/// `match = …` still binds; `race`, `all` and `fail` bind here too, and the
/// checker refuses them as core words.)
const STATEMENT_KEYWORDS: [&str; 20] = [
    "import", "export", "shape", "movement", "function", "listen", "fire", "write", "link", "edge", "unlink", "delete", "refresh", "await",
    "if", "ERROR", "extract", "callback", "else", "return",
];

/// Every word a binding cannot take, in one list: the words that start a
/// statement (refused here), and the core words, the namespaces and the
/// expression grammar's words (refused by the checker, `MOV_V5_HIDES_BUILTIN`). Both refusals end with it, so a
/// reader told one word learns them all.
pub fn words_no_name_takes() -> String {
    // A statement word the language now spells otherwise (`ERROR`, now
    // `fail`) is listed by its current spelling, as every message names it.
    let current = |w: &&&str| crate::surface::table::by_canonical(w).is_none_or(|s| s.current == **w);
    let expression_words: Vec<String> = crate::surface::table::expression_words().collect();
    let mut words: Vec<&str> = STATEMENT_KEYWORDS
        .iter()
        .filter(current)
        .chain(CORE_WORDS)
        .chain(NAMESPACES)
        .copied()
        .chain(expression_words.iter().map(String::as_str))
        .collect();
    words.sort_by_key(|w| w.to_lowercase());
    words.dedup();
    format!("Words that can't be names: {}", words.join(", "))
}

/// Why a binding of `word` (`what` it is: `starts a statement`, `is the core
/// word \`all\``) is refused, and what to write instead: a name that says
/// what it holds, and every word a binding cannot take.
pub fn not_a_name(word: &str, what: &str) -> String {
    let mut letters = word.chars();
    let first = letters.next().map(|c| c.to_uppercase().to_string()).unwrap_or_default();
    let rest = letters.as_str();
    // `ERROR` is `theError`; `extractOne` keeps its own capitals.
    let rest = if rest.chars().any(char::is_lowercase) { rest.to_string() } else { rest.to_lowercase() };
    // `theFire` reads as a noun; what was fired is the value.
    let suggested = if word == "fire" { "fired".to_string() } else { format!("the{first}{rest}") };
    format!("'{word}' {what}, so it can't be a name: call the value something else, such as `{suggested}`, here and where it is read. {}", words_no_name_takes())
}

/// Why `word = …` is refused: it starts a statement.
fn reserved_as_name(word: &str) -> String {
    not_a_name(word, "starts a statement")
}

/// Why a name called `name` is refused when `name` starts a statement, as
/// the expression grammar says it of a hop's alias and the checker of a
/// parameter, a function or anything else a program names; `None` for any
/// other name.
pub fn statement_word_refusal(name: &str) -> Option<String> {
    if !STATEMENT_KEYWORDS.contains(&name) {
        return None;
    }
    Some(if name == "fire" { not_a_name(name, "starts a new run") } else { reserved_as_name(name) })
}

/// A name that is a word of the language (`statement_word_refusal`, and the
/// checker's own refusal of a core word or a namespace).
pub const NAMES_A_WORD_CODE: &str = "MOV_V5_HIDES_BUILTIN";

/// `fire` with no function call after it.
pub const FIRE_NOT_A_CALL: &str = "'fire' starts a new run of a function, so the function's name and its arguments follow it: `fire Name(arguments)`";

const LAZY_AWAIT: &str = "'lazy await' can't be both: 'await' waits for the edge to resolve and continues the run there, 'lazy' waits to look until something reads. Pick the one you meant";

const ELVIS_MISUSE: &str = "`?:` is the set-if-empty write-field marker (`Field ?: value`), only valid inside a write body — for a value fallback use `{}`; to branch, use an `if` block";
const ELVIS_MISUSE_FALLBACK: &str = "COALESCE(a, b)";

const ASK_STATEMENT_REPLACED: &str = "the `ask` statement was replaced by the ask adapter — construct `ask()`, write the question along a family edge (Check / Provide / Choose / Select / Review / Correct / Draft / Form), then `await` its Response:  asks = ask(); q = write asks-[:Check]-> { Prompt: \"Ship it?\" }; answer = await q-[:Response]->.  For a timeout or escalation, `race` the await against `await sleep(…)` (and a re-delivery branch); the delivery link is the record's readable `Url` field.";

const FALLBACK_RUNG_REPLACED: &str = "a `fallback` rung has no meaning without an `ask` statement, and `ask` was replaced by the ask adapter — express a timeout or escalation by `race`-ing the `await` of the ask's Response against `await sleep(…)` (a losing branch may re-deliver or `ERROR(\"…\")`):  race({ answer = await q-[:Response]-> }, { await sleep(4h); write …re-deliver… }).";

const SLEEP_STATEMENT_REPLACED: &str = "the `sleep` statement was replaced — await it as an expression: `await sleep(4h)`; as a race arm: `await race([q, () => { await sleep(4h) }])`.";

/// `parallel` is retired too, so the rewrite these refusals offer is the
/// `all` that replaced it.
const PARALLEL_AS_ALL: &str = "the join is `all`, which takes its functions as arguments: `r = all(() => { … }, () => { … })` — no `await`; one slot per function, in order. One that only acts needs no binding: `all(f, g)`.";

/// A race's arms are arguments, and no `await`.
const RACE_BRANCHES_RETIRED: &str = "a race takes FUNCTIONS as its arguments, not brace branches: `r = race(q, () => { await sleep(4h) })`. The value is one slot per arm, in the order written — the winner's slot holds what its function returned and every other slot is null, so a timeout is `AT(r, 1) != null`.";

/// `await new <head>-[:Edge]->`: the word that asks for only what arrives
/// after the head record entered the run. Its one spelling; everything that
/// writes or reads the form names it through this.
pub const AWAIT_ARRIVALS_WORD: &str = "new";

const UNTIL_CADENCE_IS_A_SETTING: &str = "'until' takes its cadence as a setting: `await until(<condition>, { every: 5m })`. There is no second positional argument — a value to wait FOR is an equality in the condition itself (`await until(a.state == \"done\", { every: 5m })`).";

/// Spec examples elide statement bodies with a bare ellipsis; accepted as a no-op.
const ELISION: u16 = 0x2026;

fn unit(c: char) -> u16 {
    c as u16
}

fn in_set(c: u16, set: &str) -> bool {
    c < 0x80 && set.as_bytes().contains(&(c as u8))
}

fn utf16_len(text: &str) -> usize {
    crate::util::form::utf16_len(text)
}

fn closer_of(open: u16) -> u16 {
    match open {
        0x28 => unit(')'),
        0x5B => unit(']'),
        _ => unit('}'),
    }
}

/// A name re-spelled as source text: bare when it scans as an identifier,
/// backtick-quoted otherwise (ast.ts `spellName`).
pub(crate) fn spell_name(name: &str) -> String {
    let units: Vec<u16> = crate::util::form::units_vec(name);
    if ident_end(&units, 0) == Some(units.len()) { name.to_string() } else { format!("`{name}`") }
}

/// A path ROOT re-spelled as source text (ast.ts `spellPathRoot`).
fn spell_path_root(root: &PathRoot) -> String {
    match root {
        PathRoot::Name { name } => spell_name(name),
        PathRoot::Expression { expr } => expr.raw.clone(),
    }
}

/// The name a member-path root binds for its write (ast.ts
/// `memberPathBindingName`): the path's names joined, or `None` for a root
/// that is not one member path.
fn member_path_binding_name(expr: &ExprSlot) -> Option<String> {
    let units: Vec<u16> = crate::util::form::units_vec(&expr.raw);
    let raw = trim(&units);
    let (names, end) = scan_member_path(raw, 0)?;
    (end == raw.len()).then(|| names.join("."))
}

/// The name a WHERE-less single hop lands on (`-[:company]->`,
/// `-[:Funding Round]->`, ``-[:`Record Change`]->``; an alias is tolerated),
/// or `None` for anything pinned or longer. An unquoted name is read as the
/// expression parser reads a label, so it may hold spaces.
fn unpinned_hop_name(hop_raw: &str) -> Option<String> {
    let units: Vec<u16> = crate::util::form::units_vec(hop_raw);
    let s = trim(&units);
    let at = |i: usize| s.get(i).copied();
    let skip_space = |mut i: usize| {
        while at(i).is_some_and(is_js_space) {
            i += 1;
        }
        i
    };
    if at(0) != Some(unit('-')) || at(1) != Some(unit('[')) {
        return None;
    }
    let mut i = skip_space(2);
    if let Some(alias_end) = ident_end(s, i) {
        let k = skip_space(alias_end);
        if at(k) == Some(unit(':')) {
            i = k;
        }
    }
    if at(i) != Some(unit(':')) {
        return None;
    }
    i = skip_space(i + 1);
    let name = if at(i) == Some(unit('`')) {
        let close = s.iter().skip(i + 1).position(|&u| u == unit('`'))? + i + 1;
        if close == i + 1 {
            return None;
        }
        let name = to_string(&s[i + 1..close]);
        i = close + 1;
        name
    } else {
        // Read as the expression parser reads a label (expr.rs `read_label`),
        // so an unquoted one may hold spaces (`-[:Funding Round]->`).
        let start = i;
        while let Some(c) = at(i) {
            if c == unit(']') || c == unit('\n') || c == unit('{') || crate::expr::label_ends_at_clause(&s[i..]) {
                break;
            }
            i += 1;
        }
        let label = trim_end(&s[start..i]);
        if label.is_empty() {
            return None;
        }
        i = start + label.len();
        to_string(label)
    };
    i = skip_space(i);
    (s.get(i..)? == crate::util::form::units_vec("]->").as_slice()).then_some(name)
}

/// The prose `scanBalanced` reports with, and where it stops.
struct Scan<'s> {
    /// Characters that end the scan at top level (not consumed).
    stops: &'s str,
    /// The scan may end at end-of-file (only when nothing is left open).
    allow_eof: bool,
    /// `#`-comments are recognised at top level (off inside hop interiors).
    comments: bool,
    /// The scan walks a parameter list, where `name?: <T>` is the optional
    /// parameter's own spelling and not the write-field marker.
    parameter_list: bool,
    context: String,
}

impl<'s> Scan<'s> {
    fn new(stops: &'s str, context: impl Into<String>) -> Self {
        Self { stops, allow_eof: false, comments: true, parameter_list: false, context: context.into() }
    }

    fn eof_ok(mut self) -> Self {
        self.allow_eof = true;
        self
    }

    fn no_comments(mut self) -> Self {
        self.comments = false;
        self
    }

    fn parameter_list(mut self) -> Self {
        self.parameter_list = true;
        self
    }
}

/// What `scanBalanced` stopped at: a stop character, or `None` at the end.
type Stop = Option<u16>;

#[derive(Default, Clone, Copy)]
struct MarkerOptions {
    allow_hops: bool,
    allow_field_tail: bool,
    allow_null: bool,
    /// `<a-[:X]-> | a-[:Y]->>`: one of several records.
    allow_union: bool,
}

const HOPS: MarkerOptions = MarkerOptions { allow_hops: true, allow_field_tail: false, allow_null: false, allow_union: false };
/// A parameter, a return or a typed variable: `<number | null>` says the
/// value may be absent, as TypeScript's `x: number | null`.
const PARAM: MarkerOptions = MarkerOptions { allow_union: true, allow_null: true, ..HOPS };
const FIELD_TAIL: MarkerOptions = MarkerOptions { allow_hops: false, allow_field_tail: true, allow_null: false, allow_union: false };
const FIELD_TAIL_NULL: MarkerOptions = MarkerOptions { allow_hops: false, allow_field_tail: true, allow_null: true, allow_union: false };
const PLAIN: MarkerOptions = MarkerOptions { allow_hops: false, allow_field_tail: false, allow_null: false, allow_union: false };

struct Marker {
    text: String,
    hops_raw: Option<String>,
    position: Option<String>,
    nullable: bool,
    span: Span,
    /// The members after the first of a union type, each spanning itself.
    union_rest: Vec<Marker>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Finder {
    Write,
    Match,
    Link,
}

impl Finder {
    fn word(self) -> &'static str {
        match self {
            Finder::Write => "write",
            Finder::Match => "match",
            Finder::Link => "link",
        }
    }
}

pub struct Parser {
    src: Utf16,
    pos: usize,
    line_starts: Vec<usize>,
    /// Where `src` starts in the file, when it is a slot's text rather than
    /// the whole file — so every span read from it is the file's.
    origin: Loc,
    /// Mark every slot for the eager export (see `ExprSlot::eager`).
    eager: bool,
    /// Recursion depth, bounded by `MAX_DEPTH` for the same two stacks the
    /// expression grammar guards.
    depth: usize,
    /// The local names imported from adapters so far: setting
    /// one up is `connect`, and its old construction is refused.
    adapters: Vec<String>,
    /// The local names imported from plugins so far:e may
    /// name a package, whose members are called `web.fetchUrl(u)`.
    plugin_locals: Vec<String>,
    /// A nested call read on its own (`parse_nested_call_value`): the file's
    /// imports are not in sight, so any dotted head that is no
    /// standard namespace's names a package's member, in the call and in
    /// every closure it holds.
    imports_unseen: bool,
    /// A listen's block, lowered to the function it fires, for the
    /// statement list to place right after the listen.
    handlers: Vec<MovementDeclaration>,
}

impl Parser {
    pub fn new(source: &str, origin: Loc, eager: bool) -> Self {
        let src = Utf16::new(source);
        let mut line_starts = vec![0];
        for (i, &u) in src.units().iter().enumerate() {
            if u == unit('\n') {
                line_starts.push(i + 1);
            }
        }
        Self { src, pos: 0, line_starts, origin, eager, depth: 0, adapters: Vec::new(), plugin_locals: Vec::new(), imports_unseen: false, handlers: Vec::new() }
    }

    /// `xs[i]` is the call `AT(xs, i)` the older language writes, so
    /// a member read off it (`xs[0].name`) binds it first as it binds
    /// `AT(xs, 0)`: the text is the index, read here as that call.
    fn nested_index_call(&mut self, start: usize) -> Option<CallStatement> {
        let end = self.src.len();
        let mut close = end;
        while close > start && self.src.at(close - 1).is_some_and(|u| u == unit(' ') || u == unit('\n') || u == unit('\t') || u == unit('\r')) {
            close -= 1;
        }
        if close <= start || self.src.at(close - 1) != Some(unit(']')) {
            return None;
        }
        let close = close - 1;
        let mut depth = 0usize;
        let mut open = None;
        let mut i = close;
        while i > start {
            i -= 1;
            match self.src.at(i) {
                Some(u) if u == unit(']') || u == unit(')') || u == unit('}') => depth += 1,
                Some(u) if u == unit('[') || u == unit('(') || u == unit('{') => {
                    if depth == 0 {
                        open = Some(i);
                        break;
                    }
                    depth -= 1;
                }
                _ => {}
            }
        }
        let open = open.filter(|&o| o > start && self.src.at(o) == Some(unit('[')))?;
        let arg = |p: &Self, a: usize, b: usize| CallArg::Expr { name: None, expr: p.slot(p.text(a, b), p.span_between(a, b)) };
        let args = vec![arg(self, start, open), arg(self, open + 1, close)];
        self.pos = close + 1;
        Some(self.call_node("AT".to_string(), args, start))
    }

    /// `parseNestedCall`'s reading: one call from `start` to the end of the
    /// text — the extraction call, or any other callee's call.
    pub fn parse_nested_call_value(&mut self, start: usize) -> SResult<RValue> {
        self.pos = start;
        // Only a call that runs is read here, so a dotted head that is no
        // standard namespace's names a package's member: the file's imports
        // are not in sight of this parse.
        self.imports_unseen = true;
        let value = if self.at_extract_call() {
            RValue::ExtractCall { extract_call: self.parse_extract_call(start)? }
        } else if let Some(call) = self.nested_index_call(start) {
            RValue::Call { call }
        } else {
            let callee = self.read_callee("the name being called")?;
            self.skip_inline_ws();
            self.expect("(", &format!("to open the call to '{callee}'"))?;
            let args = self.parse_call_args(&callee, start)?;
            RValue::Call { call: self.call_node(callee, args, start) }
        };
        self.skip_all_ws();
        if !self.eof() {
            return self.fail(format!("Expected the call to end here, found {}", self.describe_here()));
        }
        Ok(value)
    }

    /// A piece read on its own (crate::fragment): the file's imports are not
    /// in sight, as for a nested call.
    pub(crate) fn reading_without_imports(&mut self) {
        self.imports_unseen = true;
    }

    /// Nothing but blanks may follow what was read.
    pub(crate) fn expect_end(&mut self, what: &str) -> SResult<()> {
        self.skip_all_ws();
        if !self.eof() {
            return self.fail(format!("Expected {what} to end here, found {}", self.describe_here()));
        }
        Ok(())
    }

    pub fn parse_program(&mut self) -> SResult<Program> {
        let mut statements = Vec::new();
        loop {
            self.skip_all_ws();
            if self.eof() {
                return Ok(Program { statements, spelling: Vec::new() });
            }
            if self.peek() == Some(ELISION) {
                self.pos += 1;
                continue;
            }
            statements.push(self.parse_statement()?);
            statements.extend(self.handlers.drain(..).map(Statement::Movement));
        }
    }

    // ── Source primitives ──

    fn eof(&self) -> bool {
        self.pos >= self.src.len()
    }

    fn peek(&self) -> Option<u16> {
        self.src.at(self.pos)
    }

    fn is(&self, c: char) -> bool {
        self.peek() == Some(unit(c))
    }

    fn is_at(&self, offset: usize, c: char) -> bool {
        self.src.at(self.pos + offset) == Some(unit(c))
    }

    fn starts_with(&self, text: &str) -> bool {
        self.src.starts_with(self.pos, text)
    }

    /// `word = …` or `word: <…> = …` here: the word, blanks, then `=` (not
    /// `==`) or `:`.
    fn assigned_after(&self, word: &str) -> bool {
        let mut i = self.pos + word.len();
        while matches!(self.src.at(i), Some(u) if u == unit(' ') || u == unit('\t')) {
            i += 1;
        }
        // `link: <text> = …` is a typed variable named so.
        (self.src.at(i) == Some(unit('=')) && self.src.at(i + 1) != Some(unit('='))) || self.src.at(i) == Some(unit(':'))
    }

    fn starts_hop(&self) -> bool {
        self.is('-') && self.is_at(1, '[')
    }

    fn text(&self, start: usize, end: usize) -> String {
        self.src.text(start, end)
    }

    fn loc_at(&self, offset: usize) -> Loc {
        let mut lo = 0;
        let mut hi = self.line_starts.len() - 1;
        while lo < hi {
            let mid = (lo + hi + 1) >> 1;
            if self.line_starts[mid] <= offset {
                lo = mid;
            } else {
                hi = mid - 1;
            }
        }
        let col = offset - self.line_starts[lo] + 1;
        if lo == 0 {
            Loc { line: self.origin.line, col: self.origin.col + col - 1 }
        } else {
            Loc { line: self.origin.line + lo, col }
        }
    }

    fn span_from(&self, start: usize) -> Span {
        self.span_between(start, self.pos)
    }

    fn span_between(&self, start: usize, end: usize) -> Span {
        Span { start: self.loc_at(start), end: self.loc_at(end) }
    }

    fn slot(&self, raw: String, span: Span) -> ExprSlot {
        for finding in crate::surface::slot_findings(&raw, span.start) {
            crate::surface::report(finding);
        }
        ExprSlot { raw, span, eager: self.eager }
    }

    /// `template` with its one `{}` filled by `code`, in the current spelling
    /// (crate::surface::phrase::spell_code).
    fn code(&self, code: &str, template: &str) -> String {
        template.replacen("{}", &crate::surface::phrase::spell_code(code), 1)
    }

    /// An old spelling at `start..end`, and its rewrite as
    /// edits (offsets into this parser's text).
    fn spelling(&self, message: impl Into<String>, start: usize, end: usize, edits: Vec<(usize, usize, String)>) {
        use crate::surface::{Fix, SPELLING_CODE, SourceEdit, SpellingFinding};
        let fix = (!edits.is_empty()).then(|| Fix {
            edits: edits.into_iter().map(|(s, e, text)| SourceEdit { span: self.span_between(s, e), text }).collect(),
            // A statement form's respelling (`fail`, `connect`, `if (…)`,
            // `function`, an import): the statement reads into its old tree.
            safe: true,
        });
        crate::surface::report(SpellingFinding { code: SPELLING_CODE.into(), message: message.into(), span: self.span_between(start, end), fix, named: None, unless_bound: None, unsafe_if_bound: Vec::new() });
    }

    /// An `if` condition is parenthesised, as TypeScript's.
    /// The parentheses are the statement's, not the condition's: the slot is
    /// the text inside them, the condition the older language writes bare (so `is`
    /// keeps its narrowing as a top-level test).
    fn condition_in_parens(&self, condition: ExprSlot, start: usize, end: usize) -> ExprSlot {
        let whole = |t: &crate::tree::MExpr| t.at().start == 0 && t.at().end == crate::util::form::utf16_len(&condition.raw);
        match crate::expr::parse_expression_raw(&condition.raw) {
            Ok(tree @ crate::tree::MExpr::Paren { .. }) if whole(&tree) => {
                let units = &self.src.units()[start + 1..end - 1];
                let inner_start = start + 1 + (units.len() - trim_start(units).len());
                let inner_end = inner_start + trim(units).len();
                return ExprSlot { raw: self.text(inner_start, inner_end), span: self.span_between(inner_start, inner_end), eager: condition.eager };
            }
            Ok(_) => self.spelling(
                "an `if` condition is parenthesised: `if (…) {`",
                start,
                end,
                vec![(start, start, "(".into()), (end, end, ")".into())],
            ),
            Err(_) => {}
        }
        condition
    }

    fn fail<T>(&self, message: impl Into<String>) -> SResult<T> {
        self.fail_at(message, self.pos)
    }

    fn fail_at<T>(&self, message: impl Into<String>, offset: usize) -> SResult<T> {
        Err(ParseError { message: message.into(), loc: self.loc_at(offset) })
    }

    fn describe_here(&self) -> String {
        if self.eof() {
            return "end of file".into();
        }
        if self.is('\n') {
            return "end of line".into();
        }
        if let Some(id) = self.peek_ident() {
            return format!("'{id}'");
        }
        format!("'{}'", self.src.char_text(self.pos))
    }

    /// One level deeper in the grammar's recursion, refused past `MAX_DEPTH`.
    fn deeper<T>(&mut self, f: impl FnOnce(&mut Self) -> SResult<T>) -> SResult<T> {
        if self.depth >= MAX_DEPTH {
            return self.fail(TOO_DEEP);
        }
        self.depth += 1;
        let result = f(self);
        self.depth -= 1;
        result
    }

    /// Spaces, tabs, and `#`-comments — never crosses a newline.
    fn skip_inline_ws(&mut self) {
        loop {
            if self.is(' ') || self.is('\t') || self.is('\r') {
                self.pos += 1;
            } else if self.is('#') {
                while !self.eof() && !self.is('\n') {
                    self.pos += 1;
                }
            } else {
                break;
            }
        }
    }

    /// All whitespace including newlines, plus `#`-comments.
    pub(crate) fn skip_all_ws(&mut self) {
        loop {
            if self.is(' ') || self.is('\t') || self.is('\r') || self.is('\n') {
                self.pos += 1;
            } else if self.is('#') {
                while !self.eof() && !self.is('\n') {
                    self.pos += 1;
                }
            } else {
                break;
            }
        }
    }

    fn peek_ident(&self) -> Option<String> {
        scan_ident(self.src.units(), self.pos).map(|(name, _)| name)
    }

    /// `this.peekIdent() === word`.
    fn at_word(&self, word: &str) -> bool {
        ident_end(self.src.units(), self.pos) == Some(self.pos + word.len()) && self.starts_with(word)
    }

    fn read_ident(&mut self, what: &str) -> SResult<String> {
        let Some(id) = self.peek_ident() else {
            return self.fail(format!("Expected {what}, found {}", self.describe_here()));
        };
        self.pos += id.len();
        Ok(id)
    }

    /// A NAME — bare when the exposed name is identifier-safe, backtick-quoted
    /// otherwise. Returns the name verbatim (backticks stripped).
    fn read_name(&mut self, what: &str) -> SResult<String> {
        if self.is('`') {
            return self.read_backtick_name();
        }
        self.read_ident(what)
    }

    fn try_consume(&mut self, text: &str) -> bool {
        if self.starts_with(text) {
            self.pos += utf16_len(text);
            return true;
        }
        false
    }

    fn expect(&mut self, text: &str, context: &str) -> SResult<()> {
        if !self.try_consume(text) {
            return self.fail(format!("Expected '{text}' {context}, found {}", self.describe_here()));
        }
        Ok(())
    }

    fn expect_word(&mut self, word: &str, context: &str) -> SResult<()> {
        if !self.at_word(word) {
            return self.fail(format!("Expected '{word}' {context}, found {}", self.describe_here()));
        }
        self.pos += word.len();
        Ok(())
    }

    /// One dotted identifier path (`crm`, `inbox.message`) — the interior
    /// spelling of every type.
    fn read_dotted_path(&mut self, what: &str) -> SResult<String> {
        let mut path = self.read_name(what)?;
        while self.is('.') {
            self.pos += 1;
            let segment = self.read_name(&format!("a path segment after '{path}.'"))?;
            path = format!("{path}.{segment}");
        }
        Ok(path)
    }

    /// A type slot: types ALWAYS wear angle brackets. A bare spelling errors
    /// with the bracketed fix-it; the dotted form is retired for edges.
    ///
    /// Inside the brackets a line break and a `#` comment line may stand
    /// wherever TypeScript's union takes one (after `<`, around a `|`, before
    /// `>`), so every skip there is `skip_all_ws`; `try_read_value_type_marker`
    /// follows the same rule for the types it reads.
    fn read_type_marker(&mut self, context: &str, options: MarkerOptions) -> SResult<Marker> {
        let start = self.pos;
        if !self.is('<') {
            if self.peek_ident().is_some() {
                self.read_dotted_path("a type")?;
                let raw = self.text(start, self.pos);
                let segments: Vec<&str> = raw.split('.').collect();
                if segments.len() == 1 {
                    return self.fail_at(
                        format!("Types are written in angle brackets — wrap the type in angle brackets: <{raw}>"),
                        start,
                    );
                }
                // A bare DOTTED spelling has two fixes stacked (brackets, and
                // the retired dot-for-an-edge) — the fix-it lands on the
                // valid spelling in one hop.
                let tail: String = segments[2..]
                    .iter()
                    .map(|segment| if segment.starts_with('`') { format!(".{segment}") } else { format!(".`{segment}`") })
                    .collect();
                return self.fail_at(
                    format!(
                        "Types are written in angle brackets, and '.' reads a property — write it as: <{}-[:{}]->{tail}>",
                        segments[0], segments[1]
                    ),
                    start,
                );
            }
            return self.fail(format!("Expected a type in angle brackets {context}, found {}", self.describe_here()));
        }
        self.pos += 1;
        self.skip_all_ws();
        self.skip_leading_bar();
        let root_start = self.pos;
        let root = self.read_name(&format!("a type name inside '<…>' {context}"))?;
        if root == "null" {
            return self.fail_at(
                "'null' is not a type on its own — it marks a value that may be absent, after the value's type: `x: <number | null>`, or an extraction field `name: <text | null> \"…\"`",
                root_start,
            );
        }
        if self.is('.') {
            let root_raw = self.text(root_start, self.pos);
            if options.allow_field_tail
                && let Some(field) = self.one_field_after(&root)?
            {
                let text = format!("{root}.{field}");
                let nullable = self.read_null_suffix(&format!("{root}.{field}"), options.allow_null)?;
                self.expect(">", &format!("to close the type '<{text}'"))?;
                return Ok(Marker { text, hops_raw: None, position: None, nullable, span: self.span_from(start), union_rest: Vec::new() });
            }
            return Err(self.retired_dotted_type(&root, root_raw, start, options));
        }
        self.skip_inline_ws();
        if self.starts_hop() {
            if options.allow_field_tail {
                let (edge, field) = self.read_one_hop_field_tail(&root, context)?;
                let text = format!("{root}.{edge}.{field}");
                let nullable = self.read_null_suffix(&format!("{root}-[:…]->.…"), options.allow_null)?;
                self.expect(">", &format!("to close the type '<{root}-[:…]->.…'"))?;
                return Ok(Marker { text, hops_raw: None, position: None, nullable, span: self.span_from(start), union_rest: Vec::new() });
            }
            let (hops_raw, position) = self.read_type_address_hops(&root, context, options.allow_hops)?;
            if options.allow_union && self.at_union_bar() {
                let first = Marker { text: root, hops_raw: Some(hops_raw), position, nullable: false, span: self.span_from(root_start), union_rest: Vec::new() };
                return self.read_union_rest(first, context);
            }
            let nullable = self.read_null_suffix(&format!("{root}{hops_raw}"), options.allow_null)?;
            self.expect(">", &format!("to close the type '<{root}'"))?;
            return Ok(Marker {
                text: root,
                hops_raw: Some(hops_raw),
                position,
                nullable,
                span: self.span_from(start),
                union_rest: Vec::new(),
            });
        }
        if options.allow_union && self.at_union_bar() {
            let first = Marker { text: root, hops_raw: None, position: None, nullable: false, span: self.span_from(root_start), union_rest: Vec::new() };
            return self.read_union_rest(first, context);
        }
        let nullable = self.read_null_suffix(&root, options.allow_null)?;
        self.expect(">", &format!("to close the type '<{root}'"))?;
        Ok(Marker { text: root, hops_raw: None, position: None, nullable, span: self.span_from(start), union_rest: Vec::new() })
    }

    /// At ` | x` where `x` is not `null`: a union type's next member. `| null`
    /// is left to `read_null_suffix`, which says where it may be written.
    fn at_union_bar(&mut self) -> bool {
        let mark = self.pos;
        self.skip_all_ws();
        let is_member = self.is('|') && {
            self.pos += 1;
            self.skip_all_ws();
            scan_ident(self.src.units(), self.pos).is_none_or(|(name, _)| !matches!(name.as_str(), "null" | "absent" | "undefined"))
        };
        self.pos = mark;
        is_member
    }

    /// A union's first member may be led by a `|`, as in TypeScript.
    fn skip_leading_bar(&mut self) {
        if self.is('|') {
            self.pos += 1;
            self.skip_all_ws();
        }
    }

    /// `| crm-[:Remark]-> …>` — a union type's members after the first,
    /// through the closing `>`: TypeScript's `Memo | Remark`. Each member is
    /// a record type, written as a parameter's is.
    fn read_union_rest(&mut self, first: Marker, context: &str) -> SResult<Marker> {
        let mut rest = Vec::new();
        loop {
            let mark = self.pos;
            self.skip_all_ws();
            if !self.try_consume("|") {
                self.pos = mark;
                break;
            }
            self.skip_all_ws();
            let member_start = self.pos;
            if self.at_word("null") {
                self.pos += "null".len();
                self.skip_all_ws();
                if self.is('|') {
                    return self.fail("A type takes one '| null' and nothing more: <crm-[:Memo]-> | crm-[:Remark]-> | null>");
                }
                self.expect(">", "to close the union type")?;
                return Ok(Marker { union_rest: rest, nullable: true, ..first });
            }
            let root = self.read_name(&format!("a type after '|' {context} (e.g. <crm-[:Memo]-> | crm-[:Remark]->>)"))?;
            if self.is('.') {
                let root_raw = self.text(member_start, self.pos);
                return Err(self.retired_dotted_type(&root, root_raw, member_start, HOPS));
            }
            self.skip_inline_ws();
            let (hops_raw, position) = if self.starts_hop() {
                let (hops_raw, position) = self.read_type_address_hops(&root, context, true)?;
                (Some(hops_raw), position)
            } else {
                (None, None)
            };
            rest.push(Marker { text: root, hops_raw, position, nullable: false, span: self.span_from(member_start), union_rest: Vec::new() });
            let mark = self.pos;
            self.skip_all_ws();
            if self.at_list_brackets() {
                let members: Vec<String> = [&first].into_iter().chain(&rest).map(|member| format!("{}{}", member.text, member.hops_raw.as_deref().unwrap_or(""))).collect();
                return self.fail(format!(
                    "A type is one record, a union of records, or a list — a list of either is written with a grouping: '<({})[]>'",
                    members.join(" | ")
                ));
            }
            self.pos = mark;
        }
        self.skip_all_ws();
        self.expect(">", "to close the union type")?;
        Ok(Marker { union_rest: rest, ..first })
    }

    /// `<text | null>` — an extraction field that may be missing. Only a
    /// field's annotation takes it, and only the one spelling.
    ///
    /// Leaves the position at the closing `>` (past any line break and
    /// comment before it), which every caller reads next.
    fn read_null_suffix(&mut self, type_text: &str, allow_null: bool) -> SResult<bool> {
        self.skip_all_ws();
        if !self.is('|') {
            return Ok(false);
        }
        let bar_start = self.pos;
        self.pos += 1;
        self.skip_all_ws();
        let member_start = self.pos;
        let member = self.peek_ident();
        if member.as_deref() != Some("null") {
            return self.fail_at(
                if let Some(word @ ("absent" | "undefined")) = member.as_deref() {
                    format!("Write a value that may be absent as <{type_text} | null> — 'null' is the spelling, not '{word}'")
                } else {
                    format!(
                        "Only '| null' may follow a type in angle brackets — a field that may be missing is <{type_text} | null>; a closed set of values is declared as its own type (`type Thesis = <\"A\" | \"B\">`)"
                    )
                },
                member_start,
            );
        }
        if !allow_null {
            return self.fail_at(
                format!(
                    "'<{type_text} | null>' is written only on a parameter, a return or a typed variable (`x: <number | null>`), an extraction field's annotation (`name: <text | null> \"…\"`) or a declared node's field (`name: <text | null>`) — not here"
                ),
                bar_start,
            );
        }
        self.pos += "null".len();
        self.skip_all_ws();
        if self.is('|') {
            return self.fail(format!("A field annotation takes one '| null' and nothing more: <{type_text} | null>"));
        }
        Ok(true)
    }

    /// The retired `<inst.Type>` / `<inst.root.field>` spelling: the error
    /// carrying the exact replacement for what the author wrote.
    fn retired_dotted_type(&mut self, root: &str, root_raw: String, marker_start: usize, options: MarkerOptions) -> ParseError {
        let mut raw_segments = vec![root_raw];
        while self.is('.') {
            self.pos += 1;
            let segment_start = self.pos;
            if let Err(e) = self.read_name("a path segment after '.'") {
                return e;
            }
            raw_segments.push(self.text(segment_start, self.pos));
        }
        let wrote = format!("<{}>", raw_segments.join("."));
        let backticked_tail = |raw: &str| if raw.starts_with('`') { raw.to_string() } else { format!("`{raw}`") };
        let message = if raw_segments.len() == 2 {
            // Here a declared node and a connection read alike, so both readings are offered.
            let field = &raw_segments[1];
            format!(
                "'.' reads a field: '{wrote}' is the type of a field, which is written as a typed variable's or a `type`'s type (`type {name} = {wrote}`). A record type behind an edge is written '<{root}-[:{field}]->>'.",
                name = field.trim_matches('`')
            )
        } else if options.allow_field_tail {
            let tail: String = raw_segments[2..].iter().map(|raw| format!(".{}", backticked_tail(raw))).collect();
            let borrowed = format!("<{root}-[:{}]->{tail}>", raw_segments[1]);
            format!("'.' reads a property — the middle of a borrowed type is an EDGE. Write '{borrowed}' instead of '{wrote}'.")
        } else {
            format!("'.' reads a property — a type is a single name or an address ('<{root}-[:…]->>'), got '{wrote}'")
        };
        ParseError { message, loc: self.loc_at(marker_start) }
    }

    /// The ADDRESS form's hop chain inside a type marker — the same `scan_hop`
    /// the traversal grammar uses, its spellings read as a head's (a hop's
    /// WHERE narrows the type). An UNPINNED single hop also yields
    /// `position`.
    fn read_type_address_hops(&mut self, text: &str, context: &str, allow_hops: bool) -> SResult<(String, Option<String>)> {
        if !allow_hops {
            return self.fail(format!(
                "A type address ('<{text}-[:…]->>') doesn't fit here — {context} names a single type, e.g. <{text}>"
            ));
        }
        let hops_start = self.pos;
        let mut hops = 0;
        loop {
            self.scan_hop()?;
            hops += 1;
            let after_hop = self.pos;
            self.skip_inline_ws();
            if !self.starts_hop() {
                self.pos = after_hop;
                break;
            }
        }
        let (hops_raw, _) = self.head_hops(hops_start);
        let position = if hops == 1 { unpinned_hop_name(&hops_raw) } else { None };
        Ok((hops_raw, position))
    }

    /// At `.field>` after a type's first name: a field read off the record
    /// type the name is (`<Ops.Name>`), its name consumed. `None`, consuming
    /// nothing, where a second `.` follows, which the retired dotted
    /// spelling's refusal answers.
    fn one_field_after(&mut self, root: &str) -> SResult<Option<String>> {
        let save = self.pos;
        self.pos += 1;
        let field = self.read_name(&format!("the field name after '<{root}.'"))?;
        if self.is('.') {
            self.pos = save;
            return Ok(None);
        }
        Ok(Some(field))
    }

    /// The `.field` after a borrowed type's address.
    fn read_borrowed_field(&mut self, root: &str, hops_raw: &str, context: &str) -> SResult<String> {
        if !self.is('.') {
            return self.fail(format!("A borrowed type names a FIELD — add the property tail: <{root}{hops_raw}.`field`>"));
        }
        self.pos += 1;
        self.read_name(&format!("the borrowed field name {context}"))
    }

    /// A borrowed field type where the program's text alone types it (a
    /// node's field, an extraction field, a type argument):
    /// `<crm-[:companies]->.\`funding_stage\`>`, its address read as a
    /// record type's walk is, through one plain hop, as its root's name and
    /// the field's.
    fn read_one_hop_field_tail(&mut self, root: &str, context: &str) -> SResult<(String, String)> {
        let start = self.pos;
        let (hops_raw, position) = self.read_type_address_hops(root, context, true)?;
        let field = self.read_borrowed_field(root, &hops_raw, context)?;
        let Some(edge) = position else {
            return self.fail_at(
                format!(
                    "A borrowed type names a FIELD through one plain hop here (<{root}-[:…]->.{field}>) — a field of the record a walk lands on ('<{root}{hops_raw}.{field}>') is written as a typed variable's or a named type's type (`type T = <{root}{hops_raw}.{field}>`)"
                ),
                start,
            );
        };
        Ok((edge, field))
    }

    /// A backtick-quoted name (single line).
    fn read_backtick_name(&mut self) -> SResult<String> {
        let start = self.pos;
        let Some((name, close)) = scan_backtick_name(self.src.units(), start) else {
            return self.fail_at("Unterminated backtick-quoted name — expected a closing '`'", start);
        };
        self.pos = close + 1;
        Ok(name)
    }

    /// Consumes a complete string (may span newlines; a double-quoted one's
    /// `${…}` is a balanced region).
    fn scan_string(&mut self) -> SResult<()> {
        match skip_string(self.src.units(), self.pos, self.src.len()) {
            Ok(Some(end)) => {
                self.pos = end;
                Ok(())
            }
            Ok(None) => self.unterminated(false, self.pos),
            Err(TooDeep) => self.fail(TOO_DEEP),
        }
    }

    fn unterminated<T>(&self, name: bool, start: usize) -> SResult<T> {
        let (what, shown) = if name {
            ("backtick-quoted name", "'`'".to_string())
        } else if self.src.at(start) == Some(unit('\'')) {
            ("string", "\"'\"".to_string())
        } else {
            ("string", "'\"'".to_string())
        };
        self.fail_at(format!("Unterminated {what} — expected a closing {shown}"), start)
    }

    fn read_quoted_string(&mut self, context: &str) -> SResult<(String, Span)> {
        if !self.is('"') {
            return self.fail(format!("Expected a double-quoted string {context}, found {}", self.describe_here()));
        }
        let start = self.pos;
        self.scan_string()?;
        Ok((crate::lexer::decode_string_escapes(&self.text(start + 1, self.pos - 1)), self.span_from(start)))
    }

    /// The same double-quoted string, read as an ordinary expression slot:
    /// the literal WITH its quotes.
    fn read_string_slot(&mut self, context: &str) -> SResult<ExprSlot> {
        if !self.is('"') {
            return self.fail(format!("Expected a double-quoted string {context}, found {}", self.describe_here()));
        }
        let start = self.pos;
        self.scan_string()?;
        Ok(self.slot(self.text(start, self.pos), self.span_from(start)))
    }

    /// The core raw scanner: advances until one of `stops` appears at top
    /// level — outside ( ) [ ] { } nesting, strings, backtick names, and an
    /// open value-level `IF … END`. The stop is not consumed. Returns the stop
    /// and where meaningful content ended (trailing whitespace and comments
    /// excluded).
    fn scan_balanced(&mut self, options: &Scan) -> SResult<(Stop, usize)> {
        let mut brackets: Vec<(u16, usize, bool)> = Vec::new();
        // An `IF` may span lines; `ELSE IF` continues a chain one END closes,
        // so only an `IF` not after `ELSE` opens a level.
        let mut if_depth = 0usize;
        let mut prev_else = false;
        let mut content_end = self.pos;
        while let Some(c) = self.peek() {
            if brackets.is_empty() && if_depth == 0 && in_set(c, options.stops) {
                return Ok((Some(c), content_end));
            }
            let in_hop = match brackets.last() {
                None => !options.comments,
                Some(&(_, _, hop)) => hop,
            };
            match skip_opaque(self.src.units(), self.pos, in_hop, self.src.len()) {
                Ok(Some(Opaque::Skipped { kind, end })) => {
                    self.pos = end;
                    if kind != OpaqueKind::Comment {
                        content_end = self.pos;
                    }
                    prev_else = false;
                    continue;
                }
                Ok(Some(Opaque::Unterminated { name, start })) => return self.unterminated(name, start),
                Err(TooDeep) => return self.fail(TOO_DEEP),
                Ok(None) => {}
            }
            if is_opener(c) {
                brackets.push((c, self.pos, opens_hop(self.src.units(), self.pos, self.src.len())));
                self.pos += 1;
                content_end = self.pos;
                prev_else = false;
                continue;
            }
            if is_closer(c) {
                let ch = to_string(&[c]);
                let Some((open, offset, _)) = brackets.pop() else {
                    return self.fail(format!("Unbalanced '{ch}' in {}", options.context));
                };
                let want = closer_of(open);
                if c != want {
                    let open_loc = self.loc_at(offset);
                    return self.fail(format!(
                        "Expected '{}' to close the '{}' opened at line {}, col {} — found '{ch}'",
                        to_string(&[want]),
                        to_string(&[open]),
                        open_loc.line,
                        open_loc.col
                    ));
                }
                self.pos += 1;
                content_end = self.pos;
                prev_else = false;
                continue;
            }
            // `?:` is never valid in expression text — it is the write-body
            // marker reached for outside a write body.
            if c == unit('?') && self.is_at(1, ':') && !options.parameter_list {
                return self.fail(self.code(ELVIS_MISUSE_FALLBACK, ELVIS_MISUSE));
            }
            // Identifiers are consumed whole so `IF`/`END` never match inside
            // a longer word (`notify`, `endpoint`).
            if brackets.is_empty() && is_ident_start(c) {
                let word_start = self.pos;
                while self.peek().is_some_and(is_ident_char) {
                    self.pos += 1;
                }
                let word = self.text(word_start, self.pos);
                if word == "IF" {
                    let mut after = self.pos;
                    while self.src.at(after).is_some_and(|u| u == unit(' ') || u == unit('\t')) {
                        after += 1;
                    }
                    if let Some(message) = call_style_if_message(self.src.units(), after) {
                        return self.fail_at(message, word_start);
                    }
                }
                if word == "IF" && !prev_else {
                    if_depth += 1;
                } else if word == "END" && if_depth > 0 {
                    if_depth -= 1;
                }
                prev_else = word == "ELSE";
                content_end = self.pos;
                continue;
            }
            if !is_js_space(c) {
                content_end = self.pos + 1;
                prev_else = false;
            }
            self.pos += 1;
        }
        if let Some(&(open, offset, _)) = brackets.last() {
            return self.fail_at(
                format!(
                    "Unbalanced '{}' — no matching '{}' before end of file",
                    to_string(&[open]),
                    to_string(&[closer_of(open)])
                ),
                offset,
            );
        }
        if options.allow_eof {
            return Ok((None, content_end));
        }
        self.fail(format!("Unexpected end of file in {}", options.context))
    }

    /// Captures a raw expression span (trimmed) for the expression grammar.
    fn read_expr_slot(&mut self, options: Scan) -> SResult<(ExprSlot, Stop)> {
        if options.stops.contains('\n') {
            self.skip_inline_ws();
        } else {
            self.skip_all_ws();
        }
        let start = self.pos;
        let (stop, content_end) = self.scan_balanced(&options)?;
        if content_end <= start {
            return self.fail_at(format!("Expected an expression {}", options.context), start);
        }
        Ok((self.slot(self.text(start, content_end), self.span_between(start, content_end)), stop))
    }

    // ── Statements ──

    fn parse_statement(&mut self) -> SResult<Statement> {
        self.deeper(Self::parse_statement_here)
    }

    fn parse_statement_here(&mut self) -> SResult<Statement> {
        let start = self.pos;
        if self.starts_hop() {
            return Ok(Statement::Block(self.parse_traversal_block_statement()?));
        }
        // A backticked token is always a NAME, never a keyword.
        if self.is('`') {
            let name = self.read_backtick_name()?;
            return self.parse_identifier_led_statement(name, start, true);
        }
        let Some(word) = self.peek_ident() else {
            if self.is('?') || self.is(':') {
                return self.fail(format!(
                    "Unexpected {} — expected a statement. A statement ends at the end of its line, so a conditional 'c ? a : b' continues on the next lines only inside brackets: '(c ? a : b)'.",
                    self.describe_here()
                ));
            }
            return self.fail(format!("Unexpected {} — expected a statement", self.describe_here()));
        };
        if self.at_extract_call() {
            return self.fail_at(
                format!(
                    "An extraction hands back what it found, so it is bound to a name (or returned) — write `found = {word}(content, Shape)`"
                ),
                start,
            );
        }
        // Each of these words claims the statement below, so `link = …` would
        // otherwise fail as a malformed `link` statement, naming its arrow.
        // `fire = …` reads on, for the checker to refuse with every other
        // name called `fire` a file written before 0.17 holds.
        if STATEMENT_KEYWORDS.contains(&word.as_str()) && word != "fire" && self.assigned_after(&word) {
            return self.fail_at(reserved_as_name(&word), start);
        }
        match word.as_str() {
            "import" => return Ok(Statement::Import(self.parse_import()?)),
            "export" => return self.parse_export(),
            "shape" => {
                return self.fail_at(
                    "'shape' is not a statement — a declaration IS the record it describes, so declare it as a node: `node <name> { title: <text>  node <edge name> { … } }`, and type a parameter against it with `<name>`",
                    start,
                );
            }
            "node" => {
                if self.at_node_literal() {
                    return self.fail_at(
                        "a `node { … }` literal builds a record — bind it (`deal = node { … }`) or pass it as an argument. To DECLARE the structure a parameter is checked against, name it: `node <name> { title: <text> }`",
                        start,
                    );
                }
                if self.at_node_declaration() {
                    return Ok(Statement::Shape(self.parse_node_declaration()?));
                }
            }
            "type" => {
                if self.at_type_declaration() {
                    return Ok(Statement::Type(self.parse_type_declaration()?));
                }
            }
            "movement" | "function" => return Ok(Statement::Movement(self.parse_movement(&word)?)),
            "listen" => return Ok(Statement::Listen(self.parse_listen()?)),
            "write" => {
                self.pos += word.len();
                let write = self.parse_write_expression(start)?;
                self.expect_statement_end()?;
                return Ok(Statement::Write(WriteStatement { span: write.span, write }));
            }
            "match" => {
                if self.at_match_keyword() {
                    self.pos += word.len();
                    let r#match = self.parse_match_expression(start)?;
                    self.expect_statement_end()?;
                    return Ok(Statement::Match(MatchStatement { span: r#match.span, r#match }));
                }
            }
            "link" => return Ok(Statement::Link(self.parse_link_statement()?)),
            "edge" => {
                return self.fail_at(
                    "'edge' is not a statement — connect two records with 'link a -[:e]-> b'. In a node declaration, nest the node instead: the nesting IS the edge",
                    start,
                );
            }
            "unlink" => return Ok(Statement::Unlink(self.parse_unlink_statement()?)),
            "delete" => return Ok(Statement::Delete(self.parse_delete_statement()?)),
            "refresh" => return Ok(Statement::Refresh(self.parse_refresh_statement()?)),
            "await" => return Ok(Statement::Await(self.parse_await_statement()?)),
            "return" => return Ok(Statement::Return(self.parse_return_statement()?)),
            "race" | "parallel" => {
                let kind = if word == "race" { CombinatorKind::Race } else { CombinatorKind::Parallel };
                if let Some(combinator) = self.try_parse_combinator_statement(kind, start)? {
                    return Ok(Statement::Combinator(combinator));
                }
            }
            // `all(f, g)` is the join; before it, the
            // name was retired in favour of `parallel`.
            "all" => {
                if let Some(combinator) = self.try_parse_combinator_statement(CombinatorKind::All, start)? {
                    return Ok(Statement::Combinator(combinator));
                }
            }
            "if" => return Ok(Statement::If(self.parse_if()?)),
            "ERROR" => return Ok(Statement::Error(self.parse_error_statement("ERROR")?)),
            // `fail("…")` is `ERROR("…")`: the same statement.
            "fail" if self.followed_by_call("fail") => {
                return Ok(Statement::Error(self.parse_error_statement("fail")?));
            }
            "fire" if self.at_fire_statement() => return Ok(Statement::Fire(self.parse_fire_statement()?)),
            "fire" if !self.fire_read_as_a_name() => return self.fail_at(FIRE_NOT_A_CALL, start),
            "extract" => {
                return self.fail_at("An 'extract' must be bound to a name — write `name = extract from […] { … }`", start);
            }
            "callback" => {
                return self.fail_at(
                    "A 'callback' must be bound to a name — write `cb = callback({ … })`, then use `cb.id` in a button payload (or `cb.url` for a link)",
                    start,
                );
            }
            "else" => return self.fail_at("'else' without a preceding 'if'", start),
            _ => {}
        }

        self.pos += word.len();
        self.parse_identifier_led_statement(word, start, false)
    }

    /// The forms available once a statement's leading NAME has been read —
    /// assignment, call, or rooted traversal block — shared by the bare-word
    /// and backtick-quoted dispatch. `quoted` keeps the retirement notices
    /// keyed to a bare keyword-shaped word only.
    fn parse_identifier_led_statement(&mut self, word: String, start: usize, quoted: bool) -> SResult<Statement> {
        self.skip_inline_ws();
        let type_ = self.read_variable_type(&word)?;
        if type_.is_some() && !(self.is('=') && !self.is_at(1, '=')) {
            return self.fail(format!("Expected '=' after the type of '{word}', found {} — a typed variable is written `{word}: <type> = value`", self.describe_here()));
        }
        if self.is('=') && !self.is_at(1, '=') {
            self.pos += 1;
            let value = self.parse_rvalue()?;
            self.expect_statement_end()?;
            return Ok(Statement::Assign(AssignStatement { name: word, type_, value, span: self.span_from(start) }));
        }
        if self.starts_hop() {
            self.pos = start;
            return Ok(Statement::Block(self.parse_traversal_block_statement()?));
        }
        // A head whose root is an EXPRESSION leads with the same identifier a
        // call does, so the block is tried from the statement's start first.
        let after_word = self.pos;
        self.pos = start;
        if let Some(block) = self.try_parse_traversal_block()? {
            return Ok(Statement::Block(BlockStatement { span: block.span, block }));
        }
        // `web.fetchUrl(u)` run bare: a package's member is one
        // name, and so is a standard namespace's (`Text.upper(x)`), which the
        // checker then reports as a value nothing reads (whose
        // spelling the namespaces are).
        self.pos = start;
        let head = match self.scan_callee() {
            Some((callee, end))
                if callee.split_once('.').is_some_and(|(head, _)| crate::surface::table::NAMESPACES.contains(&head)) =>
            {
                Some((callee, end))
            }
            _ => self.scan_head(),
        };
        self.pos = after_word;
        if !quoted
            && let Some((dotted, end)) = head
            && dotted.contains('.')
        {
            self.pos = end;
            self.skip_inline_ws();
            if self.is('(') {
                return Ok(Statement::Call(self.parse_call_statement(dotted, start)?));
            }
            self.pos = after_word;
        }
        if self.is('(') {
            return Ok(Statement::Call(self.parse_call_statement(word, start)?));
        }
        if self.is('?') && self.is_at(1, ':') {
            return self.fail(self.code(ELVIS_MISUSE_FALLBACK, ELVIS_MISUSE));
        }
        if !quoted {
            if word == "ask" {
                return self.fail_at(ASK_STATEMENT_REPLACED, start);
            }
            if word == "fallback" {
                return self.fail_at(FALLBACK_RUNG_REPLACED, start);
            }
            if word == "sleep" {
                return self.fail_at(SLEEP_STATEMENT_REPLACED, start);
            }
        }
        self.fail(format!(
            "Unexpected {} after '{word}' — expected '=' (binding), '(' (a call), or '-[…]->' (a traversal)",
            self.describe_here()
        ))
    }

    /// After a peeked `ask` in RValue position, is this the RETIRED
    /// ask-statement construction rather than a read of a binding named `ask`?
    fn looks_like_legacy_ask(&mut self) -> bool {
        let save = self.pos;
        self.pos += "ask".len();
        self.skip_inline_ws();
        let legacy = self.is('<') || self.peek_ident().is_some();
        self.pos = save;
        legacy
    }

    fn expect_statement_end(&mut self) -> SResult<()> {
        self.skip_inline_ws();
        // `;` ends a statement just as a newline does.
        if self.is(';') {
            self.pos += 1;
            return Ok(());
        }
        if self.eof() || self.is('\n') || self.is('}') {
            return Ok(());
        }
        self.fail(format!("Unexpected {} — expected the end of the statement", self.describe_here()))
    }

    /// Statements inside `{ … }`; expects and consumes both braces.
    fn parse_block_body(&mut self, context: &str) -> SResult<Vec<Statement>> {
        self.skip_inline_ws();
        let brace_offset = self.pos;
        self.expect("{", &format!("to open {context}"))?;
        let mut body = Vec::new();
        loop {
            self.skip_all_ws();
            if self.eof() {
                return self.fail_at(format!("Expected '}}' to close {context}"), brace_offset);
            }
            if self.is('}') {
                self.pos += 1;
                return Ok(body);
            }
            if self.peek() == Some(ELISION) {
                self.pos += 1;
                continue;
            }
            body.push(self.parse_statement()?);
            body.extend(self.handlers.drain(..).map(Statement::Movement));
        }
    }

    // ── import ──

    fn parse_import(&mut self) -> SResult<ImportStatement> {
        let start = self.pos;
        self.pos += "import".len();
        self.skip_inline_ws();
        self.expect("{", "after 'import'")?;
        let mut names = Vec::new();
        let mut name_spans = Vec::new();
        loop {
            self.skip_all_ws();
            if self.is('}') {
                self.pos += 1;
                break;
            }
            let name_start = self.pos;
            let name = self.read_name("an imported name")?;
            name_spans.push((name_start, self.pos));
            self.skip_all_ws();
            let mut alias = None;
            if self.at_word("as") {
                self.pos += "as".len();
                self.skip_all_ws();
                alias = Some(self.read_name("a local name after 'as'")?);
                self.skip_all_ws();
            }
            names.push(ImportedName { name, alias });
            if self.is(',') {
                self.pos += 1;
                continue;
            }
            if !self.is('}') {
                return self.fail(format!("Expected ',' or '}}' in the import list, found {}", self.describe_here()));
            }
        }
        if names.is_empty() {
            return self.fail_at("The import list is empty", start);
        }
        self.skip_inline_ws();
        self.expect_word("from", "after the import list")?;
        self.skip_inline_ws();
        let source = if self.is('"') {
            let (path, _) = self.read_quoted_string("as the import path")?;
            ImportSource::File { path }
        } else {
            let ns_offset = self.pos;
            let Some(ns) = self.peek_ident() else {
                return self.fail(format!(
                    "Expected an import source — 'adapters', 'credentials', 'plugins', or a \"file path\" — found {}",
                    self.describe_here()
                ));
            };
            if ns != "adapters" && ns != "credentials" && ns != "plugins" {
                return self.fail_at(
                    format!(
                        "Unknown import source '{ns}' — expected 'adapters', 'credentials', 'plugins', or a quoted \"file path\""
                    ),
                    ns_offset,
                );
            }
            self.pos += ns.len();
            if ns == "adapters" {
                for imported in &mut names {
                    if let Some(adapter) = imported.name.strip_prefix(ADAPTER_PACKAGE_PREFIX) {
                        imported.name = adapter.to_string();
                    }
                }
                self.adapters.extend(names.iter().map(|n| n.alias.clone().unwrap_or_else(|| n.name.clone())));
            }
            if ns == "plugins" {
                for (imported, &(start, end)) in names.iter_mut().zip(&name_spans) {
                    self.read_plugin_import(imported, start, end);
                }
                self.plugin_locals.extend(names.iter().map(|n| n.alias.clone().unwrap_or_else(|| n.name.clone())));
            }
            ImportSource::Builtin { namespace: ns }
        };
        self.expect_statement_end()?;
        Ok(ImportStatement { names, source, span: self.span_from(start) })
    }

    /// A plugin imported by its exact camelCase name
    /// (`fetchUrl`, crate::surface::table::plugin_name), read into the import
    /// the older language writes: the catalog's key, under the name as written
    /// (`fetch_url as fetchUrl`). The catalog's key written as the name is
    /// the old spelling, refused with the rewrite, the local name kept.
    fn read_plugin_import(&mut self, imported: &mut ImportedName, start: usize, end: usize) {
        use crate::surface::table::{plugin_key, plugin_name};
        if imported.alias.is_none() && !is_plain_ident(&imported.name) {
            self.refuse_unnamed_import(&imported.name, start, end);
            return;
        }
        if let Some(key) = plugin_key(&imported.name) {
            if key != imported.name {
                let written = std::mem::replace(&mut imported.name, key);
                imported.alias.get_or_insert(written);
            }
            return;
        }
        let name = plugin_name(&imported.name);
        if plugin_key(&name).is_none() {
            return;
        }
        let text = if imported.alias.is_some() { name.clone() } else { format!("{name} as {}", imported.name) };
        self.spelling(format!("the plugin `{}` is imported as `{name}`", imported.name), start, end, vec![(start, end, text)]);
    }

    /// A package's tag (`` `@lf/web` ``) imported without `as`: its members
    /// would be bound under a name nobody can write, so nothing could call
    /// them. The fix names it after the tag's last word; not marked safe, as
    /// that name may already be taken.
    fn refuse_unnamed_import(&self, name: &str, start: usize, end: usize) {
        use crate::surface::{Fix, IMPORT_NEEDS_ALIAS_CODE, SourceEdit, SpellingFinding};
        let local = local_name_for_tag(name);
        let written = self.text(start, end);
        let fix = Fix { edits: vec![SourceEdit { span: self.span_between(end, end), text: format!(" as {local}") }], safe: false };
        crate::surface::report(SpellingFinding {
            code: IMPORT_NEEDS_ALIAS_CODE.into(),
            message: format!(
                "{written} is imported without a name to call it by — a package's members are called through the name after 'as' ({local}.<member>(…)), and {written} is not a name a program can write: write {written} as {local}"
            ),
            span: self.span_between(start, end),
            fix: Some(fix),
            named: None,
            unless_bound: None,
            unsafe_if_bound: Vec::new(),
        });
    }

    // ── Assignment right-hand sides ──

    fn parse_rvalue(&mut self) -> SResult<RValue> {
        self.deeper(Self::parse_rvalue_here)
    }

    fn parse_rvalue_here(&mut self) -> SResult<RValue> {
        self.skip_inline_ws();
        if self.eof() || self.is('\n') {
            return self.fail("Expected a value after '='");
        }
        let start = self.pos;
        let word = self.peek_ident();
        let w = word.as_deref();
        if w == Some("write") {
            self.pos += "write".len();
            return Ok(RValue::Write { write: self.parse_write_expression(start)? });
        }
        if w == Some("match") && self.at_match_keyword() {
            self.pos += "match".len();
            return Ok(RValue::Match { r#match: self.parse_match_expression(start)? });
        }
        if w == Some("link") {
            self.pos += "link".len();
            let link = self.parse_link_expression(start)?;
            if !matches!(link.to, LinkTarget::Match { .. }) {
                return self.fail_at(
                    format!(
                        "A link binds only the record it finds — 'x = link {} -[:{}]-> {{ … }}' binds the match; 'link a -[:e]-> b' connects two records you already hold and binds nothing",
                        link.from, link.edge
                    ),
                    start,
                );
            }
            return Ok(RValue::Link { link });
        }
        if self.at_extract_call() {
            let extract_call = self.parse_extract_call(start)?;
            let end = self.pos;
            self.skip_inline_ws();
            match self.peek() {
                None => {
                    self.pos = end;
                    return Ok(RValue::ExtractCall { extract_call });
                }
                Some(next) if in_set(next, "\n};") => {
                    self.pos = end;
                    return Ok(RValue::ExtractCall { extract_call });
                }
                // More follows the call (`extractOne(…).name`): the value is an
                // expression with the call nested in it.
                Some(_) => self.pos = start,
            }
        } else if w == Some("extract") {
            self.pos += "extract".len();
            return Ok(RValue::Extract { extract: self.parse_extract(start)? });
        }
        if w == Some("ask") && self.looks_like_legacy_ask() {
            return self.fail_at(ASK_STATEMENT_REPLACED, start);
        }
        if w == Some("await") {
            self.pos += "await".len();
            return Ok(RValue::Await { r#await: self.parse_await(start)? });
        }
        if let Some(kind) = w.and_then(|w| self.combinator_named(w)) {
            let save = self.pos;
            self.pos += kind.word().len();
            self.skip_inline_ws();
            if self.is('{') {
                return self.fail_at(self.parallel_block_retired(), start);
            }
            if self.is('(') {
                return Ok(RValue::Combinator { combinator: self.parse_combinator(start, kind)? });
            }
            self.pos = save;
        }
        if w == Some("callback") {
            self.pos += "callback".len();
            return Ok(RValue::Callback { callback: self.parse_callback(start)? });
        }
        self.refuse_named_node_as_value()?;
        if self.at_node_literal() {
            self.pos += "node".len();
            return Ok(RValue::Node { node: self.parse_node_literal(start)? });
        }
        if self.at_graph_literal() {
            return Ok(RValue::Node { node: self.parse_graph_literal(start)? });
        }
        if self.at_lazy() {
            self.pos += "lazy".len();
            return Ok(RValue::Lazy { lazy: self.parse_lazy(start)? });
        }
        // A brace-led value is a dict literal, read by the expression slot —
        // except the RETIRED inline block (`{ … }.binding`), told apart by the
        // `.name` after the closing brace.
        if self.is('{') && self.at_retired_inline_block() {
            return Ok(RValue::InlineBlock { inline_block: self.parse_inline_block(start)? });
        }
        if self.at_closure() {
            return Ok(RValue::Closure { closure: self.parse_closure(start, "\n}")? });
        }
        if let Some(block) = self.try_parse_traversal_block()? {
            return Ok(RValue::Block { block });
        }
        if self.at_word("connect") {
            return Ok(RValue::Construct { construct: self.parse_connect()? });
        }
        if let Some(invocation) = self.try_parse_invocation()? {
            if let RValue::Construct { construct } = &invocation {
                self.refuse_adapter_construction(construct, start);
            }
            return Ok(invocation);
        }
        let (slot, _) = self.read_expr_slot(Scan::new("\n}", "for the value after '='").eof_ok())?;
        Ok(RValue::Expr { expr: slot })
    }

    /// A bound NAMED INVOCATION — `crm = attio(credentials: acme_main)` and
    /// `doc = email_to_doc(m: msg)`, one surface form. An argument the
    /// construction grammar cannot hold proves a call; everything else records
    /// as `construct`.
    fn try_parse_invocation(&mut self) -> SResult<Option<RValue>> {
        if !self.at_named_invocation() {
            if let Some(positional) = self.try_parse_invocation_call("\n};")? {
                return Ok(Some(RValue::Call { call: positional }));
            }
            return Ok(self.try_parse_construction()?.map(|construct| RValue::Construct { construct }));
        }
        let start = self.pos;
        let callee = self.read_callee("the name being called")?;
        self.skip_inline_ws();
        self.pos += 1;
        let args = self.parse_call_args(&callee, start)?;
        let span = self.span_from(start);
        if args.iter().any(|arg| !matches!(arg, CallArg::Expr { name: Some(_), .. })) {
            return Ok(Some(RValue::Call { call: CallStatement { callee, args, expression: None, span } }));
        }
        let plain = args
            .into_iter()
            .filter_map(|arg| match arg {
                CallArg::Expr { name: Some(name), expr } => Some(NamedArg { name, value: expr, is_type: None }),
                _ => None,
            })
            .collect();
        Ok(Some(RValue::Construct { construct: ConstructionCall { callee, args: plain, span, connect: false, own: false } }))
    }

    /// A zero-argument or otherwise unnamed invocation — `go = manual()`. It
    /// BACKTRACKS, so anything that isn't one falls through to the slot.
    fn try_parse_construction(&mut self) -> SResult<Option<ConstructionCall>> {
        let save = self.pos;
        let Some((callee, end)) = self.scan_head() else {
            return Ok(None);
        };
        self.pos = end;
        self.skip_inline_ws();
        if !self.is('(') {
            self.pos = save;
            return Ok(None);
        }
        self.pos += 1;
        let mut args = Vec::new();
        loop {
            self.skip_all_ws();
            if self.eof() {
                self.pos = save;
                return Ok(None);
            }
            if self.is(')') {
                self.pos += 1;
                break;
            }
            let Some(name) = self.peek_ident() else {
                self.pos = save;
                return Ok(None);
            };
            self.pos += name.len();
            self.skip_inline_ws();
            if !self.is(':') {
                self.pos = save;
                return Ok(None);
            }
            self.pos += 1;
            let (slot, stop) = self.read_expr_slot(Scan::new(",)", format!("for the argument '{name}'")))?;
            args.push(NamedArg { name, value: slot, is_type: None });
            if stop == Some(unit(',')) {
                self.pos += 1;
            }
        }
        let end = self.pos;
        self.skip_inline_ws();
        if !self.eof() && !self.is('\n') && !self.is('}') {
            self.pos = save;
            return Ok(None);
        }
        self.pos = end;
        Ok(Some(ConstructionCall { callee, args, span: self.span_between(save, end), connect: false, own: false }))
    }

    // ── Traversal heads and blocks ──

    /// `root-[a:edge]->-[b:other]->` — non-throwing on shape mismatch
    /// (restores position). The root is a NAME where one is written, an
    /// EXPRESSION where what precedes the first hop is anything else.
    fn try_parse_path_head(&mut self) -> SResult<Option<PathHead>> {
        let start = self.pos;
        if let Some((name, end)) = scan_name(self.src.units(), self.pos) {
            self.pos = end;
            self.skip_inline_ws();
            if self.starts_hop() {
                let (hops_raw, hops_at) = self.scan_hop_chain()?;
                return Ok(Some(PathHead { root: Some(PathRoot::Name { name }), hops_raw, hops_at, span: self.span_from(start) }));
            }
            self.pos = start;
        } else if self.starts_hop() {
            let (hops_raw, hops_at) = self.scan_hop_chain()?;
            return Ok(Some(PathHead { root: None, hops_raw, hops_at, span: self.span_from(start) }));
        }
        let Some(expr_end) = self.scan_expression_root_end() else {
            self.pos = start;
            return Ok(None);
        };
        let expr = self.slot(self.text(start, expr_end), self.span_between(start, expr_end));
        self.pos = expr_end;
        self.skip_inline_ws();
        let (hops_raw, hops_at) = self.scan_hop_chain()?;
        Ok(Some(PathHead { root: Some(PathRoot::Expression { expr }), hops_raw, hops_at, span: self.span_from(start) }))
    }

    /// One or more `-[…]->` hops, with `-[` already under the cursor.
    fn scan_hop_chain(&mut self) -> SResult<(String, Loc)> {
        let hops_start = self.pos;
        loop {
            self.scan_hop()?;
            let after_hop = self.pos;
            self.skip_inline_ws();
            if !self.starts_hop() {
                self.pos = after_hop;
                break;
            }
        }
        Ok(self.head_hops(hops_start))
    }

    /// A head's hops, `start` to here, and where they start. Their spellings
    /// are read as a walk's in a slot: a head is the walk an ordinary slot
    /// would hold, its root read apart (a name, or its own slot).
    fn head_hops(&self, start: usize) -> (String, Loc) {
        let (raw, at) = (self.text(start, self.pos), self.loc_at(start));
        for finding in crate::surface::slot_findings(&raw, at) {
            crate::surface::report(finding);
        }
        (raw, at)
    }

    /// Where an EXPRESSION root ends — the offset of the first `-[` that is
    /// not inside a bracket or a literal, or `None` when there is none before
    /// the line ends. Peeks only, and never fails: every caller has another
    /// grammar to fall back to.
    fn scan_expression_root_end(&self) -> Option<usize> {
        let src = self.src.units();
        let mut hops: Vec<bool> = Vec::new();
        let mut i = self.pos;
        while i < src.len() {
            let c = src[i];
            // A head is written on one line, and a comment ends the line's code.
            if c == unit('\n') {
                return None;
            }
            if hops.is_empty() && (c == unit(',') || c == unit(';')) {
                return None;
            }
            match skip_opaque(src, i, hops.last().copied().unwrap_or(false), src.len()) {
                Ok(Some(Opaque::Skipped { kind: OpaqueKind::String | OpaqueKind::Name, end })) => {
                    i = end;
                    continue;
                }
                Ok(Some(_)) | Err(TooDeep) => return None,
                Ok(None) => {}
            }
            if hops.is_empty() && c == unit('-') && src.get(i + 1) == Some(&unit('[')) {
                let end = self.pos + trim_end(&src[self.pos..i]).len();
                return self.is_expression_root(end).then_some(end);
            }
            if is_opener(c) {
                hops.push(opens_hop(src, i, src.len()));
            } else if is_closer(c) {
                // A closer with nothing open belongs to whoever opened it.
                hops.pop()?;
            }
            i += 1;
        }
        None
    }

    /// Is `[pos, end)` a head's EXPRESSION root — a parenthesised expression,
    /// or a name immediately followed by a call, a property or an index? The
    /// SPACE decides it: the formula grammar has no juxtaposition.
    fn is_expression_root(&self, end: usize) -> bool {
        let src = self.src.units();
        if end <= self.pos {
            return false;
        }
        if src[self.pos] == unit('(') {
            return true;
        }
        let Some((_, name_end)) = scan_name(src, self.pos) else {
            return false;
        };
        if name_end >= end {
            return false;
        }
        let next = src.get(name_end).copied();
        next == Some(unit('(')) || next == Some(unit('.')) || next == Some(unit('['))
    }

    /// Consumes one `-[…]->` hop. Comments are off inside the brackets.
    fn scan_hop(&mut self) -> SResult<()> {
        self.expect("-[", "to begin a traversal hop")?;
        self.scan_balanced(&Scan::new("]", "the traversal hop").no_comments())?;
        self.pos += 1;
        self.expect("->", "after ']' to complete the traversal hop")
    }

    fn try_parse_traversal_block(&mut self) -> SResult<Option<TraversalBlock>> {
        let save = self.pos;
        let Some(head) = self.try_parse_path_head()? else {
            return Ok(None);
        };
        self.skip_inline_ws();
        if !self.is('{') {
            self.pos = save;
            return Ok(None);
        }
        let body = self.parse_block_body("the traversal block")?;
        Ok(Some(TraversalBlock { head, body, span: self.span_from(save) }))
    }

    fn parse_traversal_block_statement(&mut self) -> SResult<BlockStatement> {
        let start = self.pos;
        let Some(head) = self.try_parse_path_head()? else {
            return self.fail_at(format!("Expected a traversal head, found {}", self.describe_here()), start);
        };
        let body = self.parse_block_body("the traversal block")?;
        let span = self.span_from(start);
        Ok(BlockStatement { block: TraversalBlock { head, body, span }, span })
    }

    // ── Writes ──

    fn parse_write_expression(&mut self, start: usize) -> SResult<WriteExpression> {
        let target = self.parse_write_target(Finder::Write)?;
        let bind = self.try_parse_bind_clause()?;
        let (unique_by, fields, spreads) = self.parse_write_body(Finder::Write)?;
        let refused = self.try_parse_refusal_handler()?;
        Ok(WriteExpression {
            target,
            unique_by,
            fields,
            spreads: (!spreads.is_empty()).then_some(spreads),
            bind,
            refused,
            span: self.span_from(start),
        })
    }

    /// `else (why) { … }` after a write's closing brace. A bare `else` was
    /// never valid there, so no program that parses today reads differently.
    fn try_parse_refusal_handler(&mut self) -> SResult<Option<RefusalHandler>> {
        let save = self.pos;
        self.skip_all_ws();
        if !self.at_word("else") {
            self.pos = save;
            return Ok(None);
        }
        let start = self.pos;
        self.pos += "else".len();
        self.skip_inline_ws();
        if !self.is('(') {
            return self.fail("Expected '(' and a name after a write's 'else' — 'else (why) { … }' names the refusal it handles");
        }
        self.pos += 1;
        self.skip_inline_ws();
        let name_start = self.pos;
        let Some((name, name_end)) = scan_name(self.src.units(), name_start) else {
            return self.fail("Expected a name for the refusal in 'else (why) { … }'");
        };
        self.pos = name_end;
        let name_span = self.span_from(name_start);
        self.skip_inline_ws();
        self.expect(")", "to close the refusal's name")?;
        let body = self.parse_block_body("the refusal handler")?;
        Ok(Some(RefusalHandler { name, name_span, body, span: self.span_from(start) }))
    }

    /// `match <path> { unique by (…) … }` — after the keyword.
    fn parse_match_expression(&mut self, start: usize) -> SResult<MatchExpression> {
        let target = self.parse_write_target(Finder::Match)?;
        if let WriteTarget::Position { root, span } = &target {
            let held = spell_path_root(root);
            return Err(ParseError {
                message: format!(
                    "'{held}' is already a record — a match FINDS one, from where records are: a hop ('match {held}-[:Edge]-> {{ … }}') or an instance's collection ('match crm-[:companies]-> {{ … }}')"
                ),
                loc: span.start,
            });
        }
        let (unique_by, fields) = self.parse_match_body(Finder::Match)?;
        Ok(MatchExpression { target, unique_by, fields, span: self.span_from(start) })
    }

    /// A match body — a write body whose fields are assertions only.
    fn parse_match_body(&mut self, keyword: Finder) -> SResult<(Vec<UniqueClause>, Vec<FieldEntry>)> {
        let (unique_by, fields, spreads) = self.parse_write_body(keyword)?;
        let finder = if keyword == Finder::Link { "link body" } else { "match" };
        if let Some(spread) = spreads.first() {
            let source = &spread.source;
            return Err(ParseError {
                message: format!(
                    "'...{source}' writes, and a {finder} never writes — list the fields it looks the record up by ('name: {source}.name'), or use 'write' when the record should be created or changed"
                ),
                loc: spread.span.start,
            });
        }
        for field in &fields {
            let Some(semantics) = field.semantics else { continue };
            let op = match semantics {
                FieldWriteMode::Fill => "?:",
                FieldWriteMode::Append => "+:",
                FieldWriteMode::AppendMissing => "+?:",
            };
            let name = &field.name;
            return Err(ParseError {
                message: format!(
                    "'{name} {op}' writes, and a {finder} never writes — its fields are the values it looks the record up by. Use '{name}: …', or 'write' when the record should be created or changed"
                ),
                loc: field.span.start,
            });
        }
        Ok((unique_by, fields))
    }

    /// `match` is CONTEXTUAL: the keyword only where a target follows it on
    /// the same line.
    fn at_match_keyword(&self) -> bool {
        if !self.at_word("match") {
            return false;
        }
        let mut i = self.pos + "match".len();
        let blank = |u: Option<u16>| u == Some(unit(' ')) || u == Some(unit('\t'));
        if !blank(self.src.at(i)) {
            return false;
        }
        while blank(self.src.at(i)) {
            i += 1;
        }
        self.src.at(i) == Some(unit('(')) || scan_name(self.src.units(), i).is_some()
    }

    /// The target a write — or a match — addresses.
    fn parse_write_target(&mut self, keyword: Finder) -> SResult<WriteTarget> {
        let kw = keyword.word();
        self.skip_inline_ws();
        let target_start = self.pos;
        if self.is('(') {
            return self.parse_tuple_write_target(target_start, kw);
        }
        let root = self.parse_write_root(kw)?;
        if self.starts_hop() {
            let hops_start = self.pos;
            loop {
                self.scan_hop()?;
                if !self.starts_hop() {
                    break;
                }
            }
            let (hops_raw, hops_at) = self.head_hops(hops_start);
            // From 5 the walk ends at its last hop, as a block head's does:
            // what follows (a written type, the space before the body) is not
            // its, and a rewrite placed from the walk's end lands in it.
            let hops_end = self.pos;
            let explicit_type = self.try_read_explicit_write_type()?;
            let path = PathHead { root: Some(root), hops_raw, hops_at, span: self.span_between(target_start, hops_end) };
            return Ok(WriteTarget::Linked { path, explicit_type, span: self.span_from(target_start) });
        }
        // A bare name or member path updates the record it holds in place
        // (`write a { … }`, `write m.k { … }`).
        Ok(WriteTarget::Position { root, span: self.span_from(target_start) })
    }

    /// Where a write or a match starts: the record a NAME holds, or the one a
    /// MEMBER PATH reaches (`m.k`, `m.k.inner`), read exactly as `x = m.k`
    /// would bind it. Any other expression is bound to a name first.
    fn parse_write_root(&mut self, kw: &str) -> SResult<PathRoot> {
        let start = self.pos;
        let src = self.src.units();
        let (member, name) = match scan_member_path(src, start) {
            Some((_, end)) => (Some(end), None),
            None => (None, scan_name(src, start)),
        };
        let end = member.or(name.as_ref().map(|&(_, end)| end));
        let Some(end) = end.filter(|&end| !matches!(src.get(end), Some(&c) if c == unit('(') || c == unit('['))) else {
            return self.refuse_write_root_expression(kw);
        };
        self.pos = end;
        if let Some((name, _)) = name {
            return Ok(PathRoot::Name { name });
        }
        Ok(PathRoot::Expression { expr: self.slot(self.text(start, end), self.span_between(start, end)) })
    }

    /// A write's root that is neither a name nor a member path: the repair is
    /// to bind it first. With no expression to name, the target is missing.
    fn refuse_write_root_expression<T>(&mut self, kw: &str) -> SResult<T> {
        let expr_end = match self.scan_expression_root_end() {
            Some(end) => Some(end),
            None => self.scan_write_root_expression_end(),
        };
        if let Some(expr_end) = expr_end {
            return self.fail(format!(
                "A {kw} starts from a record a name or a member path holds ('parent', 'm.k') — bind this one first: 'parent = {}', then '{kw} parent-[:edge]-> {{ … }}' or '{kw} parent {{ … }}'.",
                self.text(self.pos, expr_end)
            ));
        }
        self.fail(format!(
            "Expected a {kw} target after '{kw}' — a linked path like '<instance>-[:edge]->' or 'parent-[:edge]->', or a tuple '(a-[:e]->, b-[:f]->)' — found {}",
            self.describe_here()
        ))
    }

    /// Where a write's EXPRESSION root ends when no hop follows it: a call or
    /// an index on a name (`FIRST(xs)`, `rows[0]`), up to the body's `{`.
    /// Peeks only.
    fn scan_write_root_expression_end(&mut self) -> Option<usize> {
        let save = self.pos;
        let (_, name_end) = scan_name(self.src.units(), save)?;
        if !matches!(self.src.at(name_end), Some(c) if c == unit('(') || c == unit('[')) {
            return None;
        }
        let scanned = self.scan_balanced(&Scan::new("{\n", "the write target"));
        self.pos = save;
        let (_, content_end) = scanned.ok()?;
        (content_end > save).then_some(content_end)
    }

    /// `bind <name>` between the write target and the body. Contextual.
    fn try_parse_bind_clause(&mut self) -> SResult<Option<BindClause>> {
        self.skip_inline_ws();
        if !self.at_word("bind") {
            return Ok(None);
        }
        let bind_start = self.pos;
        self.pos += "bind".len();
        self.skip_inline_ws();
        let name = self.read_name("the counterpart record name after 'bind'")?;
        Ok(Some(BindClause { name, span: self.span_from(bind_start) }))
    }

    /// `(company-[:investments]->, investor-[:investments]->)` — the
    /// tuple-path multi-parent target.
    fn parse_tuple_write_target(&mut self, target_start: usize, kw: &str) -> SResult<WriteTarget> {
        self.expect("(", &format!("to open the tuple {kw} target"))?;
        let mut paths = Vec::new();
        loop {
            self.skip_all_ws();
            if self.is(')') {
                self.pos += 1;
                break;
            }
            let Some(path) = self.try_parse_path_head()? else {
                return self.fail(format!(
                    "Expected a linked path like 'parent-[:edge]->' in the tuple {kw} target, found {}",
                    self.describe_here()
                ));
            };
            let held = match &path.root {
                Some(PathRoot::Name { .. }) => true,
                Some(PathRoot::Expression { expr }) => member_path_binding_name(expr).is_some(),
                None => false,
            };
            if !held {
                return self.fail_at(
                    "Every tuple path starts at a record a name or a member path holds — bind the parent first",
                    target_start,
                );
            }
            paths.push(path);
            self.skip_all_ws();
            if self.is(',') {
                self.pos += 1;
                continue;
            }
            if !self.is(')') {
                return self.fail(format!("Expected ',' or ')' in the tuple {kw} target, found {}", self.describe_here()));
            }
        }
        if paths.len() < 2 {
            return self.fail_at(
                format!(
                    "A tuple {kw} target takes two or more parent paths — for one parent, use the linked form '{kw} parent-[:edge]-> {{ … }}'"
                ),
                target_start,
            );
        }
        self.skip_inline_ws();
        let explicit_type = self.try_read_explicit_write_type()?;
        Ok(WriteTarget::Tuple { paths, explicit_type, span: self.span_from(target_start) })
    }

    /// The optional explicit written type on polymorphic targets —
    /// `write fr-[:related]-><company> { … }`.
    fn try_read_explicit_write_type(&mut self) -> SResult<Option<String>> {
        self.skip_inline_ws();
        if self.is('<') {
            return Ok(Some(self.read_type_marker("for the written type", PLAIN)?.text));
        }
        // `bind` follows the target — leave it for `try_parse_bind_clause`.
        if let Some(bare) = self.peek_ident()
            && bare != "bind"
        {
            return self.fail(format!("Types are written in angle brackets — wrap the type in angle brackets: <{bare}>"));
        }
        Ok(None)
    }

    #[allow(clippy::type_complexity)]
    fn parse_write_body(&mut self, keyword: Finder) -> SResult<(Vec<UniqueClause>, Vec<FieldEntry>, Vec<WriteSpread>)> {
        let kw = keyword.word();
        self.skip_inline_ws();
        let brace_offset = self.pos;
        self.expect("{", &format!("to open the {kw} body"))?;
        let mut unique_by = Vec::new();
        let mut fields = Vec::new();
        let mut spreads = Vec::new();
        loop {
            self.skip_all_ws();
            if self.eof() {
                return self.fail_at(format!("Expected '}}' to close the {kw} body"), brace_offset);
            }
            if self.is('}') {
                self.pos += 1;
                return Ok((unique_by, fields, spreads));
            }
            if self.is(',') {
                self.pos += 1;
                continue;
            }
            let entry_start = self.pos;
            if let Some(spread) = self.try_parse_write_spread()? {
                let source = spread.source.clone();
                spreads.push(spread);
                self.finish_node_entry(&source)?;
                continue;
            }
            if self.at_word("unique") {
                self.pos += "unique".len();
                self.skip_inline_ws();
                self.expect_word("by", "after 'unique'")?;
                self.skip_inline_ws();
                unique_by.push(self.parse_unique_clause(entry_start)?);
                continue;
            }
            let name = self.read_name(&format!("a field name or 'unique by' in the {kw} body"))?;
            self.skip_inline_ws();
            // Longest match first: `+?:` · `+:` · `?:` · `:`.
            let semantics = if self.try_consume("+?:") {
                Some(FieldWriteMode::AppendMissing)
            } else if self.try_consume("+:") {
                Some(FieldWriteMode::Append)
            } else if self.try_consume("?:") {
                Some(FieldWriteMode::Fill)
            } else {
                None
            };
            if semantics.is_none() {
                self.expect(":", &format!("after the field name '{name}'"))?;
            }
            let (slot, stop) = self.read_expr_slot(Scan::new(",\n}", format!("for the field '{name}'")))?;
            let span = Span { start: self.loc_at(entry_start), end: slot.span.end };
            fields.push(FieldEntry { name, value: slot, semantics, span });
            if stop == Some(unit(',')) {
                self.pos += 1;
            }
        }
    }

    /// `...e` / `?...e` at an entry's start — consumes nothing when absent.
    fn try_parse_write_spread(&mut self) -> SResult<Option<WriteSpread>> {
        let start = self.pos;
        let fill = self.starts_with("?...");
        if !fill && !self.starts_with("...") {
            return Ok(None);
        }
        let spelled = if fill { "?..." } else { "..." };
        self.pos += spelled.len();
        if !self.peek().is_some_and(|c| is_ident_start(c) || c == unit('`')) {
            return self.fail(format!(
                "'{spelled}' spreads a record's fields into the write — name the record right after it: '{spelled}e'"
            ));
        }
        let root = self.read_name(&format!("the record to spread after '{spelled}'"))?;
        // `...m.k`: a record held under a key of a map spreads as that record.
        let mut members: Vec<String> = Vec::new();
        while self.is('.') && self.src.at(self.pos + 1).is_some_and(|c| is_ident_start(c) || c == unit('`')) {
            self.pos += 1;
            members.push(self.read_name(&format!("the key to read after '{spelled}{root}.'"))?);
        }
        let (source, path) = if members.is_empty() {
            (root, None)
        } else {
            let spelled_path = std::iter::once(&root).chain(&members).map(|n| spell_name(n)).collect::<Vec<_>>().join(".");
            (spelled_path, Some(SpreadPath { root, members }))
        };
        Ok(Some(WriteSpread { source, path, semantics: fill.then_some(FieldWriteMode::Fill), span: self.span_from(start) }))
    }

    fn parse_unique_clause(&mut self, entry_start: usize) -> SResult<UniqueClause> {
        self.expect("(", "after 'unique by'")?;
        let (slot, _) = self.read_expr_slot(Scan::new(")", "in 'unique by (…)'"))?;
        self.expect(")", "to close 'unique by (…)'")?;
        Ok(UniqueClause { predicate: slot, span: self.span_from(entry_start) })
    }

    // ── Node literals ──

    /// Is a `node { … }` literal next? `node` alone is an ordinary name.
    fn at_node_literal(&mut self) -> bool {
        if !self.at_word("node") {
            return false;
        }
        let save = self.pos;
        self.pos += "node".len();
        self.skip_inline_ws();
        let is_literal = self.is('{');
        self.pos = save;
        is_literal
    }

    /// Is `node <name> { … }` — a NAMED declaration — next? Consumes nothing.
    fn at_node_declaration(&mut self) -> bool {
        if !self.at_word("node") {
            return false;
        }
        let save = self.pos;
        self.pos += "node".len();
        self.skip_inline_ws();
        let mut named = false;
        if self.peek().is_some_and(|c| is_ident_start(c) || c == unit('`')) && self.read_name("a name").is_ok() {
            self.skip_inline_ws();
            if self.at_word("extends") {
                named = true;
            } else if self.is(':') {
                self.pos += 1;
                self.skip_inline_ws();
                named = self.is('"');
            } else {
                named = self.is('{');
            }
        }
        self.pos = save;
        named
    }

    /// A NAMED node where a value is expected: refused by name.
    fn refuse_named_node_as_value(&mut self) -> SResult<()> {
        if !self.at_node_declaration() {
            return Ok(());
        }
        self.fail(
            "a named node DECLARES a structure and belongs at the top level of the file — here, build the record with an anonymous literal: `node { … }`",
        )
    }

    /// Is a NAMED invocation — `f(x: …)` — next? Consumes nothing.
    fn at_named_invocation(&mut self) -> bool {
        let save = self.pos;
        let Some((_, end)) = self.scan_head() else {
            return false;
        };
        self.pos = end;
        self.skip_inline_ws();
        let mut named = false;
        if self.is('(') {
            self.pos += 1;
            self.skip_all_ws();
            if let Some((_, arg_end)) = scan_name(self.src.units(), self.pos) {
                self.pos = arg_end;
                self.skip_inline_ws();
                named = self.is(':');
            }
        }
        self.pos = save;
        named
    }

    /// Is `lazy <traversal>` next? Contextual, like `node`.
    fn at_lazy(&mut self) -> bool {
        if !self.at_word("lazy") {
            return false;
        }
        let save = self.pos;
        self.pos += "lazy".len();
        self.skip_inline_ws();
        let modifies = self.peek().is_some_and(|c| c == unit('-') || c == unit('`') || is_ident_start(c));
        self.pos = save;
        modifies
    }

    /// The deferred traversal, with `lazy` consumed; `start` is the word's.
    fn parse_lazy(&mut self, start: usize) -> SResult<LazyTraversal> {
        self.skip_inline_ws();
        let source_start = self.pos;
        if self.at_word("await") {
            return self.fail_at(LAZY_AWAIT, source_start);
        }
        let Some(head) = self.try_parse_path_head()? else {
            return self.fail_at(
                format!(
                    "Expected a traversal to defer (`lazy crm-[c:Companies]->`) after 'lazy', found {}",
                    self.describe_here()
                ),
                source_start,
            );
        };
        let mapping = self.try_parse_per_item_tail()?;
        Ok(LazyTraversal { head, mapping, span: self.span_from(start) })
    }

    /// The literal's body, with `node` consumed; `start` is the word's.
    fn parse_node_literal(&mut self, start: usize) -> SResult<NodeLiteral> {
        self.deeper(|p| {
            p.skip_inline_ws();
            let brace_offset = p.pos;
            p.expect("{", "to open the node literal")?;
            let mut entries = Vec::new();
            loop {
                p.skip_all_ws();
                if p.eof() {
                    return p.fail_at("Expected '}' to close the node literal", brace_offset);
                }
                if p.is('}') {
                    p.pos += 1;
                    return Ok(NodeLiteral { entries, graph: None, spreads: None, span: p.span_from(start) });
                }
                if p.is(',') {
                    p.pos += 1;
                    continue;
                }
                entries.push(p.parse_node_entry()?);
            }
        })
    }

    /// `name: <value>` — one entry; the value's KIND decides what it declares.
    fn parse_node_entry(&mut self) -> SResult<NodeEntry> {
        let entry_start = self.pos;
        let name = self.read_name("an entry name in the node literal")?;
        self.skip_inline_ws();
        self.expect(":", &format!("after the entry name '{name}'"))?;
        self.skip_inline_ws();

        self.refuse_named_node_as_value()?;
        if self.at_node_literal() {
            let node_start = self.pos;
            self.pos += "node".len();
            let node = self.parse_node_literal(node_start)?;
            self.finish_node_entry(&name)?;
            return Ok(NodeEntry::Nodes { name, nodes: vec![node], span: self.span_from(entry_start) });
        }
        // `[node { … }, …]`, or an ordinary list expression: this backtracks.
        if self.is('[') {
            let save = self.pos;
            if let Some(nodes) = self.try_parse_node_literal_list()? {
                self.finish_node_entry(&name)?;
                return Ok(NodeEntry::Nodes { name, nodes, span: self.span_from(entry_start) });
            }
            self.pos = save;
        }
        // A TYPE — the declared edge. Nothing in the expression grammar opens
        // with `<`.
        if self.is('<') {
            let entry = self.parse_declared_edge_entry(name.clone(), entry_start)?;
            self.finish_node_entry(&name)?;
            return Ok(entry);
        }
        let lazy = self.at_lazy();
        if lazy {
            self.pos += "lazy".len();
            self.skip_inline_ws();
        }
        let save = self.pos;
        if let Some(head) = self.try_parse_path_head()? {
            let mapping = self.try_parse_per_item_tail()?;
            self.finish_node_entry(&name)?;
            return Ok(NodeEntry::Traversal { name, head, lazy, mapping, span: self.span_from(entry_start) });
        }
        self.pos = save;
        self.refuse_non_entry_value(&name, lazy)?;
        let (slot, stop) = self.read_expr_slot(Scan::new(",\n}", format!("for the entry '{name}'")))?;
        if stop == Some(unit(',')) {
            self.pos += 1;
        }
        let span = Span { start: self.loc_at(entry_start), end: slot.span.end };
        Ok(NodeEntry::Value { name, value: slot, span })
    }

    /// `[node { … }, node { … }]` — consumes through `]`, or `None` (the
    /// caller restores the position) for an ordinary list expression.
    fn try_parse_node_literal_list(&mut self) -> SResult<Option<Vec<NodeLiteral>>> {
        self.pos += 1;
        let mut nodes = Vec::new();
        loop {
            self.skip_all_ws();
            if self.eof() {
                return Ok(None);
            }
            if self.is(']') {
                self.pos += 1;
                // An empty `[]` is a list VALUE, not a plural edge.
                return Ok((!nodes.is_empty()).then_some(nodes));
            }
            if self.is(',') {
                self.pos += 1;
                continue;
            }
            if !self.at_node_literal() {
                return Ok(None);
            }
            let node_start = self.pos;
            self.pos += "node".len();
            nodes.push(self.parse_node_literal(node_start)?);
        }
    }

    /// `messages: <slack-[:Channels]->-[:Messages]->>` — the DECLARED edge.
    fn parse_declared_edge_entry(&mut self, name: String, entry_start: usize) -> SResult<NodeEntry> {
        let marker = self.read_type_marker(&format!("for the entry '{name}'"), HOPS)?;
        let sequenced = self.try_parse_entry_ordering(&name)?;
        Ok(NodeEntry::Declared {
            name,
            type_: type_ref_from_marker(marker),
            sequenced,
            span: self.span_from(entry_start),
        })
    }

    /// `messages: <…> order by arrival` — same line only.
    fn try_parse_entry_ordering(&mut self, name: &str) -> SResult<Option<EdgeSequencing>> {
        let save = self.pos;
        self.skip_inline_ws();
        if !self.at_word("order") {
            self.pos = save;
            return Ok(None);
        }
        self.pos += "order".len();
        self.skip_inline_ws();
        if !self.at_word("by") {
            return self.fail(format!(
                "An entry's order is written 'order by' — write '{name}: … order by arrival', found {}",
                self.describe_here()
            ));
        }
        self.pos += "by".len();
        self.skip_inline_ws();
        let sequencing = [EdgeSequencing::Arrival, EdgeSequencing::Document, EdgeSequencing::Chronological]
            .into_iter()
            .find(|known| self.at_word(known.word()));
        let Some(sequencing) = sequencing else {
            return self.fail(format!(
                "'order by' takes one of 'arrival' (the order the links landed), 'document' (the order a source document put them in) or 'chronological' (the order they happened) — found {}",
                self.describe_here()
            ));
        };
        self.pos += sequencing.word().len();
        Ok(Some(sequencing))
    }

    /// After an entry whose value was a literal: the entry ends at a comma, a
    /// newline, or the closing `}`.
    fn finish_node_entry(&mut self, name: &str) -> SResult<()> {
        self.skip_inline_ws();
        if self.is(',') {
            self.pos += 1;
            return Ok(());
        }
        if self.eof() || self.is('\n') || self.is('}') {
            return Ok(());
        }
        self.fail(format!("Expected ',' or a newline after the entry '{name}', found {}", self.describe_here()))
    }

    /// An entry value that is an effect, or a `lazy` with nothing to defer —
    /// refused by NAME.
    fn refuse_non_entry_value(&self, name: &str, saw_lazy: bool) -> SResult<()> {
        let word = self.peek_ident();
        if saw_lazy {
            return self.fail(if word.as_deref() == Some("await") {
                LAZY_AWAIT.to_string()
            } else {
                format!(
                    "'lazy' defers a TRAVERSAL, and the entry '{name}' has none to defer — write 'lazy <source>-[:Edge]->', or drop 'lazy' and give the entry a value"
                )
            });
        }
        if let Some(word) = word
            && NODE_ENTRY_EFFECTS.contains(&word.as_str())
        {
            return self.fail(format!(
                "A node literal only computes — '{word}' acts, and a node's entries can't. Move the '{word}' above the literal and read its result in the entry '{name}'"
            ));
        }
        Ok(())
    }

    /// `files: m-[a:Attachments]-> node { … }` — PER-ITEM synthesis; same
    /// line only.
    fn try_parse_per_item_tail(&mut self) -> SResult<Option<NodeLiteral>> {
        self.skip_inline_ws();
        if !self.at_node_literal() {
            return Ok(None);
        }
        let node_start = self.pos;
        self.pos += "node".len();
        Ok(Some(self.parse_node_literal(node_start)?))
    }

    // ── Graph literals ──

    /// Is `graph { … }` or `graph<Shape> { … }` next? Contextual.
    fn at_graph_literal(&mut self) -> bool {
        if !self.at_word("graph") {
            return false;
        }
        let save = self.pos;
        self.pos += "graph".len();
        self.skip_inline_ws();
        let mut opens = false;
        if self.is('{') {
            opens = true;
        } else if self.is('<') {
            self.pos += 1;
            self.skip_inline_ws();
            if let Some((_, end)) = scan_name(self.src.units(), self.pos) {
                self.pos = end;
                self.skip_inline_ws();
                if self.is('>') {
                    self.pos += 1;
                    self.skip_inline_ws();
                    opens = self.is('{');
                }
            }
        }
        self.pos = save;
        opens
    }

    /// `graph<Shape> { … }` with `graph` at the cursor; `start` is its offset.
    fn parse_graph_literal(&mut self, start: usize) -> SResult<NodeLiteral> {
        self.pos += "graph".len();
        self.skip_inline_ws();
        let mut shape = None;
        if self.is('<') {
            let marker_start = self.pos;
            self.pos += 1;
            self.skip_inline_ws();
            let name = self.read_name("the node declaration inside 'graph<…>'")?;
            self.skip_inline_ws();
            self.expect(">", &format!("to close 'graph<{name}'"))?;
            shape = Some(NamedSpan { name, span: self.span_from(marker_start) });
        }
        self.parse_graph_body(start, GraphForm { shape })
    }

    /// A graph literal's body: a write body's field syntax, read with the
    /// node literal's entry rules; the write body's own words are refused.
    fn parse_graph_body(&mut self, start: usize, form: GraphForm) -> SResult<NodeLiteral> {
        self.deeper(|p| {
            p.skip_inline_ws();
            let brace_offset = p.pos;
            p.expect("{", "to open the graph literal")?;
            let mut entries = Vec::new();
            let mut spreads = Vec::new();
            loop {
                p.skip_all_ws();
                if p.eof() {
                    return p.fail_at("Expected '}' to close the graph literal", brace_offset);
                }
                if p.is('}') {
                    p.pos += 1;
                    return Ok(NodeLiteral {
                        entries,
                        graph: Some(form),
                        spreads: (!spreads.is_empty()).then_some(spreads),
                        span: p.span_from(start),
                    });
                }
                if p.is(',') {
                    p.pos += 1;
                    continue;
                }
                let spread_start = p.pos;
                if let Some(spread) = p.try_parse_write_spread()? {
                    if spread.semantics == Some(FieldWriteMode::Fill) {
                        let source = &spread.source;
                        return p.fail_at(
                            format!(
                                "'?...{source}' fills only the fields that are still empty, and a graph literal starts empty — write '...{source}'"
                            ),
                            spread_start,
                        );
                    }
                    let source = spread.source;
                    spreads.push(MapSpread {
                        source: source.clone(),
                        path: spread.path,
                        after: entries.len(),
                        span: spread.span,
                    });
                    p.finish_node_entry(&source)?;
                    continue;
                }
                if p.at_word("unique") {
                    return p.fail(
                        "'unique by' says how a write finds the record it changes, and a graph literal finds nothing — it builds a new local graph",
                    );
                }
                entries.push(p.parse_graph_entry()?);
            }
        })
    }

    /// `name: <value>` in a graph body.
    fn parse_graph_entry(&mut self) -> SResult<NodeEntry> {
        let entry_start = self.pos;
        let name = self.read_name("a field name in the graph literal")?;
        self.skip_inline_ws();
        for op in ["+?:", "+:", "?:"] {
            if self.starts_with(op) {
                return self.fail(format!(
                    "'{name} {op}' merges into a value already there, and a graph literal starts empty — write '{name}: …'"
                ));
            }
        }
        self.expect(":", &format!("after the field name '{name}'"))?;
        self.skip_inline_ws();

        if self.is('{') {
            let node = self.parse_graph_body(self.pos, GraphForm { shape: None })?;
            self.finish_node_entry(&name)?;
            return Ok(NodeEntry::Nodes { name, nodes: vec![node], span: self.span_from(entry_start) });
        }
        if self.is('[') {
            let save = self.pos;
            if let Some(nodes) = self.try_parse_graph_body_list()? {
                self.finish_node_entry(&name)?;
                return Ok(NodeEntry::Nodes { name, nodes, span: self.span_from(entry_start) });
            }
            self.pos = save;
        }
        self.refuse_in_graph_body(&name)?;
        let save = self.pos;
        if let Some(head) = self.try_parse_path_head()? {
            self.skip_inline_ws();
            let mapping =
                if self.is('{') { Some(self.parse_graph_body(self.pos, GraphForm { shape: None })?) } else { None };
            self.finish_node_entry(&name)?;
            return Ok(NodeEntry::Traversal { name, head, lazy: false, mapping, span: self.span_from(entry_start) });
        }
        self.pos = save;
        self.refuse_non_entry_value(&name, false)?;
        let (slot, stop) = self.read_expr_slot(Scan::new(",\n}", format!("for the field '{name}'")))?;
        if stop == Some(unit(',')) {
            self.pos += 1;
        }
        let span = Span { start: self.loc_at(entry_start), end: slot.span.end };
        Ok(NodeEntry::Value { name, value: slot, span })
    }

    /// `[{ … }, { … }]` — the plural child, or `None` for a list value.
    fn try_parse_graph_body_list(&mut self) -> SResult<Option<Vec<NodeLiteral>>> {
        self.pos += 1;
        let mut nodes = Vec::new();
        loop {
            self.skip_all_ws();
            if self.eof() {
                return Ok(None);
            }
            if self.is(']') {
                self.pos += 1;
                return Ok((!nodes.is_empty()).then_some(nodes));
            }
            if self.is(',') {
                self.pos += 1;
                continue;
            }
            if !self.is('{') {
                return Ok(None);
            }
            nodes.push(self.parse_graph_body(self.pos, GraphForm { shape: None })?);
        }
    }

    /// The node literal's entry spellings, refused inside a graph body.
    fn refuse_in_graph_body(&mut self, name: &str) -> SResult<()> {
        if self.at_node_literal() || self.at_graph_literal() {
            return self.fail(format!(
                "inside a graph literal a child node is written as its body alone — '{name}: {{ … }}'"
            ));
        }
        if self.is('<') {
            return self.fail(format!(
                "'{name}: <…>' declares an empty edge, which is the node literal's spelling — in a graph literal, give the graph a shape ('graph<Shape> {{ … }}') and every child node it declares starts empty"
            ));
        }
        if self.at_lazy() {
            return self.fail(format!(
                "a graph literal's bare walk already holds references to the records, so their fields read live — drop 'lazy'; to put off the walk itself, make it a function ('{name} = () => …') and call it where it is needed"
            ));
        }
        Ok(())
    }

    // ── Calls ──

    fn parse_call_statement(&mut self, callee: String, start: usize) -> SResult<CallStatement> {
        self.pos += 1;
        let args = self.parse_call_args(&callee, start)?;
        let call = self.call_node(callee, args, start);
        self.expect_statement_end()?;
        Ok(call)
    }

    /// The call just read, from `start` to here — with its reading as one
    /// expression when its arguments are positional.
    fn call_node(&self, callee: String, mut args: Vec<CallArg>, start: usize) -> CallStatement {
        let span = self.span_from(start);
        let positional = args.first().is_some_and(|arg| arg.name().is_none());
        let expression = positional.then(|| self.slot(self.text(start, self.pos), span));
        let callee = if self.src.at(start) == Some(unit('`')) { callee } else { self.canonical_call(callee, &mut args) };
        CallStatement { callee, args, expression, span }
    }

    /// A built-in called in its current spelling (`map(xs, f, s)`,
    /// `List.groupBy(xs, f)`, `fail("…")`) reads as the canonical call the older language
    /// writes (`MAP(xs, s, f)`, `GROUPBY(xs, f)`, `ERROR("…")`), as its
    /// expression slot does (crate::surface::canonical), so the call's
    /// structure and its expression agree.
    fn canonical_call(&self, callee: String, args: &mut [CallArg]) -> String {
        use crate::surface::table::{Shape, by_current};
        let Some(row) = by_current(&callee) else { return callee };
        match row.shape {
            // Only by a function key (`try_parse_invocation_call`): `SORTBY`,
            // or a typed sort's (`SORTBY_NUMBER`).
            Shape::SortKey => {
                if args.len() == 3 {
                    args.swap(1, 2);
                }
                return crate::surface::table::keyed_callee(row.canonical).to_string();
            }
            Shape::SettingsLast | Shape::ReduceOrder if args.len() == 3 => args.swap(1, 2),
            Shape::SecondBeforeFunction if args.len() == 4 => args.swap(2, 3),
            Shape::Same | Shape::SettingsLast | Shape::ReduceOrder | Shape::SecondBeforeFunction => {}
            _ => return callee,
        }
        row.canonical.to_string()
    }

    /// A current-spelling built-in whose canonical form the call's structure cannot hold
    /// (`sort`'s key function, `ai`'s settings, `Text.includes` as an
    /// operator): read as an expression, whose slot is rewritten whole. So is
    /// one whose canonical name is a family member (`Date.today` is
    /// `DATE.TODAY`), because the older language reads `DATE.TODAY(…)` as an
    /// expression, never as a call, and only that reading knows the families.
    fn rewritten_whole(&self, callee: &str) -> bool {
        use crate::surface::table::{Shape, by_current};
        by_current(callee).is_some_and(|row| {
                row.canonical.contains('.')
                    || matches!(row.shape, Shape::SortKey | Shape::AiTier | Shape::Contains | Shape::ListIncludes | Shape::JsonStringify)
            })
    }

    /// The name being called at the cursor and where it ends —
    /// also a standard namespace's member (`List.groupBy`) or a plugin
    /// package's (`web.fetchUrl`), one name.
    fn scan_callee(&self) -> Option<(String, usize)> {
        let (name, end) = scan_name(self.src.units(), self.pos)?;
        if !self.is('`')
            && self.src.at(end) == Some(unit('.'))
            && let Some((member, member_end)) = scan_ident(self.src.units(), end + 1)
        {
            let dotted = format!("{name}.{member}");
            if crate::surface::table::by_current(&dotted).is_some() || self.names_plugin_import(&name) {
                return Some((dotted, member_end));
            }
        }
        Some((name, end))
    }

    /// The name at the cursor as a call's head: a package's member as one
    /// name (`web.research`), anything else as `scan_name` reads it. Unlike
    /// `scan_callee` it leaves a standard namespace's member alone, which the
    /// named and the empty call forms never read whole.
    fn scan_head(&self) -> Option<(String, usize)> {
        match self.scan_callee() {
            Some((callee, end)) if callee.split_once('.').is_some_and(|(head, _)| self.names_plugin_import(head)) => Some((callee, end)),
            _ => scan_name(self.src.units(), self.pos),
        }
    }

    /// Whether `head` is a plugin import's local name: one this file imports,
    /// or, where its imports are not in sight, any head no standard namespace
    /// owns.
    fn names_plugin_import(&self, head: &str) -> bool {
        self.plugin_locals.iter().any(|l| l == head) || (self.imports_unseen && !crate::surface::table::NAMESPACES.contains(&head))
    }

    fn read_callee(&mut self, what: &str) -> SResult<String> {
        match self.scan_callee() {
            Some((callee, end)) if callee.contains('.') && !self.is('`') => {
                self.pos = end;
                Ok(callee)
            }
            _ => self.read_name(what),
        }
    }

    /// `node { … }` or `graph<Shape> { … }` where an argument is written.
    fn try_parse_position_literal(&mut self) -> SResult<Option<NodeLiteral>> {
        let start = self.pos;
        if self.at_node_literal() {
            self.pos += "node".len();
            return Ok(Some(self.parse_node_literal(start)?));
        }
        if self.at_graph_literal() {
            return Ok(Some(self.parse_graph_literal(start)?));
        }
        Ok(None)
    }

    /// A call's argument list — all positional or all named — with the
    /// opening `(` consumed; consumes through the closing `)`.
    fn parse_call_args(&mut self, callee: &str, start: usize) -> SResult<Vec<CallArg>> {
        self.deeper(|p| p.parse_call_args_here(callee, start))
    }

    fn parse_call_args_here(&mut self, callee: &str, start: usize) -> SResult<Vec<CallArg>> {
        let mut args: Vec<CallArg> = Vec::new();
        // Each argument's start, its name and where its value starts.
        let mut marks: Vec<(usize, Option<String>, usize)> = Vec::new();
        loop {
            self.skip_all_ws();
            if self.eof() {
                return self.fail_at(format!("Expected ')' to close the call to '{callee}'"), start);
            }
            if self.is(')') {
                self.named_arguments(callee, &marks, self.pos);
                self.pos += 1;
                break;
            }
            let arg_start = self.pos;
            let name = self.read_call_arg_name();
            marks.push((arg_start, name.clone(), self.pos));
            self.refuse_mixed_args(callee, args.first().map(|a| a.name().is_some()), name.as_deref(), arg_start)?;
            // A function written in place and a type: what `MAP` and `MEMBERS`
            // take read for every callee.
            if self.at_closure() {
                let closure = self.parse_closure(self.pos, ",)")?;
                args.push(CallArg::Closure { name, span: closure.span, closure });
                self.end_call_arg("closure")?;
                continue;
            }
            if self.is('<') {
                let type_start = self.pos;
                let marker = self.read_type_marker(
                    "for a type argument — a type you declare (<Thesis>) or another field's option set (<crm-[:companies]->.`funding_stage`>)",
                    FIELD_TAIL,
                )?;
                args.push(CallArg::Type { name, type_: marker.text, span: self.span_from(type_start) });
                self.end_call_arg("type")?;
                continue;
            }
            self.refuse_named_node_as_value()?;
            if let Some(node) = self.try_parse_position_literal()? {
                args.push(CallArg::Node { name, node });
                self.skip_all_ws();
                if self.is(',') {
                    self.pos += 1;
                } else if !self.is(')') {
                    return self.fail(format!("Expected ',' or ')' after the node argument, found {}", self.describe_here()));
                }
                continue;
            }
            if self.at_lazy() {
                let pass = match &name {
                    Some(name) => format!("'{name}: files'"),
                    None => "'files'".to_string(),
                };
                return self.fail(format!(
                    "'lazy' defers a traversal, and an argument takes a value or a position — bind the deferred traversal above ('files = lazy …') and pass {pass}, or hand it through a 'node {{ {}: lazy … }}'",
                    name.as_deref().unwrap_or("files")
                ));
            }
            if self.at_word("write") {
                let write_start = self.pos;
                self.pos += "write".len();
                let write = self.parse_write_expression(write_start)?;
                args.push(CallArg::Write { name, write });
                self.skip_all_ws();
                if self.is(',') {
                    self.pos += 1;
                } else if !self.is(')') {
                    return self.fail(format!(
                        "Expected ',' or ')' after the write argument, found {}",
                        self.describe_here()
                    ));
                }
                continue;
            }
            // A CALL passed on — parsed structurally, because a call's value is
            // a node, and an expression cannot hold one.
            if let Some(nested) = self.try_parse_invocation_call(",)")? {
                args.push(CallArg::Call { name, call: nested });
                self.skip_all_ws();
                if self.is(',') {
                    self.pos += 1;
                }
                continue;
            }
            let which = match &name {
                Some(name) => format!("'{name}'"),
                None => (args.len() + 1).to_string(),
            };
            let (slot, stop) = self.read_expr_slot(Scan::new(",)", format!("for the argument {which} of '{callee}'")))?;
            args.push(CallArg::Expr { name, expr: slot });
            if stop == Some(unit(',')) {
                self.pos += 1;
            }
        }
        Ok(args)
    }

    /// A call passes its arguments by position (design §2.7).
    /// The order is the callee's, which only the checker knows, so a call
    /// with named arguments is a finding without a fix that carries each
    /// argument's text; the checker writes the fix when the callee is a
    /// function it can see, and drops the finding otherwise.
    fn named_arguments(&self, callee: &str, marks: &[(usize, Option<String>, usize)], close: usize) {
        // An adapter's construction has its own rewrite (`connect`).
        if !marks.first().is_some_and(|m| m.1.is_some()) || self.adapters.iter().any(|a| a == callee) {
            return;
        }
        let args = marks
            .iter()
            .enumerate()
            .map(|(i, (_, name, value))| {
                let end = marks.get(i + 1).map_or(close, |next| next.0);
                let text = self.text(*value, end);
                let text = text.trim_end().strip_suffix(',').unwrap_or(text.trim_end()).trim().to_string();
                crate::surface::NamedArg { name: name.clone().unwrap_or_default(), text, at: self.loc_at(*value) }
            })
            .collect();
        let end = (marks[0].0 + 1..=close).rev().find(|&i| !crate::util::utf16::is_js_space(self.src.units()[i - 1])).unwrap_or(close);
        crate::surface::report(crate::surface::SpellingFinding {
            code: crate::surface::SPELLING_CODE.into(),
            message: format!("arguments are passed by position: `{callee}(a, b)`, in the order its parameters are declared; a plugin's settings follow them as one record, `{callee}(a, {{ name: b }})`"),
            span: self.span_between(marks[0].0, end),
            fix: None,
            named: Some(crate::surface::NamedCall { callee: callee.to_string(), args }),
            unless_bound: None,
            unsafe_if_bound: Vec::new(),
        });
    }

    /// A named argument's `<parameter>:` prefix, consumed — or `None`,
    /// consuming nothing, for a positional one.
    fn read_call_arg_name(&mut self) -> Option<String> {
        let (name, end) = scan_name(self.src.units(), self.pos)?;
        let save = self.pos;
        self.pos = end;
        self.skip_inline_ws();
        if self.try_consume(":") {
            self.skip_inline_ws();
            return Some(name);
        }
        self.pos = save;
        None
    }

    /// After an argument read by its own grammar: the `,` that ends it, or
    /// the `)` that closes the call.
    fn end_call_arg(&mut self, what: &str) -> SResult<()> {
        self.skip_all_ws();
        if self.is(',') {
            self.pos += 1;
        } else if !self.is(')') {
            return self.fail(format!("Expected ',' or ')' after the {what} argument, found {}", self.describe_here()));
        }
        Ok(())
    }

    /// One call that mixes positional and named arguments. The message offers the one spelling the checker
    /// accepts, by position, since an all named call is refused as a spelling.
    /// `first_named`: whether the call's first argument was named, once there is one.
    fn refuse_mixed_args(&self, callee: &str, first_named: Option<bool>, name: Option<&str>, at: usize) -> SResult<()> {
        let Some(first_named) = first_named else { return Ok(()) };
        if first_named == name.is_some() {
            return Ok(());
        }
        self.fail_at(
            match name {
                None => format!(
                    "The arguments to '{callee}' are named, and this one isn't — a call passes every argument by position ('{callee}(a, b)'), written without names; a name goes only in a record, '{{ name: value }}', where the callee takes one"
                ),
                Some(name) => format!(
                    "The arguments to '{callee}' are positional, and '{name}:' names this one — a call passes every argument by position ('{callee}(a, b)'), written without names; a name goes only in a record, '{{ name: value }}', where the callee takes one"
                ),
            },
            at,
        )
    }

    /// A whole call written where a value goes, ending where the value does:
    /// at one of `stops`, or at the end of input. Consumes nothing otherwise.
    fn try_parse_invocation_call(&mut self, stops: &str) -> SResult<Option<CallStatement>> {
        if !self.at_named_invocation() && !self.at_positional_invocation() {
            return Ok(None);
        }
        let save = self.pos;
        let callee = self.read_callee("the name being called")?;
        let whole = self.rewritten_whole(&callee);
        if whole && !is_sort(&callee) {
            self.pos = save;
            return Ok(None);
        }
        self.skip_inline_ws();
        self.pos += 1;
        // `sort` by a function key is a call (`SORTBY`, a collection op);
        // any other `sort` is read as its expression.
        let args = match self.parse_call_args(&callee, save) {
            Ok(args) if !whole || sort_by_function(&args) => args,
            Ok(_) | Err(_) if whole => {
                self.pos = save;
                return Ok(None);
            }
            Ok(args) => args,
            Err(e) => return Err(e),
        };
        let call = self.call_node(callee, args, save);
        let end = self.pos;
        self.skip_inline_ws();
        match self.peek() {
            None => {
                self.pos = end;
                Ok(Some(call))
            }
            Some(next) if in_set(next, stops) => {
                self.pos = end;
                Ok(Some(call))
            }
            Some(_) => {
                self.pos = save;
                Ok(None)
            }
        }
    }

    /// Is a POSITIONAL invocation next — `f(a, …)`? A reserved word of the
    /// expression grammar is grammar, not a name, unless backtick-quoted.
    fn at_positional_invocation(&mut self) -> bool {
        let save = self.pos;
        let Some((name, end)) = self.scan_callee() else {
            return false;
        };
        if !self.is('`') && KEYWORDS.contains(&name.to_ascii_uppercase().as_str()) {
            return false;
        }
        self.pos = end;
        self.skip_inline_ws();
        let mut positional = false;
        if self.is('(') {
            self.pos += 1;
            self.skip_all_ws();
            positional = !self.eof() && !self.is(')') && self.read_call_arg_name().is_none();
        }
        self.pos = save;
        positional
    }

    // ── link / edge arrows ──

    fn parse_edge_parts(&mut self) -> SResult<(String, String, String)> {
        self.skip_inline_ws();
        let from = self.read_name("the edge's source — a bound name")?;
        self.refuse_path_or_index_end("unlink")?;
        self.skip_inline_ws();
        self.expect("-[", "to begin the edge arrow '-[:name]->'")?;
        self.expect(":", "after '-[' in the edge arrow")?;
        let edge = self.read_name("the edge name")?;
        self.expect("]", &format!("after the edge name '{edge}'"))?;
        self.expect("->", "to complete the edge arrow")?;
        self.skip_inline_ws();
        let to = self.read_name("the edge's target — a bound name")?;
        self.refuse_path_or_index_end("unlink")?;
        Ok((from, edge, to))
    }

    /// `link` and `unlink` take a bound name on each side; a record reached
    /// by a path or an index has to be bound to a name on a line of its own.
    fn refuse_path_or_index_end(&mut self, verb: &str) -> SResult<()> {
        if self.is('.') || self.is('[') {
            return self.fail(format!(
                "'{verb}' takes a plain name on each side, but found {}. Bind the record to a name on the line before, for example `owner = pick.Owner`, then use `owner`.",
                self.describe_here()
            ));
        }
        Ok(())
    }

    /// After the `link` keyword: `from -[:edge]->`, then a bound name or a
    /// match body. The body form desugars here into the match of the hop.
    fn parse_link_expression(&mut self, start: usize) -> SResult<LinkExpression> {
        self.skip_inline_ws();
        let from_start = self.pos;
        let from = self.read_name("the link's source — a bound name")?;
        self.refuse_path_or_index_end("link")?;
        self.skip_inline_ws();
        let arrow_start = self.pos;
        self.expect("-[", "to begin the link arrow '-[:name]->'")?;
        self.expect(":", "after '-[' in the link arrow")?;
        let edge = self.read_name("the edge name")?;
        self.expect("]", &format!("after the edge name '{edge}'"))?;
        self.expect("->", "to complete the link arrow")?;
        let (hops_raw, hops_at) = self.head_hops(arrow_start);
        let path_span = self.span_from(from_start);
        self.skip_inline_ws();
        let target_start = self.pos;
        let mut explicit_type = None;
        if self.is('<') {
            explicit_type = Some(self.read_type_marker("for the found type", PLAIN)?.text);
        } else if !self.is('{') {
            let Some((name, end)) = scan_name(self.src.units(), self.pos) else {
                return self.fail_at(
                    format!(
                        "Expected a bound handle or a match body '{{ … }}' after the link arrow, found {}",
                        self.describe_here()
                    ),
                    target_start,
                );
            };
            self.pos = end;
            self.refuse_path_or_index_end("link")?;
            self.skip_inline_ws();
            if self.is('{') {
                // `link c -[:e]-> Companies { … }` — a type without brackets.
                return self.fail_at(
                    format!("Types are written in angle brackets — wrap the type in angle brackets: <{name}>"),
                    target_start,
                );
            }
            self.pos = end;
            return Ok(LinkExpression { from, edge, to: LinkTarget::Handle { name }, span: self.span_from(start) });
        }
        let target_span = self.span_from(from_start);
        let body_start = self.pos;
        let (unique_by, fields) = self.parse_match_body(Finder::Link)?;
        let path = PathHead { root: Some(PathRoot::Name { name: from.clone() }), hops_raw, hops_at, span: path_span };
        let implied_identity = unique_by.is_empty() && !fields.is_empty();
        let unique_by =
            if implied_identity { vec![self.link_body_identity(&fields, self.span_from(body_start))] } else { unique_by };
        let r#match = MatchExpression {
            target: WriteTarget::Linked { path, explicit_type, span: target_span },
            unique_by,
            fields,
            span: self.span_from(from_start),
        };
        Ok(LinkExpression { from, edge, to: LinkTarget::Match { r#match: Box::new(r#match), implied_identity }, span: self.span_from(start) })
    }

    /// The identity of a `link` body that names none: all of its fields,
    /// exactly — one clause, an AND over every field it asserts.
    fn link_body_identity(&self, fields: &[FieldEntry], span: Span) -> UniqueClause {
        let raw = fields.iter().map(|field| spell_name(&field.name)).collect::<Vec<_>>().join(", ");
        UniqueClause { predicate: self.slot(raw, span), span }
    }

    fn parse_link_statement(&mut self) -> SResult<LinkStatement> {
        let start = self.pos;
        self.pos += "link".len();
        let link = self.parse_link_expression(start)?;
        self.expect_statement_end()?;
        Ok(LinkStatement { link, span: self.span_from(start) })
    }

    /// `unlink a -[:e]-> b` — the inverse of the bare-handle `link`.
    fn parse_unlink_statement(&mut self) -> SResult<UnlinkStatement> {
        let start = self.pos;
        self.pos += "unlink".len();
        let (from, edge, to) = self.parse_edge_parts()?;
        self.expect_statement_end()?;
        Ok(UnlinkStatement { from, edge, to, span: self.span_from(start) })
    }

    /// `delete <handle>`.
    fn parse_delete_statement(&mut self) -> SResult<DeleteStatement> {
        let start = self.pos;
        self.pos += "delete".len();
        self.skip_inline_ws();
        let name = self.read_name("the handle to delete — a bound name after 'delete'")?;
        self.expect_statement_end()?;
        Ok(DeleteStatement { name, span: self.span_from(start) })
    }

    /// `refresh <handle>`.
    fn parse_refresh_statement(&mut self) -> SResult<RefreshStatement> {
        let start = self.pos;
        self.pos += "refresh".len();
        self.skip_inline_ws();
        let name_start = self.pos;
        let name = self.read_name("the handle to refresh — a bound name after 'refresh'")?;
        let name_span = self.span_from(name_start);
        self.expect_statement_end()?;
        Ok(RefreshStatement { name, name_span, span: self.span_from(start) })
    }

    // ── await ──

    /// `await <head>-[:Edge WHERE …]->`, `await new <head>-[:Edge]->`,
    /// `await sleep(…)`, `await until(…)`, `await race(…)` / `await parallel(…)`;
    /// the retired `await first(…)` reads as the traversal it waits on.
    /// `start` is the keyword's position; `pos` is just past it.
    fn parse_await(&mut self, start: usize) -> SResult<AwaitExpression> {
        self.skip_inline_ws();
        let source_start = self.pos;
        if self.at_word("sleep") {
            let save = self.pos;
            self.pos += "sleep".len();
            self.skip_inline_ws();
            if self.is('(') {
                self.pos += 1;
                self.skip_inline_ws();
                let duration = self.parse_duration()?;
                self.skip_inline_ws();
                self.expect(")", "to close 'await sleep(<duration>)'")?;
                return Ok(AwaitExpression {
                    source: AwaitSource::Sleep { duration, span: self.span_from(source_start) },
                    span: self.span_from(start),
                });
            }
            self.pos = save;
        }
        if self.at_word("until") {
            let save = self.pos;
            self.pos += "until".len();
            self.skip_inline_ws();
            if self.is('(') {
                self.pos += 1;
                self.skip_all_ws();
                if self.is('{') {
                    return self.fail(format!(
                        "an 'until' condition that needs statements is a closure: `{}`",
                        self.code("await until(() => { refresh a; return a.`State` == \"done\" }, every: 5m)", "{}")
                    ));
                }
                let condition = if self.at_closure() {
                    UntilCondition::Closure { closure: self.parse_closure(self.pos, ",)")? }
                } else {
                    let (slot, _) = self.read_expr_slot(Scan::new(",)", "for the 'until' condition"))?;
                    UntilCondition::Expr { expr: slot }
                };
                self.skip_all_ws();
                // The cadence is the only other thing an `until` takes, and it
                // is NAMED.
                let mut every = None;
                if self.is(',') {
                    self.pos += 1;
                    self.skip_all_ws();
                    let arg_start = self.pos;
                    // The cadence is a setting: `{ every: 1h }`.
                    let settings = self.is('{');
                    if settings {
                        self.pos += 1;
                        self.skip_all_ws();
                    }
                    if !self.at_word("every") {
                        return self.fail_at(UNTIL_CADENCE_IS_A_SETTING, arg_start);
                    }
                    self.pos += "every".len();
                    self.skip_inline_ws();
                    self.expect(":", if settings { "after 'every' in 'await until(<condition>, { every: <duration> })'" } else { "after 'every' in 'await until(<condition>, every: <duration>)'" })?;
                    self.skip_inline_ws();
                    every = Some(self.parse_duration()?);
                    self.skip_all_ws();
                    if settings {
                        self.expect("}", "to close 'await until(<condition>, { every: <duration> })'")?;
                        self.skip_all_ws();
                    } else {
                        let end = self.pos;
                        let written = self.text(arg_start, end).trim_end().to_string();
                        let written_end = arg_start + crate::util::form::utf16_len(&written);
                        self.spelling(
                            "`until`'s cadence is a setting: `{ every: … }`",
                            arg_start,
                            written_end,
                            vec![(arg_start, written_end, format!("{{ {written} }}"))],
                        );
                    }
                }
                self.expect(")", "to close 'await until(<condition>, { every: <duration> })'")?;
                return Ok(AwaitExpression {
                    source: AwaitSource::Until { condition, every, span: self.span_from(source_start) },
                    span: self.span_from(start),
                });
            }
            self.pos = save;
        }
        for kind in [CombinatorKind::Race, CombinatorKind::Parallel, CombinatorKind::All] {
            if self.at_word(kind.word()) {
                let save = self.pos;
                self.pos += kind.word().len();
                self.skip_inline_ws();
                if self.is('(') {
                    let combinator = self.parse_combinator(source_start, kind)?;
                    return Ok(AwaitExpression {
                        source: AwaitSource::Combinator { combinator, span: self.span_from(source_start) },
                        span: self.span_from(start),
                    });
                }
                self.pos = save;
            }
        }
        if let Some(head) = self.try_parse_retired_await_first(start)? {
            return Ok(AwaitExpression {
                source: AwaitSource::Traversal { head, span: self.span_from(source_start), arrivals_only: false },
                span: self.span_from(start),
            });
        }
        let arrivals_only = self.try_consume_arrivals_word()?;
        let Some(head) = self.try_parse_path_head()? else {
            return self.fail_at(
                format!(
                    "Expected `await a-[:Response]->`, `await sleep(<duration>)`, or `await until(<condition>)` after 'await', found {}",
                    self.describe_here()
                ),
                source_start,
            );
        };
        Ok(AwaitExpression {
            source: AwaitSource::Traversal { head, span: self.span_from(source_start), arrivals_only },
            span: self.span_from(start),
        })
    }

    /// `await first(<traversal>)` (or `FIRST(…)`), retired in 0.13: the bare
    /// traversal waits for the same one record. `start` is the `await`.
    fn try_parse_retired_await_first(&mut self, start: usize) -> SResult<Option<PathHead>> {
        if !self.at_word("first") && !self.at_word("FIRST") {
            return Ok(None);
        }
        let save = self.pos;
        self.pos += "first".len();
        self.skip_inline_ws();
        if !self.is('(') {
            self.pos = save;
            return Ok(None);
        }
        self.pos += 1;
        self.skip_inline_ws();
        let head_start = self.pos;
        let Some(head) = self.try_parse_path_head()? else {
            return self.fail_at(
                format!("Expected a traversal inside 'await first(…)' (`await first(a-[:Response]->)`), found {}", self.describe_here()),
                save,
            );
        };
        let path = format!("await {}", self.text(head_start, self.pos));
        self.skip_inline_ws();
        self.expect(")", "to close 'await first(<traversal>)'")?;
        self.spelling(
            format!("`await first(…)` is retired in 0.13: write `{path}` — it waits for the same one record"),
            start,
            self.pos,
            vec![(start, self.pos, path)],
        );
        Ok(Some(head))
    }

    /// `new` before a path head: the wait takes only what arrives. A name
    /// called `new` stays a root (`await new-[:Notes]->`), so the word counts
    /// only when whitespace and a whole path head follow it.
    fn try_consume_arrivals_word(&mut self) -> SResult<bool> {
        if !self.at_word(AWAIT_ARRIVALS_WORD) {
            return Ok(false);
        }
        let save = self.pos;
        if self.try_parse_path_head()?.is_some_and(|head| matches!(head.root, Some(PathRoot::Name { .. }))) {
            self.pos = save;
            return Ok(false);
        }
        self.pos = save + AWAIT_ARRIVALS_WORD.len();
        let after_word = self.pos;
        self.skip_inline_ws();
        let head_start = self.pos;
        let arrivals_only = head_start > after_word && self.try_parse_path_head()?.is_some();
        self.pos = if arrivals_only { head_start } else { save };
        Ok(arrivals_only)
    }

    /// The unbound statement form; `parse_await` leaves the terminator to the
    /// caller.
    fn parse_await_statement(&mut self) -> SResult<AwaitStatement> {
        let start = self.pos;
        self.pos += "await".len();
        let r#await = self.parse_await(start)?;
        self.expect_statement_end()?;
        Ok(AwaitStatement { r#await, span: self.span_from(start) })
    }

    // ── the concurrency combinators ──

    /// `race([…])` / `parallel([…])` written as a STATEMENT; `None` when the
    /// word is an ordinary name here.
    fn try_parse_combinator_statement(&mut self, kind: CombinatorKind, start: usize) -> SResult<Option<CombinatorStatement>> {
        let save = self.pos;
        self.pos += kind.word().len();
        self.skip_inline_ws();
        if self.is('{') {
            return self.fail_at(self.parallel_block_retired(), start);
        }
        if !self.is('(') {
            self.pos = save;
            return Ok(None);
        }
        let combinator = self.parse_combinator(start, kind)?;
        self.expect_statement_end()?;
        Ok(Some(CombinatorStatement { combinator, span: self.span_from(start) }))
    }

    /// The combinator a word leading a value names: `race` and `parallel` on
    /// every version, `all`.
    fn combinator_named(&self, word: &str) -> Option<CombinatorKind> {
        match word {
            "race" => Some(CombinatorKind::Race),
            "parallel" => Some(CombinatorKind::Parallel),
            "all" => Some(CombinatorKind::All),
            _ => None,
        }
    }

    fn parallel_block_retired(&self) -> String {
        format!("the `parallel {{ … }}` block was retired: {PARALLEL_AS_ALL}")
    }

    /// `race(<arms>)` / `parallel(<arms>)` / `all(<arms>)`; `pos` is just past
    /// the keyword. The arms are the call's
    /// ARGUMENTS — `race(q, () => { … })`, `all(f, g, { concurrency: 2 })` —
    /// as TypeScript's `Promise.all` takes its promises: a closure is not
    /// data, so there is no list of them to pass. A bracket is still read, so
    /// the checker can refuse it with the rewrite.
    fn parse_combinator(&mut self, start: usize, kind: CombinatorKind) -> SResult<CombinatorExpression> {
        let k = kind.word();
        self.skip_inline_ws();
        self.expect("(", &format!("to open '{k}(…)'"))?;
        self.skip_all_ws();
        if self.is('{') {
            return self.fail_at(RACE_BRANCHES_RETIRED, start);
        }
        if !self.is('[') {
            return self.parse_argument_arms(start, kind);
        }
        let arms = self.parse_literal_arms(kind)?;
        self.skip_all_ws();
        self.expect(")", &format!("to close '{k}([…])'"))?;
        Ok(CombinatorExpression { kind, arms, settings: None, span: self.span_from(start) })
    }

    /// `race(q, () => { … })` / `all(f, g, { concurrency: 2 })`:
    /// each argument an arm — a closure written in place, or a
    /// function's name — and, last, the settings record `all` may be given.
    /// `pos` is just past the `(`.
    fn parse_argument_arms(&mut self, start: usize, kind: CombinatorKind) -> SResult<CombinatorExpression> {
        let k = kind.word();
        let arms_start = self.pos;
        let mut arms = Vec::new();
        let mut settings = None;
        loop {
            self.skip_all_ws();
            if self.eof() {
                return self.fail_at(format!("Expected an arm or ')' to close '{k}(…)'"), start);
            }
            if self.is(')') {
                break;
            }
            if self.is('{') {
                // The settings record — the last argument, as `MAP`'s is the
                // one before its function.
                settings = Some(self.read_expr_slot(Scan::new(",)", format!("for the settings '{k}' runs with")))?.0);
                self.skip_all_ws();
                if self.is(',') {
                    self.pos += 1;
                }
                self.skip_all_ws();
                if !self.is(')') {
                    return self.fail(format!("'{k}' takes its settings last — `{k}(f, g, {{ concurrency: 2 }})`"));
                }
                break;
            }
            arms.push(self.parse_arm(k, "An argument of")?);
            self.skip_all_ws();
            if self.is(',') {
                self.pos += 1;
                continue;
            }
            if self.is(')') {
                break;
            }
            return self.fail(format!("Expected ',' between arms or ')' to close '{k}(…)', found {}", self.describe_here()));
        }
        let arms_span = self.span_from(arms_start);
        self.expect(")", &format!("to close '{k}(…)'"))?;
        if arms.is_empty() {
            return self.fail_at(
                match kind {
                    CombinatorKind::Race => {
                        "A race over no arms can never settle — give it at least one function to run: `race(q, () => { await sleep(4h) })`"
                            .to_string()
                    }
                    CombinatorKind::Parallel | CombinatorKind::All => {
                        format!("'{k}' over no functions runs nothing — give it at least one: `{k}(f, g)`")
                    }
                },
                start,
            );
        }
        Ok(CombinatorExpression { kind, arms: CombinatorArms::Arguments { arms, span: arms_span }, settings, span: self.span_from(start) })
    }

    /// `[f, () => { … }]` — the arms written down.
    fn parse_literal_arms(&mut self, kind: CombinatorKind) -> SResult<CombinatorArms> {
        let k = kind.word();
        let start = self.pos;
        self.pos += 1;
        let mut arms = Vec::new();
        loop {
            self.skip_all_ws();
            if self.eof() {
                return self.fail_at(format!("Expected an arm or ']' to close '{k}([…])'"), start);
            }
            if self.is(']') {
                self.pos += 1;
                break;
            }
            arms.push(self.parse_arm(k, "An arm of")?);
            self.skip_all_ws();
            if self.is(',') {
                self.pos += 1;
                continue;
            }
            if self.is(']') {
                self.pos += 1;
                break;
            }
            return self.fail(format!("Expected ',' between arms or ']' to close, found {}", self.describe_here()));
        }
        if arms.is_empty() {
            return self.fail_at(
                match kind {
                    CombinatorKind::Race => {
                        "A race over no arms can never settle — give it at least one function to run: `await race([q, () => { await sleep(4h) }])`"
                    }
                    CombinatorKind::Parallel | CombinatorKind::All => {
                        "A parallel over no arms runs nothing — give it at least one function: `await parallel([f, g])`"
                    }
                },
                start,
            );
        }
        Ok(CombinatorArms::Literal { arms, span: self.span_from(start) })
    }

    /// A function written where a function VALUE is expected — a closure in
    /// place, or the name of one.
    fn parse_arm(&mut self, what: &str, role: &str) -> SResult<ArmExpression> {
        let start = self.pos;
        if self.at_closure() {
            let closure = self.parse_closure(start, ",)]")?;
            return Ok(ArmExpression::Closure { closure, span: self.span_from(start) });
        }
        if self.is('{') {
            return self.fail_at(
                format!("{role} '{what}' is a FUNCTION, not a block — wrap the statements in a closure: `() => {{ … }}`"),
                start,
            );
        }
        let name = if self.is('`') { Some(self.read_backtick_name()?) } else { self.peek_ident() };
        let Some(name) = name.filter(|name| !name.is_empty()) else {
            return self.fail_at(
                format!(
                    "Expected {} '{what}' — a function's name, or a closure (`() => {{ … }}`) — found {}",
                    role.to_lowercase(),
                    self.describe_here()
                ),
                start,
            );
        };
        // TypeScript advances past the name unless the next character is a
        // backtick — even after a backtick name, which it has already passed.
        // The port keeps the double step.
        let mut name = name;
        if !self.is('`') {
            self.pos += utf16_len(&name);
            // A package's member is bound as the one dotted name its import
            // gives it (`web.ping`), so it is handed by that name.
            if self.is('.')
                && let Some(member) = scan_ident(self.src.units(), self.pos + 1).map(|(member, _)| member)
            {
                self.pos += 1 + utf16_len(&member);
                name = format!("{name}.{member}");
            }
        }
        self.skip_inline_ws();
        if self.is('(') {
            return self.fail_at(
                format!(
                    "'{name}(…)' CALLS the function here; '{what}' is given the function itself, so it can call it. Write '{name}', or wrap the call: `() => {{ {name}(…) }}`"
                ),
                start,
            );
        }
        Ok(ArmExpression::Ref { name, span: self.span_from(start) })
    }

    // ── callback ──

    /// `callback(<subject>)` / `callback(<subject>, { …config… })`.
    fn parse_callback(&mut self, start: usize) -> SResult<CallbackExpression> {
        self.skip_inline_ws();
        self.expect("(", "to open 'callback(…)'")?;
        self.skip_all_ws();
        let subject = self.parse_callback_subject()?;
        self.skip_all_ws();
        let mut config = Vec::new();
        let mut config_span = None;
        if self.is(',') {
            self.pos += 1;
            self.skip_all_ws();
            let config_start = self.pos;
            config = self.parse_callback_config()?;
            config_span = Some(self.span_from(config_start));
            self.skip_all_ws();
        }
        self.expect(")", "to close 'callback(…)'")?;
        Ok(CallbackExpression { subject, config, config_span, span: self.span_from(start) })
    }

    fn parse_callback_subject(&mut self) -> SResult<CallbackSubject> {
        let start = self.pos;
        // `callback()` — an anonymous movement with an empty body.
        if self.is(')') {
            let span = self.span_from(start);
            return Ok(CallbackSubject::Inline {
                closure: ClosureExpression { params: vec![], return_type: None, body: vec![], span },
                span,
            });
        }
        // `callback({ … })` — the closure with its parameter list elided.
        if self.is('{') {
            let body = self.parse_block_body("a callback body")?;
            let span = self.span_from(start);
            return Ok(CallbackSubject::Inline {
                closure: ClosureExpression { params: vec![], return_type: None, body, span },
                span,
            });
        }
        // `callback((d: <date>) => { … })` and body-less `callback((d: <date>))`.
        if self.is('(') {
            let closure_start = self.pos;
            self.pos += 1;
            let params = self.parse_param_list()?;
            self.skip_all_ws();
            if self.is(')') || self.is(',') {
                return Ok(CallbackSubject::Inline {
                    closure: ClosureExpression { params, return_type: None, body: vec![], span: self.span_from(closure_start) },
                    span: self.span_from(start),
                });
            }
            self.expect("=>", "between a callback's parameters and its body")?;
            self.skip_all_ws();
            // `callback(() => f(x))` is the deferred call
            // `callback(f(x))` the older language writes.
            // With parameters, the acting side fills them, and the call is the
            // closure's one statement: `callback((d: <date>) => f(x, d))` is
            // the closure `callback((d: <date>) => { f(x, d) })` the older language
            // write, so the call is checked against what `d` is declared as.
            if !self.is('{') {
                if params.is_empty() {
                    return self.parse_named_callback(start);
                }
                let call_start = self.pos;
                let callee = self.read_callee("the function a callback calls")?;
                self.skip_inline_ws();
                self.expect("(", &format!("to open the call to '{callee}'"))?;
                let args = self.parse_call_args(&callee, call_start)?;
                let call = self.call_node(callee, args, call_start);
                return Ok(CallbackSubject::Inline {
                    closure: ClosureExpression { params, return_type: None, body: vec![Statement::Call(call)], span: self.span_from(closure_start) },
                    span: self.span_from(start),
                });
            }
            let body = self.parse_block_body("a callback body")?;
            return Ok(CallbackSubject::Inline {
                closure: ClosureExpression { params, return_type: None, body, span: self.span_from(closure_start) },
                span: self.span_from(start),
            });
        }
        // `callback(<movementName>)` / `callback(<movementName>(…))`.
        let name_start = self.pos;
        let subject = self.parse_named_callback(start)?;
        // A call written in place (`f(x)`), not a movement's bare name.
        if self.src.at(self.pos - 1) == Some(unit(')')) {
            let call = self.text(name_start, self.pos);
            self.spelling(
                "the retired spelling `callback(f(x))` is written `callback(() => f(x))`",
                name_start,
                self.pos,
                vec![(name_start, self.pos, format!("() => {call}"))],
            );
        }
        Ok(subject)
    }

    /// `<movementName>` or `<movementName>(…)`: the movement a callback runs.
    fn parse_named_callback(&mut self, start: usize) -> SResult<CallbackSubject> {
        let name_start = self.pos;
        let movement = self.read_name("a callback body ('{ … }' or '(<params>) => { … }') or the name of a movement")?;
        let name_span = self.span_from(name_start);
        let mut args = Vec::new();
        if self.is('(') {
            self.pos += 1;
            args = self.parse_call_args(&movement, name_start)?;
        }
        Ok(CallbackSubject::Named { movement, args, name_span, span: self.span_from(start) })
    }

    /// `{ once: FALSE, ttl: 2d }` — read as raw named args; the checker owns
    /// the vocabulary.
    fn parse_callback_config(&mut self) -> SResult<Vec<NamedArg>> {
        let brace_offset = self.pos;
        self.expect("{", "to open a callback's config (e.g. { once: false, ttl: 2d })")?;
        let mut config = Vec::new();
        loop {
            self.skip_all_ws();
            if self.eof() {
                return self.fail_at("Expected '}' to close the callback's config", brace_offset);
            }
            if self.is('}') {
                self.pos += 1;
                return Ok(config);
            }
            if self.is(',') {
                self.pos += 1;
                continue;
            }
            let name = self.read_ident("a callback config key (e.g. 'once', 'ttl')")?;
            self.skip_inline_ws();
            self.expect(":", &format!("after the callback config key '{name}'"))?;
            let (slot, _) = self.read_expr_slot(Scan::new(",}\n", format!("for the callback config '{name}'")))?;
            config.push(NamedArg { name, value: slot, is_type: None });
        }
    }

    // ── return + closures ──

    /// `return <value>` — an ordinary right-hand side.
    fn parse_return_statement(&mut self) -> SResult<ReturnStatement> {
        let start = self.pos;
        self.pos += "return".len();
        self.skip_inline_ws();
        if self.eof() || self.is('\n') || self.is('}') || self.is(';') {
            return self.fail_at(
                "'return' hands a value back — write `return <value>`. A body that hands nothing back simply has no 'return'.",
                start,
            );
        }
        let value = self.parse_rvalue()?;
        self.expect_statement_end()?;
        Ok(ReturnStatement { value, span: self.span_from(start), concise: false })
    }

    /// Is this word immediately CALLED? Restores the position.
    fn followed_by_call(&mut self, word: &str) -> bool {
        let save = self.pos;
        self.pos += utf16_len(word);
        self.skip_inline_ws();
        let called = self.is('(');
        self.pos = save;
        called
    }

    /// Is the parser at `fire Name(`? Restores the position.
    fn at_fire_statement(&mut self) -> bool {
        let save = self.pos;
        self.pos += "fire".len();
        let spaced = self.is(' ') || self.is('\t');
        self.skip_inline_ws();
        let fires = spaced
            && self.peek().is_some_and(|c| is_ident_start(c) || c == unit('`'))
            && self.read_name("a name").is_ok()
            && {
                self.skip_inline_ws();
                self.is('(')
            };
        self.pos = save;
        fires
    }

    /// Is the parser at a statement written before `fire` was reserved, with
    /// a name called `fire`: `fire = …`, `fire(…)`, `fire.x(…)`, or a walk
    /// from it? Read, so the checker can refuse every such name at once.
    fn fire_read_as_a_name(&mut self) -> bool {
        let save = self.pos;
        self.pos += "fire".len();
        let named = self.is('.') || {
            self.skip_inline_ws();
            (self.is('=') && !self.is_at(1, '=')) || self.is('(') || self.starts_hop()
        };
        self.pos = save;
        named
    }

    /// `fire Decide(deal, 2)`.
    fn parse_fire_statement(&mut self) -> SResult<FireStatement> {
        let start = self.pos;
        self.pos += "fire".len();
        self.skip_inline_ws();
        let callee_start = self.pos;
        let callee = self.read_name("a function name")?;
        self.skip_inline_ws();
        let call = self.parse_call_statement(callee, callee_start)?;
        Ok(FireStatement { call, span: self.span_from(start) })
    }

    /// Is the parser at `{ … }.name` — the retired inline block? Found by
    /// scanning to the matching brace; an unbalanced brace is "no".
    fn at_retired_inline_block(&mut self) -> bool {
        let save = self.pos;
        let found = (|| {
            self.pos += 1;
            self.scan_balanced(&Scan::new("}", "a brace-led value"))?;
            self.pos += 1;
            self.skip_inline_ws();
            Ok::<bool, ParseError>(self.is('.'))
        })();
        self.pos = save;
        found.unwrap_or(false)
    }

    /// Is the parser at `(<params>) => {`? The ARROW claims the form, found
    /// by scanning to the matching `)` and looking past it.
    fn at_closure(&mut self) -> bool {
        if !self.is('(') {
            return false;
        }
        let save = self.pos;
        let found = (|| {
            self.pos += 1;
            self.scan_balanced(&Scan::new(")", "a closure's parameter list").parameter_list())?;
            self.pos += 1;
            self.parse_return_annotation()?;
            self.skip_all_ws();
            Ok::<bool, ParseError>(self.is('=') && self.is_at(1, '>'))
        })();
        self.pos = save;
        found.unwrap_or(false)
    }

    /// `(<params>) => { … }` — an anonymous closure; `start` is the `(`.
    fn parse_closure(&mut self, start: usize, stops: &str) -> SResult<ClosureExpression> {
        self.expect("(", "to open the closure parameter list")?;
        let params = self.parse_param_list()?;
        let return_type = self.parse_return_annotation()?;
        self.skip_all_ws();
        self.expect("=>", "between a closure's parameters and its body")?;
        self.skip_all_ws();
        // `(x) => x * 2` is `(x) => { return x * 2 }` with the ceremony elided
        //.
        if !self.is('{') {
            // `(f) => f()` is `(f) => { return f() }`: a body
            // that is one call returns the call, so a callee that waits parks the
            // run as a returned call does — inside an expression it could not.
            // `() => await sleep(1h)` is `() => { return await sleep(1h) }`
            //, as TypeScript's `async () => await x` is — and
            // a retired `await race(…)` there is refused with its rewrite.
            if self.peek_ident().as_deref() == Some("await") {
                let await_start = self.pos;
                self.pos += "await".len();
                let awaited = self.parse_await(await_start)?;
                let body = vec![Statement::Return(ReturnStatement {
                    value: RValue::Await { r#await: awaited },
                    span: self.span_from(await_start),
                    concise: false,
                })];
                return Ok(ClosureExpression { params, return_type, body, span: self.span_from(start) });
            }
            // `() => all(f, g)` / `() => race(f, g)` returns
            // the combinator's answer, as a returned call does.
            if let Some(word) = self.peek_ident()
                && let Some(kind) = self.combinator_named(&word)
            {
                let word_start = self.pos;
                self.pos += kind.word().len();
                self.skip_inline_ws();
                if self.is('(') {
                    let combinator = self.parse_combinator(word_start, kind)?;
                    let body = vec![Statement::Return(ReturnStatement {
                        value: RValue::Combinator { combinator },
                        span: self.span_from(word_start),
                        concise: false,
                    })];
                    return Ok(ClosureExpression { params, return_type, body, span: self.span_from(start) });
                }
                self.pos = word_start;
            }
            if let Some((value, span)) = self.concise_body_call(stops)?
            {
                let body = vec![Statement::Return(ReturnStatement { value, span, concise: true })];
                return Ok(ClosureExpression { params, return_type, body, span: self.span_from(start) });
            }
            let (slot, _) = self.read_expr_slot(Scan::new(stops, "for the closure body"))?;
            let span = slot.span;
            let body = vec![Statement::Return(ReturnStatement { value: RValue::Expr { expr: slot }, span, concise: false })];
            return Ok(ClosureExpression { params, return_type, body, span: self.span_from(start) });
        }
        let body = self.parse_block_body("a closure body")?;
        Ok(ClosureExpression { params, return_type, body, span: self.span_from(start) })
    }

    /// A concise closure body that is ONE call and nothing more, as the value a
    /// `return` would hand back; `None` (consuming nothing) otherwise.
    fn concise_body_call(&mut self, stops: &str) -> SResult<Option<(RValue, Span)>> {
        let save = self.pos;
        if let Some(call) = self.try_parse_invocation_call(stops)? {
            let span = call.span;
            return Ok(Some((RValue::Call { call }, span)));
        }
        // `f()` — no argument to tell a call from a construction, so it is
        // recorded as `x = f()` is, and resolution decides.
        if let Some((name, end)) = scan_name(self.src.units(), self.pos)
            && (self.is('`') || !KEYWORDS.contains(&name.to_ascii_uppercase().as_str()))
        {
            self.pos = end;
            self.skip_inline_ws();
            if self.is('(') {
                self.pos += 1;
                self.skip_all_ws();
                if self.is(')') {
                    self.pos += 1;
                    let span = self.span_from(save);
                    let end = self.pos;
                    self.skip_inline_ws();
                    let at_stop = match self.peek() {
                        None => true,
                        Some(next) => in_set(next, stops),
                    };
                    if at_stop {
                        self.pos = end;
                        let construct = ConstructionCall { callee: name, args: Vec::new(), span, connect: false, own: false };
                        return Ok(Some((RValue::Construct { construct }, span)));
                    }
                }
            }
        }
        self.pos = save;
        Ok(None)
    }

    /// `{ …statements… }.binding` — the RETIRED inline block; `start` is `{`.
    fn parse_inline_block(&mut self, start: usize) -> SResult<InlineBlockExpression> {
        let body = self.parse_block_body("an inline block expression")?;
        self.skip_inline_ws();
        if !self.is('.') {
            return self.fail_at(
                format!(
                    "An inline block expression is read by one of its bindings — write `{{ … }}.name`, found {}",
                    self.describe_here()
                ),
                start,
            );
        }
        self.pos += 1;
        let binding_start = self.pos;
        let binding = self.read_name("a binding name after '{ … }.'")?;
        let binding_span = self.span_from(binding_start);
        Ok(InlineBlockExpression { body, binding, binding_span, span: self.span_from(start) })
    }

    // ── if ──

    fn parse_if(&mut self) -> SResult<IfStatement> {
        let start = self.pos;
        self.pos += "if".len();
        let mut arms = Vec::new();
        let mut else_arm = None;
        let mut arm_start = start;
        loop {
            // The condition runs up to the block's `{` and may wrap lines.
            self.skip_all_ws();
            let condition_start = self.pos;
            let (condition, stop) = self.read_expr_slot(Scan::new("{", "for the 'if' condition"))?;
            if stop != Some(unit('{')) {
                return self.fail("Expected '{' after the 'if' condition");
            }
            let condition_end = condition_start + crate::util::form::utf16_len(&condition.raw);
            let condition = self.condition_in_parens(condition, condition_start, condition_end);
            let body = self.parse_block_body("the 'if' branch")?;
            arms.push(IfArm { condition, body, span: self.span_from(arm_start) });
            let save = self.pos;
            self.skip_all_ws();
            if !self.at_word("else") {
                self.pos = save;
                break;
            }
            let else_start = self.pos;
            self.pos += "else".len();
            self.skip_inline_ws();
            if self.at_word("if") {
                self.pos += "if".len();
                arm_start = else_start;
                continue;
            }
            let body = self.parse_block_body("the 'else' branch")?;
            else_arm = Some(ElseArm { body, span: self.span_from(else_start) });
            break;
        }
        Ok(IfStatement { arms, else_arm, span: self.span_from(start) })
    }

    /// A bare unit-suffixed duration literal; the unit grammar is the checker's.
    fn parse_duration(&mut self) -> SResult<DurationLiteral> {
        let start = self.pos;
        while self.peek().is_some_and(|c| c < 0x80 && (c as u8).is_ascii_alphanumeric()) {
            self.pos += 1;
        }
        let raw = self.text(start, self.pos);
        if !raw.bytes().any(|b| b.is_ascii_digit()) {
            return self.fail_at("Expected a duration literal (e.g. 4h, 2d, 90m, 1h30m)", start);
        }
        Ok(DurationLiteral { raw, span: self.span_from(start) })
    }

    /// `ERROR("message")` as a statement; `fail("message")`.
    fn parse_error_statement(&mut self, word: &str) -> SResult<ErrorStatement> {
        let start = self.pos;
        let message = self.parse_error_call(word)?;
        self.expect_statement_end()?;
        Ok(ErrorStatement { message, span: self.span_from(start) })
    }

    fn parse_error_call(&mut self, word: &str) -> SResult<ExprSlot> {
        let start = self.pos;
        self.expect_word(word, &format!("a '{word}(…)' call"))?;
        if word == "ERROR" {
            self.spelling("the retired spelling `ERROR` is written `fail`", start, self.pos, vec![(start, self.pos, "fail".into())]);
        }
        self.skip_inline_ws();
        self.expect("(", &format!("after '{word}'"))?;
        let (slot, _) = self.read_expr_slot(Scan::new(")", "for the ERROR message"))?;
        self.expect(")", "to close the 'ERROR(…)' message")?;
        Ok(slot)
    }

    // ── node declarations ──

    /// `node doc { … }` — a NAMED node declaration, `node` at the cursor.
    fn parse_node_declaration(&mut self) -> SResult<ShapeDeclaration> {
        let start = self.pos;
        self.pos += "node".len();
        self.skip_inline_ws();
        let name = self.read_name("a name after 'node'")?;
        let base = self.parse_extends_clause(&name)?;
        let root = self.parse_declared_node(&name, start)?;
        Ok(ShapeDeclaration { name, root, extends: base, exported: None, span: self.span_from(start) })
    }

    /// `extends Entry` after a declaration's name. One base.
    fn parse_extends_clause(&mut self, name: &str) -> SResult<Option<NamedSpan>> {
        self.skip_inline_ws();
        if !self.at_word("extends") {
            return Ok(None);
        }
        let start = self.pos;
        self.pos += "extends".len();
        self.skip_inline_ws();
        let base = self.read_name(&format!(
            "the node declaration '{name}' extends, after 'extends' (`node {name} extends Entry {{ … }}`)"
        ))?;
        let span = self.span_from(start);
        self.skip_inline_ws();
        if self.is(',') || self.at_word("extends") {
            return self.fail(format!(
                "'{name}' extends one node declaration — declare the fields '{base}' shares with the other one as a node of their own, and extend that"
            ));
        }
        Ok(Some(NamedSpan { name: base, span }))
    }

    /// Is `type <name> = …` next? Consumes nothing.
    fn at_type_declaration(&mut self) -> bool {
        if !self.at_word("type") {
            return false;
        }
        let save = self.pos;
        self.pos += "type".len();
        self.skip_inline_ws();
        let mut declares = false;
        if self.peek().is_some_and(|c| is_ident_start(c) || c == unit('`')) && self.read_name("a name").is_ok() {
            self.skip_inline_ws();
            declares = self.is('=');
        }
        self.pos = save;
        declares
    }

    /// `type Thesis = <"A" | "B">`, `type Score = <number | null>`: a name
    /// for a declared type, written as a typed variable's is.
    fn parse_type_declaration(&mut self) -> SResult<TypeDeclaration> {
        let start = self.pos;
        self.pos += "type".len();
        self.skip_inline_ws();
        let name = self.read_name("a name after 'type'")?;
        self.skip_inline_ws();
        self.expect("=", &format!("after the declared type '{name}' (`type {name} = <number | null>`)"))?;
        self.skip_inline_ws();
        if !self.is('<') {
            return self.fail(format!("Expected the type '{name}' names, in angle brackets (`type {name} = <number | null>`), found {}", self.describe_here()));
        }
        let type_ = self.read_declared_type(&name, &format!("for the type '{name}' (e.g. <number | null>)"))?;
        self.expect_statement_end()?;
        // The written text choices keep the shape they have always had.
        Ok(match type_ {
            ParamTypeRef::Value(ValueType::Choices { options, .. }) => TypeDeclaration { name, options, type_: None, span: self.span_from(start) },
            type_ => TypeDeclaration { name, options: Vec::new(), type_: Some(type_), span: self.span_from(start) },
        })
    }

    /// One node of a declaration tree: its fields, then its nested children.
    fn parse_declared_node(&mut self, name: &str, start: usize) -> SResult<ShapeNode> {
        self.deeper(|p| p.parse_declared_node_here(name, start))
    }

    fn parse_declared_node_here(&mut self, name: &str, start: usize) -> SResult<ShapeNode> {
        self.skip_inline_ws();
        let mut description = None;
        if self.try_consume(":") {
            self.skip_inline_ws();
            description = Some(self.read_string_slot(&format!("describing the node '{name}'"))?);
            self.skip_inline_ws();
        }
        if self.at_word("extends") {
            return self.fail(match &description {
                Some(description) => format!(
                    "'extends' comes straight after the name, before the node's words — write 'node {name} extends <base>: {} {{ … }}'",
                    description.raw
                ),
                None => "'extends' belongs to a node declared at the top level of the file — a nested node is spelled out where it is nested".to_string(),
            });
        }
        let brace_offset = self.pos;
        self.expect("{", &format!("to open the node '{name}'"))?;
        let mut fields = Vec::new();
        let mut children = Vec::new();
        loop {
            self.skip_all_ws();
            if self.eof() {
                return self.fail_at(format!("Expected '}}' to close the node '{name}'"), brace_offset);
            }
            if self.is('}') {
                self.pos += 1;
                break;
            }
            if self.at_word("edge") {
                return self.fail(format!(
                    "'edge' lines are retired — nest the node inside the one that reaches it, and the nesting IS the edge: 'node {name} {{ … node <edge name> {{ … }} }}'"
                ));
            }
            if self.at_node_literal() {
                return self.fail(format!(
                    "a nested node in the declaration '{name}' is NAMED, and its name is the relationship that reaches it — write 'node <edge name> {{ … }}'"
                ));
            }
            if self.at_word("node") {
                let child_start = self.pos;
                self.pos += "node".len();
                self.skip_inline_ws();
                let child_name = self.read_name("a name after 'node'")?;
                let mut child = self.parse_declared_node(&child_name, child_start)?;
                // `order by arrival` after the child's closing `}`.
                if let Some(sequenced) = self.try_parse_entry_ordering(&child_name)? {
                    child.sequenced = Some(sequenced);
                }
                self.expect_statement_end()?;
                children.push(child);
                continue;
            }
            let field_start = self.pos;
            let field_name = self.read_name("a field name")?;
            self.skip_inline_ws();
            self.expect(":", &format!("after the field name '{field_name}'"))?;
            self.skip_inline_ws();
            let marker =
                self.read_type_marker(&format!("for the field '{field_name}' (e.g. <text>, <number>)"), FIELD_TAIL_NULL)?;
            self.skip_inline_ws();
            let field_description = if self.is('"') {
                Some(self.read_string_slot(&format!("describing the field '{field_name}'"))?)
            } else {
                None
            };
            fields.push(ShapeField {
                name: field_name,
                type_: marker.text,
                nullable: marker.nullable.then_some(true),
                description: field_description,
                span: self.span_from(field_start),
            });
            self.expect_statement_end()?;
        }
        Ok(ShapeNode { name: name.to_string(), description, fields, children, sequenced: None, span: self.span_from(start) })
    }

    // ── export ──

    /// `export movement …` / `export node …`.
    fn parse_export(&mut self) -> SResult<Statement> {
        let start = self.pos;
        self.pos += "export".len();
        self.skip_inline_ws();
        let next = self.peek_ident();
        if let Some(keyword) = next.as_deref()
            && (keyword == "movement" || keyword == "function")
        {
            let mut declaration = self.parse_movement(keyword)?;
            declaration.exported = Some(true);
            declaration.span = self.span_from(start);
            return Ok(Statement::Movement(declaration));
        }
        if next.as_deref() == Some("node") && self.at_node_declaration() {
            let mut declaration = self.parse_node_declaration()?;
            declaration.exported = Some(true);
            declaration.span = self.span_from(start);
            return Ok(Statement::Shape(declaration));
        }
        self.fail_at(
            "'export' marks a declaration as offered to other files — write `export movement <name>(…) { … }` or `export node <name> { … }`",
            start,
        )
    }

    // ── movement ──

    /// `movement <name>(…) { … }` / `function <name>(…) { … }` — one
    /// declaration, two spellings; `keyword` is echoed by the diagnostics.
    fn parse_movement(&mut self, keyword: &str) -> SResult<MovementDeclaration> {
        let start = self.pos;
        if keyword == "movement" {
            self.spelling("a declaration is a `function`", start, start + keyword.len(), vec![(start, start + keyword.len(), "function".into())]);
        }
        self.pos += keyword.len();
        self.skip_inline_ws();
        let name = self.read_name(&format!("a name after '{keyword}'"))?;
        self.skip_inline_ws();
        self.expect("(", &format!("after the {keyword} name '{name}'"))?;
        let params = self.parse_param_list()?;
        let return_type = self.parse_return_annotation()?;
        let body = self.parse_block_body(&format!("the {keyword} '{name}'"))?;
        Ok(MovementDeclaration { name, params, return_type, body, exported: None, listen_handler: false, span: self.span_from(start) })
    }

    /// A typed parameter list with the `(` consumed; through the `)`.
    fn parse_param_list(&mut self) -> SResult<Vec<MovementParam>> {
        let mut params: Vec<MovementParam> = Vec::new();
        loop {
            self.skip_all_ws();
            if self.is(')') {
                self.pos += 1;
                break;
            }
            let param_start = self.pos;
            let param_name = self.read_name("a parameter name")?;
            if let Some(before) = params.last().filter(|p| p.optional) {
                return self.fail_at(
                    only_the_last_optional_message(&before.name, &param_name),
                    param_start,
                );
            }
            self.skip_inline_ws();
            let optional = self.is('?');
            if optional {
                self.pos += 1;
                self.skip_inline_ws();
            }
            // No `: <type>` — the CALLER supplies it; the checker owns the rule.
            if self.is(',') || self.is(')') {
                params.push(MovementParam { name: param_name, type_: None, optional, span: self.span_from(param_start) });
                if self.is(',') {
                    self.pos += 1;
                    continue;
                }
                self.pos += 1;
                break;
            }
            self.expect(":", &format!("after the parameter '{param_name}'"))?;
            self.skip_all_ws();
            let type_ = self.read_param_type(&param_name, None)?;
            params.push(MovementParam { name: param_name, type_: Some(type_), optional, span: self.span_from(param_start) });
            self.skip_all_ws();
            if self.is(',') {
                self.pos += 1;
                continue;
            }
            if !self.is(')') {
                return self.fail(format!("Expected ',' or ')' in the parameter list, found {}", self.describe_here()));
            }
        }
        Ok(params)
    }

    /// A parameter's (or a return's) written type, the opening `<` next.
    pub(crate) fn read_param_type(&mut self, param_name: &str, context: Option<&str>) -> SResult<ParamTypeRef> {
        if let Some(value_type) = self.try_read_value_type_marker(param_name)? {
            return Ok(ParamTypeRef::Value(value_type));
        }
        let context = match context {
            Some(context) => context.to_string(),
            None => format!("for the parameter '{param_name}' (e.g. <inbox-[:message]->>)"),
        };
        let start = self.pos;
        let mut marker = self.read_type_marker(&context, PARAM)?;
        if marker.union_rest.is_empty() {
            return Ok(ParamTypeRef::Name(type_ref_from_marker(marker)));
        }
        let rest = std::mem::take(&mut marker.union_rest);
        let nullable = std::mem::take(&mut marker.nullable).then_some(true);
        let mut members = vec![type_ref_from_marker(marker)];
        members.extend(rest.into_iter().map(type_ref_from_marker));
        Ok(ParamTypeRef::Union(UnionTypeRef { members, nullable, span: self.span_from(start) }))
    }

    /// `s: <Thesis> = …`: a variable's type, written as a parameter's is,
    /// or a field's type borrowed by path (`<crm-[:Company]->.Stage>`), as
    /// an extraction field's may be. Consumes nothing where no `: <` follows.
    fn read_variable_type(&mut self, name: &str) -> SResult<Option<ParamTypeRef>> {
        let save = self.pos;
        if !self.is(':') {
            return Ok(None);
        }
        self.pos += 1;
        self.skip_inline_ws();
        if !self.is('<') {
            self.pos = save;
            return Ok(None);
        }
        let type_ = self.read_declared_type(name, &format!("for the variable '{name}' (e.g. <text>, or a field's type by path, <crm-[:Company]->.Stage>)"))?;
        self.skip_inline_ws();
        Ok(Some(type_))
    }

    /// A typed variable's or a `type`'s written type, the opening `<` next:
    /// a parameter's, or a field's type borrowed by path, its address read
    /// as a record type's walk is.
    fn read_declared_type(&mut self, name: &str, context: &str) -> SResult<ParamTypeRef> {
        if !self.at_borrowed_field_type() {
            return self.read_param_type(name, Some(context));
        }
        let start = self.pos;
        self.pos += 1;
        self.skip_inline_ws();
        let record_start = self.pos;
        let graph = self.read_name("a type name inside '<…>'")?;
        let (hops_raw, position, record, field) = if self.is('.') {
            let root_raw = self.text(record_start, self.pos);
            let record = self.span_from(record_start);
            let Some(field) = self.one_field_after(&graph)? else { return Err(self.retired_dotted_type(&graph, root_raw, start, FIELD_TAIL)) };
            (None, None, record, field)
        } else {
            self.skip_inline_ws();
            let (hops_raw, position) = self.read_type_address_hops(&graph, context, true)?;
            let record = self.span_from(record_start);
            let field = self.read_borrowed_field(&graph, &hops_raw, context)?;
            (Some(hops_raw), position, record, field)
        };
        let written = format!("{graph}{}.{field}", hops_raw.as_deref().unwrap_or_default());
        self.skip_inline_ws();
        let nullable = self.read_null_suffix(&written, true)?;
        self.expect(">", &format!("to close the type '<{written}'"))?;
        Ok(ParamTypeRef::Name(TypeRef {
            graph,
            position,
            hops_raw,
            field: Some(BorrowedField { name: field, record }),
            nullable: nullable.then_some(true),
            span: self.span_from(start),
        }))
    }

    /// At `<root-[:Edge]->.field>`, a field after a longer walk, or a field
    /// of a record type a name is (`<Ops.Name>`): a type borrowed from a
    /// field, which a record type (`<root-[:Edge]->>`) is not. Peeks only.
    fn at_borrowed_field_type(&mut self) -> bool {
        let save = self.pos;
        let borrowed = self.reads_borrowed_field_type();
        self.pos = save;
        borrowed
    }

    fn reads_borrowed_field_type(&mut self) -> bool {
        let Some((_, after_name)) = scan_name(self.src.units(), self.pos + 1) else { return false };
        self.pos = after_name;
        if self.is('.') {
            return true;
        }
        self.skip_inline_ws();
        if !self.starts_hop() {
            return false;
        }
        loop {
            if self.scan_hop().is_err() {
                return false;
            }
            let after_hop = self.pos;
            self.skip_inline_ws();
            if !self.starts_hop() {
                self.pos = after_hop;
                return self.is('.');
            }
        }
    }

    /// `): <number>` — the type a function declares it returns.
    fn parse_return_annotation(&mut self) -> SResult<Option<ParamTypeRef>> {
        let save = self.pos;
        self.skip_inline_ws();
        if !self.is(':') {
            self.pos = save;
            return Ok(None);
        }
        self.pos += 1;
        self.skip_inline_ws();
        if !self.is('<') {
            return self.fail("Expected a return type after ':' — written as a parameter's is, e.g. ': <number>'");
        }
        Ok(Some(self.read_param_type("return", Some("for the return type (e.g. <number>)"))?))
    }

    /// `<text[]>` / `<{ mode: text, owner?: text }>` — a VALUE type written
    /// out in full. Consumes nothing for a plain name or an address.
    fn try_read_value_type_marker(&mut self, param_name: &str) -> SResult<Option<ValueType>> {
        let start = self.pos;
        if self.at_closure_type() {
            let closure = self.read_closure_type(param_name)?;
            return Ok(Some(self.read_list_suffix(closure, start)?));
        }
        if !self.is('<') {
            return Ok(None);
        }
        self.pos += 1;
        self.skip_all_ws();
        self.skip_leading_bar();
        if !self.is('"') && !self.is('{') && !self.is('(') {
            let first_member = self.pos;
            let Some((_, end)) = scan_name(self.src.units(), self.pos) else {
                self.pos = start;
                return Ok(None);
            };
            self.pos = end;
            self.skip_inline_ws();
            let is_list = self.at_list_brackets() || self.at_record_list();
            let is_branded = self.at_brand();
            self.pos = first_member;
            if !is_list && !is_branded {
                self.pos = start;
                return Ok(None);
            }
        }
        let member_start = self.pos;
        let member = self.read_value_type_member(param_name)?;
        let member = self.read_value_null_suffix(member, member_start)?;
        self.skip_all_ws();
        self.expect(">", &format!("to close the type of the parameter '{param_name}'"))?;
        let span = self.span_from(start);
        Ok(Some(match member {
            ValueType::Name { name, .. } => ValueType::Name { name, span },
            ValueType::List { of, .. } => ValueType::List { of, span },
            ValueType::Record { keys, .. } => ValueType::Record { keys, span },
            ValueType::Closure { params, returns, .. } => ValueType::Closure { params, returns, span },
            ValueType::Branded { of, brands, .. } => ValueType::Branded { of, brands, span },
            ValueType::Nullable { of, .. } => ValueType::Nullable { of, span },
            ValueType::Choices { options, .. } => ValueType::Choices { options, span },
            ValueType::RecordOf { of, .. } => ValueType::RecordOf { of, span },
        }))
    }

    /// ` | null` after a written value type: `of`, or absent. A list is
    /// never absent, so it takes none.
    fn read_value_null_suffix(&mut self, member: ValueType, start: usize) -> SResult<ValueType> {
        let mark = self.pos;
        self.skip_all_ws();
        if !self.is('|') {
            self.pos = mark;
            return Ok(member);
        }
        let bar = self.pos;
        self.pos += 1;
        self.skip_all_ws();
        if !self.at_word("null") || matches!(member, ValueType::List { .. } | ValueType::Nullable { .. }) {
            return self.fail_at(value_type_never_null(&member, self.at_word("null")), bar);
        }
        self.pos += "null".len();
        let mark = self.pos;
        self.skip_all_ws();
        if self.is('|') {
            return self.fail("A type takes one '| null' and nothing more: <{ a: number } | null>");
        }
        self.pos = mark;
        Ok(ValueType::Nullable { of: Box::new(member), span: self.span_from(start) })
    }

    /// At `<(…) =>` — a closure type's opening? `<(number | null)[]>` is a
    /// grouping: no `=>` follows its `)`.
    fn at_closure_type(&self) -> bool {
        if !self.is('<') {
            return false;
        }
        let mut offset = 1;
        while self.is_at(offset, ' ') || self.is_at(offset, '\t') {
            offset += 1;
        }
        if !self.is_at(offset, '(') {
            return false;
        }
        let units = self.src.units();
        let Some(close) = matching_paren(units, self.pos + offset) else { return true };
        let after = trim_start(self.src.slice(close + 1, self.src.len()));
        after.starts_with(&[unit('='), unit('>')])
    }

    /// `<(c: <Company>) => <text>>` — a closure type,
    /// TypeScript's `(c: Company) => string`. The parameters are a function's own
    /// parameter list, every one typed; the return is written as a function's
    /// return annotation is. A closure that returns a list is
    /// `<() => <text[]>>`; `<() => <text>>[]` reads (the caller reads the
    /// `[]`), and the checker refuses it — a closure is not data, so there is
    /// no list of them.
    fn read_closure_type(&mut self, param_name: &str) -> SResult<ValueType> {
        let start = self.pos;
        self.pos += 1;
        self.skip_inline_ws();
        self.expect("(", "to open a closure type's parameter list")?;
        let params = self.parse_param_list()?;
        for param in &params {
            if param.type_.is_none() {
                return self.fail_at(
                    format!(
                        "A closure type's parameter '{0}' needs a type — a caller of the closure is checked against it: write '{0}: <text>' (or whatever it takes)",
                        param.name
                    ),
                    start,
                );
            }
        }
        self.skip_inline_ws();
        self.expect("=>", "between a closure type's parameters and its return type (e.g. '<(c: <Company>) => <text>>')")?;
        self.skip_inline_ws();
        if !self.is('<') {
            return self.fail("Expected a closure type's return type after '=>', in angle brackets: '<() => <text>>'");
        }
        let returns = self.read_param_type(param_name, Some("for the return type of a closure type (e.g. '<() => <text>>')"))?;
        self.skip_inline_ws();
        if self.is('[') {
            return self.fail(
                "A closure type's return is written in its own angle brackets, so '[]' here is ambiguous — a closure that returns a list is '<() => <text[]>>'",
            );
        }
        if self.is('|') {
            return self.fail(
                "A closure type cannot say it may be absent — not in this release. A closure that may answer an absent value says so in its return: '<() => <text | null>>'",
            );
        }
        self.expect(">", &format!("to close the closure type of '{param_name}'"))?;
        Ok(ValueType::Closure { params, returns: Box::new(returns), span: self.span_from(start) })
    }

    /// `<…>[]` — the written type as the element of a list, once per `[]`.
    fn read_list_suffix(&mut self, of: ValueType, start: usize) -> SResult<ValueType> {
        let mut member = of;
        loop {
            let save = self.pos;
            self.skip_inline_ws();
            if !self.try_consume("[") {
                self.pos = save;
                return Ok(member);
            }
            self.skip_inline_ws();
            self.expect("]", "to close '[]' — a list type is written '<text>[]'")?;
            member = ValueType::List { of: Box::new(member), span: self.span_from(start) };
        }
    }

    /// One member of a written value type: `text`, `text[]`, `{ k: text }`, …
    fn read_value_type_member(&mut self, param_name: &str) -> SResult<ValueType> {
        self.deeper(|p| p.read_value_type_member_here(param_name))
    }

    fn read_value_type_member_here(&mut self, param_name: &str) -> SResult<ValueType> {
        self.skip_leading_bar();
        let start = self.pos;
        let mut member = if self.is('{') {
            self.read_value_record_type(param_name)?
        } else if self.at_closure_type() {
            self.read_closure_type(param_name)?
        } else if self.is('(') {
            self.read_value_type_group(param_name)?
        } else if self.is('"') {
            return self.read_value_type_choices();
        } else if self.is('<') {
            return self.fail(format!(
                "Inside a type's angle brackets the members are bare type names — write '{param_name}: <{{ key: text }}>', not '<{{ key: <text> }}>'"
            ));
        } else {
            let name = self.read_name(&format!("a type name for the parameter '{param_name}'"))?;
            match self.read_member_address(&name, start, param_name)? {
                Some(reference) => ValueType::RecordOf { of: RecordTypeRef::One(reference), span: self.span_from(start) },
                None => ValueType::Name { name, span: self.span_from(start) },
            }
        };
        loop {
            let save = self.pos;
            self.skip_inline_ws();
            if !self.try_consume("[") {
                self.pos = save;
                break;
            }
            self.skip_inline_ws();
            self.expect("]", "to close '[]' — a list type is written 'text[]'")?;
            member = ValueType::List { of: Box::new(member), span: self.span_from(start) };
        }
        let brands = self.read_brands(param_name)?;
        if !brands.is_empty() {
            member = ValueType::Branded { of: Box::new(member), brands, span: self.span_from(start) };
        }
        Ok(member)
    }

    /// `(number | null)` — TypeScript's grouping: the member it holds, which
    /// may be absent. `(number)` is `number`. `(Co | Note)` is a union of
    /// records, each member a name or an address.
    fn read_value_type_group(&mut self, param_name: &str) -> SResult<ValueType> {
        self.pos += 1;
        self.skip_all_ws();
        let start = self.pos;
        let member = self.read_value_type_member(param_name)?;
        let member = match union_head(&member) {
            Some(first) if self.at_union_bar() => self.read_value_record_union(first, start, param_name)?,
            _ => member,
        };
        let member = self.read_value_null_suffix(member, start)?;
        self.skip_all_ws();
        self.expect(")", "to close the grouping (e.g. '<(number | null)[]>')")?;
        Ok(member)
    }

    /// ` | Note | crm-[:Memo]->` after a grouping's first member: the rest
    /// of a union of records, up to a `| null` the caller reads.
    fn read_value_record_union(&mut self, first: TypeRef, start: usize, param_name: &str) -> SResult<ValueType> {
        let mut members = vec![first];
        loop {
            let mark = self.pos;
            self.skip_all_ws();
            if !self.try_consume("|") {
                self.pos = mark;
                break;
            }
            self.skip_all_ws();
            if self.at_word("null") {
                self.pos = mark;
                break;
            }
            let member_start = self.pos;
            let name = self.read_name(&format!("a record type after '|' for the parameter '{param_name}' (e.g. <(crm-[:Memo]-> | crm-[:Remark]->)[]>)"))?;
            let member = match self.read_member_address(&name, member_start, param_name)? {
                Some(reference) => reference,
                None => TypeRef { graph: name, position: None, hops_raw: None, field: None, nullable: None, span: self.span_from(member_start) },
            };
            members.push(member);
        }
        let span = self.span_from(start);
        Ok(ValueType::RecordOf { of: RecordTypeRef::Union(UnionTypeRef { members, nullable: None, span }), span })
    }

    /// `crm-[:Company]->` inside a value type: the address after `root`,
    /// or none where no hop follows the name.
    fn read_member_address(&mut self, root: &str, start: usize, param_name: &str) -> SResult<Option<TypeRef>> {
        let mark = self.pos;
        self.skip_inline_ws();
        if !self.starts_hop() {
            self.pos = mark;
            return Ok(None);
        }
        let (hops_raw, position) = self.read_type_address_hops(root, &format!("for the parameter '{param_name}'"), true)?;
        Ok(Some(TypeRef { graph: root.to_string(), position, hops_raw: Some(hops_raw), field: None, nullable: None, span: self.span_from(start) }))
    }

    /// At `[]`, spaces allowed inside.
    fn at_list_brackets(&self) -> bool {
        self.is('[') && trim_start(self.src.slice(self.pos + 1, self.src.len())).first() == Some(&unit(']'))
    }

    /// At an address followed by `[]` (`-[:Company]->[]`): a list of
    /// records. Reads nothing; an address that does not read is left to
    /// the record type's reader to refuse as it always has.
    fn at_record_list(&mut self) -> bool {
        let mark = self.pos;
        let is_list = self.starts_hop() && self.read_type_address_hops("", "", true).is_ok() && {
            self.skip_inline_ws();
            self.at_list_brackets()
        };
        self.pos = mark;
        is_list
    }

    /// `"Seed" | "Series A"` — one of the written text choices. A list of
    /// them is written with a grouping, `("Seed" | "Series A")[]`.
    fn read_value_type_choices(&mut self) -> SResult<ValueType> {
        let start = self.pos;
        let mut options = Vec::new();
        loop {
            options.push(self.read_quoted_string("as a text choice (e.g. <\"Seed\" | \"Series A\">)")?.0);
            let end = self.pos;
            self.skip_all_ws();
            if !self.try_consume("|") {
                self.pos = end;
                break;
            }
            self.skip_all_ws();
            if self.at_word("null") {
                self.pos = end;
                break;
            }
            if !self.is('"') {
                return self.fail("Each of a set's choices is written as text: <\"Seed\" | \"Series A\">");
            }
        }
        if self.is('[') {
            return self.fail("A list of text choices is written with a grouping: <(\"Seed\" | \"Series A\")[]>");
        }
        Ok(ValueType::Choices { options, span: self.span_from(start) })
    }

    /// At `&` (and not `&&`) — a brand on the member before it?
    fn at_brand(&self) -> bool {
        self.is('&') && !self.is_at(1, '&')
    }

    /// ` & Brand<"a"> & Brand<"b">` after a member: each brand's name, as
    /// written. None when no `&` follows.
    fn read_brands(&mut self, param_name: &str) -> SResult<Vec<String>> {
        let mut brands = Vec::new();
        loop {
            let save = self.pos;
            self.skip_inline_ws();
            if !self.at_brand() {
                self.pos = save;
                return Ok(brands);
            }
            self.pos += 1;
            self.skip_inline_ws();
            self.expect_word(
                "Brand",
                &format!("after '&' in the type of '{param_name}' — a type is narrowed by a brand: 'text & Brand<\"claim:email/address\">'"),
            )?;
            self.skip_inline_ws();
            self.expect("<", "to open the brand's name (e.g. 'Brand<\"claim:email/address\">')")?;
            self.skip_inline_ws();
            brands.push(self.read_quoted_string("as the brand's name (e.g. 'Brand<\"claim:email/address\">')")?.0);
            self.skip_inline_ws();
            self.expect(">", "to close the brand's name (e.g. 'Brand<\"claim:email/address\">')")?;
        }
    }

    /// `{ mode: text, owner?: text }` — keys separated by ',', ';' or newlines.
    fn read_value_record_type(&mut self, param_name: &str) -> SResult<ValueType> {
        let start = self.pos;
        self.pos += 1;
        let mut keys = Vec::new();
        let mut seen = HashSet::new();
        loop {
            self.skip_all_ws();
            if self.try_consume("}") {
                break;
            }
            if self.eof() {
                return self.fail_at(format!("Expected '}}' to close the record type of '{param_name}'"), start);
            }
            let key_start = self.pos;
            let name = self.read_name(&format!("a key in the record type of '{param_name}'"))?;
            if seen.contains(&name) {
                return self.fail_at(
                    format!("The key '{name}' is written twice in the record type of '{param_name}'"),
                    key_start,
                );
            }
            seen.insert(name.clone());
            self.skip_inline_ws();
            let optional = self.try_consume("?");
            self.skip_inline_ws();
            self.expect(
                ":",
                &format!("after the key '{name}' (e.g. '{name}: text', or '{name}?: text' for a key that may be left out)"),
            )?;
            self.skip_all_ws();
            let type_ = self.read_value_type_member(param_name)?;
            if matches!(type_, ValueType::Nullable { .. }) {
                return self.fail_at(
                    format!("A key that may be left out is written '{name}?: …', not '| null' — in the record type of '{param_name}'"),
                    key_start,
                );
            }
            keys.push(ValueTypeKey { name: name.clone(), type_, optional: optional.then_some(true), span: self.span_from(key_start) });
            self.skip_inline_ws();
            if self.is(',') || self.is(';') {
                self.pos += 1;
            } else if self.is('|') {
                return self.fail(format!(
                    "A key that may be left out is written '{name}?: …', not '| null' — in the record type of '{param_name}'"
                ));
            } else if !self.is('\n') && !self.is('}') {
                return self.fail(format!(
                    "Expected ',' or '}}' in the record type of '{param_name}', found {}",
                    self.describe_here()
                ));
            }
        }
        Ok(ValueType::Record { keys, span: self.span_from(start) })
    }

    // ── listen ──

    /// `listen to <name> { <named-config> } fire <movement>` — config optional.
    /// An inline construction still PARSES so the checker can point at the fix.
    fn parse_listen(&mut self) -> SResult<ListenDeclaration> {
        let start = self.pos;
        self.pos += "listen".len();
        self.skip_inline_ws();
        let mut alias = None;
        if self.at_word("as") {
            self.pos += "as".len();
            self.skip_inline_ws();
            alias = Some(self.read_quoted_string("after `listen as` (e.g. listen as \"Alice's meetings\")")?.0);
            self.skip_inline_ws();
        }
        self.expect_word("to", "after 'listen'")?;
        self.skip_inline_ws();
        if let Some(path) = self.try_parse_listen_path()? {
            let path_end = self.pos;
            let instance = match &path.root {
                Some(PathRoot::Name { name }) => name.clone(),
                _ => String::new(),
            };
            self.skip_inline_ws();
            let landing = if self.is('<') { Some(type_ref_from_marker(self.read_type_marker("for the type of what lands", PLAIN)?)) } else { None };
            let annotation = landing.as_ref().map(|t| format!("<{}>", t.graph)).unwrap_or_default();
            self.skip_inline_ws();
            let written = format!("{instance}{}{annotation}", path.hops_raw);
            if self.is('{') {
                return self.fail(format!(
                    "Expected 'fire' and a function name before the block: write 'listen to {written} fire Name {{ … }}', where Name is the function the block declares"
                ));
            }
            self.expect_word("fire", &format!("after 'listen to {written}'"))?;
            self.skip_inline_ws();
            let movement = self.read_name("a movement name after 'fire'")?;
            self.skip_inline_ws();
            if self.is('{') {
                let param = self.landing_param(&instance, &path, path_end, landing.as_ref());
                let body = self.parse_block_body(&format!("the function '{movement}'"))?;
                let span = self.span_from(start);
                self.handlers.push(MovementDeclaration { name: movement.clone(), params: vec![param], return_type: None, body, exported: None, listen_handler: true, span });
                return Ok(ListenDeclaration { instance, alias, construct: None, config: Vec::new(), path: Some(path), landing, movement, inline: true, span });
            }
            self.expect_statement_end()?;
            return Ok(ListenDeclaration { instance, alias, construct: None, config: Vec::new(), path: Some(path), landing, movement, inline: false, span: self.span_from(start) });
        }
        let instance_start = self.pos;
        let instance = self.read_name("an instance name after 'listen to'")?;
        let mut construct = None;
        if self.is('(') {
            let construct_start = instance_start;
            self.pos += 1;
            let mut args = Vec::new();
            loop {
                self.skip_all_ws();
                if self.eof() {
                    return self.fail_at(format!("Expected ')' to close 'listen to {instance}(…)'"), construct_start);
                }
                if self.is(')') {
                    self.pos += 1;
                    break;
                }
                if self.is(',') {
                    self.pos += 1;
                    continue;
                }
                let arg_name = self.read_ident(&format!("a construction argument of '{instance}'"))?;
                self.skip_inline_ws();
                self.expect(":", &format!("after the construction argument '{arg_name}'"))?;
                let (slot, stop) =
                    self.read_expr_slot(Scan::new(",)", format!("for the construction argument '{arg_name}'")))?;
                args.push(NamedArg { name: arg_name, value: slot, is_type: None });
                if stop == Some(unit(',')) {
                    self.pos += 1;
                }
            }
            construct = Some(ConstructionCall { callee: instance.clone(), args, span: self.span_from(construct_start), connect: false, own: false });
        }
        self.skip_inline_ws();
        let mut config = Vec::new();
        if self.is('{') {
            let brace_offset = self.pos;
            self.pos += 1;
            loop {
                self.skip_all_ws();
                if self.eof() {
                    return self.fail_at("Expected '}' to close the listener config", brace_offset);
                }
                if self.is('}') {
                    self.pos += 1;
                    break;
                }
                if self.is(',') {
                    self.pos += 1;
                    continue;
                }
                let name = self.read_ident("a config key in the listener config")?;
                self.skip_inline_ws();
                self.expect(":", &format!("after the config key '{name}'"))?;
                self.skip_inline_ws();
                // The retired settings form's poll interval, `every:
                // <duration>`: read as written, for the retirement to name.
                if name == "every" {
                    let duration = self.parse_duration()?;
                    config.push(NamedArg { name, value: self.slot(duration.raw, duration.span), is_type: None });
                    self.skip_inline_ws();
                    if self.is(',') {
                        self.pos += 1;
                    }
                    continue;
                }
                if self.is('<') {
                    // A TYPE value — `type: <company>` in a kg listen; the AST
                    // stores the bare spelling.
                    let marker = self.read_type_marker(&format!("for the config key '{name}'"), PLAIN)?;
                    config.push(NamedArg { name, value: self.slot(marker.text, marker.span), is_type: Some(true) });
                    self.skip_inline_ws();
                    if self.is(',') {
                        self.pos += 1;
                    }
                    continue;
                }
                let (slot, stop) = self.read_expr_slot(Scan::new(",\n}", format!("for the config key '{name}'")))?;
                config.push(NamedArg { name, value: slot, is_type: None });
                if stop == Some(unit(',')) {
                    self.pos += 1;
                }
            }
            self.skip_inline_ws();
        }
        self.expect_word(
            "fire",
            &format!("after 'listen to {instance}{}'", if config.is_empty() { "" } else { " { … }" }),
        )?;
        self.skip_inline_ws();
        let movement = self.read_name("a movement name after 'fire'")?;
        self.skip_inline_ws();
        // Nothing lands on a listen with no path, so a block here would have
        // no binder to read.
        if self.is('{') {
            return self.fail(format!(
                "'listen to {instance} … fire {movement}' has no path, so a block after it has nothing landing to read — fire a declared function here, or listen on a path: 'listen to {instance}-[r:Edge]-> fire {movement} {{ … }}'"
            ));
        }
        self.expect_statement_end()?;
        Ok(ListenDeclaration { instance, alias, construct, config, path: None, landing: None, movement, inline: false, span: self.span_from(start) })
    }

    /// The one parameter of a listen's block: what lands, named by the last
    /// hop's binder (`-[s:Scrolls]->`) and typed by the path, or by the type
    /// the listen states for its landing (`<Payment>`). A last hop with no
    /// binder names nothing, so nothing in the block can read what landed.
    fn landing_param(&self, instance: &str, path: &PathHead, path_end: usize, landing: Option<&TypeRef>) -> MovementParam {
        let hops_start = path_end - Utf16::new(&path.hops_raw).len();
        let binder = crate::expr::parse_expression_raw(&format!("x{}", path.hops_raw)).ok().and_then(|tree| match &tree {
            crate::tree::MExpr::Path { hops, .. } => hops.last().and_then(|hop| hop.alias.clone()),
            _ => None,
        });
        let (name, span) = match binder {
            Some(binder) => (binder.text, self.span_between(hops_start + binder.at.start - 1, hops_start + binder.at.end - 1)),
            None => (String::new(), path.span),
        };
        let type_ = match landing {
            Some(stated) => stated.clone(),
            None => TypeRef {
                graph: instance.to_string(),
                position: None,
                hops_raw: Some(path.hops_raw.clone()),
                field: None,
                nullable: None,
                span: path.span,
            },
        };
        MovementParam { name, type_: Some(ParamTypeRef::Name(type_)), optional: false, span }
    }

    /// `listen to <traversal>`: a head with hops off a name (or off nothing,
    /// for the checker to refuse). A name with no hop is the settings form,
    /// with or without its `{ … }`.
    fn try_parse_listen_path(&mut self) -> SResult<Option<PathHead>> {
        let start = self.pos;
        match self.try_parse_path_head()? {
            Some(head) if !head.hops_raw.is_empty() && !matches!(head.root, Some(PathRoot::Expression { .. })) => Ok(Some(head)),
            _ => {
                self.pos = start;
                Ok(None)
            }
        }
    }

    // ── extract(content, Shape, config) and extractOne(…) ──

    /// The extraction call next, if one is — in any
    /// letter case.
    fn extract_call_ahead(&mut self) -> Option<(String, ExtractCallFinds)> {
        let word = self.peek_ident()?;
        if !self.followed_by_call(&word) {
            return None;
        }
        match word.to_ascii_lowercase().as_str() {
            "extract" => Some((word, ExtractCallFinds::Each)),
            "extractone" => Some((word, ExtractCallFinds::One)),
            _ => None,
        }
    }

    fn at_extract_call(&mut self) -> bool {
        self.extract_call_ahead().is_some()
    }

    /// `extract(content, Shape[, { … }])` or `extractOne(…)`.
    fn parse_extract_call(&mut self, start: usize) -> SResult<ExtractCallExpression> {
        let Some((word, finds)) = self.extract_call_ahead() else {
            return self.fail(format!("Expected 'extract(…)' or 'extractOne(…)', found {}", self.describe_here()));
        };
        self.pos += word.len();
        self.skip_inline_ws();
        self.expect("(", &format!("to open '{word}(…)'"))?;
        let usage = format!("{word}(<content>, <Shape>) or {word}(<content>, <Shape>, {{ tier: 'careful' }})");
        let (content, stop) = self.read_expr_slot(Scan::new(",)", format!("for the content '{word}' reads")))?;
        if stop != Some(unit(',')) {
            return self.fail(format!("'{word}' takes {usage} — the shape is missing"));
        }
        self.pos += 1;
        self.skip_all_ws();
        let shape = self.parse_extract_call_shape()?;
        self.skip_all_ws();
        let mut config = None;
        if self.is(',') {
            self.pos += 1;
            config = Some(self.read_expr_slot(Scan::new(",)", format!("for the settings '{word}' runs with")))?.0);
            self.skip_all_ws();
            if self.is(',') {
                return self.fail(format!("'{word}' takes {usage} — nothing follows the settings"));
            }
        }
        self.skip_all_ws();
        self.expect(")", &format!("to close '{word}(…)'"))?;
        Ok(ExtractCallExpression { finds, content, shape, config, span: self.span_from(start) })
    }

    /// The shape argument: a declaration's NAME, or the declaration written in
    /// place; anything else is COMPUTED, kept so the checker can refuse it.
    fn parse_extract_call_shape(&mut self) -> SResult<ExtractCallShape> {
        let start = self.pos;
        if self.at_node_literal() {
            return self.fail(
                "'node { … }' builds a record — its strings are values, not descriptions — so it is not a shape. Write the declaration with its header (`extract(content, node Company: \"each company named\" { name: \"…\" })`), or declare it and pass its name",
            );
        }
        if self.at_graph_literal() {
            return self.fail(
                "'graph { … }' builds a local graph value, and 'extract' takes a SHAPE — pass a node declaration's name (`extract(content, Company)`), or write the declaration in place (`node Company: \"…\" { … }`)",
            );
        }
        if self.at_node_declaration() {
            let declaration = self.parse_node_declaration()?;
            let span = declaration.span;
            return Ok(ExtractCallShape::Inline { declaration: Box::new(declaration), span });
        }
        if self.is('<') {
            return self.fail(
                "the shape is a node declaration passed by its name, without the type brackets — `extract(content, Company)`",
            );
        }
        if let Some((name, end)) = scan_name(self.src.units(), self.pos) {
            let save = self.pos;
            self.pos = end;
            self.skip_all_ws();
            if self.is(',') || self.is(')') {
                return Ok(ExtractCallShape::Named { name, span: self.span_between(start, end) });
            }
            self.pos = save;
        }
        let (slot, _) = self.read_expr_slot(Scan::new(",)", "for the shape 'extract' fills"))?;
        Ok(ExtractCallShape::Computed { span: slot.span, expr: slot })
    }

    // ── extract ──

    fn parse_extract(&mut self, start: usize) -> SResult<ExtractExpression> {
        self.skip_inline_ws();
        // `extract "thorough" from […]` — the optional tier, read verbatim.
        let mut tier = None;
        if self.is('"') {
            tier = Some(self.read_quoted_string("as the extract's tier")?.0);
            self.skip_inline_ws();
        }
        self.expect_word("from", "after 'extract'")?;
        self.skip_inline_ws();
        let bracket_offset = self.pos;
        self.expect("[", "after 'extract from'")?;
        let mut from = Vec::new();
        loop {
            self.skip_all_ws();
            if self.is(']') {
                self.pos += 1;
                break;
            }
            let (slot, stop) = self.read_expr_slot(Scan::new(",]", "in the 'extract from […]' data list"))?;
            from.push(slot);
            if stop == Some(unit(',')) {
                self.pos += 1;
            }
        }
        if from.is_empty() {
            return self.fail_at("'extract from […]' needs at least one data item", bracket_offset);
        }
        let mut stages = Vec::new();
        let first_through = self.try_parse_through()?;
        self.skip_all_ws();
        if !self.is('{') {
            return self.fail(format!("Expected '{{' to open the extraction stage, found {}", self.describe_here()));
        }
        stages.push(self.parse_extract_stage(first_through)?);
        self.parse_chained_stages(&mut stages)?;
        Ok(ExtractExpression { from, stages, tier, span: self.span_from(start) })
    }

    /// Repeated `through [plugins] { stage }` chains following a stage.
    fn parse_chained_stages(&mut self, stages: &mut Vec<ExtractStage>) -> SResult<()> {
        loop {
            let Some(through) = self.try_parse_through()? else {
                return Ok(());
            };
            self.skip_all_ws();
            if !self.is('{') {
                return self.fail(format!(
                    "Expected '{{' to open the extraction stage after 'through […]', found {}",
                    self.describe_here()
                ));
            }
            stages.push(self.parse_extract_stage(Some(through))?);
        }
    }

    /// `through [scrub, fetch(urls: urls)]` — restores position if absent.
    fn try_parse_through(&mut self) -> SResult<Option<Vec<PluginCall>>> {
        let save = self.pos;
        self.skip_all_ws();
        if !self.at_word("through") {
            self.pos = save;
            return Ok(None);
        }
        let through_offset = self.pos;
        self.pos += "through".len();
        self.skip_inline_ws();
        self.expect("[", "after 'through'")?;
        let mut plugins = Vec::new();
        loop {
            self.skip_all_ws();
            if self.is(']') {
                self.pos += 1;
                break;
            }
            let plugin_start = self.pos;
            let mut plugin = self.read_ident("a plugin name in 'through […]'")?;
            // A stage names a package's member (`web.linkedinEnrichment`).
            if self.is('.')
                && let Some((member, end)) = scan_ident(self.src.units(), self.pos + 1)
            {
                plugin = format!("{plugin}.{member}");
                self.pos = end;
            }
            let mut args = Vec::new();
            let mut positional = Vec::new();
            self.skip_inline_ws();
            if self.is('(') {
                self.pos += 1;
                // Each argument's start, its name and where its value starts.
                let mut marks: Vec<(usize, Option<String>, usize)> = Vec::new();
                loop {
                    self.skip_all_ws();
                    if self.is(')') {
                        self.named_arguments(&plugin, &marks, self.pos);
                        self.pos += 1;
                        break;
                    }
                    let arg_start = self.pos;
                    // A stage's arguments are by position, as a call's are.
                    let arg_name = self.read_call_arg_name();
                    self.refuse_mixed_args(&plugin, marks.first().map(|m| m.1.is_some()), arg_name.as_deref(), arg_start)?;
                    marks.push((arg_start, arg_name.clone(), self.pos));
                    let what = arg_name.as_ref().map_or_else(|| format!("for an argument to the plugin '{plugin}'"), |n| format!("for the argument '{n}'"));
                    let (slot, stop) = self.read_expr_slot(Scan::new(",)", what))?;
                    match arg_name {
                        Some(name) => args.push(NamedArg { name, value: slot, is_type: None }),
                        None => positional.push(slot),
                    }
                    if stop == Some(unit(',')) {
                        self.pos += 1;
                    }
                }
            }
            plugins.push(PluginCall { plugin, args, positional, span: self.span_from(plugin_start) });
            self.skip_all_ws();
            if self.is(',') {
                self.pos += 1;
                continue;
            }
            if !self.is(']') {
                return self.fail(format!("Expected ',' or ']' in 'through […]', found {}", self.describe_here()));
            }
        }
        if plugins.is_empty() {
            return self.fail_at("'through […]' needs at least one plugin", through_offset);
        }
        Ok(Some(plugins))
    }

    fn parse_extract_stage(&mut self, through: Option<Vec<PluginCall>>) -> SResult<ExtractStage> {
        self.deeper(|p| p.parse_extract_stage_here(through))
    }

    fn parse_extract_stage_here(&mut self, through: Option<Vec<PluginCall>>) -> SResult<ExtractStage> {
        let brace_offset = self.pos;
        self.expect("{", "to open the extraction stage")?;
        let mut fields = Vec::new();
        let mut children = Vec::new();
        loop {
            self.skip_all_ws();
            if self.eof() {
                return self.fail_at("Expected '}' to close the extraction stage", brace_offset);
            }
            if self.is('}') {
                self.pos += 1;
                break;
            }
            if self.at_word("node") {
                children.push(self.parse_extract_node()?);
                continue;
            }
            let field_start = self.pos;
            let name = self.read_name("a field name or 'node' in the extraction stage")?;
            self.skip_inline_ws();
            self.expect(":", &format!("after '{name}'"))?;
            self.skip_inline_ws();
            let mut type_ = None;
            let mut nullable = false;
            if !self.is('"') {
                let marker = self.read_type_marker(
                    &format!("or a double-quoted description for the extract field '{name}'"),
                    FIELD_TAIL_NULL,
                )?;
                nullable = marker.nullable;
                let text = marker.text;
                self.skip_all_ws();
                if !self.is('"') {
                    return self.fail(format!(
                        "Expected a double-quoted description for the extract field '{name}' after the type '<{text}{}>', found {}",
                        if nullable { " | null" } else { "" },
                        self.describe_here()
                    ));
                }
                type_ = Some(text);
            }
            let description = self.read_string_slot(&format!("for the extract field '{name}'"))?;
            fields.push(ExtractField {
                name,
                type_,
                nullable: nullable.then_some(true),
                description,
                span: self.span_from(field_start),
            });
            self.expect_statement_end()?;
        }
        Ok(ExtractStage { through, fields, children, span: self.span_from(brace_offset) })
    }

    fn parse_extract_node(&mut self) -> SResult<ExtractNode> {
        let start = self.pos;
        self.pos += "node".len();
        self.skip_inline_ws();
        let name = self.read_name("a node name after 'node'")?;
        self.skip_inline_ws();
        self.expect(":", &format!("after the node name '{name}'"))?;
        self.skip_all_ws();
        if self.is('<') {
            return self.parse_declared_extract_node(name, start);
        }
        if !self.is('"') {
            return self.fail(format!(
                "Expected a double-quoted description for the node '{name}' (or a declared node as its shape, `node {name}: <Entry>`), found {}",
                self.describe_here()
            ));
        }
        let description = self.read_string_slot(&format!("for the node '{name}'"))?;
        self.skip_all_ws();
        if !self.is('{') {
            return self.fail(format!(
                "Expected '{{' to open the node '{name}'s extraction stage, found {}",
                self.describe_here()
            ));
        }
        let mut stages = vec![self.parse_extract_stage(None)?];
        self.parse_chained_stages(&mut stages)?;
        Ok(ExtractNode::Inline(InlineExtractNode { name, description, stages, span: self.span_from(start) }))
    }

    /// `node entry: <Entry> "…" through […] { … }` — only `through` stages may
    /// follow the declaration.
    fn parse_declared_extract_node(&mut self, name: String, start: usize) -> SResult<ExtractNode> {
        let marker_start = self.pos;
        let marker = self.read_type_marker(&format!("as the shape of the node '{name}'"), PLAIN)?;
        let declared = DeclaredType { type_: marker.text, span: self.span_from(marker_start) };
        self.skip_inline_ws();
        let description =
            if self.is('"') { Some(self.read_string_slot(&format!("for the node '{name}'"))?) } else { None };
        self.skip_inline_ws();
        if self.is('{') {
            return self.fail(format!(
                "'{name}' takes its fields from <{}> — change a field in a following 'through […] {{ … }}' stage, or write the node inline ('node {name}: \"…\" {{ … }}') instead of naming a declaration",
                declared.type_
            ));
        }
        let mut stages = Vec::new();
        self.parse_chained_stages(&mut stages)?;
        if stages.is_empty() {
            self.expect_statement_end()?;
        }
        Ok(ExtractNode::Declared(DeclaredExtractNode { name, declared, description, stages, span: self.span_from(start) }))
    }
}

/// The refusal of `|` after a written value type: `null` (`null_next`) is
/// the only member that may follow, and a list takes none.
fn value_type_never_null(member: &ValueType, null_next: bool) -> String {
    match member {
        ValueType::List { of, .. } if null_next => format!(
            "A list is never absent: an empty list is the absent list (MOV_LIST_NEVER_ABSENT) — drop '| null' and write the list type alone. A list whose members may be absent is '<({} | null)[]>'",
            written_member(of)
        ),
        ValueType::Nullable { .. } => "A type takes one '| null' and nothing more: <{ a: number } | null>".to_string(),
        ValueType::Closure { .. } => "A closure type cannot say it may be absent. A closure that may answer an absent value says so in its return: '<() => <text | null>>'".to_string(),
        _ => "Only '| null' may follow a type in angle brackets: <number | null>, <{ a: number } | null>; a closed set of values is declared as its own type (`type Thesis = <\"A\" | \"B\">`)".to_string(),
    }
}

/// A list's member as a refusal spells it back: `number`, `{ a: number }`.
fn written_member(value: &ValueType) -> String {
    match value {
        ValueType::Name { name, .. } => name.clone(),
        ValueType::List { of, .. } => match of.as_ref() {
            ValueType::Nullable { .. } | ValueType::RecordOf { of: RecordTypeRef::Union(_), .. } => format!("({})[]", written_member(of)),
            _ => format!("{}[]", written_member(of)),
        },
        ValueType::Nullable { of, .. } => format!("{} | null", written_member(of)),
        ValueType::Branded { of, .. } => format!("{} & Brand<…>", written_member(of)),
        ValueType::Record { .. } => "{ … }".to_string(),
        ValueType::Choices { options, .. } => options.iter().map(|option| crate::catalog::written_type::string_literal(option)).collect::<Vec<_>>().join(" | "),
        ValueType::Closure { .. } => "a closure".to_string(),
        ValueType::RecordOf { of: RecordTypeRef::One(reference), .. } => written_address(reference),
        ValueType::RecordOf { of: RecordTypeRef::Union(union), .. } => union.members.iter().map(written_address).collect::<Vec<_>>().join(" | "),
    }
}

fn written_address(reference: &TypeRef) -> String {
    format!("{}{}", reference.graph, reference.hops_raw.as_deref().unwrap_or(""))
}

/// A grouping's first member as a union's first record type: a name or an
/// address, nothing else.
fn union_head(member: &ValueType) -> Option<TypeRef> {
    match member {
        ValueType::Name { name, span } => Some(TypeRef { graph: name.clone(), position: None, hops_raw: None, field: None, nullable: None, span: *span }),
        ValueType::RecordOf { of: RecordTypeRef::One(reference), .. } => Some(reference.clone()),
        ValueType::RecordOf { of: RecordTypeRef::Union(_), .. }
        | ValueType::List { .. }
        | ValueType::Record { .. }
        | ValueType::Closure { .. }
        | ValueType::Branded { .. }
        | ValueType::Nullable { .. }
        | ValueType::Choices { .. } => None,
    }
}

/// The `)` that closes the `(` at `open`, quoted text skipped.
fn matching_paren(units: &[u16], open: usize) -> Option<usize> {
    let mut depth = 0usize;
    let mut at = open;
    while at < units.len() {
        let c = units[at];
        if c == unit('"') || c == unit('\'') {
            at = skip_string(units, at, units.len()).ok()??;
            continue;
        }
        if c == unit('(') {
            depth += 1;
        } else if c == unit(')') {
            depth -= 1;
            if depth == 0 {
                return Some(at);
            }
        }
        at += 1;
    }
    None
}

/// A `<…>` type marker → `TypeRef`.
fn type_ref_from_marker(marker: Marker) -> TypeRef {
    TypeRef {
        graph: marker.text,
        position: marker.position,
        hops_raw: marker.hops_raw,
        field: None,
        nullable: marker.nullable.then_some(true),
        span: marker.span,
    }
}

/// The whole-file entry: a program, or the one error that stopped the parse.
/// A parser reads its own release's language: the host applies the pin's
/// rule before asking (crate::version).
pub fn parse_program(source: &str, eager: bool) -> SResult<Program> {
    let (program, spelling) =
        crate::surface::collecting(|| Parser::new(source, Loc { line: 1, col: 1 }, eager).parse_program());
    let mut program = program?;
    program.spelling = spelling;
    Ok(program)
}

/// A block closure's text (`{ … }`, starting at `origin` in the file) read
/// for the old spellings its statements hold, which are reported into the
/// gathering scope (crate::surface::slot_findings). A text that does not parse
/// reports nothing here: the call it sits in reports why when it is read.
pub(crate) fn read_block_for_findings(text: &str, origin: Loc) {
    let mut parser = Parser::new(text, origin, false);
    let _ = parser.parse_block_body("the closure's body");
}

/// An adapter package's tag (`` `@lf/attio` ``), until packages are more than
/// the built-in adapters: the tag names the adapter after the prefix.
const ADAPTER_PACKAGE_PREFIX: &str = "@lf/";

impl Parser {
    /// `connect attio using acme { dryRun: true }`: the
    /// construction `attio(credentials: acme, dry_run: true)` the older language
    /// write, so nothing downstream learns a second form.
    pub(crate) fn parse_connect(&mut self) -> SResult<ConstructionCall> {
        let start = self.pos;
        self.pos += "connect".len();
        // Spaces only: a `#` here begins the module's name, not a comment
        // (as one directly inside a hop's brackets begins a head).
        while self.is(' ') || self.is('\t') {
            self.pos += 1;
        }
        // A package's name (`` `@lf/github` ``), or `#` and the name of a
        // module of the project's own (`#acme_crm`): the catalog resolves
        // either by comparing, nothing here reads inside the name.
        let own = self.is('#');
        if own {
            self.pos += 1;
        }
        let callee = self.read_name(if own { "the module's name after '#'" } else { "the adapter after 'connect'" })?;
        let mut args = Vec::new();
        self.skip_inline_ws();
        if self.at_word("using") {
            self.pos += "using".len();
            self.skip_inline_ws();
            let at = self.pos;
            self.read_name("the credential after 'using'")?;
            // The name as written: a backticked one keeps its backticks, as
            // the construction's `credentials: \`Acme CRM\`` does.
            let credential = self.text(at, self.pos);
            let span = self.span_between(at, self.pos);
            args.push(NamedArg { name: "credentials".into(), value: ExprSlot { raw: credential, span, eager: self.eager }, is_type: None });
            self.skip_inline_ws();
        }
        if self.is('{') {
            let open = self.pos;
            let (settings, _) = self.read_expr_slot(Scan::new("\n}", "for the connection's settings").eof_ok())?;
            let tree = crate::expr::parse_expression_raw(&settings.raw).map_err(|e| ParseError {
                message: format!("the connection's settings must be a record: {}", e.message),
                loc: self.loc_at(open + e.pos),
            })?;
            let crate::tree::MExpr::Map { entries, .. } = &tree else {
                return self.fail_at("the connection's settings are a record: `{ dryRun: true }`", open);
            };
            let src = crate::util::utf16::Utf16::new(&settings.raw);
            for entry in entries {
                let crate::tree::MapMember::Entry { key: crate::tree::MapKey::Name(key), value } = entry else {
                    return self.fail_at("a connection setting is `name: value`", open);
                };
                let at = value.at();
                let raw = src.text(at.start, at.end);
                let span = Span {
                    start: crate::surface::loc_in(&src, settings.span.start, at.start),
                    end: crate::surface::loc_in(&src, settings.span.start, at.end),
                };
                args.push(NamedArg { name: snake_case(&key.text), value: self.slot(raw, span), is_type: None });
            }
        }
        Ok(ConstructionCall { callee, args, span: self.span_from(start), connect: true, own })
    }

    /// An adapter is set up with `connect`; its construction
    /// is refused with the rewrite.
    fn refuse_adapter_construction(&self, construct: &ConstructionCall, start: usize) {
        if !self.adapters.contains(&construct.callee) {
            return;
        }
        let args: Vec<(&str, &str)> = construct.args.iter().map(|a| (a.name.as_str(), a.value.raw.trim())).collect();
        let text = crate::surface::phrase::connection(
            &crate::surface::phrase::Connection { adapter: &construct.callee, own: false, args: &args, credential: Some("credentials") });
        let end = self.pos;
        let message = format!("an adapter is set up with `{text}`");
        self.spelling(message, start, end, vec![(start, end, text)]);
    }
}

fn snake_case(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        if c.is_ascii_uppercase() {
            out.push('_');
            out.push(c.to_ascii_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}

/// A name a program writes bare: a letter or `_`, then letters, digits, `_`.
fn is_plain_ident(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_') && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// The local name an unnamed package import's fix suggests: the tag's last
/// word in camelCase (`@lf/web-tools` → `webTools`), or `pkg`.
pub fn local_name_for_tag(tag: &str) -> String {
    let last = tag.rsplit(['/', '@', '.', ':']).find(|w| !w.is_empty()).unwrap_or("");
    let mut out = String::new();
    let mut upper = false;
    for c in last.chars() {
        if c.is_ascii_alphanumeric() {
            if out.is_empty() && c.is_ascii_digit() {
                continue;
            }
            out.push(if upper && !out.is_empty() { c.to_ascii_uppercase() } else { c });
            upper = false;
        } else {
            upper = true;
        }
    }
    if out.is_empty() { "pkg".to_string() } else { out }
}

/// `sort`, or a typed sort (`Number.sort`), in its current spelling.
fn is_sort(callee: &str) -> bool {
    crate::surface::table::by_current(callee).is_some_and(|row| row.shape == crate::surface::table::Shape::SortKey)
}

/// `sort(xs, f)` / `sort(xs, f, settings)` with `f` no settings record and
/// not the member itself (`(x) => x`): the tree's `SORTBY` (a typed sort's
/// `SORTBY_NUMBER` and the rest), as the expression's rewrite reads it (crate::surface::canonical `sort_key`).
fn sort_by_function(args: &[CallArg]) -> bool {
    let settings = |arg: &CallArg| matches!(arg, CallArg::Expr { expr, .. } if expr.raw.trim_start().starts_with('{'));
    let identity = |arg: &CallArg| match arg {
        CallArg::Closure { closure, .. } => match (closure.params.as_slice(), closure.body.as_slice()) {
            ([param], [Statement::Return(ReturnStatement { value: RValue::Expr { expr }, .. })]) => expr.raw.trim() == param.name,
            _ => false,
        },
        _ => false,
    };
    match args {
        [] | [_] => false,
        [_, key] => !settings(key) && !identity(key),
        [_, key, last] => !identity(key) || !settings(last),
        _ => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn program(source: &str) -> Value {
        crate::parse_program(source).unwrap_or_else(|e| panic!("{source:?}: {e}"))
    }

    fn error(source: &str) -> Value {
        match crate::parse_program(source) {
            Ok(ast) => panic!("{source:?} parsed: {ast}"),
            Err(e) => e,
        }
    }

    #[test]
    fn fire_wraps_a_call() {
        let p = program("function a() { fire Decide(deal, 2) }\nfunction Decide(d: <text>, n: <number>) { }");
        let fire = &p["statements"][0]["body"][0];
        assert_eq!(fire["kind"], "fire");
        assert_eq!(fire["call"]["callee"], "Decide");
        assert_eq!(fire["call"]["args"].as_array().unwrap().len(), 2);
    }

    /// `fire` is reserved, but a program that names something `fire` is
    /// still read, so the checker can refuse every such name at once:
    /// `fire = 1` binds, and `fire(…)` calls.
    #[test]
    fn a_name_called_fire_is_read_for_the_checker_to_refuse() {
        let assign = program("function a() { fire = 1 }");
        assert_eq!(assign["statements"][0]["body"][0]["kind"], "assign");
        let call = program("function fire(x: <text>) { }\nfunction a() { fire(\"x\") }");
        assert_ne!(call["statements"][1]["body"][0]["kind"], "fire");
        for source in [
            "function go(fire: <text>) { return fire }",
            "function go(t: <text>) { f = (fire: <text>) => fire }",
            "function go(xs: <text>) { ys = map([xs], (fire) => fire) }",
            "function go(t: <text>) { `fire` = t }",
        ] {
            program(source);
        }
    }

    /// Reserving `fire` adds nothing to the tree of a program that uses the
    /// word only where it is not a name: a record's key, a field read, a
    /// string, a `fire` statement and a listen's.
    #[test]
    fn the_word_fire_where_it_is_no_name_adds_nothing_to_the_tree() {
        fn keys(v: &Value, out: &mut std::collections::BTreeSet<String>) {
            match v {
                Value::Object(map) => map.iter().for_each(|(k, v)| {
                    out.insert(k.clone());
                    keys(v, out);
                }),
                Value::Array(items) => items.iter().for_each(|v| keys(v, out)),
                _ => {}
            }
        }
        let tree = program(
            "function go(d: <text>) {\n  x = { fire: d, s: \"fire\" }\n  fire Decide(x.fire)\n}\nfunction Decide(d: <text>) { }\nlisten to manual-[:Invocations]-> fire go",
        );
        assert_eq!(tree.as_object().unwrap().keys().collect::<Vec<_>>(), ["statements"]);
        let mut all = std::collections::BTreeSet::new();
        keys(&tree, &mut all);
        assert!(all.iter().all(|k| !k.to_lowercase().contains("fire")), "{all:?}");
    }

    #[test]
    fn fire_takes_a_backticked_name() {
        let p = program("function a() { fire `My Fn`(\"x\") }");
        let fire = &p["statements"][0]["body"][0];
        assert_eq!(fire["kind"], "fire");
        assert_eq!(fire["call"]["callee"], "My Fn");
    }

    #[test]
    fn fire_without_a_call_is_refused_at_the_fire() {
        for (source, col) in [
            ("function a() { fire Decide }", 16),
            ("function a() { fire }", 16),
            ("function a() {\n  fire\n}", 3),
            ("function a() { fire 1 }", 16),
            ("function a(x: <text>) { fire x.y }", 25),
        ] {
            let refused = crate::parse_program(source).unwrap_err();
            assert_eq!(refused["message"], FIRE_NOT_A_CALL, "{source}");
            assert_eq!(refused["loc"]["col"], json!(col), "{source}");
        }
    }

    #[test]
    fn fire_is_one_of_the_words_that_start_a_statement() {
        assert!(words_no_name_takes().contains(", fire, "), "{}", words_no_name_takes());
        assert!(statement_word_refusal("fire").is_some_and(|m| m.starts_with("'fire' starts a new run, so it can't be a name") && m.contains("`fired`")));
        assert!(statement_word_refusal("listen").is_some_and(|m| m.starts_with("'listen' starts a statement")));
        assert_eq!(statement_word_refusal("fired"), None);
        assert_eq!(statement_word_refusal("match"), None);
        assert_eq!(statement_word_refusal("run"), None);
        assert!(!words_no_name_takes().contains(", run,"), "{}", words_no_name_takes());
    }

    #[test]
    fn fire_is_a_statement_not_a_value() {
        // A bound value is an expression slot, and the expression grammar
        // refuses `fire`; the statement parse only keeps the text.
        let p = crate::parse_program_eager("function a() { x = fire Decide() }\nfunction Decide() { }").unwrap();
        let value = &p["statements"][0]["body"][0]["value"]["expr"];
        assert_eq!(p["statements"][0]["body"][0]["kind"], "assign");
        assert!(value.get("error").is_some(), "{value}");
    }

    #[test]
    fn columns_count_utf16_units() {
        // 🌍 is two UTF-16 units, é one.
        let ast = program("x = \"🌍 é\"\n`Café 🌍` = 2");
        assert_eq!(ast.pointer("/statements/0/value/expr/span"), Some(&json!({ "start": { "line": 1, "col": 5 }, "end": { "line": 1, "col": 11 } })));
        assert_eq!(ast.pointer("/statements/1/name"), Some(&json!("Café 🌍")));
        assert_eq!(ast.pointer("/statements/1/value/expr/span/start"), Some(&json!({ "line": 2, "col": 13 })));
    }

    #[test]
    fn an_error_after_an_astral_character_points_in_utf16_columns() {
        assert_eq!(
            error("delete `🌍` extra"),
            json!({ "message": "Unexpected 'extra' — expected the end of the statement", "loc": { "line": 1, "col": 13 } })
        );
    }

    #[test]
    fn a_conditional_continued_on_a_line_starting_with_a_question_mark_or_colon_says_to_bracket_it() {
        let remedy = |found: &str| {
            format!(
                "Unexpected {found} — expected a statement. A statement ends at the end of its line, so a conditional 'c ? a : b' continues on the next lines only inside brackets: '(c ? a : b)'."
            )
        };
        assert_eq!(error("x = t > 5 ? 1\n    : 2")["message"], json!(remedy("':'")));
        assert_eq!(error("x = t > 5\n    ? 1 : 2")["message"], json!(remedy("'?'")));
        assert!(crate::parse_program("x = (t > 5\n    ? 1\n    : 2)").is_ok());
    }

    #[test]
    fn a_link_end_that_is_a_path_or_an_index_says_to_bind_it_to_a_name_first() {
        let message = |source: &str| error(source)["message"].as_str().unwrap().to_string();
        let remedy = |verb: &str, found: &str| {
            format!(
                "'{verb}' takes a plain name on each side, but found {found}. Bind the record to a name on the line before, for example `owner = pick.Owner`, then use `owner`."
            )
        };
        assert_eq!(message("link e -[:Edge]-> pick.Owner"), remedy("link", "'.'"));
        assert_eq!(message("link e -[:Edge]-> o[0]"), remedy("link", "'['"));
        assert_eq!(message("link pick.Owner -[:Edge]-> d"), remedy("link", "'.'"));
        assert_eq!(message("link o[0] -[:Edge]-> d"), remedy("link", "'['"));
        assert_eq!(message("unlink e -[:Edge]-> pick.Owner"), remedy("unlink", "'.'"));
        assert_eq!(message("unlink o[0] -[:Edge]-> d"), remedy("unlink", "'['"));
    }

    #[test]
    fn a_carriage_return_is_whitespace_and_only_a_newline_ends_a_line() {
        let ast = program("x = 1\r\ny = 2\r\n");
        assert_eq!(ast.pointer("/statements/0/value/expr/raw"), Some(&json!("1")));
        assert_eq!(ast.pointer("/statements/1/span/start"), Some(&json!({ "line": 2, "col": 1 })));
        // A lone `\r` does not start a line.
        let ast = program("x = 1 \r y = 2");
        assert_eq!(ast.pointer("/statements/0/value/expr/raw"), Some(&json!("1 \r y = 2")));
    }

    #[test]
    fn a_union_parameter_type_holds_each_member_as_a_parameter_type_would() {
        let ast = program("function noted(n: <crm-[:Memo]-> | crm-[:`Remark Type`]-> | Doc>): <crm-[:Memo]-> | crm-[:Remark]->> {\n  return n\n}\n");
        let param = &ast["statements"][0]["params"][0]["type"];
        assert_eq!(param["kind"], json!("union"));
        let members: Vec<(Value, Value, Value)> =
            param["members"].as_array().unwrap().iter().map(|m| (m["graph"].clone(), m["hopsRaw"].clone(), m["position"].clone())).collect();
        assert_eq!(
            members,
            [
                (json!("crm"), json!("-[:Memo]->"), json!("Memo")),
                (json!("crm"), json!("-[:`Remark Type`]->"), json!("Remark Type")),
                (json!("Doc"), Value::Null, Value::Null),
            ]
        );
        assert_eq!(param["span"], json!({ "start": { "line": 1, "col": 19 }, "end": { "line": 1, "col": 65 } }));
        assert_eq!(param["members"][1]["span"], json!({ "start": { "line": 1, "col": 36 }, "end": { "line": 1, "col": 58 } }));
        assert_eq!(ast["statements"][0]["returnType"]["kind"], json!("union"));
        // A pinned member keeps its WHERE, as a single address does.
        let pinned = program("function f(c: <at-[:Change]-> | at-[:Change WHERE Kind == \"created\"]->>) {\n  return c\n}\n");
        assert_eq!(pinned["statements"][0]["params"][0]["type"]["members"][1]["hopsRaw"], json!("-[:Change WHERE Kind == \"created\"]->"));
        assert_eq!(pinned["statements"][0]["params"][0]["type"]["members"][1].get("position"), None);
    }

    #[test]
    fn a_union_of_records_takes_null_and_closes_once() {
        let message = |source: &str| error(source)["message"].as_str().unwrap().to_string();
        assert_eq!(program("function f(n: <crm-[:Memo]-> | crm-[:Remark]-> | null>) {\n}\n")["statements"][0]["params"][0]["type"]["nullable"], json!(true));
        assert!(message("function f(n: <crm-[:Memo]-> | >) {\n}\n").contains("Expected a type after '|'"));
        assert!(message("function f(n: <crm-[:Memo]-> | crm.Remark>) {\n}\n").contains("A record type behind an edge is written '<crm-[:Remark]->>'"));
        // Elsewhere a type is still one type.
        assert!(message("listen to hooks-[:Requests]-><Payment | Refund> fire f\n").contains("Only '| null' may follow a type"));
    }

    #[test]
    fn a_listen_to_a_traversal_carries_its_path() {
        let ast = program("listen to chat-[:Channels]->-[m:Messages WHERE m.Topic == \"lunch-poll\"]->-[:Interactions]-> fire f\n");
        let listen = &ast["statements"][0];
        assert_eq!(listen["kind"], json!("listen"));
        assert_eq!(listen["instance"], json!("chat"));
        assert_eq!(listen["config"], json!([]));
        assert_eq!(listen["movement"], json!("f"));
        assert_eq!(listen["path"]["root"], json!({ "kind": "name", "name": "chat" }));
        assert_eq!(listen["path"]["hopsRaw"], json!("-[:Channels]->-[m:Messages WHERE m.Topic == \"lunch-poll\"]->-[:Interactions]->"));
        let aliased = program("listen as \"Lunch\" to chat-[:Channels]-> fire f\n");
        assert_eq!((&aliased["statements"][0]["alias"], &aliased["statements"][0]["path"]["hopsRaw"]), (&json!("Lunch"), &json!("-[:Channels]->")));
    }

    #[test]
    fn the_settings_form_has_no_path() {
        let ast = program("listen to crm { events: [\"company.created\"] } fire f\n");
        let listen = &ast["statements"][0];
        assert!(listen.get("path").is_none(), "{listen}");
        assert_eq!(listen["config"].as_array().map(Vec::len), Some(1));
        assert_eq!(listen["config"][0]["name"], json!("events"));
        // A name with neither hop nor settings is the settings form, its record empty.
        let bare = &program("listen to manual fire f\n")["statements"][0];
        assert!(bare.get("path").is_none() && bare["config"] == json!([]) && bare["instance"] == json!("manual"), "{bare}");
    }

    #[test]
    fn a_listen_path_needs_its_fire() {
        assert_eq!(error("listen to chat-[:Channels]-> f")["message"], json!("Expected 'fire' after 'listen to chat-[:Channels]->', found 'f'"));
        assert_eq!(error("listen to hooks-[:Requests]-><Payment> f")["message"], json!("Expected 'fire' after 'listen to hooks-[:Requests]-><Payment>', found 'f'"));
    }

    #[test]
    fn a_listen_s_block_follows_the_name_it_declares() {
        assert_eq!(
            error("listen to chat-[m:Channels]-> {\n  return m\n}")["message"],
            json!("Expected 'fire' and a function name before the block: write 'listen to chat-[m:Channels]-> fire Name { … }', where Name is the function the block declares")
        );
        assert_eq!(
            error("listen to hooks-[p:Requests]-><Payment> { return p }")["message"],
            json!("Expected 'fire' and a function name before the block: write 'listen to hooks-[p:Requests]-><Payment> fire Name { … }', where Name is the function the block declares")
        );
        // The settings form has no path: nothing lands for a block to read.
        assert_eq!(
            error("listen to crm { every: 5m } fire f { return 1 }")["message"],
            json!("'listen to crm … fire f' has no path, so a block after it has nothing landing to read — fire a declared function here, or listen on a path: 'listen to crm-[r:Edge]-> fire f { … }'")
        );
    }

    #[test]
    fn a_listen_states_the_type_of_its_untyped_landing_after_its_path() {
        let ast = program("listen to hooks-[:Requests]-><Payment> fire paid\n");
        let listen = &ast["statements"][0];
        assert_eq!(listen["path"]["hopsRaw"], json!("-[:Requests]->"));
        assert_eq!(listen["landing"]["graph"], json!("Payment"));
        assert_eq!(listen["landing"]["span"]["start"], json!({ "line": 1, "col": 30 }));
        assert_eq!(listen["movement"], json!("paid"));
        let spaced = &program("listen as \"Paid\" to hooks-[r:Requests]-> <Payment> fire paid\n")["statements"][0];
        assert_eq!((&spaced["alias"], &spaced["landing"]["graph"]), (&json!("Paid"), &json!("Payment")));
        assert!(program("listen to hooks-[:Requests]-> fire paid\n")["statements"][0].get("landing").is_none());
        assert_eq!(error("listen to hooks-[:Requests]-><Payment fire paid")["message"].as_str().map(|m| m.contains("Expected '>'")), Some(true), "{}", error("listen to hooks-[:Requests]-><Payment fire paid"));
    }

    #[test]
    fn absent_optionals_are_omitted() {
        let ast = program("movement f(m: <text>) { write crm-[:companies]-> { name: m } }");
        let movement = &ast["statements"][0];
        assert!(movement.get("returnType").is_none());
        assert!(movement.get("exported").is_none());
        let write = &movement["body"][0]["write"];
        assert!(write.get("spreads").is_none() && write.get("bind").is_none());
        assert!(write["target"].get("explicitType").is_none());
        assert!(write["fields"][0].get("semantics").is_none());
    }

    #[test]
    fn a_write_statement_takes_a_refusal_handler() {
        let ast = program("movement f(deal: <text>) { write deal { Stage: \"Won\" } else (why) { fail(why.Message) } }");
        let write = &ast["statements"][0]["body"][0]["write"];
        assert_eq!(write["refused"]["name"], "why");
        assert_eq!(write["refused"]["body"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn a_bound_write_takes_a_refusal_handler() {
        let ast = program("movement f(deal: <text>) {\n  d = write deal { Stage: \"Won\" } else (why) { fail(why.Message) }\n}");
        let write = &ast["statements"][0]["body"][0]["value"]["write"];
        assert_eq!(write["refused"]["name"], "why", "{ast}");
        assert_eq!(write["refused"]["nameSpan"]["start"]["col"].as_u64().is_some(), true);
    }

    #[test]
    fn a_write_argument_takes_a_refusal_handler() {
        let ast = program("movement f(deal: <text>) { g(write deal { Stage: \"Won\" } else (why) { fail(why.Message) }) }\nmovement g(d: <text>) { }");
        assert_eq!(ast["statements"][0]["body"][0]["args"][0]["write"]["refused"]["name"], "why", "{ast}");
    }

    #[test]
    fn a_write_without_the_clause_serialises_as_before() {
        let ast = program("movement f(deal: <text>) { write deal { Stage: \"Won\" } }");
        assert!(ast["statements"][0]["body"][0]["write"].get("refused").is_none());
    }

    #[test]
    fn else_after_a_write_needs_a_name() {
        let e = error("movement f(deal: <text>) { write deal { Stage: \"Won\" } else { } }");
        assert!(e["message"].as_str().unwrap().contains("Expected '(' and a name"), "{e}");
    }

    #[test]
    fn an_if_after_a_write_still_parses_as_its_own_statement() {
        let ast = program("movement f(deal: <text>, x: <boolean>) {\n  write deal { Stage: \"Won\" }\n  if (x) { } else { }\n}");
        let body = ast["statements"][0]["body"].as_array().unwrap();
        assert_eq!(body.len(), 2);
        assert!(body[0]["write"].get("refused").is_none());
        assert_eq!(body[1]["kind"], "if");
    }

    #[test]
    fn a_match_on_a_position_errors_at_the_target() {
        assert_eq!(
            error("x = match   a { name: n }")["loc"],
            json!({ "line": 1, "col": 13 })
        );
    }

    #[test]
    fn nesting_past_the_limit_is_refused_not_overflowed() {
        // Far past the limit, so a construct that recursed unguarded would
        // overflow the test thread's stack instead.
        let depth = 2_000;
        let cases = [
            ("a-[:e]-> { ".repeat(depth), "statement blocks"),
            (format!("x = {}", "node { a: ".repeat(depth)), "node literals"),
            (format!("x = graph {{ {}", "a: { ".repeat(depth)), "graph bodies"),
            ("f(g(".repeat(depth), "nested calls"),
            (format!("x = (y) => {{ {}", "f((y) => { ".repeat(depth)), "closures"),
            (format!("movement m(p: <{}", "{ k: ".repeat(depth)), "record types"),
            (format!("x = \"{}", "${\"".repeat(depth)), "interpolations"),
            (format!("x = extract from [a] {{ {} }}", "node n: \"d\" { ".repeat(depth)), "extract nodes"),
            (format!("node N {{ {}", "node c { ".repeat(depth)), "declared nodes"),
            (format!("if a {{ {}", "if b { ".repeat(depth)), "if arms"),
            (format!("x = {}", "callback({ y = ".repeat(depth)), "callbacks"),
            (format!("x = {}", "MAP(xs, (v) => { y = ".repeat(depth)), "collection functions"),
        ];
        // Unoptimised frames are several times a release build's, and this
        // macOS hangs rather than aborts on a native stack overflow, so the
        // debug test gets room; the WASM build's margin is measured
        // separately (the crate README).
        let checked = std::thread::Builder::new()
            .stack_size(256 << 20)
            .spawn(move || {
                for (source, what) in cases {
                    assert_eq!(error(&source)["message"], json!(TOO_DEEP), "{what}");
                }
            })
            .expect("spawning the deep-nesting thread")
            .join();
        if let Err(panic) = checked {
            std::panic::resume_unwind(panic);
        }
    }

    #[test]
    fn a_statement_keyword_bound_as_a_name_is_reserved() {
        let words = "ai, all, and, await, Boolean, callback, coalesce, contains, count, Currency, Date, DateTime, delete, Dict, edge, else, end, exists, export, extract, extractOne, fail, false, File, filter, fire, first, function, if, import, in, Json, link, List, listen, map, members, movement, not, null, Number, only, or, race, reduce, refresh, return, shape, sleep, sort, Text, then, true, unlink, until, Url, write";
        assert_eq!(
            error("function m() {\n  link = 1\n}\n"),
            json!({ "message": format!("'link' starts a statement, so it can't be a name: call the value something else, such as `theLink`, here and where it is read. Words that can't be names: {words}"), "loc": { "line": 2, "col": 3 } })
        );
        assert!(error("ERROR = 1\n")["message"].as_str().is_some_and(|m| m.contains("`theError`")));
        assert_eq!(error("write\t= 1\n").pointer("/loc"), Some(&json!({ "line": 1, "col": 1 })));
        assert!(error("write\t= 1\n")["message"].as_str().is_some_and(|m| m.starts_with("'write' starts a statement") && m.contains("`theWrite`")));
        assert!(error("function m() {\n  return = 1\n}\n")["message"].as_str().is_some_and(|m| m.starts_with("'return' starts a statement")));
        // A comparison is no binding, and a word that begins a statement only
        // when what follows fits binds as any name does.
        assert!(!error("link == 1\n")["message"].as_str().is_some_and(|m| m.contains("starts a statement")));
        for bound in ["match = 1\n", "`link` = 1\n", "links = 1\n"] {
            program(bound);
        }
    }

    /// What `x = <source>` awaits.
    fn parse_await(source: &str) -> Value {
        let ast = program(&format!("x = {source}\n"));
        ast.pointer("/statements/0/value/await/source").cloned().unwrap_or_else(|| panic!("{source:?} awaits nothing: {ast}"))
    }

    #[test]
    fn a_name_called_new_is_still_a_root() {
        for source in ["await new-[:Notes]->", "await new -[:Notes]->"] {
            let awaited = parse_await(source);
            assert_eq!(awaited.get("arrivalsOnly"), None, "{source}");
            assert_eq!(awaited.pointer("/head/root/name"), Some(&json!("new")), "{source}");
        }
        let awaited = parse_await(&format!("await {AWAIT_ARRIVALS_WORD} d-[:Notes]->"));
        assert_eq!(awaited.get("kind"), Some(&json!("traversal")));
        assert_eq!(awaited.get("arrivalsOnly"), Some(&json!(true)));
        assert_eq!(awaited.pointer("/head/root/name"), Some(&json!("d")));
        assert_eq!(awaited.pointer("/head/hopsRaw"), Some(&json!("-[:Notes]->")));
        assert_eq!(parse_await("await d-[:Notes]->").get("arrivalsOnly"), None);
    }

    #[test]
    fn await_first_reads_as_the_traversal_it_waits_on() {
        for source in ["await first(d-[:Notes]->)", "await FIRST(d-[:Notes]->)"] {
            let awaited = parse_await(source);
            assert_eq!(awaited.get("kind"), Some(&json!("traversal")), "{source}");
            assert_eq!(awaited.get("arrivalsOnly"), None, "{source}");
            assert_eq!(awaited.pointer("/head/hopsRaw"), Some(&json!("-[:Notes]->")), "{source}");
        }
    }

    #[test]
    fn the_unpinned_hop_name_reads_a_label_as_the_expression_parser_does() {
        assert_eq!(unpinned_hop_name("-[:company]->").as_deref(), Some("company"));
        assert_eq!(unpinned_hop_name(" -[ c : company ]-> ").as_deref(), Some("company"));
        assert_eq!(unpinned_hop_name("-[:`Record Change`]->").as_deref(), Some("Record Change"));
        assert_eq!(unpinned_hop_name("-[:company WHERE x]->"), None);
        assert_eq!(unpinned_hop_name("-[:``]->"), None);
        assert_eq!(unpinned_hop_name("-[c company]->"), None);
        assert_eq!(unpinned_hop_name("-[:Meeting Note]->").as_deref(), Some("Meeting Note"));
        assert_eq!(unpinned_hop_name("-[ f : Funding Round ]->").as_deref(), Some("Funding Round"));
        assert_eq!(unpinned_hop_name("-[:List Entry WHERE x]->"), None);
        assert_eq!(unpinned_hop_name("-[:List Entry ORDER BY x]->"), None);
    }
}

/// The refusal of an optional parameter that is not last, worded once for the
/// statement grammar and the expression grammar both.
pub(crate) fn only_the_last_optional_message(optional: &str, after: &str) -> String {
    format!("Only the last parameter may be optional ('?'): '{optional}' comes before '{after}'")
}
