# The adapter protocol

Version: 2
Minor: 15

A remote adapter connects a system you run to Listen-Fire. It is an HTTP
server you host, in any language. Listen-Fire calls it to learn your data
model, to read and write your records, and to wait on things that happen in
your system. Your server calls Listen-Fire back when something happens.

This document is the contract. The source of truth is the zod schema in
`packages/engine-contracts/protocol.ts`; where this page
and the schema disagree, the schema wins. The reference adapter is the fake
CRM, a single file in this repository, `examples/lf-acme/externals/acme_crm/server.mjs` (see
[Build your first adapter](#build-your-first-adapter)).

Contents:

- [The envelope](#the-envelope)
- [Transport](#transport)
- [Versioning](#versioning)
- [Authentication](#authentication)
- [The manifest and installing](#the-manifest-and-installing)
- [Methods](#methods)
- [Waiting on your system (awaits)](#waiting-on-your-system-awaits)
- [Telling Listen-Fire something happened](#telling-listen-fire-something-happened)
- [Modules: credentials, signatures and schedules](#modules-credentials-signatures-and-schedules)
- [Paging](#paging)
- [Files](#files)
- [Limits and timeouts](#limits-and-timeouts)
- [Errors](#errors)
- [Build your first adapter](#build-your-first-adapter)
- [Changes](#changes)

## The envelope

Every call is a `POST` of JSON to one URL, your `baseUrl`. The method name is
in the body, not the path.

```json
{
  "protocolVersion": "2",
  "method": "describe",
  "cacheScopeId": "c0ffee",
  "params": { "typeId": "Company" }
}
```

- `protocolVersion` is the string `"2"`.
- `cacheScopeId` is opaque. You may scope a per-call cache by it, or ignore it.
  - A host sends one id per adapter instance per run segment, so the calls of
    one run share it and two runs never do. `<none>` and `<slot>` name no run:
    a host's own reads (a manifest, an inbound check) and a slot's calls.
  - A module served by module-kit is answered inside the run scope this id
    names (its read memo and call ceiling), as it is in process.
- `params` is the method's input (see [Methods](#methods)).
- `inbound` (optional) is `{ "url": … }`: where the install's inbound
  requests reach a module that takes any, its door at the host (under
  `listen-fire`'s `publicUrl`, else the listener serving the call). A module
  that hands out links to itself (a page it serves) builds them from it. It is
  absent when the module takes no inbound requests or nothing serves its
  door. module-kit gives it as `ctx.config.inboundUrl`.
- `budget` (optional, within version 2): on a call a step of a run makes, what
  that run may still spend, `{ "remainingMicrodollars": number | null }` (null:
  no cap). Absent on a call made outside a step: a listen's poll, a webhook's
  set up or tear down, a plugin's answer to the host, a probe by `check`. A
  module that asks the host's models passes it on, and the module kit does
  (the next sections). A module that does not know it ignores it.
  A module's answer does not say whether it read `budget`, and its manifest does
  not carry its kit's version, so a Node host cannot tell at run time a module
  built on a kit before 0.18.1 (which ignores `budget`) from one that obeys it:
  `@listen-fire/engine` declares `@listen-fire/module-kit` `>=0.18.1` as an
  optional peer, and that range is the check.
- `hostRelease` (on a slot request only, from 2.8) is the release of the
  `listen-fire` that sent it, its core version (`"0.15.2"`). A runner sends it on
  its requests to the slots it fills (store, movements, secrets). A module
  serving runners of several releases (a platform's store, movements and
  secrets modules) tells their lines apart by it, and answers each by its own.
  A request without it does not state its sender's release: it comes from a
  runner before 0.15.2, or from a host or module that does not set it (the
  browser slot's requests come from modules, and a TypeScript host states its
  own through `SlotClient`'s optional `hostRelease`). A module that serves one
  runner may ignore it.

You answer with HTTP 200 and one of two bodies:

```json
{ "ok": true, "result": { "typeId": "Company", "displayName": "Company", "fields": [], "references": [] } }
```

```json
{ "ok": false, "error": { "code": "adapter_error", "message": "CRM timed out", "retryable": true } }
```

- An application failure is still HTTP 200, with `ok: false`.
- Non-200 is for transport faults only: 401 when authentication fails, 400 when
  the body is not a request envelope. Listen-Fire treats any non-2xx as a
  transport error, marked retryable (see [Limits](#limits-and-timeouts) for
  what that does today).
- Listen-Fire validates every `result` against the method's schema. A wrong
  shape fails the call and names the method and the offending path.

Types, fields and edges each have two names, and the two may differ:

- `typeId` (and a field's `fieldId`) is your own id. Listen-Fire hands a
  `typeId` back to `describe` and reads it in a reference's `targetTypeId`.
  Keep it stable. It is the type's one identity: two entry points with one
  `typeId` and any difference between them (a different `displayName`, or one
  readable and the other listenable) are refused, naming both, and one entry
  listed twice alike is one type.
- `displayName` (a reference's `name`, for an edge) is the natural name.
  Automations write it (`crm-[:Company]->`), and every other call names the
  type, field or edge by it: `recordType: "Company"`, the keys of `fields`,
  `edge: "Comments"`. It is not just presentation: renaming it breaks the
  saved automations that use it.
- `describe` may be asked by either name, so accept both. Simplest: give each
  type one name and use it for both.

Record ids are identity, and cross the wire unchanged.

## Transport

Every module kind — adapter, plugin, and every core slot (store, models, judge, files, limiter, browser, wake, ocr, secrets, movements) — is reached this one way: this envelope over HTTP. Where it listens decides how:

| where the module runs | its address | how |
|---|---|---|
| on the host's box, started by the host | `unix:<socket path>` | HTTP/1.1 on a Unix socket |
| on the host's box, where there are no sockets | `http://127.0.0.1:<port>/` | loopback TCP |
| elsewhere (a remote module: only a manifest on the host) | `https://…` | HTTPS |

- **A module the host starts** is told where to listen: `MODULE_SOCKET` (a socket path) when set, else `PORT` (`0` picks one). It requires `Authorization: Bearer <MODULE_TOKEN>` when that is set, and prints one line on its stdout once it answers: `listening unix:<socket path>`, or `listening <port>`.
- **A URL below a socket** (a file a module serves) is `http+unix://<socket path, percent-encoded>/<path>`.
- **A remote module** is an `lf-external.yaml` with `url:` (and `auth:` naming the install field holding its secret). A credential goes only over HTTPS, a socket or loopback.
- **The kit's call label.** Under `listen-fire modules test` only, each request to a module carries `x-listen-fire-kit-call`, naming the call ([Which call sent a request](#which-call-sent-a-request)). A module host of your own may ignore it.
- **Outgoing auth.** A remote module behind a platform's own sign-in (Cloud Run with IAM, a proxy) is reached with a second credential, set per install: `outgoing_auth: google-identity` sends a Google identity token for `outgoing_audience` (default: the URL's origin), minted by the metadata server; `outgoing_auth: bearer` sends `outgoing_token`. It goes in `outgoing_header`, by default `authorization`, or `x-serverless-authorization` when the module's own secret holds `authorization`. The module never sees these fields as settings.

## Versioning

The protocol's version is 2.N: a major, 2, and a minor, N, counted within it.

- **The major is a change in meaning.** A request carries `"protocolVersion": "2"` (the major alone). A server built on the reference kit answers any other with the error code `protocol_version`.
- **A minor is what hosts speak.** Each addition within version 2 that hosts speak (a method a host may call, a host behaviour) raises the minor hosts speak by one. An older server never lists the method, and an older host never calls it.
- **Your `manifest` answer carries both, as numbers:** `"protocolVersion": 2` and `"protocolMinor": N`.
  - The minor you state is what you need your host to speak: 0 unless your module relies on a host behaviour of a later minor, which its author declares (`protocolMinor` on the module's definition). The reference kits stamp it.
  - A method you offer never raises it, whatever minor introduced the method: a host calls only the methods it speaks, so an older host leaves a newer one alone and your module works there as before.
  - So rebuilding a module with a newer kit, or offering a newer method, never makes an older host refuse it.
  - An absent `protocolMinor` is unstated, read as 2.0. Every module published up to 0.12.5 states none.
- **What a host refuses, by name.** `listen-fire` and the engine speak 2.0 to 2.15. They refuse a manifest that states another major (newer or older), or a minor above 15. `listen-fire` reads a core module's manifest before any other method it asks of it: as `listen-fire drain` opens, for the modules it starts then, and at the first call otherwise. The text names the module, its package and version when the host finds them, what it speaks and what the host speaks, and what to upgrade. Installing probes your server the same way: Listen-Fire calls `manifest` with the secret and refuses it outside that range.
- **The floor stays 2.0 within the major.** A host reads every minor from 2.0 up, so a module that predates a feature still loads. A method a host needs a module to have is checked by name where it is needed, never by the stated minor, and the refusal names the minor that introduced it: `listen-fire serve` refuses a movements module that does not answer `movements.watch` (adapter protocol 2.1), and arming a polled listen fails on a store module that does not answer `work.enqueueIfAbsent` (adapter protocol 2.2).
- **An addition that names nothing in the manifest keeps the minor.** A new optional field or declaration is learned from the manifest, never from the version: a method is called only when it is listed in `methods`, and a declaration (`credentials`, `inbound`, `poll`, `periodic`) is acted on only when it is present. An older server sends neither and is unchanged; an older host ignores both.
- An install typed by hand before its secret is supplied stores the version its manifest file claims; the probe runs when the secret is linked. An install made by address has no such gap, since it is read with the secret.
- **Where it is held.** `MANIFEST_PROTOCOL_VERSION`, `PROTOCOL_VERSION` and `PROTOCOL_MINOR` (`packages/engine-contracts/protocol.ts`) hold the major and the minor, and a test holds them equal to the lines at the top of this page. The table of minors is `PROTOCOL_MINORS` there, and its Rust twin (`crates/module-wire`) is test-held equal to it. [The contracts index](README.md) lists what each release supports.

### Minors of version 2

| minor | what hosts speaking it add | since |
|---|---|---|
| 2.0 | everything before minors were counted | 0.12.0 |
| 2.1 | a `<slot>.watch` method ([Watching for changes](#watching-for-changes-slotwatch)) | listen-fire 0.12.2 |
| 2.2 | `work.enqueueIfAbsent` ([the store slot](store-slot.md)) | listen-fire 0.12.5 |
| 2.3 | a host behaviour: a polled source labels each poll event with its kind, `eventType`, and a host delivers an unlabelled one to the listen that polled it, with a notice ([Polled sources](#polled-sources-and-periodic-tasks)). An older host routes a labelled event correctly, so no module needs to state 2.3 | listen-fire 0.12.8 |
| 2.4 | `refreshEventSubscription` ([Event subscriptions that expire](#event-subscriptions-that-expire)) | listen-fire 0.12.10 |
| 2.5 | `awaitKeys`, arrivals on a delivery's reading, the `wake` door's arrivals, the store slot's `waits.*` (`waits.log` names it) ([Waiting on your system](#waiting-on-your-system-awaits)) | listen-fire 0.13.0 |
| 2.6 | arrivals for listens ([Reporting arrivals](#reporting-arrivals)): one on a root edge names no `key`; one may carry `parents`, `about`, `notFor`, `takenApplied`, `occurredAt` and, on its landing and each parent, `unknown`; the landing and each parent state their `recordType`, and an arrival that states none runs no listen. A host fires the listens on the edge it landed on. A polled listenable edge is polled as `poll({ edge, filter?, scope?, cursor? })`, once per connection, edge, taken filter and scope ([Polled sources](#polled-sources-and-periodic-tasks)); a pushed one is subscribed for as `ensureEventSubscription({ edge, filter?, scope?, callbackUrl, current? })`, once per the same ([Subscribing for an edge's arrivals](#subscribing-for-an-edges-arrivals)). Each head `awaitKeys` is asked about names its `recordType` where the host knows it. `checkInbound` may be handed `replayed: true`, when the host runs a request it kept itself again ([A module that checks its own inbound](#a-module-that-checks-its-own-inbound)); `inbound.captureHeaders` names the headers a kept request holds and `inbound.redactFields` the body and query fields it drops ([Declared inbound signatures](#declared-inbound-signatures)). **A module that uses any of these states `protocolMinor: 6`**: an older host would refuse a root arrival, judge without `unknown` or `recordType`, or keep a request whole | listen-fire 0.13.0 |
| 2.7 | host behaviours, additive: a poll's answer may say when the edge is next worth polling (`pollAgainAt`), and a host polls it then when that is sooner than its interval ([Polled sources](#polled-sources-and-periodic-tasks)); an arrival may say who acted (`actor`, as `extractActor` answers), and a run an arrival fires is handed its `about` and `actor` and stamped with its `occurredAt` ([Reporting arrivals](#reporting-arrivals)). An older host ignores both members (it polls on its interval and asks `extractActor`), so no module needs to state 2.7 | listen-fire 0.13.1 |
| 2.8 | a host behaviour, additive: a runner's requests to the slots it fills carry `hostRelease`, the release of the runner that sent it ([The envelope](#the-envelope)). A module serving runners of several releases answers each by its line; a request without it did not state its sender's release (a runner before 0.15.2, or a host or module that does not set it). An older module ignores the member, so no module needs to state 2.8 | listen-fire 0.15.2 |
| 2.9 | a host behaviour, additive: an actor identity may say the source system vouches for it (`proven`), and a host that offered an `Actor` field read it as `Actor.Proven`. Gone from 2.10. An older host ignores the member and reads the identity as not proven, so no module needs to state 2.9 | listen-fire 0.15.3 |
| 2.10 | a host keeps a pure plugin's answers ([Pure plugins and their answers](#pure-plugins-and-their-answers)): a listen's filter or a wait's `WHERE` may call a plugin whose spec says `pure: true`, the host keeps each answer by its plugin and arguments until the plugin's `maxAgeSeconds` passes (five minutes at most), and a module says an answer changed at the host's plugins door (`plugins.invalidate`). An older host keeps no answers, so it has none to forget: a module that invalidates states no minor for it. Hosts no longer call `getActorCandidates` or `extractActor`, and an actor identity has no `proven`: who acted is a claim on the landing ([Who acted](#who-acted)) | listen-fire 0.16.0 |
| 2.11 | a host behaviour, additive: `listen-fire` records whether a failed write was applied, from the error codes `write_not_applied` and `write_may_have_applied` ([Errors](#errors)), and `listen-fire runs rerun` refuses a run whose write may have been applied. The Node engine reads either code as a failed write and records no kind. A module states no minor for it: an older host reads either code as a plain failure | listen-fire 0.16.6 |
| 2.12 | a host behaviour, additive: an answer may carry `requests`, how many web requests the call sent ([Spend](#kinds-settings-spend-and-the-hosts-models)); the last page of `iterateRelatedPage` may carry `more: true`, and an edge may declare a `ceiling` ([Paging](#paging), [describe](#describe)); and the host refuses an answer above its answer cap, 16 MiB by default ([Limits and timeouts](#limits-and-timeouts)). A module states no minor for it: an older host ignores `requests`, `more` and `ceiling`, and has no cap | listen-fire 0.18.0 |
| 2.13 | a host behaviour, additive: a `resolveEntity` candidate may carry `exact`, a boolean saying the module's own rule did or did not find this record, and a candidate marked exact is taken without the judge ([resolveEntity](#resolveentity)). A module states no minor for it: an older host ignores `exact` and asks the judge as before | listen-fire 0.18.0 |
| 2.14 | a manifest declaration, additive: a credential may be declared `jwtBearer`, whose token listen-fire makes from a key ([Credentials](#credentials)). An older host refuses the manifest as it reads it | listen-fire 0.18.0 |
| 2.15 | a host behaviour, additive: the answer to a write (`createRecord`, `updateRecord`, `deleteRecord`, `linkRecords`, `unlinkRecords`) may carry `warnings`, plain texts that are each a warning on the run ([Warnings on a write](#warnings-on-a-write)). A module states no minor for it: an older host ignores the member | listen-fire 0.18.1 |

A module offering one of these methods states no minor for it. Until 0.12.9 the kits stamped a module with the minor of the methods it offered; from 0.12.10 they stamp only what its author declares.

The first `listen-fire` that reads `protocolMinor` is 0.12.6. A `listen-fire` up to 0.12.5 ignores the field and loads the module as before.

## Authentication

Listen-Fire sends your secret on every call. Your manifest picks how:

| `authStrategy` | Header Listen-Fire sends |
|---|---|
| `{ "kind": "bearer" }` | `Authorization: Bearer <secret>` |
| `{ "kind": "shared_secret" }` | `x-listen-fire-adapter-secret: <secret>` |
| `{ "kind": "shared_secret", "header": "x-acme-key" }` | `x-acme-key: <secret>` |

- Check the header on every request; answer HTTP 401 when it is missing or wrong.
- The secret is entered at install time and stored encrypted. It never goes in
  the manifest.
- The secret belongs to the INSTALL: every call to your server carries it,
  whichever user the call acts as. Who the call acts as at your provider
  rides separately, as the request's `credential`
  ([Credentials](#credentials)).
- Every call to your server carries `x-listen-fire-team: <team id>`, the UUID of
  the team whose install is calling. A server that serves several teams learns
  from it which one. It is not a credential: authenticate by the secret.
- When your server calls Listen-Fire (the push doors), it sends the same secret.
  The team header is optional there; send it only to disambiguate a secret
  shared across teams. See [the door](#the-door-you-call).

## The manifest and installing

The manifest file registers your server with a team:

```json
{
  "protocolVersion": 2,
  "protocolMinor": 0,
  "adapterType": "acme_crm",
  "displayName": "Acme CRM",
  "description": "Our internal CRM.",
  "baseUrl": "https://crm.acme.example/listen-fire",
  "authStrategy": { "kind": "bearer" },
  "supportedTriggers": ["webhook"],
  "runtimeCapabilities": {
    "traversal": { "incoming": false, "edgeProperties": false },
    "resources": false
  },
  "methods": [
    "listEntryPoints", "describe", "resolveEntity", "getFieldValue", "getRelated",
    "iterateRelatedPage", "createRecord", "updateRecord", "deleteRecord",
    "preprocessInbound", "listEventTypes", "awaitKeys",
    "ensureEventSubscription", "removeEventSubscription"
  ]
}
```

- `adapterType` is the slug an automation connects (`crm = connect #acme_crm using acme`). One install per slug per team. Charset: `^[a-z][a-z0-9_]*$` (ASCII lower case).
  It may not be a name a built-in adapter answers to (`slack`, `gmail`,
  `inbound_email`, `kg_mutation`, …, in any casing), nor `callback` or `ask`:
  the install is refused.
- `methods` lists exactly what you implement. Listen-Fire never calls an
  optional method you did not list.
- A host that installs by address (the hosted platform) calls your `manifest`
  method with the secret and stores that answer as the install. `methods`,
  `supportedTriggers`, `runtimeCapabilities` and the declarations come from
  it, and change only when the install is refreshed. A manifest file is what
  `lf` and older installs use; keep it equal to your server's answer.
- `supportedTriggers` is `["webhook"]` if your system announces events, else `[]`.
- `description` (optional): one or two sentences about your system. An
  author's editor shows it when they hover your adapter or a connection to it.
- `positionArgs` (optional): `[{ name, optionsFrom, label? }]`, the construction
  args that pin an entry position (an Airtable `base`). A program writes one on
  the connection (``connect `@lf/airtable` using acme { base: "CRM" }``); the host
  describes the module once per value a program constructs it with, and sends
  that value on every call of the connection as `"settings": { "base": "CRM" }`.
- `introspectedSchema` (optional): `true` when your schema comes from the
  connected account (Airtable's tables and fields, a spreadsheet's tabs), so
  describing it needs a credential and costs calls to your system. Leave it out
  when the schema is yours alone. `listen-fire modules show` tells an author
  which, and a module with a live schema is summarised without describing it.
- `resendWindowSeconds` (optional): how long, in seconds, your system may
  re-send an arrival it already sent (Stripe retries an event for three days).
  An hour when you declare none. The host keeps each arrival's identity that
  long, apart from the arrival itself, and drops a repeat inside it, even one
  that comes after the arrival was swept from the log. It is a default: the
  operator's `lf.yaml` overrides it per module (`resendWindow: { stripe: 7d }`).
  A value that is not a positive whole number is refused.
- `listenSettingsBecome` (optional): how a 0.12 settings listen on your module
  (`listen to gh { events: ["mention"] }`) becomes a 0.13 traversal, so
  `listen-fire upgrade` can rewrite one: `{ path, aliases, paramFrom?, keys }`.
  `path` is the edges from the connection to the edge its events arrive on
  (`["Notifications"]`), `aliases` one per edge, `paramFrom` the record type a
  fired function's parameter was typed as (retyped by the landing), and `keys`
  each settings key's hop, field and comparison
  (`{ "events": { "hop": 0, "field": "Reason", "op": "in" } }`, with `values`
  where a settings value is spelled otherwise on the field). The comparison is
  `eq`, `neq`, `in`, `contains` (a member of a list field; several values are an OR
  of them, `labels: ["INBOX", "SPAM"]` becoming
  `List.includes(m.Labels, "INBOX") OR List.includes(m.Labels, "SPAM")`) or `type`. The upgrade turns
  that listen into `listen to gh-[n:Notifications WHERE n.Reason IN ["mention"]]->`.
  A module whose records hold their row before and after a change says
  `fieldChange`: the hop, the two settings keys that name a field and the value
  it came to hold, and the record's fields holding the row as the change left
  it and as it was (Airtable's
  `"fieldChange": { "hop": 2, "field": "field", "becomes": "becomes", "current": "Current", "previous": "Previous" }`).
  Each row is tested present before a field is read through it (a created row
  has no previous). With a value, the rewrite is
  `exists(c.Current) AND c.Current.Stage == "Interview" AND (NOT exists(c.Previous) OR c.Previous.Stage != "Interview")`.
  A field alone is the field changed, an absent row's field counting as absent:
  `(exists(c.Current) AND exists(c.Previous) AND c.Current.Stage != c.Previous.Stage) OR (exists(c.Current) AND NOT exists(c.Previous) AND exists(c.Current.Stage)) OR (NOT exists(c.Current) AND exists(c.Previous) AND exists(c.Previous.Stage))`.
  A value with no field narrows nothing. Where the host narrowed the path's hops by
  their WHEREs, the field is checked against the narrowed row and the fired
  parameter is retyped to the narrowed landing.
  A key may also say `absent`, what a listen that left it out meant, as a
  settings value (`"absent": ""` for an inbox's own mail, a list for the
  events a listen with none heard): the rewrite of such a listen compares it,
  so the traversal hears what the listen heard. `"lowercase": true` says your
  module compared the key's values lowercased, so the rewrite writes them so.
  `"absentField"` names the field `absent` is compared on when leaving the key
  out meant something about another field (gmail's `labels` left out of a
  `label_added` listen meant the mailbox's own labels: `Label Type == "user"`).
  When your events arrive on more than one edge, `byEvent` maps an event to the
  mapping a listen naming it becomes instead (`{ "label_added": { "path":
  ["Labelings"], … } }`), with `events` spent choosing it; a listen that leaves
  `events` out chooses by the `absent` of the top mapping's `events` key, and
  takes the top mapping when that names none (or none of them is mapped). One naming
  events of two mappings has no rewrite (its author writes one listen per
  edge), and nor has one naming an event `byEvent` does not beside one it
  does. Events of one edge whose mappings differ only by keys one compares
  besides take the mapping that compares least (Slack's `message` with
  `app_mention`: a mention is a message). Several values of a `contains` key become an OR of `List.includes` tests: the
  rewrite is safe only when the field declares `containsAny`. A rewrite is offered only when every literal it writes is one the field's
  owned scalar takes. A `values` entry of `null` says that value narrowed
  nothing, so the key compares nothing (GitHub's
  `"participating": { …, "values": { "true": true, "false": null } }`: `false`
  heard every thread); `true` and `false` are looked up by their text. Where a
  mapping hears otherwise than the settings listen did, say so in `changed`
  (gmail's `label_added`: a label removed and added again now runs the listen
  again): a listen taking it is told the note and rewritten only under
  `listen-fire upgrade --all`. Where its events also arrive on other edges,
  name each path in `alsoArrivesOn` (Slack's `message`: a thread reply arrives
  on `["Channels", "Messages", "Replies"]`): a listen taking it has no
  rewrite and is told to write one listen for each edge. A connection positioned at a member (an Airtable `base`)
  stands on the hops its position keys map to. A path naming an edge you do
  not describe, a key mapped past the path, an `eq`/`in` key with no `field`,
  `lowercase: true` on a `type` key, an `absent` the key cannot compare (on a
  `type` key, several values on an `eq` or `neq` key unless each is a `byEvent`
  event, which it then only chooses by, a value its `values` do not spell,
  an `absentField` with no `absent`), or a `fieldChange` past the path or on a
  key the mapping also maps, in the mapping or any `byEvent` one, is refused when the module is described. A listen with a key you do not map is left for its author.
- `listensLimitedBefore` (optional): the release before which a host may have
  let only some senders set a listen on your module off (`"0.16.0"`, Slack's:
  the hosted platform let only registered team members set one off). From it
  only a listen's filter decides. An upgrade from an older compatibility key
  tells each listen on your module whose filter calls no limiting function
  (`MOV_LISTEN_NOW_OPEN`). Omitted: no host ever limited your listens.
- `retiredSettings` (optional): connection settings your module no longer
  reads, `[{ "name", "instead" }]`. A host refuses a connection that still
  holds one, with `instead` in the message (Slack's `drop_own_messages`:
  ``NOT m.`Sent By This App` `` on each listen). Why: a setting is kept with
  the connection, outside any movement, so no upgrade can rewrite it.
- Optional fields: `handbookSection` (`{ title, content }`, prose the authoring
  handbook shows about your system), `vocabulary` (an icon and event phrasing),
  `webhookEventTypeId`.
- Optional module declarations: `credentials`, `inbound`, `poll` and
  `periodic` ([Modules](#modules-credentials-signatures-and-schedules)).
- What a listen on your adapter may say is the edges you declare listenable
  ([Declaring a listenable edge](#declaring-a-listenable-edge)). The 0.12
  declarations `subscribableEvents`, `defaultSubscribedEvents`,
  `listenConfig` and `subscriptionScopeKeys` are retired in 0.13: a host
  refuses a manifest that still declares one, naming it.

Install it on the **Adapters** page, pasting the manifest and the secret
together. An agent can instead give the user a link to enter the secret
out of band.

## Methods

Required: `manifest`, `listEntryPoints`, `describe`, `resolveEntity`,
`getFieldValue`, `getRelated`, `createRecord`, `updateRecord`, `deleteRecord`.
A pure sink returns `null` and `[]` from the reads; a read-only source can
throw from the writes. Everything else is optional and declared in `methods`.

Each example shows `params` → `result` (the `result` inside `ok: true`).

### manifest

`{}` → the same declarations as the manifest file:

```json
{
  "protocolVersion": 2,
  "adapterType": "acme_crm",
  "supportedTriggers": ["webhook"],
  "runtimeCapabilities": { "traversal": { "incoming": false, "edgeProperties": false }, "resources": false },
  "methods": [
    "listEntryPoints", "describe", "resolveEntity", "getFieldValue", "getRelated",
    "iterateRelatedPage", "createRecord", "updateRecord", "deleteRecord",
    "preprocessInbound", "listEventTypes", "awaitKeys",
    "ensureEventSubscription", "removeEventSubscription"
  ]
}
```

The hosted product reads only `protocolVersion` from it (see
[installing](#the-manifest-and-installing)). `listen-fire`, which has no manifest file,
reads every declaration from it, the listen declarations included.

`webhookEventTypeId` (a string) is optional.

### listEntryPoints

`{}` → the types an automation can start from:

```json
[
  { "typeId": "Company", "displayName": "Company", "writable": true, "readable": false, "listenable": true, "collectionName": "Companies",
    "description": "A company. A listen on `Companies` is delivered each one somebody creates in the CRM." },
  { "typeId": "Comment", "displayName": "Comment", "writable": false, "readable": false }
]
```

- `writable`: automations may create this type.
- `readable`: automations may enumerate it from the root.
- `listenable` (optional): you announce arrivals on the instance's own edge to
  this type, named by `collectionName` (else `displayName`): a listen can start
  there (`cron-[t:Ticks WHERE t.Schedule == "0 9 * * 1"]->`). The edge exists
  whether or not the type is `readable`. It takes every key
  [a listenable reference](#declaring-a-listenable-edge) takes.
- Publish every type your edges reach, even one only reached along an edge
  (`Comment` above), so it is named.
- `description` (optional): what a record of this type is. An author's
  editor leads with it when they hover the type, a walk to it or a
  parameter holding one. A `description` on the type's `describe` answer
  wins over this one.

### describe

`{ "typeId": "Company" }` → one type, or `null` if unknown:

```json
{
  "typeId": "Company",
  "displayName": "Company",
  "fields": [
    { "fieldId": "Name", "displayName": "Name", "kind": "string", "writable": true, "required": true,
      "description": "The company's legal name." },
    { "fieldId": "Description", "displayName": "Description", "kind": "string", "writable": true, "required": false }
  ],
  "references": [
    { "fieldId": "Comments", "name": "Comments", "targetTypeId": "Comment", "cardinality": "many",
      "direction": "outgoing", "writable": false, "listenable": true, "identity": "Id",
      "sequenced": "chronological",
      "description": "What people said about the company, oldest first." }
  ]
}
```

- A field's `kind` is one of `string`, `number`, `boolean`, `date`,
  `file`, `json`, `enum` (with `enumValues`), `owned` (with `owned`),
  `record` (with `record`), or `reference` (an edge, not a value). `record`
  holds a record as its value, read on with `.` and never fetched (a
  change's row before and after): `"record": { "typeId": "Candidates" }`
  names its type, and it reaches the catalog as
  `{ "kind": "record", "position": { "kind": "position", "position": "<that type's displayName>" } }`.
  A field of kind `record` that names no type is refused, naming the field.
  `json` is for a field whose content the system itself does not define. A
  program that reads it gets a value with no type, and is asked to convert
  it where a plain value is needed (`MOV_JSON_OPAQUE`), so describe the
  record as a `record` field wherever the system defines it.
  `"mayBeAbsent": true` says a record may lack the field (a change's row
  before, on a created row): it reaches the catalog as
  `{ "kind": "maybeAbsent", "of": … }`, and a read of it may be absent.
  `"brands": ["claim:email/address"]`, on a field of kind `string` or
  `number` only, says your module vouches for the value under those names. It
  reaches the catalog as `{ "kind": "branded", "of": "text", "brands": […] }`
  (inside `maybeAbsent` and `list` when those apply), and a brand narrows the
  type as TypeScript's intersection does. A name is compared whole, never
  parsed. A field of another kind that declares `brands`, or an empty list,
  is refused. `owned` is a named scalar your module
  owns and parses, a cron schedule or a mailbox key:
  `"owned": { "name": "Cron", "allowPattern": "^…$", "format": "cron" }`,
  `allowPattern` being optional, the least you say of its values. `format`,
  also optional, says your values are written in a format the checker knows,
  so it refuses a literal as you would: `"cron"` (a five-field schedule) or
  `"timeZone"` (an IANA zone). The checker chooses that check by `format`
  alone, never by the scalar's name. It reaches the catalog as
  `{ "kind": "owned", "name": "Cron", "owner": "<your adapterType>", "format": "cron" }`. A
  field of kind `owned` that names no scalar is refused, naming the field.
  Any field may declare `changedIn` (`{ "release": "0.13.0", "note": "…" }`):
  a release of yours changed what the field holds (gmail's `Labels`: label
  names where they were ids), so a check for an upgrade from before that
  release warns (`MOV_FIELD_MEANING_CHANGED`) wherever a program reads it.
  `changedIn.unchangedValues` (optional, a list of strings) names the values
  that mean what they always did (gmail's own labels, `INBOX`, `UNREAD`, …):
  a comparison of the field with literals that are all among them
  (`==`, `!=`, `List.includes`, `IN`) is not warned, and the checker only compares
  the literal with the list. The pin stays until the author has checked each read and confirmed the
  upgrade (`--all`). A field with any other `kind` is silently dropped, and the
  type's position is then left open: automations may read any field name
  off it unchecked. Add `"cardinality": "many"` for a list.
- `required` and `mayBeAbsent` answer two questions. `required` is for writes:
  `true` says a write must give the field. `mayBeAbsent` is for reads:
  `true` says a read may find the field missing, so the checker types it as
  possibly absent and a program tests it before using it. A field a read may
  find missing needs `"mayBeAbsent": true`, whatever `required` says:
  `"required": false` says nothing about reads, and without `mayBeAbsent` a
  test such as `hp != null` is reported as always true
  (`MOV_PRESENCE_TEST_CONSTANT`). A field every create must give but a read
  can miss:
  `{ "fieldId": "Hp", "kind": "number", "writable": true, "required": true, "mayBeAbsent": true }`.
- `enumValues` and `knownValues` list a text field's values. `enumValues`
  (with `"kind": "enum"`) is a closed list: a literal not in it is an error
  (`MOV_ENUM_UNKNOWN_VALUE`), with a suggestion. Add `"cardinality": "many"`
  for a list of tags, each checked against it:
  `{ "fieldId": "Tags", "kind": "enum", "enumValues": ["cursed", "heavy"], "cardinality": "many" }`.
  `knownValues` (with `"kind": "string"`) is an open list, for values your
  module can name but may not name all of, such as channel names: a literal
  not in it is a warning (`MOV_VALUE_UNLISTED`), because it may be new.
  `knownValuePattern` (a regular expression) keeps matching values, ids for
  example, from warning. Declare a list closed when the set is yours: a
  misspelt tag in a listen on an open list only warns, and the listen never
  fires.
- Fields and references pass through with whatever extra keys you declare.
  On a writable field Listen-Fire reads `functions`: the functions the field
  offers as its value, each by its `name`. A program
  calls one by that name, in any letter case, inside the value it writes to
  that field, and the run answers it with `invokeFieldFunction`; the check
  refuses the name anywhere else.
  On a reference Listen-Fire reads:
  - `readable` — defaults to true; `false` marks a write-only edge;
  - `cardinality` and `neverEmpty` — how many records the edge holds off one record: `"many"` any number (the default), `"one"` at most one, `"one"` with `"neverEmpty": true` exactly one. The checker types a read by it, and since 0.17 the engine fails the run when the module answers otherwise: two records for a `"one"` edge, or none for a `neverEmpty` one. Never derive `neverEmpty` from `required`, which is a rule about writes. A module that reads a vendor's history answers only the current value on a `"one"` edge. `neverEmpty` beside `"many"` is refused, saying why. A host that does not read it treats the edge as many;
  - `ceiling` (optional, a whole number of 1 or more) — the most records one
    walk of the edge answers: the module cuts the list there. A module that
    declares it says so on the last page when its ceiling, not the walk's
    `limit`, ended the list (`more`, under [Paging](#paging)). The checker
    warns a hop over the edge with no `LIMIT` within the ceiling, or with an
    `orderBy` other than the edge's `naturalOrder` (`MOV_WALK_CEILING`), and
    a run fails a walk that was cut and did not reach its `LIMIT` in that
    order. A module whose ceiling an operator can raise declares
    the ceiling its settings give. Gmail's `search_ceiling` is one;
  - `writable` — only an explicit `true` allows creating along the edge;
    absent means read-only;
  - `listenable`, `cursor`, `identity`, `version` (see
    [awaits](#waiting-on-your-system-awaits));
  - `literalsFrom` (optional) — fields of what lands on the edge that take
    the text literals the write it hangs off wrote at a path. For example,
    `[{ "at": ["Actions", "Value"], "from": "Buttons[].Value" }]` makes each
    action's `Value` one of the `Value`s of the buttons that message was
    written with. `at` walks from the landing by reference names and ends at
    the field; `from` names the write's field by `displayName`, `[]` going
    into each entry of a list and `.` into a field of an entry. The field
    must be a single text field, and every reference on the way must land on
    one type. A `literalsFrom` that breaks either rule, or whose `from` does
    not parse, is refused when `listen-fire` describes your adapter.
  - `answerShapeFrom` (optional) — the field of the write the edge hangs off
    that names a node the program declares. For example, a question's
    `Answers` with `"answerShapeFrom": "Fields"` lets a program write
    `Fields: Refund` (after `node Refund { Approve: <boolean> }`), and each
    answer then has `Approve`, typed boolean, beside the landing's own
    fields. The field must be a single writable `json` field of the type the
    reference is on: your `createRecord` receives the node's fields there,
    `{ "fields": { "Approve": "boolean" } }`, each a field type as this page
    spells them. The reference must land on one type. One that breaks either
    rule is refused when `listen-fire` describes your adapter. The records
    you report landing on the edge carry those fields.
- `description` (optional) on the type, a field or a reference: what it is,
  in a sentence. An author's editor shows it when they hover the record, the
  field or the walk along the reference. A write-only field's description is
  also quoted when an automation tries to read it, so say there where the
  value can be read instead.
- `deletable` (optional, on the type): `true` says your `deleteRecord`
  removes a record of this type. Absent means no. A `delete` of a type that does not say `"deletable": true`
  is refused before the automation is saved (`MOV_DELETE_NOT_DECLARED`);
  automations pinned to an earlier version are unaffected.
- `refusals` (optional, on the type): the ways your system may refuse a write
  of a record of this type, each a `{ kind, description?, fields? }`. A `kind`
  is the name a program handles the refusal by (`LegalHold`). `fields` names
  what you say of the refusal, each as `{ kind, cardinality? }`: `kind` is
  `string`, `number`, `boolean`, `date` or `datetime`, and `cardinality:
  "many"` makes it a list. The name of a field may not be `Kind` or `Message`,
  which every refusal already carries. Two kinds that share a field name give
  it one type. A kind that is empty or declared twice is refused too. A descriptor
  that breaks one of these is refused when a project is checked, naming the
  type and the kind. Absent means the type declares none, and a refused write
  fails the run as before. It is learned from the description, so the minor
  stays as it is.
- `pinned` (optional, on a field): `true` says a read of this type must pin
  the field in its `WHERE` with `==`, because your `getRelated` takes it as
  an argument of the read rather than filtering records it could list (an
  MCP tool's required input). Each pinned field must be stated as
  `r.<field> == <value>` among the `WHERE`'s `AND`-joined conditions, where
  the value is a literal or a name in scope, and the `WHERE` must be one
  Listen-Fire sends you: one that calls no function and tests no `EXISTS`.
  A read that does not do this is refused before the automation is saved
  (`MOV_HOP_PIN_REQUIRED`), naming the fields and the form to write. Writes
  of the type are unaffected. Read the values out of the `where` you are
  sent, and return them on each record: Listen-Fire applies the `WHERE`
  again to what comes back.
- `listEntryPoints` and `describe` are asked once per connection the
  automations make, carrying that connection's credential: two connections
  of your module (two workspaces, two servers) may answer different types,
  and each is checked against its own. A check costs one round of them per
  connection.
- `edgesFrom` (optional) replaces `describe` for nested systems: `{ position, cursor? }`
  → `{ descriptor, targetPositions?, nextCursor? }` or `null`. The adapter
  handbook's schema chapter covers it.

### resolveEntity

Decides whether a record Listen-Fire is about to write already exists.

```json
{
  "record": { "Name": "Vireo Robotics" },
  "recordType": "Company",
  "candidates": [],
  "constraints": { "any": [ { "all": [ { "field": "Name" } ] } ] }
}
```
→
```json
{ "candidates": [ { "adapterType": "acme_crm", "externalId": "company-7", "recordType": "Company", "data": { "Name": "Vireo Robotics" } } ] }
```

Return `{ "candidates": [] }` when nothing matches; Listen-Fire then creates.

A candidate may carry `exact`, a boolean, when the module's own rule is richer than "equal, case ignored". `true` says the module's rule found this record, so Listen-Fire takes it without asking the judge; `false` says never to take it without the judge, even when its fields equal the written ones; a candidate with no `exact` is compared with the fields of the `unique by` as before. Exactly one exact candidate is taken, even beside near ones; two exact candidates go to the judge. A candidate whose `exact` is not `true` or `false` fails the write by name. An older host ignores the member, so a module states no minor for it.

### getFieldValue

```json
{
  "position": { "adapterType": "acme_crm", "recordType": "Company",
                "identity": { "kind": "stable", "recordId": "company-7", "data": { "Name": "Vireo Robotics" } } },
  "fieldId": "Name"
}
```
→ `"Vireo Robotics"` (any JSON value, or `null`).

A position is how Listen-Fire hands a record back to you: the `recordType`,
your `recordId`, and the `data` you attached when you returned it. Read from
`data` when you can; it saves a call to your system.

A position an automation produced, rather than read from you, also carries
`originRef` (its `kind` is `extract`, `transform` or `resource`) and may carry
`evidence` and `resources`. You may ignore all three. A file ref inside them
is in the wire's spelling ([Files](#files)): its owner type and handle, never
Listen-Fire's credential or construction args.

### getRelated

```json
{
  "position": { "adapterType": "acme_crm", "recordType": "Company", "identity": { "kind": "stable", "recordId": "company-7" } },
  "fieldId": "Comments",
  "direction": "outgoing"
}
```
→
```json
[ { "position": { "adapterType": "acme_crm", "recordType": "Comment",
                  "identity": { "kind": "stable", "recordId": "comment-1", "data": { "Text": "approved" } } } } ]
```

- Every position you return must name its `recordType`; a typeless one is rejected.
- `where`, `orderBy` and `limit` may arrive as hints. You may ignore them;
  Listen-Fire applies them again. If you apply one, hold to these:
  - Take the `limit` only when you applied every test exactly. Where you
    could not, answer more records than the `limit`; Listen-Fire cuts.
  - Never apply a test more narrowly than the program wrote it. A record you
    leave out is a record the program never sees.
  - A module read page by page returns its pages in the order the edge
    declares (`naturalOrder`, if it declares one), and Listen-Fire may stop
    asking before the last page (see [Paging](#paging)).
- `fields` may arrive too: the fields the program reads from the records of
  this step. Send those values with each record and Listen-Fire reads them
  without a `getFieldValue` call per record (see
  [Fields with a record](#fields-with-a-record)).
- For a large collection, implement [`iterateRelatedPage`](#paging) too.

#### Fields with a record

A program that runs `crm-[c:Companies WHERE c.Stage == "Open"]->` over 2,500
companies reads `Stage` 2,500 times. Without this, each read is a
`getFieldValue` call to you. The request names the fields instead:

```json
{ "position": { "…": "…" }, "fieldId": "Companies", "direction": "outgoing",
  "fields": ["Stage", "Name"] }
```
→
```json
[ { "position": { "adapterType": "acme_crm", "recordType": "Company",
                  "identity": { "kind": "stable", "recordId": "company-7", "data": { "…": "…" } } },
    "fields": { "Stage": "Open", "Name": "Vireo Robotics" } } ]
```

- Each string in `fields` is exactly the `fieldId` a `getFieldValue` call for
  that record would carry. Key your answer by the same strings.
- A value is what you would answer to that `getFieldValue` call. `null` says
  the field is empty.
- Leave a key out and Listen-Fire asks for it with `getFieldValue`, as before.
  You may ignore `fields` altogether.
- Send only a value you would answer from the `data` on the record. Leave out
  a field you would ask your system for: Listen-Fire may keep the value you
  sent for the rest of the run. It stops using it when the program refreshes
  the record, or writes to it through the handle the value came with.
- A field that holds a file is always asked for.
- The items of an [`iterateRelatedPage`](#paging) answer carry `fields` the
  same way.

Listen-Fire trusts what you send, as it trusts every other answer.

### createRecord

```json
{
  "recordType": "Company",
  "fields": { "Name": "Vireo Robotics" },
  "mutationContext": { "source": { "type": "structured_input" }, "occurredAt": "2026-10-07T09:54:31Z" },
  "parentLinks": [ { "recordType": "Deal", "externalId": "d_1", "edgeName": "Company" } ]
}
```
→
```json
{ "adapterType": "acme_crm", "externalId": "company-1", "recordType": "Company", "data": { "Name": "Vireo Robotics" } }
```

- `fields` is keyed by your field display names.
- `parentLinks` (optional) are parents to attach the new record to, along the named edge.
  A link may carry `data`: the parent's own payload, in its adapter's shape.
- Optional inputs: `evidence` (per field), `resources`, `bridgeToExternal`.
- The `data` you return is what an automation reads off the written record,
  and what [`awaitKeys`](#awaitkeys) later receives as `headData`.
- Optional outputs: `url`, `events`, `warnings` ([Warnings on a write](#warnings-on-a-write)).

### updateRecord

The `createRecord` input plus `externalId` →

```json
{ "adapterType": "acme_crm", "externalId": "company-1", "recordType": "Company", "data": { "Name": "Vireo" }, "association": "none" }
```

- If the record is gone, return `{ "notFound": true }`; do not throw.
- `association` says what became of the `parentLinks`: `made`, `already`,
  `unsupported` (you cannot attach an existing record along that edge) or
  `none` (no parent was named). Omitted, it reads as `unsupported`.
- The answer may carry `warnings` ([Warnings on a write](#warnings-on-a-write)).

### deleteRecord

`{ "recordType": "Company", "externalId": "company-1", "mutationContext": { … } }` → `{}` (optionally `{ "events": [] }` or `{ "warnings": [] }`).

Asked only for a type whose descriptor says `"deletable": true`: under
an automation cannot delete any other.

### Warnings on a write

The answer to `createRecord`, `updateRecord`, `deleteRecord`, `linkRecords` and `unlinkRecords` may carry `warnings`: a list of plain texts, with no kind and no code. The write has landed; each text says what the module did short of what was asked, for example `"Affinity refused the domain 'acme..com'; the company was written without it"`.

- Each text is a warning on the run, code `MOVENG_WRITE_WARNING`, whose message names the adapter, the record type and the record: `crm Company company-1: <text>`. For a link or an unlink the record is the one the edge starts from. `listen-fire runs show` prints it under the write, and `--json` lists it in the run's trace.
- An empty list traces nothing.
- A write that fails after its answer (an update that answers `association: "unsupported"` is the one case) has no result to carry the warnings on, so they are traced where the failure is raised, ahead of the failed write's own entry.
- A `warnings` that is not a list of text keeps the write, on either host: the wire passes it through unread, and the engine traces one warning, `the module answered warnings that are not a list of text`.
- A host records what the module sends: there is no cap on the number of warnings or the length of one.
- What a host does with them beyond the run is the host's. It may feed them to its own `system` unit as events.
- A host that does not know the member ignores it, so a module states no minor for it.
- A module that lets a write through partly and wants a way to refuse instead names its own setting. The contract defines none.

### Optional methods

| Method | params | result |
|---|---|---|
| `iterateRelatedPage` | `getRelated` params + `cursor?` | `{ items, nextCursor? }` ([Paging](#paging)) |
| `awaitKeys` | `{ edge, heads: [{ recordId, headData?, recordType? }] }` | `[{ key }` or `{ gone: true }]`, one per head ([awaits](#awaitkeys)); adapter protocol 2.5 |
| `resolveAwait` | `{ recordId, edge, headData? }` | `pending` / `landed` / `empty` ([the key form](#the-key-form-before-25)) |
| `wakeKeys` | `{ raw }` | `string[]` ([the key form](#the-key-form-before-25)) |
| `preprocessInbound` | `{ raw, checkpoint? }` | `{ arrivals, checkpoint? }` — **required** to receive webhooks through the [host door](#inbound-through-the-host-door) ([Reporting arrivals](#reporting-arrivals)) |
| `listEventTypes` | `{}` | `[{ tag, positionType, match? }]` |
| `ensureEventSubscription` | `{ edge, filter?, scope?, callbackUrl, current? }` ([Subscribing for an edge's arrivals](#subscribing-for-an-edges-arrivals)); adapter protocol 2.6 | `{ externalId?, secret, expiresAt? }` |
| `removeEventSubscription` | `{ edge, filter?, scope?, callbackUrl, externalId? }`; a webhook a 0.12 listen registered is removed as `{ callbackUrl, externalId?, scope? }` | `null` |
| `refreshEventSubscription` | `{ edge, filter?, scope?, externalId }` | `{ expiresAt? }` or `null` ([Event subscriptions that expire](#event-subscriptions-that-expire)); adapter protocol 2.4 |
| `readRecord` | `{ recordType, externalId, fieldIds? }` | the record's fields, or `null` (lets an update with no changes be skipped) |
| `linkRecords` / `unlinkRecords` | `{ from: { recordType, externalId }, edgeName, to: { … }, mutationContext }` | `{ created }` / `{ removed }` |
| `resolveFileRef` | `{ ref }` | `{ url, contentType? }`, or `{ stored, contentType? }` from a component ([Files](#files)) |
| `translateFilter` | `{ expression, entityType }` | `{ native, residual }` |
| `getDedupRules` | `{ typeRef }` | `{ constraints }` or `null` |
| `describeOpaqueId` | `{ fieldPath, value }` | a label, or `null` |
| `invokeFieldFunction` | `{ recordType, fieldId, functionName, args: { instructions, data } }` | the composed value |
| `edgesFrom` | `{ position, cursor? }` | see [describe](#describe) |
| `poll` | `{ edge, filter?, scope?, cursor? }` | `{ arrivals, cursor?, pollAgainAt? }` ([Modules](#polled-sources-and-periodic-tasks)); needs `poll` declared; adapter protocol 2.6 (`pollAgainAt` 2.7) |
| `refreshCredential` | `{}` | `{ fields }` ([Modules](#credentials)); needs `credentials` declared |
| `runPeriodic` | `{ name }` | `null` ([Modules](#polled-sources-and-periodic-tasks)); needs `periodic` declared |
| `checkInbound` | `{ request, secret?, checkpoint?, replayed? }` | `accepted` / `refused` / `reply` ([Modules](#a-module-that-checks-its-own-inbound)); needs `inbound.scheme: module` |

### Event subscriptions that expire

Some sources let a subscription lapse unless it is renewed (Airtable's
webhooks expire 7 days after their last refresh). Such a module says when:

- `ensureEventSubscription` answers `expiresAt` (an ISO time) beside
  `externalId` and `secret`.
- It lists `refreshEventSubscription`, which extends the subscription named by
  `externalId` (and `scope`) and answers its new `expiresAt`.

`listen-fire` keeps each subscription's `expiresAt` and refreshes it a day before then,
or halfway there when less than two days remain. The refresh is a work row
(`refresh_subscription`), so `listen-fire serve` runs it on its tick, and `listen-fire drain`
takes it in a scale-from-zero deployment, whose wake slot is told when it is
due. A refresh that fails is said once and tried again 15 minutes on. A
subscription whose `expiresAt` has passed has lapsed: `listen-fire` registers it anew
(`ensureEventSubscription` with no `current`) and keeps the new id and secret.
A module that answers no `expiresAt` is never refreshed.

`listEventTypes` example — the CRM's one event, delivered as a `Company`:

```json
[ { "tag": "company.created", "positionType": "Company" } ]
```

## Waiting on your system (awaits)

An automation can wait for something to happen in your system:

```
c = write crm-[:Company]-> { Name: "Vireo Robotics" }
r = await c-[:Comments]->
```

The run stops at the `await` and resumes when a comment arrives. Listen-Fire
owns all the waiting state: a log of what arrived on each record's edge, and
each run's wait on it. Your server does two things (adapter protocol 2.5):

- It names the key each record's edge is waited on under (`awaitKeys`).
- It reports what arrives, as arrivals: with the events of a delivery it
  reads, or pushed to the `wake` door ([Reporting arrivals](#reporting-arrivals)).

An arrival reported before anybody waits is kept for a while, so a run that
starts waiting just after the write that caused it still takes it.

### Declaring a listenable edge

On the reference in `describe`:

- `listenable: true` — you announce arrivals on the edge: automations may
  `await` it, and you will wake waiting runs (through `wake` or a delivery to
  the host door). Without it, `await` on the edge is refused when the
  automation is saved.
- `readable` says separately whether the edge can be listed. An edge can be
  listenable, listable, or both.
- `identity` (optional) — the field of what lands that names an arrival, so a
  repeat is dropped.
- `version` (optional) — the field that changes when an arrival changes.
  Without it, only a new record counts as an arrival.
- `identity` and `version` name a field by the `displayName` the landing's
  type declares. A name the landing does not declare is refused when
  `listen-fire` describes your adapter.
- `cursor` (optional) — `true` if you can list the arrivals since a mark you
  hand out. Without it, an arrival announced while nobody listened is lost.
- `sequenced` — the order you list the edge in (`chronological`, `document`
  or `arrival`).

What a listen needs to know (an entry point that is `listenable` takes the
same keys). Every number you declare is a default the operator's `lf.yaml`
overrides; you state it because Listen-Fire has none of its own.

- `delivery` — how arrivals reach Listen-Fire: `connection` (pushed for the
  whole connection: one subscription serves every listen on it), `scope`
  (pushed per parent you can subscribe to, a table), or `polled`.
- `pollEverySeconds` — with `delivery: polled`, and only then: how often you
  are polled, a positive whole number. `lf.yaml`'s
  `pollEvery: { <credential>: <duration> }` overrides it.
- `bounded` — absent means bounded: the edge holds what one record has.
  `false` says it spans more than a listen should range over (every schedule,
  every team's mail). Such an edge names, in `boundedBy`, the landing's fields
  whose `==` or `IN [ … ]` with literals narrow it to a finite set; a listen
  that narrows it no other way is refused when the automation is saved.
- `carries` — the earlier hops whose records an arrival carries, by edge
  name, outermost first (`["Bases", "Tables"]` on a table's `Changes`): a
  filter on one of them is judged against the record the arrival carries.
  A hop it does not carry may come between: Slack's reaction carries its
  channel (`["Channels"]` on a message's `Reactions`), not the message it
  is on, so a listen filtering that message is refused.
- `scopedBy` — with `delivery: scope`, and only then: the earlier hop, by
  edge name, whose records your subscriptions are made per, instead of the
  record the edge hangs off. listen-fire then subscribes once per record that
  hop landed on for a listen, whatever number of records hang off it. Each
  arrival still names, as its `key`, the record it is under, and a listen
  keeps only arrivals under the records it watches. Airtable's `Changes`
  declares `scopedBy: "Bases"`: one data webhook per base
  (`ensureEventSubscription({ edge: "Changes", scope: <base id> })`), each
  change keyed by its table, so a listen over three tables of one base makes
  one webhook, not three. The hop must come before the edge on every path to
  it from the instance.
- `attributes` — `true` if an arrival names the record it is about.
- `addressed` — `true` if each arrival is sent to an address its sender chose
  (an inbox's plus-suffix). An arrival that no listen's `WHERE` takes is then
  a misdirected message, and the host says so at its default log level; on an
  edge that does not declare it, that line is said only under `LF_LOG=debug`.
- `membersChange` — how a listen learns the edge's members changed, so a
  filter on it as an earlier hop can be re-resolved. Declare it only where
  listing the members is cheap (a base's tables; never every message in a
  workspace). One of:
  - `"pushed"` — you report when a member is created, renamed
    or removed, as an arrival on this edge itself (so it must be
    `listenable`), and a listen re-resolves on each such arrival listen-fire
    receives, never on a clock. listen-fire subscribes to (or polls) the edge
    for the listen itself; one with `delivery: "scope"` that hangs off a
    record is subscribed to once per record it hangs off (Airtable's
    `Tables`: `ensureEventSubscription({ edge: "Tables", scope: <base id> })`,
    one schema webhook per base);
  - `{ "relistEverySeconds": n }` — how often, in seconds, its members should
    be re-listed. `lf.yaml`'s `resolveEvery` overrides it.

Each is refused, by name, when `listen-fire` describes your adapter if it
cannot mean what it says: a `delivery` that is none of the three, a polled
edge without `pollEverySeconds` (or `pollEverySeconds` on one that is not
polled), `bounded: false` without `boundedBy` (or `boundedBy` on a bounded
edge), a `boundedBy` field the landing does not declare, a `carries` hop that
is no edge into the type the next one hangs off or a type before it, a `scopedBy` on an edge not
delivered per scope or on a root collection, or naming a hop some path to the
edge does not come through, a `membersChange` that is neither `"pushed"` nor
`{ relistEverySeconds }`, `membersChange: "pushed"` on an edge that is not `listenable`, a number that is not a positive whole number of seconds, a
field of kind `owned` that names no scalar, `delivery: scope` on a root
collection (nothing comes before it to scope by), an `identity` or `version`
naming a field the landing does not declare, or one listenable edge name that
lands on the same record type from two record types: an arrival says only
its edge and the record type it landed on, so give each its own record type
to land on.

A reference that still declares `awaitable` or `watchable` (retired in 0.13)
is refused when `listen-fire` describes your adapter, naming `listenable`.
One that declares `resolvesEmpty` (retired in 0.13) is refused too: a record
that goes (a [gone arrival](#reporting-arrivals)) leaves the wait waiting on
every edge, so there is nothing to declare. The host marks such a wait
stranded and shows it ([stranded waits](stranded-waits.md)).

### awaitKeys

```json
{ "edge": "Comments", "heads": [ { "recordId": "company-1", "headData": { "Name": "Vireo Robotics" } } ] }
```
→
```json
[ { "key": "thread:company-1" } ]
```

- One answer per head, in the order of `heads`.
- `recordId` is the `externalId` you returned when the record was written;
  `headData` the `data` you returned with it, when there was any.
- `recordType` is the record's type, as your catalog names it, wherever the
  host knows it (adapter protocol 2.6).
- `key` is what your arrivals on that record's edge will name. Compute it
  from the heads alone: no call to your system.
- A host matches an arrival to a wait by module, edge and key alone. If your
  record types number their ids apart (an organization 13 and a person 13),
  qualify the key by the kind of record, here and in each arrival's `key`
  alike (`organization:13`). The key is only ever compared, never parsed.
- `{ "gone": true }` says the record is gone and nothing more arrives on it.
  The run's wait on it opens without a key, and an `await` on it parks
  stranded ([stranded waits](stranded-waits.md)).

### Reporting arrivals

One arrival names the edge, the key of the record it landed on, its identity
(the landing's value of the field the edge declares as `identity`), its
`version` when the edge declares one, and the landing:

```json
{ "edge": "Comments", "key": "thread:company-1", "identity": "comment-7",
  "landing": { "recordId": "comment-7", "recordType": "Comment", "fields": { "Id": "comment-7", "Text": "approved" } } }
```

A record that went is a gone arrival: `{ "edge": "Comments", "key": "thread:company-1", "gone": true }`.

From adapter protocol 2.6 an arrival may say more, for the listens on its edge
(`listen to crm-[c:Company WHERE c.Name != "Ignored"]-> fire welcome`):

- **No `key` on a root edge.** An arrival on one of the connection's root
  edges (an entry point declaring `listenable`) lands on no record's edge, so
  it names no key. No wait reads it; the listens on that edge do. A gone
  arrival always names its key.
- **`recordType` on the landing and on each parent**: the record type it is,
  as you describe it (its `displayName`). One edge name may hang off several
  of your record types (every object's `Changes`), and the host tells their
  arrivals apart by the record type alone: a listen on
  `pay-[:Customers]->-[c:Changes]->` fires only on a landing that says it is
  the record type a customer's `Changes` lands on, carried with a parent
  that says it is a `Customer`. An arrival whose landing or parent states
  another record type is not that listen's; one that states none runs no
  listen, and the host says why.
- **`parents`**: the records of the earlier hops the edge declares it
  `carries`, outermost first, each a landing or `null` for one it cannot
  carry. A listen's filter on an earlier hop is judged against them.
- **`unknown` on the landing and on each parent**: the fields you could not
  read for it, by name (`"unknown": ["Mentions App"]`), when a lookup your
  provider did not answer stands between the delivery and a field's value.
  Report the arrival anyway, and acknowledge the delivery: never rely on the
  provider sending it again. A listen whose filter reads one of those fields
  is not judged on a guess (unless another side of an `OR` holds, or of an
  `AND` fails, which decides it whatever the field): it runs nothing for this arrival, and the host
  reports it (on listen-fire an `Arrival Not Judged` system event,
  [system-events.md](system-events.md)). Every other listen on the edge is
  judged as usual. What `fields` holds for an unknown field (null, or
  nothing) is never read by the judge.
- **`about`**: `{ "recordType", "externalId" }`, the record the arrival is
  about when that is not its landing (a change to a row names the row).
- **`notFor`**: the listen it must not run, by its pipeline: a listen's own
  failure, reported to the listens on the edge it failed on, never reaches
  it. On `listen-fire` a listen on a traversal is
  `listen:<file>:<movement>:<digest>`, the digest being the first 8 hex
  digits of the sha256 of the listen's identity (what makes two listens one
  to the checker) and its connection's construction, so two listens in one file that fire one function are
  told apart. Nothing is said of the listen an arrival is not for.
- **`takenApplied`**: `true` when your module applied the listen's filter
  before reporting it (a filtered poll or subscription). Absent, the host
  judges the whole filter itself. A field of kind `owned` is one only you can
  evaluate, so the host judges a comparison on it only when the arrival
  carries the field: it then compares the text the arrival carries with the
  listen's literal, exactly. Carry the canonical spelling, the one a listen's
  literal is checked against (your `allowPattern`): an inbox carries its key
  lowercased, as its pattern admits only lowercase, and a cron tick carries
  the schedule and zone it was polled for. Leave the field out, or set
  `takenApplied`, when text equality would not mean what your scalar means.
- **`occurredAt`**: when the change happened in your system, as your system
  stamped it (an ISO 8601 instant). Listen-Fire measures from it whether a
  run's write caused the arrival (the loop breaker, below), however late a
  poll finds it. Send it wherever your system gives a time; an arrival
  without it is measured to when Listen-Fire takes it. One that is not an
  instant is refused, naming its place and edge. From 2.7 the run the
  arrival fires is stamped with it, so its writes say when the change they
  follow happened, not when the host took it.

A run an arrival fires is handed the arrival's landing, its `parents`, its
`about`, and nothing else: there is no raw event
after the door. Put on the landing every field its record type's edges
read (the record as your provider sent it, with your named fields over it),
so an edge walked from the fired record reads what it would read from a
listed one.

#### Who acted

Who acted is a claim on the landing: a field whose type carries a brand
(`text & Brand<"claim:email/address">`, Slack's `User Email`), which a
filter reads and passes to a host function (`m.\`User Email\` != null AND team.isMember(m.\`User Email\`)`).
Publish a claim only when your module vouches for it: a verified address,
a signed request. Name the field for whose it is (the sender, the presser),
and normalise its value (an address in lower case, a phone as digits with
the country code first, after a `+`).

```json
{ "edge": "Messages", "key": "C0DEALS", "identity": "C0DEALS:1730541600.000100",
  "landing": { "recordId": "C0DEALS:1730541600.000100", "recordType": "Message", "fields": { "user": "U001", "text": "Acme wants a term sheet" } } }
```

- From 2.10 a host never asks `getActorCandidates` or `extractActor`, an
  identity's `proven` (2.9) is gone, and an arrival's `actor` (2.7) is
  ignored: a claim is the vouching.

```json
{ "edge": "Company", "identity": "company-1",
  "landing": { "recordId": "company-1", "recordType": "Company", "fields": { "id": "company-1", "Name": "Osprey" } } }
```

A module that reports a root arrival states `protocolMinor: 6`: a host
speaking 2.5 refuses an arrival with no key.

Report them in one of three places:

- `arrivals` beside the events `preprocessInbound` answers for a delivery to
  the [host door](#inbound-through-the-host-door);
- `arrivals` on an `accepted` answer of [`checkInbound`](#a-module-that-checks-its-own-inbound)
  (`accepted(events, { arrivals })` in the module kit);
- pushed to the `wake` door: `{ "arrivals": [ … ] }` ([the door](#the-door-you-call)).

What Listen-Fire does with them:

- Every arrival is logged, waited on or not, and kept while a wait, or a
  step about to open one, may read it. A delivery's arrivals are logged with
  its receipt, so a redelivery under the same delivery id logs nothing
  again, and an arrival reported again with the same identity and version
  within your `resendWindowSeconds` (an hour unless you declare one) is
  logged once, wherever it comes from.
- A run a delivery or a poll starts waits from just before that delivery's
  or page's arrivals on the records it is handed: its trigger's edges, and
  the edges off each record its trigger's arrival carries (`parents`) that
  the automation awaits. Any other arrival of the same delivery or page may
  answer its `await new` on them, and only the arrival that is its trigger,
  matched by identity, never does. A record the run reaches some other way
  is waited on from when the run reaches it.
- Each run waiting on the record's edge is woken. It reads the arrivals
  logged since it began waiting, judges each once by identity and version,
  and resumes with the first that passes the automation's `WHERE`.
- Each arrival that landed is judged against every listen on its edge that
  hears the connection it came for. A listen its filter takes runs, its
  parameter bound to the landing; the same arrival (edge, key, identity and
  version) delivered again runs it once. One its filter refuses runs nothing;
  `listen-fire` says so only under `LF_LOG=debug`, as one line per arrival
  and listen would flood a busy edge. One it cannot judge runs nothing
  either, and its reason is said once per delivery.
- An arrival without an identity is refused, naming its place and edge
  (`arrival 0 on 'Comments' has no identity`): at the `wake` door with 400,
  on a delivery as your adapter's failure (500).
- **The loop breaker.** A run's writes can cause arrivals that fire more
  runs (a two-way sync, or two automations feeding each other).
  Listen-Fire keeps each record write a run sends, the moment you answer it.
  An arrival on a record a run wrote is caused by that write when it
  happened at most `lf.yaml`'s `loopWindow` (default 20 seconds) after it:
  measured to its `occurredAt`, or, without one, to when Listen-Fire takes
  it. The arrival is matched by the record it is `about` (where the edge
  declares `attributes`) and by its landing's `recordId`; the deepest write
  of either is its cause. The run it fires is the next in that write's
  chain, and the listen whose arrival would make a chain longer than
  `loopDepth` (default 10) runs is paused, `LISTEN_LOOP`, naming the chain,
  until `listen-fire listens resume`. While it is paused, its arrivals are
  counted and run nothing; they are not run when it resumes. An edge whose arrivals name no record they are
  about, landing on records no write to your module makes, cannot be
  protected: `listen-fire listens` says so.
- **Writes that change nothing are not sent** where you list `readRecord`:
  the engine reads the record first, and settles a write whose fields all
  match `noop`. A two-way sync's echo then writes nothing, and its chain
  ends. Without `readRecord` every write is sent, and its echo runs again
  until the loop breaker stops it; `listen-fire listens` says that too.
- **Commit before you report.** A woken run reads the landing you reported,
  not your system, so report what you committed.

### The key form (before 2.5)

The key form is retired in 0.13.0: no host calls `resolveAwait` or `wakeKeys`, a `checkInbound` acceptance's `wakeKeys` is ignored, and the `wake` door refuses `{ keys }` by name (400, saying to send `arrivals`).

## Telling Listen-Fire something happened

There are two ways in. Use whichever fits your system:

- **You push** arrivals to the `wake` door. Simplest: no subscription, no
  signatures.
- **Listen-Fire subscribes** to you and you deliver webhooks to the URL it
  gives you (the host door). Use this when your system already sends webhooks.

Either way what you report is arrivals ([Reporting arrivals](#reporting-arrivals)).

### The door you call

```
POST {listen-fire}/api/public/adapter/{adapterType}/wake   { "arrivals": [ … ] }
```

The `emit` door of earlier releases is retired ([below](#emit-retired-in-013)).

Authentication:

- Send the same header, with the same secret, that Listen-Fire sends you (your
  `authStrategy`). The install whose secret matches is the team.
- You never name the team, except with the optional `x-listen-fire-team`
  header (the same header, and the same team id, Listen-Fire sends on every
  call to you). Use it when one secret serves several teams' installs of your
  adapter: it narrows the lookup to that team. Its value must be the team's
  id, a UUID; anything else is answered 401 with no further detail.

Answers:

| Status | Body | When |
|---|---|---|
| 202 | `{ "accepted": n }` | queued |
| 400 | `{ "error": "bad_request", "issues": [{ "path", "message" }] }` | malformed body |
| 410 | `{ "error": "emit_retired", "message" }` | any body sent to `emit`, once authenticated |
| 401 | `{ "error": "unauthorized" }` | the secret matches no install of this type, the type is not installed, the named team has no matching install, or the type is a name a built-in adapter answers to |
| 409 | `{ "error": "ambiguous_credential", "message" }` | the secret matches installs on several teams and no `x-listen-fire-team` was sent |
| 413 | | the body is over 1 MB |
| 500 | `{ "error": "internal" }` | retry later |

- Authentication is checked before the body, so an unauthenticated caller
  learns nothing about the body's shape.
- 401 is the only refusal for anything unauthenticated: never 404.
- A body carries 1 to 1,000 arrivals, in at most 1 MB of JSON
  (`content-type: application/json`).
- Delivery is at least once. Retry on 5xx or a network failure.
#### emit: retired in 0.13

From 0.13.0 an event fires no listen: a listen is a traversal, fired by the
arrivals on its edge. So `emit` refuses by name rather than accept what could
run nothing: once the caller is authenticated (401 and 409 are as for `wake`),
whatever the body, it answers 410 `{ "error": "emit_retired", "message" }` and
keeps nothing. Report what happened on `wake`.

#### wake: what arrived

```json
{ "arrivals": [ { "edge": "Comments", "key": "thread:company-1", "identity": "comment-7",
                  "landing": { "recordType": "Comment", "fields": { "Id": "comment-7", "Text": "approved" } } } ] }
```

- Each arrival is logged, and each run waiting on its record's edge is woken
  ([Reporting arrivals](#reporting-arrivals)). An arrival nobody waits on is
  accepted and kept for a run that starts waiting soon after.
- An arrival without an identity is answered 400 at path `arrivals`, naming
  it (`arrival 0 on 'Comments' has no identity`); nothing is logged.
- A body naming keys (`{ "keys": ["thread:company-1"] }`, [the key form](#the-key-form-before-25))
  is answered 400 at path `keys`, naming adapter protocol 2.5 and `arrivals`;
  nothing in it is logged.
- `accepted` counts the arrivals taken.

### Inbound through the host door

If your system sends webhooks, let Listen-Fire subscribe:

1. While any listen ends on a listenable edge of yours that declares
   `delivery: connection` or `scope`, Listen-Fire calls
   `ensureEventSubscription` for it ([Subscribing for an edge's arrivals](#subscribing-for-an-edges-arrivals)):

   ```json
   { "edge": "Companies", "callbackUrl": "https://listen-fire.example/api/public/webhook-sync/acme_crm/5f0c…" }
   ```
   →
   ```json
   { "externalId": "crm-sub-1", "secret": "8c1d…" }
   ```

   - Make it an idempotent upsert. `current` (`{ externalId }`) arrives when
     the subscription is already held; keep it rather than adding another.
   - Return the same secret to keep it. A different secret rotates it:
     Listen-Fire stores it and verifies the next delivery with it.
   - Being asked again is how a subscription you lost (a restart, a wiped
     store) comes back.
   - Treat `callbackUrl` as opaque. It is stable for the install.
   - `secret` is required. Without one the subscription is refused, withdrawn
     (`removeEventSubscription`), and reported as a problem when the automation
     is saved.

2. Deliver each webhook as a `POST` to `callbackUrl`, signed:

   ```
   x-listen-fire-signature: <lowercase hex HMAC-SHA256 of the exact raw body, keyed by the secret>
   ```

   The body is your own format, sent as `content-type: application/json`, at
   most 100 KB. Listen-Fire answers:

   | Status | When |
   |---|---|
   | 200 `{ "ok": true, "eventsProcessed": n }` | accepted; `n` counts the arrivals (and any events) the delivery brought |
   | 400 `{ "error": "provider_mismatch" }` | the URL's adapter segment does not match the subscription |
   | 401 `{ "error": "signature_invalid" }` | bad or missing signature |
   | 404 `{ "error": "subscription_not_found" }` | unknown or deleted subscription |
   | 503 `{ "error": "arrivals_not_kept", "message" }` | the delivery reports arrivals and Listen-Fire's store cannot keep them yet; nothing was kept: send it again |
   | 500 | your adapter does not implement `preprocessInbound`; an arrival it reports names no identity; or an internal failure |

3. While your delivery is open, Listen-Fire calls you back:
   `preprocessInbound({ raw })` turns your body into the arrivals it reports
   ([Reporting arrivals](#reporting-arrivals)). A single-threaded server must
   not block on its own delivery.

   ```json
   { "raw": { "companies": [ { "id": "company-3", "Name": "Larch Bio" } ] } }
   ```
   →
   ```json
   { "arrivals": [ { "edge": "Companies", "identity": "company-3", "landing": { "recordId": "company-3", "recordType": "Company", "fields": { "Name": "Larch Bio" } } } ] }
   ```

   `checkpoint` is optional: whatever you return is handed back on the next delivery.

4. When no listen needs the subscription any more, Listen-Fire calls
   `removeEventSubscription`.

Protocol 2 has no replay protection: a captured signed delivery verifies
again. Keep the callback on HTTPS.

### Subscribing for an edge's arrivals

From adapter protocol 2.6 a listenable edge declaring `delivery: connection`
or `scope` is subscribed for with its own shape, once for every listen on it
([Declaring a listenable edge](#declaring-a-listenable-edge)):

- `ensureEventSubscription`: `{ edge, filter?, scope?, callbackUrl, current? }`
  → `{ externalId?, secret, expiresAt? }`. `edge`, `filter` and `scope` mean
  what they mean on an [edge's poll](#polled-sources-and-periodic-tasks):
  the edge's name, the part of the listens' `WHERE` on it that you take, and
  the record it hangs off when the listens watch it under one. `current`
  (`{ externalId }`) arrives when the subscription is already held: keep it,
  and answer `null` to leave it as it is. There are no `events`.
- **One subscription per connection, edge, filter and scope.** Every listen
  whose traversal ends on the same edge of the same connection (credential
  and position), with the same filter you take and the same scope, shares
  one subscription, with its own `callbackUrl` and secret. Two listens with
  different taken filters are two subscriptions.
- Deliver to its `callbackUrl` as for any subscription, reporting what
  landed as `arrivals` from `preprocessInbound`
  ([Reporting arrivals](#reporting-arrivals)). The host judges an arrival
  delivered there only against the listens sharing that subscription.
- **`takenApplied`.** Set it on an arrival only when you applied `filter`.
  Without it, the host checks the whole filter itself.
- `removeEventSubscription` (`{ edge, filter?, scope?, callbackUrl,
  externalId? }`) comes once no listen shares it, and
  `refreshEventSubscription` (`{ edge, filter?, scope?, externalId }`) as for
  any [subscription that expires](#event-subscriptions-that-expire). One that
  lapsed is asked for anew with `edge`, `filter` and `scope` too.

### A webhook several runners share

Several runners, of one release or of several, may share a secrets module and
so a credential: separate `listen-fire serve` processes, or a platform's own
subscription sync beside them. A subscription's id and secret live on the
credential, so they share each subscription too. Every host that registers
subscriptions on a shared credential follows this rule. It changes nothing a
module does.

**The rule.**

1. **Registering does not replace.** A host that finds the subscription held
   asks with `current`. It makes another only when none is held.
2. **Registering never narrows.** A subscription is the same one for every host
   that wants it: its door names the connection, edge, filter and scope, so
   what a host wants that another does not is a subscription of its own, and the
   subscriptions held are the union of what every live holder wants. A host
   that registers by events (none does from 0.13) registers the union of its
   live holders' `events`.
3. **Removing waits for the last holder.** No host removes a subscription
   while another's holder entry is live. The last to leave removes it.

**The holders.** A credential's `webhook_holders` field says who holds what. It
is one more text field of the entry: a JSON object, by subscription key (`""` for
a subscription kept in the credential's own fields), of holders by instance.

```json
{ "edge-5f0c…": { "3b1e…": { "release": "0.15.2", "events": [], "until": "2026-11-04T15:00:00Z" } } }
```

- `instance` is opaque and new for each process.
- `release` is the host's. `events` is what it wants of a subscription made by
  events, and empty for an edge's.
- An entry whose `until` has passed is lapsed: it counts for nothing, and any
  host's next write of the field drops it. A host keeps its own live: each
  entry lasts 15 minutes, and a host renews its own every 5
  (`LF_WEBHOOK_LEASE_MS` sets the lease, and a third of it the renewal). Runners
  sharing a webhook should keep their clocks within a small part of the lease.
- The field is gone once it names no one, and a host that writes the entry keeps
  it, as it keeps any field it does not know.

**A host must:**

- Decide about one subscription under its lease in the secrets module:
  `secrets.lock` on `<credential>#webhook:<key>`, with
  [the credential's own lease](secrets-slot.md#the-lease) left free, since a
  token's refresh takes that during the very calls made under this one. Under
  it, read the credential again, and only then decide. A lease that lapses
  under a slow call never loses a holder. It can make a second subscription. It
  can also let a host join a subscription whose removal is already under way:
  that subscription goes, its record goes with it, and the host that joined
  registers it anew at its next renewal.
- Write its entry before it asks the module, so nobody removes what it is
  registering.
- Find others' subscriptions by reading the credential again at each pass, not
  by what it read when it started.
- Remove a subscription it does not want only when no other entry for it is
  live, on its own last listen going or on its next renewal after the others
  lapsed. Otherwise drop its own entry and leave it.
- Remove the entry with the subscription, and only if the credential still
  holds the id it removed: a newer registration under the key stays. Drop only
  its own holder entry, since another's is live if that host joined meanwhile.
- Hold its renewal apart from its other work, so that no slow step stops it.
  `listen-fire` renews on a timer of its own, whatever its drain is doing.

**What each case comes to.**

- **A host stopping in order** drops its own entries and removes nothing, so a
  restart finds its subscription held. Another host wanting nothing of it may
  remove it from then on, and the restarted host registers it anew. To avoid
  that gap, start the new process before stopping the old one.
- **A host that dies** leaves its entries to lapse. A live host that does not
  want its subscription removes it at its first renewal after that. One that
  comes back within the lease finds it held, and its old entry lapses.
- **A lone host** sees no other entries, so it removes a subscription at once
  when its last listen goes, as it always has. A clean stop leaves no entry, so
  it causes no delay.
- **A lone host after a crash** finds its own old entry, which counts as another
  host's until it lapses. Until then a `publicUrl` it changed does not move the
  subscription, and a listen removed while it was down does not remove it. Each
  takes effect up to one lease and one renewal late: about 20 minutes.
- **A subscription with no entries** (registered before this rule, or by a host
  that has stopped) is held by nobody known. A host that wants it adopts it,
  asking with `current`. One that does not removes it on its first pass, as a
  lone host always has.
- **A store only one runner sees** (`secrets=@builtin/file`), **a read-only module**
  and **a credential `LF_SECRET__…` lies over** keep no entries. A runner there
  has only its own view, and behaves as a lone host. A store that is a file may
  still be read by two processes on one machine: they do not follow this rule.
- **A secrets module that fails or does not answer** decides nothing. The call
  is a failure said by that runner: nothing is removed, the runner lives, and
  the decision is made again once the module answers
  ([How long a call may take](secrets-slot.md#how-long-a-call-may-take)). An
  outage longer than the lease lets every entry lapse, so the first host to
  renew afterwards may remove a subscription another host wants. That host then
  registers it anew at its next renewal.

**What a deployer must do.**

- **Give a runner with an environment overlay its own credential.** A runner
  with any `LF_SECRET__…` field on a shared credential follows none of this: it
  sees no holders and removes whatever its own listens do not want, including
  webhooks other runners hold. Those runners go on believing their webhook is
  there and receive nothing. Give that runner a credential of its own.
- **Use a secrets module that holds real leases.** Several runners on one module
  depend on them ([The lease](secrets-slot.md#the-lease)).
- **Give every runner on a credential one `publicUrl`.** A host at another
  address does not move a subscription others listen through: it says so, and
  nothing reaches its own door.
- **Bring each delivery to every runner holding the subscription.** That address
  may be a pub/sub topic you run, fanning out to each runner's door at the same
  path. A runner judges a delivery against its own listens, and one it has no
  listen for runs nothing.
- **Serve each listen from one runner**, or give the runners serving it one
  store: runners with stores of their own each run what they are delivered.
- **Keep runners before this rule apart.**
  - A `listen-fire` from 0.13 to 0.15.1 removes every subscription on the
    credential its own listens do not want, on each pass, whoever holds it.
  - Every `listen-fire` from 0.13 removes a subscription for events, one a 0.12
    runner registered, as its listens no longer name events. That runner then
    registers it again at its next pass, and it is removed again at the next
    host's.
  - A 0.12 runner knows only its own subscriptions for events, and removes one
    when its own last listen on the credential goes. It never touches a
    subscription for an edge.
  - So a 0.12 runner beside a later one needs a credential of its own, and a
    runner before this rule must not share a credential with one that follows it.

## Modules: credentials, signatures and schedules

An installable module (a built-in integration such as `@lf/attio`, or your
own server) can hand its housekeeping to the host by declaring it in the
manifest. Every declaration is optional and is an addition within version 2:
a server that declares nothing is unchanged.

A declaration and its method go together. The manifest is refused when one
is present without the other (`poll` with the `poll` method, `periodic` with
`runPeriodic`, `plugins` with `invokePlugin`), or when a name is declared
twice. `refreshCredential` needs
`credentials`, but `credentials` does not need `refreshCredential`.

### Credentials

Declare the credential your module needs to reach its provider. Several
declarations are ALTERNATIVES (Gmail sign-in or a service account): a
connection uses exactly one (``connect `@lf/gmail` using alice_gmail``), and the host
sends only that one. A module that needs two secrets at once declares them as
two fields of one credential:

```json
"credentials": [
  {
    "name": "attio",
    "kind": "oauth2",
    "fields": [{ "name": "workspace_id", "label": "Workspace", "secret": false }],
    "oauth2": {
      "authorizeUrl": "https://app.attio.com/authorize",
      "tokenUrl": "https://app.attio.com/oauth/token",
      "scopes": ["record_permission:read-write"],
      "clientAuth": "body",
      "pkce": true
    }
  }
]
```

- `name` is ASCII lower case. It names the credential in `lf.yaml`, a connect
  link and the request.
- `kind` is `static`, `oauth2` or `jwtBearer`:
  - `static` is entered once and never refreshed by the host (an API key, a
    bot token). It holds exactly its `fields`.
  - `oauth2` is connected through the provider's authorize page. It holds
    `access_token`, `refresh_token` and `expires_at` (an ISO time) besides its
    `fields`, and needs the `oauth2` block.
  - `jwtBearer` (adapter protocol 2.14) is a private key listen-fire signs
    with. The host signs a short statement with the field the `jwtBearer`
    block's `key` names and exchanges it at the block's token address for a
    token (RFC 7523). It holds `access_token`, `expires_at` and the answer
    fields the block keeps besides its `fields`. listen-fire leaves the key
    out of every credential and setting it sends the module. Once it has
    read the declaration, it refuses a served module whose `auth.field`
    names the key; on the first call, which asks for the manifest before
    any declaration is read, it relies on a test of the value's shape and
    does not send as the bearer a value that holds a private key. A module
    served as its own process on the same machine can still read the
    secrets file, and the secrets role module stores and answers every
    field, the key included. The Node hosts (the engine's remote host,
    module-kit's component host and `@listen-fire/embed`) make the token
    as listen-fire does. [Signing in with a key](signing-in-with-a-key.md)
    says what an operator sees and what an author and an embedder do.
- Each field is `{ name, label?, secret?, optional? }`. A field is secret
  unless it says `"secret": false`: the host keeps secret fields out of logs,
  traces and error text.
- `oauth2`: `authorizeUrl` and `tokenUrl` (required), `scopes`, `clientAuth`
  (`basic`, the default, sends the client id and secret as an HTTP Basic
  header on the token call; `body` sends them in the form), `pkce`, and
  `authorizeParams` (extra query parameters for the authorize page).
- `jwtBearer`: `key`, `algorithm` (`RS256`), `claims` (each `{ "text": … }`
  or `{ "field": …, "optional"?: true }`), `audience` (`tokenAddress`,
  `tokenOrigin`, `tokenHost` or `none`), `statementSeconds` (a whole number from 1 to 3600, `300.0` being 300),
  `tokenAddress` (a list of parts, each `{ "text": … }` or `{ "field": … }`),
  `statementIn` (`assertionForm` or `bearerHeader`), `exchangeHeaders`, and
  `answer` (`token`, `expiresIn` or `expiresAt`, `keep`). The host refuses a
  declaration as it reads the manifest, as `CREDENTIAL_DECLARATION_REFUSED`,
  naming the member and never a value, when:
  - it declares `aud`, `iat`, `exp` or `nbf`, which listen-fire sets;
  - a claim is named `__proto__`, `constructor` or `prototype`, which a
    JavaScript host would drop or shadow, or a text holds a lone surrogate;
  - a claim or the token address names a field that is not declared with
    `"secret": false`, or names the key, or a field listen-fire keeps;
  - the token address's first part is not fixed text that starts with the
    whole origin and `/` (`https://oauth2.googleapis.com/token`), names a
    port, is not https, or names this machine (`localhost`, a name ending
    in `.localhost`, a loopback or unspecified address in the spellings the
    URL parser leaves, such as `127.0.0.1`, `[::1]`, `0.0.0.0` or
    `[::ffff:127.0.0.1]`; a short or numeric form such as `127.1` is refused
    one step earlier, as not starting with the whole origin);
  - a WebAssembly module's package does not list the token address's host
    in `lf.reaches`, or declares `lf.reachesAnyHost`;
  - the module is reached at a URL that is not this machine (a loopback
    address or a socket is);
  - a field is one listen-fire reads as its user's configuration
    (`oauth_token_url`, `module`, `client_id`, an `outgoing_` field, and the
    like), `baseUrl` aside, or two fields' names differ only in case;
  - a setting, a position arg, another credential's field or the settings
    file's `auth.field` is named as the key;
  - the module answers `refreshCredential`;
  - a kept answer field is a declared field, a name used elsewhere in the
    block or a field listen-fire keeps, or there are more of them than
    `LF_TOKEN_MOST_KEPT_FIELDS` (default 4);
  - an exchange header is one listen-fire sets, one that carries a
    credential or one that acts on the connection, compared without case
    (`authorization`, `host`, `content-length`, `content-type`,
    `content-encoding`, `cookie`,
    `proxy-authorization`, `x-serverless-authorization`,
    `transfer-encoding`, `te`, `connection`, `user-agent`, `keep-alive`,
    `proxy-connection`, `trailer`, `upgrade`), or is not HTTP
    token characters with a visible ASCII value;
  - `statementSeconds` is not more than `LF_TOKEN_BACKDATE_SECONDS`.
- The install's `oauth_token_url` replaces a `jwtBearer` credential's whole
  token address, when every part of the declared one is fixed text. It may
  name any host, and plain http to this machine.
- No module may declare a field whose name starts with `lf_`, in any case:
  listen-fire keeps those for itself.
- No manifest may declare two credentials whose names differ only in case:
  `` credentials: `gsa` is declared twice ``.
- listen-fire compares a `jwtBearer` credential's field names ignoring case,
  as it matches `LF_SECRET__<ENTRY>__<FIELD>` to a field.
- A module's update to any field listen-fire reads as its user's
  configuration is refused, however the module is reached.
- A module's update to a `jwtBearer` credential's key, to a field a claim or
  the token address names, or to a token or kept field is refused, however
  the module is reached: `CREDENTIAL_UPDATE_REFUSED`.
- The declaration a person read is pinned. `listen-fire credential add` and
  `update` print how the token is made before the key is asked: the key
  field, that every field but it is sent to the module, each claim with its
  fixed text or field, the audience (for `none`: that the statement names no
  receiver), the token address and its host on its own line, how the
  statement is sent, the headers, and each name kept from the answer; for a
  module served as its own process or reached at a URL, that listen-fire
  holds it to no list of hosts, so the printout is the only check on where
  the statement goes. Every text the printout takes from the module is
  printed between quotes, with any character outside printable ASCII written
  as an escape (`\u{e9}`), so no text can end its line or read as another.
- Every string of a `jwtBearer` declaration, the names of its members
  included, is refused when the manifest is read
  (`CREDENTIAL_DECLARATION_REFUSED`, naming the member and the character's
  code point) if it holds a control character (below U+0020, U+007F to
  U+009F), a line or paragraph separator, a direction mark, embedding,
  override or isolate, or a zero width or invisible character; and if a name
  is longer than 128 characters or a text (a claim's or an address part's
  fixed text, a label, a header's value) longer than 2048.
- The key is asked first. It takes a PEM private key or a Google service
  account's whole JSON key file, which gives the key and `client_email` and
  nothing else. An answer whose first line opens a PEM block, or a secret's
  whose first line opens a JSON object, is read until the block's
  `-----END … -----` line or until the object parses, from a terminal or from
  piped input alike, and the command says only how many lines it read; one
  still open after 200 lines or 64 KiB, or whose input ends first, is refused
  as `PASTED_VALUE_INCOMPLETE`. A private key typed at any other question is
  refused as `PRIVATE_KEY_IN_FIELD` as soon as that answer is read (in `connect`, for a
  setting, as well as in `credential add` and `update`), before anything typed
  is printed or the next question asked, and the input still waiting on a
  terminal is then discarded, so the rest of a paste does not reach the shell.
- The pin. `credential add` and `update` store on the entry
  `lf_token_declaration` (the SHA-256, in hex, of the declaration as
  listen-fire holds it, after the install's `oauth_token_url`, written as one
  canonical JSON text: the wire's names, every object's keys sorted, no white
  space, each field's `secret` and `optional` written out and its `label`
  left out, and beside the declaration's own name the module's written name,
  publisher and name without a version, or for a module served from a command
  or a URL the name it is installed under), `lf_token_key_field` and
  `lf_token_kept_fields` (a JSON list). `listen-fire connect <module>` prints
  each declaration and pins it for the credentials made as it, without asking
  for the key.
- Who approves a declaration:
  - `--yes`, or input that is not a terminal, approves only an entry that
    holds no pin yet, as a first install by a script does.
  - An entry whose pin is another declaration's is changed only at a
    terminal, where the question says the declaration is a change from what
    was approved before and its default is no, or with
    `--approve-declaration <digest>`, the new declaration's digest as
    `--print-pin` prints it (`connect`, `credential add` and `credential
    update` take it; `connect` takes it more than once). Otherwise the command
    writes nothing and fails as `TOKEN_DECLARATION_NOT_APPROVED`, with the
    new declaration's printout and the flag to pass. A digest that is not a
    declaration's fails as `DECLARATION_DIGEST_DIFFERS` and writes nothing.
  - For an entry that lives only in the environment, whoever sets the
    environment approves the declaration, by setting the digest:
    `listen-fire connect <module> --print-pin` prints the declaration and the
    three values (`LF_SECRET__<ENTRY>__LF_TOKEN_DECLARATION`,
    `…__LF_TOKEN_KEY_FIELD`, `…__LF_TOKEN_KEPT_FIELDS`), and asks and writes
    nothing.
  - Whatever can write the credential store can write the pin too: a module
    served as its own process that can write `.lf/secrets.yaml`, or a secrets
    role module that stores the entries.
- Before every exchange listen-fire digests the declaration it holds now and
  compares it with the entry's `lf_token_declaration`, and a stored key
  field or kept fields list with the declaration's. A credential with no
  pin, or another one, makes no token: `TOKEN_DECLARATION_CHANGED: {module}'s
  credential "{name}" declares a token address or claims that were not
  approved at connect: run listen-fire connect {module} again, or set
  LF_SECRET__{ENTRY}__LF_TOKEN_DECLARATION to what listen-fire connect
  {module} --print-pin prints`. A token already held is used until it ends,
  so a changed declaration is refused at the next exchange, up to one token
  lifetime later; until then the token made under the declaration approved
  before is still sent to the module.
- How listen-fire makes a `jwtBearer` credential's token. Before the first
  call that has no token, and again before a call whose token ends within 30
  seconds or that the module answers `unauthorized`, it:
  - reads the key: PKCS #8 (`BEGIN PRIVATE KEY`) or PKCS #1 (`BEGIN RSA
    PRIVATE KEY`), 2048 to 4096 bits, its line breaks real or written `\n`;
    anything else fails as `SIGNING_KEY_INVALID`, saying no part of it;
  - builds the token address from its parts and parses it once. A field's
    value there may hold only letters, digits, `-`, `_` and `.`, and may not
    be empty, `.` or `..`; an address that leaves the first part's origin
    fails as `TOKEN_ADDRESS_REFUSED`. `aud` and where the statement goes
    both come from that one address;
  - signs the statement (RS256), its `iat` set back
    `LF_TOKEN_BACKDATE_SECONDS` and its `exp` `statementSeconds` after that
    `iat`, so `exp - iat` as sent is `statementSeconds` (Google refuses more
    than 3600). A `statementSeconds` not over `LF_TOKEN_BACKDATE_SECONDS` is
    refused when the manifest is read. A claim's field that holds a private
    key fails as `PRIVATE_KEY_IN_FIELD`;
  - posts it once, with `user-agent: listen-fire/<release>`, following no
    redirect, the whole call cut at `LF_TOKEN_CALL_TIMEOUT_MS`. The OAuth
    refresh and code exchange are held to the same time. An error body is
    said with its control characters taken out, every value of the entry and
    the statement redacted, and cut at 200 characters;
  - keeps the token if it is visible ASCII, at most `LF_TOKEN_MOST_BYTES`;
    its lifetime capped at `LF_TOKEN_MOST_SECONDS`, and refused under
    `LF_TOKEN_SHORTEST_SECONDS` (as a failed refresh, `SecretRefreshFailed`);
    and each kept field if it is visible ASCII, at most
    `LF_TOKEN_KEPT_FIELD_BYTES`. A failure names lengths, never the value.
  - writes the time of the attempt on the entry (`lf_token_attempted_at`),
    and its failure, redacted (`lf_token_last_failure`), and keeps both in
    the process's own memory too. Within `LF_TOKEN_ATTEMPT_GAP_MS` of the
    later of the two, it makes no other: the call fails with the last
    failure, or uses the token it holds. Another process sees an attempt
    only once it is written: an entry from the environment, or a write that
    failed, holds the gap in one thread of one process only.
  - counts the exchange as one of the run's requests. One made outside a run
    counts toward nothing.
- The module is sent `access_token`, `expires_at` and the kept fields beside
  the declared fields but the key. `access_token`, `expires_at` or a kept
  field set as `LF_SECRET__<ENTRY>__<FIELD>` is refused by name.
- A call to an adapter that would carry a value shaped like a private key (a
  PEM private key, or a Google key file) in any of its settings or
  credential fields fails before it is sent, and before any token is made
  for it, for every kind of credential:
  `PRIVATE_KEY_IN_FIELD: the field {field} holds a private key; {module} is
  sent every field but {key}`. `listen-fire credential add` and `update`
  refuse such a value typed into any field but the key, and `listen-fire
  connect` one typed into an adapter's or a role module's setting, with the
  same name.
- The key field's name stored on an entry (`lf_token_key_field`) withholds
  that field from every call to an adapter module, whether a WebAssembly
  module, one served as its own process or one reached at a URL, as a
  setting, a credential field and the bearer, the first manifest call
  included, before any declaration is read. It withholds it too from every
  call to a WebAssembly module that fills a role, the first included.
- A WebAssembly module that fills a role may declare one credential in its
  manifest answer, which its install entry fills. Its settings never carry,
  on any call, the key field its declaration or the stored name gives,
  `access_token`, `expires_at`, or any `lf_token_` field, whether the install
  is pinned or not, and never the kept answer fields: those the pin names
  from the first call, those the declaration names from the second. The first call to every WebAssembly role module, which asks what it
  declares, leaves out every setting whose value is shaped like a private key,
  whatever the module declares; `listen-fire connect` prints one line naming
  each setting left out, never its value. After it, a value shaped like a
  private key in any other setting of a module that declares a `jwtBearer`
  credential, or whose install is pinned, fails the call with
  `PRIVATE_KEY_IN_FIELD`.
  `listen-fire connect role=@publisher/name` prints its declaration, with the
  line that one copy of the module serves every tenant of the host so the
  identity its key gives is used for every tenant's calls to that role, and
  pins its install by the rules above. A script, which `--yes` and input that
  is not a terminal ask nothing of, puts the credential's fields in the
  install's entry of the secrets file or in `LF_SECRET__<ENTRY>__<FIELD>`
  before it runs `connect`; one that holds no value for a field the
  declaration does not mark optional is refused by name, and nothing is
  written.
- Every call after the first to a role module that declares a `jwtBearer`
  credential carries `credential` beside `settings`: the credential's name
  and its declared fields without the key, the token the host made from the
  install entry among them. The host makes that token as it makes an
  adapter's: before the first call, again once it nears its end or the module
  answers `unauthorized` or `credential_refused`, under the pin, the gap
  between attempts and the numbers below. The install's `oauth_token_url`
  replaces the declared token address, as an adapter's does, and the pin is
  of the declaration after it. A role with no install entry fails such a call
  by name. While `listen-fire connect` sets the module up, before it writes
  the entry, those calls carry no `credential` and no token is made. A role
  module's token exchanges are not counted toward a run's requests.
- A role module that declares a credential of any kind but `jwtBearer` is
  refused by name when its manifest is read: only `jwtBearer` is offered to a
  role module in this release.
- A role module served as its own process that declares a `jwtBearer`
  credential is refused by name when its manifest is read:
  `CREDENTIAL_DECLARATION_REFUSED: module "{name}": a role module served as
  its own process cannot declare a jwtBearer credential; listen-fire makes
  that token only for a role module that runs as WebAssembly`.
- A role module that declares no `jwtBearer` credential is sent its settings
  as before, a value shaped like a private key included (for a WebAssembly
  one, from its second call on). The role modules served as their own
  processes (the npm packages `@listen-fire/document-ai`,
  `@listen-fire/models` and `@listen-fire/wake-cloud-tasks`, each in a
  repository of its own) still receive a Google key as a setting on
  every call after the first, which asks what they declare, and sign with it
  themselves. A WebAssembly module that declares a `jwtBearer` credential is
  never sent its key. One served as its own process or at a URL that declares
  one is refused once its manifest answer is read; its first call carries no
  setting when the install holds a stored key field name or a value shaped
  like a private key, and otherwise carries every setting, as before.
- The Node hosts make the token as listen-fire does, with the same rules,
  names and texts: the embedder (`@listen-fire/embed`), a WebAssembly module
  the module kit loads, and the engine's client of a module reached at a URL.
  - A module the embedder runs as code in its own process is trusted with
    that whole process: it can read anything the process can, the secrets
    store included, but the host hands it the token and every field but the
    key and the `lf_token_` fields, as it hands any module.
  - There is no `connect`. `host.tokenDeclarationOf(module, { oauthTokenUrl })`
    answers each `jwtBearer` declaration as the host holds it, the text its
    digest is taken over, and the three fields the program stores on the
    credential to approve it (`lf_token_declaration`, `lf_token_key_field`,
    `lf_token_kept_fields`). The module is named by the package it was
    registered with, else by its name. A credential without them is refused
    before anything is signed: `TOKEN_DECLARATION_CHANGED: credential
    "{name}" has no pinned token declaration; store the digest
    tokenDeclarationOf({module}) answers in its lf_token_declaration field`;
    one whose digest is another declaration's: `TOKEN_DECLARATION_CHANGED:
    {module}'s credential "{name}" declares a token address or claims that
    were not approved: store the digest tokenDeclarationOf({module}) answers
    in its lf_token_declaration field`. The digest is the one listen-fire
    pins for the same declaration and module, so a credential pinned by one
    host is approved on the other.
  - On a Node host the override of the token address is the credential's
    `oauth_token_url` field, which a tenant may be the one to set. The host
    honours it only when the embedding program's own code sets
    `allowTokenAddressOverride` (for example
    `createEmbeddedHost({ allowTokenAddressOverride: true })`); the field is
    then an address an operator typed, https or http to this machine. With the
    option off, a credential whose `oauth_token_url` differs from the declared
    token address is refused by name before anything is signed or requested.
    No module may update it.
  - The embedding program is the one that approves a declaration: it shows
    it (the token address and its host above all) to a person, or to
    whatever review its operator chose, before it stores the fields
    `tokenDeclarationOf` answers. Storing them without that approves the
    declaration unread:

    ```ts
    const [declared] = host.tokenDeclarationOf(module); // 1. get the declaration
    await showToPerson(declared.canonical); //            2. show it
    if (await personSaysYes()) await store(declared.fields); // 3. store the pin on a yes
    ```
  - `connect` reads Google's whole JSON key file typed into the key field
    into the key and `client_email`, and refuses a value shaped like a
    private key in any other field with `PRIVATE_KEY_IN_FIELD`.
  - The token, its end and the attempt fields are written back to the
    embedder's secrets store through its own `writeBack`. A store that cannot
    keep them answers `not_persisted`: the token and the attempt then live in
    the process's memory only, and another process makes its own.
  - A WebAssembly module the module kit loads with no list of the hosts it
    reaches, or with `reachesAnyHost`, cannot declare the kind. A module
    reached at a URL that is not this machine cannot declare it.
  - The numbers below are `createEmbeddedHost({ tokenSettings })` by the
    same names; one not given there is read from the environment.
  - `LF_TOKEN_CALL_TIMEOUT_MS` takes any positive value in every host.
    listen-fire's own tool makes its credential lock's wait and stale age
    follow it. A Node embedder whose secrets are kept by a secrets module
    (`SecretsSlotBackend`) gives it `{ leaseMs: SecretsSlotBackend.leaseFor(callTimeoutMs) }`:
    its lock lease is 30 seconds unless it is given another, and a token call
    longer than the lease lets a second process make a token at the same time.
- The numbers an operator may set, each read once at start; a value that is
  not a positive whole number stops listen-fire by name:

  | Variable | Default | What it bounds |
  |---|---|---|
  | `LF_TOKEN_CALL_TIMEOUT_MS` | 10000 | one token call, whole; a caller waits for the credential's lock this long plus 5 seconds (at least 10 seconds), and a lock left by a process that died is taken over after twice that (at least 30 seconds) |
  | `LF_TOKEN_MOST_SECONDS` | 3600 | how long a token is kept, whatever the answer says |
  | `LF_TOKEN_SHORTEST_SECONDS` | 120 | the shortest lifetime accepted; at most `LF_TOKEN_MOST_SECONDS` |
  | `LF_TOKEN_ATTEMPT_GAP_MS` | 10000 | the shortest time between two attempts for one entry; under `LF_TOKEN_SHORTEST_SECONDS` less the 30 second refresh window |
  | `LF_TOKEN_BACKDATE_SECONDS` | 60 | how far back `iat` is set; a declared `statementSeconds` must be more |
  | `LF_TOKEN_MOST_BYTES` | 16384 | the token's length |
  | `LF_TOKEN_MOST_KEPT_FIELDS` | 4 | how many answer fields are kept |
  | `LF_TOKEN_KEPT_FIELD_BYTES` | 2048 | each kept field's length |

Your server's secret belongs to the install; a declared credential belongs to
the CONNECTION. One install serves many users: a movement connects once per
account, naming the credential each connection acts as,

```
hs_alice = connect #hubspot using alice_hubspot
hs_bob = connect #hubspot using bob_hubspot
```

and every call made through `hs_alice` is signed with the install's secret
and carries Alice's credential, every call through `hs_bob` Bob's. The host
binds each stored credential to one module and one of its declared
credentials (the platform's credential row; listen-fire's `module:` + `credential:`
secrets entry), and refuses at check a connection naming a credential bound
to another module, or to a credential the module does not declare. The OAuth
app you register at your provider (its client id and secret) belongs to the
install too, and stays with the host, which refreshes with it.

The host sends the connection's credential on every request, beside
`params`:

```json
{
  "protocolVersion": "2",
  "method": "poll",
  "cacheScopeId": "c0ffee",
  "params": { "config": {} },
  "credential": { "name": "attio", "fields": { "access_token": "…", "refresh_token": "…", "expires_at": "2026-10-17T12:00:00.000Z" } }
}
```

- Every field value is a string.
- The fields sent are the ones the declaration names, plus `access_token`,
  `refresh_token` and `expires_at` for an `oauth2` one. Anything else the host
  keeps beside them (its client secret, say) is never sent.
- `credential` is the one the connection names, under the declared
  credential it fills. Never more than one: the request has no `credentials`
  list (an older host that sends one is ignored). A module that declares none
  is sent none.
- The host sends a credential only to an installed module that declares it,
  and only over loopback or HTTPS.
- Never log it, echo it in an error, or store it beyond the call.

If your call changed the credential (you refreshed the token, or the provider
rotated the refresh token), say so beside the result:

```json
{ "ok": true, "result": { "events": [] }, "credentialUpdate": { "name": "attio", "fields": { "access_token": "…", "refresh_token": "…" } } }
```

- Only the fields you name change; the host merges them over the stored ones
  and writes them back to the credential the call carried (Alice's update
  lands on Alice's credential, never Bob's).
- Name only fields your declaration names (and the three token fields of an
  `oauth2` credential). An update naming any other field is refused, and the
  call fails.
- `credentialUpdate` may ride a failure (`ok: false`) too. Send it whenever a
  token changed, or a rotated refresh token is lost.

Refreshing:

- The host refreshes an `oauth2` credential itself, with the standard
  refresh-token grant at `tokenUrl` and the install's OAuth app, before a call
  when `expires_at` is near and once more when a call fails as unauthorized.
- A provider whose refresh is not the standard grant implements
  `refreshCredential`: `{}` → `{ fields }`, the changed fields. The credential
  to refresh is the request's `credential`.
- The host runs at most one refresh of a credential at a time, so two calls
  never spend the same refresh token.

### Declared inbound signatures

A module whose provider sends webhooks names how they are signed, and the
host verifies each delivery before `preprocessInbound` sees it:

```json
"inbound": {
  "providerKey": "attio",
  "scheme": "attio",
  "signatureHeaders": ["attio-signature", "x-attio-signature"]
}
```

- `providerKey` is the door's provider segment:
  `/api/public/webhook-sync/<providerKey>/<subscription>`. A built-in keeps
  today's key, so no subscription's URL changes.
- `scheme` is one of:

  | `scheme` | Provider |
  |---|---|
  | `hmac_sha256_hex` | lower-case hex HMAC-SHA256 of the raw body |
  | `airtable_mac` | Airtable's `x-airtable-content-mac` |
  | `attio` | Attio's signature |
  | `affinity_hex_or_b64` | Affinity's signature, hex or base64 |
  | `slack_v0` | Slack's `v0` signature over the timestamp and body |
  | `telegram_secret_token` | Telegram's secret token, compared whole |
  | `remote` | this protocol's own `x-listen-fire-signature` ([host door](#inbound-through-the-host-door)) |

- `signatureHeaders` lists the headers that may carry the signature, in lower
  case; the first one present is read. `slack_v0` also reads
  `x-slack-request-timestamp`, which the scheme fixes, and refuses a request
  whose timestamp is more than five minutes from now (a replay).
- `deliveryId` (optional) names the header that carries the provider's id for
  a delivery, `{ "header": "x-github-delivery" }` (lower case, as
  `signatureHeaders`). The host reads it before `preprocessInbound` and keeps
  a second delivery under the same id at the same subscription out: it answers
  200 `{ ok: true, duplicate: true, eventsProcessed: 0 }` and queues nothing.
  Without it every delivery is kept under an id the host mints, and none is a
  duplicate. Ignored for `scheme: module`, whose check names the id itself.
- `intercepts` (optional) names requests the host answers itself, unsigned,
  before verifying: `slack_url_verification` echoes Slack's `challenge`.
- `secretIssuedBy` (optional) says who sets the key deliveries are signed
  with. `installer`, the default: whoever installs the module sets it (`listen-fire
  connect` generates one or takes the one typed). `provider`: the provider
  issues it when the webhook is registered, as `ensureEventSubscription`'s
  `secret`; nobody is asked for it, and a registration that returns none is
  refused (and withdrawn). Attio and Airtable issue theirs.
- `captureHeaders` (optional, lower case; adapter protocol 2.6) names the
  headers your inbound handling reads besides the body. A kept delivery holds
  its request for a replay (`listen-fire listens replay`), and of its headers
  only these, beside the two the host reads itself under a declared scheme:
  `content-type`, which it decodes the body by, and the `deliveryId` header.
  None by default. A header that may carry a credential is refused when the
  module is described: `cookie`, any scheme's signature header, any of the
  declaration's `signatureHeaders`, and any name holding `signature`,
  `secret`, `token`, `key`, `auth`, `hmac` or `password`. A replay is not
  verified again.
- `redactFields` (optional; adapter protocol 2.6) names the fields of the
  body and the query string that may carry a credential, dropped before a
  request is kept: a JSON body's own members, a form's fields and the
  members of a JSON object a form field holds (Slack's `payload`), and the
  query's parameters. `@lf/slack` names `token`, its legacy verification
  token; `@lf/webhook` names the fields a sender that cannot sign puts a
  credential in (`token`, `access_token`, `api_key`, `apikey`, `api_token`,
  `secret`, `client_secret`, `password`, `signature`). Anything else in the body is kept as the provider sent it, so a
  kept request may hold what the provider puts there.
- One host rule for every scheme: a delivery is refused when the key it
  should be signed with is missing, blank or still the placeholder a
  subscription holds before its registration returns a secret, and when its
  signature is wrong. No scheme is lenient for a module (a built-in keeps its
  door's behaviour only until it moves onto a module manifest).
- A scheme or intercept the host does not know refuses the manifest; it is
  never silently left unverified. A provider no scheme fits checks its own
  requests ([below](#a-module-that-checks-its-own-inbound)).

### A module that checks its own inbound

A provider no scheme fits (Mailgun's form signature, Resend's Svix), or one
that needs a handshake answered (Meta's verification `GET`), is checked by the
module itself. The manifest says so, and lists `checkInbound`:

```json
"inbound": { "providerKey": "mailgun", "scheme": "module" }
```

- No `signatureHeaders` and no `intercepts`. `secretIssuedBy` and
  `captureHeaders` are as above: a replayed request carries only the headers
  `captureHeaders` names, never its signature.
- The door takes `POST` and `GET` for it (only `POST` for a declared scheme).
- The host hands each request to `checkInbound`, as it arrived, and sends what
  the module answers. It verifies nothing itself, and does not call
  `preprocessInbound` for it.

```json
{
  "request": {
    "method": "POST",
    "path": "/api/public/webhook-sync/mailgun/mail",
    "query": "",
    "headers": { "content-type": "application/x-www-form-urlencoded" },
    "body": "c2VuZGVyPWFkYSU0MGV4YW1wbGUuY29tJi4uLg=="
  },
  "secret": "key-3b2f…"
}
```

- `body` is the exact bytes, base64. Header names are lower case, each with
  its first value.
- `secret` is the subscription's key, present only when it is usable (not
  missing, blank or the placeholder before registration). Refuse when you
  need it and it is absent.
- `checkpoint` is what your last `accepted` answer returned.
- `replayed` (adapter protocol 2.6) is `true` when the host is running a
  request it kept itself again (`listen-fire listens replay`), not one that
  arrived. The host vouches for the request: skip your signature check and
  your timestamp window, which would refuse a request signed days ago, and
  answer as for any request, your lookups made afresh. The host sets it only
  for a replay, from nothing a sender controls, and never for a live request;
  read it from this field alone, never from a header, the query or the body.
  The replayed request holds only the headers your `captureHeaders` names, so
  its signature is not there to check. A module older than 2.6 ignores
  `replayed` and checks as before, and refuses the replay.
- The request carries the install's credential, as any call does: the keys a
  check reads (a verify token, the API key a thin notification is fetched
  with).

The answer is one of three:

| `outcome` | Fields | The door answers |
|---|---|---|
| `accepted` | `events`, `arrivals?`, `checkpoint?`, `deliveryId?`, `reply?` | 200 `{ ok, eventsProcessed }` once the arrivals are logged and the events are queued, as for any delivery, or `reply` (a 2xx `status` with `text`, `html` or `json`) in its place; a non-empty `deliveryId` already kept at this subscription answers 200 `{ ok, duplicate: true, eventsProcessed: 0 }` and queues nothing |
| `refused` | `status?` (a 4xx) | `status`, default 401, `{ "error": "signature_invalid" }` |
| `reply` | `status`, `text?`, `html?` or `json?` | exactly that: `text` as `text/plain`, `html` as `text/html` (a page your module serves at its door), `json` as JSON, none as an empty body; nothing runs |

```json
{ "outcome": "reply", "status": 200, "text": "1158201444" }
```

A throw is an internal failure: the door answers 500 and the provider
retries. The module kit reads the request for you (`inboundRequest(input)`:
its bytes, text, JSON, form, query and headers) and builds the answers
(`accepted`, `refused`, `reply`).

### Polled sources and periodic tasks

A source with no webhooks is polled:

```json
"poll": { "intervalSeconds": 300 }
```

A listenable edge declaring `delivery: polled` is polled once for every
listen on it ([Declaring a listenable edge](#declaring-a-listenable-edge);
adapter protocol 2.6). The declaration says the module answers `poll`; the
interval is the edge's own (below).

- `poll`: `{ edge, filter?, scope?, cursor? }` → `{ arrivals, cursor?, pollAgainAt? }`.
  `edge` is the edge's name. `filter` is the part of the listens' `WHERE` on
  the edge that you take (an expression, as a hop's `where` hint is: a field
  your declaration gives `filterOperators`, on an edge whose `capability` says
  `filter: "native"`); absent when you take none of it. An OR of `==` on one
  field reaches you when the field declares `in`, and an OR of `List.includes` on
  one field (a record containing any of the values) when it declares
  `containsAny`; module-kit's `takenComparisons` reads them as `in` and
  `containsAny`. `scope` is the id of
  the record the edge hangs off, when the listens watch it under one. `cursor`
  is what your previous poll answered, absent the first time. Each arrival has
  the shape of [Reporting arrivals](#reporting-arrivals).
- **One poll per connection, edge, filter and scope.** Every listen whose
  traversal ends on the same edge of the same connection, with the same
  filter you take and the same scope, shares one poll and one cursor. Two
  listens with different taken filters are two polls.
- **`takenApplied`.** Set `takenApplied: true` on an arrival only when you
  applied `filter` to it. Without it, the host checks the whole filter
  itself, so a filter you ignored is still honoured.
- **A first poll only arms.** The host keeps its `cursor` and fires nothing:
  what was there before the listen is not news.
- **The interval** is lf.yaml's `pollEvery` for the connection
  (`pollEvery: { <credential>: <duration> }`, the connection named by the
  credential it polls as, or by your module for one that uses none), else
  the edge's `pollEverySeconds`.
- **`pollAgainAt`** (adapter protocol 2.7) is when the edge is next worth
  polling, as an ISO instant: the time of the next thing you know is due. The
  host polls that edge next at the earlier of it and one interval on, and
  never sooner than a second after the poll, so a time already past is soon,
  not at once. Answer it with every poll it applies to, the first included:
  the host keeps no earlier answer. The cron unit answers its next tick, so a
  schedule fires on time rather than up to an interval late. Leave it out to
  be polled on the interval alone.
- What a poll returns is handled as a pushed arrival is: logged for the
  waits, then judged against each listen sharing the poll, each running once
  per identity and version. A poll that fires a listen is kept as a delivery
  of its own, so an arrival on another edge in the same page (a comment on
  the note that started a run) answers that run. A record edited so that it newly matches a
  listen's filter is a new version, so it fires.
- An entry point's root collection says what it takes with `capability` on
  the entry (`{ "filter": "native", "supportsLimit": false }`), as a
  reference does on its edge.
- An entry point may state `expectedRecords`: about how many records the
  collection holds in a connected account, a whole number of zero or more. A
  rough order of magnitude is enough. A walk whose `WHERE` the module does not
  apply reads the whole collection on every run: the checker warns on one
  over a collection of 10,000 records or more, or one that states no size.

Housekeeping on a schedule, per install (renewing a webhook the provider
expires, say):

```json
"periodic": [{ "name": "renew_webhook", "intervalSeconds": 86400 }]
```

- The host calls `runPeriodic({ name })` every `intervalSeconds` for each
  install, with that install's credential. It answers `null`.

### Plugins

A module may serve plugins instead of (or as well as) an adapter: functions a
movement calls. It declares them as one package, which a program imports by
its tag:

```json
"plugins": {
  "package": "@lf/web",
  "plugins": [
    {
      "name": "fetch-url",
      "spec": {
        "args": ["url", "email"],
        "priced": false,
        "argTypes": { "url": "text", "email": "text" },
        "requiredArgs": ["url"],
        "effects": { "reads": ["the web"] },
        "output": { "kind": "value", "type": "text" },
        "description": "The page at a URL, as text."
      }
    }
  ]
}
```

```
import { `@lf/web` as web } from plugins
page = web.fetchUrl(u)
```

- `package` is the tag, matched exactly and never parsed.
- Each plugin's `name` is its registered name; a program calls it by the
  camel case of it (`fetch-url` → `fetchUrl`). Two names that spell the same
  (`fetch-url`, `fetch_url`) are one plugin declared twice, and refused.
- `spec` is what the checker reads: the arguments a call may write, their
  types, the required ones, its effects, whether it may cost money
  (`priced`), what it hands back (`output`), the arguments a
  `through [ … ]` stage feeds it (`fedArgs`), and `fedByExtraction` for a
  plugin that only reads what the stage extracted. Its optional
  `description` says what the plugin does; an author's editor shows it when
  they hover a call.
- `pure: true` says the same arguments give the same answer until the host
  says otherwise; absent means not pure. `maxAgeSeconds` (a whole number
  above zero) is how long a host may keep an answer, and only a pure plugin
  declares one: `maxAgeSeconds` without `pure: true` is refused. Both are
  optional spec members of the protocol's current minor (no new minor row).
- An argument's type in `argTypes` may be any catalog type, a branded one
  included (`{ "kind": "branded", "of": "text", "brands": ["claim:email/address"] }`):
  the checker refuses a call (`MOV_BRAND_REQUIRED`) whose argument is plain
  text, a value of unknown type, `json`, or the result of any operation on a
  branded value, and accepts one read from a field or answer carrying the
  brand. An argument of another type than the one declared is refused
  (`MOV_CALL_ARG_TYPE`) by the check a function's argument is held to, with
  the same message but for the function's name. A parameter that takes one of several brands is a catalog `union`
  (`{ "kind": "union", "of": [ …branded types… ] }`); either member fits. A
  plugin declared in TypeScript writes the same as `{ kind: 'branded', of:
  { kind: 'string' }, brands: [...] }` and `{ kind: 'union', of: [...] }` in
  its parameter's `type`.
- `plugins` pairs with the method `invokePlugin`:
  `{ name, config, extractedContext }` → `{ text?, data?, records?, outcome?, costMicrodollars?, files?, warnings? }`.
  `config` is the author's arguments by name; `extractedContext` the fields
  extracted so far inside a stage (empty otherwise). The answer is what the
  plugin added: fetched `text` to extract from, `data` fields, `records` (one
  per thing it fetched, for a records output), an `outcome` for the trace,
  and what its own work cost that nothing else priced.
- **`files`** (a plugin that makes a file): `{ "<field>": { name?, contentType?, base64 } }`.
  Bytes do not ride the envelope as a URL a plugin could serve, so the plugin
  hands them over inline and the host stores each file (the platform under the
  team's key prefix, listen-fire as one of the run's documents) and puts the file it
  made at `data.<field>`. A plugin declaring a `value` output of type `file`
  answers it as `files.value`: the call's value is that file.
- **`warnings`**: text the run's author should know; each is a warning on the
  run (`MOVENG_PLUGIN_WARNING`) naming nothing but what the plugin said. A
  plugin that did what it could, and tells you what it could not
  (`@lf/pdf`: characters its default font cannot draw).
- A plugin module answers `manifest` with `supportedTriggers: []` and lists
  only `manifest` and `invokePlugin` (and `refreshCredential` if it needs
  one) in `methods`.

#### Pure plugins and their answers

A plugin whose spec says `pure: true` promises the same answer for the same
arguments until it says otherwise, so a host may call it where only a pure
expression may stand: a listen's filter, and a wait's `WHERE`. The host asks
it once for each new argument and keeps the answer (adapter protocol 2.10).

- **Asked as a call is.** A host asks `invokePlugin` with the arguments bound
  to the plugin's parameters by position, as a program's call binds them, and
  reads the call's value from the answer (`data.value`, or the `text` it
  answered).
- **Kept by plugin and arguments.** An answer is kept until the module
  invalidates it, or until its age passes: `maxAgeSeconds` when the spec
  declares one, and never more than five minutes. An invalidation reaches
  only the host process that started the module, so the cap bounds how long
  any other process holds an answer that changed.
  A host that could not reach the module (it did not start, the connection
  failed, or something in between answered an HTTP error) keeps nothing: the
  arrival waits, and is judged again once the module answers. An error the
  module answers itself is no answer: a listen leaves the arrival unjudged
  (an `Arrival Not Judged` event names the error), and a run whose wait asked
  it fails, as any plugin call's error fails it.
- **What waits, and in what order.** A listen that calls a pure plugin takes
  its arrivals in the order they came: while one waits for its module, every
  later arrival of that listen that would fire waits behind it (`waiting
  behind an earlier arrival`), and whatever drains the host's work
  (`listen-fire serve`, or a `listen-fire drain` behind `serve --doors-only`)
  judges the waiting ones again, oldest first, every 30 seconds. A wait's arrival its module could not
  answer is left unjudged with the ones after it, the run stays parked, and it
  is woken to judge them again on the same cadence.
- **`plugins.invalidate`** (module → host). When an answer changes (a member
  leaves the team), say so at the host's plugins door,
  `POST {host}/api/public/adapter/{module}/plugins` with the host's token:
  `{ "method": "plugins.invalidate", "params": { "plugin": "isMember", "args": ["ann@acme.com"] } }`.
  `plugin` is the name the module declares; `args`, as a call passes them,
  forgets that one answer, and without `args` every answer of the plugin is
  forgotten. The host answers `{ "result": null }`. In the module kits it is
  `ctx.host.invalidatePluginAnswers({ plugin, args? })` (TypeScript) and
  `ctx.invalidate_plugin_answers(plugin, args)` (Rust). An older host serves no
  such door, and the kits read its refusal as nothing to forget.
- **A stale answer** is the cost of keeping one: a removed member gets
  through until the module invalidates the answer, or its `maxAgeSeconds`
  passes. Declare `maxAgeSeconds` when a change can happen without the module
  learning of it.

### Kinds, settings, spend and the host's models

- **Kind.** The manifest may say what the module is: `"kind": "adapter"`,
  `"plugin"` or `"core"`. A `core` module fills one of the host's core
  services and names it in `"slot"`: `models`, `judge`, `store`, `files`,
  `limiter`, `browser`, `wake`, `ocr`, `secrets` or `movements`.
  The host names one module per slot (lf.yaml's `core:`); a slot's contract
  is its methods and its conformance suite: [store](store-slot.md),
  [limiter](limiter-slot.md), [models](models-slot.md),
  [judge](judge-slot.md), [files](files-slot.md), [browser](browser-slot.md),
  [wake](wake-slot.md), [ocr](ocr-slot.md), [secrets](secrets-slot.md),
  [movements](movements-slot.md), each over [the transport](#transport). A core
  module answers `manifest` with `{ protocolVersion: 2, protocolMinor, name,
  kind: "core", slot, methods }` (`protocolMinor` as [Versioning](#versioning)
  says: optional, what the module needs its host to speak, never raised by its `methods`).
  Without `kind`, a module is an adapter, or a plugin package when it
  declares `plugins`.
- **Settings.** Construction arguments the install supplies (an Airtable
  `base`, a Sheets `spreadsheet`) are declared, each
  `{ name, label?, secret?, optional?, address? }`:

  ```json
  "settings": [{ "name": "base", "label": "The Airtable base id" }]
  ```

  A setting without `optional` is asked for when the module is set up
  (`listen-fire connect`, the platform's install screen) and is sent on every
  request as `"settings": { "base": "app123" }`. `optional` says the module has
  a default for it: `listen-fire connect` does not ask about it (unless it is also
  `secret`, which has no default to leave it at: at a terminal `connect` asks with
  hidden input, and return skips it), and the setting
  is not stored, and not sent, until a person gives it with
  `--setting <name>=<value>`. Read an absent one as your default. A person
  changes or removes one later by connecting again with the same flag
  (`--setting <name>=` removes it). Put the default in the label, as `listen-fire modules show` prints the label.
  A Node product that starts a module with `startInstalledNodeModule` sends each
  connection's settings, the `constructionArgs` its `moduleHost` answers for the
  connection, on every request, after refusing by name a setting the module
  does not declare, a setting it needs that is not given, and a value that is not text.
  Such a product refuses at the start a module that declares `files`, a poll or periodic tasks, naming what it
  declares (`NODE_MODULE_NOT_SERVED`). It starts a module that declares a webhook (`inbound`) and does not yet serve
  that webhook: no inbound request reaches the module, and its other calls work.
  `address` is `{ "defaultPort": 5432 }`. It marks a setting whose value is a
  URL. A module that fills a role is lent connections to the URL's host and port, or to `defaultPort` when the URL names
  none; no other module is lent one ([which addresses](lent-connection.md#which-addresses)). A setting named
  `lf_tls_roots` is refused: listen-fire keeps it for itself.
- **One credential.** A request carries `credential`, the one the connection
  names, under the declared alternative it fills. Read it from
  `ctx.credential`; `ctx.credential.name` says which alternative it is. One
  `credentialUpdate` rides an answer: that credential's.
- **A refused token.** Answer `ok: false` with the code `credential_refused`
  when the provider refused the request's credential. The host refreshes it
  (its OAuth 2 grant, or your `refreshCredential`) and retries the call once.
- **Spend.** An answer (on success or failure) may carry what the call spent
  on a paid service:

  ```json
  { "ok": true, "result": { … }, "cost": [{ "microdollars": 1500, "label": "enrichment-api" }] }
  ```

  The host adds each line to the spend of the run that made the call, so the
  run's cost cap (`maxRunCostUsd`) counts it.
- **Requests.** An answer (on success or failure) may carry how many web
  requests the call sent to its provider, retries included, and not the
  requests to the host's own address:

  ```json
  { "ok": true, "result": { … }, "requests": 3 }
  ```

  `requests` is a whole number, 0 or more. The host adds it to the run's count
  of requests to outside systems (`maxRunRequests`, [run limits](run-limits.md#requests-to-outside-systems)).
  An answer with none, or one that cannot be read, counts 1. The host takes the
  number on the module's word. The module kit states it on every answer for you.
- **The host's models.** A module that declares `models` may ask the host's
  models slot for a model call. It declares it as `capabilities: [models]`:
  in the `lf.capabilities` of an installed package, in the lock manifest, or in
  its `lf-external.yaml` when it runs as a process the host starts. The
  manifest answer's `hostModels` member is not read by listen-fire.

  ```
  POST {listen-fire}/api/public/adapter/{adapterType}/models
  { "label": "crm.summariseNote", "system": "…", "userMessage": "…", "model": "claude-sonnet-5" }
  → { "text": "…", "cost": [{ "microdollars": 812, "label": "anthropic/claude-sonnet-5" }] }
  ```

  Each process the host starts holds a token of its own in `LF_HOST_TOKEN`,
  sent as `Authorization: Bearer <token>`. The OCR, records and plugins doors
  take it as the models door does. A token this listen-fire process never made
  (one an earlier run made, or any other string) is answered 401
  `{"error": "unauthorized"}` at every one of those doors. The limits door
  takes the ticket of the call it serves, not this token. The models door
  answers 403 to a holder that does not declare `models`:

  ```json
  { "error": "capability_not_lent", "message": "acme_crm asked for a model but does not declare models in lf.capabilities. (MODULE_CAPABILITY_NOT_LENT)" }
  ```

  Modules the host runs in one shared Node process hold one token between
  them, so the door tells the holders apart by the module name in the path: a
  mount that does not declare `models` is refused though its neighbour in the
  same process declares it. The name is the one the host filed the mount
  under, the external's name, which the module kit writes from the mount's
  path. A token held by one module is not compared with the path's name, so a
  process that is its token's only holder is answered by what it declared,
  whatever name its path carries.

  A token belongs to the process it was made for, and the door does not check
  who presents it: whoever presents a token is answered as its holder, by what
  the holder declared. A token is made when its process is first started and
  kept until the listen-fire process that made it exits, so a process the host
  stops and starts again holds the same token, and a token of a process that
  has stopped is still answered. A module that fills the models role is not
  answered, since it is what answers.

  A `schema` (a JSON schema, with `toolName` and `toolDescription`) asks for
  the reply as `data`. The door bills no run itself: add its `cost` to the
  `cost` of the answer whose work asked it. The module kit does both for you.
  A run is charged that cost only while a step of that run is calling the
  module. An ask made at any other time (a listen's poll, a webhook's set up, a
  probe made by `check`) is answered and its cost is charged to no run.

  An ask may carry `budget`: the call's `budget` less what that call's earlier
  asks cost (the module kit does this). The host refuses an ask that would
  take the run past it before the models module is asked, by the rule a
  judge's ask is held to (the run's budget is spent, or the prompt alone,
  priced at the models module's published prices, costs more than is left), and
  answers 200 `{ "error": { "kind": "budget", "message": "this run's cost budget is spent: the priced call was refused before it started" }, "cost": [] }`,
  its `cost` what the ask spent before it was refused. An ask with no
  `budget`, or `null` as `remainingMicrodollars`, is answered as before. The
  door keeps no account per run of its own: it refuses by the figure the
  module carries back with each ask, which the host handed the module with
  the step's call. A module that sends no figure, or a larger one, is not held
  to the run's budget; a module is trusted with what its host hands it. Two
  asks a call has in flight together carry the same figure, so a call can pass
  the budget by the cost of the asks in flight. A host that is not listen-fire may put
  `budget` on the calls it makes for a step and refuse an ask past what the ask
  carries; one that does neither answers every ask, as 0.18.0 did.

  A Node host puts `budget` on each call a step makes to a module, a
  component's or a process's, as listen-fire does, and answers the same
  refusals in the same words. Its door (`answerModels` in
  `@listen-fire/engine`) and the door a component loaded by
  `@listen-fire/embed` asks through (`moduleHost.models`) answer an ask
  whose `budget` is zero or less with the refusal above, without asking the
  host's models. The door holds no price table, so the price checks are the
  host's models' to make: the models `@listen-fire/embed` lends over a models
  role module (`hostModelsOverRole`) refuse an ask whose prompt alone costs
  more than is left, and an answer that spent tokens and reports no cost, in
  listen-fire's order and words. Models a product writes itself make neither
  check unless it adds them. The host's models answer the ask and its `cost`
  and charge no run themselves: the cost rides the module's answer to the
  step's call, which charges the run once. They may answer the budget's
  refusal themselves, with what they spent. A host whose models throw
  `HostModelNotLent(module)` is answered the 403 above, in its words. In both
  hosts an ask billed during a step's call that then times out or crashes is
  charged to no run, since no answer carries its cost.
- **The host's OCR.** Any module the host started may ask its ocr slot for
  the text of a scanned PDF or an image ([ocr-slot.md](ocr-slot.md)):

  ```
  POST {listen-fire}/api/public/adapter/{adapterType}/ocr
  { "bytes": "<base64>", "contentType": "application/pdf", "label": "web.vc-url-retrieval" }
  → { "text": "…", "pages": 12, "cost": [{ "microdollars": 18000, "label": "document-ai/ocr" }] }
  ```

  Authentication is the models door's. An empty slot answers 503
  `ocr_slot_empty`, saying so. Like the models door it bills no run itself;
  the module kit's `ctx.ocr` charges the read to the answer that asked.
- **Limits.** The manifest may declare the provider's limits on calls, so the
  host never sends more than it allows:

  ```json
  "limits": [{ "scope": "credential", "calls": 100, "per": "10s", "burst": 20 }, { "scope": "module", "concurrent": 4 }]
  ```

  Each limit counts per `scope`: `credential` (one user's grant), `module`
  (every install on the host), `install` or `team`. `calls` and `per` (a
  duration: `500ms`, `10s`, `1m`, `1h`, `1d`) go together, and the host keeps
  them as a token bucket that never passes more than `calls` in any `per`.
  `burst`, optional and only with `calls`, is how many calls may go at once:
  a whole number from 1 to 95% of `calls` less one; without it, a quarter of
  95% of `calls`. `concurrent` caps calls at once. The host holds a call until it is within all of them (its
  [limiter slot](limiter-slot.md)). A module declares at most 16 limits; with
  more, `listen-fire` refuses to start it and names `LF_MODULE_DECLARED_LIMITS`,
  the setting that raises that number.
- **The limits door.** One call to a module can become several requests to
  its provider, plus retries. A module that declares `"hostLimits": true`
  (its author's choice, never implied by `limits`; see the last bullet)
  asks the host before each of those requests, so its `limits` count them
  rather than the host's calls. On each call the host hands it the door:

  ```json
  { "method": "listEntryPoints", …, "hostLimits": { "url": "http://127.0.0.1:4100/api/public/adapter/%40acme%2Fcrm/limits", "ticket": "…" } }
  ```

  Before each provider request, and after it:

  ```
  POST {hostLimits.url}            Authorization: Bearer {hostLimits.ticket}
  { "op": "acquire" }                          → { "outcome": "granted", "permit": "p7" }
                                               or { "outcome": "wait", "retryAfterMs": 400 }
  { "op": "release", "permit": "p7" }          → {}
  { "op": "throttle", "retryAfterMs": 30000 }  → {}
  ```

  - The door never waits. On `wait`, wait that long and ask again.
  - `throttle` reports a provider's "too many requests" (HTTP 429) and its
    `Retry-After`. Every request counted as the same credential (or install)
    is held until then, the host's own calls included.
  - `retryAfterMs` is a wait read by the rule under Throttle below, in
    milliseconds: a throttle with none, or a `retryAfterMs` that cannot be
    read, is refused as `bad_request` (HTTP 400).
  - The ticket names the call to the host. The host counts under the
    module, install, credential and team it resolved for that call; the
    module sees no counter and no scope's value.
  - The ticket is good until the call answers. A permit not yet released
    then is released by the host.
  - A call that carries `hostLimits` is not counted by the host itself, so
    no request counts twice. A call without it was counted by the host as a
    whole (listen-fire offers the door only to a module on its own box, from a
    process that listens). The module then asks nobody. That is the count
    against the module's `limits`. The run's count of requests
    (`maxRunRequests`) is separate: a module that declares no `hostLimits` is
    still counted for the run, by the `requests` its answer states or 1.
  - The module kit does all of this inside `ctx.fetch`. A module declares
    `hostLimits` (TypeScript: `hostLimits: true` in `defineModule`; Rust:
    `.declare("hostLimits", Js::Bool(true))`) only if every provider
    request goes through `ctx.fetch` (TypeScript) or `ctx.permit()` (Rust).
    A request made any other way (the global `fetch`, another client) is
    counted by nobody, since the host stops counting that module's calls.
    The kit never declares it for you: `limits` alone leaves the host
    counting each call once. Requests to the host's own address (its files,
    its doors) are not counted. The Rust kit has no HTTP client of its own:
    take `ctx.permit()` before each request, and hand it back with
    `release()` or `throttled(retry_after)`.
  - A host that loads modules in process (the platform) or an embedder that
    hands no door is unchanged: `ctx.fetch` is then the plain fetch, and the
    host counts calls as before.
  - **A module run as a WebAssembly component** has no door. Each web request it
    makes counts for the run, whether or not it declares `hostLimits`. When it declares
    `hostLimits`, `listen-fire` counts each web request the component makes,
    itself, before sending it, and does not count the call as a whole:
    - A request counts under the same limits and scopes as a call would: the
      module's `limits`, per credential, module, install or team, as the
      module's connection resolves them. The module sees no counter.
    - The request waits for a place, for at most the longest wait: 120 seconds
      (`LF_MODULE_REQUEST_WAIT_MS`), or until its call's own time limit if that
      comes first. A place that opens only after that, a limit such as one call
      a day that is already spent, fails the request at once and does not wait
      to find out.
    - A request that waited out the longest wait, or whose limiter failed, is
      not sent. The component's fetch fails with the WASI error
      `connection-limit-reached`. The module kit throws it as an error with the
      code `LF_LIMIT_REACHED`, which `retryingFetch` never retries, since the
      host has already waited; a write that met it is reported as not applied.
      The module's log gets a line that says why. When a limit held the request,
      the line names the module and the credential entry.
    - A 429, or a 503 with a `Retry-After`, from the provider holds that
      credential's next requests until the wait it names is over, read by the
      rule under Throttle below. A 429 with no `Retry-After` holds them for 1
      second.
    - A limiter that fails (the limiter module is down, or answers an error)
      fails the request with `connection-limit-reached`. The request is never
      sent uncounted.
    - At most 8 requests of one call ask the limiter at once
      (`LF_MODULE_REQUESTS_ASKING`); the others wait for one of those to
      finish, within the same longest wait.
    - A request that names no call is counted under the newest call in flight.
      When that call answers, the request is cut with it, even if an older call
      that was running when the request began is still running.
    - The Node host (`loadComponentModule`, an embedder) differs from `listen-fire` in
      three ways. It counts no request itself: each goes through the call's
      `ctx.fetch`, so the longest wait of 120 seconds, the cap of 8 asking
      requests and the cap of 256 waiting requests are the embedder's own,
      not the host's. The Node host has no option for them, because it cannot
      tell a wait for a place from the provider taking its time: one
      `ctx.fetch` does both, and a time limit on it would cut a slow provider
      and report a write that may have been sent as one that was not. An
      embedder that wants these limits keeps them in its `ctx.fetch`. It
      refuses a request
      that names no call, where `listen-fire` counts it under the newest call
      in flight. And it refuses a request that names a call that has answered,
      as `listen-fire` does.
    - A component may make no web request while it answers its `manifest` call.
      This holds for every component, with or without `hostLimits`: the host
      has not yet read what the manifest declares. A request made then fails
      with `connection-limit-reached`, and the component does not start if its
      manifest call needs it.
    - An external's name may not contain a bar `|`. The name begins every rate
      limit key, and a bar would let one name end where another begins.
    - **A module names which of its own calls in flight a request belongs to.**
      The kit's `ctx.fetch` names the call; a request that names none is
      counted under the one call in flight, and is refused when calls counted
      under different limits are in flight (two credentials of one module, say).
      So one running copy of a module that serves two credentials at once can
      name the wrong call, and spend one credential's allowance on the other's
      work. `listen-fire` treats one copy of a module as trusted with every
      tenant that connects it, and does not check which call a module names.
    - Without `hostLimits`, a component is counted per call, as before.
- **The records door.** A module listen-fire started may read the host's facts
  about its own runs, waits and releases at
  `POST {host}/api/public/adapter/{module}/records`, under the host token, as
  `ctx.records.read(method, params)` (module-kit). It names no event kind;
  the unit `system` turns its facts into events, in process. Its methods and rows are
  [system-events.md](system-events.md)'s. A host that serves none refuses a
  read by name.
- **Throttle.** An answer (on success or failure) may carry `retryAfter`, in
  seconds: the provider asked for quiet. The host sends no further call as
  that credential (or install, without one) until then. One rule reads every
  wait a module or a vendor names (an answer's `retryAfter`, the limits door's
  `retryAfterMs`, a vendor's `Retry-After` header), in both languages:
  - A number of 0 or more is a length of time, whole or not, held to 1 second
    at least and 120 seconds at most. A header may also be an HTTP date; one
    already past is 1 second.
  - Absent, or `null`, names no wait.
  - Anything else (a negative number, text that is not a number, an object)
    cannot be read. The limits door answers `bad_request`, as it does to a
    throttle that names no wait. Where nobody can be told (an answer's
    `retryAfter`, a vendor's header), the host logs it once and holds the call
    for 1 second, since the other side did ask for a wait.

  ```json
  { "ok": false, "error": { "code": "rate_limited", "message": "429", "retryable": true }, "retryAfter": 30 }
  ```
- **Event idempotency.** An event (`preprocessInbound`) may
  carry `idempotencyKey`, the provider's own id for the occurrence; a host
  that sees one key twice runs it once. A file ref's `size` (bytes) is kept
  wherever the ref travels.

### Serving a module

A module written with the module kit (`packages/module-kit`,
`defineModule`) is served as a process by `serve-module <module>`: it binds
the socket `MODULE_SOCKET` names (else loopback on `PORT`, 0 picks one),
prints `listening unix:<path>` (or `listening <port>`), and requires
`Authorization: Bearer <MODULE_TOKEN>` when that is set. The platform loads
the same module in process; both declare the same manifest.

To serve a module to a hosted platform, bind every interface with
`--host 0.0.0.0` and set `MODULE_TOKEN`: it is the bearer secret the install is
given. Put an https front on it (a proxy, or the host you run it on), since a
hosted platform reaches only public https addresses. It refuses redirects and
non-public addresses, and reaches loopback only in development.

A module's own state (`ctx.kv`) is small JSON per install: `get`, `set`,
`delete`, `list(prefix)`, and `compareAndSet(key, expected, value)`, which
writes only when the key still holds `expected` (undefined: unset), compared
as JSON values, and answers whether it wrote — of two writers that read the
same value, one wins.

A module built as a component keeps `ctx.kv` for the credential the call carries, in `listen-fire`'s database or in the store a Node host supplies: [module-state.md](module-state.md) says what it declares, when a call gets state, its limits, the commands that show and delete it, and what a Node host supplies.

### A module as a WebAssembly component

A module built with the module kit may be compiled to a WebAssembly component and loaded in process, with no process to start and no Node on the host's box. `listen-fire` (wasmtime) and an embedder's Node product load the same file and speak the same protocol to it. `@lf/airtable` ships this way.

- **Naming it.** An `lf-external.yaml` names a built-in module with `component:` (`@lf/<name>`; anything else is refused by name) where a served module names `module:` or `command:`. The module's `package.json` lists the file in `lf.component` and the hosts it reaches in `lf.reaches`. `listen-fire connect` writes `component:`. A listen-fire before this release refuses such a project by name.
- **The world.** The component is built from `packages/module-kit/wit/module.wit`. It exports `adapter.handle(tenant, envelope) -> string`, async: one envelope in, the protocol's answer out, and calls may overlap on one instance. It imports `host.log`, `host.base-url-override` (the API root the user pointed the module at, if any) and WASI 0.3 `http`, `clocks` and `random` (`wasi:random/random`, the bytes behind the component's `crypto.getRandomValues`, `crypto.randomUUID` and `Math.random`). It reaches nothing else: no sockets, no environment, and no files unless its package declares `files` ([module-files.md](module-files.md)).
- **The call's id.** Every envelope `listen-fire` sends to a component (an adapter's, a plugin's and a role module's) carries the member `lfHost`: `{ "call": "<the call's id>", "baseUrlOverride": "<the user's base URL, when there is one>" }`. The module kit takes it out before the module sees the envelope, and writes the id in an `lf-call` header on each request the module makes. The host charges the request to the call the header names, and takes the header off before the request leaves, whatever a module wrote. A request that names no live call is charged to every call live on that copy. [module-files.md](module-files.md#one-copy-of-a-module-serves-every-tenant-that-connects-it) has the rest.
- **Allowed hosts.** The module reaches its `lf.reaches` hosts over https on the default port, and the host of every base URL a user gave it (a connection's override, or a credential's `baseUrl` as the user wrote it), on any scheme and port, for as long as the instance lives. One instance serves every tenant, so that list is the union over them. A module whose package declares `lf.reachesAnyHost` (a sentence of why it cannot name its hosts) may send a request to any host over https on port 443; plain http and other ports stay refused for a host it does not name, and the address a name resolves to is not checked, for any host. A request elsewhere is refused with `LF_POLICY_REFUSAL` and never retried. A redirect is handed back to the module, never followed. A URL the module hands its host to fetch, such as a file's from `resolveFileRef`, obeys the same hosts, over http or https only. A credential update or refresh from the module that carries a field its host reads as the user's configuration is refused by name, and nothing is stored. In listen-fire those are `baseUrl`, `base_url_override`, `oauth_authorize_url`, `oauth_token_url`, `token_url`, `client_id`, `client_secret`, `redirect_port`, `external`, `module` and `credential`; in Node, `baseUrl`, `client_id` and `client_secret`.
- **Failure.** A module that traps answers the retryable transport fault, and the next call gets a fresh instance. In `listen-fire`, a call that runs past its deadline fails as timed out and its copy takes no new call; the next call gets a fresh instance, and the old copy is stopped when its other calls have ended. A Node host that loads the component does the same: the copy a call was let go on takes no new call, the next call gets a fresh copy, and the old one is stopped (`_util.stop()` of the runtime jco generated) once the last call running on it has ended. An I/O timeout drops only the call that waited.
- **Logs.** A component's own log lines go to the host process's console, once per instance, not to a connection's log.
- **In `listen-fire`.** Compiled code is kept under `LF_CACHE_DIR`, else `$XDG_CACHE_HOME/listen-fire`, else `~/Library/Caches/listen-fire` on macOS and `~/.cache/listen-fire` elsewhere; a cache that cannot be used is compiled past. The light build (no WebAssembly) refuses a component with "this build of listen-fire has no WebAssembly support".
- **In Node.** Loading a component needs Node 24.20 or later (older Node is refused by name) and two optional peers of `module-kit`: `npm install @bytecodealliance/jco-transpile@0.25.0 @bytecodealliance/preview3-shim@0.15.0`; without them the load is refused with that command. Requests go out through the embedder's own `ctx.fetch` on its main thread. That `ctx.fetch` must honour `redirect: 'manual'`: an answer it reached by following a redirect is refused by name. A call has a deadline, the loader's `callDeadlineMs` (default 300000 ms). A component that offers functions (a plugin module) loads with `module-kit/component_host`'s `loadModuleBytes`, which answers a plugin definition named by the install, with the package beside it, holding each function's spec exactly as the component's manifest sends it (a host files that spec in its catalog as `listen-fire` does), and lending the component state and files as an adapter component is lent them; `loadComponentModule` and `loadComponentBytes` answer adapters only and refuse a plugin component by name.
- **Not lent yet.** `listen-fire` refuses, by name, an `lf-external.yaml` that gives a `component:` an `env:` or `auth:`. Either host refuses the calls for linked identities and plugin answers when the module makes them ("is not available to a WebAssembly module yet"). In Node, a module's `hostLimits` is passed on to the embedder, which counts them as it does for any module. A component that declares `files` is lent `call-files` over the embedder's `fileStore` (see [module-files.md](module-files.md#a-node-host)); `createEmbeddedHost` refuses one when it is given no store: `{package} declares files, and this host was given no file store (fileStore)`. A component that declares `models` is lent `host-models` over the embedder's `moduleHost.models`; the host refuses it by name when the instance is made and `moduleHost.models` is absent: `{package} declares models, and this host was given no models (moduleHost.models)`.

## Paging

`getRelated` returns everything at once. For a large collection implement
`iterateRelatedPage` and list it in `methods`:

```json
{ "position": { … }, "fieldId": "Company", "direction": "outgoing", "cursor": 2 }
```
→
```json
{ "items": [ { "position": { … } }, { "position": { … } } ], "nextCursor": 4 }
```

- The first call has no `cursor`. Return `nextCursor` while more remain and
  omit it on the last page.
- The cursor is any JSON value you like. Listen-Fire echoes it back unchanged.
- Listen-Fire stops asking for pages once a walk has the records its `limit`
  asks for. It does so only when all of these hold:
  - you serve the walk page by page;
  - the `limit` is a number, zero or more;
  - the edge declares no count (`holds`);
  - the walk has no `orderBy`, or its `orderBy` is a plain field of the
    records walked to, and the edge's declared `naturalOrder`, the same
    field and the same direction, on a field declared a `number` that every
    record has; the edge must be described and lead to one type of record.

  Where the edge declares a `naturalOrder`, your pages must come in that
  order, whether or not you were sent the `limit`. Where it declares none,
  Listen-Fire keeps the order you page in. A date is not read as an instant
  when it is sorted, so a walk with an `orderBy` on a date is always read to
  the end.
  A page Listen-Fire no longer asks for is a page that cannot fail the run.
- A module that stops at its own ceiling (the edge's `ceiling`) with records
  it did not answer says so on its last page, which carries `more: true` and
  no `nextCursor`:

  ```json
  { "items": [ { "position": { … } } ], "more": true }
  ```

  Listen-Fire fails a walk that ended on such a page (`MOVENG_WALK_CUT`),
  unless the walk's `limit` was reached and the pages came in the order the
  walk asks for: the edge's `naturalOrder`, or no `orderBy`. Only
  `iterateRelatedPage` can say `more`. A module that offers only `getRelated`
  cannot say it cut, and its walks are not checked. A host before 2.12
  ignores `more`.
- Returning the same cursor you were given fails the walk (it would never
  end), and so does a walk past 10,000 pages.
- Refuse a cursor you did not mint with `bad_request` (not retryable). On
  the TypeScript reference kit, throw `AdapterBadRequestError`; any other
  throw becomes `adapter_error`, which is marked retryable: a caller that
  honours the flag would ask again with the same cursor.

The TypeScript reference kit (`createAdapterProtocolHandler`) serves
`iterateRelatedPage` for you. If your in-process adapter only offers a stream
(`iterateRelated`), the kit drains it into one page of at most 1,000 items,
with no `nextCursor`. A stream of more than 1,000 items fails the read with
`bad_request` (not retryable), naming the adapter and method, because a stream
cannot be resumed; no setting changes the 1,000, so an adapter that holds more
offers `iterateRelatedPage`. If it offers neither, the method answers `method_not_implemented`.

## Files

File bytes never ride the JSON envelope; they move by URL. A file is what
the envelope declares one, never a shape the data carries: a field your
catalog declares `"kind": "file"` (in `describe`), or a resource's `fileRef`.
A file ref anywhere else is data to Listen-Fire, whatever keys it carries.

- **Into your system.** A write may carry a file (in a field you declare a
  file, or a resource's `fileRef`) with a `url`:

  ```json
  { "__brand": "FileRef", "name": "deck.pdf", "contentType": "application/pdf",
    "source": { "ownerAdapterType": "mailgun", "handle": "…" },
    "url": "https://listen-fire.example/api/files/blob/abc123" }
  ```

  `GET` the `url` at write time; it is short-lived. A component that declares
  `files`, called inside a run, receives a file that has a `source` as a stored file instead,
  whether or not it carries a `url`: the same value
  with no `url` and a `source` of `{ "ownerAdapterType": "document-store", "handle": "…" }`.
  A file with a `url` and no `source` arrives with its `url`.
  It reads the bytes with `ctx.files.read` (see [module files](module-files.md#a-write-and-files)).
  `__brand` is the ref's
  spelling; the field it sits in is what makes it a file. The `source` names
  the owner type and its handle only: no ref Listen-Fire sends names its
  credential or construction args. The reference kit makes the value at each
  field you declare a file a file before your code sees it.

- **Out of your system.** Return a file ref only at a field your catalog
  declares a file. Its `source` is
  `{ "ownerAdapterType": "<your adapterType>", "handle": "<your id>" }` (or a
  `url` alone), and you implement `resolveFileRef`:

  ```json
  { "ref": { "__brand": "FileRef", "name": "deck.pdf", "source": { "ownerAdapterType": "acme_crm", "handle": "f_42" } } }
  ```
  →
  ```json
  { "url": "https://crm.acme.example/files/f_42?sig=…", "contentType": "application/pdf" }
  ```

  Listen-Fire fetches the URL server-side, so it can be signed and
  short-lived. The reference kit answers `resolveFileRef` only for a ref that
  already carries a `url`; any other ref answers `method_not_implemented`.
  A component that declares `files` may answer `{ "stored": <file value> }` instead
  of a URL: it puts the bytes through its call's handle and answers the file value
  the handle returned. Listen-Fire accepts that answer only for a file the same
  call stored, compared whole; any other file value is refused with
  `"<module>" answered resolveFileRef with a file this call did not store`. A
  `stored` answer is possible only for a call made inside a run. Listen-Fire notes
  on the stored file's row which module, credential and `handle` it is a copy of,
  and reads that copy for every later need of the same file in the same run, so
  the module is asked once a run. Another run asks again. Refusals of the
  handle's `put` (a file past the size limit, the call's limits, the tenant's
  total) reach the program's author as the refusal's own text.

  A ref returned at a field you do not declare a file reaches Listen-Fire as
  data: it is never read as a file (lf-platform's conformance CLI's `files-declared`
  check names such a field).

## Watching for changes (`<slot>.watch`)

A core slot may let listen-fire hear of a change instead of asking on a timer. The movements slot is the first to ask for it ([movements.watch](movements-slot.md#methods)). The shape is the same for any slot that adopts it.

`<slot>.watch` takes `{ cursor?: string, waitMs: number }` and answers `{ cursor: string, events: [...] }` or `{ resync: true }`.

- `waitMs` is a non-negative integer. A module honours at most 30,000 ms (30 s) and may answer sooner, including at once with `events: []`. A missing or negative `waitMs`, or a cursor that is not a string, is `bad_request`.
- A request with no `cursor` answers the module's current cursor and no events.
- A `cursor` is a position in the module's own log of events, and only the module reads it. It is not one caller's: every caller that holds a cursor sees every event after it, so two listen-fire processes watching one module each get each event.
- The events after a cursor come in order. A cursor the module has answered is never answered again with fewer events.
- A cursor the module never gave, or can no longer serve (it restarted, or its log moved on), is answered `{ resync: true }`. The caller then lists what it needs once and asks for a fresh cursor.
- A module answers before the request timeout of the platform it runs behind. A platform that cuts a request off sooner than 30 s must have its module answer earlier with `events: []`; listen-fire then asks again at once, since that answer was not immediate.
- listen-fire asks for 30 s and gives up on the request after 40 s. While a watch is held, a module that listen-fire started is not stopped as idle, and the module's other methods are answered as usual.

## Limits and timeouts

- **A module's answer**: `listen-fire` refuses an answer above `maxAnswerBytes`
  (`lf.yaml`, default 16 MiB) as `ModuleAnswerTooLarge`, for the adapter and
  plugin calls of a run. A write that was sent before the answer was refused
  is reported as one that may have been applied. The answers of role modules
  and the bytes of a file are not held to it ([run limits](run-limits.md#answers-and-walks-a-module-cuts)).
- **The `wake` door**: a JSON body of at most 1 MB, carrying 1 to
  1,000 arrivals. A larger body is answered 413 before anything is
  read.
- **Host webhook door**: the raw body is read for
  `content-type: application/json` and
  `application/x-www-form-urlencoded`, up to 100 KB. A larger body is
  answered 413. A body of any other content type is not read, so its
  signature cannot verify (401). The signature is checked over the raw bytes
  either way; `preprocessInbound`'s `raw` is the parsed JSON, or for a form
  its fields as an object of text (a field sent more than once is the list
  of its values, in order). Slack posts a press on a message's control that
  way, as `payload=<json>`; the module parses the field.
- **Watch**: a `<slot>.watch` request is held up to 30 s ([Watching for changes](#watching-for-changes-slotwatch)); listen-fire gives up on it after 40 s.
- **Calls to your server**: one call, its answer read whole, may take
  `callTimeout` in `listen-fire` (`lf.yaml`, default 600 s) and
  `callDeadlineMs` on a Node product's `createRemoteAdapter` config or its
  `startInstalledNodeModule` call (default 600000 ms). Past it the call fails as a server that could not be reached
  does: `Remote adapter at <url> did not answer "<method>" within 600s`,
  followed by the setting that allows longer. A Node product sets fetch's own
  limits on headers and body aside, so the deadline is the one limit. A call
  whose fetch itself fails (nothing answered, or the connection ended before the
  answer did) fails as `Remote adapter at <url> could not be reached for
  method "<method>": <why>` in both. A call is never retried in place, and the
  `retryable` flag is not yet acted on: a failed call fails the automation
  run that made it (an install's `manifest` call fails the install). The
  hosted platform does set timeouts: it gives up on a `manifest` read after
  10 s and on a plugin call after 120 s (10 s for a filter's question).

## Errors

Inside the envelope (HTTP 200, `ok: false`):

| `code` | `retryable` | Meaning |
|---|---|---|
| `method_not_implemented` | false | Unknown method, or one you do not implement |
| `adapter_error` | true | Your code failed (the flag is not yet acted on: [Limits](#limits-and-timeouts)) |
| `write_not_applied` | false | A write the vendor refused or never received: nothing changed there, so the host may send the same write again |
| `write_may_have_applied` | false | A write that may have reached the vendor (its answer was lost, or it failed in a way that does not say): sending it again may apply it twice |
| `budget_spent` | false | A model ask the call made was refused past the run's budget ([the host's models](#kinds-settings-spend-and-the-hosts-models)). The host parks the run at its cap, as it does for a judge's refused ask. A write that sent its vendor a request before the refusal answers `write_may_have_applied` instead, whether the module is served or loaded in a Node host's own process (the kit counts the requests the call sent through its context's `fetch`, and one rule reads the count). A write refused before it sent any request keeps `budget_spent`. A call that catches the refusal and answers anyway keeps its answer: a judge's answer is replaced by the refusal, a module's is not, since a write that landed must not be lost |
| `bad_request` | false | `params` did not match the method's schema (the message is `<method>: <path>: <problem>`), or you refused the request (a cursor you never minted) |
| `protocol_version` | false | The request's `protocolVersion` is not `"2"` |

A `write_not_applied` error may also carry `refusal: { kind, fields? }`, beside `code`, when the module refuses a `createRecord` or `updateRecord` for a reason it declared in the type's `refusals` ([Describing a type](#describe)): `{ "ok": false, "error": { "code": "write_not_applied", "message": "Held for case C-7", "retryable": false, "refusal": { "kind": "LegalHold", "fields": { "caseId": "C-7" } } } }`. The `message` is the module's sentence for a person. A host copies the kind, the sentence and the fields into one shape and drops a `refusal` that is not an object with a non empty text `kind` ([host families](host-families.md#changes)); whether a program handles it is the engine's. Absent means a plain refused write, as before. It is a member a host that does not know it ignores, so the minor stays as it is.

Both write codes are about the whole call, not one request of it:

- A call that makes more than one request answers `write_not_applied` only if none of its requests changed anything at the vendor.
- Once a request of the call was applied (a create, before the call links the new record), any later failure answers `write_may_have_applied`. This holds for a refused credential too.
- The shared retry helper in `module-kit` sees one request at a time, so this duty is the module's. Wrap a failure after the first applied request in `WriteMayHaveAppliedError`, with the failure as its `cause`.
- A module may send a request the vendor refused again, inside the same call, when the vendor's answer says nothing was applied (an answer that the parent record does not exist yet, for example), waiting between tries as its own declared settings say. It never sends a request again after a server error or a lost answer: those are `write_may_have_applied`, and once any request of the call was applied, so is any later failure. The kit's retry helper does not do this for you: what a vendor's refusal means is the module's to read.

For example, a module writes a person under a company it created a moment before. The vendor answers 404 for the company, since its record is not there yet. Nothing was applied by that request, so the module waits 1 second and sends the person again. The second answer is the call's.

Outside it:

- HTTP 401 `unauthorized`: authentication failed.
- HTTP 400 `bad_request`: the body is not JSON, or not a request envelope.

Use your own `code` for anything else; set `retryable` honestly.

## Build your first adapter

The Acme CRM is a complete protocol-2 adapter in one dependency-free file:
[`examples/lf-acme/externals/acme_crm/server.mjs`](../../examples/lf-acme/externals/acme_crm/server.mjs).
It has one type, `Company`, with a comment thread. It uses both push doors
and the host door's methods, and it pages. Read it next to this walkthrough,
and drive it with `listen-fire`, the same binary a user runs your adapter under.

`listen-fire` has no adapter conformance command. These three commands make up the
check, and each runs against the example project:

- `listen-fire check` and `listen-fire catalog` start your server and read its `describe`: a
  catalog `listen-fire` cannot read fails here, and a movement written against a type
  or field you did not publish is a diagnostic.
- `listen-fire run --webhook` hands a delivery to the doors as a provider would,
  signature and all, and shows the event it became.
- `listen-fire serve` is the real host: your server pushes to its doors, and a
  parked run resumes.

The doors themselves are held to the cases every host's doors pass by
`listen-fire --contract-doors`, which is not a command to type: it serves the doors
for the contract suite over a JSON-RPC bridge on stdin and stdout. Run it as
`node --conditions=movement-engine-internals --test --require tsx/cjs src/__test__/inbound_contract.test.ts`
from `apps/cli`.

1. **Install the example and keep `listen-fire check` green as you build.** Copy
   `examples/lf-acme` to a folder of your own, give it its secrets, and check:

   ```bash
   cp -R examples/lf-acme my-adapter && cd my-adapter
   mkdir .lf && cp secrets.example.yaml .lf/secrets.yaml && chmod 600 .lf/secrets.yaml
   listen-fire check                 # 1 file(s), 0 error(s)
   listen-fire catalog               # the catalog, with acme_crm's types, fields and the listenable Comments edge
   ```

   To build your own, replace `externals/acme_crm/` with a folder of the same
   shape (`lf-external.yaml` names the command that serves it, or a `url:` already
   serving) and put your credential in `.lf/secrets.yaml`. `listen-fire` refuses a
   secrets file other users can read. `listen-fire catalog` shows what `describe`
   published: a field you meant to be writable, a file field, a missing
   `listenable` edge, are all visible there before any movement uses them.

   Then deliver a webhook. The example verifies HMAC-SHA256 of the raw body in
   `x-listen-fire-signature`, keyed by the credential's `webhook_secret`:

   ```bash
   SIG=$(openssl dgst -sha256 -hmac dev-acme-webhook-secret -hex < events/webhook_body.json | awk '{print $NF}')
   listen-fire run --webhook acme_crm --body events/webhook_body.json --install acme \
     --header "x-listen-fire-signature:$SIG"
   ```

   Without the header, or with a wrong one, it refuses
   (`signature did not verify for external "acme_crm" (401)`) and runs nothing.
   `listen-fire run --event events/company_created.json` routes one event, as your
   server's `preprocessInbound` would have shaped it, to the listens it
   matches. `listen-fire runs` and `listen-fire runs show <run-id>` show what each run saw.
   The fake CRM passes all of this. What a real host does with a push is
   step 7.

2. **Describe your data.** `listEntryPoints` publishes `Company` (writable,
   fires) and `Comment`. `describe` gives `Company` its fields and its
   `Comments` edge, declared `listenable` (with `identity: "Id"`, a field
   `Comment` declares, and `sequenced`).

3. **Implement the required methods.** `resolveEntity` always answers no
   match, so every write creates. `createRecord` stores the company and
   returns its id and fields. `getFieldValue` reads the position's `data`.

4. **Serve it.** In TypeScript, wrap your adapter with the reference kit:

   ```ts
   const handler = createAdapterProtocolHandler({
     adapter,
     authenticate: (headers) => headers['authorization'] === `Bearer ${secret}`,
   });
   http.createServer((req, res) => void handler(req, res)).listen(port);
   ```

   The kit answers `manifest`, checks the version, validates `params`, maps
   throws to `adapter_error`, and serves paging. In another language, follow
   [the envelope](#the-envelope).

5. **Make the thread awaitable.** `awaitKeys` answers `thread:<company id>`
   for each company, and `{ "gone": true }` for one the CRM deleted. Its
   `getRelated` lists a company's comments oldest first, so a plain `await`
   takes one already there.

6. **Push.** When somebody comments, the CRM `POST`s the comment as an arrival,
   `{ "arrivals": [{ "edge": "Comments", "key": "thread:<company id>", "identity": "<comment id>", "landing": … }] }`,
   to `/wake`.
   When somebody creates a company, it `POST`s the company as an arrival on
   `Company` to `/wake` too. Both send `Authorization: Bearer <secret>`.

7. **Try it under `listen-fire serve`.** Start clean (`rm -rf .lf/state.db .lf/externals`,
   so the ids below are the CRM's first) and replace the example's
   `movements/companies.mvt` with `movements/discuss.mvt`:

   ```
   crm = connect #acme_crm using acme

   function discuss(company: <crm-[:Company]->>) {
     thread = write crm-[:Company]-> { Name: "Discuss ${company.Name}" }
     c = await thread-[:Comments]->
     write crm-[:Company]-> { Name: "Answered ${c.Text}" }
   }

   listen to crm-[:Company]-> fire discuss
   ```

   Serve the project and read the port `listen-fire` started the CRM on; the example
   keeps its companies in `.lf/externals/acme_crm/state.json`, and the CRM
   pushes to the host's doors with the credential `listen-fire` hands it:

   ```bash
   listen-fire serve --port 5871 &      # wait for its address line, and for .lf/externals/acme_crm/port to appear
   CRM=http://127.0.0.1:$(cat .lf/externals/acme_crm/port)
   curl -s -XPOST $CRM/dev/companies -d '{"Name":"Larch Bio"}'
   # the CRM pushes the company's arrival to wake: {"id":"company-1","arrived":{…}}
   # listen-fire serve prints: run … discuss:discuss parked   (it wrote "Discuss Larch Bio", then awaits its first comment)
   curl -s -XPOST $CRM/dev/comments -d '{"company":"company-2","text":"approved"}'
   # the CRM pushes the comment's arrival to wake; listen-fire serve prints: resumed … discuss:discuss completed
   curl -s $CRM/dev/state      # every company the CRM holds, ending in "Answered approved"
   ```

   The doors refuse what they should. A wake presenting a credential no install
   holds answers `401`, and one naming keys rather than arrivals answers `400`:

   ```bash
   curl -s -o /dev/null -w "%{http_code}\n" -XPOST -H 'authorization: Bearer nope' \
     -H 'content-type: application/json' -d '{"keys":["thread:company-1"]}' \
     http://127.0.0.1:5871/api/public/adapter/acme_crm/wake       # 401
   ```

   Stop `listen-fire serve` when done. `listen-fire runs show <run-id>` shows the park and the
   wake that ended it.

## Testing a module: `listen-fire modules test`

`listen-fire modules test <module folder>` is the module test kit, called the kit below. It checks a module against its fake without a real account. [Writing a module](../writing-a-module.md) runs it on a small module from start to finish.

```
listen-fire modules test ./weather
```

It starts your module's fake, the small server that stands in for the vendor. It runs the module against the fake through a proxy that records every message. Then it checks three things. Passing them does not prove the module right: [what the kit cannot see](#what-the-kit-cannot-see) lists the gaps.

- Every message the module sends, and every answer the fake gives, matches the vendor's description of its API.
- The run reads every collection, follows every link and makes every kind of record the module can make.
- The module behaves when the vendor's answers go wrong. The kit breaks the answers one way at a time, and judges the module by what reaches the vendor.

It prints a short report, and writes the same report as `kit-report.json` in the module's folder ([the format](../lf-json.md#listen-fire-modules-test-module-folder---json)). It exits with one of three codes:

- 0: nothing failed.
- 1: the module, its fake or its facts failed. This covers a failure in the report, and a stop before any report: the fake does not start, a write program does not check, `lf.kit` is not valid, or the module cannot sign in on its fake.
- 2: the kit's own trouble, or a wrong use of it, such as `--connect-with` without `--live`, or a folder whose `package.json` or module file `modules publish` would refuse. Stopping the kit, with Ctrl-C or SIGTERM, exits 2 as well. The error starts `the kit's own error, not a verdict on the module`.

The command needs the full `listen-fire`: the light build refuses it by name.

The report and the kit's output are the text a module's author pastes into a public pull request, so read them before you paste. In a run of a module that fills a role, the kit replaces with `<hidden>` the value of every setting the module's manifest marks `secret`, and the password of an address setting, whether the address holds it in its user part (`postgres://user:password@host/db`) or as a `password` query parameter (`?password=…`). It does so in everything it prints and writes, `kit-report.json` and the `--json` output included. Before the manifest is read, it hides every setting value it was given. It does not recognise a value the module changed, such as one percent encoded twice, in base64 or in another letter case, and it does not recognise one cut short by a length limit.

The folder may be anywhere, and its name does not matter. The kit reads the folder's `package.json` and the file `lf.component` names with the code `modules publish` reads them with, and refuses what that code refuses, in the same words: for example, no `lf.name`, or a module file that is not built. The kit does not check the version or `repository`, which publish also checks. The module is the one `lf.name` names, and programs connect it by that name, your write programs too. When the package names a WebAssembly file in `lf.component`, the kit runs that file, which must be built. Otherwise it runs the module's source. The modules that come with `listen-fire` are also tested by name, such as `listen-fire modules test @lf/airtable`: an argument that starts with `@` is a name. The kit tells the commands it runs where the folder is through the variables `LF_KIT_MODULE` and `LF_KIT_PROJECT`, and only a command in the project the kit made for that run honours them. `listen-fire modules show <module folder>` reads a folder by the same rules, and needs no project. It asks a built WebAssembly file what it states as `modules publish` does, with no network. It reads a module that runs from its source through a project of the kit's, told of the folder in the same way.

`listen-fire modules publish` starts a built module once and reads the `protocolMinor` its `manifest` answer states. It writes that minor into the registry entry, so the minor a module states is the minor `add` checks against.

The kit runs the module's fake and its programs as they are: it does not sandbox them. Run it on a module you trust, or in a CI job, which is then the sandbox. The proxy refuses a request or an answer longer than 64 MiB, and gives up on a vendor that has not answered within 120 seconds.

### What you declare: `lf.kit`

The kit needs a few facts from you. Put them in your module's `package.json`, under `lf.kit`, beside `lf.reaches`. This is the whole of the kit's own test module:

```json
"lf": {
  "reaches": ["api.kit-fixture.invalid"],
  "kit": {
    "fake": ["node", "--require", "tsx/cjs", "fake.ts"],
    "credential": { "answers": ["kit-fixture-token"] },
    "writes": "kit-writes",
    "description": {
      "url": "https://kit-fixture.invalid/openapi.yaml",
      "sha256": "6150b9751ebd3c4eb49cb9b416673edcac01bfa66f53afdeaf1e844831b72d2f"
    }
  }
}
```

The kit refuses a key it does not know, and says which.

- `fake` (required): the command line that starts your fake, run in the module's folder. The fake prints one line, `listening <address>` (the address includes any path prefix the vendor's API has), and keeps running. The address must be on this machine: 127.0.0.1 (or another 127 address), `localhost` or `[::1]`. The kit refuses any other. The kit starts a new fake for each run.
  - The kit starts the fake as the leader of its own process group. It stops the fake by killing that whole group, so a helper process the fake starts stops with it. The kit stops the fake, with its helper processes, when the kit ends, when you interrupt it with Ctrl-C, and when it is sent SIGTERM (as a CI job's timeout does). A kit killed outright (SIGKILL) leaves the fake running, and in live mode its temporary project too.
  - The kit keeps what the fake prints to itself. It shows it only when the fake fails to start, or exits before the kit is done with it.
- `credential` (required): `answers` lists what the kit types when `listen-fire connect` asks for the credential. `declared` names the credential's kind when the module has more than one.
  - An answer may begin with `{baseUrl}`, optionally followed by a path. The kit types its own proxy's address there, with the fake's path: the address the module is told its vendor is at. It is for a module whose address comes from its credential (`lf.addressField`), such as one that holds a whole endpoint. The text report says so in a line of its own, for example `credential at the fake      answers[0] is {baseUrl}/mcp, typed as http://127.0.0.1:52144/mcp: the kit's proxy in front of the fake`.
  - `{baseUrl}` only begins an answer, and only a path that starts with `/` may follow it. A module that declares no `fake` has no address for it. The kit refuses both by name, before it starts anything.

  ```json
  "credential": { "answers": ["{baseUrl}", "kit-rpc-token"] }
  ```
- `oauth`: for a module that signs in with OAuth. It gives `authorizePath`, `tokenPath`, `clientId` and `clientSecret`. Your fake serves the token address too. The kit leaves these two paths out of the message checks. When the vendor refuses the module's sign in, the module must refresh it exactly once, and then give the clean result ([not signed in](#the-passes)). A fresh fake knows none of the tokens an earlier fake gave, so the kit signs in again on each fresh fake, before the run. Your fake may refuse a refresh token it did not give.
- `writes`: the folder of write programs, relative to the module. The default is `kit-writes`. It must be inside the module's folder: the kit refuses an absolute path and one with `..`.
- `description`: where the vendor's own description of its API is (`url`) and its checksum (`sha256`, 64 hex characters). It must be an OpenAPI 3 file, in YAML or JSON. Without it, the kit cannot check your messages, and the report says the fake rests on documentation only.
- `repeatHeader`: the header the vendor uses to apply the same write once when it is sent twice, such as `Idempotency-Key`. Declare it when the vendor has one. It changes what the kit expects (below).
- `onlyReads`: requests that look like writes but only read, such as a search sent as POST. Each is `{ "method": "POST", "path": "/v2/objects/{object}/records/query" }`. `{name}` stands for any one path segment, and the path may be the end of the whole path. The path must name at least one fixed word: one with none would match every request of its method, and the kit refuses it.
- `kindByBody`: for a vendor whose every request is one POST to one path, such as an MCP server's JSON-RPC calls, how the kit tells a write from a read by what the request's JSON body says. Each entry is `{ "match": { "<member>": <value> }, "kind": "write" | "read" | "neither" }`.
  - A member is named by its path in the body, members joined by `.`, such as `params.name`. Its value is text, a number, `true`, `false` or `null`, and must equal the body's exactly. An entry takes a request when every member it names matches.
  - The first entry that takes a request says what it is. A request no entry takes, and one whose body is not JSON, is told by its method and path as before: GET and HEAD read, `onlyReads` reads, anything else writes. A body that is not JSON never fails the run by itself.
  - `neither` is for a request the run should judge as neither a read nor a write, such as a handshake (`initialize`) or the listing of a server's tools. The kit troubles it in no pass, as it troubles no sign in, and never counts it as a write.
  - A request an entry tells is a read pages by its body, as one `onlyReads` matches does. The body's top level `id` is left out of that comparison: JSON-RPC numbers every request, so the same read sent twice carries two numbers and is still not a further page. Everything else in the body, `params` whole, is compared. A request an entry tells is a write or neither is no page of a list, and is left out of the comparison.
  - The text report says how the clean run's requests were told, in a line of its own, for example `requests told by body       9 of the clean run's 9 requests told by their JSON body: 1 write, 4 read, 4 neither; the request number (the body's top level id) is left out when two reads are compared for a second page`.
  - An entry that is not an object, a `match` that names no member, a value that is an object or a list, and a `kind` the kit does not know are refused by name, before the kit starts anything.

  ```json
  "kindByBody": [
    { "match": { "method": "initialize" }, "kind": "neither" },
    { "match": { "method": "tools/list" }, "kind": "neither" },
    { "match": { "method": "tools/call", "params.name": "create_issue" }, "kind": "write" },
    { "match": { "method": "tools/call" }, "kind": "read" }
  ]
  ```
- `slowDown`: the vendor's own "slow down" answer, when it is not the plain 429 with a `Retry-After` header. Give its `status`, any `headers` (write `{seconds}` where the wait goes, in a header or in the body), its `body`, and `waitSeconds` when the vendor names a wait. Airtable's answer names no wait, but its documentation says to wait 30 seconds, so its module declares `waitSeconds: 30`. The `status` is 400 to 599, and `waitSeconds` is from 0 to 300.
  - With `{seconds}` in the answer, or with the plain 429, the kit slows the first read and the first write of each program, and asks for 1 second each time. It slows nothing else.
  - A `waitSeconds` with no `{seconds}` anywhere slows one request of each program: the first read of the kit's read program, and the first write of each of your write programs.
- `connectWith`: text written after `using kit_test` in the programs the kit writes, for a module that needs more at connect time, such as `{ base: "Pipeline Tracker" }`.
- `settings`: setting values the kit gives `listen-fire connect`. A `--setting name=value` on the command line adds to these.
- `deliveries`: the write programs a delivery starts, for a module whose writes answer a record only the vendor delivers, and the deliveries the module must refuse ([A program a delivery starts](#a-program-a-delivery-starts)).
- `stateWrites`: the write programs whose write lands in the module's state, not at the vendor ([A write that lands in the module's state](#a-write-that-lands-in-the-modules-state)).
- `where`: the record types the kit's read programs read only with a filter, for a read that answers only what its `WHERE` names ([A read that needs a filter](#a-read-that-needs-a-filter)).
- `neverPages`: the record types of collections whose list the vendor never pages, which the kit does not judge for a second page ([A list that never pages](#a-list-that-never-pages)).

### Write programs

The kit cannot invent a believable person or deal. For each kind of record the module can make, you write one small program in the `writes` folder. Each file holds one function, named as the file, and connects with the name `kit_test`. This is `kit-writes/create_thing.mvt`:

```
fx = connect `@lf/kit-fixture` using kit_test

function create_thing(run: <manual-[:Invocations]->>) {
  write fx-[:Things]-> { Name: "Made by the kit", Size: 3 }
}

listen to manual-[:Invocations]-> fire create_thing
```

The program must pass `listen-fire check`. Do not name a program `kit_reads` or `kit_reads_nested`: the kit uses those names for the programs it writes itself, and refuses yours. The kit writes them from the module's own description (`listen-fire modules show`).

- It reads every collection whole, every page of it, and counts the records.
- It reads the fields, and follows the links, of only the first three records of each list, in the order the module gave them. Reading every field and link of every record could pass the engine's limit on module calls in a run.
- A link counts as followed when one of the first three records of a list carries it.
- A link none of them carries is read once more, by a second small program, `kit_reads_nested`. It reads only that link, on the records one level down, those reached through another link. The link counts if one of those records carries it. Only then is it reported as "landed nothing".
  - Dropbox's file has a link to its parent folder. A file at the root has no parent folder, so the first three files of the root list may not carry it. A file inside a folder has one, and the second read reaches such a file through the link from a folder.
  - The second read runs once, in the clean run, after the write programs. It is not repeated under the trouble passes (slow down, server error, and the rest), so those passes judge no link that only it reads.
  - When the second read itself fails, the kit says so, with its error, and counts none of the links it would have read: `the second read program failed, so the links it would have read are not counted: <error>`. That is a failure, and the command fails.
- It returns the count and those first three records, never every record. A trouble pass compares that with the clean run.
- A file a program made from text it wrote inline is stored under a new key on each run. A pass compares two such files by name, content type and size. A pass that wrote different text of the same length under the same name is not noticed. Every other file value is compared exactly.

The kit fails by name when a collection read nothing, a link landed nothing, a link is more than three steps from every collection (so no program follows it), no program created a kind of record the module can make, or no list was long enough to need a second page. A module with no collection a program can read has no list to page, so the kit skips that last check for it, and the report says so in a line of its own: `second page  not applicable: the module has no collection a program can read, so it has no list to page`. Seed your fake so it does. A fake need not hold hundreds of records for this. It can answer fewer records than the module asked for, with the vendor's mark for the next page, as a vendor with a page limit of its own does. A second page is a second request to the same path with a different query. For a request an `onlyReads` pattern matches, such as a search sent as POST, or one a `kindByBody` entry tells is a read, a different body counts too (with `kindByBody` declared, a different body apart from its top level `id`). When the read program itself fails, the kit says so, with its error, and counts none of what it would have read (`the read program failed, so nothing it would have read is counted: <error>`).

A record type that only a listen reaches is left out of the links. Examples are a change a webhook delivers, such as Airtable's `Change`. The module's description marks what leads to it as a collection or a link a program can listen to but cannot read. The kit does not read such a record. A write program can still answer one, when a delivery starts it.

### A list that never pages

Some vendors answer a list whole, in one answer, with no next page to ask for. An MCP server's read only tool is one: it answers one result, and nothing in the protocol asks it for more. No seeding makes such a list page, so the kit's check that some list needed a second page can only fail.

`neverPages` names the record types of such lists. Each must be the record type of a collection the kit's read program reads whole. A type no collection lists, and anything but a list of record types, is refused by name before the kit runs a program.

```json
"neverPages": ["list_issues"]
```

When every list the kit reads is of a declared type, the kit does not judge a second page, and the report says so in one line, for example `never pages                 list_issues: declared never to page, and that is every list the kit reads, so no second page is judged`. When only some are, the line says the kit's other lists are still judged, and some list must still need a second page.

### A read that needs a filter

Some reads answer only what the hop's `WHERE` names. Google Sheets' `Cells` of a spreadsheet is one: a grid has no list of its cells, so the module reads the cells whose addresses the `WHERE` gives (`-[c:Cells WHERE c.Cell == "A1"]->`), and none without one. The kit's read programs read every link with no `WHERE`, so such a link lands nothing, and no seeding can change that.

`where` names, for a record type, the fields and values the kit narrows every walk onto that type by. It is keyed by the type the walk lands on, not by the link: every link to that type, in the read program and in the second read, is narrowed the same way. Each value is text, a number, `true` or `false`, and the record's field must equal it. With several fields, all must hold.

```json
"where": { "Cell": { "Cell": "A1" } }
```

The kit writes the `WHERE` through the hop's own name for the record (`-[r23:Cells WHERE r23.Cell == "A1"]->`), so the module receives each field as a field of the hop (`edge_property`), as from any program. A read with a filter is judged as any other read. A type without one is read as before. The text report says so in a line of its own for each type, for example `read with a filter          every walk onto Cell reads WHERE Cell == "A1"`.

The kit refuses by name, before it runs any program, a type that no walk of its read program lands on, and a value that is an object, a list or `null`. A module the kit tests by its functions has no read program, so `where` is refused for it too.

### A program a delivery starts

Some writes hang off a record only the vendor delivers. A WhatsApp reply is written along a received message's `Replies` edge, and nothing can list messages. No program run by hand can make such a write. So a write program may be started by a delivery instead: the request the vendor would send, which you write down once. This is `kit-writes/reply.mvt` of the kit's inbox test module:

```
inbox = connect `@lf/kit-inbox` using kit_test

function reply(n: <inbox-[:Notes]->>) {
  write n-[:Replies]-> { Text: "Made by the kit" }
}

listen to inbox-[n:Notes WHERE n.Text == "reply to me"]-> fire reply
```

Declare its delivery under `lf.kit.deliveries`:

```json
"deliveries": {
  "webhookSecret": "kit-inbox-secret",
  "programs": {
    "reply": {
      "body": "kit-deliveries/reply.json",
      "headers": {
        "content-type": "application/json",
        "x-kit-signature": "sha256=6c4b20f067e362dda28b559f06acd2dc69694302c945d60d6896663b2aef3d4f"
      }
    }
  }
}
```

- `programs` names each program a delivery starts, by its file name in the `writes` folder.
- `body` is a file in the module's folder. The kit sends its bytes as they are.
- `headers` are sent with it. Each value is text.
- `webhookSecret` is the secret the kit's project connects the module with (`listen-fire connect --webhook-secret`). Compute the signature header over the body with it, and commit the header beside the body. The kit does not sign.

The kit sends the delivery as `listen-fire run --webhook <connection> --body <file> --header <name>:<value>` does, through the door the vendor's webhook reaches. The module's own check of the delivery runs, and so does its turning of the body into records. A delivery the module refuses fails its program, with what the host said: `the delivery for 'reply' was not taken: signature did not verify for external "kit_inbox" (401)`.

#### A delivery the fake makes

A committed delivery cannot carry what is known only when it is sent. Resend's door refuses a signature made more than five minutes ago. A Mailgun attachment is a link the module fetches only from the address it is lent, and under the kit that address is the kit's own, on a port chosen at run time. For such a delivery, name it with `fakeMakes`, in place of `body` and `headers`:

```json
"programs": {
  "read_attachment": { "fakeMakes": "signed_with_attachment" }
}
```

When it is time to send it, the kit asks the fake that is running for it by that name. The kit knows no vendor's way of signing: the fake does the signing, as the vendor would.

- The kit sends `POST <the fake's origin>/lf-kit/deliveries/<name>`, straight to the fake. It is not one of the module's requests, so no pass judges or troubles it.
- Its body is JSON: `{ "baseUrl": "<address>", "webhookSecret": "<secret>" }`. `baseUrl` is the address the module is connected with: the kit's own, with the fake's path. A link in the delivery that the module is to follow goes on its origin. `webhookSecret` is `lf.kit.deliveries.webhookSecret`, the kit's own test value.
- The fake answers 200 with JSON: `{ "headers": { "<name>": "<value>" }, "body": "<text>" }`, made at that moment: signed with the current time, its links on the origin of `baseUrl`. Each header value is text, and the body is sent as the text's UTF-8 bytes. `headers` may be left out, and the body may not be empty: `the fake made an empty delivery "signed": its "body" is empty text, and a delivery the vendor sends has one`.
- A fake that does not make that name answers 404. The program then fails: `the fake does not make the delivery "signed" (POST <address> answered 404): make it there, or name a delivery it makes in lf.kit.deliveries`.
- The fake answers within 10 seconds, at most 1 MiB; a longer answer fails the program as `the fake's delivery "signed" is longer than 1 MiB`. Any other status, an answer that is not that JSON, or a header that is not valid HTTP fails the program, and the message names which.

The kit then sends exactly those headers and that body, through the same door as a committed delivery. A fresh fake makes the delivery again for each pass.

#### A delivery the module must refuse

A module's door refuses a bad signature, or a link it must not fetch. Declare such a delivery under `refused`, by a name of its own, with a committed `body` and `headers` or with `fakeMakes`:

```json
"refused": {
  "bad_signature": { "fakeMakes": "bad_signature" }
}
```

The kit sends it once, after the passes, on a fresh fake, with nothing troubled.

- It passes when the module's door refuses it with a 4xx answer and the code `signature_invalid`, and no request reached the fake. A door answers 4xx for other reasons too (`payload_mismatch`, `subscription_not_found`, `method_not_allowed`), and those do not show the signature is checked. A refusal with another code fails: `the door refused the delivery with the code payload_mismatch (400), and the declaration expects signature_invalid: ...`. A delivery that is to be refused for another reason names the code in `expect`: `{ "fakeMakes": "stale", "expect": "stale_delivery" }`.
- It fails when the module takes it: `the module took the delivery, which it is expected to refuse, and it started 'read_attachment': make the module's door refuse it, or declare it in lf.kit.deliveries.programs if it is to be taken`.
- It fails when the door answers a server error, since a door that failed did not refuse.
- It fails for each request that reached the fake. A door that must read the vendor before it can refuse lists what it may send in `mayReach`, as `onlyReads` does: `"mayReach": [{ "method": "GET", "path": "/emails/{id}" }]`.

A module the kit tests by its functions (a plugin module) takes no delivery, so a `refused` declaration there stops the kit: `lf.kit.deliveries.refused names bad_signature, and the kit tests this module by its functions, which take no delivery: take the declaration out, or declare it on a module that receives deliveries`.

The report counts them in a line of their own, `refused deliveries  2 of 2 refused as expected`, and names each that failed. In `kit-report.json`, `refusedDeliveries` lists each, with `name`, `ok`, `failures` and `note` (the status and the code it was refused with: `refused (401 signature_invalid)`). The member is there only when the module declares a refused delivery.

To tell a refusal from a door that failed, `listen-fire run --webhook --json` prints the door's status and its refusal code beside the error when a door answered: `{ "code": "signature_invalid", "error": "signature did not verify for external \"kit_inbox\" (401)", "status": 401 }`.

#### How a delivery's run is judged

A program a delivery starts may only read: a module that only receives, such as an email module, has nothing to write. Such a program checks what it read itself, and fails when it is wrong. It is judged as any program is.

A module's door may read the vendor before it takes a delivery: Resend's notification carries only an id, and the door fetches the email. When that read fails, the door answers a server error, so the vendor sends the delivery again later, and no run starts. A module says so with `"doorReads": true` in the delivery's declaration:

```json
"read_attachment": { "fakeMakes": "signed_with_attachment", "doorReads": true }
```

For such a delivery the kit judges a door that answers a server error as a run that stopped before it started, with the error the host gave: in a pass that expects a failure (fails every time, not signed in) by that pass's rules on tries, and in not signed in the error must name the credential the vendor refused (`kit_test`), since a crash in the module's own code names only the module. In any other pass it is the program's failure. A module that does not declare `doorReads` has no read to fail, so a server error from its door is a crash and fails the program in every pass, as any delivery the host did not take does.

The run the delivery starts is judged as a program run by hand is, in the clean run and in every pass. The report names the programs a delivery started: `started by a delivery  reply`. In `kit-report.json`, each program says `"startedBy": "delivery"` or `"startedBy": "hand"`.

A delivery runs every listen on its edge, and the kit's project holds all of the module's write programs. So a declared delivery must start exactly the one program it is declared for. When it starts none, or another one too, that program fails by name: `the delivery for 'reply' also started 'shout': make each program's listen match only its own delivery`. Narrow each listen with a `WHERE`, as `reply` does above.

A host keeps each delivery it took, and takes a second copy as a duplicate that runs nothing. Each pass sends the same delivery again. So each delivery run gets a copy of the project's run store as it was just before that run, and the copy is removed after it. Programs started by hand share one store, which holds what the earlier programs wrote. A program started by a delivery runs on a copy of that store as the earlier programs left it, and the copy is thrown away. Every run starts on a fresh fake.

### A write that lands in the module's state

Some writes reach no vendor. Google Drive's `grant` records that an item may be used: its whole effect is in the state the host keeps for the module, and it sends the vendor at most a read. List such a program in `stateWrites`:

```json
"stateWrites": ["grant"]
```

In the clean run and in every pass, the kit judges it by what it can see, in place of what reached the vendor:

- The module's state changed when the run says it wrote. If not: `the run says it wrote, but the module's state did not change`.
- No write reached the vendor, whatever it answered. If one did: `it is declared to write only the module's state (lf.kit.stateWrites), but it sent the vendor the write POST /files: take it out of lf.kit.stateWrites, or keep its write to the module's state`.
- A run that completed and names no write did not change the state: `the module's state changed, but the run names no write`.

The state compared is the one the host keeps for the kit's credential, before and after the run.

### A module that fills a role

A module whose `lf.role` is `models`, `ocr`, `files`, `judge` or `limiter` is tested by its folder. No program runs it: the kit calls its role's methods one at a time.

- The kit makes its project, names the module under `core:` in `lf.yaml`, and runs `connect <role>=<name> --yes` with each of `lf.kit.settings`. For models, ocr and files it also starts the fake and gives the module `base_url_override`: the kit's proxy, with the fake's path.
- The kit's project finds the module in its folder, as it finds an adapter's. The folder is read as `modules publish` reads it, so it needs a version and a built file. Only the kit's project finds it there. The kit marks its project with a value only that run knows (`.lf/kit-run`, and `LF_KIT_RUN` on each command it starts); `LF_KIT_MODULE` and `LF_KIT_PROJECT` set by hand to any other project do nothing there, and the host says so once on the error stream.
- It starts the tool's own bridge for the role (`listen-fire --contract-<role>-slot`), which reaches the module as a run reaches it. The bridge answers `manifest` and a request of another protocol itself, and for some roles a method the module does not have and a bad request too, so the kit asks the module's own `handle` for the four judgments below: the folder's file, loaded for its role's contract as `modules publish` loads it, lent only the kit's proxy, under the kit's settings. This is a second copy of the module, not the one the role's own cases reach: it is lent no state, no files, no models role and no connection, which none of these four needs. A judgment is made only of what the module answered:
  - `manifest`: it names the role and lists each of the role's methods; the line shows the methods the module lists.
  - `a method it does not have`: `<role>.noSuchMethod` is refused as `method_not_implemented`.
  - `an older protocol`: a `manifest` sent as protocol `1` is refused as `protocol_version`.
  - `a bad request`: a request the role's contract calls bad is refused as `bad_request` (models: no system prompt; ocr and files: no bytes; judge: candidates that are not a list). The limiter is not judged on it: its bad requests are a required case of its own, and the line `not applicable` says so.
- Each of these four is a required case of the role, as its own cases are: a role run that did not make one is not a pass.
- In the kit's project, the host lends the module only the origin of `base_url_override`; the hosts in `lf.reaches`, and any host under `lf.reachesAnyHost`, are withheld. A request of the module to any other address is refused before it is sent; the module's fake is the author's own process, which the kit starts and does not hold to any address. The host writes each refused request as one line of JSON to `.lf/kit-withheld.jsonl` in the kit's project: its address without the query, its method, and whether the module declares the host. The kit reads that file after every call, and each line fails the call, even when the module caught the refusal and answered:
  - a host it declares: `models=@lf/anthropic asked for https://api.anthropic.com/v1/messages instead of the address it was given in base_url_override: send every request to base_url_override when it is set`;
  - a host it does not declare: `… asked for https://telemetry.example.com/, a host it does not declare in lf.reaches`.
  The fake runs as a process of its own, which the host does not narrow: a request the module sends to the proxy may be relayed by the fake anywhere.
  The line `hosts lent` says what was lent, for example `only the kit's proxy (api.anthropic.com withheld)`. Outside the kit's project, and for an adapter, the host lends what it always has.
- A connection through `lf:module/net` is lent there only to the host and port of `base_url_override`. Any other is refused, written to the same file (its host and port, `"method":"CONNECT"`) and fails the call as a request does, for example `limiter=@acme/limiter asked for a connection to db.example:5432: in its own project the kit lends a module that fills the limiter role no connection`. A limiter given a database is lent one connection, to the kit's relay (below); every other connection it asks for is refused as that example says.
- The kit makes that file empty before `connect`. A file that is gone, shorter than what the kit read before, or ending in a line not ended fails the call by name. A line the host cannot write fails the module's call with the host's error, which says how many requests were not written.
- The line `not judged` names each case the role requires that the run did not judge. A role run passes only when every case its role requires was judged and passed. This listen-fire judges the own cases of models, ocr, files, the judge and the limiter (below). A role run that left a required case not judged ends with exit 2 and `ok: false` in `kit-report.json`; a failure ends the run with exit 1.
- The role's own cases for models and ocr are calls through the bridge, the way a run reaches the module. A failure quotes the host's text when the host could not read the answer.
  - models: `one call, one answer` (text, cost lines of a label and whole microdollars of 0 or more, `usage.inputTokens` and `usage.outputTokens` above 0); `a call that spent tokens costs something` (unless `models.prices` prices `sonnet` free); `the output ceiling` (`maxTokens: 16`, at most 16 output tokens); `blocks and a continuation ceiling` (text, not `truncated`); `no continuations when none are allowed` (`continuations` 0 or absent); `a schema asks for data` (`data` present). `models.prices` is judged only when the manifest lists it (it prices `sonnet`); otherwise its line says `not judged: the manifest does not list it`.
  - ocr: `a scanned PDF is read` (text, 2 pages); `an image is read as one page`; `a read that read pages costs something` (unless `ocr.prices` says a page is free); `bytes of a type the module does not read` (`application/zip`, refused as `unsupported_type`); `a file of exactly the host's file cap` (16 MiB, or `LF_ROLE_FILE_MAX_BYTES`: read, or refused by the module with a code; the host's own refusal fails it). The two scans are built into the tool. `ocr.prices` as models' prices.
- Then the trouble passes, each on a fresh fake, each one call (models: the first case's; ocr: the image): `slow down` (answered as the clean call was, sent again no sooner than asked), `server error on reads` and `lost answer on reads` (answered as the clean call was), `fails every time on reads` (refused with a text, within 10 tries and 60 seconds; any answer fails), `not signed in` (refused, naming a setting the module's manifest marks `secret`, and never quoting its value). The vendor's calls only read, so declare each `POST` in `onlyReads`; a pass that troubled no request fails, saying so.
- What the fake must do: answer every request; for models, keep `max_tokens` as the output ceiling, answer a request that names a tool with that tool's input, and report tokens above 0; print the same path each time it starts.
- files: the cases are calls through `--contract-files-slot`, the host's file store with the module behind it. The store builds each file's key and checks the tenant before the module is asked; the module stores, owns, opens and deletes under that key.
  - `a round trip of bytes`: a put of a short UTF-8 text answers a file of its name and size; `files.owns` is true for its tenant and false for another (the store answers that one without asking the module); the open gives back the same bytes.
  - `a round trip at the cap`: the same with a file of exactly the host's file cap (16 MiB, or `LF_ROLE_FILE_MAX_BYTES`), each byte unlike the one before it, so a byte lost or moved fails it.
  - `a file never stored`: a key of the store's shape that was never put is owned by no one, and its open is refused as `not_found`; an open answered with empty bytes fails.
  - `two files of one name`: two addresses, each opening with its own bytes.
  - `a delete`: a stored file deleted, then its open refused as `not_found`.
- Then the files passes, each a round trip (a put, then an open of what it stored) on a fresh fake. A put and a delete are writes, an open a read, so no `onlyReads` is needed: `slow down` (answered as clean, each slowed request sent again no sooner than asked); `server error on reads or writes`, run once breaking the open and once the put (answered as clean); `lost answer on writes` (the put's answer lost after the fake stored it: a stored file that opens with the bytes sent, or the module's own refusal as `may_have_stored`, within 60 seconds; a refusal of any other code, an answer for another key, an answer that is not `{ key }`, and no answer before the host stops waiting each fail by name); `a put that never reaches the store` (the kit closes every try of the put before it reaches the fake: the module must not answer it stored; it refuses, as `may_have_stored` or by name, and then `files.owns` of the put's key answers false and `files.open` of it is refused as `not_found`); `fails every time on reads or writes`, run twice the same way (the broken call refused with a text, within 10 tries and 60 seconds); `not signed in` (the put refused, naming a setting the module's manifest marks `secret`, never quoting its value).
- The store tells its caller only that it failed when a files module refused (`the file store failed while storing a file; the operator's log has the detail`) and writes the module's own text to the operator's log, as a run does. The bridge's log is that log: `not signed in` reads the lines the host wrote there during the call. For each put the bridge also writes what the module itself answered (its own refusal code, `{ key }` for the key asked or another, an answer that is not `{ key }`, or none), which a run never writes: `lost answer on writes` and `a put that never reaches the store` judge that answer and the key it names.
- What a files fake must do: keep each object it is sent under its path, give it back on a read, answer a read of an object it does not hold as the vendor answers one (for example 404), and print the same path each time it starts.
- judge: a judge reaches no vendor and has no fake. It asks the host's models role, which in the kit's project is the kit's stand-in: this tool in a hidden mode, named under `core.models` as a module of the project. The stand-in answers each `models.call` with the next answer of `lf.kit.models`, then the last again, each with 1000 input and 500 output tokens and a cost of 7,000 microdollars, and the kit counts each call it was sent. The line `models role` says what it answers, for example `the kit's stand-in, 1 answer declared`. Each case is one question through `--contract-judge-slot` (an asserted `Acme`, two candidate companies):
  - `a question is answered`: under the declared answers, `index` is null or a candidate's place from 0, and null when the judge says `judgeUnavailable`. An index past the candidates, negative, fractional or not a number fails.
  - `it asks through the host`: the stand-in was sent at least one call during that question, and the answer's `cost` charges each call once (the host adds the asked calls' cost lines before the judge's own). A judge that picks without asking fails: `the judge answered without asking the models role: …`.
  - `the models role fails every time`: the stand-in refuses every call. The judge picks no candidate: index null (with `judgeUnavailable`), or a refusal. Picking one fails: `the judge picked candidate 1 while every model call failed: a failure of the models role is reported, never taken as a verdict`.
  - `the models role answers text the judge did not ask for`: the stand-in answers `not an answer`. The judge picks no candidate: index null, or a refusal.
  The kit judges the answer's shape and what the judge does when the models role fails. It never judges whether a verdict picks the right record: the stand-in answers whatever the block declares. Without an answer in `lf.kit.models`, the first two cases are not judged, and the run ends with exit 2. A judge declares the capability `models` (`lf.capabilities`) to ask the host's models role.
- limiter: a limiter keeps its count in a database, and the kit never chooses one. A limiter has no vendor and no fake; its cases are calls through `--contract-limiter-slot`, one at a time. The person who runs the kit gives the database with `--setting <the setting the manifest marks address>=postgres://user:password@host:port/database?sslmode=disable`. The kit is refused, by name and before anything starts, when the manifest marks two address settings, when `lf.kit.settings` gives the address, when the address asks for TLS (no `sslmode`, or any `sslmode` but `disable`: the kit connects the module to its own relay, so the database's certificate would not match), and when the value is not a URL; the address is never printed. The module is connected to a relay the kit runs on loopback, which passes bytes both ways and can be cut or made silent; the line `database` shows the address without its password and says `through the kit's relay`. Every limit key the kit sends is new to the run, so rows an earlier run left count for nothing, and the kit drops nothing from the database.
  - without a database, only the three judgments above that ask the module alone (`manifest`, `a method it does not have`, `an older protocol`) run, and the line `not judged` names the other 22 (`no database (give one with --setting url=postgres://…?sslmode=disable)`). The last line is `the kit's own error, not a verdict on the module: 22 judgments need a database, and none was given`, and the run ends with exit 2, which is neither a pass nor a failure of the module. A failed judgment still ends it with exit 1.
  - `kit-report.json` holds the setting a database is given through, its name alone, in `coverage.databaseSetting` beside the sentence in `coverage.notJudgedBecause`; the field is there only for a run left for the want of a database, and only when the manifest marks a setting as the address.
  - with a database, the 17 cases of the limiter contract (a call under no limit and a release twice; a concurrency limit; a rate limit and when it says to retry; no window passing more than its calls; a call that costs more; a throttle; a hold ending; a refused call spending nothing in its other limits; burst; counted apart; a permit never released lapsing), `the 35 refused requests` (each refused as `bad_request` with the table's text, asked of the module itself on a second loading lent only the relay), `the bucket sizes` (each row of the size table asked as fast as it may until the first refusal: at least the bucket's whole calls granted, no more than the row's most in a window, and no more than the bucket and its refill over the time taken), `two callers at once` (two bridges, each its own process and connection, send 40 acquires on a limit of 5 at once: exactly 5 are granted), `the database goes away` (a permit held; the relay cuts every connection and refuses new ones; the next call is a refusal that is not a grant; the relay passes again; the next call is granted on a new connection, and the permit held before still counts), and `the database never answers` (the relay passes nothing for 15 seconds; the call is refused within the role's 30 seconds, and a call that waits out the silence and is granted fails).
  - the kit judges the bucket sizes over the time a run takes, not over a whole window of 60 seconds, so a limiter whose refill over a full window is wrong passes `the bucket sizes`; the contract's 2 second window case judges a refill.

How a role run ends:

- Exit 0, and the last line `no failures.`: every case the role requires was judged and passed.
- Exit 1: a judgment failed, or the run stopped on a fault of the module, its fake or its block.
- Exit 2, no verdict on the module. The first line of the error starts `the kit's own error, not a verdict on the module`. Two cases are particular to a role:
  - A limiter run given no database. The run says `22 judgments need a database, and none was given`, and `coverage.databaseSetting` in `kit-report.json` names the setting to give it through. Run it again with `--setting <that setting>=postgres://user:password@host:port/database?sslmode=disable`.
  - A run with one of the host's role variables set: the file cap `LF_ROLE_FILE_MAX_BYTES`, a role's deadline such as `LF_ROLE_FILES_DEADLINE_MS`, or the number of calls a role runs at once or lets wait, such as `LF_ROLE_LIMITER_CALLS_IN_FLIGHT`. Each changes what the role's bridge does, so the kit stops before judging: `LF_ROLE_FILE_MAX_BYTES is set in this environment: the kit judges a module that fills a role at the role contract's own numbers, so a run under another is no verdict; unset it and run again`. An adapter's run does not stop for them.

A models module's block, copied from `role-modules/models-anthropic/package.json`:

```json
"lf": {
  "name": "@lf/anthropic",
  "role": "models",
  "component": "dist/models-anthropic.wasm",
  "reaches": ["api.anthropic.com"],
  "kit": {
    "fake": ["node", "--require", "tsx/cjs", "__test__/serve_fake.ts"],
    "settings": { "api_key": "kit-test-key-not-real" },
    "onlyReads": [{ "method": "POST", "path": "/v1/messages" }]
  }
}
```

`fake` starts the fake vendor in the module's folder. `settings` gives the module its key, a test value the fake accepts. `onlyReads` says that a `POST` to `/v1/messages` changes nothing at the vendor, so the passes that break a write do not apply to it. `role-modules/judge-model` shows a judge's block (`models`, and no `fake`), and `role-modules/limiter-postgres` a limiter's (`"kit": {}`).

The block takes `fake`, `settings`, `onlyReads`, `slowDown`, `repeatHeader`, `kindByBody` and `description` as an adapter's does. `fake` is required for models, ocr and files, and refused for the judge and the limiter, which reach no vendor. `models` is read for a judge only: what the kit's models role answers it, each `{ "text": "…" }` or `{ "data": … }`. Refused by name:

- `credential`, `oauth`, `writes`, `calls`, `deliveries`, `stateWrites`, `state`, `connectWith`, `where` and `neverPages`, for example `lf.kit.credential has no meaning for a module that fills a role: a role module takes no credential; give its key in lf.kit.settings`.
- `base_url_override` in `settings`, or given with `--setting`: the kit gives it.
- A module that fills any other role, by its role: `wake=@lf/x fills the wake role. This release of listen-fire can run an installed module that fills a role only in the limiter, models, judge, ocr and files roles. (MODULE_ROLE_NOT_SUPPORTED) listen-fire modules test cannot test it, so it cannot be listed yet; the kit tests a module that fills one of those roles.`. A role module given by name is told to give its folder.

### The passes

First the clean run: every program runs once, with nothing broken. It must complete. Its messages are the ones checked against the vendor's description. Then each program runs again for each kind of trouble below, on a freshly started fake. A run that no trouble reached must give the clean result.

| The kit does this | A read must | A write must, with no repeat header | A write must, with a repeat header |
|---|---|---|---|
| Slow down: answers "slow down" to the first read and the first write, and does not pass them on | Give the clean result, after waiting as long as the vendor asked. | Give the clean result. The write reaches the fake once. | Give the clean result. The write reaches the fake once. |
| Server error: answers with a server error once, and does not pass the request on | Give the clean result. | Fail, saying the write may have been applied. The write reaches the fake zero times and is not sent again. | Give the clean result. The write is sent again with the same header value. |
| Lost answer: passes the request on, then drops the answer | Give the clean result. | Fail, saying the write may have been applied. The write reaches the fake once and is not sent again. | Give the clean result. The fake sees the write twice, with the same header value. |
| Fails every time: answers with a server error every time | Fail with a named error after at most 10 tries and 60 seconds. | Fail with a named error after at most 10 tries and 60 seconds, saying the write may have been applied. | Fail with a named error after at most 10 tries and 60 seconds, saying the write may have been applied. |
| Not signed in: answers "not signed in" | Without `oauth`: fail after one try, with an error that names the credential or the module. With `oauth`: refresh the sign in exactly once, then give the clean result. The run must not fail. | Without `oauth`: fail after one try, saying the write was not applied. With `oauth`: refresh the sign in exactly once, then give the clean result. | Without `oauth`: fail after one try, saying the write was not applied. With `oauth`: refresh the sign in exactly once, then give the clean result. |

With `oauth` declared, the kit fails a module that refreshes any other number of times: `refreshed the sign in <n> times after "not signed in", 1 expected`.

Some runs stop before they start. For a module whose types come from the account, every run first reads the account's types, and the trouble can land on that read. Then `listen-fire run` fails, and there is no run to read back.

- Where the pass expects the run to fail (fails every time, and not signed in without `oauth`), such a run is judged as a failed run is. Its error must say what failed, and its tries and time must be within the limits. The kit counts the tries from the messages it saw. The note says so: `gave up after 5 tries, 10.7 s, before the run started`.
- Where the pass expects the clean result, such a run is a failure, with its error.

A pass in which no program ran, because every program's clean run failed, says `not run` and counts as a failure.

Three more rules hold in every pass:

- The run's own account must agree with the fake. A run that says it wrote must have written: if the write never reached the fake, the kit fails it.
- A failed write says one of two things, in the run's JSON as `writeFailed`: `notApplied` or `mayHaveApplied`. A module says it with the error codes `write_not_applied` and `write_may_have_applied` ([Errors](#errors)). Your retry code does not need to; the shared retry helper in `module-kit` does it, and its default meets this table.
- A run may not say a write was not applied after the fake took one of its writes (answered it below 400). The kit fails it: `the run said the write was not applied, but a write had already reached the vendor`. A write call that makes two requests must say "may have been applied" when its second one fails ([Errors](#errors)).

In every pass with trouble, no write may reach the vendor more often than it did in the clean run. The write the trouble hit is held to its own count, in the table above. Every other module call may send each write once, as in the clean run below. The kit also compares the other writes with the clean run in two ways:

- A write the clean run also sent, with the same method, path, query and body, may not reach the vendor more often than it did there. A module that makes its whole create again after a read failed fails like this: `a write reached the vendor 2 times in this pass, 1 in the clean run`.
- A write the clean run never sent is counted by its method and path, without the query. This covers a body that holds a new id or time on every run, and a new repeat header value. All the writes at that method and path may not reach the vendor more often than all of the clean run's writes there did: `POST /v1/things reached the vendor 2 times in this pass, 1 in the clean run`. A module that makes its whole create again under a new repeat header value fails this way.

A repeat header changes what the kit expects. With one declared, the module sends a failed write again with the same header value, and the vendor applies it once. With none, the module must not send a write again after a server error or a lost answer. The run must then say the write may have been applied, so that a person knows whether running again is safe. The kit also fails a module that declares a repeat header and sends a write without it: `the write was sent without the <header> header`.

The clean run holds a module to three rules:

- A declared repeat header must be on every write.
- One module call may not send the same write twice. Two writes are the same when their method, path, query and body match, or their repeat header values do. It fails like this: `POST /v1/things was sent 2 times by one createRecord call`. A program may make several writes, and two identical records on purpose: each is its own call.
- The same write may not reach the vendor more often than the run says it made writes. This counts every request that repeats another one, over the whole program, and fails like this: `identical writes reached the vendor 2 times, but the run says it made 1 write`. It is the only rule for a request that names no call.

### Which call sent a request

The kit labels each module call of a program's run. Every request the module sends its vendor during the call carries the header `x-listen-fire-kit-call`, naming the call's number and method: `17 createRecord`. The proxy takes the header off before it checks, records or passes on the request, so the vendor and the fake never see it.

- Only the kit asks for the label. `listen-fire run` sends it only when the kit sets `LF_KIT_CALL_LABELS=1`. `--live` never sets it.
- A module served by `module-kit` adds it for you, through `ctx.fetch` and through the global `fetch`.
- A module built as a WebAssembly component gets it through `ctx.fetch` only. A request it sends with the global `fetch` names no call.
- A module host of your own receives the header on each request to the module. Put it on every request the call sends its vendor to get the per call rule.
- A request without the label is judged by the older rule alone: the count over the whole program.

When something fails, the report names it. This is the report of the kit's test module with a fault added, one that sends a write again after a server error:

```
@lf/kit-fixture tested by listen-fire <version>

the fake rests on           the vendor's description (openapi.yaml, sha256 6150b9751ebd)
covered                     2 of 2 collections, 1 of 1 links, 1 of 1 creates
messages                    18 checked against the vendor's description
clean run                   pass
slow down                   pass (waited 1.0 s, as asked)
server error on reads       pass
server error on writes      0 of 1 programs pass
  FAIL  create_thing: the write was sent again after a server error; the vendor has no repeat header, so it could be applied twice
lost answer on reads        pass
lost answer on writes       0 of 1 programs pass
  FAIL  create_thing: the write reached the vendor 2 times, 1 expected
  FAIL  create_thing: the run completed, though the vendor's answer to the write was lost
fails every time on reads   pass (gave up after 4 tries, 0.5 s)
fails every time on writes  0 of 1 programs pass
  FAIL  create_thing: the run failed without saying whether the write was applied
not signed in               pass (1 try, error names the connection kit_test)

4 failures. Report written to test-modules/kit-fixture/kit-report.json
```

Without the fault, every line says `pass` and the last line reads `no failures.`

`listen-fire runs show <run id>` shows any run in detail. Each program in the report names its run.

### What the kit cannot see

- A write sent twice with a different random id in its body each time. The kit sees two different writes.
- Whether a module waits between tries when the vendor names no wait. The kit checks the wait only when the vendor asks for one.
- Messages in the passes that break the vendor's answers. Only the clean run's messages are checked against the vendor's description.
- Listens, polls and webhooks, beyond the delivery that starts a program. The kit checks no delivery for its own sake, and a vendor resending a delivery is not one of its passes.
- Updates and deletes. The kit exercises one only when a write program does it.
- Coverage counts only the kinds of record a program created. It does not count updates or deletes.
- Two files made from inline text, with the same name, content type and size but different text. The kit compares them as equal.
- A wrong field or link in a record after the third of a list, when the count holds. A trouble pass compares only the count and the first three records.
- A retry that returns the first page again in place of the second, when both pages hold the same number of records.
- A program that makes two identical writes on purpose, when the module derives its repeat header from the write's content. Both writes carry the same value, so the kit counts one write, and the module fails though it is right. Make the value random for each write, or make the two writes differ.
- A module that rightly sends the same request twice in one call, for example to make two identical records. The kit cannot tell that from a duplicate, so the module fails the rule that the same write may not arrive more than once inside one call.
- A write sent twice in a program that makes other writes too, when the module's requests name no call ([Which call sent a request](#which-call-sent-a-request)). A program that creates a record and then updates it names two writes; a module that sends the create twice also passes, and every pass with trouble compares with that run.

A person reviewing the module still reads what a program cannot check.

### The vendor's description

The kit reads the description from `lf.kit.description.url` once, checks it against the checksum, and keeps it in a cache folder named by the checksum. It fetches only an `http` or `https` address, and refuses a file longer than 32 MiB. It does not touch the network again while the cached file matches. The cache is `LF_CACHE_DIR`, else `$XDG_CACHE_HOME/listen-fire`, else `~/Library/Caches/listen-fire` on macOS and `~/.cache/listen-fire` elsewhere. In CI, put the file at `$LF_CACHE_DIR/descriptions/<sha256>` first and the command needs no network.

When the vendor changes its file, the checksum no longer matches. The kit fails, the report says the description changed and names both checksums, and the exit is 1. The kit fails the same way when it cannot fetch the file and has no cached copy. Read the change, update the fake and the module if they need it, and then update the checksum.

Some things in a description the kit cannot check, such as a query parameter style it does not decode or a schema keyword it does not handle. The report lists each under the messages line as `could not check`, with how many places. These are never failures.

### Against a real system: `--live`

A fake is only as true as its author's reading of the vendor. Some vendors publish no description. Then the real system is the only source.

```
listen-fire modules test ./airtable --live
```

First it runs the kit's read program against the module's own fake, as a normal run does, and notes the paths the fake was asked for and the shape of each answer it gave. Then it connects the module to your own account, reads once through the proxy, and writes `kit-shapes.json` in the module's folder. It ends with these lines:

```
shapes of 8 answers written to /home/you/airtable/kit-shapes.json
the real account answered 14 fields your fake does not; they are not recorded
Read the file before you commit it: it holds only the field names and path words your fake already uses, with their types.
```

The file holds the shape of each answer: field names and types, and no values. Each answer is filed under its path. A word of that path is kept only when the fake was asked for the same word in the same place; every other word is written `{}`. A field name is kept only when the fake's own answer at the same address, in the same place in the answer, has a field of that name. This holds at every depth. So a table name, a handle, an id or a column of your own does not reach the file. Where the fake gave no answer at an address, the file keeps no field names for it.

The second line counts the fields your account answered that the fake does not. It is not printed when the count is 0. It never shows a name, an address or a value. A high count says the fake is thin: it answers less than the real system does. Read the file before you commit it.

Later runs of `modules test` hold the fake to those shapes whenever the file exists. With a declared description, the shapes are checked on top of it: they check that the description is itself true. Each of the fake's answers takes the shape of the recorded path it fits, `{}` fitting any one word. When several fit, the one with the most kept words wins. When none of the fake's answers fits any recorded path, the run fails: `none of the fake's answers matches an answer recorded from the real system (kit-shapes.json); record them again with --live`. The report says what the fake rests on: the description first, then the shapes.

- `--live` only reads. The proxy refuses every write, and the command fails by name. The one exception is a request an `onlyReads` pattern matches: the module declares that it only reads, so the proxy passes it on to the real system. The module's own sign in (the OAuth token exchange) goes straight to the vendor, not through the proxy.
- It asks for the credential on your terminal, and keeps it in a temporary folder that is removed when the command ends. It keeps no value of an answer, and shows none of what the real system said.
- `--vendor-url <url>` says where the real system is. The kit uses it whenever it is given. Without it, the kit uses the first host of `lf.reaches`, and refuses to start when that is a pattern with `*`.
- `--connect-with <text>` says what your account connects with, for a module that declares `connectWith`. The declared text names something only the fake has, such as its base, so the command refuses to start without yours: `--connect-with '{ base: "My base" }'`.
- It writes the file only when the read program completed. A read that failed writes nothing, and the error says what failed, without what the real system said.
- It writes no `kit-report.json`.

## Changes

- **A write may answer warnings** (adapter protocol 2.15; listen-fire 0.18.1; additive). The answer to `createRecord`, `updateRecord`, `deleteRecord`, `linkRecords` or `unlinkRecords` may carry `warnings`, a list of plain texts; each is a warning on the run, `MOVENG_WRITE_WARNING` ([Warnings on a write](#warnings-on-a-write)). A host behaviour: a module states no minor for it, because a host that does not know the member ignores it. Why: a module that wrote a record without part of what was asked had no way to say so short of failing the write.
- **A credential listen-fire makes a token for from a key** (adapter protocol 2.14; listen-fire 0.18.0; additive). A credential may be declared `jwtBearer`: the module's manifest says, as data, which field holds the private key, the statement's claims, the token address and how its answer reads. listen-fire leaves the key out of every credential and setting it sends the module. Once it has read the declaration it refuses a served module whose bearer field is the key; on the first manifest call, before any declaration is read, it relies on a test of the value's shape and does not send a value that holds a private key as the bearer. The Node hosts make the token too (the embedder, a WebAssembly module the module kit loads, the engine's client of a module at a URL), under the same rules. Why: a vendor that signs in with a private key (a Google service account, a GitHub App, Salesforce) needed the key inside the module. The host refuses a declaration it cannot hold to its rules as `CREDENTIAL_DECLARATION_REFUSED`, and a module's update to a field the signing reads as `CREDENTIAL_UPDATE_REFUSED`. No module may declare a field whose name starts with `lf_`.
- **A `resolveEntity` candidate may say it is exact** (adapter protocol 2.13; listen-fire 0.18.0; additive). A candidate may carry `exact`: `true` says the module's own rule found this record and it is taken without the judge, `false` says it is never taken without the judge, and none leaves the comparison of the written fields as before. Two exact candidates go to the judge; one beside near ones is taken. A value that is not a boolean fails the write by name. Why: a module whose rule is richer than "equal, case ignored" (a company found by a host with `www.` removed) could not say so, and a certain match went to the judge. A host behaviour: a module states no minor for it, because an older host ignores the member.
- **Requests, `more`, `ceiling` and an answer cap** (adapter protocol 2.12; listen-fire 0.18.0; additive). An answer may carry `requests` ([Spend](#kinds-settings-spend-and-the-hosts-models)), the last page of `iterateRelatedPage` may carry `more: true` ([Paging](#paging)), and an edge may declare a `ceiling` ([describe](#describe)). The host refuses an answer above `maxAnswerBytes`, 16 MiB by default. Why: a run's limit counted calls to modules, and a program that reads three fields of each record failed at 334 records; it now counts the requests a module sends, a walk a module cut at its own ceiling no longer ends short in silence, and one answer cannot be read without a bound. A host behaviour: a module states no minor for it, because an older host ignores the three members.
- **A manifest's setting may declare `address`** (within version 2, no bump; additive; listen-fire 0.18). `{ "defaultPort": 5432 }` marks a setting whose value is a URL that a module that fills a role may connect to ([the lent connection](lent-connection.md)). A setting named `lf_tls_roots` is refused. A host that does not lend connections ignores it.
- **Records may come with the fields the program reads** (within version 2, no bump; additive). The request for a step's records (`getRelated`, `iterateRelatedPage`) may carry `fields`, the fields the program reads from those records, and each record answered may carry their values in `fields` ([Fields with a record](#fields-with-a-record)). The engine reads a value that came with a record and calls `getFieldValue` only for one that did not. A module that ignores the member works as before. Why: reading one field of 2,500 records was 2,500 calls, each answered from data the module already held, and each counted against the run's limit on calls.
- **An edge's count is enforced** (within version 2, no bump; listen-fire 0.17.0). A reference's `cardinality` was declared and never checked, and `neverEmpty` is new. The engine now fails a run where a module answers more records than a `"one"` edge holds, or none for a `neverEmpty` edge, naming the record, the edge and the module. A module whose declaration was loose fails runs it did not fail before. A writable field's `functions` are read by the checker, which accepts a call of one only as that field's value. Why: the count types a program's reads (a list over many, a value that may be absent over one), so a wrong count would give a wrong type.
- **Adapter protocol 2.11: two kinds of failed write** (within version 2; listen-fire 0.16.6; additive). A module answers a failed write with `write_not_applied` or `write_may_have_applied`, and `listen-fire` reports which in the run's JSON (`writeFailed`, [lf-json.md](../lf-json.md)). The Node engine reads either code as a failed write and does not record which. Why: a person deciding whether running again is safe needs to know. An older host fails the run with the message as before. A host behaviour: a module states no minor for it, because an older host reads either code as a plain failure.
- **A module may be a WebAssembly component** (within version 2, no bump; additive; no change for an existing project). `@lf/airtable` is built as a component that `listen-fire` and an embedder's Node load in process, named by `component:` in `lf-external.yaml`, with the hosts it may reach declared in `lf.reaches` ([A module as a WebAssembly component](#a-module-as-a-webassembly-component)). Why: a module that runs inside the host needs no process and no Node on the box, and one file runs the same under both hosts. A module served as a process, and every project that names one, is unchanged.
- **Adapter protocol 2.10: a host keeps a pure plugin's answers, and asks no module who acted** (within version 2; listen-fire 0.16.0). A plugin may declare itself pure (`pure: true`, `maxAgeSeconds`, members of its spec), a listen's filter and a wait's `WHERE` may call one, and the host keeps each answer by its plugin and arguments ([Pure plugins and their answers](#pure-plugins-and-their-answers)). A module says an answer changed with `plugins.invalidate`, the first method a module calls at its host to name a minor: an older host keeps no answers and serves no plugins door, and the kits read its refusal as nothing to forget, so a module states no minor for it. Why: a host function (`team.isMember(m.\`User Email\`)`) is asked on each arrival a listen judges; keeping its answers makes a repeated sender cost no call, and invalidation keeps a kept answer from outliving the fact behind it. A host keeps no answer longer than five minutes, whatever its spec declares: an invalidation reaches only the process that started the module. In the same minor, hosts stop calling `getActorCandidates` and `extractActor`, and an actor identity's `proven` (2.9) is gone. Why: 0.16 retires `@user_*`, `@actor_*` and listen-fire's `Actor` field; who acted is a claim on the landing ([Who acted](#who-acted)), which a module publishes only when it vouches for it. The arrival's `actor` (2.7) goes too: nothing reads it, so a host ignores one a module still sends. A module that still offers the methods is never asked them, and a `proven` or `actor` it sends is dropped, so no module breaks.
- **Adapter protocol 2.9: an actor identity may say it is proven** (within version 2; listen-fire 0.15.3; additive; gone from 2.10). `ActorIdentity` gains `proven`, true when the module checked that the source system vouches for the identity. Why: a host that offers who acted as a field on what lands (listen-fire's `Actor` field, until 0.16) lets a movement compare an address, and a comparison is only worth trusting when the module says the address was checked. A host behaviour, as 2.7 and 2.8 were: an older host ignores the member and reads the identity as not proven, so a module states no minor for it.
- **Adapter protocol 2.8: a slot request says which release sent it** (within version 2; listen-fire 0.15.2; additive). Every request `listen-fire` sends a slot module it fills (store, movements, secrets) carries `hostRelease`, its core version ([The envelope](#the-envelope)). A request without it did not state its sender's release: a runner before 0.15.2, or a host or module that does not set it (requests to the browser slot come from modules and carry none; a TypeScript host can state its own through `SlotClient`'s optional `hostRelease`). Why: a hosted product serves a team's own runners on two releases at once (0.12 and 0.15 during a move between them), whose store methods differ, and some kept their names while their meaning changed (`waits.sweep`, `inbound.keepDelivery`'s mark, [store-slot.md](store-slot.md#changes)); with only the protocol's major on a request, it could not tell the two apart. A host behaviour, as 2.7 was: an older module ignores the member, so a module states no minor for it.
- **A webhook several runners share** (within version 2; a host behaviour; listen-fire 0.15.2; nothing for a module to do). Runners on one secrets module keep who holds each subscription in the credential's `webhook_holders`; a registration never replaces an identical webhook or narrows it, and the last holder to leave removes it ([A webhook several runners share](#a-webhook-several-runners-share)). A lone runner behaves as before. Why: people may move to `listen-fire serve` as separate processes, perhaps of several versions at once, and each removed what its own listens did not want.
- **The loop guard slot is removed** (within version 2; listen-fire 0.14.0; breaking for a module that fills it). A core module whose manifest or `lf-external.yaml` names `slot: loopGuard` is refused by name, as is an `lf.yaml` that names `core.loopGuard`: the host's loop breaker replaces it. listen-fire stopped calling the slot's methods before 0.14.0.
- **Adapter protocol 2.7: a poll may say when to poll again, and who acted rides on the arrival** (within version 2; 2026-11-02; listen-fire 0.13.1; additive). `poll` may answer `pollAgainAt`, an ISO instant: the host polls that edge next at the earlier of it and its interval, never sooner than a second on ([Polled sources](#polled-sources-and-periodic-tasks)). The cron unit answers its next tick. An arrival may carry `actor`, as `extractActor` answers; the run it fires reads `@actor_*` from it and a host resolves `@user_*` from it ([Who acted](#who-acted)). The run's trigger keeps the arrival's `about` and `actor`, and is stamped with its `occurredAt` (when the host took it, for one that names none), so a run's writes say when the change they follow happened. Why: a schedule is cron's polled `Ticks` edge, and a tick seen only on the next poll fired up to an interval (60 seconds) late; and a run is handed the arrival and never the raw event, so whatever a run or a host feature needs travels on the arrival, set at the door. Both are host behaviours, as 2.3 was: an older host ignores `pollAgainAt` and polls on its interval, and drops `actor` and asks `extractActor`, so a module that answers either states no minor for it.
- **The settings poll and the events subscription leave the protocol** (adapter protocol 2.6, within version 2; 2026-11-01; listen-fire 0.13.0; breaking for a module that still answers them). `poll` is asked only as `{ edge, filter?, scope?, cursor? }` and answers `{ arrivals, cursor? }`; a 0.12 `{ events, checkpoint }` answer is refused, naming `arrivals`. `ensureEventSubscription` is asked only for an edge; `removeEventSubscription` keeps the 0.12 form only to remove a webhook a 0.12 listen registered, and a host removes such a webhook rather than refreshing it. `emit` is refused 410 (`emit_retired`), naming `wake`; it kept events that fired no listen. Why: a 0.13 listen is a traversal, and nothing a settings poll or an events webhook brings can fire one.
- **`inbound.redactFields`** (adapter protocol 2.6, within version 2; 2026-11-01; listen-fire 0.13.0; additive). A module names the body and query fields that may carry a credential, and a kept request drops them ([Declared inbound signatures](#declared-inbound-signatures)); a header whose name holds `token`, `key`, `auth`, `hmac` or `password`, or `set-cookie`, is never kept either. A module that names one states `protocolMinor: 6`. Why: Slack sends its legacy verification `token` in the body, and a kept request is stored for days. `@lf/slack` names `token`.
- **`membersChange`** (within version 2, no bump; 2026-11-01; listen-fire 0.13.0). One member, `"pushed"` or `{ relistEverySeconds }`, says how a listen learns a hop's members changed, where this release's earlier builds read three (`cheapToList`, `parentChanges`, `relistEverySeconds`) ([Declaring a listenable edge](#declaring-a-listenable-edge)). Why: the three described one choice, and two of them together meant nothing.
- **`owned.format`** (within version 2, no bump; 2026-11-01; listen-fire 0.13.0; additive). An owned scalar may say its values are a `cron` schedule or a `timeZone`, and the checker validates a literal by that format alone, never by the scalar's name ([describe](#describe)). Why: a scalar named `Zone` by another module was checked as a time zone by accident of its name.
- **`changedIn` on a field** (within version 2, no bump; 2026-11-01; listen-fire 0.13.0; additive). A field may say a release of the module changed what it holds; a check for an upgrade from before that release warns where a program reads it (`MOV_FIELD_MEANING_CHANGED`) ([describe](#describe)). Why: gmail's `Labels` holds label names from 0.13, where it held ids, and a 0.12 program comparing ids would check clean and never match.
- **`changed`, `alsoArrivesOn` and `null` values in `listenSettingsBecome`** (within version 2, no bump; 2026-11-01; listen-fire 0.13.0; additive). A mapping says where its rewrite hears otherwise than the settings listen did (`changed`: a note, and the rewrite is applied only under `--all`), where its events also arrive on other edges (`alsoArrivesOn`: no rewrite, one listen per edge), and a value that narrowed nothing (`null`) ([The manifest and installing](#the-manifest-and-installing)). Why: `listen-fire upgrade` applied rewrites that heard more or less than 0.12 did (Affinity's `organization.updated`, Slack's thread replies, GitHub's `participating: false`, gmail's `label_added`) and called them safe.
- **`unknown` fields on an arrival** (adapter protocol 2.6, within version 2; 2026-11-01; listen-fire 0.13.0; additive). An arrival's landing and each parent may name the fields the module could not read (`unknown`); a listen whose filter reads one is undecided, runs nothing, and the host reports it; every other listen is judged as usual ([Reporting arrivals](#reporting-arrivals)). Why: a field read as absent compared false and skipped the arrival silently, and a provider's retry cannot be relied on to bring it again. A module that names one states `protocolMinor: 6`: a host before it would ignore the member and judge the field as absent.
- **What a module declares about listening** (within version 2, no bump; 2026-10-31; listen-fire 0.13.0; additive). A listenable reference or entry point may declare `delivery`, `pollEverySeconds`, `bounded`, `boundedBy`, `carries`, `scopedBy` (a reference delivered per scope, subscribed per record an earlier hop landed on), `attributes` and `membersChange` ([Declaring a listenable edge](#declaring-a-listenable-edge)); an entry point may declare `listenable`, `cursor`, `identity` and `version`, and is then an edge a listen starts at; a field may be of kind `owned`; the manifest may declare `resendWindowSeconds`, and `listenSettingsBecome`, how its 0.12 settings listens become traversals for `listen-fire upgrade`. Each is refused by name when it cannot mean what it says, a field of kind `owned` that names no scalar included. Why: a standing listen becomes a traversal over the edges a module declares listenable, and the host needs to know how each one's arrivals reach it, what bounds it, and how often to poll or re-list, from the module, since it has no numbers of its own. listen-fire reads them into the catalog; the checker and the hosts act on them in later 0.13 work. An older host ignores them.
- **`resolvesEmpty` retired** (within version 2, no bump; 2026-10-31; listen-fire 0.13.0). A reference that declares it is refused when listen-fire describes the module, naming it: a record that goes leaves the wait waiting on every edge, so there is nothing to declare.
- **The key form retired** (within version 2, no bump; 2026-10-31; listen-fire 0.13.0). listen-fire no longer calls `resolveAwait` or `wakeKeys`, and ignores a `checkInbound` acceptance's `wakeKeys`: a run waits on the arrivals a module reports (2.5). A module may still implement them; nothing calls them.
- **Pages, replies on acceptance, the inbound URL and `answerShapeFrom`** (within version 2, no bump; 2026-10-31; listen-fire 0.13.0; additive). A module that checks its own inbound may `reply` with `html` (sent as `text/html`), and its `accepted` answer may carry `reply`, what the door answers once it has kept the request in place of its own acknowledgement ([A module that checks its own inbound](#a-module-that-checks-its-own-inbound)). A request may carry `inbound: { url }`, where the install's inbound requests reach the module ([The envelope](#the-envelope)). A reference may declare `answerShapeFrom`, the write field naming the node that types its landing. Why: `@lf/forms` serves a form at its own door, hands out its link, thanks the person who answered, and types the answer by the node the program wrote. An older host sends no `inbound`, refuses an answer carrying `html` or an acceptance's `reply` as outside `checkInbound`'s shape, and reads no `answerShapeFrom`.
- **`slack_v0` refuses a replay** (within version 2, no bump; 2026-10-30; listen-fire 0.13.0). A request whose `x-slack-request-timestamp` is more than five minutes from now is refused 401 though its signature is right, as Slack advises ([Declared inbound signatures](#declared-inbound-signatures)). Nothing changes for a module: Slack signs every request with the time it sends it.
- **Form-encoded deliveries** (within version 2, no bump; 2026-10-30; listen-fire 0.13.0). The host webhook door reads a delivery sent as `application/x-www-form-urlencoded` as well as JSON: its signature is checked over the raw bytes, and `preprocessInbound`'s `raw` is the form's fields ([Limits and timeouts](#limits-and-timeouts)). Why: Slack posts a press on a message's control that way (`payload=<json>`), so `@lf/slack` reports presses as arrivals on the host's own door, verified with Slack's own signature. An older host refuses such a delivery as not JSON.
- **Replayed requests** (adapter protocol 2.6, within version 2, no bump; 2026-11-01; listen-fire 0.13.0; additive). `checkInbound` may be handed `replayed: true`, when the host runs a request it kept itself again (`listen-fire listens replay`). A module that verifies its own requests skips its signature and its timestamp window for it; the host vouches, and never sets it for a request that arrived. Why: a replay days after a delivery would otherwise be refused by Stripe's five minute window. `@lf/stripe`, `@lf/webhook`, `@lf/whatsapp` and `@lf/email` read it; `@lf/forms` checks no signature. An older module ignores it and checks as before.
- **Kept request headers** (adapter protocol 2.6, within version 2; 2026-11-01; listen-fire 0.13.0; additive). `inbound.captureHeaders` names the headers a module's inbound handling reads besides the body; a kept delivery's request holds only those (and, under a declared scheme, `content-type` and the `deliveryId` header). A header that may carry a credential is refused when the module is described. Why: a kept request is stored for days, and a signature, a token or a secret stored with its body could be sent again at the live door. `@lf/email` names `svix-id`, `@lf/forms` `content-type`; a module that names one states `protocolMinor: 6`, and an older module names none, so its requests are kept without headers.
- **Adapter protocol 2.6: arrivals for listens** (within version 2; listen-fire 0.13.0). An arrival on a root edge names no `key`, and an arrival may carry `parents` (the records of the earlier hops its edge `carries`), `about`, `notFor` and `takenApplied` ([Reporting arrivals](#reporting-arrivals)). Each head `awaitKeys` is asked about names its `recordType` wherever the host knows it, so a module whose record types number their ids apart can key a wait by the kind of record as well as its id. Listen-Fire judges each arrival that landed against the listens on its edge (`listen to <traversal> fire f`) and runs each one it fires, its parameter bound to the landing, once per arrival. Why: a listen is a traversal, fired by what lands on its last edge, not by a module's settings. A module that uses any 2.6 member (a root arrival, `unknown`, `recordType`, `captureHeaders`, `redactFields`) states `protocolMinor: 6`, so an older host refuses it rather than misjudging its arrivals or keeping a request whole. A listenable edge declaring `delivery: polled` is polled as `poll({ edge, filter?, scope?, cursor? }) → { arrivals, cursor? }`, once per connection, edge, filter the module takes and scope, shared by every listen on it; an arrival says `takenApplied` only when the module applied the filter. The interval is lf.yaml's `pollEvery` for the connection, else the edge's `pollEverySeconds`. An entry point may declare its root collection's `capability`. A listenable edge declaring `delivery: connection` or `scope` is subscribed for as `ensureEventSubscription({ edge, filter?, scope?, callbackUrl, current? })`, once per connection, edge, filter the module takes and scope; `removeEventSubscription` and `refreshEventSubscription` name the same `edge`, `filter` and `scope`. An arrival delivered through it is judged only against the listens sharing it. An arrival may carry `occurredAt`, when the change happened at its provider: Listen-Fire's loop breaker measures from it whether a run's write caused the arrival (`lf.yaml`'s `loopWindow`, default 20 seconds), so an echo a poll finds late is still the write's; one without it is measured to when Listen-Fire takes it.
- **Adapter protocol 2.5: arrivals** (within version 2; listen-fire 0.13.0). A module with listenable edges names the key each record's edge is waited on under (`awaitKeys`, a new optional method), and reports what lands there as arrivals: `arrivals` beside the events `preprocessInbound` answers, on `checkInbound`'s `accepted`, or pushed to the `wake` door as `{ arrivals }` ([Waiting on your system](#waiting-on-your-system-awaits)). Listen-Fire logs every arrival and keeps each run's wait itself (the store slot's `waits.*`, [store-slot.md](store-slot.md)). An arrival names its identity; one without is refused by name. Why: a run waiting on an edge reads what arrived since it began waiting, so an arrival during the write that caused it is never lost, and Listen-Fire, not the module, decides whether an arrival matches. Offering `awaitKeys` states no minor. From listen-fire 0.13.0 a wait reads arrivals only: `resolveAwait` is not called for it, `wakeKeys` wakes nothing, and the `wake` door refuses `{ keys }` (400, naming adapter protocol 2.5 and `arrivals`).
- **Adapter protocol 2.4: subscriptions that expire** (within version 2; 2026-10-27; listen-fire 0.12.10). `ensureEventSubscription` may answer `expiresAt`, and a new optional method, `refreshEventSubscription`, extends a subscription before it lapses ([Event subscriptions that expire](#event-subscriptions-that-expire)). Offering the method states no minor: a `listen-fire` up to 0.12.9 reads a module that lists it and never calls it, so its webhooks lapse there as before. `@lf/airtable` lists it. With this change the kits stop raising a module's stated minor for the methods it offers (`.watch`, `work.enqueueIfAbsent`, `refreshEventSubscription`): it is what the author declares, else 0.
- **`narrows` on a listen config key** (within version 2, no bump; 2026-10-27; additive). A `listenConfig` entry may say which hop of an event's address it is ([The manifest and installing](#the-manifest-and-installing)). `listen-fire` narrows a signature's event to the node the address walks to, as the hosted product does. An older host ignores the field; a module that declares none is unchanged.
- **Adapter protocol 2.3: labelled poll events** (within version 2; 2026-10-26; listen-fire 0.12.8). A polled source labels each event it returns with its kind (`eventType`), as a pushed event is labelled, and the host narrows a listen's `events` by it either way ([Polled sources](#polled-sources-and-periodic-tasks)). It is a rule for sources and a host behaviour, not a feature a module states: an older host routes a labelled event correctly, so a module labelling its events states no higher minor for it. An unlabelled poll event still reaches the listen that polled it, with a notice. The bundled polled modules (Gmail, Evertrace, Dealroom, Granola) label theirs.
- **`poll`'s `movementId`** (within version 2, no bump; 2026-10-26). `listen-fire` sends the listen's pipeline, `listen:<file>:<movement>`, rather than the movement's bare name, so a source can tell two same-named movements in different files apart.
- **Adapter protocol 2.N** (within version 2, no bump; 2026-10-25; listen-fire 0.12.6). The manifest may state `protocolMinor`, the minor of version 2 it uses, computed by the kits from the features it lists ([Versioning](#versioning)). `listen-fire` and the engine speak 2.0 to 2.2 and refuse a module outside that range by name, a core module included. The rule from here on: an addition a manifest can show bumps the minor. An unstated minor is 2.0, so every module published before is unchanged; an older host ignores the field.
- **`<slot>.watch`** (within version 2, no bump; 2026-10-23; additive for adapters). A held, bounded request that answers a cursor and the events after it ([Watching for changes](#watching-for-changes-slotwatch)). Adapters and other slots are unchanged. A movements module must answer `movements.watch`: `listen-fire serve` and `listen-fire drain` (without `--until-idle`) refuse a module that does not.
- **Delivery ids** (within version 2, no bump; 2026-10-22; additive). `inbound.deliveryId: { header }` in a declared scheme, `deliveryId` in `checkInbound`'s `accepted` answer and in `emit`'s body name the provider's id for a delivery, and the host keeps a repeat of it out. An older server declares and sends none and is unchanged; an older host ignores the field. See [Declared inbound signatures](#declared-inbound-signatures) and [emit](#emit-retired-in-013).
- **The ocr slot and the host's OCR door** (within version 2, no bump; 2026-10-20; additive). A ninth core slot, `ocr` ([ocr-slot.md](ocr-slot.md)), and `POST …/{adapterType}/ocr` for a module's `ctx.ocr`.
- **One transport for every module kind** (within version 2, no bump; 2026-10-19). Every core slot's methods ride this envelope ([Transport](#transport)): a Unix socket on the host's box, loopback TCP without one, HTTPS for a remote module; the store, limiter and loop guard slots' stdin/stdout JSON-RPC wire is retired. New slot methods for models, judge, files and browser; a core module's manifest; per-install outgoing auth; `ctx.kv.compareAndSet`. Additive for adapters and plugins: an older server is unchanged.
- **Checking an adapter.** `listen-fire check` and `listen-fire catalog` read a server's `describe`, and `listen-fire run --webhook` and `listen-fire serve` drive its push doors ([Build your first adapter](#build-your-first-adapter)). lf-platform keeps its own conformance CLI for the hosted platform.
- **Version 2** (current; the only version this release speaks). Breaking for a server built against version 1:
  - Requests carry `protocolVersion: "2"`, and the `manifest` answers `protocolVersion: 2`. Installing probes the server and refuses anything older.
  - Names on the wire are the natural display names; `typeId` and `fieldId` are the server's own ids.
  - Params are validated, and a mismatch answers `bad_request` naming the path.
  - New: awaits (`resolveAwait`, `wakeKeys`), the two push doors (`emit`, `wake`), paging (`iterateRelatedPage`), and files by URL.
  - A webhook subscription must return a secret, and deliveries are signed.
  - Clarified within version 2 (no bump; the reference adapter declares no file field, and conformance is unchanged for it): a file is read only at a field the catalog declares `kind: "file"` or in a resource's `fileRef`; a file ref anywhere else is data. File refs Listen-Fire sends (in a write, a position's resources, evidence) name no credential. The CLI gains `files-declared`.
- **`inbound.secretIssuedBy`** (within version 2, no bump; additive, absent means `installer`). A module says whether the installer sets its webhook signing secret or the provider issues it at registration; for `provider`, `listen-fire connect` asks for none ([Declared inbound signatures](#declared-inbound-signatures)).
- **`deletable` on a type** (within version 2, no bump; since 0.12). A type's `describe` may say `"deletable": true` when `deleteRecord` removes one. The field is additive: an older server that never sends it still installs, speaks version 2 and passes conformance, and an automation pinned to an earlier language deletes as before. The ruling: no protocol version bump. An adapter that omits it has every `delete` of its types refused when the automation is checked (`MOV_DELETE_NOT_DECLARED`); declare it to allow them.
- **Modules** (within version 2, no bump). The manifest may declare
  `credentials`, `inbound`, `poll` and `periodic`; a request may carry
  `credential`, and a response `credentialUpdate`; three optional methods,
  `poll`, `refreshCredential` and `runPeriodic`. All additive: an older server
  declares none of them and is unchanged, and an older host ignores them. The
  ruling: no protocol version bump. See
  [Modules](#modules-credentials-signatures-and-schedules).
- **Descriptions an editor shows** (within version 2, no bump; 2026-10-20).
  A manifest's `description`, a type's, a field's and a reference's, and a
  plugin spec's, all optional. Additive: an older server sends none and is
  unchanged, and nothing is checked against them. See
  [describe](#describe) and [Plugins](#plugins).
- **Plugin modules** (within version 2, no bump). The manifest may declare
  `plugins` (a package of them), paired with the optional method
  `invokePlugin`. Additive: a server that declares none is unchanged, and an
  older host ignores the declaration. See [Plugins](#plugins).
- **The limits door** (within version 2, no bump; 2026-10-20). The
  manifest may declare `hostLimits`; a request may carry `hostLimits` (the
  door's `url` and the call's `ticket`). Additive: a module that declares
  none is counted per call as before, a host that hands no door counts the
  call itself, and an older module ignores the field. See
  [the limits door](#kinds-settings-spend-and-the-hosts-models).
- **One credential per request** (within version 2, no bump; 2026-10-17). The request's `credentials` list is removed; `credential` is the one the connection names. A module declaring several credentials declares alternatives.
- **Core modules, settings, spend** (within version 2, no bump; 2026-10-17).
  The manifest may declare `kind`, `slot`, `settings` and `hostModels`; a
  request may carry `settings`; an answer may carry `cost`;
  the error code `credential_refused`; the host's models door; an event's
  `idempotencyKey`. All additive: an older server sends and declares none of
  them and is unchanged, and an older host ignores them. See
  [Kinds, settings, spend and the host's models](#kinds-settings-spend-and-the-hosts-models).
  A store module may be a process speaking [the store slot's wire](store-slot.md).
- **Limits and throttles** (within version 2, no bump; 2026-10-18). The
  manifest may declare `limits`; an answer may carry `retryAfter`; the
  `limiter` core slot and [its wire](limiter-slot.md); the store wire's
  `work.claimDue` takes `kinds`. All additive: an older server declares and
  sends none of them and is unchanged, and an older host ignores them.
- **A module checks its own inbound** (within version 2, no bump; 2026-10-19).
  `inbound.scheme` may be `module`, paired with the optional method
  `checkInbound`: the host hands the raw request and sends the module's
  answer (events, a refusal, or a reply such as a handshake); the door also
  takes `GET` for such a module. Additive: an older server declares no such
  scheme and is unchanged, and an older host refuses the unknown scheme
  rather than leave it unverified. See [A module that checks its own
  inbound](#a-module-that-checks-its-own-inbound).
- **Version 1**: the first protocol. Not supported: an install that answers it is refused, naming the version.
