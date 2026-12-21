//! What `listen-fire modules test` was given (crate::module_argument): a module's name, or its folder.

use std::path::Path;

use serde_json::Value;

use super::facts::{facts_in, facts_of, Declared, Facts};
use super::Stop;
use crate::installed::escaped;
use crate::module_argument::{given, module_in_folder, unresolved, FolderModule, Given};
use crate::module_name::{role_not_supported, Doing, ModuleName};

/// What the kit adds to the refusal of a module whose role it does not test.
const KIT_CANNOT_TEST: &str = " listen-fire modules test cannot test it, so it cannot be listed yet; the kit tests a module that fills one of those roles.";

/// The module's facts. An argument the kit cannot test is a wrong use of it, so its refusal is the kit's own error;
/// facts that are not valid are the module's failure, as they are for a module tested by name.
pub fn facts_of_argument(argument: &str) -> Result<Facts, Stop> {
    match given(argument) {
        Given::Name(name) => {
            refused_by_name(name).map_err(Stop::Kit)?;
            let folder = crate::externals::release_module(name).ok_or_else(|| Stop::Kit(no_such_module(name)))?;
            // The commands the kit runs work in a project of their own, so they are told the folder whole.
            let whole = std::path::absolute(&folder).map_err(|e| Stop::Kit(unresolved(Path::new(&folder), &e)))?;
            Ok(facts_in(name, &whole)?)
        }
        Given::Folder(folder) => {
            // The kit runs the file publish would send; a module that declares none is served from its source, as a bundled one is.
            let module = module_in_folder(folder).map_err(Stop::Kit)?;
            if let Some(role) = module.role {
                role_taken(&module, role).map_err(Stop::Kit)?;
            }
            let FolderModule { name, package, folder: whole, .. } = module;
            Ok(facts_of(Declared { module: &name, folder: &whole, package: &Value::Object(package) })?)
        }
    }
}

/// A module that fills a role this release runs is tested as the host reaches it: as an installed module, which publish's reading
/// of its folder makes it (a version, a built file). One that fills any other role is refused as this release refuses to run it.
fn role_taken(module: &FolderModule, role: crate::core::Slot) -> Result<(), String> {
    if crate::role_contract::runs(role).is_none() {
        return Err(format!("{}{KIT_CANNOT_TEST}", role_not_supported(&module.written()?, Doing::Run)));
    }
    crate::publish_cmd::read_module_folder(&module.folder).map(|_| ()).map_err(|refusal| refusal.message)
}

/// Asked before the release's folder is looked at. The kit tests by name only the release's own
/// modules, so a built in part is never one of them, a name a built in part had before 0.18 is not
/// taken as the release's package of that name, and no module that fills a role comes with the release.
fn refused_by_name(name: &str) -> Result<(), String> {
    if let Some(old) = crate::core::retired(name) {
        return Err(old.in_kit());
    }
    match ModuleName::parse(name) {
        Ok(written) if written.is_builtin() => Err(format!(
            "{} is built into listen-fire and has no test kit facts to run. modules test takes a module that comes with this listen-fire, or a module's folder.",
            escaped(name)
        )),
        Ok(written) if written.role.is_some_and(|role| crate::role_contract::runs(role).is_none()) => Err(format!("{}{KIT_CANNOT_TEST}", role_not_supported(&written, Doing::Run))),
        Ok(written) if written.role.is_some() => Err(format!(
            "{} is read as a module's name, since it holds =. No module that fills a role comes with this listen-fire. To test a module that fills a role, give its folder.",
            escaped(name)
        )),
        Ok(_) | Err(_) => Ok(()),
    }
}

fn no_such_module(name: &str) -> String {
    format!("{} is read as a module's name, since it starts with @. No module of that name comes with this listen-fire. To test a module in a folder, give the folder. A folder whose path starts with @ is given with ./ in front.", escaped(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Folder(std::path::PathBuf);

    impl std::ops::Deref for Folder {
        type Target = std::path::PathBuf;
        fn deref(&self) -> &std::path::PathBuf {
            &self.0
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    const KIT: &str = r#""kit": { "fake": ["true"], "credential": { "answers": [] } }"#;

    fn folder_with(package: Option<&str>) -> Folder {
        let dir = Folder(std::env::temp_dir().join(format!("lf-kit-given-{}", uuid::Uuid::new_v4())));
        std::fs::create_dir_all(&*dir).unwrap();
        if let Some(package) = package {
            std::fs::write(dir.join("package.json"), package).unwrap();
        }
        dir
    }

    fn kit_error(argument: &str) -> String {
        match facts_of_argument(argument) {
            Err(Stop::Kit(why)) => why,
            Err(Stop::Module(why)) => panic!("the module's failure, not the kit's own error: {why}"),
            Ok(facts) => panic!("{argument} was taken, as {}", facts.module),
        }
    }

    #[test]
    fn a_name_that_does_not_come_with_this_listen_fire_is_refused_and_told_to_give_the_folder() {
        assert_eq!(
            kit_error("@acme/weather"),
            "@acme/weather is read as a module's name, since it starts with @. No module of that name comes with this listen-fire. To test a module in a folder, give the folder. A folder whose path starts with @ is given with ./ in front."
        );
    }

    #[test]
    fn an_old_built_in_name_is_refused_with_the_new_one_and_no_claim_about_an_installed_adapter_before_the_release_folder_is_read() {
        assert_eq!(
            kit_error("@lf/sqlite-store"),
            "@lf/sqlite-store was the name of the built in store part before listen-fire 0.18, which is now store=@builtin/sqlite; a built in part has no test kit facts to run. modules test does not test an adapter installed in a project by its name: to test one, give its folder. (BUILTIN_NAME_RETIRED)"
        );
    }

    #[test]
    fn a_built_in_part_is_refused_as_built_in_and_named_as_written() {
        for written in ["store=@builtin/sqlite", "@builtin/sqlite"] {
            assert_eq!(
                kit_error(written),
                format!("{written} is built into listen-fire and has no test kit facts to run. modules test takes a module that comes with this listen-fire, or a module's folder.")
            );
        }
    }

    #[test]
    fn a_module_that_fills_a_role_runs_and_one_that_fills_wake_is_refused_with_its_code() {
        let role_folder = |role: &str| {
            let dir = folder_with(Some(&format!(r#"{{ "version": "1.0.0", "lf": {{ "name": "@acme/echo", "role": "{role}", "component": "echo.wasm", "kit": {{ }} }} }}"#)));
            std::fs::write(dir.join("echo.wasm"), b"built").unwrap();
            dir
        };
        let limiter = role_folder("limiter");
        let facts = facts_of_argument(&limiter.display().to_string()).unwrap_or_else(|_| panic!("the limiter's folder was refused"));
        assert_eq!((facts.module.as_str(), facts.role), ("@acme/echo", Some(crate::core::Slot::Limiter)));
        let wake = role_folder("wake");
        assert_eq!(
            kit_error(&wake.display().to_string()),
            "wake=@acme/echo fills the wake role. This release of listen-fire can run an installed module that fills a role only in the limiter, models, judge, ocr and files roles. (MODULE_ROLE_NOT_SUPPORTED) listen-fire modules test cannot test it, so it cannot be listed yet; the kit tests a module that fills one of those roles."
        );
        assert_eq!(
            kit_error("wake=@lf/cloud-tasks"),
            "wake=@lf/cloud-tasks fills the wake role. This release of listen-fire can run an installed module that fills a role only in the limiter, models, judge, ocr and files roles. (MODULE_ROLE_NOT_SUPPORTED) listen-fire modules test cannot test it, so it cannot be listed yet; the kit tests a module that fills one of those roles."
        );
        assert_eq!(
            kit_error("limiter=@lf/postgres"),
            "limiter=@lf/postgres is read as a module's name, since it holds =. No module that fills a role comes with this listen-fire. To test a module that fills a role, give its folder."
        );
        let unversioned = folder_with(Some(r#"{ "lf": { "name": "@acme/echo", "role": "models", "component": "echo.wasm", "kit": { "fake": ["true"] } } }"#));
        std::fs::write(unversioned.join("echo.wasm"), b"built").unwrap();
        assert!(kit_error(&unversioned.display().to_string()).ends_with("package.json gives no version, which cannot be a registry tag that listen-fire add reads. Give a version such as 0.14.0, with nothing after \"+\"."));
    }

    #[test]
    fn an_argument_that_is_not_a_folder_is_refused() {
        let dir = folder_with(Some("{}"));
        let file = dir.join("package.json");
        assert_eq!(kit_error(&file.display().to_string()), format!("{}/package.json is not a folder. Give the folder that holds the module's package.json.", dir.display()));
        let missing = dir.join("nowhere");
        assert_eq!(kit_error(&missing.display().to_string()), format!("there is no folder at {}/nowhere. Give the folder that holds the module's package.json.", dir.display()));
    }

    #[test]
    fn a_folder_publish_refuses_is_refused_in_publish_s_words() {
        let at = |dir: &Folder| dir.display().to_string();
        let empty = folder_with(None);
        assert_eq!(kit_error(&at(&empty)), format!("{}/package.json cannot be read: it is not there.", at(&empty)));
        let unnamed = folder_with(Some(&format!("{{ \"lf\": {{ {KIT} }} }}")));
        assert_eq!(
            kit_error(&at(&unnamed)),
            format!("{}/package.json has no lf.name. Add the name programs connect the module by, such as \"lf\": {{ \"name\": \"@lf/airtable\" }}.", at(&unnamed))
        );
        let misnamed = folder_with(Some(&format!("{{ \"lf\": {{ \"name\": \"Weather\", {KIT} }} }}")));
        assert_eq!(kit_error(&at(&misnamed)), "\"Weather\" is not a module name. A module name is @scope/name, in lower case letters, digits, \"-\", \"_\" and \".\".");
        let unbuilt = folder_with(Some(&format!("{{ \"lf\": {{ \"name\": \"@acme/weather\", \"component\": \"dist/weather.wasm\", {KIT} }} }}")));
        assert_eq!(kit_error(&at(&unbuilt)), format!("{}/dist/weather.wasm is not built. Build the module first, with lf-build-component from the module kit.", at(&unbuilt)));
        let outside = folder_with(Some(&format!("{{ \"lf\": {{ \"name\": \"@acme/weather\", \"component\": \"../weather.wasm\", {KIT} }} }}")));
        assert_eq!(kit_error(&at(&outside)), format!("{}/package.json gives lf.component \"../weather.wasm\". lf.component must name a file inside the module's folder.", at(&outside)));
    }

    #[test]
    fn a_package_json_that_is_a_link_is_refused_unread() {
        let elsewhere = folder_with(Some(&format!("{{ \"lf\": {{ \"name\": \"@acme/weather\", {KIT} }} }}")));
        let linked = folder_with(None);
        std::os::unix::fs::symlink(elsewhere.join("package.json"), linked.join("package.json")).unwrap();
        assert_eq!(kit_error(&linked.display().to_string()), format!("{}/package.json cannot be read: it is a link, and listen-fire publishes only a real file.", linked.display()));
    }

    #[test]
    fn a_folder_s_module_is_named_by_its_lf_name_whatever_the_folder_is_called() {
        let dir = folder_with(Some(&format!("{{ \"lf\": {{ \"name\": \"@acme/weather\", \"reaches\": [\"api.weather.invalid\"], {KIT} }} }}")));
        let facts = facts_of_argument(&dir.display().to_string()).unwrap_or_else(|_| panic!("the folder was refused"));
        assert_eq!(facts.module, "@acme/weather");
        assert_eq!(facts.folder, dir.canonicalize().unwrap());
        assert_eq!(facts.reaches, vec!["api.weather.invalid".to_string()]);
    }

    #[test]
    fn a_folder_s_module_with_no_kit_facts_is_the_module_s_failure() {
        let dir = folder_with(Some(r#"{ "lf": { "name": "@acme/weather" } }"#));
        match facts_of_argument(&dir.display().to_string()) {
            Err(Stop::Module(why)) => assert_eq!(why, format!("@acme/weather declares no test kit facts (lf.kit in {}/package.json)", dir.canonicalize().unwrap().display())),
            Err(Stop::Kit(why)) => panic!("the kit's own error: {why}"),
            Ok(_) => panic!("taken"),
        }
    }
}
