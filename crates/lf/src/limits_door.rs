//! The limits door (docs/adapter-protocol.md, "The limits door"): how a
//! module's own requests to its provider are counted against the limits it
//! declared, rather than listen-fire's calls to it. One listen-fire call can become several
//! provider requests and retries inside the module, which a count per call
//! misses.
//!
//! A module that declares `hostLimits` is handed, on each call listen-fire makes to
//! it, the door's URL and a ticket for that call (the request's
//! `hostLimits`). Before each provider request it asks the door; the door
//! answers from the limiter slot under the caller listen-fire resolved for the call
//! (module, install, credential, team), so the module never sees a counter
//! or a scope's value, only an opaque ticket. listen-fire does not count that call
//! itself: each request is counted once, at the door.
//!
//! The door never waits, as the slot's own contract never does: it answers
//! granted (a permit) or "ask again after this long". A ticket is good until
//! its call answers; the permits its module still holds then are released.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};

use crate::json::Js;
use crate::limiter::{Acquire, Grant, Limiter, NamedRead, NamedWait, named_wait_ms, now_ms};
use crate::obj;

/// The door's last path segment: `{host}/api/public/adapter/{module}/limits`.
pub const DOOR_VERB: &str = "limits";

struct Open {
    module: String,
    /// The limits the ticket counts against, as a refusal names them: the module and the credential entry.
    whose: String,
    request: Acquire,
    limiter: Arc<dyn Limiter>,
    permits: Vec<String>,
}

static OPEN: LazyLock<Mutex<HashMap<String, Open>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

fn open() -> std::sync::MutexGuard<'static, HashMap<String, Open>> {
    OPEN.lock().unwrap_or_else(|p| p.into_inner())
}

/// One call's ticket: good until dropped, when listen-fire has its answer.
pub struct Ticket {
    ticket: String,
}

impl Ticket {
    /// Ends the ticket now, releasing the places its call still holds: at its call's answer, when
    /// other holders of the ticket (a component's requests still being cut) may outlive the call.
    pub fn end(&self) {
        let Some(call) = open().remove(&self.ticket) else { return };
        release_held(call);
    }
}

impl Drop for Ticket {
    fn drop(&mut self) {
        self.end();
    }
}

fn release_held(call: Open) {
    for permit in call.permits {
        let module = call.module.clone();
        crate::limiter::release_dropped(call.limiter.clone(), permit, move |message| eprintln!("listen-fire: the limiter did not release a permit \"{module}\" left held: {message}"));
    }
}

/// The places the door holds for calls still in flight when the process ends: the tickets live in
/// a static, which drops nothing at exit. Released as a call's ending releases them, before the
/// exit waits for releases on their way (`limiter::releases_sent`).
pub fn release_open_at_exit() {
    release_open(|_| true);
}

fn release_open(which: impl Fn(&Open) -> bool) {
    let calls: Vec<Open> = {
        let mut open = open();
        let tickets: Vec<String> = open.iter().filter(|(_, call)| which(call)).map(|(ticket, _)| ticket.clone()).collect();
        tickets.iter().filter_map(|ticket| open.remove(ticket)).collect()
    };
    calls.into_iter().for_each(release_held);
}

/// The door to hand a call to the module at `base_url` (its `hostLimits`),
/// counting under `request`; None where listen-fire serves no door the module can
/// reach (no listener in this process, or a module on another box), and
/// listen-fire then counts the call itself.
pub fn offer(counting: Counting<'_>, base_url: &str) -> Result<Option<(Ticket, serde_json::Value)>, String> {
    let Some(url) = door_url(crate::serve::externals_host_url(), counting.module, base_url) else { return Ok(None) };
    let ticket = open_here(counting)?;
    let carried = serde_json::json!({ "url": url, "ticket": ticket.ticket });
    Ok(Some((ticket, carried)))
}

/// A ticket for one call of `module`, counting under `request`, asked in this process (`acquire_here`)
/// rather than at the door: a WebAssembly module's requests, which the host sends for it.
pub fn open_here(counting: Counting<'_>) -> Result<Ticket, String> {
    let Counting { module, credential, request, limiter } = counting;
    let ticket = crate::http_out::hex(&crate::http_out::random_bytes(24)?);
    open().insert(ticket.clone(), Open { module: module.to_string(), whose: whose_limits(module, credential), request, limiter, permits: Vec::new() });
    Ok(Ticket { ticket })
}

/// One call of a module, as a ticket counts it.
pub struct Counting<'a> {
    /// The external's name: what every key of the module begins with.
    pub module: &'a str,
    /// The credential entry the call is made as, else the install's: what a refusal names.
    pub credential: Option<&'a str>,
    pub request: Acquire,
    pub limiter: Arc<dyn Limiter>,
}

/// The limits of `module` under `credential`, as a refusal names them: these and nothing else.
pub fn whose_limits(module: &str, credential: Option<&str>) -> String {
    match credential {
        Some(credential) => format!("\"{module}\" declares, for credential \"{credential}\""),
        None => format!("\"{module}\" declares"),
    }
}

/// What one acquire on a ticket came to.
#[derive(Debug, Clone, PartialEq)]
pub enum Acquired {
    /// A place, kept on the ticket until it is released or the ticket ends.
    Granted { permit: String },
    /// No place now: ask again at this instant (epoch milliseconds).
    Wait { retry_at_ms: i64 },
    /// The ticket's call has answered, so nothing holds the ticket.
    Ended,
    /// The limiter failed; its error, which may name where the limiter is.
    Failed(String),
}

/// `acquire` at the door, asked in this process. The acquire runs to its end in a task of its own, as the
/// door's does: an asker that stops waiting leaves a place granted after that released at once.
pub async fn acquire_here(ticket: &Ticket) -> Acquired {
    let (module, request, limiter) = {
        let open = open();
        let Some(call) = open.get(&ticket.ticket) else { return Acquired::Ended };
        (call.module.clone(), call.request.clone(), call.limiter.clone())
    };
    let (told, heard) = tokio::sync::oneshot::channel();
    tokio::spawn(acquiring(Acquiring { module, ticket: ticket.ticket.clone(), limiter, request, told }));
    heard.await.unwrap_or_else(|_| Acquired::Failed("the acquire ended before it answered".into()))
}

/// `release` at the door, asked in this process: the permit leaves the ticket and is released. One
/// the ticket no longer holds (its call ended, which released it) is left alone.
pub fn release_here(ticket: &Ticket, permit: &str) {
    let held = {
        let mut open = open();
        open.get_mut(&ticket.ticket).and_then(|call| call.permits.iter().position(|p| p == permit).map(|at| (call.permits.swap_remove(at), call.limiter.clone(), call.module.clone())))
    };
    if let Some((permit, limiter, module)) = held {
        crate::limiter::release_dropped(limiter, permit, move |message| eprintln!("listen-fire: the limiter did not release a permit of \"{module}\": {message}"));
    }
}

/// What a throttle needs of a ticket, taken while the ticket is open so the throttle can still be
/// recorded after the call has answered and the ticket is gone.
pub struct Throttling {
    module: String,
    key: String,
    limiter: Arc<dyn Limiter>,
}

/// The throttle key and limiter of an open ticket; none once its call has ended.
pub fn throttling_of(ticket: &Ticket) -> Option<Throttling> {
    open().get(&ticket.ticket).map(|call| Throttling { module: call.module.clone(), key: call.request.key.clone(), limiter: call.limiter.clone() })
}

impl Throttling {
    /// `throttle` at the door, asked in this process: the throttle key is held until `until_ms`.
    pub async fn hold_until(&self, until_ms: i64) {
        if let Err(error) = self.limiter.throttle_awaited(&self.key, until_ms).await {
            eprintln!("listen-fire: the limiter did not take a throttle of \"{}\": {error}", self.module);
        }
    }
}

/// Where the module at `base_url` reaches this process's door: listen-fire's
/// doors listen on loopback, so only a module on this box can.
fn door_url(host: Option<&str>, module: &str, base_url: &str) -> Option<String> {
    use crate::module_transport::Address;
    let host = host?;
    if !Address::parse(base_url).is_ok_and(|address| address.is_local()) {
        return None;
    }
    let segment: String = url::form_urlencoded::byte_serialize(module.as_bytes()).collect();
    Some(format!("{}/api/public/adapter/{segment}/{DOOR_VERB}", host.trim_end_matches('/')))
}

const NO_CALL: &str = "no call holds this ticket (its call has answered)";

fn refused(status: u16, error: &str, message: String) -> (u16, Js) {
    (status, Js::Obj(obj! { "error" => Js::str(error), "message" => Js::Str(message) }))
}

/// One acquire at the door, and where its answer goes.
struct Acquiring {
    module: String,
    ticket: String,
    limiter: Arc<dyn Limiter>,
    request: Acquire,
    told: tokio::sync::oneshot::Sender<Acquired>,
}

/// The acquire, and the permit it grants kept on its ticket, or released at once when nobody is
/// left to be told of it.
async fn acquiring(acquiring: Acquiring) {
    let Acquiring { module, ticket, limiter, request, told } = acquiring;
    // Counted from the start: a grant that arrives after the exit let the tickets go is released
    // below, and the exit must still be waiting then.
    let _on_its_way = limiter.released().is_none().then(|| crate::limiter::on_its_way(limiter.as_ref()));
    let answer = match limiter.acquire_awaited(&request).await {
        Ok(Grant::Granted { permit }) => {
            let kept = !told.is_closed() && open().get_mut(&ticket).map(|call| call.permits.push(permit.clone())).is_some();
            let unheard = match kept {
                true => told.send(Acquired::Granted { permit: permit.clone() }).is_err(),
                // The asker went away, or the call answered meanwhile: nobody would release it.
                false => {
                    let _ = told.send(Acquired::Ended);
                    true
                }
            };
            if unheard {
                if let Some(call) = open().get_mut(&ticket) {
                    call.permits.retain(|held| *held != permit);
                }
                if let Err(error) = limiter.release_awaited(&permit).await {
                    eprintln!("listen-fire: the limiter did not release a permit \"{module}\" was granted after it stopped asking: {error}");
                }
            }
            return;
        }
        Ok(Grant::Refused { retry_at_ms }) => Acquired::Wait { retry_at_ms },
        Err(error) => Acquired::Failed(error.to_string()),
    };
    let _ = told.send(answer);
}

/// An acquire's outcome as the door answers it. A failure is told as the host's own gate tells it, naming the
/// limits `whose`; the limiter's error, which can name where the limiter is, goes to `log` alone.
fn door_answer(acquired: Acquired, whose: &str, log: &(dyn Fn(String) + Sync)) -> (u16, Js) {
    match acquired {
        Acquired::Granted { permit } => (200, Js::Obj(obj! { "outcome" => Js::str("granted"), "permit" => Js::str(&permit) })),
        Acquired::Wait { retry_at_ms } => {
            let wait = u64::try_from(retry_at_ms.saturating_sub(now_ms())).unwrap_or(0);
            (200, Js::Obj(obj! { "outcome" => Js::str("wait"), "retryAfterMs" => Js::Num(wait.into()) }))
        }
        Acquired::Ended => refused(401, "unauthorized", NO_CALL.into()),
        Acquired::Failed(error) => {
            log(format!("listen-fire: the limiter failed while counting a request of {whose} at the limits door: {error}"));
            refused(502, "limiter_failed", format!("listen-fire could not count this request against the limits {whose}: the limiter failed"))
        }
    }
}

/// The door's answer to `body`, presented with `bearer` at the door of
/// `module` (the path's, decoded): its status and JSON.
pub async fn answer(module: &str, bearer: Option<&str>, body: &Js) -> (u16, Js) {
    answering(Asked { module, bearer, body }, &|line| eprintln!("{line}")).await
}

/// A request at the door.
struct Asked<'a> {
    module: &'a str,
    bearer: Option<&'a str>,
    body: &'a Js,
}

/// `answer`, with the lines the host logs handed to `log`.
async fn answering(asked: Asked<'_>, log: &(dyn Fn(String) + Sync)) -> (u16, Js) {
    let Asked { module, bearer, body } = asked;
    let bad = |message: &str| refused(400, "bad_request", format!("{message} (a limits door request is {{ op: acquire }}, {{ op: release, permit }} or {{ op: throttle, retryAfterMs }})"));
    let Some(ticket) = bearer.and_then(|b| b.strip_prefix("Bearer ")) else {
        return refused(401, "unauthorized", "the door takes the call's ticket as its bearer".into());
    };
    // Held only to read the call: a limiter that is a module is not asked under the lock.
    let (request, limiter, whose) = {
        let open = open();
        match open.get(ticket) {
            Some(call) if call.module == module => (call.request.clone(), call.limiter.clone(), call.whose.clone()),
            Some(call) => return refused(401, "unauthorized", format!("this ticket is for module \"{}\", not \"{module}\"", call.module)),
            None => return refused(401, "unauthorized", NO_CALL.into()),
        }
    };
    let failed = |what: &str| refused(502, "limiter_failed", format!("listen-fire could not {what} the limits {whose}: the limiter failed"));
    match body.get("op").and_then(Js::as_str) {
        Some("acquire") => {
            // Run to its end in a task of its own: a module that closes its connection while it asks
            // drops this answer, and a permit granted after that would stay held, by nobody, until
            // its holdMs lapsed (a module could hold a limit's places that way on purpose).
            let (told, heard) = tokio::sync::oneshot::channel();
            tokio::spawn(acquiring(Acquiring { module: module.to_string(), ticket: ticket.to_string(), limiter, request, told }));
            heard.await.map_or_else(|_| refused(502, "limiter_failed", "the acquire ended before it answered".into()), |acquired| door_answer(acquired, &whose, log))
        }
        Some("release") => {
            let Some(permit) = body.get("permit").and_then(Js::as_str) else { return bad("release: expected `permit`") };
            let held = open().get_mut(ticket).and_then(|call| call.permits.iter().position(|p| p == permit).map(|at| call.permits.swap_remove(at))).is_some();
            if !held {
                // Released already, or never this call's: nothing to free.
                return (200, Js::Obj(obj! {}));
            }
            match limiter.release_awaited(permit).await {
                Ok(()) => (200, Js::Obj(obj! {})),
                Err(error) => {
                    log(format!("listen-fire: the limiter did not release a permit \"{module}\" released at the limits door: {error}"));
                    failed("give back this request's place at")
                }
            }
        }
        Some("throttle") => {
            // Read as every named wait is (`named_wait_ms`): the asker is here to be told one it cannot read.
            let now = now_ms();
            // A throttle that names no length asked for a hold and named none: refused as an unreadable one is.
            let NamedRead::Wait(after) = named_wait_ms(NamedWait::Ms(body.get("retryAfterMs")), now) else {
                return bad("throttle: expected `retryAfterMs`, a number of milliseconds of at least 0");
            };
            match limiter.throttle_awaited(&request.key, now.saturating_add(after)).await {
                Ok(()) => (200, Js::Obj(obj! {})),
                Err(error) => {
                    log(format!("listen-fire: the limiter did not take a throttle \"{module}\" sent at the limits door: {error}"));
                    failed("hold, for the vendor's wait,")
                }
            }
        }
        _ => bad("expected `op`"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::limiter::{Caller, DeclaredLimit, MemoryLimiter, Rate, Scope};

    const MODULE: &str = "@acme/crm";

    fn caller() -> Caller<'static> {
        Caller { module: MODULE, install: Some("crm"), credential: Some("alice_crm"), team: "local" }
    }

    /// A ticket as `offer` opens one, without the listener `offer` needs.
    fn ticket_for(limits: &[DeclaredLimit], limiter: Arc<dyn Limiter>) -> (Ticket, String) {
        let ticket = crate::http_out::hex(&crate::http_out::random_bytes(24).unwrap());
        open().insert(ticket.clone(), Open { module: MODULE.into(), whose: whose_limits(MODULE, Some("alice_crm")), request: caller().request(limits), limiter, permits: Vec::new() });
        (Ticket { ticket: ticket.clone() }, format!("Bearer {ticket}"))
    }

    fn ask(bearer: &str, body: &str) -> (u16, Js) {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        runtime.block_on(answer(MODULE, Some(bearer), &Js::parse(body.as_bytes()).unwrap()))
    }

    fn outcome(answer: &(u16, Js)) -> &str {
        answer.1.get("outcome").and_then(Js::as_str).unwrap_or("")
    }

    #[test]
    fn each_request_is_counted_against_the_declared_limits() {
        let limiter: Arc<dyn Limiter> = Arc::new(MemoryLimiter::with_random(|| 0.0));
        // 10 a minute: a bucket of 2.375, refilled 7.125 a minute.
        let limits = [DeclaredLimit { scope: Scope::Credential, rate: Some(Rate { calls: 10, per_ms: 60_000, burst: None }), concurrent: None }];
        let (_ticket, bearer) = ticket_for(&limits, limiter);
        assert_eq!(outcome(&ask(&bearer, r#"{"op":"acquire"}"#)), "granted");
        assert_eq!(outcome(&ask(&bearer, r#"{"op":"acquire"}"#)), "granted");
        let refused = ask(&bearer, r#"{"op":"acquire"}"#);
        assert_eq!(outcome(&refused), "wait");
        let Some(Js::Num(wait)) = refused.1.get("retryAfterMs") else { panic!("{}", refused.1.to_json()) };
        // The bucket holds two calls; the third waits for the 0.625 of a token it lacks: 5,263 ms.
        assert!(wait.as_u64().is_some_and(|ms| ms > 5_000 && ms <= 5_264), "{wait}");
    }

    #[test]
    fn a_release_frees_a_concurrent_place_and_the_call_ending_frees_the_rest() {
        let limiter: Arc<dyn Limiter> = Arc::new(MemoryLimiter::with_random(|| 0.0));
        let limits = [DeclaredLimit { scope: Scope::Module, rate: None, concurrent: Some(1) }];
        let (ticket, bearer) = ticket_for(&limits, limiter.clone());
        let granted = ask(&bearer, r#"{"op":"acquire"}"#);
        let permit = granted.1.get("permit").and_then(Js::as_str).unwrap().to_string();
        assert_eq!(outcome(&ask(&bearer, r#"{"op":"acquire"}"#)), "wait");
        assert_eq!(ask(&bearer, &format!(r#"{{"op":"release","permit":"{permit}"}}"#)).0, 200);
        assert_eq!(outcome(&ask(&bearer, r#"{"op":"acquire"}"#)), "granted");
        // The module never released that one: the call answering does.
        drop(ticket);
        assert_eq!(ask(&bearer, r#"{"op":"acquire"}"#).0, 401, "the ticket ends with its call");
        let (_next, bearer) = ticket_for(&limits, limiter);
        assert_eq!(outcome(&ask(&bearer, r#"{"op":"acquire"}"#)), "granted");
    }

    /// A call still in flight when the process ends holds its places in a static, which drops
    /// nothing: the exit releases them, and the call's ticket ending later finds nothing to do.
    #[test]
    fn the_places_held_for_calls_in_flight_are_released_at_exit() {
        const IN_FLIGHT: &str = "@acme/in-flight-at-exit";
        let limiter: Arc<dyn Limiter> = Arc::new(MemoryLimiter::with_random(|| 0.0));
        let limits = [DeclaredLimit { scope: Scope::Module, rate: None, concurrent: Some(1) }];
        let (ticket, bearer) = ticket_for(&limits, limiter.clone());
        open().get_mut(bearer.trim_start_matches("Bearer ")).unwrap().module = IN_FLIGHT.into();
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        assert_eq!(outcome(&runtime.block_on(answer(IN_FLIGHT, Some(&bearer), &Js::parse(br#"{"op":"acquire"}"#).unwrap()))), "granted");
        assert!(matches!(limiter.acquire(&caller().request(&limits)).unwrap(), Grant::Refused { .. }), "the call holds the one place");
        release_open(|call| call.module == IN_FLIGHT);
        assert!(matches!(limiter.acquire(&caller().request(&limits)).unwrap(), Grant::Granted { .. }), "the place was released at exit");
        drop(ticket);
    }

    /// A place taken in this process (a WebAssembly module's request) sits in the same table as one taken
    /// at the door: the exit releases it, and its request ending later finds nothing to release.
    #[test]
    fn places_held_at_exit_are_released() {
        const IN_FLIGHT: &str = "@acme/component-in-flight-at-exit";
        let limiter: Arc<dyn Limiter> = Arc::new(MemoryLimiter::with_random(|| 0.0));
        let limits = [DeclaredLimit { scope: Scope::Module, rate: None, concurrent: Some(1) }];
        let as_component = Caller { module: IN_FLIGHT, install: None, credential: None, team: "local" };
        let ticket = open_here(Counting { module: IN_FLIGHT, credential: None, request: as_component.request(&limits), limiter: limiter.clone() }).unwrap();
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let Acquired::Granted { permit } = runtime.block_on(acquire_here(&ticket)) else { panic!("no place") };
        assert!(matches!(runtime.block_on(acquire_here(&ticket)), Acquired::Wait { .. }), "the one place is held");
        release_open(|call| call.module == IN_FLIGHT);
        assert!(matches!(limiter.acquire(&as_component.request(&limits)).unwrap(), Grant::Granted { .. }), "the place was released at exit");
        assert_eq!(runtime.block_on(acquire_here(&ticket)), Acquired::Ended, "the ticket ended with the exit");
        release_here(&ticket, &permit);
        drop(ticket);
    }

    #[test]
    fn a_providers_too_many_requests_holds_the_next_request() {
        let limiter: Arc<dyn Limiter> = Arc::new(MemoryLimiter::with_random(|| 0.0));
        let (_ticket, bearer) = ticket_for(&[], limiter.clone());
        assert_eq!(outcome(&ask(&bearer, r#"{"op":"acquire"}"#)), "granted");
        assert_eq!(ask(&bearer, r#"{"op":"throttle","retryAfterMs":5000}"#).0, 200);
        assert_eq!(outcome(&ask(&bearer, r#"{"op":"acquire"}"#)), "wait");
        // listen-fire's own calls as the same credential are held by it too.
        assert!(matches!(limiter.acquire(&caller().request(&[])).unwrap(), Grant::Refused { .. }));
    }

    /// The `forMs` of each throttle a module limiter was sent, in order.
    fn holds_sent(asked: &std::sync::Mutex<Vec<(String, Js)>>) -> Vec<i64> {
        let asked = asked.lock().unwrap();
        let hold = |params: &Js| match params.get("forMs") {
            Some(Js::Num(ms)) => ms.as_i64().expect("a whole number"),
            _ => panic!("a throttle with no forMs: {}", params.to_json()),
        };
        asked.iter().filter(|(method, _)| method == "limiter.throttle").map(|(_, params)| hold(params)).collect()
    }

    #[cfg(feature = "serve")]
    /// The attack's sequence (LIMITER-ATTACK.md, findings 1 and 3): a module names a wait past what
    /// an instant holds, then one of thousands of years. A panic here fails the test, as it would
    /// stop a release build.
    #[test]
    fn a_wait_a_module_names_is_held_to_120_s_with_a_module_as_limiter_and_panics_nothing() {
        use crate::limiter_module::{ModuleLimiter, tests::{client_at, limiter_serving}};
        let (url, asked) = limiter_serving(|_| Some(Ok(Js::Null)));
        let limiter: Arc<dyn Limiter> = Arc::new(ModuleLimiter::reach(client_at(url, std::time::Duration::from_secs(5))));
        let (_ticket, bearer) = ticket_for(&[], limiter);
        for wait in ["1000000000000000", "200000000000000", "120001"] {
            let from = now_ms();
            let answer = ask(&bearer, &format!(r#"{{"op":"throttle","retryAfterMs":{wait}}}"#));
            assert_eq!(answer.0, 200, "{wait}: {}", answer.1.to_json());
            let held = *holds_sent(&asked).last().expect("a throttle reached the module");
            assert!((120_000 - (now_ms() - from)..=120_000).contains(&held), "{wait} held {held} ms");
        }
        for under in ["1", "0", "1.5"] {
            let from = now_ms();
            assert_eq!(ask(&bearer, &format!(r#"{{"op":"throttle","retryAfterMs":{under}}}"#)).0, 200, "{under}");
            let held = *holds_sent(&asked).last().unwrap();
            assert!((1_000 - (now_ms() - from)..=1_000).contains(&held), "a wait under 1 s is held for 1 s: {under} held {held} ms");
        }
        let from = now_ms();
        assert_eq!(ask(&bearer, r#"{"op":"throttle","retryAfterMs":1e300}"#).0, 200);
        let held = *holds_sent(&asked).last().unwrap();
        assert!((120_000 - (now_ms() - from)..=120_000).contains(&held), "1e300 held {held} ms");
        // A throttle that names no length asked for a hold and named none.
        assert_eq!(ask(&bearer, r#"{"op":"throttle"}"#).0, 400);
        for refused in ["-5", "\"5\"", "null", "{}"] {
            let answer = ask(&bearer, &format!(r#"{{"op":"throttle","retryAfterMs":{refused}}}"#));
            assert_eq!((answer.0, answer.1.get("error").and_then(Js::as_str)), (400, Some("bad_request")), "{refused}");
        }
    }

    #[cfg(feature = "serve")]
    /// The review of ruling C: a module closes its connection to the door while its acquire is on its
    /// way. The permit the limiter then grants must not stay held, by nobody, until its `holdMs` lapses.
    #[test]
    fn a_permit_granted_to_an_asker_that_has_gone_is_released_at_once() {
        use crate::limiter_module::{ModuleLimiter, tests::{client_at, limiter_serving}};
        let (url, asked) = limiter_serving(|method| match method {
            "limiter.acquire" => {
                std::thread::sleep(std::time::Duration::from_millis(300));
                Some(Ok(Js::from(obj! { "granted" => Js::Bool(true), "permit" => Js::str("p-gone") })))
            }
            _ => Some(Ok(Js::Null)),
        });
        let limiter: Arc<dyn Limiter> = Arc::new(ModuleLimiter::reach(client_at(url, std::time::Duration::from_secs(5))));
        let limits = [DeclaredLimit { scope: Scope::Module, rate: None, concurrent: Some(1) }];
        let (_ticket, bearer) = ticket_for(&limits, limiter);
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let acquire = Js::parse(br#"{"op":"acquire"}"#).unwrap();
        runtime.block_on(async {
            let asking = answer(MODULE, Some(&bearer), &acquire);
            assert!(tokio::time::timeout(std::time::Duration::from_millis(100), asking).await.is_err(), "the asker went away before the answer");
            tokio::time::sleep(std::time::Duration::from_millis(700)).await;
        });
        let asked = asked.lock().unwrap();
        let released = asked.iter().any(|(method, params)| method == "limiter.release" && params.get("permit").and_then(Js::as_str) == Some("p-gone"));
        assert!(released, "the permit was released while its ticket is still open: {asked:?}");
    }

    #[cfg(feature = "serve")]
    /// An acquire still on its way when the process exits: the permit it is granted after the exit
    /// let the tickets go is released, and the exit waits for that release.
    #[test]
    fn the_exit_waits_for_the_release_of_a_permit_granted_to_an_acquire_still_on_its_way() {
        use crate::limiter_module::{ModuleLimiter, tests::{client_at, limiter_serving}};
        let (url, asked) = limiter_serving(|method| match method {
            "limiter.acquire" => {
                std::thread::sleep(std::time::Duration::from_millis(300));
                Some(Ok(Js::from(obj! { "granted" => Js::Bool(true), "permit" => Js::str("p-late") })))
            }
            _ => Some(Ok(Js::Null)),
        });
        let limiter: Arc<dyn Limiter> = Arc::new(ModuleLimiter::reach(client_at(url, std::time::Duration::from_secs(5))));
        let limits = [DeclaredLimit { scope: Scope::Module, rate: None, concurrent: Some(1) }];
        let (ticket, bearer) = ticket_for(&limits, limiter);
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let acquire = Js::parse(br#"{"op":"acquire"}"#).unwrap();
        runtime.block_on(async {
            let asking = answer(MODULE, Some(&bearer), &acquire);
            assert!(tokio::time::timeout(std::time::Duration::from_millis(100), asking).await.is_err(), "the acquire is still on its way");
            drop(ticket);
            crate::limiter::releases_sent().await;
        });
        let asked = asked.lock().unwrap();
        let released = asked.iter().any(|(method, params)| method == "limiter.release" && params.get("permit").and_then(Js::as_str) == Some("p-late"));
        assert!(released, "the exit returned before the late permit was released: {asked:?}");
    }

    /// A limiter whose release and throttle fail as a limiter that was silent a moment ago fails them.
    struct NotAsked;

    const NOT_ASKED: &str = "did not answer within 30s a moment ago, so it was not asked";

    impl Limiter for NotAsked {
        fn acquire(&self, _: &Acquire) -> Result<Grant, crate::limiter::LimiterError> {
            Ok(Grant::Granted { permit: "p-1".into() })
        }
        fn release(&self, _: &str) -> Result<(), crate::limiter::LimiterError> {
            Err(crate::limiter::LimiterError::Failed(NOT_ASKED.into()))
        }
        fn throttle(&self, _: &str, _: i64) -> Result<(), crate::limiter::LimiterError> {
            Err(crate::limiter::LimiterError::Failed(NOT_ASKED.into()))
        }
    }

    /// docs/contracts/role-modules.md: a release or a throttle not sent is logged by listen-fire.
    #[test]
    fn a_release_or_throttle_the_limiter_was_not_asked_to_take_is_answered_502_and_logged() {
        let (_ticket, bearer) = ticket_for(&[], Arc::new(NotAsked));
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let logged = Mutex::new(Vec::<String>::new());
        let log = |line: String| logged.lock().unwrap().push(line);
        let at_the_door = |body: &str| runtime.block_on(answering(Asked { module: MODULE, bearer: Some(&bearer), body: &Js::parse(body.as_bytes()).unwrap() }, &log));
        let granted = at_the_door(r#"{"op":"acquire"}"#);
        let permit = granted.1.get("permit").and_then(Js::as_str).unwrap().to_string();
        assert_eq!(at_the_door(&format!(r#"{{"op":"release","permit":"{permit}"}}"#)).0, 502);
        assert_eq!(at_the_door(r#"{"op":"throttle","retryAfterMs":5000}"#).0, 502);
        let logged = logged.lock().unwrap();
        assert_eq!(logged.len(), 2, "{logged:?}");
        assert!(logged[0].starts_with("listen-fire: the limiter did not release a permit") && logged[0].contains(MODULE) && logged[0].ends_with(NOT_ASKED), "{}", logged[0]);
        assert!(logged[1].starts_with("listen-fire: the limiter did not take a throttle") && logged[1].contains(MODULE) && logged[1].ends_with(NOT_ASKED), "{}", logged[1]);
    }

    /// A limiter that fails every ask with an error naming where it is.
    struct Failing;

    const WHERE_IT_IS: &str = "postgres://lf:hunter2@db.internal:5432/limits refused the connection";

    impl Limiter for Failing {
        fn acquire(&self, _: &Acquire) -> Result<Grant, crate::limiter::LimiterError> {
            Err(crate::limiter::LimiterError::Failed(WHERE_IT_IS.into()))
        }
        fn release(&self, _: &str) -> Result<(), crate::limiter::LimiterError> {
            Err(crate::limiter::LimiterError::Failed(WHERE_IT_IS.into()))
        }
        fn throttle(&self, _: &str, _: i64) -> Result<(), crate::limiter::LimiterError> {
            Err(crate::limiter::LimiterError::Failed(WHERE_IT_IS.into()))
        }
    }

    /// What the door tells a module of a failing limiter names the module and the credential entry and says the
    /// limiter failed, as the host's own gate tells a WebAssembly module; the limiter's error goes to the log alone.
    #[test]
    fn a_failing_limiters_error_reaches_the_log_and_never_the_module() {
        let (_ticket, bearer) = ticket_for(&[], Arc::new(Failing));
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let logged = Mutex::new(Vec::<String>::new());
        let log = |line: String| logged.lock().unwrap().push(line);
        let at_the_door = |body: &str| runtime.block_on(answering(Asked { module: MODULE, bearer: Some(&bearer), body: &Js::parse(body.as_bytes()).unwrap() }, &log));
        let acquired = at_the_door(r#"{"op":"acquire"}"#);
        assert_eq!(acquired.0, 502);
        let told = acquired.1.get("message").and_then(Js::as_str).unwrap().to_string();
        assert_eq!(told, "listen-fire could not count this request against the limits \"@acme/crm\" declares, for credential \"alice_crm\": the limiter failed");
        let (_ticket, bearer) = ticket_for(&[], Arc::new(Failing));
        let release = runtime.block_on(answering(Asked { module: MODULE, bearer: Some(&bearer), body: &Js::parse(br#"{"op":"throttle","retryAfterMs":5000}"#).unwrap() }, &log));
        assert_eq!(release.0, 502);
        for answer in [&acquired.1, &release.1] {
            let text = answer.to_json();
            for absent in ["hunter2", "postgres", "db.internal"] {
                assert!(!text.contains(absent), "{text} holds {absent}");
            }
        }
        let logged = logged.lock().unwrap();
        assert!(logged.iter().any(|line| line.contains(WHERE_IT_IS) && line.contains(MODULE)), "{logged:?}");
    }

    /// `body` posted to the door on `port` over HTTP: the answer's status, or 0 for none.
    fn posted(port: u16, bearer: &str, body: &str) -> u16 {
        use std::io::{Read, Write};
        let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        stream.set_read_timeout(Some(std::time::Duration::from_secs(20))).unwrap();
        let path = "/api/public/adapter/%40acme%2Fcrm/limits";
        write!(stream, "POST {path} HTTP/1.1\r\nhost: 127.0.0.1\r\nauthorization: {bearer}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len()).unwrap();
        let mut answer = String::new();
        let _ = stream.read_to_string(&mut answer);
        answer.split(' ').nth(1).and_then(|status| status.parse().ok()).unwrap_or(0)
    }

    #[cfg(feature = "serve")]
    /// Ruling A's attack through `serve`'s own listener over HTTP: a panic in the door's task would
    /// leave the request unanswered (the release build aborts on one), and the listener answers after it.
    #[test]
    fn the_attacks_waits_through_the_listener_are_answered_and_the_listener_answers_after_them() {
        use crate::limiter_module::{ModuleLimiter, tests::{client_at, limiter_serving}};
        let (url, _) = limiter_serving(|method| Some(Ok(if method == "limiter.acquire" { Js::from(obj! { "granted" => Js::Bool(true), "permit" => Js::str("p1") }) } else { Js::Null })));
        let limiter: Arc<dyn Limiter> = Arc::new(ModuleLimiter::reach(client_at(url, std::time::Duration::from_secs(5))));
        let (_ticket, bearer) = ticket_for(&[], limiter);
        let port = crate::listener::serving_the_limits_door();
        for wait in ["1000000000000000", "200000000000000"] {
            assert_eq!(posted(port, &bearer, &format!(r#"{{"op":"throttle","retryAfterMs":{wait}}}"#)), 200, "{wait}");
        }
        assert_eq!(posted(port, &bearer, r#"{"op":"acquire"}"#), 200, "the listener answers after the attack");
    }

    #[test]
    fn the_door_takes_only_an_open_ticket_at_its_own_modules_door() {
        let (_ticket, bearer) = ticket_for(&[], Arc::new(MemoryLimiter::with_random(|| 0.0)));
        let acquire = Js::parse(br#"{"op":"acquire"}"#).unwrap();
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        assert_eq!(runtime.block_on(answer(MODULE, None, &acquire)).0, 401);
        assert_eq!(runtime.block_on(answer(MODULE, Some("Bearer nope"), &acquire)).0, 401);
        assert_eq!(runtime.block_on(answer("@acme/other", Some(&bearer), &acquire)).0, 401);
        assert_eq!(ask(&bearer, r#"{"op":"throttle"}"#).0, 400);
        assert_eq!(ask(&bearer, r#"{"op":"wait"}"#).0, 400);
    }

    #[test]
    fn a_door_is_offered_only_by_a_listening_lf_to_a_module_on_this_box() {
        let host = Some("http://127.0.0.1:7777");
        assert_eq!(door_url(host, MODULE, "http://127.0.0.1:5557/").as_deref(), Some("http://127.0.0.1:7777/api/public/adapter/%40acme%2Fcrm/limits"));
        assert!(door_url(host, MODULE, "unix:/tmp/lf-1.sock").is_some());
        assert_eq!(door_url(host, MODULE, "https://crm.example.com/rpc"), None);
        assert_eq!(door_url(None, MODULE, "http://127.0.0.1:5557/"), None);
    }
}
