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
