//! The module test kit: `listen-fire modules test <module folder>` runs a module against
//! its own fake vendor server and checks what it said and what it was told.

pub mod compare;
pub mod coverage;
pub mod description;
pub mod fake;
pub mod files_cases;
pub mod facts;
pub mod functions;
pub mod given;
pub mod judge_cases;
pub mod limiter_cases;
pub mod passes;
pub mod paths;
pub mod programs;
pub mod proxy;
pub mod relay;
pub mod report;
pub mod role_cases;
pub mod roles;
pub mod schema;
pub mod shapes;
pub mod stand_in;
pub mod tool;

use std::time::Duration;

use compare::NoRun;
use coverage::{CleanRun, Coverage, NestedRun, ProgramRun};
use fake::start_fake;
use facts::Facts;
use programs::{ConnectLine, ReadPlan};
use passes::{Observed, Pass, TROUBLE_PASSES};
use proxy::{Classify, Proxy, Trouble, Upstream};
use report::{Covered, Messages, PassReport, ProgramReport, Recorded, RefusalReport, Report, RestsOn};
use shapes::Shapes;
use tool::{LiveSetup, Setup, Tool};

use crate::json::Js;

pub struct KitOptions {
    pub json: bool,
    pub live: bool,
    pub vendor_url: Option<String>,
    /// `--live`: what the person's own account connects with, in place of the fake's `lf.kit.connectWith`.
    pub connect_with: Option<String>,
    pub settings: Vec<(String, String)>,
}

const FAKE_STARTS_WITHIN: Duration = Duration::from_secs(30);

/// Why the kit stopped before it could judge every pass.
#[derive(Debug)]
pub enum Stop {
    /// The module, its fake or its facts failed: exit 1, as a judged failure does.
    Module(String),
    /// The kit's own trouble, or a wrong use of it: exit 2, which is no verdict on the module.
    Kit(String),
}

impl From<String> for Stop {
    fn from(why: String) -> Stop {
        Stop::Module(why)
    }
}

impl From<&str> for Stop {
    fn from(why: &str) -> Stop {
        Stop::Module(why.to_string())
    }
}

/// The exit codes: 0 a pass; 1 the module, its fake or its facts failed; 2 no verdict: the kit's own trouble, a wrong use, or a case the role requires that was not judged.
pub(super) const KIT_TROUBLE: i32 = 2;

/// What every run of a program needs: the module's facts, the proxy it reaches its vendor through, and the project it runs in.
struct Bench<'a> {
    facts: &'a Facts,
    proxy: &'a Proxy,
    tool: &'a Tool,
    /// The module's connection as the catalog names it, which a declared delivery is sent to; none where the kit tests the module by its functions.
    external: Option<&'a str>,
}

impl Bench<'_> {
    /// On a freshly started fake, so record ids repeat between runs; the proxy forgets what it has broken, so each run is troubled afresh.
    /// A module that signs in with OAuth signs in again first: the fresh fake knows none of the tokens an earlier one issued.
    /// A sign in that fails is the kit's own error, not the module's behaviour, so it stops the kit instead of becoming a run.
    async fn run(&self, program: &str, trouble: Option<Trouble>) -> Result<ProgramRun, Stop> {
        let ran = |result, exchanges| ProgramRun { program: program.to_string(), result, exchanges };
        let start = programs::start_of(program, &self.facts.deliveries, self.external).map_err(Stop::Module)?;
        let fake = match self.fresh_fake().await? {
            Ok(fake) => fake,
            Err(why) => return Ok(ran(Err(why.into()), Vec::new())),
        };
        let side = if programs::is_read_program(program) { proxy::Side::Reads } else { proxy::Side::Writes };
        let result = match start {
            programs::Start::Manual => {
                self.proxy.trouble_program(trouble, side);
                tool::run_program(self.tool, program).await
            }
            programs::Start::Delivery { external, delivery } => match self.sent(&fake, &delivery.content).await {
                Ok(sent) => {
                    self.proxy.trouble_program(trouble, side);
                    tool::run_delivery(self.tool, &tool::DeliveryRun { program, external, sent: &sent, door_reads: delivery.door_reads }).await
                }
                Err(no_run) => Err(no_run),
            },
        };
        let exchanges = self.proxy.take();
        fake.stop(&roles::SecretValues::default()).await;
        if let Err(NoRun::Kit(why)) = result {
            return Err(Stop::Kit(why));
        }
        Ok(ran(result, exchanges))
    }

    /// A fake started afresh behind the proxy, signed in again where the module signs in with OAuth.
    /// A fake that does not start is the caller's to report; a sign in that fails stops the kit.
    async fn fresh_fake(&self) -> Result<Result<fake::Fake, String>, Stop> {
        let fake = match start_fake(self.facts, FAKE_STARTS_WITHIN).await {
            Ok(fake) => fake,
            Err(why) => return Ok(Err(why)),
        };
        self.proxy.retarget(Upstream { origin: fake.origin.clone(), strip: String::new(), forward_host: true });
        if self.facts.oauth.is_some() {
            self.proxy.trouble(None);
            let signed_in = tool::signed_in_again(self.tool, self.facts, &format!("{}{}", self.proxy.url, fake.path)).await;
            self.proxy.take();
            if let Err(stop) = signed_in {
                fake.stop(&roles::SecretValues::default()).await;
                return Err(match stop {
                    Stop::Module(why) => Stop::Module(format!("the kit could not sign in again on a fresh fake: {why}")),
                    Stop::Kit(why) => Stop::Kit(why),
                });
            }
        }
        Ok(Ok(fake))
    }

    /// A delivery the module must refuse, sent once on a fresh fake with nothing troubled.
    async fn refused(&self, delivery: &facts::RefusedDelivery) -> Result<RefusalReport, Stop> {
        let reported = |failures: Vec<String>, note: Option<String>| RefusalReport { name: delivery.name.clone(), failures, note };
        let external = self.external.ok_or_else(|| Stop::Module(functions_take_no_delivery(&delivery.name)))?;
        let fake = match self.fresh_fake().await? {
            Ok(fake) => fake,
            Err(why) => return Ok(reported(vec![why], None)),
        };
        self.proxy.trouble(None);
        let answered = match self.sent(&fake, &delivery.content).await {
            Ok(sent) => tool::refused_delivery(self.tool, external, &sent).await,
            Err(no_run) => Err(no_run),
        };
        let exchanges = self.proxy.take();
        fake.stop(&roles::SecretValues::default()).await;
        match answered {
            Err(NoRun::Kit(why)) => Err(Stop::Kit(why)),
            Err(no_run) => Ok(reported(vec![no_run.why().to_string()], None)),
            Ok(refusal) => {
                let failures = refusal_failures(&refusal, &exchanges, delivery);
                let note = match &refusal {
                    tool::Refusal::Refused { status, code, .. } if failures.is_empty() => Some(format!("refused ({status} {code})")),
                    _ => None,
                };
                Ok(reported(failures, note))
            }
        }
    }

    /// A delivery as the kit sends it: committed, or made by the running fake now, for the address the module is lent.
    async fn sent(&self, fake: &fake::Fake, content: &facts::Content) -> Result<tool::Sent, NoRun> {
        match content {
            facts::Content::Committed { body, headers } => Ok(tool::Sent::committed(body, headers)),
            facts::Content::FakeMakes(name) => {
                let base_url = format!("{}{}", self.proxy.url, fake.path);
                let made = fake.made_delivery(&fake::Ask { name, base_url: &base_url, webhook_secret: self.facts.deliveries.webhook_secret.as_deref() }).await.map_err(NoRun::Unreadable)?;
                tool::Sent::made(self.tool, made)
            }
        }
    }

    /// `listen-fire check`, on a freshly started fake: the fakes of the clean runs are stopped, and a module whose types
    /// are read from its vendor (a narrowing by `WHERE`) reads them while checking.
    async fn check_on_fresh_fake(&self) -> Result<tool::Ran, Stop> {
        let fake = start_fake(self.facts, FAKE_STARTS_WITHIN).await?;
        self.proxy.retarget(Upstream { origin: fake.origin.clone(), strip: String::new(), forward_host: true });
        self.proxy.trouble(None);
        let signed_in = match self.facts.oauth {
            Some(_) => tool::signed_in_again(self.tool, self.facts, &format!("{}{}", self.proxy.url, fake.path)).await,
            None => Ok(()),
        };
        let checked = match signed_in {
            Ok(()) => self.tool.run(&["check"], &[], Duration::from_secs(120)).await,
            Err(stop) => Err(stop),
        };
        self.proxy.take();
        fake.stop(&roles::SecretValues::default()).await;
        checked
    }
}

fn functions_take_no_delivery(name: &str) -> String {
    format!("lf.kit.deliveries.refused names {name}, and the kit tests this module by its functions, which take no delivery: take the declaration out, or declare it on a module that receives deliveries")
}

/// A delivery the module is expected to refuse passes when its door refused it (4xx) with the code expected and nothing reached the fake but what `may_reach` allows.
fn refusal_failures(refusal: &tool::Refusal, exchanges: &[proxy::Exchange], delivery: &facts::RefusedDelivery) -> Vec<String> {
    let facts::RefusedDelivery { may_reach, expect, .. } = delivery;
    let change = "make the module's door refuse it, or declare it in lf.kit.deliveries.programs if it is to be taken";
    let mut failures = match refusal {
        tool::Refusal::Refused { code, .. } if code == expect => Vec::new(),
        tool::Refusal::Refused { status, code, .. } => {
            let came = if code.is_empty() { format!("no code ({status})") } else { format!("the code {code} ({status})") };
            vec![format!("the door refused the delivery with {came}, and the declaration expects {expect}: a refusal for another reason does not show the module checks what this delivery gets wrong; make the delivery wrong in that one way, or name the code with expect")]
        }
        tool::Refusal::Failed { said } => vec![format!("the delivery was not refused, the door failed: {said}; a refusal answers 4xx")],
        tool::Refusal::Taken { started } if started.is_empty() => vec![format!("the module took the delivery, which it is expected to refuse (it started no program): {change}")],
        tool::Refusal::Taken { started } => vec![format!("the module took the delivery, which it is expected to refuse, and it started {}: {change}", started.join(", "))],
    };
    let reached: std::collections::BTreeSet<String> = exchanges.iter().filter(|e| !may_reach.iter().any(|allowed| allowed.matches(&e.method, &e.path))).map(|e| format!("{} {}", e.method, e.path)).collect();
    failures.extend(reached.into_iter().map(|request| format!("{request} reached the vendor while the module took a delivery it is to refuse: refuse it before any request, or allow the request with mayReach")));
    failures
}

/// One program's run in one pass, and its clean run to compare it with.
struct Judging<'r> {
    pass: Pass,
    clean: &'r ProgramRun,
    run: &'r ProgramRun,
    /// What the module declares it may refuse a write with.
    refusals: &'r programs::Refusals,
}

/// A run the kit could not read back is that program's failure in this pass; the kit goes on.
/// (A program whose clean run could not be read back is skipped before any trouble pass runs it.)
/// A run that stopped before it started is judged as a failed run where the pass expects one.
fn program_report(facts: &Facts, judging: Judging<'_>) -> ProgramReport {
    let Judging { pass, clean, run, .. } = judging;
    let failed = |why: &str| ProgramReport { program: run.program.clone(), run_id: None, skipped: false, failures: vec![why.to_string()], note: None, troubled_nothing: false };
    let refresh_path = facts.oauth.as_ref().map(|oauth| oauth.token_path.as_str());
    let observed = |clean_result, result| Observed {
        clean: clean_result,
        clean_exchanges: &clean.exchanges,
        run: result,
        exchanges: &run.exchanges,
        repeat_header: facts.repeat_header.as_deref(),
        module: &facts.module,
        refresh_path,
        refusals: judging.refusals,
        state_write: facts.state_writes.contains(&run.program),
    };
    match (&clean.result, &run.result) {
        (Err(no_run), _) => failed(no_run.why()),
        (Ok(clean_result), Ok(result)) => {
            let judged = passes::judge(pass, &observed(clean_result, result));
            let troubled_nothing = judged.failures.is_empty() && passes::troubled_nothing(pass, &run.exchanges);
            ProgramReport { program: run.program.clone(), run_id: Some(result.run_id.clone()), skipped: false, failures: judged.failures, note: judged.note, troubled_nothing }
        }
        (Ok(clean_result), Err(NoRun::BeforeStart { error, took, door, .. })) if pass.expects_failure(refresh_path.is_some()) => {
            let stopped = passes::stopped_before_start(error, *took);
            let mut judged = passes::judge(pass, &observed(clean_result, &stopped));
            // A door that reads the vendor says which credential the vendor refused; the module's own name is in any error its crash makes.
            if *door && pass == Pass::NotSignedIn && refresh_path.is_none() && !error.contains(tool::CREDENTIAL) && judged.failures.is_empty() {
                judged.failures.push(format!("the door's error does not name the connection {}: a door that reads the vendor says which credential the vendor refused", tool::CREDENTIAL));
            }
            let note = judged.note.filter(|_| judged.failures.is_empty()).map(|note| format!("{note}, before the run started"));
            ProgramReport { program: run.program.clone(), run_id: None, skipped: false, failures: judged.failures, note, troubled_nothing: false }
        }
        (Ok(_), Err(no_run)) => failed(no_run.why()),
    }
}

async fn read_plan(tool: &Tool, connect: &ConnectLine<'_>, filters: &[facts::ReadFilter]) -> Result<ReadPlan, Stop> {
    let show = modules_show(tool, connect.module).await?;
    Ok(read_plan_of(tool, connect, &show, filters).await?.plan)
}

/// The read plan, and the module's connection as the catalog names it.
struct Planned {
    plan: ReadPlan,
    adapter: String,
}

/// `modules show <module> --json`, read.
async fn modules_show(tool: &Tool, module: &str) -> Result<Js, Stop> {
    let shown = tool.run(&["modules", "show", module, "--json"], &[], Duration::from_secs(120)).await?;
    Ok(Js::parse(shown.out.trim().as_bytes()).map_err(|e| format!("listen-fire modules show {module} printed no JSON ({e}):\n{}", tool.detail(&format!("{}{}", shown.out, shown.err))))?)
}

/// The catalog the kit's project checks against, read, and everything `catalog` printed.
async fn catalog_json(tool: &Tool) -> Result<(Js, String), Stop> {
    let catalog = tool.run(&["catalog", "--json"], &[], Duration::from_secs(120)).await?;
    let said = format!("{}{}", catalog.out, catalog.err);
    let snapshot = Js::parse(catalog.out.trim().as_bytes()).map_err(|e| format!("listen-fire catalog printed no JSON ({e}):\n{}", tool.detail(&said)))?;
    Ok((snapshot, said))
}

/// `filters` (`lf.kit.where`) are held against the plan before any program is written, so one naming a type no walk lands on stops the kit by name.
async fn read_plan_of(tool: &Tool, connect: &ConnectLine<'_>, show: &Js, filters: &[facts::ReadFilter]) -> Result<Planned, Stop> {
    let module = connect.module;
    let from_account = show.get("schema").and_then(|s| s.get("source")).and_then(Js::as_str) == Some("account");
    let described = if from_account { None } else { Some(programs::read_plan_of_module(show)?) };
    if connect.with.is_some() {
        let stand_in = tool.dir().join("movements").join(format!("{}.mvt", programs::READ_FUNCTION));
        std::fs::write(&stand_in, programs::connection_program(connect)).map_err(|e| Stop::Kit(format!("cannot write {}: {e}", stand_in.display())))?;
    }
    // Refusals are read from the catalog for every module, as the engine judges them against it: `modules show` lists only the types something reads.
    let (snapshot, said) = catalog_json(tool).await?;
    let Some(Js::Obj(adapters)) = snapshot.get("adapters") else { return Err(format!("listen-fire catalog: {}", tool.detail(&said)).into()) };
    let adapter = adapters.iter().find(|(_, entry)| entry.get("package").and_then(Js::as_str) == Some(module)).map(|(name, _)| name.clone()).ok_or_else(|| format!("the catalog has no connection of {module}"))?;
    let plan = match described {
        Some(plan) => ReadPlan { refusals: programs::refusals_of_catalog(&snapshot, &adapter)?, ..plan },
        None => programs::read_plan_of_catalog(&snapshot, &adapter)?,
    };
    Ok(Planned { plan: programs::filtered(plan, filters)?, adapter })
}

struct InPlace<'a> {
    facts: &'a Facts,
    plan: &'a ReadPlan,
    /// What the read program connects with, after `using kit_test`.
    connect_with: Option<&'a str>,
    /// Leaves the author's write programs out.
    only_reads: bool,
}

/// The read program, and unless `only_reads` the author's write programs, in the project, checked; the functions to run, reads first.
async fn programs_in_place(tool: &Tool, in_place: &InPlace<'_>) -> Result<Vec<String>, Stop> {
    let facts = in_place.facts;
    let movements = tool.dir().join("movements");
    let write = |name: &str, source: &str| std::fs::write(movements.join(format!("{name}.mvt")), source).map_err(|e| Stop::Kit(format!("cannot write the program {name}: {e}")));
    write(programs::READ_FUNCTION, &programs::read_program(in_place.plan, &ConnectLine { module: &facts.module, with: in_place.connect_with }))?;
    let mut functions = vec![programs::READ_FUNCTION.to_string()];
    let writes = if in_place.only_reads { Vec::new() } else { programs::write_programs(&facts.writes)? };
    for program in writes {
        write(&program.function, &program.source)?;
        functions.push(program.function);
    }
    let checked = tool.run(&["check"], &[], Duration::from_secs(120)).await?;
    if checked.code != 0 {
        let failing: Vec<&str> = functions.iter().map(String::as_str).filter(|f| checked.out.contains(&format!("{f}.mvt:")) || checked.err.contains(&format!("{f}.mvt:"))).collect();
        // In live mode the read program is written from the account's own catalog, so what check printed can name its tables.
        let said = tool.detail(&format!("{}{}", checked.out, checked.err));
        return Err(Stop::Module(match failing.as_slice() {
            [] => format!("listen-fire check failed in the kit's project:\n{said}"),
            [one] => format!("the program {one} does not check ({}):\n{said}", whose(one, facts)),
            many => format!("the programs {} do not check ({} is the kit's own; the others come from {}):\n{said}", many.join(", "), programs::READ_FUNCTION, facts.writes.display()),
        }));
    }
    Ok(functions)
}

fn whose(program: &str, facts: &Facts) -> String {
    if program == programs::READ_FUNCTION { "the kit wrote it from the module's description".into() } else { format!("from {}", facts.writes.display()) }
}

/// Flags that say something only about the real system.
fn refused_without_live(options: &KitOptions) -> Result<(), String> {
    match options {
        KitOptions { live: true, .. } => Ok(()),
        KitOptions { vendor_url: Some(_), .. } => Err("--vendor-url goes with --live: it says where the real system is".into()),
        KitOptions { connect_with: Some(_), .. } => Err("--connect-with goes with --live: it is what your own account connects with".into()),
        KitOptions { .. } => Ok(()),
    }
}

/// The fake's own sign in paths, which no trouble touches.
fn classify_of(facts: &Facts) -> Classify {
    Classify { only_reads: facts.only_reads.clone(), exempt: facts.oauth.as_ref().map(|o| vec![o.authorize_path.clone(), o.token_path.clone()]).unwrap_or_default(), by_body: facts.kind_by_body.clone() }
}

/// A module's failure goes back as an error, which exits 1; the kit's own trouble is said here and exits 2.
pub async fn command(argument: &str, options: &KitOptions) -> Result<i32, String> {
    match stopped_or_done(argument, options).await {
        Ok(code) => Ok(code),
        Err(Stop::Module(why)) => Err(why),
        Err(Stop::Kit(why)) => {
            let said = format!("the kit's own error, not a verdict on the module: {why}");
            if options.json {
                println!("{}", Js::Obj(crate::obj! { "error" => Js::str(&said) }).to_json());
            } else {
                eprintln!("listen-fire: {said}");
            }
            Ok(KIT_TROUBLE)
        }
    }
}

async fn stopped_or_done(argument: &str, options: &KitOptions) -> Result<i32, Stop> {
    refused_without_live(options).map_err(Stop::Kit)?;
    let facts = given::facts_of_argument(argument)?;
    let module = facts.module.clone();
    if options.live && facts.role.is_some() {
        return Err(Stop::Kit("--live records what a real system answers an adapter's read program, and a module that fills a role is run by no program".into()));
    }
    if options.live {
        return live(&module, facts, options).await;
    }
    // A fake leads its own process group, so Ctrl-C at the terminal never reaches it: the kit stops it as it stops itself.
    tokio::select! {
        tested = tested(&module, facts, options) => tested,
        () = interrupted() => Err(Stop::Kit("stopped".into())),
    }
}

/// Ctrl-C at the terminal, or SIGTERM, which a CI job's timeout sends. Either drops what the kit was doing, and with it the fake and the temporary project.
async fn interrupted() {
    let ctrl_c = async {
        if tokio::signal::ctrl_c().await.is_err() {
            std::future::pending::<()>().await;
        }
    };
    #[cfg(unix)]
    {
        let Ok(mut terminate) = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) else { return ctrl_c.await };
        tokio::select! {
            () = ctrl_c => {}
            _ = terminate.recv() => {}
        }
    }
    #[cfg(not(unix))]
    ctrl_c.await;
}

async fn tested(module: &str, facts: Facts, options: &KitOptions) -> Result<i32, Stop> {
    if facts.role.is_some() {
        if let Some(var) = contract_number_overridden(&|var| std::env::var_os(var).map(|value| value.to_string_lossy().into_owned())) {
            return Err(Stop::Kit(format!("{var} is set in this environment: the kit judges a module that fills a role at the role contract's own numbers, so a run under another is no verdict; unset it and run again")));
        }
        return roles::tested(&facts, options).await;
    }
    if facts.fake.is_none() {
        return functions::tested_without_vendor(&facts, options).await;
    }
    // Recorded shapes are checked whenever they exist: on top of a declared description they check that the description is itself true.
    let recorded = Shapes::read(&facts.folder)?;
    let fake = start_fake(&facts, FAKE_STARTS_WITHIN).await?;
    let classify = classify_of(&facts);
    let exempt = classify.exempt.clone();
    let proxy = Proxy::start(Upstream { origin: fake.origin.clone(), strip: String::new(), forward_host: true }, classify).await.map_err(Stop::Kit)?;
    let tool = Tool::in_temp_project(&facts)?;
    tool::set_up(&tool, &Setup { facts: &facts, base_url: format!("{}{}", proxy.url, fake.path), settings: &options.settings }).await?;
    let show = modules_show(&tool, module).await?;
    if functions::offers_functions(&show) {
        let fake_path = fake.path.clone();
        fake.stop(&roles::SecretValues::default()).await;
        proxy.take();
        let bench = Bench { facts: &facts, proxy: &proxy, tool: &tool, external: None };
        let vendor = Vendor { bench: &bench, fake_path: &fake_path, sign_in: &exempt, recorded: recorded.as_ref() };
        return functions::tested_with_vendor(&vendor, options).await;
    }
    let Planned { plan, adapter } = read_plan_of(&tool, &ConnectLine { module, with: facts.connect_with.as_deref() }, &show, &facts.filters).await?;
    coverage::never_paging_checked(&plan, &facts.never_pages)?;
    let functions = programs_in_place(&tool, &InPlace { facts: &facts, plan: &plan, connect_with: facts.connect_with.as_deref(), only_reads: false }).await?;
    let fake_path = fake.path.clone();
    fake.stop(&roles::SecretValues::default()).await;
    proxy.take();

    let bench = Bench { facts: &facts, proxy: &proxy, tool: &tool, external: Some(&adapter) };
    let mut runs = Vec::new();
    for function in &functions {
        runs.push(bench.run(function, None).await?);
    }
    let mut runs = runs.into_iter();
    let reads = runs.next().ok_or("the read program did not run")?;
    let nested = second_read(&bench, &facts, &plan, &reads).await?;
    let clean = CleanRun { reads, nested, writes: runs.collect(), writes_folder: facts.writes.display().to_string(), only_reads: facts.only_reads.clone(), by_body: facts.kind_by_body.clone(), never_pages: facts.never_pages.clone() };
    let every_program: Vec<&ProgramRun> = std::iter::once(&clean.reads).chain(&clean.writes).collect();
    let with_second_read: Vec<&ProgramRun> = std::iter::once(&clean.reads).chain(clean.nested.iter().map(|nested| &nested.run)).chain(&clean.writes).collect();
    let mut clean_judged = clean_pass(&facts, &with_second_read, &plan.refusals);
    if let Some(nested) = &clean.nested {
        for program in clean_judged.programs.iter_mut().filter(|program| program.program == programs::NESTED_READ_FUNCTION) {
            program.note = Some(nested.read.describe());
        }
    }
    let mut passes = vec![clean_judged];
    passes.extend(trouble_passes(&bench, &every_program, &plan.refusals).await?);

    let mut refused = Vec::new();
    for delivery in &facts.deliveries.refused {
        refused.push(bench.refused(delivery).await?);
    }

    let vendor = Vendor { bench: &bench, fake_path: &fake_path, sign_in: &exempt, recorded: recorded.as_ref() };
    let (rests_on, messages) = vouched(&vendor, &with_second_read).await;
    let delivered = facts.deliveries.programs.iter().map(|delivery| delivery.program.clone()).collect();
    let mut used = credential_used(&facts, &format!("{}{fake_path}", proxy.url));
    used.extend(told_by_body(&facts, &with_second_read));
    used.extend(plan.filters.iter().map(|filter| report::Used { declared: "where", label: "read with a filter", says: format!("every walk onto {} reads WHERE {}", filter.type_name, programs::condition(filter, None)) }));
    used.extend(coverage::never_paging_said(&plan, &facts.never_pages).map(|says| report::Used { declared: "neverPages", label: "never pages", says }));
    reported(Report { module: module.to_string(), written_to: report_path(&facts), rests_on, coverage: Covered::Adapter(Coverage::of(&plan, &clean)), messages, passes, delivered, refused, used }, options)
}

/// How many of the clean run's requests a `kindByBody` entry told, and as what: one line, when the module declares any.
fn told_by_body(facts: &Facts, clean: &[&ProgramRun]) -> Option<report::Used> {
    if facts.kind_by_body.is_empty() {
        return None;
    }
    let exchanges: Vec<&proxy::Exchange> = clean.iter().flat_map(|run| &run.exchanges).collect();
    let told: Vec<facts::RequestKind> = exchanges.iter().filter_map(|e| facts::kind_by_body(&facts.kind_by_body, &e.body)).collect();
    let of = |kind: facts::RequestKind| told.iter().filter(|&&told| told == kind).count();
    let (writes, reads, neither) = (of(facts::RequestKind::Write), of(facts::RequestKind::Read), of(facts::RequestKind::Neither));
    let says = format!("{} of the clean run's {} requests told by their JSON body: {writes} write, {reads} read, {neither} neither; the request number (the body's top level id) is left out when two reads are compared for a second page", told.len(), exchanges.len());
    Some(report::Used { declared: "kindByBody", label: "requests told by body", says })
}

/// One line for each credential answer the kit pointed at its own proxy in front of the fake (`{baseUrl}`).
fn credential_used(facts: &Facts, base_url: &str) -> Vec<report::Used> {
    let Some(credential) = &facts.credential else { return Vec::new() };
    let typed = credential.answers_at(base_url);
    credential
        .pointed_at_the_fake()
        .into_iter()
        .map(|(at, answer)| report::Used { declared: "credential.answers", label: "credential at the fake", says: format!("answers[{at}] is {answer}, typed as {}: the kit's proxy in front of the fake", typed[at]) })
        .collect()
}

/// The second read program, written and run only when the first left a link landing nothing: the links only records one level down have.
async fn second_read(bench: &Bench<'_>, facts: &Facts, plan: &ReadPlan, reads: &ProgramRun) -> Result<Option<NestedRun>, Stop> {
    let Some(read) = programs::nested_read(plan, &coverage::unlanded(plan, reads)) else { return Ok(None) };
    let source = programs::nested_read_program(&read, &ConnectLine { module: &facts.module, with: facts.connect_with.as_deref() });
    let path = bench.tool.dir().join("movements").join(format!("{}.mvt", programs::NESTED_READ_FUNCTION));
    std::fs::write(&path, source).map_err(|e| Stop::Kit(format!("cannot write {}: {e}", path.display())))?;
    let checked = bench.check_on_fresh_fake().await?;
    if checked.code != 0 {
        return Err(Stop::Kit(format!("the second read program does not check:\n{}", bench.tool.detail(&format!("{}{}", checked.out, checked.err)))));
    }
    let run = bench.run(programs::NESTED_READ_FUNCTION, None).await?;
    Ok(Some(NestedRun { read, run }))
}

/// The clean pass: each program's clean run, judged alone.
fn clean_pass(facts: &Facts, clean: &[&ProgramRun], refusals: &programs::Refusals) -> PassReport {
    PassReport { pass: Pass::Clean, programs: clean.iter().map(|run| program_report(facts, Judging { pass: Pass::Clean, clean: run, run, refusals })).collect() }
}

/// Each trouble pass, each program run again with the vendor troubled and judged beside its clean run.
async fn trouble_passes(bench: &Bench<'_>, clean: &[&ProgramRun], refusals: &programs::Refusals) -> Result<Vec<PassReport>, Stop> {
    let facts = bench.facts;
    let mut passes = Vec::new();
    for pass in TROUBLE_PASSES {
        let trouble = pass.trouble(facts.slow_down.as_ref());
        let mut programs = Vec::new();
        for clean_run in clean.iter().filter(|run| pass.runs_read_program() || run.program != programs::READ_FUNCTION) {
            if !clean_run.result.as_ref().is_ok_and(|result| result.status == "completed") {
                programs.push(ProgramReport { program: clean_run.program.clone(), run_id: None, skipped: true, failures: Vec::new(), note: Some("skipped: its clean run failed".into()), troubled_nothing: false });
                continue;
            }
            let run = bench.run(&clean_run.program, trouble.clone()).await?;
            programs.push(program_report(facts, Judging { pass, clean: clean_run, run: &run, refusals }));
        }
        passes.push(PassReport { pass, programs });
    }
    Ok(passes)
}

/// A module's vendor as the kit stands in for it: the fake behind the proxy, and the shapes recorded from the real system, if any.
struct Vendor<'a> {
    bench: &'a Bench<'a>,
    fake_path: &'a str,
    /// The fake's own sign in paths, which neither its API description nor the recorded shapes cover.
    sign_in: &'a [String],
    recorded: Option<&'a Shapes>,
}

/// What vouches for the fake, and the messages of `runs` held against it.
async fn vouched(vendor: &Vendor<'_>, runs: &[&ProgramRun]) -> (RestsOn, Option<Messages>) {
    let traffic = proxy::Traffic { exchanges: runs.iter().flat_map(|run| &run.exchanges).collect(), fake_path: vendor.fake_path, sign_in: vendor.sign_in };
    vouched_by(vendor.bench.facts, vendor.recorded, &traffic).await
}

/// What vouches for the fake, and the messages of `traffic` held against it.
async fn vouched_by(facts: &Facts, recorded: Option<&Shapes>, traffic: &proxy::Traffic<'_>) -> (RestsOn, Option<Messages>) {
    let recorded_as = |shapes: &Shapes| Recorded { file: shapes::FILE_NAME.into(), recorded_at: shapes.recorded_at.clone() };
    let shape_messages = recorded.map(|shapes| shapes::messages_of(shapes, traffic));
    match &facts.description {
        Some(declared) => {
            let shapes = recorded.map(recorded_as);
            match description::load_description(declared).await {
                Ok(description) => {
                    let messages = description::messages_of(&description, traffic);
                    (RestsOn::Description { url: declared.url.clone(), file_name: description.file_name, sha256: description.sha256, shapes }, Some(messages.and(shape_messages)))
                }
                Err(error) => (
                    RestsOn::Description { url: declared.url.clone(), file_name: description::file_name_of(&declared.url), sha256: declared.sha256.clone(), shapes },
                    Some(Messages { checked: 0, failures: Vec::new(), could_not_check: Vec::new(), error: Some(error) }.and(shape_messages)),
                ),
            }
        }
        None => match recorded {
            Some(shapes) => (RestsOn::Shapes(recorded_as(shapes)), shape_messages),
            None => (RestsOn::Documentation, None),
        },
    }
}

fn report_path(facts: &Facts) -> String {
    facts.folder.join("kit-report.json").display().to_string()
}

/// `report` written beside the module and printed; its exit code (`Report::exit_code`).
fn reported(report: Report, options: &KitOptions) -> Result<i32, Stop> {
    reported_hiding(report, options, &roles::SecretValues::default())
}

/// `reported`, with each value in `hidden` replaced in the text printed and in the file written: they are pasted into pull requests.
fn reported_hiding(report: Report, options: &KitOptions, hidden: &roles::SecretValues) -> Result<i32, Stop> {
    let written_to = &report.written_to;
    let mut json = report.to_json();
    hidden.hide_in(&mut json);
    std::fs::write(written_to, format!("{}\n", json.to_json())).map_err(|e| Stop::Kit(format!("cannot write {written_to}: {e}")))?;
    if options.json {
        println!("{}", json.to_json());
    } else {
        print!("{}", hidden.hide(&report.to_text()));
    }
    Ok(report.exit_code())
}

/// Where the real system is: `--vendor-url` (it may carry a path the vendor's root lives under), else the first host the module says it reaches.
fn vendor_origin(facts: &Facts, options: &KitOptions) -> Result<String, String> {
    if let Some(url) = &options.vendor_url {
        return url::Url::parse(url).map(|_| url.trim_end_matches('/').to_string()).map_err(|e| format!("--vendor-url is not an address the kit can reach ({e})"));
    }
    match facts.reaches.first() {
        Some(host) if !host.contains('*') => Ok(format!("https://{host}")),
        _ => Err(format!("{} does not name one host it reaches; say where the real system is with --vendor-url", facts.module)),
    }
}

/// An address as a message shows it: without the user and password it may carry.
fn shown_address(url: &str) -> String {
    let Ok(mut parsed) = url::Url::parse(url) else { return "the --vendor-url address".into() };
    // Both fail only for an address that cannot carry a user, which then has none to hide.
    let _ = parsed.set_username("");
    let _ = parsed.set_password(None);
    let shown = parsed.to_string();
    if url.ends_with('/') { shown } else { shown.trim_end_matches('/').to_string() }
}

/// What the live read program connects with: the fake's declared argument names something only the fake has, so a module that declares one needs the person's own.
fn connect_argument(declared: Option<&str>, options: &KitOptions) -> Result<Option<String>, String> {
    match (declared, &options.connect_with) {
        (_, Some(given)) => Ok(Some(given.clone())),
        (Some(declared), None) => Err(format!("this module connects with an argument; pass yours with --connect-with, for example --connect-with '{declared}'")),
        (None, None) => Ok(None),
    }
}

/// What the module's own fake answers to the read program: the only path words and field names a live recording keeps.
/// It runs as a normal clean run does, with the module's declared answers and none of the person's.
async fn fake_answers(module: &str, facts: &Facts) -> Result<shapes::FakeAnswers, Stop> {
    let fake = start_fake(facts, FAKE_STARTS_WITHIN).await?;
    let proxy = Proxy::start(Upstream { origin: fake.origin.clone(), strip: String::new(), forward_host: true }, classify_of(facts)).await.map_err(Stop::Kit)?;
    let tool = Tool::in_temp_project(facts)?;
    tool::set_up(&tool, &Setup { facts, base_url: format!("{}{}", proxy.url, fake.path), settings: &[] }).await?;
    let plan = read_plan(&tool, &ConnectLine { module, with: facts.connect_with.as_deref() }, &facts.filters).await?;
    programs_in_place(&tool, &InPlace { facts, plan: &plan, connect_with: facts.connect_with.as_deref(), only_reads: true }).await?;
    let fake_path = fake.path.clone();
    fake.stop(&roles::SecretValues::default()).await;
    proxy.take();
    let run = Bench { facts, proxy: &proxy, tool: &tool, external: None }.run(programs::READ_FUNCTION, None).await?;
    if let Err(no_run) = &run.result {
        return Err(Stop::Module(format!("the read program failed against the fake, so nothing was sent to the real system: {}", no_run.why())));
    }
    Ok(shapes::fake_answers(&run.exchanges, &fake_path))
}

/// `--live`: one read of the person's real account, through a proxy that passes no write on. Only the shapes of the answers are kept.
async fn live(module: &str, facts: Facts, options: &KitOptions) -> Result<i32, Stop> {
    let connect_with = connect_argument(facts.connect_with.as_deref(), options).map_err(Stop::Kit)?;
    let origin = vendor_origin(&facts, options).map_err(Stop::Kit)?;
    // A module's sign in addresses are absolute (`credentials.oauth2.tokenUrl`) and live mode does not move them, so the token exchange goes straight to the vendor, never through this proxy: no write is passed on.
    let classify = Classify { only_reads: facts.only_reads.clone(), exempt: Vec::new(), by_body: facts.kind_by_body.clone() };
    let proxy = Proxy::start(Upstream { origin: origin.clone(), strip: String::new(), forward_host: false }, classify).await.map_err(Stop::Kit)?;
    proxy.reads_only(true);
    // The project holds the person's credential; it is removed when this ends, by an error, by Ctrl-C and by SIGTERM too.
    let tool = Tool::in_temp_project(&facts)?.withholding_output();
    let account = Account { module, facts: &facts, options, proxy: &proxy, origin: &origin, tool: &tool, connect_with: connect_with.as_deref() };
    let recording = async {
        let fake = fake_answers(module, &facts).await?;
        record_shapes(&account, &fake).await
    };
    let shapes::Recording { answers, count, unrecorded_fields } = tokio::select! {
        recorded = recording => recorded?,
        () = interrupted() => return Err(Stop::Kit("stopped; the temporary project that held your credential was removed".into())),
    };
    drop(tool);
    let written_to = facts.folder.join(shapes::FILE_NAME);
    Shapes { recorded_at: jiff::Timestamp::now().to_string(), answers }.write(&facts.folder).map_err(Stop::Kit)?;
    let reminder = "Read the file before you commit it: it holds only the field names and path words your fake already uses, with their types.";
    let thin_fake = unrecorded_text(unrecorded_fields);
    if options.json {
        println!("{}", crate::json::Js::Obj(crate::obj! { "module" => Js::str(module), "answers" => Js::Num(count.into()), "unrecordedFields" => Js::Num(unrecorded_fields.into()), "writtenTo" => Js::str(&written_to.display().to_string()) }).to_json());
        thin_fake.iter().for_each(|said| eprintln!("{said}"));
        eprintln!("{reminder}");
    } else {
        println!("shapes of {count} {} written to {}", if count == 1 { "answer" } else { "answers" }, written_to.display());
        thin_fake.iter().for_each(|said| println!("{said}"));
        println!("{reminder}");
    }
    Ok(0)
}

/// A count and never a name: the names are the person's own, and a fake that lacks them is what the author needs to learn.
fn unrecorded_text(fields: usize) -> Option<String> {
    (fields > 0).then(|| format!("the real account answered {fields} {} your fake does not; they are not recorded", if fields == 1 { "field" } else { "fields" }))
}

/// The person's account, as live mode reaches it.
struct Account<'a> {
    module: &'a str,
    facts: &'a Facts,
    options: &'a KitOptions,
    proxy: &'a Proxy,
    origin: &'a str,
    tool: &'a Tool,
    connect_with: Option<&'a str>,
}

async fn record_shapes(account: &Account<'_>, fake: &shapes::FakeAnswers) -> Result<shapes::Recording, Stop> {
    let Account { module, facts, options, proxy, origin, tool, connect_with } = *account;
    tool::set_up_live(tool, &LiveSetup { facts, base_url: proxy.url.clone(), settings: &options.settings }).await?;
    let plan = read_plan(tool, &ConnectLine { module, with: connect_with }, &facts.filters).await?;
    programs_in_place(tool, &InPlace { facts, plan: &plan, connect_with, only_reads: true }).await?;
    proxy.take();
    let ran = tool::run_program(tool, programs::READ_FUNCTION).await;
    let exchanges = proxy.take();
    let refused = proxy.refused();
    if !refused.is_empty() {
        return Err(Stop::Module(refusal_text(&refused)));
    }
    let result = ran.map_err(|no_run| match no_run {
        NoRun::Kit(why) => Stop::Kit(why),
        NoRun::BeforeStart { .. } | NoRun::Unreadable(_) => Stop::Module(no_run.why().to_string()),
    })?;
    let recording = shapes::recorded(&exchanges, fake);
    let count = recording.count;
    // An address the kit cannot reach is where the person pointed it, not the module's doing.
    if count == 0 && exchanges.iter().any(|e| matches!(e.answer, proxy::Answered::Unreachable { .. })) {
        return Err(Stop::Kit(format!("could not reach the vendor at {}", shown_address(origin))));
    }
    if count == 0 {
        let seen = seen_text(&exchanges);
        return Err(Stop::Module(format!("the real system gave no JSON answer to record ({seen}); the read program ended {}", result.status)));
    }
    completed_against_the_real_system(&result, tool)?;
    Ok(recording)
}

/// Shapes are kept only from a read that completed: a failed one may hold answers the module could not read.
fn completed_against_the_real_system(result: &compare::RunResult, tool: &Tool) -> Result<(), Stop> {
    if result.status == "completed" {
        return Ok(());
    }
    let error = tool.detail(result.error.as_deref().unwrap_or("no error was given"));
    Err(Stop::Module(format!("the read program {} against the real system, so no shapes were written: {error}", result.status)))
}

/// A path can hold a name from the person's account, so live mode says how many requests, never where.
fn refusal_text(refused: &[String]) -> String {
    let methods = refused.iter().map(|request| request.split(' ').next().unwrap_or_default());
    format!("refused to send {} to the real system: --live only reads", counted_requests(methods.map(str::to_string)))
}

fn seen_text(exchanges: &[proxy::Exchange]) -> String {
    if exchanges.is_empty() {
        return "the program sent no request".to_string();
    }
    let by_answer = exchanges.iter().fold(std::collections::BTreeMap::<(String, Option<u16>), usize>::new(), |mut seen, e| {
        let status = match &e.answer {
            proxy::Answered::Passed { status, .. } => Some(*status),
            proxy::Answered::Troubled { .. } | proxy::Answered::Dropped { .. } | proxy::Answered::NeverSent { .. } | proxy::Answered::Unreachable { .. } | proxy::Answered::TooLong => None,
        };
        *seen.entry((e.method.clone(), status)).or_insert(0) += 1;
        seen
    });
    by_answer
        .into_iter()
        .map(|((method, status), n)| {
            let requests = counted_requests(std::iter::repeat_n(method, n));
            match status {
                Some(status) => format!("{requests} answered {status}"),
                None => requests,
            }
        })
        .collect::<Vec<_>>()
        .join("; ")
}

/// `1 POST request`, `2 POST requests, 1 DELETE request`.
fn counted_requests(methods: impl Iterator<Item = String>) -> String {
    let by_method = methods.fold(std::collections::BTreeMap::<String, usize>::new(), |mut counts, method| {
        *counts.entry(method).or_insert(0) += 1;
        counts
    });
    by_method.into_iter().map(|(method, n)| format!("{n} {method} {}", if n == 1 { "request" } else { "requests" })).collect::<Vec<_>>().join(", ")
}

/// The first of the operator's variables that change what a role bridge does (the file cap, a role's deadline, the calls it
/// runs at once and lets wait) that `read` finds set. Its bridge and the kit's own project inherit the kit's environment.
fn contract_number_overridden(read: &dyn Fn(&str) -> Option<String>) -> Option<&'static str> {
    crate::role_contract::BRIDGE_ENVS.iter().copied().find(|var| read(var).is_some())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_role_run_under_another_file_cap_deadline_or_call_count_is_no_verdict() {
        let set = |name: &'static str| move |var: &str| (var == name).then(|| "100".to_string());
        assert_eq!(contract_number_overridden(&set("LF_ROLE_FILE_MAX_BYTES")), Some("LF_ROLE_FILE_MAX_BYTES"));
        assert_eq!(contract_number_overridden(&set("LF_ROLE_FILES_DEADLINE_MS")), Some("LF_ROLE_FILES_DEADLINE_MS"));
        assert_eq!(contract_number_overridden(&set("LF_ROLE_OCR_DEADLINE_MS")), Some("LF_ROLE_OCR_DEADLINE_MS"));
        assert_eq!(contract_number_overridden(&set("LF_ROLE_WAKE_DEADLINE_MS")), Some("LF_ROLE_WAKE_DEADLINE_MS"));
        // The limiter's concurrency cases run through the bridge, so how many calls it runs at once changes what they see.
        for var in crate::role_contract::BRIDGE_ENVS.iter().copied() {
            assert_eq!(contract_number_overridden(&|name: &str| (name == var).then(|| "1".to_string())), Some(var));
        }
        assert_eq!(contract_number_overridden(&set("LF_ROLE_LIMITER_CALLS_IN_FLIGHT")), Some("LF_ROLE_LIMITER_CALLS_IN_FLIGHT"));
        assert_eq!(contract_number_overridden(&set("LF_ROLE_UNKNOWN")), None);
        assert_eq!(contract_number_overridden(&|_| None), None);
    }
    use super::tool::Place;

    fn to_refuse(expect: &str, may_reach: Vec<facts::RequestPattern>) -> facts::RefusedDelivery {
        facts::RefusedDelivery { name: "bad_signature".into(), content: facts::Content::FakeMakes("bad_signature".into()), may_reach, expect: expect.into() }
    }

    #[test]
    fn a_delivery_to_be_refused_passes_on_a_refusal_that_reached_nothing_and_fails_otherwise() {
        let refused = tool::Refusal::Refused { status: 401, code: "signature_invalid".into(), said: "signature did not verify for external \"kit_inbox\" (401)".into() };
        let delivery = to_refuse("signature_invalid", vec![]);
        assert_eq!(refusal_failures(&refused, &[], &delivery), Vec::<String>::new());
        let at = std::time::Instant::now();
        let read = passes::tests::exchange("GET", "/emails/e1", "", proxy::Answered::Passed { status: 200, headers: Vec::new(), body: Vec::new(), at });
        assert_eq!(
            refusal_failures(&refused, std::slice::from_ref(&read), &delivery),
            vec!["GET /emails/e1 reached the vendor while the module took a delivery it is to refuse: refuse it before any request, or allow the request with mayReach".to_string()]
        );
        let reading = to_refuse("signature_invalid", vec![facts::RequestPattern { method: "GET".into(), path: "/emails/{id}".into() }]);
        assert_eq!(refusal_failures(&refused, std::slice::from_ref(&read), &reading), Vec::<String>::new());
        let taken = tool::Refusal::Taken { started: vec!["'read_attachment'".into()] };
        assert_eq!(refusal_failures(&taken, &[], &delivery), vec!["the module took the delivery, which it is expected to refuse, and it started 'read_attachment': make the module's door refuse it, or declare it in lf.kit.deliveries.programs if it is to be taken".to_string()]);
        assert!(refusal_failures(&tool::Refusal::Taken { started: vec![] }, &[], &delivery)[0].starts_with("the module took the delivery, which it is expected to refuse (it started no program)"));
        let failed = tool::Refusal::Failed { said: "delivery refused: internal (500)".into() };
        assert_eq!(refusal_failures(&failed, &[], &delivery), vec!["the delivery was not refused, the door failed: delivery refused: internal (500); a refusal answers 4xx".to_string()]);
    }

    #[test]
    fn a_refusal_for_another_reason_than_the_expected_code_is_not_a_pass() {
        let refused = |status: u16, code: &str| tool::Refusal::Refused { status, code: code.into(), said: format!("delivery refused: {code} ({status})") };
        let delivery = to_refuse("signature_invalid", vec![]);
        for (status, code) in [(400, "payload_mismatch"), (404, "subscription_not_found"), (404, "unknown_provider"), (400, "provider_mismatch"), (405, "method_not_allowed"), (413, "too_large")] {
            assert_eq!(
                refusal_failures(&refused(status, code), &[], &delivery),
                vec![format!("the door refused the delivery with the code {code} ({status}), and the declaration expects signature_invalid: a refusal for another reason does not show the module checks what this delivery gets wrong; make the delivery wrong in that one way, or name the code with expect")]
            );
        }
        assert!(refusal_failures(&refused(401, ""), &[], &delivery)[0].contains("with no code (401)"));
        assert_eq!(refusal_failures(&refused(400, "payload_mismatch"), &[], &to_refuse("payload_mismatch", vec![])), Vec::<String>::new());
    }

    #[test]
    fn the_closing_text_counts_the_fields_the_fake_lacks_and_says_nothing_for_none() {
        assert_eq!(unrecorded_text(14).as_deref(), Some("the real account answered 14 fields your fake does not; they are not recorded"));
        assert_eq!(unrecorded_text(1).as_deref(), Some("the real account answered 1 field your fake does not; they are not recorded"));
        assert_eq!(unrecorded_text(0), None);
    }

    #[test]
    fn the_live_refusal_names_how_many_requests_and_never_a_path() {
        let refused = vec!["POST /v1/customers/acme-corp".to_string(), "DELETE /v1/deals/7".to_string(), "POST /v1/customers/globex".to_string()];
        let said = refusal_text(&refused);
        assert_eq!(said, "refused to send 1 DELETE request, 2 POST requests to the real system: --live only reads");
        assert!(!said.contains("acme") && !said.contains("v1"), "{said}");
        assert_eq!(refusal_text(&refused[..1]), "refused to send 1 POST request to the real system: --live only reads");
    }

    #[test]
    fn the_list_of_what_the_program_asked_holds_no_path() {
        let at = std::time::Instant::now();
        let got = |path: &str| passes::tests::exchange("GET", path, "", proxy::Answered::Passed { status: 404, headers: Vec::new(), body: Vec::new(), at });
        let said = seen_text(&[got("/v1/customers/acme-corp"), got("/v1/customers/globex")]);
        assert_eq!(said, "2 GET requests answered 404");
        assert_eq!(seen_text(&[]), "the program sent no request");
    }

    fn options(live: bool, connect_with: Option<&str>) -> KitOptions {
        KitOptions { json: false, live, vendor_url: None, connect_with: connect_with.map(str::to_string), settings: Vec::new() }
    }

    #[test]
    fn a_live_run_takes_the_persons_own_connect_argument_and_never_the_fakes() {
        let declared = Some("{ base: \"Pipeline Tracker\" }");
        assert_eq!(
            connect_argument(declared, &options(true, None)),
            Err("this module connects with an argument; pass yours with --connect-with, for example --connect-with '{ base: \"Pipeline Tracker\" }'".to_string())
        );
        assert_eq!(connect_argument(declared, &options(true, Some("{ base: \"Mine\" }"))), Ok(Some("{ base: \"Mine\" }".to_string())));
        assert_eq!(connect_argument(None, &options(true, None)), Ok(None));
    }

    #[test]
    fn connect_with_and_vendor_url_are_refused_by_name_without_live() {
        assert_eq!(refused_without_live(&options(false, Some("x"))), Err("--connect-with goes with --live: it is what your own account connects with".to_string()));
        let with_vendor = KitOptions { vendor_url: Some("http://x".into()), ..options(false, None) };
        assert_eq!(refused_without_live(&with_vendor), Err("--vendor-url goes with --live: it says where the real system is".to_string()));
        assert_eq!(refused_without_live(&options(true, Some("x"))), Ok(()));
        assert_eq!(refused_without_live(&options(false, None)), Ok(()));
    }

    #[test]
    fn a_vendor_address_is_shown_without_its_user_and_password() {
        assert_eq!(shown_address("https://me:pa55@api.example.com/v1"), "https://api.example.com/v1");
        assert_eq!(shown_address("https://me@api.example.com"), "https://api.example.com");
        assert_eq!(shown_address("http://127.0.0.1:9/v1"), "http://127.0.0.1:9/v1");
    }

    fn facts_with(kit: &str) -> (Facts, std::path::PathBuf) {
        let module = std::env::temp_dir().join(format!("lf-kit-facts-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&module).unwrap();
        std::fs::write(module.join("package.json"), format!(r#"{{ "lf": {{ "kit": {{ "fake": ["true"], "credential": {{ "answers": [] }}{kit} }} }} }}"#)).unwrap();
        (facts::facts_in("@lf/x", &module).unwrap(), module)
    }

    /// The account's types read `tries` times, answered with a server error each time, half a second apart.
    fn types_read_failing(tries: u64) -> Vec<proxy::Exchange> {
        let start = std::time::Instant::now();
        (0..tries)
            .map(|i| {
                let at = start + Duration::from_millis(i * 500);
                proxy::Exchange { sent_at: at, ..passes::tests::exchange("GET", "/v0/meta/bases", "", proxy::Answered::Troubled { status: 500, asked_wait: None, at: at + Duration::from_millis(1) }) }
            })
            .collect()
    }

    fn stopped(error: &str, exchanges: Vec<proxy::Exchange>) -> ProgramRun {
        ProgramRun { program: "kit_reads".into(), result: Err(NoRun::BeforeStart { error: error.into(), took: Duration::from_secs(3), said: format!("listen-fire run kit_reads: {error}"), door: false }), exchanges }
    }

    fn clean_reads() -> ProgramRun {
        ProgramRun { program: "kit_reads".into(), result: Ok(compare::tests::run_returning(r#"{"Things":[]}"#)), exchanges: Vec::new() }
    }

    const GAVE_UP: &str = "Remote adapter error: Airtable GET /v0/meta/bases failed: HTTP 500 after 5 attempts (waited 2.0s)";

    #[test]
    fn a_run_that_stopped_before_it_started_passes_where_the_pass_expects_a_failure() {
        let (facts, folder) = facts_with("");
        let report = program_report(&facts, Judging { refusals: &Default::default(), pass: Pass::FailsEveryTimeReads, clean: &clean_reads(), run: &stopped(GAVE_UP, types_read_failing(5)) });
        assert_eq!((report.failures, report.note.as_deref(), report.skipped), (Vec::<String>::new(), Some("gave up after 5 tries, 2.0 s, before the run started"), false));

        let refused = stopped("credential \"kit_test\" was refused — module \"@lf/x\" says: refused (401)", vec![passes::tests::exchange("GET", "/v0/meta/bases", "", proxy::Answered::Troubled { status: 401, asked_wait: None, at: std::time::Instant::now() })]);
        let report = program_report(&facts, Judging { refusals: &Default::default(), pass: Pass::NotSignedIn, clean: &clean_reads(), run: &refused });
        assert_eq!((report.failures, report.note.as_deref()), (Vec::<String>::new(), Some("1 try, error names the connection kit_test, before the run started")));
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn a_door_that_failed_under_not_signed_in_passes_only_when_its_error_names_the_credential() {
        let (facts, folder) = facts_with("");
        let door = |error: &str| ProgramRun {
            result: Err(NoRun::BeforeStart { error: error.into(), took: Duration::from_secs(1), said: format!("the delivery for 'kit_reads' was not taken: {error}"), door: true }),
            ..stopped("", vec![passes::tests::exchange("GET", "/emails/e1", "", proxy::Answered::Troubled { status: 401, asked_wait: None, at: std::time::Instant::now() })])
        };
        let judged = |error: &str| program_report(&facts, Judging { refusals: &Default::default(), pass: Pass::NotSignedIn, clean: &clean_reads(), run: &door(error) });
        let named = judged("delivery refused: internal (500): credential \"kit_test\" was refused");
        assert_eq!((named.failures, named.note.as_deref()), (Vec::<String>::new(), Some("1 try, error names the connection kit_test, before the run started")));
        // A crash in the module's own code names the module and no credential.
        let crashed = judged("delivery refused: internal (500): module \"@lf/x\" threw TypeError: x is undefined");
        assert_eq!((crashed.failures, crashed.note), (vec!["the door's error does not name the connection kit_test: a door that reads the vendor says which credential the vendor refused".to_string()], None));
        // A program run by hand keeps the module's name as enough.
        let by_hand = program_report(&facts, Judging { refusals: &Default::default(), pass: Pass::NotSignedIn, clean: &clean_reads(), run: &stopped("module \"@lf/x\" says: refused", vec![passes::tests::exchange("GET", "/v0/meta/bases", "", proxy::Answered::Troubled { status: 401, asked_wait: None, at: std::time::Instant::now() })]) });
        assert_eq!(by_hand.failures, Vec::<String>::new());
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn a_write_program_that_stopped_before_it_started_under_not_signed_in_says_so() {
        let (facts, folder) = facts_with("");
        let clean = ProgramRun { program: "create_thing".into(), result: Ok(passes::tests::created_run()), exchanges: Vec::new() };
        let refused = vec![passes::tests::exchange("GET", "/v0/meta/bases", "", proxy::Answered::Troubled { status: 401, asked_wait: None, at: std::time::Instant::now() })];
        let run = ProgramRun { program: "create_thing".into(), ..stopped("credential \"kit_test\" was refused", refused) };
        let report = program_report(&facts, Judging { refusals: &Default::default(), pass: Pass::NotSignedIn, clean: &clean, run: &run });
        assert_eq!((report.failures, report.note.as_deref(), report.run_id), (Vec::<String>::new(), Some("1 try, error names the connection kit_test, before the run started"), None));
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn a_run_that_stopped_before_it_started_is_held_to_the_passes_limits() {
        let (facts, folder) = facts_with("");
        let report = program_report(&facts, Judging { refusals: &Default::default(), pass: Pass::FailsEveryTimeReads, clean: &clean_reads(), run: &stopped(GAVE_UP, types_read_failing(11)) });
        assert_eq!(report.failures, vec!["kept trying: 11 attempts of GET /v0/meta/bases".to_string()]);
        let report = program_report(&facts, Judging { refusals: &Default::default(), pass: Pass::NotSignedIn, clean: &clean_reads(), run: &stopped("refused", vec![passes::tests::exchange("GET", "/v0/meta/bases", "", proxy::Answered::Troubled { status: 401, asked_wait: None, at: std::time::Instant::now() })]) });
        assert_eq!(report.failures, vec!["the error does not name the connection".to_string()]);
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn a_run_that_stopped_before_it_started_fails_where_the_pass_expects_the_clean_result() {
        let (facts, folder) = facts_with("");
        let report = program_report(&facts, Judging { refusals: &Default::default(), pass: Pass::ServerErrorReads, clean: &clean_reads(), run: &stopped(GAVE_UP, types_read_failing(1)) });
        assert_eq!(report.failures, vec![format!("listen-fire run kit_reads: {GAVE_UP}")]);
        let (oauth, oauth_folder) = facts_with(r#", "oauth": { "authorizePath": "/oauth/authorize", "tokenPath": "/oauth/token", "clientId": "i", "clientSecret": "s" }"#);
        let report = program_report(&oauth, Judging { refusals: &Default::default(), pass: Pass::NotSignedIn, clean: &clean_reads(), run: &stopped("refused by kit_test", types_read_failing(1)) });
        assert_eq!(report.failures, vec!["listen-fire run kit_reads: refused by kit_test".to_string()]);
        let unreadable = ProgramRun { program: "kit_reads".into(), result: Err(NoRun::Unreadable("listen-fire run kit_reads printed no JSON".into())), exchanges: types_read_failing(5) };
        assert_eq!(program_report(&facts, Judging { refusals: &Default::default(), pass: Pass::FailsEveryTimeReads, clean: &clean_reads(), run: &unreadable }).failures, vec!["listen-fire run kit_reads printed no JSON".to_string()]);
        let _ = std::fs::remove_dir_all(folder);
        let _ = std::fs::remove_dir_all(oauth_folder);
    }

    /// A vendor's authorize page: it sends the browser back with a code, as a fake's sign in does.
    async fn authorize_page() -> String {
        use http_body_util::Full;
        use hyper::service::service_fn;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
        tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else { continue };
                tokio::spawn(async move {
                    let service = service_fn(|_request: hyper::Request<hyper::body::Incoming>| async {
                        hyper::Response::builder().status(302).header("location", "http://127.0.0.1:1/back?code=c1").body(Full::new(bytes::Bytes::new()))
                    });
                    let _ = hyper::server::conn::http1::Builder::new().serve_connection(hyper_util::rt::TokioIo::new(stream), service).await;
                });
            }
        });
        origin
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "current_thread")]
    async fn a_module_that_signs_in_with_oauth_signs_in_again_on_each_fresh_fake() {
        use std::os::unix::fs::PermissionsExt;
        tokio::task::LocalSet::new()
            .run_until(async {
                let root = std::env::temp_dir().join(format!("lf-kit-oauth-{}", uuid::Uuid::new_v4()));
                let (module, project) = (root.join("module"), root.join("project"));
                std::fs::create_dir_all(&project).unwrap();
                std::fs::create_dir_all(&module).unwrap();
                let vendor = authorize_page().await;
                let manifest = format!(
                    r#"{{ "lf": {{ "kit": {{ "fake": ["sh", "-c", "echo listening {vendor}; sleep 30"], "credential": {{ "answers": [] }},
                        "oauth": {{ "authorizePath": "/oauth/authorize", "tokenPath": "/oauth/token", "clientId": "id", "clientSecret": "secret" }} }} }} }}"#
                );
                std::fs::write(module.join("package.json"), manifest).unwrap();
                let facts = facts::facts_in("@lf/x", &module).unwrap();
                let proxy = Proxy::start(Upstream { origin: "http://127.0.0.1:1".into(), strip: String::new(), forward_host: true }, classify_of(&facts)).await.unwrap();
                let log = root.join("commands.log");
                let exe = root.join("lf.sh");
                let script = format!(
                    "#!/bin/sh\necho \"$*\" >> {log}\ncase \"$1 $2\" in\n  'credential add') echo '{proxy}/oauth/authorize?state=s'; read back; exit 0;;\n  'run '*) echo '{{\"error\":\"the run stopped\"}}'; exit 1;;\nesac\nexit 0\n",
                    log = log.display(),
                    proxy = proxy.url,
                );
                std::fs::write(&exe, script).unwrap();
                std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
                let tool = Tool::at(Place { exe, dir: project }, &facts);

                let run = Bench { facts: &facts, proxy: &proxy, tool: &tool, external: None }.run(programs::READ_FUNCTION, Some(Trouble::NotSignedIn)).await.unwrap();
                assert_eq!(run.result.err().as_ref().map(NoRun::why), Some("listen-fire run kit_reads: the run stopped"));
                let commands: Vec<String> = std::fs::read_to_string(&log).unwrap().lines().map(|line| line.split(' ').take(3).collect::<Vec<_>>().join(" ")).collect();
                assert_eq!(commands, vec!["credential delete kit_test", "credential add --module", "run kit_reads --record"]);
                assert!(run.exchanges.is_empty(), "the sign in's own requests are not the program's");
                drop(tool);
                let _ = std::fs::remove_dir_all(&root);
            })
            .await;
    }

    #[test]
    fn live_mode_writes_no_shapes_from_a_run_that_failed() {
        let facts = facts::facts_of(facts::Declared { module: "@lf/x", folder: std::path::Path::new("/nonexistent/x"), package: &serde_json::json!({ "lf": { "kit": { "fake": ["true"], "credential": { "answers": [] } } } }) }).unwrap();
        let place = Place { exe: std::path::PathBuf::from("/nonexistent/lf"), dir: std::env::temp_dir().join(format!("lf-kit-none-{}", uuid::Uuid::new_v4())) };
        let tool = Tool::at(place, &facts).withholding_output();
        let failed = compare::RunResult { status: "failed".into(), error: Some("Pipeline Tracker has no field Stage".into()), ..compare::tests::run_returning("null") };
        let Err(Stop::Module(said)) = completed_against_the_real_system(&failed, &tool) else { panic!("a failed live run was kept") };
        assert!(said.starts_with("the read program failed against the real system, so no shapes were written: "), "{said}");
        assert!(!said.contains("Pipeline Tracker"), "{said}");
        assert!(completed_against_the_real_system(&compare::tests::run_returning("null"), &tool).is_ok());
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "current_thread")]
    async fn a_sign_in_that_fails_on_a_fresh_fake_stops_the_kit_as_the_modules_failure_and_no_program_runs() {
        use std::os::unix::fs::PermissionsExt;
        tokio::task::LocalSet::new()
            .run_until(async {
                let root = std::env::temp_dir().join(format!("lf-kit-signin-{}", uuid::Uuid::new_v4()));
                let (module, project) = (root.join("module"), root.join("project"));
                std::fs::create_dir_all(&project).unwrap();
                std::fs::create_dir_all(&module).unwrap();
                let manifest = r#"{ "lf": { "kit": { "fake": ["sh", "-c", "echo listening http://127.0.0.1:1; sleep 30"], "credential": { "answers": [] },
                        "oauth": { "authorizePath": "/oauth/authorize", "tokenPath": "/oauth/token", "clientId": "id", "clientSecret": "secret" } } } }"#;
                std::fs::write(module.join("package.json"), manifest).unwrap();
                let facts = facts::facts_in("@lf/x", &module).unwrap();
                let proxy = Proxy::start(Upstream { origin: "http://127.0.0.1:1".into(), strip: String::new(), forward_host: true }, classify_of(&facts)).await.unwrap();
                let log = root.join("commands.log");
                let exe = root.join("lf.sh");
                let script = format!("#!/bin/sh\necho \"$*\" >> {log}\ncase \"$1 $2\" in\n  'credential add') echo 'the token exchange was refused' >&2; exit 3;;\nesac\nexit 0\n", log = log.display());
                std::fs::write(&exe, script).unwrap();
                std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
                let tool = Tool::at(Place { exe, dir: project }, &facts);

                let Some(Stop::Module(said)) = Bench { facts: &facts, proxy: &proxy, tool: &tool, external: None }.run(programs::READ_FUNCTION, None).await.err() else { panic!("a sign in that fails stops the kit, as the module's failure") };
                assert!(said.starts_with("the kit could not sign in again on a fresh fake: "), "{said}");
                assert!(said.contains("the token exchange was refused"), "{said}");
                assert!(!said.contains("FAIL") && !said.contains("kit_reads"), "{said}");
                let commands = std::fs::read_to_string(&log).unwrap();
                assert!(!commands.lines().any(|line| line.starts_with("run ")), "no program ran: {commands}");
                drop(tool);
                let _ = std::fs::remove_dir_all(&root);
            })
            .await;
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "current_thread")]
    async fn a_live_program_that_does_not_check_does_not_repeat_what_check_printed() {
        use std::os::unix::fs::PermissionsExt;
        let root = std::env::temp_dir().join(format!("lf-kit-check-{}", uuid::Uuid::new_v4()));
        let (module, project) = (root.join("module"), root.join("project"));
        std::fs::create_dir_all(project.join("movements")).unwrap();
        std::fs::create_dir_all(&module).unwrap();
        std::fs::write(module.join("package.json"), r#"{ "lf": { "kit": { "fake": ["true"], "credential": { "answers": [] } } } }"#).unwrap();
        let exe = root.join("check.sh");
        std::fs::write(&exe, "#!/bin/sh\necho 'movements/kit_reads.mvt:3: no type Pipeline Tracker' >&2\nexit 1\n").unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
        let facts = facts::facts_in("@lf/x", &module).unwrap();
        let plan = ReadPlan { collections: Vec::new(), writable: Vec::new(), unfollowed: Vec::new(), refusals: Default::default(), filters: Vec::new() };
        let in_place = InPlace { facts: &facts, plan: &plan, connect_with: None, only_reads: true };

        let live = Tool::at(Place { exe: exe.clone(), dir: project.clone() }, &facts).withholding_output();
        let Err(Stop::Module(said)) = programs_in_place(&live, &in_place).await else { panic!("a program that does not check is the module's failure") };
        assert!(said.starts_with("the program kit_reads does not check"), "{said}");
        assert!(!said.contains("Pipeline Tracker"), "{said}");
        drop(live);

        std::fs::create_dir_all(project.join("movements")).unwrap();
        let normal = Tool::at(Place { exe, dir: project }, &facts);
        assert!(matches!(programs_in_place(&normal, &in_place).await, Err(Stop::Module(said)) if said.contains("Pipeline Tracker")));
        drop(normal);
        let _ = std::fs::remove_dir_all(&root);
    }
}
