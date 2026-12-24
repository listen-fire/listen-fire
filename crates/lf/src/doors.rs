//! listen-fire's inbound doors, on the inbound core (crate::inbound): the core owns
//! verification, the delivery pipeline and the push doors' answers; this file
//! is what listen-fire keeps behind them.
//!
//!   POST /api/public/webhook-sync/<provider>/<install>   a provider's delivery
//!        (`…/<install>/<key>`: one of the install's scoped webhooks, crate::subscriptions)
//!        (`/hooks/<external>/<install>` is the same door under listen-fire's older name)
//!   POST /api/public/adapter/<external>/emit             retired in 0.13: refused 410 once authenticated
//!   POST /api/public/adapter/<external>/wake  { arrivals } what landed; or { keys }, resume what is parked
//!
//! An install is a credential in the secrets file; its name is the
//! "subscription" in the URL. A delivery to a connection's credential runs
//! only the listens whose construction names that credential (or none); one
//! to the module's own install, which serves every connection, reaches every
//! listen. A delivery's signature is checked by the scheme
//! the external's manifest declares (`inbound`), or, for an external that
//! declares none, by its `lf-external.yaml` `webhook:` block (the protocol's
//! own scheme). A signed delivery with no usable secret is refused, as
//! everywhere. Each delivery, and each wake, is kept as a receipt
//! holding the events it produced; one under a provider's delivery id kept
//! before at its subscription is a duplicate, acked and kept out. Events are
//! queued as `fire_event` work rows naming their delivery and the arrival
//! log's mark when it was kept (where a run started by it reads arrivals
//! from), arrivals are logged (crate::arrivals), and wakes are queued as
//! `wake_await` rows in listen-fire's state, drained by `listen-fire serve`.

use std::cell::RefCell;
use std::collections::HashMap;

use rusqlite::{OptionalExtension, params};

use crate::credential_calls::{CallOrigin, Sending, Target, send};
use crate::externals::{RunningExternal, Unanswered};
use crate::inbound::{
    Answer, Declaration, Delivery, Extraction, InboundStore, Intercept, Kept, PushAuth, PushCaller, PushStore, RawRequest, Scheme, Source, Subscription, answer_delivery,
    same_secret,
};
use crate::arrivals::{ArrivalIn, arrivals_of, log_and_wake, logged};
use crate::json::Js;
use crate::obj;
use crate::listen_replay::{Judgement, Unjudgement, WaitingLines};
use crate::plugin_answers::{AnswersHost, Refused};
use crate::routing::{Asking, Listen};
use crate::runs::{Delivered, Fired, Session};
use movement_engine::listen_judge::{PluginAnswer, PluginAnswers, PluginQuestion};
use crate::secrets::{Binding, Credential, Credentials, install_of, signer_of};
use crate::subscriptions::{has_scoped, scoped_secret};
use crate::backend::RunHostStore;
use crate::store::{DeliverySource, NewDelivery, NewWork, Store, StoreError, iso};
use crate::waits::{DeliveryArrivals, DeliveryWait, KeptDelivery, PreNoted, delivery_rows};

/// The field of an install's credential that holds the webhook secret when
/// the external declares `inbound` and `lf-external.yaml` names none.
pub const DEFAULT_WEBHOOK_SECRET_FIELD: &str = "webhook_secret";

/// How an external's deliveries are verified (`InboundSetup`).
#[derive(Clone)]
pub struct InboundSetup {
    pub declaration: Declaration,
    pub secret_field: String,
}

impl InboundSetup {
    /// The provider segment its door answers to. Doors compare it upper-cased,
    /// so any casing in a URL reaches it.
    fn provider_key(&self) -> String {
        self.declaration.provider_key.to_uppercase()
    }
}

/// An external, as the doors see it: how its deliveries are verified, and
/// which credential field its pushes present.
#[derive(Clone)]
pub struct Served {
    pub external: String,
    pub inbound: Option<InboundSetup>,
    /// The field of an install's credential a push presents as its bearer.
    pub push_field: Option<String>,
    /// How long its provider may re-send an arrival
    /// (crate::externals::resend_window_ms): its arrivals' identities are
    /// kept that long.
    pub resend_window_ms: i64,
}

/// How the external's deliveries are verified, when it takes any.
pub fn inbound_of(running: &RunningExternal) -> Option<InboundSetup> {
    served_of(running).inbound
}

/// `inboundSetupOf`: the manifest's `inbound`, else the `webhook:` block as
/// the protocol's own scheme.
fn served_of(running: &RunningExternal) -> Served {
    served_in(running, crate::externals::DEFAULT_RESEND_WINDOW_MS)
}

/// `served_of`, its re-send window `resend_window_ms`.
fn served_in(running: &RunningExternal, resend_window_ms: i64) -> Served {
    let manifest = &running.external.manifest;
    let yaml = manifest.webhook.as_ref();
    let yaml_delivery_id = yaml.and_then(|w| w.delivery_id_header.as_deref()).map(str::to_lowercase);
    let inbound = match &running.inbound {
        Some(declaration) => {
            let mut declaration = declaration.clone();
            // The manifest's own `deliveryId` first; a module that checks its
            // own inbound names the id in its check instead.
            if declaration.delivery_id_header.is_none() && declaration.scheme != Scheme::Module {
                declaration.delivery_id_header = yaml_delivery_id;
            }
            Some(InboundSetup { declaration, secret_field: yaml.map(|w| w.secret_field.clone()).unwrap_or_else(|| DEFAULT_WEBHOOK_SECRET_FIELD.into()) })
        }
        None => yaml.map(|w| InboundSetup {
            declaration: Declaration {
                provider_key: manifest.name.clone(),
                scheme: Scheme::Remote,
                signature_headers: vec![w.header.to_lowercase()],
                intercepts: Vec::new(),
                secret_from_provider: false,
                delivery_id_header: yaml_delivery_id,
                capture_headers: Vec::new(),
                redact_fields: Vec::new(),
            },
            secret_field: w.secret_field.clone(),
        }),
    };
    Served { external: manifest.name.clone(), inbound, push_field: manifest.auth.as_ref().map(|a| a.field.clone()), resend_window_ms }
}

/// What reads a delivery for the doors: the external, over the protocol, in
/// listen-fire; the inbound contract suite's adapter in its bridge.
pub trait Reader {
    /// Whether the external reads deliveries (`preprocessInbound`).
    fn reads_deliveries(&self, external: &str) -> bool;
    /// The external's reading of a delivery (`preprocessInbound`); a failure
    /// says whether the external was reached.
    async fn preprocess(&self, external: &str, install: &Credential, raw: &Js, checkpoint: Option<&Js>) -> Result<Extraction, Unanswered>;
    /// The external's own check of a raw request (`checkInbound`): `request`
    /// is the wire's `WireInboundRequest`; `replayed` says the host is
    /// re-running a request it kept (the call's `replayed`, adapter protocol 2.6).
    async fn check_inbound(&self, external: &str, install: &Credential, request: &Js, replayed: bool, secret: Option<&str>, checkpoint: Option<&Js>) -> Result<Js, Unanswered>;
    /// The external's `awaitKeys` of `heads` on `edge`: one `{ key }` or
    /// `{ gone: true }` per head, called as `install` (none for a module
    /// that takes no credential). None when it offers no `awaitKeys`: a run
    /// waiting on it fails as it starts, saying so.
    async fn await_keys(&self, external: &str, install: Option<&Credential>, edge: &str, heads: Js) -> Result<Option<Js>, String>;
    /// The answers its host functions give `questions` (crate::plugin_answers).
    /// A reader that serves none can reach none.
    async fn answer_host(&self, questions: &[PluginQuestion]) -> Result<PluginAnswers, Refused> {
        let mut answers = PluginAnswers::default();
        for question in questions {
            answers.insert(question, PluginAnswer::Unreachable("this host serves no host function".into()));
        }
        Ok(answers)
    }
}

/// A reader as the host a judgement asks.
pub(crate) struct ReaderHost<'r, R>(pub &'r R);

impl<R: Reader> AnswersHost for ReaderHost<'_, R> {
    async fn answer(&self, questions: &[PluginQuestion]) -> Result<PluginAnswers, Refused> {
        self.0.answer_host(questions).await
    }
}

/// Where a verified event goes.
pub enum EventSink<'a> {
    /// A `fire_event` work row, for the drain.
    Queue,
    /// The same, each row listed for the answer (`/hooks/…` under `listen-fire serve --doors-only`).
    Listed(&'a RefCell<Vec<Js>>),
    /// Run now, inside the request, once its receipt is kept: its runs, or
    /// the line a duplicate ran nothing with (`/hooks/…`, `listen-fire run --webhook`).
    Inline { session: &'a Session, fired: &'a RefCell<Fired> },
}

/// What landed for a delivery's traversal listens, run inside the request
/// (`run_inline`): the `fire_event` row `row_key` that holds it was kept with
/// the delivery, and is completed once it ran.
struct LandedHere<'r> {
    external: &'r str,
    came_for: Delivered<'r>,
    arrivals: &'r [ArrivalIn],
    row_key: &'r str,
}

/// listen-fire's side of the core's two store interfaces (`createLfInboundStores`).
pub struct LfDoors<'a, R: Reader> {
    pub store: &'a dyn RunHostStore,
    pub served: Vec<Served>,
    /// The installs, as read when the doors were opened for one request.
    pub installs: std::borrow::Cow<'a, [Credential]>,
    pub reader: R,
    pub sink: EventSink<'a>,
    /// Poke the drain: work rows were queued.
    pub notify: &'a dyn Fn(),
    /// The listens a delivery's events would reach, as the doors were opened.
    pub listens: Vec<Listen>,
    /// What is judged is a kept arrival put through its listen again (a
    /// replay, or a retry of one waiting for its host): judged as it
    /// stands, never behind another waiting arrival.
    pub replaying: bool,
}

impl<'a> LfDoors<'a, SessionReader<'a>> {
    /// The doors over a session: its externals, its installs, its state.
    pub fn of_session(session: &'a Session, sink: EventSink<'a>, notify: &'a dyn Fn()) -> LfDoors<'a, SessionReader<'a>> {
        LfDoors {
            store: &*session.store,
            served: session
                .file_set()
                .running
                .iter()
                .map(|r| served_in(r, crate::externals::resend_window_ms(&session.project, &r.external.manifest.name, &r.manifest_answer)))
                .collect(),
            installs: std::borrow::Cow::Owned(session.secrets().credentials().clone()),
            reader: SessionReader { session },
            sink,
            notify,
            listens: session.file_set().listens.clone(),
            replaying: false,
        }
    }
}

impl<R: Reader> LfDoors<'_, R> {
    pub(crate) fn install(&self, name: &str) -> Option<&Credential> {
        self.installs.iter().find(|c| c.name == name)
    }

    /// The connection a delivery to `source`'s door came for: the credential
    /// its URL names. None when that is the module's install, whose door
    /// serves every connection.
    pub(crate) fn delivering_credential<'s>(&self, source: &'s Source) -> Option<&'s str> {
        self.install(&source.install).filter(|c| c.binding != Binding::Install).map(|_| source.install.as_str())
    }

    /// How long `external`'s provider may re-send an arrival.
    pub(crate) fn resend_window_ms(&self, external: &str) -> i64 {
        self.served.iter().find(|s| s.external == external).map_or(crate::externals::DEFAULT_RESEND_WINDOW_MS, |s| s.resend_window_ms)
    }

    /// The runs `landed` fires on the connection it came for, each minted
    /// now as `{ pipeline, receipt, runId }`, and the waits each opens as the
    /// delivery is kept on the records it is handed: its trigger, on each
    /// edge its fired function waits on off its parameter, and each record
    /// the trigger's arrival carries (its `parents`), on each edge the
    /// function waits on off that record's type. The run reached them at
    /// delivery, so what lands on them from the delivery on counts. Each is
    /// keyed by the module's `awaitKeys`, asked once per edge and connection
    /// for every record on it. A wait on the trigger's own edge and record
    /// has the trigger noted on it, so the run is never answered by the
    /// arrival that started it; any other arrival of the delivery may answer
    /// it. A run judged here that the drain does not start has its waits
    /// dropped there. Each listen that cannot judge an arrival is answered
    /// too (`Minted::unjudged`), for a caller whose row will not judge it again.
    pub(crate) async fn mint_runs(&self, adapter_type: &str, install: Option<&str>, credential: Option<&str>, landed: &[ArrivalIn]) -> Result<Minted, String> {
        // Each wait owed: its run, its edge, the connection that asks, its
        // trigger (by index) and the record it is on (a head, by index).
        let mut owed: Vec<(String, &str, Option<&Credential>, usize, usize)> = Vec::new();
        // Each record a wait is owed on, by the trigger and the place it was handed at.
        let mut heads: Vec<(HandedAt, Js)> = Vec::new();
        let mut head_of = |at: HandedAt, head: Js| match heads.iter().position(|(known, _)| *known == at) {
            Some(index) => index,
            None => {
                heads.push((at, head));
                heads.len() - 1
            }
        };
        let mut minted = Vec::new();
        let mut unjudged = Vec::new();
        let asking = Asking { now_ms: crate::limiter::now_ms() as f64, host: &ReaderHost(&self.reader) };
        let mut lines = WaitingLines::new(self.store, !self.replaying);
        for (index, arrival) in landed.iter().enumerate() {
            let identity = arrival.identity.as_deref().unwrap_or_default();
            for (at, listen) in self.listens.iter().enumerate().filter(|(_, l)| l.is_on(adapter_type, &arrival.edge) && l.hears(credential)) {
                match lines.judge(listen, arrival, credential, asking).await? {
                    Some(Judgement::Fires) => {}
                    Some(Judgement::Unjudged(why)) => {
                        unjudged.push(Unjudged { listen: at, arrival: index, why });
                        continue;
                    }
                    Some(Judgement::Skips { .. }) | None => continue,
                }
                // What is owed off each carried record is read before a run
                // is minted: a record whose type its stamp cannot name leaves
                // the arrival undecided, never fired owing nothing.
                let carried = match arrival.parents.iter().map(|parent| listen.awaited_off(parent)).collect::<Result<Vec<_>, _>>() {
                    Ok(carried) => carried,
                    Err(reason) => {
                        unjudged.push(Unjudged { listen: at, arrival: index, why: Unjudgement { reason, waiting: false } });
                        continue;
                    }
                };
                let run_id = uuid::Uuid::new_v4().to_string();
                let receipt = crate::arrivals::arrival_receipt_key(&arrival.edge, arrival.key.as_deref(), identity, arrival.version.as_deref());
                minted.push(Js::Obj(obj! { "pipeline" => Js::str(listen.pipeline()), "receipt" => Js::str(receipt), "runId" => Js::str(&run_id) }));
                let awaits = &listen.trigger_awaits;
                let trigger = arrival.landing.as_ref().and_then(head_of_landing);
                if trigger.is_none() && arrival.parents.iter().all(|parent| head_of_landing(parent).is_none()) {
                    continue;
                }
                let caller = listen.credential.as_deref().or(install).map(|name| self.install(name).ok_or_else(|| format!("no install {name}"))).transpose()?;
                if let Some(head) = trigger {
                    let at = head_of(HandedAt::Trigger(index), head);
                    owed.extend(awaits.own.iter().map(|edge| (run_id.clone(), edge.as_str(), caller, index, at)));
                }
                for (place, (parent, edges)) in arrival.parents.iter().zip(carried).enumerate() {
                    if edges.is_empty() {
                        continue;
                    }
                    let Some(head) = head_of_landing(parent) else { continue };
                    let at = head_of(HandedAt::Carried(index, place), head);
                    owed.extend(edges.iter().map(|edge| (run_id.clone(), edge.as_str(), caller, index, at)));
                }
            }
        }
        // One `awaitKeys` per edge and connection, its heads each record once.
        let mut keys: HashMap<(Option<&str>, &str, usize), Option<String>> = HashMap::new();
        let mut asked: Vec<(Option<&Credential>, &str, Vec<usize>)> = Vec::new();
        for (_, edge, caller, _, at) in &owed {
            let name = caller.map(|c| c.name.as_str());
            match asked.iter_mut().find(|(c, e, _)| c.map(|c| c.name.as_str()) == name && e == edge) {
                Some((_, _, on)) if on.contains(at) => {}
                Some((_, _, on)) => on.push(*at),
                None => asked.push((*caller, edge, vec![*at])),
            }
        }
        for (caller, edge, on) in &asked {
            let ask = Js::Arr(on.iter().map(|at| heads[*at].1.clone()).collect());
            let Some(answer) = self.reader.await_keys(adapter_type, *caller, edge, ask).await? else { continue };
            let answered = answer.as_array().filter(|keys| keys.len() == on.len()).ok_or_else(|| format!("{}: awaitKeys answered {}, not one key per head", adapter_type, answer.to_json()))?;
            for (at, one) in on.iter().zip(answered) {
                let key = match one.get("gone") == Some(&Js::Bool(true)) {
                    true => None,
                    false => Some(one.get("key").and_then(Js::as_str).filter(|k| !k.is_empty()).ok_or_else(|| format!("{}: awaitKeys answered {}, not {{ key }} or {{ gone: true }}", adapter_type, one.to_json()))?.to_string()),
                };
                keys.insert((caller.map(|c| c.name.as_str()), edge, *at), key);
            }
        }
        let mut waits = Vec::new();
        for (run_id, edge, caller, index, at) in owed {
            // A module that offers no `awaitKeys` opens no wait here.
            let Some(key) = keys.get(&(caller.map(|c| c.name.as_str()), edge, at)).cloned() else { continue };
            // Two records may be handed on one edge and key (a trigger that
            // carries itself): the run has one wait there.
            if waits.iter().any(|w: &DeliveryWait| w.run_id == run_id && w.edge == edge && w.key == key) {
                continue;
            }
            let arrival = &landed[index];
            let own = key.is_some() && edge == arrival.edge && key == arrival.key;
            let pre_noted = own.then(|| arrival.identity.clone().map(|identity| PreNoted { identity, version: arrival.version.clone() })).flatten();
            waits.push(DeliveryWait { run_id, edge: edge.to_string(), key, pre_noted, fire_key: String::new() });
        }
        Ok(Minted { runs: Js::Arr(minted), waits, unjudged })
    }

    fn setup_of(&self, external: &str) -> Option<&InboundSetup> {
        self.served.iter().find(|s| s.external == external).and_then(|s| s.inbound.as_ref())
    }

    fn serving(&self, provider_key: &str) -> Option<&InboundSetup> {
        self.served.iter().filter_map(|s| s.inbound.as_ref()).find(|setup| setup.provider_key() == provider_key)
    }

    /// Under the inline sink, what `landed` for its connection's traversal
    /// listens, run now. A failure is the delivery's, answered 500 for its
    /// sender to send again.
    async fn run_inline(&self, receipt: &NewDelivery, mark: i64, landed: Option<LandedHere<'_>>) -> Result<(), String> {
        let EventSink::Inline { session, fired } = &self.sink else { return Ok(()) };
        // The mark before the delivery's arrivals, as a queued row carries
        // it: a run the delivery starts has its own trigger noted on its
        // waits, and any other arrival of the delivery may answer them.
        let mut failures = Vec::new();
        // What landed is judged here. Its row is done once it ran; one that
        // failed is left to a drain, a run lease from now.
        if let Some(LandedHere { external, came_for, arrivals, row_key }) = landed {
            let delivered = Delivered { id: Some(&receipt.id), arrival_mark: Some(mark), ..came_for };
            match session.fire_arrivals(external, arrivals, delivered).await {
                Ok(one) => {
                    for line in &one.redelivered {
                        eprintln!("listen-fire: {line}");
                    }
                    fired.borrow_mut().outcomes.extend(one.outcomes);
                    if let Err(error) = self.store.complete_key(row_key) {
                        eprintln!("listen-fire: the row of delivery {}'s arrivals was not completed ({error}): a drain runs it again a run lease from now, and it starts no run twice", receipt.id);
                    }
                }
                Err(error) => {
                    eprintln!("Webhook arrivals processing failed: {error}");
                    failures.push(error);
                }
            }
        }
        if failures.is_empty() {
            return Ok(());
        }
        let failed = format!("{} event(s) of the delivery failed: {}", failures.len(), failures.join("; "));
        // The sender's retry comes under the same id: it must be kept, not
        // taken for a duplicate of this one.
        if receipt.external_id.is_some() {
            self.store.forget_delivery_id(&receipt.id).map_err(|e| format!("{failed}; its delivery id was not forgotten: {e}"))?;
        }
        Err(failed)
    }

    /// Under `EventSink::Listed`, the queued rows, for the answer: each
    /// event with its external, each wake.
    fn list(&self, rows: &[NewWork]) {
        let EventSink::Listed(listed) = &self.sink else { return };
        for row in rows {
            let mut listing = obj! { "kind" => Js::str(&row.kind), "key" => Js::str(&row.key) };
            if row.kind == "fire_event" {
                listing.insert("external".into(), row.payload.get("external").cloned().unwrap_or(Js::Null));
            }
            listed.borrow_mut().push(Js::Obj(listing));
        }
    }

    /// The arrival log's mark, on each `fire_event` row a delivery keeps: a
    /// run it starts reads its waits' arrivals from there, so one that lands
    /// while the run is starting still counts.
    fn mark_fire_rows(&self, work: &mut [NewWork]) -> Result<(), String> {
        let mark = self.store.arrival_mark().map_err(|e| e.to_string())?;
        for row in work.iter_mut().filter(|row| row.kind == "fire_event") {
            if let Js::Obj(payload) = &mut row.payload {
                payload.insert("arrivalMark".into(), Js::Num(mark.into()));
            }
        }
        Ok(())
    }

    /// A delivery's arrivals, each that names no record it is under taken as
    /// under the head the webhook it came through (`subscription_id`) was
    /// made for, when it is one for an edge's arrivals under one head: the
    /// waits log them, and the listens judge them, under that head.
    pub(crate) fn under_head(&self, subscription_id: &str, arrivals: &[ArrivalIn]) -> Vec<ArrivalIn> {
        let (name, key) = subscription_of(subscription_id);
        let head = key.zip(self.install(name)).and_then(|(key, credential)| crate::subscriptions::edge_webhook_head(credential, key));
        crate::arrivals::under_head(arrivals, head.as_deref())
    }

    /// The arrivals of `arrivals` that landed on an edge a listen of the
    /// connection they came for is on, or resolves a hop on: what is judged
    /// against those listens, or lists their heads again.
    pub(crate) fn landed_for_listens(&self, adapter_type: &str, credential: Option<&str>, arrivals: &[ArrivalIn]) -> Vec<ArrivalIn> {
        arrivals
            .iter()
            .filter(|arrival| !arrival.gone && self.listens.iter().any(|l| l.hears_of(adapter_type, &arrival.edge) && l.hears(credential)))
            .cloned()
            .collect()
    }
}

impl<R: Reader> InboundStore for LfDoors<'_, R> {
    /// `id` is a credential's name, or `<credential>/<key>` for one of its
    /// scoped webhooks (crate::subscriptions), whose secret is its own.
    async fn find_subscription(&self, id: &str) -> Result<Option<Subscription>, String> {
        let (name, key) = subscription_of(id);
        let Some(credential) = self.install(name) else { return Ok(None) };
        let Some(setup) = self.setup_of(&credential.external) else { return Ok(None) };
        // A scoped webhook listen-fire holds no record of has no door.
        if let Some(key) = key
            && !has_scoped(credential, key)
        {
            return Ok(None);
        }
        // A scoped webhook's own secret (the source issued it), else the
        // credential's, as for its unscoped webhook.
        let own = key.and_then(|key| scoped_secret(credential, key)).or_else(|| credential.fields.get(&setup.secret_field).cloned());
        // A connection's credential that holds no secret of its own is
        // verified with the install's, the one `listen-fire connect` set:
        // `credential add` asks for the keys a module reads (a module that
        // checks its own inbound reads them off the credential its URL
        // names), not the secret its deliveries are signed with.
        let secret = own.or_else(|| install_of(&self.installs, &credential.external).and_then(|install| install.fields.get(&setup.secret_field)).cloned());
        Ok(Some(Subscription {
            id: id.to_string(),
            team_id: self.store.tenant().into(),
            provider_key: setup.provider_key(),
            secret: secret.unwrap_or_default(),
            checkpoint: self.store.inbound_checkpoint(id).map_err(|e| e.to_string())?,
        }))
    }

    fn knows_provider(&self, provider_key: &str) -> bool {
        self.serving(provider_key).is_some()
    }

    async fn arrivals_unkept(&self) -> Result<Option<String>, String> {
        self.store.arrivals_unkept().map_err(|e| e.to_string())
    }

    fn intercepts(&self, provider_key: &str) -> Vec<Intercept> {
        self.serving(provider_key).map(|setup| setup.declaration.intercepts.clone()).unwrap_or_default()
    }

    async fn source_for(&self, subscription: &Subscription) -> Result<Option<Source>, String> {
        let Some(credential) = self.install(subscription_of(&subscription.id).0) else { return Ok(None) };
        let Some(setup) = self.setup_of(&credential.external) else { return Ok(None) };
        Ok(Some(Source {
            declaration: setup.declaration.clone(),
            secret: subscription.secret.clone(),
            adapter_type: credential.external.clone(),
            install: credential.name.clone(),
        }))
    }

    fn reads_deliveries(&self, source: &Source) -> bool {
        self.reader.reads_deliveries(&source.adapter_type)
    }

    async fn preprocess(&self, source: &Source, raw: &Js, checkpoint: Option<&Js>) -> Result<Extraction, Unanswered> {
        let install = self.install(&source.install).ok_or_else(|| Unanswered::Refused(format!("no install {}", source.install)))?;
        self.reader.preprocess(&source.adapter_type, install, raw, checkpoint).await
    }

    async fn check_inbound(&self, source: &Source, request: &RawRequest<'_>, secret: Option<&str>, checkpoint: Option<&Js>) -> Result<Js, Unanswered> {
        let install = self.install(&source.install).ok_or_else(|| Unanswered::Refused(format!("no install {}", source.install)))?;
        self.reader.check_inbound(&source.adapter_type, install, &request.wire(), request.replayed, secret, checkpoint).await
    }

    // The event itself: the delivery's receipt (`keep`) holds it.
    async fn capture(&self, event: &Js, _source: &Source) -> Result<Js, String> {
        Ok(event.clone())
    }

    /// One store write: the delivery's receipt, the cursor, its arrivals, a
    /// `fire_event` row per event, one for what landed for its traversal
    /// listens with the waits of the runs it minted, and a `wake_await` row
    /// per key and per wait its arrivals answer. Run inline instead, the
    /// receipt is kept first and its events run after, so a cursor is never
    /// kept past events its receipt does not hold; what landed is still a
    /// row, which the request runs and completes. A duplicate writes nothing
    /// and runs nothing: its arrivals were logged with the first.
    ///
    /// A `fire_event` row carries the arrival log's mark before the
    /// delivery's own arrivals: any of them but a run's own trigger, which
    /// is noted on its waits, may answer it.
    async fn keep(&self, kept: Kept<'_>) -> Result<bool, String> {
        let adapter_type = &kept.source.adapter_type;
        let came_for = Delivered { id: None, credential: self.delivering_credential(kept.source), subscription: subscription_of(kept.subscription_id).1, arrival_mark: None, minted: None, replay: None };
        let receipt = NewDelivery {
            id: uuid::Uuid::new_v4().to_string(),
            external_id: kept.external_id.map(str::to_string),
            received_at: iso(0),
            source: kept.door,
            inline: matches!(self.sink, EventSink::Inline { .. }),
            replay_of: None,
            events: kept.receipts.iter().map(|event| kept_event(adapter_type, event.clone(), came_for)).collect(),
            request: Some(kept.request),
        };
        let arrivals = self.under_head(kept.subscription_id, kept.arrivals);
        let landed = self.landed_for_listens(adapter_type, came_for.credential, &arrivals);
        // A listen that cannot judge an arrival is noted as the row runs: it
        // judges every listen on the arrival's edge again.
        let Minted { runs: minted, mut waits, .. } = self.mint_runs(adapter_type, Some(&kept.source.install), came_for.credential, &landed).await?;
        if let (EventSink::Inline { fired, .. }, Js::Arr(runs)) = (&self.sink, &minted) {
            fired.borrow_mut().minted.extend(runs.iter().filter_map(|run| run.get("runId").and_then(Js::as_str)).map(str::to_string));
        }
        let delivered = Delivered { id: Some(&receipt.id), ..came_for };
        let inline = matches!(self.sink, EventSink::Inline { .. });
        // An event fires nothing from 0.13: it is kept with the delivery, and said.
        if !kept.receipts.is_empty() {
            eprintln!("listen-fire: {}", crate::runs::retired_event_line(adapter_type));
        }
        let mut work: Vec<NewWork> = Vec::new();
        // What landed is a row, its runs' waits live while it is queued. Run
        // inline, the request runs the row itself and completes it; it is
        // due a run lease out, so a drain takes it only if this process died.
        let landed_row = match landed.is_empty() {
            true => None,
            false => {
                let mut row = fire_arrivals_work(adapter_type, &landed, Delivered { minted: Some(&minted), ..delivered });
                if inline {
                    row.due_at = Some(iso(crate::run_host::RUN_LEASE_TTL_MS));
                }
                queued_by(&mut waits, &row.key);
                let key = row.key.clone();
                work.push(row);
                Some(key)
            }
        };
        let logged_at = iso(0);
        let logged = logged(&arrivals);
        // A delivery without arrivals for the waits, or runs to open them
        // for, asks nothing of a store module written before them; its rows
        // carry the mark taken here.
        let arrivals = match (logged.as_slice(), waits.is_empty()) {
            ([], true) => {
                self.mark_fire_rows(&mut work)?;
                None
            }
            (arrivals, _) => Some(DeliveryArrivals { team_id: kept.team_id, adapter_type, arrivals, at: &logged_at, resend_window_ms: self.resend_window_ms(adapter_type) }),
        };
        let Some(written) = self.store.keep_delivery(kept.subscription_id, kept.checkpoint, &receipt, &work, arrivals.as_ref(), &waits, &[]).map_err(|e| e.to_string())? else {
            if let EventSink::Inline { fired, .. } = &self.sink {
                fired.borrow_mut().redelivered.push(format!("delivery {} was kept before: it runs nothing", kept.external_id.unwrap_or_default()));
            }
            return Ok(false);
        };
        work.extend(written.wakes);
        crate::wake::queued_rows(&work);
        self.list(&work);
        let landed = landed_row.as_deref().map(|row_key| LandedHere { external: adapter_type, came_for: Delivered { minted: Some(&minted), ..came_for }, arrivals: &landed, row_key });
        self.run_inline(&receipt, written.arrival_mark, landed).await?;
        Ok(true)
    }

    /// A delivery with an arrival that fits none of the types the listens on
    /// its edge state (`-[:Requests]-><Payment>`) is refused, naming the
    /// fields. A listen that states none takes any arrival. A listen on another record
    /// type's edge of the same name is not reached: the judge skips the
    /// arrival there, whatever its fields.
    fn refuse_arrivals(&self, source: &Source, arrivals: &[ArrivalIn]) -> Option<String> {
        let credential = self.delivering_credential(source);
        let now_ms = crate::limiter::now_ms() as f64;
        let mut lines = Vec::new();
        for arrival in arrivals.iter().filter(|a| !a.gone) {
            let of_another_type = |l: &Listen| matches!(l.verdict(arrival, credential, now_ms), Some(movement_engine::listen_judge::Verdict::Skips { reason: Some(_), .. }));
            let reached: Vec<&Listen> = self.listens.iter().filter(|l| l.is_on(&source.adapter_type, &arrival.edge) && l.hears(credential) && !of_another_type(l)).collect();
            if reached.is_empty() || reached.iter().any(|l| l.misfits(arrival).is_empty()) {
                continue;
            }
            for listen in reached {
                let Some(declared) = &listen.payload else { continue };
                lines.push(format!("{}, as the listen firing {}:{} states it: {}", declared.name, listen.file, listen.movement_name, listen.misfits(arrival).join("; ")));
            }
        }
        (!lines.is_empty()).then(|| format!("the body does not fit what the listens on {} declare — {}", source.install, lines.join(" | ")))
    }

    fn notify(&self) {
        (self.notify)();
    }
}

impl<R: Reader> PushStore for LfDoors<'_, R> {
    /// Which install of the external presented its credential: every install
    /// is compared, with no early exit.
    async fn authenticate(&self, adapter_type: &str, headers: &[(String, String)]) -> Result<PushAuth, String> {
        let Some(field) = self.served.iter().find(|s| s.external == adapter_type).and_then(|s| s.push_field.as_ref()) else {
            return Ok(PushAuth::Unauthorized);
        };
        let presented = crate::http::header(headers, "authorization");
        let mut matches = Vec::new();
        for credential in self.installs.iter().filter(|c| c.external == adapter_type) {
            let Some(secret) = credential.fields.get(field) else { continue };
            if presented.is_some_and(|p| same_secret(p, &format!("Bearer {secret}"))) {
                matches.push(credential.name.as_str());
            }
        }
        Ok(match matches.as_slice() {
            [] => PushAuth::Unauthorized,
            [install] => PushAuth::Authenticated(PushCaller { team_id: self.store.tenant().into(), adapter_type: adapter_type.to_string(), subscription_id: install.to_string() }),
            _ => PushAuth::Ambiguous,
        })
    }

    /// What landed for a listen is judged by a `fire_event` row of its own,
    /// kept with a receipt of the push, its arrivals and the waits of the
    /// runs it fires in one write (as a delivery is): the row carries the
    /// mark before the arrivals, and each run's trigger is noted on its
    /// waits. What landed for none is logged alone.
    async fn log_pushed_arrivals(&self, caller: &PushCaller, arrivals: &[ArrivalIn], request: &Js) -> Result<(), String> {
        let (logged, at) = (logged(arrivals), iso(0));
        let log = DeliveryArrivals { team_id: &caller.team_id, adapter_type: &caller.adapter_type, arrivals: &logged, at: &at, resend_window_ms: self.resend_window_ms(&caller.adapter_type) };
        let credential = self.install(&caller.subscription_id).filter(|c| c.binding != Binding::Install).map(|c| c.name.as_str());
        let landed = self.landed_for_listens(&caller.adapter_type, credential, arrivals);
        if landed.is_empty() {
            log_and_wake(self.store, &log)?;
            return Ok(());
        }
        // A listen that cannot judge an arrival is noted as the row runs.
        let Minted { runs: minted, mut waits, .. } = self.mint_runs(&caller.adapter_type, Some(&caller.subscription_id), credential, &landed).await?;
        let receipt = NewDelivery {
            id: uuid::Uuid::new_v4().to_string(),
            external_id: None,
            received_at: at.clone(),
            source: DeliverySource::Emit,
            inline: false,
            replay_of: None,
            events: Vec::new(),
            request: Some(request.clone()),
        };
        let row = fire_arrivals_work(&caller.adapter_type, &landed, Delivered { id: Some(&receipt.id), credential, minted: Some(&minted), ..Delivered::default() });
        queued_by(&mut waits, &row.key);
        let mut rows = vec![row];
        let logged = (!logged.is_empty() || !waits.is_empty()).then_some(&log);
        if logged.is_none() {
            self.mark_fire_rows(&mut rows)?;
        }
        let written = self.store.keep_delivery(&caller.subscription_id, None, &receipt, &rows, logged, &waits, &[]).map_err(|e| e.to_string())?.ok_or("a push without an id was taken for a duplicate")?;
        rows.extend(written.wakes);
        crate::wake::queued_rows(&rows);
        self.list(&rows);
        Ok(())
    }

    fn notify_pushed(&self) {
        (self.notify)();
    }
}

// ── The external, as the reader ─────────────────────────────────────────────

/// Deliveries read by the external over the protocol, under the install's
/// credential. No `listEventTypes`: listen-fire routes by the event itself, so a
/// delivery never costs the external a second call.
pub struct SessionReader<'a> {
    session: &'a Session,
}

impl SessionReader<'_> {
    async fn call(&self, external: &str, install: Option<&Credential>, method: &str, params: serde_json::Value) -> Result<Js, Unanswered> {
        let set = self.session.file_set();
        let running = set.running.iter().find(|r| r.external.manifest.name == external).ok_or_else(|| Unanswered::Refused(format!("no external {external}")))?;
        // As the user credential the door names, as the platform reads a
        // delivery as its subscription's credential: a source that is pulled
        // on a ping (Airtable's payload feed) reads with it. A door that names
        // the install carries no user credential, and the install signs.
        let secrets = self.session.secrets();
        let credentials = secrets.credentials();
        let carried = install.filter(|install| matches!(install.binding, Binding::Credential(_)));
        let reached = running.reach.lease().await.map_err(Unanswered::Unreachable)?;
        let target = Target {
            external: &running.external,
            reached: &reached,
            declarations: &running.credential_declarations,
            methods: &running.methods,
            settings: &running.settings,
            limits: &running.limits,
            inbound_url: running.inbound_url.as_deref(),
            served_address_field: running.served_address_field.as_deref(),
        };
        let sending = Sending { tenant: self.session.store.tenant(), method, cache_scope_id: "<none>", params, settings: None, kit_label: crate::protocol::kit_call_label(method), origin: CallOrigin::Arrival };
        let raw = send(&target, credentials, carried, signer_of(credentials, external, carried).or(install), sending).await.map_err(Unanswered::of)?;
        module_wire::results::check(method, external, &raw).map_err(Unanswered::Refused)
    }

    fn lists(&self, external: &str, method: &str) -> bool {
        self.session.file_set().running.iter().any(|r| r.external.manifest.name == external && r.methods.iter().any(|m| m == method))
    }
}

impl Reader for SessionReader<'_> {
    fn reads_deliveries(&self, external: &str) -> bool {
        self.lists(external, "preprocessInbound")
    }

    async fn answer_host(&self, questions: &[PluginQuestion]) -> Result<PluginAnswers, Refused> {
        self.session.answer(questions).await
    }

    async fn await_keys(&self, external: &str, install: Option<&Credential>, edge: &str, heads: Js) -> Result<Option<Js>, String> {
        if !self.lists(external, "awaitKeys") {
            return Ok(None);
        }
        let params = serde_json::json!({ "edge": edge, "heads": crate::wire::json_of_js(&heads) });
        Ok(Some(self.call(external, install, "awaitKeys", params).await?))
    }

    async fn preprocess(&self, external: &str, install: &Credential, raw: &Js, checkpoint: Option<&Js>) -> Result<Extraction, Unanswered> {
        let mut params = serde_json::json!({ "raw": crate::wire::json_of_js(raw) });
        if let Some(checkpoint) = checkpoint {
            params["checkpoint"] = crate::wire::json_of_js(checkpoint);
        }
        let read = self.call(external, Some(install), "preprocessInbound", params).await?;
        Ok(Extraction {
            events: read.get("events").and_then(Js::as_array).map(<[Js]>::to_vec).unwrap_or_default(),
            arrivals: arrivals_of(&read).map_err(|e| Unanswered::Refused(format!("preprocessInbound for adapter {external}: {e}")))?,
            checkpoint: read.get("checkpoint").cloned(),
        })
    }

    async fn check_inbound(&self, external: &str, install: &Credential, request: &Js, replayed: bool, secret: Option<&str>, checkpoint: Option<&Js>) -> Result<Js, Unanswered> {
        let set = self.session.file_set();
        let running = set.running.iter().find(|r| r.external.manifest.name == external).ok_or_else(|| Unanswered::Refused(format!("no external {external}")))?;
        if !running.methods.iter().any(|m| m == "checkInbound") {
            return Err(Unanswered::Refused(format!("external \"{external}\" declares that it checks its own inbound but does not list checkInbound")));
        }
        let mut params = serde_json::json!({ "request": crate::wire::json_of_js(request) });
        // Present only on a replay, and only here: the field is the host's
        // own, set from `RawRequest::replayed`, never read off a request.
        if replayed {
            params["replayed"] = serde_json::Value::Bool(true);
        }
        if let Some(secret) = secret {
            params["secret"] = serde_json::Value::String(secret.to_string());
        }
        if let Some(checkpoint) = checkpoint {
            params["checkpoint"] = crate::wire::json_of_js(checkpoint);
        }
        // The check reads the provider's keys (a verify token, an API key to
        // fetch the message with), so it carries the user credential.
        let secrets = self.session.secrets();
        let credentials = secrets.credentials();
        let carried = carried_credential(credentials, external, install);
        let reached = running.reach.lease().await.map_err(Unanswered::Unreachable)?;
        let target = Target {
            external: &running.external,
            reached: &reached,
            declarations: &running.credential_declarations,
            methods: &running.methods,
            settings: &running.settings,
            limits: &running.limits,
            inbound_url: running.inbound_url.as_deref(),
            served_address_field: running.served_address_field.as_deref(),
        };
        let sending = Sending { tenant: self.session.store.tenant(), method: "checkInbound", cache_scope_id: "<none>", params, settings: None, kit_label: crate::protocol::kit_call_label("checkInbound"), origin: CallOrigin::Arrival };
        let raw = send(&target, credentials, carried, signer_of(credentials, external, carried).or(Some(install)), sending).await.map_err(Unanswered::of)?;
        module_wire::results::check("checkInbound", external, &raw).map_err(Unanswered::Refused)
    }
}

/// A subscription id's credential, and its scoped webhook's key when it
/// names one (`<credential>/<key>`). A credential's name never holds a `/`.
/// What `mint_runs` judged of a delivery's arrivals: the runs they fire
/// (`{ pipeline, receipt, runId }`), the waits those runs open on their
/// triggers, and each listen that could not judge one.
pub(crate) struct Minted {
    pub runs: Js,
    pub waits: Vec<DeliveryWait>,
    pub unjudged: Vec<Unjudged>,
}

/// A listen (`listen`, its place in the doors' listens) that could not
/// judge the arrival at `arrival`, and why.
pub(crate) struct Unjudged {
    pub listen: usize,
    pub arrival: usize,
    pub why: Unjudgement,
}

pub fn subscription_of(id: &str) -> (&str, Option<&str>) {
    match id.split_once('/') {
        Some((credential, key)) => (credential, Some(key)),
        None => (id, None),
    }
}

/// The user credential a module's own inbound check carries: the one the URL
/// names, else the external's only one; none when it has several.
fn carried_credential<'a>(credentials: &'a Credentials, external: &str, named: &'a Credential) -> Option<&'a Credential> {
    if matches!(named.binding, Binding::Credential(_)) {
        return Some(named);
    }
    let mut users = credentials.iter().filter(|c| c.external == external && matches!(c.binding, Binding::Credential(_)));
    match (users.next(), users.next()) {
        (Some(only), None) => Some(only),
        _ => None,
    }
}

/// One of a delivery's events as its receipt keeps it: the event, the
/// external it came from and the connection and subscription it came for
/// (when its door named them), all a replay needs to queue it again.
fn kept_event(external: &str, event: Js, came_for: Delivered<'_>) -> Js {
    let mut kept = obj! { "external" => Js::str(external), "event" => event };
    came_for.write_into(&mut kept);
    Js::Obj(kept)
}

/// A delivery's arrivals' `fire_event` row, for the drain: each judged then
/// against the listens on its edge (Session::fire_arrivals), as the event
/// rows of the same delivery are routed to the listens they reach. The runs
/// minted as it was kept ride on it (`runs`): the drain starts each under
/// the id its waits were opened for.
pub fn fire_arrivals_work(external: &str, arrivals: &[ArrivalIn], delivered: Delivered<'_>) -> NewWork {
    let mut payload = obj! { "external" => Js::str(external), "arrivals" => Js::Arr(arrivals.iter().map(ArrivalIn::to_js).collect()) };
    if let Some(minted) = delivered.minted.filter(|minted| minted.as_array().is_some_and(|runs| !runs.is_empty())) {
        payload.insert("runs".into(), minted.clone());
    }
    fire_work(payload, delivered)
}

fn fire_work(mut payload: crate::json::Obj, delivered: Delivered<'_>) -> NewWork {
    if let Some(id) = delivered.id {
        payload.insert("deliveryId".into(), Js::str(id));
    }
    delivered.write_into(&mut payload);
    if let Some(mark) = delivered.arrival_mark {
        payload.insert("arrivalMark".into(), Js::Num(mark.into()));
    }
    NewWork { kind: "fire_event".into(), key: format!("fire_event:{}", uuid::Uuid::new_v4()), payload: Js::Obj(payload), due_at: None, team_id: None }
}

// ── The pull cursor ─────────────────────────────────────────────────────────

impl Store {
    /// The install's saved pull cursor, or None.
    pub fn inbound_checkpoint(&self, subscription_id: &str) -> Result<Option<Js>, StoreError> {
        let text: Option<String> =
            self.db.query_row("select checkpoint from inbound_checkpoint where subscription_id = ?", params![subscription_id], |r| r.get(0)).optional()?;
        match text {
            None => Ok(None),
            Some(text) => {
                let value = Js::parse(text.as_bytes()).map_err(|e| StoreError::Invalid(format!("a stored checkpoint is not JSON: {e}")))?;
                Ok((value != Js::Null).then_some(value))
            }
        }
    }

    pub fn save_inbound_checkpoint(&self, subscription_id: &str, checkpoint: &Js) -> Result<(), StoreError> {
        Self::save_checkpoint_in(&self.db, subscription_id, checkpoint)
    }

    /// What each listen named was last resolved to (crate::resolve), by its
    /// pipeline.
    pub fn listen_states(&self, pipelines: &[String]) -> Result<std::collections::BTreeMap<String, crate::resolve::ListenState>, StoreError> {
        let mut states = std::collections::BTreeMap::new();
        let mut read = self.db.prepare("select state from listen_state where pipeline = ?")?;
        for pipeline in pipelines {
            let Some(text) = read.query_row(params![pipeline], |r| r.get::<_, String>(0)).optional()? else { continue };
            states.insert(pipeline.clone(), Self::listen_state_of(&text)?);
        }
        Ok(states)
    }

    /// Hold the listen's resolve: a listen never resolved is kept from now,
    /// with nothing resolved.
    pub fn claim_listen_resolve(&self, pipeline: &str, ttl_ms: i64) -> Result<Option<String>, StoreError> {
        let token = crate::store::uuid();
        let claimed = self.db.execute(
            "insert into listen_state (pipeline, state, lease_token, lease_until) values (?1, ?2, ?3, ?4)
             on conflict (pipeline) do update set lease_token = excluded.lease_token, lease_until = excluded.lease_until
             where listen_state.lease_until is null or listen_state.lease_until < ?5",
            params![pipeline, crate::resolve::ListenState::default().to_js().to_json(), token, iso(ttl_ms), iso(0)],
        )?;
        Ok((claimed > 0).then_some(token))
    }

    pub fn save_listen_resolution(&self, pipeline: &str, token: &str, resolution: &crate::resolve::Resolution) -> Result<bool, StoreError> {
        self.transaction(|db| {
            let Some(text) = db.query_row("select state from listen_state where pipeline = ? and lease_token = ?", params![pipeline, token], |r| r.get::<_, String>(0)).optional()? else {
                return Ok(false);
            };
            let state = crate::resolve::ListenState { resolution: resolution.clone(), ..Self::listen_state_of(&text)? };
            db.execute("update listen_state set state = ?, lease_token = null, lease_until = null where pipeline = ?", params![state.to_js().to_json(), pipeline])?;
            Ok(true)
        })
    }

    /// A stored listen's state, read back.
    fn listen_state_of(text: &str) -> Result<crate::resolve::ListenState, StoreError> {
        Js::parse(text.as_bytes()).ok().as_ref().and_then(crate::resolve::ListenState::from_js).ok_or_else(|| StoreError::Invalid(format!("a stored listen's state is not one: {text}")))
    }

    pub fn set_listen_paused(&self, pipeline: &str, paused: Option<&str>) -> Result<(), StoreError> {
        self.transaction(|db| {
            let text: Option<String> = db.query_row("select state from listen_state where pipeline = ?", params![pipeline], |r| r.get(0)).optional()?;
            let kept = text.as_deref().map(Self::listen_state_of).transpose()?.unwrap_or_default();
            let held = if paused.is_some() { kept.held } else { 0 };
            let state = crate::resolve::ListenState { paused: paused.map(str::to_string), held, ..kept };
            db.execute(
                "insert into listen_state (pipeline, state) values (?, ?) on conflict (pipeline) do update set state = excluded.state",
                params![pipeline, state.to_js().to_json()],
            )?;
            Ok(())
        })
    }

    pub fn hold_listen_arrival(&self, pipeline: &str) -> Result<(), StoreError> {
        self.transaction(|db| {
            let text: Option<String> = db.query_row("select state from listen_state where pipeline = ?", params![pipeline], |r| r.get(0)).optional()?;
            let Some(kept) = text.as_deref().map(Self::listen_state_of).transpose()?.filter(|state| state.paused.is_some()) else { return Ok(()) };
            let state = crate::resolve::ListenState { held: kept.held + 1, ..kept };
            db.execute("update listen_state set state = ? where pipeline = ?", params![state.to_js().to_json(), pipeline])?;
            Ok(())
        })
    }

    fn save_checkpoint_in(db: &rusqlite::Connection, subscription_id: &str, checkpoint: &Js) -> Result<(), StoreError> {
        db.execute(
            "insert into inbound_checkpoint (subscription_id, checkpoint) values (?, ?) on conflict (subscription_id) do update set checkpoint = excluded.checkpoint",
            params![subscription_id, checkpoint.to_json()],
        )?;
        Ok(())
    }

    /// crate::backend::RunHostStore::keep_delivery: one transaction, the
    /// receipt first. A duplicate writes nothing: no cursor, no arrivals, no
    /// rows.
    #[allow(clippy::too_many_arguments)]
    pub fn keep_delivery(
        &self,
        subscription_id: &str,
        checkpoint: Option<&Js>,
        delivery: &NewDelivery,
        work: &[NewWork],
        arrivals: Option<&DeliveryArrivals<'_>>,
        waits: &[DeliveryWait],
        unjudged: &[crate::records_door::UnjudgedArrival],
    ) -> Result<Option<KeptDelivery>, StoreError> {
        crate::waits::refuse_waits_without_arrivals(arrivals, waits)?;
        self.transaction(|db| {
            if !Store::insert_delivery_in(db, subscription_id, delivery)? {
                return Ok(None);
            }
            if let Some(checkpoint) = checkpoint {
                Self::save_checkpoint_in(db, subscription_id, checkpoint)?;
            }
            let mark = Store::arrival_mark_in(db)?;
            let (work, wakes) = match arrivals {
                None => (work.to_vec(), Vec::new()),
                Some(a) => {
                    Store::open_delivery_waits_in(db, a.team_id, a.adapter_type, waits, mark)?;
                    let logged = Store::log_arrivals_in(db, a)?;
                    delivery_rows(work, mark, a.team_id, &logged.wakes)
                }
            };
            for row in work.iter().chain(&wakes) {
                Store::enqueue_in(db, &row.kind, &row.key, &row.payload, row.due_at.as_deref())?;
            }
            for fact in unjudged {
                Store::insert_unjudged_in(db, fact)?;
            }
            Ok(Some(KeptDelivery { wakes, arrival_mark: mark }))
        })
    }
}

/// Each wait as opened for the run the `fire_event` row `fire_key` queues.
pub(crate) fn queued_by(waits: &mut [DeliveryWait], fire_key: &str) {
    for wait in waits {
        wait.fire_key = fire_key.to_string();
    }
}

/// Where a run was handed a record at delivery: the trigger of the
/// delivery's arrival at an index, or the record that arrival carries at a
/// place among its `parents`.
#[derive(Clone, Copy, PartialEq)]
enum HandedAt {
    Trigger(usize),
    Carried(usize, usize),
}

/// A record handed to a run at delivery (a trigger's landing, or a record
/// its arrival carries), as `awaitKeys` takes a head: `{ recordId,
/// headData?, recordType? }`, as a run waiting on it names it. None for a
/// landing that names no record: nothing can be waited on off it.
fn head_of_landing(landing: &Js) -> Option<Js> {
    let record_id = landing.get("recordId").and_then(Js::as_str).filter(|id| !id.is_empty())?;
    let mut head = obj! { "recordId" => Js::str(record_id) };
    if let Some(fields) = landing.get("fields").filter(|f| **f != Js::Null) {
        head.insert("headData".into(), fields.clone());
    }
    if let Some(record_type) = landing.get("recordType").and_then(Js::as_str).filter(|t| !t.is_empty()) {
        head.insert("recordType".into(), Js::str(record_type));
    }
    Some(Js::Obj(head))
}

// ── The legacy name: /hooks/<external>/<install> ───────────────────────────

/// The door's provider segment and subscription for listen-fire's older
/// `/hooks/<external>[/<install>]` (`hookTarget`): the install is the
/// external's only credential when the URL names none. None: the external
/// takes no webhooks.
pub fn hook_target(session: &Session, external: &str, install: Option<&str>) -> Option<(String, String)> {
    let set = session.file_set();
    let running = set.running.iter().find(|r| r.external.manifest.name == external)?;
    let setup = served_of(running).inbound?;
    let subscription = install.map(str::to_string).or_else(|| install_of(session.secrets().credentials(), external).map(|c| c.name.clone())).unwrap_or_default();
    Some((setup.declaration.provider_key, subscription))
}

/// One delivery through the core with its events run inside the request, as
/// `/hooks/...` and `listen-fire run --webhook` have always answered (`deliverInline`):
/// its runs, or the line a duplicate ran nothing with.
pub async fn deliver_inline(session: &Session, delivery: Delivery<'_>, notify: &dyn Fn()) -> (Answer, Fired) {
    let fired = RefCell::new(Fired::default());
    let answer = deliver_noting(Noting { session, fired: &fired, notify }, delivery).await;
    (answer, fired.into_inner())
}

/// Where a delivery run inline notes its runs as it goes (`Fired::minted`, `Fired::outcomes`), so another
/// task can read which are still in flight.
pub struct Noting<'a> {
    pub session: &'a Session,
    pub fired: &'a RefCell<Fired>,
    pub notify: &'a dyn Fn(),
}

/// `deliver_inline`, its runs noted in `noting.fired` as they are minted and as they end.
pub async fn deliver_noting(noting: Noting<'_>, delivery: Delivery<'_>) -> Answer {
    let Noting { session, fired, notify } = noting;
    let doors = LfDoors::of_session(session, EventSink::Inline { session, fired }, notify);
    answer_delivery(&doors, delivery).await
}

/// A delivery addressed by external, as `listen-fire run --webhook` names it.
pub struct Webhook<'a> {
    pub external: &'a str,
    /// The install it is for; the external's only one when None.
    pub install: Option<&'a str>,
    pub raw_body: &'a [u8],
    pub headers: &'a [(String, String)],
}

/// A delivery `run --webhook` did not take: what it says, and the status the door answered when it reached one.
#[derive(Debug)]
pub struct NotTaken {
    /// None when no door answered (the external takes no webhooks, the body could not be read).
    pub status: Option<u16>,
    /// The door's own refusal code (`signature_invalid`, `payload_mismatch`), beside the status; none when no door answered.
    pub code: Option<String>,
    pub said: String,
}

impl From<String> for NotTaken {
    fn from(said: String) -> NotTaken {
        NotTaken { status: None, code: None, said }
    }
}

/// `listen-fire run --webhook`: a delivery taken as production takes one, its runs
/// returned (a duplicate's: none, and the line saying so); a refusal is an
/// error (`receiveWebhook`).
pub async fn receive_webhook(session: &Session, webhook: Webhook<'_>) -> Result<Fired, NotTaken> {
    let Webhook { external, install, raw_body, headers } = webhook;
    let Some((provider, subscription_id)) = hook_target(session, external, install) else {
        return Err(format!("external \"{external}\" takes no webhooks").into());
    };
    let delivery = Delivery { provider: &provider, subscription_id: &subscription_id, raw_body, headers, method: "POST", path: "", query: "", source: DeliverySource::Cli };
    let (answer, fired) = deliver_inline(session, delivery, &|| {}).await;
    if answer.status == 200 {
        return Ok(fired);
    }
    let code = answer.body.get("error").and_then(Js::as_str).unwrap_or("unreadable");
    let said = if code == "signature_invalid" {
        format!("signature did not verify for external \"{external}\" ({})", answer.status)
    } else if let Some(message) = answer.body.get("message").and_then(Js::as_str) {
        format!("delivery refused: {message} ({})", answer.status)
    } else {
        format!("delivery refused: {code} ({})", answer.status)
    };
    Err(NotTaken { status: Some(answer.status), code: Some(code.to_string()), said })
}

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    use super::*;
    use crate::backend::StoreSpec;
    use crate::check::LOCAL_TENANT;
    use crate::store::DeliveryQuery;
    use crate::waits::NewArrival;

    pub(crate) const SECRET: &str = "s3cret";

    /// An adapter whose notes are a listenable root `Notes` pushed to the
    /// connection (adapter protocol 2.6), taking `Title ==`, served by a
    /// module host on a thread of the test. A delivery's `notes` land on
    /// `Notes`, its `arrivals` are passed on as they are, and its
    /// `comments` land on a note's `Comments` (listenable, keyed
    /// `thread:<note>`). A webhook asked for with an `edge` is noted in
    /// `registrations` with the token of the credential it was made as, its
    /// edge and filter, and its secret is `secret-<its id>`. While `down` is
    /// set its `awaitKeys` and its refreshes fail.
    pub(crate) mod inbox {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::{Arc, Mutex};

        use module_kit::*;

        /// What lands as the inbox is next asked `awaitKeys`, run once.
        pub type OnAwaitKeys = Arc<Mutex<Option<Box<dyn FnOnce() + Send>>>>;

        pub struct Inbox {
            pub down: Arc<AtomicBool>,
            pub registrations: Arc<Mutex<Vec<Js>>>,
            /// Its webhooks lapse this long after they are registered or
            /// refreshed (`expiresAt`, `refreshEventSubscription`); each
            /// refresh noted in `registrations`, and refused while `down`.
            pub expiring: Option<i64>,
            /// Run once, as the next `awaitKeys` is asked: what lands while a
            /// run's wait opens.
            pub on_await_keys: OnAwaitKeys,
            /// The tenant each of its webhook calls (`optional` methods) was told.
            pub tenants: Arc<Mutex<Vec<String>>>,
        }

        impl Adapter for Inbox {
            fn manifest(&self) -> AdapterManifest {
                let credential = Js::parse(br#"[{"name":"inbox","kind":"static","fields":[{"name":"token","optional":true}]}]"#).unwrap();
                let mut methods = vec!["preprocessInbound", "ensureEventSubscription", "removeEventSubscription", "awaitKeys", "resolveFileRef"];
                methods.extend(self.expiring.is_some().then_some("refreshEventSubscription"));
                AdapterManifest::new("inbox").triggers(["webhook"]).optional(methods).declare("credentials", credential).declare("protocolMinor", Js::Num(6.into()))
            }

            async fn list_entry_points(&self, _: &Ctx) -> Answer<Vec<EntryPoint>> {
                let Js::Obj(listenable) = Js::parse(br#"{"collectionName":"Notes","listenable":true,"delivery":"connection","identity":"Id","capability":{"filter":"native","supportsLimit":false}}"#).unwrap() else { unreachable!("an object") };
                Ok(vec![
                    EntryPoint { type_id: "Note".into(), display_name: "Note".into(), writable: false, readable: false, description: None, rest: listenable },
                    EntryPoint { type_id: "Comment".into(), display_name: "Comment".into(), writable: false, readable: false, description: None, rest: Obj::new() },
                ])
            }

            async fn describe(&self, _: &Ctx, request: Describe) -> Answer<Option<TypeDescriptor>> {
                let comments = Reference {
                    field_id: "Comments".into(),
                    name: "Comments".into(),
                    target_type_id: "Comment".into(),
                    cardinality: "many".into(),
                    direction: "outgoing".into(),
                    writable: false,
                    rest: obj! { "listenable" => Js::Bool(true), "readable" => Js::Bool(false), "identity" => Js::str("Id") },
                };
                let mut title = Field::new("Title", "string", true, true);
                title.rest.insert("capability".into(), Js::parse(br#"{"filterOperators":["eq"]}"#).unwrap());
                let (fields, references) = match request.type_id.as_str() {
                    "Note" => (vec![Field::new("Id", "string", false, false), title], vec![comments]),
                    "Comment" => (vec![Field::new("Id", "string", false, false), Field::new("Text", "string", false, false)], vec![]),
                    _ => return Ok(None),
                };
                Ok(Some(TypeDescriptor { type_id: request.type_id.clone(), display_name: request.type_id.clone(), fields, references, deletable: None, rest: Obj::new() }))
            }

            async fn create_record(&self, _: &Ctx, _: CreateRecord) -> Answer<Written> {
                Err(ModuleError::bad_request("the inbox is read only"))
            }

            async fn update_record(&self, _: &Ctx, _: UpdateRecord) -> Answer<Option<Updated>> {
                Ok(None)
            }

            async fn optional(&self, ctx: &Ctx, method: &str, params: Js) -> Answer<Js> {
                let token = ctx.credential.as_ref().and_then(|c| c.get("fields")).and_then(|f| f.get("token")).cloned().unwrap_or(Js::Null);
                self.tenants.lock().unwrap().push(ctx.team_id.clone().unwrap_or_default());
                match method {
                    "ensureEventSubscription" if self.down.load(Ordering::SeqCst) => Err(ModuleError::bad_request("the inbox is down")),
                    "ensureEventSubscription" => {
                        // Held already: left as it is.
                        if params.get("current").is_some() {
                            return Ok(Js::Null);
                        }
                        let mut registrations = self.registrations.lock().unwrap();
                        let id = format!("wh-{}", registrations.len() + 1);
                        let mut made = obj! { "token" => token, "callbackUrl" => params.get("callbackUrl").cloned().unwrap_or(Js::Null), "edge" => params.get("edge").cloned().unwrap_or(Js::Null) };
                        for named in ["filter", "scope"] {
                            if let Some(value) = params.get(named) {
                                made.insert(named.into(), value.clone());
                            }
                        }
                        registrations.push(Js::Obj(made));
                        let mut answer = obj! { "externalId" => Js::str(&id), "secret" => Js::str(format!("secret-{id}")) };
                        if let Some(lifetime) = self.expiring {
                            answer.insert("expiresAt".into(), Js::str(crate::store::iso(lifetime)));
                        }
                        Ok(Js::Obj(answer))
                    }
                    "refreshEventSubscription" if self.down.load(Ordering::SeqCst) => Err(ModuleError::bad_request("the inbox is down")),
                    "refreshEventSubscription" => {
                        let mut refreshed = obj! { "token" => token, "refreshed" => params.get("externalId").cloned().unwrap_or(Js::Null) };
                        if let Some(edge) = params.get("edge") {
                            refreshed.insert("edge".into(), edge.clone());
                        }
                        self.registrations.lock().unwrap().push(Js::Obj(refreshed));
                        Ok(Js::Obj(obj! { "expiresAt" => Js::str(crate::store::iso(self.expiring.unwrap_or_default())) }))
                    }
                    "removeEventSubscription" => {
                        let mut removed = obj! { "token" => token, "removed" => params.get("externalId").cloned().unwrap_or(Js::Null) };
                        for named in ["edge", "filter", "scope"] {
                            if let Some(value) = params.get(named) {
                                removed.insert(named.into(), value.clone());
                            }
                        }
                        self.registrations.lock().unwrap().push(Js::Obj(removed));
                        Ok(Js::Null)
                    }
                    "awaitKeys" if self.down.load(Ordering::SeqCst) => Err(ModuleError::bad_request("the inbox is down")),
                    "awaitKeys" => {
                        // Taken first: what lands may set the next one.
                        let landing = self.on_await_keys.lock().unwrap().take();
                        if let Some(landing) = landing {
                            landing();
                        }
                        // A note whose id starts `gone-` was deleted before its wait opened.
                        let heads = params.get("heads").and_then(Js::as_array).unwrap_or(&[]).to_vec();
                        let keys = heads.iter().map(|head| match head.get("recordId").and_then(Js::as_str).unwrap_or_default() {
                            id if id.starts_with("gone-") => Js::Obj(obj! { "gone" => Js::Bool(true) }),
                            id => Js::Obj(obj! { "key" => Js::str(format!("thread:{id}")) }),
                        });
                        Ok(Js::Arr(keys.collect()))
                    }
                    // The file's handle is the address its bytes are at, so a test chooses where they come from.
                    "resolveFileRef" => Ok(Js::Obj(obj! { "url" => params.get("ref").and_then(|file| file.get("source")).and_then(|source| source.get("handle")).cloned().unwrap_or(Js::Null) })),
                    "preprocessInbound" => {
                        let raw = |key: &str| params.get("raw").and_then(|raw| raw.get(key)).and_then(Js::as_array).unwrap_or(&[]).to_vec();
                        // A note lands on `Notes`.
                        let notes = raw("notes").into_iter().map(|note| {
                            let id = note.get("id").and_then(Js::as_str).unwrap_or_default();
                            let title = note.get("Title").cloned().unwrap_or(Js::Null);
                            Js::Obj(obj! {
                                "edge" => Js::str("Notes"),
                                "identity" => Js::str(id),
                                "landing" => Js::Obj(obj! { "recordId" => Js::str(id), "recordType" => Js::str("Note"), "fields" => Js::Obj(obj! { "Id" => Js::str(id), "Title" => title }) }),
                            })
                        });
                        // A comment on a note is an arrival on its `Comments`.
                        let comments = raw("comments").into_iter().map(|comment| {
                            let text = |key: &str| comment.get(key).cloned().unwrap_or(Js::Null);
                            let note = comment.get("note").and_then(Js::as_str).unwrap_or_default();
                            Js::Obj(obj! {
                                "edge" => Js::str("Comments"),
                                "key" => Js::str(format!("thread:{note}")),
                                "identity" => text("id"),
                                "landing" => Js::Obj(obj! { "recordType" => Js::str("Comment"), "fields" => Js::Obj(obj! { "Text" => text("Text") }) }),
                            })
                        });
                        let arrivals = raw("arrivals").into_iter().chain(notes).chain(comments).collect();
                        Ok(Js::Obj(obj! { "events" => Js::Arr(Vec::new()), "arrivals" => Js::Arr(arrivals) }))
                    }
                    other => Err(ModuleError::not_implemented(other)),
                }
            }
        }

        /// The inbox at `/inbox`, on a loopback port of its own thread.
        pub fn serve(inbox: Inbox) -> u16 {
            let (sent, port) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
                tokio::task::LocalSet::new().block_on(&runtime, async move {
                    let listener = Listener::bind(&Address::Tcp(([127, 0, 0, 1], 0).into())).await.unwrap();
                    sent.send(listener.address().parse::<u16>().unwrap()).unwrap();
                    Host::new().adapter(inbox).serve(listener).await.unwrap();
                });
            });
            port.recv().unwrap()
        }
    }

    /// A project whose `inbox` external takes signed webhooks, each delivery
    /// named by its `x-inbox-delivery` header, and whose one movement takes
    /// its notes; the inbox can be taken down.
    pub(crate) struct InboxProject {
        pub root: std::path::PathBuf,
        pub down: Arc<AtomicBool>,
        pub registrations: Arc<std::sync::Mutex<Vec<Js>>>,
        /// Run once, as the inbox is next asked `awaitKeys`.
        pub on_await_keys: inbox::OnAwaitKeys,
        /// The tenant each webhook call was told, in order.
        pub tenants: Arc<std::sync::Mutex<Vec<String>>>,
    }

    /// One connection of the inbox and a movement on its notes.
    pub(crate) const NOTED: &str = "import { inbox } from adapters\n\ni = connect inbox\n\nfunction noted(note: <i-[:Note]->>) {\n  return \"seen\"\n}\n\nlisten to i-[:Notes]-> fire noted\n";

    /// Two connections of the inbox, each under a credential of its own, and
    /// a movement on the notes of each; the install `inbox` serves both.
    pub(crate) const TWO_CONNECTIONS: &str = "import { inbox } from adapters\nimport { inbox_a, inbox_b } from credentials\n\na = connect inbox using inbox_a\nb = connect inbox using inbox_b\n\nfunction noted_a(note: <a-[:Note]->>) {\n  return \"a\"\n}\n\nfunction noted_b(note: <b-[:Note]->>) {\n  return \"b\"\n}\n\nlisten to a-[:Notes]-> fire noted_a\nlisten to b-[:Notes]-> fire noted_b\n";

    /// Their secrets: each connection's own webhook secret and token, and the install's.
    pub(crate) const TWO_CREDENTIALS: &str = "inbox:\n  module: inbox\n  webhook_secret: shared\ninbox_a:\n  external: inbox\n  webhook_secret: secret-a\n  token: a\ninbox_b:\n  external: inbox\n  webhook_secret: secret-b\n  token: b\n";

    impl InboxProject {
        fn new() -> InboxProject {
            InboxProject::with(NOTED, &format!("inbox:\n  external: inbox\n  webhook_secret: {SECRET}\n"), "")
        }

        /// The project with `movement` as its one movement file, `secrets`
        /// its secrets and `lf_yaml` appended to its lf.yaml.
        pub(crate) fn with(movement: &str, secrets: &str, lf_yaml: &str) -> InboxProject {
            InboxProject::made(movement, secrets, lf_yaml, None)
        }

        /// As `with`, its webhooks lapsing `lifetime_ms` after each
        /// registration or refresh.
        pub(crate) fn expiring(movement: &str, secrets: &str, lf_yaml: &str, lifetime_ms: i64) -> InboxProject {
            InboxProject::made(movement, secrets, lf_yaml, Some(lifetime_ms))
        }

        fn made(movement: &str, secrets: &str, lf_yaml: &str, expiring: Option<i64>) -> InboxProject {
            let down = Arc::new(AtomicBool::new(false));
            let registrations = Arc::new(std::sync::Mutex::new(Vec::new()));
            let on_await_keys = Arc::new(std::sync::Mutex::new(None));
            let tenants = Arc::new(std::sync::Mutex::new(Vec::new()));
            let port = inbox::serve(inbox::Inbox { down: down.clone(), registrations: registrations.clone(), expiring, on_await_keys: on_await_keys.clone(), tenants: tenants.clone() });
            let root = std::env::temp_dir().join(format!("lf-doors-inline-{}", uuid::Uuid::new_v4()));
            crate::init::run(&root, &mut Vec::new()).unwrap();
            std::fs::create_dir_all(root.join("externals/inbox")).unwrap();
            std::fs::write(
                root.join("externals/inbox/lf-external.yaml"),
                format!(
                    "name: inbox\nkind: adapter\nprotocol: 2\nurl: http://127.0.0.1:{port}/inbox\nwebhook:\n  signature: hmac-sha256\n  secretField: webhook_secret\n  deliveryIdHeader: X-Inbox-Delivery\n"
                ),
            )
            .unwrap();
            std::fs::write(root.join("movements/noted.mvt"), movement).unwrap();
            let lf = root.join("lf.yaml");
            std::fs::write(&lf, format!("{}{lf_yaml}", std::fs::read_to_string(&lf).unwrap())).unwrap();
            let secrets_file = root.join(".lf/secrets.yaml");
            std::fs::write(&secrets_file, secrets).unwrap();
            std::fs::set_permissions(&secrets_file, std::os::unix::fs::PermissionsExt::from_mode(0o600)).unwrap();
            InboxProject { root, down, registrations, on_await_keys, tenants }
        }

        pub(crate) async fn session(&self) -> Session {
            self.session_on(&StoreSpec::Sqlite(self.root.join(".lf/state.db"))).await
        }

        pub(crate) async fn session_on(&self, store: &StoreSpec) -> Session {
            let project = crate::project::load_project(&self.root).unwrap();
            crate::runs::open_session(project, &crate::runs::Opening { ephemeral: false, store, role: crate::runs::Role::Serve, routes_listens: false }).await.unwrap()
        }
    }

    impl Drop for InboxProject {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.root).ok();
        }
    }

    /// The signed headers of one delivery to the inbox, under `id`.
    pub(crate) fn signed(body: &[u8], id: &str) -> Vec<(String, String)> {
        signed_with(SECRET, body, id)
    }

    fn signed_with(secret: &str, body: &[u8], id: &str) -> Vec<(String, String)> {
        let mut mac = <hmac::Hmac<sha2::Sha256> as hmac::KeyInit>::new_from_slice(secret.as_bytes()).unwrap();
        hmac::Mac::update(&mut mac, body);
        let signature: String = hmac::Mac::finalize(mac).into_bytes().iter().map(|b| format!("{b:02x}")).collect();
        vec![("x-listen-fire-signature".into(), signature), ("x-inbox-delivery".into(), id.into())]
    }

    /// One delivery through `/hooks/inbox`, its events run inside the request.
    async fn hook(session: &Session, body: &[u8], id: &str) -> (Answer, Fired) {
        let headers = signed(body, id);
        let delivery = Delivery { provider: "inbox", subscription_id: "inbox", raw_body: body, headers: &headers, method: "POST", path: "/hooks/inbox", query: "", source: DeliverySource::Hook };
        deliver_inline(session, delivery, &|| {}).await
    }

    fn kept(session: &Session) -> Vec<crate::store::DeliveryRow> {
        session.store.deliveries(&DeliveryQuery { subscription_id: None, since: None, limit: 10 }).unwrap()
    }

    pub(crate) fn in_local<F: std::future::Future>(future: F) -> F::Output {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        tokio::task::LocalSet::new().block_on(&runtime, future)
    }

    const NOTE: &[u8] = br#"{"notes":[{"id":"n-1","Title":"hello"}]}"#;

    /// The request is kept with its delivery as received, for a replay: its
    /// body and the headers its module reads, never its signature.
    #[test]
    fn a_delivery_keeps_the_request_it_was_received_as_without_its_signature() {
        let project = InboxProject::new();
        in_local(async {
            let session = project.session().await;
            assert_eq!(hook(&session, NOTE, "d-1").await.0.status, 200);
            let receipt = &kept(&session)[0];
            assert_eq!(receipt.request, None, "a listing never carries it");
            let request = session.store.delivery(&receipt.id).unwrap().unwrap().request.unwrap();
            let captured = crate::inbound::Captured::read(&request).unwrap();
            assert_eq!(captured.body, NOTE);
            assert_eq!((captured.method.as_str(), captured.path.as_str()), ("POST", "/hooks/inbox"));
            assert_eq!(captured.headers, [("x-inbox-delivery".to_string(), "d-1".to_string())], "the delivery id its module's door reads; not the signature");
            let shown = crate::lfjson::delivery_show_doc(&session.store.delivery(&receipt.id).unwrap().unwrap(), false);
            assert_eq!(shown.get("delivery").and_then(|d| d.get("request")), None, "not shown unless asked for");
            assert_eq!(shown.get("delivery").and_then(|d| d.get("requestKept")), Some(&Js::Bool(true)));
        });
    }

    /// A delivery whose run's wait the module cannot key fails before
    /// anything of it is kept: the sender's retry, under the same id, is a
    /// delivery of its own and runs.
    #[test]
    fn a_failed_inline_delivery_lets_the_retry_in() {
        let project = InboxProject::with(AWAITS_A_COMMENT, &format!("inbox:\n  external: inbox\n  webhook_secret: {SECRET}\n"), "");
        in_local(async {
            let session = project.session().await;
            project.down.store(true, Ordering::SeqCst);
            let (answer, fired) = hook(&session, NOTE, "d-1").await;
            assert_eq!((answer.status, answer.body.to_json()), (500, r#"{"error":"internal"}"#.to_string()));
            assert!(fired.outcomes.is_empty());
            assert!(kept(&session).is_empty(), "nothing of the failed delivery was kept, its id with it");

            project.down.store(false, Ordering::SeqCst);
            let (answer, fired) = hook(&session, NOTE, "d-1").await;
            assert_eq!((answer.status, answer.body.to_json()), (200, r#"{"ok":true,"eventsProcessed":1}"#.to_string()));
            assert_eq!(fired.outcomes.len(), 1);
            let [retry] = kept(&session).try_into().unwrap();
            assert_eq!((retry.inline, retry.source, retry.external_id.as_deref()), (true, DeliverySource::Hook, Some("d-1")));
            assert_eq!(retry.runs.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), [fired.outcomes[0].run_id.as_str()]);
            let run = session.store.run(&fired.outcomes[0].run_id).unwrap().unwrap();
            assert_eq!(run.delivery_id.as_deref(), Some(retry.id.as_str()), "the run names its delivery");

            // A third send is the retry's duplicate: acked, and it runs nothing.
            let (answer, fired) = hook(&session, NOTE, "d-1").await;
            assert_eq!((answer.status, answer.body.to_json()), (200, r#"{"ok":true,"duplicate":true,"eventsProcessed":0}"#.to_string()));
            assert!(fired.outcomes.is_empty());
            assert_eq!(fired.redelivered, ["delivery d-1 was kept before: it runs nothing"]);
            assert_eq!(kept(&session).len(), 1);
        });
    }

    /// One delivery of a note of its own to `subscription`'s door, signed
    /// with `secret`, its arrivals run inside the request: the movements it ran.
    async fn movements_run_by(session: &Session, subscription: &str, secret: &str, id: &str) -> Vec<String> {
        let body = format!(r#"{{"notes":[{{"id":"n-{id}","Title":"hello"}}]}}"#);
        let headers = signed_with(secret, body.as_bytes(), id);
        let delivery = Delivery { provider: "inbox", subscription_id: subscription, raw_body: body.as_bytes(), headers: &headers, method: "POST", path: "", query: "", source: DeliverySource::Hook };
        let (answer, fired) = deliver_inline(session, delivery, &|| {}).await;
        assert_eq!(answer.status, 200, "{}", answer.body.to_json());
        let mut movements: Vec<String> = fired.outcomes.into_iter().map(|o| o.movement).collect();
        movements.sort();
        movements
    }

    #[test]
    fn a_delivery_fires_only_the_listens_of_the_connection_it_came_for() {
        let project = InboxProject::with(TWO_CONNECTIONS, TWO_CREDENTIALS, "");
        in_local(async {
            let session = project.session().await;
            assert_eq!(movements_run_by(&session, "inbox_a", "secret-a", "d-1").await, ["noted_a"]);
            assert_eq!(movements_run_by(&session, "inbox_b", "secret-b", "d-2").await, ["noted_b"]);
            // The install serves every connection: its door's delivery names
            // none, and reaches each (the platform's shared bot).
            assert_eq!(movements_run_by(&session, "inbox", "shared", "d-3").await, ["noted_a", "noted_b"]);
        });
    }

    #[test]
    fn a_connection_s_door_without_a_secret_of_its_own_verifies_with_the_install_s() {
        let secrets = "inbox:\n  module: inbox\n  webhook_secret: shared\ninbox_a:\n  external: inbox\n  token: a\ninbox_b:\n  external: inbox\n  webhook_secret: secret-b\n  token: b\n";
        let project = InboxProject::with(TWO_CONNECTIONS, secrets, "");
        in_local(async {
            let session = project.session().await;
            let status = |subscription: &'static str, secret: &'static str, id: &'static str| {
                let session = &session;
                async move {
                    let headers = signed_with(secret, NOTE, id);
                    let delivery = Delivery { provider: "inbox", subscription_id: subscription, raw_body: NOTE, headers: &headers, method: "POST", path: "", query: "", source: DeliverySource::Hook };
                    deliver_inline(session, delivery, &|| {}).await.0.status
                }
            };
            assert_eq!(status("inbox_a", "secret-a", "d-1").await, 401, "a secret the credential never held");
            assert_eq!(movements_run_by(&session, "inbox_a", "shared", "d-2").await, ["noted_a"]);
            // A credential's own secret is still the one its door verifies with.
            assert_eq!(status("inbox_b", "shared", "d-3").await, 401);
            assert_eq!(movements_run_by(&session, "inbox_b", "secret-b", "d-4").await, ["noted_b"]);
        });
    }

    /// A queued delivery runs its connection's listens. A row queued before
    /// 0.13 with an event runs nothing: an event fires no listen any more.
    #[test]
    fn a_queued_delivery_runs_its_connections_listens_and_an_older_event_row_runs_nothing() {
        let project = InboxProject::with(TWO_CONNECTIONS, TWO_CREDENTIALS, "");
        in_local(async {
            let session = project.session().await;
            let headers = signed_with("secret-b", NOTE, "d-1");
            let delivery = Delivery { provider: "inbox", subscription_id: "inbox_b", raw_body: NOTE, headers: &headers, method: "POST", path: "", query: "", source: DeliverySource::Webhook };
            let doors = LfDoors::of_session(&session, EventSink::Queue, &|| {});
            assert_eq!(answer_delivery(&doors, delivery).await.status, 200);
            drop(doors);
            let drained = || async {
                crate::drain::drain(&session, &crate::drain::DrainOptions { until_idle: true, max_seconds: None }, &mut Vec::new()).await.unwrap();
                let mut movements: Vec<String> = session.store.runs(10).unwrap().into_iter().map(|r| r.movement).collect();
                movements.sort();
                movements
            };
            assert_eq!(drained().await, ["noted_b"]);

            let event = Js::parse(br#"{"payload":{"id":"n-2"},"externalId":"n-2","eventType":"note.created","recordType":"Note"}"#).unwrap();
            let older = Js::Obj(obj! { "external" => Js::str("inbox"), "event" => event });
            session.store.enqueue("fire_event", "fire_event:older", &older, None, None).unwrap();
            assert_eq!(drained().await, ["noted_b"]);
            let far = iso(30 * 86_400_000);
            let due = crate::store::ClaimDue { limit: 10, lease_ms: 60_000, due_by: Some(&far), kinds: None };
            assert!(session.store.claim_due(&due).unwrap().is_empty(), "the older row is completed");
        });
    }

    /// The doors over `store` for one push external, `acme`, whose install
    /// presents `Bearer t0k`, its deliveries queued.
    fn push_doors(store: &Store) -> LfDoors<'_, NoReader> {
        let fields = std::collections::BTreeMap::from([("token".to_string(), "t0k".to_string())]);
        let install = Credential { name: "acme".into(), external: "acme".into(), binding: Binding::Install, fields, origin: Default::default() };
        LfDoors {
            store,
            served: vec![Served { external: "acme".into(), inbound: None, push_field: Some("token".into()), resend_window_ms: crate::externals::DEFAULT_RESEND_WINDOW_MS }],
            installs: std::borrow::Cow::Owned(vec![install]),
            reader: NoReader,
            sink: EventSink::Queue,
            notify: &|| {},
            listens: Vec::new(),
            replaying: false,
        }
    }

    /// A push external reads no deliveries.
    pub(crate) struct NoReader;

    impl Reader for NoReader {


        async fn await_keys(&self, _: &str, _: Option<&Credential>, _: &str, _: Js) -> Result<Option<Js>, String> {
            Ok(None)
        }
        fn reads_deliveries(&self, _external: &str) -> bool {
            false
        }
        async fn preprocess(&self, _: &str, _: &Credential, _: &Js, _: Option<&Js>) -> Result<Extraction, Unanswered> {
            Err(Unanswered::Refused("no deliveries".into()))
        }
        async fn check_inbound(&self, _: &str, _: &Credential, _: &Js, _: bool, _: Option<&str>, _: Option<&Js>) -> Result<Js, Unanswered> {
            Err(Unanswered::Refused("no deliveries".into()))
        }
    }

    fn state_file() -> (std::path::PathBuf, Store) {
        let dir = std::env::temp_dir().join(format!("lf-doors-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let store = Store::open(&dir.join("state.db")).unwrap();
        (dir, store)
    }

    /// A run `run-1` parked on its wait for `key`'s `Comments`: the wait's id.
    fn parked_on(store: &Store, key: &str) -> String {
        use crate::store::{Park, ParkKind, RunStart};
        store.start_run(&RunStart { id: "run-1", file: "f", movement: "m", started_at: &iso(0), input: "{}", delivery_id: None, team_id: None, fired_by: None }).unwrap();
        let since = store.arrival_mark().unwrap();
        let open = crate::waits::OpenWait { run_id: "run-1", team_id: LOCAL_TENANT, adapter_type: "acme", edge: "Comments", key: Some(key), record_id: None, since };
        let wait = store.open_wait(&open).unwrap();
        store.commit_park(&Park { run_id: "run-1", address: "s1", state: &Js::Null, fence: None, kind: ParkKind::Wait { wait_id: &wait } }).unwrap();
        wait
    }

    fn queued(store: &Store) -> Vec<(String, String)> {
        let due = crate::store::ClaimDue { limit: 100, lease_ms: 60_000, due_by: None, kinds: None };
        store.claim_due(&due).unwrap().into_iter().map(|row| (row.kind, row.payload.to_json())).collect()
    }

    async fn wake(doors: &LfDoors<'_, NoReader>, body: &str) -> Answer {
        let headers = vec![("authorization".to_string(), "Bearer t0k".to_string())];
        crate::inbound::answer_push(doors, crate::inbound::Push::Wake, "acme", &headers, body.as_bytes()).await
    }

    #[test]
    fn the_emit_door_refuses_by_name_once_authenticated_and_keeps_nothing() {
        let (dir, store) = state_file();
        in_local(async {
            let doors = push_doors(&store);
            let emit = |token: &'static str| {
                let headers = vec![("authorization".to_string(), format!("Bearer {token}"))];
                let doors = &doors;
                async move { crate::inbound::answer_push(doors, crate::inbound::Push::Emit, "acme", &headers, br#"{"events":[{"payload":{"n":1}}]}"#).await }
            };
            let refused = emit("t0k").await;
            assert_eq!(refused.status, 410);
            assert_eq!(refused.body.get("error").and_then(Js::as_str), Some("emit_retired"));
            let message = refused.body.get("message").and_then(Js::as_str).unwrap_or_default().to_string();
            assert!(message.contains("0.13") && message.contains("traversal") && message.contains("wake") && message.contains("adapter-protocol.md"), "{message}");
            assert_eq!(emit("wrong").await.status, 401, "an unauthenticated caller is told nothing about the door");
        });
        assert_eq!(queued(&store), [], "a refused emit queues nothing");
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn the_wake_door_logs_arrivals_and_queues_a_wake_per_parked_wait() {
        let (dir, store) = state_file();
        let wait = parked_on(&store, "thread:c1");
        in_local(async {
            let doors = push_doors(&store);
            let answer = wake(&doors, r#"{"arrivals":[{"edge":"Comments","key":"thread:c1","identity":"k1","landing":{"fields":{"Text":"hi"}}},{"edge":"Comments","key":"thread:c9","identity":"k2","landing":{"fields":{}}}]}"#).await;
            assert_eq!((answer.status, answer.body.to_json()), (202, r#"{"accepted":2}"#.to_string()));
        });
        assert_eq!(queued(&store), [("wake_await".to_string(), format!(r#"{{"waitId":"{wait}","runId":"run-1","address":"s1"}}"#))]);
        let landed = store.wait_arrivals(&wait).unwrap().arrivals;
        assert_eq!(landed.iter().map(|a| (a.identity.as_str(), a.landing.to_json())).collect::<Vec<_>>(), [("k1", r#"{"fields":{"Text":"hi"}}"#.to_string())]);
        std::fs::remove_dir_all(dir).ok();
    }

    /// A module that reads every delivery as the arrivals it holds.
    struct ArrivalsReader(Vec<ArrivalIn>);

    impl Reader for ArrivalsReader {


        async fn await_keys(&self, _: &str, _: Option<&Credential>, _: &str, _: Js) -> Result<Option<Js>, String> {
            Ok(None)
        }
        fn reads_deliveries(&self, _external: &str) -> bool {
            true
        }
        async fn preprocess(&self, _: &str, _: &Credential, _: &Js, _: Option<&Js>) -> Result<Extraction, Unanswered> {
            Ok(Extraction { events: Vec::new(), arrivals: self.0.clone(), checkpoint: None })
        }
        async fn check_inbound(&self, _: &str, _: &Credential, _: &Js, _: bool, _: Option<&str>, _: Option<&Js>) -> Result<Js, Unanswered> {
            Err(Unanswered::Refused("checks no inbound".into()))
        }
    }

    /// A note that names no board, delivered through the webhook listen-fire
    /// holds for one board's notes, is logged for the waits under that board,
    /// as a poll made for the board logs it; one naming its board keeps it.
    #[test]
    fn an_arrival_through_a_webhook_for_one_head_that_names_none_is_logged_under_that_head() {
        let (dir, store) = state_file();
        let wait = parked_on(&store, "b1");
        let note = |id: &str, key: Option<&str>| ArrivalIn {
            edge: "Comments".into(),
            key: key.map(str::to_string),
            identity: Some(id.into()),
            version: None,
            landing: Some(Js::parse(br#"{"fields":{"Text":"hi"}}"#).unwrap()),
            gone: false,
            parents: Vec::new(),
            about: None,
            not_for: None,
            taken_applied: false,
            occurred_at: None,
        };
        let webhooks = r#"{"edge-b1":{"edge":"Comments","scope":"b1","secret":"s3cret"},"edge-b9":{"edge":"Comments","scope":"b9","secret":"s3cret"}}"#;
        let fields = std::collections::BTreeMap::from([("edge_subscriptions".to_string(), webhooks.to_string())]);
        let credential = Credential { name: "acme_a".into(), external: "acme".into(), binding: Binding::Credential("acme".into()), fields, origin: Default::default() };
        let declaration = Declaration { provider_key: "acme".into(), scheme: Scheme::Remote, signature_headers: Vec::new(), intercepts: Vec::new(), secret_from_provider: false, delivery_id_header: None, capture_headers: Vec::new(), redact_fields: Vec::new() };
        let doors = LfDoors {
            store: &store,
            served: vec![Served { external: "acme".into(), inbound: Some(InboundSetup { declaration, secret_field: DEFAULT_WEBHOOK_SECRET_FIELD.into() }), push_field: None, resend_window_ms: crate::externals::DEFAULT_RESEND_WINDOW_MS }],
            installs: std::borrow::Cow::Owned(vec![credential]),
            reader: ArrivalsReader(vec![note("k1", None), note("k2", Some("b9"))]),
            sink: EventSink::Queue,
            notify: &|| {},
            listens: Vec::new(),
            replaying: false,
        };
        in_local(async {
            let body = br#"{}"#;
            let headers = signed_with("s3cret", body, "d-1");
            let delivery = Delivery { provider: "acme", subscription_id: "acme_a/edge-b1", raw_body: body, headers: &headers, method: "POST", path: "", query: "", source: DeliverySource::Webhook };
            let answer = answer_delivery(&doors, delivery).await;
            assert_eq!(answer.status, 200, "{}", answer.body.to_json());
        });
        let landed = store.wait_arrivals(&wait).unwrap().arrivals;
        assert_eq!(landed.iter().map(|a| a.identity.as_str()).collect::<Vec<_>>(), ["k1"], "the note naming no board is the board's; the one naming b9 is b9's");
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn an_arrival_without_identity_is_refused_by_name() {
        let (dir, store) = state_file();
        in_local(async {
            let doors = push_doors(&store);
            let answer = wake(&doors, r#"{"arrivals":[{"edge":"Comments","key":"thread:c1","landing":{"fields":{}}}]}"#).await;
            assert_eq!(
                (answer.status, answer.body.to_json()),
                (400, r#"{"error":"bad_request","issues":[{"path":"arrivals","message":"arrival 0 on 'Comments' has no identity"}]}"#.to_string())
            );
            assert_eq!(wake(&doors, r#"{"arrivals":[]}"#).await.status, 400);
        });
        assert_eq!(store.arrival_mark().unwrap(), 0, "nothing was logged");
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn the_wake_door_refuses_keys_naming_adapter_protocol_2_5() {
        let (dir, store) = state_file();
        let wait = parked_on(&store, "thread:c1");
        in_local(async {
            let doors = push_doors(&store);
            for body in [r#"{"keys":["thread:c1"]}"#, r#"{"keys":["thread:c1"],"arrivals":[{"edge":"Comments","key":"thread:c1","identity":"k1","landing":{"fields":{}}}]}"#] {
                let answer = wake(&doors, body).await;
                assert_eq!(answer.status, 400);
                let issue = answer.body.get("issues").and_then(Js::as_array).and_then(|issues| issues.first()).cloned().unwrap_or(Js::Null);
                assert_eq!(issue.get("path").and_then(Js::as_str), Some("keys"));
                assert!(issue.get("message").and_then(Js::as_str).is_some_and(|m| m.contains("adapter protocol 2.5") && m.contains("`arrivals`")), "{issue:?}");
            }
        });
        // Refused whole: nothing logged, nothing woken.
        assert_eq!(store.wait_arrivals(&wait).unwrap().arrivals.len(), 0);
        assert!(queued(&store).is_empty());
        std::fs::remove_dir_all(dir).ok();
    }

    const NOTE_AND_COMMENT: &[u8] = br#"{"notes":[{"id":"n-1","Title":"hello"}],"comments":[{"note":"n-0","id":"k1","Text":"hi"}]}"#;

    /// One delivery of `body` to the inbox's door, its events queued.
    async fn queue_delivery(session: &Session, body: &[u8], id: &str) -> Answer {
        let headers = signed(body, id);
        let delivery = Delivery { provider: "inbox", subscription_id: "inbox", raw_body: body, headers: &headers, method: "POST", path: "", query: "", source: DeliverySource::Webhook };
        let doors = LfDoors::of_session(session, EventSink::Queue, &|| {});
        answer_delivery(&doors, delivery).await
    }

    #[test]
    fn a_delivery_asks_arrivals_and_logs_them() {
        let project = InboxProject::new();
        in_local(async {
            let session = project.session().await;
            use crate::store::RunStart;
            session.store.start_run(&RunStart { id: "run-1", file: "f", movement: "m", started_at: &iso(0), input: "{}", delivery_id: None, team_id: None, fired_by: None }).unwrap();
            let open = crate::waits::OpenWait { run_id: "run-1", team_id: LOCAL_TENANT, adapter_type: "inbox", edge: "Comments", key: Some("thread:n-0"), record_id: None, since: 0 };
            let wait = session.store.open_wait(&open).unwrap();
            assert_eq!(queue_delivery(&session, br#"{"notes":[],"comments":[{"note":"n-0","id":"k1","Text":"hi"}]}"#, "d-1").await.status, 200);
            let landed = session.store.wait_arrivals(&wait).unwrap().arrivals;
            assert_eq!(
                landed.iter().map(|a| (a.identity.as_str(), a.landing.to_json())).collect::<Vec<_>>(),
                [("k1", r#"{"recordType":"Comment","fields":{"Text":"hi"}}"#.to_string())],
                "a delivery with no events is kept for its arrivals"
            );
        });
    }

    #[test]
    fn a_delivery_keeps_the_arrival_mark_on_its_fire_row() {
        let project = InboxProject::new();
        in_local(async {
            let session = project.session().await;
            let earlier = NewArrival { edge: "Comments".into(), key: "thread:n-9".into(), identity: Some("k0".into()), version: None, landing: None, gone: false };
            session.store.log_now(LOCAL_TENANT, "inbox", &[earlier]).unwrap();
            let before = session.store.arrival_mark().unwrap();
            assert_eq!(queue_delivery(&session, NOTE_AND_COMMENT, "d-1").await.status, 200);
            let mark = session.store.arrival_mark().unwrap();
            assert_eq!(mark, before + 1, "the delivery's comment was logged");
            let due = crate::store::ClaimDue { limit: 10, lease_ms: 60_000, due_by: None, kinds: None };
            let rows = session.store.claim_due(&due).unwrap();
            let fired: Vec<Option<&Js>> = rows.iter().filter(|r| r.kind == "fire_event").map(|r| r.payload.get("arrivalMark")).collect();
            // The run reads the delivery's other arrivals: one of them may
            // answer it (its trigger's own is noted on its waits).
            assert_eq!(fired, [Some(&Js::Num(before.into()))], "the mark is taken before the delivery's own arrivals are logged");
        });
    }

    /// A note's movement that waits for the next comment on it.
    const AWAITS_A_COMMENT: &str = "import { inbox } from adapters\n\ni = connect inbox\n\nfunction noted(note: <i-[:Note]->>) {\n  c = await new note-[:Comments]->\n  return c.Text\n}\n\nlisten to i-[:Notes]-> fire noted\n";

    /// An inline delivery's runs read their trigger's waits from the mark
    /// taken before its arrivals are kept: the delivery's comment on n-1, an
    /// item of the same batch and not n-1's run's trigger, answers it; n-2's
    /// run, whose note no comment came for, parks.
    #[test]
    fn an_inline_delivery_s_runs_wait_from_the_mark_taken_before_its_own_arrivals() {
        let project = InboxProject::with(AWAITS_A_COMMENT, &format!("inbox:\n  external: inbox\n  webhook_secret: {SECRET}\n"), "");
        in_local(async {
            let session = project.session().await;
            let body = br#"{"notes":[{"id":"n-1","Title":"one"},{"id":"n-2","Title":"two"}],"comments":[{"note":"n-1","id":"k1","Text":"own"}]}"#;
            let (answer, fired) = hook(&session, body, "d-1").await;
            assert_eq!(answer.status, 200, "{}", answer.body.to_json());
            let statuses: Vec<&str> = fired.outcomes.iter().map(|o| o.status.as_str()).collect();
            assert_eq!(statuses, ["completed", "parked"], "{:?}", fired.outcomes.iter().map(|o| &o.error).collect::<Vec<_>>());
        });
    }

    /// A note deleted before its run's wait opens (`awaitKeys` answers
    /// `gone`): the wait opens without a key, the run parks on it, and the
    /// store says it is stranded there.
    #[test]
    fn a_wait_on_a_record_already_gone_parks_its_run_stranded() {
        let project = InboxProject::with(AWAITS_A_COMMENT, &format!("inbox:\n  external: inbox\n  webhook_secret: {SECRET}\n"), "");
        in_local(async {
            let session = project.session().await;
            let (answer, fired) = hook(&session, br#"{"notes":[{"id":"gone-1","Title":"one"}]}"#, "d-1").await;
            assert_eq!(answer.status, 200, "{}", answer.body.to_json());
            let [outcome] = fired.outcomes.as_slice() else { panic!("{:?}", fired.outcomes.len()) };
            assert_eq!(outcome.status, "parked", "{:?}", outcome.error);
            let stranded = session.store.stranded_waits(&crate::waits::StrandedOf::Run(&outcome.run_id)).unwrap();
            let shown: Vec<(&str, &str, Option<&str>, bool)> = stranded.iter().map(|w| (w.adapter_type.as_str(), w.edge.as_str(), w.key.as_deref(), w.parked)).collect();
            assert_eq!(shown, [("inbox", "Comments", None, true)]);
            let run = session.store.run(&outcome.run_id).unwrap().unwrap();
            assert!(crate::lfjson::is_stranded(&*session.store, &run).unwrap());
            let shown = crate::lfjson::run_show_doc(&*session.store, &outcome.run_id).unwrap();
            let says: Vec<&str> = shown.get("run").and_then(|r| r.get("stranded")).and_then(Js::as_array).unwrap().iter().filter_map(|w| w.get("says").and_then(Js::as_str)).collect();
            assert_eq!(says, ["waiting on Comments of inbox — its record was deleted before the wait opened, so nothing will arrive; a race with a sleep is the way out"]);
        });
    }

    /// Run `run`'s wait on `key`'s `Comments` from `since`, parked at `s1`.
    fn park_wait(store: &dyn RunHostStore, run: &str, key: &str, since: i64) -> String {
        use crate::store::{Park, ParkKind, RunStart};
        store.start_run(&RunStart { id: run, file: "f", movement: "m", started_at: &iso(0), input: "{}", delivery_id: None, team_id: None, fired_by: None }).unwrap();
        let wait = store.open_wait(&crate::waits::OpenWait { run_id: run, team_id: LOCAL_TENANT, adapter_type: "inbox", edge: "Comments", key: Some(key), record_id: None, since }).unwrap();
        store.commit_park(&Park { run_id: run, address: "s1", state: &Js::Null, fence: None, kind: ParkKind::Wait { wait_id: &wait } }).unwrap();
        wait
    }

    #[test]
    fn a_redelivery_logs_nothing_again_and_wakes_nothing() {
        let project = InboxProject::new();
        in_local(async {
            let session = project.session().await;
            let first = park_wait(&*session.store, "run-1", "thread:n-0", 0);

            // The first delivery logs its comment and wakes the parked wait;
            // the wake is listed with the events.
            let listed = RefCell::new(Vec::new());
            let headers = signed(NOTE_AND_COMMENT, "d-1");
            let delivery = Delivery { provider: "inbox", subscription_id: "inbox", raw_body: NOTE_AND_COMMENT, headers: &headers, method: "POST", path: "", query: "", source: DeliverySource::Webhook };
            let doors = LfDoors::of_session(&session, EventSink::Listed(&listed), &|| {});
            assert_eq!(answer_delivery(&doors, delivery).await.status, 200);
            drop(doors);
            let kinds: Vec<String> = listed.borrow().iter().map(|row| row.get("kind").and_then(Js::as_str).unwrap_or_default().to_string()).collect();
            assert_eq!(kinds, ["fire_event", "wake_await"]);
            let due = crate::store::ClaimDue { limit: 10, lease_ms: 60_000, due_by: None, kinds: None };
            let woken: Vec<String> = session.store.claim_due(&due).unwrap().into_iter().filter(|r| r.kind == "wake_await").map(|r| r.payload.to_json()).collect();
            assert_eq!(woken, [format!(r#"{{"waitId":"{first}","runId":"run-1","address":"s1"}}"#)]);

            // A wait opened after it, then the same delivery again: a duplicate.
            let mark = session.store.arrival_mark().unwrap();
            let later = park_wait(&*session.store, "run-2", "thread:n-0", mark);
            let again = queue_delivery(&session, NOTE_AND_COMMENT, "d-1").await;
            assert_eq!((again.status, again.body.to_json()), (200, r#"{"ok":true,"duplicate":true,"eventsProcessed":0}"#.to_string()));
            assert_eq!(session.store.arrival_mark().unwrap(), mark, "nothing logged again");
            assert!(session.store.wait_arrivals(&later).unwrap().arrivals.is_empty(), "the re-sent comment is not the later wait's");
            assert!(session.store.claim_due(&due).unwrap().is_empty(), "nothing woken, nothing queued");
        });
    }

    /// A note's run races a comment on the note against an hour's sleep,
    /// and returns what each arm settled with.
    const RACES_A_COMMENT: &str = "import { inbox } from adapters\n\ni = connect inbox\n\nfunction noted(note: <i-[:Note]->>) {\n  r = race(\n    () => {\n      c = await new note-[:Comments]->\n      return c.Text\n    },\n    () => {\n      await sleep(1h)\n      return \"slept\"\n    },\n  )\n  return \"${coalesce(r[0], \"-\")}/${coalesce(r[1], \"-\")}\"\n}\n\nlisten to i-[:Notes]-> fire noted\n";

    /// The one run's id, and its leaves as `(address, reason, status)`.
    fn the_run(session: &Session) -> (String, Vec<(String, String, String)>) {
        let runs = session.store.runs(10).unwrap();
        assert_eq!(runs.len(), 1);
        let leaves = session.store.leaves(&runs[0].id, false, None, None).unwrap().into_iter().map(|l| (l.address, l.reason, l.status)).collect();
        (runs[0].id.clone(), leaves)
    }

    /// A `wake_await` row for the run's wait on n-1's comments: a retry of
    /// a wake whose worker died (logging the comment queued the first).
    fn wake_the_comment_wait(session: &Session, run: &str, address: &str) {
        let wait = session
            .store
            .open_wait(&crate::waits::OpenWait { run_id: run, team_id: LOCAL_TENANT, adapter_type: "inbox", edge: "Comments", key: Some("thread:n-1"), record_id: None, since: 0 })
            .unwrap();
        let row = crate::waits::wake_row(LOCAL_TENANT, &crate::waits::WaitWake { run_id: run.into(), wait_id: wait, address: address.into() });
        session.store.enqueue(&row.kind, &row.key, &row.payload, None, row.team_id.as_deref()).unwrap();
    }

    async fn drained(session: &Session) {
        crate::drain::drain(session, &crate::drain::DrainOptions { until_idle: true, max_seconds: None }, &mut Vec::new()).await.unwrap();
    }

    /// A note's run off the inbox's pushed `Notes`, waiting for the next
    /// comment on its note.
    const NOTES_AWAIT_A_COMMENT: &str = "import { inbox } from adapters\n\ni = connect inbox\n\nfunction noted(note: <i-[:Note]->>) {\n  c = await new note-[:Comments]->\n  return c.Text\n}\n\nlisten to i-[:Notes]-> fire noted\n";

    /// One note landing on the pushed `Notes`, as a delivery's body.
    fn landed_note(id: &str) -> String {
        format!(r#"{{"arrivals":[{{"edge":"Notes","identity":"{id}","landing":{{"recordId":"{id}","recordType":"Note","fields":{{"Id":"{id}","Title":"x"}}}}}}]}}"#)
    }

    /// The queued `fire_event` rows, claimed: what a worker would take.
    fn claimed_fire_rows(session: &Session) -> Vec<Js> {
        let due = crate::store::ClaimDue { limit: 10, lease_ms: 60_000, due_by: None, kinds: None };
        session.store.claim_due(&due).unwrap().into_iter().filter(|r| r.kind == "fire_event").map(|r| r.payload).collect()
    }

    /// A fired run's first entry carries the mark taken at its fire, so its
    /// argument waits count from there: a comment logged after the fire,
    /// before a worker started the fired run, answers its `await new` with
    /// no park.
    #[test]
    fn a_fired_run_waits_from_the_mark_taken_at_its_fire() {
        let source = "import { inbox } from adapters\n\ni = connect inbox\n\nfunction noted(note: <i-[:Note]->>) {\n  c = await new note-[:Comments]->\n  return c.Text\n}\n\nfunction landed(note: <i-[:Note]->>) {\n  fire noted(note)\n}\n\nlisten to i-[:Notes]-> fire landed\n";
        let project = InboxProject::with(source, &format!("inbox:\n  external: inbox\n  webhook_secret: {SECRET}\n"), "");
        in_local(async {
            let session = project.session().await;
            assert_eq!(queue_delivery(&session, landed_note("n-1").as_bytes(), "d-1").await.status, 200);
            let [row] = claimed_fire_rows(&session).try_into().unwrap();
            let [landed] = session.work_row("fire_event", &row).await.unwrap().try_into().unwrap_or_else(|_| panic!("one run"));
            assert_eq!(landed.status, "completed", "{:?}", landed.error);
            let [child] = session.store.runs_fired_by(&landed.run_id).unwrap().try_into().unwrap();
            let facts = Js::parse(session.store.run(&child).unwrap().unwrap().input.as_bytes()).unwrap();
            let mark = facts.get("firedBy").and_then(|by| by.get("mark")).and_then(|m| match m {
                Js::Num(n) => n.as_i64(),
                _ => None,
            });
            assert_eq!(mark, Some(session.store.arrival_mark().unwrap()), "{}", facts.to_json());

            let comment = NewArrival { edge: "Comments".into(), key: "thread:n-1".into(), identity: Some("k1".into()), version: None, landing: Some(Js::parse(br#"{"fields":{"Text":"between"}}"#).unwrap()), gone: false };
            session.store.log_now(LOCAL_TENANT, "inbox", &[comment]).unwrap();
            // The row's own work, as a worker runs it: a drain sweeps the
            // arrival log first, and the sweep does not yet keep what a fired
            // run still waiting for its row will read.
            let due = crate::store::ClaimDue { limit: 10, lease_ms: 60_000, due_by: None, kinds: None };
            let [fired] = session.store.claim_due(&due).unwrap().into_iter().filter(|r| r.kind == crate::store::FIRED_RUN_WORK_KIND).collect::<Vec<_>>().try_into().unwrap_or_else(|_| panic!("one fired_run row"));
            session.work_row(crate::store::FIRED_RUN_WORK_KIND, &fired.payload).await.unwrap();
            let row = session.store.run(&child).unwrap().unwrap();
            assert_eq!(row.status, "completed", "{:?}", row.outcome);
            assert!(row.outcome.as_deref().unwrap_or_default().contains(r#""between""#), "{:?}", row.outcome);
        });
    }

    /// A worker ran a delivery's arrivals row, its run parked, and the
    /// worker died before the row was done: the row's retry finds the run
    /// it minted started, leaves it as it is, and the run's comment wakes
    /// it.
    #[test]
    fn a_retried_arrivals_row_leaves_the_run_its_earlier_attempt_started_to_its_wait() {
        let project = InboxProject::with(NOTES_AWAIT_A_COMMENT, &format!("inbox:\n  external: inbox\n  webhook_secret: {SECRET}\n"), "");
        in_local(async {
            let session = project.session().await;
            assert_eq!(queue_delivery(&session, landed_note("n-1").as_bytes(), "d-1").await.status, 200);
            let [row] = claimed_fire_rows(&session).try_into().unwrap();
            let first = session.work_row("fire_event", &row).await.unwrap();
            assert_eq!(first.iter().map(|o| o.status.as_str()).collect::<Vec<_>>(), ["parked"]);
            let (run, leaves) = the_run(&session);

            let retried = session.work_row("fire_event", &row).await.unwrap();
            assert!(retried.is_empty(), "the retry starts nothing again");
            assert_eq!(session.store.run(&run).unwrap().unwrap().status, "parked");
            assert_eq!(the_run(&session).1, leaves, "the run keeps its leaf");

            let comment = NewArrival { edge: "Comments".into(), key: "thread:n-1".into(), identity: Some("k1".into()), version: None, landing: Some(Js::parse(br#"{"fields":{"Text":"hi"}}"#).unwrap()), gone: false };
            assert_eq!(session.store.log_now(LOCAL_TENANT, "inbox", &[comment]).unwrap().wakes.len(), 1, "its wait is still open");
            drained(&session).await;
            let row = session.store.run(&run).unwrap().unwrap();
            assert_eq!(row.status, "completed", "{:?}", row.outcome);
            assert!(row.outcome.as_deref().unwrap_or_default().contains(r#""hi""#), "{:?}", row.outcome);
        });
    }

    /// The `n`-th `awaitKeys` the inbox is asked from now sweeps the
    /// arrival log of the state file `state` first.
    fn sweep_at_await_keys(slot: inbox::OnAwaitKeys, n: usize, state: std::path::PathBuf) {
        let again = slot.clone();
        *slot.lock().unwrap() = Some(Box::new(move || match n {
            1 => {
                Store::open(&state).unwrap().sweep_arrivals(100, None).unwrap();
            }
            _ => sweep_at_await_keys(again, n - 1, state),
        }));
    }

    /// Count each `awaitKeys` the inbox is asked from now in `asked`.
    fn count_await_keys(slot: inbox::OnAwaitKeys, asked: Arc<std::sync::atomic::AtomicUsize>) {
        let again = slot.clone();
        *slot.lock().unwrap() = Some(Box::new(move || {
            asked.fetch_add(1, Ordering::SeqCst);
            count_await_keys(again, asked);
        }));
    }

    #[test]
    fn a_delivery_asks_await_keys_once_per_edge_for_every_run_it_mints() {
        let project = InboxProject::with(NOTES_AWAIT_A_COMMENT, &format!("inbox:\n  external: inbox\n  webhook_secret: {SECRET}\n"), "");
        let asked = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        count_await_keys(project.on_await_keys.clone(), asked.clone());
        in_local(async {
            let session = project.session().await;
            let note = |id: &str| format!(r#"{{"edge":"Notes","identity":"{id}","landing":{{"recordId":"{id}","recordType":"Note","fields":{{"Id":"{id}","Title":"x"}}}}}}"#);
            let body = format!(r#"{{"arrivals":[{},{}]}}"#, note("n-1"), note("n-2"));
            assert_eq!(queue_delivery(&session, body.as_bytes(), "d-1").await.status, 200);
            assert_eq!(asked.load(Ordering::SeqCst), 1, "one ask for both notes' comments");
            let [row] = claimed_fire_rows(&session).try_into().unwrap();
            let outcomes = session.work_row("fire_event", &row).await.unwrap();
            assert_eq!(outcomes.iter().map(|o| o.status.as_str()).collect::<Vec<_>>(), ["parked", "parked"]);
            for (outcome, note) in outcomes.iter().zip(["n-1", "n-2"]) {
                let comment = NewArrival { edge: "Comments".into(), key: format!("thread:{note}"), identity: Some(format!("k-{note}")), version: None, landing: Some(Js::parse(br#"{"fields":{"Text":"hi"}}"#).unwrap()), gone: false };
                let wakes = session.store.log_now(LOCAL_TENANT, "inbox", &[comment]).unwrap().wakes;
                assert_eq!(wakes.iter().map(|w| w.run_id.as_str()).collect::<Vec<_>>(), [outcome.run_id.as_str()], "each run waits on its own note");
            }
        });
    }

    /// A run waiting on its trigger asks `awaitKeys` about the record that
    /// landed, naming its record type, so a module whose record types number
    /// their ids apart can key the wait by it.
    #[test]
    fn a_trigger_s_head_names_the_record_type_its_landing_states() {
        let arrival = arrivals_of(&Js::parse(br#"{"arrivals":[{"edge":"Notes","identity":"n-1","landing":{"recordId":"n-1","recordType":"Note","fields":{"Id":"n-1"}}}]}"#).unwrap()).unwrap().remove(0);
        assert_eq!(head_of_landing(arrival.landing.as_ref().unwrap()).unwrap().to_json(), r#"{"recordId":"n-1","headData":{"Id":"n-1"},"recordType":"Note"}"#);
    }

    /// An inline delivery of two notes and a comment on the second: what
    /// landed is a row kept with the delivery, so the waits of the runs it
    /// minted are live until each starts. A sweep while the first run opens
    /// its wait (as `serve`'s drain loop may make one) forgets nothing the
    /// second run's wait reads: that run binds the comment, and the request
    /// completes the row.
    #[test]
    fn an_inline_delivery_s_waits_are_live_while_its_runs_start_and_its_row_is_completed() {
        let project = InboxProject::with(NOTES_AWAIT_A_COMMENT, &format!("inbox:\n  external: inbox\n  webhook_secret: {SECRET}\n"), "");
        // The delivery mints its runs in one ask; the sweep lands as the first run opens its wait.
        sweep_at_await_keys(project.on_await_keys.clone(), 2, project.root.join(".lf/state.db"));
        in_local(async {
            let session = project.session().await;
            let note = |id: &str| format!(r#"{{"edge":"Notes","identity":"{id}","landing":{{"recordId":"{id}","recordType":"Note","fields":{{"Id":"{id}","Title":"x"}}}}}}"#);
            let body = format!(r#"{{"arrivals":[{},{}],"comments":[{{"note":"n-2","id":"k2","Text":"hi"}}]}}"#, note("n-1"), note("n-2"));
            let (answer, fired) = hook(&session, body.as_bytes(), "d-1").await;
            assert_eq!(answer.status, 200, "{}", answer.body.to_json());
            assert!(project.on_await_keys.lock().unwrap().is_none(), "the sweep ran as the first run opened its wait");
            let statuses: Vec<&str> = fired.outcomes.iter().map(|o| o.status.as_str()).collect();
            assert_eq!(statuses, ["parked", "completed"], "{:?}", fired.outcomes.iter().map(|o| &o.error).collect::<Vec<_>>());
            let second = session.store.run(&fired.outcomes[1].run_id).unwrap().unwrap();
            assert!(second.outcome.as_deref().unwrap_or_default().contains(r#""hi""#), "{:?}", second.outcome);
            let later = iso(2 * crate::run_host::RUN_LEASE_TTL_MS);
            let due = crate::store::ClaimDue { limit: 10, lease_ms: 60_000, due_by: Some(&later), kinds: None };
            assert!(session.store.claim_due(&due).unwrap().is_empty(), "the request completed its row");
        });
    }

    /// The segment that resumes the comment's arm settles the race, then
    /// dies before its commit: the run stays parked on that arm, resumed
    /// again by the retried wake, and finishes as though it never died.
    #[test]
    fn a_resumed_race_whose_segment_dies_before_its_commit_is_resumed_again_and_finishes() {
        let project = InboxProject::with(RACES_A_COMMENT, &format!("inbox:\n  external: inbox\n  webhook_secret: {SECRET}\n"), "");
        in_local(async {
            let session = project.session().await;
            let (_, fired) = hook(&session, NOTE, "d-1").await;
            assert_eq!(fired.outcomes.iter().map(|o| o.status.as_str()).collect::<Vec<_>>(), ["parked"]);
            let (run, leaves) = the_run(&session);
            let reasons: Vec<&str> = leaves.iter().map(|(_, reason, _)| reason.as_str()).collect();
            assert_eq!(reasons, ["await", "timer"], "{leaves:?}");
            let arm = leaves[0].0.clone();

            let comment = NewArrival { edge: "Comments".into(), key: "thread:n-1".into(), identity: Some("k1".into()), version: None, landing: Some(Js::parse(br#"{"fields":{"Text":"hi"}}"#).unwrap()), gone: false };
            let wakes = session.store.log_now(LOCAL_TENANT, "inbox", &[comment]).unwrap().wakes;
            assert_eq!(wakes.len(), 1);
            crate::segment::DIES_BEFORE_COMMIT.with(|dies| dies.set(true));
            drained(&session).await;
            let (_, leaves) = the_run(&session);
            assert_eq!(session.store.run(&run).unwrap().unwrap().status, "parked");
            assert!(leaves.iter().any(|(address, _, status)| *address == arm && status == "resuming"), "the arm is still the run's to resume: {leaves:?}");

            // The worker that died held the wake: it is tried again once its lease lapses.
            wake_the_comment_wait(&session, &run, &arm);
            drained(&session).await;
            let row = session.store.run(&run).unwrap().unwrap();
            assert_eq!(row.status, "completed", "{:?}", row.outcome);
            assert!(row.outcome.as_deref().unwrap_or_default().contains("hi/-"), "{:?}", row.outcome);
            assert_eq!(the_run(&session).1, []);
        });
    }

    /// The run parked on its comment wait at its one leaf, a comment logged
    /// for it and its wake queued: the run's id and the leaf's address.
    async fn parked_with_a_comment(session: &Session) -> (String, String) {
        let (_, fired) = hook(session, NOTE, "d-1").await;
        assert_eq!(fired.outcomes.iter().map(|o| o.status.as_str()).collect::<Vec<_>>(), ["parked"]);
        let (run, leaves) = the_run(session);
        assert_eq!(leaves.len(), 1, "{leaves:?}");
        let leaf = leaves[0].0.clone();
        let comment = NewArrival { edge: "Comments".into(), key: "thread:n-1".into(), identity: Some("k1".into()), version: None, landing: Some(Js::parse(br#"{"fields":{"Text":"hi"}}"#).unwrap()), gone: false };
        assert_eq!(session.store.log_now(LOCAL_TENANT, "inbox", &[comment]).unwrap().wakes.len(), 1);
        (run, leaf)
    }

    /// The segment that resumes the run's one leaf completes the run, and
    /// dies before its commit: the run is still parked on that leaf, which
    /// the retried wake resumes again, and the run completes.
    #[test]
    fn a_resumed_segment_that_completes_the_run_and_dies_before_its_commit_leaves_its_leaf_to_be_resumed_again() {
        let project = InboxProject::with(AWAITS_A_COMMENT, &format!("inbox:\n  external: inbox\n  webhook_secret: {SECRET}\n"), "");
        in_local(async {
            let session = project.session().await;
            let (run, leaf) = parked_with_a_comment(&session).await;
            crate::segment::DIES_BEFORE_COMMIT.with(|dies| dies.set(true));
            drained(&session).await;
            assert_eq!(session.store.run(&run).unwrap().unwrap().status, "parked");
            assert_eq!(the_run(&session).1, [(leaf.clone(), "await".to_string(), "resuming".to_string())]);

            wake_the_comment_wait(&session, &run, &leaf);
            drained(&session).await;
            let row = session.store.run(&run).unwrap().unwrap();
            assert_eq!(row.status, "completed", "{:?}", row.outcome);
            assert!(row.outcome.as_deref().unwrap_or_default().contains(r#""hi""#), "{:?}", row.outcome);
            assert_eq!(the_run(&session).1, []);
        });
    }

    /// The segment that resumes the run's one leaf completes the run, and
    /// dies right after its commit: the commit that finished the leaf also
    /// settled the run, so it is never left parked with nothing to wake it.
    #[test]
    fn a_resumed_segment_that_completes_the_run_settles_it_in_the_write_that_finishes_its_leaf() {
        let project = InboxProject::with(AWAITS_A_COMMENT, &format!("inbox:\n  external: inbox\n  webhook_secret: {SECRET}\n"), "");
        in_local(async {
            let session = project.session().await;
            let (run, _) = parked_with_a_comment(&session).await;
            crate::segment::DIES_AFTER_COMMIT.with(|dies| dies.set(1));
            drained(&session).await;
            let row = session.store.run(&run).unwrap().unwrap();
            assert_eq!(row.status, "completed", "{:?}", row.outcome);
            assert!(row.outcome.as_deref().unwrap_or_default().contains(r#""hi""#), "{:?}", row.outcome);
            assert_eq!(the_run(&session).1, []);
        });
    }

    /// As above, for a resumed segment that fails the run: the failure is
    /// kept in the write that finishes the leaf.
    #[test]
    fn a_resumed_segment_that_fails_the_run_settles_it_in_the_write_that_finishes_its_leaf() {
        let movement = AWAITS_A_COMMENT.replace("return c.Text", "write note { Title: c.Text }\n  return c.Text");
        let project = InboxProject::with(&movement, &format!("inbox:\n  external: inbox\n  webhook_secret: {SECRET}\n"), "");
        in_local(async {
            let session = project.session().await;
            let (run, _) = parked_with_a_comment(&session).await;
            crate::segment::DIES_AFTER_COMMIT.with(|dies| dies.set(1));
            drained(&session).await;
            let row = session.store.run(&run).unwrap().unwrap();
            assert_eq!(row.status, "failed", "{:?}", row.outcome);
            assert!(row.outcome.as_deref().unwrap_or_default().contains("no longer exists"), "{:?}", row.outcome);
            assert_eq!(the_run(&session).1, []);
        });
    }

    /// An attempt at the comment's arm finished it (its exports kept, its
    /// join decremented) and died before its commit; the retry parks in the
    /// arm instead (no comment counts this time). The run fails, naming where.
    #[test]
    fn a_retry_that_parks_inside_a_branch_its_dead_attempt_finished_fails_the_run_naming_where() {
        let project = InboxProject::with(RACES_A_COMMENT, &format!("inbox:\n  external: inbox\n  webhook_secret: {SECRET}\n"), "");
        in_local(async {
            let session = project.session().await;
            hook(&session, NOTE, "d-1").await;
            let (run, leaves) = the_run(&session);
            let arm = leaves[0].0.clone();
            let frames = session.store.frames(&run).unwrap();
            assert_eq!(frames.len(), 1, "the race's frame");
            let frame = &frames[0];
            let depth = frame.split('.').count();
            let branch = arm.split('.').take(depth + 1).collect::<Vec<_>>().join(".");
            let index: i64 = branch.rsplit('.').next().and_then(|step| step.strip_prefix('b')).and_then(|n| n.parse().ok()).unwrap_or_else(|| panic!("{branch}"));
            let exports = Js::parse(br##"{"#return":null}"##).unwrap();
            session.store.persist_branch_export(&run, frame, &branch, index, &exports).unwrap();
            assert!(session.store.decrement_join(&run, frame, &branch, &arm).unwrap());

            wake_the_comment_wait(&session, &run, &arm);
            drained(&session).await;
            let row = session.store.run(&run).unwrap().unwrap();
            assert_eq!(row.status, "failed", "{:?}", row.outcome);
            let outcome = row.outcome.unwrap_or_default();
            assert!(outcome.contains(&format!("the run's replay diverged from its first attempt at {arm}")), "{outcome}");
            assert!(outcome.contains(&branch), "{outcome}");
        });
    }

    /// A race whose other arm settles at once withdraws the arm that parked
    /// in the same segment: its held park is never written, so the run
    /// completes with nothing left to wake.
    #[test]
    fn a_park_a_race_withdraws_in_the_segment_that_made_it_is_never_written() {
        let movement = RACES_A_COMMENT.replace("await sleep(1h)\n      return \"slept\"", "return \"now\"");
        let project = InboxProject::with(&movement, &format!("inbox:\n  external: inbox\n  webhook_secret: {SECRET}\n"), "");
        in_local(async {
            let session = project.session().await;
            let (_, fired) = hook(&session, NOTE, "d-1").await;
            assert_eq!(fired.outcomes.iter().map(|o| o.status.as_str()).collect::<Vec<_>>(), ["completed"], "{:?}", fired.outcomes.iter().map(|o| &o.error).collect::<Vec<_>>());
            let (run, leaves) = the_run(&session);
            assert_eq!(leaves, []);
            assert!(session.store.run(&run).unwrap().unwrap().outcome.unwrap_or_default().contains("-/now"));
        });
    }

    /// Drain only the arrivals' wakes: a `settle_race` row its winning arm
    /// owed is left queued.
    async fn drained_wakes_only(session: &mut Session) {
        session.pool = crate::drain::Pool::of("wake_await").unwrap();
        drained(session).await;
        session.pool = crate::drain::Pool::default();
    }

    /// The frames of the races the run owes.
    fn owed(session: &Session, run: &str) -> Vec<String> {
        session.store.owed_races(run).unwrap().into_iter().map(|race| race.frame_address).collect()
    }

    /// The comment's arm wins the race, and its segment dies right after its
    /// commit, before the race is settled: the commit owed the race, so the
    /// run is still parked, and the row it owed settles the race and runs
    /// the code after it.
    #[test]
    fn a_race_whose_winning_arm_dies_after_its_commit_is_settled_by_the_row_it_owes() {
        let project = InboxProject::with(RACES_A_COMMENT, &format!("inbox:\n  external: inbox\n  webhook_secret: {SECRET}\n"), "");
        in_local(async {
            let mut session = project.session().await;
            hook(&session, NOTE, "d-1").await;
            let (run, leaves) = the_run(&session);
            let timer = leaves[1].0.clone();
            let comment = NewArrival { edge: "Comments".into(), key: "thread:n-1".into(), identity: Some("k1".into()), version: None, landing: Some(Js::parse(br#"{"fields":{"Text":"hi"}}"#).unwrap()), gone: false };
            session.store.log_now(LOCAL_TENANT, "inbox", &[comment]).unwrap();
            crate::segment::DIES_AFTER_COMMIT.with(|dies| dies.set(1));
            drained_wakes_only(&mut session).await;
            assert_eq!(session.store.run(&run).unwrap().unwrap().status, "parked");
            assert_eq!(the_run(&session).1, [(timer, "timer".to_string(), "parked".to_string())], "the arm's leaf is finished");
            assert_eq!(owed(&session, &run), session.store.frames(&run).unwrap(), "the race is owed");

            drained(&session).await;
            let row = session.store.run(&run).unwrap().unwrap();
            assert_eq!(row.status, "completed", "{:?}", row.outcome);
            assert!(row.outcome.as_deref().unwrap_or_default().contains("hi/-"), "{:?}", row.outcome);
            assert_eq!(the_run(&session).1, []);
            assert_eq!(owed(&session, &run), Vec::<String>::new());
        });
    }

    /// Both arms resume in one pass, and the pass dies right after the
    /// second arm's commit: that commit owed the race, so it did not settle
    /// the run completed. The race is settled, and the code after it runs,
    /// before the run completes.
    #[test]
    fn a_race_whose_arms_all_resume_in_one_pass_completes_only_after_the_code_after_it_ran() {
        let movement = RACES_A_COMMENT.replace("c = await new note-[:Comments]->\n      return c.Text", "await sleep(1h)\n      return \"a\"");
        let project = InboxProject::with(&movement, &format!("inbox:\n  external: inbox\n  webhook_secret: {SECRET}\n"), "");
        in_local(async {
            let session = project.session().await;
            hook(&session, NOTE, "d-1").await;
            let (run, leaves) = the_run(&session);
            assert_eq!(leaves.iter().map(|(_, reason, _)| reason.as_str()).collect::<Vec<_>>(), ["timer", "timer"]);
            crate::segment::DIES_AFTER_COMMIT.with(|dies| dies.set(2));
            session.resume_run(&run).await.unwrap();
            let row = session.store.run(&run).unwrap().unwrap();
            assert_eq!(row.status, "parked", "{:?}", row.outcome);
            assert_eq!(the_run(&session).1, [], "both arms' leaves are finished");
            assert_eq!(owed(&session, &run).len(), 1, "the race is owed once");

            drained(&session).await;
            let row = session.store.run(&run).unwrap().unwrap();
            assert_eq!(row.status, "completed", "{:?}", row.outcome);
            assert!(row.outcome.as_deref().unwrap_or_default().contains("a/slept"), "{:?}", row.outcome);
            assert_eq!(owed(&session, &run), Vec::<String>::new());
        });
    }

    /// The race is settled by a drain of its run that is not the row it
    /// owed (a retried wake): that settlement's commit deletes the row, so
    /// the row never settles the race a second time, and a worker that had
    /// already claimed it finds the race owed no more and steps nothing.
    #[test]
    fn a_race_settled_once_is_never_settled_again_by_the_row_it_owed() {
        let movement = RACES_A_COMMENT.replace("  return \"${coalesce", "  await sleep(2h)\n  return \"${coalesce");
        let project = InboxProject::with(&movement, &format!("inbox:\n  external: inbox\n  webhook_secret: {SECRET}\n"), "");
        in_local(async {
            let mut session = project.session().await;
            hook(&session, NOTE, "d-1").await;
            let (run, leaves) = the_run(&session);
            let arm = leaves[0].0.clone();
            let comment = NewArrival { edge: "Comments".into(), key: "thread:n-1".into(), identity: Some("k1".into()), version: None, landing: Some(Js::parse(br#"{"fields":{"Text":"hi"}}"#).unwrap()), gone: false };
            session.store.log_now(LOCAL_TENANT, "inbox", &[comment]).unwrap();
            crate::segment::DIES_AFTER_COMMIT.with(|dies| dies.set(1));
            drained_wakes_only(&mut session).await;
            let owed_race = session.store.owed_races(&run).unwrap().pop().expect("the race is owed");
            let row = crate::store::HeldRace { frame_address: &owed_race.frame_address, state: &owed_race.state };
            let payload = crate::store::settle_race_work_payload(&run, &row);

            // The wake is retried; its arm's leaf is gone, so its drain
            // only settles the race the run owes.
            wake_the_comment_wait(&session, &run, &arm);
            drained_wakes_only(&mut session).await;
            let (_, leaves) = the_run(&session);
            assert_eq!(leaves.iter().map(|(_, reason, status)| (reason.as_str(), status.as_str())).collect::<Vec<_>>(), [("timer", "parked")], "parked after the race");
            assert!(!leaves[0].0.starts_with(&owed_race.frame_address), "{leaves:?}");
            assert_eq!(owed(&session, &run), Vec::<String>::new());
            let trace = session.store.trace_len(&run).unwrap();

            drained(&session).await;
            assert!(session.work_row(crate::store::SETTLE_RACE_WORK_KIND, &payload).await.unwrap().is_empty(), "nothing stepped");
            assert_eq!(session.store.trace_len(&run).unwrap(), trace, "the code after the race did not run again");
            assert_eq!(the_run(&session).1, leaves);
            assert_eq!(session.store.run(&run).unwrap().unwrap().status, "parked");
        });
    }

    /// The next segment to reach its commit is taken over by another
    /// process just before it (crate::segment::TAKEN_OVER_BEFORE_COMMIT).
    fn take_over_the_next_commit() {
        crate::segment::TAKEN_OVER_BEFORE_COMMIT.with(|taken| *taken.borrow_mut() = crate::segment::TakeOver::Armed);
    }

    /// The other process's lease token, once a segment was taken over.
    fn taken_over() -> String {
        crate::segment::TAKEN_OVER_BEFORE_COMMIT.with(|taken| match taken.replace(crate::segment::TakeOver::No) {
            crate::segment::TakeOver::Took(token) => token,
            other => panic!("no segment was taken over: {other:?}"),
        })
    }

    /// One drain pass: how many rows it claimed, and the statuses of the
    /// runs they stepped.
    async fn one_pass(session: &Session) -> (usize, Vec<String>) {
        let (claimed, outcomes) = session.drain_work(10, &mut Vec::new()).await.unwrap();
        (claimed, outcomes.into_iter().map(|o| o.status).collect())
    }

    /// Every work row queued, however far off it is due (each one claimed).
    fn every_queued_kind(session: &Session) -> Vec<String> {
        let far = iso(30 * 86_400_000);
        let all = crate::store::ClaimDue { limit: 100, lease_ms: 60_000, due_by: Some(&far), kinds: None };
        session.store.claim_due(&all).unwrap().into_iter().map(|row| row.kind).collect()
    }

    /// After a drain lost the run's lease to `theirs`: while that holder
    /// keeps the run, the run's `rows` are busy (claimed, nothing stepped);
    /// once it lets go, their retry drains the run.
    async fn retried_after(session: &mut Session, run: &str, theirs: &str, ahead_ms: i64, rows: usize) {
        session.judge_due_ahead(ahead_ms);
        assert_eq!(one_pass(session).await, (rows, Vec::new()), "the rows were kept, and are busy while the other process holds the run");
        session.store.release_lease(run, theirs).unwrap();
        drained(session).await;
    }

    /// The step a comment's wake runs is taken over just before its commit,
    /// which writes nothing: the wake is released, not completed. The other
    /// holder's lease claim parked the leaf again, and the wake's retry
    /// steps it on once that holder lets go.
    #[test]
    fn a_wake_whose_step_lost_the_runs_lease_is_kept_and_its_retry_completes_the_run() {
        let project = InboxProject::with(AWAITS_A_COMMENT, &format!("inbox:\n  external: inbox\n  webhook_secret: {SECRET}\n"), "");
        in_local(async {
            let mut session = project.session().await;
            let (run, leaf) = parked_with_a_comment(&session).await;
            take_over_the_next_commit();
            assert_eq!(one_pass(&session).await, (1, vec!["leaseLost".to_string()]));
            let theirs = taken_over();
            assert_eq!(session.store.run(&run).unwrap().unwrap().status, "parked");
            assert_eq!(the_run(&session).1, [(leaf.clone(), "await".to_string(), "parked".to_string())], "the other holder's claim parked the leaf again");

            retried_after(&mut session, &run, &theirs, 2 * crate::run_host::BUSY_RETRY_MS, 1).await;
            let row = session.store.run(&run).unwrap().unwrap();
            assert_eq!(row.status, "completed", "{:?}", row.outcome);
            assert!(row.outcome.as_deref().unwrap_or_default().contains(r#""hi""#), "{:?}", row.outcome);
            assert_eq!(the_run(&session).1, []);
            assert_eq!(every_queued_kind(&session), Vec::<String>::new());
        });
    }

    /// As above, for a run's timer row: the slept leaf's step is taken over,
    /// and the row is kept for its retry.
    #[test]
    fn a_timer_whose_step_lost_the_runs_lease_is_kept_and_its_retry_completes_the_run() {
        let movement = AWAITS_A_COMMENT.replace("c = await new note-[:Comments]->\n  return c.Text", "await sleep(1h)\n  return \"woke\"");
        let project = InboxProject::with(&movement, &format!("inbox:\n  external: inbox\n  webhook_secret: {SECRET}\n"), "");
        in_local(async {
            let mut session = project.session().await;
            hook(&session, NOTE, "d-1").await;
            let (run, leaves) = the_run(&session);
            assert_eq!(leaves.iter().map(|(_, reason, _)| reason.as_str()).collect::<Vec<_>>(), ["timer"]);
            session.judge_due_ahead(2 * 3_600_000);
            take_over_the_next_commit();
            assert_eq!(one_pass(&session).await, (1, vec!["leaseLost".to_string()]));
            let theirs = taken_over();
            assert_eq!(session.store.run(&run).unwrap().unwrap().status, "parked");
            assert_eq!(the_run(&session).1, leaves, "the other holder's claim parked the leaf again");

            retried_after(&mut session, &run, &theirs, 2 * 3_600_000, 1).await;
            let row = session.store.run(&run).unwrap().unwrap();
            assert_eq!(row.status, "completed", "{:?}", row.outcome);
            assert!(row.outcome.as_deref().unwrap_or_default().contains("woke"), "{:?}", row.outcome);
            assert_eq!(the_run(&session).1, []);
            assert_eq!(every_queued_kind(&session), Vec::<String>::new());
        });
    }

    /// As above, for a race the run owes: the step that settles it is taken
    /// over, and its `settle_race` row (the race itself) is kept, still owed.
    #[test]
    fn an_owed_race_whose_settling_step_lost_the_runs_lease_stays_owed_and_its_retry_settles_it() {
        let project = InboxProject::with(RACES_A_COMMENT, &format!("inbox:\n  external: inbox\n  webhook_secret: {SECRET}\n"), "");
        in_local(async {
            let mut session = project.session().await;
            hook(&session, NOTE, "d-1").await;
            let (run, _) = the_run(&session);
            let comment = NewArrival { edge: "Comments".into(), key: "thread:n-1".into(), identity: Some("k1".into()), version: None, landing: Some(Js::parse(br#"{"fields":{"Text":"hi"}}"#).unwrap()), gone: false };
            session.store.log_now(LOCAL_TENANT, "inbox", &[comment]).unwrap();
            crate::segment::DIES_AFTER_COMMIT.with(|dies| dies.set(1));
            drained_wakes_only(&mut session).await;
            let frames = session.store.frames(&run).unwrap();
            assert_eq!(owed(&session, &run), frames, "the race is owed");

            take_over_the_next_commit();
            assert_eq!(one_pass(&session).await, (1, vec!["leaseLost".to_string()]));
            let theirs = taken_over();
            assert_eq!(session.store.run(&run).unwrap().unwrap().status, "parked");
            assert_eq!(owed(&session, &run), frames, "the race is still owed");

            // The race's row, and the comment's wake: its step died after its
            // commit, so its row was kept too.
            retried_after(&mut session, &run, &theirs, 2 * crate::run_host::BUSY_RETRY_MS, 2).await;
            let row = session.store.run(&run).unwrap().unwrap();
            assert_eq!(row.status, "completed", "{:?}", row.outcome);
            assert!(row.outcome.as_deref().unwrap_or_default().contains("hi/-"), "{:?}", row.outcome);
            assert_eq!(owed(&session, &run), Vec::<String>::new());
        });
    }

    #[test]
    fn a_checkpoint_round_trips_and_null_reads_as_none() {
        let dir = std::env::temp_dir().join(format!("lf-doors-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let store = Store::open(&dir.join("state.db")).unwrap();
        assert_eq!(store.inbound_checkpoint("sub").unwrap(), None);
        store.save_inbound_checkpoint("sub", &Js::parse(br#"{"cursor":"c-2"}"#).unwrap()).unwrap();
        assert_eq!(store.inbound_checkpoint("sub").unwrap().map(|c| c.to_json()).as_deref(), Some(r#"{"cursor":"c-2"}"#));
        store.save_inbound_checkpoint("sub", &Js::Null).unwrap();
        assert_eq!(store.inbound_checkpoint("sub").unwrap(), None);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// The rows 0.18.1 wrote, as its own SQL writes them (this store's tables
    /// and their writers are 0.18.1's), into the inbox project's state file.
    fn kept_by_0_18_1(project: &InboxProject, sql: &str) {
        rusqlite::Connection::open(project.root.join(".lf/state.db")).unwrap().execute_batch(sql).unwrap();
    }

    /// A webhook's pull cursor is kept under its credential's name, with no
    /// type in it: the one 0.18.1 kept is the one this release hands the
    /// module after an upgrade in place.
    #[test]
    fn a_webhook_checkpoint_0_18_1_kept_is_read_after_an_upgrade() {
        let project = InboxProject::new();
        in_local(async {
            let session = project.session().await;
            kept_by_0_18_1(&project, r#"insert into inbound_checkpoint (subscription_id, checkpoint) values ('inbox', '{"cursor":"c-2"}');"#);
            let doors = LfDoors::of_session(&session, EventSink::Queue, &|| {});
            let found = doors.find_subscription("inbox").await.unwrap().expect("the inbox's webhook");
            assert_eq!(found.checkpoint.map(|c| c.to_json()).as_deref(), Some(r#"{"cursor":"c-2"}"#));
        });
    }

    /// Arrivals are kept by module, edge, record key and the identity the
    /// module reports, with no type in them: a comment 0.18.1 logged is a
    /// repeat when it is delivered again inside its module's resend window
    /// after an upgrade in place, and a new one is logged beside it under
    /// the same edge and key.
    #[test]
    fn an_arrival_0_18_1_logged_is_a_repeat_after_an_upgrade() {
        let project = InboxProject::new();
        in_local(async {
            let session = project.session().await;
            kept_by_0_18_1(
                &project,
                r#"insert into arrival (team_id, adapter_type, edge, key, identity, version, landing, gone, logged_at) values ('local', 'inbox', 'Comments', 'thread:n-1', 'k1', null, '{"fields":{"Text":"hi"}}', 0, '2026-12-24T11:00:00.000Z');
                   insert into arrival_identity (team_id, adapter_type, edge, key, identity, version, kept_until) values ('local', 'inbox', 'Comments', 'thread:n-1', 'k1', null, '2999-01-01T00:00:00.000Z');"#,
            );
            let comment = |identity: &str| NewArrival { edge: "Comments".into(), key: "thread:n-1".into(), identity: Some(identity.into()), version: None, landing: Some(Js::parse(br#"{"fields":{"Text":"hi"}}"#).unwrap()), gone: false };
            let logged = || -> Vec<(String, String, String)> {
                let db = rusqlite::Connection::open(project.root.join(".lf/state.db")).unwrap();
                let mut rows = db.prepare("select edge, key, identity from arrival order by seq").unwrap();
                rows.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap().map(Result::unwrap).collect()
            };
            let at = |identity: &str| ("Comments".to_string(), "thread:n-1".to_string(), identity.to_string());
            session.store.log_now(LOCAL_TENANT, "inbox", &[comment("k1")]).unwrap();
            assert_eq!(logged(), [at("k1")], "the comment 0.18.1 logged is a repeat");
            session.store.log_now(LOCAL_TENANT, "inbox", &[comment("k2")]).unwrap();
            assert_eq!(logged(), [at("k1"), at("k2")], "a new one is logged beside it");
        });
    }

    // ── A run that fires another ────────────────────────────────────────────

    /// A started project whose movements folder holds `files`, with
    /// `lf_yaml` appended to its lf.yaml.
    struct FireProject {
        root: std::path::PathBuf,
    }

    impl FireProject {
        fn with(files: &[(&str, &str)], lf_yaml: &str) -> FireProject {
            let root = std::env::temp_dir().join(format!("lf-doors-fire-{}", uuid::Uuid::new_v4()));
            crate::init::run(&root, &mut Vec::new()).unwrap();
            let secrets = root.join(".lf/secrets.yaml");
            std::fs::write(&secrets, "{}\n").unwrap();
            std::fs::set_permissions(&secrets, std::os::unix::fs::PermissionsExt::from_mode(0o600)).unwrap();
            let lf = root.join("lf.yaml");
            std::fs::write(&lf, format!("{}{lf_yaml}", std::fs::read_to_string(&lf).unwrap())).unwrap();
            let project = FireProject { root };
            for (path, text) in files {
                project.put(path, text);
            }
            project
        }

        fn put(&self, path: &str, text: &str) {
            let at = self.root.join("movements").join(path);
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::fs::write(at, text).unwrap();
        }

        fn remove(&self, path: &str) {
            std::fs::remove_file(self.root.join("movements").join(path)).unwrap();
        }

        async fn session(&self) -> Session {
            let project = crate::project::load_project(&self.root).unwrap();
            crate::runs::open_session(project, &crate::runs::Opening { ephemeral: false, store: &StoreSpec::Sqlite(self.root.join(".lf/state.db")), role: crate::runs::Role::Serve, routes_listens: false }).await.unwrap()
        }

        /// The session takes the folder's files as they are now: what it said.
        async fn refreshed(&self, session: &Session) -> String {
            let mut log = Vec::new();
            let env: Vec<(String, String)> = std::env::vars().collect();
            let store = crate::movements_slot::of_project(&session.project, &env).unwrap();
            session.refresh_movements_now(&*store, &mut log).await.unwrap();
            String::from_utf8(log).unwrap()
        }

        /// Rewrite a run's facts in the state file, as `change` makes them.
        fn rewrite_facts(&self, run: &str, change: impl FnOnce(&mut Obj)) {
            let db = rusqlite::Connection::open(self.root.join(".lf/state.db")).unwrap();
            let input: String = db.query_row("select input from run where id = ?", params![run], |r| r.get(0)).unwrap();
            let Js::Obj(mut facts) = Js::parse(input.as_bytes()).unwrap() else { panic!("facts are an object") };
            change(&mut facts);
            db.execute("update run set input = ? where id = ?", params![Js::Obj(facts).to_json(), run]).unwrap();
        }

        /// A run started this long ago, as the lost-run sweep reads it.
        fn started_ago(&self, run: &str, ms: i64) {
            let db = rusqlite::Connection::open(self.root.join(".lf/state.db")).unwrap();
            db.execute("update run set started_at = ? where id = ?", params![iso(-ms), run]).unwrap();
        }

        /// The keys of the live `fired_run` rows.
        fn fired_run_rows(&self) -> Vec<String> {
            let db = rusqlite::Connection::open(self.root.join(".lf/state.db")).unwrap();
            let mut keys = db.prepare("select key from work where kind = ? and dead_at is null order by key").unwrap();
            keys.query_map(params![crate::store::FIRED_RUN_WORK_KIND], |r| r.get(0)).unwrap().collect::<rusqlite::Result<Vec<String>>>().unwrap()
        }

        /// Run `sql` against the state file, as a store left in that state.
        fn state(&self, sql: &str, run: &str) {
            let db = rusqlite::Connection::open(self.root.join(".lf/state.db")).unwrap();
            db.execute(sql, params![run]).unwrap();
        }
    }

    impl Drop for FireProject {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.root).ok();
        }
    }

    use crate::json::Obj;

    const DECIDE: &str = "function Decide(v: <text>) {\n  return \"decided ${v}\"\n}\n";

    /// A file declaring `Decide` and `go`, a function run on `manual` whose
    /// body is `body`.
    fn firing(body: &str) -> String {
        format!("{DECIDE}\nfunction go(run: <manual-[:Invocations]->>) {{\n{body}}}\n\nlisten to manual-[:Invocations]-> fire go\n")
    }

    /// `go`, run once: its one outcome.
    async fn go(session: &Session) -> crate::runs::RunOutcome {
        let fired = session.run_manual("go", None, false).await.unwrap();
        let [outcome] = fired.outcomes.try_into().unwrap_or_else(|_| panic!("one listen fires go"));
        outcome
    }

    fn facts_of(session: &Session, run: &str) -> Js {
        Js::parse(session.store.run(run).unwrap().unwrap().input.as_bytes()).unwrap()
    }

    fn fired_by(session: &Session, run: &str) -> Vec<String> {
        session.store.runs_fired_by(run).unwrap()
    }

    fn returned(session: &Session, run: &str) -> Option<String> {
        let row = session.store.run(run).unwrap().unwrap();
        crate::returned::of_outcome(row.outcome.as_deref()).and_then(|r| r.get("value").and_then(Js::as_str).map(str::to_string))
    }

    fn status(session: &Session, run: &str) -> String {
        session.store.run(run).unwrap().unwrap().status
    }

    /// The firing run parks, the file is rewritten, and the run fires on
    /// resuming: the fired run starts on the file's text as it is now, not
    /// the text the firing run started on.
    #[test]
    fn a_fired_run_starts_on_the_text_the_project_holds_now() {
        let project = FireProject::with(&[("go.mvt", &firing("  await sleep(1h)\n  fire Decide(\"x\")\n"))], "");
        in_local(async {
            let session = project.session().await;
            let run = go(&session).await;
            assert_eq!(run.status, "parked", "{:?}", run.error);
            let rewritten = firing("  await sleep(1h)\n  fire Decide(\"x\")\n").replace("decided", "v2 decided");
            project.put("go.mvt", &rewritten);
            assert_eq!(project.refreshed(&session).await, "movements: go.mvt changed\n");
            let resumed = session.resume_run(&run.run_id).await.unwrap();
            assert_eq!(resumed.status, "completed", "{:?}", resumed.error);
            let [child] = fired_by(&session, &run.run_id).try_into().unwrap();
            assert_eq!(facts_of(&session, &child).get("source").and_then(Js::as_str), Some(rewritten.as_str()));
            drained(&session).await;
            assert_eq!(returned(&session, &child).as_deref(), Some("v2 decided x"));
        });
    }

    /// A fired run is the next run of its firing run's chain only by that
    /// chain: it inherits the chain as it is, one no longer.
    #[test]
    fn a_fired_run_inherits_its_chain_unchanged() {
        let project = FireProject::with(&[("go.mvt", &firing("  await sleep(1h)\n  fire Decide(\"x\")\n"))], "");
        in_local(async {
            let session = project.session().await;
            let run = go(&session).await;
            assert_eq!(run.status, "parked", "{:?}", run.error);
            project.rewrite_facts(&run.run_id, |facts| {
                facts.insert("chain".into(), Js::strings(vec!["earlier".to_string()]));
            });
            session.resume_run(&run.run_id).await.unwrap();
            let [child] = fired_by(&session, &run.run_id).try_into().unwrap();
            assert_eq!(facts_of(&session, &child).get("chain"), Some(&Js::strings(vec!["earlier".to_string()])));
        });
    }

    /// The stretch that fires dies before its commit, so it runs again from
    /// its leaf and fires again: the second fire answers with the run the
    /// first started.
    #[test]
    fn a_fire_whose_stretch_is_tried_again_starts_one_run() {
        let project = FireProject::with(&[("go.mvt", &firing("  await sleep(1h)\n  fire Decide(\"x\")\n"))], "");
        in_local(async {
            let session = project.session().await;
            let run = go(&session).await;
            crate::segment::DIES_BEFORE_COMMIT.with(|dies| dies.set(true));
            session.resume_run(&run.run_id).await.unwrap();
            assert_eq!(status(&session, &run.run_id), "parked", "the dead stretch moved the run nowhere");
            let [first] = fired_by(&session, &run.run_id).try_into().unwrap();
            let resumed = session.resume_run(&run.run_id).await.unwrap();
            assert_eq!(resumed.status, "completed", "{:?}", resumed.error);
            assert_eq!(fired_by(&session, &run.run_id), [first.clone()]);
            drained(&session).await;
            assert_eq!(returned(&session, &first).as_deref(), Some("decided x"));
        });
    }

    /// A file that lives at a vendor whose module this segment never connected is no file a fire can store:
    /// it fails by name, before any module is asked or anything stored.
    #[test]
    fn a_file_whose_module_is_not_connected_in_the_firing_segment_fails_the_fire_by_name() {
        let project = FireProject::with(&[("go.mvt", &firing("  fire Decide(\"x\")\n"))], "");
        in_local(async {
            let session = project.session().await;
            let set = session.file_set();
            let secrets = session.secrets();
            let externals = session.externals_in(&set, &secrets);
            let origin = crate::credential_calls::CallOrigin::Run(crate::credential_calls::InRun { id: "run-1", documents: &session.documents, state: session.state_of(), requests: crate::run_requests::RunRequests::for_test(), call: None });
            let adapters = crate::remote::SegmentAdapters::new("segment-1", &externals, origin);
            let vendor = crate::obj! { "__brand" => Js::str("FileRef"), "name" => Js::str("report.pdf"), "source" => Js::Obj(crate::obj! { "adapterType" => Js::str("kitfiles"), "handle" => Js::str("h-1") }) };
            let args = [Js::Obj(crate::obj! { "kind" => Js::str("recordValue"), "value" => Js::Obj(crate::obj! { "kind" => Js::str("file"), "file" => Js::Obj(vendor) }) })];
            let storing = crate::fire_files::Storing { limits: crate::fire_files::Limits::default(), still_held: &|| true, stopped: &|| false };
            let refused = crate::fire_files::stored_for_fire(&adapters, &args, storing).await;
            assert_eq!(refused.err(), Some(crate::fire_files::Stop::Failed("fire cannot pass the file \"report.pdf\": its module \"kitfiles\" is not connected here".into())));
        });
    }

    /// Review Focus 1: each record a walk lands on fires its own run, and a
    /// retry of the stretch starts none of them twice.
    #[test]
    fn a_fire_in_a_walk_starts_one_run_per_record() {
        let body = "  await sleep(1h)\n  g = graph { items: [{ v: \"a\" }, { v: \"b\" }, { v: \"c\" }] }\n  g-[i:items]-> {\n    fire Decide(i.v)\n  }\n";
        let project = FireProject::with(&[("go.mvt", &firing(body))], "");
        in_local(async {
            let session = project.session().await;
            let run = go(&session).await;
            assert_eq!(run.status, "parked", "{:?}", run.error);
            crate::segment::DIES_BEFORE_COMMIT.with(|dies| dies.set(true));
            session.resume_run(&run.run_id).await.unwrap();
            let children = fired_by(&session, &run.run_id);
            assert_eq!(children.len(), 3, "{children:?}");
            let resumed = session.resume_run(&run.run_id).await.unwrap();
            assert_eq!(resumed.status, "completed", "{:?}", resumed.error);
            assert_eq!(fired_by(&session, &run.run_id), children, "the retry started none again");
            drained(&session).await;
            let mut answers: Vec<String> = children.iter().filter_map(|child| returned(&session, child)).collect();
            answers.sort();
            assert_eq!(answers, ["decided a", "decided b", "decided c"]);
        });
    }

    /// With `fireLimit: 1`, a second fire while the first's run is still
    /// open is refused, and the firing run fails on it.
    #[test]
    fn a_fire_at_the_limit_fails_the_firing_run() {
        let project = FireProject::with(&[("go.mvt", &firing("  fire Decide(\"a\")\n  fire Decide(\"b\")\n"))], "fireLimit: 1\n");
        in_local(async {
            let session = project.session().await;
            let run = go(&session).await;
            assert_eq!(run.status, "failed");
            let error = run.error.unwrap_or_default();
            assert!(error.starts_with("MOVENG_FIRE_CAP: ") && error.contains("fireLimit") && error.contains('1'), "{error}");
            assert_eq!(fired_by(&session, &run.run_id).len(), 1, "the first fire's run stands");
        });
    }

    /// Review Focus 3: the firing run fails on a statement after its fire;
    /// the fired run stands, as a write already sent stands.
    #[test]
    fn a_run_that_fails_after_its_fire_leaves_the_fired_run() {
        let project = FireProject::with(&[("go.mvt", &firing("  fire Decide(\"x\")\n  fail(\"after the fire\")\n"))], "");
        in_local(async {
            let session = project.session().await;
            let run = go(&session).await;
            assert_eq!(run.status, "failed");
            assert!(run.error.as_deref().unwrap_or_default().contains("after the fire"), "{:?}", run.error);
            let [child] = fired_by(&session, &run.run_id).try_into().unwrap();
            drained(&session).await;
            assert_eq!(status(&session, &child), "completed");
            assert_eq!(returned(&session, &child).as_deref(), Some("decided x"));
        });
    }

    /// The fired run is made in the fire, and waits in its `fired_run` row
    /// for a worker to run its first stretch.
    #[test]
    fn a_fired_run_waits_in_a_work_row_until_driven() {
        let project = FireProject::with(&[("go.mvt", &firing("  fire Decide(\"x\")\n  return \"fired\"\n"))], "");
        in_local(async {
            let session = project.session().await;
            let run = go(&session).await;
            assert_eq!(run.status, "completed", "{:?}", run.error);
            let [child] = fired_by(&session, &run.run_id).try_into().unwrap();
            let row = session.store.run(&child).unwrap().unwrap();
            assert_eq!((row.status.as_str(), row.file.as_str(), row.movement.as_str(), row.fired_by.as_deref()), ("running", "go", "Decide", Some(run.run_id.as_str())));
            let facts = facts_of(&session, &child);
            assert_eq!(facts.get("event"), Some(&Js::Null));
            // Kept as a park state keeps one: a descriptor, off the eval wire.
            let [arg] = facts.get("args").and_then(Js::as_array).unwrap().to_vec().try_into().unwrap();
            assert_eq!((arg.get("kind").and_then(Js::as_str), arg.get("value").and_then(Js::as_str)), (Some("value"), Some("x")), "{}", arg.to_json());
            let by = facts.get("firedBy").unwrap();
            assert_eq!(by.get("run").and_then(Js::as_str), Some(run.run_id.as_str()));
            assert_eq!(by.get("imported"), Some(&Js::Bool(false)));
            assert!(by.get("at").and_then(Js::as_str).is_some_and(|at| !at.is_empty()), "{}", by.to_json());

            let kinds = vec![crate::store::FIRED_RUN_WORK_KIND.to_string()];
            let due = crate::store::ClaimDue { limit: 10, lease_ms: 60_000, due_by: None, kinds: Some(&kinds) };
            let [claimed] = session.store.claim_due(&due).unwrap().try_into().unwrap_or_else(|_| panic!("one fired_run row"));
            assert_eq!(claimed.key, crate::store::fired_run_work_key(&child));
            let ran = session.work_row(&claimed.kind, &claimed.payload).await.unwrap();
            assert_eq!(ran.iter().map(|o| (o.run_id.as_str(), o.status.as_str())).collect::<Vec<_>>(), [(child.as_str(), "completed")]);
            assert_eq!(returned(&session, &child).as_deref(), Some("decided x"));
            assert!(session.work_row(&claimed.kind, &claimed.payload).await.unwrap().is_empty(), "a row run again starts the run no second time");
        });
    }

    const LIBRARY: &str = "export function Decide(v: <text>) {\n  return \"library decided ${v}\"\n}\n";

    fn importing(body: &str) -> String {
        format!("import {{ Decide }} from \"lib/decide\"\n\nfunction go(run: <manual-[:Invocations]->>) {{\n{body}}}\n\nlisten to manual-[:Invocations]-> fire go\n")
    }

    /// A fire of an imported function starts its run in the library that
    /// declares it, on the library's text.
    #[test]
    fn a_fired_run_starts_in_the_file_that_declares_its_function() {
        let project = FireProject::with(&[("go.mvt", &importing("  fire Decide(\"x\")\n")), ("lib/decide.mvt", LIBRARY)], "");
        in_local(async {
            let session = project.session().await;
            let run = go(&session).await;
            assert_eq!(run.status, "completed", "{:?}", run.error);
            let [child] = fired_by(&session, &run.run_id).try_into().unwrap();
            let row = session.store.run(&child).unwrap().unwrap();
            assert_eq!((row.file.as_str(), row.movement.as_str()), ("lib/decide", "Decide"));
            let facts = facts_of(&session, &child);
            assert_eq!(facts.get("source").and_then(Js::as_str), Some(LIBRARY));
            assert_eq!(facts.get("firedBy").and_then(|by| by.get("imported")), Some(&Js::Bool(true)));
            drained(&session).await;
            assert_eq!(returned(&session, &child).as_deref(), Some("library decided x"));
        });
    }

    /// The library a parked run would fire into is deleted while it waits:
    /// the fire is refused as missing, and the firing run fails on it.
    #[test]
    fn a_fire_into_a_file_that_is_gone_fails_the_firing_run() {
        let project = FireProject::with(&[("go.mvt", &importing("  await sleep(1h)\n  fire Decide(\"x\")\n")), ("lib/decide.mvt", LIBRARY)], "");
        in_local(async {
            let session = project.session().await;
            let run = go(&session).await;
            assert_eq!(run.status, "parked", "{:?}", run.error);
            project.put("go.mvt", "function go(run: <manual-[:Invocations]->>) {\n  return \"v2\"\n}\n\nlisten to manual-[:Invocations]-> fire go\n");
            project.remove("lib/decide.mvt");
            let said = project.refreshed(&session).await;
            assert!(said.contains("lib/decide.mvt removed"), "{said}");
            let resumed = session.resume_run(&run.run_id).await.unwrap();
            assert_eq!(resumed.status, "failed");
            let error = resumed.error.unwrap_or_default();
            assert!(error.starts_with("MOVENG_FIRE_MISSING: ") && error.contains("lib/decide"), "{error}");
            assert!(fired_by(&session, &run.run_id).is_empty());
        });
    }

    /// A fired function of three parameters parks, and its resume is given
    /// its arguments again, its file in the resumed segment's own table, as
    /// an event run is given its event.
    #[test]
    fn a_fired_run_keeps_its_arguments_across_a_wait() {
        let file = "function Decide(a: <text>, n: <number>, f: <file>) {\n  await sleep(1h)\n  return \"${a}${n}${File.read(f)}\"\n}\n\nfunction go(run: <manual-[:Invocations]->>) {\n  fire Decide(\"x\", 2, File.from(\"y\", \"text\"))\n}\n\nlisten to manual-[:Invocations]-> fire go\n";
        let project = FireProject::with(&[("go.mvt", file)], "");
        in_local(async {
            let session = project.session().await;
            let run = go(&session).await;
            let [child] = fired_by(&session, &run.run_id).try_into().unwrap();
            drained(&session).await;
            assert_eq!(status(&session, &child), "parked", "{:?}", session.store.run(&child).unwrap().unwrap().outcome);
            let resumed = session.resume_run(&child).await.unwrap();
            assert_eq!(resumed.status, "completed", "{:?}", resumed.error);
            assert_eq!(returned(&session, &child).as_deref(), Some("x2y"));
        });
    }

    /// A file argument is kept as a park keeps a file, and handed to the
    /// fired run in its own segment's file table: the fired function reads it.
    #[test]
    fn a_file_argument_crosses_into_the_fired_run() {
        let file = "function Decide(f: <file>) {\n  return \"read ${File.read(f)}\"\n}\n\nfunction go(run: <manual-[:Invocations]->>) {\n  f = File.from(\"hello\", \"text\")\n  fire Decide(f)\n}\n\nlisten to manual-[:Invocations]-> fire go\n";
        let project = FireProject::with(&[("go.mvt", file)], "");
        in_local(async {
            let session = project.session().await;
            let run = go(&session).await;
            assert_eq!(run.status, "completed", "{:?}", run.error);
            let [child] = fired_by(&session, &run.run_id).try_into().unwrap();
            drained(&session).await;
            assert_eq!(status(&session, &child), "completed", "{:?}", session.store.run(&child).unwrap().unwrap().outcome);
            assert_eq!(returned(&session, &child).as_deref(), Some("read hello"));
        });
    }

    /// A store that cannot count the open fired runs refuses every fire at
    /// the cap, with its reason, never as though none were open.
    #[test]
    fn a_fire_against_a_store_that_cannot_count_is_refused_at_the_cap() {
        let refused = crate::runs::cap_refusal(Err("the module lacks runs.openFired".into()), 10).unwrap();
        assert!(refused.contains("the module lacks runs.openFired"), "{refused}");
        assert!(crate::runs::cap_refusal(Ok(9), 10).is_none());
        let at = crate::runs::cap_refusal(Ok(10), 10).unwrap();
        assert!(at.contains("fireLimit") && at.contains("10"), "{at}");
    }

    /// A store that lacks the count refuses every fire for good, at the cap,
    /// naming the method it lacks.
    #[test]
    fn a_fire_against_a_store_that_lacks_the_count_fails_at_the_cap() {
        let project = FireProject::with(&[("go.mvt", &firing("  fire Decide(\"x\")\n"))], "");
        in_local(async {
            let session = project.session().await;
            let lacks = "acme_store does not count fired runs (it lacks runs.openFired)";
            crate::runs::OPEN_FIRED_FAILS.with(|fails| fails.set(Some(crate::store::StoreError::Unsupported(lacks.into()))));
            let run = go(&session).await;
            assert_eq!(run.status, "failed");
            let error = run.error.unwrap_or_default();
            assert!(error.starts_with("MOVENG_FIRE_CAP: ") && error.contains("runs.openFired"), "{error}");
            assert!(fired_by(&session, &run.run_id).is_empty());
        });
    }

    /// A count that fails this time (a dropped connection) is the store's
    /// error, as its other reads' are: no cap refusal is answered.
    #[test]
    fn a_fire_whose_count_fails_this_time_is_not_refused_at_the_cap() {
        let project = FireProject::with(&[("go.mvt", &firing("  fire Decide(\"x\")\n"))], "");
        in_local(async {
            let session = project.session().await;
            crate::runs::OPEN_FIRED_FAILS.with(|fails| fails.set(Some(crate::store::StoreError::Backend("the connection to the store dropped".into()))));
            let run = go(&session).await;
            let error = run.error.unwrap_or_default();
            assert!(!error.contains("MOVENG_FIRE_CAP") && error.contains("the connection to the store dropped"), "{error}");
            assert!(fired_by(&session, &run.run_id).is_empty());
        });
    }

    /// A fired run waits in its row with no lease, however long: the lost
    /// run sweep leaves it to the row, which starts it.
    #[test]
    fn a_fired_run_waiting_for_its_row_is_not_failed_as_lost() {
        let project = FireProject::with(&[("go.mvt", &firing("  fire Decide(\"x\")\n"))], "");
        in_local(async {
            let session = project.session().await;
            let run = go(&session).await;
            let [child] = fired_by(&session, &run.run_id).try_into().unwrap();
            project.started_ago(&child, 10 * crate::run_host::RUN_LEASE_TTL_MS);
            assert_eq!(crate::run_host::fail_lost_runs(&*session.store, 10).await.unwrap(), Vec::<String>::new());
            drained(&session).await;
            assert_eq!(status(&session, &child), "completed");
        });
    }

    /// A fired run whose first stretch took its lease and then lost its
    /// worker is failed as lost, as an event run in that state is. (A run
    /// that parked stays `parked` through every later stretch: its leaf's
    /// own row resumes it, for a fired run as for any other.)
    #[test]
    fn a_fired_run_lost_after_its_stretch_began_is_failed_as_lost() {
        let project = FireProject::with(&[("go.mvt", &firing("  fire Decide(\"x\")\n"))], "");
        in_local(async {
            let session = project.session().await;
            let run = go(&session).await;
            let [child] = fired_by(&session, &run.run_id).try_into().unwrap();
            let kinds = vec![crate::store::FIRED_RUN_WORK_KIND.to_string()];
            let due = crate::store::ClaimDue { limit: 10, lease_ms: 60_000, due_by: None, kinds: Some(&kinds) };
            let [claimed] = session.store.claim_due(&due).unwrap().try_into().unwrap_or_else(|_| panic!("one fired_run row"));
            crate::segment::DIES_BEFORE_COMMIT.with(|dies| dies.set(true));
            session.work_row(&claimed.kind, &claimed.payload).await.unwrap();
            assert_eq!(status(&session, &child), "running", "the dead stretch left its run to the sweep");
            project.started_ago(&child, 10 * crate::run_host::RUN_LEASE_TTL_MS);
            assert_eq!(crate::run_host::fail_lost_runs(&*session.store, 10).await.unwrap(), [child.clone()]);
            assert_eq!(status(&session, &child), "failed");
            assert!(session.store.run(&child).unwrap().unwrap().outcome.unwrap_or_default().contains(crate::run_host::WORKER_LOST));
        });
    }

    /// The runs `go` fired that are still open.
    fn open_children(session: &Session, run: &str) -> Vec<(String, String)> {
        fired_by(session, run).into_iter().map(|child| (status(session, &child), child)).filter(|(s, _)| s == "running" || s == "parked").map(|(s, c)| (c, s)).collect()
    }

    /// The process dies between the fire's two writes in the firing run's
    /// first stretch, and that run is failed as lost, never tried again: no
    /// fired run is left open with no work owed to it, and the row the fire
    /// queued finishes once the fire can no longer come.
    #[test]
    fn a_fire_that_dies_between_its_writes_leaves_no_stranded_run() {
        let project = FireProject::with(&[("go.mvt", &firing("  fire Decide(\"x\")\n"))], "");
        in_local(async {
            let session = project.session().await;
            crate::runs::FIRE_DIES_BETWEEN_WRITES.with(|dies| dies.set(true));
            let _ = session.run_manual("go", None, false).await;
            let [firing_run] = session.store.runs(10).unwrap().into_iter().filter(|r| r.movement == "go").map(|r| r.id).collect::<Vec<_>>().try_into().unwrap();
            assert_eq!(status(&session, &firing_run), "running", "the dead stretch left its run to the sweep");
            project.started_ago(&firing_run, 10 * crate::run_host::RUN_LEASE_TTL_MS);
            assert_eq!(crate::run_host::fail_lost_runs(&*session.store, 10).await.unwrap(), [firing_run.clone()]);
            drained(&session).await;
            assert_eq!(open_children(&session, &firing_run), Vec::<(String, String)>::new());
            assert_eq!(project.fired_run_rows(), Vec::<String>::new());
            assert_eq!(session.store.open_fired_runs().unwrap(), 0);
        });
    }

    /// The process dies between the fire's two writes in a resumed stretch,
    /// which is tried again: the retry's fire starts the run, and it runs.
    #[test]
    fn a_fire_that_dies_between_its_writes_starts_its_run_when_tried_again() {
        let project = FireProject::with(&[("go.mvt", &firing("  await sleep(1h)\n  fire Decide(\"x\")\n"))], "");
        in_local(async {
            let session = project.session().await;
            let run = go(&session).await;
            crate::runs::FIRE_DIES_BETWEEN_WRITES.with(|dies| dies.set(true));
            session.resume_run(&run.run_id).await.unwrap();
            assert_eq!(status(&session, &run.run_id), "parked", "the dead stretch moved the run nowhere");
            drained(&session).await;
            let resumed = session.resume_run(&run.run_id).await.unwrap();
            assert_eq!(resumed.status, "completed", "{:?}", resumed.error);
            let [child] = fired_by(&session, &run.run_id).try_into().unwrap();
            drained(&session).await;
            assert_eq!(returned(&session, &child).as_deref(), Some("decided x"));
            assert_eq!(project.fired_run_rows(), Vec::<String>::new());
        });
    }

    /// A row whose run was never made waits longer each time while the run
    /// that fires stays open (its age, up to a few minutes), so a worker
    /// that scales to zero is not woken every few seconds for it; the
    /// fire's retry makes it due at once.
    #[test]
    fn a_row_whose_run_was_never_made_backs_off_while_its_firing_run_is_open() {
        let project = FireProject::with(&[("go.mvt", &firing("  await sleep(1h)\n  fire Decide(\"x\")\n"))], "");
        in_local(async {
            let session = project.session().await;
            let run = go(&session).await;
            crate::runs::FIRE_DIES_BETWEEN_WRITES.with(|dies| dies.set(true));
            session.resume_run(&run.run_id).await.unwrap();
            project.started_ago(&run.run_id, 60 * 60_000);
            drained(&session).await;
            let due_in = |project: &FireProject| {
                let db = rusqlite::Connection::open(project.root.join(".lf/state.db")).unwrap();
                let due: String = db.query_row("select due_at from work where kind = ?", params![crate::store::FIRED_RUN_WORK_KIND], |r| r.get(0)).unwrap();
                due.parse::<jiff::Timestamp>().unwrap().as_millisecond() - jiff::Timestamp::now().as_millisecond()
            };
            let waits = due_in(&project);
            assert!(waits > 4 * 60_000 && waits <= 5 * 60_000, "due in {waits} ms");
            let resumed = session.resume_run(&run.run_id).await.unwrap();
            assert_eq!(resumed.status, "completed", "{:?}", resumed.error);
            assert!(due_in(&project) <= 0, "the retry of the fire made the row due now");
            drained(&session).await;
            let [child] = fired_by(&session, &run.run_id).try_into().unwrap();
            assert_eq!(returned(&session, &child).as_deref(), Some("decided x"));
        });
    }

    /// A worker that claims the row in the gap between the fire's two writes
    /// releases it for later; the fire, having made the run, makes the row
    /// due again at once rather than leave it to wait out that release.
    #[test]
    fn a_row_released_in_the_gap_before_its_run_was_made_is_due_once_the_run_is() {
        let project = FireProject::with(&[("go.mvt", &firing("  fire Decide(\"x\")\n"))], "");
        in_local(async {
            let session = project.session().await;
            crate::runs::FIRE_GAP_RELEASE.with(|gap| gap.set(true));
            let run = go(&session).await;
            assert_eq!(run.status, "completed", "{:?}", run.error);
            let db = rusqlite::Connection::open(project.root.join(".lf/state.db")).unwrap();
            let due: String = db.query_row("select due_at from work where kind = ?", params![crate::store::FIRED_RUN_WORK_KIND], |r| r.get(0)).unwrap();
            let waits = due.parse::<jiff::Timestamp>().unwrap().as_millisecond() - jiff::Timestamp::now().as_millisecond();
            assert!(waits <= 0, "the row is due in {waits} ms");
        });
    }

    /// A fired run that lacks its row (its fire's process died before it
    /// was queued) is given one by the retry that finds it.
    #[test]
    fn a_retried_fire_queues_the_row_its_run_lacks() {
        let project = FireProject::with(&[("go.mvt", &firing("  await sleep(1h)\n  fire Decide(\"x\")\n"))], "");
        in_local(async {
            let session = project.session().await;
            let run = go(&session).await;
            crate::segment::DIES_BEFORE_COMMIT.with(|dies| dies.set(true));
            session.resume_run(&run.run_id).await.unwrap();
            let [child] = fired_by(&session, &run.run_id).try_into().unwrap();
            project.state("delete from work where kind = 'fired_run' and json_extract(payload, '$.runId') = ?", &child);
            let resumed = session.resume_run(&run.run_id).await.unwrap();
            assert_eq!(resumed.status, "completed", "{:?}", resumed.error);
            assert_eq!(project.fired_run_rows(), [crate::store::fired_run_work_key(&child)]);
            drained(&session).await;
            assert_eq!(returned(&session, &child).as_deref(), Some("decided x"));
        });
    }

    /// A fire whose receipt is kept while the run it made is gone answers
    /// no run: the firing run fails saying so.
    #[test]
    fn a_fire_whose_run_is_gone_behind_its_receipt_fails_the_firing_run() {
        let project = FireProject::with(&[("go.mvt", &firing("  await sleep(1h)\n  fire Decide(\"x\")\n"))], "");
        in_local(async {
            let session = project.session().await;
            let run = go(&session).await;
            crate::segment::DIES_BEFORE_COMMIT.with(|dies| dies.set(true));
            session.resume_run(&run.run_id).await.unwrap();
            let [child] = fired_by(&session, &run.run_id).try_into().unwrap();
            project.state("delete from run where id = ?", &child);
            let resumed = session.resume_run(&run.run_id).await.unwrap();
            assert_eq!(resumed.status, "failed");
            let error = resumed.error.unwrap_or_default();
            assert!(error.contains(&child) && error.contains("no longer there"), "{error}");
        });
    }
    // ── The link between a fired run and the run that fired it ───────────────

    async fn shown_text(session: &Session, run: &str) -> String {
        let doc = crate::lfjson::run_show_doc(&*session.store, run).unwrap();
        let mut out = Vec::new();
        crate::run_show::command(&session.project, &doc, session.store.tenant(), &mut out).await.unwrap();
        String::from_utf8(out).unwrap()
    }

    fn shown_run(session: &Session, run: &str) -> Js {
        crate::lfjson::run_show_doc(&*session.store, run).unwrap().get("run").cloned().unwrap()
    }

    async fn cancelled(project: &FireProject, run: &str, fired: bool) -> Result<String, String> {
        let mut out = Vec::new();
        let request = crate::serve::CancelRequest { run_id: Some(run), reason: None, json: false, fired };
        crate::serve::cancel_command(&StoreSpec::Sqlite(project.root.join(".lf/state.db")), &request, &mut out).await?;
        Ok(String::from_utf8(out).unwrap())
    }

    #[test]
    fn a_fired_run_shows_the_run_that_fired_it() {
        let project = FireProject::with(&[("go.mvt", &firing("  fire Decide(\"x\")\n"))], "");
        in_local(async {
            let session = project.session().await;
            let run = go(&session).await;
            let [child] = fired_by(&session, &run.run_id).try_into().unwrap();
            drained(&session).await;
            let shown = shown_run(&session, &child);
            let by = shown.get("firedBy").unwrap();
            assert_eq!(by.get("run").and_then(Js::as_str), Some(run.run_id.as_str()));
            let at = by.get("at").and_then(Js::as_str).unwrap().to_string();
            assert!(matches!(by, Js::Obj(members) if members.len() == 2), "the saved `imported` is not shown: {}", by.to_json());
            let text = shown_text(&session, &child).await;
            assert!(text.lines().any(|l| l == format!("fired by run {} at {at}", run.run_id)), "{text}");
        });
    }

    #[test]
    fn a_run_shows_the_runs_it_fired() {
        let project = FireProject::with(&[("go.mvt", &firing("  fire Decide(\"x\")\n  fire Decide(\"y\")\n"))], "");
        in_local(async {
            let session = project.session().await;
            let run = go(&session).await;
            let children = fired_by(&session, &run.run_id);
            assert_eq!(children.len(), 2);
            let shown = shown_run(&session, &run.run_id);
            let listed: Vec<(String, String)> = shown.get("fired").and_then(Js::as_array).unwrap().iter().map(|f| (f.get("run").and_then(Js::as_str).unwrap().to_string(), f.get("function").and_then(Js::as_str).unwrap().to_string())).collect();
            assert_eq!(listed, children.iter().map(|c| (c.clone(), "Decide".to_string())).collect::<Vec<_>>());
            assert!(shown.get("firedBy").is_none(), "a run nothing fired has no firedBy");
            let text = shown_text(&session, &run.run_id).await;
            for child in &children {
                assert!(text.lines().any(|l| l == format!("fired run {child} (Decide)")), "{text}");
            }
            assert!(!text.contains("fired by run"), "{text}");
        });
    }

    #[test]
    fn a_run_that_fired_nothing_shows_an_empty_list() {
        let project = FireProject::with(&[("go.mvt", &firing("  return \"quiet\"\n"))], "");
        in_local(async {
            let session = project.session().await;
            let run = go(&session).await;
            let shown = shown_run(&session, &run.run_id);
            assert_eq!(shown.get("fired"), Some(&Js::Arr(Vec::new())));
            assert!(shown.get("firedBy").is_none(), "{}", shown.to_json());
            let text = shown_text(&session, &run.run_id).await;
            assert!(!text.contains("fired"), "{text}");
        });
    }

    #[test]
    fn a_fired_run_whose_row_is_gone_is_still_listed() {
        let project = FireProject::with(&[("go.mvt", &firing("  fire Decide(\"x\")\n  fire Decide(\"y\")\n"))], "");
        in_local(async {
            let session = project.session().await;
            let run = go(&session).await;
            let [first, second] = fired_by(&session, &run.run_id).try_into().unwrap();
            // A row `run` cannot read stands for one deleted under the show.
            project.state("update run set attempt = 'unreadable' where id = ?", &first);
            let shown = shown_run(&session, &run.run_id);
            let listed: Vec<(String, Option<String>)> = shown.get("fired").and_then(Js::as_array).unwrap().iter().map(|f| (f.get("run").and_then(Js::as_str).unwrap().to_string(), f.get("function").and_then(Js::as_str).map(str::to_string))).collect();
            assert_eq!(listed, [(first.clone(), None), (second.clone(), Some("Decide".to_string()))]);
            assert!(shown.get("firedError").is_none(), "{}", shown.to_json());
            let text = shown_text(&session, &run.run_id).await;
            assert!(text.lines().any(|l| l == format!("fired run {first} (unknown: its row could not be read)")), "{text}");
            assert!(text.lines().any(|l| l == format!("fired run {second} (Decide)")), "{text}");
        });
    }

    #[test]
    fn a_show_survives_a_store_that_cannot_list_fired_runs() {
        let project = FireProject::with(&[("go.mvt", &firing("  fire Decide(\"x\")\n"))], "");
        in_local(async {
            let session = project.session().await;
            let run = go(&session).await;
            // No sqlite state makes the listing alone fail, so the failure is injected into the part of the show that reads it.
            let mut doc = crate::lfjson::run_show_doc(&*session.store, &run.run_id).unwrap();
            let Js::Obj(top) = &mut doc else { panic!("no doc") };
            let Some(Js::Obj(shown)) = top.get_mut("run") else { panic!("no run") };
            crate::lfjson::fired_runs(&*session.store, Err("the store is away".into())).put_in(shown);
            assert_eq!(shown.get("fired"), Some(&Js::Arr(Vec::new())));
            assert_eq!(shown.get("firedError").and_then(Js::as_str), Some("the store is away"));
            let mut out = Vec::new();
            crate::run_show::command(&session.project, &doc, session.store.tenant(), &mut out).await.unwrap();
            let text = String::from_utf8(out).unwrap();
            assert!(text.lines().any(|l| l == "fired runs could not be listed: the store is away"), "{text}");
        });
    }

    /// `go` fires `A` and parks; `A` fires `B` and completes; `B` parks.
    fn chain_of_three() -> String {
        "function B(v: <text>) {\n  await sleep(1h)\n  return v\n}\n\nfunction A(v: <text>) {\n  fire B(v)\n  return v\n}\n\nfunction go(run: <manual-[:Invocations]->>) {\n  fire A(\"x\")\n  await sleep(1h)\n}\n\nlisten to manual-[:Invocations]-> fire go\n".to_string()
    }

    #[test]
    fn cancel_without_the_flag_leaves_fired_runs_alone() {
        let project = FireProject::with(&[("go.mvt", &chain_of_three())], "");
        in_local(async {
            let session = project.session().await;
            let run = go(&session).await;
            drained(&session).await;
            let [a] = fired_by(&session, &run.run_id).try_into().unwrap();
            let [b] = fired_by(&session, &a).try_into().unwrap();
            assert_eq!(status(&session, &b), "parked");
            let said = cancelled(&project, &run.run_id, false).await.unwrap();
            assert_eq!(said, format!("run {} cancelled\n", run.run_id));
            assert_eq!(status(&session, &run.run_id), "failed");
            assert_eq!(status(&session, &a), "completed");
            assert_eq!(status(&session, &b), "parked");
        });
    }

    #[test]
    fn cancel_with_fired_cancels_children_and_grandchildren() {
        let project = FireProject::with(&[("go.mvt", &chain_of_three())], "");
        in_local(async {
            let session = project.session().await;
            let run = go(&session).await;
            drained(&session).await;
            let [a] = fired_by(&session, &run.run_id).try_into().unwrap();
            let [b] = fired_by(&session, &a).try_into().unwrap();
            let said = cancelled(&project, &run.run_id, true).await.unwrap();
            assert_eq!(said, format!("run {} cancelled\nrun {a} is completed; left as it was\nrun {b} cancelled\n", run.run_id));
            assert_eq!(status(&session, &run.run_id), "failed");
            assert_eq!(status(&session, &a), "completed");
            assert_eq!(status(&session, &b), "failed");
            // Run again: nothing is open, which is said.
            let again = cancelled(&project, &run.run_id, true).await.unwrap_err();
            assert!(again.contains("nothing to cancel"), "{again}");
        });
    }

    #[test]
    fn cancel_with_fired_reports_a_run_that_settles_under_it() {
        let project = FireProject::with(&[("go.mvt", &chain_of_three())], "");
        in_local(async {
            let session = project.session().await;
            let run = go(&session).await;
            drained(&session).await;
            let [a] = fired_by(&session, &run.run_id).try_into().unwrap();
            let [b] = fired_by(&session, &a).try_into().unwrap();
            // The race (a worker settles `b` after the walk read it open and before the cancel) cannot be staged, so the cancel's refusal is injected for a run that has settled.
            crate::runs::cancel_run(&*session.store, &b, None).await.unwrap();
            let refusal = Err(format!("run {b} is failed; there is nothing to cancel"));
            let step = crate::runs::cancel_outcome(&*session.store, &b, refusal).await;
            assert!(matches!(&step, crate::runs::TreeCancel::Settled(status) if status == "failed"));
            // A refusal for a run that is still open is a failure, not a settling.
            let open = Err("the store is away".to_string());
            let step = crate::runs::cancel_outcome(&*session.store, &run.run_id, open).await;
            assert!(matches!(&step, crate::runs::TreeCancel::Failed(why) if why == "the store is away"));
        });
    }

    #[test]
    fn cancel_with_fired_keeps_going_past_a_run_it_cannot_read() {
        let project = FireProject::with(&[("go.mvt", &chain_of_three())], "");
        in_local(async {
            let session = project.session().await;
            let run = go(&session).await;
            drained(&session).await;
            let [a] = fired_by(&session, &run.run_id).try_into().unwrap();
            let [b] = fired_by(&session, &a).try_into().unwrap();
            project.state("update run set attempt = 'unreadable' where id = ?", &a);
            let mut out = Vec::new();
            let request = crate::serve::CancelRequest { run_id: Some(&run.run_id), reason: None, json: false, fired: true };
            let code = crate::serve::cancel_command(&StoreSpec::Sqlite(project.root.join(".lf/state.db")), &request, &mut out).await.unwrap();
            let said = String::from_utf8(out).unwrap();
            assert_eq!(code, 1, "{said}");
            let lines: Vec<&str> = said.lines().collect();
            assert_eq!(lines[0], format!("run {} cancelled", run.run_id));
            assert!(lines[1].starts_with(&format!("run {a} could not be cancelled: ")), "{said}");
            assert_eq!(lines[2], format!("run {b} cancelled"));
            assert_eq!(lines[3], "1 run could not be cancelled");
            assert_eq!(status(&session, &b), "failed");
            // Run again: nothing is left to cancel and one run still cannot be read, which is an error that says so.
            let again = cancelled(&project, &run.run_id, true).await.unwrap_err();
            assert!(again.contains(&format!("run {a} could not be cancelled: ")), "{again}");
        });
    }

    /// A run whose fired runs cannot be listed is one entry, counted once:
    /// what became of it, and why the walk could not go past it.
    #[test]
    fn cancel_with_fired_lists_a_run_whose_children_cannot_be_listed_once() {
        let project = FireProject::with(&[("go.mvt", &chain_of_three())], "");
        in_local(async {
            let session = project.session().await;
            let run = go(&session).await;
            let [a] = fired_by(&session, &run.run_id).try_into().unwrap();
            // An id no listing can read back as text.
            project.state("update run set id = x'00ff' where id = ?", &a);
            let mut out = Vec::new();
            let request = crate::serve::CancelRequest { run_id: Some(&run.run_id), reason: None, json: false, fired: true };
            let code = crate::serve::cancel_command(&StoreSpec::Sqlite(project.root.join(".lf/state.db")), &request, &mut out).await.unwrap();
            let said = String::from_utf8(out).unwrap();
            assert_eq!(code, 1, "{said}");
            let lines: Vec<&str> = said.lines().collect();
            assert_eq!(lines.len(), 2, "{said}");
            assert!(lines[0].starts_with(&format!("run {} cancelled; the runs it fired could not be listed: ", run.run_id)), "{said}");
            assert_eq!(lines[1], "1 run could not be cancelled");
        });
        let project = FireProject::with(&[("go.mvt", &chain_of_three())], "");
        in_local(async {
            let session = project.session().await;
            let run = go(&session).await;
            let [a] = fired_by(&session, &run.run_id).try_into().unwrap();
            project.state("update run set id = x'00ff' where id = ?", &a);
            let mut out = Vec::new();
            let request = crate::serve::CancelRequest { run_id: Some(&run.run_id), reason: None, json: true, fired: true };
            crate::serve::cancel_command(&StoreSpec::Sqlite(project.root.join(".lf/state.db")), &request, &mut out).await.unwrap();
            let doc = Js::parse(&out).unwrap();
            assert_eq!(doc.get("ok"), Some(&Js::Bool(false)));
            let [entry] = doc.get("fired").and_then(Js::as_array).unwrap().to_vec().try_into().unwrap_or_else(|_| panic!("one entry: {}", doc.to_json()));
            assert_eq!(entry.get("result").and_then(Js::as_str), Some("cancelled"));
            assert!(entry.get("error").and_then(Js::as_str).is_some_and(|e| e.starts_with("the runs it fired could not be listed: ")), "{}", entry.to_json());
        });
    }

    #[test]
    fn cancel_with_fired_reports_a_failed_run_in_its_json() {
        let project = FireProject::with(&[("go.mvt", &chain_of_three())], "");
        in_local(async {
            let session = project.session().await;
            let run = go(&session).await;
            drained(&session).await;
            let [a] = fired_by(&session, &run.run_id).try_into().unwrap();
            project.state("update run set attempt = 'unreadable' where id = ?", &a);
            let mut out = Vec::new();
            let request = crate::serve::CancelRequest { run_id: Some(&run.run_id), reason: None, json: true, fired: true };
            let code = crate::serve::cancel_command(&StoreSpec::Sqlite(project.root.join(".lf/state.db")), &request, &mut out).await.unwrap();
            let doc = Js::parse(&out).unwrap();
            assert_eq!(code, 1);
            assert_eq!(doc.get("ok"), Some(&Js::Bool(false)));
            let entry = &doc.get("fired").and_then(Js::as_array).unwrap()[1];
            assert_eq!(entry.get("runId").and_then(Js::as_str), Some(a.as_str()));
            assert_eq!(entry.get("result").and_then(Js::as_str), Some("error"));
            assert!(entry.get("error").and_then(Js::as_str).is_some(), "{}", doc.to_json());
        });
    }

    #[test]
    fn a_cancelled_fired_run_is_not_started_by_its_work_row() {
        let project = FireProject::with(&[("go.mvt", &firing("  fire Decide(\"x\")\n"))], "");
        in_local(async {
            let session = project.session().await;
            let run = go(&session).await;
            let [child] = fired_by(&session, &run.run_id).try_into().unwrap();
            assert_eq!(status(&session, &child), "running", "not yet taken by a worker");
            cancelled(&project, &run.run_id, true).await.unwrap();
            assert_eq!(status(&session, &child), "failed");
            let before = session.store.run(&child).unwrap().unwrap().outcome;
            drained(&session).await;
            let row = session.store.run(&child).unwrap().unwrap();
            assert_eq!((row.status.as_str(), row.outcome), ("failed", before), "the row must not run a cancelled run");
            assert_eq!(project.fired_run_rows(), Vec::<String>::new());
        });
    }

    /// `Decide` fails until the file is mended; the run is rerun on its saved argument.
    #[test]
    fn a_failed_fired_run_reruns_from_its_saved_arguments() {
        let project = FireProject::with(&[("go.mvt", &firing("  fire Decide(\"x\")\n").replace("return \"decided ${v}\"", "fail(\"broken ${v}\")"))], "");
        in_local(async {
            let session = project.session().await;
            let run = go(&session).await;
            let [child] = fired_by(&session, &run.run_id).try_into().unwrap();
            drained(&session).await;
            assert_eq!(status(&session, &child), "failed");
            project.put("go.mvt", &firing("  fire Decide(\"x\")\n"));
            project.refreshed(&session).await;
            let crate::runs::Rerun::Ran { attempt, outcome } = session.rerun(&child, false).await.unwrap() else { panic!("the rerun was refused") };
            assert_eq!((attempt, outcome.status.as_str()), (2, "completed"), "{:?}", outcome.error);
            assert_eq!(returned(&session, &child).as_deref(), Some("decided x"));
            let facts = facts_of(&session, &child);
            assert_eq!(facts.get("firedBy").and_then(|by| by.get("run")).and_then(Js::as_str), Some(run.run_id.as_str()));
            assert_eq!(fired_by(&session, &run.run_id), [child.clone()]);
        });
    }

    /// A rerun counts its waits from the rerun, so the facts it stores, from
    /// which a lost attempt is started again (its trigger mark is the fire's
    /// mark), carry no mark of the old fire.
    #[test]
    fn a_rerun_of_a_fired_run_stores_no_mark_of_the_fire_it_reruns() {
        let project = FireProject::with(&[("go.mvt", &firing("  fire Decide(\"x\")\n").replace("return \"decided ${v}\"", "fail(\"broken ${v}\")"))], "");
        in_local(async {
            let session = project.session().await;
            let run = go(&session).await;
            let [child] = fired_by(&session, &run.run_id).try_into().unwrap();
            drained(&session).await;
            assert!(facts_of(&session, &child).get("firedBy").and_then(|by| by.get("mark")).is_some(), "the fire took a mark");
            project.put("go.mvt", &firing("  fire Decide(\"x\")\n"));
            project.refreshed(&session).await;
            let crate::runs::Rerun::Ran { .. } = session.rerun(&child, false).await.unwrap() else { panic!("the rerun was refused") };
            let facts = facts_of(&session, &child);
            assert_eq!(facts.get("firedBy").and_then(|by| by.get("mark")), None, "{}", facts.to_json());
        });
    }

    #[test]
    fn a_fired_run_whose_arguments_no_longer_fit_refuses_its_rerun() {
        let project = FireProject::with(&[("go.mvt", &firing("  fire Decide(\"x\")\n").replace("return \"decided ${v}\"", "fail(\"broken ${v}\")"))], "");
        in_local(async {
            let session = project.session().await;
            let run = go(&session).await;
            let [child] = fired_by(&session, &run.run_id).try_into().unwrap();
            drained(&session).await;
            assert_eq!(status(&session, &child), "failed");
            // Decide now wants two arguments and nothing fires it any more.
            let mended = "function Decide(v: <text>, w: <text>) {\n  return \"${v}${w}\"\n}\n\nfunction go(run: <manual-[:Invocations]->>) {\n  return \"quiet\"\n}\n\nlisten to manual-[:Invocations]-> fire go\n";
            project.put("go.mvt", mended);
            project.refreshed(&session).await;
            let Err(error) = session.rerun(&child, false).await else { panic!("the rerun was not refused") };
            assert!(error.ends_with("Decide takes 2 arguments, and 1 arrived"), "{error}");
            assert_eq!(status(&session, &child), "failed");
            assert_eq!(session.store.run(&child).unwrap().unwrap().attempt, 1);
        });
    }

    /// A parameter typed by the collection its record lands in (`manual`'s
    /// `Invocations`, of type `Invocation`) takes the record the firing run
    /// was handed, and the fired run reads its field.
    #[test]
    fn a_record_named_by_its_collection_crosses_a_fire() {
        let file = "function next(run: <manual-[:Invocations]->>) {\n  return \"next ${run.Text}\"\n}\n\nfunction go(run: <manual-[:Invocations]->>) {\n  fire next(run)\n}\n\nlisten to manual-[:Invocations]-> fire go\n";
        let project = FireProject::with(&[("go.mvt", file)], "");
        in_local(async {
            let session = project.session().await;
            let fired = session.run_manual("go", Some("hello"), false).await.unwrap();
            let [run] = fired.outcomes.try_into().unwrap_or_else(|_| panic!("one listen fires go"));
            assert_eq!(run.status, "completed", "{:?}", run.error);
            let [child] = fired_by(&session, &run.run_id).try_into().unwrap();
            drained(&session).await;
            assert_eq!(status(&session, &child), "completed");
            assert_eq!(returned(&session, &child).as_deref(), Some("next hello"));
        });
    }

    const FIRES_THEN_FAILS: &str = "  fire Decide(\"x\")\n  fail(\"after the fire\")\n";

    /// A rerun from the start fires again, so a run that fired is refused
    /// as a run that wrote is, naming the runs it fired.
    #[test]
    fn a_rerun_of_a_run_that_fired_is_refused_unless_forced() {
        let project = FireProject::with(&[("go.mvt", &firing(FIRES_THEN_FAILS))], "");
        in_local(async {
            let session = project.session().await;
            let run = go(&session).await;
            assert_eq!(run.status, "failed", "{:?}", run.error);
            let [child] = fired_by(&session, &run.run_id).try_into().unwrap();
            let crate::runs::Rerun::Refused(refused) = session.rerun(&run.run_id, false).await.unwrap() else { panic!("the rerun ran") };
            assert_eq!(refused.kind(), "committedWrites");
            let message = refused.message(&run.run_id);
            assert!(message.contains("attempt 1 fired 1 run(s) before it failed") && message.contains(&child) && message.contains("--force"), "{message}");
            let doc = crate::lfjson::rerun_refused_doc(&run.run_id, &refused);
            assert_eq!(doc.get("firedRuns"), Some(&Js::strings(vec![child.clone()])));
            assert_eq!(doc.get("committedWrites"), Some(&Js::Arr(Vec::new())));
            assert_eq!(session.store.run(&run.run_id).unwrap().unwrap().attempt, 1);
            assert_eq!(fired_by(&session, &run.run_id), [child]);
        });
    }

    /// The statement at the same address fires another function after the
    /// edit: the forced rerun starts a new run of it, and the run the first
    /// attempt fired stands as it was.
    #[test]
    fn a_forced_rerun_fires_again_and_the_earlier_child_stands() {
        let project = FireProject::with(&[("go.mvt", &firing(FIRES_THEN_FAILS))], "");
        in_local(async {
            let session = project.session().await;
            let run = go(&session).await;
            assert_eq!(run.status, "failed", "{:?}", run.error);
            let [first] = fired_by(&session, &run.run_id).try_into().unwrap();
            drained(&session).await;
            assert_eq!(returned(&session, &first).as_deref(), Some("decided x"));
            let edited = firing("  fire Other(\"y\")\n").replacen("function go", "function Other(v: <text>) {\n  return \"other ${v}\"\n}\n\nfunction go", 1);
            project.put("go.mvt", &edited);
            project.refreshed(&session).await;
            let crate::runs::Rerun::Ran { attempt, outcome } = session.rerun(&run.run_id, true).await.unwrap() else { panic!("the forced rerun was refused") };
            assert_eq!((attempt, outcome.status.as_str()), (2, "completed"), "{:?}", outcome.error);
            let children = fired_by(&session, &run.run_id);
            let [second] = children.iter().filter(|c| **c != first).cloned().collect::<Vec<_>>().try_into().unwrap_or_else(|_| panic!("one new run: {children:?}"));
            assert_eq!(session.store.run(&second).unwrap().unwrap().movement, "Other");
            drained(&session).await;
            assert_eq!(returned(&session, &second).as_deref(), Some("other y"));
            let earlier = session.store.run(&first).unwrap().unwrap();
            assert_eq!((earlier.status.as_str(), earlier.movement.as_str(), earlier.attempt), ("completed", "Decide", 1));
            assert_eq!(returned(&session, &first).as_deref(), Some("decided x"));
        });
    }
}
