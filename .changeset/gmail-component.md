---
"@listen-fire/gmail": minor
---

Gmail now runs as a WebAssembly component. It reaches `gmail.googleapis.com` and the host of a base URL you give it, and nothing else.

Signing in is unchanged for you: listen-fire holds the refresh token and hands the module the current access token. When Google answers a call with 401, the module now tells listen-fire the credential was refused, so listen-fire gets a new access token from Google and makes the call again, a write too. A 403 is still reported as a missing scope or a refused grant, unless Google's reason says the call went over a rate or a day's quota. That is reported as a rate limit: a read is sent again after a wait, a day's quota is not, and a write is not applied.

A write now says whether it was applied. A send or a draft that Google refuses with a 4xx was not applied, including the refusal when the mailbox holds no send or compose scope. A 408, a 5xx, a redirect, an answer that cannot be read and a connection lost after the request went out may have been applied, and listen-fire does not send them again. Requests do not follow a redirect, and the access token is left out of every error text.

A walk of a mailbox's messages now asks for the next page when Gmail answers a page of fewer than asked for, until it has the walk's limit (or 100 messages with no limit). Before, it stopped after the first page without saying so. A walk with no limit still returns at most 100 messages, the newest first.

The text of a message that has only an HTML body now comes from a converter in the module, because the `html-to-text` package cannot be bundled into a component. It reads the HTML in one pass, so a message built to be slow to read, with tags or comments that never end, takes time in step with its size.

### Breaking

- An entry of `To` or `Cc` that holds more than one address (`"a@b, c@d"` in one entry) is now refused by name before anything is sent. Earlier versions split it and sent to both. Give each address as its own entry in the list.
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
  - A line break or control character (below U+0020, DEL, U+0085, U+2028, U+2029) in the name or content type of a file, or in `To`, `Cc`, `Subject`, the sending mailbox, `In-Reply-To` or `References`, is refused by the field's name before any file is read, and the value is not printed. An entry of `To` or `Cc` must be one address (`name <a@b>` or `a@b`; a comma or an @ inside a quoted name is fine), and a reply's references must be message ids in angle brackets. A file name over 200 bytes is refused. Every check comes before the first file is read.
  - A name that is a path goes out as its last segment (`attachment` when nothing, dots or blanks are left), a `"` or `\` in a name is escaped, and a content type that is not a `type/subtype`, or is `multipart/` or `message/`, goes out as `application/octet-stream`. A `text/` type keeps its charset, and a file made from text says `charset=utf-8`. A name with a character outside ASCII goes out as RFC 2231 (`filename*=UTF-8''…`) with a plain `_` for each such character beside it, so the headers a file adds are all 7 bit.
  - An attachment is stored only when its bytes are base64 read exactly and their count is the size Gmail gives (in its answer, and in the message's list of parts); otherwise it fails by name, with both numbers. An answer with no bytes is stored as an empty file only when the size is 0.
  - The host gives the module 1 GiB of memory a call. An attachment of 100 MiB (the most `max_attachment_bytes` allows) is read within it, and a message carrying 18,200,000 bytes of files (almost the most a 25 MB message holds) is sent within it. A message is put together from pieces and written out once, and files whose encoded size is past 25,000,000 bytes are refused before they are encoded.
  - A file or message past a limit, an attachment Gmail no longer has (404), and a file held only as a web address fail by name, before anything is sent or stored. Nothing is cut short.
