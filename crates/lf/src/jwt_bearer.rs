//! The token of a `jwtBearer` credential (RFC 7523), made by the host: a
//! statement signed with the key field (RS256), posted once to the declared
//! token address, and the answer's token kept on the credential's entry with
//! its end and the fields the declaration keeps. The declaration is read and
//! held in crate::oauth2; the refresh runs through the credential's secrets
//! family like an OAuth one, with every attempt marked on the entry so that no
//! process makes another within `LF_TOKEN_ATTEMPT_GAP_MS`.
//!
//! The key, the signed statement and the token appear in no text this module
//! makes: a failure names fields, origins, lengths and counts.

use base64::Engine;
use ring::rand::SystemRandom;
use ring::signature::{RSA_PKCS1_SHA256, RsaKeyPair};
use serde_json::json;

use crate::credential_calls::PRIVATE_KEY_IN_FIELD;
use crate::json::Js;
use crate::oauth2::{AddressPart, Audience, Claim, JwtBearerDeclaration, Lifetime, StatementIn, TOKEN_ATTEMPTED_AT_FIELD, TOKEN_HOST_FIELDS, TOKEN_LAST_FAILURE_FIELD};
use crate::secrets::same_name;
use crate::secrets_family::{Fields, Record, RefreshFailure, iso_instant, parse_instant_ms, redact_secrets};
use crate::token_settings::{ATTEMPT_GAP_ENV, KEPT_FIELD_BYTES_ENV, MOST_BYTES_ENV, Settings};

pub const SIGNING_KEY_INVALID: &str = "SIGNING_KEY_INVALID";
pub const TOKEN_ADDRESS_REFUSED: &str = "TOKEN_ADDRESS_REFUSED";

/// One refresh of one credential.
pub struct Minting<'a> {
    /// The module and the credential's name, for the texts.
    pub module: &'a str,
    pub credential: &'a str,
    pub declaration: &'a JwtBearerDeclaration,
    /// The pin of the whole declaration as the host holds it now, which the entry's stored pin must equal.
    pub pin: &'a crate::token_pin::Pin,
    pub settings: Settings,
    pub now_ms: i64,
    /// Called once an exchange is about to be made: it is one of the run's requests.
    pub on_attempt: &'a dyn Fn(),
}

/// The fields a refresh writes on the entry: the token, its end, the kept
/// answer fields and the attempt. None at all, and no attempt, unless the
/// entry's pin is the declaration's (crate::token_pin). Within the gap after
/// the last attempt it makes none: the last failure again, or nothing to
/// change, so the token held is used. A failure is written on the entry with
/// its time.
pub async fn refreshed(minting: Minting<'_>, current: &Record) -> Result<Fields, RefreshFailure> {
    let Minting { module, credential, pin, now_ms, settings, .. } = minting;
    crate::token_pin::approved(&crate::token_pin::Approval { module, credential, pin }, &current.fields)?;
    let gap = i64::try_from(settings.attempt_gap_ms).unwrap_or(i64::MAX);
    let attempted = current.fields.get(TOKEN_ATTEMPTED_AT_FIELD).and_then(|at| parse_instant_ms(at));
    if let Some(at) = attempted
        && (0..gap).contains(&(now_ms - at))
    {
        return match current.fields.get(TOKEN_LAST_FAILURE_FIELD).filter(|failure| !failure.is_empty()) {
            Some(failure) => Err(format!("{failure} (the last attempt, {} ms ago; listen-fire makes no other within {gap} ms, {ATTEMPT_GAP_ENV})", now_ms - at).into()),
            None => Ok(Fields::new()),
        };
    }
    let attempt = (TOKEN_ATTEMPTED_AT_FIELD.to_string(), iso_instant(now_ms));
    match minted(&minting, &current.fields).await {
        Ok(mut changed) => {
            changed.extend([attempt, (TOKEN_LAST_FAILURE_FIELD.to_string(), String::new())]);
            Ok(changed)
        }
        Err(why) => Err(RefreshFailure { written: Fields::from([attempt, (TOKEN_LAST_FAILURE_FIELD.to_string(), why.clone())]), why }),
    }
}

/// A token from one exchange; a failure already redacted of every value of the entry and of the statement.
async fn minted(minting: &Minting<'_>, fields: &Fields) -> Result<Fields, String> {
    let Minting { credential, declaration, settings, now_ms, on_attempt, .. } = *minting;
    let key = signing_key(credential, &declaration.key, field_of(fields, &declaration.key))?;
    let address = token_address(credential, declaration, fields)?;
    let unsigned = statement(&Statement { credential, declaration, fields, address: &address, now_ms, backdate_seconds: settings.backdate_seconds })?;
    let signed = signed(&key, &unsigned)?;
    // Every value of the entry, the statement and each of its parts: a vendor may echo any of them.
    let hidden: Vec<String> = fields.iter().filter(|(field, _)| !TOKEN_HOST_FIELDS.contains(&field.as_str())).map(|(_, value)| value.clone()).chain(std::iter::once(signed.clone())).chain(signed.split('.').map(str::to_string)).collect();
    let mut headers = declaration.exchange_headers.clone();
    let body = match declaration.statement_in {
        StatementIn::AssertionForm => {
            headers.push(("content-type".to_string(), "application/x-www-form-urlencoded".to_string()));
            crate::http_out::form(&[("grant_type", "urn:ietf:params:oauth:grant-type:jwt-bearer"), ("assertion", &signed)])
        }
        StatementIn::BearerHeader => {
            headers.push(("authorization".to_string(), format!("Bearer {signed}")));
            String::new()
        }
    };
    let origin = address.origin().ascii_serialization();
    on_attempt();
    let within = std::time::Duration::from_millis(settings.call_timeout_ms);
    let answer = crate::http_out::post_within(address.as_str(), &headers, body, within).await.map_err(|why| redact_secrets(&why, hidden.iter()))?;
    if !(200..300).contains(&answer.status) {
        return Err(format!("HTTP {} from {origin}: {}", answer.status, echoed(&answer.body, &hidden)));
    }
    read_answer(&Answered { origin: &origin, declaration, settings, now_ms }, &answer.body)
}

/// A stored field by its declared name, as the environment matches names (ignoring case).
fn field_of<'f>(fields: &'f Fields, name: &str) -> Option<&'f str> {
    fields.get(name).or_else(|| fields.iter().find(|(stored, _)| same_name(stored, name)).map(|(_, value)| value)).map(String::as_str)
}

/// The key as `ring` holds it: PKCS #8 (`BEGIN PRIVATE KEY`) or PKCS #1 (`BEGIN RSA PRIVATE KEY`), 2048 to
/// 4096 bits, its line breaks real or written `\n`. No part of the value is said when it is refused.
pub fn signing_key(credential: &str, key_field: &str, value: Option<&str>) -> Result<RsaKeyPair, String> {
    let refused = || format!("{SIGNING_KEY_INVALID}: credential \"{credential}\": the field {key_field} is not a private key listen-fire can sign with (PKCS #8 or PKCS #1 RSA, 2048 to 4096 bits)");
    let text = value.ok_or_else(refused)?.replace("\\n", "\n");
    let read = [("PRIVATE KEY", RsaKeyPair::from_pkcs8 as fn(&[u8]) -> Result<RsaKeyPair, ring::error::KeyRejected>), ("RSA PRIVATE KEY", RsaKeyPair::from_der)]
        .into_iter()
        .find_map(|(label, from)| pem_body(&text, label).map(|der| from(&der)));
    let key = match read {
        Some(Ok(key)) => key,
        _ => return Err(refused()),
    };
    match (2048..=4096).contains(&(key.public().modulus_len() * 8)) {
        true => Ok(key),
        false => Err(refused()),
    }
}

/// The bytes between `-----BEGIN {label}-----` and its end line.
fn pem_body(text: &str, label: &str) -> Option<Vec<u8>> {
    let (begin, end) = (format!("-----BEGIN {label}-----"), format!("-----END {label}-----"));
    let after = &text[text.find(&begin)? + begin.len()..];
    let body: String = after[..after.find(&end)?].chars().filter(|c| !c.is_whitespace()).collect();
    base64::engine::general_purpose::STANDARD.decode(body).ok()
}

/// The token address, assembled from its parts and parsed once: `aud`, the origin, the host and where the
/// statement goes all come from it. A field's value may hold only letters, digits, `-`, `_` and `.`, and
/// may not be empty, `.` or `..`; the address must keep the first part's origin.
pub fn token_address(credential: &str, declaration: &JwtBearerDeclaration, fields: &Fields) -> Result<url::Url, String> {
    let first = match declaration.token_address.first() {
        Some(AddressPart::Text(text)) => url::Url::parse(text).ok(),
        _ => None,
    };
    let Some(first) = first else {
        return Err(format!("{TOKEN_ADDRESS_REFUSED}: credential \"{credential}\": the token address does not start with fixed text holding its origin"));
    };
    let origin = first.origin().ascii_serialization();
    let mut text = String::new();
    let mut named: Option<&str> = None;
    for part in &declaration.token_address {
        match part {
            AddressPart::Text(fixed) => text.push_str(fixed),
            AddressPart::Field(field) => {
                let value = field_of(fields, field).unwrap_or_default();
                let plain = value.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
                if !plain || matches!(value, "" | "." | "..") {
                    return Err(format!(
                        "{TOKEN_ADDRESS_REFUSED}: credential \"{credential}\": the field {field} goes into the token address, so it may hold only letters, digits, -, _ and ., and may not be empty, . or .."
                    ));
                }
                named.get_or_insert(field);
                text.push_str(value);
            }
        }
    }
    let parsed = url::Url::parse(&text).ok().filter(|url| url.origin().ascii_serialization() == origin && url.username().is_empty() && url.password().is_none());
    parsed.ok_or_else(|| format!("{TOKEN_ADDRESS_REFUSED}: credential \"{credential}\": the token address built from {} leaves {origin}", named.unwrap_or("its fixed text")))
}

struct Statement<'a> {
    credential: &'a str,
    declaration: &'a JwtBearerDeclaration,
    fields: &'a Fields,
    address: &'a url::Url,
    now_ms: i64,
    backdate_seconds: u64,
}

/// The statement before its signature: `header.claims`, each base64url. `iat` is backdated; `exp` is
/// `statementSeconds` from now; `aud` comes from the address the statement is posted to.
fn statement(of: &Statement<'_>) -> Result<String, String> {
    let Statement { credential, declaration, fields, address, now_ms, backdate_seconds } = *of;
    let mut claims = serde_json::Map::new();
    for (claim, value) in &declaration.claims {
        let value = match value {
            Claim::Text(text) => text.as_str(),
            Claim::Field { name, optional } => match (field_of(fields, name).filter(|v| !v.is_empty()), optional) {
                (Some(value), _) if crate::oauth2::holds_private_key(value) => {
                    return Err(format!("{PRIVATE_KEY_IN_FIELD}: credential \"{credential}\": the field {name} holds a private key, and the claim {claim} would send it to the token address"));
                }
                (Some(value), _) => value,
                (None, true) => continue,
                (None, false) => return Err(format!("credential \"{credential}\": the claim {claim} names the field {name}, which is empty")),
            },
        };
        claims.insert(claim.clone(), json!(value));
    }
    let backdate = i64::try_from(backdate_seconds).unwrap_or(i64::MAX);
    let issued = now_ms.div_euclid(1000).saturating_sub(backdate);
    // A vendor bounds exp - iat as sent (Google at one hour), so the declared lifetime counts from the backdated iat.
    claims.insert("iat".to_string(), json!(issued));
    claims.insert("exp".to_string(), json!(issued.saturating_add(i64::from(declaration.statement_seconds))));
    let audience = match declaration.audience {
        Audience::TokenAddress => Some(address.as_str().to_string()),
        Audience::TokenOrigin => Some(address.origin().ascii_serialization()),
        Audience::TokenHost => address.host_str().map(str::to_string),
        Audience::None => None,
    };
    if let Some(audience) = audience {
        claims.insert("aud".to_string(), json!(audience));
    }
    let part = |value: &serde_json::Value| crate::http_out::base64url(value.to_string().as_bytes());
    Ok(format!("{}.{}", part(&json!({ "alg": "RS256", "typ": "JWT" })), part(&serde_json::Value::Object(claims))))
}

/// The statement with its RS256 signature.
fn signed(key: &RsaKeyPair, unsigned: &str) -> Result<String, String> {
    let mut signature = vec![0u8; key.public().modulus_len()];
    key.sign(&RSA_PKCS1_SHA256, &SystemRandom::new(), unsigned.as_bytes(), &mut signature).map_err(|_| "the statement could not be signed".to_string())?;
    Ok(format!("{unsigned}.{}", crate::http_out::base64url(&signature)))
}

/// What a vendor's error body is said as: every hidden value redacted, control characters taken out, every
/// hidden value redacted again, then cut. The first pass matches a value of several lines (a key) whole,
/// before the line ends that hold it together are gone.
fn echoed(body: &[u8], hidden: &[String]) -> String {
    const MOST_CHARS: usize = 200;
    let redacted = redact_secrets(&String::from_utf8_lossy(body), hidden.iter());
    let plain: String = redacted.chars().filter(|c| !c.is_control()).collect();
    redact_secrets(&plain, hidden.iter()).chars().take(MOST_CHARS).collect()
}

struct Answered<'a> {
    origin: &'a str,
    declaration: &'a JwtBearerDeclaration,
    settings: Settings,
    now_ms: i64,
}

/// The fields a 2xx answer writes: the token, held to visible ASCII and `LF_TOKEN_MOST_BYTES`; its end,
/// capped at `LF_TOKEN_MOST_SECONDS` and refused under `LF_TOKEN_SHORTEST_SECONDS`; and each kept field,
/// held to visible ASCII and `LF_TOKEN_KEPT_FIELD_BYTES`. A refusal names lengths, never a value.
fn read_answer(of: &Answered<'_>, body: &[u8]) -> Result<Fields, String> {
    let Answered { origin, declaration, settings, now_ms } = *of;
    let answer = Js::parse(body).ok().filter(|answer| matches!(answer, Js::Obj(_))).ok_or_else(|| format!("the answer from {origin} is not a JSON object"))?;
    let named = &declaration.answer.token;
    let token = answer.get(named).and_then(Js::as_str).ok_or_else(|| format!("the answer from {origin} has no text {named}"))?;
    if token.len() as u64 > settings.most_bytes {
        return Err(format!("the token from {origin} is {} bytes, more than {} ({MOST_BYTES_ENV})", token.len(), settings.most_bytes));
    }
    if !visible(token) {
        return Err(format!("the token from {origin} ({} bytes) is empty or holds a space, a line end or another character that is not visible ASCII", token.len()));
    }
    let seconds = lifetime(&answer, of)?;
    let most = i64::try_from(settings.most_seconds).unwrap_or(i64::MAX);
    let least = i64::try_from(settings.shortest_seconds).unwrap_or(i64::MAX);
    let kept_for = seconds.unwrap_or(most).min(most);
    if kept_for < least {
        return Err(format!("the token from {origin} lives {kept_for} seconds, under the shortest listen-fire keeps ({least})"));
    }
    let mut changed = Fields::from([
        ("access_token".to_string(), token.to_string()),
        ("expires_at".to_string(), iso_instant(now_ms.saturating_add(kept_for.saturating_mul(1000)))),
    ]);
    for kept in &declaration.answer.keep {
        let value = answer.get(kept).and_then(Js::as_str).ok_or_else(|| format!("the answer from {origin} has no text {kept}, which the credential keeps"))?;
        if value.len() as u64 > settings.kept_field_bytes || !visible(value) {
            return Err(format!(
                "the answer from {origin} gives {kept} as {} bytes; a kept field is visible ASCII, at most {} bytes ({KEPT_FIELD_BYTES_ENV})",
                value.len(),
                settings.kept_field_bytes
            ));
        }
        changed.insert(kept.clone(), value.to_string());
    }
    Ok(changed)
}

/// Not empty, and every byte a visible ASCII character: no space, line end or control character, so it
/// can go into a header as it is.
fn visible(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_graphic())
}

/// The token's lifetime in whole seconds as the answer gives it; None when the declaration names none.
/// A negative, missing or unreadable one is a failed refresh.
fn lifetime(answer: &Js, of: &Answered<'_>) -> Result<Option<i64>, String> {
    let Answered { origin, declaration, now_ms, .. } = *of;
    let unreadable = |field: &str| format!("the answer from {origin} gives no lifetime listen-fire can read in {field}");
    let seconds = match &declaration.answer.lifetime {
        None => return Ok(None),
        Some(Lifetime::ExpiresIn(field)) => match answer.get(field) {
            Some(Js::Num(n)) => n.as_f64(),
            Some(Js::Str(text)) => text.trim().parse::<f64>().ok(),
            _ => None,
        }
        .filter(|seconds| seconds.is_finite())
        .ok_or_else(|| unreadable(field))?,
        Some(Lifetime::ExpiresAt(field)) => {
            let at = answer.get(field).and_then(Js::as_str).and_then(parse_instant_ms).ok_or_else(|| unreadable(field))?;
            (at.saturating_sub(now_ms) / 1000) as f64
        }
    };
    if seconds < 0.0 {
        return Err(format!("the token from {origin} lives a negative time"));
    }
    // A float past i64 saturates: the cap takes it from there.
    Ok(Some(seconds.floor() as i64))
}

#[cfg(test)]
pub mod fake {
    //! A token address on loopback: it records each request and answers the next canned answer.

    use std::cell::RefCell;
    use std::rc::Rc;

    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[derive(Debug, Clone)]
    pub struct Request {
        pub path: String,
        pub headers: Vec<(String, String)>,
        pub body: String,
    }

    impl Request {
        pub fn header(&self, name: &str) -> Option<&str> {
            self.headers.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
        }

        /// The signed statement the request carries, in the form or as the bearer.
        pub fn statement(&self) -> String {
            match self.header("authorization").and_then(|a| a.strip_prefix("Bearer ")) {
                Some(bearer) => bearer.to_string(),
                None => url::form_urlencoded::parse(self.body.as_bytes()).find(|(k, _)| k == "assertion").map(|(_, v)| v.into_owned()).unwrap_or_default(),
            }
        }

        /// The statement's claims, decoded.
        pub fn claims(&self) -> serde_json::Value {
            let statement = self.statement();
            let part = statement.split('.').nth(1).unwrap_or_default();
            serde_json::from_slice(&base64::Engine::decode(&base64::engine::general_purpose::URL_SAFE_NO_PAD, part).unwrap()).unwrap()
        }
    }

    #[derive(Clone)]
    pub enum Reply {
        Answer { status: u16, body: String },
        /// Answer `status` with a terminal escape, `with`, and the request's body and authorization echoed.
        Echo { status: u16, with: String },
        /// Accept, read the request, and say nothing for `seconds`.
        Hang { seconds: u64 },
        /// `Answer`, `ms` after the request was read: long enough for another caller to ask meanwhile.
        Later { ms: u64, status: u16, body: String },
        /// Answer `status` with a `Location` and no body.
        Redirect { status: u16, to: String },
    }

    /// Must run inside a LocalSet. Each connection takes the next reply; the last repeats.
    pub async fn token_address(replies: Vec<Reply>) -> (u16, Rc<RefCell<Vec<Request>>>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let seen: Rc<RefCell<Vec<Request>>> = Rc::default();
        let recorded = seen.clone();
        tokio::task::spawn_local(async move {
            let mut replies = replies.into_iter().peekable();
            let mut last: Option<Reply> = None;
            loop {
                let Ok((mut stream, _)) = listener.accept().await else { return };
                if replies.peek().is_some() {
                    last = replies.next();
                }
                let reply = last.clone().unwrap_or(Reply::Answer { status: 500, body: String::new() });
                let recorded = recorded.clone();
                tokio::task::spawn_local(async move {
                    let mut read = Vec::new();
                    let mut chunk = [0u8; 8192];
                    let (head, mut body) = loop {
                        let n = stream.read(&mut chunk).await.unwrap_or(0);
                        if n == 0 {
                            return;
                        }
                        read.extend_from_slice(&chunk[..n]);
                        if let Some(end) = read.windows(4).position(|w| w == b"\r\n\r\n") {
                            break (String::from_utf8_lossy(&read[..end]).to_string(), read[end + 4..].to_vec());
                        }
                    };
                    let length = head.lines().find_map(|line| line.to_ascii_lowercase().strip_prefix("content-length:").map(|n| n.trim().parse::<usize>().unwrap_or(0))).unwrap_or(0);
                    while body.len() < length {
                        let n = stream.read(&mut chunk).await.unwrap_or(0);
                        if n == 0 {
                            break;
                        }
                        body.extend_from_slice(&chunk[..n]);
                    }
                    let mut lines = head.lines();
                    let path = lines.next().and_then(|line| line.split(' ').nth(1)).unwrap_or_default().to_string();
                    let headers = lines.filter_map(|line| line.split_once(':')).map(|(n, v)| (n.trim().to_ascii_lowercase(), v.trim().to_string())).collect();
                    let request = Request { path, headers, body: String::from_utf8_lossy(&body).to_string() };
                    recorded.borrow_mut().push(request.clone());
                    let reply = match reply {
                        Reply::Echo { status, with } => {
                            Reply::Answer { status, body: format!("\u{1b}[31m\r\n{with} {} {}", request.body, request.header("authorization").unwrap_or_default()) }
                        }
                        other => other,
                    };
                    match reply {
                        Reply::Echo { .. } => {}
                        Reply::Answer { status, body } => {
                            let text = format!("HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len());
                            let _ = stream.write_all(text.as_bytes()).await;
                        }
                        Reply::Hang { seconds } => tokio::time::sleep(std::time::Duration::from_secs(seconds)).await,
                        Reply::Later { ms, status, body } => {
                            tokio::time::sleep(std::time::Duration::from_millis(ms)).await;
                            let text = format!("HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len());
                            let _ = stream.write_all(text.as_bytes()).await;
                        }
                        Reply::Redirect { status, to } => {
                            let text = format!("HTTP/1.1 {status} X\r\nlocation: {to}\r\ncontent-length: 0\r\nconnection: close\r\n\r\n");
                            let _ = stream.write_all(text.as_bytes()).await;
                        }
                    }
                });
            }
        });
        (port, seen)
    }

    /// A test key's PEM, its comment lines (which say it guards nothing) left out.
    pub fn key(name: &str) -> String {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/jwt_bearer").join(name);
        std::fs::read_to_string(path).unwrap().lines().filter(|line| !line.starts_with('#')).map(|line| format!("{line}\n")).collect()
    }
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    use super::fake::{Reply, key, token_address as fake_address};
    use super::*;
    use crate::oauth2::{SigningAlgorithm, TokenAnswer};
    use crate::secrets_family::{SecretsBackend, SecretsFamily, WriteBack, now_ms};

    fn on_one_thread<F: std::future::Future>(future: F) -> F::Output {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        tokio::task::LocalSet::new().block_on(&runtime, future)
    }

    /// The design's Google service account, posting to `address`.
    fn google(address: &str) -> JwtBearerDeclaration {
        JwtBearerDeclaration {
            key: "private_key".into(),
            algorithm: SigningAlgorithm::Rs256,
            claims: vec![
                ("iss".into(), Claim::Field { name: "client_email".into(), optional: false }),
                ("scope".into(), Claim::Text("https://www.googleapis.com/auth/cloud-platform".into())),
                ("sub".into(), Claim::Field { name: "subject".into(), optional: true }),
            ],
            audience: Audience::TokenAddress,
            statement_seconds: 300,
            token_address: vec![AddressPart::Text(address.into())],
            statement_in: StatementIn::AssertionForm,
            exchange_headers: Vec::new(),
            answer: TokenAnswer { token: "access_token".into(), lifetime: Some(Lifetime::ExpiresIn("expires_in".into())), keep: Vec::new() },
        }
    }

    /// The design's GitHub App installation token, its origin `origin`.
    fn github(origin: &str) -> JwtBearerDeclaration {
        JwtBearerDeclaration {
            key: "private_key".into(),
            algorithm: SigningAlgorithm::Rs256,
            claims: vec![("iss".into(), Claim::Field { name: "app_id".into(), optional: false })],
            audience: Audience::None,
            statement_seconds: 540,
            token_address: vec![
                AddressPart::Text(format!("{origin}/")),
                AddressPart::Text("app/installations/".into()),
                AddressPart::Field("installation_id".into()),
                AddressPart::Text("/access_tokens".into()),
            ],
            statement_in: StatementIn::BearerHeader,
            exchange_headers: vec![("accept".into(), "application/vnd.github+json".into())],
            answer: TokenAnswer { token: "token".into(), lifetime: Some(Lifetime::ExpiresAt("expires_at".into())), keep: Vec::new() },
        }
    }

    fn entry(pairs: &[(&str, &str)]) -> Fields {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    fn google_entry() -> Fields {
        let mut fields = entry(&[("client_email", "wake@project.iam.gserviceaccount.example"), ("private_key", &key("pkcs8_2048.pem"))]);
        fields.extend(pinned().fields());
        fields
    }

    /// The pin these tests' entries hold and their declarations stand for: the digest itself is crate::token_pin's to test.
    fn pinned() -> crate::token_pin::Pin {
        crate::token_pin::Pin { digest: "the-pinned-digest".into(), key_field: "private_key".into(), kept_fields: "[]".into() }
    }

    fn quick() -> Settings {
        Settings { call_timeout_ms: 2_000, ..Settings::default() }
    }

    const NO_COUNT: &dyn Fn() = &|| {};

    async fn mint(declaration: &JwtBearerDeclaration, fields: &Fields, settings: Settings) -> Result<Fields, String> {
        minted(&Minting { module: "wake", credential: "gsa", declaration, pin: &pinned(), settings, now_ms: now_ms(), on_attempt: NO_COUNT }, fields).await
    }

    fn public_half(name: &str) -> Vec<u8> {
        let text = key(name);
        let body: String = text.lines().filter(|line| !line.starts_with("-----")).collect();
        base64::engine::general_purpose::STANDARD.decode(body).unwrap()
    }

    fn verifies(statement: &str, public: &[u8]) -> bool {
        let (signed, signature) = statement.rsplit_once('.').unwrap();
        let signature = base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(signature).unwrap();
        ring::signature::UnparsedPublicKey::new(&ring::signature::RSA_PKCS1_2048_8192_SHA256, public).verify(signed.as_bytes(), &signature).is_ok()
    }

    fn answering(body: serde_json::Value) -> Vec<Reply> {
        vec![Reply::Answer { status: 200, body: body.to_string() }]
    }

    #[test]
    fn a_statement_verifies_with_the_public_half() {
        on_one_thread(async {
            let (port, seen) = fake_address(answering(json!({ "access_token": "ya29.token", "expires_in": 3599 }))).await;
            let address = format!("http://127.0.0.1:{port}/token");
            let changed = mint(&google(&address), &google_entry(), quick()).await.unwrap();
            assert_eq!(changed.get("access_token").map(String::as_str), Some("ya29.token"));
            let request = seen.borrow()[0].clone();
            assert_eq!(request.path, "/token");
            assert_eq!(request.header("content-type"), Some("application/x-www-form-urlencoded"));
            assert_eq!(request.header("user-agent"), Some(format!("listen-fire/{}", env!("CARGO_PKG_VERSION")).as_str()));
            assert!(request.body.starts_with("grant_type=urn%3Aietf%3Aparams%3Aoauth%3Agrant-type%3Ajwt-bearer&assertion="), "{}", request.body);
            assert!(verifies(&request.statement(), &public_half("pkcs8_2048.pub.pem")));
            assert!(!verifies(&request.statement(), &public_half("pkcs1_2048.pub.pem")), "another key's public half");
            let header: serde_json::Value = serde_json::from_slice(&base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(request.statement().split('.').next().unwrap()).unwrap()).unwrap();
            assert_eq!(header, json!({ "alg": "RS256", "typ": "JWT" }));
            let claims = request.claims();
            assert_eq!(claims["iss"], "wake@project.iam.gserviceaccount.example");
            assert_eq!(claims["scope"], "https://www.googleapis.com/auth/cloud-platform");
            assert!(claims.get("sub").is_none(), "an optional claim whose field is empty is left out");
            let (iat, exp) = (claims["iat"].as_i64().unwrap(), claims["exp"].as_i64().unwrap());
            assert_eq!(exp - iat, 300, "exp is statementSeconds after iat as sent, iat backdated 60 seconds");
            assert!((iat - (now_ms() / 1000 - 60)).abs() <= 2, "iat is backdated 60 seconds");
        });
    }

    #[test]
    fn a_pkcs1_key_signs_as_a_pkcs8_key_does() {
        on_one_thread(async {
            let (port, seen) = fake_address(answering(json!({ "access_token": "t", "expires_in": 3599 }))).await;
            let address = format!("http://127.0.0.1:{port}/token");
            let pkcs1 = key("pkcs1_2048.pem");
            assert!(pkcs1.starts_with("-----BEGIN RSA PRIVATE KEY-----"));
            // As an operator pastes it into one line of an environment variable: `\n` written out.
            let escaped = pkcs1.replace('\n', "\\n");
            for value in [pkcs1, escaped] {
                let fields = entry(&[("client_email", "a@b.example"), ("private_key", &value)]);
                mint(&google(&address), &fields, quick()).await.unwrap();
                let statement = seen.borrow().last().unwrap().statement();
                assert!(verifies(&statement, &public_half("pkcs1_2048.pub.pem")));
            }
        });
    }

    #[test]
    fn a_key_over_4096_bits_is_signing_key_invalid() {
        let refused = "SIGNING_KEY_INVALID: credential \"gsa\": the field private_key is not a private key listen-fire can sign with (PKCS #8 or PKCS #1 RSA, 2048 to 4096 bits)";
        let big = key("pkcs8_4608.pem");
        let mangled = key("pkcs8_2048.pem").replacen("MII", "MIX", 1);
        for value in [Some(big.as_str()), Some(mangled.as_str()), Some("not a key"), Some("-----BEGIN ENCRYPTED PRIVATE KEY-----\nAAAA\n-----END ENCRYPTED PRIVATE KEY-----"), Some(""), None] {
            let error = signing_key("gsa", "private_key", value).err().unwrap();
            assert_eq!(error, refused);
        }
        assert!(signing_key("gsa", "private_key", Some(&key("pkcs8_2048.pem"))).is_ok());
    }

    #[test]
    fn aud_is_the_address_posted_to() {
        on_one_thread(async {
            let (port, seen) = fake_address(answering(json!({ "access_token": "t", "expires_in": 3599 }))).await;
            let address = format!("http://127.0.0.1:{port}/oauth2/token");
            for (audience, expected) in [
                (Audience::TokenAddress, Some(address.clone())),
                (Audience::TokenOrigin, Some(format!("http://127.0.0.1:{port}"))),
                (Audience::TokenHost, Some("127.0.0.1".to_string())),
                (Audience::None, None),
            ] {
                let declaration = JwtBearerDeclaration { audience, ..google(&address) };
                mint(&declaration, &google_entry(), quick()).await.unwrap();
                let request = seen.borrow().last().unwrap().clone();
                assert_eq!(request.path, "/oauth2/token");
                assert_eq!(request.claims().get("aud").and_then(|a| a.as_str()).map(str::to_string), expected, "{audience:?}");
            }
        });
    }

    #[test]
    fn a_field_value_that_moves_the_origin_is_refused() {
        let github = github("https://api.github.com");
        for value in ["evil.example/x", "@evil.example", "1?x=", "1#", "1%2F..", "a b", "ü"] {
            assert_eq!(
                token_address("gh", &github, &entry(&[("installation_id", value)])).unwrap_err(),
                "TOKEN_ADDRESS_REFUSED: credential \"gh\": the field installation_id goes into the token address, so it may hold only letters, digits, -, _ and ., and may not be empty, . or ..",
                "{value}"
            );
        }
        // A first part that does not close its origin, as the declaration's read never lets through: the
        // value would move the host, and the one parsed address is refused.
        let open = JwtBearerDeclaration { token_address: vec![AddressPart::Text("https://api.github.com".into()), AddressPart::Field("installation_id".into())], ..github.clone() };
        assert_eq!(
            token_address("gh", &open, &entry(&[("installation_id", ".evil.example")])).unwrap_err(),
            "TOKEN_ADDRESS_REFUSED: credential \"gh\": the token address built from installation_id leaves https://api.github.com"
        );
        let built = token_address("gh", &github, &entry(&[("installation_id", "123.4-5_6")])).unwrap();
        assert_eq!(built.as_str(), "https://api.github.com/app/installations/123.4-5_6/access_tokens");
    }

    #[test]
    fn a_field_value_of_dot_dot_is_refused() {
        let github = github("https://api.github.com");
        for fields in [entry(&[("installation_id", "..")]), entry(&[("installation_id", ".")]), entry(&[("installation_id", "")]), entry(&[])] {
            assert_eq!(
                token_address("gh", &github, &fields).unwrap_err(),
                "TOKEN_ADDRESS_REFUSED: credential \"gh\": the field installation_id goes into the token address, so it may hold only letters, digits, -, _ and ., and may not be empty, . or .."
            );
        }
    }

    fn answered_at(declaration: &JwtBearerDeclaration, settings: Settings, now: i64, body: serde_json::Value) -> Result<Fields, String> {
        read_answer(&Answered { origin: "https://oauth2.googleapis.com", declaration, settings, now_ms: now }, body.to_string().as_bytes())
    }

    const NOW: i64 = 1_800_000_000_000;

    #[test]
    fn a_huge_expires_in_is_capped() {
        let google = google("https://oauth2.googleapis.com/token");
        for huge in [json!(1_000_000_000_i64), json!("1e300"), json!(1e300)] {
            let changed = answered_at(&google, Settings::default(), NOW, json!({ "access_token": "t", "expires_in": huge })).unwrap();
            assert_eq!(changed["expires_at"], iso_instant(NOW + 3_600_000), "{huge}");
        }
        let changed = answered_at(&google, Settings::default(), NOW, json!({ "access_token": "t", "expires_in": "1799" })).unwrap();
        assert_eq!(changed["expires_at"], iso_instant(NOW + 1_799_000));
        let declaring_none = JwtBearerDeclaration { answer: TokenAnswer { lifetime: None, ..google.answer.clone() }, ..google.clone() };
        let changed = answered_at(&declaring_none, Settings::default(), NOW, json!({ "access_token": "t" })).unwrap();
        assert_eq!(changed["expires_at"], iso_instant(NOW + 3_600_000), "no lifetime declared: the longest kept");
    }

    #[test]
    fn a_huge_expires_at_is_capped() {
        let github = github("https://api.github.com");
        let changed = answered_at(&github, Settings::default(), NOW, json!({ "token": "ghs_t", "expires_at": "2999-01-01T00:00:00Z" })).unwrap();
        assert_eq!(changed["expires_at"], iso_instant(NOW + 3_600_000));
        let changed = answered_at(&github, Settings::default(), NOW, json!({ "token": "ghs_t", "expires_at": iso_instant(NOW + 600_000) })).unwrap();
        assert_eq!(changed["expires_at"], iso_instant(NOW + 600_000));
    }

    #[test]
    fn a_lifetime_under_the_shortest_is_a_failed_refresh() {
        let google = google("https://oauth2.googleapis.com/token");
        let short = answered_at(&google, Settings::default(), NOW, json!({ "access_token": "t", "expires_in": 60 }));
        assert_eq!(short.unwrap_err(), "the token from https://oauth2.googleapis.com lives 60 seconds, under the shortest listen-fire keeps (120)");
        assert_eq!(answered_at(&google, Settings::default(), NOW, json!({ "access_token": "t", "expires_in": -5 })).unwrap_err(), "the token from https://oauth2.googleapis.com lives a negative time");
        for unreadable in [json!({ "access_token": "t", "expires_in": "soon" }), json!({ "access_token": "t" }), json!({ "access_token": "t", "expires_in": null })] {
            assert_eq!(answered_at(&google, Settings::default(), NOW, unreadable).unwrap_err(), "the answer from https://oauth2.googleapis.com gives no lifetime listen-fire can read in expires_in");
        }
        let github = github("https://api.github.com");
        assert_eq!(
            answered_at(&github, Settings::default(), NOW, json!({ "token": "t", "expires_at": iso_instant(NOW - 1_000) })).unwrap_err(),
            "the token from https://oauth2.googleapis.com lives a negative time"
        );
        assert_eq!(
            answered_at(&github, Settings::default(), NOW, json!({ "token": "t", "expires_at": iso_instant(NOW + 30_000) })).unwrap_err(),
            "the token from https://oauth2.googleapis.com lives 30 seconds, under the shortest listen-fire keeps (120)"
        );
    }

    #[test]
    fn a_token_or_a_kept_field_is_held_to_visible_ascii_and_its_length() {
        let google = google("https://oauth2.googleapis.com/token");
        let token = |value: &str| answered_at(&google, Settings::default(), NOW, json!({ "access_token": value, "expires_in": 3599 }));
        for bad in ["a b", "a\r\nx-injected: 1", "a\tb", "a\u{7f}", "é", ""] {
            let refused = token(bad).unwrap_err();
            assert!(refused.starts_with("the token from https://oauth2.googleapis.com ("), "{refused}");
            if !bad.is_empty() {
                assert!(!refused.contains(bad), "the value is never said: {refused}");
            }
        }
        let long = "t".repeat(16_385);
        assert_eq!(token(&long).unwrap_err(), "the token from https://oauth2.googleapis.com is 16385 bytes, more than 16384 (LF_TOKEN_MOST_BYTES)");
        assert!(token(&"t".repeat(16_384)).is_ok());
        let salesforce = JwtBearerDeclaration { answer: TokenAnswer { keep: vec!["instance_url".into()], ..google.answer.clone() }, ..google.clone() };
        let kept = |value: serde_json::Value| answered_at(&salesforce, Settings::default(), NOW, json!({ "access_token": "t", "expires_in": 3599, "instance_url": value }));
        assert_eq!(kept(json!("https://acme.my.salesforce.example")).unwrap()["instance_url"], "https://acme.my.salesforce.example");
        for bad in [json!("https://a.example/\r\nx"), json!("a b"), json!("x".repeat(2_049))] {
            let len = bad.as_str().unwrap().len();
            assert_eq!(
                kept(bad).unwrap_err(),
                format!("the answer from https://oauth2.googleapis.com gives instance_url as {len} bytes; a kept field is visible ASCII, at most 2048 bytes (LF_TOKEN_KEPT_FIELD_BYTES)")
            );
        }
        assert_eq!(
            answered_at(&salesforce, Settings::default(), NOW, json!({ "access_token": "t", "expires_in": 3599 })).unwrap_err(),
            "the answer from https://oauth2.googleapis.com has no text instance_url, which the credential keeps"
        );
        assert_eq!(kept(json!(7)).unwrap_err(), "the answer from https://oauth2.googleapis.com has no text instance_url, which the credential keeps");
    }

    #[test]
    fn a_hung_token_address_times_out_in_total() {
        on_one_thread(async {
            let (port, _) = fake_address(vec![Reply::Hang { seconds: 30 }]).await;
            let address = format!("http://127.0.0.1:{port}/token");
            let started = std::time::Instant::now();
            let refused = mint(&google(&address), &google_entry(), Settings { call_timeout_ms: 300, ..Settings::default() }).await.unwrap_err();
            assert_eq!(refused, format!("{address}: no whole answer within 300 ms (LF_TOKEN_CALL_TIMEOUT_MS)"));
            assert!(started.elapsed() < std::time::Duration::from_secs(5));
        });
    }

    #[test]
    fn a_failure_names_the_token_address_without_its_query() {
        on_one_thread(async {
            let (port, _) = fake_address(vec![Reply::Hang { seconds: 30 }]).await;
            let address = format!("http://127.0.0.1:{port}/token");
            let refused = mint(&google(&format!("{address}?api_key=hunter2")), &google_entry(), Settings { call_timeout_ms: 300, ..Settings::default() }).await.unwrap_err();
            assert_eq!(refused, format!("{address}: no whole answer within 300 ms (LF_TOKEN_CALL_TIMEOUT_MS)"));
        });
    }

    #[test]
    fn an_echoed_assertion_is_redacted_and_control_characters_stripped() {
        on_one_thread(async {
            let fields = google_entry();
            for declaration in [google("http://127.0.0.1:0/token"), JwtBearerDeclaration { statement_in: StatementIn::BearerHeader, ..google("http://127.0.0.1:0/token") }] {
                let (port, seen) = fake_address(vec![Reply::Echo { status: 400, with: format!("email {}", fields["client_email"]) }]).await;
                let address = format!("http://127.0.0.1:{port}/token");
                let declaration = JwtBearerDeclaration { token_address: vec![AddressPart::Text(address.clone())], ..declaration };
                let refused = mint(&declaration, &fields, quick()).await.unwrap_err();
                let statement = seen.borrow()[0].statement();
                assert!(refused.starts_with(&format!("HTTP 400 from http://127.0.0.1:{port}: [31memail [redacted] ")), "{refused}");
                assert!(!refused.chars().any(char::is_control), "{refused:?}");
                assert!(!statement.split('.').any(|part| refused.contains(part)), "{refused}");
                assert!(!refused.contains(&fields["client_email"]), "{refused}");
            }
        });
    }

    #[test]
    fn a_vendor_echoing_the_whole_key_over_several_lines_is_printed_without_its_body() {
        on_one_thread(async {
            let fields = google_entry();
            let (port, _) = fake_address(vec![Reply::Answer { status: 400, body: format!("bad key:\n{}\ndone", fields["private_key"]) }]).await;
            let address = format!("http://127.0.0.1:{port}/token");
            let refused = mint(&google(&address), &fields, quick()).await.unwrap_err();
            for line in fields["private_key"].lines().filter(|line| !line.starts_with("-----")) {
                assert!(!refused.contains(line), "{refused}");
            }
            assert!(refused.contains("[redacted]"), "{refused}");
        });
    }

    #[test]
    fn a_redirect_from_the_token_address_is_not_followed() {
        on_one_thread(async {
            for status in [307u16, 308] {
                let (second, reached) = fake_address(answering(json!({ "access_token": "ya29.elsewhere", "expires_in": 3599 }))).await;
                let (first, asked) = fake_address(vec![Reply::Redirect { status, to: format!("http://127.0.0.1:{second}/token") }]).await;
                let refused = mint(&google(&format!("http://127.0.0.1:{first}/token")), &google_entry(), quick()).await.unwrap_err();
                assert!(refused.starts_with(&format!("HTTP {status} from http://127.0.0.1:{first}:")), "{refused}");
                assert_eq!(asked.borrow().len(), 1);
                assert!(reached.borrow().is_empty(), "the statement was sent to the address a redirect named");
            }
        });
    }

    /// A store of one entry, in memory.
    struct Memory {
        fields: RefCell<Fields>,
    }

    impl SecretsBackend for Memory {
        fn resolve(&self, _: &str) -> Result<Option<Record>, String> {
            Ok(Some(Record::of(self.fields.borrow().clone())))
        }

        fn write_back(&self, _: &str, fields: &Fields, expected: &str) -> Result<WriteBack, String> {
            let now = Record::of(self.fields.borrow().clone());
            if now.version != expected {
                return Ok(WriteBack::Conflict(now));
            }
            self.fields.borrow_mut().extend(fields.clone());
            Ok(WriteBack::Written(Record::of(self.fields.borrow().clone())))
        }
    }

    fn family_over(fields: Fields) -> (SecretsFamily, Rc<RefCell<Vec<String>>>) {
        let warned: Rc<RefCell<Vec<String>>> = Rc::default();
        let said = warned.clone();
        (SecretsFamily::new(Box::new(Memory { fields: RefCell::new(fields) }), Box::new(move |m| said.borrow_mut().push(m.to_string()))), warned)
    }

    /// One refresh through the family, as a call's would run, counting the exchanges made.
    async fn refresh_through(family: &SecretsFamily, declaration: &JwtBearerDeclaration, settings: Settings, counted: &Cell<u32>) -> Result<Record, crate::secrets_family::SecretError> {
        refresh_pinned(family, declaration, &pinned(), settings, counted).await
    }

    /// One refresh through the family, the declaration held now pinned as `pin`.
    async fn refresh_pinned(family: &SecretsFamily, declaration: &JwtBearerDeclaration, pin: &crate::token_pin::Pin, settings: Settings, counted: &Cell<u32>) -> Result<Record, crate::secrets_family::SecretError> {
        let on_attempt = || counted.set(counted.get() + 1);
        let refresher = |current: Record| -> crate::secrets_family::LocalFuture<'_, Result<Fields, RefreshFailure>> {
            Box::pin(async move { refreshed(Minting { module: "wake", credential: "gsa", declaration, pin, settings, now_ms: now_ms(), on_attempt: &on_attempt }, &current).await })
        };
        let seen = family.resolve("gsa").unwrap().version;
        family.refresh("gsa", &seen, &refresher).await
    }

    #[test]
    fn the_attempt_is_written_on_the_entry() {
        on_one_thread(async {
            let (port, _) = fake_address(vec![
                Reply::Answer { status: 401, body: r#"{"error":"invalid_grant"}"#.into() },
                Reply::Answer { status: 200, body: json!({ "access_token": "ya29.minted", "expires_in": 3599 }).to_string() },
            ])
            .await;
            let declaration = google(&format!("http://127.0.0.1:{port}/token"));
            let (family, _) = family_over(google_entry());
            let counted = Cell::new(0);
            let before = now_ms();
            let failed = refresh_through(&family, &declaration, quick(), &counted).await.unwrap_err();
            assert_eq!(failed.name(), "SecretRefreshFailed");
            let entry = family.resolve("gsa").unwrap().fields;
            let at = parse_instant_ms(&entry[TOKEN_ATTEMPTED_AT_FIELD]).unwrap();
            assert!(at >= before - 1 && at <= now_ms(), "the attempt's time");
            assert_eq!(entry[TOKEN_LAST_FAILURE_FIELD], format!("HTTP 401 from http://127.0.0.1:{port}: {{\"error\":\"invalid_grant\"}}"));
            assert!(!entry.contains_key("access_token"));
            // Past the gap, the next attempt succeeds and clears the failure.
            let after_the_gap = Settings { attempt_gap_ms: 1, ..quick() };
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            let record = refresh_through(&family, &declaration, after_the_gap, &counted).await.unwrap();
            assert_eq!(record.fields["access_token"], "ya29.minted");
            assert_eq!(record.fields[TOKEN_LAST_FAILURE_FIELD], "");
            assert!(parse_instant_ms(&record.fields[TOKEN_ATTEMPTED_AT_FIELD]).unwrap() > at);
            assert_eq!(counted.get(), 2, "each exchange counted once");
        });
    }

    #[test]
    fn a_second_attempt_inside_the_gap_returns_the_last_failure() {
        on_one_thread(async {
            let (port, seen) = fake_address(vec![Reply::Answer { status: 403, body: r#"{"error":"access_denied"}"#.into() }]).await;
            let declaration = google(&format!("http://127.0.0.1:{port}/token"));
            let (family, _) = family_over(google_entry());
            let counted = Cell::new(0);
            let first = refresh_through(&family, &declaration, quick(), &counted).await.unwrap_err();
            let second = refresh_through(&family, &declaration, quick(), &counted).await.unwrap_err();
            assert_eq!(seen.borrow().len(), 1, "no second exchange inside the gap");
            assert_eq!(counted.get(), 1);
            let last = format!("HTTP 403 from http://127.0.0.1:{port}: {{\"error\":\"access_denied\"}}");
            assert_eq!(first.message(), format!("refreshing credential \"gsa\" failed: {last}"));
            assert!(second.message().starts_with(&format!("refreshing credential \"gsa\" failed: {last} (the last attempt, ")), "{}", second.message());
            assert!(second.message().ends_with(" ms ago; listen-fire makes no other within 10000 ms, LF_TOKEN_ATTEMPT_GAP_MS)"), "{}", second.message());
            // A successful attempt inside the gap leaves the token it made to be used.
            let (port, seen) = fake_address(answering(json!({ "access_token": "ya29.held", "expires_in": 3599 }))).await;
            let declaration = google(&format!("http://127.0.0.1:{port}/token"));
            let (family, _) = family_over(google_entry());
            refresh_through(&family, &declaration, quick(), &counted).await.unwrap();
            let again = refresh_through(&family, &declaration, quick(), &counted).await.unwrap();
            assert_eq!(again.fields["access_token"], "ya29.held");
            assert_eq!(seen.borrow().len(), 1);
        });
    }

    #[test]
    fn a_failed_exchange_leaves_a_still_valid_token_in_place() {
        on_one_thread(async {
            let (port, seen) = fake_address(vec![Reply::Answer { status: 503, body: r#"{"error":"unavailable"}"#.into() }]).await;
            let declaration = google(&format!("http://127.0.0.1:{port}/token"));
            let ends = iso_instant(now_ms() + 600_000);
            let mut held = google_entry();
            held.extend(entry(&[("access_token", "ya29.still-valid"), ("expires_at", &ends)]));
            let (family, _) = family_over(held);
            let counted = Cell::new(0);
            // As after a call the vendor answered unauthorized: the token is refreshed while it still has time left.
            refresh_through(&family, &declaration, quick(), &counted).await.unwrap_err();
            assert_eq!(seen.borrow().len(), 1);
            let entry = family.resolve("gsa").unwrap().fields;
            assert_eq!((entry["access_token"].as_str(), entry["expires_at"].as_str()), ("ya29.still-valid", ends.as_str()));
            assert!(entry[TOKEN_LAST_FAILURE_FIELD].starts_with("HTTP 503 from "), "{}", entry[TOKEN_LAST_FAILURE_FIELD]);
        });
    }

    #[test]
    fn a_changed_declaration_is_refused_until_approved() {
        on_one_thread(async {
            let (port, seen) = fake_address(answering(json!({ "access_token": "ya29.approved", "expires_in": 3599 }))).await;
            let declaration = google(&format!("http://127.0.0.1:{port}/token"));
            let changed = crate::token_pin::Pin { digest: "another-digest".into(), ..pinned() };
            // An attempt inside the gap is on the entry: the pin is compared before the gap is.
            let mut fields = google_entry();
            fields.extend(entry(&[(TOKEN_ATTEMPTED_AT_FIELD, &iso_instant(now_ms())), (TOKEN_LAST_FAILURE_FIELD, "HTTP 500 from earlier")]));
            let (family, _) = family_over(fields);
            let counted = Cell::new(0);
            let refused = refresh_pinned(&family, &declaration, &changed, quick(), &counted).await.unwrap_err();
            assert_eq!(
                refused.message(),
                "refreshing credential \"gsa\" failed: TOKEN_DECLARATION_CHANGED: wake's credential \"gsa\" declares a token address or claims that were not approved at connect: run listen-fire connect wake again, or set LF_SECRET__GSA__LF_TOKEN_DECLARATION to what listen-fire connect wake --print-pin prints"
            );
            assert_eq!((seen.borrow().len(), counted.get()), (0, 0), "no exchange");
            assert_eq!(family.resolve("gsa").unwrap().fields[TOKEN_LAST_FAILURE_FIELD], "HTTP 500 from earlier", "nothing written");
            // Approved: the entry holds the new pin, and once past the gap the next exchange is made.
            let version = family.resolve("gsa").unwrap().version;
            family.write_back("gsa", &changed.fields().into_iter().collect(), &version).await.unwrap();
            let past_the_gap = Settings { attempt_gap_ms: 1, ..quick() };
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            let record = refresh_pinned(&family, &declaration, &changed, past_the_gap, &counted).await.unwrap();
            assert_eq!(record.fields["access_token"], "ya29.approved");
            assert_eq!(seen.borrow().len(), 1);
        });
    }

    #[test]
    fn a_credential_with_no_pin_makes_no_token() {
        on_one_thread(async {
            let (port, seen) = fake_address(answering(json!({ "access_token": "ya29.never", "expires_in": 3599 }))).await;
            let declaration = google(&format!("http://127.0.0.1:{port}/token"));
            let never_pinned = entry(&[("client_email", "wake@project.iam.gserviceaccount.example"), ("private_key", &key("pkcs8_2048.pem"))]);
            let (family, _) = family_over(never_pinned);
            let counted = Cell::new(0);
            let refused = refresh_through(&family, &declaration, quick(), &counted).await.unwrap_err();
            assert!(refused.message().contains("TOKEN_DECLARATION_CHANGED: wake's credential \"gsa\""), "{}", refused.message());
            assert!(seen.borrow().is_empty());
            assert!(!family.resolve("gsa").unwrap().fields.contains_key(TOKEN_ATTEMPTED_AT_FIELD), "no attempt was made, so none is marked");
        });
    }

    /// A store whose every write fails, as a sops file or a secrets module that fails its write would.
    struct Unwritable {
        fields: Fields,
    }

    impl SecretsBackend for Unwritable {
        fn resolve(&self, _: &str) -> Result<Option<Record>, String> {
            Ok(Some(Record::of(self.fields.clone())))
        }

        fn write_back(&self, _: &str, _: &Fields, _: &str) -> Result<WriteBack, String> {
            Err("the store refused the write".to_string())
        }
    }

    #[test]
    fn the_gap_holds_in_this_process_when_the_attempt_cannot_be_written() {
        on_one_thread(async {
            let (port, seen) = fake_address(vec![Reply::Answer { status: 403, body: r#"{"error":"access_denied"}"#.into() }]).await;
            let declaration = google(&format!("http://127.0.0.1:{port}/token"));
            let family = SecretsFamily::new(Box::new(Unwritable { fields: google_entry() }), Box::new(|_| {}));
            let counted = Cell::new(0);
            refresh_through(&family, &declaration, quick(), &counted).await.unwrap_err();
            let second = refresh_through(&family, &declaration, quick(), &counted).await.unwrap_err();
            assert_eq!(seen.borrow().len(), 1, "no second exchange inside the gap, though the store holds no attempt");
            assert!(second.message().contains(" ms ago; listen-fire makes no other within 10000 ms, LF_TOKEN_ATTEMPT_GAP_MS)"), "{}", second.message());
            assert!(!family.resolve("gsa").unwrap().fields.contains_key(TOKEN_ATTEMPTED_AT_FIELD));
        });
    }

    #[test]
    fn no_failure_text_holds_the_key_the_statement_or_the_token() {
        on_one_thread(async {
            let fields = google_entry();
            let key_body: Vec<String> = fields["private_key"].lines().filter(|l| !l.starts_with("-----")).map(str::to_string).collect();
            let token = "ya29.a-token-no-text-may-hold";
            let (port, seen) = fake_address(vec![
                Reply::Answer { status: 500, body: String::new() },
                Reply::Answer { status: 200, body: json!({ "access_token": token, "expires_in": 30 }).to_string() },
                Reply::Answer { status: 200, body: json!({ "access_token": format!("{token} x"), "expires_in": 3599 }).to_string() },
                Reply::Answer { status: 200, body: "not json".into() },
            ])
            .await;
            let declaration = google(&format!("http://127.0.0.1:{port}/token"));
            let mut texts = Vec::new();
            for _ in 0..4 {
                texts.push(mint(&declaration, &fields, quick()).await.unwrap_err());
            }
            texts.push(signing_key("gsa", "private_key", Some(&fields["private_key"].replacen("MII", "MIX", 1))).err().unwrap());
            let statements: Vec<String> = seen.borrow().iter().map(|r| r.statement()).collect();
            for text in &texts {
                assert!(!key_body.iter().any(|line| line.len() > 8 && text.contains(line.as_str())), "{text}");
                assert!(!statements.iter().any(|s| text.contains(s.as_str()) || text.contains(s.rsplit('.').next().unwrap())), "{text}");
                assert!(!text.contains(token), "{text}");
            }
        });
    }
}
