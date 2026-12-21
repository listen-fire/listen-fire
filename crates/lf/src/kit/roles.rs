//! A module that fills a role (`lf.role`): no program runs it, so the kit calls its role's methods one at a time, through the
//! tool's own bridge for the role (`listen-fire --contract-<role>-slot`), which reaches the module as a run reaches it, and judges
//! each answer. This file holds what every role module is judged on: its manifest, a method it does not have, an older protocol
//! and a bad request.

use crate::core::Slot;
use crate::json::{Js, Obj};
use crate::obj;

use super::facts::{role_reaches_a_vendor, Facts};
use super::fake::start_fake;
use super::proxy::{Proxy, Upstream};
use super::report::{Covered, Report, RestsOn, RoleJudged, RoleJudgment, Used};
use super::shapes::Shapes;
use super::tool::{Answered, Bridge, Tool};
use super::{classify_of, report_path, reported, vouched_by, KitOptions, Stop, FAKE_STARTS_WITHIN};

/// The methods a module that fills `role` offers, as its role's contract names them.
pub fn methods_of(role: Slot) -> &'static [&'static str] {
    match role {
        Slot::Models => &["models.call"],
        Slot::Ocr => &["ocr.read"],
        Slot::Files => &["files.put", "files.owns", "files.open", "files.delete"],
        Slot::Judge => &["judge.arbitrate"],
        Slot::Limiter => &["limiter.acquire", "limiter.release", "limiter.throttle"],
        Slot::Store | Slot::Browser | Slot::Wake | Slot::Secrets | Slot::Movements => &[],
    }
}

/// A request the role's contract calls bad, which the module refuses as `bad_request` before it spends anything: the method,
/// its params, and what is wrong with them. None for the limiter, whose bad requests are a table of their own.
fn bad_request(role: Slot) -> Option<(&'static str, Js, &'static str)> {
    let params = |pairs: Obj| Js::Obj(pairs);
    match role {
        Slot::Models => Some(("models.call", params(obj! { "label" => Js::str("kit.bad"), "userMessage" => Js::str("x") }), "no system prompt")),
        Slot::Ocr => Some(("ocr.read", params(obj! { "contentType" => Js::str("application/pdf"), "label" => Js::str("kit.bad") }), "no bytes")),
        Slot::Files => Some(("files.put", params(obj! { "tenant" => Js::str("kit"), "name" => Js::str("a.txt"), "contentType" => Js::str("text/plain") }), "no bytes")),
        Slot::Judge => {
            let question = Js::parse(JUDGE_QUESTION.as_bytes()).ok()?;
            let Js::Obj(mut question) = question else { return None };
            question.insert("candidates".into(), Js::str("c1"));
            Some(("judge.arbitrate", Js::Obj(question), "candidates that are not a list"))
        }
        Slot::Limiter | Slot::Store | Slot::Browser | Slot::Wake | Slot::Secrets | Slot::Movements => None,
    }
}

/// The question the judge slot's conformance cases ask (module-runtime `conformance.ts`).
const JUDGE_QUESTION: &str = r#"{ "asserted": { "name": "Acme" }, "candidates": [{ "recordType": "Company", "externalId": "c1", "data": { "name": "ACME Inc" } }, { "recordType": "Company", "externalId": "c2", "data": { "name": "Acme Ltd" } }], "recordType": "Company", "constraints": { "any": [{ "all": [{ "field": "name", "fuzzy": true }] }] }, "languageVersion": "0.12.0" }"#;

/// What this run leaves to the role's own cases, said in one line so a reader sees the run is not the whole of what a role is held to.
fn not_judged(role: Slot, facts: &Facts) -> String {
    let own = match role {
        Slot::Limiter => "the limiter's own cases, among them its 35 refused requests (limiter-buckets.json)".to_string(),
        Slot::Judge => format!("the judge's own cases, for which lf.kit.models declares {} {}", facts.models.len(), if facts.models.len() == 1 { "answer" } else { "answers" }),
        _ => "the role's own cases and the trouble passes".to_string(),
    };
    format!("the hosts the module reaches, and {own}: this listen-fire judges a module that fills the {} role only on what every module that fills a role must do", role.name())
}

/// The run: the kit's project with the module named under `core:` and connected, its bridge, and the judgments every role module meets.
pub(super) async fn tested(facts: &Facts, options: &KitOptions) -> Result<i32, Stop> {
    let role = facts.role.ok_or_else(|| Stop::Kit("the kit took a module that fills no role for one that does".into()))?;
    let base_url_override = crate::externals::BASE_URL_OVERRIDE_FIELD;
    if options.settings.iter().any(|(name, _)| name == base_url_override) {
        return Err(Stop::Kit(format!("--setting {base_url_override}: the kit gives a module that fills a role the address of its fake in {base_url_override} itself")));
    }
    let reaches_a_vendor = role_reaches_a_vendor(role).ok_or_else(|| Stop::Kit(format!("the kit does not test a module that fills the {} role", role.name())))?;
    let vendor = match reaches_a_vendor {
        true => {
            let fake = start_fake(facts, FAKE_STARTS_WITHIN).await?;
            let proxy = Proxy::start(Upstream { origin: fake.origin.clone(), strip: String::new(), forward_host: true }, classify_of(facts)).await.map_err(Stop::Kit)?;
            let base_url = format!("{}{}", proxy.url, fake.path);
            Some((fake, proxy, base_url))
        }
        false => None,
    };
    let tool = Tool::in_temp_project(facts)?;
    set_up(&tool, facts, &SetUp { role, base_url: vendor.as_ref().map(|(_, _, url)| url.as_str()), settings: &options.settings }).await?;
    let bridge = tool.bridge(role.name()).await?;
    let judgments = every_role_s(&bridge, role).await?;
    drop(bridge);

    let (rests_on, messages, used) = match vendor {
        Some((fake, proxy, base_url)) => {
            let exchanges = proxy.take();
            let traffic = super::proxy::Traffic { exchanges: exchanges.iter().collect(), fake_path: &fake.path, sign_in: &[] };
            let recorded = Shapes::read(&facts.folder)?;
            let (rests_on, messages) = vouched_by(facts, recorded.as_ref(), &traffic).await;
            fake.stop().await;
            (rests_on, messages, vec![Used { declared: "fake", label: base_url_override, says: format!("the kit's proxy, {base_url}") }])
        }
        None => (RestsOn::NoVendor, None, Vec::new()),
    };
    let coverage = Covered::Role(RoleJudged { role: role.name().to_string(), judgments, not_judged: not_judged(role, facts) });
    let written = crate::module_name::ModuleName { role: Some(role), ..crate::module_name::ModuleName::parse(&facts.module).map_err(|refusal| Stop::Kit(refusal.to_string()))? }.written();
    reported(Report { module: written, written_to: report_path(facts), rests_on, coverage, messages, passes: Vec::new(), delivered: Vec::new(), refused: Vec::new(), used }, options)
}

struct SetUp<'a> {
    role: Slot,
    /// The proxy, with the fake's path: given to the module as `base_url_override`. None for a role that reaches no vendor.
    base_url: Option<&'a str>,
    /// From the command line; each wins over the block's setting of the same name.
    settings: &'a [(String, String)],
}

/// `init`, the module named under lf.yaml's `core:`, then `connect <role>=<name>` with the block's settings and the kit's address.
async fn set_up(tool: &Tool, facts: &Facts, setting_up: &SetUp<'_>) -> Result<(), Stop> {
    let SetUp { role, base_url, settings } = *setting_up;
    tool.init().await?;
    let lf_yaml = tool.dir().join("lf.yaml");
    let yaml = std::fs::read_to_string(&lf_yaml).map_err(|e| Stop::Kit(format!("cannot read {}: {e}", lf_yaml.display())))?;
    let named = format!("{yaml}\ncore:\n  {}: \"{}\"\n", role.name(), facts.module);
    std::fs::write(&lf_yaml, named).map_err(|e| Stop::Kit(format!("cannot write {}: {e}", lf_yaml.display())))?;
    let written = format!("{}={}", role.name(), facts.module);
    let mut connect: Vec<String> = vec!["connect".into(), written, "--yes".into()];
    for (name, value) in &super::tool::settings_of(facts, settings) {
        connect.extend(["--setting".into(), format!("{name}={value}")]);
    }
    if let Some(base_url) = base_url {
        connect.extend(["--setting".into(), format!("{}={base_url}", crate::externals::BASE_URL_OVERRIDE_FIELD)]);
    }
    tool.must(&connect.iter().map(String::as_str).collect::<Vec<_>>(), &[]).await.map(|_| ())
}

/// Section 2.0 of the design: the manifest, a method the module does not have, an older protocol, and a bad request.
async fn every_role_s(bridge: &Bridge, role: Slot) -> Result<Vec<RoleJudgment>, Stop> {
    let mut judged = Vec::new();
    let manifest = bridge.call("manifest", Js::Obj(Obj::new()), crate::protocol::PROTOCOL_VERSION).await?;
    judged.push(RoleJudgment::of("manifest", manifest_judged(role, &manifest)));
    let unknown = format!("{}.noSuchMethod", role.name());
    let refused = bridge.call(&unknown, Js::Obj(Obj::new()), crate::protocol::PROTOCOL_VERSION).await?;
    judged.push(RoleJudgment::of("a method it does not have", refused_as(&unknown, "method_not_implemented", &refused)));
    let older = bridge.call("manifest", Js::Obj(Obj::new()), "1").await?;
    judged.push(RoleJudgment::of("an older protocol", refused_as("manifest under protocol 1", "protocol_version", &older)));
    if let Some((method, params, wrong)) = bad_request(role) {
        let answered = bridge.call(method, params, crate::protocol::PROTOCOL_VERSION).await?;
        judged.push(RoleJudgment::of("a bad request", refused_as(&format!("{method} with {wrong}"), "bad_request", &answered)));
    }
    Ok(judged)
}

/// What a judgment found: what it says when it passed, or each failure.
type Found = Result<String, Vec<String>>;

/// The manifest names the role and lists each of the role's methods.
fn manifest_judged(role: Slot, answered: &Answered) -> Found {
    let manifest = match answered {
        Answered::Result(manifest) => manifest,
        Answered::Refused { code, message } => return Err(vec![format!("manifest was refused as {code}: {message}")]),
        Answered::Unreadable(said) => return Err(vec![unreadable("manifest", said)]),
    };
    let role_name = role.name();
    let methods = methods_of(role);
    let listed: Vec<&str> = manifest.get("methods").and_then(Js::as_array).into_iter().flatten().filter_map(Js::as_str).collect();
    let mut failures = Vec::new();
    match manifest.get("slot").and_then(Js::as_str) {
        Some(slot) if slot == role_name => {}
        Some(slot) => failures.push(format!("the manifest names the {} role, not {role_name}", crate::installed::shown(slot))),
        None => failures.push(format!("the manifest names no role: it names {role_name} in slot")),
    }
    let missing: Vec<&str> = methods.iter().copied().filter(|method| !listed.contains(method)).collect();
    if !missing.is_empty() {
        failures.push(format!("the manifest does not list {}: it lists each method of the {role_name} role ({})", missing.join(", "), methods.join(", ")));
    }
    if failures.is_empty() { Ok(format!("names the {role_name} role and lists {}", methods.join(", "))) } else { Err(failures) }
}

/// `asked` was refused with `code`; an answer, or another code, fails, quoting what came back.
fn refused_as(asked: &str, code: &str, answered: &Answered) -> Found {
    match answered {
        Answered::Refused { code: came, .. } if came == code => Ok(format!("refused as {code} ({asked})")),
        Answered::Refused { code: came, message } => Err(vec![format!("{asked} was refused as {came} ({message}), not as {code}")]),
        Answered::Result(result) => Err(vec![format!("{asked} was answered ({}), not refused as {code}", shortened(&result.to_json()))]),
        Answered::Unreadable(said) => Err(vec![unreadable(asked, said)]),
    }
}

fn unreadable(asked: &str, said: &str) -> String {
    format!("the host could not read what {asked} answered: {}", shortened(said))
}

/// An answer quoted in a failure, at most 300 characters of it.
fn shortened(text: &str) -> String {
    let mut quoted: String = text.chars().take(300).collect();
    if quoted.len() < text.len() {
        quoted.push('…');
    }
    quoted
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest(slot: &str, methods: &[&str]) -> Answered {
        Answered::Result(Js::Obj(obj! { "slot" => Js::str(slot), "methods" => Js::Arr(methods.iter().map(|m| Js::str(*m)).collect()) }))
    }

    #[test]
    fn a_manifest_passes_when_it_names_the_role_and_lists_each_of_its_methods() {
        assert_eq!(manifest_judged(Slot::Models, &manifest("models", &["models.call"])), Ok("names the models role and lists models.call".to_string()));
        assert_eq!(
            manifest_judged(Slot::Files, &manifest("files", &["files.put", "files.open"])),
            Err(vec!["the manifest does not list files.owns, files.delete: it lists each method of the files role (files.put, files.owns, files.open, files.delete)".to_string()])
        );
        assert_eq!(manifest_judged(Slot::Models, &manifest("ocr", &["models.call"])), Err(vec!["the manifest names the ocr role, not models".to_string()]));
        assert_eq!(manifest_judged(Slot::Models, &Answered::Unreadable("500 boom".into())), Err(vec!["the host could not read what manifest answered: 500 boom".to_string()]));
    }

    #[test]
    fn a_call_to_be_refused_passes_only_on_its_code() {
        let refused = |code: &str| Answered::Refused { code: code.into(), message: "said".into() };
        assert_eq!(refused_as("models.noSuchMethod", "method_not_implemented", &refused("method_not_implemented")), Ok("refused as method_not_implemented (models.noSuchMethod)".to_string()));
        assert_eq!(refused_as("models.call with no system prompt", "bad_request", &refused("module_error")), Err(vec!["models.call with no system prompt was refused as module_error (said), not as bad_request".to_string()]));
        assert_eq!(
            refused_as("models.call with no system prompt", "bad_request", &Answered::Result(Js::Obj(obj! { "text" => Js::str("echo: x") }))),
            Err(vec![r#"models.call with no system prompt was answered ({"text":"echo: x"}), not refused as bad_request"#.to_string()])
        );
    }

    #[test]
    fn each_role_the_kit_tests_has_its_methods_and_each_but_the_limiter_a_bad_request() {
        for role in [Slot::Models, Slot::Ocr, Slot::Files, Slot::Judge, Slot::Limiter] {
            assert!(!methods_of(role).is_empty(), "{}", role.name());
            assert_eq!(bad_request(role).is_some(), role != Slot::Limiter, "{}", role.name());
        }
        let (_, question, _) = bad_request(Slot::Judge).unwrap();
        assert_eq!(question.get("candidates"), Some(&Js::str("c1")));
        assert_eq!(question.get("recordType"), Some(&Js::str("Company")));
    }
}
