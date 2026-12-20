---
"@listen-fire/google-drive": minor
"@listen-fire/fake-channels": patch
---

Google Drive now moves a file's bytes. Write a Drive file's `File` into a folder, or into another system's file field, and listen-fire downloads it into its file store as the bytes arrive. Write a file into a folder's `File` (one from Drive, a Gmail attachment, a Dropbox file) and it is uploaded to Drive, streamed from the file store. The module declares `files` beside its kept state, and is the first module to declare both.

- The upload is Google's resumable upload: one request opens it with the file's name, folder and type, and one request sends the whole file with its length. Google's documentation describes its one request upload for files of 5 MB or less and the resumable upload for larger ones.
- A Google Doc, Sheet, Slides presentation or other Google Workspace file has no bytes to download. Moving one fails before Google is asked: "Google Drive cannot download 'Acme brief' (<id>): it is a Google Doc, which has no bytes to download, and exporting it to another format is not supported yet."
- A download Google refuses fails with Google's own reason: "Google Drive cannot download '<name>' (<id>): Google answered HTTP 403, cannotDownloadAbusiveFile: …".
- A file whose length listen-fire does not know is refused before anything is sent: "Google Drive cannot upload '<name>': the file value carries no length, and the upload declares the file's length before it sends it. Nothing was sent."
- An upload Google refuses fails with Google's own words: "Google Drive: uploading '<name>' failed: Google answered HTTP 403, storageQuotaExceeded: …".
- The largest file you can move is the largest one listen-fire's file store holds. No setting is added.

Fixed in the same release:

- A spreadsheet's `Named Cells`, and its `Cells` read by address, answered nothing to a program. They now read.

The fake Drive in `@listen-fire/fake-channels` takes Google's resumable upload: a request opens it and answers its address in `Location`, and one PUT of the whole file makes the file. A PUT of another length than the one declared is refused.

### Breaking

- File's `Copies` edge is only for making a copy. Drive has no list of a file's copies, so a read of it always answered an empty list. It is now refused by `listen-fire check` (MOV_WRITE_ONLY_EDGE). Take the read out of the program; copying along it is unchanged.
