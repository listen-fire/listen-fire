---
"@listen-fire/dropbox": patch
---

Dropbox now sends a read again when it fails. A listing or a download that gets a 429, a 5xx other than 501, or a lost connection is tried up to four times, waiting as long as Dropbox's `Retry-After` asks (at least 1 second, at most 120) and otherwise a short, growing wait. All the waiting on one request adds up to at most 20 seconds, and a `Retry-After` that does not fit in what is left fails the call at once. Before, a read that failed once failed the run. When the tries are spent, the error reads "Dropbox rpc(files/list_folder) failed — HTTP 500 after 4 attempts (waited 3.2s)" where it used to read "Dropbox API error (files/list_folder): 500 …". A folder search that Dropbox kept failing now fails the write; before, it was taken as "no such folder" and the folder was created anyway. A search that finds the parent missing (Dropbox answers `path/not_found`) still creates the folder.

A write is never sent again once Dropbox may have applied it. A create folder or an upload that gets a 5xx, or whose answer is lost, is sent once, and the error says "the write may have been applied, so it was not sent again". A write that Dropbox refused with a 429 is sent again, because Dropbox did nothing. A write refused with any other 4xx (a conflict, a bad path) says it was not applied, in the words it always used. A 401 asks listen-fire to refresh the credential and call again, and the error names the `@lf/dropbox` credential.

A create folder or an upload that Dropbox answered with a success status, but whose answer cannot be read (the connection dropped, or the body is not JSON or names no path), is now reported as "may have been applied" and is not sent again. Before, it was a plain error, which the engine treats as retryable.

The module no longer uses `Buffer` or a Node stream except to hand a downloaded file to the engine, so it is ready to be built as a WebAssembly component once files can move without Node. It stays a Node served module for now. The client's `uploadFile` method, which nothing called, is removed; `uploadBytes` and `createTextFile` stay.
