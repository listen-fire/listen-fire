//! Which contract a module's file offers, read from the interfaces it exports, and the roles whose
//! installed modules this release runs. A module that fills a role exports one interface named for
//! its role (`lf:module/limiter@0.1.0`); an adapter or a plugin exports the adapter contract. The
//! export is compared whole, so a role is never worked out by reading part of a name.

use std::time::Duration;

use crate::core::Slot;
use crate::installed::{shown, Refusal};

pub const ROLE_INTERFACE_VERSION: &str = "0.1.0";

pub struct RoleContract {
    pub slot: Slot,
    pub call_deadline: Duration,
}

/// The limiter role's contract, which a limiter run as a process is held to as well.
pub const LIMITER: RoleContract = RoleContract { slot: Slot::Limiter, call_deadline: Duration::from_secs(30) };

/// The models role's contract: a model call streams for minutes, and a module's call ends at 600 seconds.
pub const MODELS: RoleContract = RoleContract { slot: Slot::Models, call_deadline: Duration::from_secs(600) };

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
pub const JUDGE: RoleContract = RoleContract { slot: Slot::Judge, call_deadline: after_deadline(MODELS.host_waits()) };

/// The roles whose installed modules this release runs.
pub const RUNS: &[RoleContract] = &[LIMITER, MODELS, JUDGE];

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
#[cfg(feature = "wasm")]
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
    let Declaring { written, role, declared } = declaring;
    let name = crate::module_name::ModuleName::parse(written).map(|module| module.name()).unwrap_or_else(|_| written.to_string());
    if let Some(exports) = exports {
        agrees(Agreeing { written, name: &name, role }, &offered(exports))?;
    }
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

/// Why a module that fills `role` (none: an adapter or a plugin) is not lent the models role; None for the
/// judge, the one role that asks it. The models role would ask itself. A limiter's calls hold the limiter's one
/// place in line while the model call it asked waits to be counted by that same limiter.
#[cfg(feature = "wasm")]
fn models_not_lent(role: Option<Slot>) -> Option<&'static str> {
    const ONLY_THE_JUDGE: &str = "which listen-fire lends only to a module that fills the judge role";
    let Some(role) = role else { return Some(ONLY_THE_JUDGE) };
    match role {
        Slot::Judge => None,
        Slot::Models => Some("which listen-fire does not lend to a module that fills the models role: it would ask itself"),
        Slot::Limiter | Slot::Store | Slot::Files | Slot::Browser | Slot::Wake | Slot::Ocr | Slot::Secrets | Slot::Movements => Some(ONLY_THE_JUDGE),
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
    fn only_a_judge_may_declare_the_capability_models() {
        let declaring = |written, role| offers_agree(Declaring { written, role, declared: &[crate::capabilities::Capability::Models] }, None).map_err(|refusal| refusal.to_string());
        assert_eq!(declaring("judge=@acme/asker", Some(Slot::Judge)), Ok(()));
        assert_eq!(
            declaring("models=@acme/asker", Some(Slot::Models)),
            Err("models=@acme/asker declares the capability models, which listen-fire does not lend to a module that fills the models role: it would ask itself. (MODULE_CAPABILITY_NOT_LENT)".to_owned())
        );
        assert_eq!(
            declaring("limiter=@acme/asker", Some(Slot::Limiter)),
            Err("limiter=@acme/asker declares the capability models, which listen-fire lends only to a module that fills the judge role. (MODULE_CAPABILITY_NOT_LENT)".to_owned())
        );
        assert_eq!(
            declaring("@acme/asker", None),
            Err("@acme/asker declares the capability models, which listen-fire lends only to a module that fills the judge role. (MODULE_CAPABILITY_NOT_LENT)".to_owned())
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
        let wasm = folder.join("limiter-postgres.wasm");
        let bytes = std::fs::read(&wasm).unwrap_or_else(|e| panic!("{} is not built (node role-modules/limiter-postgres/build.mjs): {e}", wasm.display()));
        let module = crate::publish_cmd::read_module_folder(&folder).unwrap();
        assert_eq!((module.name.as_str(), module.role, module.written()), ("@lf/postgres", Some(Slot::Limiter), "limiter=@lf/postgres".to_string()));

        let exports = module_component::exports_of(&bytes, None).unwrap();
        assert_eq!(offered(&exports), Offered::Role { slot: Slot::Limiter, export: "lf:module/limiter@0.1.0".into() });
        assert_eq!(module_component::capabilities_of(&bytes, None).unwrap(), module_component::Capabilities { call_handle: false, connect: true, models: false, files: false });
        let written = module.written();
        assert_eq!(component_agrees(&bytes, Declaring { written: &written, role: module.role, declared: &module.capabilities }), Ok(()));
    }

    #[test]
    fn this_release_runs_installed_modules_in_the_limiter_models_and_judge_roles() {
        assert_eq!(runs(Slot::Limiter).map(|c| c.call_deadline), Some(Duration::from_secs(30)));
        // A model call may stream for minutes: ten minutes, the limit the client listen-fire had built in kept.
        assert_eq!(runs(Slot::Models).map(|c| c.call_deadline), Some(Duration::from_secs(600)));
        assert_eq!(MODELS.host_waits(), Duration::from_secs(605));
        // The judge waits on one model call: past the host's wait for it, and its margin.
        assert_eq!(runs(Slot::Judge).map(|c| c.call_deadline), Some(Duration::from_secs(610)));
        assert_eq!(JUDGE.host_waits(), Duration::from_secs(615));
        assert!(runs(Slot::Ocr).is_none());
        assert_eq!(runs_in_words(), "the limiter, models and judge roles");
        assert_eq!(
            role_not_supported(&parsed("ocr=@lf/document-ai"), Doing::Run).message,
            "ocr=@lf/document-ai fills the ocr role. This release of listen-fire can run an installed module that fills a role only in the limiter, models and judge roles."
        );
        assert_eq!(
            role_not_supported(&parsed("store=@lf/pg"), Doing::Publish).message,
            "store=@lf/pg fills the store role. This release of listen-fire can publish an installed module that fills a role only in the limiter, models and judge roles."
        );
    }
}
