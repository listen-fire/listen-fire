# Migrating to 0.18

## Google Sheets is part of Google Drive

0.18 removes the `@lf/google-sheets` module. The `@lf/google-drive` module now reads and writes spreadsheets too. One connection to Google Drive reaches Drive's folders and files and the spreadsheets granted to it.

### What a program writes now

A program connects `google_drive` where it connected `google_sheets`. Nothing else in it changes:

- The record types keep their names: `Spreadsheet`, `Cell`, `Named cell`, and each spreadsheet's tables, tabs and named cells, such as `` `Companies (table)` ``.
- The edges and fields keep their names.
- The `spreadsheet:` argument stays, and means what it meant.

Before:

```
pipeline = connect google_sheets using acme { spreadsheet: "Pipeline Sheet" }
```

After:

```
pipeline = connect google_drive using acme { spreadsheet: "Pipeline Sheet" }
```

A connection given `spreadsheet:` offers only that spreadsheet's tables, tabs and cells, as before. A connection without it offers Drive's `Folders` and `Files` and the `Spreadsheet` collection.

A program that still names `google_sheets` fails `listen-fire check` with the ordinary error for a module that is not installed. There is no special message for it. The fix is the rename above.

### Connecting the module and signing in again

The project's sign in to Google Sheets does not carry over. It belonged to the removed module. Connect Google Drive and sign in again:

```
listen-fire connect @lf/google-drive
listen-fire credential add --module @lf/google-drive <name>
```

Use the name your programs give after `using`, so they need no other change. If the project already connects `@lf/google-drive`, its credential reaches the spreadsheets as well, and the second command is not needed.

The spreadsheets a Sheets connection was granted are not carried over either. Grant them to the Google Drive connection again, where your host offers Google's picker.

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

## Slack's lookup settings and exports

0.18 moves three environment variables of the Slack module into module settings, and removes two exports. No movement program changes.

### The settings

A delivery from Slack may need two lookups it does not carry: the channel's name and the app's bot user. Three settings bound those lookups. They were environment variables. Now they are settings an operator gives when connecting the module, and the module reads no environment variable:

| before | now | default |
|---|---|---|
| `SLACK_LOOKUP_TIMEOUT_MS` | `lookup_timeout_ms` | 2000 |
| `SLACK_LOOKUP_RETRIES` | `lookup_retries` | 0 |
| `SLACK_LOOKUP_FAILURE_CACHE_MS` | `lookup_failure_cache_ms` | 5000 |

The meaning is the same. A value that is not a whole number in range is the default. To set one:

```
listen-fire connect @lf/slack --setting lookup_timeout_ms=3000
```

Give one `--setting <name>=<value>` for each. A variable left in the environment is ignored, with no message, so a host that relied on one runs with the default until the setting is given.

### The exports

A program that embeds listen-fire and imports `getSlackClient` or `slackLookupSettings` from `@listen-fire/slack` no longer finds them. Build a client with `createSlackClient({ token, baseUrl, fetch, lookup })`, which sends every request through the `fetch` it is given. `lookupSettingsFrom(settings)` turns an install's settings into the `lookup` value. The client's calls keep their names, nested as Slack documents them (`client.api.conversations.info({ channel })`). A failed call throws a `SlackApiError`; Slack's own error code is `error.data.error`, as before.

### Retries

The module no longer uses `@slack/web-api`; every call is a form POST through the host's fetch. What changes for a host:

- A read that failed with a server error or a lost connection is tried up to 4 times in all, and all the waiting adds up to at most 20 seconds. The library tried up to 10 times over about half an hour, and it also retried a status such as 403, which now fails at once.
- A 429 waits the `Retry-After` Slack states when it is at most 120 seconds, up to 3 times in one call. Slack answers near 60 seconds on the methods that read a channel's history and a thread's replies. A longer `Retry-After`, or a fourth rate limit, fails the call at once, and the error names the method and the wait. One call's worst case is 3 waits of 120 seconds plus the 20 seconds above, under the 600 seconds a host gives one module call by default (`callTimeout` in `lf.yaml`). A program that reads many pages of history in one call can still pass that limit.
- A write (a message, a reaction, joining a channel, finishing an upload) is sent again only after a 429 or when the connection was never made. A write that failed any other way says it may have been applied.
- The calls for a delivery's lookups keep their rules: a time limit, no retries unless `lookup_retries` says so (a retry follows any status other than 200 or 429, as before), a rate limit fails at once, and a failure is remembered for `lookup_failure_cache_ms`.
- The text of an error that is not Slack's own may differ from the library's.

## Email is one module per provider

0.18 removes the `@lf/email` module. Mail received through Resend comes from `@lf/resend`, and mail received through Mailgun from `@lf/mailgun`.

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

A program that still names `@lf/email` fails `listen-fire check` with the ordinary error for a module that is not installed. There is no special message for it. The fix is the change above. A short name was never a way to connect an installed module, so `connect email`, `connect resend` and `connect mailgun` fail too: with `@lf/resend` installed, `connect resend` is refused with the package name as the fix, and with nothing installed the name is "no adapter here".

### Connecting the module again

The project's `email` connection and its credential do not carry over. For Resend:

```
listen-fire add @lf/resend
listen-fire connect @lf/resend --webhook-secret <the webhook's whsec_ secret>
listen-fire credential add --module resend mail
```

The credential asks for `apiKey`, a Resend API key, and `baseUrl`, left empty for Resend's own API.

For Mailgun:

```
listen-fire add @lf/mailgun
listen-fire connect @lf/mailgun --webhook-secret <your HTTP webhook signing key>
listen-fire credential add --module mailgun mail
```

The Mailgun credential is for attachments. It asks for `apiKey` and `sendingDomain`, the domain the mail is received on. Leave both empty when the program reads no attachments, and skip the last command.

Then point the provider at the new connection: the webhook in Resend, or the route in Mailgun, sends to the address `listen-fire serve` prints for it.

A project that received mail from both providers at one door now has two connections, each with its own door and secret. Each module refuses a request signed by the other provider.

### What else changes

- Neither module reads the process environment. A deployment that set `INBOUND_EMAIL_ADDRESS`, `RESEND_API_KEY`, `MAILGUN_API_KEY`, `MAILGUN_SENDING_DOMAIN` or `OUTBOUND_EMAIL_FROM` for email puts the keys in the connection's credential and its webhook secret instead.
- The code that sent mail is removed. No program could call it.
- Runs and deliveries kept under `email` are not moved. An attachment that a kept run holds is not fetched by the new module. Mail that arrives after the change is not affected.

## Telegram without linked identities

0.18 removes the linked identities from the Telegram module. A direct message is now written to a chat id.

### What is removed

- The `Linked User` type and the `Linked Users` collection.
- A message's `Sender` edge, which led to its Linked User.
- A message's `Sender Email` field, the address the sender had linked.
- Writing a message along a Linked User's `Messages` edge.

A message keeps `Sender Id`, `Sender Username` and `Sender First Name`. A program that names a removed type, edge or field fails `listen-fire check` with the ordinary error for a name the module does not have. There is no special message for it.

Why: the linking handshake and the table it filled belong to the hosted platform, and every host in this repository refused the door that reads the table. A host that keeps such a table can offer it in a module of its own.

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

## Affinity asks no model

0.18 removes every model call from the Affinity module. The module no longer guesses which company or person a write means, and no longer reshapes a name or an address.

Why: a module that asks a model cannot be an installed WebAssembly module, and a guess inside the module hides a judgement from the program.

### Which record a write lands on

A write still names no `unique by`. The module finds the record by its own rules, in this order:

- A company is found by its domain, then by its exact name in the workspace.
- A person is found by an email they hold, then by their exact first and last name.
- Anything else creates a new record.

The domain is compared without its scheme, `www.` or a trailing slash, and with any of the company's domains. So `Domain: "https://www.veltha.example/"` finds the company that holds `veltha.example`:

```
company = write crm-[:Organization]-> { Name: "Veltha", Domain: "https://www.veltha.example/" }
```

An email is compared with each address the person holds, case ignored. So `ADA@veltha.example` finds Ada when it is her second address:

```
founder = write crm-[:Person]-> { `First name`: "Ada", `Last name`: "Veltha", Email: "ADA@veltha.example" }
```

A company's name finds only a company in the workspace. A company of that name in Affinity's global data is not used, so the write creates the workspace's own.

A name that only comes near makes a new record. Say the workspace holds `Acme Limited`. A write of `{ Name: "Acme Ltd" }` now creates a second company, `Acme Ltd`, where a model used to pick `Acme Limited`.

A program that holds a messy name cleans it with extraction before the write (below). A program that must not create a record reads first and decides:

```
company = match crm-[:Organization]-> { Name: lead.company }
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
person = match crm-[:Person]-> { `First name`: "Jane", `Last name`: "Doe" }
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

The checker sees a location field as `json`, so text passes `listen-fire check`. The run refuses it before it writes anything, with a message that names the five keys.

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
