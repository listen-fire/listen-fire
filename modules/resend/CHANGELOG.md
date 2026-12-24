# @listen-fire/resend

## 0.19.1

### Patch Changes

- 1e0e8be: `engines.node` is `>=24.20.0`: Node above 24 is admitted.

## 0.19.0

### Minor Changes

- cfeeabe: The most characters of text made from an email that has only an HTML body is now the setting `body_text_characters` in Gmail, Mailgun and Resend (1 to 67,108,864, default 16,777,216, as before). Give it at connect with `--setting`. A value that is not a whole number in that range fails by name.
  
  When an email's text is longer than the setting, its `Body` ends with a line that says so and names the setting. The line used to say "it is longer than 16 MiB."; it now says how many characters the text was cut at and which setting sets that.
  
  ### Breaking
  
  - A program that matched the old closing line of a cut `Body` (`it is longer than 16 MiB.]`) no longer matches it.
  - `emailArrival` (Mailgun and Resend) takes an options object (`{ identityOf, bodyTextCharacters }`) where it took the identity as its second argument. `htmlText` takes `{ cap }` as an optional second argument, and `decodeGmailMessage` takes `{ bodyTextCharacters }`.
  - `MailgunInboundSources` and `ResendInboundSources` each gain `bodyTextCharacters()`.
- 28ab54c: The most pages of an email's attachment listing one read takes is now the setting `attachment_pages` (1 to 10000, default 100, as before). A listing that is still going after it fails by name and says the setting that raises it. Give it at connect with `--setting`.
- c1eb360: `@lf/resend` is built as a WebAssembly component that declares `files`, so a program can read an attachment that comes on an email with `File.read(attachment.File)`, or pass it on to another system. The module hands the response body of the attachment's download link to listen-fire, which stores it as it arrives; it never holds the whole file. A file over listen-fire's limit for one file (104,857,600 bytes) fails by name.
  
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
- 6e95d08: A Svix signed delivery to Resend, and a Stripe style signed delivery to the webhook module, were refused when their signed time was more than 5 minutes from the module's clock, with no way to change the 5 minutes. Both now take the setting `signature_max_age_seconds` (default 300, a whole number of at least 1), the one Mailgun already has. Give it at connect with `--setting`. A value that is not a whole number of at least 1 fails the check naming the setting.
- 18d53e8: Inbound email is one module per provider. `@listen-fire/resend` (`@lf/resend`) receives mail through Resend: it checks the Svix signature on each notification and fetches the message with the connection's API key. `@listen-fire/mailgun` (`@lf/mailgun`) receives the form Mailgun posts and checks its signature. Both give a program the same `Emails` edge, `Email` record and `Attachments` edge `@listen-fire/email` gave, and neither reads the process environment. Released with listen-fire 0.18, which removes `@lf/email`. The handbook and the Jev chapter connect `@lf/resend`. This is the first release of `@listen-fire/resend` and `@listen-fire/mailgun`.

### Patch Changes

- 7490245: `listen-fire modules test modules/resend` ends with no failures. The module's fake (`__test__/serve_fake.cjs`) is the shared fake services' Resend behind a small front server that makes the kit's deliveries: an `email.received` notification Svix signed at that moment, for an email the fake seeds with one attachment, and the same notification signed ten minutes ago, which the module refuses.
  
  Every request to Resend and to an attachment's download link is sent again after a slow down, a server error or a lost answer, by the module kit's rule for a read: at most 4 tries of a request. The door reads the email before it answers a notification, so a Resend outage now holds the notification up to 20 seconds before the door answers 500 and Resend sends it again. A new optional setting, `read_retry_seconds` (20 by default, a whole number of at least 1), holds the waiting of all the requests one call makes. A request Resend answers with 401 fails as a refused credential, which names the connection: `Resend /emails/receiving/<id> was refused (401): Resend refused the API key; update the credential's apiKey.` Before, it failed with the status alone.
- Updated dependencies [6b52705]
- Updated dependencies [15e4f77]
- Updated dependencies [b5ab3de]
- Updated dependencies [ea5c7cc]
- Updated dependencies [9fd77df]
- Updated dependencies [285d77f]
- Updated dependencies [1e579b2]
- Updated dependencies [ea63f98]
- Updated dependencies [f91b3b3]
- Updated dependencies [00369b7]
- Updated dependencies [5c8bef7]
- Updated dependencies [12d310e]
- Updated dependencies [bdf5112]
- Updated dependencies [4f0cd51]
- Updated dependencies [3a51c8b]
- Updated dependencies [585ff7e]
- Updated dependencies [86c3563]
  - @listen-fire/module-kit@0.18.0
- Updated dependencies [a8f72ad]
- Updated dependencies [3486df5]
- Updated dependencies [dcfea4c]
- Updated dependencies [da15b56]
- Updated dependencies [338280c]
- Updated dependencies [f620748]
- Updated dependencies [5f367c4]
  - @listen-fire/module-kit@0.17.0

