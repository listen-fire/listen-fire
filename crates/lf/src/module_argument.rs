//! What a command that takes a module was given: an argument that reads as a module's name
//! (`@scope/name`, or `role=@scope/name`) is a name, and any other argument is the module's folder. `modules test` and
//! `modules show` both take either, and read a folder here, by `modules publish`'s reader.

use std::path::Path;

#[derive(Debug, PartialEq)]
pub enum Given<'a> {
    Name(&'a str),
    Folder(&'a Path),
}

pub fn given(argument: &str) -> Given<'_> {
    if crate::module_name::ModuleName::parse(argument).is_ok() { Given::Name(argument) } else { Given::Folder(Path::new(argument)) }
}

#[cfg(feature = "kit")]
pub use folder::{module_in_folder, unresolved, FolderModule};

#[cfg(feature = "kit")]
mod folder {
    use std::path::{Path, PathBuf};

    use serde_json::{Map, Value};

    use crate::installed::escaped;
    use crate::publish_cmd::{component_file, read_named_folder, NamedFolder};

    /// A module's folder as its `package.json` states it, before it is given a version.
    pub struct FolderModule {
        pub name: String,
        pub package: Map<String, Value>,
        /// Whole: what reads it next may work in a folder of its own. A link on the way to the folder is the person's own.
        pub folder: PathBuf,
        /// The built file `lf.component` names; None for a module served from its source.
        pub component: Option<PathBuf>,
        /// `lf.role`: the role the module fills, which each command that takes a folder answers for itself.
        pub role: Option<crate::core::Slot>,
    }

    impl FolderModule {
        /// `role=@scope/name` for a module that fills a role, the plain name for any other.
        pub fn written(&self) -> Result<crate::module_name::ModuleName, String> {
            let name = crate::module_name::ModuleName::parse(&self.name).map_err(|refusal| refusal.message)?;
            Ok(crate::module_name::ModuleName { role: self.role, ..name })
        }
    }

    pub fn unresolved(folder: &Path, e: &std::io::Error) -> String {
        format!("cannot tell where {} is: {e}", escaped(&folder.display().to_string()))
    }

    /// Read by `modules publish`'s rules and refused in its words, but for its version: a module is tested and shown before it is given one.
    pub fn module_in_folder(folder: &Path) -> Result<FolderModule, String> {
        let shown = escaped(&folder.display().to_string());
        if !folder.exists() {
            return Err(format!("there is no folder at {shown}. Give the folder that holds the module's package.json."));
        }
        if !folder.is_dir() {
            return Err(format!("{shown} is not a folder. Give the folder that holds the module's package.json."));
        }
        let NamedFolder { package, name, role } = read_named_folder(folder).map_err(|refusal| refusal.message)?;
        let declared = package.get("lf").and_then(|lf| lf.get("component")).and_then(Value::as_str).map(str::to_string);
        if let Some(component) = &declared {
            component_file(folder, component).map_err(|refusal| refusal.message)?;
        }
        let whole = folder.canonicalize().map_err(|e| unresolved(folder, &e))?;
        let component = declared.map(|component| whole.join(component));
        Ok(FolderModule { name, package, folder: whole, component, role })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_argument_the_name_parser_reads_is_a_name_and_any_other_is_a_folder() {
        assert_eq!(given("@lf/airtable"), Given::Name("@lf/airtable"));
        assert_eq!(given("@acme/weather"), Given::Name("@acme/weather"));
        assert_eq!(given("./weather"), Given::Folder(Path::new("./weather")));
        assert_eq!(given("weather"), Given::Folder(Path::new("weather")));
        assert_eq!(given("/work/@acme/weather"), Given::Folder(Path::new("/work/@acme/weather")));
    }

    #[test]
    fn a_written_role_form_is_a_name_and_the_same_text_after_a_dot_slash_is_a_folder() {
        assert_eq!(given("limiter=@lf/postgres"), Given::Name("limiter=@lf/postgres"));
        assert_eq!(given("store=@builtin/sqlite"), Given::Name("store=@builtin/sqlite"));
        assert_eq!(given("./limiter=@lf/x"), Given::Folder(Path::new("./limiter=@lf/x")));
        assert_eq!(given("vision=@lf/x"), Given::Folder(Path::new("vision=@lf/x")));
    }
}
