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

const WITHHELD: &str = "(not shown: with --live it could hold what the real account answered)";

/// A command line as an error shows it: the client secret is not shown, and in live mode neither is the value of a setting or the connect argument, which describe the person's account.
fn shown<S: AsRef<str>>(args: &[S], live: bool) -> String {
    let mut hide_next: Option<fn(&str) -> String> = None;
    let hidden = |_: &str| "<hidden>".to_string();
    let setting_hidden = |value: &str| value.split_once('=').map_or_else(|| "<hidden>".to_string(), |(name, _)| format!("{name}=<hidden>"));
    let words: Vec<String> = args
        .iter()
        .map(|arg| {
            let arg = arg.as_ref();
            if let Some(hide) = hide_next.take() {
                return hide(arg);
            }
            match arg {
                "--client-secret" => hide_next = Some(hidden),
                "--connect-with" if live => hide_next = Some(hidden),
                "--setting" if live => hide_next = Some(setting_hidden),
                _ if arg.starts_with("--client-secret=") => return "--client-secret=<hidden>".to_string(),
                _ if live && arg.starts_with("--connect-with=") => return "--connect-with=<hidden>".to_string(),
                _ if live && arg.starts_with("--setting=") => return format!("--setting={}", setting_hidden(&arg["--setting=".len()..])),
                _ => {}
            }
            arg.to_string()
        })
        .collect();
    words.join(" ")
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
        Tool { exe: place.exe, dir: place.dir, withholding: false, module_under_test: format!("{}={}", under.module, under.folder.display()) }
    }

    /// Only a command in this project finds the module there, so the values mean nothing to a person's own commands.
    fn told_where_the_module_is(&self, command: &mut Command) {
        command.env(crate::externals::KIT_MODULE_ENV, &self.module_under_test).env(crate::externals::KIT_PROJECT_ENV, &self.dir);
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
        self.must(&["init"], &[]).await?;
        let _ = std::fs::remove_file(self.dir.join("movements/hello.mvt"));
        let secrets = self.secrets_file();
        std::fs::create_dir_all(self.dir.join(".lf")).map_err(|e| Stop::Kit(format!("cannot make {}: {e}", self.dir.join(".lf").display())))?;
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
        let ran = tokio::time::timeout(limit, finished).await.map_err(|_| format!("listen-fire {} did not finish within {} s", shown(args, self.withholding), limit.as_secs()))?;
        ran.map_err(Stop::Kit)
    }

    /// `listen-fire <args>` on the person's own terminal: it asks its questions and gets their answers, and the kit captures nothing it prints.
    async fn attached(&self, args: &[&str]) -> Result<(), Stop> {
        let mut command = Command::new(&self.exe);
        // Its prompts go to the terminal by way of stderr: the kit's stdout carries only the kit's own result, which `--json` makes a document.
        command.args(args).current_dir(&self.dir).env("LF_SECRETS_FILE", self.secrets_file()).env_remove(crate::protocol::KIT_CALL_LABELS_ENV).stdin(Stdio::inherit()).stdout(Stdio::from(std::io::stderr())).stderr(Stdio::inherit());
        self.told_where_the_module_is(&mut command);
        let status = spawned(&mut command)?.wait().await.map_err(|e| Stop::Kit(e.to_string()))?;
        if status.success() { Ok(()) } else { Err(format!("listen-fire {} failed (status {}); what it printed is above", shown(args, self.withholding), status.code().unwrap_or(-1)).into()) }
    }

    /// `run` that must exit 0.
    async fn must(&self, args: &[&str], answers: &[String]) -> Result<Ran, Stop> {
        let ran = self.run(args, answers, SET_UP_LIMIT).await?;
        if ran.code != 0 {
            return Err(format!("listen-fire {} failed (status {}):\n{}", shown(args, self.withholding), ran.code, self.said(&ran)).into());
        }
        Ok(ran)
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
    credential_added(tool, facts, &proxy).await?;
    seed_state(tool, facts)
}

/// The module's declared settings, each given on the command line put in place of the declared one of its name.
fn settings_of(facts: &Facts, given: &[(String, String)]) -> Vec<(String, String)> {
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
    let secrets = tool.secrets_file();
    let text = std::fs::read_to_string(&secrets).map_err(|e| Stop::Kit(format!("cannot read {}: {e}", secrets.display())))?;
    let entries: serde_yaml::Value = serde_yaml::from_str(&text).map_err(|e| Stop::Kit(format!("{} is not YAML: {e}", secrets.display())))?;
    let state_id = entries
        .get(CREDENTIAL)
        .and_then(|entry| entry.get(crate::secrets::STATE_ID_FIELD))
        .and_then(serde_yaml::Value::as_str)
        .filter(|id| !id.is_empty())
        .ok_or_else(|| Stop::Kit(format!("lf.kit.state needs the credential {CREDENTIAL} to have a state id, and it has none: does the module declare lf.capabilities [\"state\"]?")))?;
    let at = StateAt { state_id: state_id.to_string(), module: facts.module.clone() };
    let store = crate::module_state::ModuleStateStore::open(&crate::backend::StoreSpec::Sqlite(tool.dir().join(".lf").join("state.db"))).map_err(Stop::Kit)?;
    for (key, value) in &facts.state {
        store.set(&at, key, &value.to_string()).map_err(|why| Stop::Kit(format!("lf.kit.state \"{key}\": {why}")))?;
    }
    Ok(())
}

fn credential_add(facts: &Facts, credential: &CredentialFacts) -> Vec<String> {
    let mut add: Vec<String> = vec!["credential".into(), "add".into(), "--module".into(), facts.module.clone(), CREDENTIAL.into()];
    if let Some(declared) = &credential.declared {
        add.extend(["--credential".into(), declared.clone()]);
    }
    add
}

/// The credential `kit_test`, signed in at `proxy` for a module that signs in with OAuth.
async fn credential_added(tool: &Tool, facts: &Facts, proxy: &str) -> Result<(), Stop> {
    let credential = facts.credential.as_ref().ok_or(CREDENTIAL_REQUIRED)?;
    let mut add = credential_add(facts, credential);
    match &facts.oauth {
        None => tool.must(&add.iter().map(String::as_str).collect::<Vec<_>>(), &credential.answers).await.map(|_| ()),
        Some(oauth) => {
            let port = free_port().await?;
            add.extend(["--headless".into(), "--redirect-port".into(), port.to_string()]);
            signed_in(tool, &add, &credential.answers, &joined(proxy, &oauth.authorize_path)).await
        }
    }
}

/// A module with a fake always has a credential (crate::kit::facts); this is for one that reached here without.
const CREDENTIAL_REQUIRED: &str = "lf.kit.credential is required: { \"answers\": [...] }";

/// A fresh fake never issued the tokens an earlier fake did, so a module that signs in with OAuth signs in again on each one; `proxy` already points at it.
pub async fn signed_in_again(tool: &Tool, facts: &Facts, proxy: &str) -> Result<(), Stop> {
    tool.must(&["credential", "delete", CREDENTIAL], &[]).await?;
    credential_added(tool, facts, proxy).await?;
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
        if status.success() { Ok(()) } else { Err(format!("listen-fire {} failed:\n{}", shown(args, tool.withholding), tool.detail(&said.join("\n")))) }
    };
    let flowed: Result<(), String> = tokio::time::timeout(SET_UP_LIMIT, flow).await.unwrap_or_else(|_| Err(format!("listen-fire {} did not finish signing in within {} s", shown(args, tool.withholding), SET_UP_LIMIT.as_secs())));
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

/// `run <function> --json` (with `--record values` but in live mode), then `runs show <runId> --json`.
pub async fn run_program(tool: &Tool, function: &str) -> Result<RunResult, NoRun> {
    let started = Instant::now();
    let ran = tool.run(&run_arguments(function, tool.withholding), &[], RUN_LIMIT).await?;
    let took = started.elapsed();
    let document = Js::parse(ran.out.trim().as_bytes()).map_err(|e| format!("listen-fire run {function} printed no JSON ({}):\n{}", tool.detail(&e), tool.said(&ran)))?;
    if let Some(error) = document.get("error").and_then(Js::as_str) {
        let error = tool.detail(error);
        return Err(NoRun::BeforeStart { said: format!("listen-fire run {function}: {error}"), error, took });
    }
    let run_id = document.get("runs").and_then(Js::as_array).and_then(|runs| runs.first()).and_then(|run| run.get("runId")).and_then(Js::as_str).ok_or_else(|| format!("listen-fire run {function} started no run:\n{}", tool.said(&ran)))?.to_string();

    let shown = tool.run(&["runs", "show", &run_id, "--json"], &[], SET_UP_LIMIT).await?;
    let document = Js::parse(shown.out.trim().as_bytes()).map_err(|e| format!("listen-fire runs show {run_id} printed no JSON ({}):\n{}", tool.detail(&e), tool.said(&shown)))?;
    let run = document.get("run").ok_or_else(|| format!("listen-fire runs show {run_id}: {}", tool.said(&shown)))?;
    let text = |key: &str| run.get(key).and_then(Js::as_str).map(str::to_string);
    let returned = match run.get("returned") {
        Some(Js::Obj(returned)) if returned.len() == 1 && returned.contains_key("value") => returned["value"].clone(),
        Some(other) => other.clone(),
        None => Js::Null,
    };
    Ok(RunResult {
        run_id,
        status: text("status").ok_or_else(|| format!("listen-fire runs show for {function} has no status"))?,
        returned,
        write_records: run.get("writeRecords").and_then(Js::as_array).map(<[Js]>::to_vec).unwrap_or_default(),
        error: text("error"),
        write_failed: text("writeFailed"),
        write_refused: WriteRefused::of_outcome(run),
        functions_called: functions_called(run),
        took,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_error_that_shows_the_command_line_hides_the_client_secret() {
        let args = ["connect", "@lf/x", "--client-id", "the-id", "--client-secret", "sssh-value", "--redirect-port", "0"];
        let said = shown(&args, false);
        assert_eq!(said, "connect @lf/x --client-id the-id --client-secret <hidden> --redirect-port 0");
        assert!(!said.contains("sssh-value"));
        assert_eq!(shown(&["connect".to_string(), "--client-secret=abc".to_string()], false), "connect --client-secret=<hidden>");
        assert_eq!(shown(&["--client-secret"], false), "--client-secret");
    }

    #[test]
    fn a_live_error_that_shows_the_command_line_hides_each_setting_and_connect_argument() {
        let args = ["connect", "@lf/x", "--setting", "base=appReal", "--setting=table=Hiring", "--connect-with", "{ base: \"Pipeline Tracker\" }", "--base-url", "http://127.0.0.1:9"];
        assert_eq!(shown(&args, true), "connect @lf/x --setting base=<hidden> --setting=table=<hidden> --connect-with <hidden> --base-url http://127.0.0.1:9");
        assert_eq!(shown(&["connect", "--setting", "fault=x"], false), "connect --setting fault=x");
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
