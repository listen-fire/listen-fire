# @lf/google-drive

Google Drive with Google Sheets inside it, as one module: granted folders and files (their children and fields, folder and file creates, copies and grants) and granted spreadsheets (their tables, tabs, named cells and cells).

The module is built as a WebAssembly component (`dist/google-drive.wasm`) and reaches `www.googleapis.com` and `sheets.googleapis.com`, plus the host of a base URL you give it.

## Writing text to a spreadsheet

- A text a program writes to a plain tab is stored as the text it is. A value that starts with `=` is not a formula, and a date written as text stays text. A number written as a number stays a number.

## Overwriting a row with `unique by`

- The module finds the row, then writes to its row number. Google Sheets has no write that holds only while the row is unchanged, so if someone sorts the table or inserts a row between those two steps, the write can land on another row.
- A write is refused when the row number is no longer a data row of the table (nothing is written). A write that times out says it may have been applied, and is not sent again.
