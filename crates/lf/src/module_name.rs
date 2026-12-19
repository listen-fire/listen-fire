//! A module's written name, `[role=]@scope/name` (docs/contracts/module-lock.md):
//! the one reader every command, the lock, the folder walk and the modules list
//! go through. Shared cases in packages/engine-contracts/conformance/module-lock.json
//! pin it and its twin in packages/embed/installed_lock.ts.

use crate::core::Slot;
use crate::installed::{shown, Refusal};
use crate::module_source::Range;

/// The scope of the parts built into the binary; nothing installed may use it.
pub const BUILTIN_SCOPE: &str = "builtin";

/// `[role=]@scope/name`. The role comes only from the text before `=`; no name implies one.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct ModuleName {
    pub role: Option<Slot>,
    pub scope: String,
    pub system: String,
}

impl ModuleName {
    pub fn parse(text: &str) -> Result<ModuleName, Refusal> {
        Self::read(text).ok_or_else(|| invalid(text))
    }

    /// A written form followed by an optional `@range`, which starts at the first `@` after the `/`.
    pub fn with_range(text: &str) -> Result<(ModuleName, Option<&str>), Refusal> {
        let from = text.find('/').map_or(text.len(), |slash| slash + 1);
        let (subject, version) = match text[from..].find('@') {
            Some(at) => (&text[..from + at], Some(&text[from + at + 1..])),
            None => (text, None),
        };
        let name = Self::parse(subject).map_err(|refusal| if version.is_some() { invalid(text) } else { refusal })?;
        if let Some(version) = version {
            Range::parse(version).map_err(|message| Refusal { code: "MODULE_VERSION_INVALID", message })?;
        }
        Ok((name, version))
    }

    fn read(text: &str) -> Option<ModuleName> {
        let (role, name) = match text.split_once('=') {
            Some((word, name)) => (Some(Slot::of(word)?), name),
            None => (None, text),
        };
        let (scope, system) = name.strip_prefix('@')?.split_once('/')?;
        (is_name_part(scope) && is_name_part(system)).then(|| ModuleName { role, scope: scope.to_string(), system: system.to_string() })
    }

    pub fn name(&self) -> String {
        format!("@{}/{}", self.scope, self.system)
    }

    pub fn written(&self) -> String {
        match self.role {
            Some(role) => format!("{}={}", role.name(), self.name()),
            None => self.name(),
        }
    }

    /// The role leads so that the adapter `@lf/postgres` and `limiter=@lf/postgres`
    /// can sit in one project without their connections sharing an entry.
    pub fn entry_name(&self) -> String {
        let system: String = self.system.chars().map(|c| if c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' { c } else { '_' }).collect();
        match self.role {
            Some(role) => format!("{}_{system}", role.name()),
            None => system,
        }
    }

    /// The role sits on the scope folder, so the folder walk keeps reading two
    /// levels and a role module never shares a folder with the adapter of its name.
    pub fn folder(&self) -> (String, String) {
        let scope = format!("@{}", self.scope);
        match self.role {
            Some(role) => (format!("{}={scope}", role.name()), self.system.clone()),
            None => (scope, self.system.clone()),
        }
    }

    pub fn is_builtin(&self) -> bool {
        self.scope == BUILTIN_SCOPE
    }

    pub fn installable(&self) -> Result<(), Refusal> {
        if self.is_builtin() {
            return Err(Refusal {
                code: "MODULE_NAME_RESERVED",
                message: format!(
                    "{} is under @builtin/, which is kept for the parts built into listen-fire. A module that is published, added or installed takes another scope.",
                    shown(&self.written())
                ),
            });
        }
        Ok(())
    }
}

/// Text meant as a module's written name: it starts with `@` or holds `=`. One place decides, so a
/// mistyped name is refused as one rather than read as an address or a url.
pub fn is_meant_as_a_name(text: &str) -> bool {
    text.starts_with('@') || text.contains('=')
}

/// Text that begins as the reserved scope in any letter case, so a near miss is held to the name
/// grammar instead of passing for something else.
pub fn begins_in_builtin_scope(text: &str) -> bool {
    text.strip_prefix('@').and_then(|rest| rest.get(..BUILTIN_SCOPE.len())).is_some_and(|scope| scope.eq_ignore_ascii_case(BUILTIN_SCOPE))
}

/// What a module that fills a role is being asked to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Doing {
    Run,
    Publish,
}

/// A module that fills a role this release has no contract for (crate::role_contract::RUNS) is stored and named but not run or published.
/// One whose role does run is refused only by the commands that do not take a module that fills a role yet: saying this release
/// cannot run it would be false.
pub fn role_not_supported(module: &ModuleName, doing: Doing) -> Refusal {
    let verb = match doing {
        Doing::Run => "run",
        Doing::Publish => "publish",
    };
    let role = module.role.map_or_else(|| "a role".to_string(), |role| format!("the {} role", role.name()));
    let fills = format!("{} fills {role}.", shown(&module.written()));
    let message = match module.role.and_then(crate::role_contract::runs) {
        Some(_) => format!("{fills} This command does not work with a module that fills a role yet."),
        None => format!("{fills} This release of listen-fire can {verb} an installed module that fills a role only in {}.", crate::role_contract::runs_in_words()),
    };
    Refusal { code: "MODULE_ROLE_NOT_SUPPORTED", message }
}

pub fn invalid(text: &str) -> Refusal {
    let mut message = format!("\"{}\" is not a module name. A module name is @scope/name, in lower case letters, digits, \"-\", \"_\" and \".\".", shown(text));
    if text.contains('=') {
        let roles: Vec<&str> = Slot::ALL.iter().map(|s| s.name()).collect();
        message.push_str(&format!(" A module that fills a role is written role=@scope/name, with one of the roles {}.", roles.join(", ")));
    }
    Refusal { code: "MODULE_NAME_INVALID", message }
}

/// A top folder of `lf-modules/` that holds modules: `@…`, or `role=@…`. The scope's
/// own text is not judged, so a folder no lock could name is still walked, and warned
/// about or removed, rather than left unseen.
pub fn is_scope_folder(top: &str) -> bool {
    top.starts_with('@') || top.split_once('=').is_some_and(|(word, scope)| Slot::of(word).is_some() && scope.starts_with('@'))
}

/// One part of a module name, the scope or the name after it.
pub fn is_name_part(part: &str) -> bool {
    let edge = |c: Option<char>| c.is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit());
    edge(part.chars().next())
        && edge(part.chars().last())
        && part.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '_' | '.'))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    #[test]
    fn the_shared_name_cases_hold() {
        let table: Value = serde_json::from_str(include_str!("../../../packages/engine-contracts/conformance/module-lock.json")).unwrap();
        let mut differs = Vec::new();
        for case in table["names"].as_array().unwrap() {
            let input = case["input"].as_str().unwrap();
            match (ModuleName::parse(input), case["reads"].as_object()) {
                (Ok(name), Some(reads)) => {
                    let role = reads["role"].as_str();
                    if name.role.map(Slot::name) != role || name.name() != reads["name"].as_str().unwrap() {
                        differs.push(format!("{input:?}: read as {:?} {}", name.role, name.name()));
                    }
                    if name.installable().is_ok() != case["installable"].as_bool().unwrap() {
                        differs.push(format!("{input:?}: installable differs"));
                    }
                }
                (Err(_), None) => {}
                (Ok(_), None) => differs.push(format!("{input:?}: read, expected a refusal")),
                (Err(why), Some(_)) => differs.push(format!("{input:?}: refused ({why}), expected a read")),
            }
        }
        assert!(differs.is_empty(), "{}", differs.join("\n"));
    }

    #[test]
    fn a_version_follows_a_written_form() {
        assert_eq!(ModuleName::with_range("limiter=@lf/postgres@1.2").map(|(m, r)| (m.written(), r)), Ok(("limiter=@lf/postgres".into(), Some("1.2"))));
        assert_eq!(ModuleName::with_range("@lf/postgres@1.2").map(|(m, r)| (m.written(), r)), Ok(("@lf/postgres".into(), Some("1.2"))));
        assert_eq!(ModuleName::with_range("limiter=@lf/postgres").map(|(_, r)| r), Ok(None));
        assert_eq!(ModuleName::with_range("limiter=@lf/postgres@").unwrap_err().code, "MODULE_VERSION_INVALID");
        assert_eq!(ModuleName::with_range("limiter=@lf/postgres@x").unwrap_err().code, "MODULE_VERSION_INVALID");
        assert_eq!(ModuleName::with_range("ghcr.io/acme/crm@1.2").unwrap_err().code, "MODULE_NAME_INVALID");
    }

    #[test]
    fn the_parts_of_a_name_are_derived_from_the_two() {
        assert_eq!(ModuleName::parse("limiter=@lf/postgres").unwrap().entry_name(), "limiter_postgres");
        assert_eq!(ModuleName::parse("@lf/google-drive").unwrap().entry_name(), "google_drive");
        assert_eq!(ModuleName::parse("limiter=@lf/my-pg").unwrap().entry_name(), "limiter_my_pg");
        assert_eq!(ModuleName::parse("movements=@acme/git.v2").unwrap().entry_name(), "movements_git_v2");
        assert_eq!(ModuleName::parse("limiter=@lf/postgres").unwrap().folder(), ("limiter=@lf".into(), "postgres".into()));
        assert_eq!(ModuleName::parse("@lf/postgres").unwrap().folder(), ("@lf".into(), "postgres".into()));
        assert!(ModuleName::parse("@builtin/sqlite").unwrap().is_builtin());
    }

    #[test]
    fn a_refusal_of_a_written_role_says_how_a_role_is_written() {
        assert!(ModuleName::parse("vision=@lf/x").unwrap_err().message.contains("A module that fills a role is written role=@scope/name"));
        assert!(!ModuleName::parse("airtable").unwrap_err().message.contains("fills a role"));
        assert_eq!(ModuleName::parse("store=@builtin/sqlite").unwrap().installable().unwrap_err().code, "MODULE_NAME_RESERVED");
    }

    #[test]
    fn text_is_meant_as_a_name_when_it_starts_with_an_at_sign_or_holds_an_equals_sign() {
        assert!(is_meant_as_a_name("@lf/x") && is_meant_as_a_name("store=x") && is_meant_as_a_name("@"));
        assert!(!is_meant_as_a_name("ghcr.io/acme/crm") && !is_meant_as_a_name("airtable") && !is_meant_as_a_name("＠lf/x"));
    }

    #[test]
    fn the_reserved_scope_is_found_in_any_letter_case_and_nowhere_else() {
        assert!(begins_in_builtin_scope("@builtin/x") && begins_in_builtin_scope("@BUILTIN/x") && begins_in_builtin_scope("@Builtin") && begins_in_builtin_scope("@builtinx/y"));
        assert!(!begins_in_builtin_scope("builtin/x") && !begins_in_builtin_scope("@built") && !begins_in_builtin_scope("@lf/builtin") && !begins_in_builtin_scope("@é"));
    }

    #[test]
    fn a_role_this_release_runs_is_refused_only_as_a_command_that_does_not_take_it_yet() {
        let refused = role_not_supported(&ModuleName::parse("limiter=@x/y").unwrap(), Doing::Run);
        assert_eq!(refused.code, "MODULE_ROLE_NOT_SUPPORTED");
        assert_eq!(refused.message, "limiter=@x/y fills the limiter role. This command does not work with a module that fills a role yet.");
        assert_eq!(role_not_supported(&ModuleName::parse("limiter=@x/y").unwrap(), Doing::Publish).message, refused.message);
    }

    #[test]
    fn a_role_this_release_does_not_run_is_refused_naming_the_roles_it_runs() {
        let refused = role_not_supported(&ModuleName::parse("wake=@lf/cloud-tasks").unwrap(), Doing::Run);
        assert_eq!(refused.code, "MODULE_ROLE_NOT_SUPPORTED");
        assert_eq!(refused.message, "wake=@lf/cloud-tasks fills the wake role. This release of listen-fire can run an installed module that fills a role only in the limiter, models, judge, ocr and files roles.");
    }

    #[test]
    fn a_top_folder_is_a_scope_folder_when_it_is_a_scope_or_a_role_and_a_scope() {
        assert!(is_scope_folder("@lf") && is_scope_folder("limiter=@lf") && !is_scope_folder("vision=@lf") && !is_scope_folder(".partial-1") && !is_scope_folder("README"));
    }
}
