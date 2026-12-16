---
"@listen-fire/attio": minor
---

Attio now moves a file's bytes as a stream, and ships as a WebAssembly component that declares `files`. A program can read an Attio file, pass it on, and attach a file to a record. A file to read is at most 100 MiB, which is listen-fire's limit, and a file to attach is at most 50 MB, which is Attio's.

A download makes two requests. Attio answers the first with a redirect to a signed link, which a component's fetch never follows by itself, so the module asks the link for the file: the second request carries no Authorization header, since the token is Attio's. The module hands the body of that answer to listen-fire as it arrives, in pieces, with the length the link states, and never holds the file. The signed link has to be on a host the module may reach (`lf.reaches`). Neither the signed link nor the token appears in a failure's text: the text names the file and the link's host. A download that is cut short fails the step with listen-fire's own text and stores nothing.

An upload sends the file as one multipart part whose length is known before the first byte. listen-fire stores a file that lives at another vendor before the write is sent, and Attio reads it from the store, again for each attempt: after a 429, and under the new name after a name conflict. A file value that carries no length, or is over Attio's 50 MB, is refused as not applied, before the record is written. The write rule is unchanged: a 4xx is not applied, and any other failed answer, a timeout, a cut connection or an unreadable answer may have been applied.

### Breaking

- `AttioAdapter.resolveFileRef` is now `AttioAdapter.download`, and answers `{ source, size, contentType }`. `attioModule` still answers `resolveFileRef` to the host.
- `AttioAPIClient.downloadFile` answers `{ body, size, contentType }` where it answered `{ stream, contentType }`.
- `AttioAPIClient.uploadFile` takes `file` as `{ source, length, contentType }`, with a source that is opened again for each attempt, where it took a `Blob` or a stream.
- The client option `prepareUpload` is gone, and `AttioAPIClient` and `getAttioClient` are no longer replaced by Node versions in `index`.
- `AttioHost` takes `files` that can only `read` and no longer takes `fetch` or `node`.
- `defineAttioModule` takes no argument, and `attioClientFrom` takes a module context that lends file streams and no second argument.
- `NO_FILE_BYTES_IN_A_COMPONENT`, `AttioNodeFileBytes`, `AttioPrepareUpload`, `AttioUploadSource` and `nodeFileBytes` are gone, with `file_bytes.ts` and `node_stream.ts`.
- `AttioClientOptions.fetch` is now the module kit's streaming fetch type, which takes a body as a function that opens a stream, where it took the platform's `fetch`.
- A file a program made from a web address has no length, so it can no longer be attached to a record: it is refused before the record is written, as not applied. Pass a file that came from a module or was stored.
- A module served by Node cannot read or create a file from a file argument in this release. The first use fails with `files are served to a module built as a component in this release`.

### New

- `AttioAdapter.download` and `AttioAPIClient.downloadFile`, which answer a file as a stream.
- `AttioUploadFile`, the type of the file `AttioAPIClient.uploadFile` takes.
- `handedFileStream`, which opens a file a write carries as a stream, again for each attempt.
- `ATTIO_FILE_LIMIT_BYTES` and `attioFileTooLarge`, Attio's 50 MB limit for one file to attach, and the refusal for a file over it.
