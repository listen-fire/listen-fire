# @listen-fire/resend

Inbound email through Resend as a Listen-Fire module (`@lf/resend`). Mail sent to the address you set up at Resend, plus a key after a plus sign (`inbox+deals@yourdomain.example`), runs the listens that name that key. Each message has its sender, subject, body and attachments. `@lf/mailgun` gives the same fields for mail received through Mailgun.

## Setting it up

```
listen-fire add @lf/resend
listen-fire connect @lf/resend --webhook-secret <the webhook's whsec_ secret>
listen-fire credential add --module resend mail
```

`connect` asks nothing about the five optional settings; each starts at its default: `max_attachments_per_email` (see Attachments below), default 50, `attachment_pages` (see Attachments below), default 100, `signature_max_age_seconds` (see the signature below), default 300, `body_text_characters` (see The text of an HTML email below), default 16,777,216, and `read_retry_seconds` (see When Resend is slow or down below), default 20. To change one, connect again with `--yes --setting <name>=<value>`; `--setting <name>=` puts it back to its default.

The credential asks for:

- `apiKey`: a Resend API key. Resend's webhook carries only the message's id, so the module fetches each message and its attachments with this key.
- `baseUrl`: leave it empty for Resend's own API.

The module reaches `api.resend.com`, and may reach any other host over https for an attachment's download link (see Attachments below). It receives email and does not send it: no node of the module writes.

In Resend, add a webhook for the `email.received` event. Its address is the one `listen-fire serve` prints for the connection, under `publicUrl` when `lf.yaml` names one. Copy the webhook's signing secret (`whsec_…`) into `--webhook-secret`.

The module checks each notification's Svix signature. It refuses one signed with another secret, or stamped more than `signature_max_age_seconds` (default 300, a whole number of at least 1) from now, in either direction: `listen-fire connect @lf/resend --setting signature_max_age_seconds=3600`. A value that is not a whole number of at least 1 fails the check by name; it is not replaced by the default. Raise it when this machine's clock runs behind. It answers an event that is not mail arriving and runs nothing. The module reads nothing from the process environment.

Each email is identified by Resend's own id of it (the `email_id` in the notification), never by the `Message-ID` header, which the sender writes. A notification delivered again is one email and starts no second run, and two different emails that carry the same `Message-ID` are two runs.

## What a movement sees

```
inbox = connect `@lf/resend` using mail

function deal(m: <inbox-[:Emails]->>) {
  return "${m.From}: ${m.Subject}"
}

listen to inbox-[e:Emails WHERE e.Key == "deals"]-> fire deal
```

- `Emails` is the edge each message arrives on. A listen names the keys it takes: `e.Key` is the plus suffix of the address, lower case, and `""` for mail sent to the address itself.
- An `Email` has `Message Id`, `Key`, `Subject`, `From`, `To`, `HTML Body`, `Plain Body`, `Body` (plain text, made from the HTML when there is no plain part) and `Forwarded Through` (the inboxes that forwarded it, from its forwarding headers).
- `m-[:Attachments]->` reaches each `Attachment`: `Name`, `Content Type`, `Size` and `File`.

## The text of an HTML email

An email that has only an HTML body gets its `Body` from a converter in this module: paragraphs are set apart by a blank line, headings are in capitals, a link is followed by its address in square brackets, and lines wrap at 80 columns. The text is at most `body_text_characters` characters (a whole number from 1 to 67,108,864, default 16,777,216): `listen-fire connect @lf/resend --setting body_text_characters=1000000`. When the text is longer, `Body` ends with this line, so a program that reads it can tell:

`[The rest of this message is not shown: it is longer than 1000000 characters. The setting body_text_characters sets this limit.]`

A value that is not a whole number in that range fails the check by name; it is not replaced by the default.

## Attachments

The module is built as a WebAssembly component and declares `files`, so listen-fire lends each call a way to move a file's bytes as a stream.

- **Read a file.** A program reads an attachment's text with `File.read(attachment.File)`, or passes the file on to another system. The module asks Resend for the message's attachment list with the API key, takes the download link Resend gives, and hands the link's response body to listen-fire, which stores it as it arrives. The module never holds the whole file.
- **The download link.** Resend does not document which host the link is on, so the package declares `lf.reachesAnyHost` beside `lf.reaches`, and listen-fire shows the sentence of why when you add the module. The API key goes to the API base address in use (Resend's, unless the credential's `baseUrl` or `--base-url` names another), never to the download link, which is fetched with no header. The module fetches a link only over https with no user info in it, or on the origin of the API base address in use. A link that is not https fails that file by name, with no request made. A redirect from the link is not followed.
- **A failed download.** A link that answers an error, or a redirect, fails with the attachment's id, the email's id and the link's host. The query part of the link, which carries its signature, is left out of every text.
- **File names and types.** A file's name is cut to 1,024 bytes and its type to 255 bytes, and control characters are removed from both, because that is what listen-fire takes of them.
- **An attachment with no file name** is kept and called `attachment-<n>`, where n is its place in the email's list, from 1.
- **How many attachments one email can have read.** An email arrives with every attachment Resend lists, in order, each with its name. The first 50 can be read as files. A read of one after the 50th fails by name, naming the email, the attachment's place, the limit and the setting, and makes no request. The limit is the setting `max_attachments_per_email` (a whole number of at least 1): `listen-fire connect @lf/resend --setting max_attachments_per_email=100`. A value that is not one fails by name; it is not replaced by the default. Reading one of the first attachments lists the email's attachments again, up to the limit, so a read makes at most the pages of 100 that the limit needs, plus the download. A listing still going after `attachment_pages` pages (a whole number from 1 to 10000, default 100) fails by name and names the setting.
- **A listing that cannot be read to its end.** The listing is read in pages of 100, and every page is read before the email arrives. A listing still going after 100 pages, or one that says more follows when its last entry has no id to continue from, fails the notification by name. No record is made, and the host answers with an error, so Resend sends the notification again.
- **An entry the module cannot read.** An entry of Resend's list with no id, or that is not an object, is kept in its place with the name `attachment-<n>` (or its name, when it has one). A read of it fails by name and makes no request.
- **Names can repeat.** Two attachments of one email can have the same name, because a name is cut at 1,024 bytes and a sender can call a file `attachment-1`. Each attachment is told apart by its own handle, not by its name.
- **The size.** The module gives listen-fire the length the link states (the length the attachment list gave when the link states none). A download that ends at another length fails to store, and listen-fire names the file and both lengths. A file over listen-fire's limit for one stored file (104,857,600 bytes) fails by name; no setting of this module changes that limit.
- **Served by Node.** A module served as a Node process cannot read a file's bytes in this release; built as a component it can.

## When Resend is slow or down

Resend's notification carries only the email's id, so the door reads the email from Resend's API before it answers the notification. Every request the module makes to Resend is a read, so it is sent again after a slow down (429), a server error (5xx but 501) or a lost answer: at most 4 tries of a request, waiting at most 8 seconds before one, and as long as Resend's `Retry-After` asks when that fits.

- The waiting of all the requests one call makes (the email, then its attachment list) is held to the setting `read_retry_seconds`, a whole number of at least 1, 20 by default: `listen-fire connect @lf/resend --setting read_retry_seconds=10`. A value that is not one fails by name; it is not replaced by the default. A `Retry-After` that asks for more than is left fails the read at once.
- What the sender of the webhook sees: during a Resend outage the door holds the notification for up to that many seconds, then answers 500. Resend sends it again later, and the door keeps deliveries, so nothing is lost. A sender whose own timeout is shorter than the setting gives up first and sends it again, which is also safe. Lower the setting to answer sooner.
- A 401 from Resend is not retried: it fails as a refused credential naming the connection, so update `apiKey`.

## Known gaps

`listen-fire modules test` reads collections and makes records, and `@lf/resend` has neither: its only edge, `Emails`, is one a program listens to and cannot read. The module test kit does not exercise a module that only listens, so it reports a failure for this module whatever fake it is given. The module is tested by its own tests (`pnpm --filter @listen-fire/resend test`) and by command tests in the listen-fire repository.
