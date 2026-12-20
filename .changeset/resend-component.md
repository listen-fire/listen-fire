---
"@listen-fire/resend": minor
---

`@lf/resend` is built as a WebAssembly component that declares `files`, so a program can read an attachment that comes on an email with `File.read(attachment.File)`, or pass it on to another system. The module hands the response body of the attachment's download link to listen-fire, which stores it as it arrives; it never holds the whole file. A file over listen-fire's limit for one file (104,857,600 bytes) fails by name.

Resend does not document which host an attachment's download link is on, so the package declares `lf.reachesAnyHost`: listen-fire lets the module's requests go to any host over https on port 443, and shows the sentence of why when you run `listen-fire add @lf/resend`. The API key goes to the API base address in use (Resend's, unless the credential's `baseUrl` or `--base-url` names another); the download link is fetched with no header. A link that is not https, or has user info in it, fails that file by name before any request, unless it is on the origin of the API base address in use. A redirect from the link is not followed.

An email now arrives as a record that names itself, so its attachments' `File` fields are files a program can read. Before, they were plain data, and `File.read` on one failed.

An email's identity, which listen-fire uses to run an email once, is Resend's own id of it (`email_id`), not the `Message-ID` header its sender writes. Before, two different emails that carried the same `Message-ID` on one listen were one email, and the second never ran. A notification delivered again is still one email. After this upgrade, an email Resend delivers again that was recorded under its `Message-ID` makes one new record.

An attachment with no file name is kept as `attachment-<n>` (its place in the email's list, from 1); before, it was left out. A file's name is cut to 1,024 bytes and its type to 255, with control characters removed.

An email arrives with every attachment Resend lists, in order. The first 50 can be read as files; a read of one after the 50th fails by name (the email, the attachment's place, the limit and the setting) and makes no request. The setting `max_attachments_per_email` sets the limit (`listen-fire connect @lf/resend --yes --setting max_attachments_per_email=100`); `connect` does not ask about it, and a connection that never gives it has the default of 50. An entry of the list with no id, or that is not an object, is kept in its place and fails by name when read; before, it was left out. Reading one of the first attachments lists the email's attachments again, up to the limit. An attachment listing still going after 100 pages, or that says more follows when its last entry has no id to continue from, fails the notification by name instead of being cut short. A notification whose `email_id` is empty is refused like one with none.

The `Body` of an email that has only an HTML part is now made by the converter `@lf/gmail` uses, not the `html-to-text` package, which cannot be built into a component. The text matches the package's on the inputs `@lf/gmail`'s changeset recorded, except where that changeset lists a difference (only HTML 4's entity names decode, and an HTML body over 16 MiB is cut with a line saying so). `html-to-text` is no longer a dependency.

The module receives email and does not send it.

### Breaking

- A module served as a Node process cannot read an attachment's bytes in this release; the first read fails by name. Install the component with `listen-fire add @lf/resend`.
- `fetchResendAttachment` answers `{ source, size, contentType }` (the response body) and no longer a Node `Readable`. The shared email adapter's `resolveFileRef` is now `download`, and `EmailSources.fetchAttachment` answers a file source; both email modules change together.
- `resendModule` is built by `defineResendModule()`; `ResendAdapter` and `resendSourcesFrom` moved out of `index.ts` (`resendSourcesFrom` is gone).
