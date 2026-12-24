//! `listen-fire check`: every diagnostic the project's files have, by the Rust
//! checker natively (the same `check_source` the engine artifact's
//! `check_program` export runs), against the catalog the externals answer.
//! Its output: one line per diagnostic, then a count; exit 1 when any is an error.

use std::io::Write;
use std::rc::Rc;

use std::collections::BTreeMap;

use indexmap::IndexMap;
use movement_checker::codes::IMPORT_UNKNOWN;
use movement_checker::host::native::NativeZones;
use movement_checker::{CheckOptions, Severity};
use movement_parser::ast::Program;
use movement_parser::catalog::helpers::position_key;
use movement_parser::catalog::snapshot::{Args, instance_schema_key};
use movement_parser::catalog::types::{ArgKind, CatalogSnapshot, ConstructionArg, JsMap};
use movement_parser::util::form::{external_text, form_of_text, read_json_text};
use serde_json::json;

use crate::catalog::{ConnectionSchemas, Described, catalog_of, connections_of};
use crate::member_walk::{Walk, Walker, position_arg_options};
use crate::credential_calls::{CallOrigin, StateOf};
use crate::externals::{External, ModuleCall, RunningExternal, needed_externals, rpc_reaching, scan_externals, start_externals};
use crate::installed::{Finding, Severity as InstalledSeverity, LOCK_FILE, MODULES_DIR, check_installed};
use crate::json::Js;
use crate::lfjson::Found;
use crate::project::Project;
use crate::refinements::{InstanceChain, Refining, refine_instance_schema};
use crate::protocol::shape_error;
use crate::schema::{Declarant, Introspected, RETIRED_ENTRY_KEYS, RETIRED_MANIFEST_KEYS, ambiguous_arrivals, describe_external_schema, never_empty_beside_many, one_type_per_id, reference_name, refusal_refused, retired_entry_key, retired_reference_key, undeclared_arrival_field, unreadable_answer_shape_from, unreadable_listening, unreadable_literals_from, unreadable_owned_field, unreadable_record_field, unreadable_settings_become};
use crate::secrets::{Construction, Credential, Credentials, Imported, MissingCredential, Secrets, imported_credentials, missing_credentials};
use crate::sources::{MovementFile, Parsed, scan_movements};

/// What a command tells a module where no store names a tenant (`crate::backend::tenant_told`), and the one tenant a SQLite store has.
pub const LOCAL_TENANT: &str = "local";

/// A parse refusal, worded as `MovementParseError` words it.
pub struct ParseError {
    pub message: String,
    pub line: usize,
    pub column: usize,
}

/// The program, parsed as the TypeScript `parseProgram` parses it (eagerly,
/// over the engine's text form).
pub fn parse(source: &str) -> Result<Program, ParseError> {
    movement_parser::stmt::parse_program(&form_of_text(source), true).map_err(|e| ParseError {
        message: format!("{} (line {}, col {})", external_text(&e.message), e.loc.line, e.loc.col),
        line: e.loc.line,
        column: e.loc.col,
    })
}

pub struct FileDiagnostic {
    pub line: usize,
    pub column: usize,
    pub end_line: usize,
    pub end_column: usize,
    pub code: String,
    pub message: String,
    pub severity: &'static str,
    /// The exact rewrite that resolves it, when the checker offers one.
    pub fix: Option<Js>,
    /// What to try when the diagnostic may mean a module was never added; not part of the
    /// diagnostic's own text.
    pub hint: Option<String>,
}

/// Every diagnostic one file has. A file that does not parse has one, its parse refusal.
pub fn check_file(file: &MovementFile, catalog: &CatalogSnapshot) -> Result<Vec<FileDiagnostic>, String> {
    check_parsed(file, &parse(&file.source), catalog)
}

/// `check_file`, the file already parsed (`parsed`, its text's parse).
pub fn check_parsed(file: &MovementFile, parsed: &Result<Program, ParseError>, catalog: &CatalogSnapshot) -> Result<Vec<FileDiagnostic>, String> {
    if let Err(refused) = parsed {
        return Ok(vec![FileDiagnostic {
            line: refused.line,
            column: refused.column,
            end_line: refused.line,
            end_column: refused.column,
            code: "MOV_PARSE".into(),
            message: refused.message.clone(),
            severity: "error",
            fix: None,
            hint: None,
        }]);
    }
    // A retired module is refused where it is named: the checker alone would read the name as
    // whatever serves it now (`system` reads as the unit), and pass the file.
    let retired = parsed.as_ref().map(crate::externals::retired_in).unwrap_or_default();
    if !retired.is_empty() {
        return Ok(retired
            .into_iter()
            .map(|(span, module)| {
                let refusal = module.refusal();
                FileDiagnostic {
                    line: span.start.line,
                    column: span.start.col,
                    end_line: span.end.line,
                    end_column: span.end.col,
                    code: refusal.code.into(),
                    message: refusal.message,
                    severity: "error",
                    fix: None,
                    hint: None,
                }
            })
            .collect());
    }
    let addable = parsed.as_ref().map(crate::externals::addable_adapters).unwrap_or_default();
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &NativeZones };
    let diagnostics = movement_checker::check_source(&file.source, catalog, options)
        .map_err(|refusal| format!("the Rust checker refused {}: {}", file.path.display(), refusal.message))?;
    Ok(diagnostics
        .into_iter()
        .map(|d| FileDiagnostic {
            hint: (d.code == IMPORT_UNKNOWN)
                .then(|| addable.iter().find(|a| d.message == a.unknown_message()))
                .flatten()
                .map(crate::externals::Addable::hint),
            line: d.span.start.line,
            column: d.span.start.col,
            end_line: d.span.end.line,
            end_column: d.span.end.col,
            fix: d.fix.as_ref().and_then(|fix| Js::parse(fix.to_string().as_bytes()).ok()),
            message: external_text(&d.message).into_owned(),
            code: d.code,
            severity: match d.severity {
                None => "error",
                Some(Severity::Warning) => "warning",
                Some(Severity::Info) => "info",
            },
        })
        .collect())
}

/// What `check` reads: the project's files and the catalog they check against.
pub struct Checking {
    pub files: Vec<MovementFile>,
    pub catalog: Js,
    /// The externals the catalog was read from (their processes stay up
    /// until idle: crate::module_hosts).
    pub _running: Vec<Rc<RunningExternal>>,
    secrets: Secrets,
    /// Each external's connections as described, by its name: what
    /// `catalog_with` narrows further.
    schemas: IndexMap<String, ConnectionSchemas>,
    scope: Scope,
    /// The connections that could not be described, each with why: only a
    /// `Held` scope goes on past one (a `Used` one fails the check).
    pub undescribed: Vec<Undescribed>,
    /// The module state store the check that opened this opened, for the describes `catalog_with` asks again.
    state: Option<std::sync::Arc<crate::credential_calls::StateStore>>,
    /// The tenant the modules are told while the catalog is read (`crate::backend::tenant_told`).
    tenant: String,
}

/// Which connections are described.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// Those the files make: a credential bound but never named is never
    /// asked, so a server it names that is down fails no check.
    Used,
    /// Every one the project holds (each installed adapter, each credential
    /// bound to it), named by a file or not: what an author with no program
    /// yet reads to see what can be connected.
    Held,
}

pub enum Opened {
    Ready(Checking),
    /// Credentials the files name that the secrets lack, printed as the check's errors.
    MissingCredentials(Vec<MissingCredential>),
}

pub async fn open_checking(project: &Project, store: &StoreOf) -> Result<Opened, String> {
    open_checking_in(project, CheckingIn { scope: Scope::Used, store }).await
}

/// The project's store as the command that reads names it (`--store`, `--team`), or why it has none.
pub type StoreOf = Result<crate::backend::StoreSpec, String>;

/// How far a check reads, and the store whose tenant its modules are told (`crate::backend::tenant_told`)
/// and whose module state they may read.
pub struct CheckingIn<'a> {
    pub scope: Scope,
    pub store: &'a StoreOf,
}

pub async fn open_checking_in(project: &Project, reading: CheckingIn<'_>) -> Result<Opened, String> {
    let CheckingIn { scope, store } = reading;
    let tenant = crate::backend::tenant_told(store);
    open_reading(project, Opening { scope, reading: Reading::Scanned(scan_movements(project)?), state: state_to_read(store), tenant: &tenant }).await
}

/// The module state the modules a command describes may read, never write: `check`'s, and every command that
/// describes modules for a catalog, so a module whose description reads its state is described alike by each.
/// A store that cannot be read lends the modules no state.
#[cfg(feature = "wasm")]
pub fn state_to_read(store: &StoreOf) -> Option<std::sync::Arc<crate::credential_calls::StateStore>> {
    match store.as_ref().map(crate::credential_calls::StateStore::open_reading) {
        Ok(Ok(state)) => Some(std::sync::Arc::new(state)),
        Ok(Err(why)) => {
            eprintln!("listen-fire: module state is not read: {why}");
            None
        }
        Err(_) => None,
    }
}

#[cfg(not(feature = "wasm"))]
pub fn state_to_read(_store: &StoreOf) -> Option<std::sync::Arc<crate::credential_calls::StateStore>> {
    None
}

/// What one program alone needs, whatever the project's files name: the
/// connection it makes, described and narrowed by the hops it walks, by the
/// step every check uses. A module not installed is refused by naming the
/// ones that are, so then each of those is read too.
pub async fn open_checking_of(project: &Project, program: &MovementFile, store: &StoreOf) -> Result<Opened, String> {
    let parsed = Parsed::of(program);
    let externals = scan_externals(project)?;
    let installed = |module: &str| externals.iter().any(|e| e.manifest.kind != "plugin" && (e.manifest.name == module || e.manifest.module_name() == Some(module)));
    let all_installed = parsed.program.as_ref().is_ok_and(|program| crate::secrets::Named::of(program).adapters().all(|module| installed(&module)));
    let tenant = crate::backend::tenant_told(store);
    open_reading(project, Opening { scope: if all_installed { Scope::Used } else { Scope::Held }, reading: Reading::One(program), state: state_to_read(store), tenant: &tenant }).await
}

/// The files a check reads: the project's, already scanned once, or one program alone.
enum Reading<'a> {
    Scanned(Vec<MovementFile>),
    One(&'a MovementFile),
}

/// What a check opens: how far it describes, the files it reads, and the module state store of the
/// command that runs it, which the modules it asks may read.
struct Opening<'a> {
    scope: Scope,
    reading: Reading<'a>,
    state: Option<std::sync::Arc<crate::credential_calls::StateStore>>,
    tenant: &'a str,
}

async fn open_reading(project: &Project, opening: Opening<'_>) -> Result<Opened, String> {
    let Opening { scope, reading, state, tenant } = opening;
    let env: Vec<(String, String)> = std::env::vars().collect();
    let secrets = Secrets::open(project, &env)?;
    let credentials = secrets.credentials();
    let (files, program) = match reading {
        Reading::Scanned(files) => (files, None),
        Reading::One(program) => (vec![program.clone()], Some(program)),
    };
    let read_files = || match program {
        Some(program) => Ok(vec![program.clone()]),
        None => scan_movements(project),
    };
    let parsed = Parsed::each(&files, &[]);
    let missing = missing_credentials(&parsed, &secrets);
    if !missing.is_empty() {
        return Ok(Opened::MissingCredentials(missing));
    }
    // A check starts only what the files import: a third-party graph is
    // read live, so its module runs for the check.
    let held = |e: &External| scope == Scope::Held && e.manifest.kind != "plugin";
    let externals = needed_externals(scan_externals(project)?, &parsed, held);
    let running: Vec<Rc<RunningExternal>> = start_externals(project, &externals, credentials, tenant).await?.into_iter().map(Rc::new).collect();
    let imported = imported_in(scope, imported_credentials(&parsed), credentials);
    let describing = Describing { credentials, state: StateOf::of(state.as_ref()), tenant };
    let mut schemas = IndexMap::new();
    let mut undescribed = Vec::new();
    for r in running.iter().filter(|r| !r.is_plugin()) {
        let described = match scope {
            Scope::Used => describe_external(r, &describing, &imported, ConnectionSchemas::new()).await?,
            Scope::Held => {
                let (described, failed) = describe_each(r, &describing, &imported).await;
                undescribed.extend(failed);
                described
            }
        };
        schemas.insert(r.external.manifest.name.clone(), described);
    }
    // Scanned again after the externals start: one may have written a movement file.
    let files = read_files()?;
    let catalog = catalog_of(&running, &schemas, credentials, &files);
    Ok(Opened::Ready(Checking { files, catalog, _running: running, secrets, schemas, scope, undescribed, state, tenant: tenant.to_string() }))
}

fn imported_in(scope: Scope, imported: Imported, credentials: &Credentials) -> Imported {
    match scope {
        Scope::Used => imported,
        Scope::Held => imported.holding(credentials),
    }
}

/// What asking a module to describe itself needs besides the module: the credentials it is asked as,
/// and the module state store of the command or session that asks, which lends the module its state
/// to read. A caller that opened no store passes `StateOf::none()` and the module is lent none.
#[derive(Clone, Copy)]
pub struct Describing<'a> {
    pub credentials: &'a Credentials,
    pub state: StateOf<'a>,
    pub tenant: &'a str,
}

impl<'a> Describing<'a> {
    fn origin(&self) -> CallOrigin<'a> {
        CallOrigin::Command(self.state)
    }
}

/// The catalog the files check against, each connection narrowed by the
/// hops `walked` walk as well as by the files' own: what a text the files
/// will become (an upgrade's rewrite) needs to check as it will.
pub async fn catalog_with(checking: &mut Checking, walked: &[MovementFile]) -> Result<Js, String> {
    let sources: Vec<MovementFile> = checking.files.iter().chain(walked).cloned().collect();
    let credentials = checking.secrets.credentials();
    let describing = Describing { credentials, state: StateOf::of(checking.state.as_ref()), tenant: &checking.tenant };
    let imported = imported_in(checking.scope, imported_credentials(&Parsed::each(&sources, &[])), credentials);
    for running in checking._running.iter().filter(|r| !r.is_plugin()) {
        let name = running.external.manifest.name.clone();
        let known = checking.schemas.shift_remove(&name).unwrap_or_else(ConnectionSchemas::new);
        let described = describe_external(running, &describing, &imported, known).await?;
        checking.schemas.insert(name, described);
    }
    Ok(catalog_of(&checking._running, &checking.schemas, credentials, &checking.files))
}

/// Each connection's schema (crate::catalog::connections_of) the files can
/// make, described as that connection, as the hosted product describes each:
/// the credential-free instance when the external works without one, and one
/// describe per credential bound to it that the files import (one bound but
/// never imported is never asked, so a server it names that is down fails no
/// check). `known` is kept: only a connection it lacks is described. Each is
/// narrowed by the WHEREs the files' hops select with (crate::refinements),
/// again whenever those change.
pub async fn describe_external(running: &RunningExternal, describing: &Describing<'_>, imported: &Imported, known: ConnectionSchemas) -> Result<ConnectionSchemas, String> {
    let mut schemas = known;
    for connection in wanted_of(running, describing.credentials, imported) {
        let described = describe_connection(running, describing, imported, &schemas, &connection).await.map_err(|why| connection.failed(running, &why))?;
        if let Some(described) = described {
            schemas.insert(connection.key, described);
        }
    }
    Ok(schemas)
}

/// A connection its module could not describe, and why.
pub struct Undescribed {
    /// What the catalog text names it by: its credential, else its module.
    pub connection: String,
    pub why: String,
}

/// `describe_external`, every connection asked whatever another answered:
/// what `catalog` prints, so one connection that cannot be described hides
/// no other.
async fn describe_each(running: &RunningExternal, describing: &Describing<'_>, imported: &Imported) -> (ConnectionSchemas, Vec<Undescribed>) {
    let mut schemas = ConnectionSchemas::new();
    let mut undescribed = Vec::new();
    for connection in wanted_of(running, describing.credentials, imported) {
        match describe_connection(running, describing, imported, &schemas, &connection).await {
            Ok(Some(described)) => {
                schemas.insert(connection.key, described);
            }
            Ok(None) => {}
            Err(why) => undescribed.push(Undescribed { connection: connection.credential.map_or_else(|| running.external.manifest.name.clone(), |c| c.name.clone()), why }),
        }
    }
    (schemas, undescribed)
}

/// The connections of `running` the files can make (`describe_external`).
fn wanted_of<'c>(running: &RunningExternal, credentials: &'c Credentials, imported: &Imported) -> Vec<Wanted<'c>> {
    let connections = connections_of(running, credentials);
    let mut wanted: Vec<Wanted> = Vec::new();
    if !connections.credential_required {
        wanted.push(Wanted { key: String::new(), credential: None, settings: None });
    }
    for credential in connections.credentials.iter().copied().filter(|c| imported.contains(&c.name)) {
        wanted.push(Wanted { key: credential.name.clone(), credential: Some(credential), settings: None });
    }
    // A connection that pins an entry position (`base: "CRM"`) is described in
    // that position, under a key of its own: its schema is that position's.
    for (construction, position) in positions_of(running, imported) {
        let credential = match &construction.credential {
            Some(name) => match connections.credentials.iter().find(|c| c.name == *name) {
                Some(credential) => Some(*credential),
                None => continue,
            },
            None if connections.credential_required => continue,
            None => None,
        };
        let key = instance_schema_key(construction.credential.as_deref(), Some(&position.key));
        wanted.push(Wanted { key, credential, settings: Some(position.settings) });
    }
    wanted
}

/// One connection described, narrowed by the hops the files walk from it;
/// None when `known` already holds it narrowed so.
async fn describe_connection(running: &RunningExternal, describing: &Describing<'_>, imported: &Imported, known: &ConnectionSchemas, connection: &Wanted<'_>) -> Result<Option<Described>, String> {
    let adapter_type = running.manifest_answer.get("adapterType").and_then(Js::as_str).unwrap_or(&running.external.manifest.name);
    let chains = chains_of(running, imported, &connection.key);
    let walk = ConnectionWalk { running, describing, credential: connection.credential, settings: connection.settings.clone() };
    let (entries, described, position_options) = match known.get(&connection.key) {
        Some(held) if held.chains == chains => return Ok(None),
        Some(held) => (held.entries.clone(), held.described.clone(), held.position_options.clone()),
        None => {
            let (entries, described) = describe_as(running, describing, connection.credential, connection.settings.clone()).await?;
            // What its position args may be set to, read where no position is set yet.
            let position_args = running.position_args();
            let position_options = match connection.settings.is_none() && !position_args.is_empty() {
                true => position_arg_options(&walk, adapter_type, &position_args).await?,
                false => BTreeMap::new(),
            };
            (entries, described, position_options)
        }
    };
    let walker = Walker::new(&walk, adapter_type);
    let refining = Refining { adapter: &running.external.manifest.name, entries: &entries, walker: &walker };
    let schema = refine_instance_schema(described.clone(), &chains.iter().collect::<Vec<_>>(), &refining).await?;
    Ok(Some(Described { entries, described, chains, schema, position_options }))
}

/// One connection `describe_external` serves.
struct Wanted<'c> {
    key: String,
    credential: Option<&'c Credential>,
    /// What a call in its position carries.
    settings: Option<serde_json::Value>,
}

impl Wanted<'_> {
    /// Why a check cannot go on: this connection could not be described.
    fn failed(&self, running: &RunningExternal, why: &str) -> String {
        let external = &running.external.manifest.name;
        match self.credential {
            Some(credential) => format!("couldn't read external \"{external}\"'s schema with credential \"{}\": {why}", credential.name),
            None => format!("couldn't read external \"{external}\"'s schema: {why}"),
        }
    }
}

/// The hop chains the files walk from the connection filed under `key`, in the files' order.
fn chains_of(running: &RunningExternal, imported: &Imported, key: &str) -> Vec<InstanceChain> {
    let of_connection = connection_filter(running, key);
    imported.chains.iter().filter(|c| of_connection(&c.construction)).cloned().collect()
}

/// Whether a construction makes the connection of this module filed under `key`.
fn connection_filter<'a>(running: &'a RunningExternal, key: &'a str) -> impl Fn(&Construction) -> bool + 'a {
    let manifest = &running.external.manifest;
    let construction_args = position_construction_args(running);
    move |construction: &Construction| {
        let args: Args = JsMap(construction.args.iter().cloned().collect());
        (manifest.name == construction.adapter || manifest.module_name() == Some(construction.adapter.as_str()))
            && instance_schema_key(construction.credential.as_deref(), Some(&position_key(&construction_args, Some(&args)))) == key
    }
}

/// A walk of one connection: its module's `edgesFrom`, asked as that
/// connection, in its position.
pub(crate) struct ConnectionWalk<'a> {
    pub(crate) running: &'a RunningExternal,
    pub(crate) describing: &'a Describing<'a>,
    pub(crate) credential: Option<&'a Credential>,
    pub(crate) settings: Option<serde_json::Value>,
}

impl Walk for ConnectionWalk<'_> {
    async fn edges_from(&self, position: &Js, cursor: Option<&Js>) -> Result<Js, String> {
        if !self.running.methods.iter().any(|m| m == "edgesFrom") {
            return Ok(Js::Null);
        }
        let mut params = json!({ "position": crate::wire::json_of_js(position) });
        if let Some(cursor) = cursor {
            params["cursor"] = crate::wire::json_of_js(cursor);
        }
        let call = ModuleCall { credentials: self.describing.credentials, credential: self.credential, tenant: self.describing.tenant, method: "edgesFrom", params, settings: self.settings.clone(), origin: self.describing.origin() };
        Ok(rpc_reaching(self.running, call).await?)
    }
}

/// The position a construction pins: the key its schema is stored under (the
/// checker's own `position_key`) and the `settings` a call in it carries.
struct Position {
    key: String,
    settings: serde_json::Value,
}

/// The module's position args, as the catalog's construction args.
fn position_construction_args(running: &RunningExternal) -> Vec<ConstructionArg> {
    running
        .position_args()
        .into_iter()
        .map(|d| ConstructionArg { name: d.name, kind: ArgKind::Position, required: false, options_from_type: Some(d.options_from), label: d.label })
        .collect()
}

/// The key a connection's schema is filed under (`instanceSchemaKey`): its
/// credential, and the position its construction `args` pin, if any.
pub(crate) fn connection_schema_key(running: &RunningExternal, credential: Option<&str>, args: &[(String, String)]) -> String {
    let args: Args = JsMap(args.iter().cloned().collect());
    instance_schema_key(credential, Some(&position_key(&position_construction_args(running), Some(&args))))
}

/// The constructions of this module that pin a position, each with its position.
fn positions_of<'a>(running: &RunningExternal, imported: &'a Imported) -> Vec<(&'a Construction, Position)> {
    let construction_args = position_construction_args(running);
    if construction_args.is_empty() {
        return Vec::new();
    }
    let manifest = &running.external.manifest;
    let mut positions = Vec::new();
    for construction in imported.constructions.iter().filter(|c| manifest.name == c.adapter || manifest.module_name() == Some(c.adapter.as_str())) {
        let args: Args = JsMap(construction.args.iter().cloned().collect());
        let key = position_key(&construction_args, Some(&args));
        let Some(settings) = running.position_settings(&construction.args).filter(|_| !key.is_empty()) else { continue };
        positions.push((construction, Position { key, settings }));
    }
    positions
}

/// `describeExternal`: its entry points and one `describe` per entry point,
/// asked as one connection, projected as the hosted product projects them.
pub(crate) async fn describe_as(running: &RunningExternal, describing: &Describing<'_>, credential: Option<&Credential>, settings: Option<serde_json::Value>) -> Result<(Vec<Js>, Js), String> {
    let name = &running.external.manifest.name;
    let rpc = |method: &'static str, params: serde_json::Value| {
        let call = ModuleCall { credentials: describing.credentials, credential, tenant: describing.tenant, method, params, settings: settings.clone(), origin: describing.origin() };
        async move { Ok::<_, String>(rpc_reaching(running, call).await?) }
    };
    if let Some(refusal) = retired_entry_key(name, &running.manifest_answer, &RETIRED_MANIFEST_KEYS) {
        return Err(format!("Remote adapter \"{name}\": {refusal}"));
    }
    let entries = rpc("listEntryPoints", json!({})).await?;
    let entry_list = entries
        .as_array()
        .filter(|list| list.iter().all(is_entry_point))
        .ok_or_else(|| shape_error("listEntryPoints", name, &entries, "expected an array of { typeId, displayName, writable, readable }"))?
        .to_vec();
    for entry in &entry_list {
        let type_id = entry.get("typeId").and_then(Js::as_str).unwrap_or_default();
        if let Some(refusal) = retired_entry_key(type_id, entry, &RETIRED_ENTRY_KEYS) {
            return Err(format!("Remote adapter \"{name}\": {refusal}"));
        }
    }
    if let Some(refusal) = one_type_per_id(&entry_list) {
        return Err(format!("Remote adapter \"{name}\" {refusal}"));
    }
    let mut descriptors = IndexMap::new();
    for entry in &entry_list {
        let type_id = entry.get("typeId").and_then(Js::as_str).unwrap_or_default().to_string();
        let descriptor = rpc("describe", json!({ "typeId": type_id })).await?;
        match &descriptor {
            Js::Null => {}
            d if is_type_descriptor(d) => {
                descriptors.insert(type_id, descriptor);
            }
            _ => return Err(shape_error("describe", name, &descriptor, "expected null or { typeId, displayName, fields, references }")),
        }
    }
    for (type_id, descriptor) in &descriptors {
        if let Some(refusal) = descriptor.get("fields").and_then(Js::as_array).into_iter().flatten().find_map(|field| unreadable_owned_field(field).or_else(|| unreadable_record_field(field))) {
            return Err(format!("Remote adapter \"{name}\" describes '{type_id}': {refusal}"));
        }
        if let Some(refusal) = refusal_refused(type_id, descriptor) {
            return Err(format!("Remote adapter \"{name}\" describes '{type_id}': {refusal}"));
        }
        let mut references = descriptor.get("references").and_then(Js::as_array).into_iter().flatten();
        if let Some(refusal) = references.find_map(|r| {
            retired_reference_key(r)
                .or_else(|| never_empty_beside_many(r))
                .or_else(|| retired_entry_key(&reference_name(r), r, &RETIRED_ENTRY_KEYS))
                .or_else(|| undeclared_arrival_field(r, &descriptors))
                .or_else(|| unreadable_literals_from(r, &descriptors))
                .or_else(|| unreadable_answer_shape_from(r, descriptor, &descriptors))
                .or_else(|| unreadable_listening(Declarant::Reference { reference: r, owner: type_id }, &entry_list, &descriptors))
        }) {
            return Err(format!("Remote adapter \"{name}\" describes '{type_id}': {refusal}"));
        }
    }
    for entry in &entry_list {
        if let Some(refusal) = unreadable_listening(Declarant::Entry(entry), &entry_list, &descriptors) {
            let type_id = entry.get("typeId").and_then(Js::as_str).unwrap_or_default();
            return Err(format!("Remote adapter \"{name}\" lists '{type_id}': {refusal}"));
        }
    }
    if let Some(refusal) = ambiguous_arrivals(&entry_list, &descriptors) {
        return Err(format!("Remote adapter \"{name}\" declares {refusal}"));
    }
    if let Some(become_) = running.listen.get("listenSettingsBecome") {
        let become_ = crate::externals::settings_become(become_).map_err(|e| format!("Remote adapter \"{name}\" declares {e}"))?;
        if let Some(refusal) = unreadable_settings_become(&become_, &entry_list, &descriptors) {
            return Err(format!("Remote adapter \"{name}\" declares {refusal}"));
        }
    }
    let schema = describe_external_schema(name, &Introspected { entries: &entry_list, reached: &[], descriptors: &descriptors });
    Ok((entry_list, schema))
}

/// `WireSchemaEntryPoint`'s envelope (the rest passes through).
fn is_entry_point(entry: &Js) -> bool {
    let string = |k: &str| entry.get(k).and_then(Js::as_str).is_some();
    let boolean = |k: &str| matches!(entry.get(k), Some(Js::Bool(_)));
    string("typeId") && string("displayName") && boolean("writable") && boolean("readable")
}

/// `WireSchemaTypeDescriptor`'s envelope (the rest passes through).
fn is_type_descriptor(descriptor: &Js) -> bool {
    let string = |v: Option<&Js>| v.and_then(Js::as_str).is_some();
    let all_have_field_id = |k: &str| descriptor.get(k).and_then(Js::as_array).is_some_and(|items| items.iter().all(|i| string(i.get("fieldId"))));
    string(descriptor.get("typeId"))
        && string(descriptor.get("displayName"))
        && all_have_field_id("fields")
        && all_have_field_id("references")
        && descriptor.get("deletable").is_none_or(|d| matches!(d, Js::Bool(_)))
}

/// A diagnostic of the file at `path`, as `check` prints it.
/// Its hint, when it has one, is the line under it.
pub fn diagnostic_line(path: &std::path::Path, d: &FileDiagnostic) -> String {
    let line = format!("{}:{}:{} {} {} {}", path.display(), d.line, d.column, d.severity, d.code, d.message);
    match &d.hint {
        Some(hint) => format!("{line}\n{hint}"),
        None => line,
    }
}

/// A missing credential, as `check` words it.
pub fn missing_line(m: &MissingCredential) -> String {
    format!("{}:{}:{} error MISSING_CREDENTIAL {}", m.file.display(), m.line, m.column, m.message)
}

/// The settings of each built in part the project fills, read as a run reads them: an entry a run
/// refuses is an error of the check. An entry that is absent is not, as it is not a run's until a
/// part needs a setting.
fn parts_refused(project: &Project, files: &[MovementFile]) -> Result<Vec<crate::installed::Refusal>, String> {
    let env: Vec<(String, String)> = std::env::vars().collect();
    let secrets = Secrets::open(project, &env)?;
    let built_in = project.core.filled().into_iter().filter(|part| part.is_built_in());
    let mut refused: Vec<crate::installed::Refusal> = built_in.filter_map(|part| crate::core::retired_entry(secrets.credentials(), part)).collect();
    for part in project.core.filled() {
        // The models role is asked only by a program that asks a model: its rule is below.
        if part.slot == crate::core::Slot::Models {
            continue;
        }
        if let crate::core::Fills::Installed(role) = &part.fills {
            refused.extend(installed_part_refused(project, part, role, secrets.credentials()));
        }
    }
    let parsed = Parsed::each(files, &[]);
    let externals = needed_externals(scan_externals(project)?, &parsed, |_| false);
    refused.extend(crate::models_role::refused(crate::models_role::Asking { project, files: &parsed, credentials: secrets.credentials(), externals: &externals }));
    Ok(refused)
}

/// The secrets entries of each installed module that fills a role, when there are several: a run reads
/// one of them (crate::secrets::install_of), and each of the others is a warning that names the one used.
fn entries_unread(project: &Project) -> Result<Vec<crate::installed::Refusal>, String> {
    let env: Vec<(String, String)> = std::env::vars().collect();
    let secrets = Secrets::open(project, &env)?;
    Ok(project.core.filled().into_iter().filter(|part| matches!(part.fills, crate::core::Fills::Installed(_))).flat_map(|part| unread_entries(secrets.credentials(), &part.written())).collect())
}

fn unread_entries(credentials: &Credentials, written: &str) -> Vec<crate::installed::Refusal> {
    let Some(read) = crate::secrets::install_of(credentials, written) else { return Vec::new() };
    let entries = credentials.iter().filter(|entry| {
        entry.external == written
            && match &entry.binding {
                crate::secrets::Binding::Install | crate::secrets::Binding::Legacy => true,
                crate::secrets::Binding::Credential(_) => false,
            }
    });
    entries
        .filter(|entry| entry.name != read.name)
        .map(|entry| crate::installed::Refusal {
            code: "SECRETS_ENTRY_UNREAD",
            message: format!("the secrets entries \"{}\" and \"{}\" both name {written}: listen-fire reads \"{}\" and not \"{}\"; remove the one you do not mean", read.name, entry.name, read.name, entry.name),
        })
        .collect()
}

/// An installed module that fills a role, checked as a run would set it up, but lent no connection and
/// asked nothing but its manifest: it loads, its manifest answer names its role and its name, every
/// setting it needs is in its entry, and every address it would be lent, and the roots it would check
/// TLS against, can be read. The start of a run refuses a models module by the same rule
/// (crate::models_role::refused).
pub(crate) fn installed_part_refused(project: &Project, part: &crate::core::CoreModule, role: &crate::core::InstalledRole, credentials: &Credentials) -> Option<crate::installed::Refusal> {
    let not_ready = |message: String| crate::installed::Refusal { code: "ROLE_MODULE_NOT_READY", message };
    let settings = match crate::core::settings_of(credentials, part) {
        Ok(settings) => settings,
        Err(why) => return Some(not_ready(why)),
    };
    let installing = crate::core::Installing { settings: &settings, entry: crate::core::InstallEntry::of(credentials, part), lends: crate::core::Lends::Nothing };
    let declared = crate::core::reach_installed(role, installing).and_then(|client| client.declared_settings());
    let declared = match declared {
        Ok(declared) => declared,
        Err(why) => return Some(not_ready(why)),
    };
    if let Some(missing) = declared.iter().find(|setting| !setting.optional && !settings.contains_key(setting.name.as_ref())) {
        let written = part.written();
        let label = if missing.label.is_empty() { String::new() } else { format!(" ({})", missing.label) };
        return Some(not_ready(format!(
            "the {} role's module {written} has no value for its setting {}{label}: run listen-fire connect {written} (or set LF_SECRET__<ENTRY>__{} on an entry whose module is {written})",
            part.slot.name(),
            missing.name,
            missing.name.to_uppercase()
        )));
    }
    #[cfg(feature = "wasm")]
    if let Err(refusal) = crate::lent_connections::connecting(crate::lent_connections::Lending { written: &part.written(), declared: &declared, settings: &settings, project_root: &project.root }) {
        return Some(refusal);
    }
    #[cfg(not(feature = "wasm"))]
    let _ = project;
    None
}

/// A problem with the installed modules, as `check` words it.
fn installed_line(f: &Finding) -> String {
    let warning = match f.severity {
        InstalledSeverity::Error => "",
        InstalledSeverity::Warning => "warning: ",
    };
    format!("{}: {warning}{} ({})", LOCK_FILE, f.refusal.message, f.refusal.code)
}

/// What `check` was asked besides the diagnostics.
#[derive(Clone, Copy)]
pub struct CheckAsked {
    pub json: bool,
    /// `--functions`: also each function of a file with no error, with what it may do.
    pub functions: bool,
}

/// One line per function: `path: name(a: t, …) -> returns  exported  suspends: no  writes: -  …  complete: yes`.
pub fn functions_lines(path: &std::path::Path, list: &[movement_checker::functions::FunctionFacts]) -> Vec<String> {
    let joined = |items: &[String]| if items.is_empty() { "-".to_string() } else { items.join(", ") };
    let yes_no = |on: bool| if on { "yes" } else { "no" };
    list.iter()
        .map(|f| {
            let parameters = f.parameters.iter().map(|p| {
                let name = if p.optional { format!("{}?", p.name) } else { p.name.clone() };
                match &p.type_ {
                    Some(type_) => format!("{name}: {type_}"),
                    None => name,
                }
            });
            let returns = f.returns.as_ref().map(|r| format!(" -> {r}")).unwrap_or_default();
            let exported = if f.exported { "  exported" } else { "" };
            let e = &f.effects;
            format!(
                "{}: {}({}){returns}{exported}  suspends: {}  writes: {}  links: {}  reads: {}  ai: {}  now: {}  fires: {}  complete: {}",
                path.display(),
                f.name,
                parameters.collect::<Vec<_>>().join(", "),
                yes_no(e.suspends),
                joined(&e.writes),
                joined(&e.links),
                joined(&e.reads),
                yes_no(e.ai),
                yes_no(e.now),
                joined(&e.fires),
                yes_no(e.complete),
            )
        })
        .collect()
}

/// The functions of a file the check found no error in, source order; no list (`None`) for a file with an error, which is not the empty list of a file with no function.
fn functions_of_file(file: &MovementFile, catalog: &CatalogSnapshot, diagnostics: &[FileDiagnostic]) -> Result<Option<Vec<movement_checker::functions::FunctionFacts>>, String> {
    if diagnostics.iter().any(|d| d.severity == "error") {
        return Ok(None);
    }
    let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &NativeZones };
    movement_checker::functions_of(&file.source, catalog, options)
        .map(|(_, list)| Some(list))
        .map_err(|refusal| format!("the Rust checker refused {}: {}", file.path.display(), refusal.message))
}

/// The line `check --functions` prints for a file with an error, in place of its functions.
pub fn unlisted_line(path: &std::path::Path) -> String {
    format!("{}: functions not listed: the file has errors", path.display())
}

/// The command: prints each diagnostic and the count, as `listen-fire check` does.
/// Then the waiting runs whose `fire` would fail against these files, as
/// warnings (never an error: the exit code is the files'). `store` is the
/// project's store as the other commands name it; it is read, never created.
pub async fn run(project: &Project, asked: CheckAsked, store: StoreOf, out: &mut impl Write) -> Result<i32, String> {
    let CheckAsked { json, functions } = asked;
    // Read before anything scans the project's modules, which stops on a lock it cannot read.
    let installed = check_installed(&project.root);
    let installed_errors = installed.iter().filter(|f| f.severity == InstalledSeverity::Error).count();
    if json {
        if installed_errors > 0 {
            return crate::lfjson::emit(out, &crate::lfjson::check_doc(&[], None, Found { project_root: &project.root, missing: &[], installed: &installed, parts: &[], unread: &[], waiting: &[] }), 1);
        }
    } else {
        for f in &installed {
            writeln!(out, "{}", installed_line(f)).map_err(|e| e.to_string())?;
        }
        if installed_errors > 0 {
            writeln!(out, "{installed_errors} error(s) in {}/", MODULES_DIR).map_err(|e| e.to_string())?;
            return Ok(1);
        }
    }
    // Scanned once: a movements module is asked for its list once per check, and the refusals read what the check reads.
    let files = scan_movements(project)?;
    let parts = parts_refused(project, &files)?;
    let unread = entries_unread(project)?;
    if !json {
        for refusal in &parts {
            writeln!(out, "{refusal}").map_err(|e| e.to_string())?;
        }
        for warning in &unread {
            writeln!(out, "warning: {warning}").map_err(|e| e.to_string())?;
        }
    }
    // The modules a check asks (`describe`, `listEntryPoints`) may read their state, never write it.
    let checking = match open_reading(project, Opening { scope: Scope::Used, reading: Reading::Scanned(files), state: state_to_read(&store), tenant: &crate::backend::tenant_told(&store) }).await? {
        Opened::MissingCredentials(missing) => {
            if json {
                return crate::lfjson::emit(out, &crate::lfjson::check_doc(&[], None, Found { project_root: &project.root, missing: &missing, installed: &installed, parts: &parts, unread: &unread, waiting: &[] }), 1);
            }
            for m in &missing {
                writeln!(out, "{}", missing_line(m)).map_err(|e| e.to_string())?;
            }
            writeln!(out, "{} error(s)", missing.len() + parts.len()).map_err(|e| e.to_string())?;
            return Ok(1);
        }
        Opened::Ready(checking) => checking,
    };
    let catalog = CatalogSnapshot::load(&read_json_text(&checking.catalog.to_json())).map_err(|e| format!("the catalog does not load: {e}"))?;
    let mut errors = parts.len();
    let mut checked = Vec::new();
    let mut listed = Vec::new();
    for file in &checking.files {
        let diagnostics = check_file(file, &catalog)?;
        errors += diagnostics.iter().filter(|d| d.severity == "error").count();
        if !json {
            for d in &diagnostics {
                writeln!(out, "{}", diagnostic_line(&file.path, d)).map_err(|e| e.to_string())?;
            }
        }
        if functions {
            let list = functions_of_file(file, &catalog, &diagnostics)?;
            if !json {
                let lines = match &list {
                    Some(list) => functions_lines(&file.path, list),
                    None => vec![unlisted_line(&file.path)],
                };
                for line in lines {
                    writeln!(out, "{line}").map_err(|e| e.to_string())?;
                }
            }
            listed.push((file.path.clone(), list));
        }
        checked.push((file.path.clone(), diagnostics));
    }
    let report = crate::waiting_report::report(project, &store, &checking.files, &checking.catalog);
    // The store's spec failed on a part's refusal this check already counted as an error, so the note would print it twice.
    if let Some(why) = report.stopped.as_ref().filter(|why| !parts.iter().any(|part| why.contains(&part.message))) {
        eprintln!("waiting runs were not compared: {why}");
    }
    let waiting = report.warnings;
    let code = if errors > 0 { 1 } else { 0 };
    if json {
        return crate::lfjson::emit(out, &crate::lfjson::check_doc(&checked, functions.then_some(listed.as_slice()), Found { project_root: &project.root, missing: &[], installed: &installed, parts: &parts, unread: &unread, waiting: &waiting }), code);
    }
    for w in &waiting {
        writeln!(out, "{}", diagnostic_line(&w.path, &w.diagnostic)).map_err(|e| e.to_string())?;
    }
    writeln!(out, "{} file(s), {errors} error(s)", checking.files.len()).map_err(|e| e.to_string())?;
    Ok(code)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::secrets::{Binding, Origin};

    fn entry(name: &str, external: &str, binding: Binding) -> Credential {
        Credential { name: name.into(), external: external.into(), binding, fields: BTreeMap::new(), origin: Origin::default() }
    }

    #[test]
    fn several_entries_naming_one_role_module_warn_naming_the_one_read_and_each_one_not() {
        let credentials = vec![
            entry("models_anthropic", "models=@lf/anthropic", Binding::Install),
            entry("spare", "models=@lf/anthropic", Binding::Install),
            entry("acme", "models=@lf/anthropic", Binding::Credential("acme".into())),
            entry("models_openai", "models=@lf/openai", Binding::Install),
        ];
        assert_eq!(
            unread_entries(&credentials, "models=@lf/anthropic"),
            [crate::installed::Refusal {
                code: "SECRETS_ENTRY_UNREAD",
                message: r#"the secrets entries "models_anthropic" and "spare" both name models=@lf/anthropic: listen-fire reads "models_anthropic" and not "spare"; remove the one you do not mean"#.into()
            }]
        );
        assert!(unread_entries(&credentials, "models=@lf/openai").is_empty());
        assert!(unread_entries(&credentials, "judge=@lf/model").is_empty());
    }

    /// A parameter a caller may leave out is printed `name?`, as a plugin's
    /// signature prints one.
    #[test]
    fn a_parameter_a_caller_may_leave_out_is_printed_with_its_question_mark() {
        let catalog = CatalogSnapshot::load(r#"{"adapters":{},"credentials":{},"plugins":{}}"#).unwrap();
        let options = CheckOptions { upgrading_from: None, limiting_function: None, zones: &NativeZones };
        let (_, list) = movement_checker::functions_of("export function f(a: <text>, o?: <number>): <text> {\n  return a\n}\n", &catalog, options).unwrap();
        let lines = functions_lines(std::path::Path::new("f.mvt"), &list);
        assert!(lines[0].starts_with("f.mvt: f(a: text, o?: number) -> text  exported"), "{}", lines[0]);
    }
}
