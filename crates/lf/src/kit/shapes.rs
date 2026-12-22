//! The shapes of a real system's answers: field names and type names, never a value.
//! `modules test --live` records them once from the person's own account; every later
//! run holds the fake's answers to them, for a vendor that publishes no description.

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::{json, Map, Value};

use super::paths::{is_sign_in, segment_prefix_removed};
use super::proxy::{Answered, Exchange, Traffic};
use super::report::{MessageFailure, Messages, Unchecked};

#[derive(Debug, Clone, PartialEq)]
pub enum Shape {
    Text,
    Number,
    Boolean,
    Null,
    List(Box<Shape>),
    Fields(BTreeMap<String, Shape>),
    OneOf(Vec<Shape>),
    /// Nothing was seen to say: the element of a list that was always empty.
    Unknown,
}

pub const FILE_NAME: &str = "kit-shapes.json";
const VERSION: u64 = 1;

pub fn shape_of(value: &Value) -> Shape {
    match value {
        Value::String(_) => Shape::Text,
        Value::Number(_) => Shape::Number,
        Value::Bool(_) => Shape::Boolean,
        Value::Null => Shape::Null,
        Value::Array(items) => Shape::List(Box::new(items.iter().map(shape_of).fold(Shape::Unknown, merged))),
        Value::Object(members) => Shape::Fields(members.iter().map(|(name, member)| (name.clone(), shape_of(member))).collect()),
    }
}

/// What both answers could have been.
pub fn merged(a: Shape, b: Shape) -> Shape {
    match (a, b) {
        (Shape::Unknown, other) | (other, Shape::Unknown) => other,
        (Shape::List(a), Shape::List(b)) => Shape::List(Box::new(merged(*a, *b))),
        (Shape::Fields(mut a), Shape::Fields(b)) => {
            for (name, shape) in b {
                let combined = match a.remove(&name) {
                    Some(seen) => merged(seen, shape),
                    None => shape,
                };
                a.insert(name, combined);
            }
            Shape::Fields(a)
        }
        (a, b) if a == b => a,
        (a, b) => {
            let mut members: Vec<Shape> = Vec::new();
            for shape in members_of(a).into_iter().chain(members_of(b)) {
                match members.iter().position(|seen| std::mem::discriminant(seen) == std::mem::discriminant(&shape)) {
                    Some(at) => {
                        let seen = members.remove(at);
                        members.insert(at, merged(seen, shape));
                    }
                    None => members.push(shape),
                }
            }
            members.sort_by_key(rank);
            if members.len() == 1 { members.remove(0) } else { Shape::OneOf(members) }
        }
    }
}

fn members_of(shape: Shape) -> Vec<Shape> {
    match shape {
        Shape::OneOf(members) => members,
        Shape::Unknown => Vec::new(),
        other => vec![other],
    }
}

/// A fixed order, so the same answers always give the same file.
fn rank(shape: &Shape) -> u8 {
    match shape {
        Shape::Null => 0,
        Shape::Boolean => 1,
        Shape::Number => 2,
        Shape::Text => 3,
        Shape::List(_) => 4,
        Shape::Fields(_) => 5,
        Shape::OneOf(_) | Shape::Unknown => 6,
    }
}

fn is_of(shape: &Shape, value: &Value) -> bool {
    matches!(
        (shape, value),
        (Shape::Text, Value::String(_)) | (Shape::Number, Value::Number(_)) | (Shape::Boolean, Value::Bool(_)) | (Shape::Null, Value::Null) | (Shape::List(_), Value::Array(_)) | (Shape::Fields(_), Value::Object(_)) | (Shape::Unknown, _)
    )
}

fn named_value(value: &Value) -> &'static str {
    match value {
        Value::String(_) => "text",
        Value::Number(_) => "a number",
        Value::Bool(_) => "true or false",
        Value::Null => "null",
        Value::Array(_) => "a list",
        Value::Object(_) => "an object",
    }
}

fn named_shape(shape: &Shape) -> String {
    match shape {
        Shape::Text => "text".into(),
        Shape::Number => "a number".into(),
        Shape::Boolean => "true or false".into(),
        Shape::Null => "null".into(),
        Shape::List(_) => "a list".into(),
        Shape::Fields(_) => "an object".into(),
        Shape::OneOf(members) => members.iter().map(named_shape).collect::<Vec<_>>().join(" or "),
        Shape::Unknown => "anything".into(),
    }
}

/// What in `value` the shape never saw: a field it lacks, or a type it has not met in that place. `at` is the name of the value's place.
pub fn check_against(shape: &Shape, value: &Value, at: &str) -> Vec<String> {
    let mut found = Vec::new();
    check(shape, value, at, &mut found);
    found
}

fn check(shape: &Shape, value: &Value, at: &str, found: &mut Vec<String>) {
    let shape = match shape {
        Shape::OneOf(members) => match members.iter().find(|member| is_of(member, value)) {
            Some(member) => member,
            None => return found.push(mismatch(shape, value, at)),
        },
        other => other,
    };
    if !is_of(shape, value) {
        return found.push(mismatch(shape, value, at));
    }
    match (shape, value) {
        (Shape::List(element), Value::Array(items)) => {
            for (i, item) in items.iter().enumerate() {
                check(element, item, &place(at, &i.to_string()), found);
            }
        }
        (Shape::Fields(known), Value::Object(members)) => {
            for (name, member) in members {
                match known.get(name) {
                    Some(seen) => check(seen, member, &place(at, name), found),
                    None => found.push(format!("{} is not in the answers recorded from the real system", place(at, name))),
                }
            }
        }
        _ => {}
    }
}

fn place(at: &str, name: &str) -> String {
    if at.is_empty() { name.to_string() } else { format!("{at}.{name}") }
}

fn mismatch(shape: &Shape, value: &Value, at: &str) -> String {
    format!("{} is {}, the real system answered {}", if at.is_empty() { "the answer" } else { at }, named_value(value), named_shape(shape))
}

/// What stands for any one segment in a template.
const SLOT: &str = "{}";

/// The path as the shape file keeps it: a segment stays only where the fake was asked for that same word in that same place; every other segment is `{}`.
/// The fake's words are already public in the module's repository; any other word may be the person's own (a table name, a handle, an address, an id).
pub fn template_of(path: &str, fake_paths: &[String]) -> String {
    let segments: Vec<&str> = path.split('/').collect();
    let fake_asked = |at: usize, segment: &str| fake_paths.iter().map(|fake| fake.split('/').collect::<Vec<_>>()).any(|fake| fake.len() == segments.len() && fake[at] == segment);
    segments.iter().enumerate().map(|(at, segment)| if segment.is_empty() || fake_asked(at, segment) { *segment } else { SLOT }).collect::<Vec<_>>().join("/")
}

/// The recorded shape an answer to `method path` is held to: of the templates the path fits, `{}` taking any one segment, the one with the most fixed segments.
pub fn shape_for<'s>(shapes: &'s Shapes, method: &str, path: &str) -> Option<&'s Shape> {
    let segments: Vec<&str> = path.split('/').collect();
    let mut best: Option<(usize, &Shape)> = None;
    for (key, shape) in &shapes.answers {
        let Some((recorded_method, template)) = key.split_once(' ') else { continue };
        let parts: Vec<&str> = template.split('/').collect();
        if !recorded_method.eq_ignore_ascii_case(method) || parts.len() != segments.len() || !parts.iter().zip(&segments).all(|(part, segment)| *part == SLOT || part == segment) {
            continue;
        }
        let fixed = parts.iter().filter(|part| **part != SLOT).count();
        if best.is_none_or(|(most, _)| fixed > most) {
            best = Some((fixed, shape));
        }
    }
    best.map(|(_, shape)| shape)
}

/// A 2xx answer whose body is JSON; the only answers shapes are recorded from and held to.
fn json_answer(exchange: &Exchange) -> Option<Value> {
    match &exchange.answer {
        Answered::Passed { status, body, .. } if (200..300).contains(status) => serde_json::from_slice(body).ok(),
        Answered::Passed { .. } | Answered::Troubled { .. } | Answered::Dropped { .. } | Answered::NeverSent { .. } | Answered::Unreachable { .. } | Answered::TooLong => None,
    }
}

/// What the module's own fake answered to the read program: the paths it was asked for, and the shape of each JSON answer.
pub struct FakeAnswers {
    pub paths: Vec<String>,
    /// By method and path, the fake's printed path prefix already taken off.
    shapes: Vec<(String, String, Shape)>,
}

pub fn fake_answers(exchanges: &[Exchange], fake_path: &str) -> FakeAnswers {
    let at = |exchange: &Exchange| segment_prefix_removed(&exchange.path, fake_path).unwrap_or(&exchange.path).to_string();
    let shapes = exchanges.iter().filter_map(|exchange| Some((exchange.method.to_ascii_uppercase(), at(exchange), shape_of(&json_answer(exchange)?)))).collect();
    FakeAnswers { paths: exchanges.iter().map(at).collect(), shapes }
}

impl FakeAnswers {
    /// What the fake answered at any address the template fits, merged; `None` when it answered none.
    fn shape_at(&self, method: &str, template: &str) -> Option<Shape> {
        let parts: Vec<&str> = template.split('/').collect();
        let fits = |path: &str| {
            let segments: Vec<&str> = path.split('/').collect();
            segments.len() == parts.len() && parts.iter().zip(&segments).all(|(part, segment)| *part == SLOT || part == segment)
        };
        let mut found = self.shapes.iter().filter(|(fake_method, path, _)| fake_method == method && fits(path)).map(|(_, _, shape)| shape.clone());
        let first = found.next()?;
        Some(found.fold(first, merged))
    }
}

fn field_count(shape: &Shape) -> usize {
    match shape {
        Shape::List(element) => field_count(element),
        Shape::Fields(members) => members.len() + members.values().map(field_count).sum::<usize>(),
        Shape::OneOf(members) => members.iter().map(field_count).sum(),
        Shape::Text | Shape::Number | Shape::Boolean | Shape::Null | Shape::Unknown => 0,
    }
}

/// The real shape with every field the fake's shape lacks taken out, at every depth, and how many fields that was.
/// With no fake shape to compare with, no field name stays.
fn restricted_to(real: Shape, fake: Option<&Shape>) -> (Shape, usize) {
    let forms = fake;
    // The fake's answer in the same form as the real one, when the fake's place is one of several forms.
    let fake = match fake {
        Some(Shape::OneOf(forms)) => forms.iter().find(|form| std::mem::discriminant(*form) == std::mem::discriminant(&real)),
        other => other,
    };
    match (real, fake) {
        (Shape::List(element), Some(Shape::List(fake_element))) => {
            let (kept, dropped) = restricted_to(*element, Some(fake_element));
            (Shape::List(Box::new(kept)), dropped)
        }
        (Shape::List(element), _) => {
            let (kept, dropped) = restricted_to(*element, None);
            (Shape::List(Box::new(kept)), dropped)
        }
        (Shape::Fields(members), fake) => {
            let fake_members = match fake {
                Some(Shape::Fields(fake_members)) => Some(fake_members),
                _ => None,
            };
            let mut kept = BTreeMap::new();
            let mut dropped = 0;
            for (name, member) in members {
                match fake_members.and_then(|known| known.get(&name)) {
                    Some(fake_member) => {
                        let (member, lost) = restricted_to(member, Some(fake_member));
                        kept.insert(name, member);
                        dropped += lost;
                    }
                    None => dropped += 1 + field_count(&member),
                }
            }
            (Shape::Fields(kept), dropped)
        }
        (Shape::OneOf(members), _) => {
            let (kept, dropped): (Vec<Shape>, Vec<usize>) = members.into_iter().map(|member| restricted_to(member, forms)).unzip();
            (Shape::OneOf(kept), dropped.into_iter().sum())
        }
        (scalar @ (Shape::Text | Shape::Number | Shape::Boolean | Shape::Null | Shape::Unknown), _) => (scalar, 0),
    }
}

pub struct Recording {
    pub answers: BTreeMap<String, Shape>,
    pub count: usize,
    /// Fields the real system answered that the fake's answers do not have, so none was recorded.
    pub unrecorded_fields: usize,
}

/// What the real system answered: each answer's shape merged into the others of its `<METHOD> <template>`, and how many answers there were.
/// A field name stays only where the fake's own answer at the same address and place has it: the others may be the person's own (a column, a custom field) and check nothing.
/// An answer to a write (in live mode only the sign in's token exchange could pass) is not a read of the account, so it is not recorded.
pub fn recorded<'e>(exchanges: impl IntoIterator<Item = &'e Exchange>, fake: &FakeAnswers) -> Recording {
    let fake_paths = &fake.paths;
    let mut answers: BTreeMap<String, Shape> = BTreeMap::new();
    let mut count = 0;
    for exchange in exchanges {
        if exchange.write {
            continue;
        }
        let Some(value) = json_answer(exchange) else { continue };
        count += 1;
        let key = format!("{} {}", exchange.method.to_ascii_uppercase(), template_of(&exchange.path, fake_paths));
        let shape = shape_of(&value);
        let combined = match answers.remove(&key) {
            Some(seen) => merged(seen, shape),
            None => shape,
        };
        answers.insert(key, combined);
    }
    let mut unrecorded_fields = 0;
    let answers = answers
        .into_iter()
        .map(|(key, shape)| {
            let (method, template) = key.split_once(' ').unwrap_or_default();
            let (kept, dropped) = restricted_to(shape, fake.shape_at(method, template).as_ref());
            unrecorded_fields += dropped;
            (key, kept)
        })
        .collect();
    Recording { answers, count, unrecorded_fields }
}

/// Each answer the fake gave held to the recorded shape of its template.
pub fn messages_of(shapes: &Shapes, traffic: &Traffic<'_>) -> Messages {
    let (fake_path, exchanges) = (traffic.fake_path, traffic.exchanges.iter().copied());
    let mut checked = 0;
    let mut failures: Vec<MessageFailure> = Vec::new();
    let mut unchecked: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    for exchange in exchanges {
        if is_sign_in(&exchange.path, traffic.sign_in) {
            continue;
        }
        let Some(value) = json_answer(exchange) else { continue };
        let method = exchange.method.to_ascii_uppercase();
        let shown = segment_prefix_removed(&exchange.path, fake_path).unwrap_or(&exchange.path);
        let key = format!("{method} {shown}");
        let Some(shape) = shape_for(shapes, &method, shown) else {
            unchecked.insert(key);
            continue;
        };
        checked += 1;
        for says in check_against(shape, &value, "") {
            let failure = MessageFailure { message: format!("{method} {shown} answer"), says };
            if !failures.contains(&failure) {
                failures.push(failure);
            }
        }
    }
    // Resting on shapes none of which fits is resting on nothing.
    let error = (checked == 0).then(|| format!("none of the fake's answers matches an answer recorded from the real system ({FILE_NAME}); record them again with --live"));
    Messages { checked, failures, could_not_check: unchecked.into_iter().map(|at| Unchecked { what: "an answer no recorded shape covers".into(), at }).collect(), error }
}

pub struct Shapes {
    pub recorded_at: String,
    /// By `<METHOD> <template>`.
    pub answers: BTreeMap<String, Shape>,
}

fn encoded(shape: &Shape) -> Value {
    match shape {
        Shape::Text => json!("text"),
        Shape::Number => json!("number"),
        Shape::Boolean => json!("boolean"),
        Shape::Null => json!("null"),
        Shape::Unknown => json!("unknown"),
        Shape::List(element) => json!({ "list": encoded(element) }),
        Shape::Fields(members) => json!({ "fields": members.iter().map(|(name, member)| (name.clone(), encoded(member))).collect::<Map<String, Value>>() }),
        Shape::OneOf(members) => json!({ "oneOf": members.iter().map(encoded).collect::<Vec<_>>() }),
    }
}

fn decoded(value: &Value) -> Result<Shape, String> {
    match value {
        Value::String(name) => match name.as_str() {
            "text" => Ok(Shape::Text),
            "number" => Ok(Shape::Number),
            "boolean" => Ok(Shape::Boolean),
            "null" => Ok(Shape::Null),
            "unknown" => Ok(Shape::Unknown),
            other => Err(format!("\"{other}\" is not a type name")),
        },
        Value::Object(one) if one.len() == 1 => match one.iter().next() {
            Some((key, inner)) if key == "list" => Ok(Shape::List(Box::new(decoded(inner)?))),
            Some((key, Value::Object(members))) if key == "fields" => Ok(Shape::Fields(members.iter().map(|(name, member)| Ok((name.clone(), decoded(member)?))).collect::<Result<_, String>>()?)),
            Some((key, Value::Array(members))) if key == "oneOf" => Ok(Shape::OneOf(members.iter().map(decoded).collect::<Result<_, String>>()?)),
            _ => Err("a shape is list, fields or oneOf with its content".into()),
        },
        _ => Err("a shape is a type name or an object with one of list, fields, oneOf".into()),
    }
}

impl Shapes {
    /// `None` when the folder has no shape file; a file that cannot be read is an error, never taken as absent.
    pub fn read(folder: &Path) -> Result<Option<Shapes>, String> {
        let file = folder.join(FILE_NAME);
        let text = match std::fs::read_to_string(&file) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(format!("cannot read {}: {e}", file.display())),
        };
        let unreadable = |why: String| format!("{} cannot be used: {why}; record it again with `listen-fire modules test <module folder> --live`", file.display());
        let document: Value = serde_json::from_str(&text).map_err(|e| unreadable(format!("it is not JSON ({e})")))?;
        if document.get("version").and_then(Value::as_u64) != Some(VERSION) {
            return Err(unreadable(format!("its version is not {VERSION}")));
        }
        let recorded_at = document.get("recordedAt").and_then(Value::as_str).ok_or_else(|| unreadable("it has no recordedAt".into()))?.to_string();
        let answers = document.get("answers").and_then(Value::as_object).ok_or_else(|| unreadable("it has no answers".into()))?;
        let answers = answers.iter().map(|(key, shape)| Ok((key.clone(), decoded(shape).map_err(|why| unreadable(format!("{key}: {why}")))?))).collect::<Result<_, String>>()?;
        Ok(Some(Shapes { recorded_at, answers }))
    }

    pub fn write(&self, folder: &Path) -> Result<(), String> {
        let file = folder.join(FILE_NAME);
        let document = json!({
            "version": VERSION,
            "recordedAt": self.recorded_at,
            "answers": self.answers.iter().map(|(key, shape)| (key.clone(), encoded(shape))).collect::<Map<String, Value>>(),
        });
        let text = serde_json::to_string_pretty(&document).map_err(|e| e.to_string())?;
        std::fs::write(&file, format!("{text}\n")).map_err(|e| format!("cannot write {}: {e}", file.display()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fields(members: &[(&str, Shape)]) -> Shape {
        Shape::Fields(members.iter().map(|(name, shape)| (name.to_string(), shape.clone())).collect())
    }

    #[test]
    fn a_shape_keeps_names_and_types_never_values() {
        let answer = json!({ "data": [{ "id": "rec123", "name": "Seeded thing", "size": 5, "done": true, "owner": null }], "next": null });
        let shape = shape_of(&answer);
        assert_eq!(
            shape,
            fields(&[
                ("data", Shape::List(Box::new(fields(&[("done", Shape::Boolean), ("id", Shape::Text), ("name", Shape::Text), ("owner", Shape::Null), ("size", Shape::Number)])))),
                ("next", Shape::Null),
            ])
        );
        let mut shapes = Shapes { recorded_at: "2026-12-09T10:00:00Z".into(), answers: BTreeMap::new() };
        shapes.answers.insert("GET /things".into(), shape);
        let folder = std::env::temp_dir().join(format!("lf-shapes-test-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        shapes.write(&folder).unwrap();
        let written = std::fs::read_to_string(folder.join(FILE_NAME)).unwrap();
        assert!(!written.contains("Seeded") && !written.contains("rec123"), "{written}");
        let back = Shapes::read(&folder).unwrap().unwrap();
        assert_eq!(back.recorded_at, shapes.recorded_at);
        assert_eq!(back.answers, shapes.answers);
        std::fs::remove_dir_all(&folder).unwrap();
        assert!(Shapes::read(&folder).unwrap().is_none());
    }

    #[test]
    fn shapes_of_two_answers_merge() {
        let a = shape_of(&json!({ "owner": null, "id": "1" }));
        let b = shape_of(&json!({ "owner": "ada", "extra": 1 }));
        assert_eq!(merged(a, b), fields(&[("extra", Shape::Number), ("id", Shape::Text), ("owner", Shape::OneOf(vec![Shape::Null, Shape::Text]))]));
        assert_eq!(merged(Shape::List(Box::new(Shape::Unknown)), Shape::List(Box::new(Shape::Text))), Shape::List(Box::new(Shape::Text)));
        assert_eq!(merged(Shape::Text, Shape::Text), Shape::Text);
    }

    fn paths(list: &[&str]) -> Vec<String> {
        list.iter().map(|path| path.to_string()).collect()
    }

    #[test]
    fn a_path_word_is_kept_only_where_the_fake_was_asked_for_it() {
        let fake = paths(&["/v0/appFake/Things", "/v0/appFake/Things/rec1", "/people/1", "/"]);
        assert_eq!(template_of("/v0/appFake/Things", &fake), "/v0/appFake/Things");
        assert_eq!(template_of("/v0/appReal/Pipeline%20Tracker", &fake), "/v0/{}/{}");
        assert_eq!(template_of("/v0/appFake/Things/recXyz", &fake), "/v0/appFake/Things/{}");
        assert_eq!(template_of("/people/ada", &fake), "/people/{}");
        assert_eq!(template_of("/people/ada.lovelace@example.com", &fake), "/people/{}");
        assert_eq!(template_of("/people/57", &fake), "/people/{}");
        assert_eq!(template_of("/people/1", &fake), "/people/1");
        assert_eq!(template_of("/", &fake), "/");
    }

    #[test]
    fn a_path_word_is_kept_only_in_the_place_the_fake_was_asked_for_it() {
        let fake = paths(&["/people/me", "/teams"]);
        assert_eq!(template_of("/me/people", &fake), "/{}/{}");
        assert_eq!(template_of("/teams/people", &fake), "/{}/{}");
        assert_eq!(template_of("/people/me", &fake), "/people/me");
    }

    fn recorded_shapes(answers: &[(&str, Shape)]) -> Shapes {
        Shapes { recorded_at: "2026-12-09T10:00:00Z".into(), answers: answers.iter().map(|(key, shape)| (key.to_string(), shape.clone())).collect() }
    }

    #[test]
    fn an_answer_takes_the_shape_of_the_template_with_the_most_fixed_segments() {
        let shapes = recorded_shapes(&[("GET /people/{}", Shape::Text), ("GET /people/me", Shape::Number), ("GET /{}/{}", Shape::Boolean), ("POST /people/{}", Shape::Null)]);
        assert_eq!(shape_for(&shapes, "GET", "/people/me"), Some(&Shape::Number));
        assert_eq!(shape_for(&shapes, "GET", "/people/7"), Some(&Shape::Text));
        assert_eq!(shape_for(&shapes, "GET", "/things/7"), Some(&Shape::Boolean));
        assert_eq!(shape_for(&shapes, "POST", "/people/7"), Some(&Shape::Null));
        assert_eq!(shape_for(&shapes, "GET", "/people"), None);
        assert_eq!(shape_for(&shapes, "DELETE", "/people/7"), None);
        assert_eq!(shape_for(&shapes, "GET", "/people/7/teams"), None);
    }

    fn answered(method: &str, path: &str, write: bool, body: &str) -> Exchange {
        let at = std::time::Instant::now();
        Exchange {
            method: method.into(),
            path: path.into(),
            query: String::new(),
            headers: Vec::new(),
            body: Vec::new(),
            write,
            call: None,
            sent_at: at,
            answer: Answered::Passed { status: 200, headers: Vec::new(), body: body.as_bytes().to_vec(), at },
        }
    }

    #[test]
    fn a_recording_keeps_no_path_word_the_fake_was_not_asked_for_and_no_answer_to_a_write() {
        let exchanges = [
            answered("GET", "/v0/appReal/Pipeline%20Tracker", false, r#"{"records":[{"id":"rec1","fields":{}}]}"#),
            answered("GET", "/v0/appReal/Hiring", false, r#"{"records":[],"offset":"x"}"#),
            answered("POST", "/oauth/token", true, r#"{"access_token":"t","refresh_token":"r"}"#),
        ];
        let fake = fake_answers(&[answered("GET", "/v0/appFake/Things", false, r#"{"records":[{"id":"rec1","fields":{}}],"offset":"x"}"#)], "");
        let Recording { answers, count, .. } = recorded(&exchanges, &fake);
        assert_eq!(count, 2);
        assert_eq!(answers.keys().collect::<Vec<_>>(), vec!["GET /v0/{}/{}"]);
        let Some(Shape::Fields(fields)) = answers.get("GET /v0/{}/{}") else { panic!("{answers:?}") };
        assert_eq!(fields.keys().collect::<Vec<_>>(), vec!["offset", "records"]);
    }

    #[test]
    fn a_recording_keeps_a_field_name_only_where_the_fakes_answer_has_it_too() {
        let fake = fake_answers(&[answered("GET", "/things", false, r#"{"data":[{"id":"1","owner":{"id":"2"}}],"next":null}"#)], "");
        let exchanges = [answered(
            "GET",
            "/things",
            false,
            r#"{"data":[{"id":"rec1","Salary expectation":5,"owner":{"id":"2","Home address":"x"}}],"next":null,"Secret column":true}"#,
        )];
        let Recording { answers, count, unrecorded_fields } = recorded(&exchanges, &fake);
        assert_eq!(count, 1);
        let owner = fields(&[("id", Shape::Text)]);
        let thing = fields(&[("id", Shape::Text), ("owner", owner)]);
        assert_eq!(answers.get("GET /things"), Some(&fields(&[("data", Shape::List(Box::new(thing))), ("next", Shape::Null)])));
        assert_eq!(unrecorded_fields, 3);
        let written = serde_json::to_string(&encoded(&answers["GET /things"])).unwrap();
        assert!(!written.contains("Salary") && !written.contains("Home address") && !written.contains("Secret"), "{written}");
    }

    #[test]
    fn an_address_the_fake_has_no_answer_for_keeps_no_field_names() {
        let fake = fake_answers(&[answered("GET", "/things", false, r#"{"data":[]}"#)], "");
        let exchanges = [answered("GET", "/other/ada", false, r#"{"data":[{"id":"1"}],"count":2}"#)];
        let Recording { answers, unrecorded_fields, .. } = recorded(&exchanges, &fake);
        assert_eq!(answers.get("GET /{}/{}"), Some(&fields(&[])));
        assert_eq!(unrecorded_fields, 3);
    }

    #[test]
    fn a_field_the_fake_answers_in_one_form_of_a_mixed_answer_is_kept_there() {
        let fake = shape_of(&json!({ "owner": { "id": "1" } }));
        let real = merged(shape_of(&json!({ "owner": { "id": "1", "secret": 1 } })), shape_of(&json!({ "owner": null })));
        let (kept, dropped) = restricted_to(real, Some(&fake));
        assert_eq!(kept, fields(&[("owner", Shape::OneOf(vec![Shape::Null, fields(&[("id", Shape::Text)])]))]));
        assert_eq!(dropped, 1);
    }

    #[test]
    fn a_fake_none_of_whose_answers_matches_a_recorded_template_fails() {
        let shapes = recorded_shapes(&[("GET /people/{}", shape_of(&json!({ "data": { "id": "1" } })))]);
        let unmatched = [answered("GET", "/v1/things", false, r#"{"data":[]}"#)];
        let messages = messages_of(&shapes, &Traffic { exchanges: unmatched.iter().collect(), fake_path: "/v1", sign_in: &[] });
        assert_eq!(messages.checked, 0);
        assert_eq!(messages.error.as_deref(), Some("none of the fake's answers matches an answer recorded from the real system (kit-shapes.json); record them again with --live"));
        let matched = [answered("GET", "/v1/things", false, r#"{"data":[]}"#), answered("GET", "/v1/people/2", false, r#"{"data":{"id":"2"}}"#)];
        let messages = messages_of(&shapes, &Traffic { exchanges: matched.iter().collect(), fake_path: "/v1", sign_in: &[] });
        assert_eq!((messages.checked, messages.error), (1, None));
    }

    #[test]
    fn a_field_the_shape_lacks_fails() {
        let shape = shape_of(&json!({ "data": [{ "id": "1" }] }));
        let found = check_against(&shape, &json!({ "data": [{ "id": "7" }, { "id": "8", "internal_score": 0.5 }] }), "");
        assert_eq!(found, vec!["data.1.internal_score is not in the answers recorded from the real system"]);
    }

    #[test]
    fn a_type_never_seen_fails() {
        let shape = shape_of(&json!({ "name": "a", "tags": ["x"], "owner": { "id": "1" } }));
        let found = check_against(&shape, &json!({ "name": null, "tags": "x", "owner": { "id": 1 } }), "");
        assert_eq!(
            found,
            vec![
                "name is null, the real system answered text",
                "owner.id is a number, the real system answered text",
                "tags is text, the real system answered a list",
            ]
        );
        let seen_null = merged(shape_of(&json!({ "name": null })), shape_of(&json!({ "name": "a" })));
        assert!(check_against(&seen_null, &json!({ "name": null }), "").is_empty());
        assert!(check_against(&shape_of(&json!({ "xs": [] })), &json!({ "xs": [1, 2] }), "").is_empty());
    }
}
