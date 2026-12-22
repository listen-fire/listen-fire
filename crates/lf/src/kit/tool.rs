//! The kit drives its own binary in a throwaway project, as an author would by hand.

use std::path::PathBuf;
use std::process::Stdio;
use std::time::{Duration, Instant};

use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, Command};

use super::compare::{NoRun, RunResult};
use super::facts::{CredentialFacts, Facts};
use super::Stop;
use crate::http_out::{send, Outgoing};
use crate::json::Js;
use crate::segment::WriteRefused;

/// The credential every kit program connects with.
pub const CREDENTIAL: &str = "kit_test";

const SET_UP_LIMIT: Duration = Duration::from_secs(120);
const RUN_LIMIT: Duration = Duration::from_secs(300);

pub struct Tool {
    exe: PathBuf,
    dir: PathBuf,
    /// `--live`: what a command printed may hold a header or body of the person's real account, so no error text repeats it.
    withholding: bool,
    /// `KIT_MODULE_ENV` for every command: where the module under test is.
    module_under_test: String,
    /// `KIT_RUN_ENV` for every command, and the marker `init` writes in the project: a value only this run knows.
    run: String,
    /// The settings the module's manifest marks secret: a command line an error shows never holds their values.
    secret_settings: Vec<String>,
}

/// The program a tool runs, and the project folder it runs it in, which the tool then owns.
pub struct Place {
    pub exe: PathBuf,
    pub dir: PathBuf,
}

/// The module every command a tool runs finds in its folder. The folder is whole: the commands work in a project of their own.
pub struct UnderTest<'a> {
    pub module: &'a str,
    pub folder: &'a std::path::Path,
}

pub struct Ran {
    pub code: i32,
    pub out: String,
    pub err: String,
}

impl Ran {
    fn said(&self) -> String {
        [self.out.trim(), self.err.trim()].iter().filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join("\n")
    }
}

/// What stands in the place of a value a shown line must not hold.
pub(super) const HIDDEN: &str = "<hidden>";

const WITHHELD: &str = "(not shown: with --live it could hold what the real account answered)";

/// How a command line is shown: in live mode no setting's value; otherwise none of the settings the module marks secret.
pub(super) struct Hiding<'a> {
    pub live: bool,
    pub secret: &'a [String],
}

/// A command line as an error shows it: the client secret is not shown, and in live mode neither is the value of a setting or the
/// connect argument, which describe the person's account. Outside live mode a setting the module marks secret is not shown, and a
/// setting's value that is a URL is shown without its password.
fn shown<S: AsRef<str>>(args: &[S], hiding: &Hiding<'_>) -> String {
    #[derive(Clone, Copy)]
    enum Next {
        Hidden,
        Setting,
    }
    let live = hiding.live;
    let setting_shown = |value: &str| match value.split_once('=') {
        None if live => "<hidden>".to_string(),
        None => value.to_string(),
        Some((name, _)) if live || hiding.secret.iter().any(|secret| secret == name) => format!("{name}=<hidden>"),
        Some((name, value)) => format!("{name}={}", without_password(value)),
    };
    let mut next: Option<Next> = None;
    let words: Vec<String> = args
        .iter()
        .map(|arg| {
            let arg = arg.as_ref();
            match next.take() {
                Some(Next::Hidden) => return "<hidden>".to_string(),
                Some(Next::Setting) => return setting_shown(arg),
                None => {}
            }
            match arg {
                "--client-secret" => next = Some(Next::Hidden),
                "--connect-with" if live => next = Some(Next::Hidden),
                "--setting" => next = Some(Next::Setting),
                _ if arg.starts_with("--client-secret=") => return "--client-secret=<hidden>".to_string(),
                _ if live && arg.starts_with("--connect-with=") => return "--connect-with=<hidden>".to_string(),
                _ if arg.starts_with("--setting=") => return format!("--setting={}", setting_shown(&arg["--setting=".len()..])),
                _ => {}
            }
            arg.to_string()
        })
        .collect();
    words.join(" ")
}

/// A URL with a password in its user part or in a `password` parameter of its query, each replaced; any other value as it is.
fn without_password(value: &str) -> String {
    let Some(parsed) = url::Url::parse(value).ok() else { return value.to_string() };
    let user_hidden = match value.find("://").map(|at| at + 3).filter(|_| parsed.password().is_some()) {
        Some(after_scheme) => {
            let authority_end = value[after_scheme..].find(['/', '?', '#']).map_or(value.len(), |at| after_scheme + at);
            let at = value[after_scheme..authority_end].rfind('@').map(|at| after_scheme + at);
            let colon = at.and_then(|at| value[after_scheme..at].find(':').map(|colon| after_scheme + colon));
            match (at, colon) {
                (Some(at), Some(colon)) => format!("{}{HIDDEN}{}", &value[..=colon], &value[at..]),
                _ => value.to_string(),
            }
        }
        None => value.to_string(),
    };
    let Some(query_at) = user_hidden.find('?') else { return user_hidden };
    let query_end = user_hidden[query_at..].find('#').map_or(user_hidden.len(), |at| query_at + at);
    let query: Vec<String> = user_hidden[query_at + 1..query_end]
        .split('&')
        .map(|pair| match pair.split_once('=') {
            Some((key, _)) if super::description::percent_decoded(key) == "password" => format!("{key}={HIDDEN}"),
            _ => pair.to_string(),
        })
        .collect();
    format!("{}{}{}", &user_hidden[..=query_at], query.join("&"), &user_hidden[query_end..])
}

/// The project will hold the person's credential in live mode: it is readable by its owner only from the moment it exists, and never a folder someone made beforehand.
fn private_folder(dir: &std::path::Path) -> Result<(), String> {
    let mut builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(dir).map_err(|e| format!("cannot make {}: {e}", dir.display()))
}

impl Drop for Tool {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Killed when dropped: a module host it started notices its input close and exits too.
fn spawned(command: &mut Command) -> Result<Child, Stop> {
    command.kill_on_drop(true).spawn().map_err(|e| Stop::Kit(format!("cannot start listen-fire: {e}")))
}

fn piped<T>(pipe: Option<T>, what: &str) -> Result<T, Stop> {
    pipe.ok_or_else(|| Stop::Kit(format!("listen-fire has no {what}")))
}

impl Tool {
    /// This same binary, in a new empty folder that is removed when the tool is dropped.
    pub fn in_temp_project(facts: &Facts) -> Result<Tool, Stop> {
        Tool::in_temp_project_for(UnderTest { module: &facts.module, folder: &facts.folder })
    }

    /// `in_temp_project`, for a module whose facts are not read: `modules show <module folder>` asks only what it states.
    pub fn in_temp_project_for(under: UnderTest<'_>) -> Result<Tool, Stop> {
        let exe = std::env::current_exe().map_err(|e| Stop::Kit(format!("cannot find this listen-fire: {e}")))?;
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or_default();
        let dir = std::env::temp_dir().join(format!("lf-kit-{}-{stamp}", std::process::id()));
        private_folder(&dir).map_err(Stop::Kit)?;
        Ok(Tool::placed(Place { exe, dir }, under))
    }

    pub(super) fn at(place: Place, facts: &Facts) -> Tool {
        Tool::placed(place, UnderTest { module: &facts.module, folder: &facts.folder })
    }

    /// Every command it runs finds the module in its folder by the module's own name, wherever the folder is.
    fn placed(place: Place, under: UnderTest<'_>) -> Tool {
        Tool { exe: place.exe, dir: place.dir, withholding: false, module_under_test: format!("{}={}", under.module, under.folder.display()), run: uuid::Uuid::new_v4().to_string(), secret_settings: Vec::new() }
    }

    /// Only a command in this project finds the module there, so the values mean nothing to a person's own commands.
    fn told_where_the_module_is(&self, command: &mut Command) {
        command.env(crate::externals::KIT_MODULE_ENV, &self.module_under_test).env(crate::externals::KIT_PROJECT_ENV, &self.dir).env(crate::externals::KIT_RUN_ENV, &self.run);
    }

    /// For `--live`: no error text repeats what a command printed.
    pub fn withholding_output(mut self) -> Tool {
        self.withholding = true;
        self
    }

    /// What a command printed, for an error text; withheld in live mode.
    fn said(&self, ran: &Ran) -> String {
        self.detail(&ran.said())
    }

    /// The settings the module's manifest marks secret, which no command line an error shows holds the value of.
    pub(super) fn hiding_settings(&mut self, secret: Vec<String>) {
        self.secret_settings = secret;
    }

    fn hiding(&self) -> Hiding<'_> {
        Hiding { live: self.withholding, secret: &self.secret_settings }
    }

    pub fn detail(&self, text: &str) -> String {
        if self.withholding { WITHHELD.to_string() } else { text.to_string() }
    }

    pub fn dir(&self) -> &std::path::Path {
        &self.dir
    }

    /// Its own secrets file, never the person's `~/.config/lf/secrets.yaml`: a credential added here goes when the folder goes.
    fn secrets_file(&self) -> PathBuf {
        self.dir.join(".lf").join("secrets.yaml")
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(&self.exe);
        command.args(args).current_dir(&self.dir).env("LF_SECRETS_FILE", self.secrets_file()).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        // Taken off otherwise, so a switch left in the person's own environment cannot label a live run.
        if labels_calls(args, self.withholding) {
            command.env(crate::protocol::KIT_CALL_LABELS_ENV, "1");
        } else {
            command.env_remove(crate::protocol::KIT_CALL_LABELS_ENV);
        }
        self.told_where_the_module_is(&mut command);
        command
    }

    /// `init`, and the secrets file every later command is pointed at.
    pub(crate) async fn init(&self) -> Result<(), Stop> {
        // Before the first command, so every command of the run finds it.
        std::fs::create_dir_all(self.dir.join(".lf")).map_err(|e| Stop::Kit(format!("cannot make {}: {e}", self.dir.join(".lf").display())))?;
        let marker = self.dir.join(crate::externals::KIT_RUN_MARKER);
        std::fs::write(&marker, &self.run).map_err(|e| Stop::Kit(format!("cannot write {}: {e}", marker.display())))?;
        self.must(&["init"], &[]).await?;
        let _ = std::fs::remove_file(self.dir.join("movements/hello.mvt"));
        let secrets = self.secrets_file();
        crate::secret_stores::write_staged(&secrets, "secrets", "# The module test kit's own; removed with its project.\n").map_err(Stop::Kit)
    }

    /// `listen-fire <args>` with `answers` on stdin, one per line; killed past `limit`.
    /// A command that runs past `limit` is the module's or its fake's doing; one that cannot be started is the kit's own trouble.
    pub async fn run(&self, args: &[&str], answers: &[String], limit: Duration) -> Result<Ran, Stop> {
        let mut child = spawned(&mut self.command(args))?;
        let mut stdin = piped(child.stdin.take(), "input")?;
        let typed: String = answers.iter().map(|a| format!("{a}\n")).collect();
        let mut stdout = piped(child.stdout.take(), "output")?;
        let mut stderr = piped(child.stderr.take(), "error output")?;
        let finished = async {
            // A command that asks nothing may exit before reading its input.
            let _ = stdin.write_all(typed.as_bytes()).await;
            drop(stdin);
            let (mut out, mut err) = (Vec::new(), Vec::new());
            let (read_out, read_err) = tokio::join!(stdout.read_to_end(&mut out), stderr.read_to_end(&mut err));
            read_out.and(read_err).map_err(|e| e.to_string())?;
            let status = child.wait().await.map_err(|e| e.to_string())?;
            Ok::<_, String>(Ran { code: status.code().unwrap_or(-1), out: String::from_utf8_lossy(&out).into_owned(), err: String::from_utf8_lossy(&err).into_owned() })
        };
        let ran = tokio::time::timeout(limit, finished).await.map_err(|_| format!("listen-fire {} did not finish within {} s", shown(args, &self.hiding()), limit.as_secs()))?;
        ran.map_err(Stop::Kit)
    }

    /// `listen-fire <args>` on the person's own terminal: it asks its questions and gets their answers, and the kit captures nothing it prints.
    async fn attached(&self, args: &[&str]) -> Result<(), Stop> {
        let mut command = Command::new(&self.exe);
        // Its prompts go to the terminal by way of stderr: the kit's stdout carries only the kit's own result, which `--json` makes a document.
        command.args(args).current_dir(&self.dir).env("LF_SECRETS_FILE", self.secrets_file()).env_remove(crate::protocol::KIT_CALL_LABELS_ENV).stdin(Stdio::inherit()).stdout(Stdio::from(std::io::stderr())).stderr(Stdio::inherit());
        self.told_where_the_module_is(&mut command);
        let status = spawned(&mut command)?.wait().await.map_err(|e| Stop::Kit(e.to_string()))?;
        if status.success() { Ok(()) } else { Err(format!("listen-fire {} failed (status {}); what it printed is above", shown(args, &self.hiding()), status.code().unwrap_or(-1)).into()) }
    }

    /// `run` that must exit 0.
    pub(super) async fn must(&self, args: &[&str], answers: &[String]) -> Result<Ran, Stop> {
        let ran = self.run(args, answers, SET_UP_LIMIT).await?;
        if ran.code != 0 {
            return Err(format!("listen-fire {} failed (status {}):\n{}", shown(args, &self.hiding()), ran.code, self.said(&ran)).into());
        }
        Ok(ran)
    }
}

/// How long the bridge for a role may take to start: it compiles the module's file first.
const BRIDGE_STARTS_WITHIN: Duration = Duration::from_secs(180);

/// The tool's own bridge for a role (`listen-fire --contract-<role>-slot`), in the kit's project: it serves the module that fills
/// the role there as a run reaches it (the same loading, counting and lending), each of the role's methods a protocol 2 call.
pub struct Bridge {
    url: String,
    token: String,
    /// Its error output, where the host writes the operator's lines (a files module's own refusal among them).
    said: Said,
    /// Held open: the bridge ends when it closes (`LF_EXIT_WITH_PARENT`), and when it is dropped.
    _stdin: tokio::process::ChildStdin,
    _child: Child,
}

/// What a call through the bridge came back with.
#[derive(Debug, Clone, PartialEq)]
pub enum Answered {
    Result(Js),
    Refused { code: String, message: String },
    /// Not an answer the protocol allows, said as the bridge sent it.
    Unreadable(String),
    /// The host failed the call after the module answered: it withheld a request and could not write it to the kit's file.
    Unrecorded(String),
}

impl Tool {
    /// The bridge for `role`, once it says where it listens. One that ends first, or never says, is the module's failure, in what it printed.
    pub async fn bridge(&self, role: &str) -> Result<Bridge, Stop> {
        let flag = format!("--contract-{role}-slot");
        let dir = self.dir.display().to_string();
        let token = uuid::Uuid::new_v4().simple().to_string();
        let mut command = self.command(&[flag.as_str(), "--dir", dir.as_str(), "--listen", "0"]);
        command.env("MODULE_TOKEN", &token).env("LF_EXIT_WITH_PARENT", "1");
        let mut child = spawned(&mut command)?;
        let stdin = piped(child.stdin.take(), "input")?;
        let mut lines = BufReader::new(piped(child.stdout.take(), "output")?).lines();
        let mut stderr = piped(child.stderr.take(), "error output")?;
        let said: Said = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let heard = said.clone();
        // Kept as it comes: a judgment reads the lines the host wrote for the operator during one call (`Bridge::said_since`).
        tokio::spawn(async move {
            let mut chunk = vec![0u8; 8192];
            while let Ok(read @ 1..) = stderr.read(&mut chunk).await {
                heard.lock().map(|mut said| said.extend_from_slice(&chunk[..read])).ok();
            }
        });
        let listening = async {
            let mut out = Vec::new();
            while let Ok(Some(line)) = lines.next_line().await {
                if let Some(port) = line.trim().strip_prefix("listening ") {
                    return Ok(port.trim().to_string());
                }
                out.push(line);
            }
            let _ = child.wait().await;
            Err(out.join("\n"))
        };
        let port = match tokio::time::timeout(BRIDGE_STARTS_WITHIN, listening).await {
            Ok(Ok(port)) => port,
            Ok(Err(out)) => {
                // Its error output is read to its end once it has ended.
                tokio::time::sleep(Duration::from_millis(200)).await;
                let err = said.lock().map(|said| String::from_utf8_lossy(&said).into_owned()).unwrap_or_default();
                let printed = [out.trim(), err.trim()].iter().filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join("\n");
                return Err(Stop::Module(format!("listen-fire {flag} did not start:\n{}", self.detail(&printed))));
            }
            Err(_) => return Err(Stop::Module(format!("listen-fire {flag} did not say where it listens within {} s", BRIDGE_STARTS_WITHIN.as_secs()))),
        };
        // Drained, so the bridge never waits on a full pipe.
        tokio::spawn(async move { while let Ok(Some(_)) = lines.next_line().await {} });
        Ok(Bridge { url: format!("http://127.0.0.1:{port}/"), token, said, _stdin: stdin, _child: child })
    }
}

/// What the bridge wrote to its error output so far.
type Said = std::sync::Arc<std::sync::Mutex<Vec<u8>>>;

/// How long the host's lines for a call that has answered may take to reach the kit: they are written before the answer is sent.
const SAID_SETTLES_WITHIN: Duration = Duration::from_millis(100);

impl Bridge {
    /// Where its error output ends now: `said_since` of this mark gives what the calls after wrote.
    pub fn mark(&self) -> usize {
        self.said.lock().map(|said| said.len()).unwrap_or(0)
    }

    /// What the bridge wrote to its error output after `mark`, once the calls made since have answered.
    pub async fn said_since(&self, mark: usize) -> String {
        tokio::time::sleep(SAID_SETTLES_WITHIN).await;
        self.said.lock().map(|said| String::from_utf8_lossy(said.get(mark..).unwrap_or_default()).into_owned()).unwrap_or_default()
    }

    /// One protocol call: `method` with `params`, sent as `protocol_version` speaks.
    pub async fn call(&self, method: &str, params: Js, protocol_version: &str) -> Result<Answered, Stop> {
        self.caller().call(method, params, protocol_version).await
    }

    /// What calls the bridge, apart from it: a task of its own can hold one, so many calls go at once.
    pub fn caller(&self) -> Caller {
        Caller { url: self.url.clone(), token: self.token.clone() }
    }
}

/// The bridge's address and token, which calls it while the bridge lives.
#[derive(Clone)]
pub struct Caller {
    url: String,
    token: String,
}

impl Caller {
    pub async fn call(&self, method: &str, params: Js, protocol_version: &str) -> Result<Answered, Stop> {
        let envelope = Js::Obj(crate::obj! { "protocolVersion" => Js::str(protocol_version), "method" => Js::str(method), "params" => params, "settings" => Js::Obj(crate::json::Obj::new()) });
        let headers = vec![("content-type".to_string(), "application/json".to_string()), ("authorization".to_string(), format!("Bearer {}", self.token))];
        let answer = send(Outgoing { method: "POST", url: &self.url, headers: &headers, body: envelope.to_json().into_bytes(), most_answer_bytes: 96 << 20 })
            .await
            .map_err(|why| Stop::Kit(format!("the kit could not reach its bridge: {why}")))?;
        Ok(answered(answer.status, &answer.body))
    }
}

/// An envelope as protocol 2 carries it: `{ ok: true, result }` or `{ ok: false, error: { code, message } }`.
fn answered(status: u16, body: &[u8]) -> Answered {
    let text = String::from_utf8_lossy(body);
    let unreadable = || Answered::Unreadable(format!("{status} {}", text.trim()));
    let Ok(envelope) = Js::parse(body) else { return unreadable() };
    match (status, envelope.get("ok")) {
        (200, Some(Js::Bool(true))) => envelope.get("result").cloned().map_or_else(unreadable, Answered::Result),
        (200, Some(Js::Bool(false))) => match (envelope.get("error").and_then(|e| e.get("code")).and_then(Js::as_str), envelope.get("error").and_then(|e| e.get("message")).and_then(Js::as_str)) {
            (Some(code), Some(message)) => Answered::Refused { code: code.to_string(), message: message.to_string() },
            _ => unreadable(),
        },
        _ => unreadable(),
    }
}

pub struct Setup<'a> {
    pub facts: &'a Facts,
    /// Where the module is told its vendor is: the proxy, with the fake's path.
    pub base_url: String,
    /// From the command line; each wins over the module's declared setting of the same name.
    pub settings: &'a [(String, String)],
}

/// A project with the module connected to `base_url` and the credential `kit_test` added.
pub async fn set_up(tool: &Tool, setup: &Setup<'_>) -> Result<(), Stop> {
    let facts = setup.facts;
    tool.init().await?;

    let mut connect: Vec<String> = vec!["connect".into(), facts.module.clone(), "--yes".into(), "--base-url".into(), setup.base_url.clone()];
    for (name, value) in &settings_of(facts, setup.settings) {
        connect.extend(["--setting".into(), format!("{name}={value}")]);
    }
    if let Some(secret) = &facts.deliveries.webhook_secret {
        connect.extend(["--webhook-secret".into(), secret.clone()]);
    }
    let proxy = origin_of(&setup.base_url)?;
    if let Some(oauth) = &facts.oauth {
        connect.extend([
            "--oauth-authorize-url".into(),
            joined(&proxy, &oauth.authorize_path),
            "--oauth-token-url".into(),
            joined(&proxy, &oauth.token_path),
            "--client-id".into(),
            oauth.client_id.clone(),
            "--client-secret".into(),
            oauth.client_secret.clone(),
            "--redirect-port".into(),
            "0".into(),
        ]);
    }
    tool.must(&connect.iter().map(String::as_str).collect::<Vec<_>>(), &[]).await?;
    credential_added(tool, facts, &setup.base_url).await?;
    seed_state(tool, facts)
}

/// The module's declared settings, each given on the command line put in place of the declared one of its name.
pub(super) fn settings_of(facts: &Facts, given: &[(String, String)]) -> Vec<(String, String)> {
    let mut settings: Vec<(String, String)> = facts.settings.clone();
    for (name, value) in given {
        settings.retain(|(declared, _)| declared != name);
        settings.push((name.clone(), value.clone()));
    }
    settings
}

/// In a project already initialised, a module that calls no vendor connected, and the credential `kit_test` added when its facts give one.
pub async fn set_up_without_vendor(tool: &Tool, facts: &Facts, given: &[(String, String)]) -> Result<(), Stop> {
    let mut connect: Vec<String> = vec!["connect".into(), facts.module.clone(), "--yes".into()];
    for (name, value) in &settings_of(facts, given) {
        connect.extend(["--setting".into(), format!("{name}={value}")]);
    }
    tool.must(&connect.iter().map(String::as_str).collect::<Vec<_>>(), &[]).await?;
    let Some(credential) = &facts.credential else { return Ok(()) };
    tool.must(&credential_add(facts, credential).iter().map(String::as_str).collect::<Vec<_>>(), &credential.answers).await?;
    seed_state(tool, facts)
}

/// What `lf.kit.state` says the test credential's state holds before the tests start.
pub fn seed_state(tool: &Tool, facts: &Facts) -> Result<(), Stop> {
    use module_component::{StateAt, StateStore};

    if facts.state.is_empty() {
        return Ok(());
    }
    let state_id = state_id(tool)
        .map_err(Stop::Kit)?
        .ok_or_else(|| Stop::Kit(format!("lf.kit.state needs the credential {CREDENTIAL} to have a state id, and it has none: does the module declare lf.capabilities [\"state\"]?")))?;
    let at = StateAt { state_id, module: facts.module.clone() };
    let store = crate::module_state::ModuleStateStore::open(&crate::backend::StoreSpec::Sqlite(tool.dir().join(".lf").join("state.db"))).map_err(Stop::Kit)?;
    for (key, value) in &facts.state {
        store.set(&at, key, &value.to_string()).map_err(|why| Stop::Kit(format!("lf.kit.state \"{key}\": {why}")))?;
    }
    Ok(())
}

/// The state id of the credential `kit_test`; none for a module that keeps no state.
fn state_id(tool: &Tool) -> Result<Option<String>, String> {
    let secrets = tool.secrets_file();
    let text = match std::fs::read_to_string(&secrets) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("cannot read {}: {e}", secrets.display())),
    };
    let entries: serde_yaml::Value = serde_yaml::from_str(&text).map_err(|e| format!("{} is not YAML: {e}", secrets.display()))?;
    Ok(entries.get(CREDENTIAL).and_then(|entry| entry.get(crate::secrets::STATE_ID_FIELD)).and_then(serde_yaml::Value::as_str).filter(|id| !id.is_empty()).map(str::to_string))
}

/// The module state the store at `store` keeps for the credential `kit_test`, every module's, key and value.
fn module_state(tool: &Tool, store: &std::path::Path) -> Result<Vec<(String, String, String)>, NoRun> {
    let Some(state_id) = state_id(tool).map_err(NoRun::Kit)? else { return Ok(Vec::new()) };
    let kit = |why: String| NoRun::Kit(format!("cannot read the module state in {}: {why}", store.display()));
    let store = crate::module_state::ModuleStateStore::open_reading(&crate::backend::StoreSpec::Sqlite(store.to_path_buf())).map_err(kit)?;
    Ok(store.entries_of(&state_id).map_err(kit)?.into_iter().map(|(module, entry)| (module, entry.key, entry.value)).collect())
}

fn credential_add(facts: &Facts, credential: &CredentialFacts) -> Vec<String> {
    let mut add: Vec<String> = vec!["credential".into(), "add".into(), "--module".into(), facts.module.clone(), CREDENTIAL.into()];
    if let Some(declared) = &credential.declared {
        add.extend(["--credential".into(), declared.clone()]);
    }
    add
}

/// The credential `kit_test`, its answers pointed at `base_url` where they say `{baseUrl}`, and signed in at the proxy for a module that signs in with OAuth.
async fn credential_added(tool: &Tool, facts: &Facts, base_url: &str) -> Result<(), Stop> {
    let credential = facts.credential.as_ref().ok_or(CREDENTIAL_REQUIRED)?;
    let mut add = credential_add(facts, credential);
    let answers = credential.answers_at(base_url);
    match &facts.oauth {
        None => tool.must(&add.iter().map(String::as_str).collect::<Vec<_>>(), &answers).await.map(|_| ()),
        Some(oauth) => {
            let port = free_port().await?;
            add.extend(["--headless".into(), "--redirect-port".into(), port.to_string()]);
            signed_in(tool, &add, &answers, &joined(&origin_of(base_url)?, &oauth.authorize_path)).await
        }
    }
}

/// A module with a fake always has a credential (crate::kit::facts); this is for one that reached here without.
const CREDENTIAL_REQUIRED: &str = "lf.kit.credential is required: { \"answers\": [...] }";

/// A fresh fake never issued the tokens an earlier fake did, so a module that signs in with OAuth signs in again on each one; `base_url` (the proxy, with the fake's path) already points at it.
pub async fn signed_in_again(tool: &Tool, facts: &Facts, base_url: &str) -> Result<(), Stop> {
    tool.must(&["credential", "delete", CREDENTIAL], &[]).await?;
    credential_added(tool, facts, base_url).await?;
    seed_state(tool, facts)
}

pub struct LiveSetup<'a> {
    pub facts: &'a Facts,
    /// The proxy's origin: the module is told the vendor's root is there.
    pub base_url: String,
    /// From the command line only; the module's declared settings are the fake's answers, not the person's.
    pub settings: &'a [(String, String)],
}

/// A project with the module connected to `base_url` and the credential `kit_test` added, the person answering every question about their own account.
pub async fn set_up_live(tool: &Tool, setup: &LiveSetup<'_>) -> Result<(), Stop> {
    tool.init().await?;

    let mut connect: Vec<String> = vec!["connect".into(), setup.facts.module.clone(), "--base-url".into(), setup.base_url.clone()];
    for (name, value) in setup.settings {
        connect.extend(["--setting".into(), format!("{name}={value}")]);
    }
    tool.attached(&connect.iter().map(String::as_str).collect::<Vec<_>>()).await?;

    let credential = setup.facts.credential.as_ref().ok_or(CREDENTIAL_REQUIRED)?;
    tool.attached(&credential_add(setup.facts, credential).iter().map(String::as_str).collect::<Vec<_>>()).await
}

/// The OAuth addresses are the proxy's, which the base URL begins with.
fn origin_of(base_url: &str) -> Result<String, String> {
    let url = url::Url::parse(base_url).map_err(|e| format!("{base_url}: {e}"))?;
    Ok(url.origin().ascii_serialization())
}

fn joined(origin: &str, path: &str) -> String {
    format!("{}/{}", origin.trim_end_matches('/'), path.trim_start_matches('/'))
}

async fn free_port() -> Result<u16, Stop> {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.map_err(|e| Stop::Kit(format!("cannot find a free port: {e}")))?;
    listener.local_addr().map(|a| a.port()).map_err(|e| Stop::Kit(e.to_string()))
}

/// `credential add --headless`: it prints the authorize URL; the kit visits it
/// as a browser would and pastes back where the fake sent it.
async fn signed_in(tool: &Tool, args: &[String], answers: &[String], authorize: &str) -> Result<(), Stop> {
    let mut child = spawned(&mut tool.command(&args.iter().map(String::as_str).collect::<Vec<_>>()))?;
    let mut stdin = piped(child.stdin.take(), "input")?;
    let typed: String = answers.iter().map(|a| format!("{a}\n")).collect();
    stdin.write_all(typed.as_bytes()).await.map_err(|e| e.to_string())?;
    let (lines_out, lines_err) = (piped(child.stdout.take(), "output")?, piped(child.stderr.take(), "error output")?);
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<String>();
    for reader in [Box::new(lines_out) as Box<dyn tokio::io::AsyncRead + Unpin + Send>, Box::new(lines_err)] {
        let tx = tx.clone();
        tokio::spawn(async move {
            let mut lines = BufReader::new(reader).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                let _ = tx.send(line);
            }
        });
    }
    drop(tx);
    let flow = async {
        let mut said = Vec::new();
        let url = loop {
            let line = rx.recv().await.ok_or_else(|| format!("credential add printed no authorize URL starting {authorize}?:\n{}", tool.detail(&said.join("\n"))))?;
            let found = line.trim().starts_with(&format!("{authorize}?")).then(|| line.trim().to_string());
            said.push(line);
            if let Some(url) = found {
                break url;
            }
        };
        let answer = send(Outgoing { method: "GET", url: &url, headers: &[], body: vec![], most_answer_bytes: 1 << 20 }).await?;
        let location = answer.headers.iter().find(|(name, _)| name.eq_ignore_ascii_case("location")).map(|(_, value)| value.clone()).ok_or_else(|| format!("the fake's authorize page answered {} with no location to send the browser to", answer.status))?;
        stdin.write_all(format!("{location}\n").as_bytes()).await.map_err(|e| e.to_string())?;
        drop(stdin);
        while let Some(line) = rx.recv().await {
            said.push(line);
        }
        let status = child.wait().await.map_err(|e| e.to_string())?;
        if status.success() { Ok(()) } else { Err(format!("listen-fire {} failed:\n{}", shown(args, &tool.hiding()), tool.detail(&said.join("\n")))) }
    };
    let flowed: Result<(), String> = tokio::time::timeout(SET_UP_LIMIT, flow).await.unwrap_or_else(|_| Err(format!("listen-fire {} did not finish signing in within {} s", shown(args, &tool.hiding()), SET_UP_LIMIT.as_secs())));
    Ok(flowed?)
}

/// A program's run labels each module call, so the judge can tell which call sent a request. A live run never does:
/// nothing the kit asks for may reach a real vendor, even a header the proxy would take off.
fn labels_calls(args: &[&str], live: bool) -> bool {
    args.first() == Some(&"run") && !live
}

/// The functions a run's trace says it called.
fn functions_called(run: &Js) -> Vec<String> {
    let trace = run.get("trace").and_then(Js::as_array).unwrap_or_default();
    trace.iter().filter(|entry| entry.get("kind").and_then(Js::as_str) == Some("plugin")).filter_map(|entry| entry.get("plugin").and_then(Js::as_str).map(str::to_string)).collect()
}

/// A live run needs only the messages the proxy saw, so the real answers' values never reach the run store.
fn run_arguments(function: &str, live: bool) -> Vec<&str> {
    if live { vec!["run", function, "--json"] } else { vec!["run", function, "--record", "values", "--json"] }
}

/// The run a delivery started for `program`, from what `run --webhook --json` printed: a delivery must start exactly that one program.
fn delivered_run(program: &str, fired: &Js) -> Result<String, String> {
    let started: Vec<(&str, &str)> = fired
        .get("runs")
        .and_then(Js::as_array)
        .unwrap_or_default()
        .iter()
        .filter_map(|run| Some((run.get("runId")?.as_str()?, run.get("movement")?.as_str()?)))
        .collect();
    let own: Vec<&str> = started.iter().filter(|(_, movement)| *movement == program).map(|(id, _)| *id).collect();
    let mut others: Vec<String> = started.iter().filter(|(_, movement)| *movement != program).map(|(_, movement)| format!("'{movement}'")).collect();
    others.sort();
    others.dedup();
    let narrow = "make each program's listen match only its own delivery";
    match (own.as_slice(), others.as_slice()) {
        ([id], []) => Ok(id.to_string()),
        ([], []) => {
            let said = fired.get("redelivered").and_then(Js::as_array).unwrap_or_default().iter().filter_map(Js::as_str).collect::<Vec<_>>().join("; ");
            Err(if said.is_empty() { format!("the delivery for '{program}' started nothing") } else { format!("the delivery for '{program}' started nothing ({said})") })
        }
        ([], others) => Err(format!("the delivery for '{program}' started {} and not '{program}': {narrow}", others.join(", "))),
        ([_, ..], []) => Err(format!("the delivery for '{program}' started it {} times: declare a delivery that carries one record for it", own.len())),
        ([_, ..], others) => Err(format!("the delivery for '{program}' also started {}: {narrow}", others.join(", "))),
    }
}

/// `run <function> --json` (with `--record values` but in live mode), then `runs show <runId> --json`.
pub async fn run_program(tool: &Tool, function: &str) -> Result<RunResult, NoRun> {
    // A test starts from the store the project was set up with and from no files, as it starts from a fresh fake.
    let store = tool.store_copy()?;
    tool.fresh_files()?;
    let store_path = store.path.display().to_string();
    let started = Instant::now();
    let mut args = run_arguments(function, tool.withholding);
    args.extend(["--store", &store_path]);
    let ran = tool.run(&args, &[], RUN_LIMIT).await?;
    let took = started.elapsed();
    let document = Js::parse(ran.out.trim().as_bytes()).map_err(|e| format!("listen-fire run {function} printed no JSON ({}):\n{}", tool.detail(&e), tool.said(&ran)))?;
    if let Some(error) = document.get("error").and_then(Js::as_str) {
        let error = tool.detail(error);
        return Err(NoRun::BeforeStart { said: format!("listen-fire run {function}: {error}"), error, took, door: false });
    }
    let run_id = document.get("runs").and_then(Js::as_array).and_then(|runs| runs.first()).and_then(|run| run.get("runId")).and_then(Js::as_str).ok_or_else(|| format!("listen-fire run {function} started no run:\n{}", tool.said(&ran)))?.to_string();
    read_back(tool, &ReadBack { function, run_id: &run_id, took, store: &store }).await
}

/// A program a delivery starts, and the delivery the module declares for it.
pub struct DeliveryRun<'a> {
    pub program: &'a str,
    /// The module's connection as `run --webhook` addresses it.
    pub external: &'a str,
    pub sent: &'a Sent,
    /// The module declares (`doorReads`) that its door reads the vendor before it takes a delivery, so a door that answers a server error is the vendor's failure and not the module's crash.
    pub door_reads: bool,
}

/// A delivery's body and headers as the kit sends them. A body the fake made is kept in the project until it is sent, and removed with this.
pub struct Sent {
    body: PathBuf,
    headers: Vec<(String, String)>,
    made: bool,
}

impl Sent {
    pub fn committed(body: &std::path::Path, headers: &[(String, String)]) -> Sent {
        Sent { body: body.to_path_buf(), headers: headers.to_vec(), made: false }
    }

    pub fn made(tool: &Tool, made: super::fake::Made) -> Result<Sent, NoRun> {
        let body = tool.dir.join(".lf").join(format!("made-delivery-{}.body", uuid::Uuid::new_v4()));
        std::fs::write(&body, &made.body).map_err(|e| NoRun::Kit(format!("cannot write the delivery the fake made to {}: {e}", body.display())))?;
        Ok(Sent { body, headers: made.headers, made: true })
    }
}

impl Drop for Sent {
    fn drop(&mut self) {
        if self.made {
            let _ = std::fs::remove_file(&self.body);
        }
    }
}

/// The project's run store as it was just before a delivery run, removed when dropped.
/// A host takes a second copy of a delivery it kept as a duplicate that runs nothing, so each delivery run gets a store that has not seen it, as each run gets a fresh fake.
struct StoreCopy {
    path: PathBuf,
}

impl Drop for StoreCopy {
    fn drop(&mut self) {
        for suffix in ["", "-wal", "-shm", "-journal"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", self.path.display()));
        }
    }
}

impl Tool {
    /// The store every command of the project uses unless told another (store=@builtin/sqlite's default).
    fn store(&self) -> PathBuf {
        self.dir.join(".lf").join("state.db")
    }

    /// Where the host keeps the bytes of the files a run stores: the project's own folder, which goes with the project.
    fn files_folder(&self) -> PathBuf {
        self.dir.join(".lf").join("files")
    }

    /// No file from an earlier test is left for the next to read (the store copy carries no rows for them either).
    fn fresh_files(&self) -> Result<(), NoRun> {
        match std::fs::remove_dir_all(self.files_folder()) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(NoRun::Kit(format!("cannot empty {}: {e}", self.files_folder().display()))),
        }
    }

    /// A copy of the project's store, or a new store where the project has none yet.
    fn store_copy(&self) -> Result<StoreCopy, NoRun> {
        let copy = StoreCopy { path: self.dir.join(".lf").join(format!("delivery-{}.db", uuid::Uuid::new_v4())) };
        let from = self.store();
        if from.exists() {
            let kit = |e: rusqlite::Error| NoRun::Kit(format!("cannot copy the project's store {} for a delivery run: {e}", from.display()));
            let store = rusqlite::Connection::open_with_flags(&from, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(kit)?;
            store.execute("VACUUM INTO ?1", [copy.path.display().to_string()]).map_err(kit)?;
        }
        Ok(copy)
    }
}

/// `run --webhook <external> --body <file> --header <name>:<value>… --store <store> --json`.
fn webhook_arguments(tool: &Tool, external: &str, sent: &Sent, store: &StoreCopy) -> Vec<String> {
    let (body, store_path) = (sent.body.display().to_string(), store.path.display().to_string());
    let mut args: Vec<String> = ["run", "--webhook", external, "--body", &body, "--store", &store_path, "--json"].map(str::to_string).to_vec();
    if !tool.withholding {
        args.extend(["--record".to_string(), "values".to_string()]);
    }
    for (name, value) in &sent.headers {
        args.extend(["--header".to_string(), format!("{name}:{value}")]);
    }
    args
}

/// `run --webhook … --store <a copy of the project's store>`, then that program's run read back from the same store.
/// A delivery the host refuses, or one that starts any other program than its own, is that program's failure.
pub async fn run_delivery(tool: &Tool, run: &DeliveryRun<'_>) -> Result<RunResult, NoRun> {
    let DeliveryRun { program, external, sent, door_reads } = *run;
    let store = tool.store_copy()?;
    tool.fresh_files()?;
    let args = webhook_arguments(tool, external, sent, &store);
    let started = Instant::now();
    let ran = tool.run(&args.iter().map(String::as_str).collect::<Vec<_>>(), &[], RUN_LIMIT).await?;
    let took = started.elapsed();
    let document = Js::parse(ran.out.trim().as_bytes()).map_err(|e| format!("listen-fire run --webhook {external}, the delivery for '{program}', printed no JSON ({}):\n{}", tool.detail(&e), tool.said(&ran)))?;
    if let Some(error) = document.get("error").and_then(Js::as_str) {
        // A door that reads the vendor answers a server error when that read fails, and the vendor sends the delivery again:
        // like a run that stopped before it started, a pass that expects a failure judges it by its error. The host says why only on its error output.
        // A module that does not say its door reads the vendor has no such failure to survive, so a 5xx from its door is a crash and fails the step.
        if door_reads && door_status(&document).is_some_and(|status| status >= 500) {
            let error = tool.detail(&[error, ran.err.trim()].iter().filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join(": "));
            return Err(NoRun::BeforeStart { said: format!("the delivery for '{program}' was not taken: {error}"), error, took, door: true });
        }
        return Err(NoRun::Unreadable(format!("the delivery for '{program}' was not taken: {}", tool.detail(error))));
    }
    let run_id = delivered_run(program, &document)?;
    read_back(tool, &ReadBack { function: program, run_id: &run_id, took, store: &store }).await
}

/// What became of a delivery the module is expected to refuse.
#[derive(Debug, PartialEq)]
pub enum Refusal {
    /// The module's door refused it with this status (4xx) and this code (empty when the door gave none).
    Refused { status: u16, code: String, said: String },
    /// The door answered a server error, or no door answered: not a refusal.
    Failed { said: String },
    /// It was taken: the programs it started, none if it started nothing.
    Taken { started: Vec<String> },
}

/// `run --webhook` with a delivery the module is expected to refuse, on a copy of the project's store.
pub async fn refused_delivery(tool: &Tool, external: &str, sent: &Sent) -> Result<Refusal, NoRun> {
    let store = tool.store_copy()?;
    tool.fresh_files()?;
    let args = webhook_arguments(tool, external, sent, &store);
    let ran = tool.run(&args.iter().map(String::as_str).collect::<Vec<_>>(), &[], RUN_LIMIT).await?;
    let document = Js::parse(ran.out.trim().as_bytes()).map_err(|e| format!("listen-fire run --webhook {external} printed no JSON ({}):\n{}", tool.detail(&e), tool.said(&ran)))?;
    Ok(refusal_of(&document, tool))
}

/// The status a module's door answered a delivery `run --webhook` did not take with; none when no door answered.
fn door_status(document: &Js) -> Option<u16> {
    match document.get("status") {
        Some(Js::Num(n)) => n.as_u64().and_then(|n| u16::try_from(n).ok()),
        _ => None,
    }
}

fn refusal_of(document: &Js, tool: &Tool) -> Refusal {
    if let Some(error) = document.get("error").and_then(Js::as_str) {
        let said = tool.detail(error);
        return match door_status(document) {
            Some(status) if (400..500).contains(&status) => Refusal::Refused { status, code: document.get("code").and_then(Js::as_str).unwrap_or_default().to_string(), said },
            _ => Refusal::Failed { said },
        };
    }
    let mut started: Vec<String> = document.get("runs").and_then(Js::as_array).unwrap_or_default().iter().filter_map(|run| run.get("movement").and_then(Js::as_str).map(|m| format!("'{m}'"))).collect();
    started.sort();
    started.dedup();
    Refusal::Taken { started }
}

/// A run to read back with `runs show`, from the copy of the project's store it ran in.
struct ReadBack<'a> {
    function: &'a str,
    run_id: &'a str,
    took: Duration,
    store: &'a StoreCopy,
}

async fn read_back(tool: &Tool, back: &ReadBack<'_>) -> Result<RunResult, NoRun> {
    let ReadBack { function, run_id, took, store } = *back;
    // The copy was the project's store before the run, so a difference is the run's doing.
    let state_changed = module_state(tool, &tool.store())? != module_state(tool, &store.path)?;
    let store_path = store.path.display().to_string();
    let args = vec!["runs", "show", run_id, "--json", "--store", &store_path];
    let shown = tool.run(&args, &[], SET_UP_LIMIT).await?;
    let document = Js::parse(shown.out.trim().as_bytes()).map_err(|e| format!("listen-fire runs show {run_id} printed no JSON ({}):\n{}", tool.detail(&e), tool.said(&shown)))?;
    let run = document.get("run").ok_or_else(|| format!("listen-fire runs show {run_id}: {}", tool.said(&shown)))?;
    let text = |key: &str| run.get(key).and_then(Js::as_str).map(str::to_string);
    let returned = match run.get("returned") {
        Some(Js::Obj(returned)) if returned.len() == 1 && returned.contains_key("value") => returned["value"].clone(),
        Some(other) => other.clone(),
        None => Js::Null,
    };
    Ok(RunResult {
        run_id: run_id.to_string(),
        status: text("status").ok_or_else(|| format!("listen-fire runs show for {function} has no status"))?,
        returned,
        write_records: run.get("writeRecords").and_then(Js::as_array).map(<[Js]>::to_vec).unwrap_or_default(),
        error: text("error"),
        write_failed: text("writeFailed"),
        write_refused: WriteRefused::of_outcome(run),
        functions_called: functions_called(run),
        took,
        state_changed,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A stand-in for `listen-fire`: it notes what the project's folder holds when a program's run starts, leaves a file of its own behind, and answers no run.
    const NOTING_EXE: &str = "#!/bin/sh\nls -1 .lf >> seen-in-lf.log\nls -1 .lf/files >> seen-in-files.log 2>&1\nprintf '%s\\n' \"$@\" >> args.log\nmkdir -p .lf/files && touch .lf/files/left-by-a-run\necho '{\"error\":\"no run\"}'\n";

    #[tokio::test]
    async fn each_program_run_starts_with_no_files_and_its_own_copy_of_the_store() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("lf-kit-wiring-{}-{}", std::process::id(), uuid::Uuid::new_v4()));
        std::fs::create_dir_all(dir.join(".lf/files")).unwrap();
        std::fs::write(dir.join(".lf/files/left-by-setup"), "x").unwrap();
        rusqlite::Connection::open(dir.join(".lf/state.db")).unwrap().execute_batch("CREATE TABLE seeded (k TEXT); INSERT INTO seeded VALUES ('k');").unwrap();
        let exe = dir.join("noting-lf.sh");
        std::fs::write(&exe, NOTING_EXE).unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
        let under = UnderTest { module: "@lf/x", folder: std::path::Path::new("/nowhere") };
        let tool = Tool::placed(Place { exe, dir: dir.clone() }, under);

        let _ = run_program(&tool, "first").await;
        let _ = run_program(&tool, "second").await;

        let in_files = std::fs::read_to_string(dir.join("seen-in-files.log")).unwrap();
        assert_eq!(in_files.matches("No such file").count(), 2, "a program's run found files left by setup or by the run before it:\n{in_files}");
        let in_lf = std::fs::read_to_string(dir.join("seen-in-lf.log")).unwrap();
        assert_eq!(in_lf.matches("delivery-").count(), 2, "each run is to find a copy of the store beside the project's:\n{in_lf}");
        let args = std::fs::read_to_string(dir.join("args.log")).unwrap();
        assert_eq!(args.matches("--store").count(), 2, "a run was given no --store:\n{args}");
        assert!(!args.lines().any(|a| a.ends_with("/.lf/state.db")), "a run was given the project's own store:\n{args}");
        assert!(std::fs::remove_dir_all(&dir).is_ok());
    }

    #[test]
    fn an_error_that_shows_the_command_line_hides_the_client_secret() {
        let args = ["connect", "@lf/x", "--client-id", "the-id", "--client-secret", "sssh-value", "--redirect-port", "0"];
        let open = Hiding { live: false, secret: &[] };
        let said = shown(&args, &open);
        assert_eq!(said, "connect @lf/x --client-id the-id --client-secret <hidden> --redirect-port 0");
        assert!(!said.contains("sssh-value"));
        assert_eq!(shown(&["connect".to_string(), "--client-secret=abc".to_string()], &open), "connect --client-secret=<hidden>");
        assert_eq!(shown(&["--client-secret"], &open), "--client-secret");
    }

    #[test]
    fn a_live_error_that_shows_the_command_line_hides_each_setting_and_connect_argument() {
        let args = ["connect", "@lf/x", "--setting", "base=appReal", "--setting=table=Hiring", "--connect-with", "{ base: \"Pipeline Tracker\" }", "--base-url", "http://127.0.0.1:9"];
        assert_eq!(shown(&args, &Hiding { live: true, secret: &[] }), "connect @lf/x --setting base=<hidden> --setting=table=<hidden> --connect-with <hidden> --base-url http://127.0.0.1:9");
        assert_eq!(shown(&["connect", "--setting", "fault=x"], &Hiding { live: false, secret: &[] }), "connect --setting fault=x");
    }

    #[test]
    fn an_error_that_shows_the_command_line_hides_a_secret_setting_and_a_url_s_password_outside_live() {
        let secret = ["api_key".to_string()];
        let hiding = Hiding { live: false, secret: &secret };
        let args = ["connect", "limiter=@acme/x", "--yes", "--setting", "api_key=kit-key-not-real", "--setting=api_key=kit-key-not-real", "--setting", "url=postgres://lf:Pw7xQz9Lk2Rv@127.0.0.1:9532/lf_kit?sslmode=disable", "--setting", "region=eu-west-1"];
        let said = shown(&args, &hiding);
        assert_eq!(said, "connect limiter=@acme/x --yes --setting api_key=<hidden> --setting=api_key=<hidden> --setting url=postgres://lf:<hidden>@127.0.0.1:9532/lf_kit?sslmode=disable --setting region=eu-west-1");
        assert!(!said.contains("Pw7xQz9Lk2Rv") && !said.contains("kit-key-not-real"), "{said}");
        assert_eq!(without_password("postgres://lf@127.0.0.1/x"), "postgres://lf@127.0.0.1/x", "no password, nothing hidden");
        assert_eq!(without_password("https://u:p%40ss@host/a@b"), "https://u:<hidden>@host/a@b");
        assert_eq!(without_password("not a url: a:b@c"), "not a url: a:b@c");
        assert_eq!(without_password("postgres://lf@127.0.0.1/x?password=p%2Fw"), "postgres://lf@127.0.0.1/x?password=<hidden>");
        assert_eq!(without_password("postgres://lf@h/x?sslmode=disable&password=p%2Fw&a=b#f"), "postgres://lf@h/x?sslmode=disable&password=<hidden>&a=b#f");
        assert_eq!(without_password("postgres://u:pw@h/x?password=q"), "postgres://u:<hidden>@h/x?password=<hidden>");
    }

    #[test]
    fn only_a_program_run_outside_live_labels_its_calls() {
        assert!(labels_calls(&run_arguments("kit_writes", false), false));
        assert!(!labels_calls(&run_arguments("kit_reads", true), true));
        assert!(!labels_calls(&["runs", "show", "r1", "--json"], false));
    }

    #[test]
    fn a_live_program_run_records_no_values() {
        assert_eq!(run_arguments("kit_reads", true), vec!["run", "kit_reads", "--json"]);
        assert_eq!(run_arguments("kit_reads", false), vec!["run", "kit_reads", "--record", "values", "--json"]);
    }

    fn fired(runs: &[(&str, &str)], redelivered: &[&str]) -> Js {
        let runs = runs.iter().map(|(id, movement)| Js::Obj(crate::obj! { "runId" => Js::str(*id), "movement" => Js::str(*movement) })).collect();
        Js::Obj(crate::obj! { "ok" => Js::Bool(true), "runs" => Js::Arr(runs), "redelivered" => Js::strings(redelivered.iter().map(|line| line.to_string()).collect::<Vec<_>>()) })
    }

    #[tokio::test]
    async fn a_delivery_whose_door_failed_stopped_before_its_run_started_and_one_refused_was_not_taken() {
        use std::os::unix::fs::PermissionsExt;
        // A tool removes its project when it is dropped, so each gets a project of its own.
        let tool_answering = |status: u16| {
            let dir = std::env::temp_dir().join(format!("lf-kit-door-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(dir.join(".lf")).unwrap();
            let exe = dir.join(format!("door-{status}.sh"));
            let script = format!("#!/bin/sh\necho 'Webhook sync endpoint error: credential \"kit_test\" was refused' >&2\necho '{{\"error\":\"delivery refused: internal ({status})\",\"status\":{status}}}'\n");
            std::fs::write(&exe, script).unwrap();
            std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
            Tool::placed(Place { exe, dir }, UnderTest { module: "@lf/x", folder: std::path::Path::new("/nowhere") })
        };
        let body = std::env::temp_dir().join(format!("lf-kit-door-body-{}.json", uuid::Uuid::new_v4()));
        std::fs::write(&body, "{}").unwrap();
        let sent = Sent::committed(&body, &[]);
        let failed = run_delivery(&tool_answering(500), &DeliveryRun { program: "reply", external: "kit_inbox", sent: &sent, door_reads: true }).await;
        match failed {
            Err(NoRun::BeforeStart { error, .. }) => assert_eq!(error, "delivery refused: internal (500): Webhook sync endpoint error: credential \"kit_test\" was refused"),
            Err(other) => panic!("a door that failed is a run that stopped before it started: {other:?}"),
            Ok(_) => panic!("a door that failed started a run"),
        }
        // The same 500 from a door the module does not declare reads the vendor is a crash: the step fails, as any delivery the host did not take does.
        let sent_to_a_door_that_reads_nothing = run_delivery(&tool_answering(500), &DeliveryRun { program: "reply", external: "kit_inbox", sent: &sent, door_reads: false }).await;
        match sent_to_a_door_that_reads_nothing {
            Err(NoRun::Unreadable(why)) => assert_eq!(why, "the delivery for 'reply' was not taken: delivery refused: internal (500)"),
            Err(other) => panic!("a door that does not read the vendor and answers 500 is the program's failure: {other:?}"),
            Ok(_) => panic!("a door that failed started a run"),
        }
        match run_delivery(&tool_answering(406), &DeliveryRun { program: "reply", external: "kit_inbox", sent: &sent, door_reads: true }).await {
            Err(NoRun::Unreadable(why)) => assert_eq!(why, "the delivery for 'reply' was not taken: delivery refused: internal (406)"),
            Err(other) => panic!("a refused delivery is that program's failure: {other:?}"),
            Ok(_) => panic!("a refused delivery started a run"),
        }
        let _ = std::fs::remove_file(&body);
    }

    #[test]
    fn a_refusal_is_a_door_that_answered_4xx_and_anything_else_is_not() {
        let facts = crate::kit::facts::facts_of(crate::kit::facts::Declared { module: "@lf/x", folder: std::path::Path::new("/nonexistent/x"), package: &serde_json::json!({ "lf": { "kit": { "fake": ["true"], "credential": { "answers": [] } } } }) }).unwrap();
        let tool = Tool::at(Place { exe: PathBuf::from("/nonexistent/lf"), dir: std::env::temp_dir().join(format!("lf-kit-none-{}", uuid::Uuid::new_v4())) }, &facts);
        let error = |status: Option<u32>| {
            let mut doc = crate::obj! { "error" => Js::str("delivery refused: unreadable (406)") };
            if let Some(status) = status {
                doc.insert("status".into(), Js::Num(status.into()));
                doc.insert("code".into(), Js::str("unreadable"));
            }
            refusal_of(&Js::Obj(doc), &tool)
        };
        assert_eq!(error(Some(406)), Refusal::Refused { status: 406, code: "unreadable".into(), said: "delivery refused: unreadable (406)".into() });
        assert_eq!(error(Some(500)), Refusal::Failed { said: "delivery refused: unreadable (406)".into() });
        // The range is exactly 400 to 499: a redirect is no refusal, and neither is a server error.
        for (status, refused) in [(302, false), (399, false), (400, true), (499, true), (500, false), (503, false)] {
            assert_eq!(matches!(error(Some(status)), Refusal::Refused { .. }), refused, "status {status}");
        }
        assert_eq!(error(None), Refusal::Failed { said: "delivery refused: unreadable (406)".into() });
        let no_code = refusal_of(&Js::Obj(crate::obj! { "error" => Js::str("refused"), "status" => Js::Num(401u32.into()) }), &tool);
        assert_eq!(no_code, Refusal::Refused { status: 401, code: String::new(), said: "refused".into() });
        assert_eq!(refusal_of(&fired(&[("r1", "reply"), ("r2", "reply")], &[]), &tool), Refusal::Taken { started: vec!["'reply'".into()] });
        assert_eq!(refusal_of(&fired(&[], &[]), &tool), Refusal::Taken { started: vec![] });
    }

    #[test]
    fn a_delivery_that_starts_its_own_program_alone_is_that_programs_run() {
        assert_eq!(delivered_run("reply", &fired(&[("r1", "reply")], &[])), Ok("r1".to_string()));
    }

    #[test]
    fn a_delivery_that_starts_nothing_is_a_named_failure_with_what_the_host_said() {
        assert_eq!(delivered_run("reply", &fired(&[], &[])), Err("the delivery for 'reply' started nothing".to_string()));
        assert_eq!(delivered_run("reply", &fired(&[], &["a duplicate of delivery d1: it ran nothing"])), Err("the delivery for 'reply' started nothing (a duplicate of delivery d1: it ran nothing)".to_string()));
    }

    #[test]
    fn a_delivery_that_also_starts_another_program_is_a_named_failure() {
        let both = fired(&[("r1", "reply"), ("r2", "react")], &[]);
        assert_eq!(delivered_run("reply", &both), Err("the delivery for 'reply' also started 'react': make each program's listen match only its own delivery".to_string()));
        let other = fired(&[("r2", "react")], &[]);
        assert_eq!(delivered_run("reply", &other), Err("the delivery for 'reply' started 'react' and not 'reply': make each program's listen match only its own delivery".to_string()));
        let twice = fired(&[("r1", "reply"), ("r2", "reply")], &[]);
        assert_eq!(delivered_run("reply", &twice), Err("the delivery for 'reply' started it 2 times: declare a delivery that carries one record for it".to_string()));
    }

    #[test]
    fn every_command_is_told_the_module_s_name_and_folder_and_the_kit_s_own_project() {
        let facts = crate::kit::facts::facts_of(crate::kit::facts::Declared {
            module: "@acme/weather",
            folder: std::path::Path::new("/work/weather"),
            package: &serde_json::json!({ "lf": { "kit": { "fake": ["true"], "credential": { "answers": [] } } } }),
        })
        .unwrap();
        let tool = Tool::in_temp_project(&facts).unwrap_or_else(|_| panic!("no project"));
        let command = tool.command(&["check"]);
        let told = |variable: &str| command.as_std().get_envs().find(|(name, _)| *name == variable).and_then(|(_, value)| value).map(|v| v.to_string_lossy().into_owned());
        assert_eq!(told(crate::externals::KIT_MODULE_ENV), Some("@acme/weather=/work/weather".to_string()));
        assert_eq!(told(crate::externals::KIT_PROJECT_ENV), Some(tool.dir().display().to_string()));
    }

    #[test]
    fn seeded_state_is_what_the_store_then_answers_for_the_test_credentials_state_id() {
        use module_component::{StateAt, StateStore};
        let facts = crate::kit::facts::facts_of(crate::kit::facts::Declared {
            module: "@acme/keeps",
            folder: std::path::Path::new("/work/keeps"),
            package: &serde_json::json!({ "lf": { "kit": { "fake": ["true"], "credential": { "answers": [] }, "state": { "granted/a": { "name": "A" }, "count": 3 } } } }),
        })
        .unwrap();
        let tool = Tool::in_temp_project(&facts).unwrap_or_else(|_| panic!("no project"));
        std::fs::create_dir_all(tool.dir().join(".lf")).unwrap();
        std::fs::write(tool.secrets_file(), format!("{CREDENTIAL}:\n  external: keeps\n  lf_state_id: 9b1f0c2e-0000-4000-8000-000000000001\n")).unwrap();
        seed_state(&tool, &facts).unwrap_or_else(|_| panic!("seeding failed"));
        let store = crate::module_state::ModuleStateStore::open(&crate::backend::StoreSpec::Sqlite(tool.dir().join(".lf").join("state.db"))).unwrap();
        let at = StateAt { state_id: "9b1f0c2e-0000-4000-8000-000000000001".into(), module: "@acme/keeps".into() };
        assert_eq!(store.get(&at, "granted/a").unwrap().as_deref(), Some(r#"{"name":"A"}"#));
        assert_eq!(store.get(&at, "count").unwrap().as_deref(), Some("3"));
    }

    #[test]
    fn a_test_starts_with_the_seeded_state_and_no_files_of_an_earlier_test() {
        use module_component::{StateAt, StateStore};
        let facts = crate::kit::facts::facts_of(crate::kit::facts::Declared {
            module: "@acme/keeps",
            folder: std::path::Path::new("/work/keeps"),
            package: &serde_json::json!({ "lf": { "kit": { "fake": ["true"], "credential": { "answers": [] }, "state": { "count": 3 } } } }),
        })
        .unwrap();
        let tool = Tool::in_temp_project(&facts).unwrap_or_else(|_| panic!("no project"));
        std::fs::create_dir_all(tool.dir().join(".lf")).unwrap();
        std::fs::write(tool.secrets_file(), format!("{CREDENTIAL}:\n  external: keeps\n  lf_state_id: 9b1f0c2e-0000-4000-8000-000000000001\n")).unwrap();
        seed_state(&tool, &facts).unwrap_or_else(|_| panic!("seeding failed"));
        std::fs::create_dir_all(tool.files_folder().join("local")).unwrap();
        std::fs::write(tool.files_folder().join("local").join("left.bin"), "from an earlier test").unwrap();

        tool.fresh_files().unwrap_or_else(|_| panic!("files not emptied"));
        assert!(!tool.files_folder().exists());
        tool.fresh_files().unwrap_or_else(|_| panic!("emptying nothing failed"));
        let copy = tool.store_copy().unwrap_or_else(|_| panic!("no copy"));
        let store = crate::module_state::ModuleStateStore::open(&crate::backend::StoreSpec::Sqlite(copy.path.clone())).unwrap();
        let at = StateAt { state_id: "9b1f0c2e-0000-4000-8000-000000000001".into(), module: "@acme/keeps".into() };
        assert_eq!(store.get(&at, "count").unwrap().as_deref(), Some("3"));
    }

    #[cfg(unix)]
    #[test]
    fn the_project_folder_is_made_private_and_never_one_that_exists() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("lf-kit-private-{}", uuid::Uuid::new_v4()));
        private_folder(&dir).unwrap();
        assert_eq!(std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777, 0o700);
        let again = private_folder(&dir);
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(again.is_err(), "a folder that already exists was taken");
    }
}
