# @listen-fire/gmail

## 0.16.1

### Patch Changes

- 1e0e8be: `engines.node` is `>=24.20.0`: Node above 24 is admitted.

## 0.16.0

### Minor Changes

- cfeeabe: The most characters of text made from an email that has only an HTML body is now the setting `body_text_characters` in Gmail, Mailgun and Resend (1 to 67,108,864, default 16,777,216, as before). Give it at connect with `--setting`. A value that is not a whole number in that range fails by name.
  
  When an email's text is longer than the setting, its `Body` ends with a line that says so and names the setting. The line used to say "it is longer than 16 MiB."; it now says how many characters the text was cut at and which setting sets that.
  
  ### Breaking
  
  - A program that matched the old closing line of a cut `Body` (`it is longer than 16 MiB.]`) no longer matches it.
  - `emailArrival` (Mailgun and Resend) takes an options object (`{ identityOf, bodyTextCharacters }`) where it took the identity as its second argument. `htmlText` takes `{ cap }` as an optional second argument, and `decodeGmailMessage` takes `{ bodyTextCharacters }`.
  - `MailgunInboundSources` and `ResendInboundSources` each gain `bodyTextCharacters()`.
- 496fbe6: Gmail now runs as a WebAssembly component. It reaches `gmail.googleapis.com` and the host of a base URL you give it, and nothing else.
  
  Signing in is unchanged for you: listen-fire holds the refresh token and hands the module the current access token. When Google answers a call with 401, the module now tells listen-fire the credential was refused, so listen-fire gets a new access token from Google and makes the call again, a write too. A 403 is still reported as a missing scope or a refused grant, unless Google's reason says the call went over a rate or a day's quota. That is reported as a rate limit: a read is sent again after a wait, a day's quota is not, and a write is not applied.
  
  A write now says whether it was applied. A send or a draft that Google refuses with a 4xx was not applied, including the refusal when the mailbox holds no send or compose scope. A 408, a 5xx, a redirect, an answer that cannot be read and a connection lost after the request went out may have been applied, and listen-fire does not send them again. Requests do not follow a redirect, and the access token is left out of every error text.
  
  A walk of a mailbox's messages now asks for the next page when Gmail answers a page of fewer than asked for, until it has the walk's limit (or 100 messages with no limit). Before, it stopped after the first page without saying so. A walk with no limit still returns at most 100 messages, the newest first.
  
  The text of a message that has only an HTML body now comes from a converter in the module, because the `html-to-text` package cannot be bundled into a component. It reads the HTML in one pass, so a message built to be slow to read, with tags or comments that never end, takes time in step with its size.
  
  ### Breaking
  
  - An entry of `To` or `Cc`, the sending mailbox, and each address of the `From` a reply answers must now be one address in one of these forms: `a@b.example`, `<a@b.example>`, `Name <a@b.example>` (the name holds none of `" < > , ; : ( ) \ @`, or is the address itself), `"Any Name" <a@b.example>` (one quoted name, nothing beside it) or `a@b.example (Name)`. Anything else is refused before anything is sent, naming the field and the entry's place in the list and saying why, without printing the entry. Earlier versions split an entry that held two addresses and sent to both, and sent other forms as they were written. Newly refused, among others: `"a@b, c@d"` in one entry, `Bob: <a@b>`, `"Smith, John" Jr <a@b>`, a group (`friends: a@b, c@d;`), text after the address, a comment holding an `@` or a quote, a local part in quotes or holding `%` or `!`, a domain in brackets or ending in a dot, and an address with a character outside ASCII. To fix one: give each address as its own entry, put the name in one pair of quotes, or, on a reply, set `To`.
  - A name in an entry of `To` or `Cc`, the sending mailbox or the `From` a reply answers is now refused, by field and place, when it would not read as one address to a mail program that decodes encoded words first or that does not read `\"` inside quotes: a name holding a `"`, a `\` or an `@` (`"Rita \"R\" Okoye" <a@b>`, `"rita@home" <a@b>`); a name holding `=?` (an encoded word in quotes, in a charset other than UTF-8 or US-ASCII, or not well formed); a name with a character outside ASCII that holds `<` or `>` (`"Müller, Hans" <a@b>` is still sent); and a name holding a full width or small form of `@`, `<` or `>` (`＠ ﹫ ＜ ＞ ﹤ ﹥`: a mail program that folds them to plain characters would read a second address), and a name holding a C1 control, a direction mark, override or isolate, a zero width character or a byte order mark. So is an address whose local part holds `=?` or `?=` (there is no other way to write it, so this module cannot send to that address) or is over 64 characters, or whose domain has a label over 63 characters or starting or ending with a hyphen. To fix one: send the address alone, or the name without those characters. A name that is the address itself in any letter case now goes out as the address alone.
  - A reply is refused when an id of the message it answers holds anything but letters, digits, `.`, `@`, `[`, `]` and ``!#$%&'*+/=?^_`{|}~-`` inside its angle brackets (a quote, a parenthesis or a comma, for example).
  - A `"` or `\` in a file name now goes out as `_` rather than escaped.
  - A name of ASCII characters is now always written in quotes (`"Rita Okoye" <rita@acme.example>`); mail programs show the same name. Each address is written from the name and address read out of the entry, never copied from it.
  - A reply is refused when the message it answers has a `Message-Id` or `References` that is not message ids in angle brackets separated by spaces (`Gmail: "In-Reply-To" holds something other than message ids in angle brackets separated by spaces, such as <id@host>. Nothing was sent.`, or `"References"`). Earlier versions sent it. Such a message cannot be answered as a reply; send a new message to its sender instead.
  - A tab in a `Subject` goes out as one space; a line break or any other control character in it is refused.
  - A walk of a mailbox's messages that has read 20 pages, still has a token and holds fewer messages than it asked for now fails, saying how many pages it read and how many messages it found. Before, it returned the messages it had found.
  - The text of a message that has only an HTML body can differ from before, because a new converter makes it. It was recorded against `html-to-text` on 54 inputs a mail client sends, and it matches that package on each except these:
    - Only the 252 character names of HTML 4 (and `&apos;`) decode, each with its closing `;`. `&check;`, a name with no `;` such as `&amp`, and a number that is not a character such as `&#xD800;` stay as written. The package decodes the names of HTML 5 and turns such a number into U+FFFD.
    - Quotations more than 16 deep and lists more than 16 deep read as part of the one around them, and so do blocks past 2,000 open at once. The package nests them all.
    - An HTML body longer than 16 MiB is read to 16 MiB, and a body whose text would pass 16 MiB (counting the quote and list prefixes each line gains) is read only until it does; either way the text ends with a line saying the rest is not shown. The package cut it without a word in the text.
    - Compared with the first converter this module had: a list inside a list is indented, a head with no end no longer swallows the body, `<h4>` to `<h6>` sit two lines from what is above them, and a quotation keeps its `> ` on the blank lines inside it.
  
  - `GmailAdapter.fetchAttachment` is gone: an attachment's bytes are read into listen-fire's file store through `resolveFileRef`, and the client's `getAttachment` takes the most bytes it may decode (`maxBytes`).
  - `gmailModule` is made by the new `defineGmailModule`, and is a module that declares files (`defineFilesModule`). It no longer reads a file through `readHandedFile`.
  - `GmailApiError` has a `writeOutcome` and a `detail`, and a new `failure` named `rate_limited`. A send refused for a missing scope is now a `WriteNotAppliedError` rather than a plain `Error`.
  - listen-fire loads Gmail only as the component, and its form served by Node is not tested. The `bench` script and `bench/hosted_bench.ts`, which measured the Node form in process, are gone.
  - A walk of a mailbox's messages with a `LIMIT` above 100 is refused before any request, saying that Gmail returns at most 100 messages in one walk and to ask for 100 or fewer or narrow the search. Before, it returned 100 without saying so.
  - `html-to-text` is no longer a dependency of the module's code. It stays a development dependency, used only to record the corpus the converter's tests compare against.
  
  ### New
  
  - `defineGmailModule`, `htmlText`, and `outcomeOfStatus`.
  - An attachment is read out of a Gmail message into listen-fire's file store (`File.read` on it, or passing it to another system), and a file listen-fire holds is attached to a message or a draft you send (`Files`, one or a list). Gmail answers an attachment as text inside JSON and the message goes as one request, so each is held whole in the module and has a limit, each a setting:
    - `max_attachment_bytes`: one attachment read out of a message, 1 to 104,857,600, default 26,214,400 (25 MiB, a little past Google's 25 MB limit for a message).
    - `max_attached_bytes`: the files attached to one message or draft together, 1 to 25,000,000, default 17,825,792 (17 MiB, about what a 25 MB message holds once the files are base64 encoded).
    - A message of more than 25,000,000 bytes (Google's 25 MB), counted on the message as it is sent with its files base64 encoded, is refused whatever the settings say.
    - A line break or control character (below U+0020, DEL, U+0085, U+2028, U+2029) in the name or content type of a file, or in `To`, `Cc`, `Subject`, the sending mailbox, `In-Reply-To` or `References`, is refused by the field's name before any file is read, and the value is not printed. An entry of `To` or `Cc` must be one address (`a@b`, `<a@b>`, `Name <a@b>`, `"Any Name" <a@b>` or `a@b (Name)`; a comma is fine inside one pair of quotes that holds the whole name), and a reply's references must be message ids in angle brackets. A file name over 200 bytes is refused. Every check comes before the first file is read.
    - A name that is a path goes out as its last segment (`attachment` when nothing, dots or blanks are left), a `"` or `\` in a name goes out as `_`, and a content type that is not a `type/subtype`, or is `multipart/` or `message/`, goes out as `application/octet-stream`. A `text/` type keeps its charset, and a file made from text says `charset=utf-8`. A name with a character outside ASCII goes out as RFC 2231 (`filename*=UTF-8''…`) with a plain `_` for each such character beside it, so the headers a file adds are all 7 bit.
    - An attachment is stored only when its bytes are base64 read exactly and their count is the size Gmail gives (in its answer, and in the message's list of parts); otherwise it fails by name, with both numbers. An answer with no bytes is stored as an empty file only when the size is 0.
    - The host gives the module 1 GiB of memory a call. An attachment of 100 MiB (the most `max_attachment_bytes` allows) is read within it, and a message carrying 18,200,000 bytes of files (almost the most a 25 MB message holds) is sent within it. A message is put together from pieces and written out once, and bodies and files whose encoded size is past 25,000,000 bytes are refused before they are encoded.
    - A file or message past a limit, an attachment Gmail no longer has (404), and a file held only as a web address fail by name, before anything is sent or stored. Nothing is cut short.
- 3819847: A listen with a `Query` looked for each new message in the first 5 pages (500 results) of its own search, and a message it did not find there was dropped as excluded 15 minutes later, even when the search was only longer than 5 pages. A message the first pages do not show, with more pages unread, is now asked about by itself (a search for its Message-ID, or for the second Gmail received it when it has none), so a message is dropped only when the search really excludes it or it has been deleted. The two numbers are now settings: `narrow_pages` (default 5) and `pending_grace_seconds` (default 900, from 300 to 86,400). Give them at connect with `--setting`.
  
  ### Breaking
  
  - A listen on a broad query now makes two more requests for each new message the first 5 pages do not show. A message that used to be dropped for lying past the first 500 results is now delivered.
- 99df679: A listen on `Messages` could lose a message in four ways. Each is fixed, within the limit its item states:
  
  - A poll that took 100 messages and left the rest moved its "last looked" time on. If Gmail then dropped its change marker, the search from that time never asked for the messages left behind. The time now moves only when a poll took everything.
  - After Gmail dropped its change marker, a message that arrived just before and was not yet in Gmail's search was missed for good. The search now starts 15 minutes before the last look, and for 15 minutes after, each poll searches the half hour around that moment again. The new setting `resync_overlap_seconds` (default 900, from 300 to 86,400) sets both. A message Gmail's search takes longer than `resync_overlap_seconds` to show, arriving just before Gmail drops the marker, can still be missed.
  - A message removed while that search paged could make another fall between two pages. A search longer than one page is now read again until one reading holds every message of the one before. A message removed and put back between two readings can still let another fall between pages.
  - When two messages share a Message-ID, the one the listen asked about could be dropped after 15 minutes. Every message with that Message-ID is now read.
  
  A message can now reach a poll twice. It starts one run: the listen drops a repeat by the message's id.
  
  A message with no Message-ID no longer fails every poll; it is asked about by the second Gmail received it. At the end of `pending_grace_seconds`, a message the listen's query has not shown is decided once and the host's log says what was decided. One Gmail's search still does not show at all is delivered, with a warning naming it.
  
  ### Breaking
  
  - A message Gmail's search still does not show at the end of `pending_grace_seconds` is now delivered, where it was dropped. A run can start for a message the listen's query would have excluded; the host's log names it.
  - `pending_grace_seconds` under 300 or over 86,400 is now refused, naming the setting.
  - After Gmail drops its change marker, a poll reads a search longer than one page at least twice, and `resync_pages` counts every page read. Its default is now 100.
  - A message Gmail answers "not found" for when a poll fetches it is asked for again by later polls until `pending_grace_seconds` has passed, then it is not delivered and the host's log names it. It used to fail every poll.
- 248f7eb: Two more numbers of the Gmail poll are settings, with today's number as the default: `poll_batch` (100 changes one poll delivers, the rest arriving on the next poll) and `resync_hours` (24 hours back a resync reaches when its checkpoint holds no last seen time). A value outside its range fails by the setting's name. Give them at connect with `--setting`.
- 1cae82d: When Gmail dropped its change marker, a poll of `Messages` read the first 100 messages since the last look and then moved on, so every message past 100 was never delivered. It now reads every page of that search and delivers all of them. It fails the poll, naming the pages read and the new setting `resync_pages` (default 100 pages: two readings of 5,000 messages), when there are more; the listen's place does not move on a failed poll, so the next poll starts from the same time. A page token Gmail gives twice fails the poll too. Give the setting at connect with `--setting`.
  
  ### Breaking
  
  - A program whose listen resynced and relied on the first 100 messages now gets every message Gmail's search shows since the last look, or a failed poll. Raise `resync_pages` for a mailbox that gains more than 5,000 messages between polls.
- 32585ba: A walk of `Messages` reads Gmail a page at a time, and when it stops at the module's ceiling of 100 messages with more in the mailbox, it says so. The run fails with `MOVENG_WALK_CUT` unless the program's `LIMIT` was reached. Before, the walk ended at 100 with no word. The `Messages` edge declares its ceiling, so `listen-fire check` warns a walk with no `LIMIT` (`MOV_WALK_CEILING`).
  
  Two optional settings, given at connect (`--setting`): `search_ceiling`, the most messages one walk reads (a whole number from 1 to 500, default 100), and `search_pages`, the most pages of Gmail's list one walk may read (a whole number of at least 1, default 20). A value that cannot be read fails the call, naming the setting and the value; it is not replaced by the default.
  
  ### Breaking
  
  - A walk of `Messages` over a mailbox of more than 100 messages with no `LIMIT`, or a `LIMIT` it did not reach, now fails. Add a `LIMIT`, narrow the `WHERE`, or raise `search_ceiling`.
  - A walk asks for the labels of the mailbox once per Gmail page it reads, where it asked once per walk.
- a4ef91e: The Gmail module no longer uses `googleapis`, Node's `Buffer` or `node:crypto`, and it depends on no other module. Each of its nine calls is a plain request to Gmail's REST paths through the host's fetch. Messages and attachments are bytes (`Uint8Array`), encoded by the module's own base64. A program does not change: the message Gmail is handed is the same text, byte for byte. Every id and page token in a request is encoded. Gmail keeps its own copy of Google's sign in constants, where it read them from another module's package.
  
  - A base URL override (the dev loop's fake) is now used whole, path included. It used to keep only its origin.
  - A message past 25 MiB (the module's limit for one message) is refused by name before anything is sent, for a send and for a draft. The whole message still goes as one `raw` field.
  - Requests no longer carry the `x-goog-api-client` header or the user agent of Google's library.
  
  Retries now follow module-kit's `retryingFetch`. What changed, against `googleapis`:
  
  - A read is tried 4 times in all, as before. The waits were 0.1, 0.5 and 1.5 seconds. They are now at most 0.5, 1 and 2 seconds, and all the waiting on one request adds up to at most 20 seconds.
  - A 429 or a 503 now waits the `Retry-After` Google states. It used to wait 0.1 seconds. A wait that does not fit in what is left of the 20 seconds fails the call at once.
  - A 408 and a 501 are no longer tried again.
  - A read whose connection was lost is tried 4 times in all, where it was 3.
  - When the tries are spent, the error says the status, the tries and the wait, and what Google answered up to 300 characters, where it said Google's error message alone: `Gmail users.getProfile failed (other 503): HTTP 503 after 4 attempts (waited 3.5s): …`.
  - A send or a draft was never tried again. It is now tried again after a 429, or when the connection was never made.
  - A send or a draft answered with a server error, or whose connection was lost after it was sent, now fails with the error that says it may have been applied (`write_may_have_applied`), where it failed as a plain Gmail error. A send or a draft that Google refused with a 429 on every try fails saying it was not applied.
  - A failed answer's body is waited for at most 2 seconds.

### Patch Changes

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

## 0.14.0

### Minor Changes

- ad753ed: A message has three read only fields that hold addresses alone, in lower case: `From Address` (text), `To Addresses` and `Cc Addresses` (lists of text). They exist because `To`, `Cc` and `From` hold each header entry as written, so `List.includes(m.To, "rita@acme.com")` misses a recipient written `"Rita" <rita@acme.com>`. Write ``m.`From Address` == "rita@acme.com"`` or ``List.includes(m.`To Addresses`, "rita@acme.com")`` with the address in lower case.
  
  In a walk they reach Gmail as `from:`, `to:` and `cc:` searches. Those searches find more than the test keeps (`to:` also finds a message with the address on another recipient header), so a walk with one of them and a `LIMIT` reads up to 100 messages and the engine keeps the first ones that pass. A listen filtered by an address polls as any other listen does, and fires only for a message whose address matches.

### Patch Changes

- d7e16ca: A walk of a message's attachments with a `WHERE` and a `LIMIT` no longer cuts to the limit before the test. `m-[a:Attachments WHERE a.Name == "b.pdf" LIMIT 1]->` now finds `b.pdf` when `a.pdf` comes first.
- 939004e: `"INBOX" IN m.Labels` (a literal tested against a list field) is sent to Gmail as the same search `m.Labels == "INBOX"` sent, instead of reading the whole mailbox and filtering in the engine.
  
  The catalog names `List.includes(m.Labels, "INBOX")` where it named the retired `CONTAINS`.
  
  `To` and `Cc` reach Gmail as a `to:` or `cc:` search only for membership (`List.includes(m.To, "rita@acme.com")`, or an older core's `"rita@acme.com" IN m.To`), and a recipient written with its name (`"Rita" <rita@acme.com>`) is searched by its address. `==`, a field `IN` a list, and a value with no address are left to the engine. Before, every op sent the same term, and a recipient with its name became a search Gmail could not read, which could leave out mail the WHERE holds of. Both fields now declare only `contains`.
- cf351e0: A walk that orders a text field (`m.Subject > "M"`, and `>=`, `<`, `<=` on `Subject`, `From` and `Labels`) no longer sends Gmail a word search for it. The search for the word M missed every subject after M that does not hold the word; the engine now applies the test to every message the rest of the WHERE finds.
- a77b0ab: An edge that always holds one record says so (`neverEmpty: true` beside `cardinality: 'one'`): GitHub's repository of a notification, pull request or issue, Evertrace's signal and list of a list entry, Gmail's message of a labeling and Stripe's subject of a change event. A program reads each with the plain `.Field`, and `listen-fire` 0.17 fails the run if the module ever answers none.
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

## 0.13.3

### Patch Changes

- Updated dependencies [5bc85fb]
  - @listen-fire/google-sheets@0.13.0

## 0.13.2

### Patch Changes

- 134ef2f: The core peer floor is now `>=0.13.0`. The handbook section's text is written for the 0.13 catalog, which a 0.12 core cannot read, so the range admitted a core its examples cannot be checked against.

## 0.13.1

### Patch Changes

- 3bbff43: A field that declares `changedIn` may also declare `unchangedValues`, the values that mean what they always did. A check for an upgrade does not warn (`MOV_FIELD_MEANING_CHANGED`) where a program compares the field only with literals among them (`==`, `!=`, `CONTAINS`, `IN`); the checker compares the literal with the list and reads nothing into its spelling. Gmail declares its own labels (`INBOX`, `UNREAD`, `STARRED`, `IMPORTANT`, `SENT`, `DRAFT`, `SPAM`, `TRASH`, `CHAT`, the five `CATEGORY_` tabs) for `Labels`, so a 0.12 listen on `INBOX` upgrades and moves the pin without `--all`, while one on a custom label's id still holds it.
- Updated dependencies [4516899]
- Updated dependencies [4bb86df]
- Updated dependencies [c7004f6]
  - @listen-fire/module-kit@0.14.0

## 0.13.0

### Minor Changes

- 1fc6a0a: Gmail listens on two edges, polled every minute (lf.yaml `pollEvery` overrides it for a connection). `Messages`, readable and listenable, hears each message added to the mailbox: `listen to mail-[m:Messages WHERE m.Labels CONTAINS "INBOX" AND m.Query == "from:acme"]-> fire f`. Sent mail and drafts are added too, so a listen says which labels it means. `Query` is a new field, an owned `GmailQuery` compared with `==` only: Gmail's search written as in its search box, applied at Gmail; read, it is the search a message was found by. `Labelings`, listenable only, hears each label added to a message already in the mailbox, landing a `Labeling` with its `Label`, `Label Type` (`user`, `system`) and the message's fields, and a `Message` edge to the message; `l.Label == "Deals"` takes a user label by its name. A label removed and added again is a second labeling. `Labels` takes `containsAny`: `m.Labels CONTAINS "Deals" OR m.Labels CONTAINS "Hiring"` hears mail carrying either, each user label by its name. The module applies the whole taken filter itself (`takenApplied`), names user labels as a person sees them, and carries `occurredAt` and, for a labeling, `about` its message. It declares how a 0.12 `listen to mail { query, labels, events }` becomes these (`listenSettingsBecome`, `events: ["label_added"]` choosing `Labelings`) and no longer declares `subscribableEvents`, `listenConfig`, a `fires` edge, event types or `Added Label`. `Labels` holds label names on every path, a walk and an arrival alike: a user label as the mailbox calls it (`Deals`), Gmail's own in capitals (`INBOX`), so a walk's `m.Labels CONTAINS "Deals"` is judged by the name its search is given. A labeling's `Label` is the label's name likewise, so `l.Label == "Deals"` compares what the arrival carries. Adapter protocol 2.6.

### Patch Changes

- 16e3776: A module's `poll` takes an edge's input alone (`PollEdgeInput`) and answers its arrivals (`PollEdgeAnswer`); `PollInput` and `PollAnswer` are gone from the kit, and a 0.12 settings poll's input reaches no module. Dealroom, Evertrace, GitHub, Gmail, Granola and System no longer refuse that input themselves. The in-process `Adapter.ensureEventSubscription` takes an edge's subscription; removing and refreshing one still take a 0.12 settings listen's webhook, so a host can remove it.
- c4af6cc: `listen-fire upgrade` never applies a rewrite that hears otherwise than the 0.12 listen did, unasked. Affinity: a listen naming `organization.updated` (or a person's or an opportunity's) is told that `Kind == "updated"` also hears each field value set or cleared on the record, which 0.12 heard only as field_value events, with the remedy `AND c.Field == null`, and is rewritten only under `--all`. Slack: a `message` or `app_mention` listen heard thread replies too, which now arrive on their root message's `Replies`, so it has no rewrite and is told to write one listen for each edge; a `reaction_added` listen is still rewritten onto `Reactions`. GitHub: `participating: false` heard every thread in 0.12, so it now compares nothing (`participating: true` is still `n.Participating == true`). Gmail: a `label_added` listen is told that a label removed and added again now runs it again, and is rewritten only under `--all`; and a 0.12 program reading `Labels` is warned on the upgrade (`MOV_FIELD_MEANING_CHANGED`) that it holds label names where it held ids.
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

## 0.12.10

### Patch Changes

- The command is now `listen-fire`, no longer `lf`: every message, hint, description and handbook page that tells someone what to run names `listen-fire` (for example `listen-fire connect s3_files`, `listen-fire credential add --module webhook <name>`). Module names (`@lf/…`), `lf.yaml`, `.lf/` and `LF_*` variables are unchanged.

## 0.12.9

### Patch Changes

- 254d98e: The handbook text says "listen for both" where it said "ask for both" (the assembled handbook keeps the word "ask" for approvals).

## 0.12.8

### Patch Changes

- a3c0ead: Gmail keeps drafts, and fires when a label is added to a message.
  
  - Drafts: `write mail-[:Drafts]-> { To: [...], Subject: "...", Body: "..." }` keeps a new message unsent; `write msg-[:Drafts]-> { Body: "..." }` keeps a reply unsent, threaded as a reply is. A draft takes the fields a send does (`Files` included) and needs none of them. The write hands back the Draft's `Id`, `Message Id` and `Thread Id`.
  - Drafts are opt-in at sign-in: the module declares a second credential, `gmail_drafts`, the only one that asks for Gmail's compose scope (`lf credential add --module gmail <name> --credential gmail_drafts`). A mailbox signed in under `gmail` refuses a draft, naming the scope and how to sign in again; reads and sends are unaffected. A host that asks for its own scopes says so in `granted_scopes`; a delegated host hands a `compose_access_token`.
  - With two credentials declared, `lf credential add --module gmail` now needs `--credential gmail` (or `gmail_drafts`).
  - `label_added`: `listen to gmail { events: ["label_added"], labels: ["Label_12"] } fire f` fires once per message and label when one of the listen's labels is added to a message already in the mailbox, delivering the message with `Added Label` set. It reads the same Gmail history as arrivals, under the same checkpoint. After Gmail forgets the checkpoint (about a quiet week), the label additions in the gap are skipped, never delivered late. A listen without `events` still receives arrivals only.
  - The fake Gmail answers `drafts.create`, `drafts.list` and `messages.modify`, reports `labelsAdded` history (honouring `historyTypes`), and lists drafts in `/fake-gmail/state`.
  - `label_added` with no `labels` counts the mailbox's own (user) labels only, never Gmail's system labels (INBOX, UNREAD, STARRED, IMPORTANT, SENT, DRAFT, SPAM, TRASH, CHAT, CATEGORY_*). Arrival listens keep their INBOX default.
  - A listen's `labels` take a user label by its name as well as its id (looked up once per poll); a label the mailbox does not have fails the poll, naming the labels it has. The fake Gmail answers `labels.list` and `labels.create`, and its search matches a user label by name.
  - A sent message's and a reply's write handle now carries the catalog's field names (`Message Id`, `Thread Id`, `From`, `To`, `Cc`, `Subject`), as a draft's does, so a program reads them off the handle.

## 0.12.7

### Patch Changes

- 7cd7476: Each poll event is labelled with its kind, `eventType` `message_received` (adapter protocol 2.3). Its stated protocol minor is unchanged: an older host routes a labelled event correctly.

## 0.12.6

### Patch Changes

- Core imports are peers; first release under per-package versions.

## 0.12.5 and earlier: see the language's CHANGELOG.md at the repository root
