//! What `listen-fire modules test` was given: an argument that starts with `@` is a
//! module's name, and any other argument is the module's folder.

use std::path::Path;

use serde_json::Value;

use super::facts::{facts_in, facts_of, Declared, Facts};
use super::Stop;
use crate::installed::escaped;
use crate::publish_cmd::{component_file, read_named_folder, NamedFolder};

#[derive(Debug, PartialEq)]
pub enum Given<'a> {
    /// A module that comes with this listen-fire, which the gate and the bundled modules' own tests name.
    Name(&'a str),
    Folder(&'a Path),
}

pub fn given(argument: &str) -> Given<'_> {
    if argument.starts_with('@') { Given::Name(argument) } else { Given::Folder(Path::new(argument)) }
}

/// The module's facts. An argument the kit cannot test is a wrong use of it, so its refusal is the kit's own error;
/// facts that are not valid are the module's failure, as they are for a module tested by name.
pub fn facts_of_argument(argument: &str) -> Result<Facts, Stop> {
    match given(argument) {
        Given::Name(name) => {
            let folder = crate::externals::release_module(name).ok_or_else(|| Stop::Kit(no_such_module(name)))?;
            // The commands the kit runs work in a project of their own, so they are told the folder whole.
            let whole = std::path::absolute(&folder).map_err(|e| unresolved(Path::new(&folder), &e))?;
            Ok(facts_in(name, &whole)?)
        }
        Given::Folder(folder) => facts_in_folder(folder),
    }
}

fn no_such_module(name: &str) -> String {
    format!("{} is read as a module's name, since it starts with @. No module of that name comes with this listen-fire. To test a module in a folder, give the folder. A folder whose path starts with @ is given with ./ in front.", escaped(name))
}

fn unresolved(folder: &Path, e: &std::io::Error) -> Stop {
    Stop::Kit(format!("cannot tell where {} is: {e}", escaped(&folder.display().to_string())))
}

/// Read by `modules publish`'s rules, so a folder the kit takes is one publish takes, but for its version: a module is tested before it is given one.
fn facts_in_folder(folder: &Path) -> Result<Facts, Stop> {
    let shown = escaped(&folder.display().to_string());
    if !folder.exists() {
        return Err(Stop::Kit(format!("there is no folder at {shown}. Give the folder that holds the module's package.json.")));
    }
    if !folder.is_dir() {
        return Err(Stop::Kit(format!("{shown} is not a folder. Give the folder that holds the module's package.json.")));
    }
    let NamedFolder { package, name } = read_named_folder(folder).map_err(|refusal| Stop::Kit(refusal.message))?;
    // The kit runs the file publish would send; a module that declares none is served from its source, as a bundled one is.
    if let Some(component) = package.get("lf").and_then(|lf| lf.get("component")).and_then(Value::as_str) {
        component_file(folder, component).map_err(|refusal| Stop::Kit(refusal.message))?;
    }
    // The commands the kit runs work in a project of their own, so they are told the folder whole. A link on the way to the folder is the person's own.
    let whole = folder.canonicalize().map_err(|e| unresolved(folder, &e))?;
    Ok(facts_of(Declared { module: &name, folder: &whole, package: &Value::Object(package) })?)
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
    fn an_argument_that_starts_with_at_is_a_name_and_any_other_is_a_folder() {
        assert_eq!(given("@lf/airtable"), Given::Name("@lf/airtable"));
        assert_eq!(given("@acme/weather"), Given::Name("@acme/weather"));
        assert_eq!(given("./weather"), Given::Folder(Path::new("./weather")));
        assert_eq!(given("weather"), Given::Folder(Path::new("weather")));
        assert_eq!(given("/work/@acme/weather"), Given::Folder(Path::new("/work/@acme/weather")));
    }

    #[test]
    fn a_name_that_does_not_come_with_this_listen_fire_is_refused_and_told_to_give_the_folder() {
        assert_eq!(
            kit_error("@acme/weather"),
            "@acme/weather is read as a module's name, since it starts with @. No module of that name comes with this listen-fire. To test a module in a folder, give the folder. A folder whose path starts with @ is given with ./ in front."
        );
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
