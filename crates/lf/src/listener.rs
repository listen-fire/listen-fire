//! The listening half of `listen-fire serve` (the `serve` cargo feature): the hyper
//! listener, the inbound doors, the models door and the work queue's drain. A
//! light build leaves it out; `listen-fire cancel` and `listen-fire run --webhook`
//! (src/serve.rs) need no listener. The callback door retired at 0.13: its
//! path answers that it is gone.
//!
//! `--doors-only` (or `LF_DOORS_ONLY=1`) is serve for compute billed by the
//! request, which is frozen or stopped once a response is sent: nothing
//! drains in this process, and `/hooks/…` queues its events instead of
//! running them inside the request. Workers (`listen-fire drain`) run the work, started
//! by the wake slot's module (crate::wake) or a schedule.


use std::cell::RefCell;
use std::io::Write;
use std::rc::Rc;
use std::time::Duration;

use tokio::net::TcpListener;
use tokio::sync::{Notify, watch};

use crate::backend::StoreSpec;
use crate::doors::{EventSink, LfDoors, Noting, deliver_noting, hook_target};
use crate::http::{Request, Response, decode_component};
use crate::inbound::{Answer, Delivery, DeliverySource, InboundStore, Push, PushStore, TextBody, answer_delivery, answer_push};
use crate::json::{Js, Obj};
#[cfg(feature = "oauth")]
use crate::oauth_signin::deliver_public_redirect;
#[cfg(not(feature = "oauth"))]
fn deliver_public_redirect(_: &std::path::Path, _: &str) -> (u16, String) {
    (404, "this listen-fire was built without the `oauth` feature, so it takes no sign-in redirect".into())
}
use crate::obj;
use crate::project::Project;
use crate::runs::{DEFAULT_PORT, Opening, Role, RunOutcome, Session, WORK_ROWS_PER_DRAIN, open_session};
use crate::serve::{HOST_URL, MODELS_DOOR_URL, externals_host_url};

pub const MAX_BODY_BYTES: usize = 1024 * 1024;
/// The OCR door's limit: a module's file, base64 (a 64 MB PDF, the
/// platform's own ceiling for reading one, and the JSON around it).
const MAX_OCR_BODY_BYTES: usize = 96 * 1024 * 1024;

/// What a request's body may hold: a file to read at the OCR door, else the
/// doors' megabyte. Only a module listen-fire started holds the door's token, but the
/// body is read before the token is checked, so the larger limit is the
/// door's alone.
fn body_limit(path: &str) -> usize {
    match segments(path, "/api/public/adapter/").as_deref() {
        Some([_, "ocr"]) => MAX_OCR_BODY_BYTES,
        _ => MAX_BODY_BYTES,
    }
}
/// The webhook door's own limit, the hosted door's: a delivery is a
/// notification, and a provider's bigger one carries ids to pull.
const MAX_DELIVERY_BYTES: usize = 100 * 1024;
/// How often due work is drained when nothing pokes it.
const TICK: Duration = Duration::from_millis(1000);
/// Where a provider's OAuth redirect for `listen-fire credential add --public` lands.
const PUBLIC_CALLBACK_PATH: &str = "/oauth/callback";

/// Open the models door alone, unless this process already serves its doors.
pub async fn open_models_door() -> Result<(), String> {
    if externals_host_url().is_some() {
        return Ok(());
    }
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.map_err(|e| format!("the models door: {e}"))?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let _ = MODELS_DOOR_URL.set(format!("http://127.0.0.1:{port}"));
    tokio::task::spawn_local(crate::http::serve(listener, body_limit, move |request| {
        async move {
            if request.method == "POST" {
                match segments(&request.path, "/api/public/adapter/").as_deref() {
                    Some([module, "models"]) => return models_door(module, &request).await,
                    Some([_, "ocr"]) => return ocr_door(&request).await,
                    Some([_, crate::records_door::DOOR_VERB]) => return records_door(&request),
                    Some([module, crate::plugin_answers::DOOR_VERB]) => return plugins_door(module, &request),
                    Some([module, crate::limits_door::DOOR_VERB]) => return limits_door(module, &request).await,
                    _ => {}
                }
            }
            Response::json(404, &Js::Obj(obj! { "error" => Js::str("not_found"), "message" => Js::str("outside listen-fire serve, listen-fire serves only the models, OCR, records, plugins and limits doors") }))
        }
    }));
    Ok(())
}

/// How `listen-fire serve` runs.
pub struct Serving<'a> {
    pub ephemeral: bool,
    pub store: &'a StoreSpec,
    pub port: Option<&'a str>,
    /// Only the doors: no drain in this process, `/hooks/…` queues.
    pub doors_only: bool,
}

/// `--doors-only`, or `LF_DOORS_ONLY` (`1`/`true`; empty, `0` or `false` is off).
pub fn doors_only(flag: bool, env: Option<&str>) -> Result<bool, String> {
    match env.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
        _ if flag => Ok(true),
        None | Some("" | "0" | "false") => Ok(false),
        Some("1" | "true") => Ok(true),
        Some(other) => Err(format!("LF_DOORS_ONLY is \"{other}\": set it to 1 (or true) for doors only, or leave it empty")),
    }
}

/// The most `/hooks` deliveries whose runs this process runs at once in tasks of their own. A delivery
/// past it is queued, as under `--doors-only`, and this process's drain runs it.
const HOOK_DELIVERIES_IN_FLIGHT: usize = 64;

/// How long the whole stop of `serve` may take, unless `LF_SERVE_STOP_WAIT_MS` says otherwise: the wait for
/// the `/hooks` deliveries whose runs are in flight, the releases to the limiter, and stopping the externals.
/// Under the 30 s many hosts give a process before they kill it, which would leave the externals running.
const STOP_BUDGET: Duration = Duration::from_secs(25);

/// The most of the budget kept for what follows the wait for runs: the limiter's step.
const STOP_RESERVED: Duration = Duration::from_secs(5);

/// How one stop spends its budget.
#[derive(Debug, PartialEq)]
struct StopBudget {
    whole: Duration,
    /// The part the wait for runs may take: the whole less a fifth of it, at most `STOP_RESERVED` (20 s of 25 s).
    runs: Duration,
}

impl StopBudget {
    fn of(whole: Duration) -> StopBudget {
        StopBudget { whole, runs: whole - STOP_RESERVED.min(whole / 5) }
    }
}

/// `LF_SERVE_STOP_WAIT_MS`: unset or blank gives `STOP_BUDGET`; zero means no wait; anything that is not a
/// whole number of milliseconds (a negative one included) stops `serve` before it starts.
fn stop_budget(raw: Option<&str>) -> Result<StopBudget, String> {
    match raw.map(str::trim).filter(|raw| !raw.is_empty()) {
        None => Ok(StopBudget::of(STOP_BUDGET)),
        Some(raw) => raw
            .parse::<u64>()
            .map(|ms| StopBudget::of(Duration::from_millis(ms)))
            .map_err(|_| format!("LF_SERVE_STOP_WAIT_MS is \"{raw}\": it must be a whole number of milliseconds, such as 25000")),
    }
}

/// A span of seconds as a line says it: to a tenth, without a trailing zero (`1`, `0.8`).
fn seconds(span: Duration) -> String {
    let tenths = (span.as_secs_f64() * 10.0).round() / 10.0;
    format!("{tenths}")
}

/// What every request the listener answers shares.
struct Listening {
    session: Rc<Session>,
    /// Wakes this process's drain; nothing waits on it under `--doors-only`.
    poke: Rc<Notify>,
    doors_only: bool,
    /// One place for each `/hooks` delivery whose runs are in flight (`HOOK_DELIVERIES_IN_FLIGHT`).
    hook_places: std::sync::Arc<tokio::sync::Semaphore>,
    /// The runs of each `/hooks` delivery in flight, so a stop can name those it cuts off.
    hooks_in_flight: Rc<HooksInFlight>,
    /// Set by a stop: no delivery is taken after it.
    stopping: std::cell::Cell<bool>,
}

/// The `/hooks` deliveries whose runs run in this process now, each with the runs it has minted.
#[derive(Default)]
struct HooksInFlight {
    next: std::cell::Cell<u64>,
    each: RefCell<std::collections::BTreeMap<u64, Rc<RefCell<crate::runs::Fired>>>>,
}

impl HooksInFlight {
    /// A delivery's runs, noted here until the guard is dropped.
    fn enter(self: &Rc<Self>) -> (Rc<RefCell<crate::runs::Fired>>, InFlight) {
        let id = self.next.get();
        self.next.set(id + 1);
        let fired = Rc::default();
        self.each.borrow_mut().insert(id, Rc::clone(&fired));
        (fired, InFlight { hooks: self.clone(), id })
    }

    /// Every run minted by a delivery still in flight, in the order minted.
    fn minted(&self) -> Vec<String> {
        self.each.borrow().values().flat_map(|fired| fired.borrow().minted.clone()).collect()
    }
}

/// One delivery's place in `HooksInFlight`, left as it is dropped, however its task ends.
struct InFlight {
    hooks: Rc<HooksInFlight>,
    id: u64,
}

impl Drop for InFlight {
    fn drop(&mut self) {
        self.hooks.each.borrow_mut().remove(&self.id);
    }
}

/// `listen-fire serve [--port N] [--doors-only]`: until SIGINT or SIGTERM.
pub async fn run(project: Project, serving: Serving<'_>) -> Result<i32, String> {
    let Serving { ephemeral, store, port, doors_only } = serving;
    let port = match port {
        None => DEFAULT_PORT,
        Some(text) => text.trim().parse::<u16>().map_err(|_| format!("--port {text}: expected a port number"))?,
    };
    // Loopback unless LF_BIND says otherwise: a container must listen on 0.0.0.0
    // for its platform's router to reach it.
    let bind = std::env::var("LF_BIND").ok().filter(|v| !v.trim().is_empty()).unwrap_or_else(|| "127.0.0.1".into());
    let listener = TcpListener::bind((bind.as_str(), port)).await.map_err(|e| format!("{bind}:{port}: {e}"))?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let _ = HOST_URL.set(format!("http://127.0.0.1:{port}"));
    let env: Vec<(String, String)> = std::env::vars().collect();
    crate::movements_slot::require_watch(&project, &env, "listen-fire serve")?;
    let role = if doors_only { Role::Doors } else { Role::Serve };
    let budget = stop_budget(std::env::var("LF_SERVE_STOP_WAIT_MS").ok().as_deref())?;
    // Accepting before the session opens: opening it calls modules (each
    // connection's describe), and a module that declares `hostLimits` asks
    // the limits door, on this listener, before its provider request. The
    // door needs no session, so it answers at once; every other request
    // waits until the session is open and its subscriptions reconciled.
    let (opened, listening) = watch::channel::<Option<Rc<Listening>>>(None);
    let doors = tokio::task::spawn_local(crate::http::serve(listener, body_limit, move |request| {
        let mut listening = listening.clone();
        async move {
            if let Some(response) = limits_door_request(&request).await {
                return response;
            }
            let opened = listening.wait_for(Option::is_some).await.ok().and_then(|opened| opened.clone());
            let Some(listening) = opened else {
                return Response::json(503, &Js::Obj(obj! { "error" => Js::str("unavailable"), "message" => Js::str("listen-fire serve stopped before it opened") }));
            };
            route(&listening, request).await.unwrap_or_else(|message| Response::json(500, &Js::Obj(obj! { "error" => Js::Str(message) })))
        }
    }));
    let session = open_session(project, &Opening { ephemeral, store, role, routes_listens: true }).await?;
    // Before the doors answer, so a delivery is verified by the secret the
    // source issued. A refresh registers again what its listens move.
    for line in crate::subscriptions::reconcile(&session).await {
        println!("{line}");
    }
    let session = Rc::new(session);
    // A file exposed to an external is fetched from this listener.
    session.documents.serve_at(port);
    let poke = Rc::new(Notify::new());
    let hook_places = std::sync::Arc::new(tokio::sync::Semaphore::new(HOOK_DELIVERIES_IN_FLIGHT));
    let listening = Rc::new(Listening { session: session.clone(), poke: poke.clone(), doors_only, hook_places, hooks_in_flight: Rc::default(), stopping: Default::default() });
    opened.send_replace(Some(listening.clone()));
    // In both modes: a doors-only process takes a changed set too, so a
    // newly imported external's door answers.
    let watching = tokio::task::spawn_local({
        let session = session.clone();
        async move { match session.watch_movements(&mut std::io::stdout()).await {} }
    });
    // Doors only, nothing drains here: the webhooks still follow the heads
    // the workers resolve (a drain follows them as it drains).
    let drain = if doors_only { tokio::task::spawn_local(follow_heads_forever(session.clone())) } else { tokio::task::spawn_local(drain_forever(session.clone(), poke.clone())) };
    let renewing = tokio::task::spawn_local(renew_forever(session.clone()));
    let mut stops = stops();
    println!("listen-fire serving on http://127.0.0.1:{port}/hooks/<external>/<install>");
    for line in hook_urls(&session, &format!("http://127.0.0.1:{port}")) {
        println!("{line}");
    }
    if doors_only {
        println!("doors only: nothing drains in this process; workers (`listen-fire drain`) run what the doors queue");
    }

    stops.asked().await;
    let began = tokio::time::Instant::now();
    // The limiter's step at the process's exit (main) is given what this budget has left.
    crate::limiter::end_exit_waits_by(began.into_std() + budget.whole);
    // The listener stays open while the runs in flight end: a module they call may ask its doors.
    listening.stopping.set(true);
    for task in [watching, drain] {
        task.abort();
        let _ = task.await;
    }
    // A second signal ends the wait: whoever sends it wants the process gone now.
    let (cut, waited) = cut_off(&listening, CutOff { wait: budget.runs, began, again: stops.asked() }).await;
    for run in cut {
        println!("run {run} was cut off by the stop: it had not ended {}s after listen-fire was asked to stop", seconds(waited));
    }
    for task in [doors, renewing] {
        task.abort();
        let _ = task.await;
    }
    for line in crate::subscriptions::leave(&session).await {
        println!("{line}");
    }
    // The last holder: the session goes; its module processes stop as listen-fire exits (crate::module_hosts::stop_all).
    drop(session);
    Ok(0)
}

/// How long the wait for runs lasts: `wait` from `began`, or until `again` (a second stop signal) ends.
struct CutOff<Again> {
    wait: Duration,
    began: tokio::time::Instant,
    again: Again,
}

/// Waits until no `/hooks` delivery's runs are in flight, or the wait ends: the runs still running then, by
/// id, and how long the stop had waited.
async fn cut_off(listening: &Listening, CutOff { wait, began, again }: CutOff<impl std::future::Future<Output = ()>>) -> (Vec<String>, Duration) {
    let places = u32::try_from(HOOK_DELIVERIES_IN_FLIGHT).unwrap_or(u32::MAX);
    let all_ended = async { matches!(tokio::time::timeout(wait, listening.hook_places.acquire_many(places)).await, Ok(Ok(_))) };
    let ended = tokio::select! {
        ended = all_ended => ended,
        () = again => false,
    };
    if ended {
        return (Vec::new(), began.elapsed());
    }
    let running = |run: &String| listening.session.store.run(run).ok().flatten().is_some_and(|row| row.status == "running");
    (listening.hooks_in_flight.minted().into_iter().filter(running).collect(), began.elapsed().min(wait))
}

/// Each connection whose sender posts to this listener, with the URL it
/// posts to: under lf.yaml's `publicUrl` when it names one, else this
/// listener's own. That is each connection a listen hears deliveries for,
/// and each connection a program makes to a module that announces arrivals
/// (`awaitKeys`): a run's `await` on a record of that module, or a press on
/// the buttons it wrote, is answered through that door, whether or not a
/// listen names the connection.
fn hook_urls(session: &Session, local: &str) -> Vec<String> {
    let set = session.file_set();
    let base = session.project.public_url.as_deref().unwrap_or(local);
    let takes_hooks = |external: &str, announcing: bool| {
        set.running.iter().any(|r| r.external.manifest.name == external && crate::doors::inbound_of(r).is_some() && (!announcing || r.methods.iter().any(|m| m == "awaitKeys")))
    };
    let mut seen = std::collections::BTreeSet::new();
    for listen in &set.listens {
        let Some(credential) = &listen.credential else { continue };
        if takes_hooks(&listen.adapter, false) {
            seen.insert((listen.adapter.clone(), credential.clone()));
        }
    }
    for (written, credential) in connections(set.parsed()) {
        let external = crate::catalog::adapter_named(&set.catalog, &written);
        if takes_hooks(&external, true) {
            seen.insert((external, credential));
        }
    }
    seen.into_iter().filter_map(|(external, credential)| Some(format!("{external} {credential}: {}", hook_url(base, &external, &credential)?))).collect()
}

/// Every `connect … using <credential>` the files write, at any depth, as
/// (module, credential), each named as imported (an alias read back).
fn connections(files: &[Rc<crate::sources::Parsed>]) -> std::collections::BTreeSet<(String, String)> {
    use movement_parser::ast::{RValue, Statement};
    fn walk(statements: &[Statement], originals: &std::collections::BTreeMap<String, String>, out: &mut std::collections::BTreeSet<(String, String)>) {
        for statement in statements {
            let construct = match statement {
                Statement::Assign(assign) => match &assign.value {
                    RValue::Construct { construct } => Some(construct),
                    _ => None,
                },
                Statement::Listen(listen) => listen.construct.as_ref(),
                Statement::Movement(movement) => {
                    walk(&movement.body, originals, out);
                    None
                }
                _ => None,
            };
            let Some(construct) = construct else { continue };
            let construction = crate::secrets::construction_of(construct, originals);
            if let Some(credential) = construction.credential {
                out.insert((construction.adapter, credential));
            }
        }
    }
    let mut out = std::collections::BTreeSet::new();
    for file in files {
        let Ok(program) = &file.program else { continue };
        let mut originals = std::collections::BTreeMap::new();
        for statement in &program.statements {
            if let movement_parser::ast::Statement::Import(import) = statement {
                for name in &import.names {
                    if let Some(alias) = &name.alias {
                        originals.insert(alias.clone(), name.name.clone());
                    }
                }
            }
        }
        walk(&program.statements, &originals, &mut out);
    }
    out
}

/// `<base>/hooks/<external>/<credential>`, each segment percent-encoded.
fn hook_url(base: &str, external: &str, credential: &str) -> Option<String> {
    let mut url = url::Url::parse(base).ok()?;
    url.path_segments_mut().ok()?.pop_if_empty().extend(["hooks", external, credential]);
    Some(url.to_string())
}

/// What `listen-fire serve` waits on: each SIGINT or SIGTERM, in turn. The handlers are in place from
/// `stops()`, not from the first await: a signal sent the moment the serving line is printed stops the
/// process in order, not by the signal's default action, and a second one is kept for the next `asked`.
#[cfg(unix)]
struct Stops {
    interrupt: Option<tokio::signal::unix::Signal>,
    terminate: Option<tokio::signal::unix::Signal>,
}

#[cfg(unix)]
fn stops() -> Stops {
    use tokio::signal::unix::{SignalKind, signal};
    Stops { interrupt: signal(SignalKind::interrupt()).ok(), terminate: signal(SignalKind::terminate()).ok() }
}

#[cfg(unix)]
impl Stops {
    async fn asked(&mut self) {
        let Stops { interrupt, terminate } = self;
        let interrupted = async {
            match interrupt {
                Some(interrupt) => interrupt.recv().await,
                None => tokio::signal::ctrl_c().await.ok(),
            }
        };
        let terminated = async {
            match terminate {
                Some(terminate) => terminate.recv().await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            _ = interrupted => {}
            _ = terminated => {}
        }
    }
}

#[cfg(not(unix))]
struct Stops;

#[cfg(not(unix))]
fn stops() -> Stops {
    Stops
}

#[cfg(not(unix))]
impl Stops {
    async fn asked(&mut self) {
        let _ = tokio::signal::ctrl_c().await;
    }
}

/// The drain: one pass at a time in this process (the run lease keeps any
/// other listen-fire process from stepping the same run meanwhile); a poke while a
/// pass runs is one more pass after it.
async fn drain_forever(session: Rc<Session>, poke: Rc<Notify>) {
    let mut tick = tokio::time::interval(TICK);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            _ = tick.tick() => {}
            () = poke.notified() => {}
        }
        match session.drain_work(WORK_ROWS_PER_DRAIN, &mut std::io::stdout()).await {
            Ok((_, outcomes)) => log_runs(&outcomes),
            Err(message) => println!("drain failed: {message}"),
        }
        session.collect_beside(crate::limiter::now_ms());
    }
}

/// A doors-only server's webhooks moved with the heads its listens are
/// resolved to elsewhere (crate::resolve::watch_kept), every TICK.
async fn follow_heads_forever(session: Rc<Session>) {
    let mut tick = tokio::time::interval(TICK);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tick.tick().await;
        if let Err(message) = session.follow_kept_heads(&session.file_set()).await {
            println!("following the listens' heads failed: {message}");
        }
    }
}

/// What this runner holds, said again on a timer of its own. A long pass of the
/// drain or a store that errors must not stop it: the entries would lapse while
/// the runner still listens, and another runner would remove its webhooks.
async fn renew_forever(session: Rc<Session>) {
    let every = session.registrations.renewal_every();
    let mut tick = tokio::time::interval_at(tokio::time::Instant::now() + every, every);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tick.tick().await;
        for line in crate::subscriptions::hold(&session).await {
            eprintln!("listen-fire: {line}");
        }
    }
}

/// Each run an entry stepped, as `listen-fire serve` logs it.
fn log_runs(outcomes: &[RunOutcome]) {
    let mut out = std::io::stdout();
    for o in outcomes {
        let _ = writeln!(out, "{}", run_line(o));
    }
}

fn run_line(o: &RunOutcome) -> String {
    let verb = if o.entry == "fired" { "run" } else { o.entry };
    let fired_by = o.fired_by.as_ref().map(|by| format!(" (fired by {by})")).unwrap_or_default();
    let error = o.error.as_ref().map(|e| format!(" — {e}")).unwrap_or_default();
    format!("{verb} {} {}:{}{fired_by} {}{error}", o.run_id, o.file, o.movement, o.status)
}

/// An outcome as the `/hooks` answer lists it.
fn outcome_js(o: &RunOutcome) -> Js {
    let mut out = obj! {
        "runId" => Js::str(&o.run_id),
        "file" => Js::str(&o.file),
        "movement" => Js::str(&o.movement),
        "entry" => Js::str(o.entry),
        "status" => Js::str(&o.status),
        "writes" => Js::Num((o.writes.len() as u64).into()),
    };
    if let Some(captured) = &o.captured {
        out.insert("captured".into(), Js::Arr(captured.clone()));
    }
    out.insert("traceEntries".into(), Js::Num(o.trace_entries.into()));
    if let Some(error) = &o.error {
        out.insert("error".into(), Js::str(error));
    }
    Js::Obj(out)
}

fn not_found() -> Response {
    Response::json(404, &Js::Obj(obj! { "error" => Js::str("not found") }))
}

/// The path's segments after `prefix` (an optional trailing `/`), each
/// non-empty; None when the path is not under it.
fn segments<'p>(path: &'p str, prefix: &str) -> Option<Vec<&'p str>> {
    let rest = path.strip_prefix(prefix)?;
    let rest = rest.strip_suffix('/').unwrap_or(rest);
    let parts: Vec<&str> = rest.split('/').collect();
    parts.iter().all(|p| !p.is_empty()).then_some(parts)
}

fn decoded(segment: &str) -> Result<String, String> {
    decode_component(segment).ok_or_else(|| "URI malformed".to_string())
}

/// The answer, with the drain poked once it is composed when it asks.
fn send(answer: Answer, notify: impl FnOnce()) -> Response {
    let response = match &answer.text {
        Some(TextBody::Plain(text)) => Response::plain(answer.status, text),
        Some(TextBody::Html(html)) => Response::html(answer.status, html),
        None => Response::json(answer.status, &answer.body),
    };
    if answer.notify_after {
        notify();
    }
    response
}

async fn route(listening: &Listening, request: Request) -> Result<Response, String> {
    let (session, poke) = (&*listening.session, &*listening.poke);
    if request.too_large {
        return Ok(Response::json(413, &Js::Obj(obj! { "error" => Js::str("payload_too_large") })));
    }
    if segments(&request.path, "/api/cb/").is_some() {
        return Ok(callback_retired());
    }
    if request.method == "GET" {
        if request.path == PUBLIC_CALLBACK_PATH {
            let (status, text) = deliver_public_redirect(&session.project.lf_dir, &request.query);
            return Ok(Response::text(status, &text));
        }
        if let Some([id]) = segments(&request.path, "/files/").as_deref() {
            return Ok(crate::documents::served(session.documents.exposed(id)));
        }
        // A provider's handshake at a module's door (Meta's verify GET).
        if segments(&request.path, "/api/public/webhook-sync/").is_some() {
            let notify = || poke.notify_one();
            let doors = LfDoors::of_session(session, EventSink::Queue, &notify);
            return Ok(doors_route(&doors, &request).await?.unwrap_or_else(not_found));
        }
        return Ok(not_found());
    }
    if request.method != "POST" {
        return Ok(not_found());
    }

    match segments(&request.path, "/api/public/adapter/").as_deref() {
        Some([module, "models"]) => return Ok(models_door(module, &request).await),
        Some([_, "ocr"]) => return Ok(ocr_door(&request).await),
        Some([_, crate::records_door::DOOR_VERB]) => return Ok(records_door(&request)),
        Some([module, crate::plugin_answers::DOOR_VERB]) => return Ok(plugins_door(module, &request)),
        _ => {}
    }

    // A sender answered this delivers again, to this process restarted or to another.
    if listening.stopping.get() {
        return Ok(stopping_answer());
    }
    let notify = || poke.notify_one();
    let doors = LfDoors::of_session(session, EventSink::Queue, &notify);
    if let Some(response) = doors_route(&doors, &request).await? {
        return Ok(response);
    }

    // listen-fire's older name for the delivery door. Its events run inside the
    // request and the answer lists the runs, as it always has.
    let Some(hook) = segments(&request.path, "/hooks/").filter(|s| s.len() <= 2) else { return Ok(not_found()) };
    let external = decoded(hook[0])?;
    let install = hook.get(1).map(|i| decoded(i)).transpose()?;
    let Some((provider, subscription_id)) = hook_target(session, &external, install.as_deref()) else {
        return Ok(Response::json(404, &Js::Obj(obj! { "error" => Js::str("unknown_provider") })));
    };
    // Past the places, a delivery is never refused: queued, its runs wait for this process's drain.
    let place = match listening.doors_only {
        true => None,
        false => listening.hook_places.clone().try_acquire_owned().ok(),
    };
    // The stop may have begun while the doors answered above: a run taken now could outlast the wait for runs.
    if listening.stopping.get() {
        return Ok(stopping_answer());
    }
    let taking = match place {
        Some(place) => {
            let (fired, in_flight) = listening.hooks_in_flight.enter();
            Taking::Inline { place, fired, in_flight }
        }
        None => Taking::Queued,
    };
    // In a task of its own: a sender that stops waiting drops the request's future. A run dropped with it
    // would neither end nor keep its lease, while its arrival stays marked as run; a queued delivery dropped
    // with it would leave no trace.
    let (session, poke) = (listening.session.clone(), listening.poke.clone());
    let running = tokio::task::spawn_local(async move {
        let notify = || poke.notify_one();
        let delivery = Delivery {
            provider: &provider,
            subscription_id: &subscription_id,
            raw_body: &request.body,
            headers: &request.headers,
            method: "POST",
            path: &request.path,
            query: &request.query,
            source: DeliverySource::Hook,
        };
        match taking {
            Taking::Queued => hook_queued(&session, delivery, &notify).await,
            Taking::Inline { place, fired, in_flight } => {
                let answer = deliver_noting(Noting { session: &session, fired: &fired, notify: &notify }, delivery).await;
                drop((place, in_flight));
                let fired = fired.borrow();
                log_runs(&fired.outcomes);
                hook_ran(Ran { answer, fired: &fired, notify: &notify })
            }
        }
    });
    running.await.map_err(|e| format!("the delivery's runs stopped: {e}"))
}

/// What a sender is told once the stop has begun: it delivers again, to this process restarted or to another.
fn stopping_answer() -> Response {
    Response::json(503, &Js::Obj(obj! { "error" => Js::str("stopping"), "message" => Js::str("listen-fire serve is stopping: deliver again") }))
}

/// How a `/hooks` delivery is taken: its runs run in this process, in one of the places; or, past them, it
/// is queued for the drain.
enum Taking {
    Inline { place: tokio::sync::OwnedSemaphorePermit, fired: Rc<RefCell<crate::runs::Fired>>, in_flight: InFlight },
    Queued,
}

/// A `/hooks` delivery whose runs ran in this process: how it was answered, what it fired, and the drain's poke.
struct Ran<'a> {
    answer: Answer,
    fired: &'a crate::runs::Fired,
    notify: &'a dyn Fn(),
}

/// The answer to a `/hooks` delivery whose runs ran in this process, the drain poked as it asks: in the
/// delivery's own task, so a sender that stopped waiting does not stop the poke.
fn hook_ran(ran: Ran<'_>) -> Response {
    let Ran { answer, fired, notify } = ran;
    if answer.status != 200 {
        return send(answer, notify);
    }
    let mut body = obj! { "runs" => Js::Arr(fired.outcomes.iter().map(outcome_js).collect()) };
    if Js::is_true(answer.body.get("duplicate")) {
        // Kept before: nothing ran, nothing was queued.
        body.insert("duplicate".into(), Js::Bool(true));
        return Response::json(202, &Js::Obj(body));
    }
    // A delivery may have queued wakes.
    notify();
    Response::json(202, &Js::Obj(body))
}

/// `/hooks/…` under `--doors-only`: the delivery's events queued for a
/// worker, the answer listing each row (`queued`).
async fn hook_queued(session: &Session, delivery: Delivery<'_>, notify: &dyn Fn()) -> Response {
    let listed = RefCell::new(Vec::new());
    let doors = LfDoors::of_session(session, EventSink::Listed(&listed), notify);
    let answer = answer_delivery(&doors, delivery).await;
    drop(doors);
    if answer.status != 200 {
        return send(answer, notify);
    }
    let mut body = match answer.body {
        Js::Obj(body) => body,
        _ => Obj::new(),
    };
    body.insert("queued".into(), Js::Arr(listed.into_inner()));
    Response::json(202, &Js::Obj(body))
}

/// Who holds the token a door request presents; None for one this process never made.
fn holders_of_request(request: &Request) -> Option<Vec<crate::host_tokens::Asker>> {
    request.headers.iter().find(|(k, _)| k == "authorization").and_then(|(_, v)| crate::host_tokens::holders_of(v))
}

/// The models door: a model call by the models slot's module, for an
/// external this process started (it holds LF_HOST_TOKEN). Served by `listen-fire
/// serve`'s listener, and alone outside it (`open_models_door`).
async fn models_door(module: &str, request: &Request) -> Response {
    let Some(holders) = holders_of_request(request) else {
        return Response::json(401, &Js::Obj(obj! { "error" => Js::str("unauthorized") }));
    };
    let segment = match decoded(module) {
        Ok(segment) => segment,
        Err(message) => return Response::json(400, &Js::Obj(obj! { "error" => Js::str("bad_request"), "message" => Js::Str(message) })),
    };
    if let Err(message) = crate::host_tokens::may_ask_models(&holders, &segment) {
        return Response::json(403, &Js::Obj(obj! { "error" => Js::str("capability_not_lent"), "message" => Js::Str(message) }));
    }
    let body = match Js::parse(&request.body) {
        Ok(body) => body,
        Err(e) => return Response::json(400, &Js::Obj(obj! { "error" => Js::str("bad_request"), "message" => Js::Str(e) })),
    };
    match crate::llm_calls::host_model_call(&body, crate::remote_slots::models().as_deref()).await {
        Ok(answer) => Response::json(200, &answer),
        Err(message) => Response::json(502, &Js::Obj(obj! { "error" => Js::str("model_call_failed"), "message" => Js::Str(message) })),
    }
}

/// The OCR door: a read by the ocr slot's module, for an external this
/// process started (it holds LF_HOST_TOKEN): its `ctx.ocr` (crate::ocr).
async fn ocr_door(request: &Request) -> Response {
    let presented = request.headers.iter().find(|(k, _)| k == "authorization").map(|(_, v)| v.as_str());
    if presented.and_then(crate::host_tokens::holders_of).is_none() {
        return Response::json(401, &Js::Obj(obj! { "error" => Js::str("unauthorized") }));
    }
    if request.too_large {
        return Response::json(413, &Js::Obj(obj! { "error" => Js::str("payload_too_large"), "message" => Js::Str(format!("the OCR door reads files up to {MAX_OCR_BODY_BYTES} bytes of request")) }));
    }
    let body = match Js::parse(&request.body) {
        Ok(body) => body,
        Err(e) => return Response::json(400, &Js::Obj(obj! { "error" => Js::str("bad_request"), "message" => Js::Str(e) })),
    };
    let (status, answer) = crate::ocr::door(crate::ocr::module().as_deref(), &body).await;
    Response::json(status, &answer)
}

/// The records door: facts about this host's runs and waits, read by a
/// module this process started (it holds LF_HOST_TOKEN): crate::records_door.
fn records_door(request: &Request) -> Response {
    let presented = request.headers.iter().find(|(k, _)| k == "authorization").map(|(_, v)| v.as_str());
    if presented.and_then(crate::host_tokens::holders_of).is_none() {
        return Response::json(401, &Js::Obj(obj! { "error" => Js::str("unauthorized") }));
    }
    let body = match Js::parse(&request.body) {
        Ok(body) => body,
        Err(e) => return Response::json(400, &Js::Obj(obj! { "error" => Js::str("bad_request"), "message" => Js::Str(e) })),
    };
    let (status, answer) = crate::records_door::answer(&body);
    Response::json(status, &answer)
}

/// The plugins door: a module saying its pure plugins' answers changed
/// (`plugins.invalidate`, crate::plugin_answers).
fn plugins_door(module: &str, request: &Request) -> Response {
    let presented = request.headers.iter().find(|(k, _)| k == "authorization").map(|(_, v)| v.as_str());
    if presented.and_then(crate::host_tokens::holders_of).is_none() {
        return Response::json(401, &Js::Obj(obj! { "error" => Js::str("unauthorized") }));
    }
    let (module, body) = match (decoded(module), Js::parse(&request.body)) {
        (Ok(module), Ok(body)) => (module, body),
        (Err(message), _) | (_, Err(message)) => return Response::json(400, &Js::Obj(obj! { "error" => Js::str("bad_request"), "message" => Js::Str(message) })),
    };
    let (status, answer) = crate::plugin_answers::answer(&module, &body);
    Response::json(status, &answer)
}

/// The limits door's answer when `request` is for it; None for any other.
/// `listen-fire serve` answers it ahead of its session (`run`).
async fn limits_door_request(request: &Request) -> Option<Response> {
    if request.method != "POST" || request.too_large {
        return None;
    }
    match segments(&request.path, "/api/public/adapter/").as_deref() {
        Some([module, crate::limits_door::DOOR_VERB]) => Some(limits_door(module, request).await),
        _ => None,
    }
}

/// The limits door: a module asking before a request to its provider, under
/// the ticket of the call listen-fire is making to it (crate::limits_door).
async fn limits_door(module: &str, request: &Request) -> Response {
    let bad = |message: String| Response::json(400, &Js::Obj(obj! { "error" => Js::str("bad_request"), "message" => Js::Str(message) }));
    let module = match decoded(module) {
        Ok(module) => module,
        Err(message) => return bad(message),
    };
    let body = match Js::parse(&request.body) {
        Ok(body) => body,
        Err(message) => return bad(message),
    };
    let bearer = request.headers.iter().find(|(k, _)| k == "authorization").map(|(_, v)| v.as_str());
    let (status, answer) = crate::limits_door::answer(&module, bearer, &body).await;
    Response::json(status, &answer)
}

/// The webhook door and the push doors, over any host's stores: `listen-fire serve`'s,
/// and the inbound contract suite's bridge (crate::contract_doors). None for
/// a path that is neither.
pub async fn doors_route<S: InboundStore + PushStore>(stores: &S, request: &Request) -> Result<Option<Response>, String> {
    if let Some([external, verb]) = segments(&request.path, "/api/public/adapter/").as_deref() {
        let push = match *verb {
            "emit" => Push::Emit,
            "wake" => Push::Wake,
            _ => return Ok(None),
        };
        let answer = answer_push(stores, push, &decoded(external)?, &request.headers, &request.body).await;
        return Ok(Some(Response::json(answer.status, &answer.body)));
    }
    // `<provider>/<credential>`, or `<provider>/<credential>/<key>` for one
    // of the credential's scoped webhooks (crate::subscriptions): its
    // subscription id is `<credential>/<key>`.
    let door = segments(&request.path, "/api/public/webhook-sync/");
    if let Some((provider, subscription)) = match door.as_deref() {
        Some([provider, install]) => Some((decoded(provider)?, decoded(install)?)),
        Some([provider, install, key]) => Some((decoded(provider)?, format!("{}/{}", decoded(install)?, decoded(key)?))),
        _ => None,
    } {
        if request.body.len() > MAX_DELIVERY_BYTES {
            return Ok(Some(send(Answer::payload_too_large(), || {})));
        }
        let delivery = Delivery {
            provider: &provider,
            subscription_id: &subscription,
            raw_body: &request.body,
            headers: &request.headers,
            method: &request.method,
            path: &request.path,
            query: &request.query,
            source: DeliverySource::Webhook,
        };
        return Ok(Some(send(answer_delivery(stores, delivery).await, || InboundStore::notify(stores))));
    }
    Ok(None)
}

/// A listener that has only the doors (the inbound contract suite's bridge):
/// the body limits, the two doors, and 404 for anything else.
pub async fn only_doors<S: InboundStore + PushStore>(stores: &S, request: Request) -> Response {
    if request.too_large {
        return Response::json(413, &Js::Obj(obj! { "error" => Js::str("payload_too_large") }));
    }
    if request.method != "POST" && !(request.method == "GET" && segments(&request.path, "/api/public/webhook-sync/").is_some()) {
        return not_found();
    }
    match doors_route(stores, &request).await {
        Ok(Some(response)) => response,
        Ok(None) => not_found(),
        Err(message) => Response::json(500, &Js::Obj(obj! { "error" => Js::Str(message) })),
    }
}

// ── The callback door, retired ──────────────────────────────────────────────

/// `/api/cb/<id>`, whatever the method: callbacks retired at 0.13, so a link
/// minted before is gone for good.
fn callback_retired() -> Response {
    Response::json(
        410,
        &Js::Obj(obj! {
            "outcome" => Js::str("retired"),
            "message" => Js::str("callbacks are retired in listen-fire 0.13; this link belonged to a run on an earlier release"),
        }),
    )
}

/// The limits door as `serve` answers it, on a loopback port of its own thread: the port.
#[cfg(test)]
pub(crate) fn serving_the_limits_door() -> u16 {
    let (bound, port) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        tokio::task::LocalSet::new().block_on(&runtime, async move {
            let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
            bound.send(listener.local_addr().unwrap().port()).unwrap();
            crate::http::serve(listener, body_limit, |request| async move {
                limits_door_request(&request).await.unwrap_or_else(|| Response::json(404, &Js::Null))
            })
            .await;
        });
    });
    port.recv().unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_matches_its_door_with_an_optional_trailing_slash() {
        assert_eq!(segments("/api/cb/cb_1", "/api/cb/"), Some(vec!["cb_1"]));
        assert_eq!(segments("/api/cb/cb_1/", "/api/cb/"), Some(vec!["cb_1"]));
        assert_eq!(segments("/api/cb/", "/api/cb/"), None);
        assert_eq!(segments("/hooks/acme//x", "/hooks/"), None);
        assert_eq!(segments("/hooks/acme/x", "/hooks/"), Some(vec!["acme", "x"]));
    }

    #[test]
    fn doors_only_is_the_flag_or_the_environment() {
        assert_eq!(doors_only(false, None), Ok(false));
        assert_eq!(doors_only(true, None), Ok(true));
        assert_eq!(doors_only(false, Some("1")), Ok(true));
        assert_eq!(doors_only(false, Some(" TRUE ")), Ok(true));
        assert_eq!(doors_only(false, Some("0")), Ok(false));
        assert_eq!(doors_only(false, Some("")), Ok(false));
        assert!(doors_only(false, Some("yes")).unwrap_err().contains("LF_DOORS_ONLY"));
        assert_eq!(doors_only(true, Some("0")), Ok(true), "the flag wins");
    }

    /// What a run returned is never a door's answer: a webhook's sender hears
    /// which runs it started, never their values (and under `--doors-only`
    /// it is answered before any run).
    #[test]
    fn a_connections_hook_url_encodes_its_credential() {
        assert_eq!(hook_url("http://127.0.0.1:8977", "webhook", "Stripe Hook").as_deref(), Some("http://127.0.0.1:8977/hooks/webhook/Stripe%20Hook"));
        assert_eq!(hook_url("https://lf.example/base/", "webhook", "StripeHook").as_deref(), Some("https://lf.example/base/hooks/webhook/StripeHook"));
    }

    #[test]
    fn the_stop_budget_keeps_a_fifth_of_it_at_most_five_seconds_for_what_follows_the_wait_for_runs() {
        let secs = Duration::from_secs;
        assert_eq!(stop_budget(None), Ok(StopBudget { whole: secs(25), runs: secs(20) }), "unset: 25 s, 20 s of it for the runs");
        assert_eq!(StopBudget::of(secs(100)).runs, secs(95));
        assert_eq!(StopBudget::of(secs(1)).runs, Duration::from_millis(800));
        assert_eq!(StopBudget::of(Duration::ZERO).runs, Duration::ZERO);
    }

    #[test]
    fn the_stop_limits_setting_is_a_whole_number_of_milliseconds() {
        let whole = |raw| stop_budget(Some(raw)).map(|budget| budget.whole);
        assert_eq!(whole("1500"), Ok(Duration::from_millis(1500)));
        assert_eq!(whole(" 2000 "), Ok(Duration::from_secs(2)), "spaces around it are ignored");
        assert_eq!(whole("0"), Ok(Duration::ZERO), "zero: no wait for runs");
        assert_eq!(stop_budget(Some("")), stop_budget(None), "blank is unset");
        for bad in ["abc", "-5", "1.5", "25s"] {
            assert_eq!(whole(bad), Err(format!("LF_SERVE_STOP_WAIT_MS is \"{bad}\": it must be a whole number of milliseconds, such as 25000")));
        }
    }

    #[test]
    fn a_span_of_seconds_is_said_to_a_tenth_without_a_trailing_zero() {
        let ms = Duration::from_millis;
        assert_eq!([seconds(ms(1000)), seconds(ms(800)), seconds(ms(412)), seconds(ms(20_000))], ["1", "0.8", "0.4", "20"]);
    }


    /// Both checks answer 503. The second (after the place is taken) cannot be reached by a stop that begins
    /// mid request today: nothing on a `/hooks` path awaits between the first check and the place.
    #[test]
    fn a_hooks_delivery_after_the_stop_began_is_answered_503_and_runs_nothing_and_holds_no_place() {
        use crate::doors::tests::{InboxProject, NOTED, SECRET, in_local, signed};
        let project = InboxProject::with(NOTED, &format!("inbox:\n  external: inbox\n  webhook_secret: {SECRET}\n"), "");
        in_local(async {
            let session = Rc::new(project.session().await);
            let listening = Rc::new(Listening { session: session.clone(), poke: Rc::new(Notify::new()), doors_only: false, hook_places: std::sync::Arc::new(tokio::sync::Semaphore::new(1)), hooks_in_flight: Rc::default(), stopping: Default::default() });
            let body = br#"{"notes":[{"id":"n-1","Title":"hello"}]}"#.to_vec();
            let headers = signed(&body, "d-1");
            let request = Request { method: "POST".into(), path: "/hooks/inbox".into(), query: String::new(), headers, body, too_large: false };
            listening.stopping.set(true);
            let answer = route(&listening, request).await.unwrap();
            eprintln!("answered {} {}", answer.status, String::from_utf8_lossy(&answer.body));
            assert_eq!(answer.status, 503);
            assert!(session.store.runs(10).unwrap().is_empty(), "nothing ran");
            assert_eq!(listening.hook_places.available_permits(), 1, "the place was given back");
        });
    }

    #[test]
    fn the_hooks_answer_never_carries_what_a_run_returned() {
        let outcome = RunOutcome {
            run_id: "r1".into(),
            file: "notes.mvt".into(),
            movement: "note".into(),
            entry: "fired",
            status: "completed".into(),
            writes: Vec::new(),
            captured: None,
            trace_entries: 0,
            error: None,
            write_failed: None,
            write_refused: None,
            returned: Some(Js::Obj(obj! { "value" => Js::str("secret summary") })),
            fired_by: None,
        };
        assert_eq!(
            outcome_js(&outcome).to_json(),
            r#"{"runId":"r1","file":"notes.mvt","movement":"note","entry":"fired","status":"completed","writes":0,"traceEntries":0}"#
        );
    }

    /// Past its places, a `/hooks` delivery is neither refused nor run in its request: it is queued and
    /// answered as `--doors-only` answers, and the drain runs it. Three deliveries at once with one place:
    /// one runs in its own task, two are queued, and each runs exactly once.
    #[test]
    fn a_hooks_delivery_past_the_places_is_queued_and_each_runs_exactly_once() {
        use crate::doors::tests::{InboxProject, NOTED, SECRET, in_local, signed};
        let project = InboxProject::with(NOTED, &format!("inbox:\n  external: inbox\n  webhook_secret: {SECRET}\n"), "");
        in_local(async {
            let session = Rc::new(project.session().await);
            let listening = Listening { session: session.clone(), poke: Rc::new(Notify::new()), doors_only: false, hook_places: std::sync::Arc::new(tokio::sync::Semaphore::new(1)), hooks_in_flight: Rc::default(), stopping: Default::default() };
            let request = |n: usize| {
                let body = format!(r#"{{"notes":[{{"id":"n-{n}","Title":"hello"}}]}}"#).into_bytes();
                let headers = signed(&body, &format!("d-{n}"));
                Request { method: "POST".into(), path: "/hooks/inbox".into(), query: String::new(), headers, body, too_large: false }
            };
            let (one, two, three) = tokio::join!(route(&listening, request(1)), route(&listening, request(2)), route(&listening, request(3)));
            let answered: Vec<(u16, Js)> = [one, two, three].into_iter().map(|answer| answer.unwrap()).map(|answer| (answer.status, Js::parse(&answer.body).unwrap())).collect();
            eprintln!("{:?}", answered.iter().map(|(status, body)| format!("{status} {}", body.to_json())).collect::<Vec<_>>());
            assert_eq!(answered.iter().map(|(status, _)| *status).collect::<Vec<_>>(), [202, 202, 202], "none refused");
            let ran_inline = answered.iter().filter(|(_, body)| body.get("runs").is_some()).count();
            let queued = answered.iter().filter(|(_, body)| body.get("queued").is_some()).count();
            assert_eq!((ran_inline, queued), (1, 2), "one delivery had the place; the two past it were queued");
            assert_eq!(listening.hook_places.available_permits(), 1, "the place is given back as its runs end");

            crate::drain::drain(&session, &crate::drain::DrainOptions { until_idle: true, max_seconds: None }, &mut Vec::new()).await.unwrap();
            let kept = session.store.deliveries(&crate::store::DeliveryQuery { subscription_id: None, since: None, limit: 10 }).unwrap();
            let mut delivered: Vec<String> = kept.iter().map(|delivery| delivery.id.clone()).collect();
            delivered.sort();
            let runs = session.store.runs(10).unwrap();
            let mut ran_for: Vec<String> = runs.iter().filter_map(|run| run.delivery_id.clone()).collect();
            ran_for.sort();
            assert_eq!(delivered.len(), 3, "none lost");
            assert_eq!(ran_for, delivered, "each delivery ran exactly once");
            let settled: Vec<(&str, &str)> = runs.iter().map(|run| (run.movement.as_str(), run.status.as_str())).collect();
            assert_eq!(settled, [("noted", "completed"); 3]);
        });
    }

    /// E21 finding 6: a delivery past the places is kept in a task of its own, so a sender that hangs up at
    /// once does not drop it. With the one place held, a delivery whose request is dropped after its first
    /// turn is kept, and the drain runs it once.
    #[test]
    fn a_queued_hooks_delivery_whose_sender_hangs_up_at_once_is_kept_and_runs_once() {
        use crate::doors::tests::{InboxProject, NOTED, SECRET, in_local, signed};
        let project = InboxProject::with(NOTED, &format!("inbox:\n  external: inbox\n  webhook_secret: {SECRET}\n"), "");
        in_local(async {
            let session = Rc::new(project.session().await);
            let listening = Listening { session: session.clone(), poke: Rc::new(Notify::new()), doors_only: false, hook_places: std::sync::Arc::new(tokio::sync::Semaphore::new(1)), hooks_in_flight: Rc::default(), stopping: Default::default() };
            let held = listening.hook_places.clone().try_acquire_owned().unwrap();
            let body = br#"{"notes":[{"id":"n-1","Title":"hello"}]}"#.to_vec();
            let headers = signed(&body, "d-1");
            let request = Request { method: "POST".into(), path: "/hooks/inbox".into(), query: String::new(), headers, body, too_large: false };
            // The sender hangs up at once: the request's future is polled once, then dropped.
            let answered = {
                let mut routing = std::pin::pin!(route(&listening, request));
                routing.as_mut().poll(&mut std::task::Context::from_waker(std::task::Waker::noop())).is_ready()
            };
            eprintln!("the delivery was answered within its first turn: {answered}");
            drop(held);
            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
            crate::drain::drain(&session, &crate::drain::DrainOptions { until_idle: true, max_seconds: None }, &mut Vec::new()).await.unwrap();
            let kept = session.store.deliveries(&crate::store::DeliveryQuery { subscription_id: None, since: None, limit: 10 }).unwrap();
            let runs = session.store.runs(10).unwrap();
            let settled: Vec<(&str, &str)> = runs.iter().map(|run| (run.movement.as_str(), run.status.as_str())).collect();
            eprintln!("kept {} deliveries; runs {settled:?}", kept.len());
            assert_eq!(kept.len(), 1, "the delivery was kept");
            assert_eq!(settled, [("noted", "completed")], "it ran once");
        });
    }

    /// A run a `fire` started says so in serve's log; any other run's line
    /// is as it was.
    #[test]
    fn a_fired_run_s_log_line_names_the_run_that_fired_it() {
        let outcome = |fired_by: Option<&str>| RunOutcome {
            run_id: "r1".into(),
            file: "notes".into(),
            movement: "note".into(),
            entry: "fired",
            status: "completed".into(),
            writes: Vec::new(),
            captured: None,
            trace_entries: 0,
            error: None,
            write_failed: None,
            write_refused: None,
            returned: None,
            fired_by: fired_by.map(str::to_string),
        };
        assert_eq!(run_line(&outcome(None)), "run r1 notes:note completed");
        assert_eq!(run_line(&outcome(Some("r0"))), "run r1 notes:note (fired by r0) completed");
    }
}
