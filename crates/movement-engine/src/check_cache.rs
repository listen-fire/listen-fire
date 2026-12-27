//! The check's answer as a cache (docs/contracts/host-families.md, "The
//! check cache"). A host that keeps the answer of its own earlier check of a
//! text hands it in (`SegmentInput::check_cache`); the engine computes the
//! key from what the stretch was given, and on a match joins the kept answer
//! and checks nothing. On a miss it checks as it would with nothing handed,
//! and hands the fresh answer back for the host to keep. The text is the
//! truth: a cache lost or stale costs a check, never a different run.

use std::cell::RefCell;
use std::collections::BTreeMap;

use movement_parser::catalog::types::CatalogSnapshot;
use serde::Deserialize;
use serde_json::{Value as Json, json};
use sha2::{Digest, Sha256};

/// This engine's build (build.rs): a hash of the code that makes a check's
/// answer. Two builds of one source, for speed and for size, share it.
pub const ENGINE_BUILD: &str = env!("LF_ENGINE_BUILD");

/// What a host that keeps checks sends (`checkCache`). Present, even empty,
/// it asks the engine to hand back the answer of any check it makes.
#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CheckCache {
    /// The answer the host kept from an earlier stretch of this text.
    #[serde(default)]
    pub kept: Option<KeptCheck>,
}

/// One kept answer, as the engine handed it back (`freshCheck`).
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct KeptCheck {
    pub key: String,
    /// The zones the check asked the host's zone database about: their
    /// answers now are part of the key.
    #[serde(default)]
    pub zones: Vec<String>,
    pub answer: Json,
}

/// How a stretch came by its check's answer (`check` on its `done`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckMade {
    /// The kept answer's key matched: no check.
    Cached,
    /// The whole text checked: its answer is handed back.
    Whole,
    /// A resume's check of only the code the run can still reach: its
    /// answer depends on the parked state, so it is not handed back.
    StillAhead,
    /// The host answered `check.program` (`nativeCheck` off).
    Host,
}

impl CheckMade {
    pub fn as_str(self) -> &'static str {
        match self {
            CheckMade::Cached => "cached",
            CheckMade::Whole => "whole",
            CheckMade::StillAhead => "stillAhead",
            CheckMade::Host => "host",
        }
    }
}

/// What a stretch reports of its check when its host keeps checks.
pub struct CheckReport {
    pub made: CheckMade,
    /// With `made` Whole: the entry to keep.
    pub fresh: Option<Json>,
}

impl CheckReport {
    /// Set on a stretch's `done`, after its size is measured: a kept check
    /// never makes a run's result too large.
    pub fn report_on(self, done: &mut Json) {
        done["check"] = json!(self.made.as_str());
        if let Some(fresh) = self.fresh {
            done["freshCheck"] = fresh;
        }
    }
}

/// The parts of the key a stretch's input fixes, before any zone is asked.
pub struct KeyBase {
    digest: Sha256,
}

impl KeyBase {
    /// `catalog` is the raw catalog the stretch was handed; `checked` is the
    /// catalog the check reads, after a resume's pinned libraries and the
    /// snapshot's own models have replaced the catalog's.
    pub fn new(build: &str, source: &str, pin: &str, catalog: &str, checked: &CatalogSnapshot) -> KeyBase {
        let mut base = KeyBase { digest: Sha256::new() };
        base.part(b"listen-fire check cache 1");
        base.part(build.as_bytes());
        base.part(source.as_bytes());
        base.part(pin.as_bytes());
        base.part(canonical_catalog(catalog, checked).as_bytes());
        base
    }

    fn part(&mut self, bytes: &[u8]) {
        self.digest.update((bytes.len() as u64).to_le_bytes());
        self.digest.update(bytes);
    }

    /// The key, with each zone the check asked and its answer.
    pub fn key(&self, zones: &BTreeMap<String, bool>) -> String {
        let mut base = KeyBase { digest: self.digest.clone() };
        for (zone, known) in zones {
            base.part(zone.as_bytes());
            base.part(if *known { b"1" } else { b"0" });
        }
        base.digest.finalize().iter().map(|byte| format!("{byte:02x}")).collect()
    }

    /// Whether `kept` was made under this key: its zones asked again now.
    pub fn matches(&self, kept: &KeptCheck, zones: &dyn movement_checker::host::ZoneLookup) -> bool {
        let answers: BTreeMap<String, bool> = kept.zones.iter().map(|zone| (zone.clone(), zones.is_zone(zone))).collect();
        self.key(&answers) == kept.key
    }

    /// The entry a host keeps for a whole check whose answer is `answer`.
    pub fn entry(&self, zones: &BTreeMap<String, bool>, answer: &Json) -> Json {
        json!({ "key": self.key(zones), "zones": zones.keys().collect::<Vec<_>>(), "answer": answer })
    }
}

/// The catalog as the check reads it, written one way whatever stretch
/// reads it: the stretch's catalog with its `files` and `models` those the
/// check read, so a wake whose pinned libraries are the texts the run
/// started with keys as its start did.
fn canonical_catalog(raw: &str, checked: &CatalogSnapshot) -> String {
    let Ok(mut value) = serde_json::from_str::<Json>(raw) else { return raw.to_string() };
    if let Some(object) = value.as_object_mut() {
        let files: BTreeMap<&str, &str> = checked.files.iter().flat_map(|files| files.0.iter()).map(|(path, file)| (path.as_str(), file.source.as_str())).collect();
        if files.is_empty() {
            object.remove("files");
        } else {
            let files: serde_json::Map<String, Json> = files.into_iter().map(|(path, source)| (path.to_string(), json!({ "source": source }))).collect();
            object.insert("files".into(), Json::Object(files));
        }
        match &checked.models {
            None => object.remove("models"),
            Some(models) => object.insert("models".into(), json!(models)),
        };
    }
    value.to_string()
}

/// The host's zone database, noting each zone the check asks about.
pub struct NotedZones<'a> {
    inner: &'a dyn movement_checker::host::ZoneLookup,
    asked: RefCell<BTreeMap<String, bool>>,
}

impl<'a> NotedZones<'a> {
    pub fn new(inner: &'a dyn movement_checker::host::ZoneLookup) -> NotedZones<'a> {
        NotedZones { inner, asked: RefCell::default() }
    }

    pub fn asked(&self) -> BTreeMap<String, bool> {
        self.asked.borrow().clone()
    }
}

impl movement_checker::host::ZoneLookup for NotedZones<'_> {
    fn is_zone(&self, zone: &str) -> bool {
        let known = self.inner.is_zone(zone);
        self.asked.borrow_mut().insert(zone.to_string(), known);
        known
    }
}
