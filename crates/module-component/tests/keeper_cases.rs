// The cases in packages/module-kit/__test__/fixtures/keeper/cases.json, run
// against the kit keeper through this host. The Node host runs the same file
// (packages/module-kit/__test__/keeper_cases.unit.test.ts): a case one host
// passes and the other fails is a defect in a host, not in the case.

use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use module_component::{Calling, ComponentError, ComponentModule, Lending, Loading, Reaches, StateAccess, StateAt, StateEntry, StateError, StatePage, StatePlace, StateStore, Swap};
use serde_json::{Value, json};

fn keeper_wasm() -> PathBuf {
    let script = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../packages/module-kit/__test__/fixtures/keeper/build.mjs");
    let output = Command::new("node")
        .arg(&script)
        .output()
        .unwrap_or_else(|e| panic!("running `node {}` (needs Node and `pnpm install`): {e}", script.display()));
    assert!(output.status.success(), "`node {}` failed:\n{}", script.display(), String::from_utf8_lossy(&output.stderr));
    PathBuf::from(String::from_utf8(output.stdout).unwrap().trim())
}

/// Module state in memory, each key with the place it was first written at.
#[derive(Default)]
struct Memory {
    kept: Mutex<HashMap<(StateAt, String), (u64, String)>>,
    places: Mutex<u64>,
}

impl StateStore for Memory {
    fn get(&self, at: &StateAt, key: &str) -> Result<Option<String>, StateError> {
        Ok(self.kept.lock().unwrap().get(&(at.clone(), key.to_owned())).map(|(_, value)| value.clone()))
    }

    fn set(&self, at: &StateAt, key: &str, value: &str) -> Result<(), StateError> {
        let place = {
            let mut places = self.places.lock().unwrap();
            *places += 1;
            *places
        };
        let mut kept = self.kept.lock().unwrap();
        let entry = kept.entry((at.clone(), key.to_owned())).or_insert((place, String::new()));
        entry.1 = value.to_owned();
        Ok(())
    }

    fn delete(&self, at: &StateAt, key: &str) -> Result<(), StateError> {
        self.kept.lock().unwrap().remove(&(at.clone(), key.to_owned()));
        Ok(())
    }

    fn entries(&self, at: &StateAt, prefix: &str, after: Option<&str>) -> Result<StatePage, StateError> {
        let after: Option<u64> = after.map(|after| after.parse().map_err(|_| StateError::Refused(format!("{after:?} is not a cursor")))).transpose()?;
        let kept = self.kept.lock().unwrap();
        let mut found: Vec<_> = kept
            .iter()
            .filter(|((there, key), (place, _))| there == at && key.starts_with(prefix) && after.is_none_or(|after| *place > after))
            .map(|((_, key), (place, value))| (*place, StateEntry { key: key.clone(), value: value.clone() }))
            .collect();
        found.sort_by_key(|(place, _)| *place);
        Ok(StatePage { entries: found.into_iter().map(|(_, entry)| entry).collect(), next: None })
    }

    fn compare_and_set(&self, at: &StateAt, change: Swap<'_>) -> Result<bool, StateError> {
        let present = self.get(at, change.key)?;
        let found = match (present.as_deref(), change.expected) {
            (None, None) => true,
            (Some(stored), Some(expected)) => module_component::same_json(stored, expected),
            (None, Some(_)) | (Some(_), None) => false,
        };
        if !found {
            return Ok(false);
        }
        self.set(at, change.key, change.value).map(|()| true)
    }
}

fn lending_of(step: &Value, store: &Arc<Memory>) -> Lending {
    let method = step["method"].as_str().unwrap();
    let place = || StatePlace { store: store.clone(), at: StateAt { state_id: step["stateId"].as_str().unwrap().to_owned(), module: "@lf/keeper".to_owned() } };
    match &step["lent"] {
        Value::String(kind) if kind == "readWrite" => Lending { state: StateAccess::ReadWrite(place()), run: None },
        Value::String(kind) if kind == "read" => Lending {
            state: StateAccess::Read { place: place(), writes_refused: format!("module state is read only in a \"{method}\" call") },
            run: None,
        },
        Value::Object(refused) => Lending::refusing(refused["refused"].as_str().unwrap()),
        other => panic!("a case lends {other}, which this runner does not know"),
    }
}

const CASE_KEYS: &[&str] = &["name", "deadlineMs", "steps"];
const STEP_KEYS: &[&str] = &["method", "params", "lent", "stateId", "expect"];
const EXPECT_KEYS: &[&str] = &["texts", "error", "timedOut", "log", "afterMs"];

fn only_known(value: &Value, known: &[&str], of: &str) -> Result<(), String> {
    let Some(object) = value.as_object() else { return Err(format!("{of} is not an object")) };
    match object.keys().find(|key| !known.contains(&key.as_str())) {
        Some(key) => Err(format!("{of} has a field {key:?}, which this runner does not know")),
        None => Ok(()),
    }
}

/// A misspelled field would be read as absent and the check it names skipped, so a case that names one is an error.
fn checked_case(case: &Value) -> Result<(), String> {
    only_known(case, CASE_KEYS, "the case")?;
    for step in case["steps"].as_array().ok_or("the case has no steps")? {
        only_known(step, STEP_KEYS, "a step")?;
        only_known(&step["expect"], EXPECT_KEYS, "a step's expect")?;
    }
    Ok(())
}

struct Step<'a> {
    module: &'a ComponentModule,
    step: &'a Value,
    store: &'a Arc<Memory>,
    logs: &'a mut Vec<String>,
}

/// What a case's step found that its file did not say, or nothing.
async fn step_of(running: Step<'_>) -> Result<(), String> {
    let Step { module, step, store, logs } = running;
    let envelope = json!({ "protocolVersion": "2", "method": step["method"], "cacheScopeId": "c", "params": step["params"] }).to_string();
    let calling = Calling {
        tenant: "t",
        envelope: envelope.as_bytes(),
        header: None,
        lending: lending_of(step, store),
        files: module_component::FilesLending::not_lent("records.list"),
        limits: module_component::RequestLimits::NotCounted,
        lent: None,
    };
    let asked = module.call_with(calling).await;
    let expect = &step["expect"];
    if expect["timedOut"] == json!(true) {
        if !matches!(asked, Err(ComponentError::TimedOut(_))) {
            return Err(format!("expected a time out, got {asked:?}"));
        }
    } else {
        let answer: Value = serde_json::from_slice(&asked.map_err(|e| format!("the call failed: {e:?}"))?).map_err(|e| format!("the answer is not JSON: {e}"))?;
        match expect["error"].as_str() {
            Some(message) => {
                if answer["error"]["message"] != json!(message) {
                    return Err(format!("expected the error {message:?}, got {answer}"));
                }
            }
            None if answer["ok"] != json!(true) => return Err(format!("expected an answer, got {answer}")),
            None => {}
        }
        if let Some(texts) = expect.get("texts") {
            let found: Vec<Value> = answer["result"].as_array().into_iter().flatten().map(|note| note["position"]["identity"]["data"]["text"].clone()).collect();
            if &json!(found) != texts {
                return Err(format!("expected the texts {texts}, got {}", json!(found)));
            }
        }
    }
    if let Some(after) = expect["afterMs"].as_u64() {
        tokio::time::sleep(Duration::from_millis(after)).await;
    }
    logs.extend(module.take_logs().into_iter().map(|line| line.message));
    if let Some(line) = expect["log"].as_str() {
        if !logs.iter().any(|seen| seen == line) {
            return Err(format!("expected the log line {line:?}, got {logs:?}"));
        }
    }
    Ok(())
}

#[test]
fn every_case_in_the_shared_file_answers_as_it_says() {
    let wasm = keeper_wasm();
    let cases: Vec<Value> = serde_json::from_str(include_str!("../../../packages/module-kit/__test__/fixtures/keeper/cases.json")).unwrap();
    assert!(!cases.is_empty());
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    let failures = tokio::task::LocalSet::new().block_on(&runtime, async {
        let mut failures = Vec::new();
        for case in &cases {
            if let Err(why) = checked_case(case) {
                failures.push(format!("{}: {why}", case["name"]));
                continue;
            }
            let mut loading = Loading::new(Reaches::default(), declares_state_and_files());
            if let Some(deadline) = case["deadlineMs"].as_u64() {
                loading.call_deadline = Duration::from_millis(deadline);
            }
            let module = ComponentModule::load(&wasm, loading).unwrap();
            let (store, mut logs) = (Arc::new(Memory::default()), Vec::new());
            for step in case["steps"].as_array().unwrap() {
                if let Err(why) = step_of(Step { module: &module, step, store: &store, logs: &mut logs }).await {
                    failures.push(format!("{}: {}: {why}", case["name"], step["method"]));
                    break;
                }
            }
            eprintln!("case: {}", case["name"]);
        }
        failures
    });
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn a_case_with_a_field_the_runner_does_not_know_is_an_error() {
    let step = |extra: Value| {
        let mut step = json!({ "method": "getRelated", "params": {}, "lent": "readWrite", "stateId": "s1", "expect": {} });
        step.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        step
    };
    let case = |step: Value| json!({ "name": "n", "steps": [step] });
    assert_eq!(checked_case(&case(step(json!({})))), Ok(()));
    assert!(checked_case(&json!({ "name": "n", "deadlineMS": 1, "steps": [] })).unwrap_err().contains("deadlineMS"));
    assert!(checked_case(&case(step(json!({ "stateid": "s1" })))).unwrap_err().contains("stateid"));
    assert!(checked_case(&case(step(json!({ "expect": { "text": ["a"] } })))).unwrap_err().contains("text"));
}

/// The keeper's package declares state and files: each call is lent what its lending carries.
fn declares_state_and_files() -> module_component::Declared {
    module_component::Declared { state: module_component::Declaration::Declared, files: module_component::Declaration::Declared }
}
