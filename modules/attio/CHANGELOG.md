# @listen-fire/attio

## 0.15.1

### Patch Changes

- 1e0e8be: `engines.node` is `>=24.20.0`: Node above 24 is admitted.

## 0.15.0

### Minor Changes

- 41484af: Three more numbers of the Attio module are settings, with today's number as the default: `retry_attempts` (5 tries of one request, waiting 1, 5, 25 and 125 seconds between), `upload_attempts` (5 names an uploaded file is tried under) and `schema_cache_seconds` (600, how long the objects, lists, attributes and options read from Attio are kept). A request or an upload that runs out of tries now says the setting that raises the number. Give them at connect with `--setting`.
- 67dd2ef: A write with a `unique by` first searches Attio for a record that already fits. When that search failed (Attio down, a refused filter, or the object's attributes not readable), the module wrote a line to its log and created a new record, so a person or company already in Attio could be made a second time. The write now fails as not applied, saying the search failed and what Attio said; nothing is written.
  
  A list whose attributes cannot be read, or a workspace whose lists cannot be read, used to be left out of the types a program sees, so the program's check said the list was unknown. The read now fails, saying why and naming the setting when it is `attribute_pages`.
  
  ### Breaking
  
  - A write whose search for a match fails now fails, where it created a record.
  - A program that names a list fails its check with the reason when Attio cannot answer for the list, where the list was called unknown.
  - When Attio cannot list the workspace's lists, every read that needs the catalog fails, naming the reason, until it can.
- d2880b5: Attio now moves a file's bytes as a stream, and ships as a WebAssembly component that declares `files`. A program can read an Attio file, pass it on, and attach a file to a record. A file to read is at most 100 MiB, which is listen-fire's limit, and a file to attach is at most 50 MB, which is Attio's.
  
  A download makes two requests. Attio answers the first with a redirect to a signed link, which a component's fetch never follows by itself, so the module asks the link for the file: the second request carries no Authorization header, since the token is Attio's. The module hands the body of that answer to listen-fire as it arrives, in pieces, with the length the link states, and never holds the file. The signed link has to be on a host the module may reach (`lf.reaches`). Neither the signed link nor the token appears in a failure's text: the text names the file and the link's host. A download that is cut short fails the step with listen-fire's own text and stores nothing.
  
  An upload sends the file as one multipart part whose length is known before the first byte. listen-fire stores a file that lives at another vendor before the write is sent, and Attio reads it from the store, again for each attempt: after a 429, and under the new name after a name conflict. A file value that carries no length, or is over Attio's 50 MB, is refused as not applied, before the record is written. The write rule is unchanged: a 4xx is not applied, and any other failed answer, a timeout, a cut connection or an unreadable answer may have been applied.
  
  ### Breaking
  
  - `AttioAdapter.resolveFileRef` is now `AttioAdapter.download`, and answers `{ source, size, contentType }`. `attioModule` still answers `resolveFileRef` to the host.
  - `AttioAPIClient.downloadFile` answers `{ body, size, contentType }` where it answered `{ stream, contentType }`.
  - `AttioAPIClient.uploadFile` takes `file` as `{ source, length, contentType }`, with a source that is opened again for each attempt, where it took a `Blob` or a stream.
  - The client option `prepareUpload` is gone, and `AttioAPIClient` and `getAttioClient` are no longer replaced by Node versions in `index`.
  - `AttioHost` takes `files` that can only `read` and no longer takes `fetch` or `node`.
  - `defineAttioModule` takes no argument, and `attioClientFrom` takes a module context that lends file streams and no second argument.
  - `NO_FILE_BYTES_IN_A_COMPONENT`, `AttioNodeFileBytes`, `AttioPrepareUpload`, `AttioUploadSource` and `nodeFileBytes` are gone, with `file_bytes.ts` and `node_stream.ts`.
  - `AttioClientOptions.fetch` is now the module kit's streaming fetch type, which takes a body as a function that opens a stream, where it took the platform's `fetch`.
  - A file a program made from a web address has no length, so it can no longer be attached to a record: it is refused before the record is written, as not applied. Pass a file that came from a module or was stored.
  - A module served by Node cannot read or create a file from a file argument in this release. The first use fails with `files are served to a module built as a component in this release`.
  
  ### New
  
  - `AttioAdapter.download` and `AttioAPIClient.downloadFile`, which answer a file as a stream.
  - `AttioUploadFile`, the type of the file `AttioAPIClient.uploadFile` takes.
  - `handedFileStream`, which opens a file a write carries as a stream, again for each attempt.
  - `ATTIO_FILE_LIMIT_BYTES` and `attioFileTooLarge`, Attio's 50 MB limit for one file to attach, and the refusal for a file over it.
- 3a51c8b: The package declares `lf.reachesAnyHost`: Attio answers a file download with a signed link on a storage host its documentation does not name, so listen-fire lets the module's requests go to any host over https on port 443, and shows the sentence of why when the module is added. The second request still carries no Authorization.
- 8102f33: A write that searches Attio for a record to change handed the engine's judge the first 10 matches and said nothing about the rest, so a record past the 10th could be missed and a second one made. It now reads one more than the judge takes, in pages of at most 500, and, when more than that fit, fails naming the new setting `judge_candidates` (default 10, at most 1,000) and writes nothing. Reading the attributes of an object stopped after 10,000 with a line in the module's own log; it now fails naming the object, the pages read and the new setting `attribute_pages` (default 20 pages of 500). Give a setting at connect with `--setting`. Three client methods nothing called, which cut their reads at 5, are deleted.
  
  ### Breaking
  
  - A write whose search finds more than 10 records that fit its `unique by` fields used to go on with the first 10 and now fails. Name a narrower `unique by`, or raise `judge_candidates`.
  - An object with more than 10,000 attributes now fails to read where it used to be read short. Raise `attribute_pages`.

### Patch Changes

- 130219e: A 401 from Attio now fails as "credential refused" and names the `@lf/attio` credential, where before it was a plain "Attio Error: 401" that named nothing. A connection signed in with OAuth is refreshed once by the host and the call is made again, a write included, because Attio refuses a request it does not know the sender of before it does anything. A connection with an access token you entered fails after one try, with the same words, and the write is not sent again.
  
  `listen-fire modules test` now has fixtures for Attio: a small fixed workspace on the fake, and a program for each kind of record the module can make.
- 12c0f8a: Attio now sends every request through the host's fetch, the file download included. Before, the client and the file download used the global fetch. A download is a read now: it is tried up to four times after a 429, a 5xx other than 501 or a lost connection, where before it was tried once. When it still fails after that, the error keeps the module's "Attio file download failed: GET …" text, followed by the kit's account of the attempts ("HTTP 500 after 4 attempts").
  
  A write is never sent again once Attio may have acted on it. A write that gets a 408 or any 5xx, including a 501, is sent once and fails as one that "may have been applied". So does a write that Attio took but whose answer cannot be read (it is not JSON, or it is not the shape the module expects). Before, a 408 on a write was a plain error, and a 501 or an unreadable answer made the module send the write again, up to five times, waiting 1, 5, 25 and 125 seconds between. A write that gets a 429, or never reaches Attio, is still tried again. A write that Attio refuses with another 4xx is now reported as "not applied" (`write_not_applied`) and the engine does not send it again, with the words it always had; before it was a plain error (`adapter_error`), which the engine treats as retryable. A write that Attio refuses because of one field is still sent again once with that field taken out.
  
  The ids of a change that a poll mints are the same as before: they are now made with the kit's hashing, and a test pins fourteen old ids.
  
  The module no longer uses a Node stream, `Blob` or `FormData` except to hand a download to the engine and to build an upload, and it no longer depends on `exponential-backoff` (its own loop waits the same 1, 5, 25 and 125 seconds). It is ready to be built as a WebAssembly component once file bytes can move without Node. It stays a Node served module for now.
- Updated dependencies [6b52705]
- Updated dependencies [15e4f77]
- Updated dependencies [b5ab3de]
- Updated dependencies [ea5c7cc]
- Updated dependencies [9fd77df]
- Updated dependencies [285d77f]
- Updated dependencies [1e579b2]
- Updated dependencies [ea63f98]
- Updated dependencies [f91b3b3]
- Updated dependencies [00369b7]
- Updated dependencies [5c8bef7]
- Updated dependencies [12d310e]
- Updated dependencies [bdf5112]
- Updated dependencies [4f0cd51]
- Updated dependencies [3a51c8b]
- Updated dependencies [585ff7e]
- Updated dependencies [86c3563]
  - @listen-fire/module-kit@0.18.0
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
