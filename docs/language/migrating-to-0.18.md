# Migrating to 0.18

0.18.0 opens a new compatibility key: it reads pins of `0.18.x` only. A project pinned to `0.17.x` is refused by name until it is upgraded, and keeps running on a 0.17 engine until then.

Most of what 0.18 changes is in the modules a program connects, not in the language:

- **Removed:** `@lf/email`, `@lf/google-sheets` and `@lf/forms`; `@lf/system`, whose events are now the unit `system`, in every file with no import or connect; the Telegram module's linked identities, and the Anthropic client built into listen-fire, which is now a module you add. The Node judge, the Node Postgres limiter and four Node modules (Cloud Tasks, models, Document AI, S3 files) leave the release, and WhatsApp through Twilio is removed. The download carries no adapter module and no plugin but `web`: each is installed with `listen-fire add`. Each removed module's records live on in another module, or the section says what replaces it.
- **Renamed:** the parts built into listen-fire, which are now named for the role they fill, and the Slack module's three environment variables, which are now settings.
- **Changed meaning:** the Affinity module asks no model, so it finds the record a write lands on by its own rules. A `fire` stores the files it passes, a file that cannot be read fails the step, and a stored file nothing mentions is deleted. The modules read a list to its end or fail, and a write that may have been made is not sent again.
- **Stricter:** every Postgres address listen-fire reads requires TLS and checks the certificate, unless it says `sslmode=disable`.
- **Limits:** a run's limit counts requests to outside systems, not calls to modules; a module's answer is refused above 16 MiB; a walk a module cut at its own ceiling fails; a store module answers two more methods.

## Contents

- [1. How the pin moves](#1-how-the-pin-moves)
- [2. Email is one module per provider](#2-email-is-one-module-per-provider)
- [3. Google Sheets is part of Google Drive](#3-google-sheets-is-part-of-google-drive)
- [4. The forms module is removed](#4-the-forms-module-is-removed)
- [5. Telegram without linked identities](#5-telegram-without-linked-identities)
- [6. The built in parts are named for their role](#6-the-built-in-parts-are-named-for-their-role)
- [7. Slack's lookup settings and exports](#7-slacks-lookup-settings-and-exports)
- [8. Affinity asks no model](#8-affinity-asks-no-model)
- [9. Postgres addresses require TLS unless they say `sslmode=disable`](#9-postgres-addresses-require-tls-unless-they-say-sslmodedisable)
- [10. The Anthropic client is a module you add](#10-the-anthropic-client-is-a-module-you-add)
- [11. A write that timed out needs `--force` to run again](#11-a-write-that-timed-out-needs---force-to-run-again)
- [12. A run's limits count requests, and a cut walk fails](#12-a-runs-limits-count-requests-and-a-cut-walk-fails)
- [13. A private key in an ordinary credential field is refused](#13-a-private-key-in-an-ordinary-credential-field-is-refused)
- [14. The host's own events are the unit `system`](#14-the-hosts-own-events-are-the-unit-system)
- [15. `connect` asks only for what a module has no default for](#15-connect-asks-only-for-what-a-module-has-no-default-for)
- [16. Four Node modules are installed by you](#16-four-node-modules-are-installed-by-you)
- [17. WhatsApp through Meta only](#17-whatsapp-through-meta-only)
- [18. The Postgres limiter is a module you add](#18-the-postgres-limiter-is-a-module-you-add)
- [19. Files: a `fire` stores them, a failed read fails, unused ones are deleted](#19-files-a-fire-stores-them-a-failed-read-fails-unused-ones-are-deleted)
- [20. A module written outside this repository](#20-a-module-written-outside-this-repository)
- [21. What else a program meets in the modules](#21-what-else-a-program-meets-in-the-modules)
- [22. Every adapter is installed with `listen-fire add`](#22-every-adapter-is-installed-with-listen-fire-add)

## 1. How the pin moves

`listen-fire check` and `listen-fire run` refuse a project pinned to 0.17, with this message:

```
listen-fire: lf.yaml pins engine 0.17.2, which this listen-fire (0.18.0) does not read; run `listen-fire upgrade`
```

A project pinned to a later key, such as `0.19.0`, is refused with the remedy to upgrade listen-fire.

- `listen-fire upgrade --check` lists every line that must change, and writes nothing. Each change in this guide is made by hand, and each section says what to write.
- `listen-fire upgrade` moves the pin (`engine:` in `lf.yaml`) to `0.18.0` once every file checks clean. Nothing is moved by an ordinary edit.
- A retired built in name in `lf.yaml` is refused before the pin is read (section 6). Change those names first.
- A run that is waiting when you upgrade keeps the pin it parked under, and 0.18 refuses to resume it by name (`MOVENG_LANGUAGE_VERSION`). Let waiting runs finish on 0.17 before you move the project.
- Do not run a 0.17 and a 0.18 `listen-fire` against one secrets file at the same time. 0.18 locks the file with the operating system's locks, and 0.17 takes a lock file over by its age, so the two do not lock each other out: a credential may be exchanged for a token twice, and a write to another entry may be lost.

## 2. Email is one module per provider

0.18 removes the `@lf/email` module. Mail received through Resend comes from `@lf/resend`, and mail received through Mailgun comes from `@lf/mailgun`.

### What a program writes now

A program connects the module of its provider. Nothing else in it changes:

- The `Emails` edge, and a listen's `WHERE e.Key == "…"`, keep their meaning.
- The `Email` record keeps its fields: `Message Id`, `Key`, `Subject`, `From`, `To`, `HTML Body`, `Plain Body`, `Body` and `Forwarded Through`.
- The `Attachments` edge and the `Attachment` record keep their names and fields.

Before:

```
inbox = connect `@lf/email`
```

After, for mail received through Resend:

```
inbox = connect `@lf/resend` using mail
```

After, for mail received through Mailgun:

```
inbox = connect `@lf/mailgun`
```

`mail` is the name of the Resend credential. Resend's webhook carries only a message's id, so the module fetches each message with the credential's API key. Mailgun posts the whole message, so receiving needs no credential.

A program that still names `@lf/email` fails `listen-fire check` with the ordinary error for a module that is not installed. There is no special message for it. The fix is the change above.

A short name was never a way to connect an installed module, so `connect email`, `connect resend` and `connect mailgun` fail too. With `@lf/resend` installed, `connect resend` is refused with the package name as the fix. With nothing installed, the error says there is no adapter of that name.

### Connecting the module again

The project's `email` connection and its credential do not carry over. For Resend:

```
listen-fire add @lf/resend
listen-fire connect @lf/resend --webhook-secret <the webhook's whsec_ secret>
listen-fire credential add --module resend mail
```

The Resend credential asks for `apiKey`, a Resend API key, and `baseUrl`, left empty for Resend's own API. They were `resendApiKey` and `resendBaseUrl` in the `email` credential, so a stored `email` credential is not read.

For Mailgun:

```
listen-fire add @lf/mailgun
listen-fire connect @lf/mailgun --webhook-secret <your HTTP webhook signing key>
listen-fire credential add --module mailgun mail
```

The Mailgun credential is for attachments. It asks for `apiKey` (it was `mailgunApiKey`) and `sendingDomain` (it was `mailgunSendingDomain`), the domain the mail is received on. Leave both empty when the program reads no attachments, and skip the last command.

Then point the provider at the new connection: the webhook in Resend, or the route in Mailgun, sends to the address `listen-fire serve` prints for it.

A project that received mail from both providers at one door now has two connections, each with its own door and secret. Each module refuses a request signed by the other provider.

### What else changes

- Neither module reads the process environment. A deployment that set `INBOUND_EMAIL_ADDRESS`, `RESEND_API_KEY`, `MAILGUN_API_KEY`, `MAILGUN_SENDING_DOMAIN` or `OUTBOUND_EMAIL_FROM` for email puts the keys in the connection's credential and its webhook secret instead. A module's description no longer shows a deployment's own address.
- The code that sent mail is removed, with the credential fields only it read (`mailgunBaseUrl`, `from`, `fromName`). No program could call it.
- Runs and deliveries kept under `email` are not moved. A kept run still names `email`, so an attachment it holds is not fetched by the new module. Mail that arrives after the change is not affected.

## 3. Google Sheets is part of Google Drive

0.18 removes the `@lf/google-sheets` module. The `@lf/google-drive` module now reads and writes spreadsheets too. One connection to Google Drive reaches Drive's folders and files and the spreadsheets granted to it.

### What a program writes now

A program connects `google_drive` where it connected `google_sheets`. Apart from how `spreadsheet:` is matched, nothing else in it changes:

- The record types keep their names: `Spreadsheet`, `Cell`, `Named cell`, and each spreadsheet's tables, tabs and named cells, such as `` `Companies (table)` ``.
- The edges and fields keep their names.
- The `spreadsheet:` argument stays, and is matched differently (see below).

Before:

```
pipeline = connect google_sheets using acme { spreadsheet: "Pipeline Sheet" }
```

After:

```
pipeline = connect google_drive using acme { spreadsheet: "Pipeline Sheet" }
```

A connection given `spreadsheet:` offers only that spreadsheet's tables, tabs and cells. A connection without it offers Drive's `Folders` and `Files` and the `Spreadsheet` collection.

### How `spreadsheet:` is matched now

- The name must be the granted spreadsheet's name exactly. A different letter case no longer matches, and a name that matches no granted spreadsheet no longer falls back to another one.
- A program with `spreadsheet: "pipeline sheet"` that used to run against the spreadsheet named `Pipeline Sheet` now fails `listen-fire check` with: `Google Sheets: this connection is set to the spreadsheet "pipeline sheet", but no granted spreadsheet has that name (granted: "Pipeline Sheet").` Nothing is read or written.
- Set `spreadsheet:` to the granted name exactly. A spreadsheet is granted by a run that writes `drive-[:Grants]-> { Id }` through a connection that does not set `spreadsheet:`.
- A write that names no spreadsheet used to go to the first spreadsheet that held the table. When two granted spreadsheets hold a table of the same name, it now fails by name and writes nothing. Set `spreadsheet:` on the connection, or write through a `Spreadsheet` node.

### A program that still names `google_sheets`

Add the Google Drive module first (`listen-fire add @lf/google-drive`). With it added, a program that still imports or connects `google_sheets` fails `listen-fire check` with `MOV_ADAPTER_RETIRED`:

```
error MOV_ADAPTER_RETIRED `google_sheets` is now part of `google_drive`: change the import and the connect to `google_drive`, and add the credential again with `listen-fire credential add --module @lf/google-drive`
```

- The checker knows `google_sheets` is replaced only because the Google Drive module says so. A project that has not added that module sees the ordinary error for a module that is not installed instead: `MOV_IMPORT_UNKNOWN Unknown adapter 'google_sheets' in 'adapters'`.
- `check` reads only the modules some program imports. So the message appears once one program in the project imports `google_drive`; until then the ordinary error above is shown.
- The fix is the rename above.

### Connecting the module and signing in again

The project's sign in to Google Sheets does not carry over. It belonged to the removed module. Connect Google Drive and sign in again:

```
listen-fire connect @lf/google-drive
listen-fire credential add --module @lf/google-drive <name>
```

Use the name your programs give after `using`, so they need no other change. If the project already connects `@lf/google-drive`, its credential reaches the spreadsheets as well, and the second command is not needed.

The spreadsheets a Sheets connection was granted are not carried over either. Grant them to the Google Drive connection again: through Google's picker where your host offers it, or in a run, by each spreadsheet's id:

```
write drive-[:Grants]-> { Id: "1AbC…" }
```

The module asks Google for the id and keeps the grant only if Google shows the spreadsheet to the connection. Google's documentation says it decides that by the Google account that signed in and the app (the OAuth client), not by the connection, and that under its narrow `drive.file` permission it shows only what that app created or was given through Google's picker. So:

- A spreadsheet you made by hand in Google Sheets or Drive is not shown (by Google's documentation), and granting it in a run is refused with "Drive does not show this connection that file or folder". Pick it where your host offers Google's picker, or make a new spreadsheet in a run and copy the data into it:

  ```
  write drive-[:Spreadsheet]-> { Title: "Pipeline Sheet" }
  ```

- A spreadsheet the old Sheets connection was given is shown to the Drive connection only when both signed in with the same Google account and the same OAuth client id. With a different client id it is refused the same way.
- Two credentials signed in with one Google account and one OAuth client see the same items, so each can grant what the other was shown, and a granted folder also lists the files the other made in it.
- Items on a shared drive are not read in this release, and a grant of one is refused when Google does not answer for it (not tried against Google).

Grants made the old way are not carried over. The Sheets module's grants are not (above), and neither are the grants a served Google Drive module kept in its state folder. After upgrading, grant each folder, file and spreadsheet again: in a run with one `write drive-[:Grants]-> { Id: "…" }` for each, or through Google's picker where your host offers it. A grant is removed by deleting it (`delete g`, where `g` is `drive-[g:Grants WHERE g.Id == "…"]->`). Signing in to the credential again also forgets every grant kept for it, so grant them again after that too.

### Retries

Both halves of the module now send a request again by the module kit's rules, where Sheets had a loop of its own. What changes for Sheets:

- A request is tried 4 times in all, not 5.
- The waits between tries are at most 0.5, 1 and 2 seconds, where they were at most 0.5, 1.5, 4.5 and 13.5 seconds. The waiting on one request adds up to at most 20 seconds.
- A 429 or a 503 waits the `Retry-After` Google states. If that wait does not fit in what is left of the 20 seconds, the call fails at once.
- A 501 is not tried again.
- A write is tried again only after a 429, or when the connection was never made. A write answered with a server error, or whose connection was lost after it was sent, fails and says it may have been applied. Sheets used to send it again. This covers creating a spreadsheet, appending a row, writing a cell, naming a cell and sharing a spreadsheet.
- When the tries run out, the error names the status, the number of tries and the wait.

What changes for Drive:

- A read is tried 4 times in all, as before. The waits are at most 0.5, 1 and 2 seconds, where they were 0.1, 0.5 and 1.5 seconds. A 408 is not tried again. A 429 or a 503 waits the `Retry-After` Google states.
- A write was never tried again. It is now tried again after a 429, or when the connection was never made.

### Testing against a fake

A base URL that sends the module to a fake now names one root for Drive and for Sheets. The fake in `packages/fake-channels` serves both from its root.

## 4. The forms module is removed

0.18 removes the `@lf/forms` module. A project that connects it stops at `listen-fire check`, which says the module is not installed.

Why: it was an experiment that was never used. Embedders build their own page, and modules for existing form products can come instead.

Replace it with buttons on a message, or with a module of your own that serves a page (`docs/writing-a-module.md`). The texts of `MOV_CALLBACK_RETIRED` and of `listen-fire call` now point at those two, where they pointed at a form. The codes keep their names.

## 5. Telegram without linked identities

0.18 removes the linked identities from the Telegram module. A direct message is now written to a chat id.

Why: the linking handshake and the table it filled belong to the hosted platform, and every host in this repository refused the door that reads the table. A host that keeps such a table can offer it in a module of its own.

### What is removed

- The `Linked User` type and the `Linked Users` collection.
- A message's `Sender` edge, which led to its Linked User.
- A message's `Sender Email` field, the address the sender had linked.
- Writing a message along a Linked User's `Messages` edge.

A message keeps `Sender Id`, `Sender Username` and `Sender First Name`. A program that names a removed type, edge or field fails `listen-fire check` with the ordinary error for a name the module does not have. There is no special message for it.

### What a program writes now

A direct message names its chat in `Chat Id`, written on the connection's own `Messages` edge. A private chat's id is the person's Telegram user id.

Before:

```
person = only(tg-[u:`Linked Users` WHERE u.Email == "ops@example.com"]->)
write person-[:Messages]-> { Text: "The nightly run finished clean." }
```

After:

```
write tg-[:Messages]-> { `Chat Id`: "42", Text: "The nightly run finished clean." }
```

A message that arrived shows the chat id in its `Chat Id`. Telegram delivers to a private chat only once that person has started the bot, and refuses the message otherwise.

A reply is written as before, `write m-[:Replies]-> { Text: "…" }`, and takes its chat from the message. A reply that names a `Chat Id` is refused.

A program that read `Sender Email`, or passed it to a team check, needs another way to say who the sender is. Compare `Sender Id` with the ids you expect, or look the person up in a store of your own.

## 6. The built in parts are named for their role

A module that fills a role is now written `role=@scope/name`, and the parts built into listen-fire have new names under `@builtin/`. No program changes. The names to change are in `lf.yaml` and in stored secrets.

Why: a module that fills a role is now named for it, so an adapter can take a name such as `@lf/postgres` beside `limiter=@lf/postgres`, and a name under `@builtin/` cannot be installed.

The roles are `models`, `judge`, `store`, `files`, `limiter`, `browser`, `wake`, `ocr`, `secrets` and `movements`. Under `core:` in `lf.yaml` the key is the role, as before, and the value is the plain name. Everywhere else the role leads the name and `=` joins them: `listen-fire connect store=@builtin/postgres`, a key in `lf.lock`, a folder under `lf-modules/`, a secrets entry's `module:`.

| before 0.18 | under `core:` | written form |
|---|---|---|
| `@lf/judge` | `judge: "@builtin/none"` | `judge=@builtin/none` |
| `@lf/sqlite-store` | `store: "@builtin/sqlite"` | `store=@builtin/sqlite` |
| `@lf/postgres-store` | `store: "@builtin/postgres"` | `store=@builtin/postgres` |
| `@lf/local-files` | `files: "@builtin/local"` | `files=@builtin/local` |
| `@lf/memory-limiter` | `limiter: "@builtin/memory"` | `limiter=@builtin/memory` |
| `@lf/file-secrets` | `secrets: "@builtin/file"` | `secrets=@builtin/file` |
| `@lf/folder-movements` | `movements: "@builtin/folder"` | `movements=@builtin/folder` |

### An old name is refused with its new one

Nothing is read under an old name in silence.

- In `lf.yaml`, a project whose file says `core: { store: "@lf/postgres-store" }` stops at load. `check` and `run` print: `lf.yaml: core.store: "@lf/postgres-store" was the name of the built in store part before listen-fire 0.18. It is now store=@builtin/postgres: write core: { store: "@builtin/postgres" }. (BUILTIN_NAME_RETIRED)`. The fix is that line of `lf.yaml`.
- A secrets entry that names an old name is refused when that part reads its settings (`BUILTIN_NAME_RETIRED`), and `listen-fire check` counts it as an error. A deployment that sets `LF_SECRET__POSTGRES_STORE__EXTERNAL=@lf/postgres-store` gets: `the secrets entry "postgres_store" names @lf/postgres-store, the name of the built in store part before listen-fire 0.18. It is now store=@builtin/postgres: change the entry's external: to store=@builtin/postgres (in the environment, LF_SECRET__POSTGRES_STORE__EXTERNAL=store=@builtin/postgres).` Change the value of the entry's `module:` or `external:` field to the written form; in the environment that is `LF_SECRET__<ENTRY>__MODULE` or `LF_SECRET__<ENTRY>__EXTERNAL`. The entry keeps its own name and its other fields.
- `listen-fire connect @lf/postgres-store` is refused with the new name (`BUILTIN_NAME_RETIRED`), and `listen-fire connect @builtin/postgres` with the written form (`BUILTIN_NEEDS_ROLE`). `credential add --module` and `modules show` give the same two refusals when no module of that name is installed. `modules show` and `modules test` refuse an old built in name before they look at the release's own folder. `modules test` takes no adapter installed in a project by its name: test an adapter by giving its folder. An adapter that really is named `@lf/postgres-store`, with credentials that say `module: "@lf/postgres-store"`, is untouched.

`connect` now writes a built in part's entry under its role and name, such as `store_postgres`. This repository's example deployment (`deploy/lf`) names its entry `STORE_POSTGRES` for that reason.

### What else a project can meet

- A value under `core:` that names the role is refused: `core: { limiter: "limiter=@lf/postgres" }` gives `lf.yaml: core.limiter: write "@lf/postgres": the key gives the role. (MODULE_NAME_INVALID)`. Write `core: { limiter: "@lf/postgres" }`.
- In a settings file under `externals/`, a `name:` that starts with `@` must be a module name, `@scope/name` (`MODULE_NAME_INVALID`). A `name:`, `module:` or `component:` under `@builtin/` is refused (`MODULE_NAME_RESERVED`). A `name:` or `module:` with white space at its start or end is refused.
- Two modules that would read one secrets entry are refused when the project loads (`MODULE_NAME_TAKEN`). A project with its own module `externals/postgres` and the installed adapter `@lf/postgres` is one: both read the entry `postgres`. Rename the project's own module.
- A modules list entry's `name` is the plain name, and `role` is its own field. An entry whose `name` is `limiter=@lf/postgres` is refused (`MODULES_LIST_ENTRY_INVALID`).
- `add`, `install` and `modules publish` refuse a name under `@builtin/` (`MODULE_NAME_RESERVED`), and so does a registry entry whose manifest names one, when it is added. A lock key or a manifest under it is refused when the lock is read.
- A name starting `@lf/` grants nothing. A module shares the one Node host because it comes from the release's own folder, or because its `lf-external.yaml` says `trusted: true`.
- `add` fetches a module, and `connect` never does. For a module that is not installed, `connect` prints the `add` command.
- Every command that writes `lf.lock` writes format 2. 0.18 still reads format 1, which holds no role key, and `@listen-fire/embed` reads both. `listen-fire install --frozen` installs from a format 1 lock that differs from what would be written only in its format number, and leaves the file as it is. A 0.17 release refuses a format 2 lock by name (`LOCK_FORMAT_UNKNOWN`).
- A module whose manifest says `role` has the folder `lf-modules/<role>=@<scope>/<name>/`, and its entry in the modules list is `list/<role>=@<scope>/<name>.json`. A package says it with `"lf": { "role": "limiter" }`. This release can add and store such a module. It cannot run or publish one: `docs/contracts/module-lock.md` says which commands refuse it and how.

`docs/core-slots.md`, `docs/contracts/modules-list.md` and `docs/writing-a-module.md` have the rest.

## 7. Slack's lookup settings and exports

0.18 moves three environment variables of the Slack module into module settings, and removes two exports. No movement program changes.

Why: a module built as a WebAssembly file has no environment to read, and a client held for the whole process could not take the host's fetch.

### The settings

A delivery from Slack may need two lookups it does not carry: the channel's name and the app's bot user. Three settings bound those lookups. They were environment variables. Now they are settings an operator gives when connecting the module, and the module reads no environment variable:

| before | now | default |
|---|---|---|
| `SLACK_LOOKUP_TIMEOUT_MS` | `lookup_timeout_ms` | 2000 |
| `SLACK_LOOKUP_RETRIES` | `lookup_retries` | 0 |
| `SLACK_LOOKUP_FAILURE_CACHE_MS` | `lookup_failure_cache_ms` | 5000 |

The meaning is the same. A value that is not a whole number in range fails by the setting's name; it is not replaced by the default. To set one:

```
listen-fire connect @lf/slack --setting lookup_timeout_ms=3000
```

Give one `--setting <name>=<value>` for each. A variable left in the environment is ignored, with no message, so a host that relied on one runs with the default until the setting is given.

### The exports

A program that embeds listen-fire and imports `getSlackClient` or `slackLookupSettings` from `@listen-fire/slack` no longer finds them. Build a client with `createSlackClient({ token, baseUrl, fetch, lookup })`, which sends every request through the `fetch` it is given. `lookupSettingsFrom(settings)` turns an install's settings into the `lookup` value. The client's calls keep their names, nested as Slack documents them (`client.api.conversations.info({ channel })`). A failed call throws a `SlackApiError`; Slack's own error code is `error.data.error`, as before.

### Retries

The module no longer uses `@slack/web-api`. Every call is a form POST through the host's fetch, so a host that counts or limits requests sees them all. What changes for a host:

- A read that failed with a server error or a lost connection is tried up to 4 times in all, and all the waiting adds up to at most 20 seconds. The library tried up to 10 times over about half an hour, and it also retried a status such as 403, which now fails at once.
- A 429 waits the `Retry-After` Slack states when it is at most 120 seconds, up to 3 times in one call. Slack answers near 60 seconds on the methods that read a channel's history and a thread's replies. A longer `Retry-After`, or a fourth rate limit, fails the call at once, and the error names the method and the wait. One call's worst case is 3 waits of 120 seconds plus the 20 seconds above, under the 600 seconds a host gives one module call by default (`callTimeout` in `lf.yaml`). A program that reads many pages of history in one call can still pass that limit.
- A write (a message, a reaction, joining a channel, finishing an upload) is sent again only after a 429 or when the connection was never made. A write that failed any other way says it may have been applied.
- The calls for a delivery's lookups keep their rules: a time limit, no retries unless `lookup_retries` says so (a retry follows any status other than 200 or 429, as before), a rate limit fails at once, and a failure is remembered for `lookup_failure_cache_ms`.
- The text of an error that is not Slack's own may differ from the library's.

## 8. Affinity asks no model

0.18 removes every model call from the Affinity module. The module no longer guesses which company or person a write means, and no longer reshapes a name or an address.

Why: a module that asks a model cannot be an installed WebAssembly module, and a guess inside the module hides a judgement from the program.

### Which record a write lands on

A write that names no `unique by` finds the record by the module's own rules, in this order. A `match` on a company or a person must name a `unique by`, and a write may:

- A company: `unique by (Name)` or `unique by (Domain)`.
- A person: `unique by (Email)` or `unique by (`First name`, `Last name`)`.
- `unique by (FUZZY Name)` on a company, or `FUZZY` before a person's first or last name, sends near names to the judge when no rule finds a record (below).

The rules use the Name, Domain, Email and names the write carries, whichever of them `unique by` lists. A `unique by` that names a field Affinity cannot search, such as `HQ`, fails the run by name before a request is sent.

- A domain finds the company that holds it, or the company that holds its parent domain, compared without scheme, `www.`, trailing slash or case. So `https://www.acme.com/` and `app.acme.com` find the company holding `acme.com`.
- A domain never finds a company through another site on the same host. So `acme.substack.com` does not find the company holding `other.substack.com`, and `x.github.io` does not find the one holding `y.github.io`.
- A name finds a company in the workspace whose name is exactly the written one, with case, outer spaces and doubled spaces ignored and punctuation counted. So `acme`, and `Acme` with a space after it, find `Acme`, and `Acme Ltd` does not find `Acme Ltd.`.
- A name does not find a company that holds other domains and not the written one. So `{ Name: "Apollo", Domain: "apollo.com" }` does not find the `Apollo` that holds `apollo.io`: with `FUZZY Name` that company goes to the judge with the near names, and without it the write creates a new company. A company with no domain, or a write with no domain, finds by name as before.
- An email finds the person who holds it, case ignored.
- A first name and a last name find the person with exactly that first name and that last name, each compared on its own, case counted, outer spaces and doubled spaces ignored. A first name alone finds a person with no last name. When the write carries an email and that person holds only other emails, the write creates. So `Ada` `Veltha` with `ada@new.example` does not find an Ada Veltha who holds `ada@veltha.example`.
- More than one record fitting the rule that decides refuses the write, and the text names up to five of the records. A record in your workspace is preferred over one only on the global list, and a person who holds the email as their primary email over one who holds it as another email. So two companies named `Acme` refuse `{ Name: "Acme" }`; write the domain of the one you mean. For two people, write the email. Two companies that hold the same domain refuse the write too: before, it landed on whichever one Affinity's search returned first. Merge them in Affinity.
- A `match` that finds more than one record fails the run with the same refusal. Add the domain, or for a person the email, so one is found.
- A search reads every record Affinity holds for the name, domain or email, and only a record that fits the rule counts. A search that has read 5000 records with more to come refuses the write by name, and nothing is written: name a narrower `unique by`, or raise the setting `search_records`.
- Anything else creates a new record.

A write that finds an existing company or person does not rename it, and fills a company's domain only when it holds none. Two runs that write the same record at the same moment can both create it, unless the write names `unique by`.

A Person or Organization valued field written by name follows the same rules.

A domain is compared with each of the company's domains. So `Domain: "https://www.veltha.example/"` finds the company that holds `veltha.example`:

```
company = write crm-[:Organization]-> { Name: "Veltha", Domain: "https://www.veltha.example/" }
```

An email is compared with each address the person holds, case ignored. So `ADA@veltha.example` finds Ada when it is her second address:

```
founder = write crm-[:Person]-> { `First name`: "Ada", `Last name`: "Veltha", Email: "ADA@veltha.example" }
```

A company's name finds only a company in the workspace. A company of that name in Affinity's global data is not used, so the write creates the workspace's own. A company only on the global list is found by its domain, or when the judge picks it.

A name that only comes near makes a new record. Say the workspace holds `Acme Limited`. A write of `{ Name: "Acme Ltd" }` now creates a second company, `Acme Ltd`, where a model used to pick `Acme Limited`. To have a model choose, write `unique by (FUZZY Name)`: Affinity is searched for names that contain the written one, at most 10 of them (the setting `judge_candidates`) go to the host's judge, and the judge picks one, which the write updates, or none, which creates:

```
company = write crm-[:Organization]-> { unique by (FUZZY Name), Name: "Acme" }
```

A name that contains the written one is found, so `Acme` finds `Acme Limited`, and `Acme Ltd` does not find `Acme`.

A program that holds a messy name cleans it with extraction before the write (below). A program that must not create a record reads first and decides. A `match` on a company or a person with no `unique by` now fails `listen-fire check` (`MOV_MATCH_NO_IDENTITY`), so name one:

```
company = match crm-[:Organization]-> { unique by (Name), Name: lead.company }
if (company != null) {
  write company-[:Notes]-> { Content: lead.summary }
}
```

### A name is searched as written

The module no longer strips a title or letters after a name. `Dr Ada Veltha PhD` is searched as it is, and does not find `Ada Veltha`. Clean the name in the program first (below).

### A person is written by first and last name

`Full name` is read only. A program reads it and filters by it. A write names `First name` and `Last name`, in what it sets and in what it matches by. `listen-fire check` refuses a set or a match that names `Full name` with the ordinary error for a field the type does not have.

Before:

```
write crm-[:Person]-> { `Full name`: "Jane Doe" }
person = match crm-[:Person]-> { `Full name`: "Jane Doe" }
```

After:

```
write crm-[:Person]-> { `First name`: "Jane", `Last name`: "Doe" }
person = match crm-[:Person]-> { unique by (`First name`, `Last name`), `First name`: "Jane", `Last name`: "Doe" }
```

A program that holds one text splits it with extraction first (below). The module compares the two names joined by one space with the exact name of a person Affinity holds, so the write above updates the existing Jane Doe when no email finds another person.

### A location is a record

A location field takes a record of `street_address`, `city`, `state`, `country` and `continent`. Each key is optional, and each is text or null.

Before:

```
write crm-[:Organization]-> { Name: "Veltha", Domain: "veltha.example", HQ: "London, UK" }
```

After:

```
write crm-[:Organization]-> { Name: "Veltha", Domain: "veltha.example", HQ: { city: "London", country: "United Kingdom" } }
```

The checker sees a location field as `json`, so text passes `listen-fire check`. The run refuses it before that write changes anything, with a message that names the five keys. Earlier writes of the run stand.

### A value Affinity cannot take fails the write

Before, these were dropped and the write reported success. Now each fails the write by name, before anything is sent:

- an option a ranked dropdown does not have (one added in Affinity since the module last read the field list is found);
- text that is not a number or a date, where the field takes one;
- a list's field written on the company rather than its entry on that list;
- a note with empty `Content`, and a write along `Files` with no `File`.

A field written as `null` or `""` is cleared, where before it was left as it was.

### Cleaning a name or a place before the write

A name or a place that arrives as loose text is read into its parts by extraction, in the program:

```
node PersonName: "the person's name, without titles or letters after it" {
  first: <text> "the given name"
  last: <text> "the family name"
}

name = extractOne([m.Body], PersonName)
write crm-[:Person]-> { `First name`: name?.first ?? "", `Last name`: name?.last ?? "" }
```

A place is the same, with a node whose fields are the location's keys.

### Embedding the module

A program that embeds the module no longer passes it `ctx.models`. The package no longer depends on `@listen-fire/anthropic`.

## 9. Postgres addresses require TLS unless they say `sslmode=disable`

Every Postgres address listen-fire reads, the store's and the `url` of `limiter=@lf/postgres` alike, treats `sslmode` by one rule. No `sslmode` reads as `verify-full`. `prefer`, `require`, `verify-ca` and `verify-full` all require TLS and check the certificate's chain and host name. Plain text is sent only when the address says `sslmode=disable`.

Why: an address with no mode, or with `prefer`, fell back to plain text, so a password could be sent in it; `require` skipped every check, and `verify-ca` the host name.

What to do, for each case it touches:

- **A database without TLS** (a container, a local database): end the address with `?sslmode=disable`, or turn TLS on at the database. The refusal says so: "From 0.18.0 an address without sslmode=disable requires TLS".
- **`sslmode=require` with a certificate from a private authority** (it was accepted unchecked): name the authority's PEM file in the address, `sslrootcert=/path/to/ca.pem`. For `limiter=@lf/postgres`, give the install field `lf_tls_roots` the path instead.
- **`sslmode=verify-ca` with a certificate whose name does not match the host in the address**: connect by a host name the certificate lists, or have the certificate list the name the address uses.

## 10. The Anthropic client is a module you add

Before 0.18, `extract(…)` and `extractOne(…)` went to an Anthropic client built into listen-fire, with its key in the secrets entry `anthropic`. listen-fire 0.18 builds no model client in. The same client is the installed module `models=@lf/anthropic`, and a project names it in `lf.yaml`. No program changes.

Why: the release bundles no module, and this one needs no Node.

A project whose programs ask a model is refused by `check` and before any run until the module is added. The error names the line that asks and the three steps:

```
movements/named.mvt:15:10: this program asks a model (extractOne), and nothing fills the models role: listen-fire add models=@lf/anthropic, then listen-fire connect models=@lf/anthropic, and write core: { models: "@lf/anthropic" } (MODELS_ROLE_EMPTY)
```

A judge module that asks a model, such as `judge=@lf/model`, is refused the same way, at `lf.yaml`. A project that asks no model needs nothing.

From 0.18.1, listen-fire cannot tell whether a module that declares `models` (`capabilities: [models]` in its `lf-external.yaml`, or a component whose manifest lists it) asks a model. So with the module added and no key given, the start of a run refuses each such module your programs use, whether or not it ever asks a model. A process plugin that declares nothing does not hold a project to it. Connect the module, or remove it. The refusal reads `the models role's module models=@lf/anthropic has no value for its setting api_key (Anthropic API key): run listen-fire connect models=@lf/anthropic (or set LF_SECRET__<ENTRY>__API_KEY on an entry whose module is models=@lf/anthropic) (ROLE_MODULE_NOT_READY)`.

1. `listen-fire add models=@lf/anthropic`.
2. `listen-fire connect models=@lf/anthropic`. It asks for `api_key` and writes the entry `models_anthropic`. To point it at a proxy or a fake, give `--setting base_url_override=<url>`: the setting `base_url` is now `base_url_override`.
3. In `lf.yaml`, write `core: { models: "@lf/anthropic" }`.
4. Remove the old entry `anthropic` from your secrets.

In containers and CI the environment names move with the entry:

| before 0.18 | from 0.18 |
|---|---|
| `LF_SECRET__ANTHROPIC__EXTERNAL=@lf/anthropic` | `LF_SECRET__MODELS_ANTHROPIC__MODULE=models=@lf/anthropic` |
| `LF_SECRET__ANTHROPIC__API_KEY` | `LF_SECRET__MODELS_ANTHROPIC__API_KEY` |
| `LF_SECRET__ANTHROPIC__BASE_URL` | `LF_SECRET__MODELS_ANTHROPIC__BASE_URL_OVERRIDE` |

Run `listen-fire connect models=@lf/anthropic` once with them set.

`listen-fire upgrade` makes none of these changes: the module must be added, and the entry moved, by hand.

### The names of 0.17 are refused with the new ones

- A secrets entry that still names the old client, such as `anthropic` with `external: "@lf/anthropic"`, is refused by `check` and before any run of a program that asks a model, until the entry `models_anthropic` exists:

  ```
  the secrets entry "anthropic" names @lf/anthropic, the Anthropic client listen-fire had built in before 0.18. It is now the installed module models=@lf/anthropic, whose settings are the entry "models_anthropic": run listen-fire add models=@lf/anthropic, then listen-fire connect models=@lf/anthropic, write core: { models: "@lf/anthropic" }, and remove the entry "anthropic" (in the environment, LF_SECRET__ANTHROPIC__API_KEY is now LF_SECRET__MODELS_ANTHROPIC__API_KEY with LF_SECRET__MODELS_ANTHROPIC__MODULE=models=@lf/anthropic, and LF_SECRET__ANTHROPIC__BASE_URL is now LF_SECRET__MODELS_ANTHROPIC__BASE_URL_OVERRIDE). (BUILTIN_NAME_RETIRED)
  ```

- `core: { models: "@lf/anthropic" }` names the installed module. Until it is added, `check` and `run` say so:

  ```
  lf.yaml: core.models: "@lf/anthropic" is not built in (the built in models parts: none), not installed as models=@lf/anthropic, and not a folder in the externals folder whose lf-external.yaml says `kind: core` and `name: @lf/anthropic`. To install it: listen-fire add models=@lf/anthropic, then listen-fire connect models=@lf/anthropic
  ```

### What else changes

- Model calls cost what they did, and a run's spend counts them. A cost line is labelled `model:claude-sonnet-5` where it was `anthropic/claude-sonnet-5`.
- `models=@lf/openai` and `models=@lf/gemini` are added the same way, for OpenAI and Gemini.
- A project that names no judge keeps `@builtin/none`, and nothing changes for it.
- `@listen-fire/judge-llm` is no longer in the release.
- A project whose `lf.yaml` names it the way the release's bundle allowed, `core: { judge: "@listen-fire/judge-llm" }` (or `"@lf/judge-llm"`), is refused by `check` and by `run`:

  ```
  /path/to/project/lf.yaml: core.judge: "@listen-fire/judge-llm" was the Node judge the release bundled before listen-fire 0.18, and the release no longer bundles it. Its replacement is an installed module: run listen-fire add judge=@lf/model, then write core: { judge: "@lf/model" }. (MODULE_NOT_INSTALLED)
  ```

  Run `listen-fire add judge=@lf/model` and write `core: { judge: "@lf/model" }`. The judge then asks a model through the models role, so that role must be filled and connected.
- The judge's model calls are charged to the run that asked, and the run's cap is checked before each one. `listen-fire add judge=@lf/model` needs no Node.
- `listen-fire --contract-models` is removed. `listen-fire --contract-models-slot` serves the installed module to the models slot's conformance cases.

## 11. A write that timed out needs `--force` to run again

A write to a module can end without the module's answer. For a module built as a WebAssembly component, its call ran past `callTimeout`, its copy was stopped, or the module trapped. For a module served as its own process, its request was sent and not answered within `callTimeout`. The write may have been made all the same. Such a failed run is now marked `writeFailed: mayHaveApplied`, as a write the module itself says may have been applied is. `listen-fire runs rerun <run>` then refuses it, and `listen-fire runs rerun <run> --force` runs it again. Before, the run carried no mark and ran again without a word, so the write could be made twice. A read that times out is not marked. A write that never reached a module served as its own process (connection refused, the process not there) is not marked either.

## 12. A run's limits count requests, and a cut walk fails

One limit used to stand for three costs: a run failed after 2,000 calls to modules, whatever the calls cost. A program that read three fields of each deal failed at 334 deals. In 0.18 each cost has its own limit. What to change:

- **The limit of a run counts requests to outside systems.** The default is 10,000 per run, across its waits, and a failed run says `RunRequestLimitExceeded`. A program that failed at 2,000 calls now runs further. To set another number, write `maxRunRequests` in `lf.yaml`, beside `maxRunCostUsd`. A value that cannot be read stops `listen-fire` when it starts, naming the setting. The failure `AdapterCallCeilingExceeded` is gone: change anything that looked for it. A run at the limit fails and does not wait; run it again. See [run limits](../contracts/run-limits.md#requests-to-outside-systems) for what counts.
- **Unset `REMOTE_ADAPTER_MAX_CALLS_PER_RUN`.** It is retired. A host that still sets it refuses every run, naming it. Put the number in `maxRunRequests` instead if you need one.
- **One answer from a module is refused above 16 MiB.** The failure is `ModuleAnswerTooLarge`, and before it the answer was read whole with no bound. To change the size, write `maxAnswerBytes` in `lf.yaml`, a number of bytes. A write whose answer is refused after the request was sent reads as one that may have been applied, so `--force` is needed to run it again ([section 11](#11-a-write-that-timed-out-needs---force-to-run-again)).
- **A walk a module cut at its own ceiling fails.** A module may say its list was cut and holds more. A walk with no `LIMIT`, or one it did not reach in an order the module applies, now fails with `MOVENG_WALK_CUT` where it used to end short without a word. Add a `LIMIT` with an `ORDER BY`, narrow the `WHERE`, or raise the module's ceiling setting. `listen-fire check` warns of such a walk before the run (`MOV_WALK_CEILING`). Gmail is the first: a walk of `Messages` stops at 100 messages unless the `search_ceiling` setting is raised; `search_pages` bounds the pages one walk reads.
- **A store module answers `runs.requests` and `runs.addRequests`.** A store module built outside this repository must add the two methods ([the store slot](../contracts/store-slot.md)). A run fails by name when it does not. The Postgres store adds a column in its migration 23.
- **A walk's kept records count while it fetches.** A walk that keeps more than `MOVEMENT_MAX_COLLECTION_ITEMS` records (1,000,000 by default) fails while it fetches, naming the walk, instead of after every record is in memory.

The embed host and the fragment API have no request limit in 0.18.

## 13. A private key in an ordinary credential field is refused

A value shaped like a private key (a PEM block, or Google's key file) in any field of a credential other than the key field of a `jwtBearer` credential, or in a setting of an adapter, now fails the call before it is sent, in listen-fire, `@listen-fire/embed`, `@listen-fire/module-kit` and `@listen-fire/engine`. The failure reads `PRIVATE_KEY_IN_FIELD: the field service_account_json holds a private key; acme is sent every field but private_key`.

- **Who is affected.** An operator or an embedder that keeps a PEM in an ordinary credential field, such as a `static` credential's `service_account_json`.
- **What to do.** Use a module that declares a `jwtBearer` credential and put the key in its key field: the host then signs, and the module is sent the token and never the key. [Signing in with a key](../contracts/signing-in-with-a-key.md) says how.
- **Not affected.** A role module that declares no credential (the three older Google role modules) still reads a Google key as a setting.

## 14. The host's own events are the unit `system`

A program that hears when another run fails, or when a wait loses its record, listened to the module `@lf/system`. In 0.18 those events are the unit `system`, built into listen-fire like `cron` and `manual`. It is in every file with no import and no connect line, and it needs no Node.

Before:

```
import { `@lf/system` as system } from adapters

sys = connect system

function report(e: <sys-[:Events]->>) {
  return "${e.Automation} failed: ${e.Reason}"
}

listen to sys-[e:Events WHERE e.Kind == "Run Failed"]-> fire report
```

Now:

```
function report(e: <system-[:Events]->>) {
  return "${e.Automation} failed: ${e.Reason}"
}

listen to system-[e:Events WHERE e.Kind == "Run Failed"]-> fire report
```

- **What to delete.** The import of `@lf/system`, the `connect` line, and the folder `externals/system` that `listen-fire connect @lf/system` made.
- **What to write.** `system-[e:Events WHERE …]->` wherever you wrote `sys-[…]->`. The `Events` edge, the `Event` fields and the kinds are the same.
- **What `listen-fire` says until you do.** `check`, `run`, `drain` and `serve` refuse a file that still imports or connects the module, at its line: `movements/report.mvt:1:1 error MODULE_RETIRED @lf/system is no longer a module: the host's own events are the unit system, in every file's scope with no import or connect. Delete the import and the connect line, and write system-[e:Events WHERE …]-> where you wrote sys-[…]->.` An import of `system` from adapters, and `connect system` with no import, name the package `@lf/system` too and are refused the same way. `connect`, `add` and `modules publish` refuse the name with the same message, and the bundled list no longer shows it. A folder under `externals/` that still runs it is refused when the project is read. `listen-fire upgrade` does not rewrite these lines.
- **What stays.** `pollEvery: { system: 10s }` in `lf.yaml` still sets how often it is polled. A failure is reported once it is 10 seconds old.
- **The release carries no `system` module.** `listen-fire modules` does not list it and the bundle has no `system` folder, so `listen-fire connect @lf/system` has nothing to install.
- **If you embed the engine.** `createEmbeddedHost` has the unit with no change to your modules. It reports nothing until you hand it facts: call `systemEvents` on your own schedule and `dispatch` its arrivals under the adapter type `system` ([Embedding](../embedding.md#telling-programs-what-happened-to-the-host)). A module you register under the adapter type `system`, such as one written for `@lf/system`, replaces the unit, so a host that already registers one keeps working.

## 15. `connect` asks only for what a module has no default for

`listen-fire connect <module>` used to ask one question for every setting a module declares optional, and showed the default. 0.18 modules declare many such settings (every limit has one), so connecting Slack would have meant twelve questions that all end in a return. Now a setting the module declares optional is not asked about.

An optional setting that is a secret has no default, so `connect` still asks for it at a terminal, with hidden input (return skips it). Under `--yes`, or with input that is not a terminal, it is not asked and not required: the line after the connect says how many were not asked, and `--setting <name>=<value>` gives one.

- **What a person sees.** The questions that remain are the ones with no default: a key, a secret, a setting the module requires. After the connect there is one line, for example `resend: 2 settings are at the default (not asked about); listen-fire modules show resend lists them; to change one: listen-fire connect resend --yes --setting <name>=<value> (--setting <name>= puts it back to the default)`.
- **What is stored.** Nothing for a setting left at its default. The module reads its own default each time it runs, so a later release that changes the default changes it for this connection too. Connecting again keeps a setting you gave earlier.
- **Change one later.** `listen-fire connect <module> --yes --setting <name>=<value>`. No key or secret is typed again: what is stored is kept. `--setting <name>=` removes the stored value, which puts the setting back to its default. A name the module does not declare is refused by name and nothing is written. A module that fills a role can refuse a value it cannot read at connect, by the setting's name, and writes nothing. An adapter reads its settings when it runs, and fails that run by the setting's name.
- **Which settings there are.** `listen-fire modules show <module>` lists each setting, marks the optional ones, and prints the label, where the module names the default.
- **A script that answered them.** A script that piped a blank line for each optional setting pipes fewer lines now: pipe none for them. A blank line left over is read as the answer to the next question. A script that gives `--setting <name>=<value>` is unchanged, and so is `--yes`.
- **A script that answers in order.** `connect` now asks a module's credential questions (its webhook secret, its OAuth app's client id, client secret and redirect port) before the module's own settings. A script that pipes answers to `connect` for a module with both settings and an OAuth app puts the settings' answers after the OAuth app's.

## 16. Four Node modules are installed by you

The Cloud Tasks wake module, the models module (Claude on Vertex, Gemini on Google Cloud, and its Gemini OCR install), the Document AI OCR module and the S3 files module no longer come with listen-fire. Each is an npm package published from a repository of its own: `@listen-fire/wake-cloud-tasks`, `@listen-fire/models`, `@listen-fire/document-ai` and `@listen-fire/s3-files`.

- **Who is affected.** A project that names one of the four in `lf.yaml` and builds on the Docker image or the release archive. The image's `externals/` folder no longer has the entries `s3_files`, `models`, `models_ocr`, `document_ai` and `wake_cloud_tasks`.
- **What to do.** Install the npm package into `externals/<name>/`, copy the package's `lf-external.yaml` to `externals/<name>/lf-external.yaml`, and keep the name in `core:` as before. The package's README and `deploy/lf/README.md` show the steps.
- **What stays.** How a project names and connects the four, and how listen-fire starts a module from `externals/<name>/lf-external.yaml`.

## 17. WhatsApp through Meta only

`@lf/whatsapp` reaches WhatsApp one way, through Meta's Cloud API. The way through Twilio is removed.

- **A connection that went through Twilio stops working.** Connect `@lf/whatsapp` again with a Meta access token and the id of the phone number it sends from.
- **A credential that still holds a Twilio account** (the field `twilioAccountSid`, not empty) is refused when it is first used. The error names the field, never its value. A field that is present but empty is ignored.
- **What is gone with it.** The module no longer reads a Twilio webhook or a Twilio media address, and it has no `TWILIO` trigger kind.

## 18. The Postgres limiter is a module you add

The Node process for the Postgres limiter (`@listen-fire/postgres-limiter`) is gone. The limiter kept in Postgres is the installed module `limiter=@lf/postgres`. A project that names `postgres_limiter` under `core: { limiter: }` is refused by `check` and by `run`, with the commands to run (`LIMITER_NODE_RETIRED`).

1. `listen-fire add limiter=@lf/postgres`.
2. `listen-fire connect limiter=@lf/postgres`. It asks for `url` (and `schema` if yours was not the default), writes the entry `limiter_postgres`, and creates the module's two tables.
3. In `lf.yaml`, write `core: { limiter: "@lf/postgres" }` and delete the old `externals/postgres_limiter` folder.

- **The environment moves.** `LF_SECRET__POSTGRES_LIMITER__EXTERNAL=postgres_limiter` with `LF_SECRET__POSTGRES_LIMITER__URL` becomes `LF_SECRET__LIMITER_POSTGRES__MODULE=limiter=@lf/postgres` with `LF_SECRET__LIMITER_POSTGRES__URL` (and `__SCHEMA`). Run `listen-fire connect limiter=@lf/postgres` once with it set.
- **The connection string is read the module's way.** `ssl=true` is refused by name, and so is `sslrootcert`: give the install field `lf_tls_roots` a path to a PEM file instead. Its `sslmode` follows section 9.
- **The counts do not carry over.** The module keeps a token bucket in the table `limits`. The two limiters share only the `throttles` table, so a vendor's hold set by either is seen by both. While old and new workers run side by side, together they can pass the limit: for "900 a minute", up to 900 from the old workers and up to 854 from the new ones.
- **The old tables stay.** Once every worker runs the module, drop them: `drop table lf_postgres_limiter.buckets, lf_postgres_limiter.calls, lf_postgres_limiter.permits;`. Do not drop the schema, which holds the module's own tables.

## 19. Files: a `fire` stores them, a failed read fails, unused ones are deleted

- **A `fire` that passes a file stores it when it runs.** Before, the later run asked the file's module on its first read. Now a `fire` fails, and starts no run, when the module that owns the file is not connected there, is connected more than once, or the vendor refuses the file. Connect the module in the project that fires, or fire with a file the project holds.
- **A read of a file whose bytes cannot be had fails the step.** Before, the program was given null and the trace held a warning. Now the step fails and names the file. To go on past a file it cannot read, read it inside `map`, `filter` or `all` with `onError: "warn"` (or `"ignore"`):

  ```
  texts = map(files, (f) => {
    return File.read(f)
  }, { onError: "warn" })
  ```

- **A stored file that nothing mentions is deleted.** A file older than 24 hours is deleted once the run that stored it is over and nothing in the project's database mentions its id. A handle copied into another system as text is not a mention. A copy made for a vendor to fetch by URL is deleted 24 hours after it was made. Keep the file value in a record, or store the file again when it is needed.
- **A file over 100 MB stored before this release is refused** when a module, a read of its text or a copy for a vendor asks for it. It stays in the store.
- **A credential field named `baseUrl` no longer lends its address by that name.** A module names the field that holds its address in its package, `"lf": { "addressField": "baseUrl" }`. A module pinned in `lf.lock` before this release lends nothing from `baseUrl` until it is added again: run `listen-fire add` for it.

## 20. A module written outside this repository

A project that runs a module of its own, or one from another publisher, meets these. The modules in this release already follow them.

- **The limiter slot's wire carries lengths of time.** A throttle says `{ key, forMs }` where it said `{ key, until }`, and a refusal says `{ granted: false, retryAfterMs }` where it said `retryAt`. A limiter of the earlier wire is refused by name; rebuild it ([the limiter slot](../contracts/limiter-slot.md)). A `limiter.acquire` with no `holdMs` is refused as `bad_request`.
- **A declared rate is a token bucket.** A module that declares `calls` per `per` sends a burst and then a steady rate, about 70% of the declared rate by default, so a long loop is slower. A module may set `burst` beside `calls` and `per`.
- **A models module is always sent `maxTokens` and `maxContinuations`.** A module still cut off after them answers `truncated: true` ([the models slot](../contracts/models-slot.md)).
- **A WebAssembly component may make no web request while it answers its `manifest` call**, and may declare at most 16 limits. An external's name may not contain `|`: rename its folder under `externals/`.
- **On a Postgres store a module is told the team's id as the tenant**, in every command and run, where commands outside a run told it `local`. What a module kept under `local` is not found by those commands.
- **A role module that runs as a Node process** is held to the answer size of a WebAssembly one, in every role but store and movements (`ROLE_ANSWER_TOO_LARGE`).

## 21. What else a program meets in the modules

The modules shipped from this repository read a list to its end or fail by name, where they used to cut it short. A write answered with a server error, or whose answer was lost, is sent once and fails as one that may have been applied, so `listen-fire runs rerun` needs `--force` ([section 11](#11-a-write-that-timed-out-needs---force-to-run-again)). Each module's `CHANGELOG.md` has the whole list.

- **Every module that takes a file** (Attio, Dropbox, Slack, Telegram, WhatsApp, Mailgun, Resend): under Node, a file argument fails on first use. Run the module as the WebAssembly component `listen-fire add` installs. A file made from a web address has no length, and Attio, Affinity and Slack refuse it before anything is sent: pass a stored file or one from a module.
- **Affinity.** A `match` on a company or person needs a `unique by` (`MOV_MATCH_NO_IDENTITY`). Two records that fit equally refuse the write: merge them in Affinity. A failed search, a refused domain or note, or a value Affinity cannot take fails the write by name. A custom field that points at people or companies is write only. A search past `search_records` (5000) refuses the write. A read of `Interactions` covers five years, or fails until `interaction_windows` is raised. A refused API key fails at once for 10 seconds: reconnect the credential.
- **Attio.** A write whose search fails, or finds more than 10 records, fails: narrow the `unique by` or raise `judge_candidates`. An object with more than 10,000 attributes fails to read until `attribute_pages` is raised.
- **Dropbox.** A folder read returns every entry or fails: raise `folder_pages`.
- **Gmail.** A walk of `Messages` over more than 100 messages with no `LIMIT` it reaches fails: add a `LIMIT`, narrow the `WHERE`, or raise `search_ceiling`; a `LIMIT` above 100 is refused. A resync reads every page or fails the poll (`resync_pages`, default 100). A message Gmail's search still misses after `pending_grace_seconds` is delivered, and that setting must be from 300 to 86,400. `To`, `Cc`, the sending mailbox and a reply's `From` must each be one plain address, a name may not hold `"`, `\` or `@`, and a `Subject` may not hold a line break. A reply to a message whose ids are not plain ids is refused: send a new message. The text of an HTML message can differ, and a cut `Body` ends with another closing line (Mailgun and Resend too).
- **Google Drive.** A connection set to one spreadsheet names its edges `Cells` and `Named Cells`. A read along `Copies` is refused (`MOV_WRITE_ONLY_EDGE`). `spreadsheet:` must match the granted spreadsheet's name exactly. A write that names no spreadsheet fails when two granted spreadsheets hold a table of that name. A row appended to a plain tab keeps text as text, so `=…` is no formula. The module has no Node form, so grants kept in a served module's state folder are lost: write them to `Grants` again. A program that still names `google_sheets` gets `MOV_ADAPTER_RETIRED`.
- **Mailgun.** A post older than five minutes is refused: raise `signature_max_age_seconds` if the clock is behind. A post whose files come inline (a forward route) is refused: use a store route.
- **MCP.** A created record's id has another form, so an id kept from before does not match a new one. A tool call that changes things is not sent again after a `503`.
- **Slack.** `Members`, `Users` and a walk of `Messages` read in full or fail: add a `LIMIT`, a time bound, or raise `history_pages`, `user_pages` or `member_pages`. A message with an `@[Name]` mention fails the write when members or users cannot be read in full. A lookup setting that is not a whole number in range fails by name.
- **Telegram.** A write to `Messages` with no `Chat Id`, or a reply with one, fails `check`. A reply write's handle is a `Reply`: type a parameter as `<m-[:Replies]->>`.
- **WhatsApp.** A media handle the module did not issue is refused (`HandleNotIssuedError`).

## 22. Every adapter is installed with `listen-fire add`

The download carries no adapter module, and no plugin but `web`. Each module comes from the modules list.

- **A new connection.** Run `listen-fire add <name>`, then `listen-fire connect <name>`.
- **A project connected under 0.17.** Its `externals/<name>/lf-external.yaml` names a module the download used to carry, such as `component: "@lf/airtable"`, and `lf.lock` has no entry for it. `check` and `run` refuse it: `external "airtable": @lf/airtable is not among this release's modules (<folder>). Run listen-fire add @lf/airtable, then run the command again.` Run `listen-fire add @lf/airtable`, then the command again.
- **A module that is not on the list yet.** `listen-fire add` says the module is not in the modules list (`MODULE_NOT_LISTED`). Keep the project on 0.17.2 until the module is listed.
