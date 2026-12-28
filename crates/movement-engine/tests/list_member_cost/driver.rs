//! One row's program run to its end through the segment, as the Rust
//! embedding drives it: each answer handed in as a value, no JSON text per
//! step. A fake `crm` module answers walks; every other request is answered
//! as the embedding answers it when it has no store.

use std::collections::{BTreeMap, VecDeque};

use movement_engine::env;
use movement_engine::executor::{PendingRequest, Step};
use movement_engine::js::Js;
use serde_json::{Value as Json, json};

use super::counting;

const CATALOG: &str = r#"{"adapters":{"crm":{"constructionArgs":[],"schemas":{"":{
    "positions":{"Deal":{"properties":{"Name":"text","Amount":"number"},"edges":{}}},
    "collections":{"Deals":{"target":"Deal"}},
    "writableRoots":{}}}}},"credentials":{},"plugins":{}}"#;

/// What a row's members are, made without calling a function per member, so
/// building them adds no member's work.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Members {
    /// `xs`, numbers from 65 to 74 (the code points of `ABCDEFGHIJ`, repeated).
    Numbers,
    /// `rs`, records of three fields.
    Records,
    /// `Deals` records the fake module holds, walked from `src`.
    Walked,
}

/// One benchmark row: a statement or two that work over `members`
/// members, in `Go`, with any functions they call beside it.
pub struct Row {
    pub id: &'static str,
    pub members: Members,
    pub body: &'static str,
    pub functions: &'static str,
}

pub fn source(row: &Row, members: usize) -> String {
    let made = match row.members {
        // A size the harness uses is a multiple of ten.
        Members::Numbers => format!("  xs = Text.toCodePoints(Text.repeat(\"ABCDEFGHIJ\", {}))\n", members / 10),
        Members::Records => format!("  rs = List.repeat({{ Name: \"Deal\", Stage: \"Open\", Amount: 5 }}, {members})\n"),
        Members::Walked => String::new(),
    };
    format!("import {{ crm }} from adapters\nsrc = connect crm\n{}\nfunction Go() {{\n{made}{}\n}}\n", row.functions, row.body)
}

pub fn input(row: &Row, members: usize, max_steps: Option<u64>) -> String {
    let mut input = json!({
        "entry": "segment", "source": source(row, members),
        "languageVersion": movement_engine::embed::LANGUAGE_VERSION, "segmentId": "g1", "serves": [],
        "now": "2026-12-27T12:00:00.000Z", "event": null, "movementName": "Go", "recordsReturned": true, "args": [],
        "recording": { "level": "none" }, "nativeCheck": true, "seed": 7,
        "catalog": serde_json::from_str::<Json>(CATALOG).unwrap(),
    });
    if let Some(steps) = max_steps {
        input["limits"] = json!({ "maxSteps": steps });
    }
    input.to_string()
}

fn deal(i: usize) -> Js {
    let data = env::object_of(vec![("Name", Js::str(format!("Deal {i}"))), ("Amount", Js::Number(((i * 37) % 1000) as f64))]);
    let identity = env::object_of(vec![("kind", Js::str("stable")), ("recordId", Js::str(format!("d{i}"))), ("data", data)]);
    env::object_of(vec![("adapterType", Js::str("crm")), ("recordType", Js::str("Deal")), ("identity", identity)])
}

/// What one run asked of its host and traced, by kind.
#[derive(Debug, Default, Clone)]
pub struct Exchanges {
    /// `family.method` to how many such requests.
    pub messages: BTreeMap<String, u64>,
    /// A trace entry's `kind` to how many were handed over.
    pub traced: BTreeMap<String, u64>,
}

/// The fake host: the `crm` module over `deals` records, the cancel gate
/// always open, every other request acknowledged.
struct Host {
    deals: usize,
    positions: BTreeMap<u64, Json>,
}

impl Host {
    fn serve(&mut self, request: &PendingRequest, seen: &mut Exchanges) -> Option<Json> {
        *seen.messages.entry(format!("{}.{}", request.family, request.method)).or_default() += 1;
        match (request.family, request.method.as_str()) {
            ("adapters", "resolve") => Some(json!({ "instance": "i1", "adapterType": "crm", "methods": ["getRelated", "getFieldValue"] })),
            ("adapters", "call") => Some(self.call(request)),
            ("control", _) => Some(json!(false)),
            ("trace", "append") => {
                let entries = env::json_of_js(&env::decode(&request.args["entries"]).expect("trace entries on the eval wire"));
                for entry in entries.as_array().into_iter().flatten() {
                    *seen.traced.entry(entry["kind"].as_str().unwrap_or("?").to_string()).or_default() += 1;
                }
                None
            }
            _ => None,
        }
    }

    fn call(&mut self, request: &PendingRequest) -> Json {
        let handle = request.args["positionRef"].as_u64().expect("a position handle");
        if let Some(position) = request.args.get("position") {
            self.positions.insert(handle, env::json_of_js(&env::decode(position).expect("a position")));
        }
        let args = env::json_of_js(&env::decode(&request.args["args"]).expect("call arguments"));
        let result = match request.args["method"].as_str().expect("a method") {
            "getRelated" => Js::array((0..self.deals).map(|i| env::object_of(vec![("position", deal(i))])).collect()),
            "getFieldValue" => {
                let field = args["fieldId"].as_str().expect("a field id");
                env::js_of_json(&self.positions[&handle]["identity"]["data"][field])
            }
            other => panic!("the fake module has no method {other}"),
        };
        json!({ "result": env::encode_plain(&result) })
    }
}

/// `row` over `members` members, run to its end: what the segment finished
/// with and what crossed to the host. Memory requests are counted only while
/// the engine runs, never while the host serves.
pub fn run(row: &Row, members: usize, max_steps: Option<u64>) -> (Json, Exchanges) {
    let deals = if row.members == Members::Walked { members } else { 0 };
    let mut host = Host { deals, positions: BTreeMap::new() };
    let mut seen = Exchanges::default();
    let input = input(row, members, max_steps);
    let mut segment = movement_engine::begin(&input).expect("the input reads");
    let mut step = segment.start().expect("the segment starts");
    let mut outstanding = VecDeque::new();
    let done = loop {
        match step {
            Step::Done(done) => break done,
            Step::Pending(pending) => {
                outstanding.extend(pending);
                let request = outstanding.pop_front().expect("a request to answer");
                counting::counting(false);
                let answer = host.serve(&request, &mut seen);
                counting::counting(true);
                step = segment.answer(request.id, Ok(answer)).expect("the answer is taken");
            }
        }
    };
    (done, seen)
}

/// The steps the engine counted over a run of `row`: the least step limit it
/// runs under, found by halving, since the count is not reported.
pub fn steps(row: &Row, members: usize) -> u64 {
    let stopped = |limit: u64| run(row, members, Some(limit)).0.to_string().contains("MOVENG_LIMIT_STEPS");
    // A run under a limit of `low` stops (zero stops every run), under `high` it does not.
    let (mut low, mut high) = (0u64, 1024u64);
    while stopped(high) {
        low = high;
        high *= 2;
    }
    while high - low > 1 {
        let mid = low + (high - low) / 2;
        if stopped(mid) { low = mid } else { high = mid }
    }
    high
}
