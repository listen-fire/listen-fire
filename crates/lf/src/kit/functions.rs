//! A module that offers functions (a plugin module) rather than an adapter:
//! the kit runs the programs its author keeps in `lf.kit.calls`, holds that
//! each function it declares was called by one of them, and runs the trouble
//! passes only when it calls a vendor. One that calls no vendor has no fake,
//! and its trouble passes are reported as not applicable, never as passed.

use std::time::Duration;

use super::compare::NoRun;
use super::coverage::{Function, FunctionCoverage, ProgramRun};
use super::facts::{Facts, FAKE_REQUIRED};
use super::programs::{self, Refusals};
use super::report::{Covered, Report, RestsOn};
use super::tool::{self, Tool};
use super::{catalog_json, clean_pass, modules_show, report_path, reported, trouble_passes, KitOptions, Stop, Vendor};
use crate::json::Js;

/// Whether `modules show --json` says the module offers functions.
pub fn offers_functions(show: &Js) -> bool {
    show.get("kind").and_then(Js::as_str) == Some("plugin")
}

/// A delivery needs a door and a listen to take it, which a module that offers functions lacks: a declaration that would go unjudged is refused by name.
/// So is a filter or a list that never pages: the kit writes no read program for a module it tests by its functions.
fn refuse_declared_deliveries(facts: &Facts) -> Result<(), Stop> {
    if let Some(filter) = facts.filters.first() {
        return Err(Stop::Module(format!("lf.kit.where names {}, and the kit tests this module by its functions, so it writes no read program to narrow: take the declaration out", filter.type_name)));
    }
    if let Some(type_name) = facts.never_pages.first() {
        return Err(Stop::Module(format!("lf.kit.neverPages names {type_name}, and the kit tests this module by its functions, so it reads no list to judge for a second page: take the declaration out")));
    }
    match facts.deliveries.refused.first() {
        Some(delivery) => Err(Stop::Module(super::functions_take_no_delivery(&delivery.name))),
        None => Ok(()),
    }
}

pub(super) async fn tested_with_vendor(vendor: &Vendor<'_>, options: &KitOptions) -> Result<i32, Stop> {
    let bench = vendor.bench;
    let (facts, tool) = (bench.facts, bench.tool);
    refuse_declared_deliveries(facts)?;
    let programs = calls_in_place(tool, facts).await?;
    let declared = declared_functions(tool, &facts.module).await?;
    let mut runs = Vec::new();
    for program in programs {
        runs.push(bench.run(&program, None).await?);
    }
    let clean: Vec<&ProgramRun> = runs.iter().collect();
    // A function's answer is no write, so there is no refusal a module could declare for it.
    let refusals = Refusals::new();
    let mut passes = vec![clean_pass(facts, &clean, &refusals)];
    passes.extend(trouble_passes(bench, &clean, &refusals).await?);
    let (rests_on, messages) = super::vouched(vendor, &clean).await;
    let coverage = Covered::Functions(FunctionCoverage::of(&declared, &runs, &facts.calls.display().to_string()));
    reported(Report { module: facts.module.clone(), written_to: report_path(facts), rests_on, coverage, messages, passes, delivered: Vec::new(), refused: Vec::new(), used: super::credential_used(facts, &format!("{}{}", bench.proxy.url, vendor.fake_path)) }, options)
}

/// A module with no fake: it must offer functions, and none of them may call a vendor.
pub(super) async fn tested_without_vendor(facts: &Facts, options: &KitOptions) -> Result<i32, Stop> {
    refuse_declared_deliveries(facts)?;
    let tool = Tool::in_temp_project(facts)?;
    // Whether a module may lack a fake is known only from what it says it is, so the module is asked first, in a bare project: nothing is connected or added
    // before an adapter without its fake is told so.
    tool.init().await?;
    if !offers_functions(&modules_show(&tool, &facts.module).await?) {
        return Err(FAKE_REQUIRED.into());
    }
    tool::set_up_without_vendor(&tool, facts, &options.settings).await?;
    let programs = calls_in_place(&tool, facts).await?;
    let declared = declared_functions(&tool, &facts.module).await?;
    let mut runs = Vec::new();
    for program in programs {
        let result = tool::run_program(&tool, &program).await;
        if let Err(NoRun::Kit(why)) = result {
            return Err(Stop::Kit(why));
        }
        runs.push(ProgramRun { program, result, exchanges: Vec::new() });
    }
    let clean: Vec<&ProgramRun> = runs.iter().collect();
    let passes = vec![clean_pass(facts, &clean, &Refusals::new())];
    let coverage = Covered::Functions(FunctionCoverage::of(&declared, &runs, &facts.calls.display().to_string()));
    reported(Report { module: facts.module.clone(), written_to: report_path(facts), rests_on: RestsOn::NoVendor, coverage, messages: None, passes, delivered: Vec::new(), refused: Vec::new(), used: Vec::new() }, options)
}

/// The functions the module declares, as the kit's project's catalog has them: read once the programs that import the module are in place, since the catalog starts only the modules a program imports.
async fn declared_functions(tool: &Tool, module: &str) -> Result<Vec<Function>, Stop> {
    let (catalog, said) = catalog_json(tool).await?;
    let Some(Js::Obj(plugins)) = catalog.get("plugins") else { return Err(format!("listen-fire catalog: {}", tool.detail(&said)).into()) };
    let declared: Vec<Function> = plugins
        .iter()
        .filter(|(_, spec)| spec.get("package").and_then(Js::as_str) == Some(module))
        .map(|(key, spec)| Function { key: key.clone(), name: spec.get("name").and_then(Js::as_str).unwrap_or(key).to_string() })
        .collect();
    if declared.is_empty() {
        return Err(format!("the catalog has no function of {module}").into());
    }
    Ok(declared)
}

/// The author's programs from `lf.kit.calls`, in the project and checked; their names, to run.
async fn calls_in_place(tool: &Tool, facts: &Facts) -> Result<Vec<String>, Stop> {
    let folder = facts.calls.display().to_string();
    let found = programs::write_programs(&facts.calls)?;
    if found.is_empty() {
        return Err(format!("{} offers functions, and {folder} holds no program that calls them: add one (lf.kit.calls names the folder)", facts.module).into());
    }
    let movements = tool.dir().join("movements");
    for program in &found {
        let path = movements.join(format!("{}.mvt", program.function));
        std::fs::write(&path, &program.source).map_err(|e| Stop::Kit(format!("cannot write the program {}: {e}", program.function)))?;
    }
    let checked = tool.run(&["check"], &[], Duration::from_secs(120)).await?;
    if checked.code != 0 {
        return Err(format!("the programs from {folder} do not check:\n{}", tool.detail(&format!("{}{}", checked.out, checked.err))).into());
    }
    Ok(found.into_iter().map(|program| program.function).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_module_that_offers_functions_and_declares_a_delivery_to_refuse_is_told_by_name() {
        let dir = std::env::temp_dir().join(format!("lf-kit-functions-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let manifest = |deliveries: &str| format!(r#"{{ "lf": {{ "kit": {{ "fake": ["true"], "credential": {{ "answers": [] }}{deliveries} }} }} }}"#);
        std::fs::write(dir.join("package.json"), manifest(r#", "deliveries": { "webhookSecret": "s", "refused": { "bad_signature": { "fakeMakes": "bad_signature" } } }"#)).unwrap();
        let facts = super::super::facts::facts_in("@lf/x", &dir).unwrap();
        match refuse_declared_deliveries(&facts) {
            Err(Stop::Module(why)) => assert_eq!(why, "lf.kit.deliveries.refused names bad_signature, and the kit tests this module by its functions, which take no delivery: take the declaration out, or declare it on a module that receives deliveries"),
            other => panic!("a declared refusal on the functions path went unjudged: {other:?}"),
        }
        std::fs::write(dir.join("package.json"), manifest("")).unwrap();
        let none = super::super::facts::facts_in("@lf/x", &dir).unwrap();
        assert!(refuse_declared_deliveries(&none).is_ok());
        let _ = std::fs::remove_dir_all(dir);
    }
}
