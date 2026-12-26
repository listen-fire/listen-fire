#[cfg(test)]
mod tests {
    use crate::js::Js;
    use crate::limits::Limits;
    use crate::stdlib::{Surroundings, apply_namespaced};
    use serde_json::{Value, json};

    fn js(value: &Value) -> Js {
        match value {
            Value::Null => Js::Null,
            Value::Bool(b) => Js::Bool(*b),
            Value::Number(n) => Js::Number(n.as_f64().unwrap()),
            Value::String(s) => Js::str(s.as_str()),
            Value::Array(items) => Js::array(items.iter().map(js).collect()),
            Value::Object(_) => panic!("a plain list is enough here"),
        }
    }

    fn around(limits: Limits) -> Surroundings<'static> {
        Surroundings { services: crate::env_services::current(), now: Some(0.0), limits }
    }

    fn answer(id: &str, args: Value) -> Value {
        let args: Vec<Js> = args.as_array().unwrap().iter().map(js).collect();
        match apply_namespaced(id, &args, around(Limits::default())) {
            Ok(value) => crate::env::encode_plain(&value),
            Err(error) => panic!("{id}: {error:?}"),
        }
    }

    fn failure(id: &str, args: Value, limits: Limits) -> String {
        let args: Vec<Js> = args.as_array().unwrap().iter().map(js).collect();
        match apply_namespaced(id, &args, around(limits)) {
            Ok(value) => panic!("{id} answered {value:?}"),
            Err(crate::eval::EvalError::Limit(limit)) => format!("{} {}", limit.code, limit.message),
            Err(crate::eval::EvalError::Thrown { message, .. }) => message,
            Err(other) => panic!("{other:?}"),
        }
    }

    #[test]
    fn take_drop_and_rest_cut_a_list_at_a_count() {
        assert_eq!(answer("list.take", json!([[1, 2, 3, 4], 2])), json!([1, 2]));
        assert_eq!(answer("list.take", json!([[1, 2, 3], 0])), json!([]));
        assert_eq!(answer("list.take", json!([[1, 2, 3], -1])), json!([]));
        assert_eq!(answer("list.take", json!([[1, 2, 3], 9])), json!([1, 2, 3]));
        assert_eq!(answer("list.drop", json!([[1, 2, 3, 4], 2])), json!([3, 4]));
        assert_eq!(answer("list.drop", json!([[1, 2, 3], 0])), json!([1, 2, 3]));
        assert_eq!(answer("list.drop", json!([[1, 2, 3], -2])), json!([1, 2, 3]));
        assert_eq!(answer("list.drop", json!([[1, 2, 3], 9])), json!([]));
        assert_eq!(answer("list.rest", json!([[1, 2, 3]])), json!([2, 3]));
        assert_eq!(answer("list.rest", json!([[1]])), json!([]));
        assert_eq!(answer("list.rest", json!([[]])), json!(null));
        assert_eq!(answer("list.rest", json!([null])), json!(null));
    }

    #[test]
    fn an_absent_list_is_an_empty_one() {
        assert_eq!(answer("list.take", json!([null, 2])), json!([]));
        assert_eq!(answer("list.reverse", json!([null])), json!([]));
        assert_eq!(answer("list.zip", json!([null, [1]])), json!([]));
        assert_eq!(answer("list.unzip", json!([null])), json!([[], []]));
        assert_eq!(answer("list.flatten", json!([null])), json!([]));
        assert_eq!(answer("list.permutations", json!([null])), json!([[]]));
        assert_eq!(answer("list.key_find", json!([null, "a"])), json!(null));
    }

    #[test]
    fn a_fraction_where_a_count_is_asked_fails_the_run_naming_it() {
        for (id, args) in [("list.take", json!([[1, 2], 1.5])), ("list.drop", json!([[1, 2], 0.5])), ("list.split", json!([[1, 2], 1.5])), ("list.window", json!([[1, 2], 1.5]))] {
            let said = failure(id, args, Limits::default());
            assert!(said.contains("whole number") && said.contains("1."), "{id}: {said}");
        }
    }

    #[test]
    fn reverse_and_split_move_members() {
        assert_eq!(answer("list.reverse", json!([[1, 2, 3]])), json!([3, 2, 1]));
        assert_eq!(answer("list.split", json!([[1, 2, 3, 4], 1])), json!([[1], [2, 3, 4]]));
        assert_eq!(answer("list.split", json!([[1, 2], 0])), json!([[], [1, 2]]));
        assert_eq!(answer("list.split", json!([[1, 2], -1])), json!([[], [1, 2]]));
        assert_eq!(answer("list.split", json!([[1, 2], 5])), json!([[1, 2], []]));
    }

    #[test]
    fn zip_stops_at_the_shorter_list_and_strict_zip_is_absent_for_two_lengths() {
        assert_eq!(answer("list.zip", json!([[1, 2, 3], ["a", "b"]])), json!([[1, "a"], [2, "b"]]));
        assert_eq!(answer("list.zip", json!([[], ["a"]])), json!([]));
        assert_eq!(answer("list.strict_zip", json!([[1, 2], ["a", "b"]])), json!([[1, "a"], [2, "b"]]));
        assert_eq!(answer("list.strict_zip", json!([[1, 2, 3], ["a", "b"]])), json!(null));
        assert_eq!(answer("list.strict_zip", json!([[], []])), json!([]));
    }

    #[test]
    fn unzip_and_transpose_turn_a_list_inside_out() {
        assert_eq!(answer("list.unzip", json!([[[1, "a"], [2, "b"]]])), json!([[1, 2], ["a", "b"]]));
        assert_eq!(answer("list.unzip", json!([[]])), json!([[], []]));
        assert_eq!(answer("list.transpose", json!([[[1, 2, 3], [4, 5, 6]]])), json!([[1, 4], [2, 5], [3, 6]]));
        assert_eq!(answer("list.transpose", json!([[[1, 2, 3], [101, 102], [201, 202, 203]]])), json!([[1, 101, 201], [2, 102, 202], [3, 203]]));
        assert_eq!(answer("list.transpose", json!([[]])), json!([]));
    }

    #[test]
    fn interleave_takes_one_from_each_in_turn_and_intersperse_puts_one_between() {
        assert_eq!(answer("list.interleave", json!([[[1, 2], [101, 102], [201, 202]]])), json!([1, 101, 201, 2, 102, 202]));
        assert_eq!(answer("list.interleave", json!([[[1, 2, 3], [10]]])), json!([1, 10, 2, 3]));
        assert_eq!(answer("list.interleave", json!([[]])), json!([]));
        assert_eq!(answer("list.intersperse", json!([[1, 2, 3], 0])), json!([1, 0, 2, 0, 3]));
        assert_eq!(answer("list.intersperse", json!([[1], 0])), json!([1]));
        assert_eq!(answer("list.intersperse", json!([[], 0])), json!([]));
    }

    #[test]
    fn window_and_sized_chunk_fail_the_run_for_a_size_below_one() {
        assert_eq!(answer("list.window", json!([[1, 2, 3, 4], 2])), json!([[1, 2], [2, 3], [3, 4]]));
        assert_eq!(answer("list.window", json!([[1, 2, 3, 4], 4])), json!([[1, 2, 3, 4]]));
        assert_eq!(answer("list.window", json!([[1, 2], 3])), json!([]));
        assert_eq!(answer("list.window_by2", json!([[1, 2, 3]])), json!([[1, 2], [2, 3]]));
        assert_eq!(answer("list.window_by2", json!([[1]])), json!([]));
        assert_eq!(answer("list.sized_chunk", json!([[1, 2, 3, 4, 5], 2])), json!([[1, 2], [3, 4], [5]]));
        assert_eq!(answer("list.sized_chunk", json!([[], 2])), json!([]));
        for (id, size) in [("list.window", 0), ("list.window", -1), ("list.sized_chunk", 0)] {
            let said = failure(id, json!([[1, 2, 3], size]), Limits::default());
            assert!(said.contains("size") && said.contains("at least 1"), "{id}: {said}");
        }
    }

    #[test]
    fn repeat_builds_a_list_of_one_value() {
        assert_eq!(answer("list.repeat", json!(["a", 3])), json!(["a", "a", "a"]));
        assert_eq!(answer("list.repeat", json!(["a", 0])), json!([]));
        assert_eq!(answer("list.repeat", json!(["a", -2])), json!([]));
        assert_eq!(answer("list.repeat", json!([[1], 2])), json!([[1], [1]]));
    }

    #[test]
    fn combinations_and_permutations_are_in_the_order_gleam_gives() {
        assert_eq!(answer("list.combinations", json!([[1, 2, 3], 2])), json!([[1, 2], [1, 3], [2, 3]]));
        assert_eq!(answer("list.combinations", json!([[1, 2, 3], 0])), json!([[]]));
        assert_eq!(answer("list.combinations", json!([[1, 2, 3], 4])), json!([]));
        assert_eq!(answer("list.combinations", json!([[1, 2, 3], -1])), json!([]));
        assert_eq!(answer("list.combination_pairs", json!([[1, 2, 3]])), json!([[1, 2], [1, 3], [2, 3]]));
        assert_eq!(answer("list.combination_pairs", json!([[1]])), json!([]));
        assert_eq!(answer("list.permutations", json!([[1, 2, 3]])), json!([[1, 2, 3], [1, 3, 2], [2, 1, 3], [2, 3, 1], [3, 1, 2], [3, 2, 1]]));
        assert_eq!(answer("list.permutations", json!([[]])), json!([[]]));
        assert_eq!(answer("list.permutations", json!([[1, 1]])), json!([[1, 1], [1, 1]]));
    }

    #[test]
    fn a_long_answer_fails_by_the_collection_limit_before_it_is_built() {
        let limits = Limits { max_collection_items: 100, ..Limits::default() };
        let twelve: Vec<u32> = (1..=12).collect();
        for (id, args) in [
            ("list.permutations", json!([twelve])),
            ("list.combinations", json!([(1..=30).collect::<Vec<u32>>(), 15])),
            ("list.combination_pairs", json!([(1..=30).collect::<Vec<u32>>()])),
            ("list.repeat", json!(["a", 1_000_000_000])),
        ] {
            let said = failure(id, args, limits);
            assert!(said.starts_with("MOVENG_LIMIT_COLLECTION_SIZE"), "{id}: {said}");
            assert!(said.contains("List."), "{id}: {said}");
        }
        // The size is the answer's own: five members are 120 permutations, past 100; four are 24.
        assert!(failure("list.permutations", json!([[1, 2, 3, 4, 5]]), limits).starts_with("MOVENG_LIMIT_COLLECTION_SIZE"));
        let four = apply_namespaced("list.permutations", &[js(&json!([1, 2, 3, 4]))], around(limits)).unwrap();
        assert_eq!(crate::env::encode_plain(&four).as_array().map(Vec::len), Some(24));
    }

    #[test]
    fn flatten_joins_one_level_and_skips_an_absent_member() {
        assert_eq!(answer("list.flatten", json!([[[1, 2], [3], []]])), json!([1, 2, 3]));
        assert_eq!(answer("list.flatten", json!([[[1], null, [2]]])), json!([1, 2]));
        assert_eq!(answer("list.flatten", json!([[[[1]], [[2]]]])), json!([[1], [2]]));
    }

    #[test]
    fn the_key_functions_read_pairs_by_their_first_member() {
        let pairs = json!([["a", 1], ["b", 2], ["a", 3]]);
        assert_eq!(answer("list.key_find", json!([pairs, "b"])), json!(2));
        assert_eq!(answer("list.key_find", json!([pairs, "a"])), json!(1));
        assert_eq!(answer("list.key_find", json!([pairs, "z"])), json!(null));
        assert_eq!(answer("list.key_filter", json!([pairs, "a"])), json!([1, 3]));
        assert_eq!(answer("list.key_filter", json!([pairs, "z"])), json!([]));
        assert_eq!(answer("list.key_pop", json!([pairs, "a"])), json!([1, [["b", 2], ["a", 3]]]));
        assert_eq!(answer("list.key_pop", json!([pairs, "z"])), json!(null));
        assert_eq!(answer("list.key_set", json!([pairs, "a", 9])), json!([["a", 9], ["b", 2], ["a", 3]]));
        assert_eq!(answer("list.key_set", json!([pairs, "z", 9])), json!([["a", 1], ["b", 2], ["a", 3], ["z", 9]]));
        // `==` compares a number with a number, never with its text.
        assert_eq!(answer("list.key_find", json!([[[1, "x"]], "1"])), json!(null));
    }
}
