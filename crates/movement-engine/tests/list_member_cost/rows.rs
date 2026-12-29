//! The rows, each with what a member costs today.

use super::driver::{Members, Row};

/// Today's work a member, which a row may not pass by more than the guard's margin.
pub struct Ceiling {
    /// Memory requests, fresh and grown.
    pub allocs: f64,
    pub bytes: f64,
    pub steps: f64,
    /// Requests to the host, of every kind.
    pub messages: f64,
    /// Trace entries handed over, of every kind.
    pub traced: f64,
}

const INC: &str = "function inc(x: <number>): <number> {\n  return x + 1\n}\n";
const INC2: &str = "function inc(x: <number>): <number> {\n  return x + 1\n}\nfunction inc2(x: <number>): <number> {\n  return inc(x) + 1\n}\n";

const fn row(id: &'static str, members: Members, body: &'static str) -> Row {
    Row { id, members, body, functions: "" }
}

const fn ceiling(allocs: f64, bytes: f64, steps: f64, messages: f64, traced: f64) -> Ceiling {
    Ceiling { allocs, bytes, steps, messages, traced }
}

/// The scaling benchmark's rows (packages/embed/bench/scale.ts) that run a
/// function a member or walk records, and the shapes it lacked.
pub const ROWS: &[(Row, Ceiling)] = &[
    (row("map (x) => x + 1", Members::Numbers, "  return count(map(xs, (x) => x + 1))"), ceiling(23.1, 14_884.0, 4.0, 0.004, 0.0)),
    (row("map (x) => x", Members::Numbers, "  return count(map(xs, (x) => x))"), ceiling(17.1, 14_714.0, 2.0, 0.004, 0.0)),
    (row("map reads a field, adds one", Members::Records, "  return count(map(rs, (r) => r.Amount + 1))"), ceiling(28.1, 17_319.0, 4.0, 0.004, 0.0)),
    (row("filter (x) => x > 70", Members::Numbers, "  return count(filter(xs, (x) => x > 70))"), ceiling(23.1, 14_802.0, 4.0, 0.004, 0.0)),
    (row("filter (x) => x % 2 == 0", Members::Numbers, "  return count(filter(xs, (x) => x % 2 == 0))"), ceiling(28.1, 14_999.0, 6.0, 0.004, 0.0)),
    (row("reduce (c, x) => c + x", Members::Numbers, "  return reduce(xs, (c, x) => c + x, 0)"), ceiling(21.1, 14_662.0, 4.0, 0.004, 0.0)),
    (row("List.indexMap (x, i) => x + i", Members::Numbers, "  return count(List.indexMap(xs, (x, i) => x + i))"), ceiling(21.1, 14_772.0, 4.0, 0.004, 0.0)),
    (
        row("map with an if", Members::Numbers, "  return count(map(xs, (x) => {\n    if (x > 70) {\n      return 1\n    }\n    return 0\n  }))"),
        // The one trace entry a member is the `if`'s gate.
        ceiling(47.5, 26_252.0, 6.0, 0.008, 1.0),
    ),
    (
        row("map, four statements", Members::Numbers, "  return count(map(xs, (x) => {\n    s0 = x\n    s1 = s0 + 1\n    s2 = s1 + 1\n    s3 = s2 + 1\n    return s3\n  }))"),
        ceiling(61.2, 17_546.0, 16.0, 0.02, 0.0),
    ),
    (Row { functions: INC, ..row("map calls a function", Members::Numbers, "  return count(map(xs, (x) => inc(x)))") }, ceiling(49.1, 42_930.0, 6.0, 0.008, 0.0)),
    (
        Row { functions: INC2, ..row("map calls a function calling a function", Members::Numbers, "  return count(map(xs, (x) => inc2(x)))") },
        // The call inside `inc(x) + 1` is still staged as text a member: its
        // value bound to a name, the rest of the slot read as that name.
        ceiling(124.1, 100_769.0, 12.0, 0.012, 0.0),
    ),
    (row("map builds a text", Members::Numbers, "  return count(map(xs, (x) => \"Deal number ${x} of the long pipeline xx\"))"), ceiling(39.2, 15_456.0, 5.0, 0.004, 0.0)),
    // Half the members pass the filter, so a member here is one filtered and half a mapped.
    (row("filter then map", Members::Numbers, "  return count(map(filter(xs, (x) => x % 2 == 0), (x) => x * 2))"), ceiling(39.6, 22_364.0, 8.0, 0.006, 0.0)),
    // A walk asks the module for each record's field, and the cancel gate before each ask.
    (row("walk block", Members::Walked, "  vs = src-[d:Deals]-> { return d.Amount }\n  return count(vs)"), ceiling(160.1, 28_818.0, 2.0, 2.0, 0.0)),
    (row("walk WHERE", Members::Walked, "  return count(src-[d:Deals WHERE d.Amount > 500]->)"), ceiling(152.6, 14_589.0, 1.0, 2.0, 0.0)),
    (row("map over a walk", Members::Walked, "  return count(map(src-[d:Deals]->, (d) => d.Amount))"), ceiling(169.1, 29_811.0, 2.0, 2.0, 0.0)),
];
