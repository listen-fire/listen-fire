//! The prepared table: what is fixed by an expression slot's place in the
//! program, worked out the first time the slot runs and kept beside the
//! statement tree, which stays as the parser wrote it.
//!
//! A slot is known by its span and its text. Two slots with the same span
//! and text are prepared alike wherever they sit (a function's body cloned
//! per call, the same file read twice), because everything prepared here
//! is a function of those two alone; a slot the engine builds (a staged
//! piece of another's text) carries its origin's span and its own text, so
//! it has an entry of its own. A walk's head is known the same way, by its
//! span and the text it probes, and a statement by its span and the body
//! path and index it is run at.
//!
//! The table lives as long as the run that fills it, one segment, and is
//! never saved: a waiting run records its place by the tree's paths and a
//! nested call's character extents, which the table does not move. What
//! fails to prepare is not kept, so it fails again, alike, where it runs.

use std::cell::{OnceCell, RefCell};
use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};
use std::rc::Rc;

use movement_parser::ast::{ExprSlot, PathHead, RValue, Span, Statement};
use movement_parser::lowering::condition::MovementCondition;
use movement_parser::lowering::expression::Expression;
use movement_parser::tree::{At, MExpr};
use movement_parser::util::utf16::Utf16;

use crate::env;
use crate::js::Js;
use crate::program::{Checked, DeclaringFile, Stamp};
use crate::run::{Failure, Run};
use crate::traverse::Probe;

/// One slot, prepared.
pub(crate) struct PreparedSlot {
    raw: String,
    /// The span as a literal's origin cites it (`literalSpan`).
    pub(crate) span: Js,
    parsed: OnceCell<Rc<MExpr>>,
    /// Whether the tree holds a call where a value is read: without one,
    /// nothing in the slot is ever staged.
    holds_a_call: OnceCell<bool>,
    lowered: OnceCell<Rc<Expression>>,
    /// The span in its fields' written order, as a walk the slot selects
    /// from cites it.
    span_in_order: OnceCell<Js>,
    condition: OnceCell<Rc<MovementCondition>>,
    /// The names the slot reads, as an `if`'s gate records them; none when
    /// it does not parse.
    names_read: OnceCell<Option<Rc<[Rc<str>]>>>,
    /// The text as UTF-16 units, the measure of a nested call's extent.
    units: OnceCell<Rc<Utf16>>,
    /// Each call written in the slot that runs as a call, read at its
    /// extent as the right-hand side of a binding (`parseNestedCall`).
    nested_calls: RefCell<Vec<(At, Rc<RValue>)>>,
    /// Where each of those calls is written, by the file the slot is
    /// written in (crate::nested `nested_path`).
    nested_paths: RefCell<Vec<(DeclaringFile, At, Rc<str>)>>,
}

/// One walk's head, prepared.
pub(crate) struct PreparedHead {
    root: String,
    hops: String,
    pub(crate) probe: Rc<Probe>,
    /// The head's span as its walk cites it.
    pub(crate) span: Js,
}

/// One statement, prepared: what its place in the program fixes.
pub(crate) struct PreparedStatement {
    /// The path of the body it is written in, and its index there.
    body: String,
    index: usize,
    /// Its AST path, `<body>/<index>`.
    pub(crate) path: Rc<str>,
    /// The check's note filed under that path.
    stamp: OnceCell<Option<Stamp>>,
    /// The paths of the parts written inside it.
    within: RefCell<Vec<(Within, Rc<str>)>>,
}

/// One function the program declares, prepared: where it is written.
pub(crate) struct PreparedFunction {
    file: DeclaringFile,
    /// The name it is declared by, which a call of it pushes on the call stack.
    pub(crate) name: Rc<str>,
    /// Its place among its file's statements.
    pub(crate) index: usize,
    /// Its body's AST path.
    pub(crate) body_path: Rc<str>,
    /// The edges stamped on each parameter as opening waits.
    stamped: OnceCell<Rc<[Option<Vec<String>>]>>,
}

impl PreparedFunction {
    /// The stamps on its parameters, looked up once.
    pub(crate) fn stamped(&self, look_up: impl FnOnce(&str) -> Vec<Option<Vec<String>>>) -> Rc<[Option<Vec<String>>]> {
        Rc::clone(self.stamped.get_or_init(|| look_up(self.body_path.strip_suffix("/body").unwrap_or(&self.body_path)).into()))
    }
}

/// A part of a statement with an AST path of its own.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Within {
    ArmCondition(usize),
    ArmBody(usize),
    ElseBody,
    ValueCall,
    ValueConstruct,
}

impl Within {
    fn path(self, statement: &str) -> String {
        match self {
            Within::ArmCondition(index) => format!("{statement}/arms/{index}/condition"),
            Within::ArmBody(index) => format!("{statement}/arms/{index}/body"),
            Within::ElseBody => format!("{statement}/elseArm/body"),
            Within::ValueCall => format!("{statement}/value/call"),
            Within::ValueConstruct => format!("{statement}/value/construct"),
        }
    }
}

type SpanKey = (usize, usize, usize, usize);

/// A slot's span is a handful of small numbers; hashing them as text
/// would cost what the table saves.
#[derive(Default)]
struct SpanHasher(u64);

impl Hasher for SpanHasher {
    fn write(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.write_u64(u64::from(*byte));
        }
    }

    fn write_u64(&mut self, n: u64) {
        self.0 = (self.0.rotate_left(5) ^ n).wrapping_mul(0x51_7c_c1_b7_27_22_0a_95);
    }

    fn write_usize(&mut self, n: usize) {
        self.write_u64(n as u64);
    }

    fn finish(&self) -> u64 {
        self.0
    }
}

/// Entries by span, told apart by their text.
struct BySpan<T>(RefCell<HashMap<SpanKey, Vec<Rc<T>>, BuildHasherDefault<SpanHasher>>>);

impl<T> Default for BySpan<T> {
    fn default() -> Self {
        BySpan(RefCell::default())
    }
}

impl<T> BySpan<T> {
    fn find(&self, span: &Span, is: impl Fn(&T) -> bool) -> Option<Rc<T>> {
        self.0.borrow().get(&key_of(span)).and_then(|held| held.iter().find(|entry| is(entry))).cloned()
    }

    fn keep(&self, span: &Span, entry: T) -> Rc<T> {
        let kept = Rc::new(entry);
        self.0.borrow_mut().entry(key_of(span)).or_default().push(Rc::clone(&kept));
        kept
    }
}

#[derive(Default)]
pub(crate) struct Prepared {
    slots: BySpan<PreparedSlot>,
    heads: BySpan<PreparedHead>,
    statements: BySpan<PreparedStatement>,
    functions: RefCell<Vec<Rc<PreparedFunction>>>,
}

fn key_of(span: &Span) -> SpanKey {
    (span.start.line, span.start.col, span.end.line, span.end.col)
}

impl Prepared {
    /// `slot`'s entry, made the first time it is asked for.
    pub(crate) fn slot(&self, slot: &ExprSlot) -> Rc<PreparedSlot> {
        self.slots.find(&slot.span, |p| p.raw == slot.raw).unwrap_or_else(|| {
            let span = env::js_of_json(&serde_json::to_value(slot.span).expect("a span is JSON"));
            self.slots.keep(
                &slot.span,
                PreparedSlot {
                    raw: slot.raw.clone(),
                    span,
                    parsed: OnceCell::new(),
                    holds_a_call: OnceCell::new(),
                    lowered: OnceCell::new(),
                    span_in_order: OnceCell::new(),
                    condition: OnceCell::new(),
                    names_read: OnceCell::new(),
                    units: OnceCell::new(),
                    nested_calls: RefCell::default(),
                    nested_paths: RefCell::default(),
                },
            )
        })
    }

    /// The head probed from `root` (`probeHead`), made the first time it
    /// is asked for.
    pub(crate) fn head(&self, head: &PathHead, root: &str) -> Result<Rc<PreparedHead>, Failure> {
        if let Some(found) = self.heads.find(&head.span, |p| p.root == root && p.hops == head.hops_raw) {
            return Ok(found);
        }
        let probe = Rc::new(crate::traverse::head_probe(root, &head.hops_raw, &[])?);
        Ok(self.heads.keep(&head.span, PreparedHead { root: root.to_string(), hops: head.hops_raw.clone(), probe, span: env::js_of_serialized(&head.span) }))
    }

    /// The statement at `index` of the body at `body`, made the first time
    /// it is asked for. Its span is not enough to know it by: a body built
    /// at run time (a plugin's arm) can hold a statement with another's span.
    pub(crate) fn statement(&self, statement: &Statement, body: &str, index: usize) -> Rc<PreparedStatement> {
        let span = statement.span();
        self.statements.find(&span, |p| p.index == index && p.body == body).unwrap_or_else(|| {
            self.statements.keep(
                &span,
                PreparedStatement { body: body.to_string(), index, path: Rc::from(format!("{body}/{index}")), stamp: OnceCell::new(), within: RefCell::default() },
            )
        })
    }
}

impl Prepared {
    /// The function named `name` in `file`, found by `find` (its index among
    /// the file's statements) the first time it is asked for. What is not
    /// found is not kept.
    pub(crate) fn function(&self, file: &DeclaringFile, name: &str, find: impl FnOnce() -> Option<usize>) -> Option<Rc<PreparedFunction>> {
        if let Some(found) = self.functions.borrow().iter().find(|f| *f.name == *name && f.file == *file) {
            return Some(Rc::clone(found));
        }
        let index = find()?;
        let body_path = Rc::from(crate::program::in_file(file, &format!("/statements/{index}/body")));
        let function = Rc::new(PreparedFunction { file: file.clone(), name: Rc::from(name), index, body_path, stamped: OnceCell::new() });
        self.functions.borrow_mut().push(Rc::clone(&function));
        Some(function)
    }
}

impl PreparedStatement {
    /// The check's note under the statement's path, looked up once.
    pub(crate) fn stamp(&self, checked: &Checked) -> Option<&Stamp> {
        self.stamp.get_or_init(|| checked.stamp(&self.path)).as_ref()
    }

    pub(crate) fn within(&self, part: Within) -> Rc<str> {
        if let Some((_, path)) = self.within.borrow().iter().find(|(held, _)| *held == part) {
            return Rc::clone(path);
        }
        let path: Rc<str> = Rc::from(part.path(&self.path));
        self.within.borrow_mut().push((part, Rc::clone(&path)));
        path
    }
}

impl PreparedSlot {
    /// The text parsed (`parse_expression`), once; `None` when it does not parse.
    fn tree(&self) -> Option<Rc<MExpr>> {
        if let Some(tree) = self.parsed.get() {
            return Some(Rc::clone(tree));
        }
        let tree = Rc::new(movement_parser::expr::parse_expression(&self.raw).ok()?);
        Some(Rc::clone(self.parsed.get_or_init(|| tree)))
    }

    pub(crate) fn span_in_order(&self, span: &Span) -> Js {
        self.span_in_order.get_or_init(|| env::js_of_serialized(span)).clone()
    }

    /// Each name shared, so a gate records it without copying it.
    pub(crate) fn names_read(&self) -> Option<Rc<[Rc<str>]>> {
        self.names_read
            .get_or_init(|| movement_parser::expr::parse_expression(&self.raw).ok().map(|tree| movement_parser::tree::names_read(&tree).into_iter().map(Rc::from).collect()))
            .clone()
    }

    pub(crate) fn units(&self) -> Rc<Utf16> {
        Rc::clone(self.units.get_or_init(|| Rc::new(Utf16::new(&self.raw))))
    }

    /// The call written at `at` in `slot` (this entry's), read by the
    /// statement grammar (crate::nested `nested_call`).
    pub(crate) fn nested_call(&self, slot: &ExprSlot, at: At) -> Result<Rc<RValue>, String> {
        if let Some((_, value)) = self.nested_calls.borrow().iter().find(|(held, _)| *held == at) {
            return Ok(Rc::clone(value));
        }
        let value = Rc::new(crate::nested::nested_call(slot, at)?);
        self.nested_calls.borrow_mut().push((at, Rc::clone(&value)));
        Ok(value)
    }

    pub(crate) fn nested_path(&self, file: &DeclaringFile, at: At) -> Option<Rc<str>> {
        self.nested_paths.borrow().iter().find(|(held, extent, _)| held == file && *extent == at).map(|(_, _, path)| Rc::clone(path))
    }

    pub(crate) fn keep_nested_path(&self, file: &DeclaringFile, at: At, path: Rc<str>) {
        self.nested_paths.borrow_mut().push((file.clone(), at, path));
    }
}

impl PreparedSlot {
    /// The tree when a call in it could be staged; `None` when it holds no
    /// call where a value is read, or does not parse.
    pub(crate) fn to_stage(&self) -> Option<Rc<MExpr>> {
        let tree = self.tree()?;
        self.holds_a_call.get_or_init(|| crate::nested::holds_a_call(&tree)).then_some(tree)
    }

    /// The slot as an expression (`expressionOfSlot`), parsed and lowered once.
    pub(crate) fn lowered(&self) -> Result<Rc<Expression>, Failure> {
        if let Some(expr) = self.lowered.get() {
            return Ok(Rc::clone(expr));
        }
        let expr = Rc::new(crate::run::lowered(&self.raw, |tree| movement_parser::lowering::lower_expression(tree, &self.raw), "expression")?);
        Ok(Rc::clone(self.lowered.get_or_init(|| expr)))
    }

    /// The slot lowered as a condition (`conditionOfSlot`), once.
    pub(crate) fn condition(&self) -> Result<Rc<MovementCondition>, Failure> {
        if let Some(condition) = self.condition.get() {
            return Ok(Rc::clone(condition));
        }
        let condition = Rc::new(crate::run::lowered(&self.raw, |tree| movement_parser::lowering::lower_condition(tree, &self.raw), "condition")?);
        Ok(Rc::clone(self.condition.get_or_init(|| condition)))
    }
}

impl Run<'_> {
    /// `slot` as an expression, where its caller holds no entry of it.
    pub(crate) fn lowered_expression(&self, slot: &ExprSlot) -> Result<Rc<Expression>, Failure> {
        self.prepared.slot(slot).lowered()
    }
}
