//! Which contract a module's file offers, read from the interfaces it exports, and the roles whose
//! installed modules this release runs. A module that fills a role exports one interface named for
//! its role (`lf:module/limiter@0.1.0`); an adapter or a plugin exports the adapter contract. The
//! export is compared whole, so a role is never worked out by reading part of a name.

use std::time::Duration;

use crate::core::Slot;
use crate::installed::{shown, Refusal};
use crate::segment::{positive_whole_of, DeploymentNumber};

pub const ROLE_INTERFACE_VERSION: &str = "0.1.0";

pub struct RoleContract {
    pub slot: Slot,
    pub call_deadline: Duration,
    /// The most calls one kept copy of an installed module runs at once, where the role carries file bytes (one
    /// 16 MiB file is about 70 MB inside a module, and a copy may hold 1 GiB). None: no bound. A call past it waits
    /// its turn, within its deadline.
    pub calls_in_flight: Option<u64>,
    /// The most calls that may wait for a place on a kept copy at once, each holding its envelope (up to the file cap)
    /// until it runs, ends at its deadline or its caller goes. A call that arrives past it is refused at once. None: no bound,
    /// which is what a role with no bound on calls at once has, as nothing waits there.
    pub calls_waiting: Option<u64>,
}

/// The bound of a role that carries file bytes.
const FILE_ROLE_CALLS_IN_FLIGHT: u64 = 8;

/// The bound on calls waiting of a role that carries file bytes: 32 envelopes of up to 16 MiB are about half a gigabyte held at most.
const FILE_ROLE_CALLS_WAITING: u64 = 32;

/// The limiter role's contract, which a limiter run as a process is held to as well.
pub const LIMITER: RoleContract = RoleContract { slot: Slot::Limiter, call_deadline: Duration::from_secs(30), calls_in_flight: None, calls_waiting: None };

/// The models role's contract: a model call streams for minutes, and a module's call ends at 600 seconds.
pub const MODELS: RoleContract = RoleContract { slot: Slot::Models, call_deadline: Duration::from_secs(600), calls_in_flight: None, calls_waiting: None };

/// How much longer than a deadline the other side of a call waits, when that deadline must always
/// end the call first: the two timers start apart, and one with the same length can fire first.
const PAST_DEADLINE: Duration = Duration::from_secs(5);

/// `deadline` and the margin after it (`PAST_DEADLINE`).
pub const fn after_deadline(deadline: Duration) -> Duration {
    deadline.saturating_add(PAST_DEADLINE)
}

impl RoleContract {
    /// How long the host waits for a kept module's answer: past the module's own deadline, so the
    /// module has ended a call (answered or let it go) before the host's next call reaches it.
    pub const fn host_waits(&self) -> Duration {
        after_deadline(self.call_deadline)
    }
}

/// The judge role's contract: its one model call is asked of the models role, which the host waits
/// for up to `MODELS.host_waits()`. The judge's own deadline comes after that wait and its margin, so
/// the model call has ended, answered or not, before the judge's call does.
pub const JUDGE: RoleContract = RoleContract { slot: Slot::Judge, call_deadline: after_deadline(MODELS.host_waits()), calls_in_flight: None, calls_waiting: None };

/// The ocr role's contract: a read of a scan may take as long as a model call, and a module's call ends at 600 seconds.
pub const OCR: RoleContract = RoleContract { slot: Slot::Ocr, call_deadline: Duration::from_secs(600), calls_in_flight: Some(FILE_ROLE_CALLS_IN_FLIGHT), calls_waiting: Some(FILE_ROLE_CALLS_WAITING) };

/// The wake role's contract: a wake is one request to a scheduler, and a failed one never fails the work.
pub const WAKE: RoleContract = RoleContract { slot: Slot::Wake, call_deadline: Duration::from_secs(30), calls_in_flight: None, calls_waiting: None };

/// The files role's contract: a file of up to the role's cap crosses in one call.
pub const FILES: RoleContract = RoleContract { slot: Slot::Files, call_deadline: Duration::from_secs(120), calls_in_flight: Some(FILE_ROLE_CALLS_IN_FLIGHT), calls_waiting: Some(FILE_ROLE_CALLS_WAITING) };

pub const OCR_DEADLINE_ENV: &str = "LF_ROLE_OCR_DEADLINE_MS";
pub const WAKE_DEADLINE_ENV: &str = "LF_ROLE_WAKE_DEADLINE_MS";
pub const FILES_DEADLINE_ENV: &str = "LF_ROLE_FILES_DEADLINE_MS";

pub const FILE_MAX_BYTES_ENV: &str = "LF_ROLE_FILE_MAX_BYTES";

pub const OCR_CALLS_IN_FLIGHT_ENV: &str = "LF_ROLE_OCR_CALLS_IN_FLIGHT";
pub const FILES_CALLS_IN_FLIGHT_ENV: &str = "LF_ROLE_FILES_CALLS_IN_FLIGHT";
pub const MODELS_CALLS_IN_FLIGHT_ENV: &str = "LF_ROLE_MODELS_CALLS_IN_FLIGHT";
pub const JUDGE_CALLS_IN_FLIGHT_ENV: &str = "LF_ROLE_JUDGE_CALLS_IN_FLIGHT";
pub const LIMITER_CALLS_IN_FLIGHT_ENV: &str = "LF_ROLE_LIMITER_CALLS_IN_FLIGHT";
pub const WAKE_CALLS_IN_FLIGHT_ENV: &str = "LF_ROLE_WAKE_CALLS_IN_FLIGHT";

pub const OCR_CALLS_WAITING_ENV: &str = "LF_ROLE_OCR_CALLS_WAITING";
pub const FILES_CALLS_WAITING_ENV: &str = "LF_ROLE_FILES_CALLS_WAITING";
pub const MODELS_CALLS_WAITING_ENV: &str = "LF_ROLE_MODELS_CALLS_WAITING";
pub const JUDGE_CALLS_WAITING_ENV: &str = "LF_ROLE_JUDGE_CALLS_WAITING";
pub const LIMITER_CALLS_WAITING_ENV: &str = "LF_ROLE_LIMITER_CALLS_WAITING";
pub const WAKE_CALLS_WAITING_ENV: &str = "LF_ROLE_WAKE_CALLS_WAITING";

/// Every variable above that changes what a role bridge does. The kit gives no verdict under any of them: a bridge and the kit's
/// own project inherit the kit's environment, so a role module would be judged at numbers the contract does not state. A new
/// `LF_ROLE_*` constant is listed here by hand; `every_role_variable_is_listed` fails when one is not.
pub const BRIDGE_ENVS: &[&str] = &[
    OCR_DEADLINE_ENV,
    WAKE_DEADLINE_ENV,
    FILES_DEADLINE_ENV,
    FILE_MAX_BYTES_ENV,
    OCR_CALLS_IN_FLIGHT_ENV,
    FILES_CALLS_IN_FLIGHT_ENV,
    MODELS_CALLS_IN_FLIGHT_ENV,
    JUDGE_CALLS_IN_FLIGHT_ENV,
    LIMITER_CALLS_IN_FLIGHT_ENV,
    WAKE_CALLS_IN_FLIGHT_ENV,
    OCR_CALLS_WAITING_ENV,
    FILES_CALLS_WAITING_ENV,
    MODELS_CALLS_WAITING_ENV,
    JUDGE_CALLS_WAITING_ENV,
    LIMITER_CALLS_WAITING_ENV,
    WAKE_CALLS_WAITING_ENV,
];

/// The most bytes of one file the host sends an installed role module, or takes from one: 16 MiB.
pub const DEFAULT_FILE_MAX_BYTES: u64 = 16 * 1024 * 1024;

/// The code of a role module's answer longer than the host takes from it.
pub const ROLE_ANSWER_TOO_LARGE: &str = "ROLE_ANSWER_TOO_LARGE";

/// What an answer may carry beyond a file as base64: the envelope, the text's escapes and the cost lines.
const ANSWER_MARGIN_BYTES: u64 = 64 * 1024;

/// The deadlines an operator set for the roles whose contracts carry an override, in milliseconds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Overrides {
    ocr: Option<u64>,
    wake: Option<u64>,
    files: Option<u64>,
    file_max_bytes: Option<u64>,
    ocr_calls: Option<u64>,
    files_calls: Option<u64>,
    models_calls: Option<u64>,
    judge_calls: Option<u64>,
    limiter_calls: Option<u64>,
    wake_calls: Option<u64>,
    ocr_waiting: Option<u64>,
    files_waiting: Option<u64>,
    models_waiting: Option<u64>,
    judge_waiting: Option<u64>,
    limiter_waiting: Option<u64>,
    wake_waiting: Option<u64>,
}

static OVERRIDES: std::sync::OnceLock<Overrides> = std::sync::OnceLock::new();

/// Reads the three deadline overrides and the file cap with `read` (the environment, at start). A value that is set and
/// is not a positive whole number refuses the start by its variable's name; it is never taken as the default.
/// Only the command line tool's start calls this: any other entry (the fragment API, a test harness)
/// runs on the defaults, and a second call keeps the first call's values.
pub fn configure(read: &dyn Fn(&str) -> Option<String>) -> Result<(), String> {
    let overrides = overrides_of(read)?;
    // A process configures once; a second reading (the tests' own) keeps the first.
    let _ = OVERRIDES.set(overrides);
    Ok(())
}

fn overrides_of(read: &dyn Fn(&str) -> Option<String>) -> Result<Overrides, String> {
    let number = |var: &str, what: &str, example: u64| positive_whole_of(DeploymentNumber { var, raw: read(var).as_deref(), what, example });
    Ok(Overrides {
        ocr: number(OCR_DEADLINE_ENV, "how many milliseconds one call to an installed OCR module may take", 600_000)?,
        wake: number(WAKE_DEADLINE_ENV, "how many milliseconds one call to an installed wake module may take", 30_000)?,
        files: number(FILES_DEADLINE_ENV, "how many milliseconds one call to an installed files module may take", 120_000)?,
        file_max_bytes: number(FILE_MAX_BYTES_ENV, "the most bytes of one file the host sends an installed role module", DEFAULT_FILE_MAX_BYTES)?,
        ocr_calls: number(OCR_CALLS_IN_FLIGHT_ENV, "the most calls one kept copy of an installed OCR module runs at once", 8)?,
        files_calls: number(FILES_CALLS_IN_FLIGHT_ENV, "the most calls one kept copy of an installed files module runs at once", 8)?,
        models_calls: number(MODELS_CALLS_IN_FLIGHT_ENV, "the most calls one kept copy of an installed models module runs at once", 8)?,
        judge_calls: number(JUDGE_CALLS_IN_FLIGHT_ENV, "the most calls one kept copy of an installed judge module runs at once", 8)?,
        limiter_calls: number(LIMITER_CALLS_IN_FLIGHT_ENV, "the most calls one kept copy of an installed limiter module runs at once", 8)?,
        wake_calls: number(WAKE_CALLS_IN_FLIGHT_ENV, "the most calls one kept copy of an installed wake module runs at once", 8)?,
        ocr_waiting: number(OCR_CALLS_WAITING_ENV, "the most calls that may wait for a place on a kept copy of an installed OCR module", 32)?,
        files_waiting: number(FILES_CALLS_WAITING_ENV, "the most calls that may wait for a place on a kept copy of an installed files module", 32)?,
        models_waiting: number(MODELS_CALLS_WAITING_ENV, "the most calls that may wait for a place on a kept copy of an installed models module", 32)?,
        judge_waiting: number(JUDGE_CALLS_WAITING_ENV, "the most calls that may wait for a place on a kept copy of an installed judge module", 32)?,
        limiter_waiting: number(LIMITER_CALLS_WAITING_ENV, "the most calls that may wait for a place on a kept copy of an installed limiter module", 32)?,
        wake_waiting: number(WAKE_CALLS_WAITING_ENV, "the most calls that may wait for a place on a kept copy of an installed wake module", 32)?,
    })
}

impl RoleContract {
    /// How long a module's call may take: the operator's number where the role has an override and it was set, else `call_deadline`.
    pub fn deadline(&self) -> Duration {
        let set = OVERRIDES.get().copied().unwrap_or_default();
        let milliseconds = match self.slot {
            Slot::Ocr => set.ocr,
            Slot::Wake => set.wake,
            Slot::Files => set.files,
            Slot::Models | Slot::Judge | Slot::Store | Slot::Limiter | Slot::Browser | Slot::Secrets | Slot::Movements => None,
        };
        milliseconds.map_or(self.call_deadline, Duration::from_millis)
    }

    /// The most calls one kept copy of a module in this role runs at once: the operator's number for the role where
    /// it was set, else the contract's own. None: no bound.
    pub fn calls_at_once(&self) -> Option<usize> {
        self.calls_at_once_under(OVERRIDES.get().copied().unwrap_or_default())
    }

    fn calls_at_once_under(&self, set: Overrides) -> Option<usize> {
        let set = match self.slot {
            Slot::Ocr => set.ocr_calls,
            Slot::Files => set.files_calls,
            Slot::Models => set.models_calls,
            Slot::Judge => set.judge_calls,
            Slot::Limiter => set.limiter_calls,
            Slot::Wake => set.wake_calls,
            Slot::Store | Slot::Browser | Slot::Secrets | Slot::Movements => None,
        };
        set.or(self.calls_in_flight).map(|most| usize::try_from(most).unwrap_or(usize::MAX))
    }

    /// The most calls that may wait for a place on a kept copy of a module in this role: the operator's number for the role
    /// where it was set, else the contract's own. None: no bound.
    pub fn calls_waiting(&self) -> Option<usize> {
        self.calls_waiting_under(OVERRIDES.get().copied().unwrap_or_default())
    }

    fn calls_waiting_under(&self, set: Overrides) -> Option<usize> {
        let set = match self.slot {
            Slot::Ocr => set.ocr_waiting,
            Slot::Files => set.files_waiting,
            Slot::Models => set.models_waiting,
            Slot::Judge => set.judge_waiting,
            Slot::Limiter => set.limiter_waiting,
            Slot::Wake => set.wake_waiting,
            Slot::Store | Slot::Browser | Slot::Secrets | Slot::Movements => None,
        };
        set.or(self.calls_waiting).map(|most| usize::try_from(most).unwrap_or(usize::MAX))
    }

    /// `host_waits`, at the deadline `deadline` gives.
    pub fn wait(&self) -> Duration {
        after_deadline(self.deadline())
    }
}

/// The most bytes of one file the host sends an installed role module (the operator's `LF_ROLE_FILE_MAX_BYTES`, else 16 MiB).
pub fn file_max_bytes() -> u64 {
    OVERRIDES.get().and_then(|set| set.file_max_bytes).unwrap_or(DEFAULT_FILE_MAX_BYTES)
}


/// The code of a file refused for being past what an installed role module is sent.
pub const ROLE_FILE_TOO_LARGE: &str = "ROLE_FILE_TOO_LARGE";

/// A file past the cap an installed role module is held to, refused before the module is sent it.
pub struct FileTooLarge<'a> {
    /// The file's name, when it has one.
    pub file: Option<&'a str>,
    pub bytes: u64,
    pub max: u64,
}

impl FileTooLarge<'_> {
    /// The refusal's text, one for every role that is sent a file (`ROLE_FILE_TOO_LARGE`).
    pub fn text(&self) -> String {
        let file = self.file.map_or_else(|| "a file".to_string(), crate::installed::shown);
        format!("{file} is {} bytes; a role module is sent at most {} ({FILE_MAX_BYTES_ENV})", self.bytes, self.max)
    }
}

/// The most bytes of one answer the host takes from an installed role module that reads a file: the
/// file cap as base64, and 64 KiB. It follows `file_max_bytes`, so a read of a file under the cap is never cut.
pub fn answer_max_bytes() -> u64 {
    file_max_bytes().div_ceil(3).saturating_mul(4).saturating_add(ANSWER_MARGIN_BYTES)
}

/// The most bytes of one answer a module that fills the slot `kind` names may give, whichever way it runs: every
/// slot is held to `answer_max_bytes` (any slot can be filled by a Node module installed from the modules list,
/// so a slot added later is held without anyone adding it here), but the two whose answers are data of any size.
pub fn answer_bound_of(kind: &str) -> Option<u64> {
    // A store's rows and a movement's text have no stated size in their contracts.
    const OF_ANY_SIZE: [&str; 2] = ["store", "movements"];
    (!OF_ANY_SIZE.contains(&kind)).then(answer_max_bytes)
}

/// The roles whose installed modules this release runs.
pub const RUNS: &[RoleContract] = &[LIMITER, MODELS, JUDGE, OCR, FILES];

/// The adapter contract, with and without module state. Named here as well as in the module runtime
/// because the light build, which has no runtime, still says which contract a module offers.
const ADAPTER_EXPORTS: [&str; 2] = ["lf:module/adapter@0.1.0", "lf:module/scoped-adapter@0.1.0"];

impl Slot {
    /// The interface a module that fills this role exports.
    pub fn export(self) -> String {
        format!("lf:module/{}@{ROLE_INTERFACE_VERSION}", self.name())
    }
}

pub fn runs(slot: Slot) -> Option<&'static RoleContract> {
    RUNS.iter().find(|contract| contract.slot == slot)
}

/// The roles `RUNS` holds, as a sentence ends: `the limiter role`, `the limiter, models and judge roles`.
pub fn runs_in_words() -> String {
    let names: Vec<&str> = RUNS.iter().map(|contract| contract.slot.name()).collect();
    match names.split_last() {
        None => "no role".to_string(),
        Some((only, [])) => format!("the {only} role"),
        Some((last, rest)) => format!("the {} and {last} roles", rest.join(", ")),
    }
}

/// The contract a file's exports offer.
#[derive(Debug, Clone, PartialEq)]
pub enum Offered {
    Adapter(String),
    Role { slot: Slot, export: String },
    /// No export is a contract listen-fire knows: bytes the kit built before roles existed, or another version.
    Nothing,
    /// More than one export is a contract.
    Several(Vec<String>),
}

pub fn offered(exports: &[String]) -> Offered {
    let mut found: Vec<Offered> = Vec::new();
    for export in exports {
        if ADAPTER_EXPORTS.contains(&export.as_str()) {
            found.push(Offered::Adapter(export.clone()));
        } else if let Some(slot) = Slot::ALL.into_iter().find(|slot| slot.export() == *export) {
            found.push(Offered::Role { slot, export: export.clone() });
        }
    }
    match found.len() {
        0 => Offered::Nothing,
        1 => found.remove(0),
        _ => Offered::Several(
            found
                .into_iter()
                .map(|one| match one {
                    Offered::Adapter(export) | Offered::Role { export, .. } => export,
                    Offered::Nothing | Offered::Several(_) => unreachable!("only adapters and roles are found"),
                })
                .collect(),
        ),
    }
}

/// What a manifest says of a module, to be compared with the contract its file offers.
pub struct Agreeing<'a> {
    /// The written form (`limiter=@lf/postgres`).
    pub written: &'a str,
    /// The name without its role (`@lf/postgres`).
    pub name: &'a str,
    pub role: Option<Slot>,
}

pub fn agrees(agreeing: Agreeing<'_>, offered: &Offered) -> Result<(), Refusal> {
    let Agreeing { written, name, role } = agreeing;
    let mismatch = |message: String| Err(Refusal { code: "MODULE_CONTRACT_MISMATCH", message });
    match (role, offered) {
        (_, Offered::Several(exports)) => {
            let exports: Vec<String> = exports.iter().map(|export| shown(export)).collect();
            mismatch(format!("{written}'s file offers more than one contract ({}); a module offers one.", exports.join(", ")))
        }
        (None, Offered::Adapter(_) | Offered::Nothing) => Ok(()),
        (None, Offered::Role { slot, export }) => mismatch(format!(
            "{name} says it is an adapter or a plugin, but its file offers the {} role's contract ({}). Its package's lf.role says which role a module fills.",
            slot.name(),
            shown(export)
        )),
        (Some(role), Offered::Role { slot, .. }) if *slot == role => Ok(()),
        (Some(role), Offered::Role { slot, export }) => {
            mismatch(format!("{written} says it fills the {} role, but its file offers the {} role's contract ({}).", role.name(), slot.name(), shown(export)))
        }
        (Some(role), Offered::Adapter(export)) => mismatch(format!(
            "{written} says it fills the {} role, but its file offers the adapter contract ({}). A module that fills a role offers that role's contract instead.",
            role.name(),
            shown(export)
        )),
        (Some(role), Offered::Nothing) => {
            mismatch(format!("{written} says it fills the {} role, but its file offers no role's contract: it does not export {}.", role.name(), role.export()))
        }
    }
}

/// What a manifest says of a module, to be compared with its file.
#[derive(Clone, Copy)]
pub struct Declaring<'a> {
    /// The module's written form, which the refusals name.
    pub written: &'a str,
    pub role: Option<Slot>,
    pub declared: &'a [crate::capabilities::Capability],
}

/// What the manifest says the module is and keeps must be what its file offers and imports, before the file is placed:
/// the contract its file offers is its role's, or the adapter contract when it fills none, and the capabilities it declares
/// are the ones it imports. Bytes that do not read as a component are placed as they are: loading refuses them, and compares again.
#[cfg(feature = "wasm")]
pub fn component_agrees(bytes: &[u8], declaring: Declaring<'_>) -> Result<(), Refusal> {
    let cache = crate::externals::cache_dir().map(|dir| dir.join("components"));
    offers_agree(declaring, module_component::exports_of(bytes, cache.as_deref()).ok().as_deref())?;
    let Ok(imported) = module_component::capabilities_of(bytes, cache.as_deref()) else {
        return Ok(());
    };
    imports_agree(declaring, imported)
}

/// `component_agrees`, for a component already compiled (crate::kept_module): what it exports and imports.
#[cfg(feature = "wasm")]
pub fn compiled_agrees(declaring: Declaring<'_>, compiled: &module_component::ComponentModule) -> Result<(), Refusal> {
    offers_agree(declaring, Some(&compiled.exports()))?;
    imports_agree(declaring, compiled.capabilities())
}

/// The contract the file offers (`exports`; None when they could not be read), and connect declared only by a role module.
#[cfg(feature = "wasm")]
fn offers_agree(declaring: Declaring<'_>, exports: Option<&[String]>) -> Result<(), Refusal> {
    let Declaring { written, role, .. } = declaring;
    let name = crate::module_name::ModuleName::parse(written).map(|module| module.name()).unwrap_or_else(|_| written.to_string());
    if let Some(exports) = exports {
        agrees(Agreeing { written, name: &name, role }, &offered(exports))?;
    }
    capabilities_lent(declaring)
}

/// The capabilities a module declares are ones listen-fire lends to a module of its kind (an adapter or a plugin when
/// it fills no role). One rule for a component and for a Node module's install entry.
pub fn capabilities_lent(declaring: Declaring<'_>) -> Result<(), Refusal> {
    let Declaring { written, role, declared } = declaring;
    // Said before the imports are compared: an adapter that imports the connection is refused for declaring it either way.
    if role.is_none() && declared.contains(&crate::capabilities::Capability::Connect) {
        return Err(Refusal {
            code: "MODULE_CAPABILITY_NOT_LENT",
            message: format!("{written} declares the capability connect, which listen-fire lends only to a module that fills a role."),
        });
    }
    // A call a role makes has no run, so files are lent it never: the declaration could only mislead.
    if role.is_some() && declared.contains(&crate::capabilities::Capability::Files) {
        return Err(Refusal {
            code: "MODULE_CAPABILITY_NOT_LENT",
            message: format!("{written} declares the capability files, which listen-fire lends only to an adapter or a plugin: a call a role makes belongs to no run."),
        });
    }
    if declared.contains(&crate::capabilities::Capability::Models) {
        if let Some(why) = models_not_lent(role) {
            return Err(Refusal { code: "MODULE_CAPABILITY_NOT_LENT", message: format!("{written} declares the capability models, {why}.") });
        }
    }
    Ok(())
}

/// Why a module that fills `role` (none: an adapter or a plugin) is not lent the models role; None for an
/// adapter, a plugin and the judge, the modules whose calls belong to a run that can be charged. The models role
/// would ask itself. A limiter's calls hold the limiter's one place in line while the model call it asked waits to
/// be counted by that same limiter. A call any other role makes belongs to no run, so its cost has nowhere to go.
fn models_not_lent(role: Option<Slot>) -> Option<&'static str> {
    const NOT_THE_ROLES: &str = "which listen-fire lends to an adapter, a plugin or a module that fills the judge role";
    let role = role?;
    match role {
        Slot::Judge => None,
        Slot::Models => Some("which listen-fire does not lend to a module that fills the models role: it would ask itself"),
        Slot::Limiter | Slot::Store | Slot::Files | Slot::Browser | Slot::Wake | Slot::Ocr | Slot::Secrets | Slot::Movements => Some(NOT_THE_ROLES),
    }
}

#[cfg(feature = "wasm")]
fn imports_agree(declaring: Declaring<'_>, imported: module_component::Capabilities) -> Result<(), Refusal> {
    let Declaring { written, declared, .. } = declaring;
    crate::capabilities::compare(crate::capabilities::Comparing { module: written, declared, imported }).map_err(|message| Refusal { code: "MODULE_CAPABILITIES_MISMATCH", message })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::module_name::{role_not_supported, Doing, ModuleName};

    fn parsed(written: &str) -> ModuleName {
        ModuleName::parse(written).unwrap()
    }

    fn exports(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| name.to_string()).collect()
    }

    const LIMITER: Agreeing<'static> = Agreeing { written: "limiter=@lf/postgres", name: "@lf/postgres", role: Some(Slot::Limiter) };
    const PLAIN: Agreeing<'static> = Agreeing { written: "@lf/postgres", name: "@lf/postgres", role: None };

    /// Checked as a module is published, added and loaded: the models role is lent to a judge alone.
    #[cfg(feature = "wasm")]
    #[test]
    fn who_may_declare_the_capability_models() {
        let declaring = |written, role| offers_agree(Declaring { written, role, declared: &[crate::capabilities::Capability::Models] }, None).map_err(|refusal| refusal.to_string());
        assert_eq!(declaring("@acme/asker", None), Ok(()));
        assert_eq!(declaring("judge=@acme/asker", Some(Slot::Judge)), Ok(()));
        assert_eq!(
            declaring("models=@acme/asker", Some(Slot::Models)),
            Err("models=@acme/asker declares the capability models, which listen-fire does not lend to a module that fills the models role: it would ask itself. (MODULE_CAPABILITY_NOT_LENT)".to_owned())
        );
        assert_eq!(
            declaring("limiter=@acme/asker", Some(Slot::Limiter)),
            Err("limiter=@acme/asker declares the capability models, which listen-fire lends to an adapter, a plugin or a module that fills the judge role. (MODULE_CAPABILITY_NOT_LENT)".to_owned())
        );
    }

    #[cfg(feature = "wasm")]
    #[test]
    fn a_module_that_fills_a_role_may_not_declare_the_capability_files() {
        let declaring = |written, role| offers_agree(Declaring { written, role, declared: &[crate::capabilities::Capability::Files] }, None).map_err(|refusal| refusal.to_string());
        assert_eq!(declaring("@acme/filer", None), Ok(()));
        for (written, role) in [("limiter=@acme/filer", Slot::Limiter), ("models=@acme/filer", Slot::Models), ("judge=@acme/filer", Slot::Judge), ("files=@acme/filer", Slot::Files)] {
            assert_eq!(
                declaring(written, Some(role)),
                Err(format!("{written} declares the capability files, which listen-fire lends only to an adapter or a plugin: a call a role makes belongs to no run. (MODULE_CAPABILITY_NOT_LENT)")),
            );
        }
    }

    #[test]
    fn a_roles_export_is_named_for_the_role_and_the_interface_version() {
        assert_eq!(Slot::Limiter.export(), "lf:module/limiter@0.1.0");
        assert_eq!(Slot::Models.export(), "lf:module/models@0.1.0");
    }

    #[test]
    fn a_file_offers_the_contract_it_exports_compared_whole() {
        assert!(matches!(offered(&exports(&["lf:module/limiter@0.1.0", "wasi:cli/run@0.2.0"])), Offered::Role { slot: Slot::Limiter, .. }));
        assert!(matches!(offered(&exports(&["lf:module/adapter@0.1.0"])), Offered::Adapter(_)));
        assert!(matches!(offered(&exports(&["lf:module/scoped-adapter@0.1.0"])), Offered::Adapter(_)));
        assert!(matches!(offered(&exports(&["lf:module/limiter@0.2.0"])), Offered::Nothing), "another version is not this contract");
        assert!(matches!(offered(&exports(&["lf:module/limiter"])), Offered::Nothing));
        assert!(matches!(offered(&exports(&[])), Offered::Nothing));
        assert_eq!(
            offered(&exports(&["lf:module/limiter@0.1.0", "lf:module/adapter@0.1.0"])),
            Offered::Several(exports(&["lf:module/limiter@0.1.0", "lf:module/adapter@0.1.0"]))
        );
    }

    #[test]
    fn a_role_module_agrees_only_with_its_own_roles_contract() {
        let limiter = Offered::Role { slot: Slot::Limiter, export: "lf:module/limiter@0.1.0".into() };
        let models = Offered::Role { slot: Slot::Models, export: "lf:module/models@0.1.0".into() };
        assert_eq!(agrees(LIMITER, &limiter), Ok(()));
        let refused = agrees(LIMITER, &models).unwrap_err();
        assert_eq!(refused.code, "MODULE_CONTRACT_MISMATCH");
        assert_eq!(refused.message, "limiter=@lf/postgres says it fills the limiter role, but its file offers the models role's contract (lf:module/models@0.1.0).");
        assert_eq!(
            agrees(LIMITER, &Offered::Nothing).unwrap_err().message,
            "limiter=@lf/postgres says it fills the limiter role, but its file offers no role's contract: it does not export lf:module/limiter@0.1.0."
        );
        assert_eq!(
            agrees(LIMITER, &Offered::Adapter("lf:module/adapter@0.1.0".into())).unwrap_err().message,
            "limiter=@lf/postgres says it fills the limiter role, but its file offers the adapter contract (lf:module/adapter@0.1.0). A module that fills a role offers that role's contract instead."
        );
    }

    #[test]
    fn a_plain_module_agrees_with_the_adapter_contract_or_none_and_not_with_a_roles() {
        assert_eq!(agrees(PLAIN, &Offered::Adapter("lf:module/adapter@0.1.0".into())), Ok(()));
        assert_eq!(agrees(PLAIN, &Offered::Nothing), Ok(()), "bytes the kit built before roles existed");
        let refused = agrees(PLAIN, &Offered::Role { slot: Slot::Limiter, export: "lf:module/limiter@0.1.0".into() }).unwrap_err();
        assert_eq!(refused.code, "MODULE_CONTRACT_MISMATCH");
        assert_eq!(
            refused.message,
            "@lf/postgres says it is an adapter or a plugin, but its file offers the limiter role's contract (lf:module/limiter@0.1.0). Its package's lf.role says which role a module fills."
        );
    }

    #[test]
    fn a_file_offering_more_than_one_contract_agrees_with_no_manifest() {
        let several = Offered::Several(exports(&["lf:module/limiter@0.1.0", "lf:module/adapter@0.1.0"]));
        for agreeing in [LIMITER, PLAIN] {
            let written = agreeing.written;
            let refused = agrees(agreeing, &several).unwrap_err();
            assert_eq!(refused.code, "MODULE_CONTRACT_MISMATCH");
            assert_eq!(refused.message, format!("{written}'s file offers more than one contract (lf:module/limiter@0.1.0, lf:module/adapter@0.1.0); a module offers one."));
        }
    }

    /// limiter=@lf/postgres (role-modules/limiter-postgres), as its folder and built file say.
    #[cfg(feature = "wasm")]
    #[test]
    fn the_postgres_limiter_module_offers_the_limiter_contract_imports_the_connection_and_agrees_with_its_package() {
        let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../role-modules/limiter-postgres");
        let wasm = folder.join("dist/limiter-postgres.wasm");
        let bytes = std::fs::read(&wasm).unwrap_or_else(|e| panic!("{} is not built (`corepack pnpm build:component` in role-modules/limiter-postgres): {e}", wasm.display()));
        let module = crate::publish_cmd::read_module_folder(&folder).unwrap();
        assert_eq!((module.name.as_str(), module.role, module.written()), ("@lf/postgres", Some(Slot::Limiter), "limiter=@lf/postgres".to_string()));

        let exports = module_component::exports_of(&bytes, None).unwrap();
        assert_eq!(offered(&exports), Offered::Role { slot: Slot::Limiter, export: "lf:module/limiter@0.1.0".into() });
        assert_eq!(module_component::capabilities_of(&bytes, None).unwrap(), module_component::Capabilities { call_handle: false, connect: true, models: false, files: false });
        let written = module.written();
        assert_eq!(component_agrees(&bytes, Declaring { written: &written, role: module.role, declared: &module.capabilities }), Ok(()));
    }

    #[test]
    fn offered_reads_the_export_of_the_ocr_wake_and_files_roles_as_that_role() {
        for (slot, export) in [(Slot::Ocr, "lf:module/ocr@0.1.0"), (Slot::Wake, "lf:module/wake@0.1.0"), (Slot::Files, "lf:module/files@0.1.0")] {
            assert_eq!(slot.export(), export);
            assert_eq!(offered(&exports(&[export, "wasi:cli/run@0.2.0"])), Offered::Role { slot, export: export.into() });
        }
        assert!(matches!(offered(&exports(&["lf:module/ocr@0.2.0"])), Offered::Nothing), "another version is not this contract");
        assert!(matches!(offered(&exports(&["lf:module/ocr@0.1.0", "lf:module/files@0.1.0"])), Offered::Several(_)));
    }

    #[test]
    fn the_new_roles_contracts_hold_their_deadlines_and_the_ocr_and_files_roles_run() {
        assert_eq!((OCR.slot, OCR.call_deadline), (Slot::Ocr, Duration::from_secs(600)));
        assert_eq!((WAKE.slot, WAKE.call_deadline), (Slot::Wake, Duration::from_secs(30)));
        assert_eq!((FILES.slot, FILES.call_deadline), (Slot::Files, Duration::from_secs(120)));
        // Nothing sets the process's overrides in this test binary, so the deadline is the contract's own.
        assert_eq!((OCR.deadline(), WAKE.deadline(), FILES.deadline()), (Duration::from_secs(600), Duration::from_secs(30), Duration::from_secs(120)));
        assert_eq!(FILES.wait(), Duration::from_secs(125));
        assert!(runs(Slot::Ocr).is_some() && runs(Slot::Files).is_some());
        assert!(runs(Slot::Wake).is_none(), "the wake role is not run until a later task puts it in RUNS");
    }

    fn reading<'a>(set: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
        move |var| set.iter().find(|(name, _)| *name == var).map(|(_, value)| value.to_string())
    }

    #[test]
    fn each_role_deadline_override_is_read_and_unset_ones_are_left() {
        let set = overrides_of(&reading(&[(OCR_DEADLINE_ENV, "900000"), (WAKE_DEADLINE_ENV, " 5000 "), (FILES_DEADLINE_ENV, "1")])).unwrap();
        assert_eq!(set, Overrides { ocr: Some(900_000), wake: Some(5_000), files: Some(1), file_max_bytes: None, ..Overrides::default() });
        assert_eq!(overrides_of(&reading(&[])).unwrap(), Overrides::default());
        assert_eq!(overrides_of(&reading(&[(WAKE_DEADLINE_ENV, "7000")])).unwrap(), Overrides { wake: Some(7_000), ..Overrides::default() });
    }

    #[test]
    fn a_role_deadline_override_that_is_not_a_positive_whole_number_refuses_the_start_by_its_name() {
        for var in [OCR_DEADLINE_ENV, WAKE_DEADLINE_ENV, FILES_DEADLINE_ENV, FILE_MAX_BYTES_ENV].into_iter().chain(CALLS_IN_FLIGHT_ENVS) {
            for bad in ["0", "-5", "ten", "1.5", "30s"] {
                let refused = overrides_of(&reading(&[(var, bad)])).unwrap_err();
                assert!(refused.starts_with(&format!("{var}=\"{bad}\" is not a positive whole number.")), "{refused}");
                assert!(refused.ends_with("or leave it unset for the default."), "{refused}");
            }
        }
    }

    #[test]
    fn the_file_cap_is_read_and_an_unset_one_is_left() {
        assert_eq!(overrides_of(&reading(&[(FILE_MAX_BYTES_ENV, " 1048576 ")])).unwrap().file_max_bytes, Some(1_048_576));
        assert_eq!(overrides_of(&reading(&[(FILE_MAX_BYTES_ENV, "")])).unwrap().file_max_bytes, None);
        assert_eq!(DEFAULT_FILE_MAX_BYTES, 16_777_216);
    }

    #[test]
    fn every_role_variable_is_listed_as_one_the_kit_gives_no_verdict_under() {
        // The constants are read from this file's own text: a variable added here and not in BRIDGE_ENVS is found.
        let defined: Vec<&str> = include_str!("role_contract.rs")
            .lines()
            .map(str::trim_start)
            .filter(|line| line.starts_with("pub const ") && line.contains(": &str = \"LF_ROLE_"))
            .filter_map(|line| line.split('"').nth(1))
            .collect();
        assert!(defined.len() >= 16, "the walk found only {defined:?}");
        for name in defined {
            assert!(BRIDGE_ENVS.contains(&name), "{name} is read by role_contract.rs and is not in BRIDGE_ENVS");
        }
        let mut listed = BRIDGE_ENVS.to_vec();
        listed.sort_unstable();
        listed.dedup();
        assert_eq!(listed.len(), BRIDGE_ENVS.len(), "a variable is listed twice");
    }

    const CALLS_IN_FLIGHT_ENVS: [&str; 6] = [
        OCR_CALLS_IN_FLIGHT_ENV,
        FILES_CALLS_IN_FLIGHT_ENV,
        MODELS_CALLS_IN_FLIGHT_ENV,
        JUDGE_CALLS_IN_FLIGHT_ENV,
        LIMITER_CALLS_IN_FLIGHT_ENV,
        WAKE_CALLS_IN_FLIGHT_ENV,
    ];

    #[test]
    fn only_the_roles_that_carry_file_bytes_have_a_bound_on_calls_in_flight_by_default() {
        // Nothing sets the process's overrides in this test binary, so each role runs on its contract's own number.
        assert_eq!((super::OCR.calls_at_once(), super::FILES.calls_at_once()), (Some(8), Some(8)));
        assert_eq!((super::MODELS.calls_at_once(), super::JUDGE.calls_at_once(), super::LIMITER.calls_at_once(), super::WAKE.calls_at_once()), (None, None, None, None));
    }

    #[test]
    fn each_roles_calls_in_flight_override_is_read_and_an_unset_or_empty_one_is_left() {
        let read = |var: &str| overrides_of(&reading(&[(var, " 3 ")])).unwrap();
        assert_eq!(read(OCR_CALLS_IN_FLIGHT_ENV), Overrides { ocr_calls: Some(3), ..Overrides::default() });
        assert_eq!(read(FILES_CALLS_IN_FLIGHT_ENV), Overrides { files_calls: Some(3), ..Overrides::default() });
        assert_eq!(read(MODELS_CALLS_IN_FLIGHT_ENV), Overrides { models_calls: Some(3), ..Overrides::default() });
        assert_eq!(read(JUDGE_CALLS_IN_FLIGHT_ENV), Overrides { judge_calls: Some(3), ..Overrides::default() });
        assert_eq!(read(LIMITER_CALLS_IN_FLIGHT_ENV), Overrides { limiter_calls: Some(3), ..Overrides::default() });
        assert_eq!(read(WAKE_CALLS_IN_FLIGHT_ENV), Overrides { wake_calls: Some(3), ..Overrides::default() });
        for var in CALLS_IN_FLIGHT_ENVS {
            assert_eq!(overrides_of(&reading(&[(var, "")])).unwrap(), Overrides::default(), "{var}");
        }
    }

    const CALLS_WAITING_ENVS: [&str; 6] = [
        OCR_CALLS_WAITING_ENV,
        FILES_CALLS_WAITING_ENV,
        MODELS_CALLS_WAITING_ENV,
        JUDGE_CALLS_WAITING_ENV,
        LIMITER_CALLS_WAITING_ENV,
        WAKE_CALLS_WAITING_ENV,
    ];

    #[test]
    fn only_the_roles_that_carry_file_bytes_have_a_bound_on_calls_waiting_by_default() {
        assert_eq!((super::OCR.calls_waiting(), super::FILES.calls_waiting()), (Some(32), Some(32)));
        assert_eq!((super::MODELS.calls_waiting(), super::JUDGE.calls_waiting(), super::LIMITER.calls_waiting(), super::WAKE.calls_waiting()), (None, None, None, None));
    }

    #[test]
    fn each_roles_calls_waiting_override_is_read_for_that_role_alone_and_an_unset_or_empty_one_is_left() {
        let read = |var: &str| overrides_of(&reading(&[(var, " 3 ")])).unwrap();
        assert_eq!(read(OCR_CALLS_WAITING_ENV), Overrides { ocr_waiting: Some(3), ..Overrides::default() });
        assert_eq!(read(FILES_CALLS_WAITING_ENV), Overrides { files_waiting: Some(3), ..Overrides::default() });
        assert_eq!(read(MODELS_CALLS_WAITING_ENV), Overrides { models_waiting: Some(3), ..Overrides::default() });
        assert_eq!(read(JUDGE_CALLS_WAITING_ENV), Overrides { judge_waiting: Some(3), ..Overrides::default() });
        assert_eq!(read(LIMITER_CALLS_WAITING_ENV), Overrides { limiter_waiting: Some(3), ..Overrides::default() });
        assert_eq!(read(WAKE_CALLS_WAITING_ENV), Overrides { wake_waiting: Some(3), ..Overrides::default() });
        for var in CALLS_WAITING_ENVS {
            assert_eq!(overrides_of(&reading(&[(var, "")])).unwrap(), Overrides::default(), "{var}");
        }
    }

    #[test]
    fn a_calls_waiting_override_that_is_not_a_positive_whole_number_refuses_the_start_by_its_name() {
        for var in CALLS_WAITING_ENVS {
            for bad in ["0", "-5", "ten", "1.5", "30s"] {
                let refused = overrides_of(&reading(&[(var, bad)])).unwrap_err();
                assert!(refused.starts_with(&format!("{var}=\"{bad}\" is not a positive whole number.")), "{refused}");
            }
        }
    }

    #[test]
    fn an_override_sets_the_bound_of_its_own_role_and_no_other() {
        let roles = [&super::OCR, &super::FILES, &super::MODELS, &super::JUDGE, &super::LIMITER, &super::WAKE];
        let bounds = |set: Overrides| roles.map(|role| (role.calls_at_once_under(set), role.calls_waiting_under(set)));
        let defaults = bounds(Overrides::default());
        for (at, (in_flight_var, waiting_var)) in CALLS_IN_FLIGHT_ENVS.into_iter().zip(CALLS_WAITING_ENVS).enumerate() {
            let set = overrides_of(&reading(&[(in_flight_var, "3"), (waiting_var, "5")])).unwrap();
            for (other, (now, before)) in bounds(set).into_iter().zip(defaults).enumerate() {
                let expected = if other == at { (Some(3), Some(5)) } else { before };
                assert_eq!(now, expected, "{in_flight_var} and {waiting_var} set, the {} role", roles[other].slot.name());
            }
        }
    }

    #[test]
    fn this_release_runs_installed_modules_in_the_limiter_models_judge_and_ocr_roles() {
        assert_eq!(runs(Slot::Limiter).map(|c| c.call_deadline), Some(Duration::from_secs(30)));
        // A model call may stream for minutes: ten minutes, the limit the client listen-fire had built in kept.
        assert_eq!(runs(Slot::Models).map(|c| c.call_deadline), Some(Duration::from_secs(600)));
        assert_eq!(MODELS.host_waits(), Duration::from_secs(605));
        // The judge waits on one model call: past the host's wait for it, and its margin.
        assert_eq!(runs(Slot::Judge).map(|c| c.call_deadline), Some(Duration::from_secs(610)));
        assert_eq!(JUDGE.host_waits(), Duration::from_secs(615));
        assert_eq!(runs(Slot::Ocr).map(|c| c.call_deadline), Some(Duration::from_secs(600)));
        assert_eq!(runs(Slot::Files).map(|c| c.call_deadline), Some(Duration::from_secs(120)));
        assert!(runs(Slot::Wake).is_none());
        assert_eq!(runs_in_words(), "the limiter, models, judge, ocr and files roles");
        assert_eq!(
            role_not_supported(&parsed("wake=@lf/cloud-tasks"), Doing::Run).message,
            "wake=@lf/cloud-tasks fills the wake role. This release of listen-fire can run an installed module that fills a role only in the limiter, models, judge, ocr and files roles."
        );
        assert_eq!(
            role_not_supported(&parsed("store=@lf/pg"), Doing::Publish).message,
            "store=@lf/pg fills the store role. This release of listen-fire can publish an installed module that fills a role only in the limiter, models, judge, ocr and files roles."
        );
    }
}
