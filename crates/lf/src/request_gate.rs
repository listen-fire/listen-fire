//! A WebAssembly module's web requests counted one by one against the limits it declares, when it declares
//! `hostLimits`. listen-fire sends each such request for the module (module_component), so it asks the
//! limiter itself, on the call's ticket in the limits door's table (crate::limits_door), where a module
//! served by Node asks at the door. Also the four numbers an operator sets for this in the environment,
//! read once at start.

use crate::segment::{DeploymentNumber, positive_whole_of};

/// How long one request of a WebAssembly module may wait at its declared limits, in milliseconds.
pub const REQUEST_WAIT_ENV: &str = "LF_MODULE_REQUEST_WAIT_MS";
/// How many requests of one call ask the limiter at once.
pub const REQUESTS_ASKING_ENV: &str = "LF_MODULE_REQUESTS_ASKING";
/// How many requests of one call wait for a place at once.
pub const REQUESTS_WAITING_ENV: &str = "LF_MODULE_REQUESTS_WAITING";
/// How many limits one module's manifest may declare.
pub const DECLARED_LIMITS_ENV: &str = "LF_MODULE_DECLARED_LIMITS";

/// Each declared limit is a bucket per credential, install and tenant; every module in the repository declares two or fewer.
pub const MOST_DECLARED_LIMITS: u64 = 16;

/// The numbers an operator set. A wait, an asking count or a waiting count left unset is the component's own
/// default (`module_component::RequestBounds`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Settings {
    request_wait_ms: Option<u64>,
    asking_per_call: Option<usize>,
    waiting_per_call: Option<usize>,
    pub most_declared_limits: u64,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { request_wait_ms: None, asking_per_call: None, waiting_per_call: None, most_declared_limits: MOST_DECLARED_LIMITS }
    }
}

static SETTINGS: std::sync::OnceLock<Settings> = std::sync::OnceLock::new();

/// Reads the four numbers with `read` (the environment, at start). A value that is set and cannot be
/// read refuses the start by its variable's name; it is never taken as the default.
pub fn configure(read: &dyn Fn(&str) -> Option<String>) -> Result<(), String> {
    let settings = settings_of(read)?;
    // A process configures once; a second reading (the tests' own) keeps the first.
    let _ = SETTINGS.set(settings);
    Ok(())
}

/// The numbers as configured, or the defaults where nothing configured them.
pub fn settings() -> Settings {
    SETTINGS.get().copied().unwrap_or_default()
}

fn settings_of(read: &dyn Fn(&str) -> Option<String>) -> Result<Settings, String> {
    let number = |var: &str, what: &str, example: u64| positive_whole_of(DeploymentNumber { var, raw: read(var).as_deref(), what, example });
    let request_wait_ms = number(REQUEST_WAIT_ENV, "how many milliseconds one web request of a WebAssembly module may wait at its declared limits", 120_000)?;
    // A count of places a call holds: no more than a semaphore holds.
    let places = |var: &str, what: &str, example: u64| -> Result<Option<usize>, String> {
        let Some(places) = number(var, what, example)? else { return Ok(None) };
        let within = usize::try_from(places).ok().filter(|places| *places <= tokio::sync::Semaphore::MAX_PERMITS);
        within.map(Some).ok_or_else(|| format!("{var}=\"{places}\" is above {}, the most it can be. Set it lower, or leave it unset for the default.", tokio::sync::Semaphore::MAX_PERMITS))
    };
    let asking_per_call = places(REQUESTS_ASKING_ENV, "how many web requests of one module call ask the limiter at once", 8)?;
    let waiting_per_call = places(REQUESTS_WAITING_ENV, "how many web requests of one module call wait for a place at its limits at once", 256)?;
    let most_declared_limits = number(DECLARED_LIMITS_ENV, "how many limits one module's manifest may declare", MOST_DECLARED_LIMITS)?.unwrap_or(MOST_DECLARED_LIMITS);
    Ok(Settings { request_wait_ms, asking_per_call, waiting_per_call, most_declared_limits })
}

pub use asking::{Asking, CallTicket, Opening, Place, request_wait};

#[cfg(feature = "wasm")]
pub use asking::Refused;
#[cfg(feature = "wasm")]
pub use gate::{ForTheRun, HostGate, NoRequests, counted_for_the_run, request_bounds};

/// How long one request waits for a place when the operator set nothing: the component's own default
/// (`module_component::MOST_REQUEST_WAIT`), which a test holds equal, for a build with no components too.
const MOST_REQUEST_WAIT: std::time::Duration = std::time::Duration::from_secs(120);

/// A module's places asked one by one at its declared limits, under a ticket of the limits door's table
/// (crate::limits_door): the requests listen-fire sends for a WebAssembly module, and the reads it makes
/// itself of a link a module answered.
mod asking {
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use crate::limiter::{Acquire, LEAST_WAIT_MS, Limiter, NamedWait, ReadingWait, named_wait_or_least_ms, now_ms};
    use crate::limits_door::{Acquired, Counting, Throttling, Ticket, acquire_here, open_here, release_here, throttling_of, whose_limits};

    /// The least time between two asks of one request: a floor under a limiter's fault, an answer for a time already past, so no operator sets it.
    /// A request within this much of its time limit is therefore refused as too late even when its place would have opened sooner.
    pub(crate) const LEAST_PAUSE_BETWEEN_ASKS: Duration = Duration::from_millis(5);

    /// How long one request may wait for a place, the default where the operator set nothing.
    pub fn request_wait() -> Duration {
        super::settings().request_wait_ms.map_or(super::MOST_REQUEST_WAIT, Duration::from_millis)
    }

    /// One call of a module, as its places are opened for it.
    pub struct Opening<'a> {
        /// The external's name: what every key of the module begins with.
        pub module: &'a str,
        /// The credential entry the call is made as, else the install's: what a refusal names.
        pub credential: Option<&'a str>,
        pub request: Acquire,
        pub limiter: Arc<dyn Limiter>,
    }

    /// The ticket of one call whose requests are counted. Ended when the call answers, releasing the
    /// places the call still holds, though its places (and a request being cut) may hold the ticket a little longer.
    pub struct CallTicket(Arc<Ticket>);

    impl Drop for CallTicket {
        fn drop(&mut self) {
            self.0.end();
        }
    }

    /// Why a request was given no place, in the words the module's log (or the run) is told.
    pub enum Refused {
        PastCeiling(String),
        LimiterFailed(String),
    }

    impl Refused {
        pub fn text(&self) -> &str {
            match self {
                Refused::PastCeiling(text) | Refused::LimiterFailed(text) => text,
            }
        }
    }

    /// What a counted call's requests ask: each asks the limiter for a place under the call's ticket,
    /// waiting at most until the time it is given.
    pub struct Asking {
        ticket: Arc<Ticket>,
        /// Asked only whether it tells of a release, so a request waiting for a place asks again then.
        limiter: Arc<dyn Limiter>,
        module: String,
        credential: Option<String>,
        /// The ticket's throttle key and buckets: calls under the same ones may share an unnamed request.
        key: String,
    }

    impl Asking {
        /// The places of one call, and its ticket for the call to end when it answers.
        pub fn open(opening: Opening<'_>) -> Result<(Asking, CallTicket), String> {
            let Opening { module, credential, request, limiter } = opening;
            let key = std::iter::once(request.key.as_str()).chain(request.limits.iter().map(|bucket| bucket.key.as_str())).collect::<Vec<_>>().join("\n");
            let ticket = Arc::new(open_here(Counting { module, credential, request, limiter: limiter.clone() })?);
            let asking = Asking { ticket: ticket.clone(), limiter, module: module.to_owned(), credential: credential.map(str::to_owned), key };
            Ok((asking, CallTicket(ticket)))
        }

        pub fn key(&self) -> &str {
            &self.key
        }

        /// The module and credential entry a refusal names: these and nothing else.
        pub fn whose(&self) -> String {
            whose_limits(&self.module, self.credential.as_deref())
        }

        /// A place for one request, waited for until `by` at most.
        pub fn place(&self, by: Instant) -> impl Future<Output = Result<Place, Refused>> + Send + 'static {
            let (ticket, limiter, whose) = (self.ticket.clone(), self.limiter.clone(), self.whose());
            async move {
                loop {
                    // Listening before asking, so a release between the refusal and the wait still wakes it.
                    let mut released = limiter.released().map(|released| Box::pin(released.notified()));
                    if let Some(released) = released.as_mut() {
                        released.as_mut().enable();
                    }
                    match acquire_here(&ticket).await {
                        Acquired::Granted { permit } => {
                            // Taken now: the call may answer, ending its ticket, before the vendor's answer reaches the place.
                            let throttling = throttling_of(&ticket);
                            return Ok(Place { ticket, permit: Some(permit), throttling });
                        }
                        Acquired::Wait { retry_at_ms } => {
                            let wait = Duration::from_millis(u64::try_from(retry_at_ms.saturating_sub(now_ms())).unwrap_or(0)).max(LEAST_PAUSE_BETWEEN_ASKS);
                            // A place that opens after the time this request may wait is refused now, not after waiting for it.
                            let Some(at) = Instant::now().checked_add(wait).filter(|at| *at <= by) else {
                                let away = wait.as_secs_f64().ceil();
                                return Err(Refused::PastCeiling(format!(
                                    "listen-fire held this request at the limits {whose}, and did not send it: the next place opens in {away} s, later than one request may wait"
                                )));
                            };
                            match released {
                                Some(released) => {
                                    let _ = tokio::time::timeout_at(at.into(), released).await;
                                }
                                None => tokio::time::sleep_until(at.into()).await,
                            }
                        }
                        Acquired::Ended => return Err(Refused::PastCeiling(format!("listen-fire did not send this request: its call has answered, so the limits {whose} no longer count it"))),
                        Acquired::Failed(error) => {
                            // The limiter's error can name where the limiter is, which the module's log must not carry.
                            eprintln!("listen-fire: the limiter failed while counting a request of {whose}: {error}");
                            return Err(Refused::LimiterFailed(format!("listen-fire could not count this request against the limits {whose}, so it did not send it: the limiter failed")));
                        }
                    }
                }
            }
        }
    }

    /// A place one request holds, released when it is dropped.
    pub struct Place {
        ticket: Arc<Ticket>,
        permit: Option<String>,
        throttling: Option<Throttling>,
    }

    impl Place {
        /// The answer's head arrived with `status`: a 429, or a 503 with a `Retry-After`, holds the module's
        /// throttle key before the place is given back.
        pub fn answered_with(mut self, status: u16, retry_after: Option<&str>) {
            let Some(until_ms) = throttled_until(status, retry_after) else { return };
            // The runtime first: with none, the place stays in `self` and its drop gives it back, rather than holding it until the ticket ends.
            let Ok(runtime) = tokio::runtime::Handle::try_current() else { return };
            let Some(permit) = self.permit.take() else { return };
            let (ticket, throttling) = (self.ticket.clone(), self.throttling.take());
            // The key is held before the place is given back, so the next request finds the hold.
            runtime.spawn(async move {
                if let Some(throttling) = throttling {
                    throttling.hold_until(until_ms).await;
                }
                release_here(&ticket, &permit);
            });
        }
    }

    impl Drop for Place {
        fn drop(&mut self) {
            if let Some(permit) = self.permit.take() {
                release_here(&self.ticket, &permit);
            }
        }
    }

    /// When a vendor's answer holds the module's throttle key until: a 429, or a 503 that names a wait,
    /// for the wait its `Retry-After` names (the least wait when a 429 names none), as the kit's own
    /// `limitedFetch` reads it.
    fn throttled_until(status: u16, retry_after: Option<&str>) -> Option<i64> {
        let now = now_ms();
        let named = || named_wait_or_least_ms(NamedWait::Header(retry_after), ReadingWait { now_ms: now, say: || eprintln!("listen-fire: a vendor's Retry-After could not be read; holding the least wait") });
        let wait = match (status, retry_after) {
            (429, _) => named().unwrap_or(LEAST_WAIT_MS),
            (503, Some(_)) => named()?,
            _ => return None,
        };
        Some(now.saturating_add(wait))
    }
}

#[cfg(feature = "wasm")]
mod gate {
    use std::pin::Pin;
    use std::time::{Duration, Instant};

    use std::sync::Arc;

    use module_component::{Admitted, NotAdmitted, RequestBounds, RequestGate, RequestLimits};

    use super::Refused;
    use super::asking::{Asking, CallTicket, Opening, Place};

    /// What a component's counted call is held to, the component's defaults where the operator set nothing.
    pub fn request_bounds() -> RequestBounds {
        let (settings, default) = (super::settings(), RequestBounds::default());
        RequestBounds {
            most_wait: settings.request_wait_ms.map_or(default.most_wait, Duration::from_millis),
            asking_per_call: settings.asking_per_call.unwrap_or(default.asking_per_call),
            waiting_per_call: settings.waiting_per_call.unwrap_or(default.waiting_per_call),
        }
    }

    /// The gate a counted call's requests ask: each asks the limiter for a place under the call's ticket,
    /// waiting at most until the time it is given.
    pub struct HostGate(Asking);

    impl HostGate {
        /// The gate of one call, and its ticket for the call to end when it answers.
        pub fn open(opening: Opening<'_>) -> Result<(HostGate, CallTicket), String> {
            let (asking, ticket) = Asking::open(opening)?;
            Ok((HostGate(asking), ticket))
        }
    }

    impl RequestGate for HostGate {
        fn key(&self) -> &str {
            self.0.key()
        }

        fn admit(&self, by: Instant) -> Pin<Box<dyn Future<Output = Result<Box<dyn Admitted>, NotAdmitted>> + Send>> {
            let placing = self.0.place(by);
            Box::pin(async move {
                match placing.await {
                    Ok(place) => {
                        let place: Box<dyn Admitted> = Box::new(place);
                        Ok(place)
                    }
                    Err(Refused::PastCeiling(text)) => Err(NotAdmitted::PastCeiling(text)),
                    Err(Refused::LimiterFailed(text)) => Err(NotAdmitted::LimiterFailed(text)),
                }
            })
        }
    }

    impl Admitted for Place {
        fn answered(self: Box<Self>, status: u16, retry_after: Option<&str>) {
            (*self).answered_with(status, retry_after);
        }
    }

    /// A component call made inside a run: the gate its requests ask, when the module declares limits, and the run whose count each takes.
    pub struct ForTheRun<'a> {
        pub rate: Option<HostGate>,
        pub run: Option<&'a Arc<crate::run_requests::RunRequests>>,
        /// The call's own record of what the run's limit let out and refused.
        pub call: &'a Arc<crate::run_requests::CallRequests>,
        /// The module's name as the run's failure names it.
        pub module: &'a str,
    }

    /// What a component call's requests ask: the module's declared limits alone outside a run; inside one, those
    /// limits first, when the module declares them, and then the run's count, each request counted once it has its place.
    pub fn counted_for_the_run(for_the_run: ForTheRun<'_>) -> RequestLimits {
        let ForTheRun { rate, run, call, module } = for_the_run;
        let Some(run) = run else {
            return match rate {
                Some(rate) => RequestLimits::Counted(Arc::new(rate)),
                None => RequestLimits::NotCounted,
            };
        };
        // Calls of one run may share an unnamed request; calls of two runs never do, since neither run could be charged for certain.
        let key = match &rate {
            Some(rate) => format!("{}\nrun {}", rate.key(), run.run_id()),
            None => format!("run {}", run.run_id()),
        };
        RequestLimits::Counted(Arc::new(RunGate { key, rate, run: run.clone(), call: call.clone(), module: module.to_owned() }))
    }

    struct RunGate {
        key: String,
        rate: Option<HostGate>,
        run: Arc<crate::run_requests::RunRequests>,
        call: Arc<crate::run_requests::CallRequests>,
        module: String,
    }

    impl RequestGate for RunGate {
        fn key(&self) -> &str {
            &self.key
        }

        fn admit(&self, by: Instant) -> Pin<Box<dyn Future<Output = Result<Box<dyn Admitted>, NotAdmitted>> + Send>> {
            let placing = self.rate.as_ref().map(|rate| rate.admit(by));
            let (run, call, module) = (self.run.clone(), self.call.clone(), self.module.clone());
            Box::pin(async move {
                let place: Box<dyn Admitted> = match placing {
                    Some(placing) => placing.await?,
                    None => Box::new(NoRate),
                };
                // A request past the run's limit is not sent; the place its rate gave is given back as it drops.
                call.take_one(&run, &module).map_err(NotAdmitted::PastCeiling)?;
                Ok(place)
            })
        }
    }

    /// The place of a request no declared limit holds.
    struct NoRate;

    impl Admitted for NoRate {
        fn answered(self: Box<Self>, _: u16, _: Option<&str>) {}
    }

    /// What a component's `manifest` call at start is lent: every request refused. The call is made before
    /// the host has read whether the module counts its requests (`hostLimits`), so no request of it goes out
    /// uncounted; an answer listed from the module's own data needs none.
    pub struct NoRequests;

    impl RequestGate for NoRequests {
        fn key(&self) -> &str {
            "a manifest call sends no request"
        }

        fn admit(&self, _: Instant) -> Pin<Box<dyn Future<Output = Result<Box<dyn Admitted>, NotAdmitted>> + Send>> {
            Box::pin(async { Err(NotAdmitted::PastCeiling("listen-fire sends no web request for a module's manifest call".to_owned())) })
        }
    }
}

#[cfg(test)]
mod settings_tests {
    use super::{DECLARED_LIMITS_ENV, REQUEST_WAIT_ENV, REQUESTS_ASKING_ENV, REQUESTS_WAITING_ENV, Settings, settings_of};

    fn read_from(set: &'static [(&'static str, &'static str)]) -> impl Fn(&str) -> Option<String> {
        move |var| set.iter().find(|(name, _)| *name == var).map(|(_, value)| (*value).to_owned())
    }

    #[test]
    fn an_operators_numbers_are_taken_and_none_set_leaves_the_defaults() {
        assert_eq!(settings_of(&read_from(&[])).unwrap(), Settings::default());
        let set = settings_of(&read_from(&[(REQUEST_WAIT_ENV, "1500"), (REQUESTS_ASKING_ENV, "2"), (REQUESTS_WAITING_ENV, "40"), (DECLARED_LIMITS_ENV, "3")])).unwrap();
        assert_eq!(set, Settings { request_wait_ms: Some(1_500), asking_per_call: Some(2), waiting_per_call: Some(40), most_declared_limits: 3 });
        // The cap an operator sets is the one a manifest is held to.
        let three = crate::json::Js::parse(br#"{"limits":[{"scope":"module","concurrent":1},{"scope":"module","concurrent":2},{"scope":"module","concurrent":3}]}"#).unwrap();
        assert_eq!(crate::limiter::limits_within(&three, set.most_declared_limits).unwrap().len(), 3);
        let two = settings_of(&read_from(&[(DECLARED_LIMITS_ENV, "2")])).unwrap();
        assert_eq!(crate::limiter::limits_within(&three, two.most_declared_limits).unwrap_err(), "limits: 3 limits are declared, and a module may declare at most 2 (LF_MODULE_DECLARED_LIMITS)");
    }

    #[test]
    fn a_number_that_cannot_be_read_refuses_the_start_by_its_name() {
        for var in [REQUEST_WAIT_ENV, REQUESTS_ASKING_ENV, REQUESTS_WAITING_ENV, DECLARED_LIMITS_ENV] {
            for bad in ["0", "-3", "ten", "1.5"] {
                let read = move |asked: &str| (asked == var).then(|| bad.to_owned());
                let refused = settings_of(&read).unwrap_err();
                assert!(refused.starts_with(&format!("{var}=\"{bad}\" is not a positive whole number.")), "{var}={bad}: {refused}");
            }
        }
        for var in [REQUESTS_ASKING_ENV, REQUESTS_WAITING_ENV] {
            let read = move |asked: &str| (asked == var).then(|| u64::MAX.to_string());
            assert!(settings_of(&read).unwrap_err().starts_with(&format!("{var}=\"{}\" is above", u64::MAX)));
        }
    }
}

#[cfg(all(test, feature = "wasm"))]
pub(crate) mod tests {
    use std::cell::Cell;
    use std::net::SocketAddr;
    use std::rc::Rc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use module_component::{Calling, ComponentModule, Declaration, Declared, FilesLending, Lending, Loading, NotAdmitted, Reaches, RequestGate, RequestLimits};

    use super::{HostGate, Opening};
    use crate::limiter::{Acquire, Awaited, Caller, DeclaredLimit, Grant, Limiter, LimiterError, MemoryLimiter, Rate, Scope};

    pub(crate) const MODULE: &str = "@acme/crm";
    pub(crate) const CREDENTIAL: &str = "alice_crm";

    pub(crate) fn caller() -> Caller<'static> {
        Caller { module: MODULE, install: Some("crm"), credential: Some(CREDENTIAL), team: "local" }
    }

    fn gate_over(limits: &[DeclaredLimit], limiter: Arc<dyn Limiter>) -> (HostGate, super::CallTicket) {
        HostGate::open(Opening { module: MODULE, credential: Some(CREDENTIAL), request: caller().request(limits), limiter }).unwrap()
    }

    pub(crate) fn on_one_thread<F: Future>(future: F) -> F::Output {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        tokio::task::LocalSet::new().block_on(&runtime, future)
    }

    /// The hello fixture (crates/module-component/tests/fixture/hello) as a component that reaches 127.0.0.1.
    pub(crate) fn hello_component() -> Rc<ComponentModule> {
        static BUILT: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
        let wasm = BUILT.get_or_init(|| {
            let script = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../module-component/tests/fixture/hello/build.mjs");
            let output = std::process::Command::new("node").arg(&script).output().expect("running node (needs Node and `pnpm install`)");
            assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
            std::path::PathBuf::from(String::from_utf8(output.stdout).unwrap().trim())
        });
        // Its servers bind a port each, after it is loaded: every port of 127.0.0.1 is lent.
        let reaches = Reaches { declared: Vec::new(), origins: (1..=u16::MAX).filter_map(|port| module_component::Origin::of(&format!("http://127.0.0.1:{port}"))).collect(), address_field: None, any_host: false };
        Rc::new(ComponentModule::load(wasm, Loading::new(reaches, Declared { state: Declaration::Declared, files: Declaration::Declared })).unwrap())
    }

    /// A server on 127.0.0.1 answering `hi` after `delay`; the most requests it held at once.
    async fn serve(delay: Duration) -> (SocketAddr, Rc<Cell<usize>>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let (now, most) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
        let seen = most.clone();
        tokio::task::spawn_local(async move {
            loop {
                let (mut socket, _) = listener.accept().await.unwrap();
                let (now, most) = (now.clone(), most.clone());
                tokio::task::spawn_local(async move {
                    now.set(now.get() + 1);
                    most.set(most.get().max(now.get()));
                    let _ = socket.read(&mut [0u8; 4096]).await;
                    tokio::time::sleep(delay).await;
                    let _ = socket.write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\nconnection: close\r\n\r\nhi").await;
                    now.set(now.get() - 1);
                });
            }
        });
        (address, seen)
    }

    /// What [`serve_until_closed`] holds: the requests held now, the most held at once, and a signal on
    /// each change of the count.
    struct Held {
        now: Cell<usize>,
        most: Cell<usize>,
        changed: tokio::sync::Notify,
    }

    impl Held {
        fn by(&self, change: impl Fn(usize) -> usize) {
            self.now.set(change(self.now.get()));
            self.most.set(self.most.get().max(self.now.get()));
            self.changed.notify_waiters();
        }

        /// Whether the count was back to 0 within `within`.
        async fn none_within(&self, within: Duration) -> bool {
            tokio::time::timeout(within, async {
                loop {
                    let changed = self.changed.notified();
                    if self.now.get() == 0 {
                        return;
                    }
                    changed.await;
                }
            })
            .await
            .is_ok()
        }
    }

    /// A server on 127.0.0.1 answering `hi` after `delay`, or sooner dropping a request whose sender closed
    /// its connection. It counts only requests to one of `paths`, so a connection another test opens to its
    /// port is not counted.
    async fn serve_until_closed(delay: Duration, paths: &'static [&'static str]) -> (SocketAddr, Rc<Held>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let held = Rc::new(Held { now: Cell::new(0), most: Cell::new(0), changed: tokio::sync::Notify::new() });
        let seen = held.clone();
        tokio::task::spawn_local(async move {
            loop {
                let (mut socket, _) = listener.accept().await.unwrap();
                let held = held.clone();
                tokio::task::spawn_local(async move {
                    let mut head = [0u8; 4096];
                    let read = socket.read(&mut head).await.unwrap_or(0);
                    let path = std::str::from_utf8(&head[..read]).ok().and_then(|text| text.split_whitespace().nth(1)).unwrap_or("");
                    if !paths.contains(&path) {
                        return;
                    }
                    held.by(|now| now + 1);
                    let mut rest = [0u8; 64];
                    tokio::select! {
                        () = tokio::time::sleep(delay) => {
                            let _ = socket.write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\nconnection: close\r\n\r\nhi").await;
                        }
                        _ = socket.read(&mut rest) => {}
                    }
                    held.by(|now| now - 1);
                });
            }
        });
        (address, seen)
    }

    async fn call(module: &ComponentModule, envelope: &str, limits: RequestLimits) -> String {
        let calling = Calling { tenant: "local", envelope: envelope.as_bytes(), header: None, lending: Lending::refusing("none"), files: FilesLending::not_lent("records.list"), limits, lent: None };
        String::from_utf8(module.call_with(calling).await.unwrap()).unwrap()
    }

    /// A limiter answering as told: granting after `delay`, or failing with `failure`; what it was asked.
    #[derive(Default)]
    pub(crate) struct Scripted {
        pub delay: Duration,
        pub failure: Option<&'static str>,
        pub acquired: AtomicUsize,
        pub released: Mutex<Vec<String>>,
        pub throttled: Mutex<Vec<(String, i64)>>,
    }

    impl Limiter for Scripted {
        fn acquire(&self, _: &Acquire) -> Result<Grant, LimiterError> {
            unreachable!("asked through acquire_awaited")
        }
        fn release(&self, permit: &str) -> Result<(), LimiterError> {
            self.released.lock().unwrap().push(permit.to_owned());
            Ok(())
        }
        fn throttle(&self, key: &str, until_ms: i64) -> Result<(), LimiterError> {
            self.throttled.lock().unwrap().push((key.to_owned(), until_ms));
            Ok(())
        }
        fn acquire_awaited<'a>(&'a self, _: &'a Acquire) -> Awaited<'a, Grant> {
            Box::pin(async move {
                tokio::time::sleep(self.delay).await;
                let n = self.acquired.fetch_add(1, Ordering::SeqCst);
                match self.failure {
                    Some(failure) => Err(LimiterError::Failed(failure.to_owned())),
                    None => Ok(Grant::Granted { permit: format!("p-{n}") }),
                }
            })
        }
    }

    fn concurrent(most: u64) -> [DeclaredLimit; 1] {
        [DeclaredLimit { scope: Scope::Credential, rate: None, concurrent: Some(most) }]
    }

    #[test]
    fn the_hosts_own_reads_wait_as_long_as_a_components_requests_by_default() {
        assert_eq!(super::MOST_REQUEST_WAIT, module_component::MOST_REQUEST_WAIT);
    }

    #[test]
    fn each_request_is_counted_and_the_fifth_at_once_waits_under_concurrent_4() {
        on_one_thread(async {
            let (address, most) = serve(Duration::from_millis(400)).await;
            let limiter: Arc<dyn Limiter> = Arc::new(MemoryLimiter::with_random(|| 0.0));
            let (gate, _ticket) = gate_over(&concurrent(4), limiter.clone());
            let module = hello_component();
            let began = Instant::now();
            let answer = call(&module, &format!(r#"{{"url":"http://{address}/hello","fan":5}}"#), RequestLimits::Counted(Arc::new(gate))).await;
            assert_eq!(answer, ["hi"; 5].join(","));
            assert_eq!(most.get(), 4, "the server held more or fewer than four at once");
            assert!(began.elapsed() >= Duration::from_millis(800), "the fifth did not wait for a place: {:?}", began.elapsed());
            // Every place was given back: four more are granted at once.
            for _ in 0..4 {
                assert!(matches!(limiter.acquire(&caller().request(&concurrent(4))).unwrap(), Grant::Granted { .. }));
            }
        });
    }

    /// An unnamed request asks under the newest call in flight; when that call answers first, the request is
    /// cut with it, so the place its call's ticket gave back is not still in use at the vendor.
    /// The third request is placed only once the vendor has seen the cut request close, so a loaded machine
    /// does not reorder the two.
    #[test]
    fn an_unnamed_request_ends_with_the_call_it_was_placed_under() {
        on_one_thread(async {
            let (address, held) = serve_until_closed(Duration::from_millis(5_000), &["/slow", "/third"]).await;
            let limiter: Arc<dyn Limiter> = Arc::new(MemoryLimiter::with_random(|| 0.0));
            let module = hello_component();
            let (older_gate, _older_ticket) = gate_over(&concurrent(1), limiter.clone());
            let older = tokio::task::spawn_local({
                let module = module.clone();
                let envelope = format!(r#"{{"url":"http://{address}/slow","untagged":true,"after":800}}"#);
                async move { call(&module, &envelope, RequestLimits::Counted(Arc::new(older_gate))).await }
            });
            // The newer call begins once the older one has, is in flight when the older one's unnamed request
            // asks at 800 ms, and answers at 1,300 ms with a request its host may not reach, which asks for no place.
            tokio::time::sleep(Duration::from_millis(100)).await;
            let (newer_gate, newer_ticket) = gate_over(&concurrent(1), limiter.clone());
            let newer = call(&module, r#"{"url":"http://not-reached.example/x","after":1200}"#, RequestLimits::Counted(Arc::new(newer_gate))).await;
            assert!(newer.contains("error"), "{newer}");
            // As listen-fire does when a call answers: its ticket ends, giving back the places on it.
            drop(newer_ticket);
            // Uncut, the request would still be held until 5 s, so the vendor would not be back to none by 2 s.
            assert!(held.none_within(Duration::from_secs(2)).await, "the unnamed request was not cut with the call it was placed under");
            let (third_gate, _third_ticket) = gate_over(&concurrent(1), limiter.clone());
            let third = call(&module, &format!(r#"{{"url":"http://{address}/third"}}"#), RequestLimits::Counted(Arc::new(third_gate))).await;
            assert_eq!(third, "hi");
            let older = older.await.unwrap();
            assert!(older.contains("error"), "the unnamed request was not cut with the call it was placed under: {older}");
            assert_eq!(held.most.get(), 1, "the vendor held two requests at once under concurrent: 1");
        });
    }

    /// A limiter whose every answer is "ask again now"; how often it was asked.
    #[derive(Default)]
    struct AlwaysNow {
        acquired: AtomicUsize,
    }

    impl Limiter for AlwaysNow {
        fn acquire(&self, _: &Acquire) -> Result<Grant, LimiterError> {
            self.acquired.fetch_add(1, Ordering::SeqCst);
            Ok(Grant::Refused { retry_at_ms: 0 })
        }
        fn release(&self, _: &str) -> Result<(), LimiterError> {
            Ok(())
        }
        fn throttle(&self, _: &str, _: i64) -> Result<(), LimiterError> {
            Ok(())
        }
    }

    #[test]
    fn a_limiter_answering_a_time_already_past_is_not_asked_in_a_tight_loop() {
        on_one_thread(async {
            let limiter = Arc::new(AlwaysNow::default());
            let (gate, _ticket) = gate_over(&concurrent(1), limiter.clone());
            let asking = gate.admit(Instant::now() + Duration::from_secs(60));
            assert!(tokio::time::timeout(Duration::from_millis(500), asking).await.is_err(), "a limiter that never grants gave a place");
            let asked = limiter.acquired.load(Ordering::SeqCst);
            assert!(asked >= 2, "it was not asked again: {asked}");
            let most = 500 / super::asking::LEAST_PAUSE_BETWEEN_ASKS.as_millis() + 10;
            let asked = u128::try_from(asked).unwrap();
            assert!(asked <= most, "asked {asked} times in 500 ms, more than {most}");
        });
    }

    /// A 429 held the module's throttle key from a task of the runtime; with no runtime to hold it from, the place is still given back at once.
    #[test]
    fn a_place_answered_with_a_429_where_no_runtime_runs_is_released_not_held_until_its_ticket_ends() {
        let limiter: Arc<dyn Limiter> = Arc::new(MemoryLimiter::with_random(|| 0.0));
        let (gate, ticket) = gate_over(&concurrent(1), limiter.clone());
        let place = on_one_thread(async { gate.admit(Instant::now() + Duration::from_secs(60)).await.ok().expect("a place") });
        place.answered(429, None);
        assert!(matches!(limiter.acquire(&caller().request(&concurrent(1))).unwrap(), Grant::Granted { .. }), "the place was still held");
        drop(ticket);
    }

    #[test]
    fn a_place_granted_after_the_request_was_dropped_is_released_at_once() {
        on_one_thread(async {
            let limiter = Arc::new(Scripted { delay: Duration::from_millis(300), ..Scripted::default() });
            let (gate, _ticket) = gate_over(&concurrent(1), limiter.clone());
            let asking = gate.admit(Instant::now() + Duration::from_secs(60));
            assert!(tokio::time::timeout(Duration::from_millis(50), asking).await.is_err(), "the request went away before the limiter answered");
            tokio::time::sleep(Duration::from_millis(600)).await;
            assert_eq!(limiter.acquired.load(Ordering::SeqCst), 1);
            assert_eq!(*limiter.released.lock().unwrap(), ["p-0"], "the late place was not released while the call is still open");
        });
    }

    #[test]
    fn a_429_is_recorded_though_the_call_has_already_answered() {
        on_one_thread(async {
            let limiter = Arc::new(Scripted::default());
            let (gate, ticket) = gate_over(&concurrent(4), limiter.clone());
            let place = gate.admit(Instant::now() + Duration::from_secs(60)).await.ok().expect("a place");
            // The module's call answers (as a module that throws on a 429 does) before the vendor's answer is read.
            drop(ticket);
            drop(gate);
            place.answered(429, Some("30"));
            tokio::time::sleep(Duration::from_millis(100)).await;
            let throttled = limiter.throttled.lock().unwrap().clone();
            assert_eq!(throttled.len(), 1, "the 429 was not recorded: {throttled:?}");
            assert!(throttled[0].1 >= crate::limiter::now_ms() + 20_000, "held for too short a wait: {throttled:?}");
        });
    }

    #[test]
    fn a_limit_of_one_a_day_spent_fails_at_once_not_after_120_s() {
        on_one_thread(async {
            let limiter: Arc<dyn Limiter> = Arc::new(MemoryLimiter::with_random(|| 0.0));
            let one_a_day = [DeclaredLimit { scope: Scope::Credential, rate: Some(Rate { calls: 1, per_ms: 86_400_000, burst: None }), concurrent: None }];
            let (gate, _ticket) = gate_over(&one_a_day, limiter);
            let by = Instant::now() + Duration::from_secs(120);
            drop(gate.admit(by).await.ok().expect("the day's one request"));
            let began = Instant::now();
            let Err(NotAdmitted::PastCeiling(text)) = gate.admit(by).await else { panic!("the second request of the day was granted, or failed otherwise") };
            assert!(began.elapsed() < Duration::from_secs(2), "it waited before failing: {:?}", began.elapsed());
            assert!(text.starts_with("listen-fire held this request at the limits \"@acme/crm\" declares, for credential \"alice_crm\", and did not send it: the next place opens in "), "{text}");
            assert!(text.ends_with(" s, later than one request may wait"), "{text}");
        });
    }

    #[test]
    fn the_limiter_failing_fails_the_request() {
        on_one_thread(async {
            let limiter = Arc::new(Scripted { failure: Some("postgres://lf:hunter2@db.internal:5432/limits refused the connection"), ..Scripted::default() });
            let (gate, _ticket) = gate_over(&concurrent(4), limiter);
            let Err(NotAdmitted::LimiterFailed(_)) = gate.admit(Instant::now() + Duration::from_secs(60)).await else { panic!("a request was let through a failing limiter") };
        });
    }

    /// What a refusal tells the module's log names this module and this credential entry, and never another's
    /// name, a secret, or where the limiter is.
    #[test]
    fn a_refusal_names_only_this_module_and_this_credential_entry() {
        on_one_thread(async {
            let failing = Arc::new(Scripted { failure: Some("postgres://lf:hunter2@db.internal:5432/limits refused the connection"), ..Scripted::default() });
            let (gate, _ticket) = gate_over(&concurrent(4), failing);
            let Err(NotAdmitted::LimiterFailed(failed)) = gate.admit(Instant::now() + Duration::from_secs(60)).await else { panic!("not refused") };
            assert_eq!(failed, "listen-fire could not count this request against the limits \"@acme/crm\" declares, for credential \"alice_crm\", so it did not send it: the limiter failed");
            let limiter: Arc<dyn Limiter> = Arc::new(MemoryLimiter::with_random(|| 0.0));
            let one_a_day = [DeclaredLimit { scope: Scope::Credential, rate: Some(Rate { calls: 1, per_ms: 86_400_000, burst: None }), concurrent: None }];
            // Another module's call under another credential spends nothing of this one's and is not named.
            let other = Caller { module: "@acme/other", install: Some("other"), credential: Some("bob_other"), team: "local" };
            assert!(matches!(limiter.acquire(&other.request(&one_a_day)).unwrap(), Grant::Granted { .. }));
            let (gate, _ticket) = gate_over(&one_a_day, limiter);
            let by = Instant::now() + Duration::from_secs(120);
            drop(gate.admit(by).await.ok().expect("this credential's one request"));
            let Err(NotAdmitted::PastCeiling(past)) = gate.admit(by).await else { panic!("not refused") };
            for text in [&failed, &past] {
                for absent in ["hunter2", "postgres", "db.internal", "@acme/other", "bob_other", "crm|"] {
                    assert!(!text.contains(absent), "{text} holds {absent}");
                }
                assert!(text.contains("\"@acme/crm\"") && text.contains("\"alice_crm\""), "{text}");
            }
        });
    }
}
