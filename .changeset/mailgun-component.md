---
"@listen-fire/mailgun": minor
---

`@lf/mailgun` is built as a WebAssembly component that declares `files`, so a program can read an attachment that comes on an email with `File.read(attachment.File)`, or pass it on to another system. The module hands the response body of the attachment's storage link to listen-fire, which stores it as it arrives; it never holds the whole file. A file over listen-fire's limit for one file (104,857,600 bytes) fails by name.

Mailgun serves storage from a host that differs by region, so the package declares `lf.reachesAnyHost`: listen-fire lets the module's requests go to any host over https on port 443, and shows the sentence of why when you run `listen-fire add @lf/mailgun`. The API key goes only to an https link on a `mailgun.net` host whose path is `/v3/domains/<sending domain>/messages/<key>/attachments/<n>`, or to the origin of a base address you gave. A link on another host is refused by name, and a Mailgun link that is not https fails that file by name, both before any request. A redirect from the link is not followed.

An email now arrives as a record that names itself, so its attachments' `File` fields are files a program can read. Before, they were plain data, and `File.read` on one failed. Mailgun signs a post's timestamp and token, not the email, so a signed post can be sent again inside the age limit with another email in it, and the module accepts that as a new email; the module does not remember tokens. An email's identity is now a digest of its own content (Message-Id, sender, recipient, subject, date, bodies, attachment names and sizes), not its Message-Id: the same email delivered again is one email and starts no second run, and a different email is a different run even when it carries the same Message-Id. After this upgrade, an email Mailgun delivers again that was recorded under its old identity makes one new record.

The `Body` of an email that has only an HTML part is now made by the converter `@lf/gmail` uses, not the `html-to-text` package, which cannot be built into a component. The text matches the package's on the inputs `@lf/gmail`'s changeset recorded, except where that changeset lists a difference (only HTML 4's entity names decode, and an HTML body over 16 MiB is cut with a line saying so). `html-to-text` is no longer a dependency.

The module receives email and does not send it.

### Breaking

- A module served as a Node process cannot read an attachment's bytes in this release; the first read fails by name. Install the component with `listen-fire add @lf/mailgun`.
- `fetchMailgunAttachment` answers `{ source, size, contentType }` (the response body) and no longer a Node `Readable`. `mailgunModule` is built by `defineMailgunModule()`; `mailgunSourcesFrom` is gone.
- The shared email adapter's `resolveFileRef` is now `download`, and `EmailSources.fetchAttachment` answers a file source; both email modules change together.

Posts and attachments, as they change for a person:

- A post whose files come inline (a forward route, which posts a multipart form) is refused with a 406 that says the route posts files inline and that this module reads stored attachments, so change the route to a store route. Before, it started a run with no attachments and no word.
- An attachment with no file name is kept as `attachment-<n>` (its place in the email's list, from 1); before, it was left out. One listed with no link fails by name when read, and the sender's file name is never used as its link. An entry of the list that is not an object is kept in its place the same way; before, it was left out.
- A file's name is cut to 1,024 bytes and its type to 255, with control characters removed.
- The key is not sent to a link on a port other than 443, or when the credential names no `sendingDomain`; each fails that file by name.
