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
use super::roles::SecretValues;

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
    /// Shows what the fake said when it had already exited: the kit was not done with it. A fake sees the module's requests, so
    /// it may have printed a secret; the text goes through the same hiding as every other text the kit prints.
    pub async fn stop(self, hidden: &SecretValues) {
        if let Some(said) = self.stopped(hidden).await {
            eprintln!("{said}");
        }
    }

    async fn stopped(mut self, hidden: &SecretValues) -> Option<String> {
        let exited = self.child.try_wait().ok().flatten();
        kill_group(&self.child);
        let _ = self.child.kill().await;
        let status = exited?;
        let code = status.code().map_or("no status".to_string(), |code| format!("status {code}"));
        Some(hidden.hide(&format!("the fake exited ({code}) before the kit was done with it; it said:\n{}", self.said.text())))
    }
}

/// Where a fake makes a delivery the kit asks for by name: `POST <origin>/lf-kit/deliveries/<name>`.
pub const DELIVERY_DOOR: &str = "/lf-kit/deliveries/";
/// The most a made delivery may be: a webhook body is small, and this stops a runaway fake.
const MOST_MADE_BYTES: usize = 1 << 20;
/// How long a fake has to make a delivery.
const MADE_WITHIN: Duration = Duration::from_secs(10);

/// What the kit tells a fake as it asks for a delivery: the address the module is lent, and the kit's own test secret, which the fake already has.
pub struct Ask<'a> {
    pub name: &'a str,
    pub base_url: &'a str,
    pub webhook_secret: Option<&'a str>,
}

/// A delivery as the fake made it, to be sent exactly so.
#[derive(Debug, PartialEq)]
pub struct Made {
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

/// What a fake must answer, as a message names it.
const MADE_SHAPE: &str = "{ \"headers\": { \"<name>\": \"<value>\" }, \"body\": \"<text>\" }";

impl Fake {
    /// The delivery `ask.name`, made by the fake at this moment.
    pub async fn made_delivery(&self, ask: &Ask<'_>) -> Result<Made, String> {
        self.made_delivery_within(ask, MADE_WITHIN).await
    }

    async fn made_delivery_within(&self, ask: &Ask<'_>, within: Duration) -> Result<Made, String> {
        let url = format!("{}{DELIVERY_DOOR}{}", self.origin, ask.name);
        let mut told = crate::obj! { "baseUrl" => crate::json::Js::str(ask.base_url) };
        if let Some(secret) = ask.webhook_secret {
            told.insert("webhookSecret".into(), crate::json::Js::str(secret));
        }
        let headers = [("content-type".to_string(), "application/json".to_string())];
        let outgoing = crate::http_out::Outgoing { method: "POST", url: &url, headers: &headers, body: crate::json::Js::Obj(told).to_json().into_bytes(), most_answer_bytes: MOST_MADE_BYTES };
        let answer = match tokio::time::timeout(within, crate::http_out::sent(outgoing)).await {
            Ok(Ok(answer)) => answer,
            Ok(Err(crate::http_out::Failure::TooLong { .. })) => return Err(format!("the fake's delivery \"{}\" is longer than {} MiB (POST {url}): a webhook body is small, so make a smaller one", ask.name, MOST_MADE_BYTES >> 20)),
            Ok(Err(crate::http_out::Failure::Failed(why))) => return Err(format!("the kit asked the fake to make the delivery \"{}\" and got no answer: {why}", ask.name)),
            Err(_) => return Err(format!("the fake did not make the delivery \"{}\" within {} s (POST {url})", ask.name, within.as_secs_f64())),
        };
        made_of(ask.name, &url, answer.status, &answer.body)
    }
}

/// The fake's answer to a delivery asked for by name, read.
fn made_of(name: &str, url: &str, status: u16, body: &[u8]) -> Result<Made, String> {
    use crate::json::Js;
    match status {
        200 => {}
        404 => return Err(format!("the fake does not make the delivery \"{name}\" (POST {url} answered 404): make it there, or name a delivery it makes in lf.kit.deliveries")),
        other => {
            let said = String::from_utf8_lossy(&body[..body.len().min(300)]).into_owned();
            return Err(format!("the fake answered {other} when asked to make the delivery \"{name}\" (POST {url}); it is to answer 200 with {MADE_SHAPE}: {said}"));
        }
    }
    let wrong = |why: &str| format!("the fake's delivery \"{name}\" is not {MADE_SHAPE}: {why}");
    let made = Js::parse(body).map_err(|e| wrong(&format!("it is not JSON ({e})")))?;
    let text = made.get("body").and_then(Js::as_str).ok_or_else(|| wrong("it has no text \"body\""))?;
    if text.is_empty() {
        return Err(format!("the fake made an empty delivery \"{name}\": its \"body\" is empty text, and a delivery the vendor sends has one"));
    }
    let headers = match made.get("headers") {
        None => Vec::new(),
        Some(Js::Obj(headers)) => headers
            .iter()
            .map(|(header, value)| {
                let value = value.as_str().ok_or_else(|| wrong(&format!("its header {header} is not text")))?;
                if hyper::header::HeaderName::from_bytes(header.as_bytes()).is_err() || hyper::header::HeaderValue::from_str(value).is_err() {
                    return Err(wrong(&format!("\"{header}\" is not a valid HTTP header")));
                }
                Ok((header.clone(), value.to_string()))
            })
            .collect::<Result<_, String>>()?,
        Some(_) => return Err(wrong("its \"headers\" is not an object")),
    };
    Ok(Made { headers, body: text.as_bytes().to_vec() })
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
            deliveries: Default::default(),
            state_writes: vec![],
            kind_by_body: vec![],
            filters: vec![],
            never_pages: vec![],
            role: None,
            models: vec![],
        }
    }

    #[test]
    fn a_made_delivery_is_read_from_the_fakes_answer_and_a_wrong_answer_is_named() {
        let url = "http://127.0.0.1:9/lf-kit/deliveries/signed";
        let made = made_of("signed", url, 200, br#"{ "headers": { "x-signature": "t=1,v1=ab" }, "body": "{\"a\":1}" }"#).unwrap();
        assert_eq!(made, Made { headers: vec![("x-signature".into(), "t=1,v1=ab".into())], body: br#"{"a":1}"#.to_vec() });
        assert_eq!(made_of("signed", url, 404, b"").err().unwrap(), format!("the fake does not make the delivery \"signed\" (POST {url} answered 404): make it there, or name a delivery it makes in lf.kit.deliveries"));
        assert!(made_of("signed", url, 500, b"boom").err().unwrap().starts_with("the fake answered 500 when asked to make the delivery \"signed\""));
        assert!(made_of("signed", url, 200, b"not json").err().unwrap().contains("it is not JSON"));
        assert!(made_of("signed", url, 200, br#"{ "headers": {} }"#).err().unwrap().ends_with("it has no text \"body\""));
        assert!(made_of("signed", url, 200, br#"{ "headers": { "bad header": "x" }, "body": "x" }"#).err().unwrap().ends_with("\"bad header\" is not a valid HTTP header"));
    }

    #[test]
    fn a_made_delivery_with_no_body_or_a_header_that_is_not_text_is_named() {
        let url = "http://127.0.0.1:9/lf-kit/deliveries/signed";
        let wrong = |answer: &str| made_of("signed", url, 200, answer.as_bytes()).err().unwrap();
        assert_eq!(wrong(r#"{ "body": "" }"#), "the fake made an empty delivery \"signed\": its \"body\" is empty text, and a delivery the vendor sends has one");
        assert_eq!(wrong(r#"{ "headers": { "x-n": 7 }, "body": "x" }"#), format!("the fake's delivery \"signed\" is not {MADE_SHAPE}: its header x-n is not text"));
        assert!(wrong(r#"{ "headers": ["x-n"], "body": "x" }"#).ends_with("its \"headers\" is not an object"));
        assert!(wrong(r#"{ "headers": { "x-n": "a\nb" }, "body": "x" }"#).ends_with("\"x-n\" is not a valid HTTP header"));
        // Headers may be left out: a delivery is sent with none.
        assert_eq!(made_of("signed", url, 200, br#"{ "body": "x" }"#).unwrap(), Made { headers: vec![], body: b"x".to_vec() });
    }

    /// A fake's delivery door on loopback that answers each request with `answer` (a closure making the response), and the origin it listens at.
    async fn door_answering<F, Fut>(answer: F) -> String
    where
        F: Fn() -> Fut + Send + Sync + 'static,
        Fut: std::future::Future<Output = hyper::Response<http_body_util::Full<bytes::Bytes>>> + Send + 'static,
    {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
        let answer = std::sync::Arc::new(answer);
        tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let service = hyper::service::service_fn(move |_request: hyper::Request<hyper::body::Incoming>| {
                let answer = answer.clone();
                async move { Ok::<_, std::convert::Infallible>(answer().await) }
            });
            let _ = hyper::server::conn::http1::Builder::new().serve_connection(hyper_util::rt::TokioIo::new(stream), service).await;
        });
        origin
    }

    #[tokio::test]
    async fn a_fake_that_does_not_make_a_delivery_in_time_or_makes_one_past_1_mib_is_named() {
        use http_body_util::Full;
        let ask = Ask { name: "signed", base_url: "http://127.0.0.1:7/v1", webhook_secret: None };
        let slow = door_answering(|| async {
            tokio::time::sleep(Duration::from_secs(30)).await;
            hyper::Response::new(Full::new(bytes::Bytes::new()))
        })
        .await;
        let fake = start_fake(&facts_running(&["sh", "-c", &format!("echo listening {slow}/v1; sleep 30")]), Duration::from_secs(10)).await.unwrap();
        let error = fake.made_delivery_within(&ask, Duration::from_millis(300)).await.err().unwrap();
        assert_eq!(error, format!("the fake did not make the delivery \"signed\" within 0.3 s (POST {slow}/lf-kit/deliveries/signed)"));
        fake.stop(&SecretValues::default()).await;

        let long = door_answering(|| async { hyper::Response::new(Full::new(bytes::Bytes::from(vec![b'a'; MOST_MADE_BYTES + 1]))) }).await;
        let fake = start_fake(&facts_running(&["sh", "-c", &format!("echo listening {long}/v1; sleep 30")]), Duration::from_secs(10)).await.unwrap();
        let error = fake.made_delivery(&ask).await.err().unwrap();
        assert_eq!(error, format!("the fake's delivery \"signed\" is longer than 1 MiB (POST {long}/lf-kit/deliveries/signed): a webhook body is small, so make a smaller one"));
        fake.stop(&SecretValues::default()).await;
    }

    #[tokio::test(flavor = "current_thread")]
    async fn the_kit_asks_the_fake_for_a_delivery_by_name_telling_it_the_lent_address_and_the_secret() {
        use http_body_util::{BodyExt, Full};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
        let asked: std::sync::Arc<Mutex<Vec<(String, String)>>> = Default::default();
        let seen = asked.clone();
        tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let service = hyper::service::service_fn(move |request: hyper::Request<hyper::body::Incoming>| {
                let seen = seen.clone();
                async move {
                    let path = request.uri().path().to_string();
                    let told = String::from_utf8(request.into_body().collect().await.unwrap().to_bytes().to_vec()).unwrap();
                    seen.lock().unwrap().push((path, told));
                    hyper::Response::builder().status(200).body(Full::new(bytes::Bytes::from_static(br#"{ "headers": { "x-at": "now" }, "body": "made" }"#)))
                }
            });
            let _ = hyper::server::conn::http1::Builder::new().serve_connection(hyper_util::rt::TokioIo::new(stream), service).await;
        });
        let fake = start_fake(&facts_running(&["sh", "-c", &format!("echo listening {origin}/v1; sleep 30")]), Duration::from_secs(10)).await.unwrap();
        let made = fake.made_delivery(&Ask { name: "signed", base_url: "http://127.0.0.1:7/v1", webhook_secret: Some("kit-secret") }).await.unwrap();
        assert_eq!(made, Made { headers: vec![("x-at".into(), "now".into())], body: b"made".to_vec() });
        let asked = asked.lock().unwrap().clone();
        assert_eq!(asked.len(), 1);
        assert_eq!(asked[0].0, "/lf-kit/deliveries/signed");
        let told = crate::json::Js::parse(asked[0].1.as_bytes()).unwrap();
        assert_eq!((told.get("baseUrl").and_then(crate::json::Js::as_str), told.get("webhookSecret").and_then(crate::json::Js::as_str)), (Some("http://127.0.0.1:7/v1"), Some("kit-secret")));
        fake.stop(&SecretValues::default()).await;
    }

    #[tokio::test]
    async fn a_fake_that_prints_listening_is_reached_at_its_url() {
        let fake = start_fake(&facts_running(&["sh", "-c", "echo listening http://127.0.0.1:4567/v1; sleep 30"]), Duration::from_secs(10)).await.unwrap();
        assert_eq!(fake.origin, "http://127.0.0.1:4567");
        assert_eq!(fake.path, "/v1");
        fake.stop(&SecretValues::default()).await;
    }

    #[tokio::test]
    async fn a_fake_that_listens_anywhere_but_this_machine_is_refused_by_name() {
        for address in ["https://api.vendor.com/v1", "http://10.0.0.5:8080", "http://[2001:db8::1]:80"] {
            let error = start_fake(&facts_running(&["sh", "-c", &format!("echo listening {address}; sleep 30")]), Duration::from_secs(10)).await.err().unwrap_or_else(|| panic!("{address} was taken"));
            assert!(error.contains(&format!("the fake printed \"listening {address}\", which is not on this machine")), "{error}");
        }
        for address in ["http://127.0.0.2:4567", "http://localhost:4567", "http://[::1]:4567"] {
            let fake = start_fake(&facts_running(&["sh", "-c", &format!("echo listening {address}; sleep 30")]), Duration::from_secs(10)).await.unwrap_or_else(|e| panic!("{address}: {e}"));
            fake.stop(&SecretValues::default()).await;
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
            if drop_it { drop(fake) } else { fake.stop(&SecretValues::default()).await }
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
        assert_eq!(quiet.stopped(&SecretValues::default()).await, None);
        let early = start_fake(&facts_running(&["sh", "-c", "echo listening http://127.0.0.1:1; echo out of memory >&2; exit 7"]), Duration::from_secs(10)).await.unwrap();
        tokio::time::sleep(Duration::from_millis(300)).await;
        let said = early.stopped(&SecretValues::default()).await.unwrap();
        assert!(said.starts_with("the fake exited (status 7) before the kit was done with it; it said:\n"), "{said}");
        assert!(said.contains("out of memory"), "{said}");
    }

    #[tokio::test]
    async fn what_a_fake_said_when_it_exited_early_does_not_quote_a_secret() {
        let early = start_fake(&facts_running(&["sh", "-c", "echo listening http://127.0.0.1:1; echo authorization: Bearer kit-key-not-real >&2; exit 7"]), Duration::from_secs(10)).await.unwrap();
        tokio::time::sleep(Duration::from_millis(300)).await;
        let hidden = SecretValues::of(&[("api_key".to_string(), "kit-key-not-real".to_string())], &[]);
        let said = early.stopped(&hidden).await.unwrap();
        assert!(said.contains("authorization: Bearer <hidden>"), "{said}");
        assert!(!said.contains("kit-key-not-real"), "{said}");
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
        fake.stop(&SecretValues::default()).await;
    }

    #[tokio::test]
    async fn a_fake_that_prints_a_line_that_is_not_utf8_after_listening_stays_alive() {
        let fake = start_fake(&facts_running(&["sh", "-c", "echo listening http://127.0.0.1:1; sleep 0.2; printf '\\351\\n'; sleep 0.2; echo more; echo more >&2; sleep 30"]), Duration::from_secs(10)).await.unwrap();
        tokio::time::sleep(Duration::from_millis(800)).await;
        assert_eq!(fake.stopped(&SecretValues::default()).await, None, "the fake died after a line that is not UTF-8");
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
        fake.stop(&SecretValues::default()).await;
    }
}
