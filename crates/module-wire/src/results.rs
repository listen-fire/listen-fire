//! Every protocol result a module answers, validated as the TypeScript
//! client validates it (`parseWireResult` over `METHODS[method].result`,
//! packages/engine-contracts/protocol.ts): a process module's answer is a
//! safety boundary, so the check is always on. A schema here is a port of
//! the zod one, with zod's output: an object's declared keys in declaration
//! order (absent optional ones left out), then — for a `passthrough` object
//! only — its other keys in their own order; a stripping object drops them.
//! A refusal is worded as `RemoteResponseShapeError` words one: what came
//! back, then the first issue and its path.

use crate::json::{Js, Obj};
use crate::envelope::received;

#[derive(Clone)]
enum S {
    Unknown,
    Str,
    /// `z.string().min(1)`.
    NonEmptyStr,
    Num,
    /// `z.number().int().min(min).max(max)`.
    IntIn(i64, i64),
    Bool,
    Null,
    Literal(&'static str),
    LiteralTrue,
    Enum(&'static [&'static str]),
    Nullable(Box<S>),
    Array(Box<S>),
    Record(Box<S>),
    Object { fields: Vec<(&'static str, S, bool)>, passthrough: bool },
    Union(Vec<S>),
    /// A discriminated union: the member whose `key` literal the value names.
    Tagged { key: &'static str, members: Vec<(&'static str, S)> },
}

fn obj(fields: Vec<(&'static str, S, bool)>) -> S {
    S::Object { fields, passthrough: false }
}

fn loose(fields: Vec<(&'static str, S, bool)>) -> S {
    S::Object { fields, passthrough: true }
}

fn req(name: &'static str, s: S) -> (&'static str, S, bool) {
    (name, s, false)
}

fn opt(name: &'static str, s: S) -> (&'static str, S, bool) {
    (name, s, true)
}

fn arr(s: S) -> S {
    S::Array(Box::new(s))
}

fn nullable(s: S) -> S {
    S::Nullable(Box::new(s))
}

fn record(s: S) -> S {
    S::Record(Box::new(s))
}

/// `extend`: the base's fields with `more` added or replacing (zod keeps a
/// replaced key at its first place).
fn extend(base: S, more: Vec<(&'static str, S, bool)>, passthrough: Option<bool>) -> S {
    let S::Object { mut fields, passthrough: was } = base else { unreachable!("only an object is extended") };
    for field in more {
        match fields.iter_mut().find(|f| f.0 == field.0) {
            Some(existing) => *existing = field,
            None => fields.push(field),
        }
    }
    S::Object { fields, passthrough: passthrough.unwrap_or(was) }
}

// ── The protocol's shapes (protocol.ts), as far as results reach them ────────

fn position_identity() -> S {
    S::Tagged {
        key: "kind",
        members: vec![
            ("stable", obj(vec![req("kind", S::Literal("stable")), req("recordId", S::Str), opt("data", S::Unknown)])),
            ("unstable", obj(vec![req("kind", S::Literal("unstable")), req("data", S::Unknown)])),
        ],
    }
}

fn ephemeral_origin_ref() -> S {
    S::Union(vec![
        obj(vec![req("kind", S::Literal("extract")), req("extractStepId", S::Str), req("nodeId", S::Str)]),
        obj(vec![req("kind", S::Literal("transform")), req("transformName", S::Str), req("emissionIndex", S::Num), req("nodeId", S::Str)]),
        obj(vec![req("kind", S::Literal("resource")), opt("resourceId", S::Str), req("nodeId", S::Str)]),
    ])
}

fn external_record_ref() -> S {
    obj(vec![req("adapterType", S::Str), req("externalId", S::Str), opt("recordType", S::Str), opt("url", S::Str), req("data", record(S::Unknown))])
}

/// `WireResolveCandidate`: a record, and the target's own verdict that its
/// rule found exactly it.
fn resolve_candidate() -> S {
    obj(vec![
        req("adapterType", S::Str),
        req("externalId", S::Str),
        opt("recordType", S::Str),
        opt("url", S::Str),
        req("data", record(S::Unknown)),
        opt("exact", S::Bool),
    ])
}

fn wire_file_ref() -> S {
    obj(vec![
        opt("__brand", S::Literal("FileRef")),
        opt("name", S::Str),
        opt("contentType", S::Str),
        opt("size", S::Num),
        opt("source", obj(vec![req("ownerAdapterType", S::Str), req("handle", S::Str)])),
        opt("url", S::Str),
    ])
}

fn wire_resource() -> S {
    obj(vec![
        opt("id", S::Str),
        opt("externalId", S::Str),
        opt("type", S::Enum(&["URL", "EMAIL", "WHATSAPP", "FILE", "TEXT"])),
        opt("name", S::Str),
        opt("url", nullable(S::Str)),
        opt("fileRef", wire_file_ref()),
        opt("contentType", nullable(S::Str)),
        opt("data", record(S::Unknown)),
        opt("content", S::Str),
        opt("metadata", record(S::Unknown)),
        opt("facts", arr(obj(vec![req("s", S::Str), req("p", S::Str), req("o", S::Str), opt("t", S::Str)]))),
        opt("provenance", extend(external_record_ref(), vec![opt("field", S::Str)], None)),
    ])
}

fn field_evidence() -> S {
    obj(vec![
        opt("quote", S::Str),
        opt("startOffset", S::Num),
        opt("endOffset", S::Num),
        opt("type", S::Enum(&["extraction", "user_edit", "retrieval"])),
        opt("sourceResourceRef", obj(vec![opt("externalId", S::Str), opt("fileRef", S::Unknown)])),
    ])
}

fn source_position() -> S {
    obj(vec![
        req("adapterType", S::Str),
        req("recordType", nullable(S::Str)),
        req("identity", position_identity()),
        opt("originRef", ephemeral_origin_ref()),
        opt("evidence", record(field_evidence())),
        opt("resources", arr(extend(wire_resource(), vec![opt("fileRef", S::Unknown)], None))),
    ])
}

fn landed_position() -> S {
    extend(source_position(), vec![req("recordType", S::Str)], None)
}

/// `fields`: values of the fields the request named, by the names it sent
/// them under; a name left out is asked for with `getFieldValue`.
fn related_result() -> S {
    obj(vec![req("position", landed_position()), opt("edgeId", S::Str), opt("fields", record(S::Unknown))])
}

fn related_page() -> S {
    obj(vec![req("items", arr(related_result())), opt("nextCursor", S::Unknown), opt("more", S::Bool)])
}

fn schema_type_descriptor() -> S {
    let described = loose(vec![req("fieldId", S::Str), opt("brands", arr(S::NonEmptyStr))]);
    loose(vec![
        req("typeId", S::Str),
        req("displayName", S::Str),
        req("fields", arr(described.clone())),
        req("references", arr(described)),
        opt("deletable", S::Bool),
        opt(
            "refusals",
            arr(loose(vec![
                req("kind", S::Str),
                opt("description", S::Str),
                opt("fields", record(loose(vec![req("kind", S::Str), opt("cardinality", S::Enum(&["one", "many"]))]))),
            ])),
        ),
    ])
}

fn actor() -> S {
    obj(vec![req("type", S::Enum(&["user", "api-token", "system"])), req("id", nullable(S::Str))])
}

fn discriminable_event() -> S {
    obj(vec![
        req("payload", S::Unknown),
        opt("idempotencyKey", S::Str),
        opt("externalId", S::Str),
        opt("tag", S::Str),
        opt("actor", actor()),
        opt("occurredAt", S::Str),
        opt("changeType", S::Enum(&["create", "update", "delete"])),
        opt("eventType", S::Str),
        opt("recordType", S::Str),
        opt("changedFields", arr(S::Str)),
    ])
}

fn write_result() -> S {
    extend(external_record_ref(), vec![opt("events", arr(S::Unknown))], Some(true))
}

fn await_landing() -> S {
    obj(vec![opt("recordId", S::Str), opt("recordType", S::Str), req("fields", record(S::Unknown)), opt("unknown", arr(S::NonEmptyStr))])
}

/// `WireArrival`: an arrival names its identity; a gone one names none. From
/// 2.6 one on a root edge names no key, and one may carry its parents, what
/// it is about, the listen it is not for, whether its module took the
/// listen's filter and when it happened at its provider.
fn arrival() -> S {
    S::Union(vec![
        obj(vec![
            req("edge", S::NonEmptyStr),
            opt("key", S::NonEmptyStr),
            req("identity", S::NonEmptyStr),
            opt("version", S::Str),
            req("landing", await_landing()),
            opt("parents", arr(nullable(await_landing()))),
            opt("about", obj(vec![req("recordType", S::NonEmptyStr), req("externalId", S::NonEmptyStr)])),
            opt("notFor", S::NonEmptyStr),
            opt("takenApplied", S::Bool),
            opt("occurredAt", S::NonEmptyStr),
            // 2.7 through 2.9 modules still say who acted; from 2.10 a host reads none of it.
            opt("actor", S::Unknown),
        ]),
        obj(vec![req("edge", S::NonEmptyStr), req("key", S::NonEmptyStr), req("gone", S::LiteralTrue)]),
    ])
}

/// The result schema of `method`; None for a method whose result this host
/// does not yet hold to its schema (named in the module's callers).
fn result_schema(method: &str) -> Option<S> {
    Some(match method {
        "listEntryPoints" => arr(loose(vec![req("typeId", S::Str), req("displayName", S::Str), req("writable", S::Bool), req("readable", S::Bool)])),
        "describe" => nullable(schema_type_descriptor()),
        "edgesFrom" => nullable(loose(vec![
            req("descriptor", schema_type_descriptor()),
            opt("targetPositions", record(landed_position())),
            opt("nextCursor", S::Unknown),
        ])),
        // `resolveEntity` coerces a bare array first (`preprocess`).
        "resolveEntity" => obj(vec![req("candidates", arr(resolve_candidate()))]),
        "getFieldValue" | "invokeFieldFunction" => S::Unknown,
        "getRelated" => arr(related_result()),
        "iterateRelated" | "iterateRelatedPage" => related_page(),
        "preprocessInbound" => obj(vec![req("events", arr(discriminable_event())), opt("arrivals", arr(arrival())), opt("checkpoint", S::Unknown)]),
        // A poll of a listenable edge, shared by the listens on it (2.6).
        // `pollAgainAt` (2.7): when the edge is next worth polling.
        "poll" => obj(vec![req("arrivals", arr(arrival())), opt("cursor", S::Unknown), opt("pollAgainAt", S::NonEmptyStr)]),
        "listEventTypes" => arr(obj(vec![
            req("tag", S::Str),
            req("positionType", S::Str),
            opt("match", obj(vec![req("path", S::Str), req("equals", S::Union(vec![S::Str, arr(S::Str)]))])),
        ])),
        "createRecord" => write_result(),
        "updateRecord" => S::Union(vec![
            extend(write_result(), vec![opt("association", S::Enum(&["made", "already", "unsupported", "none"]))], None),
            obj(vec![req("notFound", S::LiteralTrue)]),
        ]),
        "deleteRecord" => loose(vec![opt("events", arr(S::Unknown))]),
        "linkRecords" => obj(vec![req("created", S::Bool)]),
        "unlinkRecords" => obj(vec![req("removed", S::Bool)]),
        "ensureEventSubscription" => nullable(obj(vec![opt("externalId", S::Str), opt("secret", S::Str), opt("expiresAt", S::Str)])),
        "refreshEventSubscription" => nullable(obj(vec![opt("expiresAt", S::Str)])),
        "removeEventSubscription" => S::Null,
        "awaitKeys" => arr(S::Union(vec![obj(vec![req("key", S::NonEmptyStr)]), obj(vec![req("gone", S::LiteralTrue)])])),
        "checkInbound" => S::Tagged {
            key: "outcome",
            members: vec![
                (
                    "accepted",
                    obj(vec![
                        req("outcome", S::Literal("accepted")),
                        req("events", arr(discriminable_event())),
                        opt("arrivals", arr(arrival())),
                        opt("checkpoint", S::Unknown),
                        opt("deliveryId", S::Str),
                        opt("reply", obj(vec![req("status", S::IntIn(200, 299)), opt("text", S::Str), opt("html", S::Str), opt("json", S::Unknown)])),
                    ]),
                ),
                ("refused", obj(vec![req("outcome", S::Literal("refused")), opt("status", S::Num)])),
                ("reply", obj(vec![req("outcome", S::Literal("reply")), req("status", S::Num), opt("text", S::Str), opt("html", S::Str), opt("json", S::Unknown)])),
            ],
        },
        "readRecord" => nullable(record(S::Unknown)),
        "describeOpaqueId" => nullable(S::Str),
        "resolveFileRef" => S::Union(vec![obj(vec![req("url", S::Str), opt("contentType", S::Str)]), obj(vec![req("stored", S::Unknown), opt("contentType", S::Str)])]),
        _ => return None,
    })
}

struct Issue {
    message: String,
    path: Vec<String>,
}

fn kind_of(value: Option<&Js>) -> &'static str {
    match value {
        None => "undefined",
        Some(Js::Null) => "null",
        Some(Js::Bool(_)) => "boolean",
        Some(Js::Num(_)) => "number",
        Some(Js::Str(_)) => "string",
        Some(Js::Arr(_)) => "array",
        Some(Js::Obj(_)) => "object",
    }
}

fn expected(what: &str, value: Option<&Js>) -> Issue {
    Issue { message: format!("Invalid input: expected {what}, received {}", kind_of(value)), path: Vec::new() }
}

fn at(mut issue: Issue, key: String) -> Issue {
    issue.path.insert(0, key);
    issue
}

/// `schema.parse(value)`: the value zod hands back, or its first issue.
/// `value` None is `undefined` (an absent member).
fn parse(schema: &S, value: Option<&Js>) -> Result<Option<Js>, Issue> {
    match schema {
        S::Unknown => Ok(value.cloned()),
        S::Str => match value {
            Some(v @ Js::Str(_)) => Ok(Some(v.clone())),
            _ => Err(expected("string", value)),
        },
        S::NonEmptyStr => match value {
            Some(Js::Str(text)) if text.is_empty() => Err(Issue { message: "Too small: expected string to have >=1 characters".into(), path: Vec::new() }),
            Some(v @ Js::Str(_)) => Ok(Some(v.clone())),
            _ => Err(expected("string", value)),
        },
        S::Num => match value {
            Some(v @ Js::Num(_)) => Ok(Some(v.clone())),
            _ => Err(expected("number", value)),
        },
        S::IntIn(min, max) => match value {
            Some(v @ Js::Num(n)) => {
                let n = n.as_f64().unwrap_or(f64::NAN);
                let issue = |message: String| Err(Issue { message, path: Vec::new() });
                if n.fract() != 0.0 {
                    issue("Invalid input: expected int, received number".into())
                } else if n < *min as f64 {
                    issue(format!("Too small: expected number to be >={min}"))
                } else if n > *max as f64 {
                    issue(format!("Too big: expected number to be <={max}"))
                } else {
                    Ok(Some(v.clone()))
                }
            }
            _ => Err(expected("number", value)),
        },
        S::Bool => match value {
            Some(v @ Js::Bool(_)) => Ok(Some(v.clone())),
            _ => Err(expected("boolean", value)),
        },
        S::Null => match value {
            Some(Js::Null) => Ok(Some(Js::Null)),
            _ => Err(expected("null", value)),
        },
        S::Literal(text) => match value {
            Some(Js::Str(s)) if s == text => Ok(Some(Js::str(*text))),
            _ => Err(Issue { message: format!("Invalid input: expected \"{text}\""), path: Vec::new() }),
        },
        S::LiteralTrue => match value {
            Some(Js::Bool(true)) => Ok(Some(Js::Bool(true))),
            _ => Err(Issue { message: "Invalid input: expected true".into(), path: Vec::new() }),
        },
        S::Enum(options) => match value {
            Some(Js::Str(s)) if options.contains(&s.as_str()) => Ok(Some(Js::Str(s.clone()))),
            _ => Err(Issue {
                message: format!("Invalid option: expected one of {}", options.iter().map(|o| format!("\"{o}\"")).collect::<Vec<_>>().join("|")),
                path: Vec::new(),
            }),
        },
        S::Nullable(inner) => match value {
            Some(Js::Null) => Ok(Some(Js::Null)),
            _ => parse(inner, value),
        },
        S::Array(inner) => match value {
            Some(Js::Arr(items)) => {
                let mut out = Vec::with_capacity(items.len());
                for (i, item) in items.iter().enumerate() {
                    // A member that parses to `undefined` stays a hole-free `undefined`, which JSON writes as null.
                    out.push(parse(inner, Some(item)).map_err(|e| at(e, i.to_string()))?.unwrap_or(Js::Null));
                }
                Ok(Some(Js::Arr(out)))
            }
            _ => Err(expected("array", value)),
        },
        S::Record(inner) => match value {
            Some(Js::Obj(map)) => {
                let mut out = Obj::new();
                for (k, v) in map {
                    if let Some(parsed) = parse(inner, Some(v)).map_err(|e| at(e, k.clone()))? {
                        out.insert(k.clone(), parsed);
                    }
                }
                Ok(Some(Js::Obj(out)))
            }
            _ => Err(expected("record", value)),
        },
        S::Object { fields, passthrough } => {
            let Some(Js::Obj(map)) = value else { return Err(expected("object", value)) };
            let mut out = Obj::new();
            for (name, field, optional) in fields {
                let member = map.get(*name);
                if member.is_none() && *optional {
                    continue;
                }
                if let Some(parsed) = parse(field, member).map_err(|e| at(e, name.to_string()))? {
                    out.insert(name.to_string(), parsed);
                }
            }
            if *passthrough {
                for (k, v) in map {
                    if !fields.iter().any(|f| f.0 == k) {
                        out.insert(k.clone(), v.clone());
                    }
                }
            }
            Ok(Some(Js::Obj(out)))
        }
        S::Union(members) => members
            .iter()
            .find_map(|member| parse(member, value).ok())
            .ok_or_else(|| Issue { message: "Invalid input".into(), path: Vec::new() }),
        S::Tagged { key, members } => {
            let Some(Js::Obj(_)) = value else { return Err(expected("object", value)) };
            let tag = value.and_then(|v| v.get(key)).and_then(Js::as_str);
            match members.iter().find(|(name, _)| Some(*name) == tag) {
                Some((_, member)) => parse(member, value),
                None => Err(at(Issue { message: "Invalid input".into(), path: Vec::new() }, key.to_string())),
            }
        }
    }
}

/// `parseWireResult(METHODS[method].result, raw, {method, adapter})`.
pub fn check(method: &str, adapter: &str, raw: &Js) -> Result<Js, String> {
    let Some(schema) = result_schema(method) else { return Ok(raw.clone()) };
    // `resolveEntity`'s preprocess: a bare array is its candidates.
    let coerced;
    let input = match (method, raw) {
        ("resolveEntity", Js::Arr(_)) => {
            let mut map = Obj::new();
            map.insert("candidates".into(), raw.clone());
            coerced = Js::Obj(map);
            &coerced
        }
        _ => raw,
    };
    match parse(&schema, Some(input)) {
        Ok(parsed) => Ok(parsed.unwrap_or(Js::Null)),
        Err(issue) => {
            let path = if issue.path.is_empty() { "(root)".to_string() } else { issue.path.join(".") };
            Err(format!(
                "Remote adapter \"{adapter}\" returned an unexpected shape from \"{method}\": {}. {} at {path}",
                received(raw),
                issue.message
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn js(text: &str) -> Js {
        Js::parse(text.as_bytes()).unwrap()
    }

    #[test]
    fn a_stripping_object_keeps_its_declared_keys_in_declared_order() {
        let checked = check("listEventTypes", "a", &js(r#"[{"positionType":"C","tag":"t","extra":1}]"#)).unwrap();
        assert_eq!(checked.to_json(), r#"[{"tag":"t","positionType":"C"}]"#);
    }

    #[test]
    fn a_passthrough_object_keeps_the_rest_after_its_declared_keys() {
        let checked = check("createRecord", "a", &js(r#"{"data":{},"z":1,"externalId":"e","adapterType":"x"}"#)).unwrap();
        assert_eq!(checked.to_json(), r#"{"adapterType":"x","externalId":"e","data":{},"z":1}"#);
    }

    #[test]
    fn check_inbound_keeps_the_delivery_id_a_module_names() {
        let checked = check("checkInbound", "mail", &js(r#"{"outcome":"accepted","events":[],"deliveryId":"d-1","extra":1}"#)).unwrap();
        assert_eq!(checked.to_json(), r#"{"outcome":"accepted","events":[],"deliveryId":"d-1"}"#);
        assert!(check("checkInbound", "mail", &js(r#"{"outcome":"accepted","events":[],"deliveryId":7}"#)).is_err());
    }

    #[test]
    fn an_acceptance_s_reply_is_a_success() {
        let accepted = |status: &str| check("checkInbound", "mail", &js(&format!(r#"{{"outcome":"accepted","events":[],"reply":{{"status":{status},"json":{{}}}}}}"#)));
        assert_eq!(accepted("201").unwrap().get("reply").map(Js::to_json), Some(r#"{"status":201,"json":{}}"#.into()));
        for (status, issue) in [
            ("199", "Too small: expected number to be >=200"),
            ("300", "Too big: expected number to be <=299"),
            ("503", "Too big: expected number to be <=299"),
            ("200.5", "Invalid input: expected int, received number"),
            (r#""200""#, "Invalid input: expected number, received string"),
        ] {
            assert!(accepted(status).unwrap_err().ends_with(&format!("{issue} at reply.status")), "{status}");
        }
        // A module's own reply, which runs nothing, may say anything.
        assert!(check("checkInbound", "mail", &js(r#"{"outcome":"reply","status":503}"#)).is_ok());
    }

    #[test]
    fn a_fields_brands_are_names_and_nothing_else() {
        let described = |brands: &str| format!(r#"{{"typeId":"t","displayName":"T","fields":[{{"fieldId":"f","brands":{brands}}}],"references":[]}}"#);
        assert!(check("describe", "mail", &js(&described(r#"["claim:email/address"]"#))).is_ok());
        assert!(check("describe", "mail", &js(&described("[1]"))).is_err());
        assert!(check("describe", "mail", &js(&described(r#"[""]"#))).is_err());
    }

    #[test]
    fn arrivals_ride_on_a_deliverys_reading_and_name_their_identity() {
        let landed = r#"{"edge":"Comments","key":"thread:c1","identity":"k1","landing":{"fields":{"Text":"hi"}}}"#;
        let gone = r#"{"edge":"Comments","key":"thread:c2","gone":true}"#;
        let read = check("preprocessInbound", "acme", &js(&format!(r#"{{"events":[],"arrivals":[{landed},{gone}]}}"#))).unwrap();
        assert_eq!(read.get("arrivals").map(Js::to_json), Some(format!("[{landed},{gone}]")));
        let accepted = check("checkInbound", "mail", &js(&format!(r#"{{"outcome":"accepted","events":[],"arrivals":[{landed}]}}"#))).unwrap();
        assert_eq!(accepted.get("arrivals").map(Js::to_json), Some(format!("[{landed}]")));
        let unnamed = r#"{"events":[],"arrivals":[{"edge":"Comments","key":"thread:c1","landing":{"fields":{}}}]}"#;
        assert!(check("preprocessInbound", "acme", &js(unnamed)).unwrap_err().contains("Invalid input at arrivals.0"));
    }

    #[test]
    fn a_2_6_poll_of_an_edge_answers_its_arrivals_and_a_cursor() {
        let note = r#"{"edge":"Notes","identity":"n1","version":"0","landing":{"recordId":"n1","fields":{"Title":"a"}},"takenApplied":true}"#;
        let read = check("poll", "feed", &js(&format!(r#"{{"arrivals":[{note}],"cursor":7}}"#))).unwrap();
        assert_eq!(read.to_json(), format!(r#"{{"arrivals":[{note}],"cursor":7}}"#));
        assert_eq!(check("poll", "feed", &js(r#"{"arrivals":[]}"#)).unwrap().to_json(), r#"{"arrivals":[]}"#, "no cursor: none kept");
        let unnamed = r#"{"arrivals":[{"edge":"Notes","landing":{"fields":{}}}]}"#;
        assert!(check("poll", "feed", &js(unnamed)).is_err(), "an arrival names its identity");
        assert!(check("poll", "feed", &js(r#"{"cursor":7}"#)).is_err(), "no arrivals");
    }

    #[test]
    fn a_2_7_poll_answer_may_say_when_the_edge_is_next_worth_polling() {
        let answer = r#"{"arrivals":[],"cursor":7,"pollAgainAt":"2026-11-02T08:30:00.000Z"}"#;
        assert_eq!(check("poll", "feed", &js(answer)).unwrap().to_json(), answer);
        assert!(check("poll", "feed", &js(r#"{"arrivals":[],"pollAgainAt":30}"#)).is_err(), "an instant, written as text");
    }

    #[test]
    fn a_0_12_poll_answer_of_events_is_refused_naming_arrivals() {
        let refused = check("poll", "feed", &js(r#"{"events":[],"checkpoint":7}"#)).unwrap_err();
        assert!(refused.contains("arrivals"), "{refused}");
    }

    #[test]
    fn a_2_6_arrival_on_a_root_edge_names_no_key_and_may_carry_its_parents_and_its_listen() {
        let root = r#"{"edge":"Company","identity":"company-1","landing":{"recordId":"company-1","fields":{"id":"company-1","Name":"Osprey"}},"parents":[{"fields":{"Name":null},"unknown":["Name"]},null],"about":{"recordType":"Company","externalId":"company-1"},"notFor":"listen:watch:on_failure","takenApplied":true,"occurredAt":"2026-10-31T10:00:00Z"}"#;
        let read = check("preprocessInbound", "acme", &js(&format!(r#"{{"events":[],"arrivals":[{root}]}}"#))).unwrap();
        assert_eq!(read.get("arrivals").map(Js::to_json), Some(format!("[{root}]")));
        for wrong in [r#""notFor":"""#, r#""takenApplied":"yes""#, r#""about":{"recordType":"Company"}"#, r#""parents":[1]"#, r#""occurredAt":"""#] {
            let arrival = format!(r#"{{"edge":"Company","identity":"c1","landing":{{"fields":{{}}}},{wrong}}}"#);
            assert!(check("preprocessInbound", "acme", &js(&format!(r#"{{"events":[],"arrivals":[{arrival}]}}"#))).is_err(), "{wrong}");
        }
    }

    #[test]
    fn an_arrival_from_a_2_9_module_may_still_say_who_acted() {
        let arrival = r#"{"edge":"Messages","key":"C1","identity":"C1:1.0","landing":{"fields":{}},"actor":{"identifier":"U1","scheme":"opaque","label":"U1"}}"#;
        assert!(check("preprocessInbound", "slack", &js(&format!(r#"{{"events":[],"arrivals":[{arrival}]}}"#))).is_ok());
    }

    #[test]
    fn await_keys_answer_a_key_or_gone_per_head() {
        assert_eq!(check("awaitKeys", "acme", &js(r#"[{"key":"thread:c1"},{"gone":true}]"#)).unwrap().to_json(), r#"[{"key":"thread:c1"},{"gone":true}]"#);
        assert!(check("awaitKeys", "acme", &js(r#"[{"gone":false}]"#)).is_err());
    }

    #[test]
    fn an_empty_text_names_no_arrival_and_no_key() {
        assert!(check("awaitKeys", "acme", &js(r#"[{"key":""}]"#)).is_err());
        for empty in [
            r#"{"edge":"","key":"k","identity":"i","landing":{"fields":{}}}"#,
            r#"{"edge":"Comments","key":"","identity":"i","landing":{"fields":{}}}"#,
            r#"{"edge":"Comments","key":"k","identity":"","landing":{"fields":{}}}"#,
            r#"{"edge":"Comments","key":"","gone":true}"#,
        ] {
            assert!(check("preprocessInbound", "acme", &js(&format!(r#"{{"events":[],"arrivals":[{empty}]}}"#))).is_err(), "{empty}");
        }
    }

    #[test]
    fn resolve_entity_takes_a_bare_array_of_candidates() {
        assert_eq!(check("resolveEntity", "a", &js("[]")).unwrap().to_json(), r#"{"candidates":[]}"#);
    }

    #[test]
    fn a_candidate_keeps_its_exact_and_refuses_one_that_is_no_boolean() {
        let candidate = |exact: &str| format!(r#"{{"candidates":[{{"adapterType":"a","externalId":"1","data":{{}}{exact}}}]}}"#);
        for kept in [candidate(r#","exact":true"#), candidate(r#","exact":false"#), candidate("")] {
            assert_eq!(check("resolveEntity", "a", &js(&kept)).unwrap().to_json(), kept);
        }
        let refused = check("resolveEntity", "a", &js(&candidate(r#","exact":"yes""#))).unwrap_err();
        assert!(refused.contains("candidates.0.exact"), "{refused}");
    }

    #[test]
    fn a_related_record_keeps_the_fields_it_came_with() {
        let item = r#"{"position":{"adapterType":"a","recordType":"Channel","identity":{"kind":"stable","recordId":"C1"}},"fields":{"Name":"alerts","Topic":null,"Members":["U1"]}}"#;
        assert_eq!(check("getRelated", "acme", &js(&format!("[{item}]"))).unwrap().to_json(), format!("[{item}]"));
        let page = format!(r#"{{"items":[{item}],"nextCursor":"c2"}}"#);
        assert_eq!(check("iterateRelatedPage", "acme", &js(&page)).unwrap().to_json(), page);
        let cut = format!(r#"{{"items":[{item}],"more":true}}"#);
        assert_eq!(check("iterateRelatedPage", "acme", &js(&cut)).unwrap().to_json(), cut, "a last page may say the module stopped at its own ceiling");
        let listed = r#"[{"position":{"adapterType":"a","recordType":"Channel","identity":{"kind":"stable","recordId":"C1"}},"fields":["Name"]}]"#;
        assert!(check("getRelated", "acme", &js(listed)).is_err(), "fields are values by name, not a list");
    }

    #[test]
    fn a_refusal_names_what_came_back_and_where_it_failed() {
        let refused = check("getRelated", "acme", &js(r#"[{"position":{"adapterType":"a","recordType":null,"identity":{"kind":"unstable","data":1}}}]"#)).unwrap_err();
        assert_eq!(
            refused,
            "Remote adapter \"acme\" returned an unexpected shape from \"getRelated\": received an array (1 item). Invalid input: expected string, received null at 0.position.recordType"
        );
        assert!(check("updateRecord", "a", &js(r#"{"notFound":true}"#)).is_ok());
    }
}
