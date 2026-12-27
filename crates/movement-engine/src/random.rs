//! The run's random draws: `Number.random(max)`, `List.shuffle(list)` and
//! `List.sample(list, count)`. The host gives each run its seed, as it gives
//! the run its pinned instant (docs/contracts/host-families.md), and never a
//! function to call per number. What a call draws is fixed by the seed and the
//! call's place: the address of the statement it is in (the path of
//! statements, calls, members and branches the engine keys a park on) and its
//! order among the draws that statement makes. So a statement run again on a
//! resume draws as it did, and members or branches draw the same whatever
//! order they finish in, on any host and on both engine paths. The numbers are
//! SplitMix64's (Steele, Lea and Flood, 2014), small and needing no crate;
//! they are for choosing at random, never for a secret.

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

/// The run's seed, if its host gave one, and whether the run has drawn from
/// it, in this segment or one before: a park keeps a seed the run drew from.
#[derive(Debug, Default)]
pub struct Draws {
    seed: Option<u64>,
    drew: Cell<bool>,
    /// The draws made outside any statement (a fired function's defaults),
    /// which run once, as the run starts, and never again on a resume.
    unplaced: Cell<usize>,
}

impl Draws {
    pub fn new(seed: Option<u64>, drew: bool) -> Draws {
        Draws { seed, drew: Cell::new(drew), unplaced: Cell::new(0) }
    }

    pub fn seed(&self) -> Option<u64> {
        self.seed
    }

    pub fn drew(&self) -> bool {
        self.drew.get()
    }

    /// The place of a draw made outside any statement.
    pub(crate) fn unplaced(&self) -> Place {
        let draw = self.unplaced.get();
        self.unplaced.set(draw + 1);
        Place { at: String::new(), draw }
    }
}

/// Where a draw is made: `at`, the address of the statement it is in, as a
/// park and the trace write one, and `draw`, its order among the draws that
/// statement makes in one run of it.
#[derive(Debug, Clone, PartialEq)]
pub struct Place {
    pub at: String,
    pub draw: usize,
}

/// The `n`-th output (from 0) of SplitMix64 started at `seed`.
pub fn output(seed: u64, n: u64) -> u64 {
    let mut z = seed.wrapping_add((n + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15));
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

/// FNV-1a, 64 bits: an address's text as a number a seed mixes with.
fn hashed(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |hash, byte| (hash ^ byte as u64).wrapping_mul(0x0000_0100_0000_01b3))
}

/// The fractions one call draws, in turn: the seed mixed with the hash of the
/// statement's address starts that address's numbers, the call's order there
/// picks one of them, and that one starts the call's own.
struct Fractions {
    start: u64,
    made: u64,
}

impl Fractions {
    fn at(seed: u64, place: &Place) -> Fractions {
        Fractions { start: output(seed ^ hashed(&place.at), place.draw as u64), made: 0 }
    }

    /// The next fraction, from 0 up to, not including, 1: the top 53 bits.
    fn next(&mut self) -> f64 {
        let n = output(self.start, self.made);
        self.made += 1;
        (n >> 11) as f64 / (1u64 << 53) as f64
    }

    /// The next whole number from 0 up to, not including, `count` (at least 1).
    fn below(&mut self, count: usize) -> usize {
        ((self.next() * count as f64).floor() as usize).min(count - 1)
    }
}

/// Whether `id` draws at random.
pub fn is_random(id: &str) -> bool {
    matches!(id, "number.random" | "list.shuffle" | "list.sample")
}

/// A call's answer, and the trace entry that records it.
pub struct Drawn {
    pub value: Js,
    pub entry: Members,
}

/// A call of a random built in at `place`, drawing from the run's `draws`
/// (none outside a run).
pub fn call(id: &str, args: &[Js], drawing: Option<(&Draws, Place)>) -> Result<Drawn, EvalError> {
    let (call, (draws, place)) = match (id, drawing) {
        ("number.random", Some(drawing)) => ("Number.random", drawing),
        ("list.shuffle", Some(drawing)) => ("List.shuffle", drawing),
        ("list.sample", Some(drawing)) => ("List.sample", drawing),
        (_, None) => return Err(EvalError::error(format!("{id} draws from the run's seed, and only a run draws"))),
        (other, _) => return Err(EvalError::engine("MOVENG_RUNTIME", format!("{other} does not draw at random"))),
    };
    let seeded = || {
        draws.drew.set(true);
        draws
            .seed
            .map(|seed| Fractions::at(seed, &place))
            .ok_or_else(|| EvalError::engine("MOVENG_RUNTIME", format!("the host gave this run no seed, so {call} cannot draw: a host passes `seed` in the segment input")))
    };
    let (value, answer) = match id {
        "number.random" => {
            let max = args.first().unwrap_or(&Js::Undefined).to_number();
            // `+ 0.0` reads a draw of -0 (a negative `max`, a fraction of 0) as 0.
            let n = Js::Number((seeded()?.next() * max).floor() + 0.0);
            (n.clone(), n)
        }
        "list.shuffle" => {
            let members = crate::list_builtins::members(args.first().unwrap_or(&Js::Undefined), call)?;
            let mut places: Vec<usize> = (0..members.len()).collect();
            if places.len() > 1 {
                let mut fractions = seeded()?;
                for i in (1..places.len()).rev() {
                    let j = fractions.below(i + 1);
                    places.swap(i, j);
                }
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
                let mut fractions = seeded()?;
                for i in 0..count {
                    let j = i + fractions.below(members.len() - i);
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
    entry.set("at", Js::str(place.at.as_str()));
    entry.set("draw", Js::Number(place.draw as f64));
    entry.set("answer", answer);
    Ok(Drawn { value, entry })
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

    fn place(at: &str, draw: usize) -> Place {
        Place { at: at.into(), draw }
    }

    fn answer(id: &str, args: &[serde_json::Value], draws: &Draws, at: Place) -> serde_json::Value {
        let args: Vec<Js> = args.iter().cloned().map(js).collect();
        json_of(&call(id, &args, Some((draws, at))).unwrap_or_else(|e| panic!("{id}: {e:?}")).value)
    }

    /// The reference implementation's first outputs from the seed 1234567.
    #[test]
    fn the_generator_is_splitmix64() {
        let first: Vec<u64> = (0..5).map(|n| output(1_234_567, n)).collect();
        assert_eq!(first, [6_457_827_717_110_365_317, 3_203_168_211_198_807_973, 9_817_491_932_198_370_423, 4_593_380_528_125_082_431, 16_408_922_859_458_223_821]);
    }

    #[test]
    fn a_draw_is_fixed_by_the_seed_and_its_place_alone() {
        let draws = Draws::new(Some(42), false);
        let at = |at: &str, draw: usize| answer("number.random", &[json!(1_000_000)], &draws, place(at, draw));
        assert_eq!(at("s0", 0), at("s0", 0), "the same place draws the same number, however often it is asked");
        let all = [at("s0", 0), at("s0", 1), at("s1", 0), at("s1.c0.s0", 0), at("s1.c0.i0.s0", 0), at("s1.c0.i1.s0", 0)];
        assert_eq!(all.iter().map(|n| n.to_string()).collect::<std::collections::BTreeSet<_>>().len(), all.len(), "{all:?}");
        assert!(draws.drew());
        assert_ne!(answer("number.random", &[json!(1_000_000)], &Draws::new(Some(7), false), place("s0", 0)), at("s0", 0), "another seed draws anew");
    }

    #[test]
    fn a_whole_number_below_the_most_is_drawn() {
        let draws = Draws::new(Some(42), false);
        let seen: std::collections::BTreeSet<u64> = (0..200).map(|draw| answer("number.random", &[json!(6)], &draws, place("s0", draw)).as_u64().unwrap()).collect();
        assert_eq!(seen, (0..6).collect());
        assert_eq!(answer("number.random", &[json!(1)], &draws, place("s0", 0)), json!(0));
        let largest = answer("number.random", &[json!(9_007_199_254_740_991u64)], &draws, place("s0", 0)).as_f64().unwrap();
        assert!(largest < 9_007_199_254_740_991.0 && largest.fract() == 0.0);
    }

    /// `Number.floor` of a fraction from 0 up to 1, times `max`, for every `max`.
    #[test]
    fn every_most_answers_a_number() {
        let draws = Draws::new(Some(42), false);
        let drawn = |max: serde_json::Value| -> Vec<i64> { (0..200).map(|draw| answer("number.random", &[max.clone()], &draws, place("s0", draw)).as_i64().unwrap()).collect() };
        assert!(drawn(json!(0)).iter().all(|n| *n == 0));
        let negative = drawn(json!(-3));
        assert!(negative.iter().all(|n| (-3..=0).contains(n)) && negative.contains(&-3) && negative.contains(&-1), "{negative:?}");
        let fraction: std::collections::BTreeSet<i64> = drawn(json!(2.5)).into_iter().collect();
        assert_eq!(fraction, [0, 1, 2].into_iter().collect());
    }

    #[test]
    fn a_shuffle_keeps_every_member_and_an_empty_or_absent_list_is_empty() {
        let draws = Draws::new(Some(3), false);
        let shuffled = answer("list.shuffle", &[json!(["a", "b", "c", "d"])], &draws, place("s0", 0));
        let mut sorted: Vec<String> = serde_json::from_value(shuffled.clone()).unwrap();
        sorted.sort();
        assert_eq!(sorted, ["a", "b", "c", "d"]);
        assert_eq!(answer("list.shuffle", &[json!(["a", "b", "c", "d"])], &draws, place("s0", 0)), shuffled, "a shuffle's draws are its place's");
        assert_eq!(answer("list.shuffle", &[json!([])], &draws, place("s0", 1)), json!([]));
        assert_eq!(answer("list.shuffle", &[json!(null)], &draws, place("s0", 2)), json!([]));
    }

    #[test]
    fn a_sample_picks_up_to_its_count_and_past_it_is_the_whole_list() {
        let draws = Draws::new(Some(3), false);
        let picked: Vec<u64> = serde_json::from_value(answer("list.sample", &[json!([1, 2, 3, 4, 5]), json!(2)], &draws, place("s0", 0))).unwrap();
        assert_eq!(picked.len(), 2);
        assert!(picked[0] != picked[1] && picked.iter().all(|n| (1..=5).contains(n)));
        assert_eq!(answer("list.sample", &[json!([1, 2, 3]), json!(3)], &draws, place("s0", 1)), json!([1, 2, 3]));
        assert_eq!(answer("list.sample", &[json!([1, 2, 3]), json!(9)], &draws, place("s0", 2)), json!([1, 2, 3]));
        assert_eq!(answer("list.sample", &[json!([1, 2, 3]), json!(0)], &draws, place("s0", 3)), json!([]));
        assert_eq!(answer("list.sample", &[json!([1, 2, 3]), json!(-1)], &draws, place("s0", 4)), json!([]));
        let fraction = call("list.sample", &[js(json!([1, 2, 3])), js(json!(1.5))], Some((&draws, place("s0", 5)))).err().expect("a fraction fails the run");
        assert!(format!("{fraction:?}").contains("List.sample's count must be a whole number"), "{fraction:?}");
    }

    #[test]
    fn each_call_records_its_seed_its_place_and_its_answer() {
        let draws = Draws::new(Some(42), false);
        let drawn = call("list.shuffle", &[js(json!(["a", "b", "c"]))], Some((&draws, place("s2.c0.s1", 3)))).unwrap();
        let entry = json_of(&crate::trace::TraceEntry::Random(drawn.entry).to_js());
        let order: Vec<usize> = serde_json::from_value(entry["answer"].clone()).unwrap();
        let shuffled: Vec<String> = serde_json::from_value(json_of(&drawn.value)).unwrap();
        assert_eq!(order.iter().map(|i| ["a", "b", "c"][*i]).collect::<Vec<_>>(), shuffled);
        assert_eq!((entry["kind"].clone(), entry["call"].clone(), entry["seed"].clone(), entry["at"].clone(), entry["draw"].clone()), (json!("random"), json!("List.shuffle"), json!(42), json!("s2.c0.s1"), json!(3)));
    }

    #[test]
    fn a_draw_with_no_seed_fails_the_run_naming_the_host() {
        let unseeded = Draws::new(None, false);
        let failed = call("number.random", &[js(json!(6))], Some((&unseeded, place("s0", 0)))).err().expect("no seed, no draw");
        assert!(format!("{failed:?}").contains("gave this run no seed"), "{failed:?}");
        let outside = call("number.random", &[js(json!(6))], None).err().expect("only a run draws");
        assert!(format!("{outside:?}").contains("only a run draws"), "{outside:?}");
        // A call that needs no draw answers without one.
        assert!(call("list.shuffle", &[js(json!(["a"]))], Some((&unseeded, place("s0", 1)))).is_ok());
    }
}
