//! What one list member costs, counted, never timed: each row runs at two
//! sizes and the difference, over the difference in members, is the work a
//! member adds. Counts do not move with the machine's load, so they hold a
//! ceiling: a change that adds work a member fails here, one that removes
//! work passes. Lower a row's ceiling when a change removes work, so the gain
//! cannot slip back.
//!
//! `cargo test --test list_member_cost -- --nocapture` prints the table.

mod counting;
mod driver;
mod rows;

use std::collections::BTreeMap;

use driver::Row;

#[global_allocator]
static COUNTING: counting::Counting = counting::Counting;

// Counted 2026-12-28 at 1,000 and 10,000 members too: every row's work a
// member agreed with these sizes' within 0.1%, so the smaller run guards it.
const SMALL: usize = 200;
const LARGE: usize = 1200;

/// What a member may cost over its ceiling before the guard fails: the
/// larger of half a count (so one more allocation, step, message or trace
/// entry a member fails) and this share of the ceiling (room for a buffer
/// that grows at another size; counted, the sizes moved bytes by under 0.1%).
const MARGIN: f64 = 0.005;

fn allowed(today: f64) -> f64 {
    today + (today * MARGIN).max(0.5)
}

/// One row's work a member.
struct PerMember {
    allocs: f64,
    reallocs: f64,
    bytes: f64,
    steps: f64,
    messages: BTreeMap<String, f64>,
    traced: BTreeMap<String, f64>,
}

fn per_member(row: &Row) -> PerMember {
    let counted = |members: usize| {
        counting::start();
        let (done, exchanges) = driver::run(row, members, None);
        let requests = counting::stop();
        assert!(done["result"].get("returned").is_some(), "{} over {members} returned nothing: {done}", row.id);
        (requests, exchanges)
    };
    let (small, small_seen) = counted(SMALL);
    let (large, large_seen) = counted(LARGE);
    let span = (LARGE - SMALL) as f64;
    let each = |a: u64, b: u64| (b as f64 - a as f64) / span;
    let by_kind = |a: &BTreeMap<String, u64>, b: &BTreeMap<String, u64>| {
        b.keys().chain(a.keys()).map(|k| (k.clone(), each(a.get(k).copied().unwrap_or(0), b.get(k).copied().unwrap_or(0)))).collect()
    };
    PerMember {
        allocs: each(small.allocs, large.allocs),
        reallocs: each(small.reallocs, large.reallocs),
        bytes: each(small.bytes, large.bytes),
        steps: each(driver::steps(row, SMALL), driver::steps(row, LARGE)),
        messages: by_kind(&small_seen.messages, &large_seen.messages),
        traced: by_kind(&small_seen.traced, &large_seen.traced),
    }
}

fn kinds(counts: &BTreeMap<String, f64>) -> String {
    let shown: Vec<String> = counts.iter().filter(|(_, n)| n.abs() > 0.0005).map(|(k, n)| format!("{k} {n:.3}")).collect();
    if shown.is_empty() { "none".into() } else { shown.join(", ") }
}

#[test]
fn each_member_costs_no_more_than_today() {
    let mut over = Vec::new();
    println!("| row | allocs | reallocs | bytes | steps | messages | trace entries |");
    println!("|---|---|---|---|---|---|---|");
    for (row, ceiling) in rows::ROWS {
        let cost = per_member(row);
        println!(
            "| {} | {:.2} | {:.2} | {:.0} | {:.2} | {} | {} |",
            row.id,
            cost.allocs,
            cost.reallocs,
            cost.bytes,
            cost.steps,
            kinds(&cost.messages),
            kinds(&cost.traced)
        );
        let messages: f64 = cost.messages.values().sum();
        let traced: f64 = cost.traced.values().sum();
        for (what, now, today) in [
            ("memory requests", cost.allocs + cost.reallocs, ceiling.allocs),
            ("bytes requested", cost.bytes, ceiling.bytes),
            ("steps", cost.steps, ceiling.steps),
            ("messages", messages, ceiling.messages),
            ("trace entries", traced, ceiling.traced),
        ] {
            if now > allowed(today) {
                over.push(format!("{}: {now:.2} {what} a member, over today's {today}", row.id));
            }
        }
    }
    assert!(over.is_empty(), "a member costs more than it did:\n{}", over.join("\n"));
}
