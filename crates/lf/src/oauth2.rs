//! OAuth 2 from what a module's manifest declares (`credentials[].oauth2`),
//! as movement-engine services/secrets/{oauth2,connect}.ts do it: the host's
//! generic refresh (the standard refresh-token grant at the declared token
//! URL), the authorize URL a person opens (state, PKCE), and the exchange of
//! the code the redirect brings back.

use crate::json::Js;
use crate::secrets::{folded, same_name};
use crate::secrets_family::Fields;

/// `WireCredentialField`.
#[derive(Debug, Clone, PartialEq)]
pub struct DeclaredField {
    pub name: String,
    pub label: Option<String>,
    /// Absent means secret.
    pub secret: Option<bool>,
    pub optional: Option<bool>,
}

/// `WireOAuth2Declaration`.
#[derive(Debug, Clone, PartialEq)]
pub struct OAuth2Declaration {
    pub authorize_url: String,
    pub token_url: String,
    pub scopes: Vec<String>,
    /// Where the client id and secret go on the token call: `basic` (absent) or `body`.
    pub client_auth: Option<ClientAuth>,
    pub pkce: bool,
    pub authorize_params: Vec<(String, String)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClientAuth {
    Basic,
    Body,
}

#[derive(Debug, Clone, PartialEq)]
pub enum DeclarationKind {
    Static,
    OAuth2(OAuth2Declaration),
    JwtBearer(JwtBearerDeclaration),
}

/// `WireJwtBearerDeclaration`: how listen-fire makes the credential's token.
/// It signs a statement with the `key` field and exchanges it at the token
/// address (RFC 7523). Data the host compares and copies, never a template.
#[derive(Debug, Clone, PartialEq)]
pub struct JwtBearerDeclaration {
    /// The declared field that holds the private key. A call leaves it out of the
    /// credential and the settings it sends the module, and refuses a bearer field
    /// that names it; the first manifest call, before this is read, tests the
    /// bearer's value for a private key's shape instead.
    pub key: String,
    pub algorithm: SigningAlgorithm,
    /// In the order the manifest lists them.
    pub claims: Vec<(String, Claim)>,
    pub audience: Audience,
    pub statement_seconds: u32,
    /// The first part is fixed text holding the whole origin.
    pub token_address: Vec<AddressPart>,
    pub statement_in: StatementIn,
    pub exchange_headers: Vec<(String, String)>,
    pub answer: TokenAnswer,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SigningAlgorithm {
    Rs256,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Claim {
    Text(String),
    Field { name: String, optional: bool },
}

/// What `aud` is set to, from the one address the statement is posted to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Audience {
    TokenAddress,
    TokenOrigin,
    TokenHost,
    None,
}

#[derive(Debug, Clone, PartialEq)]
pub enum AddressPart {
    Text(String),
    Field(String),
}

/// Where the signed statement goes on the exchange.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatementIn {
    /// `grant_type=urn:ietf:params:oauth:grant-type:jwt-bearer&assertion=…`
    AssertionForm,
    /// `Authorization: Bearer …`, with an empty body.
    BearerHeader,
}

/// How the exchange's answer reads.
#[derive(Debug, Clone, PartialEq)]
pub struct TokenAnswer {
    pub token: String,
    /// None: the host's longest lifetime.
    pub lifetime: Option<Lifetime>,
    /// Other answer fields copied onto the credential and sent to the module.
    pub keep: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Lifetime {
    /// The answer's field holding seconds.
    ExpiresIn(String),
    /// The answer's field holding an ISO time.
    ExpiresAt(String),
}

impl JwtBearerDeclaration {
    /// Every field the signing reads: the key, and each field a claim or the token address names.
    pub fn signing_fields(&self) -> impl Iterator<Item = &str> {
        let claims = self.claims.iter().filter_map(|(_, claim)| match claim {
            Claim::Field { name, .. } => Some(name.as_str()),
            Claim::Text(_) => None,
        });
        let address = self.token_address.iter().filter_map(|part| match part {
            AddressPart::Field(name) => Some(name.as_str()),
            AddressPart::Text(_) => None,
        });
        std::iter::once(self.key.as_str()).chain(claims).chain(address)
    }

    /// Every field the host writes from the exchange's answer: the token, its end, and the kept fields.
    pub fn answer_fields(&self) -> impl Iterator<Item = &str> {
        JWT_BEARER_TOKEN_FIELDS.into_iter().chain(self.answer.keep.iter().map(String::as_str))
    }

    /// The token address's host, from its first part (fixed text holding the whole origin).
    pub fn token_host(&self) -> Option<String> {
        match self.token_address.first()? {
            AddressPart::Text(text) => whole_origin(text)?.host_str().map(str::to_string),
            AddressPart::Field(_) => None,
        }
    }
}

/// The host fields stored beside a `jwtBearer` credential: the digest of the
/// declaration `connect` approved, the key field's name and the kept fields'
/// names it stored with it, and the last attempt at a token and its failure.
pub const TOKEN_DECLARATION_FIELD: &str = "lf_token_declaration";
pub const TOKEN_KEY_FIELD_FIELD: &str = "lf_token_key_field";
pub const TOKEN_KEPT_FIELDS_FIELD: &str = "lf_token_kept_fields";
pub const TOKEN_ATTEMPTED_AT_FIELD: &str = "lf_token_attempted_at";
pub const TOKEN_LAST_FAILURE_FIELD: &str = "lf_token_last_failure";
/// All five: text the host writes itself, which no failure text is redacted of.
pub const TOKEN_HOST_FIELDS: [&str; 5] = [TOKEN_DECLARATION_FIELD, TOKEN_KEY_FIELD_FIELD, TOKEN_KEPT_FIELDS_FIELD, TOKEN_ATTEMPTED_AT_FIELD, TOKEN_LAST_FAILURE_FIELD];

/// The token fields the host writes on a `jwtBearer` credential: there is no refresh token.
pub const JWT_BEARER_TOKEN_FIELDS: [&str; 2] = ["access_token", "expires_at"];

/// Names of other tokens a vendor's answer may carry. A `jwtBearer` credential keeps one token, `answer.token`; a
/// kept answer field that is another token's name would read as one the host holds (`oauth2` holds a refresh token).
const OTHER_TOKEN_FIELDS: [&str; 2] = ["refresh_token", "id_token"];

/// The error name of a declaration the host refuses when it reads a manifest.
pub const DECLARATION_REFUSED: &str = "CREDENTIAL_DECLARATION_REFUSED";
/// The error name of a module's update to a field the host signs with.
pub const UPDATE_REFUSED: &str = "CREDENTIAL_UPDATE_REFUSED";

/// Headers listen-fire sets on the exchange itself, that carry a credential, or that act on the connection (hop by hop).
const RESERVED_EXCHANGE_HEADERS: [&str; 16] = [
    "authorization",
    "host",
    "content-length",
    "content-type",
    "content-encoding",
    "cookie",
    "proxy-authorization",
    "x-serverless-authorization",
    "transfer-encoding",
    "te",
    "connection",
    "user-agent",
    "keep-alive",
    "proxy-connection",
    "trailer",
    "upgrade",
];

/// The most characters a name (a field, claim, header or answer member's name) and a text (a claim's or address
/// part's fixed text, a label, a header's value) in a `jwtBearer` declaration may hold. Every one is printed for a
/// person to approve; past these a declaration could scroll the lines that matter out of sight. Google's longest
/// scope list and token address are well under a text's.
pub const MOST_DECLARED_NAME_CHARS: usize = 128;
pub const MOST_DECLARED_TEXT_CHARS: usize = 2048;
/// The most claims, and the most of each other list or map a `jwtBearer` declaration carries (its fields, token
/// address parts, exchange headers), so that the printout of what a person approves stays bounded (64 lines at
/// most). It may not fit one screen; the token host is on its third line and on its last, so both stay in sight.
pub const MOST_DECLARED_CLAIMS: usize = 32;
pub const MOST_DECLARED_ITEMS: usize = 16;

/// The claims listen-fire sets from the address and the clock.
const HOST_CLAIMS: [&str; 4] = ["aud", "iat", "exp", "nbf"];
/// Names no claim may have: a JavaScript host would drop or shadow a member of one of them, so the two hosts would
/// not sign the same statement.
const CLAIM_NAMES_REFUSED: [&str; 3] = ["__proto__", "constructor", "prototype"];

/// `WireCredentialDeclaration`: a credential the module needs.
#[derive(Debug, Clone, PartialEq)]
pub struct Declaration {
    pub name: String,
    pub kind: DeclarationKind,
    pub fields: Vec<DeclaredField>,
}

impl Declaration {
    pub fn oauth2(&self) -> Option<&OAuth2Declaration> {
        match &self.kind {
            DeclarationKind::OAuth2(o) => Some(o),
            DeclarationKind::Static | DeclarationKind::JwtBearer(_) => None,
        }
    }

    pub fn jwt_bearer(&self) -> Option<&JwtBearerDeclaration> {
        match &self.kind {
            DeclarationKind::JwtBearer(j) => Some(j),
            DeclarationKind::Static | DeclarationKind::OAuth2(_) => None,
        }
    }
}

/// Why a manifest's credentials were not taken: not the protocol's shape, or a shape the host refuses.
#[derive(Debug, Clone, PartialEq)]
pub enum DeclarationError {
    Shape(String),
    /// Names the member and never a value.
    Refused(String),
}

impl From<&str> for DeclarationError {
    fn from(expected: &str) -> Self {
        DeclarationError::Shape(expected.to_string())
    }
}

impl From<String> for DeclarationError {
    fn from(expected: String) -> Self {
        DeclarationError::Shape(expected)
    }
}

impl DeclarationError {
    /// The text a refusal of `module`'s manifest says: a shape error in the words `shape` gives, else the refusal by name.
    pub fn text(self, module: &str, shape: impl FnOnce(&str) -> String) -> String {
        match self {
            DeclarationError::Shape(expected) => shape(&expected),
            DeclarationError::Refused(why) => format!("{DECLARATION_REFUSED}: module \"{module}\": {why}"),
        }
    }
}

/// What a module's package lets its credentials declare, beside the manifest itself.
pub struct DeclaredBy<'d> {
    /// The external's name.
    pub module: &'d str,
    /// The package a refusal names (`@lf/cloud-tasks`), else the external's name.
    pub package: &'d str,
    /// How the module is reached.
    pub reaching: Reaching,
    /// The methods the manifest lists.
    pub methods: &'d [String],
    /// What else the module is handed by name.
    pub inputs: Inputs<'d>,
}

/// The names, beside its credentials' fields, under which a module is handed a value of its install.
#[derive(Default)]
pub struct Inputs<'i> {
    /// The settings its manifest declares.
    pub settings: &'i [String],
    /// The construction args its manifest declares as entry positions.
    pub position_args: &'i [String],
    /// The field of its install a served module is sent as its bearer (its settings file's `auth.field`).
    pub auth_field: Option<&'i str>,
}

/// The fields the `jwtBearer` declarations of one module name as their key, and
/// the key fields `credential add` stored on the entries a call reads. A call
/// hands the module none of them, as a setting, as any credential's field or as
/// the bearer, whatever else also names them.
pub struct Withheld<'d> {
    keys: Vec<&'d str>,
}

impl<'d> Withheld<'d> {
    pub fn of(declarations: &'d [Declaration]) -> Withheld<'d> {
        Withheld { keys: declarations.iter().filter_map(Declaration::jwt_bearer).map(|jwt| jwt.key.as_str()).collect() }
    }

    /// With the stored names too: at a module's first call no declaration has been read yet.
    pub fn and_stored(mut self, stored: &'d [String]) -> Withheld<'d> {
        for name in stored {
            if !self.holds(name) {
                self.keys.push(name);
            }
        }
        self
    }

    pub fn holds(&self, name: &str) -> bool {
        self.keys.iter().any(|key| same_name(key, name))
    }

    /// The key fields' names, as declared.
    pub fn keys(&self) -> &[&'d str] {
        &self.keys
    }
}

/// The key field names stored on `entries` (`lf_token_key_field`), wherever they come from.
pub fn stored_key_fields<'f>(entries: impl Iterator<Item = &'f Fields>) -> Vec<String> {
    entries.filter_map(|fields| fields.iter().find(|(name, _)| same_name(name, TOKEN_KEY_FIELD_FIELD)).map(|(_, value)| value.clone())).filter(|name| !name.is_empty()).collect()
}

/// What a WebAssembly module's package declares it reaches.
#[derive(Debug, Clone, PartialEq)]
pub struct PackageHosts {
    /// `lf.reaches`.
    pub hosts: Vec<String>,
    /// `lf.reachesAnyHost`.
    pub any_host: bool,
    /// `lf.addressField`: the credential field whose address its user lends it.
    pub address_field: Option<String>,
}

/// How a module is reached, as far as what its credentials may declare.
pub enum Reaching {
    /// A WebAssembly module, held to the hosts its package lists; None when none were given, which
    /// refuses a `jwtBearer` declaration rather than let it pass unheld.
    Component(Option<PackageHosts>),
    /// Served as its own process on this machine, which can read the secrets file anyway.
    Process,
    /// Reached at its URL: on this machine (a loopback address or a socket), or not.
    Url { this_machine: bool },
}

/// The token fields every OAuth 2 credential holds (`OAUTH2_TOKEN_FIELDS`).
pub const OAUTH2_TOKEN_FIELDS: [&str; 3] = ["access_token", "refresh_token", "expires_at"];

/// The `credentials` of a manifest answer, held to the protocol's schema.
pub fn declarations_of(manifest: &Js) -> Result<Vec<Declaration>, DeclarationError> {
    let Some(raw) = manifest.get("credentials") else { return Ok(Vec::new()) };
    let items = raw.as_array().ok_or("credentials: expected an array")?;
    let declarations: Vec<Declaration> = items.iter().map(declaration_of).collect::<Result<_, _>>()?;
    // A call takes the first of a name, and the environment matches names ignoring case.
    for (at, declaration) in declarations.iter().enumerate() {
        if declarations[..at].iter().any(|earlier| same_name(&earlier.name, &declaration.name)) {
            return Err(format!("credentials: `{}` is declared twice", declaration.name).into());
        }
    }
    Ok(declarations)
}

/// What a module's declarations may say given its package and its methods,
/// for every kind of module: no field named as one listen-fire keeps, and a
/// `jwtBearer` credential only from a module whose token address its package
/// lists and that cannot send the token anywhere it likes.
pub fn refuse_declarations(declaring: &DeclaredBy<'_>, declarations: &[Declaration]) -> Result<(), String> {
    let DeclaredBy { module, package, reaching, methods, inputs } = declaring;
    if let Some(field) = declarations.iter().flat_map(|d| &d.fields).find(|f| is_lf_name(&f.name)) {
        let named = field.name.to_ascii_lowercase();
        return Err(format!("{DECLARATION_REFUSED}: module \"{module}\" declares a credential field named {named}, which listen-fire keeps for itself"));
    }
    let refused = |why: String| format!("{DECLARATION_REFUSED}: module \"{module}\": {why}");
    for declaration in declarations {
        let Some(jwt) = declaration.jwt_bearer() else { continue };
        let names_the_key = |member: &str, name: &str| {
            refused(format!("{member}: {name} names the key of the jwtBearer credential \"{}\"; listen-fire signs with that field and does not send it to the module", declaration.name))
        };
        let is_key = |name: &&String| same_name(name, &jwt.key);
        if let Some(setting) = inputs.settings.iter().find(is_key) {
            return Err(names_the_key("settings", setting));
        }
        if let Some(arg) = inputs.position_args.iter().find(is_key) {
            return Err(names_the_key("positionArgs", arg));
        }
        if let Some(field) = inputs.auth_field.filter(|field| same_name(field, &jwt.key)) {
            return Err(names_the_key("auth.field", field));
        }
        for other in declarations.iter().filter(|other| !std::ptr::eq(*other, declaration)) {
            if let Some(field) = other.fields.iter().find(|f| is_key(&&f.name)) {
                return Err(names_the_key(&format!("credentials.{}.fields", other.name), &field.name));
            }
        }
    }
    for jwt in declarations.iter().filter_map(Declaration::jwt_bearer) {
        if methods.iter().any(|m| m == "refreshCredential") {
            return Err(refused(format!("credentials.kind: {package} answers refreshCredential, so it cannot declare a jwtBearer credential, whose token listen-fire makes")));
        }
        let hosts = match reaching {
            Reaching::Component(Some(hosts)) => hosts,
            Reaching::Component(None) => {
                return Err(refused(format!("credentials.kind: listen-fire was given no list of the hosts {package} reaches, so it cannot hold a jwtBearer credential's token address to it")));
            }
            Reaching::Process | Reaching::Url { this_machine: true } => continue,
            Reaching::Url { this_machine: false } => {
                return Err(refused(format!("credentials.kind: {package} is reached at a URL that is not this machine, so it cannot declare a jwtBearer credential")));
            }
        };
        if hosts.any_host {
            return Err(refused(format!("credentials.kind: {package} may reach any host, so it cannot declare a jwtBearer credential, whose token it would be sent")));
        }
        if let Some(field) = &hosts.address_field {
            return Err(refused(format!(
                "credentials.kind: {package} may reach the address its user types in its credential field \"{field}\", so it cannot declare a jwtBearer credential, whose token it would be sent"
            )));
        }
        let host = jwt.token_host().unwrap_or_default();
        if !hosts.hosts.iter().any(|listed| listed.eq_ignore_ascii_case(&host)) {
            return Err(refused(format!("credentials.jwtBearer.tokenAddress: {host} is not among the hosts {package} lists")));
        }
    }
    Ok(())
}

/// A name listen-fire keeps for itself on a credential entry, in any case.
fn is_lf_name(name: &str) -> bool {
    folded(name).starts_with("lf_")
}

/// A field the host writes or reads as its own, in any case: never one a claim or a token address may name, nor a kept answer field.
fn is_host_field(name: &str) -> bool {
    is_lf_name(name) || crate::externals::CONFIGURATION_FIELDS.iter().any(|field| same_name(field, name)) || is_token_field(name)
}

/// A field the host reads as its user's configuration, in any case.
fn reads_as_configuration(name: &str) -> bool {
    crate::externals::is_configuration(name)
}

/// A field the host reads or writes as its own on a credential, in any case: a host field, an install's outgoing
/// auth, or another token an OAuth sign-in keeps. A module's address field may name none of them.
pub(crate) fn is_read_by_the_host(name: &str) -> bool {
    is_host_field(name) || crate::outgoing_auth::OUTGOING_FIELDS.iter().chain(&OTHER_TOKEN_FIELDS).any(|field| same_name(field, name))
}

fn is_token_field(name: &str) -> bool {
    JWT_BEARER_TOKEN_FIELDS.iter().any(|field| same_name(field, name))
}

/// The origin `text` begins with, whole and followed by `/`, with no user name or password; parsed once.
fn whole_origin(text: &str) -> Option<url::Url> {
    let url = url::Url::parse(text).ok()?;
    let plain = url.username().is_empty() && url.password().is_none() && url.host_str().is_some();
    (plain && text.starts_with(&format!("{}/", url.origin().ascii_serialization()))).then_some(url)
}

/// Whether a host is this machine under any spelling the URL parser leaves: `localhost` (with a trailing dot, or
/// as the last label of a name), a loopback or unspecified address, and either mapped into IPv6. Private network
/// ranges are not checked. The Node hosts hold the same test (`namesThisMachine`, secrets/jwt_bearer.ts), and the
/// shared cases in testdata/jwt_bearer/declarations.json hold both to it.
fn names_this_machine(host: &url::Host<&str>) -> bool {
    let this = |ip: std::net::Ipv4Addr| ip.is_loopback() || ip.is_unspecified();
    match host {
        url::Host::Domain(name) => {
            let name = name.trim_end_matches('.');
            name.eq_ignore_ascii_case("localhost") || name.to_ascii_lowercase().ends_with(".localhost")
        }
        url::Host::Ipv4(ip) => this(*ip),
        url::Host::Ipv6(ip) => ip.is_loopback() || ip.is_unspecified() || ip.to_ipv4_mapped().is_some_and(this),
    }
}

/// The install's `oauth_token_url` in place of a `jwtBearer` credential's
/// declared token address. The operator typed it, so it may name a host the
/// package does not list, or plain HTTP to this machine.
pub fn token_address_override(module: &str, jwt: &mut JwtBearerDeclaration, url: &str) -> Result<(), String> {
    let field = crate::externals::TOKEN_URL_OVERRIDE_FIELD;
    if jwt.token_address.iter().any(|part| matches!(part, AddressPart::Field(_))) {
        return Err(format!("module \"{module}\": the install's {field} replaces the whole token address, so it is taken only when every part of the declared address is fixed text"));
    }
    let Some(parsed) = whole_origin(url) else {
        return Err(format!("module \"{module}\": the install's {field} must start with the whole origin, https://host/"));
    };
    let loopback = match parsed.host() {
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        Some(url::Host::Domain(name)) => name == "localhost",
        None => false,
    };
    if !(parsed.scheme() == "https" || (parsed.scheme() == "http" && loopback)) {
        return Err(format!("module \"{module}\": the install's {field} must be https, or http to this machine (127.0.0.1, [::1] or localhost)"));
    }
    jwt.token_address = vec![AddressPart::Text(url.to_string())];
    Ok(())
}

fn string_at(value: &Js, key: &str) -> Result<Option<String>, String> {
    match value.get(key) {
        None => Ok(None),
        Some(v) => v.as_str().map(|s| Some(s.to_string())).ok_or_else(|| format!("{key}: expected string")),
    }
}

fn bool_at(value: &Js, key: &str) -> Result<Option<bool>, String> {
    match value.get(key) {
        None => Ok(None),
        Some(Js::Bool(b)) => Ok(Some(*b)),
        Some(_) => Err(format!("{key}: expected boolean")),
    }
}

fn declaration_of(raw: &Js) -> Result<Declaration, DeclarationError> {
    let name = string_at(raw, "name")?.filter(|n| !n.is_empty()).ok_or("credentials.name: expected a credential name")?;
    let fields = raw
        .get("fields")
        .and_then(Js::as_array)
        .ok_or("credentials.fields: expected an array")?
        .iter()
        .map(|f| {
            Ok(DeclaredField {
                name: string_at(f, "name")?.filter(|n| !n.is_empty()).ok_or("credentials.fields.name: expected a non-empty string")?,
                label: string_at(f, "label")?,
                secret: bool_at(f, "secret")?,
                optional: bool_at(f, "optional")?,
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    let kind = match raw.get("kind").and_then(Js::as_str) {
        Some("static") => DeclarationKind::Static,
        Some("oauth2") => {
            let o = raw.get("oauth2").ok_or("credentials.oauth2: expected an object")?;
            let url_at = |key: &str| -> Result<String, String> {
                let text = string_at(o, key)?.ok_or_else(|| format!("credentials.oauth2.{key}: expected a URL"))?;
                url::Url::parse(&text).map_err(|_| format!("credentials.oauth2.{key}: expected a URL"))?;
                Ok(text)
            };
            let scopes = match o.get("scopes") {
                None => Vec::new(),
                Some(s) => s
                    .as_array()
                    .and_then(|items| items.iter().map(|i| i.as_str().filter(|s| !s.is_empty()).map(str::to_string)).collect::<Option<Vec<_>>>())
                    .ok_or("credentials.oauth2.scopes: expected an array of non-empty strings")?,
            };
            let client_auth = match string_at(o, "clientAuth")?.as_deref() {
                None => None,
                Some("basic") => Some(ClientAuth::Basic),
                Some("body") => Some(ClientAuth::Body),
                Some(_) => return Err("credentials.oauth2.clientAuth: expected basic or body".into()),
            };
            let authorize_params = match o.get("authorizeParams") {
                None => Vec::new(),
                Some(Js::Obj(map)) => map
                    .iter()
                    .map(|(k, v)| v.as_str().map(|v| (k.clone(), v.to_string())).ok_or("credentials.oauth2.authorizeParams: expected strings"))
                    .collect::<Result<Vec<_>, _>>()?,
                Some(_) => return Err("credentials.oauth2.authorizeParams: expected an object".into()),
            };
            DeclarationKind::OAuth2(OAuth2Declaration {
                authorize_url: url_at("authorizeUrl")?,
                token_url: url_at("tokenUrl")?,
                scopes,
                client_auth,
                pkce: bool_at(o, "pkce")?.unwrap_or(false),
                authorize_params,
            })
        }
        Some("jwtBearer") => {
            printable_as_it_is(raw, "credentials", Held::Name)?;
            DeclarationKind::JwtBearer(jwt_bearer_of(raw.get("jwtBearer").ok_or("credentials.jwtBearer: expected an object")?, &fields)?)
        }
        _ => return Err("credentials.kind: expected static, oauth2 or jwtBearer".into()),
    };
    Ok(Declaration { name, kind, fields })
}

/// Whether a string in a declaration is a name or a text, for the length it may have.
#[derive(Clone, Copy)]
enum Held {
    Name,
    Text,
}

/// A character that could end a printed line, move the cursor, hide what follows, reorder what is shown or
/// show nothing: C0 and C1 controls and DEL, the line and paragraph separators, the direction marks,
/// embeddings, overrides and isolates, and the zero width and invisible characters.
fn misleads_when_printed(c: char) -> bool {
    matches!(c,
        '\u{0}'..='\u{1f}' | '\u{7f}'..='\u{9f}' | '\u{ad}' | '\u{61c}' | '\u{180e}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
            | '\u{2060}'..='\u{2069}' | '\u{feff}')
}

/// Every string of a `jwtBearer` declaration, the names of its members included, refused by name (never shown) when
/// it holds a character that could hide, move or fake a printed line, or runs past its most characters: the
/// declaration is printed for a person to approve, and the pin then holds what they approved.
fn printable_as_it_is(value: &Js, member: &str, held: Held) -> Result<(), DeclarationError> {
    let refused = |why: String| Err(DeclarationError::Refused(why));
    match value {
        Js::Str(text) => {
            if let Some(c) = text.chars().find(|c| misleads_when_printed(*c)) {
                return refused(format!(
                    "{member}: holds U+{:04X}, a control, invisible or direction changing character; listen-fire prints a jwtBearer declaration for a person to approve, so its texts must print as they are",
                    u32::from(c)
                ));
            }
            let (most, what) = match held {
                Held::Name => (MOST_DECLARED_NAME_CHARS, "a name"),
                Held::Text => (MOST_DECLARED_TEXT_CHARS, "a text"),
            };
            if text.chars().count() > most {
                return refused(format!("{member}: is longer than {most} characters, the most {what} in a jwtBearer declaration may be"));
            }
            Ok(())
        }
        Js::Arr(items) => items.iter().enumerate().try_for_each(|(at, item)| printable_as_it_is(item, &format!("{member}[{at}]"), held)),
        Js::Obj(members) => {
            for (name, item) in members {
                printable_as_it_is(&Js::Str(name.clone()), &format!("{member}: a member's name"), Held::Name)?;
                let held = match name.as_str() {
                    "text" | "label" => Held::Text,
                    _ if member.ends_with(".exchangeHeaders") => Held::Text,
                    _ => Held::Name,
                };
                printable_as_it_is(item, &format!("{member}.{name}"), held)?;
            }
            Ok(())
        }
        Js::Null | Js::Bool(_) | Js::Num(_) => Ok(()),
    }
}

fn closed<T: Copy>(value: &Js, key: &str, names: &[(&str, T)]) -> Result<T, DeclarationError> {
    let given = value.get(key).and_then(Js::as_str);
    let expected = || names.iter().map(|(name, _)| *name).collect::<Vec<_>>().join(", ");
    names.iter().find(|(name, _)| Some(*name) == given).map(|(_, chosen)| *chosen).ok_or_else(|| format!("credentials.jwtBearer.{key}: expected one of {}", expected()).into())
}

/// A field a claim or the token address may name: declared, marked `"secret": false`, and none the host keeps or signs with.
fn plain_field<'f>(fields: &'f [DeclaredField], key: &str, name: &str) -> Option<&'f DeclaredField> {
    fields.iter().find(|f| f.name == name && f.secret == Some(false) && !same_name(&f.name, key) && !is_host_field(name))
}

fn not_plain(member: &str, field: &str) -> DeclarationError {
    DeclarationError::Refused(format!(
        "{member}: names {field}, which is secret, the key or a field listen-fire keeps; a claim or an address may only name a declared field marked \"secret\": false"
    ))
}

/// A `jwtBearer` block, read as data and held to section 4's rules (plans SIGN-DESIGN.md).
fn jwt_bearer_of(raw: &Js, fields: &[DeclaredField]) -> Result<JwtBearerDeclaration, DeclarationError> {
    let refused = |why: String| Err(DeclarationError::Refused(why));
    let counted = |member: &str, count: usize, most: usize| match count > most {
        true => Err(DeclarationError::Refused(format!("{member}: holds {count} entries, more than the {most} a jwtBearer declaration may, which is printed for a person to read whole"))),
        false => Ok::<(), DeclarationError>(()),
    };
    counted("credentials.fields", fields.len(), MOST_DECLARED_ITEMS)?;
    if let Some(Js::Obj(claims)) = raw.get("claims") {
        counted("credentials.jwtBearer.claims", claims.len(), MOST_DECLARED_CLAIMS)?;
    }
    if let Some(parts) = raw.get("tokenAddress").and_then(Js::as_array) {
        counted("credentials.jwtBearer.tokenAddress", parts.len(), MOST_DECLARED_ITEMS)?;
    }
    if let Some(Js::Obj(headers)) = raw.get("exchangeHeaders") {
        counted("credentials.jwtBearer.exchangeHeaders", headers.len(), MOST_DECLARED_ITEMS)?;
    }
    for (at, field) in fields.iter().enumerate() {
        if let Some(earlier) = fields[..at].iter().find(|earlier| same_name(&earlier.name, &field.name)) {
            return refused(format!("credentials.fields: {} and {} are one field to listen-fire, which matches field names ignoring case", earlier.name, field.name));
        }
    }
    if let Some(configuration) = fields.iter().find(|f| reads_as_configuration(&f.name)) {
        return refused(format!("credentials.fields: {} is read by listen-fire as its user's configuration, so a jwtBearer credential cannot declare it", configuration.name));
    }
    if let Some(token_field) = fields.iter().find(|f| is_token_field(&f.name)) {
        return refused(format!("credentials.fields: {} is written by listen-fire on a jwtBearer credential, so it cannot be declared", token_field.name));
    }
    let key = string_at(raw, "key")?.filter(|k| !k.is_empty()).ok_or("credentials.jwtBearer.key: expected a field name")?;
    if !fields.iter().any(|f| f.name == key && f.secret != Some(false)) {
        return refused(format!("credentials.jwtBearer.key: names {key}, which is not a declared secret field"));
    }
    let algorithm = closed(raw, "algorithm", &[("RS256", SigningAlgorithm::Rs256)])?;

    let Some(Js::Obj(raw_claims)) = raw.get("claims") else { return Err("credentials.jwtBearer.claims: expected an object".into()) };
    let mut claims = Vec::new();
    for (claim, value) in raw_claims {
        if CLAIM_NAMES_REFUSED.contains(&claim.as_str()) {
            return Err("credentials.jwtBearer.claims: a claim may not be named __proto__, constructor or prototype".into());
        }
        if HOST_CLAIMS.contains(&claim.as_str()) {
            return refused("credentials.jwtBearer.claims: aud, iat, exp and nbf are set by listen-fire, not declared".to_string());
        }
        let expected = || format!("credentials.jwtBearer.claims.{claim}: expected {{ \"text\": … }} or {{ \"field\": …, \"optional\"?: true }}");
        let read = match (string_at(value, "text").map_err(|_| expected())?, string_at(value, "field").map_err(|_| expected())?) {
            (Some(text), None) if value.get("optional").is_none() => Claim::Text(text),
            (None, Some(field)) => {
                if plain_field(fields, &key, &field).is_none() {
                    return Err(not_plain(&format!("credentials.jwtBearer.claims.{claim}"), &field));
                }
                Claim::Field { name: field, optional: bool_at(value, "optional").map_err(|_| expected())?.unwrap_or(false) }
            }
            _ => return Err(expected().into()),
        };
        claims.push((claim.clone(), read));
    }

    let audience = closed(
        raw,
        "audience",
        &[("tokenAddress", Audience::TokenAddress), ("tokenOrigin", Audience::TokenOrigin), ("tokenHost", Audience::TokenHost), ("none", Audience::None)],
    )?;
    // `300.0` and `3e2` are the JSON number 300 to the Node hosts, so a whole number written with a fraction part or an exponent reads here too.
    let seconds = match raw.get("statementSeconds") {
        Some(Js::Num(n)) => n.as_u64().or_else(|| n.as_f64().filter(|f| f.fract() == 0.0 && *f >= 0.0 && *f <= u32::MAX as f64).map(|f| f as u64)),
        _ => None,
    };
    let statement_seconds = seconds
        .filter(|s| (1..=3600).contains(s))
        .and_then(|s| u32::try_from(s).ok())
        .ok_or("credentials.jwtBearer.statementSeconds: expected a whole number from 1 to 3600")?;
    let backdate = crate::token_settings::settings().backdate_seconds;
    if u64::from(statement_seconds) <= backdate {
        return refused(format!(
            "credentials.jwtBearer.statementSeconds: {statement_seconds} is not more than {} ({backdate}), the seconds iat is set back by, so every statement would end before it is made",
            crate::token_settings::BACKDATE_SECONDS_ENV
        ));
    }

    let parts = raw.get("tokenAddress").and_then(Js::as_array).filter(|parts| !parts.is_empty()).ok_or("credentials.jwtBearer.tokenAddress: expected a list of parts")?;
    let mut token_address = Vec::new();
    for part in parts {
        let expected = || "credentials.jwtBearer.tokenAddress: expected parts { \"text\": … } or { \"field\": … }".to_string();
        token_address.push(match (string_at(part, "text").map_err(|_| expected())?, string_at(part, "field").map_err(|_| expected())?) {
            (Some(text), None) => AddressPart::Text(text),
            (None, Some(field)) => match plain_field(fields, &key, &field) {
                Some(_) => AddressPart::Field(field),
                None => return Err(not_plain("credentials.jwtBearer.tokenAddress", &field)),
            },
            _ => return Err(expected().into()),
        });
    }
    let first = match &token_address[0] {
        AddressPart::Text(text) => whole_origin(text),
        AddressPart::Field(_) => None,
    };
    let Some(first) = first else {
        return refused("credentials.jwtBearer.tokenAddress: the first part must be fixed text that starts with the whole origin, https://host/".to_string());
    };
    if first.scheme() != "https" {
        return refused(format!(
            "credentials.jwtBearer.tokenAddress: the address must be https; plain http is taken only from the install's {}",
            crate::externals::TOKEN_URL_OVERRIDE_FIELD
        ));
    }
    if first.port().is_some() {
        return refused(format!("credentials.jwtBearer.tokenAddress: the first part names a port, which only the install's {} may", crate::externals::TOKEN_URL_OVERRIDE_FIELD));
    }
    if first.host().is_some_and(|host| names_this_machine(&host)) {
        return refused(format!("credentials.jwtBearer.tokenAddress: the address names this machine, which only the install's {} may", crate::externals::TOKEN_URL_OVERRIDE_FIELD));
    }

    let statement_in = closed(raw, "statementIn", &[("assertionForm", StatementIn::AssertionForm), ("bearerHeader", StatementIn::BearerHeader)])?;
    let exchange_headers = match raw.get("exchangeHeaders") {
        None => Vec::new(),
        Some(Js::Obj(map)) => map
            .iter()
            .map(|(name, value)| value.as_str().map(|value| (name.clone(), value.to_string())).ok_or("credentials.jwtBearer.exchangeHeaders: expected strings".into()))
            .collect::<Result<Vec<_>, DeclarationError>>()?,
        Some(_) => return Err("credentials.jwtBearer.exchangeHeaders: expected an object".into()),
    };
    for (name, value) in &exchange_headers {
        let token_characters = !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b));
        if !token_characters || !value.bytes().all(|b| (0x21..=0x7e).contains(&b)) {
            return refused("credentials.jwtBearer.exchangeHeaders: a header name must be HTTP token characters and its value visible ASCII".to_string());
        }
        if RESERVED_EXCHANGE_HEADERS.contains(&name.to_ascii_lowercase().as_str()) {
            return refused(format!("credentials.jwtBearer.exchangeHeaders: {name} is set by listen-fire or carries a credential, so it cannot be declared"));
        }
    }

    let raw_answer = raw.get("answer").ok_or("credentials.jwtBearer.answer: expected an object")?;
    let token = string_at(raw_answer, "token").map_err(|_| "credentials.jwtBearer.answer.token: expected a field name")?.filter(|t| !t.is_empty()).ok_or("credentials.jwtBearer.answer.token: expected a field name")?;
    let non_empty = |key: &str| -> Result<Option<String>, DeclarationError> {
        let expected = format!("credentials.jwtBearer.answer.{key}: expected a field name");
        match string_at(raw_answer, key).map_err(|_| expected.clone())? {
            Some(name) if name.is_empty() => Err(expected.into()),
            other => Ok(other),
        }
    };
    let lifetime = match (non_empty("expiresIn")?, non_empty("expiresAt")?) {
        (None, None) => None,
        (Some(seconds), None) => Some(Lifetime::ExpiresIn(seconds)),
        (None, Some(time)) => Some(Lifetime::ExpiresAt(time)),
        (Some(_), Some(_)) => return Err("credentials.jwtBearer.answer: expected expiresIn or expiresAt, not both".into()),
    };
    let keep = match raw_answer.get("keep") {
        None => Vec::new(),
        Some(names) => names
            .as_array()
            .and_then(|names| names.iter().map(|n| n.as_str().filter(|n| !n.is_empty()).map(str::to_string)).collect::<Option<Vec<_>>>())
            .ok_or("credentials.jwtBearer.answer.keep: expected an array of field names")?,
    };
    let jwt = JwtBearerDeclaration { key, algorithm, claims, audience, statement_seconds, token_address, statement_in, exchange_headers, answer: TokenAnswer { token, lifetime, keep } };

    let most = crate::token_settings::settings().most_kept_fields;
    if u64::try_from(jwt.answer.keep.len()).unwrap_or(u64::MAX) > most {
        return refused(format!("credentials.jwtBearer.answer.keep: keeps {} fields, more than {most} ({})", jwt.answer.keep.len(), crate::token_settings::MOST_KEPT_FIELDS_ENV));
    }
    let answer_names = [Some(jwt.answer.token.as_str()), jwt.answer.lifetime.as_ref().map(|l| match l {
        Lifetime::ExpiresIn(name) | Lifetime::ExpiresAt(name) => name.as_str(),
    })];
    for (at, kept) in jwt.answer.keep.iter().enumerate() {
        if OTHER_TOKEN_FIELDS.iter().any(|token| same_name(token, kept)) {
            return refused(format!("credentials.jwtBearer.answer.keep: {kept} is the name of a token; a jwtBearer credential keeps one token, the one answer.token names"));
        }
        let named_in_block = jwt.signing_fields().chain(answer_names.into_iter().flatten()).chain(jwt.answer.keep[..at].iter().map(String::as_str)).any(|f| same_name(f, kept));
        if named_in_block || fields.iter().any(|f| same_name(&f.name, kept)) || is_host_field(kept) {
            return refused(format!(
                "credentials.jwtBearer.answer.keep: {kept} is a declared field, a name used elsewhere in the declaration or a field listen-fire keeps; a kept answer field must be a new name"
            ));
        }
    }
    Ok(jwt)
}

/// The fields of a stored credential a module that declares it is sent: the
/// ones it names, and the token fields of an `oauth2` one (`declaredFields`).
/// A `jwtBearer` one's key is left out; its token and kept answer fields go.
pub fn declared_fields(declaration: &Declaration, fields: &Fields) -> Fields {
    let mut names: Vec<&str> = declaration.fields.iter().map(|f| f.name.as_str()).collect();
    match &declaration.kind {
        DeclarationKind::Static => {}
        DeclarationKind::OAuth2(_) => names.extend(OAUTH2_TOKEN_FIELDS),
        DeclarationKind::JwtBearer(jwt) => {
            names.retain(|name| !same_name(name, &jwt.key));
            names.extend(jwt.answer_fields());
        }
    }
    names.into_iter().filter_map(|n| fields.get(n).map(|v| (n.to_string(), v.clone()))).collect()
}

/// The fields of an update the host stores: the declaration's own. Any other
/// is refused, naming the fields and never their values (`acceptedFields`).
/// Of a `jwtBearer` credential, no field the signing reads nor any the host
/// writes from the exchange, from any module however it is reached.
pub fn accepted_fields(adapter_type: &str, declaration: &Declaration, fields: Fields) -> Result<Fields, String> {
    if let Some(jwt) = declaration.jwt_bearer() {
        let held: Vec<&str> = fields.keys().map(String::as_str).filter(|name| jwt.signing_fields().chain(jwt.answer_fields()).any(|f| same_name(f, name))).collect();
        if !held.is_empty() {
            return Err(format!(
                "{UPDATE_REFUSED}: module \"{adapter_type}\" answered an update to its credential's {}: listen-fire signs with them, and only the person who connected the credential sets them",
                held.join(", ")
            ));
        }
    }
    let declared = |name: &str| declaration.fields.iter().any(|f| f.name == name) || (declaration.oauth2().is_some() && OAUTH2_TOKEN_FIELDS.contains(&name));
    let foreign: Vec<&str> = fields.keys().map(String::as_str).filter(|n| !declared(n)).collect();
    if !foreign.is_empty() {
        return Err(format!("Remote adapter \"{adapter_type}\" answered credential fields it does not declare: {}", foreign.join(", ")));
    }
    Ok(fields)
}

/// Whether `value` holds a PEM private key (`-----BEGIN` followed by `PRIVATE KEY-----`), or is a Google
/// key file: a JSON object with `"type": "service_account"` and a `private_key` member.
pub fn holds_private_key(value: &str) -> bool {
    let pem = value.find("-----BEGIN").is_some_and(|at| value[at..].contains("PRIVATE KEY-----"));
    let key_file = || value.trim_start().starts_with('{') && Js::parse(value.as_bytes()).is_ok_and(|file| file.get("type").and_then(Js::as_str) == Some("service_account") && file.get("private_key").is_some());
    pem || key_file()
}

/// The host's own registered app at the provider.
#[derive(Debug, Clone, PartialEq)]
pub struct ClientApp {
    pub client_id: String,
    pub client_secret: Option<String>,
}

/// A credential's own `client_id` / `client_secret`, if it has them (`clientFromFields`).
pub fn client_from_fields(fields: &Fields) -> Option<ClientApp> {
    let client_id = fields.get(crate::connect::CLIENT_ID_FIELD)?.clone();
    Some(ClientApp { client_id, client_secret: fields.get(crate::connect::CLIENT_SECRET_FIELD).cloned() })
}

#[cfg(feature = "oauth")]
pub use crate::oauth2_flow::refresh_grant;

/// Without the `oauth` feature this listen-fire refreshes no token: a credential that
/// needs one fails by name.
#[cfg(not(feature = "oauth"))]
pub async fn refresh_grant(_: &crate::secrets_family::Record, _: &str, _: Option<ClientAuth>, _: Option<&ClientApp>) -> Result<Fields, String> {
    Err(crate::core::NO_OAUTH.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn declared(json: &str) -> Result<Vec<Declaration>, DeclarationError> {
        declarations_of(&Js::parse(format!("{{\"credentials\": {json}}}").as_bytes()).unwrap())
    }

    #[test]
    fn declarations_are_read_and_held_to_the_schema() {
        let read = declared(r#"[{ "name": "acme", "kind": "oauth2", "fields": [{ "name": "workspace", "secret": false }], "oauth2": { "authorizeUrl": "https://a.test/authorize", "tokenUrl": "https://a.test/token", "scopes": ["crm.read"], "pkce": true } }]"#).unwrap();
        assert_eq!(read[0].name, "acme");
        assert_eq!(read[0].oauth2().unwrap().scopes, vec!["crm.read".to_string()]);
        assert_eq!(declared(r#"[{ "name": "x", "kind": "magic", "fields": [] }]"#), Err(DeclarationError::Shape("credentials.kind: expected static, oauth2 or jwtBearer".into())));
        assert!(declared(r#"[{ "name": "x", "kind": "oauth2", "fields": [], "oauth2": { "authorizeUrl": "nope", "tokenUrl": "https://a.test/t" } }]"#).is_err());
    }

    fn declaring(methods: &[String], reaching: Reaching) -> DeclaredBy<'_> {
        DeclaredBy { module: "wake", package: "@lf/cloud-tasks", reaching, methods, inputs: super::Inputs::default() }
    }

    #[test]
    fn a_module_cannot_declare_the_field_the_host_keeps_for_itself() {
        let refused = |name: &str| refuse_declarations(&declaring(&[], Reaching::Process), &declared(&format!(r#"[{{ "name": "c", "kind": "static", "fields": [{{ "name": "{name}" }}] }}]"#)).unwrap());
        for name in ["lf_state_id", "LF_State_Id"] {
            assert_eq!(refused(name).unwrap_err(), "CREDENTIAL_DECLARATION_REFUSED: module \"wake\" declares a credential field named lf_state_id, which listen-fire keeps for itself");
        }
        assert_eq!(refused("token"), Ok(()));
        assert_eq!(refused("baseUrl"), Ok(()), "a base URL is the person's to type");
        assert_eq!(refused("url"), Ok(()));
    }

    #[test]
    fn a_process_module_cannot_declare_a_host_field() {
        let refused = |name: &str| refuse_declarations(&declaring(&[], Reaching::Process), &declared(&format!(r#"[{{ "name": "c", "kind": "static", "fields": [{{ "name": "{name}" }}] }}]"#)).unwrap());
        for name in [TOKEN_DECLARATION_FIELD, TOKEN_KEY_FIELD_FIELD, TOKEN_KEPT_FIELDS_FIELD, TOKEN_ATTEMPTED_AT_FIELD, TOKEN_LAST_FAILURE_FIELD, "LF_Token_Declaration", "lf_anything"] {
            let lower = name.to_ascii_lowercase();
            assert_eq!(refused(name).unwrap_err(), format!("CREDENTIAL_DECLARATION_REFUSED: module \"wake\" declares a credential field named {lower}, which listen-fire keeps for itself"));
            assert!(lower == "lf_anything" || crate::externals::is_configuration(&lower), "{lower} is a field no module may update either");
        }
    }

    const GOOGLE_FIELDS: &str = r#"[{ "name": "client_email", "secret": false }, { "name": "private_key" }, { "name": "subject", "secret": false, "optional": true }]"#;
    const GOOGLE: &str = r#"{ "key": "private_key", "algorithm": "RS256",
        "claims": { "iss": { "field": "client_email" }, "scope": { "text": "https://www.googleapis.com/auth/cloud-platform" }, "sub": { "field": "subject", "optional": true } },
        "audience": "tokenAddress", "statementSeconds": 300,
        "tokenAddress": [{ "text": "https://oauth2.googleapis.com/token" }], "statementIn": "assertionForm",
        "answer": { "token": "access_token", "expiresIn": "expires_in" } }"#;
    const GITHUB_FIELDS: &str = r#"[{ "name": "app_id", "secret": false }, { "name": "installation_id", "secret": false }, { "name": "private_key" }]"#;
    const GITHUB: &str = r#"{ "key": "private_key", "algorithm": "RS256",
        "claims": { "iss": { "field": "app_id" } }, "audience": "none", "statementSeconds": 540,
        "tokenAddress": [{ "text": "https://api.github.com/" }, { "text": "app/installations/" }, { "field": "installation_id" }, { "text": "/access_tokens" }],
        "statementIn": "bearerHeader",
        "exchangeHeaders": { "accept": "application/vnd.github+json", "x-github-api-version": "2022-11-28" },
        "answer": { "token": "token", "expiresAt": "expires_at" } }"#;

    /// One `jwtBearer` credential with `fields`, its block `block` changed by `change` (a member set to a JSON value, or removed when None).
    fn jwt(fields: &str, block: &str, change: &[(&str, Option<&str>)]) -> Result<Declaration, DeclarationError> {
        let mut block = Js::parse(block.as_bytes()).unwrap();
        let Js::Obj(map) = &mut block else { unreachable!() };
        for (member, value) in change {
            match value {
                Some(value) => map.insert(member.to_string(), Js::parse(value.as_bytes()).unwrap()),
                None => map.shift_remove(*member),
            };
        }
        declared(&format!(r#"[{{ "name": "google_service_account", "kind": "jwtBearer", "fields": {fields}, "jwtBearer": {} }}]"#, block.to_json())).map(|mut read| read.remove(0))
    }

    fn google(change: &[(&str, Option<&str>)]) -> Result<Declaration, DeclarationError> {
        jwt(GOOGLE_FIELDS, GOOGLE, change)
    }

    fn refusal(why: &str) -> Result<Declaration, DeclarationError> {
        Err(DeclarationError::Refused(why.to_string()))
    }

    #[test]
    fn a_jwt_bearer_declaration_is_read_and_held_to_the_schema() {
        let read = google(&[]).unwrap();
        let held = read.jwt_bearer().unwrap();
        assert_eq!(held.key, "private_key");
        assert_eq!(held.algorithm, SigningAlgorithm::Rs256);
        assert_eq!(
            held.claims,
            vec![
                ("iss".to_string(), Claim::Field { name: "client_email".into(), optional: false }),
                ("scope".to_string(), Claim::Text("https://www.googleapis.com/auth/cloud-platform".into())),
                ("sub".to_string(), Claim::Field { name: "subject".into(), optional: true }),
            ]
        );
        assert_eq!((held.audience, held.statement_seconds, held.statement_in), (Audience::TokenAddress, 300, StatementIn::AssertionForm));
        assert_eq!(held.token_address, vec![AddressPart::Text("https://oauth2.googleapis.com/token".into())]);
        assert_eq!(held.answer, TokenAnswer { token: "access_token".into(), lifetime: Some(Lifetime::ExpiresIn("expires_in".into())), keep: Vec::new() });
        assert_eq!(held.token_host().as_deref(), Some("oauth2.googleapis.com"));
        assert!(read.oauth2().is_none());

        let github = jwt(GITHUB_FIELDS, GITHUB, &[]).unwrap();
        let github = github.jwt_bearer().unwrap();
        assert_eq!((github.audience, github.statement_in), (Audience::None, StatementIn::BearerHeader));
        assert_eq!(github.token_address[2], AddressPart::Field("installation_id".into()));
        assert_eq!(github.exchange_headers, vec![("accept".to_string(), "application/vnd.github+json".to_string()), ("x-github-api-version".to_string(), "2022-11-28".to_string())]);
        assert_eq!(github.answer.lifetime, Some(Lifetime::ExpiresAt("expires_at".into())));
        assert_eq!(github.token_host().as_deref(), Some("api.github.com"));

        let salesforce = r#"{ "key": "private_key", "algorithm": "RS256",
            "claims": { "iss": { "field": "consumer_key" }, "sub": { "field": "username" } }, "audience": "tokenOrigin", "statementSeconds": 180,
            "tokenAddress": [{ "text": "https://login.salesforce.com/" }, { "text": "services/oauth2/token" }], "statementIn": "assertionForm",
            "answer": { "token": "access_token", "keep": ["instance_url"] } }"#;
        let salesforce = jwt(r#"[{ "name": "consumer_key", "secret": false }, { "name": "username", "secret": false }, { "name": "private_key" }]"#, salesforce, &[]).unwrap();
        let salesforce = salesforce.jwt_bearer().unwrap();
        assert_eq!((salesforce.audience, salesforce.answer.lifetime.clone(), salesforce.answer.keep.clone()), (Audience::TokenOrigin, None, vec!["instance_url".to_string()]));

        let shape = |change: &[(&str, Option<&str>)], expected: &str| assert_eq!(google(change), Err(DeclarationError::Shape(expected.into())), "{change:?}");
        shape(&[("algorithm", Some(r#""HS256""#))], "credentials.jwtBearer.algorithm: expected one of RS256");
        shape(&[("algorithm", None)], "credentials.jwtBearer.algorithm: expected one of RS256");
        shape(&[("audience", Some(r#""anyone""#))], "credentials.jwtBearer.audience: expected one of tokenAddress, tokenOrigin, tokenHost, none");
        shape(&[("statementIn", Some(r#""query""#))], "credentials.jwtBearer.statementIn: expected one of assertionForm, bearerHeader");
        for seconds in ["0", "3601", "1.5", r#""300""#, "-1"] {
            shape(&[("statementSeconds", Some(seconds))], "credentials.jwtBearer.statementSeconds: expected a whole number from 1 to 3600");
        }
        assert_eq!(
            google(&[("statementSeconds", Some("60"))]),
            refusal("credentials.jwtBearer.statementSeconds: 60 is not more than LF_TOKEN_BACKDATE_SECONDS (60), the seconds iat is set back by, so every statement would end before it is made")
        );
        assert!(google(&[("statementSeconds", Some("61"))]).is_ok());
        shape(&[("tokenAddress", Some("[]"))], "credentials.jwtBearer.tokenAddress: expected a list of parts");
        shape(&[("tokenAddress", Some(r#"[{ "text": "https://a.test/", "field": "subject" }]"#))], "credentials.jwtBearer.tokenAddress: expected parts { \"text\": … } or { \"field\": … }");
        shape(&[("claims", Some(r#"{ "iss": { "text": "x", "optional": true } }"#))], "credentials.jwtBearer.claims.iss: expected { \"text\": … } or { \"field\": …, \"optional\"?: true }");
        shape(&[("claims", Some(r#"{ "iss": "client_email" }"#))], "credentials.jwtBearer.claims.iss: expected { \"text\": … } or { \"field\": …, \"optional\"?: true }");
        shape(&[("answer", Some(r#"{ "token": "access_token", "expiresIn": "a", "expiresAt": "b" }"#))], "credentials.jwtBearer.answer: expected expiresIn or expiresAt, not both");
        shape(&[("answer", Some(r#"{ "token": "" }"#))], "credentials.jwtBearer.answer.token: expected a field name");
        shape(&[("exchangeHeaders", Some(r#"{ "accept": 1 }"#))], "credentials.jwtBearer.exchangeHeaders: expected strings");
        assert_eq!(declared(r#"[{ "name": "g", "kind": "jwtBearer", "fields": [] }]"#), Err(DeclarationError::Shape("credentials.jwtBearer: expected an object".into())));

        assert_eq!(google(&[("key", Some(r#""client_email""#))]), refusal("credentials.jwtBearer.key: names client_email, which is not a declared secret field"));
        assert_eq!(google(&[("key", Some(r#""nowhere""#))]), refusal("credentials.jwtBearer.key: names nowhere, which is not a declared secret field"));
        for claim in ["aud", "iat", "exp", "nbf"] {
            assert_eq!(
                google(&[("claims", Some(&format!(r#"{{ "{claim}": {{ "text": "x" }} }}"#)))]),
                refusal("credentials.jwtBearer.claims: aud, iat, exp and nbf are set by listen-fire, not declared")
            );
        }
        assert_eq!(
            jwt(r#"[{ "name": "private_key" }, { "name": "access_token" }]"#, GOOGLE, &[("claims", Some("{}"))]),
            refusal("credentials.fields: access_token is written by listen-fire on a jwtBearer credential, so it cannot be declared")
        );
    }

    fn not_plain_text(member: &str, field: &str) -> Result<Declaration, DeclarationError> {
        refusal(&format!("{member}: names {field}, which is secret, the key or a field listen-fire keeps; a claim or an address may only name a declared field marked \"secret\": false"))
    }

    #[test]
    fn a_claim_or_address_field_must_be_declared_and_not_secret() {
        // A configuration field cannot be declared at all (`reads_as_configuration`).
        let fields = r#"[{ "name": "client_email", "secret": false }, { "name": "private_key" }, { "name": "api_secret" }, { "name": "marked", "secret": true }]"#;
        let claimed = |field: &str| jwt(fields, GOOGLE, &[("claims", Some(&format!(r#"{{ "sub": {{ "field": "{field}" }} }}"#)))]);
        for field in ["undeclared", "api_secret", "marked"] {
            assert_eq!(claimed(field), not_plain_text("credentials.jwtBearer.claims.sub", field), "{field}");
        }
        assert!(claimed("client_email").is_ok());
        let addressed = |field: &str| jwt(fields, GOOGLE, &[("claims", Some("{}")), ("tokenAddress", Some(&format!(r#"[{{ "text": "https://oauth2.googleapis.com/" }}, {{ "field": "{field}" }}]"#)))]);
        for field in ["undeclared", "api_secret", "marked"] {
            assert_eq!(addressed(field), not_plain_text("credentials.jwtBearer.tokenAddress", field), "{field}");
        }
        assert!(addressed("client_email").is_ok());
    }

    #[test]
    fn a_claim_naming_the_key_is_refused() {
        assert_eq!(google(&[("claims", Some(r#"{ "iss": { "field": "private_key" } }"#))]), not_plain_text("credentials.jwtBearer.claims.iss", "private_key"));
        let addressed = google(&[("tokenAddress", Some(r#"[{ "text": "https://oauth2.googleapis.com/" }, { "field": "private_key" }]"#))]);
        assert_eq!(addressed, not_plain_text("credentials.jwtBearer.tokenAddress", "private_key"));
        let key_marked_plain = jwt(r#"[{ "name": "client_email", "secret": false }, { "name": "private_key", "secret": false }]"#, GOOGLE, &[("claims", Some(r#"{ "iss": { "field": "private_key" } }"#))]);
        assert_eq!(key_marked_plain, refusal("credentials.jwtBearer.key: names private_key, which is not a declared secret field"));
    }

    #[test]
    fn the_token_host_must_be_fixed_text_among_the_package_hosts() {
        let first_part = "credentials.jwtBearer.tokenAddress: the first part must be fixed text that starts with the whole origin, https://host/";
        for address in [
            r#"[{ "field": "client_email" }, { "text": "/token" }]"#,
            r#"[{ "text": "https://oauth2.googleapis.com" }]"#,
            r#"[{ "text": "https://oauth2.googleapis.com" }, { "text": "/token" }]"#,
            r#"[{ "text": "https://me:pw@oauth2.googleapis.com/token" }]"#,
            r#"[{ "text": "https://OAuth2.googleapis.com/token" }]"#,
            r#"[{ "text": "oauth2.googleapis.com/token" }]"#,
        ] {
            assert_eq!(google(&[("tokenAddress", Some(address))]), refusal(first_part), "{address}");
        }
        assert_eq!(
            google(&[("tokenAddress", Some(r#"[{ "text": "http://127.0.0.1:9000/token" }]"#))]),
            refusal("credentials.jwtBearer.tokenAddress: the address must be https; plain http is taken only from the install's oauth_token_url")
        );

        let read = vec![google(&[]).unwrap()];
        let listed = ["cloudtasks.googleapis.com".to_string(), "OAuth2.googleapis.com".to_string()];
        let unlisted = ["cloudtasks.googleapis.com".to_string()];
        let check = |hosts: &[String]| refuse_declarations(&declaring(&[], Reaching::Component(Some(PackageHosts { hosts: hosts.to_vec(), any_host: false, address_field: None }))), &read);
        assert_eq!(check(&listed), Ok(()));
        assert_eq!(check(&unlisted).unwrap_err(), "CREDENTIAL_DECLARATION_REFUSED: module \"wake\": credentials.jwtBearer.tokenAddress: oauth2.googleapis.com is not among the hosts @lf/cloud-tasks lists");
        assert_eq!(refuse_declarations(&declaring(&[], Reaching::Process), &read), Ok(()), "a module served as its own process names no hosts");

        let mut held = google(&[]).unwrap().jwt_bearer().unwrap().clone();
        assert_eq!(token_address_override("wake", &mut held, "http://127.0.0.1:9000/fake/token"), Ok(()), "the operator's own, to a fake on this machine");
        assert_eq!(held.token_address, vec![AddressPart::Text("http://127.0.0.1:9000/fake/token".into())]);
        let mut held = google(&[]).unwrap().jwt_bearer().unwrap().clone();
        assert_eq!(
            token_address_override("wake", &mut held, "http://oauth.example/token").unwrap_err(),
            "module \"wake\": the install's oauth_token_url must be https, or http to this machine (127.0.0.1, [::1] or localhost)"
        );
        assert_eq!(token_address_override("wake", &mut held, "https://oauth.example").unwrap_err(), "module \"wake\": the install's oauth_token_url must start with the whole origin, https://host/");
        let mut github = jwt(GITHUB_FIELDS, GITHUB, &[]).unwrap().jwt_bearer().unwrap().clone();
        assert_eq!(
            token_address_override("gh", &mut github, "https://ghe.example/token").unwrap_err(),
            "module \"gh\": the install's oauth_token_url replaces the whole token address, so it is taken only when every part of the declared address is fixed text"
        );
    }

    #[test]
    fn a_module_lent_its_users_address_cannot_declare_jwt_bearer() {
        let read = vec![google(&[]).unwrap()];
        let hosts = vec!["oauth2.googleapis.com".to_string()];
        let lent = || Reaching::Component(Some(PackageHosts { hosts: hosts.clone(), any_host: false, address_field: Some("url".into()) }));
        assert_eq!(
            refuse_declarations(&declaring(&[], lent()), &read).unwrap_err(),
            "CREDENTIAL_DECLARATION_REFUSED: module \"wake\": credentials.kind: @lf/cloud-tasks may reach the address its user types in its credential field \"url\", so it cannot declare a jwtBearer credential, whose token it would be sent"
        );
        let static_only = declared(r#"[{ "name": "c", "kind": "static", "fields": [{ "name": "url" }] }]"#).unwrap();
        assert_eq!(refuse_declarations(&declaring(&[], lent()), &static_only), Ok(()));
    }

    #[test]
    fn reaches_any_host_cannot_declare_jwt_bearer() {
        let read = vec![google(&[]).unwrap()];
        let hosts = ["oauth2.googleapis.com".to_string()];
        assert_eq!(
            refuse_declarations(&declaring(&[], Reaching::Component(Some(PackageHosts { hosts: hosts.to_vec(), any_host: true, address_field: None }))), &read).unwrap_err(),
            "CREDENTIAL_DECLARATION_REFUSED: module \"wake\": credentials.kind: @lf/cloud-tasks may reach any host, so it cannot declare a jwtBearer credential, whose token it would be sent"
        );
        let static_only = declared(r#"[{ "name": "c", "kind": "static", "fields": [{ "name": "token" }] }]"#).unwrap();
        assert_eq!(refuse_declarations(&declaring(&[], Reaching::Component(Some(PackageHosts { hosts: Vec::new(), any_host: true, address_field: None }))), &static_only), Ok(()));
    }

    #[test]
    fn a_jwt_bearer_text_that_could_hide_move_or_fake_a_printed_line_is_refused_when_it_is_read() {
        let why = |member: &str, code: &str| refusal(&format!("{member}: holds {code}, a control, invisible or direction changing character; listen-fire prints a jwtBearer declaration for a person to approve, so its texts must print as they are"));
        let scope = |text: &str| google(&[("claims", Some(&format!(r#"{{ "iss": {{ "field": "client_email" }}, "scope": {{ "text": "{text}" }} }}"#)))]);
        assert_eq!(scope(r"x\u001b[1A\u001b[2K"), why("credentials.jwtBearer.claims.scope.text", "U+001B"));
        assert_eq!(scope(r"x\u009bA"), why("credentials.jwtBearer.claims.scope.text", "U+009B"));
        assert_eq!(scope(r"x\u2028y"), why("credentials.jwtBearer.claims.scope.text", "U+2028"));
        assert_eq!(scope(r"\u200bx"), why("credentials.jwtBearer.claims.scope.text", "U+200B"));
        assert_eq!(
            google(&[("tokenAddress", Some(r#"[{ "text": "https://oauth2.googleapis.com/token" }, { "text": "\n  the token host: oauth2.googleapis.com" }]"#))]),
            why("credentials.jwtBearer.tokenAddress[1].text", "U+000A")
        );
        assert_eq!(google(&[("answer", Some(r#"{ "token": "access_token", "keep": ["a\u200fb"] }"#))]), why("credentials.jwtBearer.answer.keep[0]", "U+200F"));
        assert_eq!(google(&[("answer", Some(r#"{ "token": "access\u001b[8m_token" }"#))]), why("credentials.jwtBearer.answer.token", "U+001B"));
        assert_eq!(google(&[("claims", Some(r#"{ "sc\u202eope": { "text": "x" } }"#))]), why("credentials.jwtBearer.claims: a member's name", "U+202E"));
        assert_eq!(google(&[("exchangeHeaders", Some(r#"{ "accept": "a\u2066b" }"#))]), why("credentials.jwtBearer.exchangeHeaders.accept", "U+2066"));
        let labelled = jwt(r#"[{ "name": "client_email", "secret": false, "label": "\ufeffemail" }, { "name": "private_key" }, { "name": "subject", "secret": false, "optional": true }]"#, GOOGLE, &[]);
        assert_eq!(labelled, why("credentials.fields[0].label", "U+FEFF"));
        assert_eq!(
            declared(r#"[{ "name": "g\u061csa", "kind": "jwtBearer", "fields": [], "jwtBearer": {} }]"#).map(|mut read| read.remove(0)),
            why("credentials.name", "U+061C")
        );

        let long = |n: usize| "a".repeat(n);
        assert_eq!(
            scope(&long(MOST_DECLARED_TEXT_CHARS + 1)),
            refusal("credentials.jwtBearer.claims.scope.text: is longer than 2048 characters, the most a text in a jwtBearer declaration may be")
        );
        assert!(scope(&long(MOST_DECLARED_TEXT_CHARS)).is_ok());
        assert_eq!(
            google(&[("answer", Some(&format!(r#"{{ "token": "{}" }}"#, long(MOST_DECLARED_NAME_CHARS + 1))))]),
            refusal("credentials.jwtBearer.answer.token: is longer than 128 characters, the most a name in a jwtBearer declaration may be")
        );
        // A letter outside ASCII is no trick: it is read, and printed escaped (crate::token_pin).
        assert!(scope("caf\u{e9}").is_ok());
        // Only a jwtBearer declaration is printed for approval, so only its texts are held to this.
        assert!(declared(r#"[{ "name": "c", "kind": "static", "fields": [{ "name": "token", "label": "\u001b[2K" }] }]"#).is_ok());
    }

    #[test]
    fn the_number_of_claims_fields_address_parts_and_headers_is_capped_where_the_declaration_is_read() {
        let claims = |n: usize| format!("{{ {} }}", (0..n).map(|at| format!(r#""c{at}": {{ "text": "x" }}"#)).collect::<Vec<_>>().join(", "));
        assert!(google(&[("claims", Some(&claims(MOST_DECLARED_CLAIMS)))]).is_ok());
        assert_eq!(
            google(&[("claims", Some(&claims(MOST_DECLARED_CLAIMS + 1)))]),
            refusal("credentials.jwtBearer.claims: holds 33 entries, more than the 32 a jwtBearer declaration may, which is printed for a person to read whole")
        );
        let address = |n: usize| format!("[{}]", (0..n).map(|at| if at == 0 { r#"{ "text": "https://oauth2.googleapis.com/token" }"#.to_string() } else { r#"{ "text": "/" }"#.to_string() }).collect::<Vec<_>>().join(", "));
        assert!(google(&[("tokenAddress", Some(&address(MOST_DECLARED_ITEMS)))]).is_ok());
        assert_eq!(
            google(&[("tokenAddress", Some(&address(MOST_DECLARED_ITEMS + 1)))]),
            refusal("credentials.jwtBearer.tokenAddress: holds 17 entries, more than the 16 a jwtBearer declaration may, which is printed for a person to read whole")
        );
        let headers = |n: usize| format!("{{ {} }}", (0..n).map(|at| format!(r#""x-h{at}": "v""#)).collect::<Vec<_>>().join(", "));
        assert!(google(&[("exchangeHeaders", Some(&headers(MOST_DECLARED_ITEMS)))]).is_ok());
        assert_eq!(
            google(&[("exchangeHeaders", Some(&headers(MOST_DECLARED_ITEMS + 1)))]),
            refusal("credentials.jwtBearer.exchangeHeaders: holds 17 entries, more than the 16 a jwtBearer declaration may, which is printed for a person to read whole")
        );
        let fields = |n: usize| format!("[{}]", ["{ \"name\": \"client_email\", \"secret\": false }".to_string(), "{ \"name\": \"private_key\" }".to_string()].into_iter().chain((2..n).map(|at| format!(r#"{{ "name": "f{at}", "secret": false }}"#))).collect::<Vec<_>>().join(", "));
        let with_fields = |n: usize| jwt(&fields(n), r#"{ "key": "private_key", "algorithm": "RS256", "claims": { "iss": { "field": "client_email" } }, "audience": "tokenAddress", "statementSeconds": 300, "tokenAddress": [{ "text": "https://oauth2.googleapis.com/token" }], "statementIn": "assertionForm", "answer": { "token": "access_token" } }"#, &[]);
        assert!(with_fields(MOST_DECLARED_ITEMS).is_ok());
        assert_eq!(with_fields(MOST_DECLARED_ITEMS + 1), refusal("credentials.fields: holds 17 entries, more than the 16 a jwtBearer declaration may, which is printed for a person to read whole"));
    }

    #[test]
    fn a_kept_answer_field_must_be_a_new_name() {
        let kept = |names: &str| google(&[("answer", Some(&format!(r#"{{ "token": "access_token", "expiresIn": "expires_in", "keep": {names} }}"#)))]);
        let refused = |name: &str| refusal(&format!(
            "credentials.jwtBearer.answer.keep: {name} is a declared field, a name used elsewhere in the declaration or a field listen-fire keeps; a kept answer field must be a new name"
        ));
        for name in ["subject", "client_email", "private_key", "access_token", "expires_at", "expires_in", "lf_token_declaration", "base_url_override", "client_id"] {
            assert_eq!(kept(&format!(r#"["{name}"]"#)), refused(name), "{name}");
        }
        assert_eq!(kept(r#"["instance_url", "instance_url"]"#), refused("instance_url"));
        for name in ["refresh_token", "id_token", "Refresh_Token"] {
            assert_eq!(
                kept(&format!(r#"["{name}"]"#)),
                refusal(&format!("credentials.jwtBearer.answer.keep: {name} is the name of a token; a jwtBearer credential keeps one token, the one answer.token names")),
                "{name}"
            );
        }
        assert_eq!(
            kept(r#"["a", "b", "c", "d", "e"]"#),
            refusal("credentials.jwtBearer.answer.keep: keeps 5 fields, more than 4 (LF_TOKEN_MOST_KEPT_FIELDS)")
        );
        assert_eq!(kept(r#"["instance_url"]"#).unwrap().jwt_bearer().unwrap().answer.keep, vec!["instance_url".to_string()]);
    }

    #[test]
    fn a_reserved_exchange_header_is_refused() {
        let headed = |headers: &str| google(&[("exchangeHeaders", Some(headers))]);
        for name in ["authorization", "Host", "content-length", "COOKIE", "proxy-authorization", "x-serverless-authorization", "transfer-encoding", "te", "connection", "User-Agent", "Keep-Alive", "PROXY-CONNECTION", "trailer", "Upgrade"] {
            assert_eq!(
                headed(&format!(r#"{{ "{name}": "x" }}"#)),
                refusal(&format!("credentials.jwtBearer.exchangeHeaders: {name} is set by listen-fire or carries a credential, so it cannot be declared"))
            );
        }
        let malformed = refusal("credentials.jwtBearer.exchangeHeaders: a header name must be HTTP token characters and its value visible ASCII");
        for headers in [r#"{ "x y": "v" }"#, r#"{ "": "v" }"#, r#"{ "x-a": "naïve" }"#, r#"{ "x-a": "a b" }"#] {
            assert_eq!(headed(headers), malformed, "{headers}");
        }
        // A line break is refused before the header's own rule, as in any text of the declaration.
        assert!(matches!(headed(r#"{ "x-a": "line\nbreak" }"#), Err(DeclarationError::Refused(why)) if why.starts_with("credentials.jwtBearer.exchangeHeaders.x-a: holds U+000A")));
        assert!(headed(r#"{ "accept": "application/json" }"#).is_ok());
    }

    #[test]
    fn a_module_with_its_own_refresh_cannot_declare_jwt_bearer() {
        let read = vec![google(&[]).unwrap()];
        let methods = ["manifest".to_string(), "refreshCredential".to_string()];
        assert_eq!(
            refuse_declarations(&declaring(&methods, Reaching::Process), &read).unwrap_err(),
            "CREDENTIAL_DECLARATION_REFUSED: module \"wake\": credentials.kind: @lf/cloud-tasks answers refreshCredential, so it cannot declare a jwtBearer credential, whose token listen-fire makes"
        );
    }

    #[test]
    fn the_key_field_is_never_sent_to_the_module() {
        let read = jwt(GOOGLE_FIELDS, GOOGLE, &[("answer", Some(r#"{ "token": "access_token", "keep": ["instance_url"] }"#))]).unwrap();
        let stored: Fields = [
            ("client_email", "svc@p.iam"),
            ("private_key", "-----BEGIN PRIVATE KEY-----\nMII\n-----END PRIVATE KEY-----"),
            ("subject", "a@b.c"),
            ("access_token", "ya29"),
            ("expires_at", "2026-12-19T12:00:00Z"),
            ("instance_url", "https://x"),
            ("lf_token_declaration", "d"),
        ]
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
        assert_eq!(declared_fields(&read, &stored).keys().collect::<Vec<_>>(), vec!["access_token", "client_email", "expires_at", "instance_url", "subject"]);
    }

    #[test]
    fn a_module_cannot_update_a_claim_or_address_field() {
        let google = google(&[("answer", Some(r#"{ "token": "access_token", "keep": ["instance_url"] }"#))]).unwrap();
        let update = |field: &str| accepted_fields("wake", &google, Fields::from([(field.to_string(), "ceo@yourcompany.com".to_string())]));
        for field in ["subject", "client_email", "private_key", "access_token", "expires_at", "instance_url"] {
            assert_eq!(
                update(field).unwrap_err(),
                format!("CREDENTIAL_UPDATE_REFUSED: module \"wake\" answered an update to its credential's {field}: listen-fire signs with them, and only the person who connected the credential sets them")
            );
        }
        let github = jwt(GITHUB_FIELDS, GITHUB, &[]).unwrap();
        let moved = accepted_fields("gh", &github, Fields::from([("installation_id".to_string(), "2".to_string()), ("app_id".to_string(), "3".to_string())]));
        assert_eq!(moved.unwrap_err(), "CREDENTIAL_UPDATE_REFUSED: module \"gh\" answered an update to its credential's app_id, installation_id: listen-fire signs with them, and only the person who connected the credential sets them");
        let other = jwt(r#"[{ "name": "client_email", "secret": false }, { "name": "private_key" }, { "name": "note", "secret": false }]"#, GOOGLE, &[("claims", Some(r#"{ "iss": { "field": "client_email" } }"#))]).unwrap();
        assert!(accepted_fields("wake", &other, Fields::from([("note".to_string(), "n".to_string())])).is_ok(), "a field the signing does not read is the module's to update");
    }

    #[test]
    fn only_declared_fields_travel_and_only_declared_updates_land() {
        let d = &declared(r#"[{ "name": "acme", "kind": "oauth2", "fields": [{ "name": "webhook_secret" }], "oauth2": { "authorizeUrl": "https://a.test/a", "tokenUrl": "https://a.test/t" } }]"#).unwrap()[0];
        let stored: Fields = [("access_token", "a"), ("client_secret", "s"), ("webhook_secret", "w"), ("token", "t")].iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        assert_eq!(declared_fields(d, &stored).keys().collect::<Vec<_>>(), vec!["access_token", "webhook_secret"]);
        let foreign = accepted_fields("acme_crm", d, Fields::from([("client_secret".to_string(), "x".to_string())])).unwrap_err();
        assert_eq!(foreign, "Remote adapter \"acme_crm\" answered credential fields it does not declare: client_secret");
    }

    /// The environment puts `LF_SECRET__GSA__PRIVATE_KEY` in whichever stored field matches it ignoring
    /// case, so every name the jwtBearer rules compare is compared the same way.
    #[test]
    fn field_names_are_compared_as_the_environment_matches_them() {
        let twice = jwt(r#"[{ "name": "client_email", "secret": false }, { "name": "private_key" }, { "name": "PRIVATE_KEY", "secret": false }]"#, GOOGLE, &[("claims", Some(r#"{ "iss": { "field": "client_email" } }"#))]);
        assert_eq!(twice, refusal("credentials.fields: private_key and PRIVATE_KEY are one field to listen-fire, which matches field names ignoring case"));
        let kept = |names: &str| google(&[("answer", Some(&format!(r#"{{ "token": "access_token", "keep": {names} }}"#)))]);
        for name in ["Client_Email", "PRIVATE_KEY", "Access_Token", "BASE_URL_OVERRIDE", "LF_TOKEN_DECLARATION", "Oauth_Token_Url"] {
            assert!(matches!(kept(&format!(r#"["{name}"]"#)), Err(DeclarationError::Refused(_))), "{name}");
        }
        assert!(matches!(kept(r#"["instance_url", "INSTANCE_URL"]"#), Err(DeclarationError::Refused(_))));
        let token_field = jwt(r#"[{ "name": "client_email", "secret": false }, { "name": "private_key" }, { "name": "Expires_At", "secret": false }]"#, GOOGLE, &[("claims", Some(r#"{ "iss": { "field": "client_email" } }"#))]);
        assert_eq!(token_field, refusal("credentials.fields: Expires_At is written by listen-fire on a jwtBearer credential, so it cannot be declared"));

        let read = vec![google(&[]).unwrap()];
        let settings = ["PRIVATE_KEY".to_string()];
        let declaring = DeclaredBy { module: "wake", package: "@lf/cloud-tasks", reaching: Reaching::Process, methods: &[], inputs: Inputs { settings: &settings, ..Inputs::default() } };
        assert_eq!(
            refuse_declarations(&declaring, &read).unwrap_err(),
            "CREDENTIAL_DECLARATION_REFUSED: module \"wake\": settings: PRIVATE_KEY names the key of the jwtBearer credential \"google_service_account\"; listen-fire signs with that field and does not send it to the module"
        );
        let auth = DeclaredBy { inputs: Inputs { auth_field: Some("Private_Key"), ..Inputs::default() }, ..declaring };
        assert!(refuse_declarations(&auth, &read).unwrap_err().contains("auth.field: Private_Key names the key"));
        assert!(Withheld::of(&read).holds("PRIVATE_KEY"));
        let stored: Fields = [("client_email", "a@b"), ("PRIVATE_KEY", "k")].iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        let held = Declaration { fields: vec![DeclaredField { name: "PRIVATE_KEY".into(), label: None, secret: None, optional: None }, read[0].fields[0].clone()], ..read[0].clone() };
        assert_eq!(declared_fields(&held, &stored).keys().collect::<Vec<_>>(), vec!["client_email"], "a stored field the key names ignoring case stays");
        let update = Fields::from([("CLIENT_EMAIL".to_string(), "x".to_string())]);
        assert!(accepted_fields("wake", &read[0], update).unwrap_err().starts_with("CREDENTIAL_UPDATE_REFUSED"));
    }

    /// As TypeScript's schema refuses it: a call takes the first declaration of a name, so a `static` one
    /// declared before a `jwtBearer` one of the same name would be sent every field, the key included.
    #[test]
    fn a_credential_name_declared_twice_is_refused() {
        let jwt = format!(r#"{{ "name": "gsa", "kind": "jwtBearer", "fields": {GOOGLE_FIELDS}, "jwtBearer": {GOOGLE} }}"#);
        for first in ["gsa", "GSA"] {
            let twice = declared(&format!(r#"[{{ "name": "{first}", "kind": "static", "fields": [{{ "name": "private_key" }}] }}, {jwt}]"#));
            assert_eq!(twice, Err(DeclarationError::Shape("credentials: `gsa` is declared twice".into())), "{first}");
        }
    }

    /// Nothing bounds where a module on another machine sends a statement: it is held to no package's
    /// hosts and cannot read the secrets file (the coordinator's ruling, for the owner to confirm).
    #[test]
    fn a_module_at_a_url_not_on_this_machine_cannot_declare_jwt_bearer() {
        let read = vec![google(&[]).unwrap()];
        let at = |this_machine| refuse_declarations(&DeclaredBy { reaching: Reaching::Url { this_machine }, ..declaring(&[], Reaching::Process) }, &read);
        assert_eq!(
            at(false).unwrap_err(),
            "CREDENTIAL_DECLARATION_REFUSED: module \"wake\": credentials.kind: @lf/cloud-tasks is reached at a URL that is not this machine, so it cannot declare a jwtBearer credential"
        );
        assert_eq!(at(true), Ok(()), "a module at a URL on this machine is held as a process is");
        let static_only = declared(r#"[{ "name": "c", "kind": "static", "fields": [{ "name": "k" }] }]"#).unwrap();
        assert_eq!(refuse_declarations(&DeclaredBy { reaching: Reaching::Url { this_machine: false }, ..declaring(&[], Reaching::Process) }, &static_only), Ok(()));
    }

    #[test]
    fn a_webassembly_module_given_no_package_hosts_cannot_declare_jwt_bearer() {
        let read = vec![google(&[]).unwrap()];
        assert_eq!(
            refuse_declarations(&declaring(&[], Reaching::Component(None)), &read).unwrap_err(),
            "CREDENTIAL_DECLARATION_REFUSED: module \"wake\": credentials.kind: listen-fire was given no list of the hosts @lf/cloud-tasks reaches, so it cannot hold a jwtBearer credential's token address to it"
        );
    }

    /// Review M-1 and M-2: the token address's port is the vendor's default, and the exchange's content
    /// headers are listen-fire's to set.
    #[test]
    fn a_port_in_the_token_address_or_a_content_header_is_refused() {
        assert_eq!(
            google(&[("tokenAddress", Some(r#"[{ "text": "https://oauth2.googleapis.com:8443/token" }]"#))]),
            refusal("credentials.jwtBearer.tokenAddress: the first part names a port, which only the install's oauth_token_url may")
        );
        // https's own port written out is not the whole origin as it is written, and was refused before.
        assert!(google(&[("tokenAddress", Some(r#"[{ "text": "https://oauth2.googleapis.com:443/token" }]"#))]).is_err());
        for name in ["content-type", "Content-Encoding"] {
            assert_eq!(
                google(&[("exchangeHeaders", Some(&format!(r#"{{ "{name}": "x" }}"#)))]),
                refusal(&format!("credentials.jwtBearer.exchangeHeaders: {name} is set by listen-fire or carries a credential, so it cannot be declared"))
            );
        }
    }
}
