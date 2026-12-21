---
"@listen-fire/google-drive": minor
---

Google Drive (with Google Sheets) now runs as a WebAssembly component. It names `www.googleapis.com` and `sheets.googleapis.com`, and the host of a base URL you give it, as the hosts it asks for. The connection's grants are kept by listen-fire as the module's state, one state for each credential: a second credential of the module starts with no grants.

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
