//! Starting a module's fake vendor server and finding where it listens.
//!
//! A fake leads its own process group, and the kit stops the whole group, so a
//! helper process the fake started goes with it. What a fake prints is kept
//! quiet unless it fails to start or exits before the kit is done with it.

use std::collections::VecDeque;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, BufReader};
use tokio::process::{Child, Command};
use tokio::task::JoinHandle;

use super::facts::Facts;

/// The most lines of what a fake printed that the kit keeps to show.
const KEPT_LINES: usize = 200;
/// The longest line the kit reads from a fake at once; before `listening`, a longer one fails the start.
const LONGEST_LINE: usize = 64 * 1024;
/// How long a fake whose output ended before `listening` has to exit before the kit stops it.
const EXITS_WITHIN: Duration = Duration::from_secs(1);

/// One line a fake printed, decoded lossily: a fake may print bytes that are not UTF-8.
enum Printed {
    Line(String),
    /// More than `LONGEST_LINE` bytes with no line end; the bytes read so far.
    TooLong(String),
    Ended,
}

async fn next_printed(reader: &mut BufReader<impl AsyncRead + Unpin>) -> Printed {
    let mut bytes = Vec::new();
    match (&mut *reader).take(LONGEST_LINE as u64).read_until(b'\n', &mut bytes).await {
        Ok(0) | Err(_) => Printed::Ended,
        Ok(_) if bytes.ends_with(b"\n") => Printed::Line(String::from_utf8_lossy(&bytes).trim_end_matches(['\r', '\n']).to_string()),
        Ok(_) if bytes.len() < LONGEST_LINE => Printed::Line(String::from_utf8_lossy(&bytes).into_owned()),
        Ok(_) => Printed::TooLong(String::from_utf8_lossy(&bytes).into_owned()),
    }
}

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
    drained_from(BufReader::new(output), said)
}

/// Reads to the end whatever the fake prints, a line too long kept in pieces.
fn drained_from(mut output: BufReader<impl AsyncRead + Unpin + Send + 'static>, said: Said) -> Drain {
    Drain(tokio::spawn(async move {
        loop {
            match next_printed(&mut output).await {
                Printed::Line(line) | Printed::TooLong(line) => said.push(line),
                Printed::Ended => break,
            }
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

/// Why a fake printed no `listening <url>`.
enum Before {
    Ended,
    TooLong,
}

pub async fn start_fake(facts: &Facts, limit: Duration) -> Result<Fake, String> {
    let fake = facts.fake.as_deref().ok_or(super::facts::FAKE_REQUIRED)?;
    let (program, args) = fake.split_first().ok_or("the module's fake command is empty")?;
    let mut command = Command::new(program);
    command.args(args).current_dir(&facts.folder).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    #[cfg(unix)]
    command.process_group(0);
    let mut child = command.spawn().map_err(|e| format!("cannot start the fake ({}): {e}", fake.join(" ")))?;
    let said = Said::default();
    let stderr = drained(child.stderr.take().ok_or("the fake has no error output to read")?, said.clone());
    let mut stdout = BufReader::new(child.stdout.take().ok_or("the fake has no output to read")?);
    let listening = async {
        loop {
            match next_printed(&mut stdout).await {
                Printed::Line(line) => match line.strip_prefix("listening ") {
                    Some(url) => return Ok(url.trim().to_string()),
                    None => said.push(line),
                },
                Printed::TooLong(start) => {
                    said.push(start);
                    return Err(Before::TooLong);
                }
                Printed::Ended => return Err(Before::Ended),
            }
        }
    };
    let shown = |said: &Said| {
        let text = said.text();
        if text.is_empty() { String::new() } else { format!("; it said:\n{text}") }
    };
    let url = match tokio::time::timeout(limit, listening).await {
        Ok(Ok(url)) => url,
        Ok(Err(Before::Ended)) => {
            // A fake whose output ended may still run (it sent its output elsewhere): it is given a moment to exit, then stopped.
            let exited = tokio::time::timeout(EXITS_WITHIN, child.wait()).await;
            kill_group(&child);
            let Ok(status) = exited else {
                return Err(format!("the fake's output ended before it printed \"listening <url>\"; the kit stopped it{}", shown(&said)));
            };
            let status = status.ok().and_then(|s| s.code()).map_or("no status".to_string(), |code| format!("status {code}"));
            // Its error output may still be arriving.
            let mut stderr = stderr;
            let _ = tokio::time::timeout(Duration::from_millis(200), &mut stderr.0).await;
            return Err(format!("the fake exited ({status}) before printing \"listening <url>\"{}", shown(&said)));
        }
        Ok(Err(Before::TooLong)) => {
            kill_group(&child);
            return Err(format!("the fake printed a line longer than 64 KiB before \"listening <url>\"; the kit stopped it{}", shown(&said)));
        }
        Err(_) => {
            kill_group(&child);
            return Err(format!("the fake did not print \"listening <url>\" within {} ms{}", limit.as_millis(), shown(&said)));
        }
    };
    let fails = |why: String| {
        kill_group(&child);
        why
    };
    let parsed = url::Url::parse(&url).map_err(|e| fails(format!("the fake printed \"listening {url}\", which is not a URL: {e}")))?;
    let host = parsed.host_str().ok_or_else(|| fails(format!("the fake's URL \"{url}\" has no host")))?;
    // Every pass, writes included, goes where the fake says it listens: only this machine is a fake.
    let local = match parsed.host() {
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        Some(url::Host::Domain(name)) => name.eq_ignore_ascii_case("localhost"),
        None => false,
    };
    if !local {
        return Err(fails(format!("the fake printed \"listening {url}\", which is not on this machine; a fake listens on 127.0.0.1, localhost or [::1]")));
    }
    let origin = match parsed.port() {
        Some(port) => format!("{}://{host}:{port}", parsed.scheme()),
        None => format!("{}://{host}", parsed.scheme()),
    };
    let path = parsed.path().trim_end_matches('/').to_string();
    let stdout = drained_from(stdout, said.clone());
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
            fake: Some(command.iter().map(|s| s.to_string()).collect()),
            credential: Some(CredentialFacts { answers: vec![], declared: None }),
            oauth: None,
            writes: std::env::temp_dir().join("kit-writes"),
            calls: std::env::temp_dir().join("kit-calls"),
            description: None,
            repeat_header: None,
            only_reads: vec![],
            slow_down: None,
            connect_with: None,
            settings: vec![],
            state: vec![],
            files: vec![],
            deliveries: Default::default(),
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
    async fn a_fake_that_listens_anywhere_but_this_machine_is_refused_by_name() {
        for address in ["https://api.vendor.com/v1", "http://10.0.0.5:8080", "http://[2001:db8::1]:80"] {
            let error = start_fake(&facts_running(&["sh", "-c", &format!("echo listening {address}; sleep 30")]), Duration::from_secs(10)).await.err().unwrap_or_else(|| panic!("{address} was taken"));
            assert!(error.contains(&format!("the fake printed \"listening {address}\", which is not on this machine")), "{error}");
        }
        for address in ["http://127.0.0.2:4567", "http://localhost:4567", "http://[::1]:4567"] {
            let fake = start_fake(&facts_running(&["sh", "-c", &format!("echo listening {address}; sleep 30")]), Duration::from_secs(10)).await.unwrap_or_else(|e| panic!("{address}: {e}"));
            fake.stop().await;
        }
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
    async fn a_fake_whose_output_ends_before_listening_fails_by_name_and_is_stopped() {
        let file = std::env::temp_dir().join(format!("lf-kit-quiet-{}", uuid::Uuid::new_v4()));
        let script = format!("echo $$ > {}; exec sleep 30 > /dev/null", file.display());
        let started = std::time::Instant::now();
        let error = start_fake(&facts_running(&["sh", "-c", &script]), Duration::from_secs(20)).await.err().unwrap();
        assert!(started.elapsed() < Duration::from_secs(5), "the kit waited on a fake whose output had ended");
        assert!(error.contains("the fake's output ended before it printed \"listening <url>\""), "{error}");
        gone_within_a_second(std::fs::read_to_string(&file).unwrap().trim()).await;
        let _ = std::fs::remove_file(&file);
    }

    #[tokio::test]
    async fn a_fake_that_prints_a_line_that_is_not_utf8_before_listening_is_still_reached() {
        let fake = start_fake(&facts_running(&["sh", "-c", "printf 'caf\\351 ready\\n'; echo listening http://127.0.0.1:4567; sleep 30"]), Duration::from_secs(10)).await.unwrap();
        assert_eq!(fake.origin, "http://127.0.0.1:4567");
        fake.stop().await;
    }

    #[tokio::test]
    async fn a_fake_that_prints_a_line_that_is_not_utf8_after_listening_stays_alive() {
        let fake = start_fake(&facts_running(&["sh", "-c", "echo listening http://127.0.0.1:1; sleep 0.2; printf '\\351\\n'; sleep 0.2; echo more; echo more >&2; sleep 30"]), Duration::from_secs(10)).await.unwrap();
        tokio::time::sleep(Duration::from_millis(800)).await;
        assert_eq!(fake.stopped().await, None, "the fake died after a line that is not UTF-8");
    }

    #[tokio::test]
    async fn a_fake_that_prints_a_line_too_long_before_listening_fails_by_name() {
        let error = start_fake(&facts_running(&["sh", "-c", "head -c 70000 /dev/zero | tr '\\0' a; echo; echo listening http://127.0.0.1:1; sleep 30"]), Duration::from_secs(10)).await.err().unwrap();
        assert!(error.contains("the fake printed a line longer than 64 KiB before \"listening <url>\""), "{error}");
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
