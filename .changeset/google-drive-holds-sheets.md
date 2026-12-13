---
"@listen-fire/google-drive": minor
"@listen-fire/fake-channels": patch
---

Google Sheets is now part of the Google Drive module. One connection to `google_drive` reads and creates Drive folders and files, and reads and writes the spreadsheets granted to it. Released with listen-fire 0.18, which removes `@lf/google-sheets`.

- Every record type, edge, field and argument keeps its name: `Folder` and `File` from Drive; `Spreadsheet`, `Cell`, `Named cell`, and each spreadsheet's tables, tabs and named cells from Sheets. The `spreadsheet:` argument stays.
- An instance given `spreadsheet:` stands at that spreadsheet and offers only its tables, tabs and cells, as the Sheets module did. Without it, the root has Drive's `Folders` and `Files` and Sheets' `Spreadsheet`.
- Both halves read one list of granted items. Drive reads every item; Sheets reads the spreadsheets.
- The module no longer uses `googleapis` or `exponential-backoff`. Both halves send plain requests through the host's fetch. An id in a request path is encoded, and an id or a name inside a Drive query has its quotes and backslashes escaped.
- A base URL override (the dev loop's fake) now names one root for Drive and for Sheets. The fake serves Sheets at its root as well as under `/sheets`.

Retries now follow module-kit's `retryingFetch`. What changed for Sheets, against its old loop:

- A request is tried 4 times in all, not 5.
- The waits between tries are at most 0.5, 1 and 2 seconds, where they were at most 0.5, 1.5, 4.5 and 13.5 seconds. All the waiting on one request adds up to at most 20 seconds.
- A 429 or a 503 now waits the `Retry-After` Google states. A wait that does not fit in what is left of the 20 seconds fails the call at once.
- A 501 is no longer tried again.
- A write is tried again only after a 429, or when the connection was never made. A write answered with a server error, or whose connection was lost after it was sent, now fails, saying it may have been applied. The old loop sent it again. This covers creating a spreadsheet, appending a row, writing a cell, naming a cell and sharing a spreadsheet.
- When the tries are spent, the error says the status, the tries and the wait, where it said "transient, retries exhausted".

What changed for Drive, against `googleapis`:

- A read (a listing, a file's fields, a download) is tried 4 times in all, as before. The waits were 0.1, 0.5 and 1.5 seconds; they are now at most 0.5, 1 and 2 seconds. A 408 is no longer tried again. A 429 or a 503 waits the `Retry-After` Google states.
- A write (a folder, an upload, a Doc, a copy) was never tried again. It is now tried again after a 429, or when the connection was never made.
- A failed request says what was asked, the status and what Google answered: `Google Drive: copying <id> failed: HTTP 404: …`.
