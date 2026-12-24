//! What a module's package declares it keeps (`"lf": { "capabilities": ["state"] }`), and the check
//! that its built component imports exactly that.

use crate::json::Js;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Capability {
    State,
    Connect,
    /// It asks the host's models role (`lf:module/host-models`): lent to an adapter, a plugin or a judge (crate::role_contract).
    Models,
    /// It moves files through the call's handle (`lf:module/call-files`).
    Files,
}

/// What `add` and `modules show` print for a module that declares `models`.
pub const MODELS_LINE: &str = "It may ask your models role for answers; each call is charged to the run.";

impl Capability {
    pub const LENT: [Capability; 4] = [Capability::State, Capability::Connect, Capability::Models, Capability::Files];

    pub fn name(self) -> &'static str {
        match self {
            Capability::State => "state",
            Capability::Connect => "connect",
            Capability::Models => "models",
            Capability::Files => "files",
        }
    }

    pub fn named(name: &str) -> Option<Capability> {
        Self::LENT.into_iter().find(|capability| capability.name() == name)
    }

    /// What a person is told, before a module of `form` is added or installed, that declaring this gets it. A
    /// component is lent each capability its kind may have, and limited as the lending says; a Node process is lent
    /// the models door alone (crate::externals::host_env), and no call carries it state or files (crate::protocol).
    pub fn line(self, form: Form) -> &'static str {
        match (form, self) {
            (_, Capability::Models) => MODELS_LINE,
            (Form::Component, Capability::State) => "It may keep data of its own between calls (module state).",
            (Form::Component, Capability::Connect) => "It may open connections, only to addresses you give it in its settings.",
            (Form::Component, Capability::Files) => "It may read the files a step hands it, and store files it fetches.",
            (Form::Node, Capability::State) => "It declares module state. listen-fire lends a Node module no state.",
            (Form::Node, Capability::Connect) => "It declares that it opens connections. listen-fire does not hold a Node module to the addresses in its settings.",
            (Form::Node, Capability::Files) => "It declares files. listen-fire lends a Node module no files.",
        }
    }
}

/// How a module runs, which decides what a capability it declares gets it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Form {
    /// A WebAssembly component, run inside listen-fire.
    Component,
    /// A Node program, started as a process of its own.
    Node,
}

fn lent_names() -> String {
    Capability::LENT.map(Capability::name).join(", ")
}

/// Why `name` (as it is to be shown) is no capability: the words a package's declaration and a modules list entry
/// share.
pub fn not_lent(name: &str) -> String {
    format!("names \"{name}\", which this listen-fire does not lend (it lends: {})", lent_names())
}

/// The capabilities `names` declare, in the order given and each once.
pub fn declared_names<'n>(names: impl IntoIterator<Item = &'n str>) -> Result<Vec<Capability>, String> {
    let mut declared = Vec::new();
    for name in names {
        let capability = Capability::named(name).ok_or_else(|| format!("lf.capabilities {}", not_lent(name)))?;
        if !declared.contains(&capability) {
            declared.push(capability);
        }
    }
    Ok(declared)
}

/// The capabilities a package's `lf` object declares; none when it says nothing.
pub fn declared(lf: Option<&Js>) -> Result<Vec<Capability>, String> {
    let Some(listed) = lf.and_then(|lf| lf.get("capabilities")) else {
        return Ok(Vec::new());
    };
    let items = listed.as_array().ok_or("lf.capabilities must be a list of names")?;
    let names = items.iter().map(|item| item.as_str().ok_or("lf.capabilities must be a list of names")).collect::<Result<Vec<_>, _>>()?;
    declared_names(names)
}

/// What a module's package declares of the capabilities lent per call: a capability it does not
/// declare is refused to every call, by name. Having the handle (a files component imports the scope
/// for the handle's type) never decides this.
#[cfg(feature = "wasm")]
pub fn declared_per_call(module: &str, declared: &[Capability]) -> module_component::Declared {
    use module_component::Declaration;
    let declaration = |capability: Capability| match declared.contains(&capability) {
        true => Declaration::Declared,
        false => Declaration::NotDeclared(format!("\"{module}\" does not declare {}, so it is lent none", capability.name())),
    };
    module_component::Declared { state: declaration(Capability::State), files: declaration(Capability::Files) }
}

#[cfg(feature = "wasm")]
pub struct Comparing<'a> {
    pub module: &'a str,
    pub declared: &'a [Capability],
    pub imported: module_component::Capabilities,
}

/// The package says what its component imports, or the module is refused.
#[cfg(feature = "wasm")]
pub fn compare(comparing: Comparing<'_>) -> Result<(), String> {
    let Comparing { module, declared, imported } = comparing;
    let imports: Vec<Capability> = Capability::LENT
        .into_iter()
        .filter(|capability| match capability {
            Capability::State => imported.call_handle && !imported.files,
            Capability::Connect => imported.connect,
            Capability::Models => imported.models,
            Capability::Files => imported.files,
        })
        .collect();
    let list = |capabilities: &[Capability]| capabilities.iter().map(|capability| capability.name()).collect::<Vec<_>>().join(", ");
    // A component that imports files imports `call-scope` for the handle's type, so its imports do
    // not say whether it keeps state: the declaration says.
    let agrees = Capability::LENT.iter().all(|capability| (*capability == Capability::State && imported.files) || declared.contains(capability) == imports.contains(capability));
    match agrees {
        true => Ok(()),
        false => Err(format!(
            "module \"{module}\" declares capabilities [{}] in its package, but its component imports [{}]: rebuild it with the module kit, or correct lf.capabilities",
            list(declared),
            list(&imports)
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lf(text: &str) -> Js {
        Js::parse(text.as_bytes()).unwrap()
    }

    #[test]
    fn a_package_that_says_nothing_declares_nothing() {
        assert_eq!(declared(None), Ok(vec![]));
        assert_eq!(declared(Some(&lf(r#"{"component":"x.wasm"}"#))), Ok(vec![]));
        assert_eq!(declared(Some(&lf(r#"{"capabilities":[]}"#))), Ok(vec![]));
    }

    #[test]
    fn every_capability_has_its_own_line_per_form_and_models_says_the_same_in_both() {
        for form in [Form::Component, Form::Node] {
            let lines: Vec<&str> = Capability::LENT.into_iter().map(|capability| capability.line(form)).collect();
            assert!(lines.iter().enumerate().all(|(at, line)| !line.is_empty() && !lines[..at].contains(line)), "{lines:?}");
            assert_eq!(Capability::Models.line(form), MODELS_LINE);
        }
        for capability in [Capability::State, Capability::Connect, Capability::Files] {
            assert_ne!(capability.line(Form::Component), capability.line(Form::Node), "{capability:?}");
        }
    }

    #[test]
    fn state_is_declared_by_name() {
        assert_eq!(declared(Some(&lf(r#"{"capabilities":["state"]}"#))), Ok(vec![Capability::State]));
    }

    #[test]
    fn connect_is_declared_by_name() {
        assert_eq!(declared_names(["connect", "state", "connect"]), Ok(vec![Capability::Connect, Capability::State]));
        assert_eq!(declared_names(["models"]), Ok(vec![Capability::Models]));
    }

    #[test]
    fn a_capability_this_release_does_not_lend_is_refused() {
        assert_eq!(declared(Some(&lf(r#"{"capabilities":["tools"]}"#))), Err("lf.capabilities names \"tools\", which this listen-fire does not lend (it lends: state, connect, models, files)".to_string()));
        assert!(declared(Some(&lf(r#"{"capabilities":"state"}"#))).is_err());
        assert!(declared(Some(&lf(r#"{"capabilities":[1]}"#))).is_err());
    }

    #[cfg(feature = "wasm")]
    #[test]
    fn a_declaration_that_differs_from_the_imports_names_the_module() {
        let compared = |declared: &[Capability], state| compare(Comparing { module: "@acme/keeper", declared, imported: module_component::Capabilities { call_handle: state, connect: false, models: false, files: false } });
        assert_eq!(
            compared(&[], true),
            Err("module \"@acme/keeper\" declares capabilities [] in its package, but its component imports [state]: rebuild it with the module kit, or correct lf.capabilities".to_string())
        );
        assert_eq!(
            compared(&[Capability::State], false),
            Err("module \"@acme/keeper\" declares capabilities [state] in its package, but its component imports []: rebuild it with the module kit, or correct lf.capabilities".to_string())
        );
        assert_eq!(compared(&[Capability::State], true), Ok(()));
        assert_eq!(compared(&[], false), Ok(()));
    }

    #[cfg(feature = "wasm")]
    #[test]
    fn only_a_declaration_of_state_lends_state_and_only_a_declaration_of_files_lends_files() {
        use module_component::Declaration;
        let filer = declared_per_call("@acme/filer", &[Capability::Files]);
        assert_eq!(filer.state, Declaration::NotDeclared("\"@acme/filer\" does not declare state, so it is lent none".to_string()));
        assert_eq!(filer.files, Declaration::Declared);
        let both = declared_per_call("@acme/filer", &[Capability::State, Capability::Files]);
        assert_eq!((both.state, both.files), (Declaration::Declared, Declaration::Declared));
        let keeper = declared_per_call("@acme/keeper", &[Capability::State]);
        assert_eq!(keeper.state, Declaration::Declared);
        assert_eq!(keeper.files, Declaration::NotDeclared("\"@acme/keeper\" does not declare files, so it is lent none".to_string()));
    }

    #[test]
    fn files_are_declared_by_name() {
        assert_eq!(declared(Some(&lf(r#"{"capabilities":["files"]}"#))), Ok(vec![Capability::Files]));
        assert_eq!(declared_names(["state", "files"]), Ok(vec![Capability::State, Capability::Files]));
    }

    #[cfg(feature = "wasm")]
    #[test]
    fn declared_files_are_compared_with_the_files_import() {
        let compared = |declared: &[Capability], state, files| compare(Comparing { module: "@acme/filer", declared, imported: module_component::Capabilities { call_handle: state, connect: false, models: false, files } });
        assert_eq!(
            compared(&[Capability::Files], false, false),
            Err("module \"@acme/filer\" declares capabilities [files] in its package, but its component imports []: rebuild it with the module kit, or correct lf.capabilities".to_string())
        );
        assert_eq!(
            compared(&[], true, true),
            Err("module \"@acme/filer\" declares capabilities [] in its package, but its component imports [files]: rebuild it with the module kit, or correct lf.capabilities".to_string())
        );
        // Imports the handle's type either way, so files alone and state with files both agree.
        assert_eq!(compared(&[Capability::Files], true, true), Ok(()));
        assert_eq!(compared(&[Capability::State, Capability::Files], true, true), Ok(()));
    }

    #[cfg(feature = "wasm")]
    #[test]
    fn a_declared_connection_is_compared_with_the_net_import() {
        let compared = |declared: &[Capability], connect| compare(Comparing { module: "limiter=@lf/postgres", declared, imported: module_component::Capabilities { call_handle: false, connect, models: false, files: false } });
        assert_eq!(compared(&[Capability::Connect], true), Ok(()));
        assert_eq!(
            compared(&[], true),
            Err("module \"limiter=@lf/postgres\" declares capabilities [] in its package, but its component imports [connect]: rebuild it with the module kit, or correct lf.capabilities".to_string())
        );
        assert_eq!(
            compared(&[Capability::Connect], false),
            Err("module \"limiter=@lf/postgres\" declares capabilities [connect] in its package, but its component imports []: rebuild it with the module kit, or correct lf.capabilities".to_string())
        );
    }
}
