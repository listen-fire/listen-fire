# @listen-fire/google-drive

## 0.14.1

### Patch Changes

- 1e0e8be: `engines.node` is `>=24.20.0`: Node above 24 is admitted.

## 0.14.0

### Minor Changes

- 27ca6fd: A program reads a spreadsheet's cells by their addresses, written in the walk's `WHERE`, and gets exactly those cells back:
  
  ```
  sheet = only(drive-[s:Spreadsheet WHERE s.Title == "Pipeline Sheet"]->)
  rates = sheet-[c:Cells WHERE c.Cell IN ["Dashboard!B2", "Dashboard!C3"]]->
  ```
  
  - One cell is `c.Cell == "Dashboard!B2"`. Several are `IN` a list, `List.includes([…], c.Cell)` or an `OR` of `==`. Before this release a cell read answered no cells, whatever its `WHERE` said.
  - The same program checks with no spreadsheet chosen in the connection, and with one chosen. Before, `listen-fire check` refused a cell read with no spreadsheet chosen: "nothing describes Cell".
  - A walk whose `WHERE` names no address fails the run with: "Google Sheets reads the Cells of a spreadsheet only by their addresses, and this walk's WHERE names none it can read. Name them in the WHERE as `c.Cell == "Sheet1!B2"`, `c.Cell IN ["Sheet1!B2", "Sheet1!C3"]`, or an OR of those. Any other test of Cell names no address."
  - The module's texts spell a `WHERE` as the language does (`s.Title == "Pipeline Sheet"`).
  
  The fake Sheets in `@listen-fire/fake-channels` answers a read of one cell with what a cell write stored there, else with the header or table row the cell sits in.
  
  ### Breaking
  
  - A connection set to one spreadsheet (`{ spreadsheet: "Pipeline Sheet" }`) names its cell edges `Cells` and `Named Cells`, as a spreadsheet does everywhere else. It named them `Cell` and `Named cell` before, and neither could be read. A program that writes along `Cell` or `Named cell` from such a connection is refused by `listen-fire check`: write along `Cells` or `Named Cells`.
- 9516c54: Google Drive (with Google Sheets) now runs as a WebAssembly component. It names `www.googleapis.com` and `sheets.googleapis.com`, and the host of a base URL you give it, as the hosts it asks for. The connection's grants are kept by listen-fire as the module's state, one state for each credential: a second credential of the module starts with no grants.
  
  Signing in is unchanged for you: listen-fire holds the refresh token and hands the module the current access token. When Google answers a call with 401, the module now tells listen-fire the credential was refused, in the words "Google refused the access token (HTTP 401): sign in to the @lf/google-drive credential again. Signing in again forgets every grant kept for it, so grant each item again in a run (write drive-[:Grants]-> { Id: "…" })." A new sign in gets a state of its own, so the grants kept for the old one are removed with it; a refreshed token keeps them.
  
  A `unique by` overwrite of a table row finds the row, then writes to its row number; Google Sheets has no write that holds only while the row is unchanged, so an edit in between can move the row and the write can land on another one. A write to a row number that is no longer a data row of the table is refused and writes nothing.
  
  Smaller fixes in the same release: Sheets' error texts cut Google's answer at 300 characters; a tab whose name has a quote in it reads and appends (the quote is written twice in the range, and read back as one in a cell reference); a Grant id that is refused is shown cut at 60 characters, with a hint to take the id out of a Drive link.
  
  ### Breaking
  
  - A row appended to a plain tab now stores a text as the text it is: a value that starts with `=` is not a formula, and a date written as text stays text, where Sheets turned it into a formula or a date before. A number written as a number stays a number. Table and cell writes already worked this way.
  - The `spreadsheet:` argument is matched by the granted spreadsheet's name exactly. A different letter case no longer matches, and a name that matches no granted spreadsheet no longer falls back to another spreadsheet.
  - A program with `spreadsheet: "pipeline sheet"` that ran against the spreadsheet named `Pipeline Sheet` now fails `listen-fire check` with: `Google Sheets: this connection is set to the spreadsheet "pipeline sheet", but no granted spreadsheet has that name (granted: "Pipeline Sheet").` Set `spreadsheet:` to the granted name exactly; a spreadsheet is granted by a run that writes `drive-[:Grants]-> { Id }` through a connection that does not set `spreadsheet:`.
  - A write that names no spreadsheet used to go to the first spreadsheet that held the table. When two granted spreadsheets hold a table of the same name, it now fails by name and writes nothing: set `spreadsheet:` on the connection, or write through a `Spreadsheet` node.
  - The module has no Node form any more: `serve-module` does not serve it, and `MODULE_STATE_DIR` is not read. Grants kept in a served module's state folder are not carried over; grant the items again by writing them to `Grants`.
  - Text given as `Content` or as `File` is uploaded as before. A file given at a url is fetched through listen-fire; the module names the hosts above (`www.googleapis.com`, `sheets.googleapis.com` and the host of a base URL you give) as the hosts it asks for: a file at a url on any other host is refused by name ("this module may not reach <host>: the host refused the request") and nothing is sent to Drive. Before, the module fetched any url.
  - `listen-fire modules test` does not pass for this module yet: `listen-fire catalog` lends a module no state, and the module lists its granted spreadsheets when it is described.
- 8a441c6: Google Drive now moves a file's bytes. Write a Drive file's `File` into a folder, or into another system's file field, and listen-fire downloads it into its file store as the bytes arrive. Write a file into a folder's `File` (one from Drive, a Gmail attachment, a Dropbox file) and it is uploaded to Drive, streamed from the file store. The module declares `files` beside its kept state, and is the first module to declare both.
  
  - The upload is Google's resumable upload: one request opens it with the file's name, folder and type, and one request sends the whole file with its length. Google's documentation describes its one request upload for files of 5 MB or less and the resumable upload for larger ones.
  - A Google Doc, Sheet, Slides presentation or other Google Workspace file has no bytes to download. Moving one fails before Google is asked: "Google Drive cannot download 'Acme brief' (<id>): it is a Google Doc, which has no bytes to download, and exporting it to another format is not supported yet."
  - A download Google refuses fails with Google's own reason: "Google Drive cannot download '<name>' (<id>): Google answered HTTP 403, cannotDownloadAbusiveFile: …".
  - A file whose length listen-fire does not know is refused before anything is sent: "Google Drive cannot upload '<name>': the file value carries no length, and the upload declares the file's length before it sends it. Nothing was sent."
  - An upload Google refuses fails with Google's own words: "Google Drive: uploading '<name>' failed: Google answered HTTP 403, storageQuotaExceeded: …". It says the write was not applied, so a rerun is allowed.
  - If an upload times out, is cut off or meets a server error, the module asks the same upload what Google holds. A file Google finished is the write's result, and a file it holds part of gets the rest sent to the same upload. The folder gets one file either way.
  - If Google cannot be asked either, the run fails with "Google Drive: uploading '<name>' may have made the file: …", and `listen-fire runs rerun` refuses to run it again until you look in the folder (`--force` runs it anyway).
  - A download is checked against the file's length, so one cut short is refused, not stored. A file granted by itself (not through its folder) has its size read from Drive first, one request more. A file with no length anywhere is refused by name.
  - A shortcut is refused as a shortcut: the module does not follow it to its target.
  - The largest file you can move is the largest one listen-fire's file store holds. No setting is added.
  
  Fixed in the same release:
  
  - A spreadsheet's `Named Cells`, and its `Cells` read by address, answered nothing to a program. They now read.
  - A folder, a copy or a Google Doc that Google refuses with a 4xx now says the write was not applied, so a rerun is allowed. A copy whose file or folder Google does not find (404) says so in its own words, still as a write that was not applied.
  
  The fake Drive in `@listen-fire/fake-channels` takes Google's resumable upload: a request opens it and answers its address in `Location`, and one PUT of the whole file makes the file. A PUT of another length than the one declared is refused. It answers a request for an upload's state, takes the rest of a file from the byte it holds, and can be told (through its control door) to cut an upload or a download short, fail a request for an upload's state, or answer an upload with text that is not JSON.
  
  ### Breaking
  
  - File's `Copies` edge is only for making a copy. Drive has no list of a file's copies, so a read of it always answered an empty list. It is now refused by `listen-fire check` (MOV_WRITE_ONLY_EDGE). Take the read out of the program; copying along it is unchanged.
- c4f7168: The children one page of a folder asks for is now the setting `folder_page_size` (1 to 1000, default 200, as before). Give it at connect with `--setting`.
- cace0e8: A program grants a Drive file or folder to its connection by writing it: `write drive-[:Grants]-> { Id: "…" }`. The module asks Google for the id with the connection's token and keeps the item's name and type only if Google answers; a granted folder then reads under `Folders`, a granted file under `Files`, and a granted spreadsheet under `Spreadsheet`. An id that is not letters, digits, `-` and `_` is refused before Google is asked, and an id Google does not answer for is refused by name, with nothing kept. `drive-[:Grants]->` reads every grant, each with its `Id`, `Name` and `Mime Type`.
  
  Google's documentation says that under the `drive.file` permission a connection sees only the files it created and the ones a person picked for it, so the write grants only an item that Google already shows to the Google account and app the connection signed in with. Google's documentation says it decides by that account and app, not by the connection: two credentials signed in to one Google account through one OAuth client each see what the other created or was given, so each can grant it, and a granted folder also lists the files the other made in it. Items on a shared drive are not read in this release, and a grant of one is refused when Google does not answer for it (not tried against Google). A host that offers Google's picker still grants through it.
  
  A grant is removed by deleting it: `delete g`, where `g` is `drive-[g:Grants WHERE g.Id == "…"]->`. Every connection that uses the credential then stops reading the item (a grant is kept per credential); the item itself is not touched in Drive. A folder or file still cannot be deleted. A granted folder or spreadsheet that Google no longer shows the connection (deleted, trashed, or access revoked) fails a read of it by name, saying it is granted here and what to do, where its folder listing might have come back empty. An item in Google's trash cannot be granted.
- ceeb4a7: A spreadsheet made by a write is shared with the team's email addresses. When sharing failed, the module wrote a line to its log and the run succeeded, so a spreadsheet could be left unshared with nobody told. The run now fails, saying the spreadsheet was made and who it was not shared with: "Google Sheets: creating the spreadsheet 'Report' made the spreadsheet <id>, but sharing it with ann@example.com failed or may not have happened: …". `listen-fire runs rerun` refuses to run it again.
  
  An address in the team's emails that is not an email address used to be skipped. It now fails the write before the spreadsheet is made.
  
  ### Breaking
  
  - A run whose share of a new spreadsheet failed used to succeed and now fails, naming the spreadsheet.
  - A team email with no `@` used to be skipped and now fails the write, naming it, before anything is made.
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

- 2cd5ebb: Google Drive's handbook section is checked against the handbook's catalog, which a core before 0.13.0 cannot read. The core peer floor is now 0.13.0.
- 2049ef0: The module's kit block declares `grant` in `lf.kit.stateWrites`: a grant's whole effect is in the state the host keeps for the module, so `listen-fire modules test` judges it by that state and by no write reaching Google, where before it failed every pass with `the run says it wrote, but no write reached the vendor`.
- dc2a36b: The manifest says Google Drive replaces `google_sheets` (`replaces: ['google_sheets']`), so `listen-fire check` answers a program that still imports or connects `google_sheets` with `MOV_ADAPTER_RETIRED`, naming `google_drive` and `listen-fire credential add --module @lf/google-drive`.
- a76b032: Every Google Drive and Google Sheets write now says the same thing when it fails, decided in one place.
  
  - A write Google refuses (a 4xx other than 408) did nothing. The run says it was not applied, and a rerun is allowed. Sheets writes now say so too.
  - A write that times out, is cut off, meets a server error, is answered 408, or gets an answer the module cannot read may have been made. The module does not send it again, except an upload, which sends the rest of its file to the same upload after asking it what it holds. The run fails naming what it may have made, for example "Google Drive: creating the folder 'Deals' may have made the folder: … Look in the folder before running again.", and `listen-fire runs rerun` refuses to run it again (`--force` runs it anyway). A folder, a Doc, a copy or a spreadsheet that Google made but answered with a body the module could not read used to fail as a plain error, which a rerun would have made twice.
  - Once part of a write may have reached Google, any later failure of that write is reported the same way. An upload that was cut off and then refused, or whose token was refused, used to say it was not applied though the cut send may have made the file. A spreadsheet that was made and then could not be kept is named by its id: "Google Sheets: creating the spreadsheet 'Report' made the spreadsheet <id>, but …".
  - An upload answered 408 asks Google what it holds, as after a timeout. The request that opens an upload makes no file, so it is sent again, up to four times, after a cut connection or a server error, and the write is not applied if every try fails.
  - An upload sends its file, or the rest of it, at most 20 times in all, the first send included. After that it fails as a write that may have made the file, naming how many bytes Google holds. The `upload_sends` setting changes the number.
  
  The fake Drive in `@listen-fire/fake-channels` can be told to refuse the request that sends the rest of an upload (an `upload_fault` named `resume`).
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
