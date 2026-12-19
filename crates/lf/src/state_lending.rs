//! What one call to a module may do with its module state: decided by the
//! call's method, where it is made and the credential it carries, at the one
//! place a call is sent (`credential_calls::post`).

use std::sync::Arc;

use module_component::{Lending, StateAccess, StateAt, StatePlace, StateStore};

use crate::credential_calls::CallOrigin;

/// The protocol's methods, as the lending table names them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    ResolveEntity,
    GetFieldValue,
    GetRelated,
    IterateRelated,
    IterateRelatedPage,
    ReadRecord,
    CreateRecord,
    UpdateRecord,
    DeleteRecord,
    LinkRecords,
    UnlinkRecords,
    InvokeFieldFunction,
    InvokePlugin,
    ResolveFileRef,
    ListEntryPoints,
    Describe,
    EdgesFrom,
    ListEventTypes,
    DescribeOpaqueId,
    TranslateFilter,
    GetDedupRules,
    CheckInbound,
    PreprocessInbound,
    AwaitKeys,
    RefreshCredential,
    Manifest,
    EnsureEventSubscription,
    RemoveEventSubscription,
    RefreshEventSubscription,
    Poll,
}

impl Method {
    /// The method a call names on the wire; none for a text the table does not know.
    pub fn of(wire: &str) -> Option<Method> {
        Some(match wire {
            "resolveEntity" => Method::ResolveEntity,
            "getFieldValue" => Method::GetFieldValue,
            "getRelated" => Method::GetRelated,
            "iterateRelated" => Method::IterateRelated,
            "iterateRelatedPage" => Method::IterateRelatedPage,
            "readRecord" => Method::ReadRecord,
            "createRecord" => Method::CreateRecord,
            "updateRecord" => Method::UpdateRecord,
            "deleteRecord" => Method::DeleteRecord,
            "linkRecords" => Method::LinkRecords,
            "unlinkRecords" => Method::UnlinkRecords,
            "invokeFieldFunction" => Method::InvokeFieldFunction,
            "invokePlugin" => Method::InvokePlugin,
            "resolveFileRef" => Method::ResolveFileRef,
            "listEntryPoints" => Method::ListEntryPoints,
            "describe" => Method::Describe,
            "edgesFrom" => Method::EdgesFrom,
            "listEventTypes" => Method::ListEventTypes,
            "describeOpaqueId" => Method::DescribeOpaqueId,
            "translateFilter" => Method::TranslateFilter,
            "getDedupRules" => Method::GetDedupRules,
            "checkInbound" => Method::CheckInbound,
            "preprocessInbound" => Method::PreprocessInbound,
            "awaitKeys" => Method::AwaitKeys,
            "refreshCredential" => Method::RefreshCredential,
            "manifest" => Method::Manifest,
            "ensureEventSubscription" => Method::EnsureEventSubscription,
            "removeEventSubscription" => Method::RemoveEventSubscription,
            "refreshEventSubscription" => Method::RefreshEventSubscription,
            "poll" => Method::Poll,
            _ => return None,
        })
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum StateUse {
    Nothing,
    Read,
    ReadWrite,
}

/// The lending table. No arm covers methods it does not name, so a method
/// added to `Method` gets no state until it is placed here.
pub fn state_use(method: Option<Method>) -> StateUse {
    let Some(method) = method else { return StateUse::Nothing };
    match method {
        Method::ResolveEntity
        | Method::GetFieldValue
        | Method::GetRelated
        | Method::IterateRelated
        | Method::IterateRelatedPage
        | Method::ReadRecord
        | Method::CreateRecord
        | Method::UpdateRecord
        | Method::DeleteRecord
        | Method::LinkRecords
        | Method::UnlinkRecords
        | Method::InvokeFieldFunction
        | Method::InvokePlugin
        | Method::ResolveFileRef => StateUse::ReadWrite,
        Method::ListEntryPoints
        | Method::Describe
        | Method::EdgesFrom
        | Method::ListEventTypes
        | Method::DescribeOpaqueId
        | Method::TranslateFilter
        | Method::GetDedupRules => StateUse::Read,
        Method::CheckInbound
        | Method::PreprocessInbound
        | Method::AwaitKeys
        | Method::RefreshCredential
        | Method::Manifest
        | Method::EnsureEventSubscription
        | Method::RemoveEventSubscription
        | Method::RefreshEventSubscription
        | Method::Poll => StateUse::Nothing,
    }
}

/// The credential a call carries, as that call reads it.
pub struct CarriedCredential<'a> {
    pub name: &'a str,
    /// Read from the very fields the call's secret is taken from: the stored
    /// entry can change while a process runs, and a new sign-in writes a new
    /// id, so an id read anywhere else could name another sign-in's state.
    pub state_id: Option<&'a str>,
}

pub struct LendingFor<'a> {
    /// The method as the call names it on the wire.
    pub method: &'a str,
    pub credential: Option<CarriedCredential<'a>>,
    /// The module's package (`@lf/google-drive`), which names its state.
    pub module: &'a str,
    pub origin: CallOrigin<'a>,
}

/// What the call's handle binds: the credential's state for the module,
/// read only or read and write as the table says, from the store the
/// session or command that sends the call opened, carried on its origin. Only a call inside a run is
/// lent read and write; a call made while an arrival is judged is lent nothing.
pub fn lending(lending_for: LendingFor<'_>) -> Lending {
    let kept = match lending_for.origin {
        CallOrigin::Run(in_run) => in_run.state.store(),
        CallOrigin::Command(state) => state.store(),
        CallOrigin::Arrival => None,
    };
    let installed = kept.map(|store| Installed { reads_only: store.reads_only(), store: store.clone() });
    lending_from(lending_for, installed)
}

/// The store the call's origin carries, and whether the command that opened it
/// only looks: `check` lends reading only, whatever the method's row says.
struct Installed {
    store: Arc<dyn StateStore>,
    reads_only: bool,
}

fn lending_from(lending_for: LendingFor<'_>, installed: Option<Installed>) -> Lending {
    let LendingFor { method, credential, module, origin } = lending_for;
    let run_id = match origin {
        CallOrigin::Run(in_run) => Some(in_run.id),
        CallOrigin::Arrival | CallOrigin::Command(_) => None,
    };
    let run = run_id.map(str::to_string);
    let refused = |why: String| Lending { state: StateAccess::Refused(why), run: run.clone() };
    let writes = match state_use(Method::of(method)) {
        StateUse::Nothing => return refused(format!("module state is not lent to a \"{method}\" call")),
        StateUse::Read => false,
        StateUse::ReadWrite => true,
    };
    let writes = match origin {
        CallOrigin::Arrival => return refused("module state is not lent while an arrival is judged".to_string()),
        CallOrigin::Run(_) => writes,
        CallOrigin::Command(_) => false,
    };
    let Some(credential) = credential else {
        return refused("this call carries no credential, so it has no module state".to_string());
    };
    let Some(state_id) = credential.state_id else {
        let name = credential.name;
        return refused(format!(
            "credential \"{name}\" has no state id, so it keeps no module state: listen-fire credential update {name} gives it one (a credential from the environment sets LF_SECRET__{}__LF_STATE_ID)",
            name.to_uppercase()
        ));
    };
    let Some(Installed { store, reads_only }) = installed else {
        return refused("this command keeps no module state".to_string());
    };
    let place = StatePlace { store, at: StateAt { state_id: state_id.to_string(), module: module.to_string() } };
    let state = match writes && !reads_only {
        true => StateAccess::ReadWrite(place),
        false => StateAccess::Read { place, writes_refused: format!("module state is read only in a \"{method}\" call") },
    };
    Lending { state, run }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use module_component::{Lending, StateAccess, StateAt, StateError, StatePage, StateStore, Swap};

    use super::{CarriedCredential, Installed, LendingFor, Method, StateUse, lending, lending_from, state_use};
    use crate::credential_calls::{CallOrigin, StateOf};

    struct NoStore;

    impl StateStore for NoStore {
        fn get(&self, _: &StateAt, _: &str) -> Result<Option<String>, StateError> {
            Ok(None)
        }
        fn set(&self, _: &StateAt, _: &str, _: &str) -> Result<(), StateError> {
            Ok(())
        }
        fn delete(&self, _: &StateAt, _: &str) -> Result<(), StateError> {
            Ok(())
        }
        fn entries(&self, _: &StateAt, _: &str, _: Option<&str>) -> Result<StatePage, StateError> {
            Ok(StatePage { entries: Vec::new(), next: None })
        }
        fn compare_and_set(&self, _: &StateAt, _: Swap<'_>) -> Result<bool, StateError> {
            Ok(false)
        }
    }

    fn credential(state_id: Option<&str>) -> CarriedCredential<'_> {
        CarriedCredential { name: "drive_work", state_id }
    }

    fn lent(method: &str, credential: Option<CarriedCredential<'_>>) -> Lending {
        lent_from(method, credential, CallOrigin::run_for_test("run-1"))
    }

    fn lent_from(method: &str, credential: Option<CarriedCredential<'_>>, origin: CallOrigin<'_>) -> Lending {
        lending_from(LendingFor { method, credential, module: "@lf/google-drive", origin }, Some(Installed { store: Arc::new(NoStore), reads_only: false }))
    }

    fn refusal(lending: &Lending) -> &str {
        match &lending.state {
            StateAccess::Refused(why) => why,
            StateAccess::Read { .. } => panic!("lent read only"),
            StateAccess::ReadWrite(_) => panic!("lent read and write"),
        }
    }

    #[test]
    fn each_method_is_lent_what_the_table_says() {
        for method in [
            "resolveEntity",
            "getFieldValue",
            "getRelated",
            "iterateRelated",
            "iterateRelatedPage",
            "readRecord",
            "createRecord",
            "updateRecord",
            "deleteRecord",
            "linkRecords",
            "unlinkRecords",
            "invokeFieldFunction",
            "invokePlugin",
            "resolveFileRef",
        ] {
            assert_eq!(state_use(Method::of(method)), StateUse::ReadWrite, "{method}");
        }
        for method in ["listEntryPoints", "describe", "edgesFrom", "listEventTypes", "describeOpaqueId", "translateFilter", "getDedupRules"] {
            assert_eq!(state_use(Method::of(method)), StateUse::Read, "{method}");
        }
        for method in [
            "checkInbound",
            "preprocessInbound",
            "awaitKeys",
            "refreshCredential",
            "manifest",
            "ensureEventSubscription",
            "removeEventSubscription",
            "refreshEventSubscription",
            "poll",
        ] {
            assert!(Method::of(method).is_some(), "{method}");
            assert_eq!(state_use(Method::of(method)), StateUse::Nothing, "{method}");
        }
        assert_eq!(state_use(Method::of("fooBar")), StateUse::Nothing);
    }

    #[test]
    fn every_method_a_call_names_is_in_the_table() {
        let named = crate::remote::ADAPTER_METHODS.iter().chain(crate::remote::OPTIONAL_REMOTE_METHODS).chain(&[
            "manifest",
            "refreshCredential",
            "checkInbound",
            "invokePlugin",
            "poll",
            "refreshEventSubscription",
            "iterateRelated",
        ]);
        for method in named {
            assert!(Method::of(method).is_some(), "{method} is not in the lending table");
        }
        assert_eq!(Method::of("fooBar"), None);
        assert_eq!(state_use(None), StateUse::Nothing);
    }

    #[test]
    fn a_method_lent_nothing_is_refused_whatever_the_credential() {
        let with_id = credential(Some("3f1c2b8e-0000-4000-8000-000000000001"));
        assert_eq!(refusal(&lent("checkInbound", Some(with_id))), "module state is not lent to a \"checkInbound\" call");
    }

    #[test]
    fn a_call_without_a_credential_has_no_state() {
        assert_eq!(refusal(&lent("getRelated", None)), "this call carries no credential, so it has no module state");
    }

    #[test]
    fn a_credential_without_a_state_id_is_named_with_its_remedy() {
        let without = credential(None);
        assert_eq!(
            refusal(&lent("getRelated", Some(without))),
            "credential \"drive_work\" has no state id, so it keeps no module state: listen-fire credential update drive_work gives it one (a credential from the environment sets LF_SECRET__DRIVE_WORK__LF_STATE_ID)"
        );
    }

    #[test]
    fn a_command_without_a_store_keeps_no_state() {
        let with_id = credential(Some("3f1c2b8e-0000-4000-8000-000000000001"));
        let lent = lending_from(LendingFor { method: "getRelated", credential: Some(with_id), module: "@lf/google-drive", origin: CallOrigin::Command(StateOf::none()) }, None);
        assert_eq!(refusal(&lent), "this command keeps no module state");
    }

    #[test]
    fn a_reading_method_is_lent_read_only() {
        let with_id = credential(Some("3f1c2b8e-0000-4000-8000-000000000001"));
        let lent = lent("describe", Some(with_id));
        let StateAccess::Read { place, writes_refused } = &lent.state else { panic!("not lent read only") };
        assert_eq!(writes_refused, "module state is read only in a \"describe\" call");
        assert_eq!(place.at, StateAt { state_id: "3f1c2b8e-0000-4000-8000-000000000001".into(), module: "@lf/google-drive".into() });
    }

    #[test]
    fn a_store_that_only_reads_lends_a_writing_method_reading_only() {
        let with_id = credential(Some("3f1c2b8e-0000-4000-8000-000000000001"));
        let reading = Some(Installed { store: Arc::new(NoStore), reads_only: true });
        let lent = lending_from(LendingFor { method: "createRecord", credential: Some(with_id), module: "@lf/google-drive", origin: CallOrigin::run_for_test("run-1") }, reading);
        let StateAccess::Read { place, writes_refused } = &lent.state else { panic!("not lent read only") };
        assert_eq!(writes_refused, "module state is read only in a \"createRecord\" call");
        assert_eq!(place.at.state_id, "3f1c2b8e-0000-4000-8000-000000000001");
    }

    #[test]
    fn a_writing_method_is_lent_its_credentials_state_for_the_package() {
        let with_id = credential(Some("3f1c2b8e-0000-4000-8000-000000000001"));
        let lent = lent("createRecord", Some(with_id));
        let StateAccess::ReadWrite(place) = &lent.state else { panic!("not lent read and write") };
        assert_eq!(place.at, StateAt { state_id: "3f1c2b8e-0000-4000-8000-000000000001".into(), module: "@lf/google-drive".into() });
        assert_eq!(lent.run.as_deref(), Some("run-1"));
    }

    #[test]
    fn the_lending_names_the_run_whatever_the_slot_holds() {
        // This asks a method that is lent nothing, with a store carried or not.
        let with_id = credential(Some("3f1c2b8e-0000-4000-8000-000000000001"));
        let lent = lending(LendingFor { method: "poll", credential: Some(with_id), module: "@lf/google-drive", origin: CallOrigin::run_for_test("run-2") });
        assert_eq!(refusal(&lent), "module state is not lent to a \"poll\" call");
        assert_eq!(lent.run.as_deref(), Some("run-2"));
    }

    #[test]
    fn a_plugin_judged_for_an_arrival_is_lent_nothing() {
        let with_id = credential(Some("3f1c2b8e-0000-4000-8000-000000000001"));
        let lent = lent_from("invokePlugin", Some(with_id), CallOrigin::Arrival);
        assert_eq!(refusal(&lent), "module state is not lent while an arrival is judged");
        assert_eq!(lent.run, None);
    }

    #[test]
    fn a_plugin_inside_a_run_is_lent_read_and_write_under_the_run() {
        let with_id = credential(Some("3f1c2b8e-0000-4000-8000-000000000001"));
        let lent = lent_from("invokePlugin", Some(with_id), CallOrigin::run_for_test("run-7"));
        let StateAccess::ReadWrite(place) = &lent.state else { panic!("not lent read and write") };
        assert_eq!(place.at.state_id, "3f1c2b8e-0000-4000-8000-000000000001");
        assert_eq!(lent.run.as_deref(), Some("run-7"));
    }

    #[test]
    fn a_writing_method_outside_a_run_is_lent_read_only() {
        let with_id = credential(Some("3f1c2b8e-0000-4000-8000-000000000001"));
        let lent = lent_from("createRecord", Some(with_id), CallOrigin::Command(StateOf::none()));
        let StateAccess::Read { writes_refused, .. } = &lent.state else { panic!("not lent read only") };
        assert_eq!(writes_refused, "module state is read only in a \"createRecord\" call");
        assert_eq!(lent.run, None);
    }

    #[test]
    fn a_listen_resolved_again_because_a_delivery_arrived_is_lent_nothing() {
        let origin = crate::runs::Session::RESOLVED_BY_A_DELIVERY;
        for method in ["getRelated", "describe"] {
            let with_id = credential(Some("3f1c2b8e-0000-4000-8000-000000000001"));
            let lent = lent_from(method, Some(with_id), origin);
            assert_eq!(refusal(&lent), "module state is not lent while an arrival is judged", "{method}");
            assert_eq!(lent.run, None, "{method}");
        }
    }

    /// The cases the Node module kit reads too: what the two hosts say alike is
    /// said by one file, so neither can drift from it unseen.
    #[test]
    fn the_kits_lending_cases_lend_the_same_here() {
        let cases: serde_json::Value = serde_json::from_str(include_str!("../../../packages/module-kit/__test__/fixtures/state_lending_cases.json")).expect("the case file is JSON");
        let cases = cases.as_array().expect("the case file is a list");
        assert!(cases.len() > 30);
        for case in cases {
            let text = |field: &str| case[field].as_str().unwrap_or_else(|| panic!("{case} names no {field}"));
            let method = text("method");
            let origin = match text("origin") {
                "run" => CallOrigin::run_for_test("run-1"),
                "arrival" => CallOrigin::Arrival,
                "command" => CallOrigin::Command(StateOf::none()),
                other => panic!("origin {other}"),
            };
            let credential = match text("credential") {
                "with-id" => Some(CarriedCredential { name: "k1", state_id: Some("s1") }),
                "none" => None,
                other => panic!("credential {other}"),
            };
            let lent = lent_from(method, credential, origin);
            match text("lent") {
                "readWrite" => assert!(matches!(lent.state, StateAccess::ReadWrite(_)), "{case}"),
                "read" => {
                    let StateAccess::Read { writes_refused, .. } = &lent.state else { panic!("{case}: not lent read only") };
                    assert_eq!(writes_refused, text("why"), "{case}");
                }
                "nothing" => assert_eq!(refusal(&lent), text("why"), "{case}"),
                other => panic!("lent {other}"),
            }
        }
    }
}
