---
"@listen-fire/mailgun": minor
---

`@lf/mailgun` is built as a WebAssembly component that declares `files`, so a program can read an attachment that comes on an email with `File.read(attachment.File)`, or pass it on to another system. The module hands the response body of the attachment's storage link to listen-fire, which stores it as it arrives; it never holds the whole file. A file over listen-fire's limit for one file (104,857,600 bytes) fails by name.

Mailgun serves storage from a host that differs by region, so the package declares `lf.reachesAnyHost`: listen-fire lets the module's requests go to any host over https on port 443, and shows the sentence of why when you run `listen-fire add @lf/mailgun`. The API key goes only to an https link on a `mailgun.net` host under the credential's sending domain, or to the origin of a base address you gave. A link on another host is refused by name, and a Mailgun link that is not https fails that file by name, both before any request. A redirect from the link is not followed.

An email now arrives as a record that names itself (its message id), so its attachments' `File` fields are files a program can read. Before, they were plain data, and `File.read` on one failed. A signed post delivered again inside the age limit is the same email and starts no second run.

The `Body` of an email that has only an HTML part is now made by the converter `@lf/gmail` uses, not the `html-to-text` package, which cannot be built into a component. The text matches the package's on the inputs `@lf/gmail`'s changeset recorded, except where that changeset lists a difference (only HTML 4's entity names decode, and an HTML body over 16 MiB is cut with a line saying so). `html-to-text` is no longer a dependency.

The module receives email and does not send it.

### Breaking

- A module served as a Node process cannot read an attachment's bytes in this release; the first read fails by name. Install the component with `listen-fire add @lf/mailgun`.
- `fetchMailgunAttachment` answers `{ source, size, contentType }` (the response body) and no longer a Node `Readable`. `mailgunModule` is built by `defineMailgunModule()`; `mailgunSourcesFrom` is gone.
- The shared email adapter's `resolveFileRef` is now `download`, and `EmailSources.fetchAttachment` answers a file source; both email modules change together.
