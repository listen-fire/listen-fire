# @lf/google-drive

Google Drive with Google Sheets inside it, as one module: granted folders and files (their children and fields, folder and file creates, copies and grants) and granted spreadsheets (their tables, tabs, named cells and cells).

The module is built as a WebAssembly component (`dist/google-drive.wasm`) and reaches `www.googleapis.com` and `sheets.googleapis.com`, plus the host of a base URL you give it.

## Granting

- A run grants a folder, file or spreadsheet by writing it: `write drive-[:Grants]-> { Id: "…" }`. The module asks Google for the id and keeps the grant only if Google shows it to the connection.
- Google's documentation says it decides what it shows by the Google account that signed in and the app (the OAuth client), not by the connection. Two credentials signed in with one account and one app see the same items, so each can grant what the other created or was given, and a granted folder also lists the files the other made in it.
- Under Google's narrow `drive.file` permission, Google's documentation says it shows only what the app created or a person picked with Google's picker. A spreadsheet made by hand is refused until it is picked, or you make a new one in a run and copy the data in.
- A grant is removed by deleting it: `delete g`, where `g` is `drive-[g:Grants WHERE g.Id == "…"]->`. The item itself is not touched in Drive. The grant is kept per credential, so every connection that uses this credential stops reading the item.
- A granted folder or spreadsheet that Google no longer shows the connection (deleted, trashed, or access revoked) fails a read of it by name. Restore it and grant it again, or delete its Grant.
- A folder position a run already holds, or a child folder of a granted folder, still lists its children after the grant is deleted: the check against the grants happens when a granted folder is read from the root. It lasts until the run ends.
- Items on a shared drive are not read in this release, and a grant of one is refused when Google does not answer for it (not tried against Google).
- Signing in to the credential again (for example after a 401) gives it a new state and forgets every grant kept for the old one. Grant each item again in a run.

## Reading folders

- A folder's children are read page by page, 200 to a page (`folder_page_size`, 1 to 1000), up to the `folder_pages` setting (50, so 10,000 children). A folder with more fails the read by name, and a page token Google gives twice does too. A short list is never answered.

## Moving a file

- A Drive file's `File` holds its bytes. Write it into a folder, or into another system's file field, and listen-fire downloads it from Drive into its file store as the bytes arrive.
- A Google Doc, Sheet, Slides presentation or other Google Workspace file has no bytes to download. Moving one fails before Google is asked, with: `Google Drive cannot download 'Acme brief' (<id>): it is a Google Doc, which has no bytes to download, and exporting it to another format is not supported yet.`
- A download is checked against the file's length, so a download cut short is refused, not stored. The length is the one Google's answer states, else the size Drive listed. A file granted by itself (not through its folder) has its size read from Drive first: one more request. A file with no length anywhere is refused by name.
- A file Google will not let the connection download fails with Google's own reason, for example: `Google Drive cannot download 'setup.exe' (<id>): Google answered HTTP 403, cannotDownloadAbusiveFile: …`.
- A file you write into a folder's `File` is sent in Google's resumable upload: one request opens the upload with the file's name, folder and type, and one request sends the whole file with its length. Google's documentation describes its one request upload for files of 5 MB or less and the resumable upload for larger ones. A file another system gave you (a Gmail attachment, a Dropbox file) is uploaded the same way.
- A file whose length listen-fire does not know is refused before anything is sent: `Google Drive cannot upload '<name>': the file value carries no length, and the upload declares the file's length before it sends it. Nothing was sent.`
- An upload Google refuses fails with Google's own words, for example: `Google Drive: uploading '<name>' failed: Google answered HTTP 403, storageQuotaExceeded: …`.
- If an upload times out, is cut off or meets a server error, the module asks the same upload what Google holds. A file Google finished is the write's result; a file it holds part of gets the rest sent to the same upload. Either way the folder ends up with one file.
- If Google cannot be asked either, the run fails with `Google Drive: uploading '<name>' may have made the file: …`, and `listen-fire runs rerun` refuses to run it again. Look in the folder: the file may be there.
- An upload sends its file, or the rest of it, at most 20 times in all, the first send included (the `upload_sends` setting). After that the run fails the same way, naming how many bytes Google holds.
- The largest file you can move is the largest one listen-fire's file store holds. The module adds no size limit of its own.
- Text you write as `Content` is imported as a Google Doc. Text you write as `File` is uploaded as a text file.
- `Copies` of a file is only for making a copy (`write (folder-[:Files]->, file-[:Copies]->) { Name: "…" }`). Drive has no list of a file's copies, so a read of it is refused by `listen-fire check`.

## When a write fails

- A write Google refuses did nothing. The run says the write was not applied, and a rerun sends it once more. For example: `Google Drive: uploading '<name>' failed: Google answered HTTP 403, storageQuotaExceeded: …`.
- A write that times out, is cut off, meets a server error, or gets an answer the module cannot read may have been made. The module does not send it again, except an upload, which sends the rest of its file to the same upload after asking it what it holds. The run fails naming what it may have made, and `listen-fire runs rerun` refuses to run it again. For example: `Google Drive: creating the folder 'Deals' may have made the folder: … Look in the folder before running again.`
- Once part of a write may have reached Google, any later failure of that write is reported the same way. An upload that was cut off and then refused may still have made the file. A spreadsheet that was made and then could not be kept is named by its id: `Google Sheets: creating the spreadsheet 'Report' made the spreadsheet <id>, but …`.
- The request that opens an upload makes no file, so the module sends it again, up to four times, after a cut connection or a server error. If every try fails, the run says the write was not applied.
- A spreadsheet made by a write is shared with the team's email addresses. An address that is not an email address fails the write before the spreadsheet is made. If sharing fails or may not have happened, the run fails naming the spreadsheet and the address, for example: `Google Sheets: creating the spreadsheet 'Report' made the spreadsheet <id>, but sharing it with ann@example.com failed or may not have happened: …`.
- This holds for every write: an upload, a Doc, a folder, a copy, a grant, and every Sheets write, the sharing of a new spreadsheet included.

## Files at a url

- A file given at a url is fetched through listen-fire. The module names `www.googleapis.com`, `sheets.googleapis.com` and the host of a base URL given to it as the hosts it asks for. A url on any other host is refused by name, and nothing is sent to Drive.

## Reading a cell

- A program reads a cell by its address, which the walk's `WHERE` names. Each cell comes back with its `Cell` and its `Value`, and a blank cell has no `Value`.

```
sheet = only(drive-[s:Spreadsheet WHERE s.Title == "Pipeline Sheet"]->)
if (sheet == null) { fail("no Pipeline Sheet") }
rate = only(sheet-[c:Cells WHERE c.Cell == "Dashboard!B2"]->)
```

- Several cells are `c.Cell IN ["Dashboard!B2", "Dashboard!C3"]`, or an `OR` of `==`.
- A connection set to one spreadsheet (`connect google_drive using acme { spreadsheet: "Pipeline Sheet" }`) reads its cells from the connection itself: `drive-[c:Cells WHERE c.Cell == "Dashboard!B2"]->`.
- An address with no tab name (`B2`) is read only from a spreadsheet with one tab.
- A spreadsheet has no list of its cells, so a walk whose `WHERE` names no address fails with: `Google Sheets reads the Cells of a spreadsheet only by their addresses, and this walk's WHERE names none it can read. Name them in the WHERE as …`

## Writing text to a spreadsheet

- A text a program writes to a plain tab is stored as the text it is. A value that starts with `=` is not a formula, and a date written as text stays text. A number written as a number stays a number.

## Overwriting a row with `unique by`

- The module finds the row, then writes to its row number. Google Sheets has no write that holds only while the row is unchanged, so if someone sorts the table or inserts a row between those two steps, the write can land on another row.
- A write is refused when the row number is no longer a data row of the table (nothing is written). A write that times out says it may have been applied, and is not sent again.
