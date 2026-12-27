//! The check's answer as a cache (docs/contracts/host-families.md, "The
//! check cache"). A host that keeps the answer of its own earlier check of a
//! text hands it in (`SegmentInput::check_cache`); the engine computes the
//! key from what the stretch was given, and on a match joins the kept answer
//! and checks nothing. On a miss it checks as it would with nothing handed,
//! and hands the fresh answer back for the host to keep. The text is the
//! truth: a cache lost or stale costs a check, never a different run.

use std::cell::RefCell;
use std::collections::BTreeMap;

use movement_parser::catalog::snapshot::{SchemaRead, SchemaReads};
use movement_parser::catalog::types::CatalogSnapshot;
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use serde_json::{Value as Json, json};
use sha2::{Digest, Sha256};

/// A hash of the code that makes a check's answer (build.rs). Built from
/// the registry, the parser's and the checker's sources are not beside the
/// engine and are not in it: their versions, in `engine_build`, name them.
const SOURCE_HASH: &str = env!("LF_ENGINE_BUILD");

/// This engine's build, the part of every key that names the code: the
/// engine's, the parser's and the checker's versions, and the source hash.
/// Two builds of one source, for speed and for size, share it.
pub fn engine_build() -> &'static str {
    static BUILD: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    BUILD.get_or_init(|| {
        format!(
            "engine {} parser {} checker {} source {SOURCE_HASH}",
            env!("CARGO_PKG_VERSION"),
            movement_parser::version::LANGUAGE_VERSION,
            movement_checker::CHECKER_VERSION,
        )
    })
}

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
    /// The connected systems' descriptions the check looked up: only these
    /// are part of the key. Absent: the check read every one.
    #[serde(default)]
    pub systems: Option<Vec<SystemRead>>,
    pub answer: Json,
}

/// One description a check looked up (`systems` on an entry): a host reads
/// `connection` to know which systems a run of the text uses.
#[derive(Deserialize, Serialize, Clone)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SystemRead {
    pub adapter: String,
    pub connection: String,
    pub schema: String,
}

impl From<&SchemaRead> for SystemRead {
    fn from(read: &SchemaRead) -> SystemRead {
        SystemRead { adapter: read.adapter.clone(), connection: read.connection.clone(), schema: read.schema.clone() }
    }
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
    catalog: Json,
    /// The catalog's members in the order its text has them; `None` for a
    /// text that is no object, which keys as its sorted value.
    ordered: Option<Ordered>,
}

type Members = Vec<(String, Box<RawValue>)>;

/// A JSON object's members as the text wrote them, each value as its own
/// text. `serde_json::Value` sorts its keys, and the check does not: it
/// lists a position's fields as the catalog has them and takes the first
/// adapter of a package, so a catalog served again with its members
/// reordered can be answered differently.
struct Object(Members);

impl<'de> Deserialize<'de> for Object {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Reading;
        impl<'de> serde::de::Visitor<'de> for Reading {
            type Value = Object;
            fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
                formatter.write_str("a JSON object")
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(self, mut map: A) -> Result<Object, A::Error> {
                let mut members = Members::new();
                while let Some(member) = map.next_entry::<String, Box<RawValue>>()? {
                    members.push(member);
                }
                Ok(Object(members))
            }
        }
        deserializer.deserialize_map(Reading)
    }
}

struct Ordered {
    top: Members,
    /// Each adapter's members, by the adapter's key.
    adapters: Vec<(String, Members)>,
}

impl Ordered {
    fn of(raw: &str) -> Option<Ordered> {
        let Object(top) = serde_json::from_str(raw).ok()?;
        let adapters = match top.iter().find(|(key, _)| key == "adapters") {
            Some((_, adapters)) => {
                let Object(adapters) = serde_json::from_str(adapters.get()).ok()?;
                adapters.into_iter().map(|(key, adapter)| Some((key, serde_json::from_str::<Object>(adapter.get()).ok()?.0))).collect::<Option<Vec<_>>>()?
            }
            None => Vec::new(),
        };
        Some(Ordered { top, adapters })
    }

    /// The text of `schema` among `adapter`'s schemas.
    fn schema(&self, adapter: &str, schema: &str) -> Option<String> {
        let (_, members) = self.adapters.iter().find(|(key, _)| key == adapter)?;
        let (_, schemas) = members.iter().find(|(key, _)| key == "schemas")?;
        let Object(schemas) = serde_json::from_str(schemas.get()).ok()?;
        schemas.into_iter().find(|(key, _)| key == schema).map(|(_, text)| text.get().to_string())
    }
}

impl KeyBase {
    /// `catalog` is the raw catalog the stretch was handed; `checked` is the
    /// catalog the check reads, after a resume's pinned libraries and the
    /// snapshot's own models have replaced the catalog's.
    pub fn new(build: &str, source: &str, pin: &str, catalog: &str, checked: &CatalogSnapshot) -> KeyBase {
        let mut digest = Sha256::new();
        for bytes in [b"listen-fire check cache 2".as_slice(), build.as_bytes(), source.as_bytes(), pin.as_bytes()] {
            part(&mut digest, bytes);
        }
        KeyBase { digest, catalog: canonical_catalog(catalog, checked), ordered: Ordered::of(catalog) }
    }

    /// The catalog in its text's order, with each adapter's `schemas` left
    /// out when `without_schemas`. Its `files` and `models` are the ones the
    /// check read (`canonical_catalog`), whatever the text held.
    fn digest_ordered(&self, digest: &mut Sha256, ordered: &Ordered, without_schemas: bool) {
        for (key, value) in &ordered.top {
            match key.as_str() {
                "files" | "models" => {}
                "adapters" => {
                    part(digest, key.as_bytes());
                    for (adapter, members) in &ordered.adapters {
                        part(digest, adapter.as_bytes());
                        for (member, value) in members.iter().filter(|(member, _)| !(without_schemas && member == "schemas")) {
                            part(digest, member.as_bytes());
                            part(digest, value.get().as_bytes());
                        }
                    }
                }
                _ => {
                    part(digest, key.as_bytes());
                    part(digest, value.get().as_bytes());
                }
            }
        }
        for key in ["files", "models"] {
            if let Some(value) = self.catalog.get(key) {
                part(digest, key.as_bytes());
                part(digest, value.to_string().as_bytes());
            }
        }
    }

    /// The key, with the descriptions the check looked up (`None`: it read
    /// every one) and each zone it asked, with its answer. A description
    /// the check did not look up is not part of it: a change to a system
    /// the text does not use cannot change the answer.
    pub fn key(&self, systems: Option<&[SystemRead]>, zones: &BTreeMap<String, bool>) -> String {
        let mut digest = self.digest.clone();
        match systems {
            None => {
                part(&mut digest, b"every system");
                match &self.ordered {
                    Some(ordered) => self.digest_ordered(&mut digest, ordered, false),
                    None => part(&mut digest, self.catalog.to_string().as_bytes()),
                }
            }
            Some(systems) => {
                part(&mut digest, b"systems read");
                match &self.ordered {
                    Some(ordered) => self.digest_ordered(&mut digest, ordered, true),
                    None => part(&mut digest, self.catalog.to_string().as_bytes()),
                }
                for read in systems {
                    for bytes in [read.adapter.as_bytes(), read.connection.as_bytes(), read.schema.as_bytes()] {
                        part(&mut digest, bytes);
                    }
                    let schema = match &self.ordered {
                        Some(ordered) => ordered.schema(&read.adapter, &read.schema),
                        None => None,
                    };
                    match schema {
                        Some(schema) => {
                            part(&mut digest, b"+");
                            part(&mut digest, schema.as_bytes());
                        }
                        None => part(&mut digest, b"-"),
                    }
                }
            }
        }
        for (zone, known) in zones {
            part(&mut digest, zone.as_bytes());
            part(&mut digest, if *known { b"1" } else { b"0" });
        }
        digest.finalize().iter().map(|byte| format!("{byte:02x}")).collect()
    }

    /// Whether `kept` was made under this key: its zones asked again now,
    /// its systems' descriptions read from this stretch's catalog.
    pub fn matches(&self, kept: &KeptCheck, zones: &dyn movement_checker::host::ZoneLookup) -> bool {
        let answers: BTreeMap<String, bool> = kept.zones.iter().map(|zone| (zone.clone(), zones.is_zone(zone))).collect();
        self.key(kept.systems.as_deref(), &answers) == kept.key
    }

    /// The entry a host keeps for a whole check whose answer is `answer`,
    /// which read `reads` of the connected systems' descriptions.
    pub fn entry(&self, reads: &SchemaReads, zones: &BTreeMap<String, bool>, answer: &Json) -> Json {
        let systems: Option<Vec<SystemRead>> = (!reads.every).then(|| reads.read.iter().map(SystemRead::from).collect());
        let mut entry = json!({ "key": self.key(systems.as_deref(), zones), "zones": zones.keys().collect::<Vec<_>>(), "answer": answer });
        if let Some(systems) = systems {
            entry["systems"] = json!(systems);
        }
        entry
    }
}

fn part(digest: &mut Sha256, bytes: &[u8]) {
    digest.update((bytes.len() as u64).to_le_bytes());
    digest.update(bytes);
}

/// The catalog as the check reads it, written one way whatever stretch
/// reads it: the stretch's catalog with its `files` and `models` those the
/// check read, so a wake whose pinned libraries are the texts the run
/// started with keys as its start did.
fn canonical_catalog(raw: &str, checked: &CatalogSnapshot) -> Json {
    let Ok(mut value) = serde_json::from_str::<Json>(raw) else { return Json::String(raw.to_string()) };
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
    value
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
