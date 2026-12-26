//! The run's random draws: `Number.random(max)`, `List.shuffle(list)` and
//! `List.sample(list, count)`. The host gives each run its seed, as it gives
//! the run its pinned instant (docs/contracts/host-families.md), and never a
//! function to call per number. The n-th number a run draws is the n-th
//! output of SplitMix64 from that seed, so what a run draws is fixed by its
//! seed and how many it has drawn: a park keeps the count, and a resume draws
//! on from it on any host and on both engine paths. SplitMix64 is small, well
//! known (Steele, Lea and Flood, 2014) and needs no crate; its numbers are for
//! choosing at random, never for a secret.

use std::cell::Cell;

use crate::eval::EvalError;
use crate::js::Js;
use crate::trace::Members;

/// The largest whole number a number holds with every whole number below it.
const LARGEST_WHOLE: f64 = 9_007_199_254_740_991.0;

/// A seed as a host passes one: a whole number from 0 to 2^53 - 1, so it
/// crosses JSON as itself.
pub fn seed_of(value: f64) -> Option<u64> {
    (value.fract() == 0.0 && (0.0..=LARGEST_WHOLE).contains(&value)).then_some(value as u64)
}

/// The run's seed, if its host gave one, and how many numbers it has drawn.
#[derive(Debug, Default)]
pub struct Draws {
    seed: Option<u64>,
    drawn: Cell<u64>,
}

impl Draws {
    pub fn new(seed: Option<u64>, drawn: u64) -> Draws {
        Draws { seed, drawn: Cell::new(drawn) }
    }

    pub fn seed(&self) -> Option<u64> {
        self.seed
    }

    pub fn drawn(&self) -> u64 {
        self.drawn.get()
    }

    /// The next whole number from 0 up to, not including, `max` (at least 1).
    fn below(&self, seed: u64, max: u64) -> u64 {
        let n = self.drawn.get();
        self.drawn.set(n + 1);
        let fraction = (output(seed, n) >> 11) as f64 / (1u64 << 53) as f64;
        ((fraction * max as f64).floor() as u64).min(max - 1)
    }
}

/// The `n`-th output (from 0) of SplitMix64 started at `seed`.
pub fn output(seed: u64, n: u64) -> u64 {
    let mut z = seed.wrapping_add((n + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15));
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

/// Whether `id` draws at random.
pub fn is_random(id: &str) -> bool {
    matches!(id, "number.random" | "list.shuffle" | "list.sample")
}

/// A call's answer, and the trace entry that records the draws it made.
pub struct Drawn {
    pub value: Js,
    pub entry: Members,
}

/// A call of a random built in, drawing from `draws` (none outside a run).
pub fn call(id: &str, args: &[Js], draws: Option<&Draws>) -> Result<Drawn, EvalError> {
    let (call, draws) = match (id, draws) {
        ("number.random", Some(draws)) => ("Number.random", draws),
        ("list.shuffle", Some(draws)) => ("List.shuffle", draws),
        ("list.sample", Some(draws)) => ("List.sample", draws),
        (_, None) => return Err(EvalError::error(format!("{id} draws from the run's seed, and only a run draws"))),
        (other, _) => return Err(EvalError::engine("MOVENG_RUNTIME", format!("{other} does not draw at random"))),
    };
    let from = draws.drawn();
    let seeded = || draws.seed.ok_or_else(|| EvalError::engine("MOVENG_RUNTIME", format!("the host gave this run no seed, so {call} cannot draw: a host passes `seed` in the segment input")));
    let (value, answer) = match id {
        "number.random" => match most(args.first().unwrap_or(&Js::Undefined)) {
            Some(max) => {
                let n = Js::Number(draws.below(seeded()?, max) as f64);
                (n.clone(), n)
            }
            None => (Js::Null, Js::Null),
        },
        "list.shuffle" => {
            let members = crate::list_builtins::members(args.first().unwrap_or(&Js::Undefined), call)?;
            let mut places: Vec<usize> = (0..members.len()).collect();
            for i in (1..places.len()).rev() {
                let j = draws.below(seeded()?, i as u64 + 1) as usize;
                places.swap(i, j);
            }
            picked(&members, &places)
        }
        _ => {
            let members = crate::list_builtins::members(args.first().unwrap_or(&Js::Undefined), call)?;
            let count = crate::list_builtins::whole(args.get(1).unwrap_or(&Js::Undefined), call, "count")?;
            let mut places: Vec<usize> = (0..members.len()).collect();
            if count <= 0 {
                places.clear();
            } else if (count as usize) < members.len() {
                let count = count as usize;
                for i in 0..count {
                    let j = i + draws.below(seeded()?, (members.len() - i) as u64) as usize;
                    places.swap(i, j);
                }
                places.truncate(count);
            }
            picked(&members, &places)
        }
    };
    let mut entry = Members::default();
    entry.set("call", Js::str(call));
    entry.set("seed", draws.seed.map_or(Js::Null, |seed| Js::Number(seed as f64)));
    entry.set("from", Js::Number(from as f64));
    entry.set("draws", Js::Number((draws.drawn() - from) as f64));
    entry.set("answer", answer);
    Ok(Drawn { value, entry })
}

/// A most `Number.random` draws below: a whole number from 1 to 2^53 - 1.
fn most(value: &Js) -> Option<u64> {
    match value {
        Js::Number(max) if *max >= 1.0 => seed_of(*max),
        _ => None,
    }
}

/// The members at `places`, and the places as numbers: what the trace
/// records of a shuffle or a sample, so no member's data is in it.
fn picked(members: &[Js], places: &[usize]) -> (Js, Js) {
    (Js::array(places.iter().map(|&i| members[i].clone()).collect()), Js::array(places.iter().map(|&i| Js::Number(i as f64)).collect()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn js(value: serde_json::Value) -> Js {
        match value {
            serde_json::Value::Null => Js::Null,
            serde_json::Value::Number(n) => Js::Number(n.as_f64().unwrap()),
            serde_json::Value::String(s) => Js::str(s.as_str()),
            serde_json::Value::Array(items) => Js::array(items.into_iter().map(js).collect()),
            other => panic!("a plain list is enough here: {other}"),
        }
    }

    fn json_of(value: &Js) -> serde_json::Value {
        serde_json::from_str(&crate::js::json_stringify(value, 0)).unwrap()
    }

    fn answer(id: &str, args: &[serde_json::Value], draws: &Draws) -> serde_json::Value {
        let args: Vec<Js> = args.iter().cloned().map(js).collect();
        json_of(&call(id, &args, Some(draws)).unwrap_or_else(|e| panic!("{id}: {e:?}")).value)
    }

    /// The reference implementation's first outputs from the seed 1234567.
    #[test]
    fn the_generator_is_splitmix64() {
        let first: Vec<u64> = (0..5).map(|n| output(1_234_567, n)).collect();
        assert_eq!(first, [6_457_827_717_110_365_317, 3_203_168_211_198_807_973, 9_817_491_932_198_370_423, 4_593_380_528_125_082_431, 16_408_922_859_458_223_821]);
    }

    #[test]
    fn a_whole_number_below_the_most_is_drawn_and_counted() {
        let draws = Draws::new(Some(42), 0);
        let mut seen = std::collections::BTreeSet::new();
        for _ in 0..200 {
            let n = answer("number.random", &[json!(6)], &draws).as_u64().unwrap();
            assert!(n < 6);
            seen.insert(n);
        }
        assert_eq!(seen.len(), 6);
        assert_eq!(draws.drawn(), 200);
        assert_eq!(answer("number.random", &[json!(1)], &draws), json!(0));
        let largest = answer("number.random", &[json!(9_007_199_254_740_991u64)], &draws).as_f64().unwrap();
        assert!(largest < 9_007_199_254_740_991.0 && largest.fract() == 0.0);
    }

    #[test]
    fn a_most_that_draws_nothing_is_absent_and_draws_nothing() {
        let draws = Draws::new(Some(42), 0);
        for most in [json!(0), json!(-3), json!(2.5), json!(9_007_199_254_740_992u64), json!(null)] {
            assert_eq!(answer("number.random", &[most.clone()], &draws), json!(null), "{most}");
        }
        assert_eq!(draws.drawn(), 0);
    }

    #[test]
    fn the_same_seed_and_count_draw_the_same_numbers() {
        let once = Draws::new(Some(7), 0);
        let first: Vec<_> = (0..4).map(|_| answer("number.random", &[json!(1_000_000)], &once)).collect();
        let resumed = Draws::new(Some(7), 2);
        let after: Vec<_> = (0..2).map(|_| answer("number.random", &[json!(1_000_000)], &resumed)).collect();
        assert_eq!(first[2..], after[..]);
    }

    #[test]
    fn a_shuffle_keeps_every_member_and_an_empty_or_absent_list_is_empty() {
        let draws = Draws::new(Some(3), 0);
        let shuffled = answer("list.shuffle", &[json!(["a", "b", "c", "d"])], &draws);
        let mut sorted: Vec<String> = serde_json::from_value(shuffled).unwrap();
        sorted.sort();
        assert_eq!(sorted, ["a", "b", "c", "d"]);
        assert_eq!(draws.drawn(), 3);
        assert_eq!(answer("list.shuffle", &[json!([])], &draws), json!([]));
        assert_eq!(answer("list.shuffle", &[json!(null)], &draws), json!([]));
        assert_eq!(draws.drawn(), 3);
    }

    #[test]
    fn a_sample_picks_up_to_its_count_and_past_it_is_the_whole_list() {
        let draws = Draws::new(Some(3), 0);
        let picked: Vec<u64> = serde_json::from_value(answer("list.sample", &[json!([1, 2, 3, 4, 5]), json!(2)], &draws)).unwrap();
        assert_eq!(picked.len(), 2);
        assert!(picked[0] != picked[1] && picked.iter().all(|n| (1..=5).contains(n)));
        assert_eq!(draws.drawn(), 2);
        assert_eq!(answer("list.sample", &[json!([1, 2, 3]), json!(3)], &draws), json!([1, 2, 3]));
        assert_eq!(answer("list.sample", &[json!([1, 2, 3]), json!(9)], &draws), json!([1, 2, 3]));
        assert_eq!(answer("list.sample", &[json!([1, 2, 3]), json!(0)], &draws), json!([]));
        assert_eq!(answer("list.sample", &[json!([1, 2, 3]), json!(-1)], &draws), json!([]));
        assert_eq!(draws.drawn(), 2);
        let fraction = call("list.sample", &[js(json!([1, 2, 3])), js(json!(1.5))], Some(&draws)).err().expect("a fraction fails the run");
        assert!(format!("{fraction:?}").contains("List.sample's count must be a whole number"), "{fraction:?}");
    }

    #[test]
    fn each_call_records_its_seed_where_its_draws_start_how_many_and_its_answer() {
        let draws = Draws::new(Some(42), 5);
        let drawn = call("list.shuffle", &[js(json!(["a", "b", "c"]))], Some(&draws)).unwrap();
        let entry = json_of(&crate::trace::TraceEntry::Random(drawn.entry).to_js());
        let order: Vec<usize> = serde_json::from_value(entry["answer"].clone()).unwrap();
        let shuffled: Vec<String> = serde_json::from_value(json_of(&drawn.value)).unwrap();
        assert_eq!(order.iter().map(|i| ["a", "b", "c"][*i]).collect::<Vec<_>>(), shuffled);
        assert_eq!((entry["kind"].clone(), entry["call"].clone(), entry["seed"].clone(), entry["from"].clone(), entry["draws"].clone()), (json!("random"), json!("List.shuffle"), json!(42), json!(5), json!(2)));
    }

    #[test]
    fn a_draw_with_no_seed_fails_the_run_naming_the_host() {
        let unseeded = Draws::new(None, 0);
        let failed = call("number.random", &[js(json!(6))], Some(&unseeded)).err().expect("no seed, no draw");
        assert!(format!("{failed:?}").contains("gave this run no seed"), "{failed:?}");
        let outside = call("number.random", &[js(json!(6))], None).err().expect("only a run draws");
        assert!(format!("{outside:?}").contains("only a run draws"), "{outside:?}");
        // A call that needs no draw answers without one.
        assert!(call("list.shuffle", &[js(json!(["a"]))], Some(&unseeded)).is_ok());
    }
}
