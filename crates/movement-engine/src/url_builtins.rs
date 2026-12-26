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
            Value::Object(map) => {
                let mut object = crate::js::JsObject::new();
                for (key, value) in map {
                    object.set(key.clone(), js(value));
                }
                Js::object(object)
            }
        }
    }

    fn plain(value: &Js) -> Value {
        match value {
            Js::Undefined | Js::Null => Value::Null,
            Js::Bool(b) => json!(b),
            Js::Number(n) if n.fract() == 0.0 => json!(*n as i64),
            Js::Number(n) => json!(n),
            Js::Array(items) => Value::Array(items.items().iter().map(plain).collect()),
            Js::Object(object) => Value::Object(object.entries().iter().map(|(key, value)| (key.clone(), plain(value))).collect()),
            other => json!(other.to_js_string()),
        }
    }

    fn answer(id: &str, args: Value) -> Value {
        let args: Vec<Js> = args.as_array().unwrap().iter().map(js).collect();
        let around = Surroundings { services: crate::env_services::current(), now: Some(0.0), limits: Limits::default() };
        match apply_namespaced(id, &args, around) {
            Ok(value) => plain(&value),
            Err(error) => panic!("{id}: {error:?}"),
        }
    }

    fn failure(id: &str, args: Value) -> String {
        let args: Vec<Js> = args.as_array().unwrap().iter().map(js).collect();
        let around = Surroundings { services: crate::env_services::current(), now: Some(0.0), limits: Limits::default() };
        match apply_namespaced(id, &args, around) {
            Ok(value) => panic!("{id} answered {value:?}"),
            Err(crate::eval::EvalError::Thrown { message, .. }) => message,
            Err(other) => panic!("{other:?}"),
        }
    }

    fn parts(scheme: Value, userinfo: Value, host: Value, port: Value, path: &str, query: Value, fragment: Value) -> Value {
        json!({ "scheme": scheme, "userinfo": userinfo, "host": host, "port": port, "path": path, "query": query, "fragment": fragment })
    }

    #[test]
    fn parse_reads_a_url_by_rfc_3986_into_its_seven_parts() {
        let parse = |text: &str| answer("url.parse", json!([text]));
        assert_eq!(
            parse("https://user:pw@example.com:8080/a/b?x=1#top"),
            parts(json!("https"), json!("user:pw"), json!("example.com"), json!(8080), "/a/b", json!("x=1"), json!("top"))
        );
        assert_eq!(parse("https://example.com"), parts(json!("https"), json!(null), json!("example.com"), json!(null), "", json!(null), json!(null)));
        assert_eq!(parse("/just/a/path?q"), parts(json!(null), json!(null), json!(null), json!(null), "/just/a/path", json!("q"), json!(null)));
        assert_eq!(parse("mailto:joe@acme.com"), parts(json!("mailto"), json!(null), json!(null), json!(null), "joe@acme.com", json!(null), json!(null)));
        assert_eq!(parse("http://[::1]:80/x"), parts(json!("http"), json!(null), json!("[::1]"), json!(80), "/x", json!(null), json!(null)));
        assert_eq!(parse("file:///etc/hosts"), parts(json!("file"), json!(null), json!(""), json!(null), "/etc/hosts", json!(null), json!(null)));
        // An empty port is no port; the text is kept as written, not normalised.
        assert_eq!(parse("HTTP://Example.COM:/X"), parts(json!("HTTP"), json!(null), json!("Example.COM"), json!(null), "/X", json!(null), json!(null)));
        // Query and fragment hold what follows their mark, `?` and `#` inside included.
        assert_eq!(parse("a?b?c#d#e"), parts(json!(null), json!(null), json!(null), json!(null), "a", json!("b?c"), json!("d#e")));
        assert_eq!(parse(""), parts(json!(null), json!(null), json!(null), json!(null), "", json!(null), json!(null)));
        assert_eq!(parse("é/ü?ö#ä"), parts(json!(null), json!(null), json!(null), json!(null), "é/ü", json!("ö"), json!("ä")));
    }

    #[test]
    fn parse_is_absent_for_text_that_is_no_url() {
        let parse = |text: &str| answer("url.parse", json!([text]));
        for text in [
            "http://exa mple.com",
            "http://example.com/a b",
            "http://example.com/%zz",
            "http://example.com/%2",
            "http://example.com:99999999999999999999/",
            "http://example.com:80a/",
            "http://a@b@example.com/",
            "http://[::1/x",
            "http://[zz]/x",
            "1a:b",
            "a b",
            "http://example.com/<>",
            "http://example.com/a[0]",
            "\u{1}",
        ] {
            assert_eq!(parse(text), json!(null), "{text}");
        }
    }

    #[test]
    fn to_text_writes_the_parts_as_gleam_does_and_leaves_an_absent_part_out() {
        let to_text = |parts: Value| answer("url.to_text", json!([parts]));
        assert_eq!(to_text(json!({ "scheme": "http", "host": "example.com", "path": "/foo", "query": "bar=baz" })), json!("http://example.com/foo?bar=baz"));
        assert_eq!(
            to_text(json!({ "scheme": "https", "userinfo": "u:p", "host": "example.com", "port": 8080, "path": "/a", "query": "b=c", "fragment": "d" })),
            json!("https://u:p@example.com:8080/a?b=c#d")
        );
        assert_eq!(to_text(json!({ "scheme": "mailto", "path": "joe@acme.com" })), json!("mailto:joe@acme.com"));
        // A host with a path that does not start with a slash gets one.
        assert_eq!(to_text(json!({ "scheme": "http", "host": "example.com", "path": "a" })), json!("http://example.com/a"));
        assert_eq!(to_text(json!({ "host": "example.com", "path": "/a" })), json!("//example.com/a"));
        assert_eq!(to_text(json!({ "scheme": "http", "host": "example.com", "port": 81 })), json!("http://example.com:81"));
        assert_eq!(to_text(json!({ "scheme": "http", "host": "example.com", "path": null, "query": null })), json!("http://example.com"));
        assert_eq!(to_text(json!({})), json!(""));
        // What parse answers, written back, is the text parse read.
        for text in ["https://u@example.com:8080/a/b?x=1#top", "/a/b", "mailto:joe@acme.com", "//example.com/a", "?q", "#f", "http://example.com"] {
            let read = answer("url.parse", json!([text]));
            assert_eq!(to_text(read), json!(text), "{text}");
        }
    }

    #[test]
    fn to_text_fails_the_run_naming_a_part_of_the_wrong_type() {
        assert_eq!(failure("url.to_text", json!([{ "port": "80" }])), "Url.toText's port must be a whole number, and this is 80");
        assert_eq!(failure("url.to_text", json!([{ "port": 1.5 }])), "Url.toText's port must be a whole number, and this is 1.5");
        assert_eq!(failure("url.to_text", json!([{ "host": 3 }])), "Url.toText's host must be text, and this is 3");
        assert_eq!(failure("url.to_text", json!([{ "path": ["a"] }])), "Url.toText's path must be text, and this is a");
        assert_eq!(failure("url.to_text", json!(["http://x"])), "Url.toText takes the parts of a URL, a dict that Url.parse answers, and this is http://x");
    }

    #[test]
    fn origin_is_absent_unless_the_scheme_is_http_or_https_and_leaves_out_the_default_port() {
        let origin = |text: &str| answer("url.origin", json!([text]));
        assert_eq!(origin("https://example.com:443/x?y"), json!("https://example.com"));
        assert_eq!(origin("http://example.com:80/x"), json!("http://example.com"));
        assert_eq!(origin("http://example.com:443/x"), json!("http://example.com:443"));
        assert_eq!(origin("https://example.com:80/x"), json!("https://example.com:80"));
        assert_eq!(origin("http://example.com:8080/x"), json!("http://example.com:8080"));
        assert_eq!(origin("HTTPS://Example.COM/x"), json!("https://example.com"));
        assert_eq!(origin("ftp://example.com/x"), json!(null));
        assert_eq!(origin("/x"), json!(null));
        assert_eq!(origin("https:///x"), json!(null));
        assert_eq!(origin("not a url"), json!(null));
    }

    #[test]
    fn merge_resolves_a_relative_url_against_an_absolute_base() {
        let merge = |base: &str, relative: &str| answer("url.merge", json!([base, relative]));
        let base = "http://example.com/a/b";
        assert_eq!(merge(base, "../c"), json!("http://example.com/c"));
        assert_eq!(merge(base, "c"), json!("http://example.com/a/c"));
        assert_eq!(merge(base, "./c/./d"), json!("http://example.com/a/c/d"));
        assert_eq!(merge(base, "../../../c"), json!("http://example.com/c"));
        assert_eq!(merge(base, "/c?q#f"), json!("http://example.com/c?q#f"));
        assert_eq!(merge("http://example.com/a/b?k=1", ""), json!("http://example.com/a/b?k=1"));
        assert_eq!(merge("http://example.com/a/b?k=1", "?z=2"), json!("http://example.com/a/b?z=2"));
        assert_eq!(merge("http://example.com/a/b?k=1", "#f"), json!("http://example.com/a/b?k=1#f"));
        assert_eq!(merge(base, "//other.com/x"), json!("http://other.com/x"));
        assert_eq!(merge(base, "https://x.org/y/../z"), json!("https://x.org/z"));
        assert_eq!(merge("http://example.com", "x"), json!("http://example.com/x"));
        assert_eq!(merge("http://example.com/a/", "b/"), json!("http://example.com/a/b/"));
        assert_eq!(merge("http://u@example.com:81/a", "b"), json!("http://u@example.com:81/b"));
        assert_eq!(merge("/a/b", "c"), json!(null));
        assert_eq!(merge("mailto:joe@acme.com", "c"), json!(null));
        assert_eq!(merge("not a url", "c"), json!(null));
        assert_eq!(merge(base, "not a url"), json!(null));
    }

    #[test]
    fn path_segments_resolves_dots_and_drops_empty_segments() {
        let segments = |text: &str| answer("url.path_segments", json!([text]));
        assert_eq!(segments("/a/b/c"), json!(["a", "b", "c"]));
        assert_eq!(segments("/a/./b/../c//d"), json!(["a", "c", "d"]));
        assert_eq!(segments("../x"), json!(["x"]));
        assert_eq!(segments("/../../x"), json!(["x"]));
        assert_eq!(segments("/"), json!([]));
        assert_eq!(segments(""), json!([]));
        assert_eq!(segments("/a%20b/c"), json!(["a%20b", "c"]));
        assert_eq!(answer("url.path_segments", json!([null])), json!([]));
    }

    #[test]
    fn parse_query_splits_decodes_and_is_absent_for_a_broken_escape() {
        let query = |text: &str| answer("url.parse_query", json!([text]));
        assert_eq!(query("a=1&b=2"), json!([["a", "1"], ["b", "2"]]));
        assert_eq!(query("a=1&b"), json!([["a", "1"], ["b", ""]]));
        assert_eq!(query("a=%41%20b&c=d+e"), json!([["a", "A b"], ["c", "d e"]]));
        assert_eq!(query("a=1&&b=2"), json!([["a", "1"], ["b", "2"]]));
        assert_eq!(query("k=v=w"), json!([["k", "v=w"]]));
        assert_eq!(query("=x"), json!([["", "x"]]));
        assert_eq!(query("a%3Db=c%26d"), json!([["a=b", "c&d"]]));
        assert_eq!(query("a=%C3%A9"), json!([["a", "é"]]));
        assert_eq!(query(""), json!([]));
        assert_eq!(query("a=%zz"), json!(null));
        assert_eq!(query("a=1&b=%2"), json!(null));
        assert_eq!(query("a=%ff"), json!(null));
        assert_eq!(answer("url.parse_query", json!([null])), json!(null));
    }

    #[test]
    fn query_to_text_encodes_each_key_and_value() {
        let text = |pairs: Value| answer("url.query_to_text", json!([pairs]));
        assert_eq!(text(json!([["a", "1"], ["b", "x y&z"]])), json!("a=1&b=x%20y%26z"));
        assert_eq!(text(json!([["a b", "é"]])), json!("a%20b=%C3%A9"));
        assert_eq!(text(json!([["a", ""]])), json!("a="));
        assert_eq!(text(json!([])), json!(""));
        assert_eq!(failure("url.query_to_text", json!([[["a"]]])), "Url.queryToText takes pairs of a key and a value, and this is a");
        assert_eq!(failure("url.query_to_text", json!([[["a", 1]]])), "Url.queryToText takes pairs of a key and a value, and this is a,1");
    }

    #[test]
    fn percent_encode_leaves_only_the_unreserved_characters() {
        let encode = |text: &str| answer("url.percent_encode", json!([text]));
        assert_eq!(encode("100% great"), json!("100%25%20great"));
        assert_eq!(encode("a/b?c=d&e+f~g-h_i.j"), json!("a%2Fb%3Fc%3Dd%26e%2Bf~g-h_i.j"));
        // The five characters JavaScript's encodeURIComponent leaves.
        assert_eq!(encode("!'()*"), json!("%21%27%28%29%2A"));
        assert_eq!(encode("é😀"), json!("%C3%A9%F0%9F%98%80"));
        assert_eq!(encode(""), json!(""));
        assert_eq!(answer("url.percent_encode", json!([null])), json!(null));
    }

    #[test]
    fn percent_decode_is_absent_for_a_broken_escape_and_leaves_a_plus_alone() {
        let decode = |text: &str| answer("url.percent_decode", json!([text]));
        assert_eq!(decode("100%25%20great+fun"), json!("100% great+fun"));
        assert_eq!(decode("%C3%A9%F0%9F%98%80"), json!("é😀"));
        assert_eq!(decode("a%2fb%2Fc"), json!("a/b/c"));
        assert_eq!(decode("plain é"), json!("plain é"));
        assert_eq!(decode(""), json!(""));
        assert_eq!(decode("%zz"), json!(null));
        assert_eq!(decode("100%2"), json!(null));
        assert_eq!(decode("100%"), json!(null));
        // Bytes that are no text once decoded.
        assert_eq!(decode("%ff"), json!(null));
        assert_eq!(decode("%C3"), json!(null));
        assert_eq!(answer("url.percent_decode", json!([null])), json!(null));
    }

    #[test]
    fn what_percent_encode_writes_percent_decode_reads_back() {
        for text in ["", "a b", "100%", "é😀", "a/b?c=d&e+f", "~-_.", "%41"] {
            let encoded = answer("url.percent_encode", json!([text]));
            assert_eq!(answer("url.percent_decode", json!([encoded])), json!(text), "{text}");
        }
    }

    #[test]
    fn every_url_id_of_the_vocabulary_has_an_arm() {
        for (id, arity) in [
            ("url.parse", 1),
            ("url.to_text", 1),
            ("url.origin", 1),
            ("url.merge", 2),
            ("url.path_segments", 1),
            ("url.parse_query", 1),
            ("url.query_to_text", 1),
            ("url.percent_encode", 1),
            ("url.percent_decode", 1),
        ] {
            let args = vec![Js::Null; arity];
            let around = Surroundings { services: crate::env_services::current(), now: Some(0.0), limits: Limits::default() };
            let result = apply_namespaced(id, &args, around);
            assert!(!matches!(&result, Err(crate::eval::EvalError::Thrown { message, .. }) if message.contains("unknown built-in")), "{id}: {result:?}");
        }
    }
}
