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
