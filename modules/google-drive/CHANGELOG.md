# @listen-fire/google-drive

## 0.13.0

### Minor Changes

- b48ee53: Google Sheets is now part of the Google Drive module. One connection to `google_drive` reads and creates Drive folders and files, and reads and writes the spreadsheets granted to it. Released with listen-fire 0.18, which removes `@lf/google-sheets`.
  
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

### Patch Changes

- Updated dependencies [a8f72ad]
- Updated dependencies [3486df5]
- Updated dependencies [dcfea4c]
- Updated dependencies [da15b56]
- Updated dependencies [338280c]
- Updated dependencies [f620748]
- Updated dependencies [5f367c4]
  - @listen-fire/module-kit@0.17.0

## 0.12.11

### Patch Changes

- ab76c34: Needs Node 24.20 or later: `engines.node` is `>=24.20.0 <25` (it was `>=22.23.4 <23`). The toolchain and its tests run on Node 24 only (the core's CHANGELOG, under its next patch).
- 72e3623: The package asks for zod 4.6.7, the version this repository already ran, where it asked for 4.1.12. An installed package no longer pulls in the older zod, and the types it ships (built against 4.6.7) type-check against the zod it installs.
- Updated dependencies [b31f04c]
- Updated dependencies [2e401e5]
- Updated dependencies [dd1d98e]
- Updated dependencies [9293add]
- Updated dependencies [626f59e]
- Updated dependencies [e228da3]
- Updated dependencies [b1784b5]
- Updated dependencies [ab76c34]
- Updated dependencies [ab76c34]
- Updated dependencies [72e3623]
  - @listen-fire/module-kit@0.16.0

## 0.12.10

### Patch Changes

- Updated dependencies [5bc85fb]
  - @listen-fire/google-sheets@0.13.0

## 0.12.9

### Patch Changes

- Updated dependencies [4516899]
- Updated dependencies [4bb86df]
- Updated dependencies [c7004f6]
  - @listen-fire/module-kit@0.14.0

## 0.12.8

### Patch Changes

- Updated dependencies [4c09d6a]
- Updated dependencies [faa7050]
- Updated dependencies [acec0bd]
- Updated dependencies [301dab3]
- Updated dependencies [3c2774e]
- Updated dependencies [dd81bed]
- Updated dependencies [c4af6cc]
- Updated dependencies [a942076]
- Updated dependencies [46efd84]
- Updated dependencies [9520af9]
- Updated dependencies [9e9316c]
- Updated dependencies [5bfc3f2]
- Updated dependencies [66d32d5]
- Updated dependencies [16e3776]
- Updated dependencies [16e3776]
- Updated dependencies [da1a05b]
- Updated dependencies [abc777e]
- Updated dependencies [ad23b9c]
  - @listen-fire/module-kit@0.13.0

## 0.12.7

### Patch Changes

- e104750: Google Drive can copy a file. Write a file along both its destination folder's `Files` edge and the source file's `Copies` edge: `write (folder-[:Files]->, template-[:Copies]->) { Name: "Acme brief" }`. `Name` is optional (Drive names the copy otherwise). The copy is an ordinary file afterwards, so a later write can name it as a parent. The source must be a file the connection was granted (picked, or created by the connection); Drive's refusal is reported as "not granted".

## 0.12.6

### Patch Changes

- Core imports are peers; first release under per-package versions.

## 0.12.5 and earlier: see the language's CHANGELOG.md at the repository root
