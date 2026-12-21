---
"@listen-fire/google-drive": minor
"@listen-fire/fake-channels": patch
---

Google Drive now moves a file's bytes. Write a Drive file's `File` into a folder, or into another system's file field, and listen-fire downloads it into its file store as the bytes arrive. Write a file into a folder's `File` (one from Drive, a Gmail attachment, a Dropbox file) and it is uploaded to Drive, streamed from the file store. The module declares `files` beside its kept state, and is the first module to declare both.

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
