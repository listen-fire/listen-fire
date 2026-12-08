//! The vendor's own description of its API (OpenAPI 3): fetched once, kept in the
//! cache under its checksum, and held against every request and answer of the clean run.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::time::Duration;

use serde_json::{Map, Value};

use super::facts::DescriptionFacts;
use super::proxy::{Answered, Exchange};
use super::report::{MessageFailure, Messages, Unchecked};
use super::schema::{Direction, Pointers, Schemas};
use crate::http_out::{send, Outgoing};

pub struct Description {
    document: Value,
    /// The path of `servers[0].url` (`/api/v2`), or empty.
    prefix: String,
    pointers: Pointers,
    pub file_name: String,
    pub sha256: String,
}

#[derive(Debug, PartialEq)]
pub enum Finding {
    /// `message` names the message: `GET /things answer`.
    Fails { message: String, says: String },
    CouldNotCheck { what: String, at: String },
}

const REDIRECTS: usize = 5;
const FETCH_WITHIN: Duration = Duration::from_secs(60);
/// How many `$ref` hops lead to a parameter, a response or a body before the kit gives up on a loop.
const REFERENCE_HOPS: usize = 16;

pub async fn load_description(declared: &DescriptionFacts) -> Result<Description, String> {
    load_with_cache(declared, crate::externals::cache_dir()).await
}

async fn load_with_cache(declared: &DescriptionFacts, cache: Option<PathBuf>) -> Result<Description, String> {
    let kept = cache.map(|dir| dir.join("descriptions").join(&declared.sha256));
    if let Some(bytes) = kept.as_ref().and_then(|path| std::fs::read(path).ok()).filter(|bytes| sha256_hex(bytes) == declared.sha256) {
        return description_from(&bytes, declared);
    }
    let bytes = fetched(&declared.url).await.map_err(|why| format!("could not fetch the vendor's description from {}: {why}", declared.url))?;
    let got = sha256_hex(&bytes);
    if got != declared.sha256 {
        return Err(format!("the vendor's description at {} changed: its sha256 is {got}, the module declares {} (the vendor may have changed its API)", declared.url, declared.sha256));
    }
    let description = description_from(&bytes, declared)?;
    // A copy the cache cannot keep costs only another fetch next time; the checksum guards a half written one.
    if let Some(path) = kept {
        if let Some(folder) = path.parent() {
            let _ = std::fs::create_dir_all(folder);
        }
        let _ = std::fs::write(path, &bytes);
    }
    Ok(description)
}

async fn fetched(url: &str) -> Result<Vec<u8>, String> {
    let mut at = url::Url::parse(url).map_err(|e| e.to_string())?;
    let headers = [("accept".to_string(), "application/json, application/yaml, text/yaml, */*".to_string())];
    for _ in 0..=REDIRECTS {
        let address = at.to_string();
        let sending = send(Outgoing { method: "GET", url: &address, headers: &headers, body: Vec::new() });
        let answer = tokio::time::timeout(FETCH_WITHIN, sending)
            .await
            .map_err(|_| format!("no answer within {} s", FETCH_WITHIN.as_secs()))?
            .map_err(|why| why.strip_prefix(&format!("{address}: ")).map(str::to_string).unwrap_or(why))?;
        match answer.status {
            200..=299 => return Ok(answer.body),
            301 | 302 | 303 | 307 | 308 => {
                let location = answer.headers.iter().find(|(name, _)| name.eq_ignore_ascii_case("location")).map(|(_, value)| value.clone()).ok_or_else(|| format!("{address} answered {} with no location", answer.status))?;
                at = at.join(&location).map_err(|e| format!("{address} redirected to {location}: {e}"))?;
            }
            status => return Err(format!("{address} answered {status}")),
        }
    }
    Err(format!("it redirected more than {REDIRECTS} times"))
}

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// The last segment of the address: `openapi.yaml`.
pub fn file_name_of(url: &str) -> String {
    let path = url.split(['?', '#']).next().unwrap_or(url).trim_end_matches('/');
    path.rsplit('/').next().filter(|name| !name.is_empty()).unwrap_or(path).to_string()
}

pub fn description_from(bytes: &[u8], declared: &DescriptionFacts) -> Result<Description, String> {
    let unreadable = |why: String| format!("the vendor's description at {} cannot be read: {why}", declared.url);
    let document = if bytes.trim_ascii_start().starts_with(b"{") {
        serde_json::from_slice(bytes).map_err(|e| unreadable(e.to_string()))?
    } else {
        json_of_yaml(serde_yaml::from_slice(bytes).map_err(|e| unreadable(e.to_string()))?).map_err(unreadable)?
    };
    if document.get("swagger").is_some() {
        return Err(unreadable("it is Swagger 2.0, and the kit reads OpenAPI 3".into()));
    }
    if !document.get("paths").is_some_and(Value::is_object) {
        return Err(unreadable("it lists no paths".into()));
    }
    let prefix = document.pointer("/servers/0/url").and_then(Value::as_str).map(path_of_server).unwrap_or_default();
    Ok(Description { document, prefix, pointers: Pointers::default(), file_name: file_name_of(&declared.url), sha256: sha256_hex(bytes) })
}

/// The path part of a server address; written by hand because a server address may hold `{variables}` a URL parser refuses.
fn path_of_server(url: &str) -> String {
    let path = match url.split_once("://") {
        Some((_, rest)) => rest.find('/').map_or("", |slash| &rest[slash..]),
        None => url,
    };
    path.split(['?', '#']).next().unwrap_or("").trim_end_matches('/').to_string()
}

/// YAML read as JSON. Map keys that are numbers or booleans (`200:` in `responses`) become their text.
pub fn json_of_yaml(mut value: serde_yaml::Value) -> Result<Value, String> {
    value.apply_merge().map_err(|e| e.to_string())?;
    yaml_to_json(value)
}

fn yaml_to_json(value: serde_yaml::Value) -> Result<Value, String> {
    use serde_yaml::Value as Yaml;
    Ok(match value {
        Yaml::Null => Value::Null,
        Yaml::Bool(b) => Value::Bool(b),
        Yaml::Number(n) => match (n.as_i64(), n.as_u64(), n.as_f64()) {
            (Some(i), _, _) => Value::from(i),
            (None, Some(u), _) => Value::from(u),
            (None, None, f) => f.and_then(serde_json::Number::from_f64).map(Value::Number).ok_or_else(|| format!("{n} is not a number JSON can hold"))?,
        },
        Yaml::String(text) => Value::String(text),
        Yaml::Sequence(items) => Value::Array(items.into_iter().map(yaml_to_json).collect::<Result<_, _>>()?),
        Yaml::Mapping(map) => Value::Object(map.into_iter().map(|(key, value)| Ok((key_text(key)?, yaml_to_json(value)?))).collect::<Result<_, String>>()?),
        Yaml::Tagged(tagged) => yaml_to_json(tagged.value)?,
    })
}

fn key_text(key: serde_yaml::Value) -> Result<String, String> {
    use serde_yaml::Value as Yaml;
    match key {
        Yaml::String(text) => Ok(text),
        Yaml::Number(n) => Ok(n.to_string()),
        Yaml::Bool(b) => Ok(b.to_string()),
        Yaml::Null => Ok("null".into()),
        Yaml::Tagged(tagged) => key_text(tagged.value),
        Yaml::Sequence(_) | Yaml::Mapping(_) => Err("a map key is a list or a map, which JSON cannot hold".into()),
    }
}

/// The operation a request reached, with its path template's `{names}` bound to the request's segments.
struct Operation<'d> {
    method: String,
    template: &'d str,
    item: &'d Map<String, Value>,
    operation: &'d Map<String, Value>,
    bound: Vec<(&'d str, String)>,
}

impl Operation<'_> {
    fn named(&self) -> String {
        format!("{} {}", self.method, self.template)
    }
}

/// One message of an exchange being checked, and where its findings go.
struct Checking<'c> {
    message: String,
    findings: &'c mut Vec<Finding>,
}

impl Checking<'_> {
    fn fails(&mut self, says: String) {
        self.findings.push(Finding::Fails { message: self.message.clone(), says });
    }

    fn could_not(&mut self, what: String, at: String) {
        self.findings.push(Finding::CouldNotCheck { what, at });
    }
}

/// The body's media type the vendor declares, and the one sent.
struct Body<'b> {
    declared: &'b Map<String, Value>,
    content_type: Option<String>,
    bytes: &'b [u8],
    /// `sends` or `answers`, for the failure text.
    verb: &'b str,
    direction: Direction,
    at: String,
}

impl Description {
    /// `fake_path` is the path the fake printed; it is taken off the request's path first.
    pub fn check(&self, exchange: &Exchange, fake_path: &str) -> Vec<Finding> {
        let method = exchange.method.to_ascii_uppercase();
        let shown = segment_prefix_removed(&exchange.path, fake_path).unwrap_or(&exchange.path);
        let mut findings = Vec::new();
        let mut request = Checking { message: format!("{method} {shown} request"), findings: &mut findings };
        // The fake's own path may already stand for the servers' prefix (the fixture's fake prints `/v1`); then nothing more comes off.
        let relative = if self.prefix.is_empty() || fake_path.trim_end_matches('/').ends_with(&self.prefix) { Some(shown) } else { segment_prefix_removed(shown, &self.prefix) };
        let Some(found) = relative.and_then(|relative| self.operation(&method, relative)) else {
            request.fails(format!("{method} {shown} is not a request the vendor's description lists"));
            return findings;
        };
        self.check_request(&found, exchange, &mut request);
        if let Answered::Passed { status, headers, body, .. } = &exchange.answer {
            let mut answer = Checking { message: format!("{method} {shown} answer"), findings: &mut findings };
            self.check_answer(&found, &Answer { status: *status, headers, body }, &mut answer);
        }
        findings
    }

    fn resolved<'v>(&'v self, mut value: &'v Value) -> Option<&'v Value> {
        for _ in 0..REFERENCE_HOPS {
            let Some(reference) = value.get("$ref").and_then(Value::as_str) else { return Some(value) };
            value = self.document.pointer(reference.strip_prefix('#')?)?;
        }
        None
    }

    fn operation(&self, method: &str, path: &str) -> Option<Operation<'_>> {
        let segments: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
        let paths = self.document.get("paths")?.as_object()?;
        let mut best: Option<(usize, &str, &Value, Vec<(&str, String)>)> = None;
        'templates: for (template, item) in paths {
            let parts: Vec<&str> = template.split('/').filter(|s| !s.is_empty()).collect();
            if parts.len() != segments.len() {
                continue;
            }
            let (mut fixed, mut bound) = (0, Vec::new());
            for (part, segment) in parts.iter().zip(&segments) {
                match part.strip_prefix('{').and_then(|p| p.strip_suffix('}')) {
                    Some(name) => bound.push((name, percent_decoded(segment))),
                    None if part == segment => fixed += 1,
                    None => continue 'templates,
                }
            }
            if best.as_ref().is_none_or(|(most, ..)| fixed > *most) {
                best = Some((fixed, template, item, bound));
            }
        }
        let (_, template, item, bound) = best?;
        let item = self.resolved(item)?.as_object()?;
        let operation = item.get(&method.to_ascii_lowercase())?.as_object()?;
        Some(Operation { method: method.to_string(), template, item, operation, bound })
    }

    /// The path item's parameters and the operation's, resolved; the operation's wins for the same name and place.
    fn parameters<'d>(&'d self, found: &Operation<'d>) -> Vec<&'d Map<String, Value>> {
        let mut merged: Vec<&Map<String, Value>> = Vec::new();
        for list in [found.item.get("parameters"), found.operation.get("parameters")].into_iter().flatten().filter_map(Value::as_array) {
            for parameter in list.iter().filter_map(|p| self.resolved(p)).filter_map(Value::as_object) {
                let key = (parameter.get("in"), parameter.get("name"));
                match merged.iter().position(|p| (p.get("in"), p.get("name")) == key) {
                    Some(i) => merged[i] = parameter,
                    None => merged.push(parameter),
                }
            }
        }
        merged
    }

    fn check_request(&self, found: &Operation, exchange: &Exchange, request: &mut Checking) {
        let parameters = self.parameters(found);
        let declared = |place: &str, name: &str| parameters.iter().copied().find(|p| p.get("in").and_then(Value::as_str) == Some(place) && p.get("name").and_then(Value::as_str) == Some(name));

        for (name, text) in &found.bound {
            if let Some(parameter) = declared("path", name) {
                self.check_parameter(parameter, &[text.clone()], &format!("path parameter {name}"), request, found);
            }
        }

        let mut query: Vec<(String, Vec<String>)> = Vec::new();
        for (name, value) in url::form_urlencoded::parse(exchange.query.as_bytes()) {
            match query.iter_mut().find(|(seen, _)| *seen == name) {
                Some((_, values)) => values.push(value.into_owned()),
                None => query.push((name.into_owned(), vec![value.into_owned()])),
            }
        }
        for (name, values) in &query {
            match declared("query", name) {
                Some(parameter) => self.check_parameter(parameter, values, &format!("query parameter {name}"), request, found),
                None => request.fails(format!("query parameter {name} is not in the vendor's description")),
            }
        }
        for parameter in parameters.iter().filter(|p| p.get("in").and_then(Value::as_str) == Some("query") && p.get("required") == Some(&Value::Bool(true))) {
            let name = parameter.get("name").and_then(Value::as_str).unwrap_or_default();
            if !query.iter().any(|(seen, _)| seen == name) {
                request.fails(format!("query parameter {name} is missing, the vendor requires it"));
            }
        }

        let request_body = found.operation.get("requestBody").and_then(|b| self.resolved(b));
        match (exchange.body.is_empty(), request_body) {
            (true, Some(body)) if body.get("required") == Some(&Value::Bool(true)) => request.fails("sends no body, though the vendor's description requires one".into()),
            (true, _) => {}
            (false, None) => request.fails("sends a body the vendor's description does not take".into()),
            (false, Some(body)) => {
                let empty = Map::new();
                let declared = body.get("content").and_then(Value::as_object).unwrap_or(&empty);
                let at = format!("{} request", found.named());
                self.check_body(&Body { declared, content_type: content_type(&exchange.headers), bytes: &exchange.body, verb: "sends", direction: Direction::Request, at }, request);
            }
        }
    }

    /// `values` are the texts sent under one name; a list parameter takes them all, split at commas too.
    fn check_parameter(&self, parameter: &Map<String, Value>, values: &[String], at: &str, request: &mut Checking, found: &Operation) {
        let Some(schema) = parameter.get("schema") else {
            if parameter.contains_key("content") {
                request.could_not(format!("{} parameter content", parameter.get("in").and_then(Value::as_str).unwrap_or("a")), format!("{} request", found.named()));
            }
            return;
        };
        let checked = if self.type_of(schema) == Some("array") {
            let items = self.resolved(schema).and_then(|s| s.get("items"));
            let list = values.iter().flat_map(|v| v.split(',')).map(|text| items.map_or_else(|| Value::String(text.to_string()), |items| self.coerced(text, items))).collect();
            vec![Value::Array(list)]
        } else {
            values.iter().map(|text| self.coerced(text, schema)).collect()
        };
        for value in checked {
            self.add_checked(schema, &value, Direction::Request, at, request);
        }
    }

    fn type_of<'v>(&'v self, schema: &'v Value) -> Option<&'v str> {
        match self.resolved(schema)?.get("type")? {
            Value::String(word) => Some(word),
            Value::Array(words) => words.iter().filter_map(Value::as_str).find(|word| *word != "null"),
            Value::Null | Value::Bool(_) | Value::Number(_) | Value::Object(_) => None,
        }
    }

    /// A parameter's text as the type its schema asks for; text that is not that type stays text, so the checker names it.
    fn coerced(&self, text: &str, schema: &Value) -> Value {
        let text_value = || Value::String(text.to_string());
        match self.type_of(schema) {
            Some("integer" | "number") => serde_json::from_str::<Value>(text).ok().filter(Value::is_number).unwrap_or_else(text_value),
            Some("boolean") => match text {
                "true" => Value::Bool(true),
                "false" => Value::Bool(false),
                _ => text_value(),
            },
            _ => text_value(),
        }
    }

    /// The checker's findings for `value`; `at` leads each failure, except that `body.` is dropped so a field reads as its own path.
    fn add_checked(&self, schema: &Value, value: &Value, direction: Direction, at: &str, into: &mut Checking) {
        let checked = Schemas::new(&self.document, direction, &self.pointers).check(schema, value, at);
        for failure in checked.failures {
            let says = failure.strip_prefix("body.").map(str::to_string).unwrap_or(failure);
            into.fails(says);
        }
        for (keyword, pointer) in checked.could_not_check {
            into.could_not(keyword, pointer);
        }
    }

    fn check_body(&self, body: &Body, into: &mut Checking) {
        let json_declared = body.declared.iter().find(|(media, _)| is_json(media));
        let sent = body.content_type.clone().or_else(|| json_declared.or_else(|| body.declared.iter().next()).map(|(media, _)| media.clone())).unwrap_or_else(|| "application/json".into());
        if !is_json(&sent) {
            into.could_not(format!("{sent} body"), body.at.clone());
            return;
        }
        let Some((_, media)) = json_declared else {
            let declared: Vec<&str> = body.declared.keys().map(String::as_str).collect();
            into.fails(format!("{} a body of type {sent}; the vendor's description declares only {}", body.verb, if declared.is_empty() { "no content".to_string() } else { declared.join(", ") }));
            return;
        };
        let Ok(value) = serde_json::from_slice::<Value>(body.bytes) else {
            into.fails(format!("{} a body that is not JSON", body.verb));
            return;
        };
        if let Some(schema) = media.get("schema") {
            self.add_checked(schema, &value, body.direction, "body", into);
        }
    }

    fn check_answer(&self, found: &Operation, answer: &Answer, into: &mut Checking) {
        let status = answer.status;
        let responses = found.operation.get("responses").and_then(Value::as_object);
        let range = format!("{}XX", status / 100);
        let response = responses
            .and_then(|r| r.get(&status.to_string()).or_else(|| r.iter().find(|(code, _)| code.eq_ignore_ascii_case(&range)).map(|(_, v)| v)).or_else(|| r.get("default")))
            .and_then(|r| self.resolved(r));
        let Some(response) = response else {
            into.fails(format!("answered {status}, which the vendor's description does not list for {}", found.named()));
            return;
        };
        let declared = response.get("content").and_then(Value::as_object).filter(|content| !content.is_empty());
        let success = (200..300).contains(&status);
        match (declared, answer.body.is_empty()) {
            (None, true) => {}
            (Some(_), true) if success => into.fails("answers no body, though the vendor's description declares one".into()),
            (Some(_), true) => {}
            (None, false) if success => into.fails("answers a body the vendor's description does not declare".into()),
            // Vendors, and the fixture's fake, explain a refusal in a body their description seldom declares.
            (None, false) => into.could_not("a body on an answer for which the vendor's description declares none".into(), format!("{} {status}", found.named())),
            (Some(declared), false) => {
                let at = format!("{} {status}", found.named());
                self.check_body(&Body { declared, content_type: content_type(answer.headers), bytes: answer.body, verb: "answers", direction: Direction::Answer, at }, into);
            }
        }
    }
}

struct Answer<'a> {
    status: u16,
    headers: &'a [(String, String)],
    body: &'a [u8],
}

fn content_type(headers: &[(String, String)]) -> Option<String> {
    headers.iter().find(|(name, _)| name.eq_ignore_ascii_case("content-type")).map(|(_, value)| value.split(';').next().unwrap_or("").trim().to_ascii_lowercase()).filter(|media| !media.is_empty())
}

fn is_json(media: &str) -> bool {
    let media = media.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    media == "application/json" || media.ends_with("+json")
}

/// `path` without `prefix`, when the prefix ends where a segment ends; `/` when nothing is left.
fn segment_prefix_removed<'p>(path: &'p str, prefix: &str) -> Option<&'p str> {
    let prefix = prefix.trim_end_matches('/');
    match path.strip_prefix(prefix)? {
        "" => Some("/"),
        rest if rest.starts_with('/') => Some(rest),
        _ => None,
    }
}

fn percent_decoded(segment: &str) -> String {
    let bytes = segment.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = bytes.get(i + 1..i + 3).and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok());
        match (bytes[i], hex) {
            (b'%', Some(byte)) => {
                out.push(byte);
                i += 3;
            }
            (byte, _) => {
                out.push(byte);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Every request and every answer the proxy passed on, held against the description; `skip` are paths it never checks (OAuth's).
pub fn messages_of<'e>(description: &Description, exchanges: impl IntoIterator<Item = &'e Exchange>, fake_path: &str, skip: &[String]) -> Messages {
    let mut checked = 0;
    let mut failures: Vec<MessageFailure> = Vec::new();
    let mut unchecked: BTreeSet<(String, String)> = BTreeSet::new();
    for exchange in exchanges {
        if skip.iter().map(|path| path.trim_end_matches('/')).any(|path| !path.is_empty() && exchange.path.trim_end_matches('/').ends_with(path)) {
            continue;
        }
        checked += 1 + usize::from(matches!(exchange.answer, Answered::Passed { .. }));
        for finding in description.check(exchange, fake_path) {
            match finding {
                Finding::Fails { message, says } => {
                    let failure = MessageFailure { message, says };
                    if !failures.contains(&failure) {
                        failures.push(failure);
                    }
                }
                Finding::CouldNotCheck { what, at } => {
                    unchecked.insert((what, at));
                }
            }
        }
    }
    Messages { checked, failures, could_not_check: unchecked.into_iter().map(|(what, at)| Unchecked { what, at }).collect(), error: None }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;
    use crate::kit::proxy::Answered;

    fn declared(url: &str, sha256: &str) -> DescriptionFacts {
        DescriptionFacts { url: url.into(), sha256: sha256.into() }
    }

    fn described(yaml: &str) -> Description {
        description_from(yaml.as_bytes(), &declared("https://x.invalid/openapi.yaml", &"0".repeat(64))).unwrap()
    }

    /// `target` is the path with its query; the answer is JSON unless its body is empty.
    fn exchange(method: &str, target: &str, body: &str, (status, answer): (u16, &str)) -> Exchange {
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        let json = vec![("content-type".to_string(), "application/json".to_string())];
        Exchange {
            method: method.into(),
            path: path.into(),
            query: query.into(),
            headers: if body.is_empty() { Vec::new() } else { json.clone() },
            body: body.as_bytes().to_vec(),
            write: method != "GET",
            sent_at: Instant::now(),
            answer: Answered::Passed { status, headers: if answer.is_empty() { Vec::new() } else { json }, body: answer.as_bytes().to_vec(), at: Instant::now() },
        }
    }

    fn fails(message: &str, says: &str) -> Finding {
        Finding::Fails { message: message.into(), says: says.into() }
    }

    const PERSONS: &str = r#"
openapi: 3.0.1
info: { title: People, version: "2" }
servers:
  - url: https://api.example.com/v2
paths:
  /persons/{id}:
    get:
      parameters:
        - { name: id, in: path, required: true, schema: { type: integer } }
      responses:
        200: { description: one }
  /persons/search:
    get:
      parameters:
        - { name: term, in: query, required: true, schema: { type: string } }
        - { name: fields, in: query, schema: { type: array, items: { type: string, enum: [name, email] } } }
      responses:
        200: { description: found }
"#;

    #[test]
    fn a_fixed_path_wins_over_a_template() {
        let description = described(PERSONS);
        assert_eq!(description.check(&exchange("GET", "/v2/persons/search?term=ada", "", (200, "")), ""), vec![]);
        assert_eq!(description.check(&exchange("GET", "/v2/persons/7", "", (200, "")), ""), vec![]);
    }

    #[test]
    fn a_path_outside_the_servers_prefix_fails_by_name() {
        let description = described(PERSONS);
        assert_eq!(
            description.check(&exchange("GET", "/persons/search?term=ada", "", (200, "")), ""),
            vec![fails("GET /persons/search request", "GET /persons/search is not a request the vendor's description lists")]
        );
        assert_eq!(
            description.check(&exchange("DELETE", "/v2/persons/7", "", (200, "")), ""),
            vec![fails("DELETE /v2/persons/7 request", "DELETE /v2/persons/7 is not a request the vendor's description lists")]
        );
    }

    #[test]
    fn the_fakes_own_path_is_taken_off_first_and_may_stand_for_the_servers_prefix() {
        let description = described(PERSONS);
        assert_eq!(description.check(&exchange("GET", "/fake/v2/persons/7", "", (200, "")), "/fake"), vec![]);
        assert_eq!(description.check(&exchange("GET", "/v2/persons/7", "", (200, "")), "/v2"), vec![]);
    }

    #[test]
    fn an_unknown_query_parameter_fails_by_name() {
        let description = described(PERSONS);
        assert_eq!(
            description.check(&exchange("GET", "/v2/persons/search?term=ada&with_secrets=true", "", (200, "")), ""),
            vec![fails("GET /v2/persons/search request", "query parameter with_secrets is not in the vendor's description")]
        );
        assert_eq!(
            description.check(&exchange("GET", "/v2/persons/search", "", (200, "")), ""),
            vec![fails("GET /v2/persons/search request", "query parameter term is missing, the vendor requires it")]
        );
    }

    #[test]
    fn a_list_query_parameter_is_read_from_repeats_or_commas() {
        let description = described(PERSONS);
        assert_eq!(description.check(&exchange("GET", "/v2/persons/search?term=a&fields=name,email", "", (200, "")), ""), vec![]);
        assert_eq!(description.check(&exchange("GET", "/v2/persons/search?term=a&fields=name&fields=email", "", (200, "")), ""), vec![]);
        assert_eq!(
            description.check(&exchange("GET", "/v2/persons/search?term=a&fields=name,phone", "", (200, "")), ""),
            vec![fails("GET /v2/persons/search request", r#"query parameter fields.1 is "phone", the vendor allows only "name", "email""#)]
        );
    }

    #[test]
    fn a_path_parameter_is_checked_as_its_type() {
        let description = described(
            r#"
openapi: 3.0.3
paths:
  /things/{id}:
    get:
      parameters:
        - { name: id, in: path, required: true, schema: { type: integer } }
      responses:
        200: { description: one }
"#,
        );
        assert_eq!(description.check(&exchange("GET", "/things/12", "", (200, "")), ""), vec![]);
        assert_eq!(
            description.check(&exchange("GET", "/things/abc", "", (200, "")), ""),
            vec![fails("GET /things/abc request", "path parameter id is text, the vendor says a whole number")]
        );
    }

    #[test]
    fn path_level_parameters_merge_with_the_operations_and_references_resolve() {
        let description = described(
            r##"
openapi: 3.0.1
servers: [{ url: "https://api.example.com/api/v2" }]
paths:
  /deals/{id}/followers/{follower_id}:
    parameters:
      - $ref: "#/components/parameters/id"
      - { name: follower_id, in: path, required: true, schema: { type: string } }
    delete:
      parameters:
        - { name: follower_id, in: path, required: true, schema: { type: integer } }
      responses:
        200:
          $ref: "#/components/responses/Done"
components:
  parameters:
    id: { name: id, in: path, required: true, schema: { type: integer } }
  responses:
    Done:
      description: done
      content:
        application/json:
          schema: { type: object, properties: { success: { type: boolean } } }
"##,
        );
        assert_eq!(description.check(&exchange("DELETE", "/api/v2/deals/3/followers/9", "", (200, r#"{"success":true}"#)), ""), vec![]);
        assert_eq!(
            description.check(&exchange("DELETE", "/api/v2/deals/x/followers/y", "", (200, r#"{"success":true,"extra":1}"#)), ""),
            vec![
                fails("DELETE /api/v2/deals/x/followers/y request", "path parameter id is text, the vendor says a whole number"),
                fails("DELETE /api/v2/deals/x/followers/y request", "path parameter follower_id is text, the vendor says a whole number"),
                fails("DELETE /api/v2/deals/x/followers/y answer", "extra is not in the vendor's description"),
            ]
        );
    }

    const THINGS: &str = r#"
openapi: 3.0.3
paths:
  /things:
    get:
      responses:
        200:
          description: the things
          content:
            application/json:
              schema: { type: object, properties: { data: { type: array, items: { type: object, properties: { id: { type: string } } } } } }
    post:
      requestBody:
        content:
          application/x-www-form-urlencoded:
            schema: { type: object, properties: { name: { type: string } } }
      responses:
        201: { description: made }
        401: { description: not signed in }
  /things/{id}:
    delete:
      responses:
        204: { description: gone }
        default:
          description: an error
          content:
            application/json:
              schema: { type: object, properties: { error: { type: string } } }
    patch:
      requestBody:
        content:
          application/json:
            schema: { type: object, properties: { name: { type: string } } }
      responses:
        2XX: { description: changed }
"#;

    #[test]
    fn an_empty_answer_with_no_content_declared_passes() {
        assert_eq!(described(THINGS).check(&exchange("DELETE", "/things/1", "", (204, "")), ""), vec![]);
    }

    #[test]
    fn a_form_body_is_could_not_check_naming_its_type() {
        let mut posted = exchange("POST", "/things", "name=anvil", (201, ""));
        posted.headers = vec![("Content-Type".into(), "application/x-www-form-urlencoded; charset=utf-8".into())];
        assert_eq!(described(THINGS).check(&posted, ""), vec![Finding::CouldNotCheck { what: "application/x-www-form-urlencoded body".into(), at: "POST /things request".into() }]);
    }

    #[test]
    fn a_body_where_none_is_taken_or_declared_fails_on_success_and_is_named_otherwise() {
        let description = described(THINGS);
        assert_eq!(
            description.check(&exchange("GET", "/things", r#"{"q":1}"#, (200, r#"{"data":[]}"#)), ""),
            vec![fails("GET /things request", "sends a body the vendor's description does not take")]
        );
        assert_eq!(
            description.check(&exchange("PATCH", "/things/1", r#"{"name":"a"}"#, (200, r#"{"ok":true}"#)), ""),
            vec![fails("PATCH /things/1 answer", "answers a body the vendor's description does not declare")]
        );
        let mut refused = exchange("POST", "/things", "", (401, r#"{"error":"not signed in"}"#));
        refused.headers.clear();
        assert_eq!(description.check(&refused, ""), vec![Finding::CouldNotCheck { what: "a body on an answer for which the vendor's description declares none".into(), at: "POST /things 401".into() }]);
    }

    #[test]
    fn an_empty_answer_where_content_is_declared_fails_only_on_success() {
        assert_eq!(
            described(THINGS).check(&exchange("GET", "/things", "", (200, "")), ""),
            vec![fails("GET /things answer", "answers no body, though the vendor's description declares one")]
        );
        assert_eq!(described(THINGS).check(&exchange("DELETE", "/things/1", "", (500, "")), ""), vec![]);
    }

    #[test]
    fn an_answer_status_the_description_does_not_list_fails() {
        assert_eq!(
            described(THINGS).check(&exchange("GET", "/things", "", (418, "")), ""),
            vec![fails("GET /things answer", "answered 418, which the vendor's description does not list for GET /things")]
        );
    }

    #[test]
    fn default_covers_any_status() {
        let description = described(THINGS);
        assert_eq!(description.check(&exchange("DELETE", "/things/1", "", (500, r#"{"error":"boom"}"#)), ""), vec![]);
        assert_eq!(
            description.check(&exchange("DELETE", "/things/1", "", (404, r#"{"error":1}"#)), ""),
            vec![fails("DELETE /things/1 answer", "error is a whole number, the vendor says text")]
        );
        assert_eq!(description.check(&exchange("PATCH", "/things/1", r#"{"name":"a"}"#, (202, "")), ""), vec![]);
    }

    #[test]
    fn a_request_body_is_checked_with_the_unknown_field_rule() {
        assert_eq!(
            described(THINGS).check(&exchange("PATCH", "/things/1", r#"{"name":"a","secret":true}"#, (200, "")), ""),
            vec![fails("PATCH /things/1 request", "secret is not in the vendor's description")]
        );
    }

    #[test]
    fn yaml_response_codes_written_as_numbers_are_read() {
        let description = described(THINGS);
        assert_eq!(
            description.check(&exchange("GET", "/things", "", (200, r#"{"data":[{"id":"1","colour":"red"}]}"#)), ""),
            vec![fails("GET /things answer", "data.0.colour is not in the vendor's description")]
        );
        let json = json_of_yaml(serde_yaml::from_str("{ 200: a, true: b, 1.5: c, x: [1, null] }").unwrap()).unwrap();
        assert_eq!(json, serde_json::json!({ "200": "a", "true": "b", "1.5": "c", "x": [1, null] }));
    }

    #[test]
    fn a_json_description_is_read_as_json() {
        let description = description_from(br#"{"openapi":"3.0.0","servers":[{"url":"/api"}],"paths":{"/a":{"get":{"responses":{"200":{"description":"x"}}}}}}"#, &declared("https://x.invalid/d/spec.json", &"0".repeat(64))).unwrap();
        assert_eq!(description.file_name, "spec.json");
        assert_eq!(description.check(&exchange("GET", "/api/a", "", (200, "")), ""), vec![]);
    }

    fn sha256_of(bytes: &[u8]) -> String {
        use sha2::Digest;
        sha2::Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
    }

    fn temp_cache() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("lf-kit-cache-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(dir.join("descriptions")).unwrap();
        dir
    }

    /// Answers every request with `body`, once per connection.
    async fn serving(body: &'static str) -> String {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let mut buffer = [0u8; 4096];
                let _ = stream.read(&mut buffer).await;
                let _ = stream.write_all(format!("HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len()).as_bytes()).await;
            }
        });
        origin
    }

    #[tokio::test]
    async fn a_cached_description_is_used_without_the_network() {
        let cache = temp_cache();
        let sha = sha256_of(THINGS.as_bytes());
        std::fs::write(cache.join("descriptions").join(&sha), THINGS).unwrap();
        let description = load_with_cache(&declared("https://x.invalid/specs/openapi.yaml", &sha), Some(cache.clone())).await.unwrap();
        assert_eq!((description.file_name.as_str(), description.sha256.as_str()), ("openapi.yaml", sha.as_str()));
        std::fs::remove_dir_all(cache).unwrap();
    }

    #[tokio::test]
    async fn a_fetched_description_is_kept_in_the_cache() {
        let cache = temp_cache();
        let origin = serving(THINGS).await;
        let sha = sha256_of(THINGS.as_bytes());
        load_with_cache(&declared(&format!("{origin}/openapi.yaml"), &sha), Some(cache.clone())).await.unwrap();
        assert_eq!(std::fs::read_to_string(cache.join("descriptions").join(&sha)).unwrap(), THINGS);
        std::fs::remove_dir_all(cache).unwrap();
    }

    #[tokio::test]
    async fn a_changed_checksum_fails_naming_both() {
        let cache = temp_cache();
        let origin = serving(THINGS).await;
        let url = format!("{origin}/openapi.yaml");
        let error = load_with_cache(&declared(&url, &"a".repeat(64)), Some(cache.clone())).await.err().unwrap();
        assert_eq!(error, format!("the vendor's description at {url} changed: its sha256 is {}, the module declares {} (the vendor may have changed its API)", sha256_of(THINGS.as_bytes()), "a".repeat(64)));
        assert!(!cache.join("descriptions").join("a".repeat(64)).exists());
        std::fs::remove_dir_all(cache).unwrap();
    }

    #[tokio::test]
    async fn a_failed_fetch_fails_by_name() {
        let cache = temp_cache();
        let error = load_with_cache(&declared("https://x.invalid/openapi.yaml", &"b".repeat(64)), Some(cache.clone())).await.err().unwrap();
        assert!(error.starts_with("could not fetch the vendor's description from https://x.invalid/openapi.yaml: "), "{error}");
        std::fs::remove_dir_all(cache).unwrap();
    }
}
