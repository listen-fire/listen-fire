# @listen-fire/mailgun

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
- e62dd93: `@lf/mailgun` is built as a WebAssembly component that declares `files`, so a program can read an attachment that comes on an email with `File.read(attachment.File)`, or pass it on to another system. The module hands the response body of the attachment's storage link to listen-fire, which stores it as it arrives; it never holds the whole file. A file over listen-fire's limit for one file (104,857,600 bytes) fails by name.
  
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
- 4281d09: The Mailgun module now refuses a post whose signed timestamp is more than 300 seconds from the machine's clock, earlier or later. Before, a post that was captured could be sent again a week later and was accepted again. The refusal is a 406, which Mailgun does not retry, and its text names the age, the limit and the setting to raise. A timestamp that is not a whole number of seconds is refused. A post sent again inside the limit is still accepted, because the module keeps no record of the tokens it has seen. A request that listen-fire kept and plays again is not checked for age.
  
  The limit is the setting `signature_max_age_seconds` (default 300): `listen-fire connect @lf/mailgun --setting signature_max_age_seconds=3600`. A value that is not a whole number of at least 1 fails the check by name.
  
  ### Breaking
  
  - A post older than five minutes that was accepted before is now refused. Raise `signature_max_age_seconds` if the machine's clock is behind.
  - `MailgunAdapter` takes a second argument, the clock and the limit (`MailgunInboundSources`), and `checkMailgunInbound` takes it as its second argument.
- 18d53e8: Inbound email is one module per provider. `@listen-fire/resend` (`@lf/resend`) receives mail through Resend: it checks the Svix signature on each notification and fetches the message with the connection's API key. `@listen-fire/mailgun` (`@lf/mailgun`) receives the form Mailgun posts and checks its signature. Both give a program the same `Emails` edge, `Email` record and `Attachments` edge `@listen-fire/email` gave, and neither reads the process environment. Released with listen-fire 0.18, which removes `@lf/email`. The handbook and the Jev chapter connect `@lf/resend`. This is the first release of `@listen-fire/resend` and `@listen-fire/mailgun`.

### Patch Changes

- 68745a3: `listen-fire modules test modules/mailgun` ends with no failures. The module's fake (`__test__/serve_fake.cjs`) serves Mailgun's stored attachment path and makes the kit's deliveries: a store route post signed at that moment, with one attachment linked on the address the module is lent, and the same post signed with another key, which the module refuses.
  
  An attachment's download is sent again after a slow down, a server error or a lost answer, by the module kit's rule for a read. A download Mailgun answers with 401 fails as a refused credential, which names the connection: `mailgun: the download of the attachment at <host and path> was refused (401): Mailgun refused the API key; update the credential's apiKey.` Before, it failed with the status alone.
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

