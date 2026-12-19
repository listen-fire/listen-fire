---
"@listen-fire/gmail": minor
---

Gmail now runs as a WebAssembly component. It reaches `gmail.googleapis.com` and the host of a base URL you give it, and nothing else.

Signing in is unchanged for you: listen-fire holds the refresh token and hands the module the current access token. When Google answers a call with 401, the module now tells listen-fire the credential was refused, so listen-fire gets a new access token from Google and makes the call again, a write too. A 403 is still reported as a missing scope or a refused grant, unless Google's reason says the call went over a rate or a day's quota. That is reported as a rate limit: a read is sent again after a wait, a day's quota is not, and a write is not applied.

A write now says whether it was applied. A send or a draft that Google refuses with a 4xx was not applied, including the refusal when the mailbox holds no send or compose scope. A 408, a 5xx, a redirect, an answer that cannot be read and a connection lost after the request went out may have been applied, and listen-fire does not send them again. Requests do not follow a redirect, and the access token is left out of every error text.

A walk of a mailbox's messages now asks for the next page when Gmail answers a page of fewer than asked for, until it has the walk's limit (or 100 messages with no limit). Before, it stopped after the first page without saying so. A walk with no limit still returns at most 100 messages, the newest first.

The text of a message that has only an HTML body now comes from a converter in the module, because the `html-to-text` package cannot be bundled into a component. It reads the HTML in one pass, so a message built to be slow to read, with tags or comments that never end, takes time in step with its size.

### Breaking

- A walk of a mailbox's messages that has read 20 pages, still has a token and holds fewer messages than it asked for now fails, saying how many pages it read and how many messages it found. Before, it returned the messages it had found.
- The text of a message that has only an HTML body can differ from before, because a new converter makes it. It was recorded against `html-to-text` on 54 inputs a mail client sends, and it matches that package on each except these:
  - Only the 252 character names of HTML 4 (and `&apos;`) decode, each with its closing `;`. `&check;`, a name with no `;` such as `&amp`, and a number that is not a character such as `&#xD800;` stay as written. The package decodes the names of HTML 5 and turns such a number into U+FFFD.
  - Quotations more than 16 deep and lists more than 16 deep read as part of the one around them, and so do blocks past 2,000 open at once. The package nests them all.
  - An HTML body longer than 16 MiB is read to 16 MiB, and a body whose text would pass 16 MiB (counting the quote and list prefixes each line gains) is read only until it does; either way the text ends with a line saying the rest is not shown. The package cut it without a word in the text.
  - Compared with the first converter this module had: a list inside a list is indented, a head with no end no longer swallows the body, `<h4>` to `<h6>` sit two lines from what is above them, and a quotation keeps its `> ` on the blank lines inside it.

- An attachment can no longer be read out of a Gmail message, and a file can no longer be attached to a message you send. Each fails with "The Gmail component does not support attachments yet", the attachment as an error and the send as a write that was not applied, before anything is sent. A message's list of attachments (name, type, size) still reads.
- `GmailAdapter.resolveFileRef` always refuses, and `GmailAdapter.fetchAttachment` is gone. The Gmail client's `getAttachment` still works.
- `gmailModule` is made by the new `defineGmailModule`, and is a module that declares files (`defineFilesModule`). It no longer reads a file through `readHandedFile`.
- `GmailApiError` has a `writeOutcome` and a `detail`, and a new `failure` named `rate_limited`. A send refused for a missing scope is now a `WriteNotAppliedError` rather than a plain `Error`.
- listen-fire loads Gmail only as the component, and its form served by Node is not tested. The `bench` script and `bench/hosted_bench.ts`, which measured the Node form in process, are gone.
- A walk of a mailbox's messages with a `LIMIT` above 100 is refused before any request, saying that Gmail returns at most 100 messages in one walk and to ask for 100 or fewer or narrow the search. Before, it returned 100 without saying so.
- `html-to-text` is no longer a dependency of the module's code. It stays a development dependency, used only to record the corpus the converter's tests compare against.

### New

- `defineGmailModule`, `GMAIL_ATTACHMENTS_UNSUPPORTED`, `refuseAttachedFile`, `htmlText`, and `outcomeOfStatus`.
