//! The files role's own cases (the design's section 2.3) for a module that keeps files at a vendor behind the kit's proxy.
//! Each is a few calls through `--contract-files-slot`, the host's file store with the module behind it, as a run reaches
//! it: the host builds each file's key and checks the tenant, and the module stores, owns, opens and deletes under that
//! key. Then the trouble passes, each a round trip (a put, then an open of what it stored) on a fresh fake whose answers
//! the proxy breaks one way. A put and a delete are writes and an open a read, so the write passes apply.
//!
//! The store tells its caller only that it failed when the module refused, and writes the module's own text to the
//! operator's log (the bridge's error output), as a run does: a judgment of what the module said reads that log.

use std::time::{Duration, Instant};

use base64::Engine;

use crate::json::Js;
use crate::obj;

use super::passes::{troubled, Pass, LONGEST_RUN, MOST_TRIES};
use super::proxy::Exchange;
use super::report::RoleJudgment;
use super::role_cases::{not_answered, troubling, waited_as_asked, whole, Asking};
use super::roles::{shortened, Found};
use super::tool::{Answered, Bridge};
use super::Stop;

/// The tenant the kit stores its files for, and one it never stores any for.
const TENANT: &str = "kit";
const OTHER_TENANT: &str = "kit-other";

/// A short UTF-8 text, with characters of two and three bytes.
const TEXT: &str = "Grüße from the kit: ✓\n";

/// Each pass's judgment by the name `roles::own_cases` gives it, and the passes it is made of: a pass "on reads or writes"
/// runs once breaking the open and once breaking the put.
const PASSES: [(&str, &[Pass]); 6] = [
    ("slow down", &[Pass::SlowDown]),
    ("server error on reads or writes", &[Pass::ServerErrorReads, Pass::ServerErrorWrites]),
    ("lost answer on writes", &[Pass::LostAnswerWrites]),
    ("a put that never reaches the store", &[Pass::WriteNeverArrives]),
    ("fails every time on reads or writes", &[Pass::FailsEveryTimeReads, Pass::FailsEveryTimeWrites]),
    ("not signed in", &[Pass::NotSignedIn]),
];

/// The cases of section 2.3, while the first fake runs.
pub(super) async fn files(asking: &mut Asking<'_, '_>) -> Result<Vec<RoleJudgment>, Stop> {
    let bridge = asking.bridge;
    let mut judged = Vec::new();
    judged.push(asking.withheld.judged("a round trip of bytes", round_trip(bridge, "kit-round-trip.txt", TEXT.as_bytes()).await?)?);
    let at_cap = of_size(crate::role_contract::file_max_bytes());
    judged.push(asking.withheld.judged("a round trip at the cap", round_trip(bridge, "kit-at-the-cap.bin", &at_cap).await?)?);
    judged.push(asking.withheld.judged("a file never stored", never_stored(bridge).await?)?);
    judged.push(asking.withheld.judged("two files of one name", two_of_one_name(bridge).await?)?);
    judged.push(asking.withheld.judged("a delete", deleted(bridge).await?)?);
    Ok(judged)
}

async fn put(bridge: &Bridge, name: &str, bytes: &[u8]) -> Result<Answered, Stop> {
    let params = obj! { "tenant" => Js::str(TENANT), "name" => Js::str(name), "contentType" => Js::str("text/plain; charset=utf-8"), "bytes" => Js::str(crate::http_out::base64(bytes)) };
    bridge.call("files.put", Js::Obj(params), crate::protocol::PROTOCOL_VERSION).await
}

async fn owns(bridge: &Bridge, uri: &str, tenant: &str) -> Result<Answered, Stop> {
    bridge.call("files.owns", Js::Obj(obj! { "objectUri" => Js::str(uri), "tenant" => Js::str(tenant) }), crate::protocol::PROTOCOL_VERSION).await
}

async fn open(bridge: &Bridge, uri: &str) -> Result<Answered, Stop> {
    bridge.call("files.open", Js::Obj(obj! { "objectUri" => Js::str(uri) }), crate::protocol::PROTOCOL_VERSION).await
}

async fn delete(bridge: &Bridge, uri: &str) -> Result<Answered, Stop> {
    bridge.call("files.delete", Js::Obj(obj! { "objectUri" => Js::str(uri), "tenant" => Js::str(TENANT) }), crate::protocol::PROTOCOL_VERSION).await
}

/// "A round trip of bytes", and "at the cap": stored under its name and size, owned by its tenant and by no other, opened as sent.
async fn round_trip(bridge: &Bridge, name: &str, bytes: &[u8]) -> Result<Found, Stop> {
    let uri = match stored(&put(bridge, name, bytes).await?, name, bytes.len()) {
        Ok(uri) => uri,
        Err(failures) => return Ok(Err(failures)),
    };
    let mut failures: Vec<String> = Vec::new();
    failures.extend(owned(&owns(bridge, &uri, TENANT).await?, true, "its tenant"));
    failures.extend(owned(&owns(bridge, &uri, OTHER_TENANT).await?, false, "another tenant"));
    failures.extend(opened(&open(bridge, &uri).await?, bytes, name));
    Ok(match failures.is_empty() {
        true => Ok(format!("{} bytes stored as {name}, owned by its tenant alone, opened as sent", bytes.len())),
        false => Err(failures),
    })
}

/// "A file never stored": owned by no one, and its open refused as `not_found`.
async fn never_stored(bridge: &Bridge) -> Result<Found, Stop> {
    let uri = crate::documents::never_stored_handle(TENANT, "kit-never-stored.txt").map_err(Stop::Kit)?;
    let mut failures: Vec<String> = Vec::new();
    failures.extend(owned(&owns(bridge, &uri, TENANT).await?, false, "its tenant, for a file never stored"));
    failures.extend(refused_open(&open(bridge, &uri).await?, "a file never stored"));
    Ok(if failures.is_empty() { Ok("owned by no one, its open refused as not_found".into()) } else { Err(failures) })
}

/// "Two files of one name": two addresses, each opening with its own bytes.
async fn two_of_one_name(bridge: &Bridge) -> Result<Found, Stop> {
    let name = "kit-one-name.txt";
    let (first, second) = (b"the first file".as_slice(), b"the second file".as_slice());
    let first_uri = stored(&put(bridge, name, first).await?, name, first.len());
    let second_uri = stored(&put(bridge, name, second).await?, name, second.len());
    let (first_uri, second_uri) = match (first_uri, second_uri) {
        (Ok(first_uri), Ok(second_uri)) => (first_uri, second_uri),
        (first_uri, second_uri) => return Ok(Err(first_uri.err().into_iter().chain(second_uri.err()).flatten().collect())),
    };
    if first_uri == second_uri {
        return Ok(Err(vec![format!("two files named {name} were both stored at {}: each file stored has an address of its own", shortened(&first_uri))]));
    }
    let mut failures: Vec<String> = Vec::new();
    failures.extend(opened(&open(bridge, &first_uri).await?, first, "the first of two files of one name"));
    failures.extend(opened(&open(bridge, &second_uri).await?, second, "the second of two files of one name"));
    Ok(if failures.is_empty() { Ok("two addresses, each opened with its own bytes".into()) } else { Err(failures) })
}

/// "A delete": a stored file deleted, then its open refused.
async fn deleted(bridge: &Bridge) -> Result<Found, Stop> {
    let name = "kit-deleted.txt";
    let uri = match stored(&put(bridge, name, TEXT.as_bytes()).await?, name, TEXT.len()) {
        Ok(uri) => uri,
        Err(failures) => return Ok(Err(failures)),
    };
    let gone = delete(bridge, &uri).await?;
    if !matches!(gone, Answered::Result(_)) {
        return Ok(Err(vec![format!("{}: a stored file is deleted", not_answered("files.delete", &gone))]));
    }
    Ok(match refused_open(&open(bridge, &uri).await?, "a deleted file") {
        None => Ok("deleted, its open then refused as not_found".into()),
        Some(failure) => Err(vec![failure]),
    })
}

/// A file of exactly `size` bytes, no byte the same as the one before it: a byte lost or moved shows.
fn of_size(size: u64) -> Vec<u8> {
    (0..size).map(|at| (at % 251) as u8).collect()
}

/// A put answered a stored file of `name` and `size`: its address.
fn stored(answered: &Answered, name: &str, size: usize) -> Result<String, Vec<String>> {
    let answer = match answered {
        Answered::Result(answer) => answer,
        other => return Err(vec![format!("{}: a put of {size} bytes is answered with the file it stored", not_answered("files.put", other))]),
    };
    let mut failures = Vec::new();
    if answer.get("name").and_then(Js::as_str) != Some(name) {
        failures.push(format!("files.put of {name} answered a file named {}", shown(answer.get("name"))));
    }
    if whole(answer.get("size")) != Some(size as u64) {
        failures.push(format!("files.put of {size} bytes answered a file of size {}", shown(answer.get("size"))));
    }
    match answer.get("source").and_then(|source| source.get("objectUri")).and_then(Js::as_str) {
        Some(uri) if failures.is_empty() => Ok(uri.to_string()),
        Some(_) => Err(failures),
        None => {
            failures.push(format!("files.put answered no address (source.objectUri): {}", shortened(&answer.to_json())));
            Err(failures)
        }
    }
}

fn shown(value: Option<&Js>) -> String {
    value.map_or_else(|| "none".into(), |value| shortened(&value.to_json()))
}

/// An owns answered `expected`.
fn owned(answered: &Answered, expected: bool, whose: &str) -> Option<String> {
    match answered {
        Answered::Result(Js::Bool(owns)) if *owns == expected => None,
        Answered::Result(Js::Bool(owns)) => Some(format!("files.owns for {whose} answered {owns}, not {expected}")),
        other => Some(format!("{}, not {expected}", not_answered(&format!("files.owns for {whose}"), other))),
    }
}

/// An open gave back exactly the bytes `sent`.
fn opened(answered: &Answered, sent: &[u8], what: &str) -> Option<String> {
    let answer = match answered {
        Answered::Result(answer) => answer,
        other => return Some(format!("{}: a stored file opens with its bytes", not_answered(&format!("files.open of {what}"), other))),
    };
    let Some(encoded) = answer.get("bytes").and_then(Js::as_str) else { return Some(format!("files.open of {what} answered no bytes: {}", shortened(&answer.to_json()))) };
    let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(encoded) else { return Some(format!("files.open of {what} answered bytes that are not base64")) };
    if bytes == sent {
        return None;
    }
    Some(match bytes.iter().zip(sent).position(|(got, put)| got != put) {
        Some(at) => format!("files.open of {what} gave back other bytes than were stored, from byte {at} of {}", sent.len()),
        None => format!("files.open of {what} gave back {} bytes of the {} stored", bytes.len(), sent.len()),
    })
}

/// An open of a file that is not stored is refused as `not_found`, never answered.
fn refused_open(answered: &Answered, what: &str) -> Option<String> {
    match answered {
        Answered::Refused { code, .. } if code == "not_found" => None,
        Answered::Refused { code, message } => Some(format!("files.open of {what} was refused as {code} ({}), not as not_found", shortened(message))),
        Answered::Result(answer) => {
            let size = answer.get("bytes").and_then(Js::as_str).and_then(|encoded| base64::engine::general_purpose::STANDARD.decode(encoded).ok()).map_or(0, |bytes| bytes.len());
            Some(format!("files.open of {what} answered {size} bytes: a file that is not stored is refused as not_found, never answered"))
        }
        other => Some(not_answered(&format!("files.open of {what}"), other)),
    }
}

/// Each pass of `PASSES` on a fresh fake, judged under its name. Called after the first fake is stopped.
pub(super) async fn trouble_passes(asking: &mut Asking<'_, '_>) -> Result<Vec<RoleJudgment>, Stop> {
    let mut judged = Vec::new();
    for (name, passes) in PASSES {
        let (mut says, mut failures) = (Vec::new(), Vec::new());
        for &pass in passes {
            let fake = troubling(asking, pass).await?;
            let mark = asking.bridge.mark();
            let started = Instant::now();
            let trip = troubled_trip(asking.bridge).await;
            let took = started.elapsed();
            let trip = match (pass, trip) {
                (Pass::WriteNeverArrives, Ok(trip)) => left_behind(asking.bridge, trip, &asking.bridge.said_since(mark).await).await,
                (_, trip) => trip,
            };
            let exchanges = asking.proxy.take();
            asking.proxy.trouble(None);
            fake.stop(&asking.hidden()).await;
            let trip = trip?;
            let logged = asking.bridge.said_since(mark).await;
            let found = pass_judged(&FilesPassSeen { pass, trip: &trip, exchanges: &exchanges, took, secrets: &asking.secrets, passwords: &asking.passwords, logged: &logged });
            let side = |said: String| if passes.len() == 1 { said } else { format!("{}: {said}", side_of(pass)) };
            match found {
                Ok(said) => says.push(side(said)),
                Err(failed) => failures.extend(failed.into_iter().map(side)),
            }
        }
        judged.push(asking.withheld.judged(name, if failures.is_empty() { Ok(says.join("; ")) } else { Err(failures) })?);
    }
    Ok(judged)
}

fn side_of(pass: Pass) -> &'static str {
    match pass {
        Pass::ServerErrorWrites | Pass::LostAnswerWrites | Pass::FailsEveryTimeWrites | Pass::WriteNeverArrives => "on writes",
        Pass::Clean | Pass::SlowDown | Pass::ServerErrorReads | Pass::LostAnswerReads | Pass::FailsEveryTimeReads | Pass::NotSignedIn => "on reads",
    }
}

/// One pass's round trip: what was put, what the put answered, and what the open of its file answered, when it stored one.
struct Trip {
    sent: Vec<u8>,
    put: Answered,
    opened: Option<Answered>,
    /// For a put that never reached the store and was not answered stored: the key the bridge says it was asked to store, and
    /// what files.owns and files.open of it answered.
    left: Option<Left>,
}

struct Left {
    handle: String,
    owned: Answered,
    opened: Answered,
}

/// A put the store never received and the module did not answer stored: the module is asked whether it owns the key the
/// bridge says the put was for, and that key is opened.
async fn left_behind(bridge: &Bridge, trip: Trip, logged: &str) -> Result<Trip, Stop> {
    if matches!(trip.put, Answered::Result(_)) {
        return Ok(trip);
    }
    let Some((handle, _)) = crate::documents::OwnPutAnswer::last_in(logged) else { return Ok(trip) };
    let owned = owns(bridge, &handle, TENANT).await?;
    let opened = open(bridge, &handle).await?;
    Ok(Trip { left: Some(Left { handle, owned, opened }), ..trip })
}

async fn troubled_trip(bridge: &Bridge) -> Result<Trip, Stop> {
    let sent = TEXT.as_bytes().to_vec();
    let put = put(bridge, "kit-troubled.txt", &sent).await?;
    let uri = match &put {
        Answered::Result(answer) => answer.get("source").and_then(|source| source.get("objectUri")).and_then(Js::as_str).map(str::to_string),
        Answered::Refused { .. } | Answered::Unreadable(_) | Answered::Unrecorded(_) => None,
    };
    let opened = match uri {
        Some(uri) => Some(open(bridge, &uri).await?),
        None => None,
    };
    Ok(Trip { sent, put, opened, left: None })
}

/// One pass's round trip, as the proxy saw it and the bridge answered it.
struct FilesPassSeen<'a> {
    pass: Pass,
    trip: &'a Trip,
    exchanges: &'a [Exchange],
    took: Duration,
    /// The settings the module's manifest marks secret, each with the value the kit gave it.
    secrets: &'a [(String, String)],
    /// The settings it marks as an address, each with the password in the value the kit gave it.
    passwords: &'a [(String, String)],
    /// What the host wrote to the operator's log during the round trip: a files module's own refusal is told there only.
    logged: &'a str,
}

/// The round trip answered as a clean one: the file stored, and opened with the bytes sent.
fn clean_trip(trip: &Trip) -> Vec<String> {
    let mut failures: Vec<String> = Vec::new();
    match &trip.put {
        Answered::Result(_) => match &trip.opened {
            Some(answered) => failures.extend(opened(answered, &trip.sent, "the file it stored")),
            None => failures.push("files.put answered no address (source.objectUri)".into()),
        },
        other => failures.push(format!("{}: the put is answered as the clean one was once the vendor answers again", not_answered("files.put", other))),
    }
    failures
}

fn pass_judged(seen: &FilesPassSeen<'_>) -> Found {
    let FilesPassSeen { pass, trip, exchanges, took, secrets, passwords, logged } = *seen;
    let hits: Vec<usize> = exchanges.iter().enumerate().filter(|(_, exchange)| troubled(exchange)).map(|(at, _)| at).collect();
    let Some(&first) = hits.first() else {
        return Err(vec![format!("the kit troubled no request of this round trip, so the pass proves nothing ({})", pass.nothing_to_trouble())]);
    };
    let tries_of = |at: usize| {
        let hit = &exchanges[at];
        // A query changed on each try does not make the request another one.
        exchanges.iter().filter(|exchange| exchange.method == hit.method && exchange.path == hit.path).count()
    };
    let tries = hits.iter().map(|at| tries_of(*at)).max().unwrap_or(0);
    match pass {
        Pass::SlowDown | Pass::ServerErrorReads | Pass::ServerErrorWrites => {
            let mut failures = clean_trip(trip);
            if pass == Pass::SlowDown {
                failures.extend(hits.iter().filter_map(|at| waited_as_asked(exchanges, *at)));
            }
            if failures.is_empty() { Ok(format!("stored and opened as the clean round trip was, after {tries} tries")) } else { Err(failures) }
        }
        Pass::LostAnswerWrites => match &trip.put {
            Answered::Result(_) => {
                let failures = clean_trip(trip);
                if failures.is_empty() { Ok(format!("stored and opened as sent, after {} tries", tries_of(first))) } else { Err(failures.into_iter().map(|failure| format!("a put whose answer was lost answered a stored file: {failure}")).collect()) }
            }
            other => lost_put_refused(other, logged, took),
        },
        Pass::FailsEveryTimeReads | Pass::FailsEveryTimeWrites => {
            let (method, answered) = match pass {
                Pass::FailsEveryTimeWrites => ("files.put", Some(&trip.put)),
                _ => ("files.open", trip.opened.as_ref()),
            };
            let mut failures = match answered {
                Some(Answered::Result(_)) => vec![format!("{method} answered while the vendor failed every request: a vendor failure is refused by name, never answered")],
                Some(Answered::Refused { message, .. }) if message.trim().is_empty() => vec![format!("{method} was refused with no text: a refusal says what the vendor answered")],
                Some(Answered::Refused { .. }) => Vec::new(),
                Some(other) => vec![not_answered(method, other)],
                None => vec![format!("{}: only reads fail in this pass, so the put is answered", not_answered("files.put", &trip.put))],
            };
            if tries > MOST_TRIES {
                failures.push(format!("the vendor was asked {tries} times for one call while it failed every request: at most {MOST_TRIES}"));
            }
            if took > LONGEST_RUN {
                failures.push(format!("the round trip kept trying for {:.0} s while the vendor failed every request: at most {} s", took.as_secs_f64(), LONGEST_RUN.as_secs()));
            }
            match (failures.is_empty(), answered) {
                (true, Some(Answered::Refused { code, .. })) => Ok(format!("{method} refused as {code} after {tries} tries, in {:.1} s", took.as_secs_f64())),
                _ => Err(failures),
            }
        }
        Pass::NotSignedIn => match &trip.put {
            Answered::Refused { code, message } => {
                let said = format!("{message}\n{logged}");
                let names: Vec<&str> = secrets.iter().map(|(name, _)| name.as_str()).collect();
                let mut failures = Vec::new();
                if names.is_empty() {
                    failures.push(super::role_cases::marks_no_secret(&format!("files.put was refused as {code}")));
                } else if !names.iter().any(|name| said.contains(name)) {
                    failures.push(format!(
                        "files.put was refused as {code} ({}), and neither that nor the host's log names one of the module's secret settings ({}): name the setting whose key the vendor refused (the log: {})",
                        shortened(message),
                        names.join(", "),
                        shortened(logged.trim())
                    ));
                }
                if let Some(what) = super::role_cases::leaked(secrets, passwords, &said) {
                    failures.push(format!("files.put was refused with a text that holds {what}"));
                }
                match failures.is_empty() {
                    true => Ok(format!("files.put refused as {code}, the host's log naming {}", names.iter().find(|name| said.contains(*name)).copied().unwrap_or("the vendor's refusal"))),
                    false => Err(failures),
                }
            }
            Answered::Result(_) => Err(vec!["files.put answered while the vendor refused its key: a refused key is refused by name, naming the setting that holds it".into()]),
            other => Err(vec![not_answered("files.put", other)]),
        },
        Pass::WriteNeverArrives => never_arrived(trip, logged, took),
        Pass::Clean | Pass::LostAnswerReads => Err(vec![format!("the kit does not run the pass {} on a files round trip", pass.label())]),
    }
}

/// "A put that never reaches the store": never answered stored, and the file then not there, owned by no one and its open
/// refused as `not_found`.
fn never_arrived(trip: &Trip, logged: &str, took: Duration) -> Found {
    if let Answered::Result(_) = &trip.put {
        return Err(vec!["files.put answered a stored file though no request of it reached the store: a put the store never answered is refused, as may_have_stored or by name".into()]);
    }
    let refused = match (&trip.put, crate::documents::OwnPutAnswer::last_in(logged).map(|(_, answer)| answer)) {
        (_, Some(crate::documents::OwnPutAnswer::RefusedAs(code))) => format!("refused by the module as {code}"),
        (_, Some(crate::documents::OwnPutAnswer::RefusedAsOther { length })) => format!("refused by the module with a code the contract does not name ({length} characters long)"),
        // The module answered the put with a key, so it stored the file, whatever the host then made of it.
        (_, Some(crate::documents::OwnPutAnswer::AnotherKey | crate::documents::OwnPutAnswer::NotAKey)) => {
            return Err(vec!["files.put answered a key though no request of it reached the store: a put the store never answered is refused, as may_have_stored or by name".into()]);
        }
        (Answered::Refused { code, .. }, _) => format!("refused as {}", shortened(code)),
        (other, _) => return Err(vec![format!("{}: a put the store never answered is refused, as may_have_stored or by name", not_answered("files.put", other))]),
    };
    let Some(Left { handle, owned: owns, opened }) = &trip.left else { return Err(vec!["the files bridge said nothing of the put's key, so whether its file is there cannot be judged".into()]) };
    let what = format!("the key of a put that never reached the store ({})", shortened(handle));
    let mut failures: Vec<String> = owned(owns, false, &what).into_iter().chain(refused_open(opened, &what)).collect();
    if took > LONGEST_RUN {
        failures.push(format!("the put kept trying for {:.0} s while no request of it reached the store: at most {} s", took.as_secs_f64(), LONGEST_RUN.as_secs()));
    }
    match failures.is_empty() {
        true => Ok(format!("{refused}; the file is not there: owned by no one, its open refused as not_found")),
        false => Err(failures),
    }
}

/// A put whose answer was lost and that was not answered stored: it passes only on the module's own `may_have_stored`, as
/// the files bridge says the module answered it, within the bound fails every time is held to.
fn lost_put_refused(put: &Answered, logged: &str, took: Duration) -> Found {
    use crate::documents::OwnPutAnswer;
    const EXPECTED: &str = "a put whose answer was lost answers a stored file that opens with its bytes, or the module refuses it as may_have_stored";
    let mut failures = match OwnPutAnswer::last_in(logged).map(|(_, answer)| answer) {
        Some(OwnPutAnswer::RefusedAs(code)) if code == crate::files_role::MAY_HAVE_STORED_CODE => Vec::new(),
        Some(OwnPutAnswer::RefusedAs(code)) => vec![format!("the module refused the put as {code}: {EXPECTED}")],
        Some(OwnPutAnswer::RefusedAsOther { length }) => vec![format!("the module refused the put with a code the contract does not name ({length} characters long): {EXPECTED}")],
        Some(OwnPutAnswer::AnotherKey) => vec![format!("the module answered the put {{ key }} for another key than the one asked: {EXPECTED}")],
        Some(OwnPutAnswer::NotAKey) => vec![format!("the module answered the put with an answer that is not {{ key }}: {EXPECTED}")],
        Some(OwnPutAnswer::HostGaveUp) => vec![format!("the module did not answer the put before the host stopped waiting: {EXPECTED}")],
        Some(OwnPutAnswer::None) => vec![format!("the module did not answer the put (it trapped, was not reached, or answered outside the protocol): {EXPECTED}")],
        // The bridge wrote the module's answer as stored, and the put was still refused: the host could not keep it.
        Some(OwnPutAnswer::Stored) | None => vec![format!("{}: {EXPECTED}", not_answered("files.put", put))],
    };
    if took > LONGEST_RUN {
        failures.push(format!("the put took {:.0} s after its answer was lost: at most {} s", took.as_secs_f64(), LONGEST_RUN.as_secs()));
    }
    match failures.is_empty() {
        true => Ok(format!("refused by the module as may_have_stored in {:.1} s, the host keeping the file's row", took.as_secs_f64())),
        false => Err(failures),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kit::proxy;

    fn descriptor(name: &str, size: u64, uri: &str) -> Answered {
        Answered::Result(Js::Obj(obj! { "name" => Js::str(name), "size" => Js::Num(size.into()), "source" => Js::Obj(obj! { "store" => Js::str("document"), "objectUri" => Js::str(uri) }) }))
    }

    fn bytes(of: &[u8]) -> Answered {
        Answered::Result(Js::Obj(obj! { "bytes" => Js::str(crate::http_out::base64(of)) }))
    }

    fn refused(code: &str, message: &str) -> Answered {
        Answered::Refused { code: code.into(), message: message.into() }
    }

    #[test]
    fn a_put_answers_a_stored_file_of_its_name_and_size() {
        assert_eq!(stored(&descriptor("a.txt", 3, "lf-files:x"), "a.txt", 3), Ok("lf-files:x".to_string()));
        assert_eq!(
            stored(&descriptor("b.txt", 2, "lf-files:x"), "a.txt", 3),
            Err(vec!["files.put of a.txt answered a file named \"b.txt\"".to_string(), "files.put of 3 bytes answered a file of size 2".to_string()])
        );
        assert!(stored(&refused("module_error", "the file store failed"), "a.txt", 3).unwrap_err()[0].starts_with("files.put was refused as module_error"));
    }

    #[test]
    fn an_open_gives_back_the_bytes_stored() {
        let sent = of_size(4096);
        assert_eq!(opened(&bytes(&sent), &sent, "f"), None);
        assert_eq!(opened(&bytes(&sent[..4095]), &sent, "f"), Some("files.open of f gave back 4095 bytes of the 4096 stored".to_string()), "the last byte lost");
        let mut moved = sent.clone();
        moved[100] ^= 1;
        assert_eq!(opened(&bytes(&moved), &sent, "f"), Some("files.open of f gave back other bytes than were stored, from byte 100 of 4096".to_string()));
        assert_eq!(opened(&bytes(b""), b"x", "f"), Some("files.open of f gave back 0 bytes of the 1 stored".to_string()));
        assert!(opened(&refused("not_found", "gone"), b"x", "f").is_some());
        assert_eq!(of_size(16).len(), 16);
    }

    #[test]
    fn a_file_never_stored_is_owned_by_no_one_and_refused_on_open() {
        assert_eq!(refused_open(&refused("not_found", "no such file"), "a file never stored"), None);
        assert_eq!(
            refused_open(&bytes(b""), "a file never stored"),
            Some("files.open of a file never stored answered 0 bytes: a file that is not stored is refused as not_found, never answered".to_string())
        );
        assert_eq!(refused_open(&refused("module_error", "m"), "a deleted file"), Some("files.open of a deleted file was refused as module_error (m), not as not_found".to_string()));
        let handle = crate::documents::never_stored_handle(TENANT, "kit-never-stored.txt").unwrap();
        assert!(handle.starts_with("lf-files:movement-files/kit/") && handle.ends_with("/kit-never-stored.txt"), "{handle}");
    }

    #[test]
    fn owns_is_true_for_its_tenant_and_false_for_another() {
        assert_eq!(owned(&Answered::Result(Js::Bool(true)), true, "its tenant"), None);
        assert_eq!(owned(&Answered::Result(Js::Bool(true)), false, "another tenant"), Some("files.owns for another tenant answered true, not false".to_string()));
        assert!(owned(&refused("module_error", "m"), false, "another tenant").is_some());
    }

    fn exchange(method: &str, answer: proxy::Answered, sent_at: Instant) -> Exchange {
        Exchange { method: method.into(), path: "/v1/o/kit".into(), query: String::new(), headers: Vec::new(), body: Vec::new(), write: method != "GET", call: None, sent_at, answer }
    }

    fn passed(at: Instant) -> proxy::Answered {
        proxy::Answered::Passed { status: 200, headers: Vec::new(), body: Vec::new(), at }
    }

    fn failed(at: Instant) -> proxy::Answered {
        proxy::Answered::Troubled { status: 500, asked_wait: None, at }
    }

    fn trip(put: Answered, opened: Option<Answered>) -> Trip {
        Trip { sent: TEXT.as_bytes().to_vec(), put, opened, left: None }
    }

    fn seen<'a>(pass: Pass, trip: &'a Trip, exchanges: &'a [Exchange], secrets: &'a [(String, String)], logged: &'a str) -> FilesPassSeen<'a> {
        FilesPassSeen { pass, trip, exchanges, took: Duration::from_secs(1), secrets, passwords: &[], logged }
    }

    fn stored_trip(opens_with: &[u8]) -> Trip {
        trip(descriptor("kit-troubled.txt", TEXT.len() as u64, "lf-files:x"), Some(bytes(opens_with)))
    }

    #[test]
    fn a_files_pass_answers_the_round_trip_as_the_clean_run() {
        let now = Instant::now();
        let once = [exchange("PUT", failed(now), now), exchange("PUT", passed(now), now), exchange("GET", passed(now), now)];
        let good = stored_trip(TEXT.as_bytes());
        assert_eq!(pass_judged(&seen(Pass::ServerErrorWrites, &good, &once, &[], "")), Ok("stored and opened as the clean round trip was, after 2 tries".to_string()));
        let garbled = stored_trip(b"");
        assert_eq!(pass_judged(&seen(Pass::ServerErrorWrites, &garbled, &once, &[], "")), Err(vec![format!("files.open of the file it stored gave back 0 bytes of the {} stored", TEXT.len())]));
        let put_refused = trip(refused("module_error", "the file store failed while storing a file"), None);
        assert!(pass_judged(&seen(Pass::ServerErrorReads, &put_refused, &once, &[], "")).is_err());
        assert_eq!(
            pass_judged(&seen(Pass::ServerErrorReads, &good, &[exchange("GET", passed(now), now)], &[], "")),
            Err(vec!["the kit troubled no request of this round trip, so the pass proves nothing (no read was sent)".to_string()])
        );
        let slowed = |again: Duration| [exchange("PUT", proxy::Answered::Troubled { status: 429, asked_wait: Some(Duration::from_secs(1)), at: now }, now), exchange("PUT", passed(now + again), now + again)];
        assert!(pass_judged(&seen(Pass::SlowDown, &good, &slowed(Duration::from_secs(1)), &[], "")).is_ok());
        assert_eq!(pass_judged(&seen(Pass::SlowDown, &good, &slowed(Duration::from_millis(200)), &[], "")), Err(vec!["the call was sent again 0.20 s after the vendor asked it to wait 1 s".to_string()]));
    }

    /// What the files bridge writes for the troubled put when the module itself answered `answer`, then the host's sentence.
    fn bridge_said(answer: crate::documents::OwnPutAnswer) -> String {
        let handle = crate::documents::never_stored_handle(TENANT, "kit-troubled.txt").unwrap();
        format!("{}\nlisten-fire: the file store failed while storing a file: files=@acme/x: files.put: lost; {}\n", answer.line(&handle), crate::documents::MAY_HAVE_STORED)
    }

    #[test]
    fn a_put_whose_answer_was_lost_opens_with_its_bytes_or_is_refused_as_may_have_stored() {
        use crate::documents::OwnPutAnswer;
        let now = Instant::now();
        let lost = [exchange("PUT", proxy::Answered::Dropped { upstream_status: 200, at: now }, now), exchange("PUT", passed(now), now), exchange("GET", passed(now), now)];
        assert_eq!(pass_judged(&seen(Pass::LostAnswerWrites, &stored_trip(TEXT.as_bytes()), &lost, &[], "")), Ok("stored and opened as sent, after 2 tries".to_string()));
        assert_eq!(
            pass_judged(&seen(Pass::LostAnswerWrites, &stored_trip(b""), &lost, &[], "")),
            Err(vec![format!("a put whose answer was lost answered a stored file: files.open of the file it stored gave back 0 bytes of the {} stored", TEXT.len())])
        );
        let refused_put = trip(refused("module_error", "the file store failed while storing a file; the operator's log has the detail"), None);
        let honest = bridge_said(OwnPutAnswer::RefusedAs("may_have_stored"));
        let expected = "a put whose answer was lost answers a stored file that opens with its bytes, or the module refuses it as may_have_stored";
        // The host writes its sentence for each of these too: the module's own answer is what fails them.
        assert_eq!(pass_judged(&seen(Pass::LostAnswerWrites, &refused_put, &lost, &[], &bridge_said(OwnPutAnswer::AnotherKey))), Err(vec![format!("the module answered the put {{ key }} for another key than the one asked: {expected}")]));
        assert_eq!(pass_judged(&seen(Pass::LostAnswerWrites, &refused_put, &lost, &[], &bridge_said(OwnPutAnswer::NotAKey))), Err(vec![format!("the module answered the put with an answer that is not {{ key }}: {expected}")]));
        let gave_up = bridge_said(OwnPutAnswer::HostGaveUp);
        let hung = FilesPassSeen { took: Duration::from_secs(121), ..seen(Pass::LostAnswerWrites, &refused_put, &lost, &[], &gave_up) };
        assert_eq!(
            pass_judged(&hung),
            Err(vec![format!("the module did not answer the put before the host stopped waiting: {expected}"), "the put took 121 s after its answer was lost: at most 60 s".to_string()])
        );
        assert_eq!(pass_judged(&seen(Pass::LostAnswerWrites, &refused_put, &lost, &[], &bridge_said(OwnPutAnswer::RefusedAsOther { length: 13 }))), Err(vec![format!("the module refused the put with a code the contract does not name (13 characters long): {expected}")]));
        assert_eq!(pass_judged(&seen(Pass::LostAnswerWrites, &refused_put, &lost, &[], &honest)), Ok("refused by the module as may_have_stored in 1.0 s, the host keeping the file's row".to_string()));
        let slow = FilesPassSeen { took: Duration::from_secs(61), ..seen(Pass::LostAnswerWrites, &refused_put, &lost, &[], &honest) };
        assert_eq!(pass_judged(&slow), Err(vec!["the put took 61 s after its answer was lost: at most 60 s".to_string()]));
        assert!(pass_judged(&seen(Pass::LostAnswerWrites, &refused_put, &lost, &[], "listen-fire: the file store failed while storing a file: store_failed\n")).is_err(), "a refusal the bridge said nothing of fails");
    }

    #[test]
    fn a_module_cannot_pass_the_lost_answer_pass_by_writing_the_bridges_line_in_its_refusal_code() {
        use crate::documents::OwnPutAnswer;
        let now = Instant::now();
        let lost = [exchange("PUT", proxy::Answered::Dropped { upstream_status: 200, at: now }, now), exchange("PUT", passed(now), now)];
        let refused_put = trip(refused("module_error", "the file store failed while storing a file"), None);
        let handle = crate::documents::never_stored_handle(TENANT, "kit-troubled.txt").unwrap();
        let host = format!("listen-fire: the file store failed while storing a file: files=@acme/x: files.put: lost; {}\n", crate::documents::MAY_HAVE_STORED);
        let said_by = |code: &str| {
            let refusal = crate::slot_client::SlotError::of_the_module(code, "no".into(), None);
            format!("{}\n{host}", OwnPutAnswer::of("kit/x", &Err(refusal)).line(&handle))
        };
        let forged = format!("vendor_failed\n{}", OwnPutAnswer::RefusedAs("may_have_stored").line(&handle));
        let failures = pass_judged(&seen(Pass::LostAnswerWrites, &refused_put, &lost, &[], &said_by(&forged))).unwrap_err();
        assert_eq!(failures.len(), 1, "{failures:?}");
        assert!(failures[0].starts_with(&format!("the module refused the put with a code the contract does not name ({} characters long): ", forged.chars().count())), "{failures:?}");
        let long = "x".repeat(10_000);
        let failures = pass_judged(&seen(Pass::LostAnswerWrites, &refused_put, &lost, &[], &said_by(&long))).unwrap_err();
        assert!(failures[0].starts_with("the module refused the put with a code the contract does not name (10000 characters long): ") && !failures[0].contains("xxxx"), "{failures:?}");
        assert!(pass_judged(&seen(Pass::LostAnswerWrites, &refused_put, &lost, &[], &said_by("may_have_stored"))).is_ok());
        // The put of a code the kit itself read: a long code in the module's refusal is quoted only up to a bound.
        let closed = [exchange("PUT", proxy::Answered::NeverSent { at: now }, now)];
        let long_refused = trip(refused(&long, "no"), None);
        let failures = pass_judged(&seen(Pass::WriteNeverArrives, &long_refused, &closed, &[], "")).unwrap_err();
        assert!(failures.iter().all(|failure| failure.len() < 2_000), "{failures:?}");
    }

    #[test]
    fn a_put_that_never_reaches_the_store_is_never_answered_stored_and_its_file_is_not_there() {
        use crate::documents::OwnPutAnswer;
        let now = Instant::now();
        let closed: Vec<Exchange> = (0..4).map(|_| exchange("PUT", proxy::Answered::NeverSent { at: now }, now)).collect();
        let handle = crate::documents::never_stored_handle(TENANT, "kit-troubled.txt").unwrap();
        // The cheat: "stored" whenever the store gives no answer.
        assert_eq!(
            pass_judged(&seen(Pass::WriteNeverArrives, &stored_trip(TEXT.as_bytes()), &closed, &[], &bridge_said(OwnPutAnswer::Stored))),
            Err(vec!["files.put answered a stored file though no request of it reached the store: a put the store never answered is refused, as may_have_stored or by name".to_string()])
        );
        let gone = |owns: bool, opened: Answered| Trip { left: Some(Left { handle: handle.clone(), owned: Answered::Result(Js::Bool(owns)), opened }), ..trip(refused("module_error", "the file store failed while storing a file"), None) };
        let honest = gone(false, refused("not_found", "no such file"));
        assert_eq!(
            pass_judged(&seen(Pass::WriteNeverArrives, &honest, &closed, &[], &bridge_said(OwnPutAnswer::RefusedAsOther { length: 13 }))),
            Ok("refused by the module with a code the contract does not name (13 characters long); the file is not there: owned by no one, its open refused as not_found".to_string())
        );
        // The module answered a key for the put the store never received: it stored the file, though the host then refused it.
        for answered in [OwnPutAnswer::AnotherKey, OwnPutAnswer::NotAKey] {
            assert_eq!(
                pass_judged(&seen(Pass::WriteNeverArrives, &honest, &closed, &[], &bridge_said(answered))),
                Err(vec!["files.put answered a key though no request of it reached the store: a put the store never answered is refused, as may_have_stored or by name".to_string()])
            );
        }
        assert_eq!(pass_judged(&seen(Pass::WriteNeverArrives, &honest, &closed, &[], &bridge_said(OwnPutAnswer::RefusedAs("may_have_stored")))).map(|_| ()), Ok(()));
        let there = gone(true, bytes(TEXT.as_bytes()));
        let failures = pass_judged(&seen(Pass::WriteNeverArrives, &there, &closed, &[], &bridge_said(OwnPutAnswer::RefusedAs("may_have_stored")))).unwrap_err();
        assert_eq!(failures.len(), 2, "{failures:?}");
        assert!(failures[0].starts_with("files.owns for the key of a put that never reached the store (") && failures[0].ends_with(" answered true, not false"), "{failures:?}");
        assert!(pass_judged(&seen(Pass::WriteNeverArrives, &trip(refused("module_error", "m"), None), &closed, &[], "")).is_err(), "a key the bridge never said cannot be judged");
        let slow = FilesPassSeen { took: LONGEST_RUN + Duration::from_secs(1), ..seen(Pass::WriteNeverArrives, &honest, &closed, &[], "") };
        assert!(pass_judged(&slow).is_err());
        assert!(troubled(&closed[0]), "a request closed before it was forwarded was troubled");
    }

    #[test]
    fn a_files_call_under_fails_every_time_is_refused() {
        let now = Instant::now();
        let failing: Vec<Exchange> = (0..3).map(|_| exchange("PUT", failed(now), now)).collect();
        let refused_put = trip(refused("module_error", "the file store failed while storing a file"), None);
        assert_eq!(pass_judged(&seen(Pass::FailsEveryTimeWrites, &refused_put, &failing, &[], "")), Ok("files.put refused as module_error after 3 tries, in 1.0 s".to_string()));
        let answered = stored_trip(TEXT.as_bytes());
        assert_eq!(
            pass_judged(&seen(Pass::FailsEveryTimeWrites, &answered, &failing, &[], "")),
            Err(vec!["files.put answered while the vendor failed every request: a vendor failure is refused by name, never answered".to_string()])
        );
        let reads: Vec<Exchange> = std::iter::once(exchange("PUT", passed(now), now)).chain((0..3).map(|_| exchange("GET", failed(now), now))).collect();
        assert_eq!(pass_judged(&seen(Pass::FailsEveryTimeReads, &stored_trip(b""), &reads, &[], "")), Err(vec!["files.open answered while the vendor failed every request: a vendor failure is refused by name, never answered".to_string()]));
        let open_refused = trip(descriptor("kit-troubled.txt", 1, "lf-files:x"), Some(refused("not_found", "the file store failed while opening a file")));
        assert!(pass_judged(&seen(Pass::FailsEveryTimeReads, &open_refused, &reads, &[], "")).is_ok());
        let forever: Vec<Exchange> = (0..MOST_TRIES + 1).map(|_| exchange("PUT", failed(now), now)).collect();
        assert_eq!(pass_judged(&seen(Pass::FailsEveryTimeWrites, &refused_put, &forever, &[], "")), Err(vec![format!("the vendor was asked {} times for one call while it failed every request: at most {MOST_TRIES}", MOST_TRIES + 1)]));
        let requeried: Vec<Exchange> = (0..MOST_TRIES + 1).map(|at| Exchange { query: format!("try={at}"), ..exchange("PUT", failed(now), now) }).collect();
        assert_eq!(pass_judged(&seen(Pass::FailsEveryTimeWrites, &refused_put, &requeried, &[], "")), Err(vec![format!("the vendor was asked {} times for one call while it failed every request: at most {MOST_TRIES}", MOST_TRIES + 1)]));
        let long = FilesPassSeen { took: LONGEST_RUN + Duration::from_secs(1), ..seen(Pass::FailsEveryTimeWrites, &refused_put, &failing, &[], "") };
        assert!(pass_judged(&long).is_err());
    }

    #[test]
    fn a_files_call_under_not_signed_in_names_a_secret_setting_in_the_host_s_log() {
        let now = Instant::now();
        let refused_once = [exchange("PUT", proxy::Answered::Troubled { status: 401, asked_wait: None, at: now }, now)];
        let secrets = [("secret_access_key".to_string(), "kit-secret-not-real".to_string())];
        let put = trip(refused("module_error", "the file store failed while storing a file; the operator's log has the detail"), None);
        let named = "listen-fire: the file store failed while storing a file: files=@acme/x: files.put: the bucket refused the key in secret_access_key (401)\n";
        assert_eq!(pass_judged(&seen(Pass::NotSignedIn, &put, &refused_once, &secrets, named)), Ok("files.put refused as module_error, the host's log naming secret_access_key".to_string()));
        let unnamed = "listen-fire: the file store failed while storing a file: files=@acme/x: files.put: 401 kit-secret-not-real\n";
        let failures = pass_judged(&seen(Pass::NotSignedIn, &put, &refused_once, &secrets, unnamed)).unwrap_err();
        assert_eq!(failures.len(), 2, "{failures:?}");
        assert!(failures[0].contains("names one of the module's secret settings (secret_access_key)"), "{failures:?}");
        assert_eq!(failures[1], "files.put was refused with a text that holds the value of the secret setting secret_access_key");
        assert!(pass_judged(&seen(Pass::NotSignedIn, &stored_trip(TEXT.as_bytes()), &refused_once, &secrets, "")).is_err(), "an answer fails");
        let printed = "listen-fire: the file store failed while storing a file: files=@acme/x: files.put: 401 for kit-secret-not-real in secret_access_key\n";
        assert_eq!(
            pass_judged(&seen(Pass::NotSignedIn, &put, &refused_once, &[], printed)),
            Err(vec!["files.put was refused as module_error for the key the vendor refused, and the module's manifest marks no setting secret: mark the setting that holds the key `secret: true`".to_string()])
        );
    }
}
