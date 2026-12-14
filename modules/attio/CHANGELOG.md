# @listen-fire/attio

## 0.14.2

### Patch Changes

- Updated dependencies [a8f72ad]
- Updated dependencies [3486df5]
- Updated dependencies [dcfea4c]
- Updated dependencies [da15b56]
- Updated dependencies [338280c]
- Updated dependencies [f620748]
- Updated dependencies [5f367c4]
  - @listen-fire/module-kit@0.17.0

## 0.14.1

### Patch Changes

- 09774c4: A record reference attribute that holds one record (a person's company) answers the entries that are active now and skips any Attio marks as no longer holding, so a run is not failed over a value Attio has replaced. If two entries are active on an attribute Attio calls single valued, both are answered and the run fails by name. `"Lead" IN c.Categories` on a multiselect attribute is now pushed to Attio as the same filter `c.Categories == "Lead"` sent, instead of fetching every record and filtering them in the engine. `List.includes(c.Categories, "Lead")` (and the same on `Domains` or an email address list) is pushed as that same filter, and every multi valued attribute of a kind Attio compares with `$eq` (text, email address, domain, phone number, number, select and status) now declares `contains` among its filter abilities; a multi valued date, checkbox, location or similar attribute declares none, and a record reference is an edge, not a field, so it declares none either.
  
  An entry whose `active_until` is still to come (Attio lets a value be scheduled to end) is active until then, so a single valued reference answers it. An OR of memberships or equalities that Attio can answer (`List.includes(c.Categories, "Lead") OR List.includes(c.Categories, "Customer")`) is pushed as Attio's `$or`; an OR with any branch Attio cannot answer, and `NOT` around a membership, stay with the engine.
- e228da3: **Behaviour changed (patch, by the owner's decision):** `retryingFetch` no longer sends a write again after a server error or a lost connection by default. This holds for every write: creates, updates and deletes. It resends a write only when the vendor answered "slow down" (429), when the connection was never made, or when the request carries the module's declared repeat header. Otherwise it stops with `WriteMayHaveAppliedError`, which keeps the vendor's answer in its message and its status as a field. A passing 503 on a write used to be sent again; it now fails the run, saying the write may have been applied. Why: resending a write after a server error could apply it twice. A module that passes its own `mayRetry` is unchanged.
  
  A write whose retries are spent says "not applied" only if no attempt could have reached the vendor.
  
  - GitHub: the same resend decisions as before. The error's code and text change.
  - Attio: a server error or a lost connection stops a write at once. Queries sent as POST are still sent again. A create or update that fails after its first request was applied says the write may have been applied.
  - Airtable: as Attio. Its write errors name Airtable again.
- ab76c34: Needs Node 24.20 or later: `engines.node` is `>=24.20.0 <25` (it was `>=22.23.4 <23`). The toolchain and its tests run on Node 24 only (the core's CHANGELOG, under its next patch).
- 72e3623: The package asks for zod 4.6.7, the version this repository already ran, where it asked for 4.1.12. An installed package no longer pulls in the older zod, and the types it ships (built against 4.6.7) type-check against the zod it installs.
- Updated dependencies [b31f04c]
- Updated dependencies [2e401e5]
- Updated dependencies [dd1d98e]
- Updated dependencies [9293add]
- Updated dependencies [626f59e]
- Updated dependencies [e228da3]
- Updated dependencies [b1784b5]
- Updated dependencies [ab76c34]
- Updated dependencies [ab76c34]
- Updated dependencies [72e3623]
  - @listen-fire/module-kit@0.16.0

## 0.14.0

### Minor Changes

- Claims: A record's change type gains `Changed By`: the workspace member who made the change, by their Attio member id, a `claim:attio/user_id` Attio vouches for; null for a change by an api token, the system, or no named actor. The module no longer declares `getActorCandidates` or `extractActor`, and its arrivals carry no `actor` nor the raw `actor` field.
- `Changed By` is declared `text & Brand<"claim:attio/user_id"> | null`, so a filter tests it for null before a host function takes it.
- Peer floors on `movement-lang`, `engine` and `engine-contracts` are raised to `>=0.16.0 <1.0.0`: the branded, nullable claim fields above are types a core before 0.16 cannot read.

## 0.13.2

### Patch Changes

- 32db044: `getActorCandidates` throws when it could not look the member up (no Slack client, a failed `users.info`, a failed Attio member fetch), so the host names who acted unknown instead of answering that nobody did. A member with no email is still no candidate. Slack asks `users.info` through its bounded delivery client, so a rate limited call fails at once.
- 74127fc: The actor each module names now says `proven: true`: the host admits a delivery only when the source system signed it (Slack, Telegram, Attio, WhatsApp), or the address is the source system's own answer to the connection's credential (Granola). Email states nothing, since nothing vouches for a `From` line.

## 0.13.1

### Patch Changes

- eb1f52f: A run a listen fires reads who caused it as its actor again (`@actor_email`, `@actor_name`, `@actor_id`, and the acting user resolved from it): each module reads it from the record that arrived, where 0.13.0 read the 0.12 event's payload, which a 0.13 run is never handed, and answered no actor.
  
  - Email: the sender, and each forwarding inbox the mail came through as a relay.
  - Slack: who posted the message, added the reaction or pressed the button.
  - Telegram and WhatsApp: the sender.
  - Attio: the workspace member who made the change. A change now keeps Attio's `actor` (`{ type, id }`) beside its named fields for this; it was dropped at delivery.
- 4516899: Each module says who acted where it builds an arrival (adapter protocol 2.7 `actor`): who posted, reacted or pressed in Slack, a Granola meeting's owner, a mail's sender, a Telegram or WhatsApp sender, the Attio member who made a change. A run reads `@actor_*` from it; `extractActor` and `getActorCandidates` read it from the run's trigger (`event.arrival.actor`), Slack still resolving the member's email through `users.info` and email still adding its forwarding relays. `module-kit` gains `firedActor(event)`.
- Updated dependencies [4516899]
- Updated dependencies [4bb86df]
- Updated dependencies [c7004f6]
  - @listen-fire/module-kit@0.14.0

## 0.13.0

### Minor Changes

- 3bb7aa9: Attio is listened to on a record's `Changes` (`listen to crm-[:Deals]->-[c:Changes WHERE c.Field == "Stage"]-> fire f`, `function f(c: <crm-[:DealChange]->>)`), each object's changes their own record type (`DealChange`, `CompanyChange`, …) with `Kind` (`created`, `updated`, `deleted`) and, on an update, `Field`, the changed attribute's title. A webhook delivery is the arrivals on each changed record's `Changes`, carrying the record as Attio holds it now, `about` it and `occurredAt` when the value took effect; a redelivery of the same change runs nothing. One webhook per connection serves every listen on `Changes` (`ensureEventSubscription({ edge: "Changes" })`). A run can wait on a record's next change: `awaitKeys` keys it by the record id. Adapter protocol 2.6. The `Webhook Event` type, `listEventTypes`, `subscribableEvents` and the snapshot trigger are gone. The fake Attio stamps each value it stores with `active_from` and each record with `created_at`, as Attio does.

### Patch Changes

- c67d9a6: A root a listen can start at counts as backed by being `listenable`, where it read the retired `fires`, which the catalog no longer carries.
- Updated dependencies [4c09d6a]
- Updated dependencies [faa7050]
- Updated dependencies [acec0bd]
- Updated dependencies [301dab3]
- Updated dependencies [3c2774e]
- Updated dependencies [dd81bed]
- Updated dependencies [c4af6cc]
- Updated dependencies [a942076]
- Updated dependencies [46efd84]
- Updated dependencies [9520af9]
- Updated dependencies [9e9316c]
- Updated dependencies [5bfc3f2]
- Updated dependencies [66d32d5]
- Updated dependencies [16e3776]
- Updated dependencies [16e3776]
- Updated dependencies [da1a05b]
- Updated dependencies [abc777e]
- Updated dependencies [ad23b9c]
  - @listen-fire/module-kit@0.13.0

## 0.12.7

### Patch Changes

- 89f92c1: A 429 from Attio is retried after the `Retry-After` it asked for (seconds or an HTTP date), or after an exponential backoff when it sent none, instead of a fixed extra 30 seconds. Attio now sends through module-kit's `retryingFetch`, as `@lf/mcp` does.

## 0.12.6

### Patch Changes

- Core imports are peers; first release under per-package versions.

## 0.12.5 and earlier: see the language's CHANGELOG.md at the repository root
