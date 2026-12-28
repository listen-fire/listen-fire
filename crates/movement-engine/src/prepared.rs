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
//! span and the text it probes.
//!
//! The table lives as long as the run that fills it, one segment, and is
//! never saved: a waiting run records its place by the tree's paths and a
//! nested call's character extents, which the table does not move. What
//! fails to prepare is not kept, so it fails again, alike, where it runs.

use std::cell::{OnceCell, RefCell};
use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};
use std::rc::Rc;

use movement_parser::ast::{ExprSlot, PathHead, Span};
use movement_parser::lowering::condition::MovementCondition;

use crate::env;
use crate::js::Js;
use crate::run::{Failure, Run};
use crate::traverse::Probe;

/// One slot, prepared.
pub(crate) struct PreparedSlot {
    raw: String,
    /// The span as a literal's origin cites it (`literalSpan`).
    pub(crate) span: Js,
    /// The span in its fields' written order, as a walk the slot selects
    /// from cites it.
    span_in_order: OnceCell<Js>,
    condition: OnceCell<Rc<MovementCondition>>,
    /// The names the slot reads, as an `if`'s gate records them; none when
    /// it does not parse.
    names_read: OnceCell<Option<Rc<[String]>>>,
}

/// One walk's head, prepared.
pub(crate) struct PreparedHead {
    root: String,
    hops: String,
    pub(crate) probe: Rc<Probe>,
    /// The head's span as its walk cites it.
    pub(crate) span: Js,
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
}

fn key_of(span: &Span) -> SpanKey {
    (span.start.line, span.start.col, span.end.line, span.end.col)
}

impl Prepared {
    /// `slot`'s entry, made the first time it is asked for.
    pub(crate) fn slot(&self, slot: &ExprSlot) -> Rc<PreparedSlot> {
        self.slots.find(&slot.span, |p| p.raw == slot.raw).unwrap_or_else(|| {
            let span = env::js_of_json(&serde_json::to_value(slot.span).expect("a span is JSON"));
            self.slots.keep(&slot.span, PreparedSlot { raw: slot.raw.clone(), span, span_in_order: OnceCell::new(), condition: OnceCell::new(), names_read: OnceCell::new() })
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
}

impl PreparedSlot {
    pub(crate) fn span_in_order(&self, span: &Span) -> Js {
        self.span_in_order.get_or_init(|| env::js_of_serialized(span)).clone()
    }

    pub(crate) fn names_read(&self) -> Option<Rc<[String]>> {
        self.names_read
            .get_or_init(|| movement_parser::expr::parse_expression(&self.raw).ok().map(|tree| movement_parser::tree::names_read(&tree).into()))
            .clone()
    }
}

impl Run<'_> {
    /// `slot` lowered as a condition (`conditionOfSlot`), once.
    pub(crate) fn prepared_condition(&self, slot: &ExprSlot) -> Result<Rc<MovementCondition>, Failure> {
        let prepared = self.prepared.slot(slot);
        if let Some(condition) = prepared.condition.get() {
            return Ok(Rc::clone(condition));
        }
        let condition = Rc::new(crate::run::lowered(slot, |tree| movement_parser::lowering::lower_condition(tree, &slot.raw), "condition")?);
        Ok(Rc::clone(prepared.condition.get_or_init(|| condition)))
    }
}
