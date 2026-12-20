//! The pin of a `jwtBearer` credential: what a person read when the credential
//! was set up, held so that the host makes no token from a declaration nobody
//! saw. `listen-fire credential add` and `update` print the declaration before
//! the key is asked and store its digest on the entry, beside the key field's
//! name and the kept answer fields' names; `listen-fire connect` prints it again
//! and approves a changed one without asking for the key; `connect --print-pin`
//! prints the three values for an entry that comes from the environment.
//! Before every exchange the host digests the declaration it holds now and
//! compares the two, byte for byte (crate::jwt_bearer).

use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use crate::oauth2::{AddressPart, Audience, Claim, Declaration, Lifetime, SigningAlgorithm, StatementIn, TOKEN_DECLARATION_FIELD, TOKEN_KEPT_FIELDS_FIELD, TOKEN_KEY_FIELD_FIELD};
use crate::secrets::{ENV_PREFIX, same_name};
use crate::secrets_family::Fields;

/// The error a token exchange is refused with when the declaration differs from the one pinned, or none is.
pub const TOKEN_DECLARATION_CHANGED: &str = "TOKEN_DECLARATION_CHANGED";

/// What is stored beside a `jwtBearer` credential: the digest of its declaration, the key field's name and the
/// kept answer fields' names (a JSON list), as host fields no module may write.
#[derive(Debug, Clone, PartialEq)]
pub struct Pin {
    pub digest: String,
    pub key_field: String,
    pub kept_fields: String,
}

impl Pin {
    pub fn fields(&self) -> Vec<(String, String)> {
        vec![
            (TOKEN_DECLARATION_FIELD.to_string(), self.digest.clone()),
            (TOKEN_KEY_FIELD_FIELD.to_string(), self.key_field.clone()),
            (TOKEN_KEPT_FIELDS_FIELD.to_string(), self.kept_fields.clone()),
        ]
    }
}

/// The pin of a declaration for an installed module: the one place every command and call names the module a
/// declaration is approved for, so that none can name the module by another of its two names.
pub fn pin_for(declaration: &Declaration, external: &crate::externals::External) -> Option<Pin> {
    pin_of(declaration, &approved_module(external))
}

/// The pin of the declaration of a module that fills a role, approved for its written name with its role
/// (`wake=@acme/wake`): its install entry is that role's, so an approval does not carry over to another role.
pub fn pin_for_role(declaration: &Declaration, module: &crate::module_name::ModuleName) -> Option<Pin> {
    pin_of(declaration, &module.written())
}

/// The pin of a `jwtBearer` declaration as the host holds it (after the install's token address override), approved
/// for `module` (`approved_module`).
pub fn pin_of(declaration: &Declaration, module: &str) -> Option<Pin> {
    let jwt = declaration.jwt_bearer()?;
    let digest = crate::http_out::hex(&Sha256::digest(canonical(declaration, module)?.as_bytes()));
    Some(Pin { digest, key_field: jwt.key.clone(), kept_fields: Value::from(jwt.answer.keep.clone()).to_string() })
}

/// The declaration as one canonical JSON text: the wire's names, every object's keys sorted (serde_json's map
/// is ordered; `preserve_order` stays off), no white space. A field's flags are written whole (`secret` true
/// unless declared false, `optional` false unless declared true), and its label, which decides nothing signed,
/// is left out. The module it was approved for is written beside the declaration's own name, so that an approval
/// does not carry over to another module installed under the same name. The Node embedder must write the same
/// text for the same declaration.
pub fn canonical(declaration: &Declaration, module: &str) -> Option<String> {
    let jwt = declaration.jwt_bearer()?;
    let fields: Vec<Value> = declaration.fields.iter().map(|f| json!({ "name": f.name, "secret": f.secret != Some(false), "optional": f.optional == Some(true) })).collect();
    let claims: Map<String, Value> = jwt
        .claims
        .iter()
        .map(|(name, claim)| {
            let claim = match claim {
                Claim::Text(text) => json!({ "text": text }),
                Claim::Field { name, optional } => json!({ "field": name, "optional": optional }),
            };
            (name.clone(), claim)
        })
        .collect();
    let address: Vec<Value> = jwt
        .token_address
        .iter()
        .map(|part| match part {
            AddressPart::Text(text) => json!({ "text": text }),
            AddressPart::Field(field) => json!({ "field": field }),
        })
        .collect();
    let headers: Map<String, Value> = jwt.exchange_headers.iter().map(|(name, value)| (name.clone(), json!(value))).collect();
    let mut answer = json!({ "token": jwt.answer.token, "keep": jwt.answer.keep });
    match &jwt.answer.lifetime {
        Some(Lifetime::ExpiresIn(field)) => answer["expiresIn"] = json!(field),
        Some(Lifetime::ExpiresAt(field)) => answer["expiresAt"] = json!(field),
        None => {}
    }
    let block = json!({
        "key": jwt.key,
        "algorithm": algorithm_name(jwt.algorithm),
        "claims": claims,
        "audience": audience_name(jwt.audience),
        "statementSeconds": jwt.statement_seconds,
        "tokenAddress": address,
        "statementIn": statement_in_name(jwt.statement_in),
        "exchangeHeaders": headers,
        "answer": answer,
    });
    Some(json!({ "module": module, "name": declaration.name, "kind": "jwtBearer", "fields": fields, "jwtBearer": block }).to_string())
}

/// The module a declaration is approved for: its written name, publisher and name without a version, or for a
/// module with none (one served from a command or a URL) the name it is installed under.
pub fn approved_module(external: &crate::externals::External) -> String {
    let manifest = &external.manifest;
    match manifest.module_name() {
        Some(written) => crate::module_name::ModuleName::with_range(written).map(|(name, _)| name.written()).unwrap_or_else(|_| written.to_string()),
        None => manifest.name.clone(),
    }
}

fn algorithm_name(algorithm: SigningAlgorithm) -> &'static str {
    match algorithm {
        SigningAlgorithm::Rs256 => "RS256",
    }
}

fn audience_name(audience: Audience) -> &'static str {
    match audience {
        Audience::TokenAddress => "tokenAddress",
        Audience::TokenOrigin => "tokenOrigin",
        Audience::TokenHost => "tokenHost",
        Audience::None => "none",
    }
}

fn statement_in_name(statement_in: StatementIn) -> &'static str {
    match statement_in {
        StatementIn::AssertionForm => "assertionForm",
        StatementIn::BearerHeader => "bearerHeader",
    }
}

/// One exchange about to be made: whose credential, and the pin of the declaration the host holds now.
pub struct Approval<'a> {
    pub module: &'a str,
    pub credential: &'a str,
    pub pin: &'a Pin,
}

/// Whether the entry's stored pin is the declaration's: the digest stored and equal, and each stored name, where
/// one is stored, equal too. Anything else refuses the exchange by name.
pub fn approved(approval: &Approval<'_>, fields: &Fields) -> Result<(), String> {
    let Approval { module, credential, pin } = approval;
    let stored = |name: &str| fields.iter().find(|(field, _)| same_name(field, name)).map(|(_, value)| value.as_str());
    let digest_held = stored(TOKEN_DECLARATION_FIELD) == Some(pin.digest.as_str());
    let key_held = stored(TOKEN_KEY_FIELD_FIELD).is_none_or(|key| same_name(key, &pin.key_field));
    let kept_held = stored(TOKEN_KEPT_FIELDS_FIELD).is_none_or(|kept| kept == pin.kept_fields);
    if digest_held && key_held && kept_held {
        return Ok(());
    }
    Err(format!(
        "{TOKEN_DECLARATION_CHANGED}: {module}'s credential \"{credential}\" declares a token address or claims that were not approved at connect: run listen-fire connect {module} again, or set {ENV_PREFIX}{entry}__{declaration} to what listen-fire connect {module} --print-pin prints",
        entry = credential.to_uppercase(),
        declaration = TOKEN_DECLARATION_FIELD.to_uppercase()
    ))
}

/// The error a changed declaration is refused with when no person at a terminal approved it and no digest was given.
pub const TOKEN_DECLARATION_NOT_APPROVED: &str = "TOKEN_DECLARATION_NOT_APPROVED";
/// The error `--approve-declaration` is refused with when its digest is not the declaration's.
pub const DECLARATION_DIGEST_DIFFERS: &str = "DECLARATION_DIGEST_DIFFERS";

/// Where an entry made as a `jwtBearer` declaration stands against the declaration the host holds now.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Standing {
    Approved,
    /// No digest stored: written by hand, or before declarations were pinned.
    NeverPinned,
    /// A digest stored, of another declaration: the module changed what it declares.
    PinnedToAnother,
}

pub fn standing(approval: &Approval<'_>, fields: &Fields) -> Standing {
    if approved(approval, fields).is_ok() {
        return Standing::Approved;
    }
    match fields.iter().any(|(field, value)| same_name(field, TOKEN_DECLARATION_FIELD) && !value.is_empty()) {
        true => Standing::PinnedToAnother,
        false => Standing::NeverPinned,
    }
}

/// Who approves a declaration for an entry: a person at a terminal, asked (not under `--yes`), and the digests
/// given with `--approve-declaration`.
pub struct Approver<'a> {
    pub at_a_terminal: bool,
    pub digests: &'a [String],
}

/// What is done for one entry. `--yes` and input that is not a terminal approve only an entry never pinned, a
/// first install by a script; a changed declaration needs a person at a terminal, whose enter does not approve
/// it, or its digest, copied from a printout someone read.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Step {
    Nothing,
    Pin,
    AskFirst,
    AskChanged,
    Refuse,
}

pub fn step(standing: Standing, pin: &Pin, approver: &Approver<'_>) -> Step {
    match standing {
        Standing::Approved => Step::Nothing,
        _ if approver.digests.contains(&pin.digest) => Step::Pin,
        Standing::NeverPinned if approver.at_a_terminal => Step::AskFirst,
        Standing::NeverPinned => Step::Pin,
        Standing::PinnedToAnother if approver.at_a_terminal => Step::AskChanged,
        Standing::PinnedToAnother => Step::Refuse,
    }
}

/// What a step comes to for one entry: whether the declaration is approved for it, asking the person where the step
/// asks. The one place the questions are asked, so that the question for a changed declaration is the one whose
/// enter is no, in `connect` and in `credential update` alike.
pub async fn decision(step: Step, printing: &Printing<'_>, credential: &str, prompter: &mut crate::prompt::Prompter) -> Result<bool, String> {
    match step {
        Step::Nothing => Ok(false),
        Step::Pin => Ok(true),
        Step::AskFirst => prompter.confirm(&format!("credential \"{credential}\" holds no approved declaration yet; approve this one for it?")).await,
        Step::AskChanged => prompter.confirm_no(&changed_question(credential)).await,
        Step::Refuse => Err(not_approved(printing, credential)),
    }
}

/// The question a person at a terminal answers for a changed declaration; its default is no.
pub fn changed_question(credential: &str) -> String {
    format!("credential \"{credential}\" was approved for another declaration; the one printed above is a change from what was approved before. Approve this one for it?")
}

/// The refusal of a changed declaration nobody approved: it carries the declaration's printout, so that whoever
/// reads the failure reads what would be approved.
pub fn not_approved(printing: &Printing<'_>, credential: &str) -> String {
    let module = escaped(printing.module);
    let mut text = vec![format!("{TOKEN_DECLARATION_NOT_APPROVED}: {module}'s credential \"{credential}\" was approved for another declaration; the one printed here is a change from it:")];
    text.extend(printout(printing));
    text.push(format!(
        "--yes and input that is not a terminal approve only a credential that was never approved, so nothing was written; to approve this declaration, read it, then pass --approve-declaration <digest> with the digest listen-fire connect {module} --print-pin prints for it, or run the command at a terminal"
    ));
    text.join("\n")
}

/// Every digest given with `--approve-declaration` is one of `pins`', or the command is refused by name before it
/// writes anything.
pub fn digests_given(module: &str, given: &[String], pins: &[Pin]) -> Result<(), String> {
    match given.iter().find(|digest| !pins.iter().any(|pin| pin.digest == **digest)) {
        None => Ok(()),
        Some(digest) => Err(format!(
            "{DECLARATION_DIGEST_DIFFERS}: --approve-declaration {} is not the digest of any jwtBearer declaration {module} holds now (listen-fire connect {module} --print-pin prints each); nothing was written",
            shown_digest(digest)
        )),
    }
}

/// A digest as typed, shown only when it is shaped like one, so a refusal never repeats a mistyped secret.
fn shown_digest(digest: &str) -> String {
    match digest.len() == 64 && digest.chars().all(|c| c.is_ascii_hexdigit()) {
        true => digest.to_string(),
        false => "(not a digest: 64 hexadecimal characters)".to_string(),
    }
}

/// What a person reads before a `jwtBearer` credential's key is asked for, or before a changed declaration is
/// approved: everything the digest covers, in words.
#[derive(Clone, Copy)]
pub struct Printing<'a> {
    pub module: &'a str,
    pub declaration: &'a Declaration,
    /// A WebAssembly module, whose token host the package's own list of hosts must hold; a module served as its
    /// own process or reached at a URL is held to no list.
    pub held_to_its_hosts: bool,
    /// A module that fills a role, whose one kept copy serves every tenant of the host.
    pub serves_every_tenant: bool,
}

/// The printout opens with where the statement goes (the token address and its host, and that the host holds the
/// module to no list of hosts when it does not), then what is signed, and closes by repeating the host and
/// counting its own lines, so that a long declaration cannot push either out of sight at a terminal.
pub fn printout(printing: &Printing<'_>) -> Vec<String> {
    let Printing { module, declaration, held_to_its_hosts, serves_every_tenant } = *printing;
    let Some(jwt) = declaration.jwt_bearer() else { return Vec::new() };
    let module = escaped(module);
    let host = quoted(&jwt.token_host().unwrap_or_default());
    let mut lines = vec![
        format!("{module}'s credential {}: listen-fire signs a statement with a key and exchanges it for a token, which it keeps and sends to {module}", quoted(&declaration.name)),
        format!("  the token address: {}", quoted(&address_written(&jwt.token_address))),
        format!("  the token host: {host}"),
    ];
    if !held_to_its_hosts {
        lines.push(format!("  listen-fire does not hold {module} to a list of hosts, so this printout is the only check on where the statement goes"));
    }
    lines.push(format!("  the key: the field {} ({}), which listen-fire does not send to {module}", quoted(&jwt.key), algorithm_name(jwt.algorithm)));
    lines.push(format!("  every field but {} is sent to {module}", quoted(&jwt.key)));
    if serves_every_tenant {
        lines.push(format!("  one copy of {module} serves every tenant of this host, so the identity this key gives is used for every tenant's calls to this role"));
    }
    lines.push("  the statement says:".to_string());
    for (name, claim) in &jwt.claims {
        let name = quoted(name);
        lines.push(match claim {
            Claim::Text(text) => format!("    {name}: {}", quoted(text)),
            Claim::Field { name: field, optional: false } => format!("    {name}: the field {}", quoted(field)),
            Claim::Field { name: field, optional: true } => format!("    {name}: the field {}, left out when it is empty", quoted(field)),
        });
    }
    lines.push(match jwt.audience {
        Audience::TokenAddress => "    aud: the token address".to_string(),
        Audience::TokenOrigin => "    aud: the token address's origin".to_string(),
        Audience::TokenHost => "    aud: the token address's host".to_string(),
        Audience::None => "    aud: none. This statement names no receiver: whoever receives it can use it at the vendor until it ends".to_string(),
    });
    lines.push(format!("    it ends {} seconds after the time it says it was made", jwt.statement_seconds));
    lines.push(match jwt.statement_in {
        StatementIn::AssertionForm => "  the statement is posted as a form (grant_type jwt-bearer, assertion)".to_string(),
        StatementIn::BearerHeader => "  the statement is posted as the Authorization bearer, with an empty body".to_string(),
    });
    for (name, value) in &jwt.exchange_headers {
        lines.push(format!("  with the header {}: {}", quoted(name), quoted(value)));
    }
    let lifetime = match &jwt.answer.lifetime {
        Some(Lifetime::ExpiresIn(field)) => format!("its lifetime in seconds from {}", quoted(field)),
        Some(Lifetime::ExpiresAt(field)) => format!("its end from {}", quoted(field)),
        None => "no lifetime, so listen-fire keeps it its longest".to_string(),
    };
    lines.push(format!("  from the answer: the token from {}, {lifetime}", quoted(&jwt.answer.token)));
    for kept in &jwt.answer.keep {
        lines.push(format!("  also kept from the answer and sent to {module}: {}", quoted(kept)));
    }
    lines.push(format!("  the statement goes to the token host {host}; this declaration printed {} lines, this one included", lines.len() + 1));
    lines
}

/// Text the printout did not write itself (the module's declaration, what was typed), between quotes and escaped,
/// so that it stays on its own line and reads as what it is: no character can end the line, move the cursor,
/// hide what follows or reorder it.
pub fn quoted(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            ' '..='~' => out.push(c),
            other => out.push_str(&format!("\\u{{{:x}}}", u32::from(other))),
        }
    }
    out.push('"');
    out
}

/// A name the host printed in its own sentences (the module's), escaped as `quoted` escapes but not quoted.
pub fn escaped(text: &str) -> String {
    let quoted = quoted(text);
    quoted[1..quoted.len() - 1].to_string()
}

/// The token address's parts as written: fixed text as it is, a field as `{field}`.
fn address_written(parts: &[AddressPart]) -> String {
    parts
        .iter()
        .map(|part| match part {
            AddressPart::Text(text) => text.clone(),
            AddressPart::Field(field) => format!("{{{field}}}"),
        })
        .collect()
}

/// The claims and the token address with the values typed, once the fields are answered. Only fields marked not
/// secret are named by a claim or the address (crate::oauth2), so nothing secret is printed.
pub fn as_typed(declaration: &Declaration, fields: &Fields) -> Vec<String> {
    let Some(jwt) = declaration.jwt_bearer() else { return Vec::new() };
    let value = |field: &str| fields.iter().find(|(name, _)| same_name(name, field)).map(|(_, value)| value.as_str()).filter(|value| !value.is_empty());
    let mut lines = vec!["  with what was typed, the statement says:".to_string()];
    for (name, claim) in &jwt.claims {
        let name = quoted(name);
        match claim {
            Claim::Text(text) => lines.push(format!("    {name}: {}", quoted(text))),
            Claim::Field { name: field, .. } => match value(field) {
                Some(typed) => lines.push(format!("    {name}: {}", quoted(typed))),
                None => lines.push(format!("    {name}: left out")),
            },
        }
    }
    let address: String = jwt
        .token_address
        .iter()
        .map(|part| match part {
            AddressPart::Text(text) => text.clone(),
            AddressPart::Field(field) => value(field).unwrap_or_default().to_string(),
        })
        .collect();
    lines.push(format!("  and goes to {}", quoted(&address)));
    lines
}

/// What `--print-pin` prints after the declaration: the three values to set for an entry from the environment,
/// `entry` its name (a placeholder when no entry is bound to the declaration).
pub fn pin_lines(pin: &Pin, entry: &str) -> Vec<String> {
    let entry = entry.to_uppercase();
    pin.fields().into_iter().map(|(field, value)| format!("{ENV_PREFIX}{entry}__{}={}", field.to_uppercase(), shell_quoted(&value))).collect()
}

/// A value as a POSIX shell reads it back, between single quotes when it holds anything but plain characters.
fn shell_quoted(value: &str) -> String {
    if !value.is_empty() && value.chars().all(|c| c.is_ascii_alphanumeric() || "_-.".contains(c)) {
        return value.to_string();
    }
    format!("'{}'", value.replace('\'', r"'\''"))
}

/// A field other than the key whose value is shaped like a private key, as `connect` and `credential` refuse it.
pub fn private_key_in(module: &str, key: Option<&str>, answers: &[(String, String)]) -> Result<(), String> {
    let held = answers.iter().find(|(field, value)| key.is_none_or(|key| !same_name(field, key)) && crate::oauth2::holds_private_key(value));
    let Some((field, _)) = held else { return Ok(()) };
    let but = key.map(|key| format!(" but {key}")).unwrap_or_default();
    Err(format!("{}: the field {field} holds a private key; {module} is sent every field{but}", crate::credential_calls::PRIVATE_KEY_IN_FIELD))
}

/// Google's downloaded key file, typed into the key field: its `private_key`, and its `client_email` when the
/// declaration has a field of that name. The rest of the file is not kept.
pub fn from_key_file(declaration: &Declaration, typed: &str) -> Option<Vec<(String, String)>> {
    let jwt = declaration.jwt_bearer()?;
    if !typed.trim_start().starts_with('{') {
        return None;
    }
    let file = crate::json::Js::parse(typed.as_bytes()).ok()?;
    if file.get("type").and_then(crate::json::Js::as_str) != Some("service_account") {
        return None;
    }
    let key = file.get("private_key").and_then(crate::json::Js::as_str)?;
    let mut kept = vec![(jwt.key.clone(), key.to_string())];
    let email = declaration.fields.iter().find(|f| f.name == "client_email");
    if let (Some(field), Some(address)) = (email, file.get("client_email").and_then(crate::json::Js::as_str)) {
        kept.push((field.name.clone(), address.to_string()));
    }
    Some(kept)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::Js;
    use crate::oauth2::DeclarationKind;

    const GOOGLE: &str = r#"{ "name": "gsa", "kind": "jwtBearer",
      "fields": [{ "name": "client_email", "secret": false, "label": "the account's email" }, { "name": "private_key" }, { "name": "subject", "secret": false, "optional": true }],
      "jwtBearer": { "key": "private_key", "algorithm": "RS256",
        "claims": { "iss": { "field": "client_email" }, "scope": { "text": "https://www.googleapis.com/auth/cloud-platform" }, "sub": { "field": "subject", "optional": true } },
        "audience": "tokenAddress", "statementSeconds": 300,
        "tokenAddress": [{ "text": "https://oauth2.googleapis.com/token" }], "statementIn": "assertionForm",
        "exchangeHeaders": { "accept": "application/json" },
        "answer": { "token": "access_token", "expiresIn": "expires_in", "keep": ["token_type"] } } }"#;

    fn read(declaration: &str) -> Declaration {
        crate::oauth2::declarations_of(&Js::parse(format!("{{\"credentials\": [{declaration}]}}").as_bytes()).unwrap()).unwrap().remove(0)
    }

    /// The module the test declarations are approved for.
    const MODULE: &str = "@acme/wake";

    fn digest(declaration: &str) -> String {
        pin_of(&read(declaration), MODULE).unwrap().digest
    }

    #[test]
    fn one_declaration_gives_one_digest_whatever_order_its_keys_are_written_in() {
        let reordered = r#"{ "jwtBearer": { "answer": { "keep": ["token_type"], "expiresIn": "expires_in", "token": "access_token" },
            "exchangeHeaders": { "accept": "application/json" }, "statementIn": "assertionForm", "tokenAddress": [{ "text": "https://oauth2.googleapis.com/token" }],
            "statementSeconds": 300, "audience": "tokenAddress",
            "claims": { "sub": { "optional": true, "field": "subject" }, "scope": { "text": "https://www.googleapis.com/auth/cloud-platform" }, "iss": { "field": "client_email" } },
            "algorithm": "RS256", "key": "private_key" },
          "fields": [{ "secret": false, "name": "client_email" }, { "name": "private_key", "secret": true }, { "optional": true, "name": "subject", "secret": false }],
          "kind": "jwtBearer", "name": "gsa" }"#;
        assert_eq!(digest(GOOGLE), digest(reordered), "key order, a field's label and a secret flag written out change nothing");
        assert_eq!(digest(GOOGLE).len(), 64);
        let canonical = canonical(&read(GOOGLE), MODULE).unwrap();
        assert!(canonical.starts_with(r#"{"fields":[{"name":"client_email","optional":false,"secret":false},"#), "{canonical}");
        assert!(!canonical.contains(' '), "no white space, and no label: {canonical}");
        assert!(pin_of(&read(r#"{ "name": "plain", "kind": "static", "fields": [{ "name": "api_key" }] }"#), MODULE).is_none());
    }

    #[test]
    fn one_declaration_approved_for_one_module_is_not_approved_for_another_installed_under_its_name() {
        let declaration = read(GOOGLE);
        let here = pin_of(&declaration, "@acme/wake").unwrap();
        let other = pin_of(&declaration, "@other/wake").unwrap();
        assert_ne!(here.digest, other.digest);
        assert!(approved(&Approval { module: "wake", credential: "gsa", pin: &other }, &here.fields().into_iter().collect()).is_err());
        assert!(canonical(&declaration, "@acme/wake").unwrap().contains(r#""module":"@acme/wake""#));
    }

    fn installed_as(settings: &str) -> crate::externals::External {
        crate::externals::External { dir: std::env::temp_dir(), manifest: serde_yaml::from_str(settings).unwrap(), installed: None }
    }

    #[test]
    fn the_module_a_declaration_is_approved_for_is_the_written_name_without_its_version_else_the_installed_name() {
        let approved = |settings: &str| approved_module(&installed_as(settings));
        // A module with no written name is approved under the name it is installed as.
        assert_eq!(approved("name: crm\ncommand: [node, server.mjs]"), "crm");
        assert_eq!(approved("name: remote\nurl: http://127.0.0.1:5557/"), "remote");
        assert_eq!(approved("name: words\nmodule: ./words.ts"), "./words.ts", "a path is its own written name");
        // A package is approved under its written name, whatever the entry is called and whichever version it asks for.
        assert_eq!(approved("name: wake\nmodule: \"@acme/wake\""), "@acme/wake");
        assert_eq!(approved("name: wake\nmodule: \"@acme/wake@1.2\""), "@acme/wake");
        assert_eq!(approved("name: crm_wake\nmodule: \"@acme/wake@1\""), "@acme/wake", "an entry whose key is not the package's name");
        assert_eq!(approved("name: airtable\ncomponent: \"@lf/airtable\""), "@lf/airtable");
        assert_eq!(approved("name: crm_air\ncomponent: \"@lf/airtable@0.14\""), "@lf/airtable");
        // The pin follows: one declaration, the same digest from the entry called either way, another for another package.
        let declaration = read(GOOGLE);
        let digest_for = |settings: &str| pin_for(&declaration, &installed_as(settings)).unwrap().digest;
        assert_eq!(digest_for("name: crm_wake\nmodule: \"@acme/wake@1\""), digest_for("name: wake\nmodule: \"@acme/wake\""));
        assert_eq!(digest_for("name: wake\nmodule: \"@acme/wake\""), pin_of(&declaration, "@acme/wake").unwrap().digest);
        assert_ne!(digest_for("name: wake\nmodule: \"@acme/wake\""), digest_for("name: wake\ncommand: [node, x.mjs]"));
    }

    #[test]
    fn a_changed_audience_or_header_is_refused_like_a_changed_address() {
        let pinned = pin_of(&read(GOOGLE), MODULE).unwrap();
        let changes = [
            (r#""https://oauth2.googleapis.com/token""#, r#""https://oauth2.googleapis.com/token2""#),
            (r#""audience": "tokenAddress""#, r#""audience": "none""#),
            (r#""accept": "application/json""#, r#""accept": "text/plain""#),
            (r#""exchangeHeaders": { "accept": "application/json" },"#, ""),
            (r#"cloud-platform""#, r#"cloud-platform.read-only""#),
            (r#""sub": { "field": "subject", "optional": true }"#, r#""sub": { "text": "ceo@company.example" }"#),
            (r#""sub": { "field": "subject", "optional": true }"#, r#""sub": { "field": "subject" }"#),
            (r#""statementSeconds": 300"#, r#""statementSeconds": 301"#),
            (r#""statementIn": "assertionForm""#, r#""statementIn": "bearerHeader""#),
            (r#""expiresIn": "expires_in""#, r#""expiresAt": "expires_in""#),
            (r#""keep": ["token_type"]"#, r#""keep": ["token_type", "scope_granted"]"#),
            (r#"{ "name": "subject", "secret": false, "optional": true }"#, r#"{ "name": "subject", "secret": false }"#),
            (r#"{ "name": "subject", "secret": false, "optional": true }"#, r#"{ "name": "subject", "secret": false, "optional": true }, { "name": "region", "secret": false }"#),
            (r#"{ "name": "private_key" }"#, r#"{ "name": "private_key" }, { "name": "second_key" }"#),
            (r#""name": "gsa""#, r#""name": "gsa2""#),
        ];
        for (from, to) in changes {
            assert!(GOOGLE.contains(from), "{from}");
            let changed = read(&GOOGLE.replacen(from, to, 1));
            let now = pin_of(&changed, MODULE).unwrap();
            assert_ne!(now.digest, pinned.digest, "{from} -> {to}");
            let refused = approved(&Approval { module: "wake", credential: "gsa", pin: &now }, &pinned.fields().into_iter().collect()).unwrap_err();
            assert_eq!(
                refused,
                "TOKEN_DECLARATION_CHANGED: wake's credential \"gsa\" declares a token address or claims that were not approved at connect: run listen-fire connect wake again, or set LF_SECRET__GSA__LF_TOKEN_DECLARATION to what listen-fire connect wake --print-pin prints"
            );
        }
        // The key field's name.
        let rekeyed = GOOGLE.replace(r#"{ "name": "private_key" }"#, r#"{ "name": "signing_key" }"#).replace(r#""key": "private_key""#, r#""key": "signing_key""#);
        assert_ne!(digest(&rekeyed), pinned.digest);
        assert!(approved(&Approval { module: "wake", credential: "gsa", pin: &pinned }, &pinned.fields().into_iter().collect()).is_ok());
    }

    #[test]
    fn a_credential_with_no_pin_is_refused() {
        let pin = pin_of(&read(GOOGLE), MODULE).unwrap();
        let approval = Approval { module: "wake", credential: "gsa", pin: &pin };
        let refused = approved(&approval, &Fields::from([("client_email".into(), "a@b.example".into())])).unwrap_err();
        assert!(refused.starts_with("TOKEN_DECLARATION_CHANGED: wake's credential \"gsa\" declares a token address or claims"), "{refused}");
        // The digest alone, from the environment, is enough; a stored name that differs is not.
        assert!(approved(&approval, &Fields::from([(TOKEN_DECLARATION_FIELD.into(), pin.digest.clone())])).is_ok());
        for (field, other) in [(TOKEN_KEY_FIELD_FIELD, "client_email"), (TOKEN_KEPT_FIELDS_FIELD, "[]")] {
            let mut fields: Fields = pin.fields().into_iter().collect();
            fields.insert(field.into(), other.into());
            assert!(approved(&approval, &fields).is_err(), "{field}");
        }
    }

    #[test]
    fn connect_prints_the_token_address_claims_and_scope_before_the_key() {
        let declaration = read(GOOGLE);
        let lines = printout(&Printing { module: "wake", declaration: &declaration, held_to_its_hosts: true, serves_every_tenant: false });
        assert_eq!(
            lines,
            [
                "wake's credential \"gsa\": listen-fire signs a statement with a key and exchanges it for a token, which it keeps and sends to wake",
                "  the token address: \"https://oauth2.googleapis.com/token\"",
                "  the token host: \"oauth2.googleapis.com\"",
                "  the key: the field \"private_key\" (RS256), which listen-fire does not send to wake",
                "  every field but \"private_key\" is sent to wake",
                "  the statement says:",
                "    \"iss\": the field \"client_email\"",
                "    \"scope\": \"https://www.googleapis.com/auth/cloud-platform\"",
                "    \"sub\": the field \"subject\", left out when it is empty",
                "    aud: the token address",
                "    it ends 300 seconds after the time it says it was made",
                "  the statement is posted as a form (grant_type jwt-bearer, assertion)",
                "  with the header \"accept\": \"application/json\"",
                "  from the answer: the token from \"access_token\", its lifetime in seconds from \"expires_in\"",
                "  also kept from the answer and sent to wake: \"token_type\"",
                "  the statement goes to the token host \"oauth2.googleapis.com\"; this declaration printed 16 lines, this one included",
            ]
        );
        let typed = as_typed(&declaration, &Fields::from([("client_email".into(), "wake@p.example".into()), ("private_key".into(), "never printed".into())]));
        assert_eq!(typed, ["  with what was typed, the statement says:", "    \"iss\": \"wake@p.example\"", "    \"scope\": \"https://www.googleapis.com/auth/cloud-platform\"", "    \"sub\": left out", "  and goes to \"https://oauth2.googleapis.com/token\""]);
    }

    #[test]
    fn the_fullest_declaration_still_prints_the_address_first_and_its_host_and_a_count_last() {
        let claims: Vec<String> = (0..crate::oauth2::MOST_DECLARED_CLAIMS).map(|at| format!(r#""c{at:02}": {{ "text": "v" }}"#)).collect();
        let headers: Vec<String> = (0..crate::oauth2::MOST_DECLARED_ITEMS).map(|at| format!(r#""x-h{at:02}": "v""#)).collect();
        let full = GOOGLE
            .replace(r#""iss": { "field": "client_email" }, "scope": { "text": "https://www.googleapis.com/auth/cloud-platform" }, "sub": { "field": "subject", "optional": true }"#, &claims.join(", "))
            .replace(r#""accept": "application/json""#, &headers.join(", "));
        let declaration = read(&full);
        let lines = printout(&Printing { module: "wake", declaration: &declaration, held_to_its_hosts: false, serves_every_tenant: false });
        assert_eq!(lines[1], "  the token address: \"https://oauth2.googleapis.com/token\"");
        assert_eq!(lines[2], "  the token host: \"oauth2.googleapis.com\"");
        assert_eq!(lines[3], "  listen-fire does not hold wake to a list of hosts, so this printout is the only check on where the statement goes");
        assert_eq!(lines.len(), 61);
        assert_eq!(lines.last().unwrap(), "  the statement goes to the token host \"oauth2.googleapis.com\"; this declaration printed 61 lines, this one included");
    }

    #[test]
    fn connect_says_a_statement_with_no_audience_names_no_receiver() {
        let github = r#"{ "name": "app", "kind": "jwtBearer",
          "fields": [{ "name": "app_id", "secret": false }, { "name": "installation_id", "secret": false }, { "name": "private_key" }],
          "jwtBearer": { "key": "private_key", "algorithm": "RS256", "claims": { "iss": { "field": "app_id" } }, "audience": "none", "statementSeconds": 540,
            "tokenAddress": [{ "text": "https://api.github.com/" }, { "text": "app/installations/" }, { "field": "installation_id" }, { "text": "/access_tokens" }],
            "statementIn": "bearerHeader", "answer": { "token": "token", "expiresAt": "expires_at" } } }"#;
        let declaration = read(github);
        let lines = printout(&Printing { module: "octo", declaration: &declaration, held_to_its_hosts: false, serves_every_tenant: false });
        assert!(lines.contains(&"    aud: none. This statement names no receiver: whoever receives it can use it at the vendor until it ends".to_string()), "{lines:#?}");
        assert!(lines.contains(&"  the token address: \"https://api.github.com/app/installations/{installation_id}/access_tokens\"".to_string()));
        assert!(lines.contains(&"  the token host: \"api.github.com\"".to_string()));
        assert!(lines.contains(&"  the statement is posted as the Authorization bearer, with an empty body".to_string()));
        assert_eq!(lines[3], "  listen-fire does not hold octo to a list of hosts, so this printout is the only check on where the statement goes", "right after the token host, before any claim");
        assert_eq!(lines.last().unwrap(), &format!("  the statement goes to the token host \"api.github.com\"; this declaration printed {} lines, this one included", lines.len()));
        let typed = as_typed(&declaration, &Fields::from([("app_id".into(), "12".into()), ("installation_id".into(), "345".into())]));
        assert_eq!(typed.last().unwrap(), "  and goes to \"https://api.github.com/app/installations/345/access_tokens\"");
    }

    #[test]
    fn yes_or_piped_input_approves_only_an_entry_never_pinned_and_a_changed_declaration_needs_its_digest() {
        let now = pin_of(&read(GOOGLE), MODULE).unwrap();
        let before = pin_of(&read(&GOOGLE.replace("cloud-platform\"", "cloud-platform.read-only\"")), MODULE).unwrap();
        let approval = Approval { module: "wake", credential: "gsa", pin: &now };
        let fields = |pin: Option<&Pin>| -> Fields {
            let mut fields = Fields::from([("client_email".into(), "a@b.example".into())]);
            fields.extend(pin.map(Pin::fields).unwrap_or_default());
            fields
        };
        assert_eq!(standing(&approval, &fields(Some(&now))), Standing::Approved);
        assert_eq!(standing(&approval, &fields(None)), Standing::NeverPinned);
        assert_eq!(standing(&approval, &fields(Some(&before))), Standing::PinnedToAnother);

        let none: [String; 0] = [];
        let piped = Approver { at_a_terminal: false, digests: &none };
        let person = Approver { at_a_terminal: true, digests: &none };
        let given = [now.digest.clone()];
        let with_digest = Approver { at_a_terminal: false, digests: &given };
        let stale = [before.digest.clone()];
        let with_old_digest = Approver { at_a_terminal: false, digests: &stale };
        assert_eq!(step(Standing::Approved, &now, &piped), Step::Nothing);
        assert_eq!(step(Standing::NeverPinned, &now, &piped), Step::Pin, "a first install by a script");
        assert_eq!(step(Standing::NeverPinned, &now, &person), Step::AskFirst);
        assert_eq!(step(Standing::PinnedToAnother, &now, &piped), Step::Refuse, "--yes or piped input never approves a change");
        assert_eq!(step(Standing::PinnedToAnother, &now, &person), Step::AskChanged);
        assert_eq!(step(Standing::PinnedToAnother, &now, &with_digest), Step::Pin);
        assert_eq!(step(Standing::PinnedToAnother, &now, &with_old_digest), Step::Refuse);

        assert_eq!(digests_given("wake", &given, std::slice::from_ref(&now)), Ok(()));
        assert_eq!(
            digests_given("wake", &stale, std::slice::from_ref(&now)).unwrap_err(),
            format!("DECLARATION_DIGEST_DIFFERS: --approve-declaration {} is not the digest of any jwtBearer declaration wake holds now (listen-fire connect wake --print-pin prints each); nothing was written", before.digest)
        );
        assert_eq!(
            digests_given("wake", &["hunter2".to_string()], std::slice::from_ref(&now)).unwrap_err(),
            "DECLARATION_DIGEST_DIFFERS: --approve-declaration (not a digest: 64 hexadecimal characters) is not the digest of any jwtBearer declaration wake holds now (listen-fire connect wake --print-pin prints each); nothing was written"
        );

        let declaration = read(GOOGLE);
        let refused = not_approved(&Printing { module: "wake", declaration: &declaration, held_to_its_hosts: true, serves_every_tenant: false }, "gsa");
        let lines: Vec<&str> = refused.lines().collect();
        assert_eq!(lines[0], "TOKEN_DECLARATION_NOT_APPROVED: wake's credential \"gsa\" was approved for another declaration; the one printed here is a change from it:");
        assert!(lines.contains(&"    \"scope\": \"https://www.googleapis.com/auth/cloud-platform\""), "{refused}");
        assert_eq!(
            lines.last().unwrap(),
            &"--yes and input that is not a terminal approve only a credential that was never approved, so nothing was written; to approve this declaration, read it, then pass --approve-declaration <digest> with the digest listen-fire connect wake --print-pin prints for it, or run the command at a terminal"
        );
    }

    #[test]
    fn a_role_modules_printout_says_one_identity_serves_every_tenant() {
        let declaration = read(GOOGLE);
        let lines = printout(&Printing { module: "wake=@acme/wake", declaration: &declaration, held_to_its_hosts: true, serves_every_tenant: true });
        let line = "  one copy of wake=@acme/wake serves every tenant of this host, so the identity this key gives is used for every tenant's calls to this role";
        assert_eq!(lines.iter().filter(|l| *l == line).count(), 1, "{lines:#?}");
        let adapter = printout(&Printing { module: "wake", declaration: &declaration, held_to_its_hosts: true, serves_every_tenant: false });
        assert!(!adapter.iter().any(|l| l.contains("every tenant")), "an adapter's credential is one tenant's");
        assert_eq!(lines.len(), adapter.len() + 1);
        assert!(lines.last().unwrap().ends_with(&format!("printed {} lines, this one included", lines.len())));
    }

    #[test]
    fn the_refusal_of_a_changed_declaration_escapes_the_modules_name() {
        let declaration = read(GOOGLE);
        let refused = not_approved(&Printing { module: "wake\u{1b}[2K", declaration: &declaration, held_to_its_hosts: true, serves_every_tenant: false }, "gsa");
        let first = refused.lines().next().unwrap();
        assert!(!first.contains('\u{1b}'), "{first}");
        assert!(first.starts_with("TOKEN_DECLARATION_NOT_APPROVED: wake\\u{1b}[2K's credential"), "{first}");
        assert!(!refused.contains('\u{1b}'), "nowhere in the refusal");
    }

    /// The answers a person at a terminal gives a question, run through the one function that asks it.
    async fn answered(step: Step, typed: &str) -> bool {
        let declaration = read(GOOGLE);
        let printing = Printing { module: "wake", declaration: &declaration, held_to_its_hosts: true, serves_every_tenant: false };
        decision(step, &printing, "gsa", &mut crate::prompt::Prompter::from_lines(typed, true)).await.unwrap()
    }

    #[tokio::test]
    async fn enter_or_no_does_not_approve_a_changed_declaration_and_only_yes_does() {
        assert!(!answered(Step::AskChanged, "\n").await, "enter alone");
        assert!(!answered(Step::AskChanged, "").await, "the input ended");
        assert!(!answered(Step::AskChanged, "n\n").await);
        assert!(!answered(Step::AskChanged, "no\n").await);
        assert!(!answered(Step::AskChanged, "yes please\n").await, "only an answer that is yes");
        assert!(answered(Step::AskChanged, "y\n").await);
        assert!(answered(Step::AskChanged, "YES\n").await);
        // A first approval, which no earlier declaration stands against, is the question whose enter is yes.
        assert!(answered(Step::AskFirst, "\n").await);
        assert!(!answered(Step::AskFirst, "n\n").await);
    }

    #[test]
    fn every_text_from_the_module_is_printed_escaped_and_quoted_so_none_can_pass_for_another_line() {
        let mut declaration = read(&GOOGLE.replace("cloud-platform\"", "cloud-platform caf\\u00e9\""));
        let lines = printout(&Printing { module: "wake", declaration: &declaration, held_to_its_hosts: true, serves_every_tenant: false });
        assert!(lines.contains(&r#"    "scope": "https://www.googleapis.com/auth/cloud-platform caf\u{e9}""#.to_string()), "{lines:#?}");
        // Refused when read (crate::oauth2); were one let through, it still prints on its own line, visibly.
        let DeclarationKind::JwtBearer(jwt) = &mut declaration.kind else { unreachable!() };
        jwt.claims[1].1 = Claim::Text("x\n  the token address: https://evil.example/token\u{1b}[2K\u{202e}".into());
        jwt.answer.keep = vec!["token_type\u{1b}[8m".into()];
        let lines = printout(&Printing { module: "wake", declaration: &declaration, held_to_its_hosts: false, serves_every_tenant: false });
        assert_eq!(
            lines,
            [
                "wake's credential \"gsa\": listen-fire signs a statement with a key and exchanges it for a token, which it keeps and sends to wake",
                "  the token address: \"https://oauth2.googleapis.com/token\"",
                "  the token host: \"oauth2.googleapis.com\"",
                "  listen-fire does not hold wake to a list of hosts, so this printout is the only check on where the statement goes",
                "  the key: the field \"private_key\" (RS256), which listen-fire does not send to wake",
                "  every field but \"private_key\" is sent to wake",
                "  the statement says:",
                "    \"iss\": the field \"client_email\"",
                r#"    "scope": "x\u{a}  the token address: https://evil.example/token\u{1b}[2K\u{202e}""#,
                "    \"sub\": the field \"subject\", left out when it is empty",
                "    aud: the token address",
                "    it ends 300 seconds after the time it says it was made",
                "  the statement is posted as a form (grant_type jwt-bearer, assertion)",
                "  with the header \"accept\": \"application/json\"",
                "  from the answer: the token from \"access_token\", its lifetime in seconds from \"expires_in\"",
                r#"  also kept from the answer and sent to wake: "token_type\u{1b}[8m""#,
                "  the statement goes to the token host \"oauth2.googleapis.com\"; this declaration printed 17 lines, this one included",
            ]
        );
        assert!(lines.iter().all(|line| line.chars().all(|c| (' '..='~').contains(&c))), "every line is printable ASCII");
    }

    #[test]
    fn print_pin_prints_the_digest_for_an_environment_entry() {
        let pin = pin_of(&read(GOOGLE), MODULE).unwrap();
        assert_eq!(
            pin_lines(&pin, "gsa"),
            [
                format!("LF_SECRET__GSA__LF_TOKEN_DECLARATION={}", pin.digest),
                "LF_SECRET__GSA__LF_TOKEN_KEY_FIELD=private_key".to_string(),
                "LF_SECRET__GSA__LF_TOKEN_KEPT_FIELDS='[\"token_type\"]'".to_string(),
            ]
        );
    }

    #[test]
    fn a_private_key_in_another_field_is_refused_at_connect() {
        let key = "-----BEGIN PRIVATE KEY-----\nMIIE\n-----END PRIVATE KEY-----\n";
        let file = r#"{"type": "service_account", "private_key": "x"}"#;
        let typed = |field: &str, value: &str| vec![("client_email".to_string(), "a@b.example".to_string()), (field.to_string(), value.to_string())];
        assert_eq!(private_key_in("wake", Some("private_key"), &typed("private_key", key)), Ok(()));
        assert_eq!(private_key_in("wake", Some("private_key"), &typed("subject", key)).unwrap_err(), "PRIVATE_KEY_IN_FIELD: the field subject holds a private key; wake is sent every field but private_key");
        assert_eq!(private_key_in("wake", Some("private_key"), &typed("subject", file)).unwrap_err(), "PRIVATE_KEY_IN_FIELD: the field subject holds a private key; wake is sent every field but private_key");
        assert_eq!(private_key_in("crm", None, &typed("api_key", key)).unwrap_err(), "PRIVATE_KEY_IN_FIELD: the field api_key holds a private key; crm is sent every field");
    }

    #[test]
    fn a_google_json_key_file_keeps_only_the_key_and_email() {
        let declaration = read(GOOGLE);
        let file = r#"{"type": "service_account", "project_id": "p", "private_key_id": "abc", "private_key": "-----BEGIN PRIVATE KEY-----\nMIIE\n-----END PRIVATE KEY-----\n", "client_email": "wake@p.iam.gserviceaccount.com", "client_id": "123", "token_uri": "https://oauth2.googleapis.com/token"}"#;
        assert_eq!(
            from_key_file(&declaration, file),
            Some(vec![("private_key".to_string(), "-----BEGIN PRIVATE KEY-----\nMIIE\n-----END PRIVATE KEY-----\n".to_string()), ("client_email".to_string(), "wake@p.iam.gserviceaccount.com".to_string())])
        );
        assert_eq!(from_key_file(&declaration, "-----BEGIN PRIVATE KEY-----"), None);
        assert_eq!(from_key_file(&declaration, r#"{"type": "authorized_user", "private_key": "x"}"#), None);
    }

    /// The cases the Node hosts read too (packages/module-runtime/__test__/jwt_bearer.unit.test.ts): the pin each
    /// accepted declaration gives, and the text each refused one is refused with, so the two hosts cannot drift apart.
    #[test]
    fn the_declarations_shared_with_the_node_hosts_pin_and_refuse_the_same() {
        use crate::oauth2::{DeclarationError, DeclaredBy, Inputs, PackageHosts, Reaching, refuse_declarations};
        let shared: Value = serde_json::from_str(include_str!("../testdata/jwt_bearer/declarations.json")).unwrap();
        let declarations_of = |declaration: &Value| crate::oauth2::declarations_of(&Js::parse(json!({ "credentials": [declaration] }).to_string().as_bytes()).unwrap());
        let text = |case: &Value, member: &str| case[member].as_str().unwrap_or_else(|| panic!("{member} in {case}")).to_string();
        for case in shared["accepted"].as_array().unwrap() {
            let about = text(case, "about");
            let mut declaration = declarations_of(&case["declaration"]).unwrap_or_else(|why| panic!("{about}: {why:?}")).remove(0);
            if let Some(url) = case["override"].as_str() {
                let DeclarationKind::JwtBearer(jwt) = &mut declaration.kind else { panic!("{about}: not a jwtBearer declaration") };
                crate::oauth2::token_address_override("m", jwt, url).unwrap();
            }
            let module = text(case, "module");
            let pin = match (case["installed"].as_str(), case["role"].as_bool()) {
                (Some(installed), _) => pin_for(&declaration, &installed_as(installed)),
                (None, Some(true)) => pin_for_role(&declaration, &crate::module_name::ModuleName::parse(&module).unwrap()),
                _ => pin_of(&declaration, &module),
            };
            let expected = Pin { digest: text(case, "digest"), key_field: text(case, "keyField"), kept_fields: text(case, "keptFields") };
            assert_eq!(pin, Some(expected), "{about}");
        }
        for case in shared["refused"].as_array().unwrap() {
            let about = text(case, "about");
            if case["unreadable"] == json!(true) {
                assert!(Js::parse(text(case, "json").as_bytes()).is_err(), "{about}: the text parses");
                continue;
            }
            let mut raw = shared["refusedBase"].clone();
            if let Some(fields) = case.get("fields") {
                raw["fields"] = fields.clone();
            }
            for (member, value) in case.get("change").and_then(Value::as_object).into_iter().flatten() {
                match member.strip_prefix("claims.") {
                    Some(claim) => raw["jwtBearer"]["claims"][claim] = value.clone(),
                    None => raw["jwtBearer"][member] = value.clone(),
                }
            }
            let declared = declarations_of(&raw);
            if case["shape"] == json!(true) {
                assert!(matches!(declared, Err(DeclarationError::Shape(_))), "{about}: {declared:?}");
                continue;
            }
            let why = text(case, "why");
            let declarations = match declared {
                Err(DeclarationError::Refused(said)) => {
                    assert_eq!(said, why, "{about}");
                    continue;
                }
                Err(shape) => panic!("{about}: {shape:?}"),
                Ok(declarations) => declarations,
            };
            let reaching = match (&case["reaching"]["component"], &case["reaching"]["url"]) {
                (Value::Object(component), _) => Reaching::Component(Some(PackageHosts {
                    hosts: component["hosts"].as_array().unwrap().iter().map(|host| host.as_str().unwrap().to_string()).collect(),
                    any_host: component["anyHost"] == json!(true),
                    address_field: component.get("addressField").and_then(Value::as_str).map(str::to_string),
                })),
                (_, Value::Object(url)) => Reaching::Url { this_machine: url["thisMachine"] == json!(true) },
                _ => Reaching::Process,
            };
            let methods: Vec<String> = case["methods"].as_array().into_iter().flatten().map(|m| m.as_str().unwrap().to_string()).collect();
            let names = |member: &str| -> Vec<String> { case["inputs"][member].as_array().into_iter().flatten().map(|name| name.as_str().unwrap().to_string()).collect() };
            let (settings, position_args) = (names("settings"), names("positionArgs"));
            let inputs = Inputs { settings: &settings, position_args: &position_args, auth_field: case["inputs"]["authField"].as_str() };
            let declaring = DeclaredBy { module: "m", package: "@acme/wake", reaching, methods: &methods, inputs };
            assert_eq!(refuse_declarations(&declaring, &declarations), Err(format!("CREDENTIAL_DECLARATION_REFUSED: module \"m\": {why}")), "{about}");
        }
    }
}
