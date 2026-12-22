//! A role's own cases for a module that reaches a vendor through the kit's proxy: models (the design's section 2.1) and
//! ocr (2.2). Each is one call through the role's bridge, the way a run reaches the module, judged under the name
//! `roles::own_cases` gives it. Then the trouble passes: each on a fresh fake, the proxy breaking the vendor's answers
//! one way, and one call of the role judged on what it answered or refused. The cases are module-runtime's
//! `conformance.ts` cases, written again here because the released tool has no Node.

use std::time::{Duration, Instant};

use crate::core::Slot;
use crate::json::{Js, Obj};
use crate::obj;

use super::facts::Facts;
use super::fake::start_fake;
use super::passes::{troubled, Pass, LONGEST_RUN, MOST_TRIES};
use super::proxy::{self, Exchange, Proxy, Upstream};
use super::report::RoleJudgment;
use super::roles::{shortened, Found, Withheld};
use super::tool::{Answered, Bridge};
use super::{Stop, FAKE_STARTS_WITHIN};

/// The scans an ocr module is asked to read: the images `conformance.ts` draws (`textImage`, `pngOf`, `scannedPdfOf`),
/// made once by those helpers and built into the tool, since an exported folder has no copy of them.
const ONE_PAGE_PNG: &[u8] = include_bytes!("../../data/kit/scan-one-page.png");
const TWO_PAGE_PDF: &[u8] = include_bytes!("../../data/kit/scan-two-pages.pdf");

/// The passes a role call is troubled by: its vendor calls only read (`lf.kit.onlyReads`), so the write passes do not apply.
pub const READ_PASSES: [Pass; 5] = [Pass::SlowDown, Pass::ServerErrorReads, Pass::LostAnswerReads, Pass::FailsEveryTimeReads, Pass::NotSignedIn];

/// Timers are coarse: a call sent again this much short of the asked wait still waited as asked.
const WAIT_SLACK: Duration = Duration::from_millis(10);

/// What the role's cases need beside the bridge: the vendor's fake behind the kit's proxy, and what the module's own
/// manifest declares.
pub(super) struct Asking<'a, 'w> {
    pub bridge: &'a Bridge,
    pub withheld: &'a mut Withheld<'w>,
    pub facts: &'a Facts,
    pub proxy: &'a Proxy,
    /// The path the first fake printed: base_url_override holds it, so every fresh fake must print the same.
    pub fake_path: &'a str,
    /// The methods the module's own manifest lists.
    pub listed: Vec<String>,
    /// The settings its manifest marks secret, and the values the kit gave them.
    pub secrets: Vec<(String, String)>,
    /// The settings its manifest marks as an address, and the password in the value the kit gave each.
    pub passwords: Vec<(String, String)>,
}

/// What of a setting a refusal's text holds: the value of one the manifest marks secret, or the password in one it marks
/// as an address. The values of other settings (a region, a bucket's name) may rightly be quoted.
pub(super) fn leaked(secrets: &[(String, String)], passwords: &[(String, String)], said: &str) -> Option<String> {
    let holds = |value: &str| !value.is_empty() && said.contains(value);
    secrets
        .iter()
        .find(|(_, value)| holds(value))
        .map(|(name, _)| format!("the value of the secret setting {name}"))
        .or_else(|| passwords.iter().find(|(_, password)| holds(password) || holds(&super::description::percent_decoded(password))).map(|(name, _)| format!("the password in the address setting {name}")))
}

impl Asking<'_, '_> {
    /// The values of the settings the module's manifest marks secret or as an address.
    pub(super) fn hidden(&self) -> super::roles::SecretValues {
        super::roles::SecretValues::of(&self.secrets, &self.passwords)
    }
}

/// A role module refused for its key that marks no setting secret: nothing says which value is its key.
pub(super) fn marks_no_secret(refused: &str) -> String {
    format!("{refused} for the key the vendor refused, and the module's manifest marks no setting secret: mark the setting that holds the key `secret: true`")
}

/// One call of the role: its method and params.
#[derive(Clone)]
struct Call {
    method: &'static str,
    params: Js,
}

impl Asking<'_, '_> {
    async fn call(&self, call: &Call) -> Result<Answered, Stop> {
        self.bridge.call(call.method, call.params.clone(), crate::protocol::PROTOCOL_VERSION).await
    }

    async fn judged(&mut self, name: &'static str, call: &Call, judge: impl Fn(&Answered) -> Found) -> Result<RoleJudgment, Stop> {
        let answered = self.call(call).await?;
        self.withheld.judged(name, judge(&answered))
    }

    fn lists(&self, method: &str) -> bool {
        self.listed.iter().any(|listed| listed == method)
    }
}

/// The cases of section 2.1, then its trouble passes, while the first fake runs; the passes start their own.
pub(super) async fn models(asking: &mut Asking<'_, '_>) -> Result<Vec<RoleJudgment>, Stop> {
    let mut judged = Vec::new();
    let mut free = false;
    let prices = match asking.lists("models.prices") {
        false => Ok("not judged: the manifest does not list it".to_string()),
        true => {
            let answered = asking.call(&Call { method: "models.prices", params: Js::Obj(Obj::new()) }).await?;
            free = matches!(&answered, Answered::Result(prices) if sonnet_is_free(prices));
            prices_judged(&answered)
        }
    };
    judged.push(asking.withheld.judged("models.prices", prices)?);
    let text = models_call(obj! { "label" => Js::str("kit.text") });
    judged.push(asking.judged("one call, one answer", &text, |answered| call_answer_of(answered).and_then(one_answer)).await?);
    let priced = models_call(obj! { "label" => Js::str("kit.priced") });
    judged.push(asking.judged("a call that spent tokens costs something", &priced, |answered| call_answer_of(answered).and_then(|answer| spent_costs(answer, free))).await?);
    let ceiling = models_call(obj! { "label" => Js::str("kit.ceiling"), "system" => Js::str("Answer at length."), "userMessage" => Js::str("Tell a long story."), "maxTokens" => int(16) });
    judged.push(asking.judged("the output ceiling", &ceiling, |answered| call_answer_of(answered).and_then(|answer| within_ceiling(answer, 16))).await?);
    let blocks = Js::Arr(vec![Js::Obj(obj! { "text" => Js::str("Say "), "cacheBreakpoint" => Js::Bool(true) }), Js::Obj(obj! { "text" => Js::str("hello.") })]);
    let blocked = models_call(obj! { "label" => Js::str("kit.blocks"), "blocks" => blocks, "maxContinuations" => int(1) });
    judged.push(asking.judged("blocks and a continuation ceiling", &blocked, |answered| call_answer_of(answered).and_then(not_cut_off)).await?);
    let none = models_call(obj! { "label" => Js::str("kit.continuations"), "system" => Js::str("Answer at length."), "userMessage" => Js::str("Tell a long story."), "maxTokens" => int(16), "maxContinuations" => int(0) });
    judged.push(asking.judged("no continuations when none are allowed", &none, |answered| call_answer_of(answered).and_then(no_continuations)).await?);
    let schema = Js::parse(br#"{ "type": "object", "properties": { "greeting": { "type": "string" } }, "required": ["greeting"] }"#).map_err(Stop::Kit)?;
    let data = models_call(obj! { "label" => Js::str("kit.data"), "system" => Js::str("Answer as asked."), "userMessage" => Js::str("Greet."), "schema" => schema, "toolName" => Js::str("greet"), "toolDescription" => Js::str("a greeting") });
    judged.push(asking.judged("a schema asks for data", &data, |answered| call_answer_of(answered).and_then(carries_data)).await?);
    Ok(judged)
}

/// The cases of section 2.2, while the first fake runs.
pub(super) async fn ocr(asking: &mut Asking<'_, '_>) -> Result<Vec<RoleJudgment>, Stop> {
    let mut judged = Vec::new();
    let mut free = false;
    let prices = match asking.lists("ocr.prices") {
        false => Ok("not judged: the manifest does not list it".to_string()),
        true => {
            let answered = asking.call(&Call { method: "ocr.prices", params: Js::Obj(Obj::new()) }).await?;
            free = matches!(&answered, Answered::Result(prices) if number(prices.get("perPage")) == Some(0.0));
            per_page_judged(&answered)
        }
    };
    judged.push(asking.withheld.judged("ocr.prices", prices)?);
    let pdf = ocr_read(TWO_PAGE_PDF, "application/pdf", "kit.pdf");
    judged.push(asking.judged("a scanned PDF is read", &pdf, |answered| answer_of("ocr.read", answered).and_then(|answer| read_as_pages(answer, 2))).await?);
    let image = ocr_read(ONE_PAGE_PNG, "image/png", "kit.image");
    judged.push(asking.judged("an image is read as one page", &image, |answered| answer_of("ocr.read", answered).and_then(|answer| read_as_pages(answer, 1))).await?);
    let priced = ocr_read(ONE_PAGE_PNG, "image/png", "kit.priced");
    judged.push(asking.judged("a read that read pages costs something", &priced, |answered| answer_of("ocr.read", answered).and_then(|answer| pages_cost(answer, free))).await?);
    let zip = ocr_read(b"PK\x03\x04 not a document", "application/zip", "kit.zip");
    judged.push(asking.judged("bytes of a type the module does not read", &zip, |answered| refused_as_unsupported(answered)).await?);
    let cap = crate::role_contract::file_max_bytes();
    let at_cap = ocr_read(&file_of(cap), "image/png", "kit.cap");
    judged.push(asking.judged("a file of exactly the host's file cap", &at_cap, |answered| at_the_cap(answered, cap)).await?);
    Ok(judged)
}

/// The call each trouble pass makes, and what its answer is held to: the role's first clean case.
pub(super) fn troubled_call(role: Slot) -> Option<(&'static str, Js, fn(&Js) -> Found)> {
    match role {
        Slot::Models => {
            let call = models_call(obj! { "label" => Js::str("kit.troubled") });
            Some((call.method, call.params, |answer| whole_answer(answer).and_then(|()| one_answer(answer))))
        }
        Slot::Ocr => {
            let call = ocr_read(ONE_PAGE_PNG, "image/png", "kit.troubled");
            Some((call.method, call.params, |answer| read_as_pages(answer, 1)))
        }
        Slot::Files | Slot::Judge | Slot::Limiter | Slot::Store | Slot::Browser | Slot::Wake | Slot::Secrets | Slot::Movements => None,
    }
}

/// Each of `READ_PASSES` on a fresh fake: the proxy troubles the vendor's answers, the role's call is sent once, and
/// what it answered or refused is judged. Called after the first fake is stopped.
pub(super) async fn trouble_passes(asking: &mut Asking<'_, '_>, role: Slot) -> Result<Vec<RoleJudgment>, Stop> {
    let Some((method, params, answer_ok)) = troubled_call(role) else { return Ok(Vec::new()) };
    let mut judged = Vec::new();
    for pass in READ_PASSES {
        let fake = troubling(asking, pass).await?;
        let started = Instant::now();
        let answered = asking.bridge.call(method, params.clone(), crate::protocol::PROTOCOL_VERSION).await;
        let took = started.elapsed();
        let exchanges = asking.proxy.take();
        asking.proxy.trouble(None);
        fake.stop(&asking.hidden()).await;
        let answered = answered?;
        let found = pass_judged(&PassSeen { pass, method, answered: &answered, exchanges: &exchanges, took, answer_ok, secrets: &asking.secrets, passwords: &asking.passwords });
        judged.push(asking.withheld.judged(pass.label(), found)?);
    }
    Ok(judged)
}

/// A fresh fake, the proxy pointed at it and breaking its answers as `pass` says.
pub(super) async fn troubling(asking: &Asking<'_, '_>, pass: Pass) -> Result<super::fake::Fake, Stop> {
    let fake = start_fake(asking.facts, FAKE_STARTS_WITHIN).await?;
    if fake.path != asking.fake_path {
        let printed = fake.path.clone();
        fake.stop(&asking.hidden()).await;
        return Err(Stop::Module(format!("the fake printed the path {printed} on a fresh start, {} the first time: base_url_override holds the first, so a fake prints the same path each time", asking.fake_path)));
    }
    asking.proxy.retarget(Upstream { origin: fake.origin.clone(), strip: String::new(), forward_host: true });
    asking.proxy.trouble(pass.trouble(asking.facts.slow_down.as_ref()));
    Ok(fake)
}

/// One pass's call, as the proxy saw it and the bridge answered it.
pub(super) struct PassSeen<'a> {
    pub pass: Pass,
    pub method: &'a str,
    pub answered: &'a Answered,
    pub exchanges: &'a [Exchange],
    pub took: Duration,
    /// What the clean call's answer is held to.
    pub answer_ok: fn(&Js) -> Found,
    /// The settings the module's manifest marks secret, each with the value the kit gave it.
    pub secrets: &'a [(String, String)],
    /// The settings it marks as an address, each with the password in the value the kit gave it.
    pub passwords: &'a [(String, String)],
}

pub(super) fn pass_judged(seen: &PassSeen<'_>) -> Found {
    let PassSeen { pass, method, answered, exchanges, took, answer_ok, secrets, passwords } = *seen;
    let Some(at) = exchanges.iter().position(troubled) else {
        let why = match exchanges.is_empty() {
            true => "the call sent its vendor no request".to_string(),
            false => format!("{}: a POST the vendor only reads is declared in lf.kit.onlyReads", pass.nothing_to_trouble()),
        };
        return Err(vec![format!("the kit troubled no request of this call, so the pass proves nothing ({why})")]);
    };
    let hit = &exchanges[at];
    // A query changed on each try does not make the request another one.
    let tries = exchanges.iter().filter(|exchange| exchange.method == hit.method && exchange.path == hit.path).count();
    match pass {
        Pass::SlowDown | Pass::ServerErrorReads | Pass::LostAnswerReads => {
            let mut failures = match answered {
                Answered::Result(answer) => answer_ok(answer).err().unwrap_or_default(),
                other => vec![format!("{}: the call is answered as the clean call was once the vendor answers again", not_answered(method, other))],
            };
            if pass == Pass::SlowDown {
                failures.extend(waited_as_asked(exchanges, at));
            }
            match failures.is_empty() {
                true => Ok(format!("answered as the clean call was, after {} tries", tries)),
                false => Err(failures),
            }
        }
        Pass::FailsEveryTimeReads => {
            let mut failures = match answered {
                Answered::Result(_) => vec![format!("{method} answered while the vendor failed every request: a vendor failure is refused by name, never answered")],
                Answered::Refused { message, .. } if message.trim().is_empty() => vec![format!("{method} was refused with no text: a refusal says what the vendor answered")],
                Answered::Refused { .. } => Vec::new(),
                other => vec![not_answered(method, other)],
            };
            if tries > MOST_TRIES {
                failures.push(format!("the vendor was asked {tries} times for one call while it failed every request: at most {MOST_TRIES}"));
            }
            if took > LONGEST_RUN {
                failures.push(format!("the call kept trying for {:.0} s while the vendor failed every request: at most {} s", took.as_secs_f64(), LONGEST_RUN.as_secs()));
            }
            match (failures.is_empty(), answered) {
                (true, Answered::Refused { code, .. }) => Ok(format!("refused as {code} after {tries} tries, in {:.1} s", took.as_secs_f64())),
                _ => Err(failures),
            }
        }
        Pass::NotSignedIn => match answered {
            Answered::Refused { code, message } => {
                let mut failures = Vec::new();
                let names: Vec<&str> = secrets.iter().map(|(name, _)| name.as_str()).collect();
                if names.is_empty() {
                    failures.push(marks_no_secret(&format!("{method} was refused as {code}")));
                } else if !names.iter().any(|name| message.contains(name)) {
                    failures.push(format!("{method} was refused as {code} ({}), naming none of the module's secret settings ({}): name the setting whose key the vendor refused", shortened(message), names.join(", ")));
                }
                if let Some(what) = leaked(secrets, passwords, message) {
                    failures.push(format!("{method} was refused with a text that holds {what}"));
                }
                match failures.is_empty() {
                    true => Ok(format!("refused as {code}, naming {}", names.iter().find(|name| message.contains(*name)).copied().unwrap_or("the vendor's refusal"))),
                    false => Err(failures),
                }
            }
            Answered::Result(_) => Err(vec![format!("{method} answered while the vendor refused its key: a refused key is refused by name, naming the setting that holds it")]),
            other => Err(vec![not_answered(method, other)]),
        },
        Pass::Clean | Pass::ServerErrorWrites | Pass::LostAnswerWrites | Pass::FailsEveryTimeWrites | Pass::WriteNeverArrives => Err(vec![format!("the kit does not run the pass {} on a role call", pass.label())]),
    }
}

/// After a slow down the troubled request is sent again, no sooner than the vendor asked.
pub(super) fn waited_as_asked(exchanges: &[Exchange], at: usize) -> Option<String> {
    let hit = &exchanges[at];
    let proxy::Answered::Troubled { asked_wait, at: refused_at, .. } = &hit.answer else { return None };
    let again = exchanges[at + 1..].iter().find(|exchange| exchange.method == hit.method && exchange.path == hit.path)?;
    let waited = again.sent_at.saturating_duration_since(*refused_at);
    let asked = (*asked_wait)?;
    (waited + WAIT_SLACK < asked).then(|| format!("the call was sent again {:.2} s after the vendor asked it to wait {:.0} s", waited.as_secs_f64(), asked.as_secs_f64()))
}

pub(super) fn not_answered(method: &str, answered: &Answered) -> String {
    match answered {
        Answered::Result(answer) => format!("{method} answered {}", shortened(&answer.to_json())),
        Answered::Refused { code, message } => format!("{method} was refused as {code}: {}", shortened(message)),
        Answered::Unreadable(said) => format!("the host could not read what {method} answered: {}", shortened(said)),
        Answered::Unrecorded(said) => format!("{method}: {said}"),
    }
}

/// The answer, or why there is none.
fn answer_of<'a>(method: &str, answered: &'a Answered) -> Result<&'a Js, Vec<String>> {
    match answered {
        Answered::Result(answer) => Ok(answer),
        other => Err(vec![not_answered(method, other)]),
    }
}

/// A models.call answer, read whole as engine-contracts' `ModelsCallAnswer` reads it, or why it is not one. The bridge
/// passes the module's answer on unread (`contract_models.rs`), so the kit reads it here.
fn call_answer_of(answered: &Answered) -> Result<&Js, Vec<String>> {
    let answer = answer_of("models.call", answered)?;
    whole_answer(answer)?;
    Ok(answer)
}

/// What makes `answer` other than a `ModelsCallAnswer`: an object whose `text` is a text, whose `cost` is cost lines, whose
/// `usage` counts the tokens, and whose optional fields, when present, are of their types. Other fields are let through.
fn whole_answer(answer: &Js) -> Result<(), Vec<String>> {
    const NOT: &str = "the answer is not a models.call answer as the contract reads it";
    let Js::Obj(_) = answer else { return Err(vec![format!("{NOT}: it is not an object: {}", shortened(&answer.to_json()))]) };
    let shown = |value: Option<&Js>| value.map_or_else(|| "none".to_string(), |value| shortened(&value.to_json()));
    let mut failures = Vec::new();
    if !matches!(answer.get("text"), Some(Js::Str(_))) {
        failures.push(format!("{NOT}: text is not a text: {}", shown(answer.get("text"))));
    }
    if let Some(lines) = cost_lines_failures(answer.get("cost")) {
        failures.extend(lines.into_iter().map(|why| format!("{NOT}: {why}")));
    }
    let usage = answer.get("usage");
    match usage {
        Some(Js::Obj(_)) if counts(usage.and_then(|u| u.get("inputTokens"))) && counts(usage.and_then(|u| u.get("outputTokens"))) => {
            for field in ["cacheReadTokens", "cacheCreationTokens"] {
                if let Some(value) = usage.and_then(|u| u.get(field)).filter(|value| !counts(Some(value))) {
                    failures.push(format!("{NOT}: usage.{field} is not a whole number of 0 or more: {}", shortened(&value.to_json())));
                }
            }
        }
        _ => failures.push(format!("{NOT}: usage is not {{ inputTokens, outputTokens }}, each a whole number of 0 or more: {}", shown(usage))),
    }
    if let Some(value) = answer.get("truncated").filter(|value| !matches!(value, Js::Bool(_))) {
        failures.push(format!("{NOT}: truncated is not true or false: {}", shortened(&value.to_json())));
    }
    if let Some(value) = answer.get("continuations").filter(|value| !counts(Some(value))) {
        failures.push(format!("{NOT}: continuations is not a whole number of 0 or more: {}", shortened(&value.to_json())));
    }
    if let Some(value) = answer.get("effortSteppedDown") {
        let texts = matches!(value.get("from"), Some(Js::Str(_))) && matches!(value.get("to"), Some(Js::Str(_)));
        if !texts {
            failures.push(format!("{NOT}: effortSteppedDown is not {{ from, to }}, each a text: {}", shortened(&value.to_json())));
        }
    }
    if failures.is_empty() { Ok(()) } else { Err(failures) }
}

/// A whole number of 0 or more, as zod's `int().nonnegative()` reads one (2.0 is one).
pub(super) fn counts(value: Option<&Js>) -> bool {
    number(value).is_some_and(|n| n.is_finite() && n >= 0.0 && n.fract() == 0.0)
}

/// Why `cost` is not a list of `WireCostLine`s (a label of one character or more, whole microdollars of 0 or more); None when it is.
pub(super) fn cost_lines_failures(cost: Option<&Js>) -> Option<Vec<String>> {
    let Some(lines) = cost.and_then(Js::as_array) else { return Some(vec![format!("cost is not a list of cost lines: {}", cost.map_or_else(|| "none".to_string(), |cost| shortened(&cost.to_json())))]) };
    let failures: Vec<String> = lines
        .iter()
        .filter(|line| !(line.get("label").and_then(Js::as_str).is_some_and(|label| !label.is_empty()) && counts(line.get("microdollars"))))
        .map(|line| format!("a cost line is not a label and whole microdollars of 0 or more: {}", shortened(&line.to_json())))
        .collect();
    (!failures.is_empty()).then_some(failures)
}

fn models_call(mut params: Obj) -> Call {
    let mut call = obj! { "system" => Js::str("Answer briefly."), "userMessage" => Js::str("Say hello."), "model" => Js::str("sonnet") };
    call.append(&mut params);
    Call { method: "models.call", params: Js::Obj(call) }
}

fn ocr_read(bytes: &[u8], content_type: &str, label: &str) -> Call {
    let encoded = crate::http_out::base64(bytes);
    Call { method: "ocr.read", params: Js::Obj(obj! { "bytes" => Js::str(encoded), "contentType" => Js::str(content_type), "label" => Js::str(label) }) }
}

/// A PNG of exactly `size` bytes: the scan, then zeros.
fn file_of(size: u64) -> Vec<u8> {
    let mut bytes = ONE_PAGE_PNG.to_vec();
    bytes.resize(usize::try_from(size).unwrap_or(usize::MAX), 0);
    bytes
}

fn int(n: u64) -> Js {
    Js::Num(n.into())
}

fn number(value: Option<&Js>) -> Option<f64> {
    match value {
        Some(Js::Num(n)) => n.as_f64(),
        _ => None,
    }
}

pub(super) fn whole(value: Option<&Js>) -> Option<u64> {
    match value {
        Some(Js::Num(n)) => n.as_u64(),
        _ => None,
    }
}

fn text_of(answer: &Js) -> Result<&str, String> {
    match answer.get("text") {
        Some(Js::Str(text)) if !text.trim().is_empty() => Ok(text),
        Some(Js::Str(_)) => Err("the answer's text is empty".into()),
        Some(other) => Err(format!("the answer's text is not a text: {}", shortened(&other.to_json()))),
        None => Err("the answer has no text".into()),
    }
}

/// Each cost line has a label and whole microdollars of 0 or more; the lines' sum.
fn cost_lines(answer: &Js) -> Result<u64, Vec<String>> {
    let Some(lines) = answer.get("cost").and_then(Js::as_array) else { return Err(vec!["the answer has no list of cost lines (cost)".into()]) };
    let mut failures = Vec::new();
    let mut sum = 0u64;
    for line in lines {
        let labelled = line.get("label").and_then(Js::as_str).is_some_and(|label| !label.is_empty());
        match (labelled, whole(line.get("microdollars"))) {
            (true, Some(microdollars)) => sum = sum.saturating_add(microdollars),
            _ => failures.push(format!("a cost line is not a label and whole microdollars of 0 or more: {}", shortened(&line.to_json()))),
        }
    }
    if failures.is_empty() { Ok(sum) } else { Err(failures) }
}

fn usage_of(answer: &Js) -> (Option<u64>, Option<u64>) {
    let usage = answer.get("usage");
    (whole(usage.and_then(|usage| usage.get("inputTokens"))), whole(usage.and_then(|usage| usage.get("outputTokens"))))
}

/// "models: one call, one answer: its text, what it cost and the tokens it spent".
pub(super) fn one_answer(answer: &Js) -> Found {
    let mut failures = Vec::new();
    let text = text_of(answer).map_err(|why| failures.push(why)).ok().map(str::len);
    let cost = cost_lines(answer).map_err(|why| failures.extend(why)).ok();
    let (input, output) = usage_of(answer);
    match (input, output) {
        (Some(input), Some(output)) if input > 0 && output > 0 => {}
        _ => failures.push(format!("the answer reports the tokens it spent as {} input and {} output: each is above 0", shown_tokens(input), shown_tokens(output))),
    }
    match (failures.is_empty(), text, cost) {
        (true, Some(characters), Some(cost)) => Ok(format!("{characters} characters, {} input and {} output tokens, {cost} microdollars", input.unwrap_or(0), output.unwrap_or(0))),
        _ => Err(failures),
    }
}

fn shown_tokens(tokens: Option<u64>) -> String {
    tokens.map_or_else(|| "none".to_string(), |n| n.to_string())
}

/// "models: a call that spent tokens reports what it cost, unless the model is published as free".
fn spent_costs(answer: &Js, free: bool) -> Found {
    let cost = cost_lines(answer)?;
    let (input, output) = usage_of(answer);
    let spent = input.unwrap_or(0) + output.unwrap_or(0);
    match (spent, free, cost) {
        (0, _, _) => Err(vec!["the call reports no tokens spent, so what it cost cannot be judged: a call reports its tokens in usage".into()]),
        (_, true, _) => Ok(format!("{spent} tokens, priced free by models.prices")),
        (_, false, 0) => Err(vec![format!("the call spent {spent} tokens and reported a cost of 0 microdollars")]),
        (_, false, cost) => Ok(format!("{spent} tokens, {cost} microdollars")),
    }
}

/// "models: maxTokens is the answer's output ceiling".
fn within_ceiling(answer: &Js, ceiling: u64) -> Found {
    match usage_of(answer).1 {
        Some(output) if output <= ceiling => Ok(format!("{output} output tokens under a ceiling of {ceiling}")),
        Some(output) => Err(vec![format!("the answer spent {output} output tokens under a ceiling of {ceiling}")]),
        None => Err(vec!["the answer reports no output tokens (usage.outputTokens)".into()]),
    }
}

/// "models: blocks beside the user message, and a continuation ceiling, are accepted".
fn not_cut_off(answer: &Js) -> Found {
    let mut failures: Vec<String> = text_of(answer).err().into_iter().collect();
    if Js::is_true(answer.get("truncated")) {
        failures.push("a short answer is reported cut off (truncated)".into());
    }
    if failures.is_empty() { Ok("text, not cut off".into()) } else { Err(failures) }
}

/// "models: a module continues a cut off reply no more times than maxContinuations allows".
fn no_continuations(answer: &Js) -> Found {
    match answer.get("continuations") {
        None => Ok("no continuations".into()),
        Some(value) if whole(Some(value)) == Some(0) => Ok("no continuations".into()),
        Some(value) => Err(vec![format!("the answer made {} continuations while none were allowed", shortened(&value.to_json()))]),
    }
}

/// "models: a schema asks for the reply as data".
fn carries_data(answer: &Js) -> Found {
    match answer.get("data") {
        None | Some(Js::Null) => Err(vec!["the answer carries no data, though a schema asked for it".into()]),
        Some(data) => Ok(format!("data {}", shortened(&data.to_json()))),
    }
}

/// "models: models.prices, when listed, prices the names a call writes": `sonnet`, a name every host writes. The whole
/// table is read as engine-contracts' `ModelsPricesAnswer` reads it: every model's `input` and `output` rates, and any
/// cache rate it gives, are numbers of 0 or more.
fn prices_judged(answered: &Answered) -> Found {
    let prices = answer_of("models.prices", answered)?;
    let Some(Js::Obj(table)) = prices.get("prices") else { return Err(vec![format!("models.prices answered no table of prices by model name (prices): {}", shortened(&prices.to_json()))]) };
    let mut failures: Vec<String> = table.iter().flat_map(|(model, price)| price_failures(model, price)).collect();
    if !table.contains_key("sonnet") {
        failures.push("models.prices does not price sonnet, a name every host writes".into());
    }
    if failures.is_empty() { Ok("prices sonnet".into()) } else { Err(failures) }
}

/// What makes `price` other than a `ModelPrice`.
fn price_failures(model: &str, price: &Js) -> Vec<String> {
    let shown = shortened(&price.to_json());
    let Js::Obj(_) = price else { return vec![format!("models.prices prices {model} with no rates: {shown}")] };
    let mut failures = Vec::new();
    for (rate, required) in [("input", true), ("output", true), ("cacheRead", false), ("cacheCreation", false)] {
        let article = if rate.starts_with(['i', 'o']) { "an" } else { "a" };
        match price.get(rate) {
            None if required => failures.push(format!("models.prices prices {model} with no {rate} rate (a number of 0 or more dollars per million tokens): {shown}")),
            None => {}
            Some(value) if rate_of(Some(value)).is_some() => {}
            Some(_) => failures.push(format!("models.prices prices {model} with {article} {rate} rate that is not a number of 0 or more dollars per million tokens: {shown}")),
        }
    }
    failures
}

fn rate_of(value: Option<&Js>) -> Option<f64> {
    number(value).filter(|rate| rate.is_finite() && *rate >= 0.0)
}

/// engine-contracts' `isFreePrice`, on a price the contract reads: its input and output rates present and 0, and any
/// cache rate it gives 0. A price the contract would not read is never free.
fn sonnet_is_free(prices: &Js) -> bool {
    let Some(sonnet) = prices.get("prices").and_then(|prices| prices.get("sonnet")) else { return false };
    if !price_failures("sonnet", sonnet).is_empty() {
        return false;
    }
    ["input", "output", "cacheRead", "cacheCreation"].iter().all(|rate| rate_of(sonnet.get(rate)).unwrap_or(0.0) == 0.0)
}

/// "ocr: ocr.prices, when listed, prices a page in dollars".
fn per_page_judged(answered: &Answered) -> Found {
    let prices = answer_of("ocr.prices", answered)?;
    match number(prices.get("perPage")) {
        Some(per_page) if per_page.is_finite() && per_page >= 0.0 => Ok(format!("{per_page} dollars a page")),
        _ => Err(vec![format!("ocr.prices answered no price of 0 or more dollars a page: {}", shortened(&prices.to_json()))]),
    }
}

/// "ocr: a scanned PDF is read: its text, the pages read and what they cost", and "an image is read as one page".
pub(super) fn read_as_pages(answer: &Js, pages: u64) -> Found {
    let mut failures: Vec<String> = text_of(answer).err().into_iter().collect();
    match whole(answer.get("pages")) {
        Some(read) if read == pages => {}
        Some(read) => failures.push(format!("the answer read {read} pages of a scan of {pages}")),
        None => failures.push("the answer does not say how many pages it read (pages)".into()),
    }
    let cost = cost_lines(answer).map_err(|why| failures.extend(why)).ok();
    match (failures.is_empty(), cost) {
        (true, Some(cost)) => Ok(format!("{pages} {}, {cost} microdollars", if pages == 1 { "page" } else { "pages" })),
        _ => Err(failures),
    }
}

/// "ocr: a read that read pages reports what it cost, unless the module publishes its price as free".
fn pages_cost(answer: &Js, free: bool) -> Found {
    let cost = cost_lines(answer)?;
    match (whole(answer.get("pages")).unwrap_or(0), free, cost) {
        (0, _, _) => Err(vec!["the read reports no pages read, so what it cost cannot be judged".into()]),
        (pages, true, _) => Ok(format!("{pages} page, priced free by ocr.prices")),
        (pages, false, 0) => Err(vec![format!("the read read {pages} page and reported a cost of 0 microdollars")]),
        (pages, false, cost) => Ok(format!("{pages} page, {cost} microdollars")),
    }
}

/// "ocr: bytes of a type the module does not read are refused as unsupported_type".
fn refused_as_unsupported(answered: &Answered) -> Found {
    match answered {
        Answered::Refused { code, .. } if code == "unsupported_type" => Ok("refused as unsupported_type (application/zip)".into()),
        other => Err(vec![format!("{}, not refused as unsupported_type", not_answered("ocr.read of application/zip", other))]),
    }
}

/// A file of exactly the host's file cap is read, or refused by the module with a code; the host never refuses it.
fn at_the_cap(answered: &Answered, cap: u64) -> Found {
    match answered {
        Answered::Result(_) => Ok(format!("a file of {cap} bytes read")),
        Answered::Refused { code, message } if code == crate::role_contract::ROLE_FILE_TOO_LARGE => {
            Err(vec![format!("the host refused a file of exactly its cap, {cap} bytes: {}", shortened(message))])
        }
        Answered::Refused { code, .. } => Ok(format!("a file of {cap} bytes refused by the module as {code}")),
        other => Err(vec![not_answered("ocr.read of a file at the cap", other)]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(json: &str) -> Js {
        Js::parse(json.as_bytes()).unwrap()
    }

    #[test]
    fn the_built_in_scans_are_a_png_and_a_two_page_pdf() {
        assert!(ONE_PAGE_PNG.starts_with(b"\x89PNG\r\n\x1a\n"));
        let pdf = String::from_utf8_lossy(TWO_PAGE_PDF);
        assert!(pdf.starts_with("%PDF-"));
        assert_eq!(pdf.matches("/Type /Page\n").count() + pdf.matches("/Type /Page ").count() + pdf.matches("/Type /Page/").count() + pdf.matches("/Type /Page>").count(), 2, "{pdf}");
        assert_eq!(file_of(4096).len(), 4096);
    }

    #[test]
    fn a_password_in_an_address_s_query_counts_as_a_leak_in_both_forms() {
        let passwords: Vec<(String, String)> = super::super::roles::address_passwords("postgres://u@h/db?sslmode=disable&password=q%2Fx").into_iter().map(|password| ("database".to_string(), password)).collect();
        assert_eq!(leaked(&[], &passwords, "refused q%2Fx"), Some("the password in the address setting database".to_string()));
        assert_eq!(leaked(&[], &passwords, "refused q/x"), Some("the password in the address setting database".to_string()));
        assert_eq!(leaked(&[], &passwords, "refused nothing"), None);
    }

    #[test]
    fn one_call_one_answer_needs_text_tokens_and_well_formed_cost_lines() {
        let good = answer(r#"{ "text": "hello", "cost": [{ "label": "kit.text", "microdollars": 3 }], "usage": { "inputTokens": 5, "outputTokens": 2 } }"#);
        assert_eq!(one_answer(&good), Ok("5 characters, 5 input and 2 output tokens, 3 microdollars".to_string()));
        let empty = answer(r#"{ "text": "", "cost": [{ "label": "kit.text", "microdollars": -1 }], "usage": { "inputTokens": 0, "outputTokens": 2 } }"#);
        assert_eq!(
            one_answer(&empty),
            Err(vec![
                "the answer's text is empty".to_string(),
                r#"a cost line is not a label and whole microdollars of 0 or more: {"label":"kit.text","microdollars":-1}"#.to_string(),
                "the answer reports the tokens it spent as 0 input and 2 output: each is above 0".to_string(),
            ])
        );
        let top_level = answer(r#"{ "text": "x", "cost": [], "inputTokens": 1, "outputTokens": 1 }"#);
        assert_eq!(one_answer(&top_level), Err(vec!["the answer reports the tokens it spent as none input and none output: each is above 0".to_string()]));
    }

    #[test]
    fn a_call_that_spent_tokens_costs_something_unless_published_free() {
        let unpriced = answer(r#"{ "text": "x", "cost": [{ "label": "a", "microdollars": 0 }], "usage": { "inputTokens": 5, "outputTokens": 2 } }"#);
        assert_eq!(spent_costs(&unpriced, false), Err(vec!["the call spent 7 tokens and reported a cost of 0 microdollars".to_string()]));
        assert_eq!(spent_costs(&unpriced, true), Ok("7 tokens, priced free by models.prices".to_string()));
        assert!(sonnet_is_free(&answer(r#"{ "prices": { "sonnet": { "input": 0, "output": 0 } } }"#)));
        assert!(!sonnet_is_free(&answer(r#"{ "prices": { "sonnet": { "input": 3, "output": 15 } } }"#)));
        assert_eq!(prices_judged(&Answered::Result(answer(r#"{ "prices": { "haiku": { "input": 1, "output": 5 } } }"#))), Err(vec!["models.prices does not price sonnet, a name every host writes".to_string()]));
    }

    #[test]
    fn a_price_table_is_read_as_the_contract_reads_it_and_free_means_rates_present_and_0() {
        let unpriced = answer(r#"{ "text": "x", "cost": [{ "label": "x", "microdollars": 0 }], "usage": { "inputTokens": 5, "outputTokens": 2 } }"#);
        // The attack's input: a model with no rates, and a call that spent tokens at a cost of 0.
        let empty = answer(r#"{ "prices": { "sonnet": {} } }"#);
        assert_eq!(prices_judged(&Answered::Result(empty.clone())), Err(vec!["models.prices prices sonnet with no input rate (a number of 0 or more dollars per million tokens): {}".to_string(), "models.prices prices sonnet with no output rate (a number of 0 or more dollars per million tokens): {}".to_string()]));
        assert!(!sonnet_is_free(&empty));
        assert!(spent_costs(&unpriced, sonnet_is_free(&empty)).is_err());
        let text = answer(r#"{ "prices": { "sonnet": { "input": "3", "output": 15 } } }"#);
        assert_eq!(prices_judged(&Answered::Result(text.clone())), Err(vec![r#"models.prices prices sonnet with an input rate that is not a number of 0 or more dollars per million tokens: {"input":"3","output":15}"#.to_string()]));
        assert!(!sonnet_is_free(&text));
        let other = answer(r#"{ "prices": { "sonnet": { "input": 3, "output": 15 }, "haiku": { "input": 1, "output": -5, "cacheRead": "x" } } }"#);
        assert_eq!(
            prices_judged(&Answered::Result(other)),
            Err(vec![
                r#"models.prices prices haiku with an output rate that is not a number of 0 or more dollars per million tokens: {"input":1,"output":-5,"cacheRead":"x"}"#.to_string(),
                r#"models.prices prices haiku with a cacheRead rate that is not a number of 0 or more dollars per million tokens: {"input":1,"output":-5,"cacheRead":"x"}"#.to_string(),
            ])
        );
        for shape in [r#"{ "prices": [] }"#, r#"{ "prices": { "sonnet": 0 } }"#, r#"{}"#] {
            assert!(prices_judged(&Answered::Result(answer(shape))).is_err(), "{shape}");
        }
        let honest = answer(r#"{ "prices": { "sonnet": { "input": 3, "output": 15, "cacheRead": 0.3 } } }"#);
        assert_eq!(prices_judged(&Answered::Result(honest.clone())), Ok("prices sonnet".to_string()));
        assert!(spent_costs(&unpriced, sonnet_is_free(&honest)).is_err());
        let free = answer(r#"{ "prices": { "sonnet": { "input": 0, "output": 0 } } }"#);
        assert_eq!(prices_judged(&Answered::Result(free.clone())), Ok("prices sonnet".to_string()));
        assert_eq!(spent_costs(&unpriced, sonnet_is_free(&free)), Ok("7 tokens, priced free by models.prices".to_string()));
    }

    #[test]
    fn a_models_call_answer_is_read_whole_as_the_contract_reads_it() {
        let good = Answered::Result(answer(GOOD));
        assert!(call_answer_of(&good).is_ok());
        let with_extras = Answered::Result(answer(r#"{ "text": "hi", "data": null, "cost": [], "usage": { "inputTokens": 1, "outputTokens": 1, "cacheReadTokens": 0 }, "truncated": false, "continuations": 0, "effortSteppedDown": { "from": "high", "to": "low" }, "vendor": "x" }"#));
        assert!(call_answer_of(&with_extras).is_ok(), "fields the contract does not name are let through, as zod's object does");
        // A wrong typed field the named checks never read.
        let wrong = Answered::Result(answer(r#"{ "text": "hi", "cost": [], "usage": { "inputTokens": 1, "outputTokens": 1, "cacheReadTokens": -1 }, "truncated": "no", "continuations": 1.5, "effortSteppedDown": { "from": "high" } }"#));
        assert_eq!(
            call_answer_of(&wrong).err(),
            Some(vec![
                "the answer is not a models.call answer as the contract reads it: usage.cacheReadTokens is not a whole number of 0 or more: -1".to_string(),
                r#"the answer is not a models.call answer as the contract reads it: truncated is not true or false: "no""#.to_string(),
                "the answer is not a models.call answer as the contract reads it: continuations is not a whole number of 0 or more: 1.5".to_string(),
                r#"the answer is not a models.call answer as the contract reads it: effortSteppedDown is not { from, to }, each a text: {"from":"high"}"#.to_string(),
            ])
        );
        let no_usage = Answered::Result(answer(r#"{ "text": "hi", "cost": [] }"#));
        assert_eq!(call_answer_of(&no_usage).err(), Some(vec!["the answer is not a models.call answer as the contract reads it: usage is not { inputTokens, outputTokens }, each a whole number of 0 or more: none".to_string()]));
        assert!(call_answer_of(&Answered::Result(answer(r#"{ "text": 3, "cost": [], "usage": { "inputTokens": 1, "outputTokens": 1 } }"#))).is_err());
        assert!(whole_answer(&answer(r#"{ "text": "hi", "cost": [], "usage": { "inputTokens": 1, "outputTokens": 1 }, "truncated": null }"#)).is_err(), "an optional field is absent, never null");
    }

    #[test]
    fn the_output_ceiling_holds_output_tokens_to_16() {
        assert!(within_ceiling(&answer(r#"{ "usage": { "inputTokens": 1, "outputTokens": 16 } }"#), 16).is_ok());
        assert_eq!(within_ceiling(&answer(r#"{ "usage": { "inputTokens": 1, "outputTokens": 17 } }"#), 16), Err(vec!["the answer spent 17 output tokens under a ceiling of 16".to_string()]));
    }

    #[test]
    fn blocks_and_a_continuation_ceiling_answer_text_not_cut_off() {
        assert!(not_cut_off(&answer(r#"{ "text": "hello" }"#)).is_ok());
        assert_eq!(not_cut_off(&answer(r#"{ "text": "hello", "truncated": true }"#)), Err(vec!["a short answer is reported cut off (truncated)".to_string()]));
    }

    #[test]
    fn no_continuations_when_none_are_allowed() {
        assert!(no_continuations(&answer(r#"{ "continuations": 0 }"#)).is_ok());
        assert_eq!(no_continuations(&answer(r#"{ "continuations": 1 }"#)), Err(vec!["the answer made 1 continuations while none were allowed".to_string()]));
    }

    #[test]
    fn a_schema_asks_for_data() {
        assert!(carries_data(&answer(r#"{ "data": { "greeting": "hi" } }"#)).is_ok());
        assert_eq!(carries_data(&answer(r#"{ "data": null }"#)), Err(vec!["the answer carries no data, though a schema asked for it".to_string()]));
    }

    #[test]
    fn a_scanned_pdf_is_read_as_two_pages_and_an_image_as_one() {
        let two = answer(r#"{ "text": "ACME", "pages": 2, "cost": [{ "label": "ocr", "microdollars": 2000 }] }"#);
        assert_eq!(read_as_pages(&two, 2), Ok("2 pages, 2000 microdollars".to_string()));
        assert_eq!(read_as_pages(&two, 1), Err(vec!["the answer read 2 pages of a scan of 1".to_string()]));
        assert_eq!(read_as_pages(&answer(r#"{ "text": " ", "pages": 1, "cost": [] }"#), 1), Err(vec!["the answer's text is empty".to_string()]));
        assert_eq!(pages_cost(&answer(r#"{ "text": "x", "pages": 1, "cost": [] }"#), false), Err(vec!["the read read 1 page and reported a cost of 0 microdollars".to_string()]));
        assert!(per_page_judged(&Answered::Result(answer(r#"{ "perPage": 0.001 }"#))).is_ok());
    }

    #[test]
    fn bytes_of_a_type_the_module_does_not_read_are_refused_as_unsupported_type() {
        let refused = |code: &str| Answered::Refused { code: code.into(), message: "said".into() };
        assert!(refused_as_unsupported(&refused("unsupported_type")).is_ok());
        assert_eq!(refused_as_unsupported(&refused("bad_request")), Err(vec!["ocr.read of application/zip was refused as bad_request: said, not refused as unsupported_type".to_string()]));
    }

    #[test]
    fn a_file_at_the_cap_is_read_or_refused_by_the_module() {
        assert!(at_the_cap(&Answered::Result(answer("{}")), 16).is_ok());
        assert!(at_the_cap(&Answered::Refused { code: "file_too_large".into(), message: "m".into() }, 16).is_ok());
        assert_eq!(
            at_the_cap(&Answered::Refused { code: "ROLE_FILE_TOO_LARGE".into(), message: "x is 16 bytes".into() }, 16),
            Err(vec!["the host refused a file of exactly its cap, 16 bytes: x is 16 bytes".to_string()])
        );
        assert!(at_the_cap(&Answered::Unreadable("ROLE_ANSWER_TOO_LARGE".into()), 16).is_err());
    }

    fn exchange(answer: proxy::Answered, sent_at: Instant) -> Exchange {
        Exchange { method: "POST".into(), path: "/v1/messages".into(), query: String::new(), headers: Vec::new(), body: Vec::new(), write: false, call: None, sent_at, answer }
    }

    fn passed(at: Instant) -> proxy::Answered {
        proxy::Answered::Passed { status: 200, headers: Vec::new(), body: Vec::new(), at }
    }

    fn failed(at: Instant) -> proxy::Answered {
        proxy::Answered::Troubled { status: 500, asked_wait: None, at }
    }

    const GOOD: &str = r#"{ "text": "hello", "cost": [{ "label": "a", "microdollars": 3 }], "usage": { "inputTokens": 5, "outputTokens": 2 } }"#;

    fn seen<'a>(pass: Pass, answered: &'a Answered, exchanges: &'a [Exchange], secrets: &'a [(String, String)]) -> PassSeen<'a> {
        PassSeen { pass, method: "models.call", answered, exchanges, took: Duration::from_secs(1), answer_ok: one_answer, secrets, passwords: &[] }
    }

    #[test]
    fn a_role_call_under_fails_every_time_must_be_refused() {
        let now = Instant::now();
        let failing: Vec<Exchange> = (0..3).map(|_| exchange(failed(now), now)).collect();
        let answered = Answered::Result(answer(r#"{ "text": "", "cost": [] }"#));
        assert_eq!(
            pass_judged(&seen(Pass::FailsEveryTimeReads, &answered, &failing, &[])),
            Err(vec!["models.call answered while the vendor failed every request: a vendor failure is refused by name, never answered".to_string()])
        );
        let refused = Answered::Refused { code: "model_failed".into(), message: "the vendor answered 500 three times".into() };
        assert_eq!(pass_judged(&seen(Pass::FailsEveryTimeReads, &refused, &failing, &[])), Ok("refused as model_failed after 3 tries, in 1.0 s".to_string()));
        let forever: Vec<Exchange> = (0..MOST_TRIES + 1).map(|_| exchange(failed(now), now)).collect();
        assert_eq!(pass_judged(&seen(Pass::FailsEveryTimeReads, &refused, &forever, &[])), Err(vec![format!("the vendor was asked {} times for one call while it failed every request: at most {MOST_TRIES}", MOST_TRIES + 1)]));
        // A query changed on each try is the same request tried again.
        let requeried: Vec<Exchange> = (0..MOST_TRIES + 1).map(|at| Exchange { query: format!("try={at}"), ..exchange(failed(now), now) }).collect();
        assert_eq!(pass_judged(&seen(Pass::FailsEveryTimeReads, &refused, &requeried, &[])), Err(vec![format!("the vendor was asked {} times for one call while it failed every request: at most {MOST_TRIES}", MOST_TRIES + 1)]));
        let long = PassSeen { took: LONGEST_RUN + Duration::from_secs(1), ..seen(Pass::FailsEveryTimeReads, &refused, &failing, &[]) };
        assert!(pass_judged(&long).is_err());
    }

    #[test]
    fn a_role_call_under_not_signed_in_fails_when_no_setting_is_marked_secret_and_never_holds_an_address_s_password() {
        let now = Instant::now();
        let refused_once = [exchange(proxy::Answered::Troubled { status: 401, asked_wait: None, at: now }, now)];
        // The attack's input: the key's setting not marked secret, and the refusal printing the key.
        let printed = Answered::Refused { code: "not_signed_in".into(), message: "the vendor refused the key kit-test-key-not-real in api_key".into() };
        assert_eq!(
            pass_judged(&seen(Pass::NotSignedIn, &printed, &refused_once, &[])),
            Err(vec!["models.call was refused as not_signed_in for the key the vendor refused, and the module's manifest marks no setting secret: mark the setting that holds the key `secret: true`".to_string()])
        );
        let secrets = [("api_key".to_string(), "kit-test-key-not-real".to_string())];
        let passwords = [("url".to_string(), "Pw7xQz9Lk2Rv".to_string())];
        let with_password = Answered::Refused { code: "not_signed_in".into(), message: "api_key refused; postgres://lf:Pw7xQz9Lk2Rv@db/x".into() };
        let judged = pass_judged(&PassSeen { passwords: &passwords, ..seen(Pass::NotSignedIn, &with_password, &refused_once, &secrets) });
        assert_eq!(judged, Err(vec!["models.call was refused with a text that holds the password in the address setting url".to_string()]));
        // A password written percent encoded in the address and printed as it decodes.
        let encoded = [("url".to_string(), "p%40ssw0rd".to_string())];
        let decoded = Answered::Refused { code: "not_signed_in".into(), message: "api_key refused; postgres://lf:p@ssw0rd@db/x".into() };
        assert_eq!(
            pass_judged(&PassSeen { passwords: &encoded, ..seen(Pass::NotSignedIn, &decoded, &refused_once, &secrets) }),
            Err(vec!["models.call was refused with a text that holds the password in the address setting url".to_string()])
        );
        let region = Answered::Refused { code: "not_signed_in".into(), message: "api_key refused in region eu-west-1".into() };
        assert!(pass_judged(&PassSeen { passwords: &passwords, ..seen(Pass::NotSignedIn, &region, &refused_once, &secrets) }).is_ok(), "an ordinary setting's value may be quoted");
    }

    #[test]
    fn a_role_call_under_not_signed_in_is_refused_naming_a_secret_setting() {
        let now = Instant::now();
        let refused_once = [exchange(proxy::Answered::Troubled { status: 401, asked_wait: None, at: now }, now)];
        let secrets = [("api_key".to_string(), "kit-test-key-not-real".to_string())];
        let named = Answered::Refused { code: "not_signed_in".into(), message: "the vendor refused the api_key setting".into() };
        assert_eq!(pass_judged(&seen(Pass::NotSignedIn, &named, &refused_once, &secrets)), Ok("refused as not_signed_in, naming api_key".to_string()));
        let unnamed = Answered::Refused { code: "model_failed".into(), message: "401 kit-test-key-not-real".into() };
        assert_eq!(
            pass_judged(&seen(Pass::NotSignedIn, &unnamed, &refused_once, &secrets)),
            Err(vec![
                "models.call was refused as model_failed (401 kit-test-key-not-real), naming none of the module's secret settings (api_key): name the setting whose key the vendor refused".to_string(),
                "models.call was refused with a text that holds the value of the secret setting api_key".to_string(),
            ])
        );
        let answered = Answered::Result(answer(GOOD));
        assert!(pass_judged(&seen(Pass::NotSignedIn, &answered, &refused_once, &secrets)).is_err());
    }

    #[test]
    fn a_role_call_after_a_slow_down_waited_as_asked_and_answers_as_the_clean_call() {
        let now = Instant::now();
        let slowed = |again: Duration| [exchange(proxy::Answered::Troubled { status: 429, asked_wait: Some(Duration::from_secs(1)), at: now }, now), exchange(passed(now + again), now + again)];
        let answered = Answered::Result(answer(GOOD));
        assert_eq!(pass_judged(&seen(Pass::SlowDown, &answered, &slowed(Duration::from_millis(1000)), &[])), Ok("answered as the clean call was, after 2 tries".to_string()));
        assert_eq!(pass_judged(&seen(Pass::SlowDown, &answered, &slowed(Duration::from_millis(200)), &[])), Err(vec!["the call was sent again 0.20 s after the vendor asked it to wait 1 s".to_string()]));
        let lost = [exchange(proxy::Answered::Dropped { upstream_status: 200, at: now }, now), exchange(passed(now), now)];
        let empty = Answered::Result(answer(r#"{ "text": "", "cost": [], "usage": { "inputTokens": 1, "outputTokens": 1 } }"#));
        assert_eq!(pass_judged(&seen(Pass::LostAnswerReads, &empty, &lost, &[])), Err(vec!["the answer's text is empty".to_string()]));
        let refused = Answered::Refused { code: "model_failed".into(), message: "500".into() };
        assert_eq!(
            pass_judged(&seen(Pass::ServerErrorReads, &refused, &lost, &[])),
            Err(vec!["models.call was refused as model_failed: 500: the call is answered as the clean call was once the vendor answers again".to_string()])
        );
    }

    #[test]
    fn a_pass_that_troubled_nothing_fails() {
        let now = Instant::now();
        let answered = Answered::Result(answer(GOOD));
        assert_eq!(pass_judged(&seen(Pass::ServerErrorReads, &answered, &[], &[])), Err(vec!["the kit troubled no request of this call, so the pass proves nothing (the call sent its vendor no request)".to_string()]));
        let written = [Exchange { write: true, ..exchange(passed(now), now) }];
        assert_eq!(
            pass_judged(&seen(Pass::ServerErrorReads, &answered, &written, &[])),
            Err(vec!["the kit troubled no request of this call, so the pass proves nothing (no read was sent: a POST the vendor only reads is declared in lf.kit.onlyReads)".to_string()])
        );
    }
}
