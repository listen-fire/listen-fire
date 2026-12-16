---
"@listen-fire/attio": patch
---

Attio now sends every request through the host's fetch, the file download included. Before, the client and the file download used the global fetch. A download is a read now: it is tried up to four times after a 429, a 5xx other than 501 or a lost connection, where before it was tried once. When it still fails after that, the error keeps the module's "Attio file download failed: GET …" text, followed by the kit's account of the attempts ("HTTP 500 after 4 attempts").

A write is never sent again once Attio may have acted on it. A write that gets a 408 or any 5xx, including a 501, is sent once and fails as one that "may have been applied". So does a write that Attio took but whose answer cannot be read (it is not JSON, or it is not the shape the module expects). Before, a 408 on a write was a plain error, and a 501 or an unreadable answer made the module send the write again, up to five times, waiting 1, 5, 25 and 125 seconds between. A write that gets a 429, or never reaches Attio, is still tried again. A write that Attio refuses with another 4xx is now reported as "not applied" (`write_not_applied`) and the engine does not send it again, with the words it always had; before it was a plain error (`adapter_error`), which the engine treats as retryable. A write that Attio refuses because of one field is still sent again once with that field taken out.

The ids of a change that a poll mints are the same as before: they are now made with the kit's hashing, and a test pins fourteen old ids.

The module no longer uses a Node stream, `Blob` or `FormData` except to hand a download to the engine and to build an upload, and it no longer depends on `exponential-backoff` (its own loop waits the same 1, 5, 25 and 125 seconds). It is ready to be built as a WebAssembly component once file bytes can move without Node. It stays a Node served module for now.
