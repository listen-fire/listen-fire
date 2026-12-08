//! The module test kit: `listen-fire modules test <module>` runs a module against
//! its own fake vendor server and checks what it said and what it was told.

pub mod compare;
pub mod coverage;
pub mod description;
pub mod fake;
pub mod facts;
pub mod passes;
pub mod programs;
pub mod proxy;
pub mod report;
pub mod schema;
pub mod tool;

use std::time::Duration;

use coverage::{CleanRun, Coverage, ProgramRun};
use fake::start_fake;
use facts::Facts;
use programs::{ConnectLine, ReadPlan};
use proxy::{Classify, Proxy, Upstream};
use report::{Messages, PassReport, ProgramReport, Report, RestsOn};
use tool::{Setup, Tool};

use crate::json::Js;

pub struct KitOptions {
    pub json: bool,
    pub live: bool,
    pub vendor_url: Option<String>,
    pub settings: Vec<(String, String)>,
}

const FAKE_STARTS_WITHIN: Duration = Duration::from_secs(30);

/// Each program runs on a freshly started fake, so record ids repeat between runs.
async fn ran_on_a_fresh_fake(facts: &Facts, proxy: &Proxy, tool: &Tool, program: &str) -> Result<ProgramRun, String> {
    let fake = start_fake(facts, FAKE_STARTS_WITHIN).await?;
    proxy.retarget(Upstream { origin: fake.origin.clone(), strip: String::new() });
    proxy.trouble(None);
    let result = tool::run_program(tool, program).await;
    let exchanges = proxy.take();
    fake.stop().await;
    Ok(ProgramRun { program: program.to_string(), result: result?, exchanges })
}

fn program_report(run: &ProgramRun, repeat_header: Option<&str>) -> ProgramReport {
    let result = &run.result;
    let mut failures = Vec::new();
    if result.status != "completed" {
        failures.push(format!("the run {}: {}", result.status, result.error.as_deref().unwrap_or("no error was given")));
    }
    failures.extend(passes::account_failure(result, &passes::writes_reached(&run.exchanges, repeat_header)));
    ProgramReport { program: run.program.clone(), run_id: Some(result.run_id.clone()), failures, note: None }
}

async fn read_plan(tool: &Tool, module: &str) -> Result<ReadPlan, String> {
    let shown = tool.run(&["modules", "show", module, "--json"], &[], Duration::from_secs(120)).await?;
    let show = Js::parse(shown.out.trim().as_bytes()).map_err(|e| format!("listen-fire modules show {module} printed no JSON ({e}):\n{}{}", shown.out, shown.err))?;
    if show.get("schema").and_then(|s| s.get("source")).and_then(Js::as_str) != Some("account") {
        return programs::read_plan_of_module(&show);
    }
    let catalog = tool.run(&["catalog", "--json"], &[], Duration::from_secs(120)).await?;
    let snapshot = Js::parse(catalog.out.trim().as_bytes()).map_err(|e| format!("listen-fire catalog printed no JSON ({e}):\n{}{}", catalog.out, catalog.err))?;
    let Some(Js::Obj(adapters)) = snapshot.get("adapters") else { return Err(format!("listen-fire catalog: {}{}", catalog.out, catalog.err)) };
    let adapter = adapters.iter().find(|(_, entry)| entry.get("package").and_then(Js::as_str) == Some(module)).map(|(name, _)| name.clone()).ok_or_else(|| format!("the catalog has no connection of {module}"))?;
    programs::read_plan_of_catalog(&snapshot, &adapter)
}

/// The read program and the author's write programs in the project, checked; the functions to run, reads first.
async fn programs_in_place(tool: &Tool, facts: &Facts, plan: &ReadPlan) -> Result<Vec<String>, String> {
    let movements = tool.dir().join("movements");
    let write = |name: &str, source: &str| std::fs::write(movements.join(format!("{name}.mvt")), source).map_err(|e| format!("cannot write the program {name}: {e}"));
    write(programs::READ_FUNCTION, &programs::read_program(plan, &ConnectLine { module: &facts.module, with: facts.connect_with.as_deref() }))?;
    let mut functions = vec![programs::READ_FUNCTION.to_string()];
    for program in programs::write_programs(&facts.writes)? {
        write(&program.function, &program.source)?;
        functions.push(program.function);
    }
    let checked = tool.run(&["check"], &[], Duration::from_secs(120)).await?;
    if checked.code != 0 {
        let failing: Vec<&str> = functions.iter().map(String::as_str).filter(|f| checked.out.contains(&format!("{f}.mvt:")) || checked.err.contains(&format!("{f}.mvt:"))).collect();
        let said = format!("{}{}", checked.out, checked.err);
        return Err(match failing.as_slice() {
            [] => format!("listen-fire check failed in the kit's project:\n{said}"),
            [one] => format!("the program {one} does not check ({}):\n{said}", whose(one, facts)),
            many => format!("the programs {} do not check ({} is the kit's own; the others come from {}):\n{said}", many.join(", "), programs::READ_FUNCTION, facts.writes.display()),
        });
    }
    Ok(functions)
}

fn whose(program: &str, facts: &Facts) -> String {
    if program == programs::READ_FUNCTION { "the kit wrote it from the module's description".into() } else { format!("from {}", facts.writes.display()) }
}

pub async fn command(module: &str, options: &KitOptions) -> Result<i32, String> {
    let mut facts = facts::facts_of(module)?;
    let fake = start_fake(&facts, FAKE_STARTS_WITHIN).await?;
    let exempt = facts.oauth.as_ref().map(|o| vec![o.authorize_path.clone(), o.token_path.clone()]).unwrap_or_default();
    let classify = Classify { only_reads: std::mem::take(&mut facts.only_reads), exempt: exempt.clone() };
    let proxy = Proxy::start(Upstream { origin: fake.origin.clone(), strip: String::new() }, classify).await?;
    let tool = Tool::in_temp_project()?;
    tool::set_up(&tool, &Setup { facts: &facts, base_url: format!("{}{}", proxy.url, fake.path), settings: &options.settings }).await?;
    let plan = read_plan(&tool, module).await?;
    let functions = programs_in_place(&tool, &facts, &plan).await?;
    let fake_path = fake.path.clone();
    fake.stop().await;
    proxy.take();

    let mut runs = Vec::new();
    for function in &functions {
        runs.push(ran_on_a_fresh_fake(&facts, &proxy, &tool, function).await?);
    }
    let mut runs = runs.into_iter();
    let reads = runs.next().ok_or("the read program did not run")?;
    let clean = CleanRun { reads, writes: runs.collect(), writes_folder: facts.writes.display().to_string() };
    let repeat_header = facts.repeat_header.as_deref();
    let programs = std::iter::once(&clean.reads).chain(&clean.writes).map(|run| program_report(run, repeat_header)).collect();

    let (rests_on, messages) = match &facts.description {
        None => (RestsOn::Documentation, None),
        Some(declared) => match description::load_description(declared).await {
            Ok(description) => {
                // The sign in requests go to the vendor's sign in server, which its API description does not cover.
                let exchanges = std::iter::once(&clean.reads).chain(&clean.writes).flat_map(|run| &run.exchanges);
                let messages = description::messages_of(&description, exchanges, &fake_path, &exempt);
                (RestsOn::Description { url: declared.url.clone(), file_name: description.file_name, sha256: description.sha256 }, Some(messages))
            }
            Err(error) => (
                RestsOn::Description { url: declared.url.clone(), file_name: description::file_name_of(&declared.url), sha256: declared.sha256.clone() },
                Some(Messages { checked: 0, failures: Vec::new(), could_not_check: Vec::new(), error: Some(error) }),
            ),
        },
    };

    let written_to = facts.folder.join("kit-report.json");
    let report = Report {
        module: module.to_string(),
        written_to: written_to.display().to_string(),
        rests_on,
        coverage: Coverage::of(&plan, &clean),
        messages,
        passes: vec![PassReport { pass: "clean".into(), programs }],
    };
    std::fs::write(&written_to, format!("{}\n", report.to_json().to_json())).map_err(|e| format!("cannot write {}: {e}", written_to.display()))?;
    if options.json {
        println!("{}", report.to_json().to_json());
    } else {
        print!("{}", report.to_text());
    }
    Ok(if report.ok() { 0 } else { 1 })
}
