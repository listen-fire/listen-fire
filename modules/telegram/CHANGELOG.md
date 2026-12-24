# @listen-fire/telegram

## 0.16.1

### Patch Changes

- 1e0e8be: `engines.node` is `>=24.20.0`: Node above 24 is admitted.

## 0.16.0

### Minor Changes

- b4f65e3: `listen-fire check` now refuses a Telegram write that the module would have refused only when it ran. A new message written to the connection's `Messages` must name its `Chat Id`, and a reply written to a message's `Replies` must not. The module still refuses both at run time, for a host that does not check.
  
  A reply is now its own record type, `Reply`, written along `Replies` from a message or from another reply. It has the fields `Text` and `Reply Markup` to write, and a `Chat Id` and `Message Id` to read, and it has no writable `Chat Id`. What a program reads is unchanged: a listen on `Messages` delivers a `Message` with the same fields, and a walk reads nothing along `Replies`.
  
  ### Breaking
  
  - A program that writes to `-[:Messages]->` with no `Chat Id` passed `listen-fire check` before and now fails it with `MOV_WRITE_MISSING_REQUIRED_FIELD`. It also failed when it ran.
  - A program that writes a reply with a `Chat Id` passed `check` before and now fails it. It also failed when it ran.
  - A handle returned by a reply write is a `Reply`, where it was a `Message`. A function whose parameter is typed `<bot-[:Messages]->>` no longer takes it. Type the parameter as `<m-[:Replies]->>`, where `m` is the message the reply was written to.
- 0f55f06: Telegram now moves a file's bytes as a stream, and ships as a WebAssembly component that declares `files`. A program can read a file that comes on a Telegram message with `File.read`, or pass it on, up to the 20 MB Telegram lets a bot download.
  
  A download hands Telegram's answer to listen-fire as it arrives, in pieces, together with the size Telegram states. The module never holds the file, and the answer to `resolveFileRef` is "stored as this file". A download that Telegram cuts short, or that ends at another length than it stated, fails to store and listen-fire names the file and both lengths. Before, the module turned the download into a Node stream, which a component cannot do, and refused to move file bytes as a component.
  
  Telegram's file address holds the bot token. A failed download says which file and the status, and the token is taken out of every error, cause and log line the module makes. The answer carries no address for listen-fire to fetch.
  
  Telegram's sends carry no file, so none changed.
  
  ### Breaking
  
  - `TelegramAdapter.resolveFileRef` is now `TelegramAdapter.download`, and answers `{ source, size, contentType }`. `telegramModule` still answers `resolveFileRef` to the host.
  - `telegramSourcesFrom` is gone. `telegramSourcesWith` replaces it and takes a module context that lends file streams.
  - `node_stream.ts` is gone, and so is the Node stream the module made from a download.
  - A module served by Node cannot read or create a file from a file argument in this release. The first use fails with `files are served to a module built as a component in this release`.
- e69ae62: Breaking, released with listen-fire 0.18: the module no longer has linked identities. The `Linked User` type, the `Linked Users` collection, a message's `Sender` edge and its `Sender Email` field are removed, and so is writing a message to a Linked User. A program that names one fails `listen-fire check` with the ordinary error for an unknown name.
  
  A direct message is written to the connection's `Messages` edge and names its chat: `write tg-[:Messages]-> { `Chat Id`: "42", Text: "…" }`. A reply takes its chat from the message and refuses a `Chat Id`. A message keeps `Sender Id`, `Sender Username` and `Sender First Name`. The module no longer reads the host's `ctx.identities`.
  
  Why: the feature needed a table that links a Telegram id to an email, and only the hosted platform runs the handshake that fills it. A host that has such a table can offer it in a module of its own.

### Patch Changes

- 6652095: Telegram now sends a read again when it fails. Looking up a file at Telegram (the first step of a download) and fetching the file's bytes are tried up to four times after a 429, a 5xx other than 501 or a lost connection. Telegram says how long to wait in the answer's body (`parameters.retry_after`), so that is what is waited, and a `Retry-After` header wins when there is one: at least 1 second, at most 120, otherwise a short, growing wait. All the waiting on one request adds up to at most 20 seconds, and a wait that does not fit in what is left fails the call at once. Before, a lookup that failed once failed the file. When the tries are spent, the error reads "Telegram getFile failed: HTTP 500 after 4 attempts (waited 3.2s)".
  
  A send is never sent again once Telegram may have acted on it. A message, a reply, an answer to a button press, a keyboard edit or a webhook change that gets a 5xx or a 408, or whose answer is lost, is sent once, and the error says "the write may have been applied, so it was not sent again". A send Telegram refuses with a 429, or that never reached Telegram, is tried again, after the wait Telegram asked for. A send Telegram refuses with another 4xx (a chat that does not exist, a malformed keyboard) keeps its words, "Telegram sendMessage failed (status 400, code 400): Bad Request: chat not found". What changes for you: a send Telegram refuses with a 4xx is now reported as "not applied" (`write_not_applied`) and the engine does not send it again; before it was a plain error (`adapter_error`), which the engine treats as retryable. A 429 used to fail the send at once; it now waits and tries again, and fails at once, as "not applied", when Telegram asks for more waiting than the 20 seconds allowed. A 401 says Telegram refused the bot token and names the `@lf/telegram` credential to reconnect.
  
  Telegram's addresses hold the bot token, and the retry errors name the request. The token is now left out of every error the client throws and every retry line it logs, whatever the host's fetch quotes, in the vendor's own description of a refusal too. An aborted request is still an abort after the token is taken out.
  
  The module no longer uses a Node stream except to hand a download to the engine, so it is ready to be built as a WebAssembly component once file bytes can move without Node. It stays a Node served module for now.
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
- 1fe4c38: The handbook, the Telegram chapter and the WhatsApp chapter no longer teach `@lf/forms`, which is removed in listen-fire 0.18. A link a person opens to answer is a page served by a module of your own. The `Reply Markup` field of a Telegram message and the `Interactive` field of a WhatsApp message no longer say to open a form from a button.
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

- Claims: `Message` gains `Sender Email`: the address the sender bound by the link handshake, lower case, a `claim:email/address` Telegram vouches for; null for a sender who never linked, and unknown when the binding could not be read. The module no longer declares `getActorCandidates` or `extractActor`, and its arrivals carry no `actor`.
- `Sender Email` is declared `text & Brand<"claim:email/address"> | null`, so a filter tests it for null before a host function takes it.
- Peer floors on `movement-lang`, `engine` and `engine-contracts` are raised to `>=0.16.0 <1.0.0`: the branded, nullable claim fields above are types a core before 0.16 cannot read.

## 0.13.4

### Patch Changes

- 74127fc: The actor each module names now says `proven: true`: the host admits a delivery only when the source system signed it (Slack, Telegram, Attio, WhatsApp), or the address is the source system's own answer to the connection's credential (Granola). Email states nothing, since nothing vouches for a `From` line.

## 0.13.3

### Patch Changes

- 134ef2f: The core peer floor is now `>=0.13.1`. The handbook section's examples connects a module with no import, which 0.13.0 does not read, so a 0.13.0 host installed it cleanly and then failed on its examples.

## 0.13.2

### Patch Changes

- 6040ec1: The handbook section keeps the handbook's prose rules: no `for each` or "ask" in prose. The WhatsApp button example connects with `using`, a credential, so it checks.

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
- Updated dependencies [4516899]
- Updated dependencies [4bb86df]
- Updated dependencies [c7004f6]
  - @listen-fire/module-kit@0.14.0

## 0.13.0

### Minor Changes

- be7cd14: Telegram is listened to on `Messages`, a root edge (``listen to tg-[m:Messages WHERE m.`Chat Id` == "42"]-> fire f``, ``function f(m: <tg-[:Messages]->>)``): each message the bot receives is an arrival landing on the `Message`, named by `Id` (the chat and the message id, since Telegram numbers a message within its chat) and at the time of its `date`. Telegram cannot list chats, so a listen narrows to one by the message's `Chat Id`. Adapter protocol 2.6. It declares how a 0.12 `listen to tg {} fire f` becomes a listen on `Messages` (`listenSettingsBecome`). `listEventTypes`, the `fires` edge `Message` and `telegramInboundEvents` are gone: `preprocessInbound` answers `arrivals`, no events (`telegramInboundArrivals` is the parse).

### Patch Changes

- cf98af4: Examples wait with `await x-[:E]->` in place of the retired `await first(x-[:E]->)`, which a 0.13 check respells. The handbook drops its common-mistakes entry against writing `await` before a bare walk, which is now the form.
- 69fbb49: The handbook sections and the `Reply Markup` (Telegram) and `Interactive` (WhatsApp) field descriptions teach a url button that opens a form from `@lf/forms` (`form = write forms-[:Forms]-> { Title: …, Fields: … }`, its `form.Url` on the button, then `await form-[:Submissions]->`), in place of a callback id on the button: `callback(…)` retired at 0.13. A `callback_data` or reply button's tap reaches no run until these modules report taps as `Interactions`, as Slack does.
- bd3b097: The handbook section's form example waits for the submission inside a `race` with a `sleep`, so a form nobody answers ends the wait after a day.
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

## 0.12.6

### Patch Changes

- Core imports are peers; first release under per-package versions.

## 0.12.5 and earlier: see the language's CHANGELOG.md at the repository root
