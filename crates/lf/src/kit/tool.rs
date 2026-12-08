//! The kit drives its own binary in a throwaway project, as an author would by hand.

use std::path::PathBuf;
use std::process::Stdio;
use std::time::{Duration, Instant};

use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, Command};

use super::compare::RunResult;
use super::facts::Facts;
use crate::http_out::{send, Outgoing};
use crate::json::Js;

/// The credential every kit program connects with.
pub const CREDENTIAL: &str = "kit_test";

const SET_UP_LIMIT: Duration = Duration::from_secs(120);
const RUN_LIMIT: Duration = Duration::from_secs(300);

pub struct Tool {
    exe: PathBuf,
    dir: PathBuf,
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

impl Drop for Tool {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Killed when dropped: a module host it started notices its input close and exits too.
fn spawned(command: &mut Command) -> Result<Child, String> {
    command.kill_on_drop(true).spawn().map_err(|e| format!("cannot start listen-fire: {e}"))
}

impl Tool {
    /// This same binary, in a new empty folder that is removed when the tool is dropped.
    pub fn in_temp_project() -> Result<Tool, String> {
        let exe = std::env::current_exe().map_err(|e| format!("cannot find this listen-fire: {e}"))?;
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or_default();
        let dir = std::env::temp_dir().join(format!("lf-kit-{}-{stamp}", std::process::id()));
        std::fs::create_dir_all(&dir).map_err(|e| format!("cannot make {}: {e}", dir.display()))?;
        Ok(Tool { exe, dir })
    }

    pub fn dir(&self) -> &std::path::Path {
        &self.dir
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(&self.exe);
        command.args(args).current_dir(&self.dir).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        command
    }

    /// `listen-fire <args>` with `answers` on stdin, one per line; killed past `limit`.
    pub async fn run(&self, args: &[&str], answers: &[String], limit: Duration) -> Result<Ran, String> {
        let mut child = spawned(&mut self.command(args))?;
        let mut stdin = child.stdin.take().ok_or("listen-fire has no input")?;
        let typed: String = answers.iter().map(|a| format!("{a}\n")).collect();
        let mut stdout = child.stdout.take().ok_or("listen-fire has no output")?;
        let mut stderr = child.stderr.take().ok_or("listen-fire has no error output")?;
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
        tokio::time::timeout(limit, finished).await.unwrap_or_else(|_| Err(format!("listen-fire {} did not finish within {} s", args.join(" "), limit.as_secs())))
    }

    /// `run` that must exit 0.
    async fn must(&self, args: &[&str], answers: &[String]) -> Result<Ran, String> {
        let ran = self.run(args, answers, SET_UP_LIMIT).await?;
        if ran.code != 0 {
            return Err(format!("listen-fire {} failed (status {}):\n{}", args.join(" "), ran.code, ran.said()));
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
pub async fn set_up(tool: &Tool, setup: &Setup<'_>) -> Result<(), String> {
    let facts = setup.facts;
    tool.must(&["init"], &[]).await?;
    let _ = std::fs::remove_file(tool.dir.join("movements/hello.mvt"));

    let mut settings: Vec<(String, String)> = facts.settings.clone();
    for (name, value) in setup.settings {
        settings.retain(|(declared, _)| declared != name);
        settings.push((name.clone(), value.clone()));
    }
    let mut connect: Vec<String> = vec!["connect".into(), facts.module.clone(), "--yes".into(), "--base-url".into(), setup.base_url.clone()];
    for (name, value) in &settings {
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

    let mut add: Vec<String> = vec!["credential".into(), "add".into(), "--module".into(), facts.module.clone(), CREDENTIAL.into()];
    if let Some(declared) = &facts.credential.declared {
        add.extend(["--credential".into(), declared.clone()]);
    }
    match &facts.oauth {
        None => tool.must(&add.iter().map(String::as_str).collect::<Vec<_>>(), &facts.credential.answers).await.map(|_| ()),
        Some(oauth) => {
            let port = free_port().await?;
            add.extend(["--headless".into(), "--redirect-port".into(), port.to_string()]);
            signed_in(tool, &add, &facts.credential.answers, &joined(&proxy, &oauth.authorize_path)).await
        }
    }
}

/// The OAuth addresses are the proxy's, which the base URL begins with.
fn origin_of(base_url: &str) -> Result<String, String> {
    let url = url::Url::parse(base_url).map_err(|e| format!("{base_url}: {e}"))?;
    Ok(url.origin().ascii_serialization())
}

fn joined(origin: &str, path: &str) -> String {
    format!("{}/{}", origin.trim_end_matches('/'), path.trim_start_matches('/'))
}

async fn free_port() -> Result<u16, String> {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.map_err(|e| format!("cannot find a free port: {e}"))?;
    listener.local_addr().map(|a| a.port()).map_err(|e| e.to_string())
}

/// `credential add --headless`: it prints the authorize URL; the kit visits it
/// as a browser would and pastes back where the fake sent it.
async fn signed_in(tool: &Tool, args: &[String], answers: &[String], authorize: &str) -> Result<(), String> {
    let mut child = spawned(&mut tool.command(&args.iter().map(String::as_str).collect::<Vec<_>>()))?;
    let mut stdin = child.stdin.take().ok_or("listen-fire has no input")?;
    let typed: String = answers.iter().map(|a| format!("{a}\n")).collect();
    stdin.write_all(typed.as_bytes()).await.map_err(|e| e.to_string())?;
    let (lines_out, lines_err) = (child.stdout.take().ok_or("listen-fire has no output")?, child.stderr.take().ok_or("listen-fire has no error output")?);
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
            let line = rx.recv().await.ok_or_else(|| format!("credential add printed no authorize URL starting {authorize}?:\n{}", said.join("\n")))?;
            let found = line.trim().starts_with(&format!("{authorize}?")).then(|| line.trim().to_string());
            said.push(line);
            if let Some(url) = found {
                break url;
            }
        };
        let answer = send(Outgoing { method: "GET", url: &url, headers: &[], body: vec![] }).await?;
        let location = answer.headers.iter().find(|(name, _)| name.eq_ignore_ascii_case("location")).map(|(_, value)| value.clone()).ok_or_else(|| format!("the fake's authorize page answered {} with no location to send the browser to", answer.status))?;
        stdin.write_all(format!("{location}\n").as_bytes()).await.map_err(|e| e.to_string())?;
        drop(stdin);
        while let Some(line) = rx.recv().await {
            said.push(line);
        }
        let status = child.wait().await.map_err(|e| e.to_string())?;
        if status.success() { Ok(()) } else { Err(format!("listen-fire {} failed:\n{}", args.join(" "), said.join("\n"))) }
    };
    tokio::time::timeout(SET_UP_LIMIT, flow).await.unwrap_or_else(|_| Err(format!("listen-fire {} did not finish signing in within {} s", args.join(" "), SET_UP_LIMIT.as_secs())))
}

/// `run <function> --record values --json`, then `runs show <runId> --json`.
pub async fn run_program(tool: &Tool, function: &str) -> Result<RunResult, String> {
    let started = Instant::now();
    let ran = tool.run(&["run", function, "--record", "values", "--json"], &[], RUN_LIMIT).await?;
    let took = started.elapsed();
    let document = Js::parse(ran.out.trim().as_bytes()).map_err(|e| format!("listen-fire run {function} printed no JSON ({e}):\n{}", ran.said()))?;
    if let Some(error) = document.get("error").and_then(Js::as_str) {
        return Err(format!("listen-fire run {function}: {error}"));
    }
    let run_id = document.get("runs").and_then(Js::as_array).and_then(|runs| runs.first()).and_then(|run| run.get("runId")).and_then(Js::as_str).ok_or_else(|| format!("listen-fire run {function} started no run:\n{}", ran.said()))?.to_string();

    let shown = tool.run(&["runs", "show", &run_id, "--json"], &[], SET_UP_LIMIT).await?;
    let document = Js::parse(shown.out.trim().as_bytes()).map_err(|e| format!("listen-fire runs show {run_id} printed no JSON ({e}):\n{}", shown.said()))?;
    let run = document.get("run").ok_or_else(|| format!("listen-fire runs show {run_id}: {}", shown.said()))?;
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
        took,
    })
}
