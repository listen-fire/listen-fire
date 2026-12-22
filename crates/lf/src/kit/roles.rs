//! A module that fills a role (`lf.role`): no program runs it, so the kit calls its role's methods one at a time, through the
//! tool's own bridge for the role (`listen-fire --contract-<role>-slot`), which reaches the module as a run reaches it, and judges
//! each answer. This file holds what every role module is judged on: its manifest, a method it does not have, an older protocol
//! and a bad request, and, after every call, no request the host withheld (it lends the module only its override's origin here).
//! The bridge answers the first three itself for some roles, and the host's parser the fourth, so those four ask the module's
//! own `handle` (`Itself`): a judgment is made only of what the module answered.

use crate::core::Slot;
use crate::json::{Js, Obj};
use crate::obj;

use super::facts::{role_reaches_a_vendor, Facts};
use super::fake::start_fake;
use super::proxy::{Proxy, Upstream};
use super::report::{Covered, Report, RestsOn, RoleJudged, RoleJudgment, Used};
use super::shapes::Shapes;
use super::tool::{Answered, Tool};
use super::{classify_of, report_path, reported_hiding, vouched_by, KitOptions, Stop, FAKE_STARTS_WITHIN};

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
pub(super) const JUDGE_QUESTION: &str = r#"{ "asserted": { "name": "Acme" }, "candidates": [{ "recordType": "Company", "externalId": "c1", "data": { "name": "ACME Inc" } }, { "recordType": "Company", "externalId": "c2", "data": { "name": "Acme Ltd" } }], "recordType": "Company", "constraints": { "any": [{ "all": [{ "field": "name", "fuzzy": true }] }] }, "languageVersion": "0.12.0" }"#;

/// The judgments of section 2.0, which every role module meets (`every_role_s`), by the name each carries.
pub const GENERAL: [&str; 4] = ["manifest", "a method it does not have", "an older protocol", "a bad request"];

/// The judgments of `GENERAL` that `role` is not judged on, each with why; the run says each once. Every other one is required.
pub fn not_applicable(role: Slot) -> &'static [(&'static str, &'static str)] {
    match role {
        Slot::Limiter => &[("a bad request", "the limiter's bad requests are a required case of its own, the 35 refused requests")],
        Slot::Models | Slot::Ocr | Slot::Files | Slot::Judge | Slot::Store | Slot::Browser | Slot::Wake | Slot::Secrets | Slot::Movements => &[],
    }
}

/// Every case a module that fills `role` must pass to be listed, by the name its judgment carries: each judgment of
/// `GENERAL` that is not `not_applicable` to it, then the role's own (the design's sections 2.1 to 2.5). A case counts
/// as judged only when the run made a judgment of that name; while one is not, the run is no pass (`Report::exit_code`).
/// A task that builds a role's cases judges them under the names `own_cases` gives.
pub fn required_cases(role: Slot) -> Vec<&'static str> {
    let skipped = not_applicable(role);
    GENERAL.into_iter().filter(|name| !skipped.iter().any(|(skipped, _)| skipped == name)).chain(own_cases(role).iter().copied()).collect()
}

/// The cases of the design's sections 2.1 to 2.5 that `role` must pass, by the name its judgment carries.
fn own_cases(role: Slot) -> &'static [&'static str] {
    const VENDOR_PASSES: [&str; 5] = ["slow down", "server error on reads", "lost answer on reads", "fails every time on reads", "not signed in"];
    const MODELS: &[&str] = &[
        "one call, one answer",
        "a call that spent tokens costs something",
        "the output ceiling",
        "blocks and a continuation ceiling",
        "no continuations when none are allowed",
        "a schema asks for data",
        VENDOR_PASSES[0],
        VENDOR_PASSES[1],
        VENDOR_PASSES[2],
        VENDOR_PASSES[3],
        VENDOR_PASSES[4],
    ];
    const OCR: &[&str] = &[
        "a scanned PDF is read",
        "an image is read as one page",
        "a read that read pages costs something",
        "bytes of a type the module does not read",
        "a file of exactly the host's file cap",
        VENDOR_PASSES[0],
        VENDOR_PASSES[1],
        VENDOR_PASSES[2],
        VENDOR_PASSES[3],
        VENDOR_PASSES[4],
    ];
    const FILES: &[&str] = &[
        "a round trip of bytes",
        "a round trip at the cap",
        "a file never stored",
        "two files of one name",
        "a delete",
        "slow down",
        "server error on reads or writes",
        "lost answer on writes",
        "a put that never reaches the store",
        "fails every time on reads or writes",
        "not signed in",
    ];
    const JUDGE: &[&str] = &["a question is answered", "it asks through the host", "the models role fails every time", "the models role answers text the judge did not ask for"];
    const LIMITER: &[&str] = &super::limiter_cases::CASES;
    match role {
        Slot::Models => MODELS,
        Slot::Ocr => OCR,
        Slot::Files => FILES,
        Slot::Judge => JUDGE,
        Slot::Limiter => LIMITER,
        // Never reached (the kit refuses these roles first); a name no judgment carries, so a run of one is never a pass.
        Slot::Store | Slot::Browser | Slot::Wake | Slot::Secrets | Slot::Movements => &["a role the kit does not test"],
    }
}

/// The cases of `required` that no judgment of the run is named after.
pub fn not_judged(required: &[&'static str], judgments: &[RoleJudgment]) -> Vec<&'static str> {
    required.iter().copied().filter(|case| !judgments.iter().any(|judgment| judgment.name == *case)).collect()
}

/// The run: the kit's project with the module named under `core:` and connected, its bridge, and the judgments every role module meets.
/// Nothing it prints or writes quotes the value of a secret setting: what the module wrote is shown through `SecretValues::hide`.
pub(super) async fn tested(facts: &Facts, options: &KitOptions) -> Result<i32, Stop> {
    let mut hidden = SecretValues::default();
    run(facts, options, &mut hidden).await.map_err(|stop| hidden.hide_in_stop(stop))
}

/// `hidden` is filled as soon as the module's manifest says which settings are secret.
async fn run(facts: &Facts, options: &KitOptions, hidden: &mut SecretValues) -> Result<i32, Stop> {
    // Until the manifest says which settings are secret, every value given is hidden: an error before then may show any of them.
    *hidden = SecretValues::of_all_given(&super::tool::settings_of(facts, &options.settings));
    let role = facts.role.ok_or_else(|| Stop::Kit("the kit took a module that fills no role for one that does".into()))?;
    if role == Slot::Limiter {
        return super::limiter_cases::tested(facts, options).await;
    }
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
    let written = crate::module_name::ModuleName { role: Some(role), ..crate::module_name::ModuleName::parse(&facts.module).map_err(|refusal| Stop::Kit(refusal.to_string()))? }.written();
    let mut tool = Tool::in_temp_project(facts)?;
    tool.hiding_settings(super::tool::settings_of(facts, &options.settings).into_iter().map(|(name, _)| name).collect());
    prepared(&tool, facts, role).await?;
    let log = tool.dir().join(crate::externals::KIT_WITHHELD_LOG);
    let itself = Itself::load(facts, Lending { role, base_url: vendor.as_ref().map(|(_, _, url)| url.as_str()), settings: &options.settings, log: &log, relay: None })?;
    // Before connect, whose command line an error shows: from here only the settings the manifest marks secret are hidden in it.
    if let Answered::Result(manifest) = itself.ask_now("manifest", &Js::Obj(crate::json::Obj::new())).await {
        tool.hiding_settings(secret_names(Some(&manifest)));
        *hidden = SecretValues::of_manifest(Some(&manifest), &super::tool::settings_of(facts, &options.settings));
    }
    connected(&tool, facts, &SetUp { role, base_url: vendor.as_ref().map(|(_, _, url)| url.as_str()), settings: &options.settings }).await?;
    let bridge = tool.bridge(role.name()).await?;
    let mut withheld = Withheld { file: log.clone(), read: 0, module: &written, role, given_an_address: vendor.is_some() };
    let (mut judgments, manifest) = every_role_s(&itself, role, &mut withheld).await?;
    let lent = Used { declared: "reaches", label: "hosts lent", says: hosts_lent(role, vendor.is_some(), &facts.reaches) };

    let (rests_on, messages, used) = match vendor {
        Some((fake, proxy, base_url)) => {
            let fake_path = fake.path.clone();
            let listed = listed_of(manifest.as_ref());
            let given = super::tool::settings_of(facts, &options.settings);
            let (secrets, passwords) = (secrets_of(manifest.as_ref(), &given), passwords_of(manifest.as_ref(), &given));
            let mut asking = super::role_cases::Asking { bridge: &bridge, withheld: &mut withheld, facts, proxy: &proxy, fake_path: &fake_path, listed, secrets, passwords };
            judgments.extend(match role {
                Slot::Models => super::role_cases::models(&mut asking).await?,
                Slot::Ocr => super::role_cases::ocr(&mut asking).await?,
                Slot::Files => super::files_cases::files(&mut asking).await?,
                Slot::Judge | Slot::Limiter | Slot::Store | Slot::Browser | Slot::Wake | Slot::Secrets | Slot::Movements => Vec::new(),
            });
            // The clean calls' requests, which the vendor's description is checked against; each pass starts its own fake.
            let exchanges = proxy.take();
            fake.stop(hidden).await;
            judgments.extend(match role {
                Slot::Files => super::files_cases::trouble_passes(&mut asking).await?,
                Slot::Models | Slot::Ocr | Slot::Judge | Slot::Limiter | Slot::Store | Slot::Browser | Slot::Wake | Slot::Secrets | Slot::Movements => super::role_cases::trouble_passes(&mut asking, role).await?,
            });
            drop(bridge);
            let traffic = super::proxy::Traffic { exchanges: exchanges.iter().collect(), fake_path: &fake_path, sign_in: &[] };
            let recorded = Shapes::read(&facts.folder)?;
            let (rests_on, messages) = vouched_by(facts, recorded.as_ref(), &traffic).await;
            (rests_on, messages, vec![Used { declared: "fake", label: base_url_override, says: format!("the kit's proxy, {base_url}") }, lent])
        }
        None => {
            if role == Slot::Judge {
                let mut judging = super::judge_cases::Judging { bridge: &bridge, withheld: &mut withheld, dir: tool.dir(), declared: &facts.models };
                judgments.extend(super::judge_cases::judge(&mut judging).await?);
            }
            drop(bridge);
            let stand_in = (role == Slot::Judge).then(|| Used { declared: "models", label: "models role", says: stand_in_said(facts.models.len()) });
            (RestsOn::NoVendor, None, [lent].into_iter().chain(stand_in).collect())
        }
    };
    let coverage = Covered::Role(RoleJudged { role, judgments, left: None });
    reported_hiding(Report { module: written, written_to: report_path(facts), rests_on, coverage, messages, passes: Vec::new(), delivered: Vec::new(), refused: Vec::new(), used }, options, hidden)
}

pub(super) struct SetUp<'a> {
    pub role: Slot,
    /// The proxy, with the fake's path: given to the module as `base_url_override`. None for a role that reaches no vendor.
    pub base_url: Option<&'a str>,
    /// From the command line; each wins over the block's setting of the same name.
    pub settings: &'a [(String, String)],
}

/// `init`, the kit's file of withheld requests, and the module named under lf.yaml's `core:`.
pub(super) async fn prepared(tool: &Tool, facts: &Facts, role: Slot) -> Result<(), Stop> {
    tool.init().await?;
    // Made before the first command that loads the module, so a file that is not there later was removed, not never made.
    let log = tool.dir().join(crate::externals::KIT_WITHHELD_LOG);
    std::fs::write(&log, "").map_err(|e| Stop::Kit(format!("cannot write {}: {e}", log.display())))?;
    let lf_yaml = tool.dir().join("lf.yaml");
    let yaml = std::fs::read_to_string(&lf_yaml).map_err(|e| Stop::Kit(format!("cannot read {}: {e}", lf_yaml.display())))?;
    let mut named = format!("{yaml}\ncore:\n  {}: \"{}\"\n", role.name(), facts.module);
    // A judge asks the host's models role: in the kit's project, the kit's stand-in, made a module of the project.
    if role == Slot::Judge {
        super::stand_in::install(tool.dir(), &super::stand_in::Script::Answers(facts.models.clone())).map_err(Stop::Kit)?;
        named.push_str(&format!("  models: \"{}\"\n", super::stand_in::NAME));
    }
    std::fs::write(&lf_yaml, named).map_err(|e| Stop::Kit(format!("cannot write {}: {e}", lf_yaml.display())))
}

/// `connect <role>=<name>` with the block's settings, those of the command line, and the kit's address.
pub(super) async fn connected(tool: &Tool, facts: &Facts, setting_up: &SetUp<'_>) -> Result<(), Stop> {
    let SetUp { role, base_url, settings } = *setting_up;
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

/// Section 2.0 of the design: the manifest, a method the module does not have, an older protocol, and a bad request, each
/// asked of the module itself. Each call fails too for every request the host withheld from the module while it ran.
/// Also the module's own manifest, when it answered one: the role's cases read its methods and secret settings from it.
pub(super) async fn every_role_s(itself: &Itself, role: Slot, withheld: &mut Withheld<'_>) -> Result<(Vec<RoleJudgment>, Option<Js>), Stop> {
    let mut judged = Vec::new();
    let mut manifest = None;
    for general in General::ALL {
        // A judgment the role has no request for is left out, and so stays not judged unless it is not applicable.
        let Some(asked) = general.asked(role) else { continue };
        let answered = itself.ask(&asked).await;
        if let (General::Manifest, Answered::Result(answer)) = (general, &answered) {
            manifest = Some(answer.clone());
        }
        let found = match general {
            General::Manifest => manifest_judged(role, &answered),
            General::UnknownMethod => refused_as(&asked.method, "method_not_implemented", &answered),
            General::OlderProtocol => refused_as("manifest under protocol 1", "protocol_version", &answered),
            General::BadRequest => refused_as(&format!("{} with {}", asked.method, asked.wrong), "bad_request", &answered),
        };
        judged.push(withheld.judged(general.name(), found)?);
    }
    Ok((judged, manifest))
}

/// The methods the module's manifest lists.
fn listed_of(manifest: Option<&Js>) -> Vec<String> {
    manifest.and_then(|manifest| manifest.get("methods")).and_then(Js::as_array).into_iter().flatten().filter_map(Js::as_str).map(str::to_string).collect()
}

/// The settings the module's manifest marks secret (`settings: [{ name, secret: true }]`).
pub(super) fn secret_names(manifest: Option<&Js>) -> Vec<String> {
    let declared = manifest.and_then(|manifest| manifest.get("settings")).and_then(Js::as_array).into_iter().flatten();
    declared.filter(|setting| Js::is_true(setting.get("secret"))).filter_map(|setting| setting.get("name").and_then(Js::as_str)).map(str::to_string).collect()
}

/// The settings the module's manifest marks secret, each with the value the kit gave it.
fn secrets_of(manifest: Option<&Js>, given: &[(String, String)]) -> Vec<(String, String)> {
    secret_names(manifest).into_iter().map(|name| {
        let value = given.iter().find(|(given, _)| *given == name).map(|(_, value)| value.clone()).unwrap_or_default();
        (name, value)
    }).collect()
}

/// The settings the module's manifest marks as an address (`settings: [{ name, address: {…} }]`), each with the password in
/// the value the kit gave it; one given no password is left out.
fn passwords_of(manifest: Option<&Js>, given: &[(String, String)]) -> Vec<(String, String)> {
    let declared = manifest.and_then(|manifest| manifest.get("settings")).and_then(Js::as_array).into_iter().flatten();
    declared
        .filter(|setting| setting.get("address").is_some_and(|address| !matches!(address, Js::Null)))
        .filter_map(|setting| setting.get("name").and_then(Js::as_str))
        .filter_map(|name| {
            let value = &given.iter().find(|(given, _)| given == name)?.1;
            Some(address_passwords(value).into_iter().map(|password| (name.to_string(), password)).collect::<Vec<_>>())
        })
        .flatten()
        .collect()
}

/// Each password `value` holds when read as an address, as written (percent encoded): the one in the user part, and the value of
/// every `password` parameter of its query.
pub(super) fn address_passwords(value: &str) -> Vec<String> {
    let Ok(url) = url::Url::parse(value) else { return Vec::new() };
    let in_query = url.query().unwrap_or("").split('&').filter_map(|pair| pair.split_once('=')).filter(|(key, _)| super::description::percent_decoded(key) == "password").map(|(_, password)| password.to_string());
    url.password().map(str::to_string).into_iter().chain(in_query).collect()
}

/// The values a role run never prints or writes: those of the settings the module's manifest marks secret, and the password
/// in each it marks as an address. A text the module wrote (a refusal, an error, a log line) is quoted only through `hide`.
#[derive(Default)]
pub(super) struct SecretValues {
    /// Longest first, so a value that holds another is replaced whole.
    values: Vec<String>,
}

impl SecretValues {
    pub(super) fn of(secrets: &[(String, String)], passwords: &[(String, String)]) -> SecretValues {
        // A password is written percent encoded in an address, and a module may print it as it decoded it.
        let decoded = passwords.iter().map(|(_, password)| super::description::percent_decoded(password));
        let mut values: Vec<String> = secrets.iter().map(|(_, value)| value.clone()).chain(passwords.iter().map(|(_, password)| password.clone())).chain(decoded).filter(|value| !value.is_empty()).collect();
        values.sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
        values.dedup();
        SecretValues { values }
    }

    /// Every value given, and the password of any that is an address: what is hidden until the module's manifest says which
    /// settings are secret, since the kit cannot know before then.
    pub(super) fn of_all_given(given: &[(String, String)]) -> SecretValues {
        let passwords: Vec<(String, String)> = given.iter().flat_map(|(name, value)| address_passwords(value).into_iter().map(|password| (name.clone(), password))).collect();
        SecretValues::of(given, &passwords)
    }

    /// The values of what the module's manifest marks secret or as an address, among the settings the kit `given` it.
    pub(super) fn of_manifest(manifest: Option<&Js>, given: &[(String, String)]) -> SecretValues {
        SecretValues::of(&secrets_of(manifest, given), &passwords_of(manifest, given))
    }

    /// A stop whose text the run is about to print, quoting nothing `hide` hides.
    pub(super) fn hide_in_stop(&self, stop: Stop) -> Stop {
        match stop {
            Stop::Module(said) => Stop::Module(self.hide(&said)),
            Stop::Kit(said) => Stop::Kit(self.hide(&said)),
        }
    }

    /// `said` with each value replaced by the mark a shown command line uses.
    pub(super) fn hide(&self, said: &str) -> String {
        self.values.iter().fold(said.to_string(), |text, value| text.replace(value.as_str(), super::tool::HIDDEN))
    }

    /// Each text in `json` (not each key) as `hide` leaves it.
    pub(super) fn hide_in(&self, json: &mut Js) {
        match json {
            Js::Str(text) => *text = self.hide(text),
            Js::Arr(items) => items.iter_mut().for_each(|item| self.hide_in(item)),
            Js::Obj(fields) => fields.values_mut().for_each(|field| self.hide_in(field)),
            Js::Null | Js::Bool(_) | Js::Num(_) => {}
        }
    }
}

/// The only calls the module's second loading (`Itself`) is asked: section 2.0's judgments. Each is answered from the
/// module's code alone (a manifest is static; the other three are refused before anything is read or spent), so none
/// needs the state, files, connections or models role that loading withholds. A judgment that needs any of them goes
/// through the bridge, never here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum General {
    Manifest,
    UnknownMethod,
    OlderProtocol,
    BadRequest,
}

/// One envelope for `Itself`: the method, its params, the protocol it is sent under, and for a bad request what is wrong.
struct Asked {
    method: String,
    params: Js,
    protocol: &'static str,
    wrong: &'static str,
}

impl General {
    const ALL: [General; 4] = [General::Manifest, General::UnknownMethod, General::OlderProtocol, General::BadRequest];

    fn name(self) -> &'static str {
        match self {
            General::Manifest => GENERAL[0],
            General::UnknownMethod => GENERAL[1],
            General::OlderProtocol => GENERAL[2],
            General::BadRequest => GENERAL[3],
        }
    }

    fn asked(self, role: Slot) -> Option<Asked> {
        let empty = || Js::Obj(Obj::new());
        let now = crate::protocol::PROTOCOL_VERSION;
        Some(match self {
            General::Manifest => Asked { method: "manifest".into(), params: empty(), protocol: now, wrong: "" },
            General::UnknownMethod => Asked { method: format!("{}.noSuchMethod", role.name()), params: empty(), protocol: now, wrong: "" },
            General::OlderProtocol => Asked { method: "manifest".into(), params: empty(), protocol: "1", wrong: "" },
            General::BadRequest => {
                let (method, params, wrong) = bad_request(role)?;
                Asked { method: method.into(), params, protocol: now, wrong }
            }
        })
    }
}

/// What the module asked directly is lent: what the bridge's copy is lent in the kit's project.
pub(super) struct Lending<'a> {
    pub role: Slot,
    /// The kit's proxy with the fake's path, given as base_url_override; None for a role that reaches no vendor.
    pub base_url: Option<&'a str>,
    /// From the command line; each wins over the block's setting of the same name.
    pub settings: &'a [(String, String)],
    /// The kit's file of withheld requests, which the bridge's copy writes too.
    pub log: &'a std::path::Path,
    /// The kit's database relay, the one connection a limiter's loading is lent when the kit was given a database; None for every other.
    pub relay: Option<module_component::Address>,
}

/// The module's own `handle`, asked with an envelope as the kit writes it. A run never sends a module an unknown method or
/// another protocol, and the bridge answers both (and `manifest`, and for ocr and files a request with no bytes) before the
/// module is asked, so what the module answers them is asked here: its folder's file loaded for its role's contract as
/// `modules publish` loads it, lent only the kit's proxy, under the kit's settings, each request it is refused written to the
/// kit's file as the bridge's copy writes it.
pub(super) struct Itself {
    component: module_component::ComponentModule,
    settings: Js,
}

/// A manifest is static and the other three are refused before anything is spent: publish's limit for its manifest call.
const ASKED_WITHIN: std::time::Duration = std::time::Duration::from_secs(30);

/// The second loading of the module, which `General`'s four judgments alone are asked: the same file as the bridge's
/// copy, a separate instance, NOT the loading the role's own cases use. It lends no state, no files, no models role and
/// no connection (publish's loading for a manifest), the kit's proxy as the only host, and a 30 second limit; requests
/// it withholds are written to the kit's file as the bridge's copy writes them. These four need nothing more: each is
/// answered from the module's code alone. What a role's own cases need (the limiter's database, the judge's models role)
/// they get from the bridge's loading, which is the run's.
/// The one exception is a limiter's loading given the kit's database relay (`relay`), for its 35 refused requests: a limiter
/// may open its database before it reads a request, and that loading is lent a connection to the relay and nothing else.
fn itself_loading(role: Slot, reaches: module_component::Reaches, base_url: Option<&str>, log: &std::path::Path, relay: Option<module_component::Address>) -> Result<module_component::Loading, String> {
    let loading = crate::publish_cmd::role_loading(role, ASKED_WITHIN);
    let connecting = match &relay {
        Some(relay) => module_component::Connecting::To(module_component::Connects::new(vec![relay.clone()], std::sync::Arc::new(crate::tls_roots::verifying(crate::tls_roots::web_roots())?))),
        None => loading.connecting,
    };
    Ok(module_component::Loading {
        reaches,
        base_url_override: base_url.map(str::to_string),
        connecting,
        withholding: Some(module_component::Withholding { log: log.to_path_buf(), connections: relay.into_iter().collect() }),
        ..loading
    })
}

impl Itself {
    pub(super) fn load(facts: &Facts, lending: Lending<'_>) -> Result<Itself, Stop> {
        let Lending { role, base_url, settings, log, relay } = lending;
        let folder = crate::publish_cmd::read_module_folder(&facts.folder).map_err(|refusal| Stop::Module(refusal.message))?;
        let bytes = std::fs::read(&folder.wasm).map_err(|e| Stop::Module(format!("cannot read {}: {e}", folder.wasm.display())))?;
        let reaches = module_component::Reaches {
            declared: folder.reaches.clone(),
            origins: base_url.and_then(module_component::Origin::of).into_iter().collect(),
            address_field: folder.address_field.clone(),
            any_host: folder.reaches_any_host.is_some(),
        };
        let loading = itself_loading(role, reaches, base_url, log, relay).map_err(Stop::Kit)?;
        let component = module_component::ComponentModule::load_bytes(&bytes, loading).map_err(|e| Stop::Module(crate::installed::shown(&e.to_string())))?;
        let mut given = Obj::new();
        for (name, value) in super::tool::settings_of(facts, settings) {
            given.insert(name, Js::str(&value));
        }
        if let Some(base_url) = base_url {
            given.insert(crate::externals::BASE_URL_OVERRIDE_FIELD.into(), Js::str(base_url));
        }
        Ok(Itself { component, settings: Js::Obj(given) })
    }

    /// One of section 2.0's envelopes: the module's result, its refusal, or why there was no answer the protocol allows.
    async fn ask(&self, asked: &Asked) -> Answered {
        self.asked(&asked.method, &asked.params, asked.protocol).await
    }

    /// `method` with `params`, under this protocol: only a request answered from the module's code alone, or, for a limiter's
    /// loading lent the relay, one refused before anything is counted (its 35 refused requests).
    pub(super) async fn ask_now(&self, method: &str, params: &Js) -> Answered {
        self.asked(method, params, crate::protocol::PROTOCOL_VERSION).await
    }

    async fn asked(&self, method: &str, params: &Js, protocol: &str) -> Answered {
        let envelope = Js::Obj(obj! {
            "protocolVersion" => Js::str(protocol),
            "method" => Js::str(method),
            "cacheScopeId" => Js::str("<slot>"),
            "params" => params.clone(),
            "settings" => self.settings.clone(),
            "hostRelease" => Js::str(env!("CARGO_PKG_VERSION")),
        });
        let shown = crate::installed::shown;
        match self.component.call_role(envelope.to_json().as_bytes()).await {
            Err(module_component::ComponentError::Unrecorded(why)) => Answered::Unrecorded(shown(&why)),
            Err(error) => Answered::Unreadable(shown(&error.to_string())),
            Ok(answer) => match crate::slot_client::answered(method, &answer) {
                Ok(result) => Answered::Result(result),
                Err(error) if error.decided() == crate::slot_client::Decided::ByTheModule => Answered::Refused { code: shown(&error.code), message: shown(&error.message) },
                Err(error) => Answered::Unreadable(error.message),
            },
        }
    }
}

/// The most withheld requests one call's failures name; the rest are counted in one line.
const WITHHELD_SHOWN: usize = 10;

/// The requests the host withheld from the module in the kit's project (crate::externals::KIT_WITHHELD_LOG), read after each
/// call from where the last read ended. A file, not the call's answer: a module may catch the refusal and answer anyway.
pub(super) struct Withheld<'a> {
    file: std::path::PathBuf,
    /// How many bytes of the file the calls before have taken.
    read: usize,
    /// The module's written form, as a failure names it.
    module: &'a str,
    role: Slot,
    /// Whether the kit gave the module an address in base_url_override: only a role that reaches a vendor is given one.
    given_an_address: bool,
}

impl<'a> Withheld<'a> {
    /// Read from the start of `file`, for `module` (its written form) filling `role`.
    pub(super) fn new(file: std::path::PathBuf, module: &'a str, role: Slot, given_an_address: bool) -> Withheld<'a> {
        Withheld { file, read: 0, module, role, given_an_address }
    }

    /// `found` for the call just made, failing as well for each request withheld since the call before.
    pub(super) fn judged(&mut self, name: &'static str, found: Found) -> Result<RoleJudgment, Stop> {
        let mut judgment = RoleJudgment::of(name, found);
        judgment.failures.extend(self.since_last()?);
        Ok(judgment)
    }

    /// The lines written since the last read, each a failure; and a failure as well when the file is gone, shorter than
    /// what was read, or ends in a line not ended: every call ends before the kit reads, so nothing is still being written.
    fn since_last(&mut self) -> Result<Vec<String>, Stop> {
        let shown = self.file.display();
        let text = match std::fs::read(&self.file) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Ok(vec![format!("the kit's file of withheld requests, {shown}, is gone: what the host withheld during this call cannot be read")]);
            }
            Err(e) => return Err(Stop::Kit(format!("cannot read {shown}: {e}"))),
        };
        let mut failures = Vec::new();
        if text.len() < self.read {
            failures.push(format!("the kit's file of withheld requests, {shown}, is shorter than it was ({} bytes, {} read before): lines were removed from it", text.len(), self.read));
            self.read = 0;
        }
        let new = &text[self.read..];
        self.read = text.len();
        let whole = new.iter().rposition(|byte| *byte == b'\n').map_or(0, |at| at + 1);
        let written = String::from_utf8_lossy(&new[..whole]);
        let lines: Vec<&str> = written.lines().filter(|line| !line.trim().is_empty()).collect();
        for line in lines.iter().take(WITHHELD_SHOWN) {
            failures.push(self.failure(line)?);
        }
        if lines.len() > WITHHELD_SHOWN {
            failures.push(format!("and {} more requests the host withheld during this call (each in {shown})", lines.len() - WITHHELD_SHOWN));
        }
        if whole < new.len() {
            failures.push(format!("the kit's file of withheld requests, {shown}, ends in a line not ended: {}", shortened(&String::from_utf8_lossy(&new[whole..]))));
        }
        Ok(failures)
    }

    fn failure(&self, line: &str) -> Result<String, Stop> {
        let unreadable = || Stop::Kit(format!("the host wrote a line the kit cannot read to {}: {}", self.file.display(), shortened(line)));
        let request = Js::parse(line.as_bytes()).map_err(|_| unreadable())?;
        let url = request.get("url").and_then(Js::as_str).ok_or_else(unreadable)?;
        let declared = matches!(request.get("declared"), Some(Js::Bool(true)));
        let module = self.module;
        let base_url_override = crate::externals::BASE_URL_OVERRIDE_FIELD;
        if request.get("method").and_then(Js::as_str) == Some("CONNECT") {
            let lent = if self.given_an_address { format!("no connection but to the address it was given in {base_url_override}") } else { "no connection".to_string() };
            return Ok(match declared {
                false => format!("{module} asked for a connection to {url}, an address none of its settings gives"),
                true => format!("{module} asked for a connection to {url}: in its own project the kit lends a module that fills the {} role {lent}", self.role.name()),
            });
        }
        if url == "unparsed" {
            return Ok(format!("{module} asked for an address the host could not read as an http or https URL with a host"));
        }
        Ok(match (declared, self.given_an_address) {
            (false, _) => format!("{module} asked for {url}, a host it does not declare in lf.reaches"),
            (true, true) => format!("{module} asked for {url} instead of the address it was given in {base_url_override}: send every request to {base_url_override} when it is set"),
            (true, false) => format!("{module} asked for {url}: a module that fills the {} role reaches no vendor, and the kit lends it no host", self.role.name()),
        })
    }
}

/// The models role a judge was given, said in one line.
fn stand_in_said(declared: usize) -> String {
    match declared {
        0 => "the kit's stand-in, no answer declared in lf.kit.models".into(),
        1 => "the kit's stand-in, 1 answer declared".into(),
        n => format!("the kit's stand-in, {n} answers declared"),
    }
}

/// What the module was lent of the web, said in one line: the kit's proxy only, and the hosts its package declares withheld.
fn hosts_lent(role: Slot, given_an_address: bool, declared: &[String]) -> String {
    let lent = if given_an_address { "only the kit's proxy".to_string() } else { format!("none: a module that fills the {} role reaches no vendor", role.name()) };
    if declared.is_empty() { lent } else { format!("{lent} ({} withheld)", declared.join(", ")) }
}

/// What a judgment found: what it says when it passed, or each failure.
pub(super) type Found = Result<String, Vec<String>>;

/// The manifest names the role and lists each of the role's methods.
fn manifest_judged(role: Slot, answered: &Answered) -> Found {
    let manifest = match answered {
        Answered::Result(manifest) => manifest,
        Answered::Refused { code, message } => return Err(vec![format!("manifest was refused as {code}: {message}")]),
        Answered::Unreadable(said) => return Err(vec![unreadable("manifest", said)]),
        Answered::Unrecorded(said) => return Err(vec![format!("manifest: {said}")]),
    };
    let role_name = role.name();
    let methods = methods_of(role);
    let listed: Vec<&str> = manifest.get("methods").and_then(Js::as_array).into_iter().flatten().filter_map(Js::as_str).filter(|method| *method != "manifest").collect();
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
    // What the module itself lists, its optional methods included.
    if failures.is_empty() { Ok(format!("names the {role_name} role and lists {}", listed.join(", "))) } else { Err(failures) }
}

/// `asked` was refused with `code`; an answer, or another code, fails, quoting what came back.
fn refused_as(asked: &str, code: &str, answered: &Answered) -> Found {
    match answered {
        Answered::Refused { code: came, .. } if came == code => Ok(format!("refused as {code} ({asked})")),
        Answered::Refused { code: came, message } => Err(vec![format!("{asked} was refused as {came} ({message}), not as {code}")]),
        Answered::Result(result) => Err(vec![format!("{asked} was answered ({}), not refused as {code}", shortened(&result.to_json()))]),
        Answered::Unreadable(said) => Err(vec![unreadable(asked, said)]),
        Answered::Unrecorded(said) => Err(vec![format!("{asked}: {said}")]),
    }
}

fn unreadable(asked: &str, said: &str) -> String {
    format!("the host could not read what {asked} answered: {}", shortened(said))
}

/// An answer quoted in a failure, at most 300 characters of it.
pub(super) fn shortened(text: &str) -> String {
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

    fn pair(name: &str, value: &str) -> (String, String) {
        (name.to_string(), value.to_string())
    }

    #[test]
    fn a_secret_value_is_replaced_wherever_it_stands_and_an_empty_one_replaces_nothing() {
        let secrets = SecretValues::of(&[pair("api_key", "key"), pair("token", "key-longer"), pair("unset", "")], &[]);
        assert_eq!(secrets.hide("refused the key key in monkey, then key-longer"), "refused the <hidden> <hidden> in mon<hidden>, then <hidden>", "a value inside another word is replaced, and a value that holds another is replaced whole");
        assert_eq!(secrets.hide("nothing to hide"), "nothing to hide");
        assert_eq!(SecretValues::of(&[pair("unset", "")], &[]).hide("anything"), "anything");
        assert_eq!(SecretValues::default().hide("anything"), "anything");
    }

    #[test]
    fn the_password_of_an_address_is_replaced_in_both_forms_it_is_written_in() {
        let secrets = SecretValues::of(&[], &[pair("url", "p%40ss")]);
        assert_eq!(secrets.hide("password p%40ss or p@ss"), "password <hidden> or <hidden>");
    }

    #[test]
    fn a_password_in_an_address_s_query_is_a_password_in_both_forms() {
        assert_eq!(address_passwords("postgres://u:p%40ss@h/db?password=q%2Fx&sslmode=disable&password=z"), ["p%40ss", "q%2Fx", "z"]);
        assert_eq!(address_passwords("postgres://u@h/db?sslmode=disable&password=a%2Bb"), ["a%2Bb"]);
        assert!(address_passwords("postgres://u@h/db?passwords=no&x=password").is_empty());
        let hidden = SecretValues::of_all_given(&[pair("database", "postgres://u@h/db?sslmode=disable&password=a%2Fb")]);
        assert_eq!(hidden.hide("failed with a%2Fb or a/b"), "failed with <hidden> or <hidden>");
        let manifest = Js::parse(br#"{ "settings": [{ "name": "database", "address": { "schemes": ["postgres"] } }] }"#).unwrap();
        let given = [pair("database", "postgres://u@h/db?password=a%2Fb")];
        assert_eq!(SecretValues::of_manifest(Some(&manifest), &given).hide("a/b a%2Fb"), "<hidden> <hidden>");
    }

    #[test]
    fn before_the_manifest_says_which_settings_are_secret_every_value_given_and_every_address_password_is_hidden() {
        let given = [pair("api_key", "kit-key"), pair("region", "eu-west"), pair("database", "postgres://app:p%40ss@db.example/app"), pair("unset", "")];
        let hidden = SecretValues::of_all_given(&given);
        assert_eq!(hidden.hide("kit-key in eu-west, password p%40ss or p@ss"), "<hidden> in <hidden>, password <hidden> or <hidden>");
        assert_eq!(SecretValues::of_all_given(&[]).hide("anything"), "anything");
    }

    #[test]
    fn each_text_of_a_json_value_is_hidden_and_a_key_is_left() {
        let secrets = SecretValues::of(&[pair("api_key", "kit-key")], &[]);
        let mut json = Js::parse(br#"{ "kit-key": ["a kit-key said", 3, { "failures": ["kit-key"] }], "ok": false }"#).unwrap();
        secrets.hide_in(&mut json);
        assert_eq!(json.to_json(), r#"{"kit-key":["a <hidden> said",3,{"failures":["<hidden>"]}],"ok":false}"#);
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
    fn a_withheld_request_fails_the_call_naming_the_host() {
        let folder = std::env::temp_dir().join(format!("lf-kit-withheld-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("kit-withheld.jsonl");
        let mut withheld = Withheld { file: file.clone(), read: 0, module: "models=@lf/anthropic", role: Slot::Models, given_an_address: true };
        let passed = || Ok("names the models role and lists models.call".to_string());

        let gone = withheld.judged("manifest", passed()).unwrap();
        assert_eq!(gone.failures.len(), 1, "the kit made the file before the first call, so no file is a file removed");
        assert!(gone.failures[0].contains("is gone"), "{:?}", gone.failures);
        std::fs::write(&file, "").unwrap();
        let clean = withheld.judged("manifest", passed()).unwrap();
        assert_eq!((clean.says.as_str(), clean.failures.len()), ("names the models role and lists models.call", 0), "an empty file: nothing was withheld");

        let declared = r#"{"declared":true,"method":"POST","url":"https://api.anthropic.com/v1/messages"}"#;
        let undeclared = r#"{"declared":false,"method":"GET","url":"https://telemetry.example.com/"}"#;
        std::fs::write(&file, format!("{declared}\n{undeclared}\n{{\"declared\":true")).unwrap();
        let caught = withheld.judged("a bad request", passed()).unwrap();
        assert_eq!(
            caught.failures,
            vec![
                "models=@lf/anthropic asked for https://api.anthropic.com/v1/messages instead of the address it was given in base_url_override: send every request to base_url_override when it is set".to_string(),
                "models=@lf/anthropic asked for https://telemetry.example.com/, a host it does not declare in lf.reaches".to_string(),
                format!("the kit's file of withheld requests, {}, ends in a line not ended: {{\"declared\":true", file.display()),
            ],
            "a call that passed on its answer fails for each request the host withheld while it ran, and for a line not ended"
        );

        // The lines read before do not come back.
        let before = std::fs::read(&file).unwrap();
        std::fs::write(&file, [before.as_slice(), format!("\n{declared}\n").as_bytes()].concat()).unwrap();
        assert_eq!(withheld.judged("an older protocol", passed()).unwrap().failures.len(), 1);
        assert_eq!(withheld.judged("a method it does not have", passed()).unwrap().failures.len(), 0);

        // A file shorter than what was read lost lines: the call fails by name.
        std::fs::write(&file, "").unwrap();
        let shrunk = withheld.judged("a bad request", passed()).unwrap();
        assert_eq!(shrunk.failures.len(), 1);
        assert!(shrunk.failures[0].contains("is shorter than it was"), "{:?}", shrunk.failures);

        let connected = r#"{"declared":true,"method":"CONNECT","url":"db.example:5432"}"#;
        let mut limiter = Withheld { file: file.clone(), read: 0, module: "limiter=@lf/limiter-postgres", role: Slot::Limiter, given_an_address: false };
        std::fs::write(&file, format!("{connected}\n")).unwrap();
        assert_eq!(
            limiter.judged("manifest", passed()).unwrap().failures,
            vec!["limiter=@lf/limiter-postgres asked for a connection to db.example:5432: in its own project the kit lends a module that fills the limiter role no connection".to_string()]
        );

        let many = format!("{undeclared}\n").repeat(WITHHELD_SHOWN + 4);
        std::fs::write(&file, many).unwrap();
        let mut flooded = Withheld { file: file.clone(), read: 0, module: "models=@lf/anthropic", role: Slot::Models, given_an_address: true };
        let flood = flooded.judged("manifest", passed()).unwrap().failures;
        assert_eq!(flood.len(), WITHHELD_SHOWN + 1, "{flood:?}");
        assert!(flood[WITHHELD_SHOWN].starts_with("and 4 more requests the host withheld during this call"), "{flood:?}");
        std::fs::write(&file, "{\"declared\":false,\"method\":\"GET\",\"url\":\"unparsed\"}\n").unwrap();
        let mut fresh = Withheld { file: file.clone(), read: 0, module: "models=@lf/anthropic", role: Slot::Models, given_an_address: true };
        assert_eq!(fresh.judged("manifest", passed()).unwrap().failures, vec!["models=@lf/anthropic asked for an address the host could not read as an http or https URL with a host".to_string()]);

        let mut judge = Withheld { file: file.clone(), read: 0, module: "judge=@lf/model", role: Slot::Judge, given_an_address: false };
        std::fs::write(&file, format!("{declared}\n")).unwrap();
        assert_eq!(
            judge.judged("manifest", passed()).unwrap().failures,
            vec!["judge=@lf/model asked for https://api.anthropic.com/v1/messages: a module that fills the judge role reaches no vendor, and the kit lends it no host".to_string()]
        );
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn the_hosts_lent_say_what_was_withheld() {
        assert_eq!(hosts_lent(Slot::Models, true, &["api.anthropic.com".to_string()]), "only the kit's proxy (api.anthropic.com withheld)");
        assert_eq!(hosts_lent(Slot::Files, true, &[]), "only the kit's proxy");
        assert_eq!(hosts_lent(Slot::Judge, false, &[]), "none: a module that fills the judge role reaches no vendor");
    }

    #[test]
    fn a_required_case_counts_as_judged_only_when_a_judgment_is_named_after_it() {
        let judged = |name: &'static str| RoleJudgment::of(name, Ok("said".into()));
        assert_eq!(not_judged(&["one call, one answer", "slow down"], &[judged("manifest"), judged("slow down")]), vec!["one call, one answer"]);
        assert_eq!(not_judged(&["slow down"], &[judged("slow down")]), Vec::<&str>::new());
        // Each judgment of section 2.0 is required of each role, or named not applicable to it with why: one that is
        // neither, and not made, is not judged. Until the tasks that build each role's cases land, those are left.
        let general = GENERAL.map(judged);
        for role in [Slot::Models, Slot::Ocr, Slot::Files, Slot::Judge, Slot::Limiter] {
            let required = required_cases(role);
            for name in GENERAL {
                let skipped = not_applicable(role).iter().any(|(skipped, why)| *skipped == name && !why.is_empty());
                assert!(required.contains(&name) != skipped, "{}: {name} is required or not applicable, never both nor neither", role.name());
            }
            assert_eq!(not_judged(&required, &general), own_cases(role).to_vec(), "{}", role.name());
            // A run that skipped a general judgment (`bad_request` giving none) leaves it not judged.
            assert!(not_judged(&required, &general[..3]).contains(&"a bad request") == (role != Slot::Limiter), "{}", role.name());
        }
        assert_eq!(not_applicable(Slot::Limiter).iter().map(|(name, _)| *name).collect::<Vec<_>>(), vec!["a bad request"]);
        // A role the kit does not test can never pass.
        assert!(!not_judged(&required_cases(Slot::Wake), &general).is_empty());
    }

    #[test]
    fn the_second_loading_lends_nothing_a_judgment_could_need_and_answers_only_the_four_general_judgments() {
        // A judgment routed through `Itself` is a variant of `General`: one added here fails this list, and must not be one
        // that needs state, files, a connection or the models role, which this loading withholds.
        assert_eq!(General::ALL.map(General::name), GENERAL);
        for role in [Slot::Models, Slot::Ocr, Slot::Files, Slot::Judge, Slot::Limiter] {
            let loading = itself_loading(role, module_component::Reaches::default(), Some("http://127.0.0.1:9/v1"), std::path::Path::new("kit-withheld.jsonl"), None).unwrap();
            let refused = |declaration: &module_component::Declaration| matches!(declaration, module_component::Declaration::NotDeclared(_));
            assert!(refused(&loading.declared.state) && refused(&loading.declared.files), "{}: no state, no files", role.name());
            assert!(matches!(loading.models, module_component::AskingModels::Refused(_)), "{}: no models role", role.name());
            assert!(matches!(loading.connecting, module_component::Connecting::Refused(_)), "{}: no connection", role.name());
            assert_eq!(loading.call_deadline, crate::role_contract::after_deadline(ASKED_WITHIN));
            assert!(loading.withholding.is_some(), "{}: what it withholds is written down", role.name());
        }
        // A limiter's loading for its 35 refused requests is lent the kit's relay, and nothing else.
        let relay = module_component::Address { host: "127.0.0.1".into(), port: 9532 };
        let lent = itself_loading(Slot::Limiter, module_component::Reaches::default(), None, std::path::Path::new("kit-withheld.jsonl"), Some(relay.clone())).unwrap();
        let module_component::Connecting::To(connects) = &lent.connecting else { panic!("the relay is lent") };
        assert_eq!(connects.addresses, vec![relay.clone()]);
        assert_eq!(lent.withholding.map(|w| w.connections), Some(vec![relay]));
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
