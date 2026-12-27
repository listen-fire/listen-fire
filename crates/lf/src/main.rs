//! `listen-fire` — the local run host as one Rust binary: the `listen-fire` command
//! (plans/cloud-native-2026-10-06/22_everywhere_plan.md #7).
//!
//!   listen-fire init [dir]                       scaffold a starter project
//!   listen-fire check [--dir <project>] [--functions]  every diagnostic the project's files have; --functions: each function with what it may do
//!   listen-fire example [<words>…]                a few checked lines doing what the words ask (src/examples.rs)
//!   listen-fire run <movement> [--text <text>] [--dry-run]  run a movement a `listen to manual` fires, its Invocation's Text given
//!   listen-fire run --event <file>   judge the file's arrivals against the listens on their edges and run each
//!   listen-fire run … --record <none|places|values>  what the run's trace records of each step (nothing new when absent)
//!   listen-fire run --poll <movement>            poll now the polled sources of the listens that fire it
//!   listen-fire resume [<run-id>]                step a parked run's every leaf now, or drain what is due in every parked run
//!   listen-fire upgrade [--check] [--all]        rewrite the movement files into the language of this release
//!   listen-fire runs [show <run-id>]             the runs, most recent first; one run: its status, error, event, writes and trace
//!   listen-fire runs rerun <run-id> [--force]    run a failed run again as its next attempt
//!   listen-fire deliveries [show <id>]           the kept deliveries; one in full
//!   listen-fire listens replay <file>:<movement> --delivery <id>   put a kept delivery through one listen again
//!   --json                              (check, catalog, run, resume, runs, deliveries, cancel, connect, credential list) one JSON document
//!   listen-fire drain [--until-idle] [--max-seconds N]  a worker over the work queue (scale from zero)
//!   listen-fire serve [--port N] [--doors-only]  the inbound doors and the work drain (--doors-only: no drain)
//!   listen-fire cancel <run-id> [--reason <text>] [--fired]
//!   listen-fire catalog ['<address>'] [--dir <project>]  each connection as a program reads, writes and listens to it, or the one connection or place an address names; --json: the snapshot `check` reads
//!   listen-fire lsp [--dir <project>]            the language server, over stdio (src/lsp.rs)
//!   listen-fire modules [show <module>]          the modules this listen-fire can install; one module's summary (src/modules.rs)
//!   listen-fire connect [<module>]               set a module up (src/connect.rs)
//!   listen-fire add <module>[@<version>] [--yes]  fetch a module from a registry into lf-modules/ and pin it in lf.lock (src/install_cmd.rs)
//!   listen-fire install [--frozen] [--yes]       fetch what lf.lock pins; --frozen changes neither lf.lock nor .gitignore
//!   listen-fire update [<module>] [--dry-run] [--yes]  move a module to the newest version in its range
//!   listen-fire remove <module>                  take a module out of lf-modules/ and lf.lock
//!   listen-fire files collect [--dry-run]       delete stored files nothing can still use (src/collector.rs)
//!   listen-fire credential add|update|delete|list   user credentials (src/credential_cmd.rs)
//!   listen-fire completion <bash|zsh|fish>       the shell's tab completion
//!   listen-fire --contract-store <state.db|postgres://…> [--team <uuid>]  the run host's backend served as a store module
//!   listen-fire --contract-store-slot [--dir <project>]                   the same, over the project's store slot
//!   listen-fire --contract-limiter                                        the built-in limiter served as a limiter module
//!   listen-fire --contract-limiter-slot [--dir <project>]                 the same, over the project's limiter slot
//!   listen-fire --contract-models-slot [--dir <project>]                  the project's models slot, through listen-fire's client of it
//!   listen-fire --contract-judge-slot [--dir <project>]                   the project's judge slot, through listen-fire's client of it
//!   listen-fire --contract-wake-slot [--dir <project>]                    the project's wake module, served through listen-fire's client of it
//!   listen-fire --contract-ocr-slot [--dir <project>]                     the project's OCR module, served through listen-fire's client of it
//!   listen-fire --contract-files-slot [--dir <project>]                   the project's files module, served through listen-fire's file store
//!   listen-fire --contract-judge | --contract-files                      the built-in judge, files module served
//!     (each --contract-<slot> server speaks adapter protocol 2 on --listen unix:<path> | <port>, default a fresh socket)
//!   listen-fire --contract-movements-slot [--dir <project>]               the project's movements module, served through listen-fire's client of it
//!   listen-fire --contract-secrets <file|env>    a secrets store over stdio JSON-RPC
//!   listen-fire --contract-secrets-slot [--dir <project>]                 the project's secrets module, served through listen-fire's client of it
//!   listen-fire --contract-doors                 the inbound doors over HTTP, their world arranged over stdio JSON-RPC
//!
//! `run`, `resume`, `runs`, `drain`, `serve` and `cancel` keep run
//! state in the store slot's module (lf.yaml `core: { store: … }`, src/core.rs):
//! store=@builtin/sqlite, `.lf/state.db` by default, or store=@builtin/postgres, its own
//! `lf` schema; `--store <spec>` names a SQLite file or `postgres://…` outright.
//!   listen-fire --project-schema                 one schema projection, stdin to stdout (a parity probe)
//!
//! Single-threaded: one tokio thread, every wait an await.

// The light build has no listener, and the inbound doors' shared logic is
// reached through it: what is unreached there is the doors', not dead.
#![cfg_attr(not(feature = "serve"), allow(dead_code))]

mod address;
mod arrivals;
mod backend;
mod capabilities;
mod listen_name;
mod catalog;
mod check;
mod check_cache;
mod completion;
mod connect;
#[cfg(feature = "serve")]
mod contract_doors;
mod contract_secrets;
#[cfg(feature = "serve")]
mod contract_movements_slot;
#[cfg(feature = "serve")]
mod contract_secrets_slot;
#[cfg(feature = "serve")]
#[cfg(feature = "serve")]
mod contract_limiter;
#[cfg(feature = "serve")]
mod contract_models;
#[cfg(feature = "serve")]
mod contract_judge;
#[cfg(feature = "serve")]
mod contract_wake;
#[cfg(feature = "serve")]
mod contract_ocr;
#[cfg(feature = "serve")]
mod contract_slots;
#[cfg(feature = "serve")]
mod contract_store;
mod core;
mod credential_calls;
mod collector;
mod credential_cmd;
mod deliveries;
mod doors;
mod documents;
mod files_role;
mod drain;
mod edge_polls;
mod examples;
mod externals;
mod file_ref;
mod http;
mod host_tokens;
mod http_out;
mod inbound;
mod init;
mod installed;
mod lfjson;
mod log;
mod json_repair;
#[cfg(feature = "wasm")]
mod kept_module;
#[cfg(feature = "wasm")]
mod lent_connections;
mod limiter;
mod limiter_module;
mod limits_door;
mod loop_breaker;
mod records_door;
mod llm_calls;
#[cfg(feature = "kit")]
mod kit;
/// Without the `kit` feature there is no module test kit; `listen-fire modules test` refuses.
#[cfg(not(feature = "kit"))]
mod kit {
    pub const NOT_BUILT: &str = "this listen-fire was built without the `kit` feature, so it has no module test kit (install the full listen-fire)";

    pub struct KitOptions {
        pub json: bool,
        pub live: bool,
        pub vendor_url: Option<String>,
        pub connect_with: Option<String>,
        pub settings: Vec<(String, String)>,
    }

    pub async fn command(_: &str, _: &KitOptions) -> Result<i32, String> {
        Err(NOT_BUILT.to_string())
    }
}
#[cfg(feature = "serve")]
mod listener;
/// Without the `serve` feature this process listens nowhere: a module that
/// asks the host for a model call finds no door, and `listen-fire serve` refuses.
#[cfg(not(feature = "serve"))]
mod listener {
    pub const NOT_BUILT: &str = "this listen-fire was built without the `serve` feature, so it has no listener (install the full listen-fire to serve inbound doors)";

    pub async fn open_models_door() -> Result<(), String> {
        Ok(())
    }
}
mod plugin_answers;
mod refinements;
#[cfg(feature = "registry")]
mod registry;
#[cfg(feature = "registry")]
mod modules_list;
#[cfg(feature = "wasm")]
mod module_state;
#[cfg(feature = "registry")]
mod install_cmd;
#[cfg(all(feature = "registry", feature = "wasm"))]
mod publish_cmd;
/// Publishing needs the registry client to send the module and wasmtime to start it once; without
/// either, `listen-fire modules publish` refuses.
#[cfg(not(all(feature = "registry", feature = "wasm")))]
mod publish_cmd {
    pub const NOT_BUILT: &str = "this listen-fire was built without the `registry` and `wasm` features, so it cannot publish modules (install the full listen-fire)";

    pub struct Publishing<'a> {
        pub folder: &'a std::path::Path,
        pub to: Option<&'a str>,
        pub dry_run: bool,
        pub json: bool,
        pub out: &'a mut dyn std::io::Write,
    }

    pub async fn publish(_: Publishing<'_>) -> Result<i32, String> {
        Err(NOT_BUILT.to_string())
    }
}
/// Without the `registry` feature there is nothing to fetch a module with; `add`, `install` and `update` refuse.
#[cfg(not(feature = "registry"))]
mod install_cmd {
    pub const NOT_BUILT: &str = "this listen-fire was built without the `registry` feature, so it cannot fetch modules (install the full listen-fire)";
}
mod schema_view;
mod lsp;
mod member_walk;
mod modules;
#[cfg(feature = "registry")]
mod modules_facts;
/// Without the `registry` feature there is no modules list to read and no npm to install a Node module with;
/// `modules show` refuses a name only the list could answer, and a Node module `lf.lock` pins.
#[cfg(not(feature = "registry"))]
mod modules_facts {
    use crate::project::Project;

    pub const NOT_BUILT: &str = "this listen-fire was built without the `registry` feature, so it cannot read the modules list or show a Node module (install the full listen-fire)";

    #[derive(Debug, Clone, Copy, Default)]
    pub struct Flags {
        pub json: bool,
        pub packages: bool,
    }

    pub enum Found {
        Shown(String),
        NotListed,
        Unreachable(String),
    }

    pub fn locked_node(project: &Project, reference: &str, _: Flags) -> Result<Option<String>, String> {
        let Ok(name) = crate::module_name::ModuleName::parse(reference) else { return Ok(None) };
        let held = crate::installed::installed_modules(&project.root)?;
        match held.iter().any(|held| held.module == name && matches!(held.locked.pin, crate::installed::Pin::Node(_))) {
            true => Err(NOT_BUILT.to_string()),
            false => Ok(None),
        }
    }

    pub async fn from_list(_: &Project, reference: &str, _: Flags) -> Result<Found, String> {
        match crate::module_name::ModuleName::parse(reference) {
            Err(_) => Ok(Found::NotListed),
            Ok(_) => Err(NOT_BUILT.to_string()),
        }
    }
}
mod module_argument;
mod module_log;
mod module_name;
mod module_source;
mod models;
mod models_role;
mod node_module;
mod node_start;
#[cfg(feature = "registry")]
mod node_install;
mod module_hosts;
mod module_transport;
mod movements_slot;
mod oauth2;
#[cfg(feature = "oauth")]
mod jwt_bearer;
#[cfg(all(test, feature = "wasm"))]
mod jwt_bearer_paths;
#[cfg(feature = "oauth")]
mod oauth2_flow;
mod oauth_redirect;
mod ocr;
#[cfg(feature = "oauth")]
mod oauth_signin;
mod outgoing_auth;
mod fire_files;
mod park_files;
#[cfg(feature = "pdf")]
mod pdf_text;
#[cfg(feature = "postgres")]
mod pg_store;
#[cfg(feature = "postgres")]
mod pg_tls;
mod project;
mod remote_slots;
mod returned;
mod prompt;
mod protocol;
mod remote;
mod request_gate;
mod listen_replay;
mod listens_cmd;
mod resolve;
mod role_contract;
#[cfg(any(feature = "postgres", feature = "wasm"))]
mod tls_roots;
mod routing;
mod run_host;
mod run_requests;
mod run_show;
mod runs;
mod schema;
mod secret_stores;
mod secrets;
mod secrets_family;
mod secrets_slot;
mod segment;
mod serve;
mod slot_client;
#[cfg(feature = "serve")]
mod slot_server;
mod sources;
#[cfg(feature = "wasm")]
mod files_lending;
#[cfg(feature = "wasm")]
mod state_lending;
mod store;
mod store_module;
mod stored_files;
mod store_wire;
mod subscriptions;
mod system_unit;
mod token_pin;
mod token_settings;
mod units;
mod upgrade;
mod waiting_report;
mod waits;
mod wake;
mod wire;

use std::io::Write;
// The wire a module and listen-fire share (crates/module-wire), at the paths listen-fire names it by.
pub(crate) use module_wire::{json, obj};
use std::path::PathBuf;

/// `add`, `install`, `update` and `remove` are read by a person; an agent reads lf.lock.
fn no_json_form(command: &str) -> String {
    format!("listen-fire {command} has no --json form yet. Leave out --json; an agent reads lf.lock.")
}

const USAGE: &str = "usage: listen-fire <init|check|example|catalog|lsp|run|resume|runs|deliveries|drain|serve|cancel|upgrade|modules|connect|credential|completion|add|install|update|remove> [--dir <project folder>] [--ephemeral] [--store <state.db|postgres://…>] [--team <uuid>]
       listen-fire example [<words>…]
       listen-fire run <movement> [--text <text>] [--dry-run] [--record <none|places|values>] [--seed <n>]
       listen-fire run --event <file.json> [--record <none|places|values>] [--seed <n>]
       listen-fire run --poll <movement>
       listen-fire run --webhook <external> --body <file> [--install <credential>] [--header k:v]...
       listen-fire resume [<run-id>]
       listen-fire drain [--until-idle] [--max-seconds <n>] [--kinds <kind,…>]
       listen-fire serve [--port N] [--doors-only]
       listen-fire cancel <run-id> [--reason <text>] [--fired]
       listen-fire add <module>[@<version>] [--yes]
       listen-fire install [--frozen] [--yes]
       listen-fire update [<module>] [--dry-run] [--yes]
       listen-fire remove <module>
       listen-fire runs [show <run-id>]
       listen-fire runs rerun <run-id> [--force]
       listen-fire deliveries [show <id> [--request]] [--subscription <id>] [--since <ISO instant | <n>h | <n>d>]
       listen-fire listens [resume <file>:<movement> | replay <file>:<movement> (--delivery <id> | --event <event id>) [--force]]
       listen-fire --contract-store <state.db|postgres://…> [--team <uuid>]
       listen-fire --contract-store-slot [--dir <project>]
       listen-fire --contract-limiter
       listen-fire --contract-limiter-slot [--dir <project>]
       listen-fire --contract-models-slot [--dir <project>]
       listen-fire --contract-judge-slot [--dir <project>]
       listen-fire --contract-wake-slot [--dir <project>]
       listen-fire --contract-ocr-slot [--dir <project>]
       listen-fire --contract-files-slot [--dir <project>]
       listen-fire --contract-judge | --contract-files
       listen-fire --contract-movements-slot [--dir <project>]
       listen-fire --contract-secrets <secrets file | env>
       listen-fire --contract-secrets-slot [--dir <project>]
       listen-fire --contract-doors
       listen-fire --project-schema
       listen-fire --version
  init      scaffold a starter project in the folder (default: the current one): lf.yaml, a movement, .gitignore
  check     every diagnostic the project's movement files have (as `listen-fire check`); --functions: after them, each function of a file with no error, with what it may do (waits, writes, links, reads, ai, clock, fires) and whether that is everything
  example   unsure how to write something? ask in your own words (`listen-fire example create or update`): a few checked lines of listen-fire doing it; with no words, every example's intent
  catalog   each connection the project holds, as a program reads, writes and listens to it: its record types with their fields, edges and writes, in the notation of `modules show`, its live types included (--json: the catalog snapshot the files are checked against); `catalog '<address>'`: one connection ('@lf/slack:team_workspace', '#acme_crm'; a position as connect writes it, '@lf/airtable:acme { baseId: \"x\" }') or one place in it, written as a program hops ('@lf/slack:team_workspace-[:Channels]->-[:Messages]->'): its fields, and each edge leaving it with the fields where it lands. Single quotes: in double quotes a shell runs a backticked edge name
  lsp       the language server (LSP over stdin/stdout): diagnostics, completion, hover, definitions and fixes for the movement files
  run       run <movement>: one manual invocation, to the `listen to manual-[:Invocations]-> fire <movement>` listens (--text: the Invocation's Text); --event: judge the event file's arrivals against the listens on their edges and run each; --poll <movement>: poll now, once, each polled edge a listen that fires it is on, once for every listen sharing the poll; --record: what the trace records of each step, `none` (today's kinds without their data), `places` (each step's file and line) or `values` (what each step set or saw, capped); its resumes and reruns record alike; --seed: the seed the runs it starts draw at random from, so a run can be repeated (each run gets a fresh one when absent, kept with the run)
  resume    step every parked leaf of one run now; with no run, drain the due work and what is due in every parked run (a timer not yet come stays parked)
  upgrade   rewrite the movement files by the fixes that keep their meaning, and move the pin once none is left to fix by hand and no warning says a rewrite may have changed what a program does (--all: every fix offered, and the pin moved past those warnings once you have checked them; --check: print the diff, write nothing); exits 1 while the pin is held
  runs      the runs in the state file, most recent first (as `listen-fire runs`); `runs show <run-id>`: one run, its status, error, event, writes, trace, park and attempts (--json: the whole document); `runs rerun <run-id>`: run a failed run again as its next attempt, with its own event and the movement as the project holds it now (so a fix to the movement takes effect), from the start; refused unless the run's latest attempt failed, while another listen-fire holds the run, when the failed attempt already committed writes (they are listed), and when it failed on a write that may have been applied (--force reruns it anyway, making them again)
  listens   one line per listen on a traversal: how each hop's filter is honoured (on arrival, or resolved by listing), what it watches and when it last resolved, and whether it is ok, failing (LISTEN_SCOPE_LIMIT, LISTEN_RESOLVE_FAILED) or paused; `listens resume <file>:<movement>`: let a paused listen fire again; `listens replay <file>:<movement> --delivery <id>` (or `--event <id>`, an Arrival Not Judged event's Event Id): read the kept delivery's request again (its module's lookups made afresh, its signature not checked again: it is listen-fire's own capture; a polled delivery's kept page is judged again, the module asked nothing) and put the arrivals the delivery brought through that listen alone, its other listens left as they are; one that ran it before runs nothing unless --force; one that still cannot judge it is reported again, as the next attempt, and exits 1
  deliveries  the deliveries the doors kept, most recent first, at most 50 (--subscription: one subscription's; --since: received at or after an instant, or <n>h or <n>d ago); `deliveries show <id>`: one, its events and runs, and whether it keeps the request it was received as (--request prints that request, which may hold personal data; kept deliveries.retainDays days); put one through a listen again: `listens replay <file>:<movement> --delivery <id>` (a failed run: listen-fire runs rerun <run-id>)
  add       fetch a module from a registry into lf-modules/ and pin it in lf.lock; it shows what the module may reach and, on a terminal, asks first (--yes: do not ask)
  install   fetch every module lf.lock pins into lf-modules/ and remove the others (--frozen: change nothing, and fail when lf.lock is not in the form this listen-fire writes; --yes: install a Node module it pins)
  update    move each module, or the one named, to the newest version in its range; it stops at a version that may reach a new host (--dry-run: only say what would change; --yes: install a Node module's new version)
  remove    take a module out of lf-modules/ and lf.lock
  --json    check, catalog, run, resume, runs, deliveries, cancel, modules, connect, credential list: one JSON document (docs/lf-json.md); a failure is {\"error\": …}
  drain     claim due work rows one at a time and run them (a polled edge's row is its next poll, due every interval its module declares; a cron listen's ticks are its poll, fired once however many workers drain); with --until-idle exit once none is due, with --max-seconds stop claiming after n seconds, with --kinds only rows of those kinds (resume_timer, wake_await, fire_event, poll_edge, resolve_listen, refresh_subscription, settle_race, judge_waiting, fired_run)
  serve     the inbound doors and the work queue's drain (as `listen-fire serve`)
  --doors-only  (serve) only the doors, for compute billed by the request: nothing drains in this process, `/hooks/…` queues its events (answering 202 with the rows queued) instead of running them in the request; workers (`listen-fire drain`) run the work, started by the wake slot's module or a schedule. Also LF_DOORS_ONLY=1
  LF_LOG=debug  also say the lines that explain why something ran nothing when nothing went wrong (an arrival a listen's WHERE refuses); unset, they stay unsaid
  cancel    cancel a run: settled failed now, or, if another listen-fire is stepping it, before its next read or write and within 256 statements
  --store   where run state is kept: a SQLite file or a Postgres database (set up by `listen-fire connect store=@builtin/postgres`), instead of lf.yaml's `core: { store: … }`
  --team    the tenant (a uuid) of a Postgres store's rows; `connect`, `credential` and `modules show <name>` take no team and act as the default team
  --start-timeout  seconds a started external has to print `listening <port>` (default 30, or lf.yaml's `startTimeout`)
  --contract-store  serve the run host's backend as a store module, adapter protocol 2 over HTTP on --listen (unix:<path> or a port; default a fresh socket)
  --contract-store-slot  the same, over the store module the project's store slot names
  --contract-limiter  serve listen-fire's built-in limiter as a limiter module, on --listen
  --contract-limiter-slot  the same, over the limiter module the project's limiter slot names
  --contract-models-slot  serve the models module the project's models slot names, through listen-fire's client of it, on --listen; given a real key, it sends real requests to the vendor
  --contract-judge-slot  serve the judge module the project's judge slot names, through listen-fire's client of it, on --listen; its model calls go to the project's models role, which given a real key sends real requests to the vendor
  --contract-wake-slot  serve the wake module the project's wake slot names, through listen-fire's client of it, on --listen
  --contract-files-slot  serve the files module the project's files slot names, through listen-fire's file store and its checks, on --listen
  --contract-judge, --contract-files  serve listen-fire's built-in judge or files module, on --listen (the slot conformance suites' bridges)
  --contract-doors  serve the inbound doors over HTTP, their world arranged over stdin/stdout JSON-RPC (the inbound contract suite's bridge)
  --project-schema  project one adapter introspection (JSON on stdin) into its schema and notes (the projection's parity probe)
  --contract-secrets-slot  serve the secrets module the project's secrets slot names, through listen-fire's client of it, on --listen
  --contract-movements-slot  serve the movements module the project's movements slot names, through listen-fire's client of it, on --listen
  --contract-secrets  serve one secrets store over stdin/stdout JSON-RPC (the secrets contract suite's bridge)
  --version  this listen-fire's version (a release tag lf-v<version> is built from the crate at that version)
{CREDENTIAL_USAGE}";

struct Args {
    command: Option<String>,
    /// Positionals after the command (`resume <run-id>`).
    rest: Vec<String>,
    dir: PathBuf,
    ephemeral: bool,
    dry_run: bool,
    /// `listen-fire run --record`: what the run's trace records of each step.
    record: Option<&'static str>,
    /// `listen-fire run --seed`: the seed the runs it starts draw from.
    seed: Option<u64>,
    event: Option<PathBuf>,
    webhook: Option<String>,
    poll: Option<String>,
    check_only: bool,
    all: bool,
    body: Option<PathBuf>,
    /// `listen-fire run <movement> --text`: the manual Invocation's Text.
    text: Option<String>,
    install: Option<String>,
    headers: Vec<String>,
    port: Option<String>,
    reason: Option<String>,
    /// `listen-fire runs rerun --force`: rerun a failed attempt that committed writes, or failed on a write that may have been applied.
    force: bool,
    /// `listen-fire install --frozen`: change nothing, and fail when lf.lock would change.
    frozen: bool,
    /// `listen-fire add --yes`: do not ask before adding.
    yes: bool,
    /// `listen-fire cancel --fired`: the runs it fired, and theirs, too.
    fired: bool,
    subscription: Option<String>,
    since: Option<String>,
    /// `listen-fire deliveries show --request`: print the request it kept.
    request: bool,
    /// `listen-fire listens replay --delivery`: the kept delivery to put the listen through.
    delivery: Option<String>,
    contract_store: Option<String>,
    contract_store_slot: bool,
    contract_limiter: bool,
    contract_limiter_slot: bool,
    contract_models_slot: bool,
    contract_judge_slot: bool,
    contract_wake_slot: bool,
    contract_secrets_slot: bool,
    contract_movements_slot: bool,
    contract_ocr_slot: bool,
    contract_files_slot: bool,
    doors_only: bool,
    contract_judge: bool,
    contract_files: bool,
    /// `--kit-models-stand-in`: the module test kit's stand-in for the models role, which a judge asks (crate::kit::stand_in).
    kit_models_stand_in: bool,
    listen: Option<String>,
    contract_doors: bool,
    store: Option<String>,
    team: Option<String>,
    until_idle: bool,
    max_seconds: Option<u64>,
    kinds: Option<String>,
    start_timeout: Option<std::time::Duration>,
    project_schema: bool,
    json: bool,
    /// `listen-fire check --functions`: also list each function with what it may do.
    functions: bool,
    help: bool,
    version: bool,
}

fn parse_args(argv: &[String]) -> Result<Args, String> {
    let mut args = Args {
        command: None,
        rest: Vec::new(),
        dir: std::env::current_dir().map_err(|e| e.to_string())?,
        ephemeral: false,
        dry_run: false,
        record: None,
        seed: None,
        event: None,
        webhook: None,
        poll: None,
        check_only: false,
        all: false,
        body: None,
        text: None,
        install: None,
        headers: Vec::new(),
        port: None,
        reason: None,
        force: false,
        frozen: false,
        yes: false,
        fired: false,
        subscription: None,
        since: None,
        request: false,
        delivery: None,
        contract_store: None,
        contract_store_slot: false,
        contract_limiter: false,
        contract_limiter_slot: false,
        contract_models_slot: false,
        contract_judge_slot: false,
        contract_wake_slot: false,
        contract_secrets_slot: false,
        contract_movements_slot: false,
        contract_ocr_slot: false,
        contract_files_slot: false,
        doors_only: false,
        contract_judge: false,
        contract_files: false,
        kit_models_stand_in: false,
        listen: None,
        contract_doors: false,
        store: None,
        team: None,
        until_idle: false,
        max_seconds: None,
        kinds: None,
        start_timeout: None,
        project_schema: false,
        json: false,
        functions: false,
        help: false,
        version: false,
    };
    let mut rest = argv.iter();
    while let Some(arg) = rest.next() {
        let mut value = |name: &str| rest.next().cloned().ok_or_else(|| format!("{name} needs a value"));
        match arg.as_str() {
            "--dir" => args.dir = PathBuf::from(value("--dir")?),
            "--event" => args.event = Some(PathBuf::from(value("--event")?)),
            "--webhook" => args.webhook = Some(value("--webhook")?),
            "--poll" => args.poll = Some(value("--poll")?),
            "--check" => args.check_only = true,
            "--all" => args.all = true,
            "--body" => args.body = Some(PathBuf::from(value("--body")?)),
            "--text" => args.text = Some(value("--text")?),
            "--install" => args.install = Some(value("--install")?),
            "--header" => args.headers.push(value("--header")?),
            "--port" => args.port = Some(value("--port")?),
            "--reason" => args.reason = Some(value("--reason")?),
            "--force" => args.force = true,
            "--frozen" => args.frozen = true,
            "--yes" => args.yes = true,
            "--fired" => args.fired = true,
            "--subscription" => args.subscription = Some(value("--subscription")?),
            "--since" => args.since = Some(value("--since")?),
            "--request" => args.request = true,
            "--delivery" => args.delivery = Some(value("--delivery")?),
            "--contract-doors" => args.contract_doors = true,
            "--ephemeral" => args.ephemeral = true,
            "--json" => args.json = true,
            "--functions" => args.functions = true,
            "--dry-run" => args.dry_run = true,
            "--record" => {
                let level = value("--record")?;
                args.record = Some(match level.as_str() {
                    "none" => "none",
                    "places" => "places",
                    "values" => "values",
                    other => return Err(format!("--record {other}: the trace records at none, places or values")),
                });
            }
            "--seed" => {
                let raw = value("--seed")?;
                let max = runs::MAX_SEED;
                args.seed = Some(raw.parse().ok().filter(|seed| *seed <= max).ok_or_else(|| format!("--seed {raw}: a whole number from 0 to {max}"))?);
            }
            "--contract-store" => args.contract_store = Some(value("--contract-store")?),
            "--contract-store-slot" => args.contract_store_slot = true,
            "--contract-limiter" => args.contract_limiter = true,
            "--contract-limiter-slot" => args.contract_limiter_slot = true,
            "--contract-models-slot" => args.contract_models_slot = true,
            "--contract-judge-slot" => args.contract_judge_slot = true,
            "--contract-wake-slot" => args.contract_wake_slot = true,
            "--contract-secrets-slot" => args.contract_secrets_slot = true,
            "--contract-movements-slot" => args.contract_movements_slot = true,
            "--contract-ocr-slot" => args.contract_ocr_slot = true,
            "--contract-files-slot" => args.contract_files_slot = true,
            "--doors-only" => args.doors_only = true,
            "--contract-judge" => args.contract_judge = true,
            "--contract-files" => args.contract_files = true,
            "--kit-models-stand-in" => args.kit_models_stand_in = true,
            "--listen" => args.listen = Some(value("--listen")?),
            "--store" => args.store = Some(value("--store")?),
            "--team" => args.team = Some(value("--team")?),
            "--until-idle" => args.until_idle = true,
            "--kinds" => args.kinds = Some(value("--kinds")?),
            "--max-seconds" => {
                let raw = value("--max-seconds")?;
                let seconds = raw.parse().map_err(|_| format!("--max-seconds {raw}: a whole number of seconds"))?;
                // The drain's deadline is now plus these: a sum past the clock's range would panic there.
                if std::time::Instant::now().checked_add(std::time::Duration::from_secs(seconds)).is_none() {
                    return Err(format!("--max-seconds {raw}: more seconds than this machine's clock counts to"));
                }
                args.max_seconds = Some(seconds);
            }
            "--start-timeout" => {
                let raw = value("--start-timeout")?;
                let seconds = raw.parse().map_err(|_| format!("--start-timeout {raw}: a number of seconds"))?;
                args.start_timeout = Some(project::start_timeout_of(seconds, "--start-timeout")?);
            }
            "--project-schema" => args.project_schema = true,
            "-h" | "--help" => args.help = true,
            "-V" | "--version" => args.version = true,
            flag if flag.starts_with("--dir=") => args.dir = PathBuf::from(&flag["--dir=".len()..]),
            flag if flag.starts_with('-') => return Err(format!("unknown option \"{flag}\"")),
            positional if args.command.is_none() => args.command = Some(positional.to_string()),
            positional => args.rest.push(positional.to_string()),
        }
    }
    // Each of these belongs to one command; to any other it is as unknown as it was before.
    for (flag, given, owners) in [("--frozen", args.frozen, &["install"][..]), ("--yes", args.yes, &["add", "install", "update"][..])] {
        if given && !args.command.as_deref().is_some_and(|command| owners.contains(&command)) {
            return Err(format!("unknown option \"{flag}\""));
        }
    }
    // Only `update` and the commands that fire a program have a dry run; `remove` must not delete when asked for one.
    if args.dry_run && matches!(args.command.as_deref(), Some("add" | "install" | "remove")) {
        return Err("unknown option \"--dry-run\"".to_string());
    }
    Ok(args)
}

async fn run(argv: Vec<String>) -> Result<i32, String> {
    // Before `credential`, which reads a module's declarations too.
    token_settings::configure(&|var| std::env::var(var).ok())?;
    if let Some(code) = credential_cmd::dispatch(&argv).await {
        return code;
    }
    if let [flag, target] = argv.as_slice()
        && flag == "--contract-secrets"
    {
        return contract_secrets::serve(std::path::Path::new(target)).await.map(|()| 0);
    }
    let args = parse_args(&argv)?;
    log::install(std::env::var("LF_LOG").ok().as_deref())?;
    request_gate::configure(&|var| std::env::var(var).ok())?;
    role_contract::configure(&|var| std::env::var(var).ok())?;
    if let Some(code) = serve_contract_bridge(&args).await? {
        return Ok(code);
    }
    if args.contract_doors {
        #[cfg(feature = "serve")]
        return contract_doors::serve().await.map(|()| 0);
        #[cfg(not(feature = "serve"))]
        return Err(listener::NOT_BUILT.to_string());
    }
    let mut out = std::io::stdout().lock();
    if args.version {
        // The first line stays `listen-fire <version>`: Homebrew's test and the upgrade tests read it.
        writeln!(out, "listen-fire {}", env!("CARGO_PKG_VERSION")).map_err(|e| e.to_string())?;
        writeln!(out, "adapter protocol 2.0–2.{}", protocol::SPEAKS_MINOR).map_err(|e| e.to_string())?;
        if let Some((root, modules)) = externals::bundled_module_versions() {
            writeln!(out, "bundled modules ({}):", root.display()).map_err(|e| e.to_string())?;
            for line in modules {
                writeln!(out, "  {line}").map_err(|e| e.to_string())?;
            }
        }
        return Ok(0);
    }
    if args.project_schema {
        let mut input = Vec::new();
        std::io::Read::read_to_end(&mut std::io::stdin(), &mut input).map_err(|e| e.to_string())?;
        writeln!(out, "{}", schema::probe(&json::Js::parse(&input)?)?.to_json()).map_err(|e| e.to_string())?;
        return Ok(0);
    }
    let Some(command) = args.command.clone().filter(|_| !args.help) else {
        writeln!(out, "{}", USAGE.replace("{CREDENTIAL_USAGE}", credential_cmd::USAGE)).map_err(|e| e.to_string())?;
        return Ok(if args.help { 0 } else { 2 });
    };
    let load_with = |loader: fn(&std::path::Path) -> Result<project::Project, String>| -> Result<project::Project, String> {
        let mut project = loader(&args.dir)?;
        if let Some(waited) = args.start_timeout {
            project.start_timeout = waited;
        }
        Ok(project)
    };
    let load = || load_with(project::load_project);
    match command.as_str() {
        "init" => init::run(&args.rest.first().map(PathBuf::from).unwrap_or_else(|| args.dir.clone()), &mut out),
        "check" => {
            let project = load()?;
            let store = store_of(&args, &project);
            check::run(&project, check::CheckAsked { json: args.json, functions: args.functions }, store, &mut out).await
        }
        "example" => examples::run(&args.rest, &mut out),
        "catalog" if !args.rest.is_empty() => match args.rest.as_slice() {
            [_] if args.json => Err("listen-fire catalog <address> has no --json form yet: it is not designed. Leave out --json for the text, or the address for the whole snapshot".to_string()),
            [one] => {
                let project = load()?;
                address::run(&project, one, &store_of(&args, &project), &mut out).await
            }
            _ => {
                eprintln!("usage: listen-fire catalog ['<address>'] [--json]");
                Ok(2)
            }
        },
        "catalog" => {
            let project = load()?;
            let store = store_of(&args, &project);
            let opened = check::open_checking_in(&project, check::CheckingIn { scope: check::Scope::Held, store: &store }).await?;
            match opened {
                check::Opened::Ready(checking) => {
                    // A connection that cannot be described hides no other: the
                    // rest are printed, it is named with why, and the exit says so.
                    let undescribed: Vec<String> = checking.undescribed.iter().map(|u| format!("connection {}: could not be described: {}", u.connection, u.why)).collect();
                    if args.json {
                        writeln!(out, "{}", checking.catalog.to_json()).map_err(|e| e.to_string())?;
                        for line in &undescribed {
                            eprintln!("{line}");
                        }
                    } else {
                        writeln!(out, "{}", catalog::catalog_text(&checking.catalog)).map_err(|e| e.to_string())?;
                        if !undescribed.is_empty() {
                            writeln!(out, "\n{}", undescribed.join("\n")).map_err(|e| e.to_string())?;
                        }
                    }
                    Ok(if undescribed.is_empty() { 0 } else { 1 })
                }
                check::Opened::MissingCredentials(missing) => {
                    if args.json {
                        return lfjson::emit(&mut out, &lfjson::missing_doc(&missing), 1);
                    }
                    for m in &missing {
                        writeln!(out, "{}", check::missing_line(m)).map_err(|e| e.to_string())?;
                    }
                    Ok(1)
                }
            }
        }
        "lsp" => lsp::run(&args.dir, &mut out).await,
        "upgrade" => {
            let project = load_with(project::load_project_to_upgrade)?;
            let store = store_of(&args, &project);
            upgrade::run(&project, upgrade::UpgradeOptions { check_only: args.check_only, all: args.all, store: &store }, &mut out).await
        }
        "run" => {
            if args.text.is_some() && (args.event.is_some() || args.poll.is_some() || args.webhook.is_some()) {
                eprintln!("listen-fire run --text gives a manual run its text: listen-fire run <movement> --text \"…\" (an event file carries its own payload)");
                return Ok(2);
            }
            if let (Some(external), Some(body)) = (&args.webhook, &args.body) {
                let project = load()?;
                let store = store_of(&args, &project)?;
                let session = runs::open_session(project, &runs::Opening { ephemeral: args.ephemeral, store: &store, role: runs::Role::Command, routes_listens: true }).await?.recording_at(args.record).seeded(args.seed);
                let delivery = serve::WebhookFile { external, install: args.install.as_deref(), body, headers: &args.headers };
                return match serve::receive_webhook(&session, delivery).await {
                    Ok(fired) => report_fired(&fired, args.json, &mut out),
                    // The status and the code let a caller (the module test kit) tell a door's refusal from a door that failed, and which refusal it was.
                    Err(doors::NotTaken { status: Some(status), code, said }) if args.json => {
                        let code = code.unwrap_or_default();
                        lfjson::emit(&mut out, &json::Js::Obj(crate::obj! { "error" => json::Js::str(&said), "status" => json::Js::Num(status.into()), "code" => json::Js::str(&code) }), 1)
                    }
                    Err(not_taken) => Err(not_taken.said),
                };
            }
            if let Some(movement) = &args.poll {
                let project = load()?;
                let store = store_of(&args, &project)?;
                let session = runs::open_session(project, &runs::Opening { ephemeral: args.ephemeral, store: &store, role: runs::Role::Command, routes_listens: true }).await?.recording_at(args.record).seeded(args.seed);
                return report_fired(&session.run_poll(movement).await?, args.json, &mut out);
            }
            let Some(event_file) = &args.event else {
                let Some(movement) = args.rest.first() else {
                    eprintln!("listen-fire run needs a movement (run on manual), --event <file>, or --webhook <external> --body <file>");
                    return Ok(2);
                };
                let project = load()?;
                let store = store_of(&args, &project)?;
                let session = runs::open_session(project, &runs::Opening { ephemeral: args.ephemeral, store: &store, role: runs::Role::Command, routes_listens: false }).await?.recording_at(args.record).seeded(args.seed);
                return report_fired(&session.run_manual(movement, args.text.as_deref(), args.dry_run).await?, args.json, &mut out);
            };
            let project = load()?;
            let store = store_of(&args, &project)?;
            if args.ephemeral && matches!(store, backend::StoreSpec::Postgres { .. }) {
                eprintln!("listen-fire: --ephemeral keeps its run state in a temporary file; it does not take a Postgres --store");
                return Ok(2);
            }
            let session = runs::open_session(project, &runs::Opening { ephemeral: args.ephemeral, store: &store, role: runs::Role::Command, routes_listens: true }).await?.recording_at(args.record).seeded(args.seed);
            let (external, event) = runs::read_event_file(event_file)?;
            // An event file holds arrivals (adapter protocol 2.6), judged
            // against the listens on their edges, as a delivery is.
            if event.get("arrivals").is_none() {
                eprintln!("listen-fire: {}: {}", event_file.display(), runs::retired_event_line(&external));
                return Ok(2);
            }
            if args.dry_run {
                eprintln!("listen-fire: --dry-run rehearses `run <movement>`; an event file of arrivals runs as delivered");
                return Ok(2);
            }
            let arrivals = arrivals::arrivals_of(&event).map_err(|e| format!("{}: {e}", event_file.display()))?;
            report_fired(&session.fire_arrivals(&external, &arrivals, runs::Delivered::default()).await?, args.json, &mut out)
        }
        "resume" => {
            let project = load()?;
            let store = store_of(&args, &project)?;
            // Resuming every due run drains the queued deliveries too, so it routes them.
            let session = runs::open_session(project, &runs::Opening { ephemeral: false, store: &store, role: runs::Role::Command, routes_listens: args.rest.is_empty() }).await?;
            let outcomes = match args.rest.first() {
                Some(run_id) => vec![session.resume_run(run_id).await?],
                // A work row that fails is retried later, unlogged.
                None => session.resume_all(&mut std::io::sink()).await?,
            };
            if outcomes.is_empty() && !args.json {
                let waiting = session.parked_runs()?.len();
                let line = match waiting {
                    0 => "no parked runs".to_string(),
                    n => format!("nothing due: {n} parked run(s) wait on a timer not yet come or an await not yet answered (listen-fire resume <run-id> runs one out now)"),
                };
                writeln!(out, "{line}").map_err(|e| e.to_string())?;
                return Ok(0);
            }
            report_runs(&outcomes, args.json, &mut out)
        }
        "runs" if args.rest.first().map(String::as_str) == Some("rerun") => {
            let Some(run_id) = args.rest.get(1) else {
                eprintln!("listen-fire runs rerun needs a run id");
                return Ok(2);
            };
            let project = load()?;
            let store = store_of(&args, &project)?;
            let session = runs::open_session(project, &runs::Opening { ephemeral: false, store: &store, role: runs::Role::Command, routes_listens: false }).await?;
            report_rerun(run_id, session.rerun(run_id, args.force).await?, args.json, &mut out)
        }
        "runs" => {
            let project = load()?;
            let store = backend::open_store(&store_of(&args, &project)?)?;
            if let Some("show") = args.rest.first().map(String::as_str) {
                let Some(run_id) = args.rest.get(1) else {
                    eprintln!("listen-fire runs show needs a run id");
                    return Ok(2);
                };
                let doc = lfjson::run_show_doc(&*store, run_id)?;
                if args.json {
                    return lfjson::emit(&mut out, &doc, 0);
                }
                return run_show::command(&project, &doc, store.tenant(), &mut out).await;
            }
            let rows = store.runs(50).map_err(|e| e.to_string())?;
            if args.json {
                return lfjson::emit(&mut out, &lfjson::runs_list_doc(&*store, &rows)?, 0);
            }
            for run in rows {
                let attempt = if run.attempt > 1 { format!(" (attempt {})", run.attempt) } else { String::new() };
                let stranded = if lfjson::is_stranded(&*store, &run)? { " (stranded)" } else { "" };
                writeln!(out, "{} {} {}:{} {}{stranded}{attempt}", run.id, run.started_at, run.file, run.movement, run.status).map_err(|e| e.to_string())?;
            }
            Ok(0)
        }
        "listens" => {
            let project = load()?;
            let store = store_of(&args, &project)?;
            let replaying = args.rest.first().map(String::as_str) == Some("replay");
            // A replay queues work, which the wake slot is told of; the other commands only read.
            if replaying {
                let env: Vec<(String, String)> = std::env::vars().collect();
                wake::install(wake::of_project(&project, secrets::Secrets::open(&project, &env)?.credentials())?);
            }
            // A replay fires listens, so it refuses a project that fails check as serve does.
            let session = runs::open_session(project, &runs::Opening { ephemeral: false, store: &store, role: runs::Role::Command, routes_listens: replaying }).await?;
            if replaying {
                let Some(named) = args.rest.get(1) else {
                    eprintln!("listen-fire listens replay needs a listen: <file>:<movement> --delivery <id>");
                    return Ok(2);
                };
                let event = args.event.as_ref().map(|e| e.to_string_lossy().into_owned());
                let asked = listen_replay::Asked { named, delivery: args.delivery.as_deref(), event: event.as_deref(), force: args.force };
                return listen_replay::command(&session, &asked, &mut out).await;
            }
            listens_cmd::command(&session, &args.rest, &mut out)
        }
        "deliveries" => {
            let project = load()?;
            let store = backend::open_store(&store_of(&args, &project)?)?;
            let request = deliveries::Request { rest: &args.rest, subscription: args.subscription.as_deref(), since: args.since.as_deref(), json: args.json, with_request: args.request };
            deliveries::command(&*store, &request, &mut out)
        }
        "drain" => {
            let project = load()?;
            let store = store_of(&args, &project)?;
            let pool = args.kinds.as_deref().map(drain::Pool::of).transpose()?.unwrap_or_default();
            if !args.until_idle {
                let env: Vec<(String, String)> = std::env::vars().collect();
                movements_slot::require_watch(&project, &env, "listen-fire drain")?;
            }
            let mut session = runs::open_session(project, &runs::Opening { ephemeral: false, store: &store, role: runs::Role::Drain, routes_listens: true }).await?;
            session.pool = pool;
            drain::drain(&session, &drain::DrainOptions { until_idle: args.until_idle, max_seconds: args.max_seconds }, &mut out).await
        }
        #[cfg(not(feature = "registry"))]
        "add" | "install" | "update" => Err(install_cmd::NOT_BUILT.to_string()),
        #[cfg(feature = "registry")]
        "add" => match args.rest.as_slice() {
            _ if args.json => Err(no_json_form("add")),
            [asked] => {
                let mut prompter = prompt::Prompter::terminal();
                let project = load()?;
                install_cmd::add(&project, install_cmd::Adding { asked, yes: args.yes, prompter: &mut prompter, out: &mut out }).await
            }
            _ => {
                eprintln!("usage: listen-fire add <module>[@<version>] [--yes]");
                Ok(2)
            }
        },
        #[cfg(feature = "registry")]
        "update" => match args.rest.as_slice() {
            _ if args.json => Err(no_json_form("update")),
            [] | [_] => {
                let mut prompter = prompt::Prompter::terminal();
                let project = load()?;
                let _modules = (!args.dry_run).then(|| installed::lock_modules(&project.root));
                install_cmd::update(&project, install_cmd::Updating { only: args.rest.first().map(String::as_str), dry_run: args.dry_run, yes: args.yes, prompter: &mut prompter, out: &mut out }).await
            }
            _ => {
                eprintln!("usage: listen-fire update [<module>] [--dry-run] [--yes]");
                Ok(2)
            }
        },
        "remove" => match args.rest.as_slice() {
            _ if args.json => Err(no_json_form("remove")),
            [name] => {
                let project = load()?;
                let _modules = installed::lock_modules(&project.root);
                installed::remove_command(&project, installed::Removing { name, out: &mut out })
            }
            _ => {
                eprintln!("usage: listen-fire remove <module>");
                Ok(2)
            }
        },
        #[cfg(feature = "registry")]
        "install" => match args.rest.as_slice() {
            _ if args.json => Err(no_json_form("install")),
            [] => {
                let mut prompter = prompt::Prompter::terminal();
                let project = load()?;
                let _modules = installed::lock_modules(&project.root);
                install_cmd::install(&project, install_cmd::Installing { frozen: args.frozen, yes: args.yes, prompter: &mut prompter, out: &mut out }).await
            }
            _ => {
                eprintln!("usage: listen-fire install [--frozen] [--yes]");
                Ok(2)
            }
        },
        #[cfg(not(feature = "serve"))]
        "serve" => Err(listener::NOT_BUILT.to_string()),
        #[cfg(feature = "serve")]
        "serve" => {
            let project = load()?;
            let store = store_of(&args, &project)?;
            let doors_only = listener::doors_only(args.doors_only, std::env::var("LF_DOORS_ONLY").ok().as_deref())?;
            listener::run(project, listener::Serving { ephemeral: args.ephemeral, store: &store, port: args.port.as_deref(), doors_only }).await
        }
        "files" => match args.rest.as_slice() {
            [sub] if sub == "collect" => {
                let project = load()?;
                collector::command(&project, &store_of(&args, &project)?, args.dry_run, &mut out).await
            }
            _ => {
                eprintln!("usage: listen-fire files collect [--dry-run]");
                Ok(2)
            }
        },
        "call" => {
            eprintln!("{}", serve::CALL_RETIRED);
            Ok(2)
        }
        "cancel" => {
            let project = load()?;
            let request = serve::CancelRequest { run_id: args.rest.first().map(String::as_str), reason: args.reason.as_deref(), json: args.json, fired: args.fired };
            serve::cancel_command(&store_of(&args, &project)?, &request, &mut out).await
        }
        other => {
            eprintln!("unknown command \"{other}\"\n{}", USAGE.replace("{CREDENTIAL_USAGE}", credential_cmd::USAGE));
            Ok(2)
        }
    }
}

fn report_runs(outcomes: &[runs::RunOutcome], json: bool, out: &mut impl Write) -> Result<i32, String> {
    if json { lfjson::emit(out, &lfjson::runs_doc(outcomes, &[]), lfjson::exit_of(outcomes)) } else { runs::report(outcomes, runs::Results::Shown, out) }
}

fn report_rerun(run_id: &str, rerun: runs::Rerun, json: bool, out: &mut impl Write) -> Result<i32, String> {
    match rerun {
        runs::Rerun::Ran { attempt, outcome } => {
            let outcomes = [*outcome];
            if json {
                return lfjson::emit(out, &lfjson::rerun_doc(attempt, &outcomes[0]), lfjson::exit_of(&outcomes));
            }
            writeln!(out, "run {run_id}: attempt {attempt}, on its own event and the movement as the project holds it now").map_err(|e| e.to_string())?;
            runs::report(&outcomes, runs::Results::Shown, out)
        }
        runs::Rerun::Refused(refused) => {
            if json {
                return lfjson::emit(out, &lfjson::rerun_refused_doc(run_id, &refused), 1);
            }
            eprintln!("listen-fire: {}", refused.message(run_id));
            Ok(1)
        }
    }
}

fn report_fired(fired: &runs::Fired, json: bool, out: &mut impl Write) -> Result<i32, String> {
    if json { lfjson::emit(out, &lfjson::fired_doc(fired), lfjson::exit_of(&fired.outcomes)) } else { fired.report(out) }
}

/// Where a command keeps its run state: `--store`, else the store slot's module.
fn store_of(args: &Args, project: &project::Project) -> Result<backend::StoreSpec, String> {
    backend::StoreSpec::of_command(args.store.as_deref(), project, args.team.as_deref(), &connect::process_env())
}

fn main() {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    // Hidden: the isolated PDF reader (src/pdf_text.rs) re-executes listen-fire in this mode.
    #[cfg(feature = "pdf")]
    if argv.as_slice() == ["--pdf-text"] {
        std::process::exit(pdf_text::child_main());
    }
    let wants_json = argv.iter().any(|a| a == "--json");
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("a tokio runtime");
    // A LocalSet, so a listener's connections run as tasks on this one thread.
    // With room, because a run's values reach this thread as deep as the engine
    // lets them cross, and what reads, copies and drops them recurses.
    let code = movement_engine::with_room(|| {
        runtime.block_on(tokio::task::LocalSet::new().run_until(async {
            let code = run(argv).await;
            // Before the wait below, which can be half a minute: a model call a judge asked for whose
            // judgment the host gave up on is not waited for at exit.
            #[cfg(feature = "wasm")]
            llm_calls::warn_of_calls_still_running();
            // A one shot command ends right after its last call: the releases still on their way
            // go first, while the limiter they go to still runs. So do the places the limits door
            // holds for calls still in flight.
            limiter::on_the_way_out().await;
            // process::exit runs no destructor: the module processes go now.
            module_hosts::stop_all();
            code
        }))
    });
    let code = match code {
        Ok(code) => code,
        Err(message) if wants_json => {
            println!("{}", json::Js::Obj(crate::obj! { "error" => json::Js::str(&message) }).to_json());
            1
        }
        Err(message) => {
            eprintln!("listen-fire: {message}");
            1
        }
    };
    drop(runtime);
    std::process::exit(code);
}

/// `listen-fire --contract-<slot>`: one of listen-fire's built-in core modules served as a
/// module over adapter protocol 2's HTTP, for the slot's conformance suite.
/// None when no such flag is given.
#[cfg(feature = "serve")]
async fn serve_contract_bridge(args: &Args) -> Result<Option<i32>, String> {
    let listen = || slot_server::Listen::of(args.listen.as_deref());
    let project_env = || -> Result<(project::Project, Vec<(String, String)>), String> { Ok((project::load_project(&args.dir)?, std::env::vars().collect())) };
    if let Some(spec) = &args.contract_store {
        let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
        contract_store::serve(&backend::StoreSpec::parse(spec, &cwd, args.team.as_deref())?, listen()?).await?;
    } else if args.contract_store_slot {
        let (project, env) = project_env()?;
        contract_store::serve(&backend::StoreSpec::of_command(None, &project, args.team.as_deref(), &env)?, listen()?).await?;
    } else if args.contract_limiter {
        contract_limiter::serve(std::sync::Arc::new(limiter::MemoryLimiter::default()), listen()?).await?;
    } else if args.contract_limiter_slot {
        let (project, env) = project_env()?;
        contract_limiter::serve(limiter::of_project(&project, secrets::Secrets::open(&project, &env)?.credentials())?, listen()?).await?;
    } else if args.contract_models_slot {
        let (project, env) = project_env()?;
        let (Some(models), Some(module)) = (remote_slots::models_module(&project, secrets::Secrets::open(&project, &env)?.credentials())?, &project.core.models) else {
            return Err(crate::llm_calls::MODELS_ROLE_EMPTY.to_owned());
        };
        contract_models::serve(models, &module.written(), listen()?).await?;
    } else if args.contract_judge_slot {
        let (project, env) = project_env()?;
        let secrets = secrets::Secrets::open(&project, &env)?;
        let credentials = secrets.credentials();
        // As a session does (crate::runs::open_session): the models role, then the door this thread
        // serves the judge's asks from while it awaits the judge.
        remote_slots::install_models(&project, credentials)?;
        #[cfg(feature = "wasm")]
        llm_calls::open_module_asks();
        let Some(judge) = remote_slots::judge_module(&project, credentials)? else {
            return Err(format!("the project's judge slot names the built in judge ({}): serve it with --contract-judge", project.core.judge.written()));
        };
        contract_judge::serve(judge, &project.core.judge.written(), listen()?).await?;
    } else if args.contract_wake_slot {
        let (project, env) = project_env()?;
        let Some(module) = &project.core.wake else { return Err("the project's wake slot is empty: name a wake module in lf.yaml's `core: { wake: … }`".to_string()) };
        let Some(wake) = wake::of_project(&project, secrets::Secrets::open(&project, &env)?.credentials())? else { return Err(format!("{}: no wake module to serve", module.name)) };
        contract_wake::serve(wake, &module.name, listen()?).await?;
    } else if args.contract_secrets_slot {
        let (project, env) = project_env()?;
        contract_secrets_slot::serve(secrets::Secrets::open(&project, &env)?.store_handle(), &project.core.secrets.name, listen()?).await?;
    } else if args.contract_movements_slot {
        let (project, env) = project_env()?;
        contract_movements_slot::serve(movements_slot::of_project(&project, &env)?, &project.core.movements.name, listen()?).await?;
    } else if args.contract_ocr_slot {
        let (project, env) = project_env()?;
        let Some(module) = &project.core.ocr else { return Err("the project's ocr slot is empty: name an OCR module in lf.yaml's `core: { ocr: … }`".to_string()) };
        contract_ocr::serve(module, secrets::Secrets::open(&project, &env)?.credentials(), listen()?).await?;
    } else if args.contract_files_slot {
        let (project, env) = project_env()?;
        contract_slots::serve_files_slot(&project, secrets::Secrets::open(&project, &env)?.credentials(), listen()?).await?;
    } else if args.contract_judge {
        contract_slots::serve_judge(listen()?).await?;
    } else if args.contract_files {
        contract_slots::serve_files(listen()?).await?;
    } else if args.kit_models_stand_in {
        #[cfg(feature = "kit")]
        kit::stand_in::serve(&args.dir, listen()?).await?;
        #[cfg(not(feature = "kit"))]
        return Err(kit::NOT_BUILT.to_string());
    } else {
        return Ok(None);
    }
    Ok(Some(0))
}

/// Without the `serve` feature listen-fire has no server to put a built-in module behind.
#[cfg(not(feature = "serve"))]
async fn serve_contract_bridge(args: &Args) -> Result<Option<i32>, String> {
    let asked = args.contract_store.is_some()
        || args.contract_store_slot
        || args.contract_limiter
        || args.contract_limiter_slot
        || args.contract_models_slot
        || args.contract_judge_slot
        || args.contract_wake_slot
        || args.contract_secrets_slot
        || args.contract_movements_slot
        || args.contract_ocr_slot
        || args.contract_files_slot
        || args.contract_judge
        || args.contract_files
        || args.kit_models_stand_in;
    if asked { Err(listener::NOT_BUILT.to_string()) } else { Ok(None) }
}

#[cfg(test)]
mod arg_tests {
    use super::parse_args;

    fn parse(words: &[&str]) -> Result<(), String> {
        parse_args(&words.iter().map(|w| w.to_string()).collect::<Vec<_>>()).map(|_| ())
    }

    /// A flag is refused by name, never a panic: the drain's deadline is now plus these seconds.
    #[test]
    fn a_max_seconds_past_what_the_clock_counts_to_is_refused_by_name() {
        assert!(parse(&["drain", "--max-seconds", "30"]).is_ok());
        for absurd in ["18446744073709551615", "9300000000000000000"] {
            let refused = parse(&["drain", "--max-seconds", absurd]).unwrap_err();
            assert_eq!(refused, format!("--max-seconds {absurd}: more seconds than this machine's clock counts to"));
        }
    }

    #[test]
    fn frozen_and_yes_belong_to_one_command_each() {
        assert!(parse(&["install", "--frozen"]).is_ok());
        assert!(parse(&["--frozen", "install"]).is_ok());
        for words in [&["add", "@lf/airtable", "--yes"][..], &["install", "--yes"], &["install", "--frozen", "--yes"], &["update", "--yes"], &["update", "@lf/airtable", "--yes"]] {
            assert!(parse(words).is_ok(), "{words:?}");
        }
        for words in [&["check", "--frozen"][..], &["add", "x", "--frozen"], &["remove", "x", "--yes"], &["run", "m", "--yes"], &["--yes"]] {
            assert_eq!(parse(words).unwrap_err().split('"').nth(1), Some(if words.contains(&"--yes") { "--yes" } else { "--frozen" }), "{words:?}");
        }
    }

    #[test]
    fn to_and_dry_run_belong_to_modules_publish_alone() {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let cases: [(&[&str], &str); 6] = [
            (&["modules", "show", "@lf/airtable", "--dry-run"], "--dry-run"),
            (&["modules", "test", "@lf/airtable", "--to", "ghcr.io/acme/crm"], "--to"),
            (&["connect", "@lf/airtable", "--dry-run"], "--dry-run"),
            (&["connect", "@lf/airtable", "--to", "ghcr.io/acme/crm"], "--to"),
            (&["credential", "list", "--dry-run"], "--dry-run"),
            (&["credential", "list", "--to", "ghcr.io/acme/crm"], "--to"),
        ];
        for (words, flag) in cases {
            let argv: Vec<String> = words.iter().map(|w| w.to_string()).collect();
            let answered = runtime.block_on(crate::credential_cmd::dispatch(&argv));
            assert_eq!(answered, Some(Err(format!("unknown option \"{flag}\""))), "{words:?}");
        }
    }
}
