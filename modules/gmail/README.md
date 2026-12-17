# @lf/gmail

Gmail as a module: one mailbox, its messages and labels, the mail you send, reply to and keep as drafts, and a poll for
mail that arrives or is labelled. `listen-fire connect @lf/gmail` takes your Google OAuth client, and
`listen-fire credential add` signs the mailbox in. Sign in under `gmail_drafts` instead of `gmail` to be asked for the
compose scope, which a draft needs.

The module is built as a WebAssembly component (`dist/gmail.wasm`) and reaches `gmail.googleapis.com`, plus the host of
a base URL you give it.

## Signing in

- listen-fire holds the refresh token. The module is handed the current access token with each call and never asks
  Google for one.
- When Google answers a call with 401, the module tells listen-fire the credential was refused. listen-fire asks Google
  for a new access token and makes the call again, a write too, since Google had not acted.
- The token goes only to Gmail's API. A redirect is not followed, and the token is left out of every error text.

## Writes

- A send or a draft that Google refuses with a 4xx (a 400, a 403 for a missing scope, a 404) was not applied.
- Anything else may have been applied: a 408, a 5xx, a redirect, an answer that cannot be read, or a connection lost
  after the request went out. listen-fire does not send that write again.
- A request Google answered with 429, or that never reached Google, is sent again.

## Attachments

The Gmail component does not move attachments yet.

- Reading an attachment out of a message (`File.read` on it, or passing it to another system) fails with
  "The Gmail component does not support attachments yet".
- Attaching a file to a message fails the same way, as a write that was not applied, before anything is sent. This holds
  for a file from another message and for a file a program makes with `File.from`.
- Listing a message's attachments (name, type, size) works.

## Mail written in HTML

A message that has only an HTML body gets its text from a small converter in this module. It sets paragraphs apart by
a blank line, writes headings in capitals, follows a link with its address in square brackets, numbers lists, and wraps
lines at 80 columns, as the `html-to-text` package did. A table is read as running text, and a list inside a list is
not indented.

## Limits

- A walk of `Messages` reads at most 100 messages.
- A message to send is at most 25 MiB.
