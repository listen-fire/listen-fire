//! Starting a module's fake vendor server and finding where it listens.

use std::process::Stdio;
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::{Child, Command};
use tokio::task::JoinHandle;

use super::facts::Facts;

pub struct Fake {
    /// `http://127.0.0.1:<port>`
    pub origin: String,
    /// Whatever path the printed URL carries (`/v1`), or empty.
    pub path: String,
    child: Child,
    _drain: Drain,
}

/// Keeps the fake's stdout read for its whole life: a closed pipe would make a
/// fake that logs after it starts listening fail on write.
struct Drain(JoinHandle<()>);

impl Drop for Drain {
    fn drop(&mut self) {
        self.0.abort();
    }
}

impl Fake {
    pub async fn stop(mut self) {
        let _ = self.child.kill().await;
    }
}

pub async fn start_fake(facts: &Facts, limit: Duration) -> Result<Fake, String> {
    let (program, args) = facts.fake.split_first().ok_or("the module's fake command is empty")?;
    let mut child = Command::new(program)
        .args(args)
        .current_dir(&facts.folder)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| format!("cannot start the fake ({}): {e}", facts.fake.join(" ")))?;
    let stdout = child.stdout.take().ok_or("the fake has no output to read")?;
    let mut lines = BufReader::new(stdout).lines();
    let mut seen = Vec::new();
    let listening = async {
        loop {
            match lines.next_line().await {
                Ok(Some(line)) => match line.strip_prefix("listening ") {
                    Some(url) => return Ok(url.trim().to_string()),
                    None => seen.push(line),
                },
                Ok(None) | Err(_) => return Err(()),
            }
        }
    };
    let url = match tokio::time::timeout(limit, listening).await {
        Ok(Ok(url)) => url,
        Ok(Err(())) => {
            let status = child.wait().await.ok().and_then(|s| s.code()).map_or("no status".to_string(), |code| format!("status {code}"));
            let said = if seen.is_empty() { String::new() } else { format!("; it said:\n{}", seen.join("\n")) };
            return Err(format!("the fake exited ({status}) before printing \"listening <url>\"{said}"));
        }
        Err(_) => return Err(format!("the fake did not print \"listening <url>\" within {} ms", limit.as_millis())),
    };
    let parsed = url::Url::parse(&url).map_err(|e| format!("the fake printed \"listening {url}\", which is not a URL: {e}"))?;
    let host = parsed.host_str().ok_or_else(|| format!("the fake's URL \"{url}\" has no host"))?;
    let origin = match parsed.port() {
        Some(port) => format!("{}://{host}:{port}", parsed.scheme()),
        None => format!("{}://{host}", parsed.scheme()),
    };
    let path = parsed.path().trim_end_matches('/').to_string();
    let drain = Drain(tokio::spawn(async move {
        while let Ok(Some(line)) = lines.next_line().await {
            eprintln!("{line}");
        }
    }));
    Ok(Fake { origin, path, child, _drain: drain })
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
