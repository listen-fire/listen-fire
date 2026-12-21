---
"@listen-fire/google-drive": patch
"@listen-fire/fake-channels": patch
---

Every Google Drive and Google Sheets write now says the same thing when it fails, decided in one place.

- A write Google refuses (a 4xx other than 408) did nothing. The run says it was not applied, and a rerun is allowed. Sheets writes now say so too.
- A write that times out, is cut off, meets a server error, is answered 408, or gets an answer the module cannot read may have been made. The module does not send it again, except an upload, which sends the rest of its file to the same upload after asking it what it holds. The run fails naming what it may have made, for example "Google Drive: creating the folder 'Deals' may have made the folder: … Look in the folder before running again.", and `listen-fire runs rerun` refuses to run it again (`--force` runs it anyway). A folder, a Doc, a copy or a spreadsheet that Google made but answered with a body the module could not read used to fail as a plain error, which a rerun would have made twice.
- Once part of a write may have reached Google, any later failure of that write is reported the same way. An upload that was cut off and then refused, or whose token was refused, used to say it was not applied though the cut send may have made the file. A spreadsheet that was made and then could not be kept is named by its id: "Google Sheets: creating the spreadsheet 'Report' made the spreadsheet <id>, but …".
- An upload answered 408 asks Google what it holds, as after a timeout. The request that opens an upload makes no file, so it is sent again, up to four times, after a cut connection or a server error, and the write is not applied if every try fails.
- An upload sends its file, or the rest of it, at most 20 times in all, the first send included. After that it fails as a write that may have made the file, naming how many bytes Google holds. The `upload_sends` setting changes the number.

The fake Drive in `@listen-fire/fake-channels` can be told to refuse the request that sends the rest of an upload (an `upload_fault` named `resume`).
