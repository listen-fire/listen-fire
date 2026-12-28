//! The prepared table: what is fixed by an expression slot's place in the
//! program, worked out the first time the slot runs and kept beside the
//! statement tree, which stays as the parser wrote it.
//!
//! A slot is known by its span and its text. Two slots with the same span
//! and text are prepared alike wherever they sit (a function's body cloned
//! per call, the same file read twice), because everything prepared here
//! is a function of those two alone; a slot the engine builds (a staged
//! piece of another's text) carries its origin's span and its own text, so
//! it has an entry of its own.
//!
//! The table lives as long as the run that fills it, one segment, and is
//! never saved: a waiting run records its place by the tree's paths and a
//! nested call's character extents, which the table does not move.

use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};
use std::rc::Rc;

use movement_parser::ast::{ExprSlot, Span};

use crate::env;
use crate::js::Js;

/// One slot, prepared.
pub(crate) struct PreparedSlot {
    raw: String,
    /// The span as a literal's origin cites it (`literalSpan`).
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

#[derive(Default)]
pub(crate) struct Prepared {
    slots: RefCell<HashMap<SpanKey, Vec<Rc<PreparedSlot>>, BuildHasherDefault<SpanHasher>>>,
}

fn key_of(span: &Span) -> SpanKey {
    (span.start.line, span.start.col, span.end.line, span.end.col)
}

impl Prepared {
    /// `slot`'s entry, made the first time it is asked for.
    pub(crate) fn slot(&self, slot: &ExprSlot) -> Rc<PreparedSlot> {
        let key = key_of(&slot.span);
        if let Some(found) = self.slots.borrow().get(&key).and_then(|held| held.iter().find(|p| p.raw == slot.raw)) {
            return Rc::clone(found);
        }
        let made = Rc::new(PreparedSlot { raw: slot.raw.clone(), span: env::js_of_json(&serde_json::to_value(slot.span).expect("a span is JSON")) });
        self.slots.borrow_mut().entry(key).or_default().push(Rc::clone(&made));
        made
    }
}
