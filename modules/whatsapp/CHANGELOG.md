# @listen-fire/whatsapp

## 0.15.1

### Patch Changes

- 1e0e8be: `engines.node` is `>=24.20.0`: Node above 24 is admitted.

## 0.15.0

### Minor Changes

- 2cd846e: WhatsApp now moves a file's bytes as a stream, and ships as a WebAssembly component that declares `files`. A program can read a document, image, audio or video that comes on a message with `File.read`, or pass it on, and a reply can send a file from another system or an earlier step, up to listen-fire's limit of 100 MiB for one file.
  
  A download of media Meta delivers by id makes two requests: Meta describes the media, then the module fetches the link Meta gives, both with the access token. The module hands the link's body to listen-fire as it arrives, in pieces, with the size Meta described, and never holds the file. The token goes only to a host the module may reach (`lf.reaches`, and the host of the Graph base URL it was given); a link on any other host is refused by name before any request, and a redirect from the link is refused, since it would carry the token. Neither the token nor the link appears in a failure's text, its causes or a log line: the text names the media and the link's host. A download cut short fails the step with listen-fire's own text and stores nothing. A 401 names the `@lf/whatsapp` credential to reconnect.
  
  An upload sends the file as one multipart part whose length is known before the first byte. listen-fire stores a file that lives at another system, and the module reads it from the store again for each attempt. A file value with no length is refused as not applied, before anything is sent. An upload that fails keeps its plain error, and the write rule for the message is unchanged: a 4xx is not applied, and any other failed answer, a timeout, a cut connection or an unreadable answer may have been applied.
  
  The host Meta serves its media links from is not known from this repository and is not declared: a link on a host that is not `graph.facebook.com` fails by name until its host is added.
  
  ### Breaking
  
  - `WhatsappAdapter.resolveFileRef` is now `WhatsappAdapter.download`, and answers `{ source, size, contentType }`. `whatsappModule` still answers `resolveFileRef` to the host.
  - `downloadMetaMedia` moved to `media_download` (still exported from the package) and answers `{ source, size, contentType }` where it answered a `Response`. It takes the host's fetch and no longer follows a link on a host the module may not send the token to.
  - `WhatsappCloudClient.uploadMedia` takes `{ source, length, filename, mimeType }` where it took `(buffer, filename, mimeType)`, and `sendMediaMessage` takes the same shape where it took `{ buffer, filename, mimeType }`. A source is a function that opens the bytes again for each attempt.
  - The `uploadBody` option of `WhatsappCloudClient` and `whatsappNumbers`, and the `UploadBody` type, are gone: the form is built by the kit's multipart helper.
  - `WhatsappSources` no longer takes `fetch`, `readFile` or `nodeHandover`; it takes `issuedMedia` and `files`, and its `metaMedia` answers `{ source, size, contentType }`. `NodeFileHandover` is gone, and a handle the module did not issue is refused with `HandleNotIssuedError`.
  - `NO_FILE_BYTES_IN_A_COMPONENT`, `nodeFileBytes` and `NodeFileBytes` are gone, with `file_bytes.ts` and `node_stream.ts`. `whatsappSourcesFrom` is gone; `whatsappSourcesWith(ctx, host)` takes a module context that lends file streams and no third argument, and `defineWhatsappModule(host)` takes no second argument.
  - `WhatsappCloudClient` and `whatsappNumbers` are no longer replaced by Node versions in `index`.
  - A WhatsApp module served by Node cannot read or send a file from a file argument in this release. The first use fails with `files are served to a module built as a component in this release`.
- 3a51c8b: The package declares `lf.reachesAnyHost`: Meta serves media from links on hosts its documentation does not name, so listen-fire lets the module's requests go to any host over https on port 443, and shows the sentence of why when the module is added. The access token goes to the link Meta's answer names when the link is over https with no user info in it, on any host; it no longer goes only to hosts `lf.reaches` names. A redirect from the link is still refused by name. `downloadMetaMedia` no longer takes `reaches`, and `tokenHosts` is gone.
- df0a04e: WhatsApp through Twilio is removed. The module now reaches WhatsApp one way, through Meta's Cloud API.
  
  ### Breaking
  
  - A WhatsApp connection that went through Twilio stops working. To keep WhatsApp, connect `@lf/whatsapp` again with a Meta access token and the id of the phone number it sends from.
  - A credential that still holds a Twilio account (the field `twilioAccountSid`, when it is not empty) is refused when it is first used. The error names the field, never its value, and says to connect with a Meta access token and phone number id. A field that is present but empty is ignored.
  - The module no longer reads a Twilio webhook (`From`, `Body`, `MessageSid`, `NumMedia`) or a Twilio media address, and it no longer has the `TWILIO` trigger kind. `lf.reaches` no longer names `api.twilio.com`.
  - Through Twilio the credential held an account id and no auth token, so the module could not read media sent through it, and never could.

### Patch Changes

- 58ff394: A WhatsApp message, reaction or typing indicator that fails with an answer that is not a 4xx and not one the module already sends again (a 501, a redirect) now says the write may have been applied, so it is not sent again. Before, it was reported as not applied, which lets the engine send it a second time. A 4xx still says not applied. A media upload is unchanged.
- c46a72c: WhatsApp now sends a read again when it fails. Looking up a media item at Meta, and fetching a media link from Meta, is tried up to four times after a 429, a 5xx other than 501 or a lost connection, waiting as long as `Retry-After` asks (at least 1 second, at most 120) and otherwise a short, growing wait. All the waiting on one request adds up to at most 20 seconds, and a `Retry-After` that does not fit in what is left fails the call at once. Before, a lookup that failed once failed the file. When the tries are spent, the error reads "whatsapp: Meta media 123 could not be described — HTTP 500 after 4 attempts (waited 3.2s)" where it used to read "… could not be described (status 500)." A media link that fails after its tries reads "whatsapp: Meta media 123 could not be fetched — HTTP 500 after 4 attempts", without the signature in the link's query.
  
  A send is never sent again once Meta may have acted on it. A message, a reaction, a typing indicator or a media upload that gets a 5xx or a 408, or whose answer is lost, is sent once, and the error says "the write may have been applied, so it was not sent again". A send Meta answers with success but no message id is reported the same way. A send that Meta refuses with a 429, or that never reached Meta, is tried again. A send Meta refuses with another 4xx (outside the 24 hour window, say) says it was not applied, in the words it always used. Before, any failed send said only that WhatsApp did not accept it, whether or not it had been sent. What changes for you: a send Meta refuses with a 4xx is now reported as "not applied" (`write_not_applied`) and the engine does not send it again; before it was a plain error (`adapter_error`), which the engine treats as retryable. A 401 says Meta refused the access token and names the `@lf/whatsapp` credential to reconnect.
  
  The module no longer uses a Node stream or `FormData` except to hand a download to the engine and to build a media upload, so it is ready to be built as a WebAssembly component once file bytes can move without Node. It stays a Node served module for now.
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

- Claims: `Message`, `Reaction` and `Location` gain `Sender Phone`: the sender's number with its plus (`+447700900123`), a `claim:phone/e164` WhatsApp vouches for. `From` stays the digits it was. The module no longer declares `getActorCandidates` or `extractActor`, and its arrivals carry no `actor`.
- `Sender Phone` is declared `text & Brand<"claim:phone/e164"> | null` (null for a malformed number), so a filter tests it for null before a host function takes it.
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

- acec0bd: A replayed request (`listen-fire listens replay`) reaches a module that checks its own requests with `replayed: true` (adapter protocol 2.6), read by module-kit's `inboundRequest` from the host's call alone, never from a header, the query or the body. `@lf/stripe`, `@lf/webhook`, `@lf/whatsapp` and `@lf/email` skip their signature and timestamp checks for it. A kept request holds only the headers a module names in `inbound.captureHeaders`, never a signature: `@lf/email` names `svix-id` (which tells a Resend notification from a Mailgun post), `@lf/forms` names `content-type`; the others need none (docs/contracts/adapter-protocol.md).
- 1c42d26: WhatsApp is listened to on the edge a record arrives on, each its own record type: `Messages` (`Message`), `Reactions` (`Reaction`, `about` the message it is on) and `Locations` (`Location`), root edges pushed to the connection's door (``listen to wa-[m:Messages WHERE m.From == "447700900001"]-> fire f``). A reaction runs only a listen on `Reactions`, never one on `Messages`. Each is named by its WhatsApp id (Meta's resend of a delivery is the same arrival) and at the time Meta stamped it. WhatsApp cannot list conversations, so a listen narrows to one by the sender's number, `From`. Adapter protocol 2.6. It declares how a 0.12 `listen to wa { events }` becomes a listen on the edge its events arrive on (`listenSettingsBecome`); one naming events of two kinds has no rewrite. `listEventTypes`, the `fires` edges, `subscribableEvents`, `defaultSubscribedEvents`, `triggerAcceptsWhatsappKind` and `whatsappInboundEvents` are gone: `checkInbound` and `preprocessInbound` answer `arrivals`, no events (`whatsappInboundArrivals` is the parse).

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

## 0.12.8

### Patch Changes

- The command is now `listen-fire`, no longer `lf`: every message, hint, description and handbook page that tells someone what to run names `listen-fire` (for example `listen-fire connect s3_files`, `listen-fire credential add --module webhook <name>`). Module names (`@lf/…`), `lf.yaml`, `.lf/` and `LF_*` variables are unchanged.

## 0.12.7

### Patch Changes

- 81e20ed: The manifest's description and trigger expectation say who reaches a listen on either host: where the number is the project's own (`lf`), every message sent to it; on the shared Listen-Fire number, only messages from a phone linked to the user's account. Before, both stated the shared-number rule alone, which is wrong under `lf`.

## 0.12.6

### Patch Changes

- Core imports are peers; first release under per-package versions.

## 0.12.5 and earlier: see the language's CHANGELOG.md at the repository root
