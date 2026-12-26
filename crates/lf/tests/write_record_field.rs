//! A field that holds a record, over the wire: a crate module declares a
//! deal whose `Value` holds a `money` (`amount`, `currency`), and
//! `listen-fire check` holds a value written to it to that type, as it holds
//! a boolean field to a boolean.

use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, Mutex};

use module_kit::*;
use serde_json::Value;

/// `money_readable`, a module that lists `money` as a type a program reads;
/// otherwise one that marks it not readable, a type only ever held in a
/// deal's `Value`.
/// `value_is_text`, a deal whose `Value` is text, so nothing holds the not
/// readable `money`: the catalog 0.18.1 made of the module, which held no
/// `money` at all.
/// `money_unlisted`, a module that never lists the `money` its deal's
/// `Value` holds, so the tool cannot describe it; `value_names_no_type`, one
/// whose `Value` holds a record of no type, a fault the tool refused before.
/// `money_writable`, a `money` a program may write as well (still not
/// readable); `discriminated`, a deal written by its `Kind`, whose variant
/// `money` is the type `Value` holds.
#[derive(Clone, Default)]
struct Deals {
    money_readable: bool,
    value_is_text: bool,
    money_unlisted: bool,
    value_names_no_type: bool,
    money_writable: bool,
    discriminated: bool,
    /// The hidden `money` keyed by an id of its own, as a readable one is.
    hidden_keyed: bool,
    /// Each deal a run writes, its fields as JSON.
    written: Arc<Mutex<Vec<String>>>,
}

/// The one deal the module holds: its `Value` is 5 EUR.
fn held_deal() -> Obj {
    obj! { "Name" => Js::str("a"), "Flag" => Js::Bool(true), "Value" => Js::from(obj! { "amount" => Js::Num(5usize.into()), "currency" => Js::str("EUR") }) }
}

impl Deals {
    fn money_id(&self) -> &'static str {
        if self.money_readable || self.hidden_keyed { "tblMoney" } else { "money" }
    }
}

impl Adapter for Deals {
    fn manifest(&self) -> AdapterManifest {
        AdapterManifest::new("deals").triggers(["webhook"])
    }

    async fn list_entry_points(&self, _: &Ctx) -> Answer<Vec<EntryPoint>> {
        let money = EntryPoint { type_id: self.money_id().into(), display_name: "money".into(), writable: self.money_writable, readable: self.money_readable, description: None, rest: Obj::new() };
        let deal = EntryPoint { type_id: "Deal".into(), display_name: "Deal".into(), writable: true, readable: true, description: None, rest: Obj::new() };
        Ok(if self.money_unlisted { vec![deal] } else { vec![deal, money] })
    }

    async fn describe(&self, _: &Ctx, request: Describe) -> Answer<Option<TypeDescriptor>> {
        let descriptor = |type_id: &str, display_name: &str, fields: Vec<Field>| TypeDescriptor {
            type_id: type_id.into(),
            display_name: display_name.into(),
            fields,
            references: vec![],
            deletable: None,
            rest: Obj::new(),
        };
        let money_id = self.money_id();
        let deal = |value: Field| {
            let mut fields = vec![Field::new("Name", "string", true, true), Field::new("Flag", "boolean", true, false), value];
            let mut deal = descriptor("Deal", "Deal", Vec::new());
            if self.discriminated {
                fields.push(Field::new("Kind", "string", true, false));
                deal.rest = obj! { "discriminatedWrite" => Js::from(obj! { "discriminant" => Js::str("Kind"), "variantTypes" => Js::from(obj! { "money" => Js::str("money") }) }) };
            }
            deal.fields = fields;
            Some(deal)
        };
        Ok(match request.type_id.as_str() {
            "Deal" if self.value_is_text => deal(Field::new("Value", "string", true, false)),
            "Deal" => {
                let mut value = Field::new("Value", "record", true, false);
                let held = if self.value_names_no_type { "" } else { money_id };
                value.rest = obj! { "record" => Js::from(obj! { "typeId" => Js::str(held) }) };
                deal(value)
            }
            id if id == money_id => Some(descriptor(money_id, "money", vec![Field::new("amount", "number", self.money_writable, true), Field::new("currency", "string", self.money_writable, true)])),
            _ => None,
        })
    }

    async fn get_field_value(&self, _: &Ctx, request: GetFieldValue) -> Answer<Js> {
        Ok(request.position.field(&request.field_id).cloned().unwrap_or(Js::Null))
    }

    async fn get_related(&self, _: &Ctx, request: GetRelated) -> Answer<Vec<Related>> {
        Ok(match request.field_id.as_str() {
            "Deal" => vec![request.related(Position::stable("deals", "Deal", "d1", held_deal()))],
            _ => Vec::new(),
        })
    }

    async fn create_record(&self, _: &Ctx, request: CreateRecord) -> Answer<Written> {
        self.written.lock().unwrap().push(Js::Obj(request.fields.clone()).to_json());
        Ok(Written { record: RecordRef { adapter_type: "deals".into(), external_id: "d2".into(), record_type: "Deal".into(), data: request.fields, url: None }, events: None })
    }
}

/// The module host on a loopback port of its own thread; its port.
fn serve(deals: Deals) -> u16 {
    let (sent, port) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        tokio::task::LocalSet::new().block_on(&runtime, async move {
            let listener = module_kit::Listener::bind(&module_kit::Address::Tcp(([127, 0, 0, 1], 0).into())).await.unwrap();
            sent.send(listener.address().parse::<u16>().unwrap()).unwrap();
            Host::new().adapter(deals).serve(listener).await.unwrap();
        });
    });
    port.recv().unwrap()
}

struct Project(PathBuf);

impl Project {
    fn new(port: u16) -> Project {
        let root = std::env::temp_dir().join(format!("lf-write-record-field-{}-{port}", std::process::id()));
        std::fs::remove_dir_all(&root).ok();
        assert!(Command::new(env!("CARGO_BIN_EXE_listen-fire")).arg("init").arg(&root).output().unwrap().status.success());
        std::fs::remove_file(root.join("movements/hello.mvt")).unwrap();
        std::fs::create_dir_all(root.join("externals/deals")).unwrap();
        std::fs::write(root.join("externals/deals/lf-external.yaml"), format!("name: deals\nkind: adapter\nprotocol: 2\nurl: http://127.0.0.1:{port}/deals\n")).unwrap();
        Project(root)
    }

    /// The error codes `listen-fire check` gives a write of `fields`.
    fn refused(&self, fields: &str) -> Vec<String> {
        self.errors(&format!("write d-[:Deal]-> {{ Name: \"a\", {fields} }}"))
    }

    /// The error codes `listen-fire check` gives a function whose body is `line`.
    fn errors(&self, line: &str) -> Vec<String> {
        self.said(&format!("function m() {{\n  {line}\n}}")).into_iter().map(|(code, _)| code).collect()
    }

    /// Each error `listen-fire check` gives `functions` beside the connection
    /// `d`, by its code and its message.
    fn said(&self, functions: &str) -> Vec<(String, String)> {
        self.said_of(&format!("import {{ deals }} from adapters\nd = connect deals\n\n{functions}\n"))
    }

    /// Each error `listen-fire check` gives the file `movement`.
    fn said_of(&self, movement: &str) -> Vec<(String, String)> {
        std::fs::write(self.0.join("movements/m.mvt"), movement).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_listen-fire")).args(["check", "--json"]).current_dir(&self.0).output().unwrap();
        let out = String::from_utf8_lossy(&out.stdout);
        let checked: Value = serde_json::from_str(&out).unwrap_or_else(|e| panic!("not JSON ({e}): {out}"));
        let diagnostics = checked["diagnostics"].as_array().unwrap_or_else(|| panic!("no diagnostics: {checked}"));
        let text = |d: &Value, key: &str| d[key].as_str().unwrap_or_default().to_string();
        diagnostics.iter().filter(|d| d["severity"] == "error").map(|d| (text(d, "code"), text(d, "message"))).collect()
    }

    /// `functions` beside the connection `c` and a manual listen that fires
    /// `g`: the errors `listen-fire check` gives, then what `listen-fire run g`
    /// says, and, once a worker has taken the work it queued, every run it
    /// fired, as `listen-fire runs show` shows each.
    fn checked_and_ran(&self, functions: &str) -> (Vec<(String, String)>, Vec<Value>) {
        let checked = self.said_of(&format!("import {{ deals }} from adapters\nc = connect deals\n\n{functions}\n\nlisten to manual-[:Invocations]-> fire g\n"));
        let out = Command::new(env!("CARGO_BIN_EXE_listen-fire")).args(["run", "g", "--json"]).current_dir(&self.0).output().unwrap();
        let ran: Value = serde_json::from_slice(&out.stdout).unwrap_or_else(|e| panic!("not JSON ({e}): {}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)));
        let drained = Command::new(env!("CARGO_BIN_EXE_listen-fire")).args(["drain", "--until-idle", "--max-seconds", "30"]).current_dir(&self.0).output().unwrap();
        assert!(drained.status.success(), "{}{}", String::from_utf8_lossy(&drained.stdout), String::from_utf8_lossy(&drained.stderr));
        let mut runs: Vec<Value> = vec![ran.clone()];
        let mut ids: Vec<String> = ran["runs"].as_array().into_iter().flatten().filter_map(|run| run["runId"].as_str().map(String::from)).collect();
        while let Some(id) = ids.pop() {
            let out = Command::new(env!("CARGO_BIN_EXE_listen-fire")).args(["runs", "show", &id, "--json"]).current_dir(&self.0).output().unwrap();
            let shown: Value = serde_json::from_slice(&out.stdout).unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&out.stdout).into_owned()));
            ids.extend(shown["run"]["fired"].as_array().into_iter().flatten().filter_map(|fired| fired["run"].as_str().map(String::from)));
            runs.push(shown);
        }
        (checked, runs)
    }

    /// What `listen-fire catalog` shows of the project, each line that
    /// names a deal's `Value` left out.
    fn shown(&self) -> Vec<String> {
        let out = Command::new(env!("CARGO_BIN_EXE_listen-fire")).arg("catalog").current_dir(&self.0).output().unwrap();
        String::from_utf8_lossy(&out.stdout).lines().filter(|line| !line.contains("Value")).map(String::from).collect()
    }

    /// The catalog the check read, for a failure's message.
    fn catalog(&self) -> String {
        let out = Command::new(env!("CARGO_BIN_EXE_listen-fire")).args(["catalog", "--json"]).current_dir(&self.0).output().unwrap();
        let catalog: Value = serde_json::from_slice(&out.stdout).unwrap_or_default();
        catalog["adapters"]["deals"].to_string()
    }

    /// What `listen-fire check` and `listen-fire run` of a clean program say
    /// when they stop: each exit code and error.
    fn stopped(&self) -> Vec<(Option<i32>, String)> {
        std::fs::write(self.0.join("movements/m.mvt"), "import { deals } from adapters\nd = connect deals\n\nlisten to manual-[:Invocations]-> fire m\n\nfunction m() {\n  x = d-[:Deal]->\n}\n").unwrap();
        [&["check", "--json"][..], &["run", "m", "--dry-run", "--json"][..]]
            .iter()
            .map(|args| {
                let out = Command::new(env!("CARGO_BIN_EXE_listen-fire")).args(*args).current_dir(&self.0).output().unwrap();
                let said: Value = serde_json::from_slice(&out.stdout).unwrap_or_default();
                (out.status.code(), said["error"].as_str().map_or_else(|| String::from_utf8_lossy(&out.stdout).into_owned(), String::from))
            })
            .collect()
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

#[test]
fn check_holds_a_value_written_to_a_record_field_to_the_record_s_type() {
    let project = Project::new(serve(Deals { money_readable: true, ..Deals::default() }));
    let none: Vec<String> = Vec::new();
    assert_eq!(project.refused("Value: { amount: 7, currency: \"USD\" }"), none);
    for refused in ["Value: 7", "Value: { amount: \"oops\", currency: \"USD\" }", "Value: { amount: 7 }", "Flag: 7"] {
        assert_eq!(project.refused(refused), ["MOV_WRITE_FIELD_TYPE"], "{refused}: {}", project.catalog());
    }
    assert_eq!(project.refused("Missing: 7"), ["MOV_WRITE_UNKNOWN_FIELD"]);
}

/// A module that marks `money` not readable still has a deal's `Value` held
/// to it: the tool describes every type a record field holds. Described is
/// not reachable: a program walks to `money` no more than before.
#[test]
fn a_record_field_of_a_type_no_program_reads_is_held_to_that_type() {
    let project = Project::new(serve(Deals::default()));
    let catalog: Value = serde_json::from_str(&project.catalog()).unwrap();
    assert!(catalog["schemas"][""]["collections"].get("money").is_none(), "{catalog}");
    assert_eq!(project.errors("x = d-[:money]->"), ["MOV_TRAVERSE_UNKNOWN_EDGE"]);
    let none: Vec<String> = Vec::new();
    assert_eq!(project.refused("Value: { amount: 7, currency: \"USD\" }"), none, "{catalog}");
    for refused in ["Value: 7", "Value: { amount: \"oops\", currency: \"USD\" }", "Value: { amount: 7 }"] {
        assert_eq!(project.refused(refused), ["MOV_WRITE_FIELD_TYPE"], "{refused}: {catalog}");
    }
}

/// A type the catalog holds only because a record field holds it is named,
/// offered and listed exactly as on 0.18.1, whose catalog did not hold it:
/// each program gets the refusal it got then, word for word, and the
/// catalog's text shows it nowhere. As TypeScript holds a value to a type its
/// module does not export, and lets nobody outside name it.
#[test]
fn a_type_held_only_by_a_record_field_is_named_and_listed_as_on_0_18_1() {
    let held = Project::new(serve(Deals::default()));
    let released = Project::new(serve(Deals { value_is_text: true, ..Deals::default() }));
    assert_eq!(held.shown(), released.shown());
    let differ = answers_that_differ(&held, &released, &HIDDEN_TYPE_PROGRAMS, true);
    assert!(differ.is_empty(), "{}\n{}", differ.join("\n"), held.catalog());
}

/// The hidden type keyed by an id that is not its name: a value written to
/// the field is still held to it, the type is still not nameable, and every
/// program and the catalog's text say word for word what they say of one
/// keyed by its name, so nothing shows the key.
#[test]
fn a_hidden_type_keyed_apart_from_its_name_is_held_and_named_as_one_keyed_by_its_name() {
    let keyed = Project::new(serve(Deals { hidden_keyed: true, ..Deals::default() }));
    let named = Project::new(serve(Deals::default()));
    let none: Vec<String> = Vec::new();
    assert_eq!(keyed.refused("Value: { amount: 7, currency: \"USD\" }"), none, "{}", keyed.catalog());
    for refused in ["Value: 7", "Value: { amount: \"oops\", currency: \"USD\" }", "Value: { amount: 7 }"] {
        assert_eq!(keyed.refused(refused), ["MOV_WRITE_FIELD_TYPE"], "{refused}: {}", keyed.catalog());
    }
    assert_eq!(keyed.shown(), named.shown());
    let differ = answers_that_differ(&keyed, &named, &HIDDEN_TYPE_PROGRAMS, true);
    assert!(differ.is_empty(), "{}\n{}", differ.join("\n"), keyed.catalog());
}

/// What a program says of a type nothing may name, each place a program
/// can reach one.
const HIDDEN_TYPE_PROGRAMS: [&str; 11] = [
    // a type test, by the walk and by the type
    "function m(x: <d-[:Deal]->>) {\n  if (x is <d-[:money]->>) {\n    y = 1\n  }\n}",
    "function m(x: <d-[:Deal]->>) {\n  if (x is <d.money>) {\n    y = 1\n  }\n}",
    // a declared parameter
    "function m(x: <d-[:money]->>) {\n  y = 1\n}",
    // a borrowed field type
    "function m() {\n  v: <d-[:money]->.amount> = 7\n}",
    // a node's landing
    "function m() {\n  n = node { m: <d-[:money]->> }\n}",
    // a walk off the connection, and off a deal
    "function m() {\n  x = d-[:money]->\n}",
    "function m(x: <d-[:Deal]->>) {\n  y = x-[:money]->\n}",
    // a write to it
    "function m() {\n  write d-[:money]-> { amount: 7 }\n}",
    // the \"it has:\" lists of an unknown type, each place that lists them
    "function m(x: <d-[:Deal]->>) {\n  if (x is <d.Dael>) {\n    y = 1\n  }\n}",
    "function m(x: <d-[:Dael]->>) {\n  y = 1\n}",
    "function m() {\n  v: <d-[:Dael]->.amount> = 7\n}",
];

/// Each program `held` answers otherwise than `released` does, with both
/// answers; `released_refuses`, whether the released side must refuse each.
fn answers_that_differ(held: &Project, released: &Project, programs: &[&str], released_refuses: bool) -> Vec<String> {
    let mut differ: Vec<String> = Vec::new();
    for program in programs {
        let then = released.said(program);
        assert!(!released_refuses || !then.is_empty(), "0.18.1 refused it: {program}");
        let now = held.said(program);
        if now != then {
            differ.push(format!("{program}\n  now:  {now:?}\n  then: {then:?}"));
        }
    }
    differ
}

/// A hidden type that is also a variant of a write: a discriminated write
/// whose variant `money` is the type `Value` holds. The handle a write of the
/// variant gives back stood on the written type on 0.18.1, whose catalog
/// held no position for `money`; holding `Value` to it must not move it,
/// whether `money` is keyed by its name or by an id of its own.
#[test]
fn a_hidden_type_that_is_a_write_variant_gives_back_the_handle_it_gave_on_0_18_1() {
    for hidden_keyed in [false, true] {
        a_hidden_write_variant_gives_back(hidden_keyed);
    }
}

fn a_hidden_write_variant_gives_back(hidden_keyed: bool) {
    let held = Project::new(serve(Deals { discriminated: true, hidden_keyed, ..Deals::default() }));
    let released = Project::new(serve(Deals { discriminated: true, value_is_text: true, hidden_keyed, ..Deals::default() }));
    let write = "r = write d-[:Deal]-> { Name: \"a\", Kind: \"money\", amount: 7, currency: \"USD\" }";
    let programs: Vec<String> = [
        "",
        "x = r.amount",
        "x = r.Name",
        "x = r.nonexistent",
        "v: <text> = r.amount",
        "x = r-[:money]->",
        "x = r.Value",
    ]
    .iter()
    .map(|read| format!("function m() {{\n  {write}\n  {read}\n}}"))
    .collect();
    let programs: Vec<&str> = programs.iter().map(String::as_str).collect();
    let differ = answers_that_differ(&held, &released, &programs, false);
    assert!(differ.is_empty(), "keyed by an id of its own: {hidden_keyed}\n{}\n{}", differ.join("\n"), held.catalog());
}

/// A hidden type that is writable has a root collection, so a program has a
/// way to reach its position that a not writable one has not. On 0.18.1 the
/// catalog held the collection (target `money`, readable false, described)
/// and no position: holding `Value` to `money` must leave every program the
/// answer it had, a refusal or not, beside the same module with `Value` as
/// text and the same writable `money`.
#[test]
fn a_hidden_type_that_is_writable_is_named_and_listed_as_on_0_18_1() {
    let held = Project::new(serve(Deals { money_writable: true, ..Deals::default() }));
    let released = Project::new(serve(Deals { money_writable: true, value_is_text: true, ..Deals::default() }));
    assert_eq!(held.shown(), released.shown());
    let differ = answers_that_differ(&held, &released, &HIDDEN_TYPE_PROGRAMS, false);
    assert!(differ.is_empty(), "{}\n{}", differ.join("\n"), held.catalog());
}

/// A module whose deal's `Value` holds a `money` it never lists cannot have
/// `money` described, so a value written there could be anything. The
/// catalog is refused where it loads, as its other faults are: the check
/// and the run of the whole project stop, as they do for a module whose
/// record field names no type. The refusal names the module, the type and
/// the field, and says what the module's author does.
#[test]
fn a_record_field_of_a_type_the_module_never_lists_stops_the_project_as_the_catalog_s_other_faults_do() {
    let unlisted = Project::new(serve(Deals { money_unlisted: true, ..Deals::default() })).stopped();
    let said = r#"the catalog does not load: adapters.deals.schemas[""]: the module deals describes type Deal, whose field Value holds a record of type money, which the catalog does not describe: its author lists the type among the module's entry points (marked not readable where no program reads it), so it is described; a catalog built by hand describes it among its types; where the system itself does not define what the record holds, the field is declared as any value instead (`json`), and a program reads it untyped"#;
    assert_eq!(unlisted[0], (Some(1), said.to_string()));
    let unnamed = Project::new(serve(Deals { value_names_no_type: true, ..Deals::default() })).stopped();
    assert!(unnamed[0].1.contains("declares no 'record.typeId'"), "{unnamed:?}");
    // The run stops before it starts, the catalog unread, either way.
    assert_eq!([unlisted[0].0, unlisted[1].0, unnamed[0].0, unnamed[1].0], [Some(1); 4], "{unlisted:?} {unnamed:?}");
}

/// A node whose `Value` borrows a deal's `Value` takes a deal read off the
/// connection: the check says so, and the run's fire of it starts the run,
/// which reads the amount off the deal's `Value` (C1 of the fourth round).
#[test]
fn a_fire_hands_a_deal_to_a_node_whose_field_borrows_its_record_field_and_the_run_agrees_with_the_check() {
    let deals = Deals::default();
    let project = Project::new(serve(deals.clone()));
    let functions = "node N {\n  Value: <c-[:Deal]->.Value>\n}\n\nfunction f(n: <N>) {\n  write c-[:Deal]-> { Name: \"fired\", Flag: n.Value.amount == 5 }\n}\n\nfunction g(run: <manual-[:Invocations]->>) {\n  c-[d:Deal]-> {\n    fire f(d)\n  }\n}";
    let (checked, runs) = project.checked_and_ran(functions);
    assert_eq!(checked, Vec::<(String, String)>::new(), "{}", project.catalog());
    let written: Vec<Value> = deals.written.lock().unwrap().iter().map(|fields| serde_json::from_str(fields).unwrap()).collect();
    assert_eq!(written, [serde_json::json!({ "Name": "fired", "Flag": true })], "{runs:#?}");
}

/// A node an extraction is shaped by, whose `Value` borrows a deal's `Value`,
/// run with the models role the tool's stand-in replying `replied` as the
/// `Value` each time it is asked: what the check says, how many calls the
/// stand-in was sent, what the run says, and each deal the run wrote.
fn extracted(replied: Value) -> (Vec<(String, String)>, usize, String, Vec<Value>) {
    let deals = Deals::default();
    let project = Project::new(serve(deals.clone()));
    let tool = env!("CARGO_BIN_EXE_listen-fire");
    std::fs::create_dir_all(project.0.join("externals/kit_models_stand_in")).unwrap();
    let command = [tool, "--kit-models-stand-in", "--dir", &project.0.display().to_string()].iter().map(|word| serde_json::json!(word).to_string()).collect::<Vec<_>>().join(", ");
    std::fs::write(project.0.join("externals/kit_models_stand_in/lf-external.yaml"), format!("name: kit_models_stand_in\nkind: core\nslot: models\ncommand: [{command}]\n")).unwrap();
    std::fs::create_dir_all(project.0.join(".lf")).unwrap();
    std::fs::write(project.0.join(".lf/kit-models-calls.jsonl"), "").unwrap();
    let record = serde_json::json!({ "records": [{ "Value": { "value": replied, "evidence": { "item": 0, "quote": "a" } } }] });
    std::fs::write(project.0.join(".lf/kit-models.json"), serde_json::json!({ "answers": [{ "text": record.to_string() }] }).to_string()).unwrap();
    let config = std::fs::read_to_string(project.0.join("lf.yaml")).unwrap();
    std::fs::write(project.0.join("lf.yaml"), format!("{config}\ncore:\n  models: \"kit_models_stand_in\"\n")).unwrap();
    let movement = "import { deals } from adapters\nc = connect deals\n\nnode N: \"a deal's value\" {\n  Value: <c-[:Deal]->.Value> \"its value\"\n}\n\n\
        function g(run: <manual-[:Invocations]->>) {\n  c-[deal:Deal]-> {\n    r = only(extract([deal.Name], N))\n    v = r?.Value\n    write c-[:Deal]-> { Name: \"extracted\", Value: v ?? deal.Value }\n  }\n}\n\n\
        listen to manual-[:Invocations]-> fire g\n";
    let checked = project.said_of(movement);
    let out = Command::new(tool).args(["run", "g"]).current_dir(&project.0).output().unwrap();
    let ran = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    let asks = std::fs::read_to_string(project.0.join(".lf/kit-models-calls.jsonl")).unwrap().lines().filter(|line| !line.trim().is_empty()).count();
    let written = deals.written.lock().unwrap().iter().map(|fields| serde_json::from_str(fields).unwrap()).collect();
    (checked, asks, ran, written)
}

/// The fourth round's I1 through the tool: the check types the extracted
/// `Value` as the deal's `money`, and the run holds the model's reply to it.
/// A text is asked again, then fails the run, and nothing is written; a
/// money is written as answered.
#[test]
fn an_extracted_record_field_the_model_answers_as_text_is_never_written() {
    let (checked, asks, ran, written) = extracted(Value::String("5 EUR".into()));
    assert_eq!(checked, Vec::<(String, String)>::new());
    assert_eq!(written, Vec::<Value>::new(), "{ran}");
    assert_eq!(asks, 2, "asked once, then once again: {ran}");
    assert!(ran.contains("does not describe, twice"), "{ran}");

    let money = serde_json::json!({ "amount": 7, "currency": "USD" });
    let (_, asks, ran, written) = extracted(money.clone());
    assert_eq!(written, [serde_json::json!({ "Name": "extracted", "Value": money })], "{ran}");
    assert_eq!(asks, 1, "{ran}");
}

/// Each program of this piece the check accepts, run: the check is clean,
/// every run it starts completes, and each writes the deal its row names
/// with `Flag` true, so each read through the record field read 5 EUR. The
/// last three are the handbook's three reads of a held record (a change
/// row's `Current` and `Previous` there), on a deal's `Value`.
const CHECKED_AND_RUN: [(&str, &str); 8] = [
    ("fire", "node N {\n  Value: <c-[:Deal]->.Value>\n}\n\nfunction f(n: <N>) {\n  write c-[:Deal]-> { Name: \"fire\", Flag: n.Value.amount == 5 }\n}\n\nfunction g(run: <manual-[:Invocations]->>) {\n  c-[d:Deal]-> {\n    fire f(d)\n  }\n}"),
    ("graph", "node N {\n  V: <c-[:Deal]->.Value>\n}\n\nfunction g(run: <manual-[:Invocations]->>) {\n  c-[d:Deal]-> {\n    x = graph<N> { V: d.Value }\n    n: <number> = x.V.amount\n    write c-[:Deal]-> { Name: \"graph\", Flag: n == 5 }\n  }\n}"),
    ("alias", "type V = <c-[:Deal]->.Value>\nnode N {\n  v: <V>\n}\n\nfunction g(run: <manual-[:Invocations]->>) {\n  c-[d:Deal]-> {\n    x = graph<N> { v: d.Value }\n    n: <number> = x.v.amount\n    write c-[:Deal]-> { Name: \"alias\", Flag: n == 5 }\n  }\n}"),
    ("built", "function g(run: <manual-[:Invocations]->>) {\n  c-[d:Deal]-> {\n    b = node { V: d.Value }\n    n: <number> = b.V.amount\n    write c-[:Deal]-> { Name: \"built\", Flag: n == 5 }\n  }\n}"),
    ("written back", "function g(run: <manual-[:Invocations]->>) {\n  c-[d:Deal]-> {\n    v: <c-[:Deal]->.Value> = d.Value\n    write c-[:Deal]-> { Name: \"written back\", Flag: v.currency == \"EUR\", Value: v }\n  }\n}"),
    ("bound", "function g(run: <manual-[:Invocations]->>) {\n  c-[d:Deal]-> {\n    held = d.Value\n    if (held?.amount != null) {\n      write c-[:Deal]-> { Name: \"bound\", Flag: held.amount > 3 }\n    }\n  }\n}"),
    ("tested", "function g(run: <manual-[:Invocations]->>) {\n  c-[d:Deal]-> {\n    five = exists(d.Value) && d.Value.amount == 5\n    write c-[:Deal]-> { Name: \"tested\", Flag: five }\n  }\n}"),
    ("called", "function shout(s: <text>) {\n  return Text.upper(s)\n}\n\nfunction g(run: <manual-[:Invocations]->>) {\n  c-[d:Deal]-> {\n    loud = exists(d.Value) && shout(d.Value.currency) == \"EUR\"\n    write c-[:Deal]-> { Name: \"called\", Flag: loud }\n  }\n}"),
];

#[test]
fn every_program_the_check_accepts_runs_with_no_refusal() {
    let mut differ: Vec<String> = Vec::new();
    for (name, functions) in CHECKED_AND_RUN {
        let deals = Deals::default();
        let project = Project::new(serve(deals.clone()));
        let (checked, runs) = project.checked_and_ran(functions);
        let ended: Vec<&str> = runs.iter().flat_map(|run| run["runs"].as_array().into_iter().flatten().chain(std::iter::once(&run["run"]))).filter_map(|run| run["status"].as_str()).collect();
        let written: Vec<Value> = deals.written.lock().unwrap().iter().map(|fields| serde_json::from_str(fields).unwrap()).collect();
        let flagged = written.iter().any(|fields| fields["Name"] == name && fields["Flag"] == true);
        if !checked.is_empty() || ended.is_empty() || ended.iter().any(|status| *status != "completed") || !flagged {
            differ.push(format!("{name}: checked {checked:?}, runs {ended:?}, wrote {written:?}\n{runs:#?}"));
        }
    }
    // A write of the hidden variant, and a read off the handle it gives back.
    let deals = Deals { discriminated: true, ..Deals::default() };
    let project = Project::new(serve(deals.clone()));
    let variant = "function g(run: <manual-[:Invocations]->>) {\n  r = write c-[:Deal]-> { Name: \"variant\", Kind: \"money\" }\n  x = r.Name\n}";
    let (checked, runs) = project.checked_and_ran(variant);
    let ended: Vec<&str> = runs.iter().flat_map(|run| run["runs"].as_array().into_iter().flatten().chain(std::iter::once(&run["run"]))).filter_map(|run| run["status"].as_str()).collect();
    let written = deals.written.lock().unwrap().clone();
    if !checked.is_empty() || ended.is_empty() || ended.iter().any(|status| *status != "completed") || written.len() != 1 {
        differ.push(format!("variant: checked {checked:?}, runs {ended:?}, wrote {written:?}\n{runs:#?}"));
    }
    assert!(differ.is_empty(), "{}", differ.join("\n\n"));
}
