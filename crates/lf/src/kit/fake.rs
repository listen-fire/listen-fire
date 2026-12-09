//! Starting a module's fake vendor server and finding where it listens.
//!
//! A fake leads its own process group, and the kit stops the whole group, so a
//! helper process the fake started goes with it. What a fake prints is kept
//! quiet unless it fails to start or exits before the kit is done with it.

use std::collections::VecDeque;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncRead, BufReader};
use tokio::process::{Child, Command};
use tokio::task::JoinHandle;

use super::facts::Facts;

/// The most lines of what a fake printed that the kit keeps to show.
const KEPT_LINES: usize = 200;

pub struct Fake {
    /// `http://127.0.0.1:<port>`
    pub origin: String,
    /// Whatever path the printed URL carries (`/v1`), or empty.
    pub path: String,
    child: Child,
    said: Said,
    _drains: [Drain; 2],
}

/// The last lines a fake printed, on either output.
#[derive(Clone, Default)]
struct Said(Arc<Mutex<VecDeque<String>>>);

impl Said {
    fn push(&self, line: String) {
        let Ok(mut lines) = self.0.lock() else { return };
        if lines.len() == KEPT_LINES {
            lines.pop_front();
        }
        lines.push_back(line);
    }

    fn text(&self) -> String {
        self.0.lock().map(|lines| lines.iter().cloned().collect::<Vec<_>>().join("\n")).unwrap_or_default()
    }
}

/// Keeps one of the fake's outputs read for its whole life: a closed pipe would
/// make a fake that logs after it starts listening fail on write.
struct Drain(JoinHandle<()>);

impl Drop for Drain {
    fn drop(&mut self) {
        self.0.abort();
    }
}

fn drained(output: impl AsyncRead + Unpin + Send + 'static, said: Said) -> Drain {
    Drain(tokio::spawn(async move {
        let mut lines = BufReader::new(output).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            said.push(line);
        }
    }))
}

/// The fake and every process it started, which share its process group.
fn kill_group(child: &Child) {
    #[cfg(unix)]
    if let Some(pid) = child.id().and_then(|pid| i32::try_from(pid).ok()) {
        // SAFETY: kill(2) takes no pointers; a group that is already gone only makes it fail.
        unsafe {
            libc::kill(-pid, libc::SIGKILL);
        }
    }
}

impl Drop for Fake {
    fn drop(&mut self) {
        kill_group(&self.child);
    }
}

impl Fake {
    /// Shows what the fake said when it had already exited: the kit was not done with it.
    pub async fn stop(self) {
        if let Some(said) = self.stopped().await {
            eprintln!("{said}");
        }
    }

    async fn stopped(mut self) -> Option<String> {
        let exited = self.child.try_wait().ok().flatten();
        kill_group(&self.child);
        let _ = self.child.kill().await;
        let status = exited?;
        let code = status.code().map_or("no status".to_string(), |code| format!("status {code}"));
        Some(format!("the fake exited ({code}) before the kit was done with it; it said:\n{}", self.said.text()))
    }
}

pub async fn start_fake(facts: &Facts, limit: Duration) -> Result<Fake, String> {
    let (program, args) = facts.fake.split_first().ok_or("the module's fake command is empty")?;
    let mut command = Command::new(program);
    command.args(args).current_dir(&facts.folder).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    #[cfg(unix)]
    command.process_group(0);
    let mut child = command.spawn().map_err(|e| format!("cannot start the fake ({}): {e}", facts.fake.join(" ")))?;
    let said = Said::default();
    let stderr = drained(child.stderr.take().ok_or("the fake has no error output to read")?, said.clone());
    let stdout = child.stdout.take().ok_or("the fake has no output to read")?;
    let mut lines = BufReader::new(stdout).lines();
    let listening = async {
        loop {
            match lines.next_line().await {
                Ok(Some(line)) => match line.strip_prefix("listening ") {
                    Some(url) => return Ok(url.trim().to_string()),
                    None => said.push(line),
                },
                Ok(None) | Err(_) => return Err(()),
            }
        }
    };
    let url = match tokio::time::timeout(limit, listening).await {
        Ok(Ok(url)) => url,
        Ok(Err(())) => {
            let status = child.wait().await.ok().and_then(|s| s.code()).map_or("no status".to_string(), |code| format!("status {code}"));
            // Its error output may still be arriving.
            let mut stderr = stderr;
            let _ = tokio::time::timeout(Duration::from_millis(200), &mut stderr.0).await;
            let text = said.text();
            let shown = if text.is_empty() { String::new() } else { format!("; it said:\n{text}") };
            return Err(format!("the fake exited ({status}) before printing \"listening <url>\"{shown}"));
        }
        Err(_) => {
            kill_group(&child);
            let text = said.text();
            let shown = if text.is_empty() { String::new() } else { format!("; it said:\n{text}") };
            return Err(format!("the fake did not print \"listening <url>\" within {} ms{shown}", limit.as_millis()));
        }
    };
    let fails = |why: String| {
        kill_group(&child);
        why
    };
    let parsed = url::Url::parse(&url).map_err(|e| fails(format!("the fake printed \"listening {url}\", which is not a URL: {e}")))?;
    let host = parsed.host_str().ok_or_else(|| fails(format!("the fake's URL \"{url}\" has no host")))?;
    let origin = match parsed.port() {
        Some(port) => format!("{}://{host}:{port}", parsed.scheme()),
        None => format!("{}://{host}", parsed.scheme()),
    };
    let path = parsed.path().trim_end_matches('/').to_string();
    let stdout = drained(lines.into_inner().into_inner(), said.clone());
    Ok(Fake { origin, path, child, said, _drains: [stdout, stderr] })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kit::facts::{CredentialFacts, Facts};

    fn facts_running(command: &[&str]) -> Facts {
        Facts {
            module: "@lf/kit-fixture".into(),
            folder: std::env::temp_dir(),
            reaches: vec![],
            fake: command.iter().map(|s| s.to_string()).collect(),
            credential: CredentialFacts { answers: vec![], declared: None },
            oauth: None,
            writes: std::env::temp_dir().join("kit-writes"),
            description: None,
            repeat_header: None,
            only_reads: vec![],
            slow_down: None,
            connect_with: None,
            settings: vec![],
        }
    }

    #[tokio::test]
    async fn a_fake_that_prints_listening_is_reached_at_its_url() {
        let fake = start_fake(&facts_running(&["sh", "-c", "echo listening http://127.0.0.1:4567/v1; sleep 30"]), Duration::from_secs(10)).await.unwrap();
        assert_eq!(fake.origin, "http://127.0.0.1:4567");
        assert_eq!(fake.path, "/v1");
        fake.stop().await;
    }

    #[tokio::test]
    async fn a_fake_that_exits_before_listening_fails_by_name() {
        let error = start_fake(&facts_running(&["sh", "-c", "echo oops; exit 3"]), Duration::from_secs(10)).await.err().unwrap();
        assert!(error.contains("the fake exited (status 3) before printing \"listening <url>\""), "{error}");
        assert!(error.contains("oops"), "{error}");
    }

    #[tokio::test]
    async fn a_fake_that_never_listens_fails_within_its_limit() {
        let error = start_fake(&facts_running(&["sh", "-c", "sleep 30"]), Duration::from_millis(500)).await.err().unwrap();
        assert!(error.contains("did not print \"listening <url>\" within"), "{error}");
    }

    #[tokio::test]
    async fn a_fake_is_killed_when_dropped() {
        let fake = start_fake(&facts_running(&["sh", "-c", "echo listening http://127.0.0.1:1; sleep 30"]), Duration::from_secs(10)).await.unwrap();
        let pid = fake.child.id().unwrap().to_string();
        drop(fake);
        let started = std::time::Instant::now();
        loop {
            let alive = std::process::Command::new("kill").args(["-0", &pid]).stderr(Stdio::null()).status().unwrap().success();
            if !alive {
                break;
            }
            assert!(started.elapsed() < Duration::from_secs(1), "the fake still runs after being dropped");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    fn alive(pid: &str) -> bool {
        std::process::Command::new("kill").args(["-0", pid]).stderr(Stdio::null()).status().unwrap().success()
    }

    async fn gone_within_a_second(pid: &str) {
        let started = std::time::Instant::now();
        while alive(pid) {
            assert!(started.elapsed() < Duration::from_secs(1), "process {pid} still runs");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// A fake that starts a helper process and writes the helper's pid to `file`.
    fn with_helper(file: &std::path::Path) -> Facts {
        let script = format!("sleep 30 & echo $! > {}; echo listening http://127.0.0.1:1; wait", file.display());
        facts_running(&["sh", "-c", &script])
    }

    #[tokio::test]
    async fn a_helper_process_a_fake_started_is_stopped_with_it() {
        for drop_it in [false, true] {
            let file = std::env::temp_dir().join(format!("lf-kit-helper-{}", uuid::Uuid::new_v4()));
            let fake = start_fake(&with_helper(&file), Duration::from_secs(10)).await.unwrap();
            let helper = std::fs::read_to_string(&file).unwrap().trim().to_string();
            assert!(alive(&helper));
            if drop_it { drop(fake) } else { fake.stop().await }
            gone_within_a_second(&helper).await;
            let _ = std::fs::remove_file(&file);
        }
    }

    #[tokio::test]
    async fn a_fake_that_exits_before_listening_shows_what_it_wrote_to_either_output() {
        let error = start_fake(&facts_running(&["sh", "-c", "echo oops >&2; exit 3"]), Duration::from_secs(10)).await.err().unwrap();
        assert!(error.contains("oops"), "{error}");
    }

    #[tokio::test]
    async fn what_a_fake_says_is_shown_only_when_it_exits_before_the_kit_is_done_with_it() {
        let quiet = start_fake(&facts_running(&["sh", "-c", "echo listening http://127.0.0.1:1; echo seeding >&2; echo seeded; sleep 30"]), Duration::from_secs(10)).await.unwrap();
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(quiet.stopped().await, None);
        let early = start_fake(&facts_running(&["sh", "-c", "echo listening http://127.0.0.1:1; echo out of memory >&2; exit 7"]), Duration::from_secs(10)).await.unwrap();
        tokio::time::sleep(Duration::from_millis(300)).await;
        let said = early.stopped().await.unwrap();
        assert!(said.starts_with("the fake exited (status 7) before the kit was done with it; it said:\n"), "{said}");
        assert!(said.contains("out of memory"), "{said}");
    }

    #[tokio::test]
    async fn a_fake_that_prints_after_listening_stays_alive() {
        let fake = start_fake(&facts_running(&["sh", "-c", "echo listening http://127.0.0.1:4567/v1; sleep 0.2; echo later; echo more; sleep 30"]), Duration::from_secs(10)).await.unwrap();
        let pid = fake.child.id().unwrap().to_string();
        tokio::time::sleep(Duration::from_millis(600)).await;
        let alive = std::process::Command::new("kill").args(["-0", &pid]).stderr(Stdio::null()).status().unwrap().success();
        assert!(alive, "the fake died after printing past its listening line");
        fake.stop().await;
    }
}
