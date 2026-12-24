# @listen-fire/dropbox

## 0.13.1

### Patch Changes

- 1e0e8be: `engines.node` is `>=24.20.0`: Node above 24 is admitted.

## 0.13.0

### Minor Changes

- 24911b6: Dropbox now moves a file's bytes as a stream, and ships as a WebAssembly component that declares `files`. A program can read a Dropbox file, pass it on, and create a Dropbox file from a file, up to listen-fire's limit of 100 MiB for one file.
  
  A download hands Dropbox's answer to listen-fire as it arrives, in pieces, together with the length Dropbox states. The module never holds the file, and the answer to `resolveFileRef` is "stored as this file". A download that Dropbox cuts short fails the step with listen-fire's own text (`the file "x.bin" was declared to be 20971520 bytes, but 5242880 arrived`) and stores nothing. Before, the module turned the download into a Node stream, which a component cannot do, and refused to move file bytes as a component.
  
  An upload sends the file in one request that states its length. listen-fire fetches a file that lives at a vendor and stores it before the write is sent, and Dropbox reads it from the store, once for each send. A file that carries only a link is read from the link. After a 429 the whole file is sent again from its start. A file value that carries no length is refused as not applied, before anything is sent. The write rule is unchanged: a 4xx is not applied, and any other failed answer, a timeout, a cut connection or an unreadable answer may have been applied.
  
  The client's `uploadStream` takes a body and its length; `uploadBytes` stays for text.
  
  ### Breaking
  
  - `DropboxAdapter.resolveFileRef` is now `DropboxAdapter.download`, and answers `{ source, size, contentType }`. `dropboxModule` still answers `resolveFileRef` to the host.
  - `DropboxClient.download` answers `{ body, size }` where it answered the body alone.
  - `defineDropboxModule` takes no options, so its `nodeStream` option is gone. The type `NodeStreamOf` is gone with it.
  - `dropboxClientFrom` takes a module context that lends file streams.
  - `node_stream.ts` and `nodeStreamOf` are gone.
  - A module served by Node cannot read or create a file from a file argument in this release. The first use fails with `files are served to a module built as a component in this release`.
- 68d334d: A read of a folder used to be Dropbox's first page of entries only, with no word that there were more, so a big folder came back short and a write that looked for a folder of the same name in it could miss it and make another. It now follows `has_more` and the cursor to the end (`list_folder/continue`, 2000 entries a page) and fails naming the folder, the pages read and the new setting `folder_pages` (default 50 pages, 100,000 entries) when the folder is longer. A cursor Dropbox gives twice fails the read too. Give the setting at connect with `--setting`.
  
  ### Breaking
  
  - A program that read a folder of more than one page and took what came back now gets every entry, or a failure. A write along `Folders` whose parent has more entries than `folder_pages` allows fails; raise the setting.

### Patch Changes

- 55df0cb: A Dropbox write that fails with any answer other than a 4xx (a 501, a redirect, a 5xx) now says the write may have been applied, so it is not sent again. Before, it was a plain error, which the engine treats as retryable and could send twice. A 4xx still says not applied. A failed answer whose body cannot be read keeps the kind its status decided, and its message says the body could not be read.
- baa40cc: Dropbox now sends a read again when it fails. A listing or a download that gets a 429, a 5xx other than 501, or a lost connection is tried up to four times, waiting as long as Dropbox's `Retry-After` asks (at least 1 second, at most 120) and otherwise a short, growing wait. All the waiting on one request adds up to at most 20 seconds, and a `Retry-After` that does not fit in what is left fails the call at once. Before, a read that failed once failed the run. When the tries are spent, the error reads "Dropbox rpc(files/list_folder) failed — HTTP 500 after 4 attempts (waited 3.2s)" where it used to read "Dropbox API error (files/list_folder): 500 …". A folder search that Dropbox kept failing now fails the write; before, it was taken as "no such folder" and the folder was created anyway. A search that finds the parent missing (Dropbox answers `path/not_found`) still creates the folder.
  
  A write is never sent again once Dropbox may have applied it. A create folder or an upload that gets a 5xx, or whose answer is lost, is sent once, and the error says "the write may have been applied, so it was not sent again". A write that Dropbox refused with a 429 is sent again, because Dropbox did nothing. A write refused with any other 4xx (a conflict, a bad path) says it was not applied, in the words it always used. A 401 asks listen-fire to refresh the credential and call again, and the error names the `@lf/dropbox` credential.
  
  A create folder or an upload that Dropbox answered with a success status, but whose answer cannot be read (the connection dropped, or the body is not JSON or names no path), is now reported as "may have been applied" and is not sent again. Before, it was a plain error, which the engine treats as retryable.
  
  The module no longer uses `Buffer` or a Node stream except to hand a downloaded file to the engine, so it is ready to be built as a WebAssembly component once files can move without Node. It stays a Node served module for now. The client's `uploadFile` method, which nothing called, is removed; `uploadBytes` and `createTextFile` stay.
- Updated dependencies [6b52705]
- Updated dependencies [15e4f77]
- Updated dependencies [b5ab3de]
- Updated dependencies [ea5c7cc]
- Updated dependencies [9fd77df]
- Updated dependencies [285d77f]
- Updated dependencies [1e579b2]
- Updated dependencies [ea63f98]
- Updated dependencies [f91b3b3]
- Updated dependencies [00369b7]
- Updated dependencies [5c8bef7]
- Updated dependencies [12d310e]
- Updated dependencies [bdf5112]
- Updated dependencies [4f0cd51]
- Updated dependencies [3a51c8b]
- Updated dependencies [585ff7e]
- Updated dependencies [86c3563]
  - @listen-fire/module-kit@0.18.0
- Updated dependencies [a8f72ad]
- Updated dependencies [3486df5]
- Updated dependencies [dcfea4c]
- Updated dependencies [da15b56]
- Updated dependencies [338280c]
- Updated dependencies [f620748]
- Updated dependencies [5f367c4]
  - @listen-fire/module-kit@0.17.0

## 0.12.9

### Patch Changes

- ab76c34: Needs Node 24.20 or later: `engines.node` is `>=24.20.0 <25` (it was `>=22.23.4 <23`). The toolchain and its tests run on Node 24 only (the core's CHANGELOG, under its next patch).
- 72e3623: The package asks for zod 4.6.7, the version this repository already ran, where it asked for 4.1.12. An installed package no longer pulls in the older zod, and the types it ships (built against 4.6.7) type-check against the zod it installs.
- Updated dependencies [b31f04c]
- Updated dependencies [2e401e5]
- Updated dependencies [dd1d98e]
- Updated dependencies [9293add]
- Updated dependencies [626f59e]
- Updated dependencies [e228da3]
- Updated dependencies [b1784b5]
- Updated dependencies [ab76c34]
- Updated dependencies [ab76c34]
- Updated dependencies [72e3623]
  - @listen-fire/module-kit@0.16.0

## 0.12.8

### Patch Changes

- Updated dependencies [4516899]
- Updated dependencies [4bb86df]
- Updated dependencies [c7004f6]
  - @listen-fire/module-kit@0.14.0

## 0.12.7

### Patch Changes

- Updated dependencies [4c09d6a]
- Updated dependencies [faa7050]
- Updated dependencies [acec0bd]
- Updated dependencies [301dab3]
- Updated dependencies [3c2774e]
- Updated dependencies [dd81bed]
- Updated dependencies [c4af6cc]
- Updated dependencies [a942076]
- Updated dependencies [46efd84]
- Updated dependencies [9520af9]
- Updated dependencies [9e9316c]
- Updated dependencies [5bfc3f2]
- Updated dependencies [66d32d5]
- Updated dependencies [16e3776]
- Updated dependencies [16e3776]
- Updated dependencies [da1a05b]
- Updated dependencies [abc777e]
- Updated dependencies [ad23b9c]
  - @listen-fire/module-kit@0.13.0

## 0.12.6

### Patch Changes

- Core imports are peers; first release under per-package versions.

## 0.12.5 and earlier: see the language's CHANGELOG.md at the repository root
