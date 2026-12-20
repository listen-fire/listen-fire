//! The system unit (Henry 2026-12-20): the host's own events, `listen to
//! system-[e:Events WHERE e.Kind == "Run Failed"]-> fire report`, in every
//! file's scope with no import, as `cron` and `manual` are (crate::units).
//! Each host builds it natively and it is never published.
//!
//! What it declares is written once, in data/system_unit.json, which the Node
//! host is held to as well: its manifest text, its one entry point `Events`,
//! the `Event` record type with its fields, and the kinds an event is of.
//! listen-fire serves those parts as written.

use std::sync::LazyLock;

use serde::Deserialize;

use crate::json::{Js, Obj};
use crate::wire::js_of_json;

pub const SYSTEM: &str = "system";

/// The unit's one edge.
pub const EVENTS: &str = "Events";

/// The type what lands on `Events` is.
pub const EVENT: &str = "Event";

const DESCRIPTION: &str = include_str!("../data/system_unit.json");

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Description {
    manifest: Manifest,
    entry_point: serde_json::Value,
    event_type: serde_json::Value,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Manifest {
    description: String,
    listen_settings_become: serde_json::Value,
}

/// Read once; the file is compiled in, so `the_unit_answers_the_description_file`
/// fails on a file this cannot read before any build ships it.
static READ: LazyLock<Description> = LazyLock::new(|| serde_json::from_str(DESCRIPTION).expect("data/system_unit.json is the system unit's description"));

/// The manifest's `description`: what the unit is, for the catalog.
pub fn description() -> String {
    READ.manifest.description.clone()
}

/// How a 0.12 settings listen on the unit is written as a traversal.
pub fn listen_vocabulary() -> Obj {
    let mut vocabulary = Obj::new();
    vocabulary.insert("listenSettingsBecome".into(), js_of_json(&READ.manifest.listen_settings_become));
    vocabulary
}

/// `listEntryPoints`: `Events`, polled.
pub fn entry_points() -> Vec<Js> {
    vec![js_of_json(&READ.entry_point)]
}

/// Every type the unit describes: `Event`.
pub fn descriptors() -> Vec<Js> {
    vec![js_of_json(&READ.event_type)]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file() -> serde_json::Value {
        serde_json::from_str(DESCRIPTION).unwrap()
    }

    fn json_of(js: &Js) -> serde_json::Value {
        serde_json::from_str(&js.to_json()).unwrap()
    }

    #[test]
    fn the_unit_answers_the_description_file() {
        let file = file();
        assert_eq!(entry_points().iter().map(json_of).collect::<Vec<_>>(), [file["entryPoint"].clone()]);
        assert_eq!(descriptors().iter().map(json_of).collect::<Vec<_>>(), [file["eventType"].clone()]);
        assert_eq!(description(), file["manifest"]["description"].as_str().unwrap());
        assert_eq!(json_of(&Js::Obj(listen_vocabulary())), serde_json::json!({ "listenSettingsBecome": file["manifest"]["listenSettingsBecome"] }));
        crate::externals::settings_become(&listen_vocabulary()["listenSettingsBecome"]).expect("the listen vocabulary is one listen-fire reads");

        let entry = &entry_points()[0];
        assert_eq!((entry.get("collectionName").and_then(Js::as_str), entry.get("typeId").and_then(Js::as_str)), (Some(EVENTS), Some(EVENT)));
        assert!(Js::is_true(entry.get("listenable")) && Js::is_false(entry.get("readable")) && Js::is_false(entry.get("writable")));

        // The 16 fields, each with its kind, read only and always there.
        let event = &descriptors()[0];
        let fields: Vec<(&str, &str)> = event.get("fields").and_then(Js::as_array).unwrap().iter().map(|f| (f.get("fieldId").and_then(Js::as_str).unwrap(), f.get("kind").and_then(Js::as_str).unwrap())).collect();
        let string = |name| (name, "string");
        assert_eq!(
            fields,
            [
                string("Event Id"),
                ("Kind", "enum"),
                string("Automation"),
                string("Automation Id"),
                string("Run Id"),
                string("Version"),
                string("Reason"),
                string("Url"),
                ("At", "date"),
                string("Adapter"),
                string("Edge"),
                string("Record Id"),
                string("Listen"),
                string("Delivery Id"),
                string("Arrival Id"),
                ("Attempt", "number"),
            ]
        );
        for field in event.get("fields").and_then(Js::as_array).unwrap() {
            assert!(Js::is_true(field.get("required")) && Js::is_false(field.get("writable")), "{}", field.to_json());
        }

        // The 7 kinds, in the file's order, are what `Kind` may be.
        let kinds: Vec<&str> = file["kinds"].as_array().unwrap().iter().map(|k| k["name"].as_str().unwrap()).collect();
        assert_eq!(kinds, ["Run Failed", "Run Paused", "Validation Issue", "Deprecated Version", "Release Applied", "Wait Lost Its Record", "Arrival Not Judged"]);
        let kind = event.get("fields").and_then(Js::as_array).unwrap().iter().find(|f| f.get("fieldId").and_then(Js::as_str) == Some("Kind")).unwrap();
        assert_eq!(kind.get("enumValues").and_then(Js::as_array).unwrap().iter().filter_map(Js::as_str).collect::<Vec<_>>(), kinds);
    }
}
