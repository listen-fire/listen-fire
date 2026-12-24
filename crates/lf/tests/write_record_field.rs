//! A field that holds a record, over the wire: a crate module declares a
//! deal whose `Value` holds a `money` (`amount`, `currency`), and
//! `listen-fire check` holds a value written to it to that type, as it holds
//! a boolean field to a boolean.

use std::path::PathBuf;
use std::process::Command;

use module_kit::*;
use serde_json::Value;

/// `money_readable`, a module that lists `money` as a type a program reads;
/// otherwise one that marks it not readable, a type only ever held in a
/// deal's `Value`.
#[derive(Clone, Default)]
struct Deals {
    money_readable: bool,
}

impl Deals {
    /// The tool does not yet keep a type's key apart from its name, so the
    /// hidden `money` is filed under its name.
    fn money_id(&self) -> &'static str {
        if self.money_readable { "tblMoney" } else { "money" }
    }
}

impl Adapter for Deals {
    fn manifest(&self) -> AdapterManifest {
        AdapterManifest::new("deals").triggers(["webhook"])
    }

    async fn list_entry_points(&self, _: &Ctx) -> Answer<Vec<EntryPoint>> {
        let money = EntryPoint { type_id: self.money_id().into(), display_name: "money".into(), writable: false, readable: self.money_readable, description: None, rest: Obj::new() };
        Ok(vec![EntryPoint { type_id: "Deal".into(), display_name: "Deal".into(), writable: true, readable: true, description: None, rest: Obj::new() }, money])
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
        Ok(match request.type_id.as_str() {
            "Deal" => {
                let mut value = Field::new("Value", "record", true, false);
                value.rest = obj! { "record" => Js::from(obj! { "typeId" => Js::str(money_id) }) };
                Some(descriptor("Deal", "Deal", vec![Field::new("Name", "string", true, true), Field::new("Flag", "boolean", true, false), value]))
            }
            id if id == money_id => Some(descriptor(money_id, "money", vec![Field::new("amount", "number", false, true), Field::new("currency", "string", false, true)])),
            _ => None,
        })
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
        let movement = format!("import {{ deals }} from adapters\nd = connect deals\n\nfunction m() {{\n  {line}\n}}\n");
        std::fs::write(self.0.join("movements/m.mvt"), movement).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_listen-fire")).args(["check", "--json"]).current_dir(&self.0).output().unwrap();
        let out = String::from_utf8_lossy(&out.stdout);
        let checked: Value = serde_json::from_str(&out).unwrap_or_else(|e| panic!("not JSON ({e}): {out}"));
        let diagnostics = checked["diagnostics"].as_array().unwrap_or_else(|| panic!("no diagnostics: {checked}"));
        diagnostics.iter().filter(|d| d["severity"] == "error").map(|d| d["code"].as_str().unwrap_or_default().to_string()).collect()
    }

    /// The catalog the check read, for a failure's message.
    fn catalog(&self) -> String {
        let out = Command::new(env!("CARGO_BIN_EXE_listen-fire")).args(["catalog", "--json"]).current_dir(&self.0).output().unwrap();
        let catalog: Value = serde_json::from_slice(&out.stdout).unwrap_or_default();
        catalog["adapters"]["deals"].to_string()
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

#[test]
fn check_holds_a_value_written_to_a_record_field_to_the_record_s_type() {
    let project = Project::new(serve(Deals { money_readable: true }));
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
    let project = Project::new(serve(Deals { money_readable: false }));
    let catalog: Value = serde_json::from_str(&project.catalog()).unwrap();
    assert!(catalog["schemas"][""]["collections"].get("money").is_none(), "{catalog}");
    assert_eq!(project.errors("x = d-[:money]->"), ["MOV_TRAVERSE_UNKNOWN_EDGE"]);
    let none: Vec<String> = Vec::new();
    assert_eq!(project.refused("Value: { amount: 7, currency: \"USD\" }"), none, "{catalog}");
    for refused in ["Value: 7", "Value: { amount: \"oops\", currency: \"USD\" }", "Value: { amount: 7 }"] {
        assert_eq!(project.refused(refused), ["MOV_WRITE_FIELD_TYPE"], "{refused}: {catalog}");
    }
}
