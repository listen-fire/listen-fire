# @lf/gmail

Gmail as a module: one mailbox, its messages and labels, the mail you send, reply to and keep as drafts, and a poll for
mail that arrives or is labelled. `listen-fire connect @lf/gmail` takes your Google OAuth client, and
`listen-fire credential add` signs the mailbox in. Sign in under `gmail_drafts` instead of `gmail` to be asked for the
compose scope, which a draft needs. Install it first with `listen-fire add @lf/gmail`.

The sign in fills in the credential's fields: `mailbox` (the address), `method`, `granted_scopes` (the scopes Google granted), and the send and compose tokens with their refusal texts when the host holds them separately.

The module is built as a WebAssembly component (`dist/gmail.wasm`) and reaches `gmail.googleapis.com`, plus the host of
a base URL you give it.

## A first program

```
mail = connect `@lf/gmail` using my_gmail
latest = mail-[m:Messages WHERE m.Subject == "Invoice" ORDER BY m.Date DESC LIMIT 5]->
```

The walk reads the five newest messages whose subject is `Invoice`.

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

A message that has only an HTML body gets its text from a converter in this module. It sets paragraphs apart by a blank
line, writes headings in capitals, follows a link with its address in square brackets, numbers lists and indents a list
inside a list, puts `> ` before each line of a quotation, and wraps lines at 80 columns. A table is read as running
text. It reads the HTML in one pass, so a message with tags that never end costs time in step with its size, and it reads
at most 16 MiB of it, ending the text with a line that says the rest is not shown.

It matches what the `html-to-text` package made for the mail it was recorded against (`__test__/fixtures`), except that
only the character names of HTML 4 decode (a name from HTML 5, or one with no `;`, stays as written), and a quotation or
a list more than 16 deep reads as part of the one around it.

## Limits

- A walk of `Messages` reads at most 100 messages, the newest first. When the mailbox holds more and the program's `LIMIT` was not reached, the walk fails (`MOVENG_WALK_CUT`) instead of ending short. Add a `LIMIT`, narrow the `WHERE`, or raise the ceiling with the `search_ceiling` setting (a whole number from 1 to 500).
- A `LIMIT` above the ceiling is refused before any request, with the ceiling in the message; ask for the ceiling or fewer, or narrow the search.
- Gmail may answer in pages smaller than asked for; the walk follows each page's token. A walk that has read 20 pages, still has a token and holds fewer messages than it asked for fails, saying how many pages and messages. The `search_pages` setting (a whole number of at least 1) changes the 20.
- When Gmail has dropped its change marker (after about a week with no poll), a poll of `Messages` reads every message since the last look, 100 to a page, and delivers all of them. It reads at most 50 pages (5,000 messages) and then fails the poll, naming the pages read and the `resync_pages` setting (a whole number of at least 1) that raises it. A failed poll leaves the listen's place where it was, so the next poll starts again from the same time and no message is skipped. Reading 10,000 messages this way takes 100 list requests, then one request for each message (10,000), and needs `resync_pages` of 100.
- A listen with a `Query` finds which new messages the query admits by reading the listen's own search, newest first, for at most 5 pages of 100 (the `narrow_pages` setting, a whole number of at least 1). A new message not among those pages and with more pages unread is asked about by itself: one request for the message and one search for its Message-ID. A message with no Message-ID to ask about fails the poll, naming `narrow_pages`. A message the search does not admit yet is checked again on later polls for 15 minutes (900 seconds), then counts as excluded; the `pending_grace_seconds` setting (a whole number of at least 1) changes the 900.
- A setting that is not a whole number in its range fails the call, naming the setting and the value; it never falls back to the default.
- A message to send is at most 25 MiB.

## Testing the module

`listen-fire modules test .`, run in this folder, runs the programs in `kit-writes/` against a fake Gmail.
