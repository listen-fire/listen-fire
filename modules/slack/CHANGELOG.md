# @listen-fire/slack

## 0.17.0

### Minor Changes

- 10e3cd6: `SLACK_MESSAGE` is retired: it wrote a message's text with a model, and no host lent the Slack module one, so every call failed. Write the message text in the program, or extract it first with a declared node. A program that still calls it is refused by `listen-fire check`, which names the function (`MOV_FUNCTION_UNKNOWN`). The message's text field offers no function now.
  
  ### Breaking
  
  - `SlackHosted`, `slackModuleWith`, `SlackSources.compose`, `composeSlackMessage`, `SlackComposeChat`, `SLACK_COMPOSE_MODEL` and `SLACK_MESSAGE_FUNCTION` are gone, with `compose.ts`. Use `slackModule`, or `defineSlackModule()`, which takes nothing.
  - `SlackAdapter.invokeFieldFunction` answers every name as an unknown function.
  
  The package descriptions of Slack and Affinity say they run as a WebAssembly component.

### Patch Changes

- 1e0e8be: `engines.node` is `>=24.20.0`: Node above 24 is admitted.

## 0.16.0

### Minor Changes

- c03f7d2: Four numbers of a call are now settings, with today's number as the default: `rate_limit_wait_seconds` (120) and `rate_limit_waits` (3) for how long and how often a run's call sits out Slack's rate limit, `refused_token_seconds` (30) for how long a token Slack refused is not sent again, and `cache_seconds` (60) for how long the users, a channel and its members are kept. A rate limit the call does not wait out now names the setting that raises it. Give them at connect with `--setting`.
- 54960d4: Slack now moves a file's bytes as a stream, and ships as a WebAssembly component that declares `files`. A program can read a file shared on a message with `File.read`, or pass it on, and a message can post a file from another system or an earlier step, up to listen-fire's limit of 100 MiB for one file.
  
  A download makes two requests: `files.info` describes the file, then the module fetches the private link Slack names, both with the bot token. The module hands the link's body to listen-fire as it arrives, in pieces, with the size and type `files.info` states, and never holds the file. The token goes to a link only when it is `https` on `files.slack.com`, or on the origin of the API base URL the module was given; a link on any other host, another port, or with a name and password in it is refused by name before any request, and a redirect from the link is refused, since it would carry the token, and a redirect from a Web API request is not followed either. Slack answers a link it will not serve with an HTML page, so a link that answers HTML where the file's own type is not HTML fails by name and stores nothing, as does a download that ends at another length than `files.info` states. A 401 or 403 names the `@lf/slack` credential to reconnect. Neither the token nor the link appears in a failure's text, its causes or a log line: the text names the file and the link's host.
  
  An upload asks for an upload address with the stored file's length (`files.getUploadURLExternal`), posts the file to it as one request that declares its length and carries no `Authorization` header, then completes it to the channel (`files.completeUploadExternal`). The address is used only on the same two origins as a download. The module reads the file from listen-fire's store again for each attempt. A file value with no length (one made from a web address) is refused as not applied, before any request, and the text says to pass a file that came from a module or was stored. Nothing is in the channel until the upload is completed, so a failure to get the address, to use it, or to post the bytes is reported as not applied, whatever the status. The post of the bytes is sent again after a server error or a lost answer, as a read is. A failure of the completion follows the write rule: a refusal by Slack is not applied, and any other failure may have been applied.
  
  `lf.reaches` gains `files.slack.com`.
  
  ### Breaking
  
  - `SlackAdapter.resolveFileRef` is now `SlackAdapter.download`, and answers `{ source, size, contentType }`. `slackModule` still answers `resolveFileRef` to the host.
  - `SlackSources` no longer takes `readFile` or `nodeHandover`; it takes `files` (`{ read(file) }`, the stored file's bytes as chunks) and its `fetch` is the host's streaming fetch. `SlackWriteHost` takes `files` where it took `readFile`.
  - `SlackHosted.readFile` is gone: listen-fire stores a file from another system before a write is sent, and the module reads it with `ctx.files.read`.
  - `NodeFileHandover`, `NodeFileBytes`, `nodeFileBytes` and `NO_FILE_BYTES_IN_A_COMPONENT` are gone, with `file_bytes.ts` and `node_stream.ts`. `slackSourcesFrom` and `readFileFromContext` are gone; `slackSourcesWith(ctx, hosted)` takes a module context that lends file streams and `SlackHosted` as its second argument, and `defineSlackModule(hosted)` takes `SlackHosted` where it took `{ hosted, node }`.
  - `SlackAdapter` is no longer replaced by a Node subclass in `index`.
  - A file made in a program from a web address is no longer uploaded: it has no length, so the write is refused as not applied before any request, and the text says to pass a file that came from a module or was stored instead.
  - A Slack module served by Node cannot read or send a file from a file argument in this release. The first use fails with `files are served to a module built as a component in this release`.
  - A Slack lookup setting (`lookup_timeout_ms`, `lookup_retries`, `lookup_failure_cache_ms`) that is not a whole number in range now fails by the setting's name. It was the default, silently. Fix the value or remove the setting.
- ebc1485: A walk of a channel's `Messages` with no time bound and no `LIMIT` used to return Slack's newest 200 messages and stop. It now reads every page of the channel's history, 200 messages a page, and fails naming the channel, the pages read and the setting `history_pages` when the history is longer than that setting allows (default 25 pages, 5,000 messages). A walk with a `LIMIT` and no `ORDER BY` stops at the page that holds it, also when its `WHERE` tests something Slack cannot (anything but the time): listen-fire reads the history a page at a time, newest first, and stops once it has the messages it asked for. A walk ordered oldest first, as in `channel-[m:Messages ORDER BY m.Timestamp ASC LIMIT 10]->`, has to read the whole history before it can take the first ten, so it reads up to `history_pages` pages and fails past them like a walk with no `LIMIT`. `Replies`, `Members`, `Users` and `Channels` are always read whole, with or without a `LIMIT`. A walk with a time bound that used to end at the page limit with a line in the module's log now fails the same way, where before it returned the pages it had.
  
  ### Breaking
  
  - A program that took a channel's newest 200 messages by walking `Messages` with no bound now gets the whole history, or a failure. Add a `LIMIT` in Slack's own order (no `ORDER BY`), or a time bound, or raise `history_pages`.
- 122c954: A channel's `Members`, the workspace's `Users` and the roster an `@[Name]` mention is matched against used to be Slack's first page only, so a channel of more than 1000 members, or a workspace of more than 1000 users, came back short and nobody was told. They now read every page. A read longer than a setting allows fails naming what it was reading and the setting: `member_pages` (pages of 1000 members, default 100) and `user_pages` (pages of 1000 users, default 50), given at connect with `--setting`. A cursor Slack gives twice fails the read too.
  
  ### Breaking
  
  - A program that relied on `Members` or `Users` being short now gets all of them, or a failure.
  - A message with an `@[Name]` mention now fails the write, with nothing posted, when the channel's members or the workspace's users cannot be read: Slack refuses the list, its rate limit outlasts the retries, or the list is longer than `user_pages` or `member_pages` allows. The failure names the mention and why. Before, the message was posted with the bare name, and the person was not notified.
- c58f89f: A thread's `Replies` (25 pages of 200) and the workspace's channel list (50 pages of 1000) used to stop at their page limit with a line in the module's log, and return the pages they had: a long thread came back short, and a channel past the limit read as "not found". They now fail naming what was being read, the pages read and the setting that raises the limit: `replies_pages` (default 25) and `channel_pages` (default 50), given at connect with `--setting`. A cursor Slack gives twice fails the read too.
  
  ### Breaking
  
  - A program that read a thread of more than 5,000 replies, or a workspace of more than 50,000 channels, and took what came back, now gets a failure. Raise the setting.
- 2deeabd: Breaking, released with listen-fire 0.18: the module no longer exports `getSlackClient` and `slackLookupSettings`. A program that embeds listen-fire and imports them from `@listen-fire/slack` must build a client with `createSlackClient({ token, baseUrl, fetch, lookup })`, which takes the fetch it should send through, or call the module through its definition. `slackLookupSettings` read the environment; `lookupSettingsFrom(settings)` reads an install's settings (`lookup_timeout_ms`, `lookup_retries`, `lookup_failure_cache_ms`). Why: `slackLookupSettings` read the environment, which a module built as a file does not have, and a client held for the whole process could not take the host's fetch. The package still exports `createSlackClient` and `lookupSettingsFrom` for a program that embeds listen-fire.
- 97c7547: The Slack module no longer uses `@slack/web-api`. Every Slack call is a plain form POST through the host's fetch, so a host that counts or limits requests sees them all. The calls send what the library sent: the same path, the same form body (a value that is not text, a number or a boolean as JSON, blocks included) and the same `Authorization`, `Content-Type` and `Accept` headers. A test holds the table of 18 requests recorded from the library. The `User-Agent`, `Accept-Encoding` and `Connection` headers are the host's fetch's now.
  
  - A refusal by Slack is a `SlackApiError` with code `slack_webapi_platform_error` and Slack's whole answer under `data`, as the library's error had. A status other than 200 and a rate limit are `SlackApiError`s too.
  - The ordinary client waits the `Retry-After` of a 429 when it is at most 120 seconds, at most 3 times in one call, and asks again (Slack answers about 60 seconds on a read of a channel's history or a thread's replies). A longer `Retry-After`, or a fourth rate limit, fails the call at once with an error naming the method and the wait. A call's worst case is 3 waits of 120 seconds plus the retry budget below, under the 600 seconds a host gives one module call by default.
  - A read that failed with a server error or a lost connection is tried up to 4 times in all, waiting at most 20 seconds in all; the library tried up to 10 times over about half an hour. The library also retried a status such as 403; the ordinary client does not. A write is sent again only after a 429 or when the connection was never made; one that failed any other way says it may have been applied.
  - The bounded client a delivery's lookups use keeps its behaviour: a time limit (2 seconds), no retries unless the operator asks (then any status other than 200 or 429 is asked again, as the library did), a rate limit fails at once, a failure is kept for 5 seconds. The cache keeps its time per method and its sharing of calls in flight.
  - A request error's text differs from the library's.
- 085a123: Breaking, released with listen-fire 0.18: the three environment variables that bound a delivery's lookups are module settings, and the module reads no environment variable. `SLACK_LOOKUP_TIMEOUT_MS` is the setting `lookup_timeout_ms` (default 2000), `SLACK_LOOKUP_RETRIES` is `lookup_retries` (default 0) and `SLACK_LOOKUP_FAILURE_CACHE_MS` is `lookup_failure_cache_ms` (default 5000). Set them when connecting: `listen-fire connect @lf/slack --setting lookup_timeout_ms=3000`. A value that is not a whole number in range is still the default. A variable set in the environment now does nothing. Why: a module built as a WebAssembly file has no environment to read.

### Patch Changes

- 54a290d: A Slack write that Slack refuses with an error code is now reported as "not applied" (`write_not_applied`), and the engine does not send it again. A message to a channel that does not exist (`channel_not_found`), a reaction on a message that is gone, or blocks Slack refuses (`invalid_blocks`, still with Slack's own words) are examples. Before, these were plain errors (`adapter_error`), which the engine treats as retryable. A write answered with a 408, or with `internal_error`, `fatal_error`, `service_unavailable` or `request_timeout`, or with an answer that is not JSON or has neither `ok` nor an error code, or with a 200 whose body could not be read to the end, is reported as "may have been applied". Slack's own words for these say some of the work may have happened, so the write is not sent again. The rule behind it is unchanged: a read is sent again after a 429, a 5xx other than 501 or a lost connection, and a write only after a 429 or when the connection was never made. A read answered with a 408 is not sent again.
  
  A post, reply or reaction first makes sure the bot is in the channel, which is a write of its own. If joining fails, the write is now reported as "not applied" with "could not join channel C1, so nothing was posted", because the message was never sent. Before, a server error on the join said the message may have been applied.
  
  A bot token Slack refuses (a 401, or `invalid_auth`, `not_authed`, `token_revoked`, `token_expired`, `account_inactive`) now says so and names the `@lf/slack` credential to reconnect. Any call with that token fails at once for the next 30 seconds without being sent, so a run does not ask Slack again for each thing it reads.
  
  A field a run reads from Slack that Slack answers by a second request (a message's `Mentions App`, `User Email` and `Sent By This App`, and `Pressed By Email` on a button press) is now asked through the client that tries again after a server error and waits out a rate limit. Before, a run read it through the delivery's short, never retried lookup, so one server error made the value unknown. A delivery still reads these through the short lookup.
  
  A channel's description offers the workspace's channel names as values of its `Name` field. If listing the channels fails, the failure is now kept for 5 seconds, so the engine asking for the description again does not ask Slack again, and the description comes without the names. Before, each description asked, with all its tries.
  
  The module no longer uses Node except to hand a download to the engine and to give a host a file's bytes as a `Buffer`, so it is ready to be built as a WebAssembly component once file bytes can move without Node. It stays a Node served module for now. The answers kept for a few seconds are now dropped by the clock when they are asked for again, not by a timer.
  
  The types now say a file's bytes are a `Uint8Array` (a `Buffer` is one, and still works). `SlackApiError` has a `writeOutcome` member on a failed write.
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
- dde1d33: A walk from a system's root whose filter listen-fire applies itself reads the whole collection on every run. The check warns on one (`MOV_HOP_FILTER_ENGINE`) where the module says the collection holds 10,000 records or more, or does not say how many, for every module, including one that declares no abilities. A module says it with `expectedRecords` on the collection's entry point, and a rough order of magnitude is enough; the catalog snapshot carries it on the collection and stays at contract version 3. Slack states about 1,000 channels and 1,000 users, so a walk over either is not warned. Affinity states 100,000 organizations and 100,000 persons, so a walk over either is. Affinity's opportunities, reminders and list entries, and Airtable's bases and tables, are stated small; an Airtable table's rows state no size. The handbook's traversal chapter says when the check warns.
- 5f367c4: A record comes with the fields the program reads. The request for a step's records (`getRelated`, `iterateRelatedPage`) may carry `fields`, and each record answered may carry their values in `fields`; the engine reads a value that came with a record and calls `getFieldValue` only for one that did not. The kit's `relatedWithFields` builds such a record. Airtable sends every named field; Slack sends the fields it holds and leaves out the three that ask Slack. Within adapter protocol version 2, additive: a module that ignores the member works as before.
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

- ab76c34: Needs Node 24.20 or later: `engines.node` is `>=24.20.0 <25` (it was `>=22.23.4 <23`). The toolchain and its tests run on Node 24 only (the core's CHANGELOG, under its next patch).
- c497ff7: Slack's handbook section teaches an edge that holds one or none read with `?.`, which only a 0.17 core reads. The core peer floor is now 0.17.0.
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

- Claims: `Message` and `Reaction` gain `User Email` (the sender's profile address, lower case, a `claim:email/address` Slack vouches for) and `Sent By This App` (true when Slack names the app's bot user or bot as the sender, false when it names neither). `Interaction` (a button press) gains `Pressed By Email`, the presser's profile address as a `claim:email/address`, unknown when the lookup fails. The `drop_own_messages` setting is gone: a listen that should not hear the app's own posts filters on `NOT m.`Sent By This App``. The module no longer declares `getActorCandidates`, `extractActor` or the registered sender gate (`inboundRequiresRegisteredActor`).
- The manifest declares `listensLimitedBefore: '0.16.0'`: before 0.16 a host may have let only registered team members set a Slack listen off, so an upgrade from an older key tells each Slack listen whose filter does not limit it (`MOV_LISTEN_NOW_OPEN`). `listen-fire` refuses a Slack connection that still holds `drop_own_messages`, naming `` NOT m.`Sent By This App` `` as its replacement.
- A claim that can be missing is declared so: `User Email` and `Pressed By Email` are `text & Brand<"claim:email/address"> | null` (null for a bot, a member with no profile address, or a lookup that failed), so a filter tests them for null before a host function takes them. `Sent By This App` is never null.
- Peer floors on `movement-lang`, `engine` and `engine-contracts` are raised to `>=0.16.0 <1.0.0`: the branded, nullable claim fields above are types a core before 0.16 cannot read.

## 0.13.5

### Patch Changes

- 32db044: `getActorCandidates` throws when it could not look the member up (no Slack client, a failed `users.info`, a failed Attio member fetch), so the host names who acted unknown instead of answering that nobody did. A member with no email is still no candidate. Slack asks `users.info` through its bounded delivery client, so a rate limited call fails at once.
- 74127fc: The actor each module names now says `proven: true`: the host admits a delivery only when the source system signed it (Slack, Telegram, Attio, WhatsApp), or the address is the source system's own answer to the connection's credential (Granola). Email states nothing, since nothing vouches for a `From` line.
- 74127fc: Slack declares a setting, `drop_own_messages`, off unless it is `on`: a message or reaction the app itself made, by its bot user or its bot id, is then no arrival. An app Slack cannot identify drops nothing and says so. `module-kit` lets an adapter module declare `settings` in its manifest.

## 0.13.4

### Patch Changes

- 134ef2f: The core peer floor is now `>=0.14.0`. The handbook section's examples use uses `?.`, which a 0.13 core does not read, so a 0.13 host installed it cleanly and then failed on its examples.

## 0.13.3

### Patch Changes

- 6040ec1: The handbook section keeps the handbook's prose rules: no `for each` or "ask" in prose. The WhatsApp button example connects with `using`, a credential, so it checks.

## 0.13.2

### Patch Changes

- d230f9c: The handbook section and the `Buttons` description read a press's value with `only(press-[:Actions]->)?.Value`, as the 0.14 language requires: `only(…)` may find nothing, and a field is read through it with `?.`.

## 0.13.1

### Patch Changes

- eb1f52f: A run a listen fires reads who caused it as its actor again (`@actor_email`, `@actor_name`, `@actor_id`, and the acting user resolved from it): each module reads it from the record that arrived, where 0.13.0 read the 0.12 event's payload, which a 0.13 run is never handed, and answered no actor.
  
  - Email: the sender, and each forwarding inbox the mail came through as a relay.
  - Slack: who posted the message, added the reaction or pressed the button.
  - Telegram and WhatsApp: the sender.
  - Attio: the workspace member who made the change. A change now keeps Attio's `actor` (`{ type, id }`) beside its named fields for this; it was dropped at delivery.
- 4516899: Each module says who acted where it builds an arrival (adapter protocol 2.7 `actor`): who posted, reacted or pressed in Slack, a Granola meeting's owner, a mail's sender, a Telegram or WhatsApp sender, the Attio member who made a change. A run reads `@actor_*` from it; `extractActor` and `getActorCandidates` read it from the run's trigger (`event.arrival.actor`), Slack still resolving the member's email through `users.info` and email still adding its forwarding relays. `module-kit` gains `firedActor(event)`.
- 83543ba: `connect` names the adapter and the credential itself (``gh = connect `@lf/github` using my_github``, `crm = connect #acme_crm using acme` for a module that is no package), with no `import … from adapters` or `from credentials`; the import form is deprecated and still checks under a `0.13` pin. The wasm checks the new form; the handbook, the modules' examples and the authoring MCP's guidance show only it, and the handbook's programs listen to the `manual` and `cron` units by name rather than connecting them.
  
  `@listen-fire/embed`: a module the host registers from a package (`modules: [{ module: slackModule, package: "@lf/slack" }]`) is connected by that package's name, as on every host; the host's own modules are connected as `#` and their adapter type.
- bbab91b: A reaction on a file arrives again: on the `Reactions` of each message that shares the file (read from `files.info`), as a reaction on that message does, its `Channel` and `Message` that message's. Since 0.13 it was dropped. When Slack does not answer `files.info` the delivery fails by name and Slack sends it again; a file in no conversation is on no message, and runs nothing. The fake Slack's `files.info` answers a seeded file's `shares`.
- 6ba7208: A thread reply arrives with its channel, as a message does, and `Replies` declares that it carries `Channels`. So a listen on a thread's replies narrows by the channel's name, `listen to chat-[ch:Channels WHERE ch.Name == "deals"]->-[:Messages]->-[:Replies]-> fire f`, where before it was refused at check (`MOV_LISTEN_UNWATCHABLE`). A reply does not carry its root message: a filter on that message stays refused.
- Updated dependencies [4516899]
- Updated dependencies [4bb86df]
- Updated dependencies [c7004f6]
  - @listen-fire/module-kit@0.14.0

## 0.13.0

### Minor Changes

- 1a80e92: A message write takes `Buttons` (`[{ Text, Value }]`), posted as the message text and one button per entry, and a run waits for a press with `await msg-[:Interactions]->`. A press is an `Interaction { Id, At }` with its `Actions` (`Action { Value, Text }`) and the member who pressed (`By`); the `Value` is typed by the Values the buttons were written with. `Replies` takes the first reply already in the thread or the next to arrive, and a deleted message ends either wait. The module speaks adapter protocol 2.5 (`awaitKeys`, and presses, thread replies and deletions reported as arrivals with the delivery) in place of `resolveAwait` and `wakeKeys`, and so needs a listen-fire that reads form-encoded deliveries: Slack posts a press as `payload=<json>`. A button without its `Text` or `Value`, or past Slack's limits (25 buttons, 75 characters on a label, 2000 in a value, 3000 of message text above them), is refused naming it. A thread reply that mentions the app arrives once on `Replies`, though Slack sends it as a message and a mention. The handbook section teaches buttons and waits; callback ids in Block Kit are no longer taught.
- 64aae54: Slack is listened to on the edge each record arrives on, each landing on its own record type: a channel's `Messages`, a message's `Reactions` and its `Interactions` (``listen to chat-[ch:Channels WHERE ch.Name IN ["deals"]]->-[m:Messages WHERE m.`Mentions App` == true]-> fire f``). A message and a reaction arrive carrying their channel (named from the cached channel read), a press carrying its channel and the message pressed, so a listen's filter on them is judged on the arrival with nothing listed; a reaction does not carry its message. A message written with `Buttons` may carry a `Topic`, stored as the id of the block its buttons sit in (`lf:<topic>`) and read back from there, so ``listen to chat-[:Channels]->-[m:Messages WHERE m.Topic == "lunch-poll"]->-[:Interactions]-> fire f`` runs once per press on any message that has it; a `Topic` without `Buttons` is refused by name. A message gains `Id` (`channel:ts`), `Topic` and `Mentions App`; a press walks to its `Message`; a message a run writes is handed `channel:ts` as its id. A delivery's lookups (the channel's name, the app's bot user) are bounded and never hold the delivery (`SLACK_LOOKUP_TIMEOUT_MS`, `SLACK_LOOKUP_RETRIES`, `SLACK_LOOKUP_FAILURE_CACHE_MS`; README). Block ids starting `lf:` are reserved for a `Topic`. Adapter protocol 2.6. It declares how a 0.12 `listen to chat { channels, events }` becomes a traversal (`listenSettingsBecome`). `listEventTypes`, the `fires` edges, `subscribableEvents`, `listenConfig` and `slackInboundEvents` are gone: `preprocessInbound` answers `arrivals`, no events.
- 28f6d44: `Replies` declares `listenable: true` (a reply named by its record id, its channel and `ts`) in place of the retired `awaitable` and `watchable`, as the 0.13 line requires. `await m-[:Replies]->` waits for a new reply as before. The core peers now start at 0.13.0: a 0.12 host does not know `listenable`, and would drop it, leaving `Replies` an edge nothing can wait on.
- acec0bd: Slack names the fields it could not read on an arrival (`unknown`, adapter protocol 2.6), so a listen whose filter reads one is reported undecided rather than skipped: a message's `Mentions App` when it cannot read the app's bot user (`auth.test`), and a carried channel's `Name` when it cannot read the channel (`conversations.info`), instead of guessing or dropping the channel.

### Patch Changes

- cf98af4: Examples wait with `await x-[:E]->` in place of the retired `await first(x-[:E]->)`, which a 0.13 check respells. The handbook drops its common-mistakes entry against writing `await` before a bare walk, which is now the form.
- 16e3776: A module's inbound declaration may name `redactFields`: the body and query fields that may carry a credential, dropped before a request is kept (a JSON body's own members, a form's fields and the members of a JSON object a form field holds, and the query's parameters). A body that names none is kept byte for byte. `@lf/slack` names its legacy verification `token`. A header whose name holds `token`, `key`, `auth`, `hmac` or `password` is never kept.
- c4af6cc: `listen-fire upgrade` never applies a rewrite that hears otherwise than the 0.12 listen did, unasked. Affinity: a listen naming `organization.updated` (or a person's or an opportunity's) is told that `Kind == "updated"` also hears each field value set or cleared on the record, which 0.12 heard only as field_value events, with the remedy `AND c.Field == null`, and is rewritten only under `--all`. Slack: a `message` or `app_mention` listen heard thread replies too, which now arrive on their root message's `Replies`, so it has no rewrite and is told to write one listen for each edge; a `reaction_added` listen is still rewritten onto `Reactions`. GitHub: `participating: false` heard every thread in 0.12, so it now compares nothing (`participating: true` is still `n.Participating == true`). Gmail: a `label_added` listen is told that a label removed and added again now runs it again, and is rewritten only under `--all`; and a 0.12 program reading `Labels` is warned on the upgrade (`MOV_FIELD_MEANING_CHANGED`) that it holds label names where it held ids.
- 75ea8a3: The Slack handbook section says a message deleted while a run waits on it leaves the wait waiting (listen-fire 0.13): nothing after the `await` runs, so race the wait with a `sleep`. It said the deletion ended the wait.
- c67d9a6: A message's `Timestamp` and a press's `At` each have a field id of their own (`timestamp`, `pressed_at`), and an arrival carries the instant under it. A host reads an arrival's fields by id before judging a listen, and the ids were Slack's raw `ts` and `action_ts`, so `m.Timestamp WITHIN 3d` compared Slack's raw epoch text and a lunch poll's presses never fired `count_vote`.
- 78d60a1: The handbook section says to point the Slack app's Interactivity and Event Subscriptions request URLs at the connection's door, which `listen-fire serve` prints for every Slack connection a run can wait on. It no longer says a `race`'s slot loses the type of a press's `Value`: the slot keeps it.
- de5c171: A button press whose member fields (`username`, `name`, `team_id`) Slack sends as null still lands on its message's `Interactions`, the null fields left out. Before, the press failed to parse and was dropped without a word.
- 6e58fbe: `Replies` and `Interactions` no longer declare `resolvesEmpty`, which 0.13 retires: a deleted message leaves the wait waiting on every edge, so there is nothing to declare, and a 0.13 `listen-fire` refuses a module that still declares it.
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

- 157ca3a: The response cache's eviction timer no longer keeps the host process alive for its 1 to 5 minute lifetime.

## 0.12.6

### Patch Changes

- Core imports are peers; first release under per-package versions.

## 0.12.5 and earlier: see the language's CHANGELOG.md at the repository root
