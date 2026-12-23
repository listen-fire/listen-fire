//! A module that fills the judge role and asks the host's models role (`lf:module/host-models`),
//! built with module-kit (packages/module-kit/__test__/fixtures/models-echo/asking_component.ts). The
//! host's side is a door each test serves itself: the module's instance hands each request over and
//! waits, and never makes the call.

mod listeners;

use std::path::PathBuf;
use std::process::Command;
use std::sync::OnceLock;
use std::time::Duration;

use listeners::on_listen_fires_runtime;
use module_component::{
    AskingModels, Capabilities, ComponentModule, Contract, Loading, MODELS_ONLY_TO_A_DECLARING_MODULE, ModelAsk, ModelsDoor, Reaches, capabilities_of,
};

const JUDGE: &str = "lf:module/judge@0.1.0";

fn asker() -> Vec<u8> {
    static BUILT: OnceLock<PathBuf> = OnceLock::new();
    let path = BUILT.get_or_init(|| {
        let script = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../packages/module-kit/__test__/fixtures/models-echo/build.mjs");
        let output = Command::new("node")
            .arg(&script)
            .arg("asking")
            .output()
            .unwrap_or_else(|e| panic!("running `node {}` (needs Node and `pnpm install`): {e}", script.display()));
        assert!(output.status.success(), "`node {}` failed:\n{}", script.display(), String::from_utf8_lossy(&output.stderr));
        PathBuf::from(String::from_utf8(output.stdout).unwrap().trim())
    });
    std::fs::read(path).unwrap()
}

fn judge(models: AskingModels) -> ComponentModule {
    ComponentModule::load_bytes(&asker(), Loading { contract: Contract::Role { export: JUDGE.to_owned() }, models, ..Loading::new(Reaches::default(), declares_state_and_files()) }).unwrap()
}

/// A door that answers every ask after `delay` with a fixed answer and one cost line, and counts the asks.
fn door_answering(delay: Duration) -> (AskingModels, std::rc::Rc<std::cell::Cell<usize>>) {
    let (door, mut asks) = ModelsDoor::open();
    let asked = std::rc::Rc::new(std::cell::Cell::new(0));
    let counted = asked.clone();
    tokio::task::spawn_local(async move {
        while let Some(ModelAsk { request, answer, .. }) = asks.recv().await {
            counted.set(counted.get() + 1);
            assert!(request.starts_with(r#"{"label":"judge.ask""#), "{request}");
            tokio::task::spawn_local(async move {
                tokio::time::sleep(delay).await;
                let _ = answer.send(Ok(r#"{"text":"answered","cost":[{"microdollars":5,"label":"fake/model"}]}"#.to_owned()));
            });
        }
    });
    (AskingModels::To(door), asked)
}

async fn ask(module: &ComponentModule, params: &str) -> String {
    let envelope = format!(r#"{{"protocolVersion":"2","method":"probe.ask","params":{params},"settings":{{}}}}"#);
    String::from_utf8(module.call_role(envelope.as_bytes()).await.unwrap()).unwrap()
}

#[test]
fn a_judge_that_asks_the_models_role_imports_it() {
    assert_eq!(capabilities_of(&asker(), None).unwrap(), Capabilities { call_handle: false, connect: false, models: true, files: false });
}

/// The host charges what the call cost itself, so the module reports none of it on its own answer.
#[test]
fn an_ask_is_answered_by_the_hosts_door_and_the_module_reports_no_cost_of_it() {
    on_listen_fires_runtime(async {
        let (models, asked) = door_answering(Duration::ZERO);
        let module = judge(models);
        assert_eq!(ask(&module, "{}").await, r#"{"ok":true,"result":{"answers":[{"text":"answered"}],"cost":[]}}"#);
        assert_eq!(asked.get(), 1);
    });
}

/// Each ask is numbered in the order it was sent through its door, and the door counts what it sent.
#[test]
fn the_door_numbers_its_asks_in_the_order_sent_and_counts_them() {
    on_listen_fires_runtime(async {
        let (door, mut asks) = ModelsDoor::open();
        let sent = door.clone();
        let numbers = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let seen = numbers.clone();
        tokio::task::spawn_local(async move {
            while let Some(ModelAsk { answer, number, .. }) = asks.recv().await {
                seen.borrow_mut().push(number);
                let _ = answer.send(Ok(r#"{"text":"answered","cost":[]}"#.to_owned()));
            }
        });
        let module = judge(AskingModels::To(door));
        assert_eq!(sent.sent(), 0);
        ask(&module, r#"{"times":3}"#).await;
        assert_eq!(sent.sent(), 3);
        let mut numbers = numbers.borrow().clone();
        numbers.sort_unstable();
        assert_eq!(numbers, [1, 2, 3]);
    });
}

#[test]
fn a_request_over_four_mebibytes_is_refused_before_it_reaches_the_host() {
    on_listen_fires_runtime(async {
        let (models, asked) = door_answering(Duration::ZERO);
        let module = judge(models);
        let answered = ask(&module, &format!(r#"{{"size":{}}}"#, 4 * 1024 * 1024)).await;
        assert!(answered.contains(r#""refused":"a model request is at most 4194304 bytes; this one is 41943"#), "{}", &answered[..answered.len().min(300)]);
        assert_eq!(asked.get(), 0);
    });
}

#[test]
fn a_fifth_call_in_flight_from_one_instance_is_refused() {
    on_listen_fires_runtime(async {
        let (models, asked) = door_answering(Duration::from_millis(300));
        let module = judge(models);
        let answered = ask(&module, r#"{"times":5}"#).await;
        let answers = answered.split(r#""cost""#).next().unwrap();
        assert_eq!(answers.matches(r#"{"text":"answered"}"#).count(), 4, "{answered}");
        assert_eq!(answers.matches(r#"{"refused":"this module has 4 model calls in flight already, the most one module may at once"}"#).count(), 1, "{answered}");
        assert_eq!(asked.get(), 4);
        assert_eq!(ask(&module, r#"{"times":4}"#).await.matches(r#"{"text":"answered"}"#).count(), 4, "the places are free again once the calls end");
    });
}

#[test]
fn a_module_lent_no_model_calls_is_answered_why() {
    on_listen_fires_runtime(async {
        let module = judge(AskingModels::Refused("this host lends no model calls here".to_owned()));
        assert_eq!(ask(&module, "{}").await, r#"{"ok":true,"result":{"answers":[{"refused":"this host lends no model calls here"}],"cost":[]}}"#);
    });
}

/// The plugin component of apps/cli/src/__test__/model_asker (a component of the adapter contract that declares `models`): `name-it`
/// asks the models role for one answer and returns the reply.
fn adapter_asker() -> Vec<u8> {
    static BUILT: OnceLock<PathBuf> = OnceLock::new();
    let path = BUILT.get_or_init(|| {
        let script = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../apps/cli/src/__test__/model_asker/build.mjs");
        let output = Command::new("node")
            .arg(&script)
            .output()
            .unwrap_or_else(|e| panic!("running `node {}` (needs Node and `pnpm install`): {e}", script.display()));
        assert!(output.status.success(), "`node {}` failed:\n{}", script.display(), String::from_utf8_lossy(&output.stderr));
        PathBuf::from(String::from_utf8(output.stdout).unwrap().lines().next().unwrap().trim())
    });
    std::fs::read(path).unwrap()
}

async fn name_it(models: AskingModels) -> String {
    let module = ComponentModule::load_bytes(&adapter_asker(), Loading { models, ..Loading::new(Reaches::default(), declares_state_and_files()) }).unwrap();
    let envelope = r#"{"protocolVersion":"2","method":"invokePlugin","params":{"name":"name-it","config":{"name":"Vireo"},"extractedContext":{}},"settings":{},"cacheScopeId":"c"}"#;
    String::from_utf8(module.call("t", envelope.as_bytes()).await.unwrap()).unwrap()
}

#[test]
fn an_adapter_component_passed_a_door_reaches_it() {
    on_listen_fires_runtime(async {
        let (door, mut asks) = ModelsDoor::open();
        let asked = std::rc::Rc::new(std::cell::Cell::new(0));
        let counted = asked.clone();
        tokio::task::spawn_local(async move {
            while let Some(ModelAsk { answer, .. }) = asks.recv().await {
                counted.set(counted.get() + 1);
                let _ = answer.send(Ok(r#"{"text":"Vireo, named","cost":[{"microdollars":5,"label":"fake/model"}]}"#.to_owned()));
            }
        });
        let answered = name_it(AskingModels::To(door)).await;
        assert_eq!(asked.get(), 1, "{answered}");
        assert!(answered.contains("Vireo, named"), "{answered}");
        assert!(answered.contains(r#""microdollars":5"#), "the door's cost rides the module's answer: {answered}");
    });
}

#[test]
fn an_adapter_component_passed_the_refusal_is_told_it_when_it_asks() {
    on_listen_fires_runtime(async {
        let answered = name_it(AskingModels::Refused(MODELS_ONLY_TO_A_DECLARING_MODULE.to_owned())).await;
        assert!(answered.contains(MODELS_ONLY_TO_A_DECLARING_MODULE), "{answered}");
    });
}

/// The caller stops waiting: the instance still waits for the host's answer, as a call past its
/// deadline runs to its end. Once the instance itself ends (here its task set is dropped, as a kept
/// module's thread drops it), the host's side finds no one waiting.
#[test]
fn an_ask_is_waited_for_while_its_instance_lives_and_no_longer_once_it_ends() {
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    let tasks = tokio::task::LocalSet::new();
    let (door, mut asks) = ModelsDoor::open();
    let asked = tasks.block_on(&runtime, async {
        let module = judge(AskingModels::To(door));
        let asking = tokio::task::spawn_local(async move { ask(&module, "{}").await });
        let asked = tokio::time::timeout(Duration::from_secs(5), asks.recv()).await.unwrap().unwrap();
        asking.abort();
        let _ = asking.await;
        tokio::time::sleep(Duration::from_millis(100)).await;
        asked
    });
    assert!(!asked.answer.is_closed(), "the instance still waits for the answer after its caller stopped");
    drop(tasks);
    assert!(asked.answer.is_closed(), "the instance is gone, and its wait with it");
}

/// A door the host closed answers every ask with the host's text, and the ask never reaches the host.
#[test]
fn a_closed_door_refuses_an_ask_with_the_hosts_text_before_it_reaches_the_host() {
    on_listen_fires_runtime(async {
        let (models, asked) = door_answering(Duration::ZERO);
        let AskingModels::To(door) = &models else { unreachable!("door_answering lends a door") };
        let door = door.clone();
        let module = judge(models);
        door.close("the host closed this door".to_owned());
        assert_eq!(ask(&module, r#"{"times":2}"#).await, r#"{"ok":true,"result":{"answers":[{"refused":"the host closed this door"},{"refused":"the host closed this door"}],"cost":[]}}"#);
        assert_eq!((asked.get(), door.sent()), (0, 0));
    });
}

/// A module restarted with another door: its next call starts a fresh instance of the same compile,
/// whose asks come through the new door, numbered from 1, while the first door counts only its own.
#[test]
fn a_restarted_module_starts_a_fresh_instance_that_asks_through_its_own_door() {
    on_listen_fires_runtime(async {
        let (first, mut asks) = ModelsDoor::open();
        let doors = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let seen = doors.clone();
        tokio::task::spawn_local(async move {
            while let Some(ModelAsk { answer, door, number, .. }) = asks.recv().await {
                seen.borrow_mut().push((door, number));
                let _ = answer.send(Ok(r#"{"text":"answered","cost":[]}"#.to_owned()));
            }
        });
        let module = judge(AskingModels::To(first.clone()));
        ask(&module, "{}").await;
        let second = first.another();
        assert_ne!(second.id(), first.id());
        let restarted = module.restarting(AskingModels::To(second.clone())).unwrap();
        ask(&restarted, "{}").await;
        assert_eq!(*doors.borrow(), [(first.id(), 1), (second.id(), 1)]);
        assert_eq!((first.sent(), second.sent()), (1, 1));
        assert_eq!(restarted.instances(), module_component::InstanceCount { made: 2, alive: 2 }, "a fresh instance beside the first, which runs until its module goes");
        drop(module);
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(restarted.instances().alive, 1, "the first instance ended with its module");
    });
}

/// The package declares state and files: each call is lent what its lending carries.
fn declares_state_and_files() -> module_component::Declared {
    module_component::Declared { state: module_component::Declaration::Declared, files: module_component::Declaration::Declared }
}
