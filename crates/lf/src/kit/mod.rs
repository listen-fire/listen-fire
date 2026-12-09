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
pub mod shapes;
pub mod tool;

use std::time::Duration;

use coverage::{CleanRun, Coverage, ProgramRun};
use fake::start_fake;
use facts::Facts;
use programs::{ConnectLine, ReadPlan};
use passes::{Observed, Pass, TROUBLE_PASSES};
use proxy::{Classify, Proxy, Trouble, Upstream};
use report::{Messages, PassReport, ProgramReport, Report, RestsOn};
use shapes::Shapes;
use tool::{LiveSetup, Setup, Tool};

use crate::json::Js;

pub struct KitOptions {
    pub json: bool,
    pub live: bool,
    pub vendor_url: Option<String>,
    pub settings: Vec<(String, String)>,
}

const FAKE_STARTS_WITHIN: Duration = Duration::from_secs(30);

/// What every run of a program needs: the module's facts, the proxy it reaches its vendor through, and the project it runs in.
struct Bench<'a> {
    facts: &'a Facts,
    proxy: &'a Proxy,
    tool: &'a Tool,
}

impl Bench<'_> {
    /// On a freshly started fake, so record ids repeat between runs; the proxy forgets what it has broken, so each run is troubled afresh.
    async fn run(&self, program: &str, trouble: Option<Trouble>) -> ProgramRun {
        let ran = |result, exchanges| ProgramRun { program: program.to_string(), result, exchanges };
        let fake = match start_fake(self.facts, FAKE_STARTS_WITHIN).await {
            Ok(fake) => fake,
            Err(why) => return ran(Err(why), Vec::new()),
        };
        self.proxy.retarget(Upstream { origin: fake.origin.clone(), strip: String::new() });
        self.proxy.trouble(trouble);
        let result = tool::run_program(self.tool, program).await;
        let exchanges = self.proxy.take();
        fake.stop().await;
        ran(result, exchanges)
    }

    /// A run the kit could not read back is that program's failure in this pass; the kit goes on.
    /// (A program whose clean run could not be read back is skipped before any trouble pass runs it.)
    fn report(&self, pass: Pass, clean: &ProgramRun, run: &ProgramRun) -> ProgramReport {
        let failed = |why: &String| ProgramReport { program: run.program.clone(), run_id: None, failures: vec![why.clone()], note: None };
        let (clean_result, result) = match (&clean.result, &run.result) {
            (_, Err(why)) | (Err(why), _) => return failed(why),
            (Ok(clean_result), Ok(result)) => (clean_result, result),
        };
        let observed = Observed {
            clean: clean_result,
            clean_exchanges: &clean.exchanges,
            run: result,
            exchanges: &run.exchanges,
            repeat_header: self.facts.repeat_header.as_deref(),
            module: &self.facts.module,
            refresh_path: self.facts.oauth.as_ref().map(|oauth| oauth.token_path.as_str()),
        };
        let judged = passes::judge(pass, &observed);
        ProgramReport { program: run.program.clone(), run_id: Some(result.run_id.clone()), failures: judged.failures, note: judged.note }
    }
}

async fn read_plan(tool: &Tool, module: &str) -> Result<ReadPlan, String> {
    let shown = tool.run(&["modules", "show", module, "--json"], &[], Duration::from_secs(120)).await?;
    let show = Js::parse(shown.out.trim().as_bytes()).map_err(|e| format!("listen-fire modules show {module} printed no JSON ({e}):\n{}", tool.detail(&format!("{}{}", shown.out, shown.err))))?;
    if show.get("schema").and_then(|s| s.get("source")).and_then(Js::as_str) != Some("account") {
        return programs::read_plan_of_module(&show);
    }
    let catalog = tool.run(&["catalog", "--json"], &[], Duration::from_secs(120)).await?;
    let snapshot = Js::parse(catalog.out.trim().as_bytes()).map_err(|e| format!("listen-fire catalog printed no JSON ({e}):\n{}", tool.detail(&format!("{}{}", catalog.out, catalog.err))))?;
    let Some(Js::Obj(adapters)) = snapshot.get("adapters") else { return Err(format!("listen-fire catalog: {}", tool.detail(&format!("{}{}", catalog.out, catalog.err)))) };
    let adapter = adapters.iter().find(|(_, entry)| entry.get("package").and_then(Js::as_str) == Some(module)).map(|(name, _)| name.clone()).ok_or_else(|| format!("the catalog has no connection of {module}"))?;
    programs::read_plan_of_catalog(&snapshot, &adapter)
}

/// The read program, and unless `only_reads` the author's write programs, in the project, checked; the functions to run, reads first.
async fn programs_in_place(tool: &Tool, facts: &Facts, plan: &ReadPlan, only_reads: bool) -> Result<Vec<String>, String> {
    let movements = tool.dir().join("movements");
    let write = |name: &str, source: &str| std::fs::write(movements.join(format!("{name}.mvt")), source).map_err(|e| format!("cannot write the program {name}: {e}"));
    write(programs::READ_FUNCTION, &programs::read_program(plan, &ConnectLine { module: &facts.module, with: facts.connect_with.as_deref() }))?;
    let mut functions = vec![programs::READ_FUNCTION.to_string()];
    let writes = if only_reads { Vec::new() } else { programs::write_programs(&facts.writes)? };
    for program in writes {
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
    if options.live {
        return live(module, facts, options).await;
    }
    if options.vendor_url.is_some() {
        return Err("--vendor-url goes with --live: it says where the real system is".into());
    }
    // A description the module declares stays what the fake rests on; the recorded shapes serve only where there is none.
    let recorded = if facts.description.is_none() { Shapes::read(&facts.folder)? } else { None };
    let fake = start_fake(&facts, FAKE_STARTS_WITHIN).await?;
    let exempt = facts.oauth.as_ref().map(|o| vec![o.authorize_path.clone(), o.token_path.clone()]).unwrap_or_default();
    let classify = Classify { only_reads: std::mem::take(&mut facts.only_reads), exempt: exempt.clone() };
    let proxy = Proxy::start(Upstream { origin: fake.origin.clone(), strip: String::new() }, classify).await?;
    let tool = Tool::in_temp_project()?;
    tool::set_up(&tool, &Setup { facts: &facts, base_url: format!("{}{}", proxy.url, fake.path), settings: &options.settings }).await?;
    let plan = read_plan(&tool, module).await?;
    let functions = programs_in_place(&tool, &facts, &plan, false).await?;
    let fake_path = fake.path.clone();
    fake.stop().await;
    proxy.take();

    let bench = Bench { facts: &facts, proxy: &proxy, tool: &tool };
    let mut runs = Vec::new();
    for function in &functions {
        runs.push(bench.run(function, None).await);
    }
    let mut runs = runs.into_iter();
    let reads = runs.next().ok_or("the read program did not run")?;
    let clean = CleanRun { reads, writes: runs.collect(), writes_folder: facts.writes.display().to_string() };
    let every_program = || std::iter::once(&clean.reads).chain(&clean.writes);
    let mut passes = vec![PassReport { pass: Pass::Clean, programs: every_program().map(|run| bench.report(Pass::Clean, run, run)).collect() }];
    for pass in TROUBLE_PASSES {
        let trouble = pass.trouble(facts.slow_down.as_ref());
        let mut programs = Vec::new();
        for clean_run in every_program().filter(|run| pass.runs_read_program() || run.program != programs::READ_FUNCTION) {
            if !clean_run.result.as_ref().is_ok_and(|result| result.status == "completed") {
                programs.push(ProgramReport { program: clean_run.program.clone(), run_id: None, failures: Vec::new(), note: Some("skipped: its clean run failed".into()) });
                continue;
            }
            let run = bench.run(&clean_run.program, trouble.clone()).await;
            programs.push(bench.report(pass, clean_run, &run));
        }
        passes.push(PassReport { pass, programs });
    }

    let (rests_on, messages) = match (&facts.description, &recorded) {
        (Some(declared), _) => match description::load_description(declared).await {
            Ok(description) => {
                // The sign in requests go to the vendor's sign in server, which its API description does not cover.
                let exchanges = every_program().flat_map(|run| &run.exchanges);
                let messages = description::messages_of(&description, exchanges, &fake_path, &exempt);
                (RestsOn::Description { url: declared.url.clone(), file_name: description.file_name, sha256: description.sha256 }, Some(messages))
            }
            Err(error) => (
                RestsOn::Description { url: declared.url.clone(), file_name: description::file_name_of(&declared.url), sha256: declared.sha256.clone() },
                Some(Messages { checked: 0, failures: Vec::new(), could_not_check: Vec::new(), error: Some(error) }),
            ),
        },
        (None, Some(shapes)) => {
            let exchanges = every_program().flat_map(|run| &run.exchanges);
            (RestsOn::Shapes { file: shapes::FILE_NAME.into(), recorded_at: shapes.recorded_at.clone() }, Some(shapes::messages_of(shapes, exchanges, &fake_path, &exempt)))
        }
        (None, None) => (RestsOn::Documentation, None),
    };

    let written_to = facts.folder.join("kit-report.json");
    let report = Report {
        module: module.to_string(),
        written_to: written_to.display().to_string(),
        rests_on,
        coverage: Coverage::of(&plan, &clean),
        messages,
        passes,
    };
    std::fs::write(&written_to, format!("{}\n", report.to_json().to_json())).map_err(|e| format!("cannot write {}: {e}", written_to.display()))?;
    if options.json {
        println!("{}", report.to_json().to_json());
    } else {
        print!("{}", report.to_text());
    }
    Ok(if report.ok() { 0 } else { 1 })
}

/// Where the real system is: `--vendor-url` (it may carry a path the vendor's root lives under), else the first host the module says it reaches.
fn vendor_origin(facts: &Facts, options: &KitOptions) -> Result<String, String> {
    if let Some(url) = &options.vendor_url {
        return url::Url::parse(url).map(|_| url.trim_end_matches('/').to_string()).map_err(|e| format!("--vendor-url {url}: {e}"));
    }
    match facts.reaches.first() {
        Some(host) if !host.contains('*') => Ok(format!("https://{host}")),
        _ => Err(format!("{} does not name one host it reaches; say where the real system is with --vendor-url", facts.module)),
    }
}

/// `--live`: one read of the person's real account, through a proxy that passes no write on. Only the shapes of the answers are kept.
async fn live(module: &str, mut facts: Facts, options: &KitOptions) -> Result<i32, String> {
    let origin = vendor_origin(&facts, options)?;
    let exempt = facts.oauth.as_ref().map(|o| vec![o.authorize_path.clone(), o.token_path.clone()]).unwrap_or_default();
    let proxy = Proxy::start(Upstream { origin: origin.clone(), strip: String::new() }, Classify { only_reads: std::mem::take(&mut facts.only_reads), exempt }).await?;
    proxy.reads_only(true);
    // The project holds the person's credential; it is removed when this ends, by an error and by Ctrl-C too.
    let tool = Tool::in_temp_project()?.withholding_output();
    let recording = record_shapes(module, &facts, options, &proxy, &origin, &tool);
    let (answers, count) = tokio::select! {
        recorded = recording => recorded?,
        _ = tokio::signal::ctrl_c() => return Err("stopped; the temporary project that held your credential was removed".into()),
    };
    drop(tool);
    let written_to = facts.folder.join(shapes::FILE_NAME);
    Shapes { recorded_at: jiff::Timestamp::now().to_string(), answers }.write(&facts.folder)?;
    if options.json {
        println!("{}", crate::json::Js::Obj(crate::obj! { "module" => Js::str(module), "answers" => Js::Num(count.into()), "writtenTo" => Js::str(&written_to.display().to_string()) }).to_json());
    } else {
        println!("shapes of {count} {} written to {}; no value was kept", if count == 1 { "answer" } else { "answers" }, written_to.display());
    }
    Ok(0)
}

async fn record_shapes(module: &str, facts: &Facts, options: &KitOptions, proxy: &Proxy, origin: &str, tool: &Tool) -> Result<(std::collections::BTreeMap<String, shapes::Shape>, usize), String> {
    tool::set_up_live(tool, &LiveSetup { facts, base_url: proxy.url.clone(), settings: &options.settings }).await?;
    let plan = read_plan(tool, module).await?;
    programs_in_place(tool, facts, &plan, true).await?;
    proxy.take();
    let ran = tool::run_program(tool, programs::READ_FUNCTION).await;
    let exchanges = proxy.take();
    if let Some(refused) = proxy.refused().first() {
        return Err(format!("refused to send {refused} to the real system: --live only reads"));
    }
    let result = ran?;
    let (answers, count) = shapes::recorded(&exchanges);
    if count == 0 && exchanges.iter().any(|e| matches!(e.answer, proxy::Answered::Unreachable { .. })) {
        return Err(format!("could not reach the vendor at {origin}"));
    }
    if count == 0 {
        let seen: Vec<String> = exchanges
            .iter()
            .map(|e| match &e.answer {
                proxy::Answered::Passed { status, .. } => format!("{} {} answered {status}", e.method, e.path),
                proxy::Answered::Troubled { .. } | proxy::Answered::Dropped { .. } | proxy::Answered::Unreachable { .. } => format!("{} {}", e.method, e.path),
            })
            .collect();
        let seen = if seen.is_empty() { "the program sent no request".to_string() } else { seen.join("; ") };
        return Err(format!("the real system gave no JSON answer to record ({seen}); the read program ended {}", result.status));
    }
    Ok((answers, count))
}
