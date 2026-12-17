---
"@listen-fire/gmail": minor
---

Gmail now runs as a WebAssembly component. It reaches `gmail.googleapis.com` and the host of a base URL you give it, and nothing else.

Signing in is unchanged for you: listen-fire holds the refresh token and hands the module the current access token. When Google answers a call with 401, the module now tells listen-fire the credential was refused, so listen-fire gets a new access token from Google and makes the call again, a write too. A 403 is still reported as a missing scope or a refused grant.

A write now says whether it was applied. A send or a draft that Google refuses with a 4xx was not applied, including the refusal when the mailbox holds no send or compose scope. A 408, a 5xx, a redirect, an answer that cannot be read and a connection lost after the request went out may have been applied, and listen-fire does not send them again. Requests do not follow a redirect, and the access token is left out of every error text.

The text of a message that has only an HTML body now comes from a converter in the module, because the `html-to-text` package cannot be bundled into a component. It matches the package on paragraphs, line breaks, headings, links, lists, quotations, rules, images, entities and wrapping at 80 columns. A table is read as running text, and a list inside a list is not indented, so the text of such a message can differ from before.

### Breaking

- An attachment can no longer be read out of a Gmail message, and a file can no longer be attached to a message you send. Each fails with "The Gmail component does not support attachments yet", the attachment as an error and the send as a write that was not applied, before anything is sent. A message's list of attachments (name, type, size) still reads.
- `GmailAdapter.resolveFileRef` always refuses, and `GmailAdapter.fetchAttachment` is gone. The Gmail client's `getAttachment` still works.
- `gmailModule` is made by the new `defineGmailModule`, and is a module that declares files (`defineFilesModule`). It no longer reads a file through `readHandedFile`.
- `GmailApiError` has a `writeOutcome` and a `detail`. A send refused for a missing scope is now a `WriteNotAppliedError` rather than a plain `Error`.
- listen-fire loads Gmail only as the component, and its form served by Node is not tested. The `bench` script and `bench/hosted_bench.ts`, which measured the Node form in process, are gone.
- `html-to-text` is no longer a dependency of the module.

### New

- `defineGmailModule`, `GMAIL_ATTACHMENTS_UNSUPPORTED`, `refuseAttachedFile`, `htmlText`, and `outcomeOfStatus`.
