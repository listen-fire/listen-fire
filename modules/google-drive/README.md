# @lf/google-drive

Google Drive with Google Sheets inside it, as one module: granted folders and files (their children and fields, folder and file creates, copies and grants) and granted spreadsheets (their tables, tabs, named cells and cells).

The module is built as a WebAssembly component (`dist/google-drive.wasm`) and reaches `www.googleapis.com` and `sheets.googleapis.com`, plus the host of a base URL you give it.

## Writing text to a spreadsheet

- A text a program writes to a plain tab is stored as the text it is. A value that starts with `=` is not a formula, and a date written as text stays text. A number written as a number stays a number.
