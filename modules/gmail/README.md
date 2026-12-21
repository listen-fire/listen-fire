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

The module is built as a WebAssembly component and declares `files`, so listen-fire lends each call a way to read and store a file's bytes.

Say a supplier emails you an invoice as a PDF, and you want it forwarded to your accountant. A program reads the attachment and sends it on:

```
pdf = first(msg-[a:Attachments]->)
write mail-[:Messages]-> { To: ["accounts@example.com"], Subject: "Invoice", Body: "Attached.", Files: pdf.File }
```

- **Read an attachment.** `File.read` on an attachment's `File`, or passing it to another system, fetches it from Gmail and stores it. Listing a message's attachments (name, type, size) needs no request for the bytes.
- **Attach a file.** A file listen-fire holds (from another system, from another message, or made with `File.from`) goes on a message or a draft as `Files`, one file or a list. The message is built in the module and sent in the one request Gmail's `messages.send` takes, with the message base64url encoded in `raw`.
- **Whole in memory.** Gmail answers an attachment as text inside a JSON answer, and a message goes as one request, so each is held whole while it is read or sent. This is why each has a limit. The host gives the module 1 GiB of memory a call. An attachment of 100 MiB (the most `max_attachment_bytes` allows) is read within it, and a message carrying 18,200,000 bytes of files (almost the most a 25 MB message holds once the files are base64 encoded) is sent within it; both are tested through the module as listen-fire runs it. A message is put together from pieces and written out once, so a file is not copied from one text into the next at each part it sits inside.
- **When Gmail answers an attachment read with an error.** A 429, a 500, 502, 503 or 504, and a 403 that is a rate limit are sent again after a wait, four tries in all; one that never lifts fails with `Gmail users.messages.attachments.get failed (other 503)` and the status. A 501, the day's quota, and any other 403 (the grant is refused) are not sent again and fail the same way. Nothing is stored by a read that failed.
- **Which parts are attachments.** A part of a message that has a file name is an attachment, inline images with a file name included. A part with no file name is not listed.

Refusals, each before anything is sent or stored:

- An attachment longer than `max_attachment_bytes` (from 1 to 104,857,600, default 26,214,400, which is 25 MiB): `Gmail: attachment "a.bin" of message m-1 is 300 bytes, past the 100 bytes this module reads for one attachment (the setting max_attachment_bytes), so it was not stored.` A size Gmail lists past the limit makes no request.
- An attachment whose bytes are not what Gmail lists: `Gmail: attachment "a.bin" of message m-1 could not be stored: 200 bytes arrived, but Gmail's answer for the attachment gives its size as 300.` (or `...but the message's list of parts gives the size as 250.`), `...could not be stored: Gmail answered with no bytes, and its size is 200.` (an answer with no bytes is accepted only when the size is 0, and then the file is stored with 0 bytes), and `...could not be stored: its bytes are not base64 (U+0021 at character 51 is not in the base64 alphabet).` The bytes are read as base64 exactly: line breaks are removed, and any other character outside the alphabet, an `=` before the end, or padding that does not complete the last group is refused.
- An attachment Gmail no longer has: `Gmail: attachment "a.bin" of message m-1 is not in the mailbox any more (Gmail answered 404): the message or the attachment was deleted, so there is no file to store.` An email record is never given a file it cannot read: the record lists the attachment, and the failure comes when its file is read.
- Files attached to one message longer together than `max_attached_bytes` (from 1 to 25,000,000, default 17,825,792, which is 17 MiB, about what a 25 MB message holds once the files are base64 encoded, with room for headers and a body of some hundred KiB): `Gmail: the file "b.pdf" would take the files attached to this message past the 100 bytes this module attaches to one message (the setting max_attached_bytes), 60 of them already taken. Nothing was sent.` Files given as text count too. A file whose size is known to be past the limit is refused before its bytes are read.
- A message of more than 25,000,000 bytes, whatever `max_attached_bytes` says. Google's page on attachments gives 25 MB, so the module counts 25,000,000 bytes and counts them on the message as it is sent, the files base64 encoded with a line break every 76 characters, headers and body included. The bodies and files are counted once encoded before any of them is encoded, so a message that is too large is not built: `Gmail: the message is N bytes and the module sends at most 25000000 bytes (Google's 25 MB, counted on the message as sent, files base64 encoded) in one message, so nothing was sent` (N is then the encoded size of the bodies and files, which already passes the limit).
- A line break or control character (anything below U+0020, DEL, U+0085, U+2028 or U+2029; a tab counts) in the name or content type of a file: `Gmail: the name of file 2 holds a line break or control character, so it was not attached. Nothing was sent.` or `Gmail: the content type of file 2 holds a line break or control character, so it was not attached. Nothing was sent.` A file name longer than 200 bytes (after a path is cut to its last segment): `Gmail: the name of file 2 is longer than 200 bytes, so it was not attached. Nothing was sent.` The name is not printed; the file is named by its position. Every name and content type of the message is checked before the first file is read.
- A tab in `Subject` goes out as one space (each tab one space, a run left as it is), so a reply to an email whose subject holds one is sent. In every other field a tab is refused.
- A line break or control character in `To`, `Cc`, `Subject`, the mailbox the message is sent from, or the message ids of a reply: `Gmail: "To" holds a line break or control character. Nothing was sent.` The value is not printed. It is checked before any file is read.
- An entry of `To` or `Cc`, or the mailbox the message is sent from, that is not one address in one of these forms:
  - `rita@acme.example` or `<rita@acme.example>`;
  - `Rita Okoye <rita@acme.example>`, where the name holds none of `" < > , ; : ( ) \ @`;
  - `"Okoye, Rita" <rita@acme.example>`: a name in one pair of quotes and nothing else beside it;
  - `rita@acme.example (Rita Okoye)`, where the name holds none of `( ) \ " < > @`.

  Whatever the form, the name itself (as a mail program shows it, after any encoded word is decoded) may not hold:
  - a `"` or a `\`: send `"Rita R. Okoye" <rita@acme.example>` rather than `"Rita \"R\" Okoye" <rita@acme.example>`;
  - an `@`: send `"Rita at home" <rita@acme.example>` rather than `"rita@home" <rita@acme.example>`;
  - `=?`, the start of an encoded word, when it is in quotes, in a charset other than UTF-8 or US-ASCII, or not well formed (`=?koi8-r?B?…?= <a@b.example>`): send the name as plain text, as in `"Анна" <a@b.example>`;
  - a full width or small form of `@`, `<` or `>` (`＠` `﹫` `＜` `＞` `﹤` `﹥`): a mail program that folds them to plain characters would read a second address, so send `"Rita at home" <rita@acme.example>` rather than `"rita＠home" <rita@acme.example>`;
  - `<` or `>` when it also holds a character outside ASCII (`"Müller <Hans>" <a@b.example>`); `"Müller, Hans" <a@b.example>` is accepted;
  - a character that changes how text is shown: a C1 control (U+0080 to U+009F), a direction mark, override or isolate (such as U+202E), a zero width character or a byte order mark.

  The module writes each name so that it reads as the one address to a mail program that follows the standard, to one that decodes encoded words before it reads the addresses (and to one that then folds full width characters to plain ones), and to one that does not read `\"` inside quotes as a quote. A name it cannot write that way is refused. For a name, sending the address alone always works. A name that is the address itself in any letter case (`Rita@Acme.example <rita@acme.example>`) goes out as the address alone.

  The address itself is one `@` between a local part of letters, digits, dots and ``#$&'*+/=?^_`{|}~-`` (no dot at its start or end, no two together, at most 64 characters) and a domain of labels of letters, digits and hyphens joined by dots (each label at most 63 characters, with no hyphen at its start or end). A local part in quotes, a `%` or `!` in it (a route through another host), a `=?` or `?=` in it (which a mail program can read as an encoded word, and there is no other way to write such an address, so this module cannot send to it), a domain in brackets, a domain ending in a dot, a character outside ASCII, blanks inside the angle brackets (`Jo < jo@x.example >`) and an address over 254 characters are refused. So are two addresses in one entry, a group (`friends: a@b, c@d;`), text after the address, and text beside a quoted name. The refusal names the field and the entry's place in the list, never the entry, and says why: `Gmail: entry 2 of "To" is not one address: a name not in quotes holds one of " < > , ; : ( ) \ or an @ (an @ only when the name is the address itself): put the name in quotes. An entry is one address, written as a@b.example, <a@b.example>, Name <a@b.example>, "Any Name" <a@b.example> or a@b.example (Name): give each address as its own entry. Nothing was sent.` Give two addresses as two entries of a list; an entry that held two addresses was sent to both before this version. The `From` of the message a reply answers is split at its commas into its addresses, and each must be in one of these forms; when one is not, the reply is refused the same way under `"To"`, and you can set `To` on the reply. If Gmail hands back that `From` with its encoded words decoded, a name that decodes to a comma (Outlook writes `=?utf-8?Q?Okoye=2C_Rita?= <rita@acme.example>`) is split there and the reply is refused; set `To` on the reply.
- Each address is written from the name and address read out of the entry, never copied: the address alone when there is no name, a name of ASCII characters in quotes (`"Rita Okoye" <rita@acme.example>`), and a name with a character outside ASCII as one RFC 2047 encoded word (`=?UTF-8?B?…?= <ana@example.com>`). A name not in quotes, or a name in parentheses, written as encoded words (`=?UTF-8?Q?J=C3=BCrgen?=`) is read as the text they stand for; inside quotes it is read as written.
- A reply whose message id or references are not message ids in angle brackets separated by spaces (`<id@host>`, made of letters, digits, `.`, `@`, `[`, `]` and ``!#$%&'*+/=?^_`{|}~-``): `Gmail: "In-Reply-To" holds something other than message ids in angle brackets separated by spaces, such as <id@host>. Nothing was sent.` (or `"References"`). A message whose own ids are not in that form cannot be answered as a reply; send a new message to its sender instead.
- A file that is held only as a web address, or in another system: `Gmail: the file "l.pdf" is held as a web address, not in the file store, and this module reaches only Gmail, so it cannot read it. Nothing was sent.`
- A file the file store cannot read: `Gmail: the file "x.pdf" could not be read (the file store failed: no stored document). Nothing was sent.`

A file's name and content type go into the message's headers as follows:

- A name that is a path (`../x`, `a/b.txt`) goes out as its last segment (`x`, `b.txt`); a name with nothing after the last `/`, or only dots or blanks (`.`, `..`), goes out as `attachment`.
- A name with a character outside ASCII (`Rechnung März.pdf`) goes out twice in each header that carries it: as `filename*=UTF-8''Rechnung%20M%C3%A4rz.pdf` (RFC 2231) and as a plain `filename="Rechnung M_rz.pdf"` with `_` for each such character, so the headers a file adds are all 7 bit. The content type's `name` is written the same way.
- A `"` or `\` in a file name goes out as `_` (`a"b.txt` is sent as `a_b.txt`); the full name outside ASCII keeps them, percent encoded.
- A content type goes out as its `type/subtype`, with a `charset` kept on a `text/` type and any other parameter left off. A file made from text in the program goes out as `text/plain; charset=utf-8` (or the type given, with `charset=utf-8` added). One that is not a `type/subtype` made of letters, digits and the symbols `!#$%&'*+.^_`{|}~-`, and any `multipart/` or `message/` type, goes out as `application/octet-stream`: the type is a label for the reader's mail program, the bytes are the file, and the message was wanted, so it is sent rather than refused.

Nothing is cut short: a file or message past a limit fails before anything is sent, so it was not applied. A send that times out, or that Gmail answers with a 5xx, may have been applied (see Writes above), and listen-fire does not send it again.

## Mail written in HTML

A message that has only an HTML body gets its text from a converter in this module. It sets paragraphs apart by a blank
line, writes headings in capitals, follows a link with its address in square brackets, numbers lists and indents a list
inside a list, puts `> ` before each line of a quotation, and wraps lines at 80 columns. A table is read as running
text. It reads the HTML in one pass, so a message with tags that never end costs time in step with its size, and it reads
at most `body_text_characters` characters of text (a whole number from 1 to 67,108,864, default 16,777,216): `listen-fire connect @lf/gmail --setting body_text_characters=1000000`. When the text is longer, `Body` ends with the line `[The rest of this message is not shown: it is longer than 1000000 characters. The setting body_text_characters sets this limit.]`, so a program that reads it can tell. A value that is not a whole number in that range fails the call by name; it is not replaced by the default.

It matches what the `html-to-text` package made for the mail it was recorded against (`__test__/fixtures`), except that
only the character names of HTML 4 decode (a name from HTML 5, or one with no `;`, stays as written), and a quotation or
a list more than 16 deep reads as part of the one around it.

## Limits

- A walk of `Messages` reads at most 100 messages, the newest first. When the mailbox holds more and the program's `LIMIT` was not reached, the walk fails (`MOVENG_WALK_CUT`) instead of ending short. Add a `LIMIT`, narrow the `WHERE`, or raise the ceiling with the `search_ceiling` setting (a whole number from 1 to 500).
- A `LIMIT` above the ceiling is refused before any request, with the ceiling in the message; ask for the ceiling or fewer, or narrow the search.
- Gmail may answer in pages smaller than asked for; the walk follows each page's token. A walk that has read 20 pages, still has a token and holds fewer messages than it asked for fails, saying how many pages and messages. The `search_pages` setting (a whole number of at least 1) changes the 20.
- A setting that is not a whole number in its range fails the call, naming the setting and the value; it never falls back to the default.
- A message to send is at most 25,000,000 bytes (Google's 25 MB). One attachment read is at most `max_attachment_bytes` and the files attached to one message at most `max_attached_bytes` (see Attachments).

## How a listen on `Messages` finds new messages

A poll reads Gmail's history from where the last poll stopped. History lists every message that arrived, so a poll that
reads it to the end misses nothing. A poll takes at most 100 messages; the rest wait in history for the next poll.

The same message can reach a poll twice. It starts one run: the listen keeps each message's id and drops a repeat.

A message Gmail answers "not found" for when a poll fetches it is asked for again by each later poll. If it is still not
found when `pending_grace_seconds` has passed, it is taken as deleted and not delivered, and the host's log names it.

When Gmail has dropped its change marker (it can after a week with no poll, and sometimes sooner), a poll searches for
every message Gmail dates after the last poll that took everything, starting 15 minutes earlier still
(`resync_overlap_seconds`). Gmail's search can be a little behind its history, so a message that arrived just before can
be missing from it. For 15 minutes after, each poll searches the half hour around that moment again and delivers what it
finds.

- A message Gmail's search takes longer than `resync_overlap_seconds` to show, arriving in the minutes before Gmail
  dropped the marker, is not delivered. Raise the setting if your mailbox's search is slower than that.
- If a search of that half hour fails, the poll still delivers the messages history names, and the host's log says why.
  The next poll searches the half hour again. If the last search, at the end of the 15 minutes, fails too, that poll
  fails, saying the half hour was never searched a second time; the next poll goes on without it.
- A search longer than one page is read again until one reading holds every message of the one before: a message
  removed while Gmail pages could otherwise make another one fall between two pages. A message removed and put back
  between two readings can still hide one that fell between pages.
- A search that needs more than `resync_pages` pages in all fails the poll, naming the setting. A failed poll leaves the
  listen where it was, so the next poll starts again from the same place. Reading 5,000 messages this way takes 100 list
  requests (two readings of 50 pages), then one request for each message; more than 5,000 needs `resync_pages` raised.

A listen with a `Query` reads the query's own search for each new message, up to `narrow_pages` pages. A message not
found there is asked about by itself: by its Message-ID, or by the second Gmail received it if it has no Message-ID. A
message the query does not show yet waits for Gmail's search for `pending_grace_seconds` (15 minutes), then it is
decided once:

- The query shows it: it is delivered.
- Gmail's search shows it, but not under the query: it is not delivered. The host's log says so.
- Gmail's search still does not show it at all, or it cannot be asked about: it is delivered, with a warning in the
  host's log naming the message. A run can then start for a message the query would have excluded.

| Setting | Default | What it sets |
| --- | --- | --- |
| `search_ceiling` | 100 | The most messages one walk of `Messages` reads, 1 to 500. |
| `search_pages` | 20 | The most pages of Gmail's list one walk reads. |
| `poll_batch` | 100 | The most changes one poll delivers (1 to 500). A poll that meets more takes this many and the rest arrives on the next poll. |
| `resync_hours` | 24 | How many hours back a resync reaches when its checkpoint holds no last seen time (1 to 744). |
| `resync_pages` | 100 | The most pages of 100 messages one search after Gmail dropped its change marker reads, every reading counted. |
| `narrow_pages` | 5 | The most pages of 100 of the query's own search one poll reads, and of a search for one message. |
| `pending_grace_seconds` | 900 | How long a new message the query does not show yet waits for Gmail's search before it is decided, 300 to 86,400. |
| `max_attachment_bytes` | 26,214,400 | The most bytes of one attachment read out of a message, 1 to 104,857,600. |
| `max_attached_bytes` | 17,825,792 | The most bytes of files attached to one message or draft together, 1 to 25,000,000. A message of more than 25,000,000 bytes is refused whatever this says. |
| `resync_overlap_seconds` | 900 | How far before the last poll a search after a dropped marker starts, and how long after it the half hour around it is searched again, 300 to 86,400. |

Give a setting at connect: `listen-fire connect @lf/gmail --setting resync_overlap_seconds=3600`.

## Testing the module

`listen-fire modules test .`, run in this folder, runs the programs in `kit-writes/` against a fake Gmail.
